// SPDX-License-Identifier: AGPL-3.0-only
use serde::Serialize;

use crate::cli::{
    CheckArgs, OutputFormat, EXIT_MANIFEST_ERROR, EXIT_SUCCESS, EXIT_VALIDATE_INCOMPATIBLE,
};
use crate::commands::output::{emit_error, emit_json, CommandFailure};
use crate::mvs::manifest::Manifest;

pub fn run(args: CheckArgs) -> i32 {
    let format = args.format;
    match try_run(&args) {
        Ok(report) => match render_report(&report, format) {
            Ok(()) => report.exit_code,
            Err(error) => emit_error("check", format, error.exit_code, &error.message),
        },
        Err(error) => emit_error("check", format, error.exit_code, &error.message),
    }
}

fn try_run(args: &CheckArgs) -> Result<CheckReport, CommandFailure> {
    let manifest = Manifest::load(&args.manifest).map_err(|error| {
        CommandFailure::new(
            EXIT_MANIFEST_ERROR,
            format!(
                "failed to load manifest `{}`: {error:#}",
                args.manifest.display()
            ),
        )
    })?;

    let mut checked = Vec::new();
    let mut missing = false;
    let mut incompatible = false;

    for requirement in &manifest.requires {
        let resolved =
            match mvs_core::check::resolve_requirement_manifest(&args.root, &requirement.path) {
                Ok(path) => path,
                Err(message) => {
                    missing = true;
                    checked.push(CheckedRequirement {
                        name: requirement.name.clone(),
                        path: requirement.path.clone(),
                        resolved_path: requirement.path.clone(),
                        status: "missing",
                        arch: None,
                        prot: None,
                        required_arch: requirement.arch,
                        min_prot: requirement.min_prot,
                        max_prot: requirement.max_prot,
                        reasons: vec![message],
                    });
                    continue;
                }
            };

        if !resolved.is_file() {
            missing = true;
            checked.push(CheckedRequirement {
                name: requirement.name.clone(),
                path: requirement.path.clone(),
                resolved_path: resolved.display().to_string(),
                status: "missing",
                arch: None,
                prot: None,
                required_arch: requirement.arch,
                min_prot: requirement.min_prot,
                max_prot: requirement.max_prot,
                reasons: vec![format!(
                    "upstream manifest `{}` is missing",
                    resolved.display()
                )],
            });
            continue;
        }

        let upstream = match Manifest::load(&resolved) {
            Ok(upstream) => upstream,
            Err(error) => {
                missing = true;
                checked.push(CheckedRequirement {
                    name: requirement.name.clone(),
                    path: requirement.path.clone(),
                    resolved_path: resolved.display().to_string(),
                    status: "missing",
                    arch: None,
                    prot: None,
                    required_arch: requirement.arch,
                    min_prot: requirement.min_prot,
                    max_prot: requirement.max_prot,
                    reasons: vec![format!(
                        "failed to read upstream manifest `{}`: {error:#}",
                        resolved.display()
                    )],
                });
                continue;
            }
        };

        let reasons = mvs_core::check::requirement_failures(requirement, &upstream.identity);
        let status = if reasons.is_empty() {
            "ok"
        } else {
            incompatible = true;
            "incompatible"
        };
        checked.push(CheckedRequirement {
            name: requirement.name.clone(),
            path: requirement.path.clone(),
            resolved_path: resolved.display().to_string(),
            status,
            arch: Some(upstream.identity.arch),
            prot: Some(upstream.identity.prot),
            required_arch: requirement.arch,
            min_prot: requirement.min_prot,
            max_prot: requirement.max_prot,
            reasons,
        });
    }

    let (status, exit_code) = if missing {
        ("missing", EXIT_MANIFEST_ERROR)
    } else if incompatible {
        ("incompatible", EXIT_VALIDATE_INCOMPATIBLE)
    } else {
        ("ok", EXIT_SUCCESS)
    };

    Ok(CheckReport {
        command: "check",
        status,
        exit_code,
        manifest_path: args.manifest.display().to_string(),
        root: args.root.display().to_string(),
        checked,
    })
}

fn render_report(report: &CheckReport, format: OutputFormat) -> Result<(), CommandFailure> {
    match format {
        OutputFormat::Json => emit_json(report),
        OutputFormat::Text => {
            if report.checked.is_empty() {
                println!("Check passed: no requirements.");
                return Ok(());
            }
            if report.exit_code == EXIT_SUCCESS {
                println!(
                    "Check passed: {} requirement(s) satisfied.",
                    report.checked.len()
                );
                return Ok(());
            }
            println!("Check failed:");
            for item in &report.checked {
                if item.status == "ok" {
                    continue;
                }
                for reason in &item.reasons {
                    println!("- {reason}");
                }
            }
            Ok(())
        }
    }
}

#[derive(Debug, Serialize)]
struct CheckReport {
    command: &'static str,
    status: &'static str,
    exit_code: i32,
    manifest_path: String,
    root: String,
    checked: Vec<CheckedRequirement>,
}

#[derive(Debug, Serialize)]
struct CheckedRequirement {
    name: String,
    path: String,
    resolved_path: String,
    status: &'static str,
    arch: Option<u64>,
    prot: Option<u64>,
    required_arch: u64,
    min_prot: u64,
    max_prot: Option<u64>,
    reasons: Vec<String>,
}
