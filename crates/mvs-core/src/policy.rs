// SPDX-License-Identifier: AGPL-3.0-only
//! Scan-policy identity and attribution.
//!
//! A policy edit is a rebaseline only when every public API addition or
//! removal is explained by the previous policy and the current one. A real
//! source change in the same generate is not attributed away.

use crate::hashing::hash_items;
use crate::manifest::{InventoryDiff, PublicApiSnapshot, ScanPolicy};

pub fn hash_scan_policy(policy: &ScanPolicy) -> String {
    let mut exclude_paths = policy.exclude_paths.clone();
    let mut public_api_roots = policy.public_api_roots.clone();
    let mut python_module_roots = policy.python_module_roots.clone();
    let mut rust_workspace_members = policy.rust_workspace_members.clone();
    let mut public_api_includes = policy.public_api_includes.clone();
    let mut public_api_excludes = policy.public_api_excludes.clone();
    let mut data_contract_roots = policy.data_contract_roots.clone();
    exclude_paths.sort();
    public_api_roots.sort();
    python_module_roots.sort();
    rust_workspace_members.sort();
    public_api_includes.sort();
    public_api_excludes.sort();
    data_contract_roots.sort();

    hash_items([
        format!("exclude_paths={}", exclude_paths.join(",")),
        format!("public_api_roots={}", public_api_roots.join(",")),
        format!(
            "ts_export_following={}",
            policy.ts_export_following.as_str()
        ),
        format!(
            "go_export_following={}",
            policy.go_export_following.as_str()
        ),
        format!(
            "rust_export_following={}",
            policy.rust_export_following.as_str()
        ),
        format!(
            "ruby_export_following={}",
            policy.ruby_export_following.as_str()
        ),
        format!(
            "lua_export_following={}",
            policy.lua_export_following.as_str()
        ),
        format!(
            "python_export_following={}",
            policy.python_export_following.as_str()
        ),
        format!("python_module_roots={}", python_module_roots.join(",")),
        format!(
            "rust_workspace_members={}",
            rust_workspace_members.join(",")
        ),
        format!("public_api_includes={}", public_api_includes.join(",")),
        format!("public_api_excludes={}", public_api_excludes.join(",")),
        format!("data_contract_roots={}", data_contract_roots.join(",")),
    ])
}

pub fn policy_includes_snapshot(policy: &ScanPolicy, item: &PublicApiSnapshot) -> bool {
    !policy.is_excluded(&item.file)
        && policy.includes_public_api(&item.file)
        && policy.includes_public_api_item(&item.file, &item.signature)
}

/// True when the inventory diff is non-empty and every public API change is
/// exactly a symbol the policy delta dropped or newly included.
pub fn policy_explains_diff(
    previous: &ScanPolicy,
    current: &ScanPolicy,
    diff: &InventoryDiff,
) -> bool {
    if !diff.features.is_empty()
        || !diff.protocols.is_empty()
        || !diff.public_api.changed.is_empty()
        || !diff.ai_schema.is_empty()
    {
        return false;
    }
    if diff.public_api.added.is_empty() && diff.public_api.removed.is_empty() {
        return false;
    }

    let removals_explained = diff.public_api.removed.iter().all(|item| {
        policy_includes_snapshot(previous, item) && !policy_includes_snapshot(current, item)
    });
    let additions_explained = diff.public_api.added.iter().all(|item| {
        !policy_includes_snapshot(previous, item) && policy_includes_snapshot(current, item)
    });
    removals_explained && additions_explained
}

/// Automatic rebaseline when a recorded policy hash no longer matches and the
/// diff is fully explained by that policy change.
pub fn automatic_rebaseline(
    previous_hash: &str,
    previous_policy: Option<&ScanPolicy>,
    current_policy: &ScanPolicy,
    diff: &InventoryDiff,
    ai_schema_changed: bool,
) -> bool {
    let Some(previous_policy) = previous_policy else {
        return false;
    };
    if previous_hash.is_empty() || ai_schema_changed || !diff.ai_schema.is_empty() {
        return false;
    }
    if previous_hash == hash_scan_policy(current_policy) {
        return false;
    }
    policy_explains_diff(previous_policy, current_policy, diff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{PublicApiInventoryDiff, StringInventoryDiff};

    fn snapshot(signature: &str) -> PublicApiSnapshot {
        PublicApiSnapshot {
            file: "src/api.ts".to_string(),
            signature: signature.to_string(),
            symbol_id: String::new(),
        }
    }

    fn removed(signature: &str) -> InventoryDiff {
        InventoryDiff {
            public_api: PublicApiInventoryDiff {
                removed: vec![snapshot(signature)],
                ..PublicApiInventoryDiff::default()
            },
            ..InventoryDiff::default()
        }
    }

    #[test]
    fn tightening_an_exclude_explains_the_dropped_symbol() {
        let previous = ScanPolicy::default();
        let current = ScanPolicy {
            public_api_excludes: vec!["ts/js:function login*".to_string()],
            ..ScanPolicy::default()
        };
        let diff = removed("ts/js:function login(username: string): string");
        assert!(policy_explains_diff(&previous, &current, &diff));
        assert!(automatic_rebaseline(
            &hash_scan_policy(&previous),
            Some(&previous),
            &current,
            &diff,
            false,
        ));
    }

    #[test]
    fn a_source_deletion_is_not_explained_by_an_unchanged_policy() {
        let policy = ScanPolicy::default();
        let diff = removed("ts/js:function login(username: string): string");
        assert!(!policy_explains_diff(&policy, &policy, &diff));
        assert!(!automatic_rebaseline(
            &hash_scan_policy(&policy),
            Some(&policy),
            &policy,
            &diff,
            false,
        ));
    }

    #[test]
    fn loosening_an_exclude_explains_the_returned_symbol() {
        let previous = ScanPolicy {
            public_api_excludes: vec!["ts/js:function login*".to_string()],
            ..ScanPolicy::default()
        };
        let current = ScanPolicy::default();
        let diff = InventoryDiff {
            public_api: PublicApiInventoryDiff {
                added: vec![snapshot("ts/js:function login(username: string): string")],
                ..PublicApiInventoryDiff::default()
            },
            ..InventoryDiff::default()
        };
        assert!(policy_explains_diff(&previous, &current, &diff));
    }

    #[test]
    fn a_feature_tag_removal_is_not_attributed_to_policy() {
        let previous = ScanPolicy::default();
        let current = ScanPolicy {
            public_api_excludes: vec!["ts/js:function login*".to_string()],
            ..ScanPolicy::default()
        };
        let mut diff = removed("ts/js:function login(username: string): string");
        diff.features = StringInventoryDiff {
            removed: vec!["auth_flow".to_string()],
            ..StringInventoryDiff::default()
        };
        assert!(!policy_explains_diff(&previous, &current, &diff));
    }

    #[test]
    fn policy_hash_ignores_list_order() {
        let left = ScanPolicy {
            public_api_excludes: vec!["b".to_string(), "a".to_string()],
            ..ScanPolicy::default()
        };
        let right = ScanPolicy {
            public_api_excludes: vec!["a".to_string(), "b".to_string()],
            ..ScanPolicy::default()
        };
        assert_eq!(hash_scan_policy(&left), hash_scan_policy(&right));
    }
}
