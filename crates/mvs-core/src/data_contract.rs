// SPDX-License-Identifier: AGPL-3.0-only
//! Data-contract inventory hashed from declared roots.
//!
//! Drift is a lint failure. `ARCH` moves only when the caller attests
//! `--arch-break`. A content hash is not treated as an architecture decision.

use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{bail, Context, Result};

use crate::hashing::{hash_file, hash_items};
use crate::manifest::{DataContractSnapshot, ScanPolicy};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataContractDiff {
    pub added: Vec<DataContractSnapshot>,
    pub removed: Vec<DataContractSnapshot>,
    pub changed: Vec<DataContractChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataContractChange {
    pub path: String,
    pub previous_hash: String,
    pub current_hash: String,
}

impl DataContractDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn names(&self) -> Vec<String> {
        let mut names = Vec::new();
        names.extend(self.added.iter().map(|item| item.path.clone()));
        names.extend(self.removed.iter().map(|item| item.path.clone()));
        names.extend(self.changed.iter().map(|item| item.path.clone()));
        names.sort();
        names.dedup();
        names
    }
}

pub fn crawl_data_contracts(root: &Path, policy: &ScanPolicy) -> Result<Vec<DataContractSnapshot>> {
    let mut snapshots = Vec::new();
    for declared in &policy.data_contract_roots {
        let relative = declared.trim().trim_start_matches("./").trim_matches('/');
        if relative.is_empty() {
            bail!("scan_policy.data_contract_roots contains an empty path");
        }
        let absolute = root.join(relative);
        if !absolute.exists() {
            bail!(
                "data contract root `{}` does not exist at `{}`",
                relative,
                absolute.display()
            );
        }
        collect_files(root, &absolute, policy, &mut snapshots)?;
    }
    snapshots.sort_by(|left, right| left.path.cmp(&right.path));
    snapshots.dedup_by(|left, right| left.path == right.path);
    Ok(snapshots)
}

pub fn hash_data_contracts(inventory: &[DataContractSnapshot]) -> String {
    hash_items(
        inventory
            .iter()
            .map(|item| format!("{}|{}", item.path, item.hash)),
    )
}

pub fn diff_data_contracts(
    previous: &[DataContractSnapshot],
    current: &[DataContractSnapshot],
) -> DataContractDiff {
    let mut diff = DataContractDiff::default();
    let mut previous_by_path = BTreeMap::new();
    for item in previous {
        previous_by_path.insert(item.path.as_str(), item);
    }
    let mut current_by_path = BTreeMap::new();
    for item in current {
        current_by_path.insert(item.path.as_str(), item);
    }

    for (path, current_item) in &current_by_path {
        match previous_by_path.get(path) {
            None => diff.added.push((*current_item).clone()),
            Some(previous_item) if previous_item.hash != current_item.hash => {
                diff.changed.push(DataContractChange {
                    path: (*path).to_string(),
                    previous_hash: previous_item.hash.clone(),
                    current_hash: current_item.hash.clone(),
                });
            }
            Some(_) => {}
        }
    }
    for (path, previous_item) in &previous_by_path {
        if !current_by_path.contains_key(path) {
            diff.removed.push((*previous_item).clone());
        }
    }
    diff.added.sort_by(|left, right| left.path.cmp(&right.path));
    diff.removed
        .sort_by(|left, right| left.path.cmp(&right.path));
    diff.changed
        .sort_by(|left, right| left.path.cmp(&right.path));
    diff
}

/// True when a previously recorded inventory no longer matches the crawl.
pub fn recorded_drift(
    previous: &[DataContractSnapshot],
    previous_hash: &str,
    current: &[DataContractSnapshot],
) -> bool {
    let recorded = !previous.is_empty() || !previous_hash.is_empty();
    recorded && !diff_data_contracts(previous, current).is_empty()
}

fn collect_files(
    root: &Path,
    absolute: &Path,
    policy: &ScanPolicy,
    snapshots: &mut Vec<DataContractSnapshot>,
) -> Result<()> {
    if absolute.is_file() {
        push_file(root, absolute, policy, snapshots)?;
        return Ok(());
    }
    if !absolute.is_dir() {
        bail!(
            "data contract root `{}` is neither a file nor a directory",
            absolute.display()
        );
    }

    let mut stack = vec![absolute.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .with_context(|| format!("failed to read data contract directory {}", dir.display()))?;
        for entry in entries {
            let entry = entry
                .with_context(|| format!("failed to read an entry under {}", dir.display()))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .with_context(|| format!("failed to stat {}", path.display()))?;
            if file_type.is_dir() {
                if skip_dir_name(entry.file_name().to_str()) {
                    continue;
                }
                let relative = relative_path(root, &path);
                if policy.is_excluded(&relative) {
                    continue;
                }
                stack.push(path);
            } else if file_type.is_file() {
                push_file(root, &path, policy, snapshots)?;
            }
        }
    }
    Ok(())
}

fn push_file(
    root: &Path,
    absolute: &Path,
    policy: &ScanPolicy,
    snapshots: &mut Vec<DataContractSnapshot>,
) -> Result<()> {
    let relative = relative_path(root, absolute);
    if policy.is_excluded(&relative) {
        return Ok(());
    }
    let hash = hash_file(absolute)?;
    snapshots.push(DataContractSnapshot {
        path: relative,
        hash,
    });
    Ok(())
}

fn skip_dir_name(name: Option<&str>) -> bool {
    matches!(
        name,
        Some(".git" | "node_modules" | "target" | "dist" | "build" | "vendor")
    )
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("mvs-data-contract-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("mkdir");
        path
    }

    #[test]
    fn crawl_hashes_declared_schema_files() {
        let root = temp_root();
        fs::create_dir_all(root.join("schemas")).expect("mkdir schemas");
        fs::write(root.join("schemas/user.json"), b"{\"type\":\"object\"}\n").expect("write");
        let policy = ScanPolicy {
            data_contract_roots: vec!["schemas".to_string()],
            ..ScanPolicy::default()
        };
        let inventory = crawl_data_contracts(&root, &policy).expect("crawl");
        assert_eq!(inventory.len(), 1);
        assert_eq!(inventory[0].path, "schemas/user.json");
        assert!(!inventory[0].hash.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn editing_a_schema_is_a_recorded_drift() {
        let previous = vec![DataContractSnapshot {
            path: "schemas/user.json".to_string(),
            hash: "aaa".to_string(),
        }];
        let current = vec![DataContractSnapshot {
            path: "schemas/user.json".to_string(),
            hash: "bbb".to_string(),
        }];
        assert!(recorded_drift(&previous, "hash", &current));
        assert!(!recorded_drift(&[], "", &current));
        let diff = diff_data_contracts(&previous, &current);
        assert_eq!(diff.changed.len(), 1);
        assert_eq!(diff.names(), vec!["schemas/user.json".to_string()]);
    }
}
