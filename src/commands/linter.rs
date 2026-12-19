// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::BTreeSet;

use anyhow::Context;
use serde::Serialize;

use crate::cli::{
    GenerateArgs, LintArgs, OutputFormat, EXIT_LINT_ERROR, EXIT_LINT_FAILED, EXIT_MANIFEST_ERROR,
    EXIT_SUCCESS,
};
use crate::commands::boundary_debug::{build_boundary_debug, BoundaryDebugReport};
use crate::commands::output::{emit_error, emit_json, CommandFailure};
use crate::mvs::crawler::{crawl_codebase, ApiSignature};
use crate::mvs::hashing::hash_items;
use crate::mvs::manifest::{Evidence, InventoryDiff, Manifest, PublicApiSnapshot};
use mvs_core::decision::{self, DecisionInput};

/// @mvs-feature("manifest_linting")
/// @mvs-protocol("cli_lint_command")
pub fn run(args: LintArgs) -> i32 {
    let explain = args.explain;
    let remediate = args.remediate;
    let format = args.format;
    match try_run(&args) {
        Ok(report) => {
            let exit_code = report.exit_code;
            match render_lint_report(&report, format, explain) {
                Ok(()) => {}
                Err(error) => return emit_error("lint", format, error.exit_code, &error.message),
            }
            if exit_code != EXIT_SUCCESS && remediate {
                return run_remediate(&args);
            }
            exit_code
        }
        Err(error) => emit_error("lint", format, error.exit_code, &error.message),
    }
}

fn run_remediate(args: &LintArgs) -> i32 {
    println!("\n-- Remediating: running `generate` to update manifest evidence --");
    let generate_args = GenerateArgs {
        root: args.root.clone(),
        manifest: args.manifest.clone(),
        context: None,
        ai_schema: args.ai_schema.clone(),
        arch_break: false,
        arch_reason: None,
        prot_break: false,
        prot_reason: None,
        rebaseline: false,
        fix: args.fix,
        auto_fix: args.auto_fix,
        lock_step: false,
        backwards_compatible: None,
        dry_run: false,
        exclude_paths: vec![],
        public_api_roots: vec![],
        ts_export_following: None,
        go_export_following: None,
        rust_export_following: None,
        ruby_export_following: None,
        lua_export_following: None,
        python_module_roots: vec![],
        rust_workspace_members: vec![],
        python_export_following: None,
        public_api_includes: vec![],
        public_api_excludes: vec![],
        data_contract_roots: vec![],
        format: args.format,
    };
    let gen_exit = crate::commands::generator::run(generate_args);
    if gen_exit != EXIT_SUCCESS {
        return gen_exit;
    }
    println!("\n-- Re-linting after remediation --");
    // Re-run lint; don't pass --remediate again to avoid infinite loop
    let re_lint_args = LintArgs {
        remediate: false,
        ..args.clone()
    };
    run(re_lint_args)
}

fn try_run(args: &LintArgs) -> std::result::Result<LintReport, CommandFailure> {
    let manifest = Manifest::load(&args.manifest)
        .with_context(|| format!("failed to load manifest: {}", args.manifest.display()))
        .map_err(|error| CommandFailure::new(EXIT_MANIFEST_ERROR, format!("{error:#}")))?;

    let crawl = crawl_codebase(&args.root, &manifest.scan_policy)
        .with_context(|| format!("failed to crawl source root: {}", args.root.display()))
        .map_err(|error| CommandFailure::new(EXIT_LINT_ERROR, format!("{error:#}")))?;

    let feature_inventory: Vec<String> = crawl.feature_tags.iter().cloned().collect();
    let protocol_inventory: Vec<String> = crawl.protocol_tags.iter().cloned().collect();
    let (public_api_inventory, public_api_hash) =
        Evidence::canonicalize_public_api_inventory(build_public_api_inventory(&crawl.public_api));
    let inventory_diff = manifest.evidence.semantic_diff(
        &feature_inventory,
        &protocol_inventory,
        &public_api_inventory,
    );
    let data_contract_inventory =
        mvs_core::data_contract::crawl_data_contracts(&args.root, &manifest.scan_policy)
            .with_context(|| {
                format!(
                    "failed to crawl data contract roots under {}",
                    args.root.display()
                )
            })
            .map_err(|error| CommandFailure::new(EXIT_LINT_ERROR, format!("{error:#}")))?;
    let data_contract_diff = mvs_core::data_contract::diff_data_contracts(
        &manifest.evidence.data_contract_inventory,
        &data_contract_inventory,
    );

    let feature_hash = hash_items(crawl.feature_tags.iter().map(String::as_str));
    let protocol_hash = hash_items(crawl.protocol_tags.iter().map(String::as_str));

    let ai_schema = mvs_core::ai_schema::observe_ai_schema(
        &manifest.evidence.ai_schema_inventory,
        &manifest.ai_contract.tool_schema_hash,
        args.ai_schema.as_deref(),
    )
    .map_err(|error| CommandFailure::new(EXIT_LINT_ERROR, format!("{error:#}")))?;
    let mut inventory_diff = inventory_diff;
    inventory_diff.ai_schema = ai_schema.diff.clone();

    let mut failures = Vec::new();
    let boundary_debug = build_boundary_debug(
        &manifest.scan_policy,
        &crawl.public_api_boundary_decisions,
        &crawl.excluded_paths,
    );

    let ai_schema_hash_refresh = mvs_core::ai_schema::hash_changed_without_structure(
        &ai_schema,
        &manifest.ai_contract.tool_schema_hash,
    );
    let ai_schema_changed =
        ai_schema.legacy_break || !ai_schema.diff.is_empty() || ai_schema_hash_refresh;
    let policy_rebaseline = mvs_core::policy::automatic_rebaseline(
        &manifest.evidence.policy_hash,
        manifest.evidence.applied_policy.as_ref(),
        &manifest.scan_policy,
        &inventory_diff,
        ai_schema_changed,
    );
    let decision = decision::decide(DecisionInput {
        diff: &inventory_diff,
        ai_schema_legacy_break: ai_schema.legacy_break,
        arch_break: false,
        arch_reason: None,
        prot_break: false,
        prot_reason: None,
        rebaseline: policy_rebaseline,
        bump_fix: false,
        auto_fix: false,
    });
    let axis_change =
        decision.arch_increment > 0 || decision.feat_increment > 0 || decision.prot_increment > 0;
    if decision.rebaseline {
        failures.push(
            "Scan policy rebaseline. No axis increment. Run `mvs-manager generate` to record it."
                .to_string(),
        );
    } else if axis_change {
        failures.extend(
            decision
                .reasons
                .iter()
                .map(|reason| format!("{reason} Run `mvs-manager generate` to record it.")),
        );
    } else if manifest.evidence.feature_hash != feature_hash
        || manifest.evidence.protocol_hash != protocol_hash
        || manifest.evidence.public_api_hash != public_api_hash
        || ai_schema_hash_refresh
    {
        failures.push(
            "Evidence hashes differ from the current crawl with no axis change. Run `mvs-manager generate` to refresh evidence."
                .to_string(),
        );
    }

    if ai_schema.unrecorded {
        let names = ai_schema
            .inventory
            .iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>()
            .join(", ");
        failures.push(format!(
            "AI schema inventory is not recorded: {names}. Run `mvs-manager generate` to record it."
        ));
    }

    if !data_contract_diff.is_empty() {
        let names = data_contract_diff.names().join(", ");
        let recorded = !manifest.evidence.data_contract_inventory.is_empty()
            || !manifest.evidence.data_contract_hash.is_empty();
        if recorded {
            failures.push(format!(
                "Data-contract drift: {names}. ARCH stays unchanged until `mvs-manager generate --arch-break`."
            ));
        } else {
            failures.push(format!(
                "Data-contract inventory is not recorded: {names}. Run `mvs-manager generate` to record it."
            ));
        }
    }

    if !args.available_model_capabilities.is_empty() {
        let available: BTreeSet<String> = args
            .available_model_capabilities
            .iter()
            .map(|item| item.trim().to_ascii_lowercase())
            .filter(|item| !item.is_empty())
            .collect();

        let missing: Vec<String> = manifest
            .ai_contract
            .required_model_capabilities
            .iter()
            .filter_map(|required| {
                let normalized = required.trim().to_ascii_lowercase();
                if available.contains(&normalized) {
                    None
                } else {
                    Some(required.clone())
                }
            })
            .collect();

        if !missing.is_empty() {
            failures.push(format!(
                "AI capability liveness failed: runtime is missing required model capabilities: {}.",
                missing.join(", ")
            ));
        }
    }

    // What `generate` would decide for FEAT/PROT right now, independent of
    // `failures` (which also covers the unrelated AI-capability-liveness
    // check) — used for `--advisory`'s "MVS would require..." summary.
    let feat_increment = decision.feat_increment;
    let prot_increment = decision.prot_increment;

    let shadow = if args.advisory {
        let mut projected = manifest.clone();
        projected.apply_axis_increments(0, feat_increment, prot_increment, 0);
        projected.sync_identity_string();
        Some(ShadowSummary {
            current_identity: manifest.identity.mvs.clone(),
            current_semver: manifest.identity.package_semver(),
            would_require_feat: feat_increment > 0,
            would_require_prot: prot_increment > 0,
            projected_identity: projected.identity.mvs.clone(),
            projected_semver: projected.identity.package_semver(),
        })
    } else {
        None
    };

    let (status, exit_code) = if args.advisory {
        if failures.is_empty() {
            ("advisory_clean", EXIT_SUCCESS)
        } else {
            ("advisory_drift", EXIT_SUCCESS)
        }
    } else if failures.is_empty() {
        ("passed", EXIT_SUCCESS)
    } else {
        ("failed", EXIT_LINT_FAILED)
    };
    let failure_count = failures.len();

    Ok(LintReport {
        command: "lint",
        status,
        exit_code,
        manifest_path: args.manifest.display().to_string(),
        root: args.root.display().to_string(),
        scan_policy: manifest.scan_policy.clone(),
        failure_count,
        failures,
        boundary_debug,
        shadow,
        evidence: LintEvidenceReport {
            feature_hash,
            protocol_hash,
            public_api_hash,
            feature_inventory_count: feature_inventory.len(),
            protocol_inventory_count: protocol_inventory.len(),
            public_api_inventory_count: public_api_inventory.len(),
            diff: inventory_diff,
        },
    })
}

fn build_public_api_inventory(signatures: &[ApiSignature]) -> Vec<PublicApiSnapshot> {
    let mut inventory: Vec<PublicApiSnapshot> = signatures
        .iter()
        .map(|item| PublicApiSnapshot {
            file: item.file.clone(),
            signature: item.signature.clone(),

            symbol_id: String::new(),
        })
        .collect();
    inventory.sort();
    inventory.dedup();
    inventory
}

fn render_lint_report(
    report: &LintReport,
    format: OutputFormat,
    explain: bool,
) -> std::result::Result<(), CommandFailure> {
    match format {
        OutputFormat::Text => {
            let has_drift = report.status == "advisory_drift" || report.status == "failed";
            match report.status {
                "advisory_clean" => println!(
                    "Lint (advisory): manifest evidence matches current code and contract surfaces."
                ),
                "advisory_drift" => {
                    println!(
                        "Lint (advisory): {} issue(s) found — not blocking the build:",
                        report.failure_count
                    );
                    for failure in &report.failures {
                        println!("- {failure}");
                    }
                    if let Some(shadow) = &report.shadow {
                        println!(
                            "MVS would require: {} (currently {}); SemVer projection {} (currently {}).",
                            shadow.projected_identity,
                            shadow.current_identity,
                            shadow.projected_semver,
                            shadow.current_semver
                        );
                    }
                }
                "passed" => println!(
                    "Lint passed: manifest evidence matches current code and contract surfaces."
                ),
                _ => {
                    println!("Lint failed with {} issue(s):", report.failure_count);
                    for failure in &report.failures {
                        println!("- {failure}");
                    }
                }
            }
            if let Some(boundary_debug) = report.boundary_debug.as_ref() {
                println!(
                    "- Boundary debug: {} included, {} excluded candidate declaration(s), {} excluded path(s). Use `--format json` for rule-level decisions.",
                    boundary_debug.included_count,
                    boundary_debug.excluded_count,
                    boundary_debug.excluded_path_count
                );
            }
            render_scan_policy(&report.scan_policy);
            if explain && has_drift {
                render_explain(&report.evidence);
            }
            emit_github_annotations(report);
            Ok(())
        }
        OutputFormat::Json => emit_json(report),
    }
}

fn render_explain(evidence: &LintEvidenceReport) {
    let diff = &evidence.diff;
    let has_feature_drift = !diff.features.added.is_empty() || !diff.features.removed.is_empty();
    let has_protocol_drift = !diff.protocols.added.is_empty() || !diff.protocols.removed.is_empty();
    let has_api_drift = !diff.public_api.is_empty();
    let has_ai_schema_drift = !diff.ai_schema.is_empty();

    println!("\n--- Explanation & Remediation ---");

    if has_feature_drift {
        println!("\n[Feature drift]");
        for tag in &diff.features.added {
            println!("  + added @mvs-feature: {tag}");
        }
        for tag in &diff.features.removed {
            println!("  - removed @mvs-feature: {tag}");
        }
        println!("  → A FEAT increment may be warranted. Run: mvs-manager generate");
    }

    if has_protocol_drift {
        println!("\n[Protocol surface drift]");
        for tag in &diff.protocols.added {
            println!("  + added @mvs-protocol: {tag}");
        }
        for tag in &diff.protocols.removed {
            println!("  - removed @mvs-protocol: {tag}");
        }
        println!("  → A PROT increment is required. Run: mvs-manager generate");
    }

    if has_api_drift {
        println!("\n[Public API signature drift]");
        for item in &diff.public_api.added {
            println!("  + {}  ({})", item.signature, item.file);
        }
        for item in &diff.public_api.removed {
            println!("  - {}  ({})", item.signature, item.file);
        }
        for item in &diff.public_api.changed {
            println!(
                "  ~ {}  ({}) -> {}  ({})",
                item.previous.signature,
                item.previous.file,
                item.current.signature,
                item.current.file
            );
        }
        if diff.public_api.added.is_empty() {
            println!("  → A PROT increment is required. Run: mvs-manager generate");
            println!("  → If this change is intentional, update host_range / extension_range in mvs.json to reflect the new protocol.");
        } else if diff.public_api.removed.is_empty() && diff.public_api.changed.is_empty() {
            println!("  → A FEAT increment is required. Run: mvs-manager generate");
        } else {
            println!("  → FEAT and PROT increments are required. Run: mvs-manager generate");
        }
    }

    if has_ai_schema_drift {
        println!("\n[AI schema drift]");
        for item in &diff.ai_schema.added {
            println!("  + added AI schema entry: {}", item.id);
        }
        for item in &diff.ai_schema.removed {
            println!("  - removed AI schema entry: {}", item.id);
        }
        for item in &diff.ai_schema.changed {
            println!("  ~ changed AI schema entry: {}", item.id);
        }
        if diff.ai_schema.removed.is_empty() && diff.ai_schema.changed.is_empty() {
            println!("  → A FEAT increment is required. Run: mvs-manager generate");
        } else {
            println!("  → A PROT increment is required. Run: mvs-manager generate");
        }
    }

    if !has_feature_drift && !has_protocol_drift && !has_api_drift && !has_ai_schema_drift {
        println!("\nEvidence hashes are stale but inventories match.");
        println!("  → Run: mvs-manager generate  (this will refresh the hashes without changing the version)");
    }

    println!();
}

/// Emit GitHub Actions workflow commands when running inside a GitHub Actions
/// environment (`GITHUB_ACTIONS=true`).  Failures become `::error::` lines
/// that appear as inline annotations on the PR diff.
fn emit_github_annotations(report: &LintReport) {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        return;
    }

    // Shadow mode (`--advisory`) always exits 0, so it needs its own
    // notice/warning split instead of keying off `exit_code`.
    if report.status == "advisory_clean" {
        println!(
            "::notice title=MVS Shadow::Manifest evidence is up to date for {}",
            report.manifest_path
        );
        return;
    }
    if report.status == "advisory_drift" {
        for failure in &report.failures {
            println!("::warning title=MVS Shadow (non-blocking)::{failure}");
        }
        if let Some(shadow) = &report.shadow {
            println!(
                "::warning title=MVS Shadow (non-blocking)::MVS would require {} (currently {}).",
                shadow.projected_identity, shadow.current_identity
            );
        }
        return;
    }

    if report.exit_code == EXIT_SUCCESS {
        println!(
            "::notice title=MVS Lint::Manifest evidence is up to date for {}",
            report.manifest_path
        );
        return;
    }
    for failure in &report.failures {
        // Emit a workflow error annotation.  We don't have a precise file/line
        // for every failure type, so we emit a title-level annotation.
        println!("::error title=MVS Lint::{failure}");
    }
    println!(
        "::error title=MVS Lint::Run `mvs-manager generate` to update evidence hashes, then re-commit."
    );
}

fn render_scan_policy(scan_policy: &crate::mvs::manifest::ScanPolicy) {
    if !scan_policy.public_api_roots.is_empty() {
        println!(
            "- Public API roots: {}",
            scan_policy.public_api_roots.join(", ")
        );
    }
    if !scan_policy.data_contract_roots.is_empty() {
        println!(
            "- Data contract roots: {}",
            scan_policy.data_contract_roots.join(", ")
        );
    }
    if !scan_policy.public_api_includes.is_empty() {
        println!(
            "- Public API includes: {}",
            scan_policy.public_api_includes.join(", ")
        );
    }
    if !scan_policy.ts_export_following.is_default() {
        println!(
            "- TS/JS export following: {}",
            scan_policy.ts_export_following.as_str()
        );
    }
    if !scan_policy.go_export_following.is_default() {
        println!(
            "- Go export following: {}",
            scan_policy.go_export_following.as_str()
        );
    }
    if !scan_policy.rust_export_following.is_default() {
        println!(
            "- Rust export following: {}",
            scan_policy.rust_export_following.as_str()
        );
    }
    if !scan_policy.ruby_export_following.is_default() {
        println!(
            "- Ruby export following: {}",
            scan_policy.ruby_export_following.as_str()
        );
    }
    if !scan_policy.lua_export_following.is_default() {
        println!(
            "- Lua export following: {}",
            scan_policy.lua_export_following.as_str()
        );
    }
    if !scan_policy.python_export_following.is_default() {
        println!(
            "- Python export following: {}",
            scan_policy.python_export_following.as_str()
        );
    }
    if !scan_policy.python_module_roots.is_empty() {
        println!(
            "- Python module roots: {}",
            scan_policy.python_module_roots.join(", ")
        );
    }
    if !scan_policy.rust_workspace_members.is_empty() {
        println!(
            "- Rust workspace members: {}",
            scan_policy.rust_workspace_members.join(", ")
        );
    }
    if !scan_policy.public_api_excludes.is_empty() {
        println!(
            "- Public API excludes: {}",
            scan_policy.public_api_excludes.join(", ")
        );
    }
    if !scan_policy.exclude_paths.is_empty() {
        println!(
            "- Excluded scan paths: {}",
            scan_policy.exclude_paths.join(", ")
        );
    }
}

#[derive(Debug, Serialize)]
struct LintReport {
    command: &'static str,
    status: &'static str,
    exit_code: i32,
    manifest_path: String,
    root: String,
    scan_policy: crate::mvs::manifest::ScanPolicy,
    failure_count: usize,
    failures: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary_debug: Option<BoundaryDebugReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shadow: Option<ShadowSummary>,
    evidence: LintEvidenceReport,
}

/// Present only in `--advisory` (shadow mode) output: what MVS would
/// require right now, without blocking the build.
#[derive(Debug, Serialize)]
struct ShadowSummary {
    current_identity: String,
    current_semver: String,
    would_require_feat: bool,
    would_require_prot: bool,
    projected_identity: String,
    projected_semver: String,
}

#[derive(Debug, Serialize)]
struct LintEvidenceReport {
    feature_hash: String,
    protocol_hash: String,
    public_api_hash: String,
    feature_inventory_count: usize,
    protocol_inventory_count: usize,
    public_api_inventory_count: usize,
    diff: InventoryDiff,
}
