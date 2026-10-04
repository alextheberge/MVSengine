// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Context;
use serde::Serialize;

use crate::cli::{OutputFormat, SemverArgs, EXIT_MANIFEST_ERROR, EXIT_SEMVER_ERROR, EXIT_SUCCESS};
use crate::commands::output::{emit_error, emit_json, CommandFailure};
use crate::mvs::manifest::Manifest;
use crate::mvs::projection::{self, ProjectionOptions, Rendered, Target};

/// @mvs-feature("semver_projection")
/// @mvs-protocol("cli_semver_command")
pub fn run(args: SemverArgs) -> i32 {
    match try_run(&args) {
        Ok(report) => match render_report(&report, args.format) {
            Ok(()) => EXIT_SUCCESS,
            Err(error) => emit_error("semver", args.format, error.exit_code, &error.message),
        },
        Err(error) => emit_error("semver", args.format, error.exit_code, &error.message),
    }
}

fn try_run(args: &SemverArgs) -> Result<SemverReport, CommandFailure> {
    let manifest = Manifest::load(&args.manifest)
        .with_context(|| format!("failed to load manifest: {}", args.manifest.display()))
        .map_err(|error| CommandFailure::new(EXIT_MANIFEST_ERROR, format!("{error:#}")))?;

    let targets = resolve_targets(&args.for_targets)?;

    let options = ProjectionOptions {
        prerelease: args.prerelease.clone(),
        build: args.build.clone(),
        include_prot: args.with_prot,
        include_context: args.with_context,
    };
    let projection = projection::project(&manifest.identity, &options)
        .map_err(|error| CommandFailure::new(EXIT_SEMVER_ERROR, format!("{error:#}")))?;

    let renderings = targets
        .iter()
        .map(|target| projection.render(*target))
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(|error| CommandFailure::new(EXIT_SEMVER_ERROR, format!("{error:#}")))?;

    Ok(SemverReport {
        command: "semver",
        manifest: args.manifest.display().to_string(),
        identity: manifest.identity.mvs.clone(),
        semver: projection.semver(),
        renderings,
    })
}

fn resolve_targets(names: &[String]) -> Result<Vec<Target>, CommandFailure> {
    let mut targets = Vec::new();
    for name in names {
        if name.eq_ignore_ascii_case("all") {
            targets.extend(Target::ALL);
            continue;
        }
        let target = Target::parse_name(name).ok_or_else(|| {
            CommandFailure::new(
                EXIT_SEMVER_ERROR,
                format!(
                    "unknown --for target `{name}`; expected one of semver, git-tag, npm, \
                     cargo, pep440, go, maven, docker, all"
                ),
            )
        })?;
        targets.push(target);
    }
    targets.dedup();
    Ok(targets)
}

fn render_report(
    report: &SemverReport,
    format: OutputFormat,
) -> std::result::Result<(), CommandFailure> {
    match format {
        OutputFormat::Text => {
            if let [only] = report.renderings.as_slice() {
                println!("{}", only.version);
                for note in &only.notes {
                    eprintln!("note: {note}");
                }
                return Ok(());
            }
            println!("{} -> SemVer {}", report.identity, report.semver);
            for rendering in &report.renderings {
                println!("  {}: {}", rendering.target, rendering.version);
                for note in &rendering.notes {
                    println!("    - {note}");
                }
            }
            Ok(())
        }
        OutputFormat::Json => emit_json(report).map_err(|error| {
            CommandFailure::new(
                EXIT_SEMVER_ERROR,
                format!("failed to render semver output: {}", error.message),
            )
        }),
    }
}

#[derive(Debug, Serialize)]
struct SemverReport {
    command: &'static str,
    manifest: String,
    identity: String,
    semver: String,
    renderings: Vec<Rendered>,
}
