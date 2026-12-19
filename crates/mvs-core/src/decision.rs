// SPDX-License-Identifier: AGPL-3.0-only
//! Axis decision from a classified inventory diff.
//!
//! `generate` and `lint` both call [`decide`]. Hash inequality is not a bump
//! by itself: an addition requests `FEAT`, and a removal requests `PROT`.

use crate::manifest::{AiSchemaSnapshot, HistoryClassification, InventoryDiff, PublicApiSnapshot};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AxisDecision {
    pub arch_increment: u64,
    pub feat_increment: u64,
    pub prot_increment: u64,
    pub fix_increment: u64,
    /// `PROT` moved, so the compatibility floor rises unless the caller asked
    /// for an explicit backwards-compatible window.
    pub breaking: bool,
    pub rebaseline: bool,
    pub reasons: Vec<String>,
    pub classification: HistoryClassification,
}

#[derive(Debug, Clone, Copy)]
pub struct DecisionInput<'a> {
    pub diff: &'a InventoryDiff,
    /// Hash-only manifests cannot name the entry that disappeared.
    pub ai_schema_legacy_break: bool,
    pub arch_break: bool,
    pub arch_reason: Option<&'a str>,
    pub prot_break: bool,
    pub prot_reason: Option<&'a str>,
    pub rebaseline: bool,
    pub bump_fix: bool,
    pub auto_fix: bool,
}

pub fn decide(input: DecisionInput<'_>) -> AxisDecision {
    let mut decision = AxisDecision {
        classification: HistoryClassification::from_diff(input.diff),
        ..AxisDecision::default()
    };

    if input.rebaseline {
        decision.rebaseline = true;
        decision.classification.rebaseline = true;
        decision
            .reasons
            .push("Scan policy rebaseline. No axis increment.".to_string());
    } else {
        apply_inventory_rules(&mut decision, input.diff);
        if input.ai_schema_legacy_break {
            decision.prot_increment = 1;
            decision.reasons.push(
                "Protocol incremented because the AI schema hash changed before operations were recorded."
                    .to_string(),
            );
        }
    }

    if input.arch_break {
        decision.arch_increment = 1;
        decision.reasons.push(format!(
            "Architecture incremented due to declared data/system break: {}",
            input.arch_reason.unwrap_or("manual --arch-break flag")
        ));
    }

    if input.prot_break {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to declared break: {}",
            input.prot_reason.unwrap_or("manual --prot-break flag")
        ));
    }

    decision.breaking = decision.prot_increment > 0;

    let other_axes_changed =
        decision.arch_increment > 0 || decision.feat_increment > 0 || decision.prot_increment > 0;
    if input.bump_fix && !other_axes_changed {
        decision.fix_increment = 1;
        decision
            .reasons
            .push("Fix incremented due to explicit --fix (bug fix / minor release).".to_string());
    } else if input.auto_fix && !other_axes_changed {
        decision.fix_increment = 1;
        decision
            .reasons
            .push("Fix incremented due to --auto-fix with no FEAT/PROT/ARCH drift.".to_string());
    }

    decision
}

fn apply_inventory_rules(decision: &mut AxisDecision, diff: &InventoryDiff) {
    if !diff.features.added.is_empty() {
        decision.feat_increment = 1;
        decision.reasons.push(format!(
            "Feature incremented due to @mvs-feature additions: {}.",
            diff.features.added.join(", ")
        ));
    }
    if !diff.features.removed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to @mvs-feature removals: {}.",
            diff.features.removed.join(", ")
        ));
    }
    if !diff.protocols.added.is_empty() {
        decision.feat_increment = 1;
        decision.reasons.push(format!(
            "Feature incremented due to @mvs-protocol additions: {}.",
            diff.protocols.added.join(", ")
        ));
    }
    if !diff.protocols.removed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to @mvs-protocol removals: {}.",
            diff.protocols.removed.join(", ")
        ));
    }
    if !diff.public_api.added.is_empty() {
        decision.feat_increment = 1;
        decision.reasons.push(format!(
            "Feature incremented due to public API additions: {}.",
            join_public_api(&diff.public_api.added)
        ));
    }
    if !diff.public_api.removed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to public API removals: {}.",
            join_public_api(&diff.public_api.removed)
        ));
    }
    if !diff.public_api.changed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to public API signature changes: {}.",
            join_public_api_changes(&diff.public_api.changed)
        ));
    }
    if !diff.ai_schema.added.is_empty() {
        decision.feat_increment = 1;
        decision.reasons.push(format!(
            "Feature incremented due to AI schema additions: {}.",
            join_ai_schema(&diff.ai_schema.added)
        ));
    }
    if !diff.ai_schema.removed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to AI schema removals: {}.",
            join_ai_schema(&diff.ai_schema.removed)
        ));
    }
    if !diff.ai_schema.changed.is_empty() {
        decision.prot_increment = 1;
        decision.reasons.push(format!(
            "Protocol incremented due to AI schema changes: {}.",
            diff.ai_schema.changed_ids().join(", ")
        ));
    }
}

fn join_ai_schema(items: &[AiSchemaSnapshot]) -> String {
    items
        .iter()
        .map(|item| item.id.clone())
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_public_api(items: &[PublicApiSnapshot]) -> String {
    items
        .iter()
        .map(|item| format!("{}|{}", item.file, item.signature))
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_public_api_changes(items: &[crate::manifest::PublicApiChange]) -> String {
    items
        .iter()
        .map(|item| {
            format!(
                "{}|{} -> {}|{}",
                item.previous.file,
                item.previous.signature,
                item.current.file,
                item.current.signature
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{
        PublicApiChange, PublicApiInventoryDiff, PublicApiSnapshot, StringInventoryDiff,
    };

    fn snapshot(file: &str, signature: &str) -> PublicApiSnapshot {
        PublicApiSnapshot {
            file: file.to_string(),
            signature: signature.to_string(),
            symbol_id: String::new(),
        }
    }

    fn diff_with_api(
        added: Vec<PublicApiSnapshot>,
        removed: Vec<PublicApiSnapshot>,
    ) -> InventoryDiff {
        InventoryDiff {
            public_api: PublicApiInventoryDiff {
                added,
                removed,
                changed: Vec::new(),
            },
            ..InventoryDiff::default()
        }
    }

    fn input(diff: &InventoryDiff) -> DecisionInput<'_> {
        DecisionInput {
            diff,
            ai_schema_legacy_break: false,
            arch_break: false,
            arch_reason: None,
            prot_break: false,
            prot_reason: None,
            rebaseline: false,
            bump_fix: false,
            auto_fix: false,
        }
    }

    #[test]
    fn addition_requests_feat_and_not_prot() {
        let diff = diff_with_api(
            vec![snapshot("src/api.ts", "ts/js:function extra(): void")],
            vec![],
        );
        let decision = decide(input(&diff));
        assert_eq!(decision.feat_increment, 1);
        assert_eq!(decision.prot_increment, 0);
        assert!(!decision.breaking);
        assert_eq!(decision.classification.public_api_added.len(), 1);
        assert!(decision.classification.public_api_removed.is_empty());
    }

    #[test]
    fn removal_requests_prot_and_is_breaking() {
        let diff = diff_with_api(
            vec![],
            vec![snapshot("src/api.ts", "ts/js:function login(): void")],
        );
        let decision = decide(input(&diff));
        assert_eq!(decision.feat_increment, 0);
        assert_eq!(decision.prot_increment, 1);
        assert!(decision.breaking);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason.contains("public API removals")));
    }

    #[test]
    fn removed_feature_tag_breaks_and_added_protocol_tag_does_not() {
        let removed_feature = InventoryDiff {
            features: StringInventoryDiff {
                removed: vec!["offline_storage".to_string()],
                ..StringInventoryDiff::default()
            },
            ..InventoryDiff::default()
        };
        let decision = decide(input(&removed_feature));
        assert_eq!(decision.prot_increment, 1);
        assert!(decision.breaking);

        let added_protocol = InventoryDiff {
            protocols: StringInventoryDiff {
                added: vec!["auth-api-v2".to_string()],
                ..StringInventoryDiff::default()
            },
            ..InventoryDiff::default()
        };
        let decision = decide(input(&added_protocol));
        assert_eq!(decision.feat_increment, 1);
        assert_eq!(decision.prot_increment, 0);
        assert!(!decision.breaking);
    }

    #[test]
    fn signature_change_requests_prot_and_not_feat() {
        let diff = InventoryDiff {
            public_api: PublicApiInventoryDiff {
                added: Vec::new(),
                removed: Vec::new(),
                changed: vec![PublicApiChange {
                    symbol_id: "ts/js:function login".to_string(),
                    previous: snapshot("src/api.ts", "ts/js:function login(user: string): void"),
                    current: snapshot(
                        "src/api.ts",
                        "ts/js:function login(user: string, force: boolean): void",
                    ),
                }],
            },
            ..InventoryDiff::default()
        };
        let decision = decide(input(&diff));
        assert_eq!(decision.prot_increment, 1);
        assert_eq!(decision.feat_increment, 0);
        assert!(decision.breaking);
        assert_eq!(decision.classification.public_api_changed.len(), 1);
        assert!(decision.classification.public_api_added.is_empty());
    }

    #[test]
    fn rebaseline_records_the_diff_and_bumps_nothing() {
        let diff = diff_with_api(
            vec![],
            vec![snapshot("src/api.ts", "ts/js:function login(): void")],
        );
        let mut request = input(&diff);
        request.rebaseline = true;
        let decision = decide(request);
        assert_eq!(decision.prot_increment, 0);
        assert_eq!(decision.feat_increment, 0);
        assert!(decision.rebaseline);
        assert!(decision.classification.rebaseline);
        assert_eq!(decision.classification.public_api_removed.len(), 1);
        assert!(!decision.breaking);
    }

    #[test]
    fn explicit_prot_break_is_breaking_without_inventory_drift() {
        let diff = InventoryDiff::default();
        let mut request = input(&diff);
        request.prot_break = true;
        request.prot_reason = Some("webhook payload removed a field");
        let decision = decide(request);
        assert_eq!(decision.prot_increment, 1);
        assert!(decision.breaking);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason.contains("webhook payload")));
    }

    #[test]
    fn auto_fix_is_suppressed_when_a_removal_breaks_prot() {
        let diff = diff_with_api(vec![], vec![snapshot("src/lib.rs", "rust:fn run() -> i32")]);
        let mut request = input(&diff);
        request.bump_fix = true;
        request.auto_fix = true;
        let decision = decide(request);
        assert_eq!(decision.prot_increment, 1);
        assert_eq!(decision.fix_increment, 0);
    }

    #[test]
    fn ai_schema_addition_requests_feat_and_removal_requests_prot() {
        let added = InventoryDiff {
            ai_schema: crate::manifest::AiSchemaInventoryDiff {
                added: vec![crate::manifest::AiSchemaSnapshot {
                    id: "property context".to_string(),
                    fingerprint: "abc".to_string(),
                }],
                ..crate::manifest::AiSchemaInventoryDiff::default()
            },
            ..InventoryDiff::default()
        };
        let decision = decide(input(&added));
        assert_eq!(decision.feat_increment, 1);
        assert_eq!(decision.prot_increment, 0);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason.contains("property context")));

        let removed = InventoryDiff {
            ai_schema: crate::manifest::AiSchemaInventoryDiff {
                removed: vec![crate::manifest::AiSchemaSnapshot {
                    id: "property context".to_string(),
                    fingerprint: "abc".to_string(),
                }],
                ..crate::manifest::AiSchemaInventoryDiff::default()
            },
            ..InventoryDiff::default()
        };
        let decision = decide(input(&removed));
        assert_eq!(decision.feat_increment, 0);
        assert_eq!(decision.prot_increment, 1);
        assert!(decision.breaking);
        assert_eq!(decision.classification.ai_schema_removed.len(), 1);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason.contains("AI schema removals: property context")));
    }
}
