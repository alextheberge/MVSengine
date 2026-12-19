// SPDX-License-Identifier: AGPL-3.0-only
//! One surface list projected from the recorded inventories.
//!
//! Symbols, feature and protocol tags, data contracts, and parsed AI schema
//! entries share this list. Decorators stay names for clusters.

use std::collections::BTreeMap;

use crate::manifest::{AiSchemaSnapshot, DataContractSnapshot, PublicApiSnapshot, SurfaceEntry};

pub fn project_surface(
    public_api: &[PublicApiSnapshot],
    features: &[String],
    protocols: &[String],
    data_contracts: &[DataContractSnapshot],
    ai_schema: &[AiSchemaSnapshot],
) -> Vec<SurfaceEntry> {
    let mut entries = Vec::new();
    for item in public_api {
        let id = if item.symbol_id.is_empty() {
            format!("{}|{}", item.file, item.signature)
        } else {
            item.symbol_id.clone()
        };
        entries.push(SurfaceEntry {
            kind: "symbol".to_string(),
            id,
            fingerprint: item.signature.clone(),
        });
    }
    for tag in features {
        entries.push(SurfaceEntry {
            kind: "feature".to_string(),
            id: tag.clone(),
            fingerprint: tag.clone(),
        });
    }
    for tag in protocols {
        entries.push(SurfaceEntry {
            kind: "protocol".to_string(),
            id: tag.clone(),
            fingerprint: tag.clone(),
        });
    }
    for item in data_contracts {
        entries.push(SurfaceEntry {
            kind: "data_contract".to_string(),
            id: item.path.clone(),
            fingerprint: item.hash.clone(),
        });
    }
    for item in ai_schema {
        entries.push(SurfaceEntry {
            kind: "ai_schema".to_string(),
            id: item.id.clone(),
            fingerprint: item.fingerprint.clone(),
        });
    }
    entries.sort_by(|left, right| left.kind.cmp(&right.kind).then(left.id.cmp(&right.id)));
    entries
}

pub fn capabilities_from_features(features: &[String]) -> BTreeMap<String, bool> {
    features
        .iter()
        .map(|feature| (feature.clone(), true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_lists_each_inventory_kind() {
        let surface = project_surface(
            &[PublicApiSnapshot {
                file: "src/api.ts".to_string(),
                signature: "ts/js:function login(): void".to_string(),
                symbol_id: "ts/js:function login".to_string(),
            }],
            &["auth_flow".to_string()],
            &["auth-api-v1".to_string()],
            &[DataContractSnapshot {
                path: "schemas/user.json".to_string(),
                hash: "abc".to_string(),
            }],
            &[AiSchemaSnapshot {
                id: "property intent".to_string(),
                fingerprint: "def".to_string(),
            }],
        );
        let kinds: Vec<_> = surface.iter().map(|item| item.kind.as_str()).collect();
        assert_eq!(
            kinds,
            vec![
                "ai_schema",
                "data_contract",
                "feature",
                "protocol",
                "symbol"
            ]
        );
    }
}
