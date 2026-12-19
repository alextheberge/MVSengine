// SPDX-License-Identifier: AGPL-3.0-only
//! Consumer checks against an upstream `mvs.json`.
//!
//! The comparison is local. A missing manifest is a failed check, not a
//! skipped dependency. Nothing here fetches a registry.

use std::path::{Path, PathBuf};

use crate::manifest::{Identity, Requirement};

/// Resolve a requirement path against `root`.
///
/// A relative path is joined to `root`. When the result is a directory, the
/// manifest is `<dir>/mvs.json`. URLs are rejected so a check never becomes a
/// network fetch.
pub fn resolve_requirement_manifest(
    root: &Path,
    requirement_path: &str,
) -> Result<PathBuf, String> {
    let trimmed = requirement_path.trim();
    if trimmed.is_empty() {
        return Err("requirement path is empty".to_string());
    }
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        return Err(format!(
            "requirement path `{trimmed}` is a URL; check reads a local manifest"
        ));
    }

    let candidate = {
        let path = Path::new(trimmed);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        }
    };

    if candidate.is_dir() {
        Ok(candidate.join("mvs.json"))
    } else {
        Ok(candidate)
    }
}

/// Reasons the upstream identity fails `requirement`. Empty means it passes.
pub fn requirement_failures(requirement: &Requirement, identity: &Identity) -> Vec<String> {
    let mut failures = Vec::new();
    if identity.arch != requirement.arch {
        failures.push(format!(
            "{} requires ARCH {}, upstream is ARCH {}",
            requirement.name, requirement.arch, identity.arch
        ));
    }
    if identity.prot < requirement.min_prot {
        failures.push(format!(
            "{} requires PROT >= {}, upstream is PROT {}",
            requirement.name, requirement.min_prot, identity.prot
        ));
    }
    if let Some(max_prot) = requirement.max_prot {
        if identity.prot > max_prot {
            failures.push(format!(
                "{} requires PROT <= {}, upstream is PROT {}",
                requirement.name, max_prot, identity.prot
            ));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Identity;

    fn identity(arch: u64, prot: u64) -> Identity {
        Identity {
            mvs: Identity::format_mvs(arch, 0, prot, 0, "lib"),
            arch,
            feat: 0,
            prot,
            fix: 0,
            cont: "lib".to_string(),
        }
    }

    fn requirement(min_prot: u64, max_prot: Option<u64>) -> Requirement {
        Requirement {
            name: "upstream".to_string(),
            path: "vendor/upstream".to_string(),
            arch: 1,
            min_prot,
            max_prot,
        }
    }

    #[test]
    fn prot_below_min_fails() {
        let failures = requirement_failures(&requirement(3, None), &identity(1, 2));
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("PROT >= 3"));
    }

    #[test]
    fn matching_arch_and_open_upper_bound_pass() {
        assert!(requirement_failures(&requirement(2, None), &identity(1, 9)).is_empty());
    }

    #[test]
    fn prot_above_max_fails() {
        let failures = requirement_failures(&requirement(1, Some(2)), &identity(1, 3));
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("PROT <= 2"));
    }

    #[test]
    fn arch_mismatch_fails() {
        let failures = requirement_failures(&requirement(0, None), &identity(2, 0));
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("ARCH 1"));
    }

    #[test]
    fn a_url_is_not_a_local_manifest() {
        let error =
            resolve_requirement_manifest(Path::new("."), "https://example.invalid/mvs.json")
                .expect_err("url");
        assert!(error.contains("URL"));
    }
}
