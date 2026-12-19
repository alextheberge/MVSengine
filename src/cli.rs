// SPDX-License-Identifier: AGPL-3.0-only
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::commands;
use crate::mvs::manifest::{
    GoExportFollowing, LuaExportFollowing, PythonExportFollowing, RubyExportFollowing,
    RustExportFollowing, TsExportFollowing,
};

pub const EXIT_SUCCESS: i32 = 0;
pub const EXIT_INIT_ERROR: i32 = 5;
pub const EXIT_GENERATE_ERROR: i32 = 10;
pub const EXIT_LINT_FAILED: i32 = 20;
pub const EXIT_LINT_ERROR: i32 = 21;
pub const EXIT_VALIDATE_INCOMPATIBLE: i32 = 30;
pub const EXIT_MANIFEST_ERROR: i32 = 40;
pub const EXIT_REPORT_ERROR: i32 = 50;
pub const EXIT_UPDATE_ERROR: i32 = 60;
pub const EXIT_OUTPUT_ERROR: i32 = 70;
pub const EXIT_SYNC_DRIFT: i32 = 80;
pub const EXIT_SYNC_ERROR: i32 = 81;
pub const EXIT_SCHEME_ERROR: i32 = 82;
pub const EXIT_MIGRATE_ERROR: i32 = 83;
pub const EXIT_SUGGEST_ERROR: i32 = 84;
pub const EXIT_RANGE_ERROR: i32 = 85;
pub const EXIT_SEMVER_ERROR: i32 = 86;

#[derive(Debug, Parser)]
#[command(name = "mvs-manager", version, about = "MVS Engine manager CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Init(InitArgs),
    Generate(GenerateArgs),
    Lint(LintArgs),
    Watch(WatchArgs),
    Validate(ValidateArgs),
    ValidateAll(ValidateAllArgs),
    CheckManifest(CheckManifestArgs),
    Check(CheckArgs),
    Constraint(ConstraintArgs),
    Report(ReportArgs),
    Sync(SyncArgs),
    ConvertVersion(ConvertVersionArgs),
    Migrate(MigrateArgs),
    SuggestDecorators(SuggestDecoratorsArgs),
    Range(RangeArgs),
    Semver(SemverArgs),
    Schema(SchemaArgs),
    SelfUpdate(SelfUpdateArgs),
    Doctor(DoctorArgs),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum PythonExportFollowingArg {
    Off,
    RootsOnly,
    Heuristic,
}

impl From<PythonExportFollowingArg> for PythonExportFollowing {
    fn from(value: PythonExportFollowingArg) -> Self {
        match value {
            PythonExportFollowingArg::Off => Self::Off,
            PythonExportFollowingArg::RootsOnly => Self::RootsOnly,
            PythonExportFollowingArg::Heuristic => Self::Heuristic,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum TsExportFollowingArg {
    Off,
    RelativeOnly,
    WorkspaceOnly,
}

impl From<TsExportFollowingArg> for TsExportFollowing {
    fn from(value: TsExportFollowingArg) -> Self {
        match value {
            TsExportFollowingArg::Off => Self::Off,
            TsExportFollowingArg::RelativeOnly => Self::RelativeOnly,
            TsExportFollowingArg::WorkspaceOnly => Self::WorkspaceOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum GoExportFollowingArg {
    Off,
    PackageOnly,
}

impl From<GoExportFollowingArg> for GoExportFollowing {
    fn from(value: GoExportFollowingArg) -> Self {
        match value {
            GoExportFollowingArg::Off => Self::Off,
            GoExportFollowingArg::PackageOnly => Self::PackageOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum RustExportFollowingArg {
    Off,
    PublicModules,
}

impl From<RustExportFollowingArg> for RustExportFollowing {
    fn from(value: RustExportFollowingArg) -> Self {
        match value {
            RustExportFollowingArg::Off => Self::Off,
            RustExportFollowingArg::PublicModules => Self::PublicModules,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum RubyExportFollowingArg {
    Off,
    Heuristic,
}

impl From<RubyExportFollowingArg> for RubyExportFollowing {
    fn from(value: RubyExportFollowingArg) -> Self {
        match value {
            RubyExportFollowingArg::Off => Self::Off,
            RubyExportFollowingArg::Heuristic => Self::Heuristic,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
pub enum LuaExportFollowingArg {
    Off,
    ReturnedRootOnly,
    Heuristic,
}

impl From<LuaExportFollowingArg> for LuaExportFollowing {
    fn from(value: LuaExportFollowingArg) -> Self {
        match value {
            LuaExportFollowingArg::Off => Self::Off,
            LuaExportFollowingArg::ReturnedRootOnly => Self::ReturnedRootOnly,
            LuaExportFollowingArg::Heuristic => Self::Heuristic,
        }
    }
}

#[derive(Debug, Clone, Args)]
pub struct InitArgs {
    /// Root directory of the project to initialize.
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    /// Path (relative to --root) where the manifest will be written.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Deployment context label (e.g. "cli", "lib", "plugin").
    #[arg(long)]
    pub context: Option<String>,

    /// Overwrite an existing manifest.
    #[arg(long, default_value_t = false)]
    pub force: bool,

    /// Print the generated manifest without writing it.
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    /// Apply a named scan-policy preset: library, cli, plugin, plugin-host, sdk.
    #[arg(long, value_name = "PRESET")]
    pub preset: Option<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct GenerateArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    #[arg(long)]
    pub context: Option<String>,

    #[arg(long)]
    pub ai_schema: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub arch_break: bool,

    #[arg(long)]
    pub arch_reason: Option<String>,

    /// Attest a protocol break the crawler cannot see.
    #[arg(long, default_value_t = false)]
    pub prot_break: bool,

    #[arg(long)]
    pub prot_reason: Option<String>,

    /// Record the crawled evidence without incrementing an axis.
    #[arg(long, default_value_t = false)]
    pub rebaseline: bool,

    /// Increment the FIX axis for a bugfix / minor release (no FEAT/PROT drift required).
    #[arg(long, default_value_t = false)]
    pub fix: bool,

    /// When no other axes change, automatically increment FIX (useful for release remediation).
    #[arg(long, default_value_t = false)]
    pub auto_fix: bool,

    #[arg(long, default_value_t = false, conflicts_with = "backwards_compatible")]
    pub lock_step: bool,

    #[arg(long, value_name = "N", conflicts_with = "lock_step")]
    pub backwards_compatible: Option<u64>,

    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    #[arg(long = "exclude-path")]
    pub exclude_paths: Vec<PathBuf>,

    #[arg(long = "public-api-root")]
    pub public_api_roots: Vec<PathBuf>,

    #[arg(long = "ts-export-following", value_enum)]
    pub ts_export_following: Option<TsExportFollowingArg>,

    #[arg(long = "go-export-following", value_enum)]
    pub go_export_following: Option<GoExportFollowingArg>,

    #[arg(long = "rust-export-following", value_enum)]
    pub rust_export_following: Option<RustExportFollowingArg>,

    #[arg(long = "ruby-export-following", value_enum)]
    pub ruby_export_following: Option<RubyExportFollowingArg>,

    #[arg(long = "lua-export-following", value_enum)]
    pub lua_export_following: Option<LuaExportFollowingArg>,

    #[arg(long = "python-module-root")]
    pub python_module_roots: Vec<PathBuf>,

    #[arg(long = "rust-workspace-member")]
    pub rust_workspace_members: Vec<PathBuf>,

    #[arg(long = "python-export-following", value_enum)]
    pub python_export_following: Option<PythonExportFollowingArg>,

    #[arg(long = "public-api-include", value_name = "PATTERN")]
    pub public_api_includes: Vec<String>,

    #[arg(long = "public-api-exclude", value_name = "PATTERN")]
    pub public_api_excludes: Vec<String>,

    /// SQL, JSON Schema, protobuf, or OpenAPI file or directory. Repeatable.
    #[arg(long = "data-contract-root")]
    pub data_contract_roots: Vec<PathBuf>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct LintArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    #[arg(long)]
    pub ai_schema: Option<PathBuf>,

    #[arg(long, value_delimiter = ',')]
    pub available_model_capabilities: Vec<String>,

    /// Print per-failure remediation steps and list specific drifted symbols.
    #[arg(long, default_value_t = false)]
    pub explain: bool,

    /// Automatically run `generate` when drift is detected, then re-lint.
    #[arg(long, default_value_t = false)]
    pub remediate: bool,

    /// Pass `--fix` to remediate `generate` runs.
    #[arg(long, default_value_t = false)]
    pub fix: bool,

    /// Pass `--auto-fix` to remediate `generate` runs.
    #[arg(long, default_value_t = false)]
    pub auto_fix: bool,

    /// Shadow mode: run the same drift checks, but always exit 0 and report
    /// what MVS would require instead of failing the build. For trying MVS
    /// alongside an existing release process with nothing at stake.
    #[arg(long, default_value_t = false, conflicts_with = "remediate")]
    pub advisory: bool,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct WatchArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    #[arg(long)]
    pub ai_schema: Option<PathBuf>,

    #[arg(long, value_delimiter = ',')]
    pub available_model_capabilities: Vec<String>,

    /// Print per-failure remediation steps and list specific drifted symbols.
    #[arg(long, default_value_t = false)]
    pub explain: bool,

    /// Automatically run `generate` when drift is detected, then re-lint.
    #[arg(long, default_value_t = false)]
    pub remediate: bool,

    /// Pass `--fix` to remediate `generate` runs.
    #[arg(long, default_value_t = false)]
    pub fix: bool,

    /// Pass `--auto-fix` to remediate `generate` runs.
    #[arg(long, default_value_t = false)]
    pub auto_fix: bool,

    /// Run a single maintenance cycle and exit.
    #[arg(long, default_value_t = false, conflicts_with = "max_runs")]
    pub once: bool,

    /// Maximum number of watch cycles to run before exiting.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    pub max_runs: Option<u64>,

    /// Seconds to wait between watch cycles.
    #[arg(long, default_value_t = 30)]
    pub interval_secs: u64,

    /// Run lint every interval instead of only after detected workspace changes.
    #[arg(long, default_value_t = false)]
    pub run_every_interval: bool,

    /// Exit with a non-zero code if workspace fingerprinting fails instead of warning and running lint.
    #[arg(long, default_value_t = false)]
    pub strict_fingerprint: bool,
}

#[derive(Debug, Clone, Args)]
pub struct ValidateArgs {
    #[arg(long)]
    pub host_manifest: PathBuf,

    #[arg(long)]
    pub extension_manifest: PathBuf,

    #[arg(long)]
    pub context: Option<String>,

    #[arg(long, default_value_t = true)]
    pub allow_shims: bool,

    #[arg(long, value_delimiter = ',')]
    pub host_model_capabilities: Vec<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct ValidateAllArgs {
    /// Directory to recursively search for mvs.json files.
    /// Mutually exclusive with explicit --manifest paths.
    #[arg(long, value_name = "DIR")]
    pub dir: Option<PathBuf>,

    /// Explicit mvs.json paths to validate against each other.
    /// When provided, --dir is ignored.
    #[arg(long = "manifest", value_name = "PATH")]
    pub manifests: Vec<PathBuf>,

    /// Optional deployment context filter.
    #[arg(long)]
    pub context: Option<String>,

    /// Allow legacy shims to satisfy compatibility.
    #[arg(long, default_value_t = true)]
    pub allow_shims: bool,

    /// Only validate pairs that share the same ARCH value.
    #[arg(long, default_value_t = false)]
    pub same_arch_only: bool,

    /// Maximum directory depth when searching for mvs.json files.
    #[arg(long, default_value_t = 6)]
    pub max_depth: usize,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct ReportArgs {
    #[arg(long)]
    pub base_manifest: PathBuf,

    #[arg(long)]
    pub target_manifest: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct SyncArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Verify version files match the manifest projection without writing;
    /// exits non-zero on drift instead of fixing it.
    #[arg(long, default_value_t = false)]
    pub check: bool,

    /// Print what would change without writing any files.
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    /// When `release.version_files` is empty and auto-detected files are
    /// used instead, persist the detected entries back into the manifest.
    #[arg(long, default_value_t = false)]
    pub save_detected: bool,

    /// Optional prerelease suffix appended to the SemVer projection, e.g.
    /// `--suffix rc1` writes `2.1.0-rc1` instead of `2.1.0`.
    #[arg(long)]
    pub suffix: Option<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct ConvertVersionArgs {
    /// The legacy version string to convert, e.g. "1.4.2", "0.3.1", "24.04".
    #[arg(long)]
    pub version: String,

    /// Force a specific scheme instead of auto-detecting one: semver,
    /// zerover, pep440, maven-gradle, dotnet4, go-modules, calver, integer,
    /// debian-rpm, or custom.
    #[arg(long, value_name = "SCHEME")]
    pub scheme: Option<String>,

    /// Regex with named capture groups (e.g. `(?P<arch>\d+)\.(?P<feat>\d+)`),
    /// required when --scheme is "custom".
    #[arg(long, value_name = "PATTERN")]
    pub scheme_regex: Option<String>,

    /// Replace the scheme's default component->axis mapping, e.g.
    /// "major=arch,minor=feat,patch=fix" or "year=arch,month=feat,patch=fix".
    #[arg(long, value_name = "SPEC")]
    pub map: Option<String>,

    /// Deployment context label used to build the full MVS identity string.
    #[arg(long, default_value = "cli")]
    pub context: String,

    /// Override the resolved PROT axis; no legacy scheme encodes API/protocol
    /// compatibility information on its own.
    #[arg(long, value_name = "N")]
    pub prot: Option<u64>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct MigrateArgs {
    #[command(subcommand)]
    pub action: MigrateAction,
}

#[derive(Debug, Clone, Subcommand)]
pub enum MigrateAction {
    /// Inspect version sources, git tag history, and release tooling.
    Detect(MigrateDetectArgs),
    /// Preview the mvs.json a migration would produce, without writing it.
    Plan(MigratePlanArgs),
    /// Replay git tag history through the crawler to find SemVer-honesty violations.
    Backfill(MigrateBackfillArgs),
    /// Write the migrated mvs.json and sync version files; reversible via `rollback`.
    Apply(MigrateApplyArgs),
    /// Undo the last `migrate apply` using its saved snapshot.
    Rollback(MigrateRollbackArgs),
}

#[derive(Debug, Clone, Args)]
pub struct MigrateDetectArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

/// Shared conversion inputs for `migrate plan` and `migrate apply`.
#[derive(Debug, Clone, Args)]
pub struct MigrationConversionArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Deployment context label for the proposed identity.
    #[arg(long, default_value = "cli")]
    pub context: String,

    /// Force a specific scheme instead of auto-detecting one from the
    /// latest git tag / current version file.
    #[arg(long, value_name = "SCHEME")]
    pub scheme: Option<String>,

    #[arg(long, value_name = "PATTERN")]
    pub scheme_regex: Option<String>,

    /// Replace the scheme's default component->axis mapping.
    #[arg(long, value_name = "SPEC")]
    pub map: Option<String>,

    /// Convert from this version instead of the latest git tag or a
    /// detected version file.
    #[arg(long, value_name = "VERSION")]
    pub from_version: Option<String>,

    /// Scan-policy preset: library, cli, plugin, plugin-host, sdk.
    #[arg(long, value_name = "PRESET")]
    pub preset: Option<String>,

    #[arg(long, value_name = "N")]
    pub prot: Option<u64>,

    /// Allow a proposed SemVer projection lower than the latest published
    /// tag (normally rejected to protect registry continuity).
    #[arg(long, default_value_t = false)]
    pub allow_non_monotonic: bool,
}

#[derive(Debug, Clone, Args)]
pub struct MigratePlanArgs {
    #[command(flatten)]
    pub common: MigrationConversionArgs,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct MigrateApplyArgs {
    #[command(flatten)]
    pub common: MigrationConversionArgs,

    /// Overwrite an existing manifest at --manifest.
    #[arg(long, default_value_t = false)]
    pub force: bool,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct MigrateBackfillArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    /// Manifest to read an existing scan_policy from, if present.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Explicit tags to replay, in order. Defaults to the most recent
    /// --limit tags.
    #[arg(long = "tags", value_delimiter = ',')]
    pub tags: Vec<String>,

    #[arg(long, default_value_t = 20)]
    pub limit: usize,

    #[arg(long, value_name = "SCHEME")]
    pub scheme: Option<String>,

    #[arg(long, value_name = "PATTERN")]
    pub scheme_regex: Option<String>,

    #[arg(long, value_name = "SPEC")]
    pub map: Option<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct MigrateRollbackArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct SuggestDecoratorsArgs {
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    /// Manifest to read an existing scan_policy from, if present.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Insert the suggested decorators into source files (idempotent: a
    /// second run finds nothing left to suggest for files it already wrote).
    #[arg(long, default_value_t = false)]
    pub write: bool,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct RangeArgs {
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Explicit lower PROT bound. Requires --max-prot; mutually exclusive
    /// with --host/--extension.
    #[arg(long)]
    pub min_prot: Option<u64>,

    /// Explicit upper PROT bound. Requires --min-prot; mutually exclusive
    /// with --host/--extension.
    #[arg(long)]
    pub max_prot: Option<u64>,

    /// Use the manifest's compatibility.host_range instead of explicit bounds.
    #[arg(long, default_value_t = false)]
    pub host: bool,

    /// Use the manifest's compatibility.extension_range instead of explicit bounds.
    #[arg(long, default_value_t = false)]
    pub extension: bool,

    /// Ecosystem(s) to emit a constraint for: npm, cargo, pip, maven.
    #[arg(long = "for", value_delimiter = ',', required = true)]
    pub for_ecosystems: Vec<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct SemverArgs {
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Target(s) to render for: semver, git-tag, npm, cargo, pep440, go,
    /// maven, docker, or `all`. With a single target and text output, only
    /// the bare version is printed, so it can be used in `$(...)`.
    #[arg(long = "for", value_delimiter = ',', default_value = "semver")]
    pub for_targets: Vec<String>,

    /// SemVer prerelease, e.g. `rc.1`.
    #[arg(long)]
    pub prerelease: Option<String>,

    /// Append `prot.N` as build metadata so PROT survives in the string
    /// (SemVer precedence ignores build metadata).
    #[arg(long, default_value_t = false)]
    pub with_prot: bool,

    /// Append the identity's deployment context label as build metadata.
    #[arg(long, default_value_t = false)]
    pub with_context: bool,

    /// Extra build-metadata identifier, e.g. `sha.abc1234`. Repeatable.
    #[arg(long = "build", value_name = "ID")]
    pub build: Vec<String>,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct CheckArgs {
    /// Consumer manifest that lists `requires`.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Root used to resolve relative requirement paths.
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct CheckManifestArgs {
    /// Path to the manifest file to validate.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    /// Root directory used to resolve relative `public_api_roots` paths.
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct ConstraintArgs {
    /// First manifest (acts as host in the suggested ranges).
    #[arg(long)]
    pub host_manifest: PathBuf,

    /// Second manifest (acts as extension in the suggested ranges).
    #[arg(long)]
    pub extension_manifest: PathBuf,

    /// Allow a looser range: extend N versions beyond the current PROT on each side.
    #[arg(long, value_name = "N", default_value_t = 0)]
    pub lookahead: u64,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct SchemaArgs {
    /// Write the schema to a file instead of stdout.
    #[arg(long, value_name = "PATH")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Clone, Args)]
pub struct SelfUpdateArgs {
    /// Report the latest stable release, or `--release`, without installing it.
    #[arg(long, default_value_t = false, conflicts_with = "dry_run")]
    pub check: bool,

    /// Install this release instead of the latest stable tag (`2.6.2` or `v2.6.2`).
    #[arg(long, value_name = "VERSION", conflicts_with = "rollback")]
    pub release: Option<String>,

    /// Restore the binary kept by the last successful update. Run it again to undo that restore.
    #[arg(long, default_value_t = false, conflicts_with_all = ["check", "dry_run"])]
    pub rollback: bool,

    /// Show the install plan. Does not download an archive or replace the binary.
    #[arg(long, default_value_t = false)]
    pub dry_run: bool,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

#[derive(Debug, Clone, Args)]
pub struct DoctorArgs {
    /// Project root (used to resolve default manifest path for the report).
    #[arg(long, default_value = ".")]
    pub root: PathBuf,

    /// Manifest path relative to --root.
    #[arg(long, default_value = "mvs.json")]
    pub manifest: PathBuf,

    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
}

pub fn run() -> i32 {
    let cli = Cli::parse();

    match cli.command {
        Command::Init(args) => run_with_update_notification(commands::init::run(args)),
        Command::Generate(args) => run_with_update_notification(commands::generator::run(args)),
        Command::Lint(args) => run_with_update_notification(commands::linter::run(args)),
        Command::Watch(args) => commands::watch::run(args),
        Command::Validate(args) => run_with_update_notification(commands::reader::run(args)),
        Command::ValidateAll(args) => {
            run_with_update_notification(commands::validate_all::run(args))
        }
        Command::CheckManifest(args) => {
            run_with_update_notification(commands::check_manifest::run(args))
        }
        Command::Check(args) => run_with_update_notification(commands::check::run(args)),
        Command::Constraint(args) => run_with_update_notification(commands::constraint::run(args)),
        Command::Report(args) => run_with_update_notification(commands::report::run(args)),
        Command::Sync(args) => run_with_update_notification(commands::sync::run(args)),
        Command::ConvertVersion(args) => {
            run_with_update_notification(commands::convert_version::run(args))
        }
        Command::Migrate(args) => run_with_update_notification(commands::migrate::run(args)),
        Command::SuggestDecorators(args) => {
            run_with_update_notification(commands::suggest_decorators::run(args))
        }
        Command::Range(args) => run_with_update_notification(commands::range::run(args)),
        Command::Semver(args) => run_with_update_notification(commands::semver::run(args)),
        Command::Schema(args) => commands::schema::run(args),
        Command::SelfUpdate(args) => commands::self_update::run(args),
        Command::Doctor(args) => commands::doctor::run(args),
    }
}

fn run_with_update_notification(exit_code: i32) -> i32 {
    if exit_code == EXIT_SUCCESS {
        crate::update::maybe_notify_new_version();
    }
    exit_code
}
