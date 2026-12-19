// SPDX-License-Identifier: AGPL-3.0-only
use serde::Serialize;

use crate::cli::{OutputFormat, SelfUpdateArgs, EXIT_SUCCESS, EXIT_UPDATE_ERROR};
use crate::commands::output::{emit_error, emit_json, CommandFailure};
use crate::update::{self, ApplyResult, CheckStatus, ReleaseDirection};

/// @mvs-feature("manager_self_update")
/// @mvs-protocol("cli_self_update_command")
pub fn run(args: SelfUpdateArgs) -> i32 {
    match try_run(&args) {
        Ok(report) => match render_report(&report, args.format) {
            Ok(()) => report.exit_code,
            Err(error) => emit_error("self-update", args.format, error.exit_code, &error.message),
        },
        Err(error) => emit_error("self-update", args.format, error.exit_code, &error.message),
    }
}

fn try_run(args: &SelfUpdateArgs) -> Result<SelfUpdateReport, CommandFailure> {
    let current_version = update::current_version().to_string();

    if args.rollback {
        return match update::rollback_update() {
            Ok(outcome) => Ok(SelfUpdateReport {
                command: "self-update",
                status: "rolled_back",
                exit_code: EXIT_SUCCESS,
                mode: "rollback",
                current_version: outcome.displaced_version,
                latest_version: outcome.restored_version,
                release_url: None,
                direction: Some("downgrade"),
                rollback_kept: Some(true),
            }),
            Err(error) => Err(CommandFailure::new(
                EXIT_UPDATE_ERROR,
                format!("failed to roll back mvs-manager: {error:#}"),
            )),
        };
    }

    if args.check {
        let checked = if let Some(version) = args.release.as_deref() {
            update::check_explicit(version)
        } else {
            update::check_for_update()
        };
        return match checked {
            Ok(CheckStatus::UpToDate) => Ok(report(
                "up_to_date",
                "check",
                current_version.clone(),
                current_version,
                None,
                Some("same"),
                None,
            )),
            Ok(CheckStatus::UpdateAvailable(release)) => Ok(report(
                "update_available",
                "check",
                current_version,
                release.version,
                Some(release.release_url),
                Some("upgrade"),
                None,
            )),
            Ok(CheckStatus::DowngradeAvailable(release)) => Ok(report(
                "downgrade_available",
                "check",
                current_version,
                release.version,
                Some(release.release_url),
                Some("downgrade"),
                None,
            )),
            Err(error) => Err(CommandFailure::new(
                EXIT_UPDATE_ERROR,
                format!("failed to check for updates: {error:#}"),
            )),
        };
    }

    if args.dry_run {
        return match update::plan_update(args.release.as_deref()) {
            Ok(plan) => {
                let implicit = args.release.is_none();
                let status = match plan.direction {
                    ReleaseDirection::Upgrade => "would_update",
                    ReleaseDirection::Downgrade if !implicit => "would_downgrade",
                    ReleaseDirection::Downgrade | ReleaseDirection::Same => "up_to_date",
                };
                let direction = match plan.direction {
                    ReleaseDirection::Upgrade => "upgrade",
                    ReleaseDirection::Downgrade => "downgrade",
                    ReleaseDirection::Same => "same",
                };
                Ok(report(
                    status,
                    "dry_run",
                    plan.current_version,
                    plan.release.version,
                    Some(plan.release.release_url),
                    Some(direction),
                    None,
                ))
            }
            Err(error) => Err(CommandFailure::new(
                EXIT_UPDATE_ERROR,
                format!("failed to plan update: {error:#}"),
            )),
        };
    }

    match update::apply_update(args.release.as_deref()) {
        Ok(ApplyResult::UpToDate(release)) => {
            let direction = match update::compare_to_current(&release.version) {
                Ok(ReleaseDirection::Downgrade) => "downgrade",
                Ok(ReleaseDirection::Upgrade) => "upgrade",
                _ => "same",
            };
            Ok(report(
                "up_to_date",
                "update",
                current_version,
                release.version,
                Some(release.release_url),
                Some(direction),
                None,
            ))
        }
        Ok(ApplyResult::Applied(applied)) => {
            let (status, direction) = match applied.direction {
                ReleaseDirection::Downgrade => ("downgraded", "downgrade"),
                ReleaseDirection::Upgrade | ReleaseDirection::Same => ("updated", "upgrade"),
            };
            Ok(report(
                status,
                "update",
                applied.previous_version,
                applied.release.version,
                Some(applied.release.release_url),
                Some(direction),
                Some(applied.rollback_kept),
            ))
        }
        Err(error) => Err(CommandFailure::new(
            EXIT_UPDATE_ERROR,
            format!("failed to update mvs-manager: {error:#}"),
        )),
    }
}

fn report(
    status: &'static str,
    mode: &'static str,
    current_version: String,
    latest_version: String,
    release_url: Option<String>,
    direction: Option<&'static str>,
    rollback_kept: Option<bool>,
) -> SelfUpdateReport {
    SelfUpdateReport {
        command: "self-update",
        status,
        exit_code: EXIT_SUCCESS,
        mode,
        current_version,
        latest_version,
        release_url,
        direction,
        rollback_kept,
    }
}

fn render_report(report: &SelfUpdateReport, format: OutputFormat) -> Result<(), CommandFailure> {
    match format {
        OutputFormat::Text => {
            match report.status {
                "up_to_date" => {
                    println!("mvs-manager is up to date (v{}).", report.current_version);
                }
                "update_available" => {
                    println!(
                        "Update available: v{} -> v{}.",
                        report.current_version, report.latest_version
                    );
                    println!("Run `mvs-manager self-update` to install it.");
                }
                "updated" => {
                    println!(
                        "Updated mvs-manager on disk from v{} to v{}. This process is still v{}.",
                        report.current_version, report.latest_version, report.current_version
                    );
                    print_rollback_hint(report.rollback_kept);
                }
                "downgraded" => {
                    println!(
                        "Downgraded mvs-manager on disk from v{} to v{}. This process is still v{}.",
                        report.current_version, report.latest_version, report.current_version
                    );
                    print_rollback_hint(report.rollback_kept);
                }
                "would_update" => {
                    println!(
                        "Would update mvs-manager from v{} to v{}.",
                        report.current_version, report.latest_version
                    );
                    println!(
                        "No files were changed. A successful update runs the staged binary and keeps this one for `mvs-manager self-update --rollback`."
                    );
                }
                "would_downgrade" => {
                    println!(
                        "Would downgrade mvs-manager from v{} to v{}.",
                        report.current_version, report.latest_version
                    );
                    println!("No files were changed.");
                }
                "downgrade_available" => {
                    println!(
                        "Release v{} is older than the current v{}.",
                        report.latest_version, report.current_version
                    );
                    println!(
                        "Run `mvs-manager self-update --release {}` to install it.",
                        report.latest_version
                    );
                }
                "rolled_back" => {
                    println!(
                        "Restored mvs-manager v{} on disk. This process is still v{}.",
                        report.latest_version, report.current_version
                    );
                    println!(
                        "The replaced binary was kept. Run `mvs-manager self-update --rollback` again to return to it."
                    );
                }
                _ => {}
            }

            if report.status == "up_to_date" && report.direction == Some("downgrade") {
                println!(
                    "The latest published release is v{}, which is not newer. Install it explicitly with `mvs-manager self-update --release {}`.",
                    report.latest_version, report.latest_version
                );
            }

            if let Some(release_url) = report.release_url.as_deref() {
                println!("Release: {release_url}");
            }
            Ok(())
        }
        OutputFormat::Json => emit_json(report),
    }
}

fn print_rollback_hint(rollback_kept: Option<bool>) {
    if rollback_kept == Some(true) {
        println!(
            "The previous binary was kept. Restore it with `mvs-manager self-update --rollback`."
        );
    } else if rollback_kept == Some(false) {
        println!("The legacy shell installer was used, so no rollback binary was kept.");
    }
}

#[derive(Debug, Serialize)]
struct SelfUpdateReport {
    command: &'static str,
    status: &'static str,
    exit_code: i32,
    mode: &'static str,
    current_version: String,
    latest_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    direction: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rollback_kept: Option<bool>,
}
