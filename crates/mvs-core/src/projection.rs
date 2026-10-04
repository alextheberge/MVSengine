// SPDX-License-Identifier: AGPL-3.0-only
//! Renders an MVS identity as the version string a given consumer expects.
//!
//! The core projection is `ARCH.FEAT.FIX` (see `docs/SPEC.md` §4), which
//! drops PROT. Plenty of places that want "a SemVer number" also want a
//! prerelease tag, a `v`-prefixed git tag, a PEP 440 string, or a Docker tag
//! that can't contain `+`. This module builds all of those from one
//! [`SemverProjection`], and reports exactly what each target had to drop or
//! rewrite so nothing is lost silently.

use anyhow::{bail, Result};
use serde::Serialize;

use crate::manifest::Identity;

/// Where a projected version will be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Plain SemVer 2.0.0: `1.2.3-rc.1+build`.
    Semver,
    /// Git tag: SemVer with a leading `v`.
    GitTag,
    Npm,
    Cargo,
    /// PEP 440: `1.2.3rc1`, `1.2.3.dev1`, `1.2.3+local.label`.
    Pep440,
    /// Go module version: `v1.2.3-rc.1` (build metadata is ignored by Go).
    GoModule,
    /// Maven / Gradle: `1.2.3-rc.1`; no build metadata.
    Maven,
    /// Docker / OCI tag: SemVer with `+` replaced by `_`.
    Docker,
}

impl Target {
    pub const ALL: [Target; 8] = [
        Target::Semver,
        Target::GitTag,
        Target::Npm,
        Target::Cargo,
        Target::Pep440,
        Target::GoModule,
        Target::Maven,
        Target::Docker,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Target::Semver => "semver",
            Target::GitTag => "git-tag",
            Target::Npm => "npm",
            Target::Cargo => "cargo",
            Target::Pep440 => "pep440",
            Target::GoModule => "go",
            Target::Maven => "maven",
            Target::Docker => "docker",
        }
    }

    pub fn parse_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "semver" => Some(Self::Semver),
            "git-tag" | "git" | "tag" => Some(Self::GitTag),
            "npm" | "node" | "yarn" | "pnpm" => Some(Self::Npm),
            "cargo" | "rust" | "crates" | "crates.io" => Some(Self::Cargo),
            "pep440" | "pip" | "python" | "pypi" => Some(Self::Pep440),
            "go" | "go-modules" | "golang" => Some(Self::GoModule),
            "maven" | "gradle" | "java" => Some(Self::Maven),
            "docker" | "oci" => Some(Self::Docker),
            _ => None,
        }
    }
}

/// What to add on top of the bare `ARCH.FEAT.FIX` core.
#[derive(Debug, Clone, Default)]
pub struct ProjectionOptions {
    /// SemVer prerelease, e.g. `rc.1`. Dot-separated `[0-9A-Za-z-]` identifiers.
    pub prerelease: Option<String>,
    /// Extra build-metadata identifiers, in order.
    pub build: Vec<String>,
    /// Record PROT as `prot.N` build metadata, so it survives in the string.
    pub include_prot: bool,
    /// Record the deployment context label as build metadata.
    pub include_context: bool,
}

/// The target-independent projection; render it with [`SemverProjection::render`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemverProjection {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
    pub build: Vec<String>,
}

/// A rendered version plus a note for everything the target couldn't carry.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Rendered {
    pub target: &'static str,
    pub version: String,
    /// Human-readable notes: dropped build metadata, rewritten prerelease, etc.
    pub notes: Vec<String>,
}

impl SemverProjection {
    pub fn core(&self) -> String {
        Identity::semver_projection(self.major, self.minor, self.patch)
    }

    /// Full SemVer 2.0.0 string.
    pub fn semver(&self) -> String {
        let mut out = self.core();
        if let Some(pre) = &self.prerelease {
            out.push('-');
            out.push_str(pre);
        }
        if !self.build.is_empty() {
            out.push('+');
            out.push_str(&self.build.join("."));
        }
        out
    }

    fn with_prerelease(&self, pre: Option<&str>) -> String {
        match pre {
            Some(pre) => format!("{}-{pre}", self.core()),
            None => self.core(),
        }
    }

    pub fn render(&self, target: Target) -> Result<Rendered> {
        let mut notes = Vec::new();
        let build_note = |target: &str| {
            format!(
                "build metadata `{}` is not representable in {target} and was dropped",
                self.build.join(".")
            )
        };

        let version = match target {
            Target::Semver | Target::Npm | Target::Cargo => self.semver(),
            Target::GitTag => format!("v{}", self.semver()),
            Target::GoModule => {
                if !self.build.is_empty() {
                    notes.push(build_note("a Go module version"));
                }
                if self.major >= 2 {
                    notes.push(format!(
                        "major version {} requires the module path to end in `/v{}`",
                        self.major, self.major
                    ));
                }
                format!("v{}", self.with_prerelease(self.prerelease.as_deref()))
            }
            Target::Maven => {
                if !self.build.is_empty() {
                    notes.push(build_note("a Maven version"));
                }
                self.with_prerelease(self.prerelease.as_deref())
            }
            Target::Docker => {
                let semver = self.semver();
                if semver.contains('+') {
                    notes.push("`+` is not allowed in a Docker tag; replaced with `_`".to_string());
                }
                let tag = semver.replace('+', "_");
                if tag.len() > 128 {
                    bail!("docker tag `{tag}` exceeds the 128-character limit");
                }
                tag
            }
            Target::Pep440 => self.pep440(&mut notes)?,
        };

        Ok(Rendered {
            target: target.as_str(),
            version,
            notes,
        })
    }

    fn pep440(&self, notes: &mut Vec<String>) -> Result<String> {
        let mut out = self.core();
        if let Some(pre) = &self.prerelease {
            let (kind, number) = split_prerelease(pre);
            let number = number.unwrap_or(0);
            let rewritten = match kind.as_str() {
                "alpha" | "a" => format!("a{number}"),
                "beta" | "b" => format!("b{number}"),
                "rc" | "c" | "pre" | "preview" => format!("rc{number}"),
                "dev" => format!(".dev{number}"),
                _ => bail!(
                    "prerelease `{pre}` has no PEP 440 equivalent; use alpha/beta/rc/dev \
                     (optionally followed by `.N`)"
                ),
            };
            if *pre != rewritten {
                notes.push(format!(
                    "prerelease `{pre}` rewritten as `{rewritten}` for PEP 440"
                ));
            }
            out.push_str(&rewritten);
        }
        if !self.build.is_empty() {
            // PEP 440 local version labels: [a-z0-9.], separators normalised to `.`.
            let label = self
                .build
                .iter()
                .map(|part| part.to_ascii_lowercase().replace('-', "."))
                .collect::<Vec<_>>()
                .join(".");
            notes.push(format!(
                "build metadata `{}` carried as the PEP 440 local label `+{label}`; \
                 PyPI rejects uploads with a local label",
                self.build.join(".")
            ));
            out.push('+');
            out.push_str(&label);
        }
        Ok(out)
    }
}

/// Splits `rc.1` / `rc1` / `rc` into (`rc`, Some(1)) / (`rc`, None).
fn split_prerelease(pre: &str) -> (String, Option<u64>) {
    let lowered = pre.to_ascii_lowercase();
    let boundary = lowered
        .find(|c: char| c.is_ascii_digit() || c == '.')
        .unwrap_or(lowered.len());
    let kind = lowered[..boundary].to_string();
    let number = lowered[boundary..]
        .trim_start_matches('.')
        .parse::<u64>()
        .ok();
    (kind, number)
}

/// Builds the projection of `identity`. Fails on invalid SemVer identifiers.
pub fn project(identity: &Identity, options: &ProjectionOptions) -> Result<SemverProjection> {
    if let Some(pre) = &options.prerelease {
        validate_prerelease(pre)?;
    }

    let mut build = Vec::new();
    if options.include_prot {
        build.push(format!("prot.{}", identity.prot));
    }
    if options.include_context {
        build.push(identity.cont.clone());
    }
    build.extend(options.build.iter().cloned());
    for part in &build {
        validate_build_identifier(part)?;
    }

    Ok(SemverProjection {
        major: identity.arch,
        minor: identity.feat,
        patch: identity.fix,
        prerelease: options.prerelease.clone(),
        build,
    })
}

fn is_identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

fn validate_prerelease(pre: &str) -> Result<()> {
    if pre.is_empty() {
        bail!("prerelease must not be empty");
    }
    for part in pre.split('.') {
        if part.is_empty() || !part.chars().all(is_identifier_char) {
            bail!(
                "invalid prerelease `{pre}`: identifiers must be non-empty, dot-separated, \
                 and use only [0-9A-Za-z-]"
            );
        }
        if part.chars().all(|c| c.is_ascii_digit()) && part.len() > 1 && part.starts_with('0') {
            bail!("invalid prerelease `{pre}`: numeric identifier `{part}` has a leading zero");
        }
    }
    Ok(())
}

/// A build-metadata value may itself contain dots (e.g. `sha.abc123`); each
/// dot-separated piece must be a valid identifier.
fn validate_build_identifier(value: &str) -> Result<()> {
    if value.is_empty() {
        bail!("build metadata must not be empty");
    }
    for part in value.split('.') {
        if part.is_empty() || !part.chars().all(is_identifier_char) {
            bail!(
                "invalid build metadata `{value}`: identifiers must be non-empty, \
                 dot-separated, and use only [0-9A-Za-z-]"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        Identity {
            mvs: "1.10.4.4-cli".to_string(),
            arch: 1,
            feat: 10,
            prot: 4,
            fix: 4,
            cont: "cli".to_string(),
        }
    }

    fn render(options: ProjectionOptions, target: Target) -> Rendered {
        project(&identity(), &options)
            .unwrap()
            .render(target)
            .unwrap()
    }

    #[test]
    fn default_projection_drops_prot_and_context() {
        let rendered = render(ProjectionOptions::default(), Target::Semver);
        assert_eq!(rendered.version, "1.10.4");
        assert!(rendered.notes.is_empty());
    }

    #[test]
    fn prot_and_context_become_build_metadata() {
        let options = ProjectionOptions {
            include_prot: true,
            include_context: true,
            ..Default::default()
        };
        assert_eq!(render(options, Target::Semver).version, "1.10.4+prot.4.cli");
    }

    #[test]
    fn git_tag_gets_v_prefix_and_keeps_prerelease() {
        let options = ProjectionOptions {
            prerelease: Some("rc.1".to_string()),
            ..Default::default()
        };
        assert_eq!(render(options, Target::GitTag).version, "v1.10.4-rc.1");
    }

    #[test]
    fn docker_replaces_plus_and_says_so() {
        let options = ProjectionOptions {
            include_prot: true,
            ..Default::default()
        };
        let rendered = render(options, Target::Docker);
        assert_eq!(rendered.version, "1.10.4_prot.4");
        assert_eq!(rendered.notes.len(), 1);
    }

    #[test]
    fn go_and_maven_drop_build_metadata_with_a_note() {
        let options = ProjectionOptions {
            include_prot: true,
            ..Default::default()
        };
        for (target, expected) in [(Target::GoModule, "v1.10.4"), (Target::Maven, "1.10.4")] {
            let rendered = render(options.clone(), target);
            assert_eq!(rendered.version, expected);
            assert!(rendered.notes[0].contains("prot.4"), "{:?}", rendered.notes);
        }
    }

    #[test]
    fn go_flags_the_major_version_path_suffix() {
        let mut id = identity();
        id.arch = 2;
        let rendered = project(&id, &ProjectionOptions::default())
            .unwrap()
            .render(Target::GoModule)
            .unwrap();
        assert_eq!(rendered.version, "v2.10.4");
        assert!(rendered.notes[0].contains("/v2"));
    }

    #[test]
    fn pep440_rewrites_prerelease_forms() {
        for (pre, expected) in [
            ("rc.1", "1.10.4rc1"),
            ("rc1", "1.10.4rc1"),
            ("alpha.2", "1.10.4a2"),
            ("beta", "1.10.4b0"),
            ("dev.3", "1.10.4.dev3"),
        ] {
            let options = ProjectionOptions {
                prerelease: Some(pre.to_string()),
                ..Default::default()
            };
            assert_eq!(render(options, Target::Pep440).version, expected, "{pre}");
        }
    }

    #[test]
    fn pep440_rejects_prerelease_it_cannot_express() {
        let options = ProjectionOptions {
            prerelease: Some("nightly".to_string()),
            ..Default::default()
        };
        let projection = project(&identity(), &options).unwrap();
        assert!(projection.render(Target::Pep440).is_err());
    }

    #[test]
    fn pep440_carries_build_metadata_as_a_local_label() {
        let options = ProjectionOptions {
            include_prot: true,
            include_context: true,
            ..Default::default()
        };
        let rendered = render(options, Target::Pep440);
        assert_eq!(rendered.version, "1.10.4+prot.4.cli");
        assert!(rendered.notes[0].contains("PyPI"));
    }

    #[test]
    fn rejects_invalid_semver_identifiers() {
        for pre in ["", "rc..1", "rc_1", "01"] {
            let options = ProjectionOptions {
                prerelease: Some(pre.to_string()),
                ..Default::default()
            };
            assert!(
                project(&identity(), &options).is_err(),
                "prerelease {pre:?}"
            );
        }
        let options = ProjectionOptions {
            build: vec!["has space".to_string()],
            ..Default::default()
        };
        assert!(project(&identity(), &options).is_err());

        let mut id = identity();
        id.cont = "my_ctx".to_string();
        let options = ProjectionOptions {
            include_context: true,
            ..Default::default()
        };
        assert!(project(&id, &options).is_err());
    }

    #[test]
    fn every_target_name_round_trips() {
        for target in Target::ALL {
            assert_eq!(Target::parse_name(target.as_str()), Some(target));
        }
    }
}
