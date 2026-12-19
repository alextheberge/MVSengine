// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::hashing::hash_items;

pub const SCHEMA_V1: &str = "https://mvs.dev/schema/v1";
pub const SCHEMA_V2: &str = "https://mvs.dev/schema/v2";
pub const SCHEMA_V3: &str = "https://mvs.dev/schema/v3";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(rename = "$schema")]
    pub schema: String,

    pub identity: Identity,

    #[serde(default)]
    pub compatibility: Compatibility,

    /// Upstream manifests this project depends on. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<Requirement>,

    #[serde(default)]
    pub capabilities: BTreeMap<String, bool>,

    #[serde(default)]
    pub ai_contract: AiContract,

    #[serde(default)]
    pub environment: Environment,

    #[serde(default, skip_serializing_if = "ScanPolicy::is_empty")]
    pub scan_policy: ScanPolicy,

    #[serde(default, skip_serializing_if = "Release::is_empty")]
    pub release: Release,

    #[serde(default)]
    pub evidence: Evidence,

    #[serde(default)]
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Identity {
    pub mvs: String,
    pub arch: u64,
    pub feat: u64,
    pub prot: u64,
    /// Patch / bugfix release axis. SemVer projection uses `arch.feat.fix`.
    #[serde(default)]
    pub fix: u64,
    pub cont: String,
}

impl Identity {
    /// Canonical identity string: `ARCH.FEAT.PROT.FIX-CONT`.
    pub fn format_mvs(arch: u64, feat: u64, prot: u64, fix: u64, cont: &str) -> String {
        format!("{arch}.{feat}.{prot}.{fix}-{cont}")
    }

    /// Package-manager SemVer projection: `ARCH.FEAT.FIX`.
    pub fn semver_projection(arch: u64, feat: u64, fix: u64) -> String {
        format!("{arch}.{feat}.{fix}")
    }

    pub fn expected_mvs(&self) -> String {
        Self::format_mvs(self.arch, self.feat, self.prot, self.fix, &self.cont)
    }

    pub fn package_semver(&self) -> String {
        Self::semver_projection(self.arch, self.feat, self.fix)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Compatibility {
    #[serde(default)]
    pub host_range: ProtocolRange,

    #[serde(default)]
    pub extension_range: ProtocolRange,

    #[serde(default)]
    pub legacy_shims: Vec<LegacyShim>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, Eq, PartialEq)]
pub struct ProtocolRange {
    pub min_prot: u64,
    pub max_prot: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct LegacyShim {
    pub from_prot: u64,
    pub to_prot: u64,
    pub adapter: String,
}

/// One upstream package whose `mvs.json` this project checks.
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct Requirement {
    pub name: String,
    /// File or directory. A directory is read as `<path>/mvs.json`.
    /// Relative paths resolve from the check root. URLs are rejected.
    pub path: String,
    pub arch: u64,
    pub min_prot: u64,
    /// Inclusive upper bound. Omitted means no upper bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prot: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiContract {
    pub tool_schema_version: u64,
    pub tool_schema_hash: String,
    #[serde(default)]
    pub required_model_capabilities: Vec<String>,
    #[serde(default)]
    pub provided_model_capabilities: Vec<String>,
    pub prompt_contract_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Environment {
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub runtime_constraints: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanPolicy {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_roots: Vec<String>,
    #[serde(default, skip_serializing_if = "TsExportFollowing::is_default")]
    pub ts_export_following: TsExportFollowing,
    #[serde(default, skip_serializing_if = "GoExportFollowing::is_default")]
    pub go_export_following: GoExportFollowing,
    #[serde(default, skip_serializing_if = "RustExportFollowing::is_default")]
    pub rust_export_following: RustExportFollowing,
    #[serde(default, skip_serializing_if = "RubyExportFollowing::is_default")]
    pub ruby_export_following: RubyExportFollowing,
    #[serde(default, skip_serializing_if = "LuaExportFollowing::is_default")]
    pub lua_export_following: LuaExportFollowing,
    #[serde(default, skip_serializing_if = "PythonExportFollowing::is_default")]
    pub python_export_following: PythonExportFollowing,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub python_module_roots: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rust_workspace_members: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_includes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_excludes: Vec<String>,
    /// SQL migrations, JSON Schema, protobuf, and OpenAPI roots hashed as data contracts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_contract_roots: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PythonExportFollowing {
    Off,
    RootsOnly,
    #[default]
    Heuristic,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TsExportFollowing {
    #[default]
    Off,
    RelativeOnly,
    WorkspaceOnly,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum GoExportFollowing {
    #[default]
    Off,
    PackageOnly,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RustExportFollowing {
    #[default]
    Off,
    PublicModules,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RubyExportFollowing {
    Off,
    #[default]
    Heuristic,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LuaExportFollowing {
    Off,
    ReturnedRootOnly,
    #[default]
    Heuristic,
}

/// Declares which on-disk files (`Cargo.toml`, `package.json`, ...) should be
/// kept in lock-step with the MVS identity's SemVer projection via `mvs-manager
/// sync`. Empty by default: `sync` auto-detects well-known files when this
/// list is empty instead of requiring every project to declare it up front.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Release {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version_files: Vec<VersionFileEntry>,
}

impl Release {
    pub fn is_empty(&self) -> bool {
        self.version_files.is_empty()
    }

    pub fn validate(&self) -> Result<()> {
        for entry in &self.version_files {
            if entry.path.trim().is_empty() {
                bail!("release.version_files entries must have a non-empty `path`");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct VersionFileEntry {
    /// Path to the version file, relative to the project root.
    pub path: String,
    pub kind: VersionFileKind,
    #[serde(default, skip_serializing_if = "VersionProjection::is_default")]
    pub projection: VersionProjection,
}

/// The ecosystem-specific shape of a version declaration that `mvs-manager
/// sync` knows how to read and rewrite in place, preserving every other byte
/// of the file's formatting.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum VersionFileKind {
    /// `[package] version = "…"` (or `[workspace.package]`) in `Cargo.toml`.
    CargoToml,
    /// Top-level `"version": "…"` in `package.json`.
    NpmPackageJson,
    /// `[project] version = "…"` (PEP 621) in `pyproject.toml`.
    PyprojectPep621,
    /// `[tool.poetry] version = "…"` in `pyproject.toml`.
    PyprojectPoetry,
    /// Top-level `"version": "…"` in `composer.json`.
    ComposerJson,
    /// Top-level `version: …` in `pubspec.yaml` (a `+build` suffix is preserved).
    PubspecYaml,
    /// Top-level `version=…` in `gradle.properties`.
    GradleProperties,
    /// `version = "…"` (Groovy or Kotlin DSL) in `build.gradle`/`build.gradle.kts`.
    BuildGradle,
    /// The project's own `<version>…</version>` in `pom.xml`, ignoring
    /// `<parent>`, `<dependencies>`, and other nested scopes.
    PomXml,
    /// `<Version>…</Version>` (or `<VersionPrefix>`) in a `.csproj` file.
    Csproj,
    /// `spec.version = "…"` / `s.version = "…"` in a `.gemspec` file.
    GemspecLiteral,
    /// A `VERSION = "…"` constant, typically in a Ruby `version.rb` file.
    RubyVersionConstant,
    /// Top-level `version = "…"` in a LuaRocks `.rockspec` (a trailing
    /// `-N` rockspec revision is preserved).
    LuaRockspec,
    /// A file whose entire trimmed contents are the version string.
    PlainVersionFile,
}

impl VersionFileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            VersionFileKind::CargoToml => "cargo_toml",
            VersionFileKind::NpmPackageJson => "npm_package_json",
            VersionFileKind::PyprojectPep621 => "pyproject_pep621",
            VersionFileKind::PyprojectPoetry => "pyproject_poetry",
            VersionFileKind::ComposerJson => "composer_json",
            VersionFileKind::PubspecYaml => "pubspec_yaml",
            VersionFileKind::GradleProperties => "gradle_properties",
            VersionFileKind::BuildGradle => "build_gradle",
            VersionFileKind::PomXml => "pom_xml",
            VersionFileKind::Csproj => "csproj",
            VersionFileKind::GemspecLiteral => "gemspec_literal",
            VersionFileKind::RubyVersionConstant => "ruby_version_constant",
            VersionFileKind::LuaRockspec => "lua_rockspec",
            VersionFileKind::PlainVersionFile => "plain_version_file",
        }
    }
}

/// Which MVS-derived string gets written into a version file: the SemVer
/// package projection (`arch.feat.fix`), or the full MVS identity string.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum VersionProjection {
    #[default]
    Semver,
    Full,
}

impl VersionProjection {
    pub fn is_default(&self) -> bool {
        matches!(self, VersionProjection::Semver)
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            VersionProjection::Semver => "semver",
            VersionProjection::Full => "full",
        }
    }

    pub fn project(&self, identity: &Identity) -> String {
        match self {
            VersionProjection::Semver => identity.package_semver(),
            VersionProjection::Full => identity.mvs.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Evidence {
    pub feature_hash: String,
    pub protocol_hash: String,
    pub public_api_hash: String,
    #[serde(default)]
    pub feature_inventory: Vec<String>,
    #[serde(default)]
    pub protocol_inventory: Vec<String>,
    #[serde(default)]
    pub public_api_inventory: Vec<PublicApiSnapshot>,
    /// Hash of the scan policy that produced this evidence. Empty on a legacy row.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy_hash: String,
    /// Policy that produced this evidence. Absent until the first generate that records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_policy: Option<ScanPolicy>,
    /// Hash of the data-contract inventory. Empty until the first generate that records roots.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub data_contract_hash: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_contract_inventory: Vec<DataContractSnapshot>,
    /// Named entries parsed from the AI tool schema. Empty until `--ai-schema` records them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_schema_inventory: Vec<AiSchemaSnapshot>,
    /// One list projected from symbols, tags, data contracts, and the AI schema.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surface: Vec<SurfaceEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct AiSchemaSnapshot {
    pub id: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct SurfaceEntry {
    pub kind: String,
    pub id: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct DataContractSnapshot {
    pub path: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub mvs: String,
    pub arch: u64,
    pub feat: u64,
    pub prot: u64,
    #[serde(default)]
    pub fix: u64,
    pub cont: String,
    pub reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "HistoryClassification::is_empty")]
    pub classification: HistoryClassification,
    pub changed_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, Eq, PartialEq)]
pub struct HistoryClassification {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features_added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features_removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocols_added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocols_removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_added: Vec<PublicApiSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_removed: Vec<PublicApiSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub public_api_changed: Vec<PublicApiChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_schema_added: Vec<AiSchemaSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_schema_removed: Vec<AiSchemaSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_schema_changed: Vec<AiSchemaChange>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub rebaseline: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl HistoryClassification {
    pub fn is_empty(&self) -> bool {
        self.features_added.is_empty()
            && self.features_removed.is_empty()
            && self.protocols_added.is_empty()
            && self.protocols_removed.is_empty()
            && self.public_api_added.is_empty()
            && self.public_api_removed.is_empty()
            && self.public_api_changed.is_empty()
            && self.ai_schema_added.is_empty()
            && self.ai_schema_removed.is_empty()
            && self.ai_schema_changed.is_empty()
            && !self.rebaseline
    }

    pub fn from_diff(diff: &InventoryDiff) -> Self {
        Self {
            features_added: diff.features.added.clone(),
            features_removed: diff.features.removed.clone(),
            protocols_added: diff.protocols.added.clone(),
            protocols_removed: diff.protocols.removed.clone(),
            public_api_added: diff.public_api.added.clone(),
            public_api_removed: diff.public_api.removed.clone(),
            public_api_changed: diff.public_api.changed.clone(),
            ai_schema_added: diff.ai_schema.added.clone(),
            ai_schema_removed: diff.ai_schema.removed.clone(),
            ai_schema_changed: diff.ai_schema.changed.clone(),
            rebaseline: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct PublicApiSnapshot {
    pub file: String,
    pub signature: String,
    /// Derived from the signature. Empty on a legacy row; comparison derives it again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub symbol_id: String,
}

#[derive(Debug, Clone, Serialize, Default, Eq, PartialEq)]
pub struct InventoryDiff {
    pub features: StringInventoryDiff,
    pub protocols: StringInventoryDiff,
    pub public_api: PublicApiInventoryDiff,
    #[serde(default, skip_serializing_if = "AiSchemaInventoryDiff::is_empty")]
    pub ai_schema: AiSchemaInventoryDiff,
}

#[derive(Debug, Clone, Serialize, Default, Eq, PartialEq)]
pub struct StringInventoryDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default, Eq, PartialEq)]
pub struct PublicApiInventoryDiff {
    pub added: Vec<PublicApiSnapshot>,
    pub removed: Vec<PublicApiSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<PublicApiChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
pub struct PublicApiChange {
    pub symbol_id: String,
    pub previous: PublicApiSnapshot,
    pub current: PublicApiSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct AiSchemaChange {
    pub id: String,
    pub previous: AiSchemaSnapshot,
    pub current: AiSchemaSnapshot,
}

#[derive(Debug, Clone, Serialize, Default, Eq, PartialEq)]
pub struct AiSchemaInventoryDiff {
    pub added: Vec<AiSchemaSnapshot>,
    pub removed: Vec<AiSchemaSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<AiSchemaChange>,
}

#[derive(Debug, Clone, Serialize, Eq, PartialEq)]
pub struct PublicApiItemFilterDecision {
    pub included: bool,
    pub reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

impl ProtocolRange {
    pub fn contains(&self, prot: u64) -> bool {
        prot >= self.min_prot && prot <= self.max_prot
    }
}

impl Default for AiContract {
    fn default() -> Self {
        Self {
            tool_schema_version: 1,
            tool_schema_hash: String::new(),
            required_model_capabilities: Vec::new(),
            provided_model_capabilities: Vec::new(),
            prompt_contract_id: "default".to_string(),
        }
    }
}

impl Manifest {
    pub fn default_for_context(context: &str) -> Self {
        let mut manifest = Self {
            schema: SCHEMA_V3.to_string(),
            identity: Identity {
                mvs: String::new(),
                arch: 0,
                feat: 0,
                prot: 0,
                fix: 0,
                cont: context.to_string(),
            },
            compatibility: Compatibility::default(),
            requires: Vec::new(),
            capabilities: BTreeMap::new(),
            ai_contract: AiContract::default(),
            environment: Environment::default(),
            scan_policy: ScanPolicy::default(),
            release: Release::default(),
            evidence: Evidence::default(),
            history: Vec::new(),
        };

        manifest.sync_identity_string();
        manifest.compatibility.host_range = ProtocolRange {
            min_prot: manifest.identity.prot,
            max_prot: manifest.identity.prot,
        };
        manifest.compatibility.extension_range = ProtocolRange {
            min_prot: manifest.identity.prot,
            max_prot: manifest.identity.prot,
        };
        manifest.environment.profiles.push(context.to_string());

        manifest
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read manifest: {}", path.display()))?;
        let mut manifest: Self = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse manifest: {}", path.display()))?;
        manifest.migrate_to_v2_if_needed();
        manifest.evidence = manifest.evidence.canonicalized();
        manifest.validate()?;
        Ok(manifest)
    }

    /// Upgrade v1 (`ARCH.FEAT.PROT-CONT`) manifests to v2 (`ARCH.FEAT.PROT.FIX-CONT`).
    ///
    /// When the identity string is three-part, initialize `fix = prot` so SemVer
    /// `arch.feat.fix` preserves the legacy third digit. Schema v2 and v3
    /// manifests are left on their own schema. A v3 file is not rewritten to v2.
    pub fn migrate_to_v2_if_needed(&mut self) {
        let three_part = is_three_part_identity(&self.identity.mvs);
        let legacy_schema = self.schema == SCHEMA_V1 || self.schema.is_empty();
        let history_needs_fix = self
            .history
            .iter()
            .any(|entry| is_three_part_identity(&entry.mvs));

        if !three_part && !legacy_schema && !history_needs_fix {
            return;
        }

        if three_part {
            self.identity.fix = self.identity.prot;
        }

        for entry in &mut self.history {
            if is_three_part_identity(&entry.mvs) {
                entry.fix = entry.prot;
                entry.mvs = Identity::format_mvs(
                    entry.arch,
                    entry.feat,
                    entry.prot,
                    entry.fix,
                    &entry.cont,
                );
            }
        }

        if self.schema != SCHEMA_V3 {
            self.schema = SCHEMA_V2.to_string();
        }
        self.sync_identity_string();
    }

    pub fn load_if_exists(path: &Path, context: &str) -> Result<Self> {
        if path.exists() {
            return Self::load(path);
        }

        Ok(Self::default_for_context(context))
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let formatted =
            serde_json::to_string_pretty(self).context("failed to serialize manifest")?;
        fs::write(path, format!("{formatted}\n"))
            .with_context(|| format!("failed to write manifest: {}", path.display()))
    }

    pub fn sync_identity_string(&mut self) {
        self.identity.mvs = self.identity.expected_mvs();
    }

    pub fn validate(&self) -> Result<()> {
        if self.identity.cont.trim().is_empty() {
            bail!("identity.cont must be non-empty");
        }

        let expected = self.identity.expected_mvs();
        if self.identity.mvs != expected {
            bail!(
                "identity.mvs mismatch: found `{}`, expected `{}`",
                self.identity.mvs,
                expected
            );
        }

        validate_range("compatibility.host_range", &self.compatibility.host_range)?;
        validate_range(
            "compatibility.extension_range",
            &self.compatibility.extension_range,
        )?;
        self.scan_policy.validate()?;
        self.release.validate()?;
        validate_requirements(&self.requires)?;

        Ok(())
    }

    /// Apply axis increments so the published `ARCH.FEAT.FIX` triple moves forward.
    ///
    /// `ARCH`, `FEAT`, and `PROT` only increase. `FIX` becomes 0 when `ARCH` or
    /// `FEAT` increased, because the published major or minor already moved. A
    /// `PROT` increase with neither of those adds 1 to `FIX` and does not zero
    /// `FIX` first. An explicit fix increment applies only when no other
    /// increment was requested.
    pub fn apply_axis_increments(
        &mut self,
        arch_increment: u64,
        feat_increment: u64,
        prot_increment: u64,
        fix_increment: u64,
    ) {
        let publication_reset = arch_increment > 0 || feat_increment > 0;

        self.identity.arch += arch_increment;
        self.identity.feat += feat_increment;
        self.identity.prot += prot_increment;

        if publication_reset {
            self.identity.fix = 0;
        } else if prot_increment > 0 {
            self.identity.fix += 1;
        } else if fix_increment > 0 {
            self.identity.fix += fix_increment;
        }
    }

    pub fn append_history_entry(
        &mut self,
        reasons: Vec<String>,
        classification: HistoryClassification,
    ) {
        if reasons.is_empty() {
            return;
        }

        let entry = HistoryEntry {
            mvs: self.identity.mvs.clone(),
            arch: self.identity.arch,
            feat: self.identity.feat,
            prot: self.identity.prot,
            fix: self.identity.fix,
            cont: self.identity.cont.clone(),
            reasons,
            classification,
            changed_at_unix: current_unix_timestamp(),
        };
        self.history.push(entry);
    }

    pub fn latest_protocol_reason(&self, prot: u64) -> Option<String> {
        self.history.iter().rev().find_map(|entry| {
            if entry.prot != prot {
                return None;
            }

            entry
                .reasons
                .iter()
                .find(|reason| reason.to_ascii_lowercase().contains("protocol"))
                .cloned()
                .or_else(|| entry.reasons.first().cloned())
        })
    }
}

impl ScanPolicy {
    pub fn is_empty(&self) -> bool {
        self.exclude_paths.is_empty()
            && self.public_api_roots.is_empty()
            && self.ts_export_following.is_default()
            && self.go_export_following.is_default()
            && self.rust_export_following.is_default()
            && self.ruby_export_following.is_default()
            && self.lua_export_following.is_default()
            && self.python_export_following.is_default()
            && self.python_module_roots.is_empty()
            && self.rust_workspace_members.is_empty()
            && self.public_api_includes.is_empty()
            && self.public_api_excludes.is_empty()
            && self.data_contract_roots.is_empty()
    }

    pub fn is_excluded(&self, relative_path: &str) -> bool {
        self.exclude_paths
            .iter()
            .any(|pattern| path_matches(relative_path, pattern))
    }

    pub fn matching_excluded_path(&self, relative_path: &str) -> Option<String> {
        most_specific_public_api_root_match(&self.exclude_paths, relative_path)
    }

    pub fn includes_public_api(&self, relative_path: &str) -> bool {
        self.public_api_roots.is_empty()
            || self
                .public_api_roots
                .iter()
                .any(|pattern| path_matches(relative_path, pattern))
    }

    pub fn matching_public_api_root(&self, relative_path: &str) -> Option<String> {
        most_specific_public_api_root_match(&self.public_api_roots, relative_path)
    }

    pub fn includes_public_api_item(&self, relative_path: &str, signature: &str) -> bool {
        self.public_api_item_filter_decision(relative_path, signature)
            .included
    }

    pub fn public_api_item_filter_decision(
        &self,
        relative_path: &str,
        signature: &str,
    ) -> PublicApiItemFilterDecision {
        if let Some(rule) =
            most_specific_public_api_rule_match(&self.public_api_excludes, relative_path, signature)
        {
            return PublicApiItemFilterDecision {
                included: false,
                reason: "excluded_by_rule",
                rule: Some(rule),
            };
        }

        if self.public_api_includes.is_empty() {
            return PublicApiItemFilterDecision {
                included: true,
                reason: "default_allow",
                rule: None,
            };
        }

        if let Some(rule) =
            most_specific_public_api_rule_match(&self.public_api_includes, relative_path, signature)
        {
            return PublicApiItemFilterDecision {
                included: true,
                reason: "included_by_rule",
                rule: Some(rule),
            };
        }

        PublicApiItemFilterDecision {
            included: false,
            reason: "missing_include_match",
            rule: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_policy_paths("scan_policy.exclude_paths", &self.exclude_paths)?;
        validate_policy_paths("scan_policy.public_api_roots", &self.public_api_roots)?;
        validate_policy_paths("scan_policy.python_module_roots", &self.python_module_roots)?;
        validate_policy_paths(
            "scan_policy.rust_workspace_members",
            &self.rust_workspace_members,
        )?;
        validate_policy_patterns("scan_policy.public_api_includes", &self.public_api_includes)?;
        validate_policy_patterns("scan_policy.public_api_excludes", &self.public_api_excludes)?;
        validate_policy_paths("scan_policy.data_contract_roots", &self.data_contract_roots)?;
        if self.python_export_following == PythonExportFollowing::RootsOnly
            && self.python_module_roots.is_empty()
        {
            bail!(
                "scan_policy.python_export_following=roots_only requires scan_policy.python_module_roots"
            );
        }
        Ok(())
    }
}

impl PythonExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Heuristic
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::RootsOnly => "roots_only",
            Self::Heuristic => "heuristic",
        }
    }
}

impl TsExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Off
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::RelativeOnly => "relative_only",
            Self::WorkspaceOnly => "workspace_only",
        }
    }
}

impl GoExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Off
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::PackageOnly => "package_only",
        }
    }
}

impl RustExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Off
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::PublicModules => "public_modules",
        }
    }
}

impl RubyExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Heuristic
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Heuristic => "heuristic",
        }
    }
}

impl LuaExportFollowing {
    pub fn is_default(&self) -> bool {
        *self == Self::Heuristic
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ReturnedRootOnly => "returned_root_only",
            Self::Heuristic => "heuristic",
        }
    }
}

impl Evidence {
    pub fn canonicalized(&self) -> Self {
        let mut evidence = self.clone();
        let (inventory, hash) =
            Self::canonicalize_public_api_inventory(evidence.public_api_inventory);
        evidence.public_api_inventory = inventory;
        if !evidence.public_api_inventory.is_empty() {
            evidence.public_api_hash = hash;
        }
        evidence
    }

    /// Canonicalize crawl/persist public API so generate, lint, and load share one form.
    ///
    /// This is what closes lint/generate drift on Rust `const`/`static` `&str` spacing:
    /// crawl may emit either `:&str` or `: &str`, but both sides compare/persist the spaced form.
    pub fn canonicalize_public_api_inventory(
        inventory: Vec<PublicApiSnapshot>,
    ) -> (Vec<PublicApiSnapshot>, String) {
        let inventory = canonicalize_public_api_inventory(&inventory);
        let hash = hash_public_api_inventory(&inventory);
        (inventory, hash)
    }

    pub fn semantic_diff(
        &self,
        feature_inventory: &[String],
        protocol_inventory: &[String],
        public_api_inventory: &[PublicApiSnapshot],
    ) -> InventoryDiff {
        InventoryDiff {
            features: diff_strings(&self.feature_inventory, feature_inventory),
            protocols: diff_strings(&self.protocol_inventory, protocol_inventory),
            public_api: diff_public_api(&self.public_api_inventory, public_api_inventory),
            ai_schema: AiSchemaInventoryDiff::default(),
        }
    }
}

impl InventoryDiff {
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
            && self.protocols.is_empty()
            && self.public_api.is_empty()
            && self.ai_schema.is_empty()
    }
}

impl AiSchemaInventoryDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn added_ids(&self) -> Vec<String> {
        self.added.iter().map(|item| item.id.clone()).collect()
    }

    pub fn removed_ids(&self) -> Vec<String> {
        self.removed.iter().map(|item| item.id.clone()).collect()
    }

    pub fn changed_ids(&self) -> Vec<String> {
        self.changed.iter().map(|item| item.id.clone()).collect()
    }
}

impl StringInventoryDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

impl PublicApiInventoryDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

fn diff_strings(previous: &[String], current: &[String]) -> StringInventoryDiff {
    let previous_set: BTreeSet<&str> = previous.iter().map(String::as_str).collect();
    let current_set: BTreeSet<&str> = current.iter().map(String::as_str).collect();

    StringInventoryDiff {
        added: current_set
            .difference(&previous_set)
            .map(|item| (*item).to_string())
            .collect(),
        removed: previous_set
            .difference(&current_set)
            .map(|item| (*item).to_string())
            .collect(),
    }
}

fn diff_public_api(
    previous: &[PublicApiSnapshot],
    current: &[PublicApiSnapshot],
) -> PublicApiInventoryDiff {
    let mut previous_groups: BTreeMap<String, Vec<&PublicApiSnapshot>> = BTreeMap::new();
    let mut current_groups: BTreeMap<String, Vec<&PublicApiSnapshot>> = BTreeMap::new();
    for item in previous {
        let (key, _) = symbol_identity(&item.signature);
        previous_groups.entry(key).or_default().push(item);
    }
    for item in current {
        let (key, _) = symbol_identity(&item.signature);
        current_groups.entry(key).or_default().push(item);
    }

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    let keys: BTreeSet<String> = previous_groups
        .keys()
        .chain(current_groups.keys())
        .cloned()
        .collect();
    for key in keys {
        let previous_items = previous_groups.remove(&key).unwrap_or_default();
        let current_items = current_groups.remove(&key).unwrap_or_default();
        if previous_items.is_empty() {
            added.extend(current_items.into_iter().cloned());
            continue;
        }
        if current_items.is_empty() {
            removed.extend(previous_items.into_iter().cloned());
            continue;
        }
        pair_symbol_group(
            &key,
            previous_items,
            current_items,
            &mut added,
            &mut removed,
            &mut changed,
        );
    }

    added.sort();
    removed.sort();
    changed.sort();
    PublicApiInventoryDiff {
        added,
        removed,
        changed,
    }
}

fn pair_symbol_group(
    key: &str,
    previous: Vec<&PublicApiSnapshot>,
    current: Vec<&PublicApiSnapshot>,
    added: &mut Vec<PublicApiSnapshot>,
    removed: &mut Vec<PublicApiSnapshot>,
    changed: &mut Vec<PublicApiChange>,
) {
    let mut previous_by_id: BTreeMap<String, Vec<&PublicApiSnapshot>> = BTreeMap::new();
    let mut current_by_id: BTreeMap<String, Vec<&PublicApiSnapshot>> = BTreeMap::new();
    for item in previous {
        let (_, symbol_id) = symbol_identity(&item.signature);
        previous_by_id.entry(symbol_id).or_default().push(item);
    }
    for item in current {
        let (_, symbol_id) = symbol_identity(&item.signature);
        current_by_id.entry(symbol_id).or_default().push(item);
    }

    let mut previous_unpaired = Vec::new();
    let mut current_unpaired = Vec::new();
    let ids: BTreeSet<String> = previous_by_id
        .keys()
        .chain(current_by_id.keys())
        .cloned()
        .collect();
    for symbol_id in ids {
        let mut previous_items = previous_by_id.remove(&symbol_id).unwrap_or_default();
        let mut current_items = current_by_id.remove(&symbol_id).unwrap_or_default();
        sort_snapshot_refs(&mut previous_items);
        sort_snapshot_refs(&mut current_items);

        let mut current_used = vec![false; current_items.len()];
        let mut previous_left = Vec::new();
        for item in previous_items {
            if let Some(index) = current_items.iter().enumerate().position(|(index, other)| {
                !current_used[index] && other.signature == item.signature
            }) {
                current_used[index] = true;
            } else {
                previous_left.push(item);
            }
        }
        let current_left: Vec<&PublicApiSnapshot> = current_items
            .into_iter()
            .enumerate()
            .filter(|(index, _)| !current_used[*index])
            .map(|(_, item)| item)
            .collect();

        let paired = previous_left.len().min(current_left.len());
        for index in 0..paired {
            changed.push(PublicApiChange {
                symbol_id: symbol_id.clone(),
                previous: previous_left[index].clone(),
                current: current_left[index].clone(),
            });
        }
        previous_unpaired.extend(previous_left.into_iter().skip(paired));
        current_unpaired.extend(current_left.into_iter().skip(paired));
    }

    sort_snapshot_refs(&mut previous_unpaired);
    sort_snapshot_refs(&mut current_unpaired);
    let paired = previous_unpaired.len().min(current_unpaired.len());
    for index in 0..paired {
        changed.push(PublicApiChange {
            symbol_id: key.to_string(),
            previous: previous_unpaired[index].clone(),
            current: current_unpaired[index].clone(),
        });
    }
    removed.extend(previous_unpaired.into_iter().skip(paired).cloned());
    added.extend(current_unpaired.into_iter().skip(paired).cloned());
}

fn sort_snapshot_refs(items: &mut [&PublicApiSnapshot]) {
    items
        .sort_by(|left, right| (&left.file, &left.signature).cmp(&(&right.file, &right.signature)));
}

/// `symbol_key` is `{lang}:{kind} {name}` without parameters or a return type.
/// `symbol_id` appends the parameter list when the signature has one, so overloads differ.
pub(crate) fn symbol_identity(signature: &str) -> (String, String) {
    let signature = signature.trim();
    let Some((language, body)) = signature.split_once(':') else {
        return (signature.to_string(), signature.to_string());
    };
    let Some((kind, rest)) = split_first_token(body.trim()) else {
        let key = format!("{language}:");
        return (key.clone(), key);
    };

    let (kind, rest) = normalize_declaration(kind, rest);
    if is_reexport(kind, rest) {
        let key = signature.to_string();
        return (key.clone(), key);
    }

    let (name, params) = match split_name_and_params(rest) {
        (name, Some(params)) => {
            let name = strip_trailing_generics(name.trim());
            (name.trim().to_string(), Some(params.trim().to_string()))
        }
        (name, None) => (plain_name(name).to_string(), None),
    };
    let key = if name.is_empty() {
        format!("{language}:{kind}")
    } else {
        format!("{language}:{kind} {name}")
    };
    let symbol_id = match params {
        Some(params) => format!("{key}({params})"),
        None => key.clone(),
    };
    (key, symbol_id)
}

fn normalize_declaration<'a>(mut kind: &'a str, mut rest: &'a str) -> (&'a str, &'a str) {
    while let Some((next, remaining)) = split_first_token(rest) {
        if matches!(next, "default" | "async" | "unsafe") {
            rest = remaining;
            continue;
        }
        if kind == "export"
            && matches!(
                next,
                "function" | "class" | "const" | "interface" | "enum" | "type" | "let" | "var"
            )
        {
            kind = next;
            rest = remaining;
            continue;
        }
        if matches!(kind, "fn" | "function" | "impl-fn" | "trait-fn" | "def")
            && matches!(next, "const")
        {
            rest = remaining;
            continue;
        }
        break;
    }
    (kind, rest)
}

fn is_reexport(kind: &str, rest: &str) -> bool {
    let rest = rest.trim_start();
    kind == "from" || rest.starts_with('*') || rest.starts_with('{') || rest.starts_with("from ")
}

fn plain_name(rest: &str) -> &str {
    let token = split_first_token(rest)
        .map(|(token, _)| token)
        .unwrap_or(rest);
    let token = token.split('=').next().unwrap_or(token);
    token.trim().trim_end_matches(':').trim()
}

fn split_name_and_params(rest: &str) -> (&str, Option<&str>) {
    let mut angle = 0i32;
    for (index, character) in rest.char_indices() {
        match character {
            '<' => angle += 1,
            '>' if angle > 0 && !preceded_by_dash(rest, index) => angle -= 1,
            '(' if angle == 0 => {
                let name = &rest[..index];
                let params = take_balanced_parens(&rest[index + character.len_utf8()..]);
                return (name, params);
            }
            _ => {}
        }
    }
    (rest, None)
}

fn take_balanced_parens(after_open: &str) -> Option<&str> {
    let mut depth = 1i32;
    for (index, character) in after_open.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&after_open[..index]);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_trailing_generics(name: &str) -> &str {
    let name = name.trim();
    if !name.ends_with('>') {
        return name;
    }
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let mut depth = 0i32;
    for (position, (index, character)) in chars.iter().enumerate().rev() {
        match character {
            '>' if position == 0 || chars[position - 1].1 != '-' => depth += 1,
            '<' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    return name[..*index].trim_end();
                }
            }
            _ => {}
        }
    }
    name
}

fn preceded_by_dash(text: &str, index: usize) -> bool {
    text.as_bytes().get(index.wrapping_sub(1)) == Some(&b'-')
}

fn split_first_token(input: &str) -> Option<(&str, &str)> {
    let input = input.trim_start();
    if input.is_empty() {
        return None;
    }
    let end = input.find(char::is_whitespace).unwrap_or(input.len());
    Some((&input[..end], input[end..].trim_start()))
}

fn canonicalize_public_api_inventory(inventory: &[PublicApiSnapshot]) -> Vec<PublicApiSnapshot> {
    let mut canonical: Vec<PublicApiSnapshot> = inventory
        .iter()
        .map(|item| {
            let signature = canonicalize_public_api_signature(&item.signature);
            let (_, symbol_id) = symbol_identity(&signature);
            PublicApiSnapshot {
                file: normalize_policy_path(&item.file),
                signature,
                symbol_id,
            }
        })
        .collect();
    canonical.sort();
    canonical.dedup();
    canonical
}

fn hash_public_api_inventory(inventory: &[PublicApiSnapshot]) -> String {
    hash_items(
        inventory
            .iter()
            .map(|item| format!("{}|{}", item.file, item.signature)),
    )
}

fn validate_policy_paths(label: &str, paths: &[String]) -> Result<()> {
    for path in paths {
        if is_absolute_policy_path(path) {
            bail!("{label} entries must be relative paths, found `{path}`");
        }
        let normalized = normalize_policy_path(path);
        if normalized.is_empty() {
            bail!("{label} contains an empty path entry");
        }
    }

    Ok(())
}

/// Cross-platform absolute check for policy paths.
///
/// `Path::is_absolute` treats `/tmp/foo` as relative on Windows, so also reject
/// Unix-style (`/…`) and UNC/root (`\\…`) forms that should never appear in scan policy.
fn is_absolute_policy_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    Path::new(trimmed).is_absolute()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || (trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/'))
}

fn validate_policy_patterns(label: &str, patterns: &[String]) -> Result<()> {
    for pattern in patterns {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            bail!("{label} contains an empty pattern entry");
        }

        if let Some((path_pattern, signature_pattern)) = trimmed.split_once('|') {
            if path_pattern.trim().is_empty() || signature_pattern.trim().is_empty() {
                bail!(
                    "{label} selector patterns must be `relative/path|signature-pattern`, found `{pattern}`"
                );
            }
        }
    }

    Ok(())
}

fn normalize_policy_path(path: &str) -> String {
    let normalized = path.trim().replace('\\', "/");
    let normalized = normalized.trim_start_matches("./").trim_matches('/');
    normalized.to_string()
}

fn path_matches(relative_path: &str, pattern: &str) -> bool {
    let normalized_path = normalize_policy_path(relative_path);
    let normalized_pattern = normalize_policy_path(pattern);

    normalized_path == normalized_pattern
        || normalized_path.starts_with(&(normalized_pattern + "/"))
}

fn public_api_rule_matches(pattern: &str, relative_path: &str, signature: &str) -> bool {
    let trimmed = pattern.trim();
    let normalized_path = normalize_policy_path(relative_path);
    let canonical_signature = canonicalize_public_api_signature(signature);
    if let Some((path_pattern, signature_pattern)) = trimmed.split_once('|') {
        wildcard_matches(&normalize_policy_path(path_pattern), &normalized_path)
            && wildcard_matches(
                &canonicalize_public_api_signature(signature_pattern.trim()),
                &canonical_signature,
            )
    } else {
        wildcard_matches(
            &canonicalize_public_api_signature(trimmed),
            &canonical_signature,
        )
    }
}

fn most_specific_public_api_root_match(patterns: &[String], relative_path: &str) -> Option<String> {
    patterns
        .iter()
        .filter(|pattern| path_matches(relative_path, pattern))
        .max_by_key(|pattern| normalize_policy_path(pattern).len())
        .cloned()
}

fn most_specific_public_api_rule_match(
    patterns: &[String],
    relative_path: &str,
    signature: &str,
) -> Option<String> {
    patterns
        .iter()
        .filter(|pattern| public_api_rule_matches(pattern, relative_path, signature))
        .max_by_key(|pattern| pattern.trim().len())
        .cloned()
}

fn canonicalize_public_api_signature(signature: &str) -> String {
    let mut canonical = signature.trim().to_string();

    if let Some(rest) = canonical.strip_prefix("rust:fn fn ") {
        canonical = format!("rust:fn {rest}");
    } else if let Some(rest) = canonical.strip_prefix("rust:impl-fn ") {
        canonical = format!("rust:impl-fn {}", rest.replacen("::fn ", "::", 1));
    } else if let Some(rest) = canonical.strip_prefix("rust:trait-fn ") {
        canonical = format!("rust:trait-fn {}", rest.replacen("::fn ", "::", 1));
    }

    for (from, to) in [
        ("& mut self", "&mut self"),
        ("& self", "&self"),
        (":&mut", ": &mut"),
        (":&", ": &"),
        ("< ", "<"),
        (" >", ">"),
    ] {
        canonical = canonical.replace(from, to);
    }

    canonical.trim_end_matches(',').to_string()
}

fn wildcard_matches(pattern: &str, candidate: &str) -> bool {
    let pattern = pattern.as_bytes();
    let candidate = candidate.as_bytes();

    let mut pattern_index = 0usize;
    let mut candidate_index = 0usize;
    let mut star_index = None;
    let mut match_index = 0usize;

    while candidate_index < candidate.len() {
        if pattern_index < pattern.len()
            && (pattern[pattern_index] == b'*'
                || pattern[pattern_index] == candidate[candidate_index])
        {
            if pattern[pattern_index] == b'*' {
                star_index = Some(pattern_index);
                match_index = candidate_index;
                pattern_index += 1;
            } else {
                pattern_index += 1;
                candidate_index += 1;
            }
        } else if let Some(star) = star_index {
            pattern_index = star + 1;
            match_index += 1;
            candidate_index = match_index;
        } else {
            return false;
        }
    }

    while pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
        pattern_index += 1;
    }

    pattern_index == pattern.len()
}

fn validate_requirements(requires: &[Requirement]) -> Result<()> {
    for (index, requirement) in requires.iter().enumerate() {
        let label = format!("requires[{index}]");
        if requirement.name.trim().is_empty() {
            bail!("{label}.name must be non-empty");
        }
        if requirement.path.trim().is_empty() {
            bail!("{label}.path must be non-empty");
        }
        let path = requirement.path.trim();
        let lowered = path.to_ascii_lowercase();
        if lowered.starts_with("http://") || lowered.starts_with("https://") {
            bail!("{label}.path must be a local file or directory, not a URL");
        }
        if let Some(max_prot) = requirement.max_prot {
            if max_prot < requirement.min_prot {
                bail!(
                    "{label}.max_prot ({max_prot}) is below min_prot ({})",
                    requirement.min_prot
                );
            }
        }
    }
    Ok(())
}

fn validate_range(label: &str, range: &ProtocolRange) -> Result<()> {
    if range.min_prot > range.max_prot {
        bail!(
            "{} invalid: min_prot ({}) must be <= max_prot ({})",
            label,
            range.min_prot,
            range.max_prot
        );
    }

    Ok(())
}

/// True when `mvs` looks like legacy `ARCH.FEAT.PROT-CONT` (exactly three numeric components).
fn is_three_part_identity(mvs: &str) -> bool {
    let Some((numeric, _)) = mvs.split_once('-') else {
        return false;
    };
    numeric.bytes().filter(|&b| b == b'.').count() == 2
        && numeric
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{
        Evidence, GoExportFollowing, HistoryClassification, LuaExportFollowing, Manifest,
        ProtocolRange, PublicApiSnapshot, PythonExportFollowing, Requirement, RubyExportFollowing,
        RustExportFollowing, ScanPolicy, TsExportFollowing,
    };

    #[test]
    fn default_manifest_has_valid_identity() {
        let manifest = Manifest::default_for_context("cli");
        assert_eq!(manifest.identity.mvs, "0.0.0.0-cli");
        assert_eq!(manifest.schema, super::SCHEMA_V3);
        assert!(manifest.validate().is_ok());
        assert!(manifest.requires.is_empty());
    }

    #[test]
    fn requires_rejects_a_url_and_an_inverted_prot_window() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.requires.push(Requirement {
            name: "upstream".to_string(),
            path: "https://example.invalid/mvs.json".to_string(),
            arch: 1,
            min_prot: 1,
            max_prot: None,
        });
        assert!(manifest.validate().is_err());

        manifest.requires[0].path = "vendor/upstream".to_string();
        manifest.requires[0].max_prot = Some(0);
        assert!(manifest.validate().is_err());

        manifest.requires[0].max_prot = Some(2);
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn migrate_v1_sets_fix_equal_to_prot() {
        let raw = r#"{
          "$schema": "https://mvs.dev/schema/v1",
          "identity": {
            "mvs": "1.10.4-cli",
            "arch": 1,
            "feat": 10,
            "prot": 4,
            "cont": "cli"
          }
        }"#;
        let mut manifest: Manifest = serde_json::from_str(raw).expect("parse");
        manifest.migrate_to_v2_if_needed();
        assert_eq!(manifest.identity.fix, 4);
        assert_eq!(manifest.identity.mvs, "1.10.4.4-cli");
        assert_eq!(manifest.identity.package_semver(), "1.10.4");
        assert_eq!(manifest.schema, super::SCHEMA_V2);
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn apply_axis_increments_fix_only() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.identity.arch = 1;
        manifest.identity.feat = 10;
        manifest.identity.prot = 4;
        manifest.identity.fix = 4;
        manifest.apply_axis_increments(0, 0, 0, 1);
        assert_eq!(manifest.identity.fix, 5);
        assert_eq!(manifest.identity.prot, 4);
    }

    #[test]
    fn apply_axis_increments_prot_only_advances_fix() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.identity.arch = 1;
        manifest.identity.feat = 10;
        manifest.identity.prot = 4;
        manifest.identity.fix = 7;
        manifest.apply_axis_increments(0, 0, 1, 0);
        assert_eq!(manifest.identity.arch, 1);
        assert_eq!(manifest.identity.feat, 10);
        assert_eq!(manifest.identity.prot, 5);
        assert_eq!(manifest.identity.fix, 8);
        assert_eq!(manifest.identity.package_semver(), "1.10.8");
    }

    #[test]
    fn apply_axis_increments_feat_resets_fix() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.identity.arch = 1;
        manifest.identity.feat = 10;
        manifest.identity.prot = 4;
        manifest.identity.fix = 7;
        manifest.apply_axis_increments(0, 1, 0, 0);
        assert_eq!(manifest.identity.feat, 11);
        assert_eq!(manifest.identity.fix, 0);
        assert_eq!(manifest.identity.prot, 4);
    }

    #[test]
    fn apply_axis_increments_arch_keeps_feat_and_prot() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.identity.arch = 1;
        manifest.identity.feat = 10;
        manifest.identity.prot = 4;
        manifest.identity.fix = 7;
        manifest.apply_axis_increments(1, 0, 1, 0);
        assert_eq!(manifest.identity.arch, 2);
        assert_eq!(manifest.identity.feat, 10);
        assert_eq!(manifest.identity.prot, 5);
        assert_eq!(manifest.identity.fix, 0);
        assert_eq!(manifest.identity.package_semver(), "2.10.0");
    }

    #[test]
    fn schema_stamp_leaves_dogfood_identity_unchanged() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.schema = super::SCHEMA_V2.to_string();
        manifest.identity.arch = 2;
        manifest.identity.feat = 6;
        manifest.identity.prot = 6;
        manifest.identity.fix = 1;
        manifest.identity.cont = "cli".to_string();
        manifest.sync_identity_string();
        let before = manifest.identity.clone();

        manifest.apply_axis_increments(0, 0, 0, 0);
        manifest.schema = super::SCHEMA_V3.to_string();

        assert_eq!(manifest.identity.mvs, before.mvs);
        assert_eq!(manifest.identity.arch, before.arch);
        assert_eq!(manifest.identity.feat, before.feat);
        assert_eq!(manifest.identity.prot, before.prot);
        assert_eq!(manifest.identity.fix, before.fix);
        assert_eq!(manifest.identity.cont, before.cont);
        assert_eq!(manifest.identity.mvs, "2.6.6.1-cli");
        assert_eq!(manifest.identity.package_semver(), "2.6.1");
        assert_eq!(manifest.schema, super::SCHEMA_V3);
    }

    #[test]
    fn load_migration_keeps_v2_and_does_not_downgrade_v3() {
        let mut v2 = Manifest::default_for_context("cli");
        v2.schema = super::SCHEMA_V2.to_string();
        v2.identity.arch = 2;
        v2.identity.feat = 6;
        v2.identity.prot = 6;
        v2.identity.fix = 1;
        v2.identity.cont = "cli".to_string();
        v2.sync_identity_string();
        v2.migrate_to_v2_if_needed();
        assert_eq!(v2.schema, super::SCHEMA_V2);
        assert_eq!(v2.identity.mvs, "2.6.6.1-cli");

        let mut v3 = v2.clone();
        v3.schema = super::SCHEMA_V3.to_string();
        v3.migrate_to_v2_if_needed();
        assert_eq!(v3.schema, super::SCHEMA_V3);
        assert_eq!(v3.identity.mvs, "2.6.6.1-cli");
    }

    #[test]
    fn publication_triple_is_strictly_monotonic() {
        let starts = [(0, 0, 0, 0), (1, 10, 4, 7), (2, 6, 6, 1)];
        for (arch, feat, prot, fix) in starts {
            for arch_increment in 0..3 {
                for feat_increment in 0..3 {
                    for prot_increment in 0..3 {
                        for fix_increment in 0..3 {
                            let mut manifest = Manifest::default_for_context("cli");
                            manifest.identity.arch = arch;
                            manifest.identity.feat = feat;
                            manifest.identity.prot = prot;
                            manifest.identity.fix = fix;
                            manifest.sync_identity_string();

                            manifest.apply_axis_increments(
                                arch_increment,
                                feat_increment,
                                prot_increment,
                                fix_increment,
                            );

                            assert_eq!(manifest.identity.arch, arch + arch_increment);
                            assert_eq!(manifest.identity.feat, feat + feat_increment);
                            assert_eq!(manifest.identity.prot, prot + prot_increment);

                            let before = (arch, feat, fix);
                            let after = (
                                manifest.identity.arch,
                                manifest.identity.feat,
                                manifest.identity.fix,
                            );
                            let any_increment = arch_increment > 0
                                || feat_increment > 0
                                || prot_increment > 0
                                || fix_increment > 0;
                            if any_increment {
                                assert!(
                                    semver_triple_is_newer(after, before),
                                    "publication did not advance from {before:?} to {after:?} \
                                     for increments ({arch_increment}, {feat_increment}, {prot_increment}, {fix_increment})"
                                );
                            } else {
                                assert_eq!(after, before);
                            }

                            if arch_increment > 0 || feat_increment > 0 {
                                assert_eq!(manifest.identity.fix, 0);
                            } else if prot_increment > 0 {
                                assert_eq!(manifest.identity.fix, fix + 1);
                            } else {
                                assert_eq!(manifest.identity.fix, fix + fix_increment);
                            }
                        }
                    }
                }
            }
        }
    }

    fn semver_triple_is_newer(after: (u64, u64, u64), before: (u64, u64, u64)) -> bool {
        after.0 > before.0
            || (after.0 == before.0 && after.1 > before.1)
            || (after.0 == before.0 && after.1 == before.1 && after.2 > before.2)
    }

    #[test]
    fn validation_fails_when_identity_string_is_out_of_sync() {
        let mut manifest = Manifest::default_for_context("web");
        manifest.identity.feat = 2;
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn validation_fails_for_invalid_protocol_range() {
        let mut manifest = Manifest::default_for_context("edge");
        manifest.compatibility.host_range = ProtocolRange {
            min_prot: 10,
            max_prot: 2,
        };
        manifest.sync_identity_string();

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn history_entries_can_be_recorded_and_queried() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.identity.prot = 12;
        manifest.sync_identity_string();
        manifest.append_history_entry(
            vec!["Protocol incremented due to Auth Flow break in /src/api/auth.ts.".to_string()],
            HistoryClassification::default(),
        );

        let reason = manifest.latest_protocol_reason(12);
        assert!(reason.is_some());
        assert!(reason.unwrap_or_default().contains("Auth Flow break"));
    }

    #[test]
    fn semantic_diff_reports_added_and_removed_inventory_items() {
        let evidence = Evidence {
            feature_hash: "f".to_string(),
            protocol_hash: "p".to_string(),
            public_api_hash: "a".to_string(),
            feature_inventory: vec!["offline_storage".to_string()],
            protocol_inventory: vec!["cli_generate_command".to_string()],
            public_api_inventory: vec![PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:fn login(user:String)".to_string(),

                symbol_id: String::new(),
            }],
            ..Evidence::default()
        };

        let diff = evidence.semantic_diff(
            &["sync".to_string()],
            &[
                "cli_generate_command".to_string(),
                "cli_lint_command".to_string(),
            ],
            &[PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:fn rotate_token(token:String)".to_string(),

                symbol_id: String::new(),
            }],
        );

        assert_eq!(diff.features.added, vec!["sync".to_string()]);
        assert_eq!(diff.features.removed, vec!["offline_storage".to_string()]);
        assert_eq!(diff.protocols.added, vec!["cli_lint_command".to_string()]);
        assert_eq!(diff.protocols.removed, Vec::<String>::new());
        assert_eq!(diff.public_api.added.len(), 1);
        assert_eq!(diff.public_api.removed.len(), 1);
    }

    #[test]
    fn scan_policy_matches_relative_paths_and_prefixes() {
        let policy = ScanPolicy {
            exclude_paths: vec!["src/generated".to_string()],
            public_api_roots: vec!["src/cli.rs".to_string(), "src/facade".to_string()],
            ts_export_following: TsExportFollowing::Off,
            go_export_following: GoExportFollowing::Off,
            rust_export_following: RustExportFollowing::Off,
            ruby_export_following: RubyExportFollowing::Heuristic,
            lua_export_following: LuaExportFollowing::Heuristic,
            python_export_following: PythonExportFollowing::Heuristic,
            python_module_roots: vec!["src/python".to_string()],
            rust_workspace_members: Vec::new(),
            public_api_includes: Vec::new(),
            public_api_excludes: Vec::new(),
            data_contract_roots: Vec::new(),
        };

        assert!(policy.is_excluded("src/generated/client.rs"));
        assert!(!policy.is_excluded("src/cli.rs"));
        assert!(policy.includes_public_api("src/cli.rs"));
        assert!(policy.includes_public_api("src/facade/mod.rs"));
        assert!(!policy.includes_public_api("src/internal/mod.rs"));
    }

    #[test]
    fn validation_rejects_absolute_scan_policy_paths() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.scan_policy.exclude_paths = vec!["/tmp/generated".to_string()];
        assert!(manifest.validate().is_err());

        manifest.scan_policy.exclude_paths = vec![r"C:\Windows\Temp".to_string()];
        assert!(manifest.validate().is_err());

        manifest.scan_policy.exclude_paths = vec![r"\\?\C:\foo".to_string()];
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn scan_policy_filters_public_api_signatures_by_signature_or_selector() {
        let policy = ScanPolicy {
            exclude_paths: Vec::new(),
            public_api_roots: vec!["src/cli.rs".to_string()],
            ts_export_following: TsExportFollowing::Off,
            go_export_following: GoExportFollowing::Off,
            rust_export_following: RustExportFollowing::Off,
            ruby_export_following: RubyExportFollowing::Heuristic,
            lua_export_following: LuaExportFollowing::Heuristic,
            python_export_following: PythonExportFollowing::Heuristic,
            python_module_roots: Vec::new(),
            rust_workspace_members: Vec::new(),
            public_api_includes: vec![
                "rust:fn *".to_string(),
                "src/cli.rs|rust:enum OutputFormat".to_string(),
            ],
            public_api_excludes: vec!["rust:fn fn internal_*".to_string()],
            data_contract_roots: Vec::new(),
        };

        assert!(policy.includes_public_api_item("src/cli.rs", "rust:fn run() -> i32"));
        assert!(policy.includes_public_api_item("src/cli.rs", "rust:enum OutputFormat"));
        assert!(!policy.includes_public_api_item("src/cli.rs", "rust:fn internal_probe() -> i32"));
        assert!(!policy.includes_public_api_item("src/cli.rs", "rust:struct GenerateArgs"));
        assert!(!policy.includes_public_api_item("src/internal.rs", "rust:enum OutputFormat"));
    }

    #[test]
    fn scan_policy_reports_rule_level_public_api_filter_decisions() {
        let policy = ScanPolicy {
            exclude_paths: Vec::new(),
            public_api_roots: vec!["src".to_string(), "src/cli.rs".to_string()],
            ts_export_following: TsExportFollowing::Off,
            go_export_following: GoExportFollowing::Off,
            rust_export_following: RustExportFollowing::Off,
            ruby_export_following: RubyExportFollowing::Heuristic,
            lua_export_following: LuaExportFollowing::Heuristic,
            python_export_following: PythonExportFollowing::Heuristic,
            python_module_roots: Vec::new(),
            rust_workspace_members: Vec::new(),
            public_api_includes: vec![
                "rust:fn *".to_string(),
                "src/cli.rs|rust:fn run() -> i32".to_string(),
            ],
            public_api_excludes: vec![
                "rust:fn internal_*".to_string(),
                "src/cli.rs|rust:fn run() -> i32".to_string(),
            ],
            data_contract_roots: Vec::new(),
        };

        assert_eq!(
            policy.matching_public_api_root("src/cli.rs"),
            Some("src/cli.rs".to_string())
        );

        let excluded = policy.public_api_item_filter_decision("src/cli.rs", "rust:fn run() -> i32");
        assert!(!excluded.included);
        assert_eq!(excluded.reason, "excluded_by_rule");
        assert_eq!(
            excluded.rule,
            Some("src/cli.rs|rust:fn run() -> i32".to_string())
        );

        let included =
            policy.public_api_item_filter_decision("src/cli.rs", "rust:fn login() -> i32");
        assert!(included.included);
        assert_eq!(included.reason, "included_by_rule");
        assert_eq!(included.rule, Some("rust:fn *".to_string()));

        let missing = policy.public_api_item_filter_decision("src/cli.rs", "rust:struct Command");
        assert!(!missing.included);
        assert_eq!(missing.reason, "missing_include_match");
        assert_eq!(missing.rule, None);
    }

    #[test]
    fn validation_rejects_empty_public_api_selector_patterns() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.scan_policy.public_api_excludes = vec!["src/cli.rs|".to_string()];

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn validation_rejects_roots_only_python_following_without_roots() {
        let mut manifest = Manifest::default_for_context("cli");
        manifest.scan_policy.python_export_following = PythonExportFollowing::RootsOnly;

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn evidence_canonicalization_migrates_legacy_rust_signatures() {
        let evidence = Evidence {
            feature_hash: "f".to_string(),
            protocol_hash: "p".to_string(),
            public_api_hash: "legacy".to_string(),
            feature_inventory: Vec::new(),
            protocol_inventory: Vec::new(),
            public_api_inventory: vec![
                PublicApiSnapshot {
                    file: "./src/cli.rs".to_string(),
                    signature: "rust:fn fn run() -> i32".to_string(),

                    symbol_id: String::new(),
                },
                PublicApiSnapshot {
                    file: "src/lib.rs".to_string(),
                    signature: "rust:impl-fn HostAdapter::fn connect(& self, target:&str) -> bool"
                        .to_string(),

                    symbol_id: String::new(),
                },
                PublicApiSnapshot {
                    file: "src/lib.rs".to_string(),
                    signature: "rust:const DEFAULT_PROFILE_ID:&str".to_string(),

                    symbol_id: String::new(),
                },
            ],
            ..Evidence::default()
        };

        let canonical = evidence.canonicalized();

        assert_eq!(canonical.public_api_inventory[0].file, "src/cli.rs");
        assert_eq!(
            canonical.public_api_inventory[0].signature,
            "rust:fn run() -> i32"
        );
        // Sorted by (file, signature): const before impl-fn under src/lib.rs.
        assert_eq!(
            canonical.public_api_inventory[1].signature,
            "rust:const DEFAULT_PROFILE_ID: &str"
        );
        assert_eq!(
            canonical.public_api_inventory[2].signature,
            "rust:impl-fn HostAdapter::connect(&self, target: &str) -> bool"
        );
        assert_ne!(canonical.public_api_hash, "legacy");
    }

    #[test]
    fn generate_and_lint_share_canonical_const_str_form() {
        // Simulate crawl emitting the compact form that used to be persisted by generate.
        let compact = vec![
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const QUIT_CONFIRM_TITLE:&str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const QUIT_CONFIRM_MESSAGE:&str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const DEFAULT_PROFILE_ID:&str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const DEFAULT_APP_DATA_JSON:&str".to_string(),

                symbol_id: String::new(),
            },
        ];
        let spaced = vec![
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const QUIT_CONFIRM_TITLE: &str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const QUIT_CONFIRM_MESSAGE: &str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const DEFAULT_PROFILE_ID: &str".to_string(),

                symbol_id: String::new(),
            },
            PublicApiSnapshot {
                file: "src/lib.rs".to_string(),
                signature: "rust:const DEFAULT_APP_DATA_JSON: &str".to_string(),

                symbol_id: String::new(),
            },
        ];

        let (from_compact, hash_compact) = Evidence::canonicalize_public_api_inventory(compact);
        let (from_spaced, hash_spaced) = Evidence::canonicalize_public_api_inventory(spaced);

        assert_eq!(from_compact, from_spaced);
        assert_eq!(hash_compact, hash_spaced);
        assert!(from_compact
            .iter()
            .all(|item| item.signature.contains(": &str") && !item.signature.contains(":&str")));
    }

    fn api(file: &str, signature: &str) -> PublicApiSnapshot {
        PublicApiSnapshot {
            file: file.to_string(),
            signature: signature.to_string(),
            symbol_id: String::new(),
        }
    }

    #[test]
    fn symbol_identity_ignores_parameters_return_type_and_generics() {
        let (key, symbol_id) =
            super::symbol_identity("rust:fn call<F: Fn(i32) -> i32>(f: F) -> i32 where F: Clone");
        assert_eq!(key, "rust:fn call");
        assert_eq!(symbol_id, "rust:fn call(f: F)");

        let (key, symbol_id) = super::symbol_identity(
            "ts/js:function login(username: string, password: string): Promise<string>",
        );
        assert_eq!(key, "ts/js:function login");
        assert_eq!(
            symbol_id,
            "ts/js:function login(username: string, password: string)"
        );

        let (key, symbol_id) = super::symbol_identity("rust:const DEFAULT_PROFILE_ID: &str");
        assert_eq!(key, "rust:const DEFAULT_PROFILE_ID");
        assert_eq!(symbol_id, key);

        let (key, symbol_id) = super::symbol_identity(
            "ts/js:export default async function boot(target: string): void",
        );
        assert_eq!(key, "ts/js:function boot");
        assert_eq!(symbol_id, "ts/js:function boot(target: string)");
    }

    #[test]
    fn file_move_and_legacy_rows_do_not_change_the_public_api() {
        let previous = Evidence {
            feature_hash: String::new(),
            protocol_hash: String::new(),
            public_api_hash: String::new(),
            feature_inventory: Vec::new(),
            protocol_inventory: Vec::new(),
            public_api_inventory: vec![api(
                "src/api.ts",
                "ts/js:function login(username: string): string",
            )],
            ..Evidence::default()
        };
        let moved = previous.semantic_diff(
            &[],
            &[],
            &[api(
                "src/session.ts",
                "ts/js:function login(username: string): string",
            )],
        );
        assert!(moved.public_api.is_empty());

        let mut recorded = api(
            "src/session.ts",
            "ts/js:function login(username: string): string",
        );
        recorded.symbol_id = "ts/js:function login(username: string)".to_string();
        let paired = previous.semantic_diff(&[], &[], &[recorded]);
        assert!(paired.public_api.is_empty());
    }

    #[test]
    fn parameter_and_return_changes_are_not_added_and_removed() {
        let previous = Evidence {
            feature_hash: String::new(),
            protocol_hash: String::new(),
            public_api_hash: String::new(),
            feature_inventory: Vec::new(),
            protocol_inventory: Vec::new(),
            public_api_inventory: vec![api(
                "src/api.ts",
                "ts/js:function login(username: string): string",
            )],
            ..Evidence::default()
        };

        let parameters = previous.semantic_diff(
            &[],
            &[],
            &[api(
                "src/api.ts",
                "ts/js:function login(username: string, force: boolean): string",
            )],
        );
        assert!(parameters.public_api.added.is_empty());
        assert!(parameters.public_api.removed.is_empty());
        assert_eq!(parameters.public_api.changed.len(), 1);
        assert_eq!(
            parameters.public_api.changed[0].symbol_id,
            "ts/js:function login"
        );

        let returned = previous.semantic_diff(
            &[],
            &[],
            &[api(
                "src/api.ts",
                "ts/js:function login(username: string): boolean",
            )],
        );
        assert!(returned.public_api.added.is_empty());
        assert!(returned.public_api.removed.is_empty());
        assert_eq!(returned.public_api.changed.len(), 1);
        assert_eq!(
            returned.public_api.changed[0].symbol_id,
            "ts/js:function login(username: string)"
        );
    }

    #[test]
    fn an_added_overload_stays_an_addition() {
        let previous = Evidence {
            feature_hash: String::new(),
            protocol_hash: String::new(),
            public_api_hash: String::new(),
            feature_inventory: Vec::new(),
            protocol_inventory: Vec::new(),
            public_api_inventory: vec![api(
                "src/api.ts",
                "ts/js:function login(user: string): void",
            )],
            ..Evidence::default()
        };
        let diff = previous.semantic_diff(
            &[],
            &[],
            &[
                api("src/api.ts", "ts/js:function login(user: string): void"),
                api(
                    "src/api.ts",
                    "ts/js:function login(user: string, force: boolean): void",
                ),
            ],
        );
        assert!(diff.public_api.removed.is_empty());
        assert!(diff.public_api.changed.is_empty());
        assert_eq!(diff.public_api.added.len(), 1);
    }
}
