// SPDX-License-Identifier: AGPL-3.0-only
use std::cmp::Ordering;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const DEFAULT_REPO_OWNER: &str = "alextheberge";
const DEFAULT_REPO_NAME: &str = "MVSengine";
const BIN_NAME: &str = "mvs-manager";
const DEFAULT_CHECK_INTERVAL_SECS: u64 = 60 * 60 * 24;
pub const UPDATE_DISABLE_ENV: &str = "MVS_NO_UPDATE_CHECK";
const UPDATE_FORCE_ENV: &str = "MVS_FORCE_UPDATE_CHECK";
const UPDATE_STATE_FILE_ENV: &str = "MVS_UPDATE_STATE_FILE";
const UPDATE_INTERVAL_ENV: &str = "MVS_UPDATE_CHECK_INTERVAL_SECS";
const UPDATE_LATEST_VERSION_ENV: &str = "MVS_UPDATE_LATEST_VERSION";
const UPDATE_LATEST_URL_ENV: &str = "MVS_UPDATE_LATEST_URL";
pub const UPDATE_GITHUB_TOKEN_ENV: &str = "MVS_GITHUB_TOKEN";
/// When set to `1`/`true`/`yes`/`on`, allows `self-update` from Cargo build dirs, Nix store, etc.
pub const ALLOW_UNSAFE_SELF_UPDATE_ENV: &str = "MVS_ALLOW_UNSAFE_SELF_UPDATE";
/// GitHub `owner/name` for releases and install scripts (same as `install.sh` `MVS_REPO`).
pub const MVS_REPO_ENV: &str = "MVS_REPO";
/// Alias for `MVS_REPO` (forks / private mirrors).
pub const MVS_UPDATE_REPO_ENV: &str = "MVS_UPDATE_REPO";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub release_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseDirection {
    Upgrade,
    Downgrade,
    Same,
}

#[derive(Debug, Clone)]
pub enum CheckStatus {
    UpToDate,
    UpdateAvailable(ReleaseInfo),
    DowngradeAvailable(ReleaseInfo),
}

#[derive(Debug, Clone)]
pub struct UpdatePlan {
    pub direction: ReleaseDirection,
    pub current_version: String,
    pub release: ReleaseInfo,
    pub rollback_available: bool,
}

#[derive(Debug, Clone)]
pub struct AppliedUpdate {
    pub previous_version: String,
    pub release: ReleaseInfo,
    pub direction: ReleaseDirection,
    pub rollback_kept: bool,
}

#[derive(Debug, Clone)]
pub enum ApplyResult {
    UpToDate(ReleaseInfo),
    Applied(AppliedUpdate),
}

#[derive(Debug, Clone)]
pub struct RollbackOutcome {
    pub restored_version: String,
    pub displaced_version: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct UpdateState {
    last_checked_unix: Option<u64>,
    latest_version: Option<String>,
    release_url: Option<String>,
    last_notified_version: Option<String>,
    #[serde(default)]
    rollback: Option<RollbackRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RollbackRecord {
    version: String,
    path: String,
    sha256: String,
    recorded_unix: u64,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Resolved `owner/repo` for GitHub API and install scripts (from `MVS_REPO` / `MVS_UPDATE_REPO` or default).
pub fn repo_slug() -> String {
    env::var(MVS_REPO_ENV)
        .or_else(|_| env::var(MVS_UPDATE_REPO_ENV))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("{DEFAULT_REPO_OWNER}/{DEFAULT_REPO_NAME}"))
}

pub(crate) fn parse_repo_slug(slug: &str) -> Result<(String, String)> {
    let slug = slug.trim();
    let parts: Vec<&str> = slug.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() != 2 {
        bail!(
            "invalid repository slug `{slug}`: expected `owner/name` (set {MVS_REPO_ENV} or {MVS_UPDATE_REPO_ENV})"
        );
    }
    Ok((parts[0].to_string(), parts[1].to_string()))
}

pub fn github_latest_release_api_url() -> Result<String> {
    let (owner, name) = parse_repo_slug(&repo_slug())?;
    Ok(format!(
        "https://api.github.com/repos/{owner}/{name}/releases/latest"
    ))
}

pub fn install_sh_raw_url() -> Result<String> {
    let (owner, name) = parse_repo_slug(&repo_slug())?;
    Ok(format!(
        "https://raw.githubusercontent.com/{owner}/{name}/master/scripts/install.sh"
    ))
}

pub fn install_ps1_raw_url() -> Result<String> {
    let (owner, name) = parse_repo_slug(&repo_slug())?;
    Ok(format!(
        "https://raw.githubusercontent.com/{owner}/{name}/master/scripts/install.ps1"
    ))
}

fn release_url_for(version: &str) -> Result<String> {
    let (owner, name) = parse_repo_slug(&repo_slug())?;
    Ok(format!(
        "https://github.com/{owner}/{name}/releases/tag/v{version}"
    ))
}

pub fn maybe_notify_new_version() {
    if !should_auto_check() {
        return;
    }

    if let Ok(mut state) = load_state() {
        let release = match cached_or_fetch_latest_release(&mut state) {
            Ok(release) => release,
            Err(_) => {
                let _ = save_state(&state);
                return;
            }
        };

        if is_newer_than_current(&release.version).unwrap_or(false)
            && state.last_notified_version.as_deref() != Some(release.version.as_str())
        {
            offer_update(&release);
            if let Ok(reloaded) = load_state() {
                state = reloaded;
            }
            state.last_notified_version = Some(release.version.clone());
        } else if !is_newer_than_current(&release.version).unwrap_or(false) {
            state.last_notified_version = None;
        }

        let _ = save_state(&state);
    }
}

pub fn check_for_update() -> Result<CheckStatus> {
    let mut state = load_state().unwrap_or_default();
    let release = cached_or_fetch_latest_release(&mut state)?;
    save_state(&state)?;

    if is_newer_than_current(&release.version)? {
        Ok(CheckStatus::UpdateAvailable(release))
    } else {
        Ok(CheckStatus::UpToDate)
    }
}

pub fn perform_self_update() -> Result<ReleaseInfo> {
    match apply_update(None)? {
        ApplyResult::UpToDate(release) | ApplyResult::Applied(AppliedUpdate { release, .. }) => {
            Ok(release)
        }
    }
}

/// Resolve `explicit` (`2.6.1` or `v2.6.1`) or the latest stable release, without installing it.
pub fn plan_update(explicit: Option<&str>) -> Result<UpdatePlan> {
    let release = resolve_release(explicit)?;
    Ok(UpdatePlan {
        direction: compare_to_current(&release.version)?,
        current_version: current_version().to_string(),
        release,
        rollback_available: recorded_rollback_version().is_some(),
    })
}

pub fn check_explicit(version: &str) -> Result<CheckStatus> {
    let release = release_from_version_arg(version)?;
    match compare_to_current(&release.version)? {
        ReleaseDirection::Upgrade => Ok(CheckStatus::UpdateAvailable(release)),
        ReleaseDirection::Downgrade => Ok(CheckStatus::DowngradeAvailable(release)),
        ReleaseDirection::Same => Ok(CheckStatus::UpToDate),
    }
}

/// Install the latest stable release, or `explicit` when set.
///
/// An implicit check never installs an older published release. `--release` may.
/// The verified installer stages the archive, requires the extracted binary to
/// start and report the target version, copies the current executable aside, and
/// only then replaces it.
pub fn apply_update(explicit: Option<&str>) -> Result<ApplyResult> {
    let release = resolve_release(explicit)?;
    let direction = compare_to_current(&release.version)?;
    let implicit = explicit.is_none();
    if direction == ReleaseDirection::Same || (implicit && direction == ReleaseDirection::Downgrade)
    {
        remember_release(&release, false)?;
        return Ok(ApplyResult::UpToDate(release));
    }

    ensure_self_update_safe()?;
    if crate::install_release::self_update_install_mode() == "legacy_shell" {
        run_installer(&release.tag)?;
        remember_release(&release, true)?;
        return Ok(ApplyResult::Applied(AppliedUpdate {
            previous_version: current_version().to_string(),
            release,
            direction,
            rollback_kept: false,
        }));
    }

    let _lock = crate::self_update_apply::acquire_update_lock(&lock_file_path()?)?;
    let prepared = crate::install_release::prepare_verified_release(&release.tag)?;
    crate::self_update_apply::smoke_test_binary(&prepared.binary, &prepared.version_label)
        .with_context(|| {
            format!(
                "refusing to install {}: the staged binary failed the startup check",
                release.tag
            )
        })?;

    let dest = current_executable_path()?;
    let backup_path = rollback_binary_path()?;
    let sha = crate::self_update_apply::copy_with_hash(&dest, &backup_path)?;
    let mut state = load_state()?;
    state.rollback = Some(RollbackRecord {
        version: current_version().to_string(),
        path: backup_path.display().to_string(),
        sha256: sha,
        recorded_unix: now_unix(),
    });
    remember_release_in(&mut state, &release);
    save_state(&state)?;
    crate::install_release::replace_executable(&prepared.binary, &dest)?;

    Ok(ApplyResult::Applied(AppliedUpdate {
        previous_version: current_version().to_string(),
        release,
        direction,
        rollback_kept: true,
    }))
}

/// Put back the binary kept by the last successful verified update.
///
/// The file just replaced becomes the new rollback target, so a second call
/// returns to it. The running process keeps the binary it started with.
pub fn rollback_update() -> Result<RollbackOutcome> {
    if crate::install_release::self_update_install_mode() == "legacy_shell" {
        bail!(
            "self-update rollback requires the verified in-process installer. Unset {}.",
            crate::install_release::LEGACY_SHELL_INSTALL_ENV
        );
    }
    ensure_self_update_safe()?;
    let _lock = crate::self_update_apply::acquire_update_lock(&lock_file_path()?)?;
    let mut state = load_state()?;
    let record = state.rollback.clone().context(
        "no previous binary is recorded. A successful self-update keeps one for `mvs-manager self-update --rollback`.",
    )?;
    let backup = PathBuf::from(&record.path);
    if !backup.is_file() {
        bail!(
            "rollback binary is missing at `{}`. Refusing to replace the installed executable.",
            backup.display()
        );
    }
    let actual = crate::self_update_apply::sha256_file(&backup)?;
    if actual != record.sha256 {
        bail!(
            "rollback binary at `{}` failed its checksum. Refusing to restore it.",
            backup.display()
        );
    }
    crate::self_update_apply::smoke_test_binary(&backup, &record.version).with_context(|| {
        format!(
            "refusing to restore {}: the kept binary failed the startup check",
            record.version
        )
    })?;

    let dest = current_executable_path()?;
    let displaced = backup.with_file_name("mvs-manager.displaced");
    let displaced_sha = crate::self_update_apply::copy_with_hash(&dest, &displaced)?;
    crate::install_release::replace_executable(&backup, &dest)?;
    if let Err(error) = crate::install_release::replace_executable(&displaced, &backup) {
        let _ = fs::remove_file(&displaced);
        return Err(error).context(
            "the previous binary was restored, but the replaced build could not be kept for another rollback",
        );
    }
    let _ = fs::remove_file(&displaced);

    let restored_version = record.version;
    state.rollback = Some(RollbackRecord {
        version: current_version().to_string(),
        path: backup.display().to_string(),
        sha256: displaced_sha,
        recorded_unix: now_unix(),
    });
    save_state(&state)?;
    Ok(RollbackOutcome {
        restored_version,
        displaced_version: current_version().to_string(),
    })
}

/// Version recorded for `self-update --rollback`, when that file is still present.
pub fn recorded_rollback_version() -> Option<String> {
    let state = load_state().ok()?;
    let record = state.rollback?;
    PathBuf::from(&record.path)
        .is_file()
        .then_some(record.version)
}

fn resolve_release(explicit: Option<&str>) -> Result<ReleaseInfo> {
    match explicit {
        Some(version) => release_from_version_arg(version),
        None => fetch_latest_release(),
    }
}

pub fn release_from_version_arg(raw: &str) -> Result<ReleaseInfo> {
    let version = raw.trim().trim_start_matches('v').to_string();
    if version.is_empty()
        || version.contains('+')
        || version.contains('/')
        || version.contains('\\')
        || version.contains("..")
    {
        bail!(
            "release version `{raw}` must be a semver tag such as `2.6.2` or `v2.6.2`, without build metadata or a path"
        );
    }
    validate_version(&version)?;
    Ok(ReleaseInfo {
        tag: format!("v{version}"),
        release_url: release_url_for(&version)?,
        version,
    })
}

pub fn compare_to_current(version: &str) -> Result<ReleaseDirection> {
    let target = validate_version(version)?;
    let current = validate_version(current_version())?;
    Ok(match target.cmp(&current) {
        Ordering::Greater => ReleaseDirection::Upgrade,
        Ordering::Less => ReleaseDirection::Downgrade,
        Ordering::Equal => ReleaseDirection::Same,
    })
}

fn remember_release(release: &ReleaseInfo, clear_rollback: bool) -> Result<()> {
    let mut state = load_state()?;
    if clear_rollback {
        state.rollback = None;
    }
    remember_release_in(&mut state, release);
    save_state(&state)
}

fn remember_release_in(state: &mut UpdateState, release: &ReleaseInfo) {
    state.last_checked_unix = Some(now_unix());
    state.latest_version = Some(release.version.clone());
    state.release_url = Some(release.release_url.clone());
    state.last_notified_version = None;
}

fn current_executable_path() -> Result<PathBuf> {
    let exe = env::current_exe().context("failed to resolve current executable path")?;
    match fs::canonicalize(&exe) {
        Ok(path) => Ok(path),
        Err(_) => Ok(exe),
    }
}

fn lock_file_path() -> Result<PathBuf> {
    Ok(state_dir()?.join("update.lock"))
}

fn rollback_binary_path() -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "mvs-manager.exe"
    } else {
        "mvs-manager"
    };
    Ok(state_dir()?.join("rollback").join(name))
}

fn state_dir() -> Result<PathBuf> {
    state_file_path()?
        .parent()
        .map(Path::to_path_buf)
        .context("update state path has no parent directory")
}

/// Whether `self-update` would refuse to run (without `MVS_ALLOW_UNSAFE_SELF_UPDATE`).
/// When `Some`, `self-update` would refuse to replace the binary (unless `MVS_ALLOW_UNSAFE_SELF_UPDATE` is set).
pub fn self_update_block_reason() -> Option<String> {
    if env_flag(ALLOW_UNSAFE_SELF_UPDATE_ENV) {
        return None;
    }
    self_update_unsafe_reason().err()
}

fn self_update_unsafe_reason() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let Some(parent) = exe.parent() else {
        return Err("current executable has no parent directory".to_string());
    };

    let lossy = exe.to_string_lossy();
    let lower = lossy.to_ascii_lowercase();

    if lower.contains("/target/debug/")
        || lower.contains("/target/release/")
        || lower.contains("\\target\\debug\\")
        || lower.contains("\\target\\release\\")
    {
        return Err(format!(
            "refusing self-update: binary appears to be a Cargo build (`{}`). \
Install a release build to e.g. $HOME/.local/bin (see scripts/install.sh) or set {}=1 to override.",
            lossy, ALLOW_UNSAFE_SELF_UPDATE_ENV
        ));
    }

    if lower.contains("/.cargo/") || lower.contains("\\.cargo\\") {
        return Err(format!(
            "refusing self-update: binary is under `.cargo` (`{}`). \
Use `cargo install` refresh or a release install path, or set {}=1.",
            lossy, ALLOW_UNSAFE_SELF_UPDATE_ENV
        ));
    }

    if lower.contains("/nix/store/") {
        return Err(format!(
            "refusing self-update: binary is in the Nix store (`{}`), which is read-only. \
Update via your Nix flake or package, or set {}=1.",
            lossy, ALLOW_UNSAFE_SELF_UPDATE_ENV
        ));
    }

    let probe = parent.join(format!(
        ".mvs-manager-writetest-{}-{}",
        std::process::id(),
        now_unix()
    ));
    match fs::File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
        }
        Err(error) => {
            return Err(format!(
                "refusing self-update: cannot write next to the binary at `{}` ({error}). \
Set MVS_INSTALL_DIR and run the install script, or set {}=1.",
                parent.display(),
                ALLOW_UNSAFE_SELF_UPDATE_ENV
            ));
        }
    }

    Ok(())
}

fn ensure_self_update_safe() -> Result<()> {
    if env_flag(ALLOW_UNSAFE_SELF_UPDATE_ENV) {
        return Ok(());
    }
    if let Err(msg) = self_update_unsafe_reason() {
        bail!("{msg}");
    }
    Ok(())
}

fn offer_update(release: &ReleaseInfo) {
    if can_prompt_for_update() && self_update_block_reason().is_none() {
        eprint!(
            "A new version is available (v{} -> v{}). Would you like to update? [y/N] ",
            current_version(),
            release.version
        );
        let _ = io::stderr().flush();
        let mut line = String::new();
        let accepted = io::stdin().read_line(&mut line).is_ok() && answer_is_yes(&line);
        if !accepted {
            eprintln!();
            return;
        }
        eprintln!("Updating to v{}...", release.version);
        match apply_update(None) {
            Ok(ApplyResult::Applied(applied)) => {
                eprintln!(
                    "Updated on disk to v{}. This process is still v{}.",
                    applied.release.version,
                    current_version()
                );
            }
            Ok(ApplyResult::UpToDate(_)) => {
                eprintln!(
                    "mvs-manager is already up to date (v{}).",
                    current_version()
                );
            }
            Err(error) => {
                eprintln!("Update failed: {error:#}");
            }
        }
        return;
    }

    eprintln!(
        "A new version is available (v{} -> v{}). Would you like to update? Run `mvs-manager self-update`.",
        current_version(),
        release.version
    );
}

fn can_prompt_for_update() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

pub(crate) fn answer_is_yes(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn should_auto_check() -> bool {
    if env_flag(UPDATE_DISABLE_ENV) {
        return false;
    }

    env_flag(UPDATE_FORCE_ENV) || std::io::stderr().is_terminal()
}

fn cached_or_fetch_latest_release(state: &mut UpdateState) -> Result<ReleaseInfo> {
    let now = now_unix();
    let interval = env::var(UPDATE_INTERVAL_ENV)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_CHECK_INTERVAL_SECS);
    let stale = state
        .last_checked_unix
        .map(|checked| now.saturating_sub(checked) >= interval)
        .unwrap_or(true);

    if !stale {
        if let Some(release) = release_from_state(state) {
            return Ok(release);
        }
    }

    match fetch_latest_release() {
        Ok(release) => {
            state.last_checked_unix = Some(now);
            state.latest_version = Some(release.version.clone());
            state.release_url = Some(release.release_url.clone());
            Ok(release)
        }
        Err(error) => release_from_state(state).ok_or(error),
    }
}

fn fetch_latest_release() -> Result<ReleaseInfo> {
    if let Ok(version) = env::var(UPDATE_LATEST_VERSION_ENV) {
        let version = version.trim().trim_start_matches('v').to_string();
        validate_version(&version)?;
        let release_url = env::var(UPDATE_LATEST_URL_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| release_url_for(&version).unwrap_or_default());
        return Ok(ReleaseInfo {
            tag: format!("v{version}"),
            version,
            release_url,
        });
    }

    let payload = fetch_latest_release_payload()?;
    let tag = payload["tag_name"]
        .as_str()
        .context("latest release payload is missing `tag_name`")?
        .trim()
        .to_string();
    let version = tag.trim_start_matches('v').to_string();
    validate_version(&version)?;
    let release_url = payload["html_url"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| release_url_for(&version).unwrap_or_default());

    Ok(ReleaseInfo {
        tag,
        version,
        release_url,
    })
}

fn fetch_latest_release_payload() -> Result<Value> {
    let url = github_latest_release_api_url()?;
    crate::github_http::fetch_github_json(&url)
}

pub(crate) fn github_token() -> Option<String> {
    env::var(UPDATE_GITHUB_TOKEN_ENV)
        .ok()
        .or_else(|| env::var("GITHUB_TOKEN").ok())
        .filter(|value| !value.trim().is_empty())
}

pub fn github_token_configured() -> bool {
    github_token().is_some()
}

fn is_newer_than_current(version: &str) -> Result<bool> {
    let latest = validate_version(version)?;
    let current = validate_version(current_version())?;
    Ok(latest > current)
}

fn validate_version(version: &str) -> Result<Version> {
    Version::parse(version)
        .with_context(|| format!("release version `{version}` is not valid semver"))
}

fn run_installer(tag: &str) -> Result<()> {
    let install_dir = current_install_dir()?;
    if crate::install_release::self_update_install_mode() == "legacy_shell" {
        return run_installer_shell(tag, &install_dir);
    }
    crate::install_release::install_verified_release(tag, &install_dir)
        .context("in-process verified install failed")
}

fn run_installer_shell(tag: &str, install_dir: &Path) -> Result<()> {
    let repo = repo_slug();

    #[cfg(target_os = "windows")]
    {
        let install_dir_esc = escape_powershell_single_quoted(&install_dir.to_string_lossy());
        let tag_esc = escape_powershell_single_quoted(tag);
        let repo_esc = escape_powershell_single_quoted(&repo);
        let script_url = install_ps1_raw_url()?;
        let script_url_esc = escape_powershell_single_quoted(&script_url);
        let script = format!(
            "$env:MVS_REPO = '{repo_esc}'; $env:MVS_VERSION = '{tag_esc}'; $env:MVS_INSTALL_DIR = '{install_dir_esc}'; irm '{script_url_esc}' | iex"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .context("failed to launch PowerShell installer")?;
        if !output.status.success() {
            bail!(
                "installer failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let install_sh_url = install_sh_raw_url()?;
        let output = Command::new("bash")
            .args(["-lc", &format!("curl -fsSL {install_sh_url} | bash")])
            .env(MVS_REPO_ENV, &repo)
            .env("MVS_VERSION", tag)
            .env("MVS_INSTALL_DIR", install_dir)
            .output()
            .context("failed to launch installer shell")?;
        if !output.status.success() {
            bail!(
                "installer failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}

fn current_install_dir() -> Result<PathBuf> {
    let exe = env::current_exe().context("failed to resolve current executable path")?;
    exe.parent()
        .map(PathBuf::from)
        .context("current executable has no parent directory")
}

#[cfg(target_os = "windows")]
fn escape_powershell_single_quoted(value: &str) -> String {
    value.replace('\'', "''")
}

fn release_from_state(state: &UpdateState) -> Option<ReleaseInfo> {
    let version = state.latest_version.as_ref()?.trim().to_string();
    if validate_version(&version).is_err() {
        return None;
    }

    let release_url = state
        .release_url
        .clone()
        .or_else(|| release_url_for(&version).ok())?;
    Some(ReleaseInfo {
        tag: format!("v{version}"),
        version,
        release_url,
    })
}

fn load_state() -> Result<UpdateState> {
    let path = state_file_path()?;
    if !path.exists() {
        return Ok(UpdateState::default());
    }

    let raw = fs::read_to_string(&path)
        .with_context(|| format!("failed to read update state `{}`", path.display()))?;
    serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse update state `{}`", path.display()))
}

fn save_state(state: &UpdateState) -> Result<()> {
    let path = state_file_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create update state directory `{}`",
                parent.display()
            )
        })?;
    }

    let payload = serde_json::to_string_pretty(state)?;
    fs::write(&path, payload)
        .with_context(|| format!("failed to write update state `{}`", path.display()))
}

fn state_file_path() -> Result<PathBuf> {
    if let Ok(path) = env::var(UPDATE_STATE_FILE_ENV) {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }

    default_state_file_path().context("unable to determine update state file path")
}

/// Path used for update-check cache (for diagnostics).
pub fn default_state_file_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        env::var("LOCALAPPDATA")
            .ok()
            .map(PathBuf::from)
            .map(|path| path.join(BIN_NAME).join("update-state.json"))
    }

    #[cfg(target_os = "macos")]
    {
        env::var("HOME").ok().map(PathBuf::from).map(|path| {
            path.join("Library/Caches")
                .join(BIN_NAME)
                .join("update-state.json")
        })
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        env::var("XDG_CACHE_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                env::var("HOME")
                    .ok()
                    .map(PathBuf::from)
                    .map(|path| path.join(".cache"))
            })
            .map(|path| path.join(BIN_NAME).join("update-state.json"))
    }
}

fn env_flag(name: &str) -> bool {
    env::var(name)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Best-effort: first `mvs-manager` on `PATH` (may differ from `current_exe` when multiple installs exist).
pub fn which_mvs_manager() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let output = Command::new("where").arg(BIN_NAME).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().find(|l| !l.trim().is_empty())?;
        let path = PathBuf::from(line.trim());
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let output = Command::new("which").arg(BIN_NAME).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().next()?;
        let path = PathBuf::from(line.trim());
        if path.exists() {
            Some(path)
        } else {
            None
        }
    }
}

/// True if `which mvs-manager` resolves to the same file as `current_exe` (when both exist).
pub fn path_matches_primary_install() -> bool {
    match (env::current_exe().ok(), which_mvs_manager()) {
        (Some(a), Some(b)) => same_file(&a, &b),
        _ => false,
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_prompt_accepts_yes_and_rejects_anything_else() {
        assert!(answer_is_yes("y"));
        assert!(answer_is_yes("Y"));
        assert!(answer_is_yes(" yes "));
        assert!(!answer_is_yes(""));
        assert!(!answer_is_yes("n"));
        assert!(!answer_is_yes("no"));
        assert!(!answer_is_yes("yeah"));
    }

    #[test]
    fn release_direction_uses_semver_precedence() {
        assert_eq!(
            compare_to_current("9.9.9").unwrap(),
            ReleaseDirection::Upgrade
        );
        assert_eq!(
            compare_to_current("0.0.1").unwrap(),
            ReleaseDirection::Downgrade
        );
        assert_eq!(
            compare_to_current(current_version()).unwrap(),
            ReleaseDirection::Same
        );
        let current = semver::Version::parse(current_version()).unwrap();
        if current.patch < 10 {
            let later_patch = format!("{}.{}.10", current.major, current.minor);
            assert_eq!(
                compare_to_current(&later_patch).unwrap(),
                ReleaseDirection::Upgrade
            );
        }
    }

    #[test]
    fn release_argument_rejects_path_and_build_metadata() {
        let release = release_from_version_arg("v2.6.2").unwrap();
        assert_eq!(release.tag, "v2.6.2");
        assert_eq!(release.version, "2.6.2");
        assert!(release_from_version_arg("2.6.2+sha").is_err());
        assert!(release_from_version_arg("../2.6.2").is_err());
        assert!(release_from_version_arg("").is_err());
    }

    #[test]
    fn old_update_state_without_rollback_still_loads() {
        let dir = env::temp_dir().join(format!(
            "mvs-update-state-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("update-state.json");
        fs::write(
            &path,
            r#"{"last_checked_unix":1,"latest_version":"1.2.3","release_url":"https://example.test/r","last_notified_version":null}"#,
        )
        .unwrap();
        let previous = env::var(UPDATE_STATE_FILE_ENV).ok();
        env::set_var(UPDATE_STATE_FILE_ENV, &path);
        let state = load_state().unwrap();
        assert!(state.rollback.is_none());
        assert_eq!(state.latest_version.as_deref(), Some("1.2.3"));
        match previous {
            Some(value) => env::set_var(UPDATE_STATE_FILE_ENV, value),
            None => env::remove_var(UPDATE_STATE_FILE_ENV),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_urls_reflect_mvs_repo_env() {
        let prev = env::var(MVS_REPO_ENV).ok();
        env::set_var(MVS_REPO_ENV, "myfork/MVSengine");
        assert!(install_sh_raw_url().unwrap().contains("myfork/MVSengine"));
        assert!(github_latest_release_api_url()
            .unwrap()
            .contains("myfork/MVSengine"));
        match prev {
            Some(v) => env::set_var(MVS_REPO_ENV, v),
            None => env::remove_var(MVS_REPO_ENV),
        }
    }
}
