// SPDX-License-Identifier: AGPL-3.0-only
//! Structural parse of an AI tool schema.
//!
//! The decision names the entries that appeared, disappeared, or changed.
//! A bare file hash is stored for compatibility and is not the bump reason.

use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::hashing::{hash_file, sha256_hex};
use crate::manifest::{AiSchemaChange, AiSchemaInventoryDiff, AiSchemaSnapshot};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiSchemaObservation {
    pub hash: String,
    pub inventory: Vec<AiSchemaSnapshot>,
    pub diff: AiSchemaInventoryDiff,
    /// Previous manifest stored only a hash, and that hash no longer matches.
    pub legacy_break: bool,
    /// Previous hash matches, but named entries were never recorded.
    pub unrecorded: bool,
}

pub fn parse_ai_schema_file(path: &Path) -> Result<Vec<AiSchemaSnapshot>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read AI schema: {}", path.display()))?;
    parse_ai_schema(&raw).with_context(|| format!("failed to parse AI schema: {}", path.display()))
}

pub fn parse_ai_schema(raw: &str) -> Result<Vec<AiSchemaSnapshot>> {
    let value: Value = serde_json::from_str(raw).context("AI schema is not valid JSON")?;
    let mut entries = Vec::new();
    collect_entries(&value, &mut entries)?;
    if entries.is_empty() {
        entries.push(snapshot("document", &value));
    }
    entries.sort_by(|left, right| left.id.cmp(&right.id));
    entries.dedup_by(|left, right| left.id == right.id);
    Ok(entries)
}

pub fn diff_ai_schema(
    previous: &[AiSchemaSnapshot],
    current: &[AiSchemaSnapshot],
) -> AiSchemaInventoryDiff {
    let mut diff = AiSchemaInventoryDiff::default();
    let previous_map: BTreeMap<&str, &AiSchemaSnapshot> = previous
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let current_map: BTreeMap<&str, &AiSchemaSnapshot> = current
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();

    for (id, current_item) in &current_map {
        match previous_map.get(id) {
            None => diff.added.push((*current_item).clone()),
            Some(previous_item) if previous_item.fingerprint != current_item.fingerprint => {
                diff.changed.push(AiSchemaChange {
                    id: (*id).to_string(),
                    previous: (*previous_item).clone(),
                    current: (*current_item).clone(),
                });
            }
            Some(_) => {}
        }
    }
    for (id, previous_item) in &previous_map {
        if !current_map.contains_key(id) {
            diff.removed.push((*previous_item).clone());
        }
    }
    diff
}

/// Observe the current schema against recorded evidence.
///
/// When `schema_path` is absent, the previous hash and inventory are kept.
pub fn observe_ai_schema(
    previous_inventory: &[AiSchemaSnapshot],
    previous_hash: &str,
    schema_path: Option<&Path>,
) -> Result<AiSchemaObservation> {
    let Some(schema_path) = schema_path else {
        return Ok(AiSchemaObservation {
            hash: previous_hash.to_string(),
            inventory: previous_inventory.to_vec(),
            ..AiSchemaObservation::default()
        });
    };

    let hash = hash_file(schema_path)
        .with_context(|| format!("failed to hash AI schema file: {}", schema_path.display()))?;
    let inventory = parse_ai_schema_file(schema_path)?;

    if previous_inventory.is_empty() && previous_hash.is_empty() {
        return Ok(AiSchemaObservation {
            diff: diff_ai_schema(&[], &inventory),
            hash,
            inventory,
            ..AiSchemaObservation::default()
        });
    }

    if previous_inventory.is_empty() && previous_hash == hash {
        return Ok(AiSchemaObservation {
            hash,
            inventory,
            unrecorded: true,
            ..AiSchemaObservation::default()
        });
    }

    if previous_inventory.is_empty() {
        return Ok(AiSchemaObservation {
            hash,
            inventory,
            legacy_break: true,
            ..AiSchemaObservation::default()
        });
    }

    Ok(AiSchemaObservation {
        diff: diff_ai_schema(previous_inventory, &inventory),
        hash,
        inventory,
        ..AiSchemaObservation::default()
    })
}

pub fn hash_changed_without_structure(
    observation: &AiSchemaObservation,
    previous_hash: &str,
) -> bool {
    !observation.unrecorded
        && !observation.legacy_break
        && observation.diff.is_empty()
        && !observation.hash.is_empty()
        && observation.hash != previous_hash
}

fn collect_entries(value: &Value, entries: &mut Vec<AiSchemaSnapshot>) -> Result<()> {
    if let Some(items) = value.as_array() {
        for item in items {
            entries.push(named_tool(item)?);
        }
        return Ok(());
    }

    let Some(object) = value.as_object() else {
        return Ok(());
    };

    if let Some(tools) = object.get("tools").and_then(Value::as_array) {
        for tool in tools {
            entries.push(named_tool(tool)?);
        }
    }
    if let Some(functions) = object.get("functions").and_then(Value::as_array) {
        for function in functions {
            entries.push(named_tool(function)?);
        }
    }
    if let Some(paths) = object.get("paths").and_then(Value::as_object) {
        for (path, methods) in paths {
            let Some(methods) = methods.as_object() else {
                continue;
            };
            for (method, operation) in methods {
                if method.starts_with("x-") {
                    continue;
                }
                entries.push(snapshot(
                    &format!("operation {} {path}", method.to_ascii_uppercase()),
                    operation,
                ));
            }
        }
    }
    if let Some(properties) = object.get("properties").and_then(Value::as_object) {
        for (name, schema) in properties {
            entries.push(snapshot(&format!("property {name}"), schema));
        }
    }
    if let Some(required) = object.get("required").and_then(Value::as_array) {
        for item in required {
            if let Some(name) = item.as_str() {
                entries.push(snapshot(&format!("required {name}"), item));
            }
        }
    }
    Ok(())
}

fn named_tool(value: &Value) -> Result<AiSchemaSnapshot> {
    let name = value
        .get("function")
        .and_then(|function| function.get("name"))
        .or_else(|| value.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let Some(name) = name else {
        bail!("AI schema tool entry is missing a name");
    };
    Ok(snapshot(&format!("tool {name}"), value))
}

fn snapshot(id: &str, value: &Value) -> AiSchemaSnapshot {
    let canonical = serde_json::to_vec(value).unwrap_or_default();
    AiSchemaSnapshot {
        id: id.to_string(),
        fingerprint: sha256_hex(&canonical),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_schema_properties_are_named_entries() {
        let entries = parse_ai_schema(
            r#"{"type":"object","properties":{"intent":{"type":"string"},"context":{"type":"string"}},"required":["intent"]}"#,
        )
        .expect("parse");
        let ids: Vec<_> = entries.iter().map(|item| item.id.as_str()).collect();
        assert!(ids.contains(&"property intent"));
        assert!(ids.contains(&"property context"));
        assert!(ids.contains(&"required intent"));
    }

    #[test]
    fn removing_a_property_is_a_named_removal() {
        let previous = parse_ai_schema(
            r#"{"properties":{"intent":{"type":"string"},"context":{"type":"string"}}}"#,
        )
        .expect("previous");
        let current =
            parse_ai_schema(r#"{"properties":{"intent":{"type":"string"}}}"#).expect("current");
        let diff = diff_ai_schema(&previous, &current);
        assert_eq!(
            diff.removed
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["property context"]
        );
        assert!(diff.added.is_empty());
    }

    #[test]
    fn tool_operations_use_the_tool_name() {
        let entries = parse_ai_schema(
            r#"{"tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object"}}}]}"#,
        )
        .expect("parse");
        assert_eq!(entries[0].id, "tool lookup");
    }

    #[test]
    fn whitespace_does_not_change_entry_fingerprints() {
        let compact = parse_ai_schema(r#"{"properties":{"intent":{"type":"string"}}}"#).expect("a");
        let spaced = parse_ai_schema(
            "{\n  \"properties\": {\n    \"intent\": { \"type\": \"string\" }\n  }\n}",
        )
        .expect("b");
        assert_eq!(compact, spaced);
    }
}
