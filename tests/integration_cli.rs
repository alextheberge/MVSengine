// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use assert_cmd::prelude::*;
use mvs_manager::mvs::hashing::hash_items;
use predicates::str::{contains, is_empty};
use serde_json::Value;

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn contract_fixtures_root() -> PathBuf {
    fixtures_root().join("contracts")
}

fn load_contract_json(name: &str) -> Value {
    let path = contract_fixtures_root().join(name);
    serde_json::from_str(&fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "failed to read contract fixture {}: {error}",
            path.display()
        )
    }))
    .unwrap_or_else(|error| {
        panic!(
            "contract fixture {} should be valid json: {error}",
            path.display()
        )
    })
}

fn replace_string_field(payload: &mut Value, key: &str, replacement: &str) {
    if let Some(value) = payload.get_mut(key) {
        assert!(value.is_string(), "{key} should be a string field");
        *value = Value::String(replacement.to_string());
    }
}

fn normalize_contract_output(payload: &mut Value) {
    replace_string_field(payload, "manifest_path", "<MANIFEST_PATH>");
    replace_string_field(payload, "root", "<ROOT>");
    replace_string_field(payload, "host_manifest", "<HOST_MANIFEST>");
    replace_string_field(payload, "extension_manifest", "<EXTENSION_MANIFEST>");
    replace_string_field(payload, "base_manifest", "<BASE_MANIFEST>");
    replace_string_field(payload, "target_manifest", "<TARGET_MANIFEST>");
    replace_string_field(payload, "snapshot_path", "<SNAPSHOT_PATH>");
    // `manifest` is a plain path string on most reports (sync, range) but a
    // fully embedded Manifest object on `migrate plan`; handle both.
    match payload.get_mut("manifest") {
        Some(value) if value.is_string() => {
            *value = Value::String("<MANIFEST_PATH>".to_string());
        }
        Some(value) if value.is_object() => {
            normalize_contract_manifest(value);
        }
        _ => {}
    }
}

fn normalize_contract_manifest(manifest: &mut Value) {
    if let Some(history) = manifest.get_mut("history").and_then(Value::as_array_mut) {
        for entry in history {
            let object = entry
                .as_object_mut()
                .expect("history entries should be objects");
            object.insert("changed_at_unix".to_string(), Value::from(0_u64));
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("failed to create destination fixture directory");

    for entry in fs::read_dir(src).expect("failed to read fixture directory") {
        let entry = entry.expect("failed to read fixture entry");
        let file_type = entry.file_type().expect("failed to read file type");
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());

        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap_or_else(|error| {
                panic!(
                    "failed to copy fixture file {} -> {}: {error}",
                    src_path.display(),
                    dst_path.display()
                )
            });
        }
    }
}

fn generator_fixture_workspace(temp: &TempWorkspace) -> (PathBuf, PathBuf) {
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);
    let manifest_path = temp.path().join("mvs.json");
    (project_root, manifest_path)
}

fn binary_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_mvs-manager"))
}

fn package_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after unix epoch")
            .as_nanos();
        let index = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "mvs-integration-test-{}-{}-{}",
            std::process::id(),
            nanos,
            index
        ));
        fs::create_dir_all(&path).expect("failed to create temp test workspace");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn generate_then_lint_passes_for_fixture_project() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let ai_schema_path = project_root.join("tool_schema.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--ai-schema",
            ai_schema_path.to_str().expect("non-utf8 path"),
        ])
        .assert()
        .success()
        .stdout(contains("MVS identity:"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(generated["identity"]["cont"], "cli");
    assert!(generated["identity"]["feat"].as_u64().unwrap_or_default() >= 1);
    assert_eq!(generated["identity"]["prot"], 0);
    assert_eq!(generated["capabilities"]["auth_flow"], true);
    assert!(generated["evidence"]["ai_schema_inventory"]
        .as_array()
        .map(|items| items.iter().any(|item| item["id"] == "property context"))
        .unwrap_or(false));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
        "--ai-schema",
        ai_schema_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lint passed"));
}

#[test]
fn generate_then_lint_stable_for_rust_const_str_signatures() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create src");
    fs::write(
        project_root.join("src/lib.rs"),
        r#"
        pub const DEFAULT_PROFILE_ID: &str = "default";
        pub const QUIT_CONFIRM_TITLE: &str = "Quit?";
        pub const QUIT_CONFIRM_MESSAGE: &str = "Unsaved changes";
        pub const DEFAULT_APP_DATA_JSON: &str = "{}";
    "#,
    )
    .expect("failed to write rust fixture");

    let manifest_path = temp.path().join("mvs.json");

    for iteration in 1..=3 {
        binary_cmd()
            .args([
                "generate",
                "--root",
                project_root.to_str().expect("non-utf8 path"),
                "--manifest",
                manifest_path.to_str().expect("non-utf8 path"),
                "--context",
                "cli",
                "--public-api-root",
                "src/lib.rs",
            ])
            .assert()
            .success();

        let manifest: Value = serde_json::from_str(
            &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
        )
        .expect("generated manifest should be valid JSON");
        let signatures: Vec<String> = manifest["evidence"]["public_api_inventory"]
            .as_array()
            .expect("public_api_inventory")
            .iter()
            .filter_map(|entry| entry["signature"].as_str().map(str::to_string))
            .collect();
        assert!(
            signatures
                .iter()
                .any(|sig| sig == "rust:const DEFAULT_PROFILE_ID: &str"),
            "iteration {iteration}: expected spaced const signature, got {signatures:?}"
        );
        assert!(
            signatures.iter().all(|sig| !sig.contains(":&str")),
            "iteration {iteration}: compact :&str must not be persisted: {signatures:?}"
        );

        binary_cmd()
            .args([
                "lint",
                "--root",
                project_root.to_str().expect("non-utf8 path"),
                "--manifest",
                manifest_path.to_str().expect("non-utf8 path"),
            ])
            .assert()
            .success();
    }
}

#[test]
fn lint_fails_after_public_api_drift_without_regeneration() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).expect("failed to read API file")
    );
    fs::write(&api_file, updated).expect("failed to write API file drift");

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .failure()
    .stdout(contains(
        "Feature incremented due to public API additions: src/api.ts|ts/js:function rotateToken(token: string): string.",
    ));
}

#[test]
fn addition_keeps_protocol_and_removal_raises_the_floor() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");

    let generate = |label: &str| {
        binary_cmd()
            .args([
                "generate",
                "--root",
                root,
                "--manifest",
                manifest,
                "--context",
                "cli",
            ])
            .assert()
            .success();
        let payload: Value = serde_json::from_str(
            &fs::read_to_string(&manifest_path).unwrap_or_else(|_| panic!("{label} manifest")),
        )
        .unwrap_or_else(|_| panic!("{label} manifest json"));
        payload
    };

    let initial = generate("initial");
    assert_eq!(initial["identity"]["mvs"], "0.1.0.0-cli");
    assert_eq!(initial["identity"]["prot"], 0);
    assert_eq!(initial["compatibility"]["host_range"]["min_prot"], 0);

    let api_file = project_root.join("src/api.ts");
    let original = fs::read_to_string(&api_file).expect("failed to read API file");
    fs::write(
        &api_file,
        format!(
            "{original}\nexport function rotateToken(token: string): string {{ return token; }}\n"
        ),
    )
    .expect("failed to add a public function");

    let added = generate("addition");
    assert_eq!(added["identity"]["mvs"], "0.2.0.0-cli");
    assert_eq!(added["identity"]["prot"], 0);
    assert_eq!(added["identity"]["feat"], 2);
    assert_eq!(added["compatibility"]["host_range"]["min_prot"], 0);
    assert_eq!(added["compatibility"]["extension_range"]["min_prot"], 0);

    let with_addition = fs::read_to_string(&api_file).expect("failed to reread API file");
    let without_build_session = with_addition
        .lines()
        .filter(|line| !line.contains("buildSession"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&api_file, format!("{without_build_session}\n")).expect("failed to remove export");

    let removed = generate("removal");
    assert_eq!(removed["identity"]["mvs"], "0.2.1.1-cli");
    assert_eq!(removed["identity"]["feat"], 2);
    assert_eq!(removed["identity"]["prot"], 1);
    assert_eq!(removed["identity"]["fix"], 1);
    assert_eq!(removed["compatibility"]["host_range"]["min_prot"], 1);
    assert_eq!(removed["compatibility"]["extension_range"]["min_prot"], 1);
    let reasons = removed["history"]
        .as_array()
        .and_then(|entries| entries.last())
        .map(|entry| entry["reasons"].to_string())
        .unwrap_or_default();
    assert!(reasons.contains("public API removals"));
    assert!(reasons.contains("buildSession"));
}

#[test]
fn file_move_keeps_protocol_and_parameter_change_raises_the_floor() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");

    let generate = |label: &str| {
        binary_cmd()
            .args([
                "generate",
                "--root",
                root,
                "--manifest",
                manifest,
                "--context",
                "cli",
            ])
            .assert()
            .success();
        serde_json::from_str::<Value>(
            &fs::read_to_string(&manifest_path).unwrap_or_else(|_| panic!("{label} manifest")),
        )
        .unwrap_or_else(|_| panic!("{label} manifest json"))
    };

    let initial = generate("initial");
    assert_eq!(initial["identity"]["prot"], 0);

    let api_file = project_root.join("src/api.ts");
    let source = fs::read_to_string(&api_file).expect("failed to read API file");
    let mut kept = Vec::new();
    let mut moved = Vec::new();
    let mut moving = false;
    for line in source.lines() {
        if line.starts_with("export function login") {
            moving = true;
        }
        if moving {
            moved.push(line);
            if line == "}" {
                moving = false;
            }
        } else {
            kept.push(line);
        }
    }
    assert!(!moved.is_empty(), "login function should move");
    fs::write(&api_file, format!("{}\n", kept.join("\n"))).expect("failed to rewrite api.ts");
    fs::write(
        project_root.join("src/session.ts"),
        format!("{}\n", moved.join("\n")),
    )
    .expect("failed to write moved function");

    let after_move = generate("move");
    assert_eq!(after_move["identity"]["mvs"], initial["identity"]["mvs"]);
    assert_eq!(after_move["identity"]["prot"], 0);
    assert_eq!(after_move["compatibility"]["host_range"]["min_prot"], 0);

    let session_path = project_root.join("src/session.ts");
    let session = fs::read_to_string(&session_path).expect("failed to read moved function");
    let changed = session.replace(
        "login(username: string, password: string)",
        "login(username: string, password: string, force: boolean)",
    );
    assert_ne!(session, changed);
    fs::write(&session_path, changed).expect("failed to change parameters");

    let after_change = generate("parameter");
    assert_eq!(
        after_change["identity"]["feat"],
        initial["identity"]["feat"]
    );
    assert_eq!(after_change["identity"]["prot"], 1);
    assert_eq!(after_change["identity"]["fix"], 1);
    assert_eq!(after_change["compatibility"]["host_range"]["min_prot"], 1);
    let reasons = after_change["history"]
        .as_array()
        .and_then(|entries| entries.last())
        .map(|entry| entry["reasons"].to_string())
        .unwrap_or_default();
    assert!(reasons.contains("signature changes"));
    assert!(!reasons.contains("public API additions"));
}

#[test]
fn legacy_inventory_without_symbol_id_does_not_bump() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let mut payload: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest json");
    let identity = payload["identity"]["mvs"].clone();
    strip_symbol_ids(&mut payload);
    fs::write(
        &manifest_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&payload).expect("serialize")
        ),
    )
    .expect("failed to write legacy manifest");

    binary_cmd()
        .args(["lint", "--root", root, "--manifest", manifest])
        .assert()
        .success();

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let rewritten: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read rewritten manifest"),
    )
    .expect("rewritten manifest json");
    assert_eq!(rewritten["identity"]["mvs"], identity);
    assert_eq!(rewritten["identity"]["prot"], payload["identity"]["prot"]);
    let inventory = rewritten["evidence"]["public_api_inventory"]
        .as_array()
        .expect("inventory");
    assert!(!inventory.is_empty());
    assert!(inventory
        .iter()
        .all(|item| item["symbol_id"].as_str().is_some_and(|id| !id.is_empty())));
}

#[test]
fn tightening_public_api_excludes_rebaselines_without_raising_prot() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let before: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest json");
    assert_eq!(before["identity"]["prot"], 0);
    assert!(before["evidence"]["policy_hash"]
        .as_str()
        .is_some_and(|hash| !hash.is_empty()));

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
            "--public-api-exclude",
            "ts/js:function login*",
        ])
        .assert()
        .success();

    let after: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read rebaselined manifest"),
    )
    .expect("rebaselined manifest json");
    assert_eq!(after["identity"]["mvs"], before["identity"]["mvs"]);
    assert_eq!(after["identity"]["prot"], 0);
    assert_eq!(after["compatibility"]["host_range"]["min_prot"], 0);
    let reasons = after["history"]
        .as_array()
        .and_then(|entries| entries.last())
        .map(|entry| entry["reasons"].to_string())
        .unwrap_or_default();
    assert!(reasons.contains("Scan policy rebaseline. No axis increment."));
    let inventory = after["evidence"]["public_api_inventory"]
        .as_array()
        .expect("inventory");
    assert!(!inventory.iter().any(|item| {
        item["signature"]
            .as_str()
            .is_some_and(|signature| signature.contains("function login"))
    }));
}

fn strip_symbol_ids(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.contains_key("file") && map.contains_key("signature") {
                map.remove("symbol_id");
            }
            for child in map.values_mut() {
                strip_symbol_ids(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_symbol_ids(item);
            }
        }
        _ => {}
    }
}

#[test]
fn watch_once_remediates_manifest_drift() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).expect("failed to read API file")
    );
    fs::write(&api_file, updated).expect("failed to write API file drift");

    let output = binary_cmd()
        .args([
            "watch",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--once",
            "--remediate",
        ])
        .output()
        .expect("watch --once should run");
    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("watch output should be utf-8");
    assert!(stdout.contains("-- Remediating: running `generate` to update manifest evidence --"));
    assert!(stdout
        .contains("Watch summary: 1 cycle(s), 1 maintenance run(s), 0 skipped, last exit code 0."));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lint passed"));
}

#[test]
fn watch_skips_unchanged_cycles_by_default() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let output = binary_cmd()
        .args([
            "watch",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--max-runs",
            "2",
            "--interval-secs",
            "0",
        ])
        .output()
        .expect("watch should run");
    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("watch output should be utf-8");
    assert_eq!(stdout.matches("Lint passed").count(), 1);
    assert!(stdout
        .contains("Watch summary: 2 cycle(s), 1 maintenance run(s), 1 skipped, last exit code 0."));
}

#[test]
fn self_update_check_reports_available_release_in_text_mode() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");

    let mut cmd = binary_cmd();
    cmd.args(["self-update", "--check"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "9.9.9")
        .assert()
        .success()
        .stdout(contains(format!(
            "Update available: v{} -> v9.9.9.",
            package_version()
        )))
        .stdout(contains("Run `mvs-manager self-update` to install it."))
        .stdout(contains(
            "Release: https://github.com/alextheberge/MVSengine/releases/tag/v9.9.9",
        ));
}

#[test]
fn self_update_check_emits_json_without_extra_text() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");

    let output = binary_cmd()
        .args(["self-update", "--check", "--format", "json"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "9.9.9")
        .output()
        .expect("self-update --check json should run");
    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("json output should be utf-8");
    let payload: Value = serde_json::from_str(&stdout).expect("json output should parse");
    assert_eq!(payload["command"], "self-update");
    assert_eq!(payload["status"], "update_available");
    assert_eq!(payload["mode"], "check");
    assert_eq!(payload["current_version"], package_version());
    assert_eq!(payload["latest_version"], "9.9.9");
    assert_eq!(
        payload["release_url"],
        "https://github.com/alextheberge/MVSengine/releases/tag/v9.9.9"
    );
}

#[test]
fn self_update_dry_run_plans_an_upgrade_without_installing() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");

    let output = binary_cmd()
        .args(["self-update", "--dry-run", "--format", "json"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "9.9.9")
        .output()
        .expect("self-update --dry-run should run");
    assert!(output.status.success());
    let payload: Value = serde_json::from_slice(&output.stdout).expect("json output should parse");
    assert_eq!(payload["status"], "would_update");
    assert_eq!(payload["mode"], "dry_run");
    assert_eq!(payload["direction"], "upgrade");
    assert_eq!(payload["latest_version"], "9.9.9");
    assert!(payload["rollback_kept"].is_null());
}

#[test]
fn self_update_dry_run_requires_an_explicit_release_to_downgrade() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");

    binary_cmd()
        .args(["self-update", "--dry-run"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "0.0.1")
        .assert()
        .success()
        .stdout(contains(format!(
            "mvs-manager is up to date (v{}).",
            package_version()
        )))
        .stdout(contains(
            "The latest published release is v0.0.1, which is not newer.",
        ));

    binary_cmd()
        .args(["self-update", "--dry-run", "--release", "0.0.1"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .assert()
        .success()
        .stdout(contains(format!(
            "Would downgrade mvs-manager from v{} to v0.0.1.",
            package_version()
        )))
        .stdout(contains("No files were changed."));
}

#[test]
fn self_update_check_names_an_older_explicit_release() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");

    binary_cmd()
        .args(["self-update", "--check", "--release", "0.0.1"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .assert()
        .success()
        .stdout(contains(format!(
            "Release v0.0.1 is older than the current v{}.",
            package_version()
        )))
        .stdout(contains(
            "Run `mvs-manager self-update --release 0.0.1` to install it.",
        ));
}

#[test]
fn self_update_rollback_fails_when_no_previous_binary_is_recorded() {
    let temp = TempWorkspace::new();
    let update_state = temp.path().join("update-state.json");
    fs::write(&update_state, "{}\n").expect("write empty update state");

    binary_cmd()
        .args(["self-update", "--rollback"])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_ALLOW_UNSAFE_SELF_UPDATE", "1")
        .assert()
        .failure()
        .code(60)
        .stderr(contains("no previous binary is recorded"));
}

#[test]
fn successful_commands_notify_once_per_available_version() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let update_state = temp.path().join("update-state.json");

    let mut first = binary_cmd();
    first
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--dry-run",
        ])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "9.9.9")
        .env("MVS_FORCE_UPDATE_CHECK", "1")
        .env("MVS_UPDATE_CHECK_INTERVAL_SECS", "0")
        .assert()
        .success()
        .stderr(contains(format!(
            "A new version is available (v{} -> v9.9.9). Would you like to update?",
            package_version()
        )))
        .stderr(contains("Run `mvs-manager self-update`."));

    let mut second = binary_cmd();
    second
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--dry-run",
        ])
        .env("MVS_UPDATE_STATE_FILE", &update_state)
        .env("MVS_UPDATE_LATEST_VERSION", "9.9.9")
        .env("MVS_FORCE_UPDATE_CHECK", "1")
        .env("MVS_UPDATE_CHECK_INTERVAL_SECS", "0")
        .assert()
        .success()
        .stderr(is_empty());
}

#[test]
fn validate_returns_degraded_when_legacy_shim_is_available() {
    let host = fixtures_root().join("manifests/host_with_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
        ])
        .assert()
        .success()
        .stdout(contains("Compatibility: DEGRADED"));
}

#[test]
fn validate_fails_when_protocol_out_of_range_and_no_shim() {
    let host = fixtures_root().join("manifests/host_no_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
        ])
        .assert()
        .failure()
        .stdout(contains("Compatibility: INCOMPATIBLE"));
}

#[test]
fn generate_json_reports_semantic_evidence_snapshot_counts() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    let assert = generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("generate output should be valid utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("generate json output should parse");

    assert_eq!(payload["command"], "generate");
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["exit_code"], 0);
    assert!(
        payload["evidence"]["feature_inventory_count"]
            .as_u64()
            .unwrap_or_default()
            >= 1
    );
    assert!(
        payload["evidence"]["protocol_inventory_count"]
            .as_u64()
            .unwrap_or_default()
            >= 1
    );
    assert!(
        payload["evidence"]["public_api_inventory_count"]
            .as_u64()
            .unwrap_or_default()
            >= 1
    );
}

#[test]
fn generate_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");
    let ai_schema_path = project_root.join("tool_schema.json");

    let mut generate = binary_cmd();
    let assert = generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--ai-schema",
            ai_schema_path.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("generate output should be valid utf8");
    let mut payload: Value =
        serde_json::from_str(&stdout).expect("generate json output should parse");
    normalize_contract_output(&mut payload);

    assert_eq!(payload, load_contract_json("generate_cli.json"));
}

#[test]
fn generate_json_boundary_debug_reports_default_and_policy_excluded_paths() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src/generated")).expect("failed to create generated dir");
    fs::create_dir_all(project_root.join("tests")).expect("failed to create tests dir");

    fs::write(
        project_root.join("src/api.ts"),
        r#"
        // @mvs-feature("auth_flow")
        // @mvs-protocol("auth-api-v1")
        export function login(username: string): string {
          return username;
        }
    "#,
    )
    .expect("failed to write api fixture");
    fs::write(
        project_root.join("src/generated/client.ts"),
        r#"
        // @mvs-feature("generated_api")
        // @mvs-protocol("generated-api")
        export function request(path: string): string {
          return path;
        }
    "#,
    )
    .expect("failed to write generated fixture");
    fs::write(
        project_root.join("tests/api.ts"),
        r#"
        // @mvs-feature("test_only")
        export function helper(): string {
          return "test";
        }
    "#,
    )
    .expect("failed to write tests fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    let assert = generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.ts",
            "--exclude-path",
            "src/generated",
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("generate output should be valid utf8");
    let mut payload: Value =
        serde_json::from_str(&stdout).expect("generate json output should parse");

    assert_eq!(payload["boundary_debug"]["included_count"], 1);
    assert_eq!(payload["boundary_debug"]["excluded_count"], 0);
    assert_eq!(payload["boundary_debug"]["excluded_path_count"], 2);
    let excluded_paths = payload["boundary_debug"]["excluded_paths"]
        .as_array()
        .expect("excluded paths should be an array");
    assert!(excluded_paths.iter().any(|entry| {
        entry["path"] == "src/generated"
            && entry["kind"] == "directory"
            && entry["reason"] == "scan_policy_exclude_path"
            && entry["rule"] == "src/generated"
    }));
    assert!(excluded_paths.iter().any(|entry| {
        entry["path"] == "tests"
            && entry["kind"] == "directory"
            && entry["reason"] == "default_ignored_directory"
            && entry["rule"] == "tests"
    }));

    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("generate_boundary_debug.json"));
}

#[test]
fn generated_manifest_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");
    let ai_schema_path = project_root.join("tool_schema.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--ai-schema",
            ai_schema_path.to_str().expect("non-utf8 path"),
        ])
        .assert()
        .success();

    let mut manifest: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    normalize_contract_manifest(&mut manifest);

    assert_eq!(manifest, load_contract_json("generator_manifest_cli.json"));
}

#[test]
fn lint_json_failure_uses_stable_exit_code() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).expect("failed to read API file")
    );
    fs::write(&api_file, updated).expect("failed to write API file drift");

    let mut lint = binary_cmd();
    let assert = lint
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .code(20);

    let stdout =
        String::from_utf8(assert.get_output().stdout.clone()).expect("lint output should be utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("lint json output should parse");

    assert_eq!(payload["command"], "lint");
    assert_eq!(payload["status"], "failed");
    assert_eq!(payload["exit_code"], 20);
    assert!(payload["failure_count"].as_u64().unwrap_or_default() >= 1);
}

#[test]
fn lint_json_failure_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).expect("failed to read API file")
    );
    fs::write(&api_file, updated).expect("failed to write API file drift");

    let mut lint = binary_cmd();
    let assert = lint
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .code(20);

    let stdout =
        String::from_utf8(assert.get_output().stdout.clone()).expect("lint output should be utf8");
    let mut payload: Value = serde_json::from_str(&stdout).expect("lint json output should parse");
    normalize_contract_output(&mut payload);

    assert_eq!(payload, load_contract_json("lint_public_api_drift.json"));
}

#[test]
fn lint_advisory_never_fails_and_reports_projected_identity() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    binary_cmd()
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    // Clean tree: advisory mode is quiet and still exits 0.
    let clean = binary_cmd()
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--advisory",
            "--format",
            "json",
        ])
        .output()
        .expect("lint --advisory should run");
    assert!(clean.status.success());
    let clean_payload: Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!(clean_payload["status"], "advisory_clean");
    assert_eq!(clean_payload["exit_code"], 0);
    assert!(clean_payload.get("shadow").is_some());

    // Introduce public API drift that would normally fail lint with exit 20.
    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).expect("failed to read API file")
    );
    fs::write(&api_file, updated).expect("failed to write API file drift");

    let drifted = binary_cmd()
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--advisory",
            "--format",
            "json",
        ])
        .output()
        .expect("lint --advisory should run after drift");
    assert!(
        drifted.status.success(),
        "advisory mode must exit 0 even with drift; stderr: {}",
        String::from_utf8_lossy(&drifted.stderr)
    );
    let drifted_payload: Value = serde_json::from_slice(&drifted.stdout).unwrap();
    assert_eq!(drifted_payload["status"], "advisory_drift");
    assert_eq!(drifted_payload["exit_code"], 0);
    assert!(
        drifted_payload["failure_count"]
            .as_u64()
            .unwrap_or_default()
            >= 1
    );
    assert_eq!(drifted_payload["shadow"]["would_require_feat"], true);
    assert_eq!(drifted_payload["shadow"]["would_require_prot"], false);
    assert_ne!(
        drifted_payload["shadow"]["projected_identity"],
        drifted_payload["shadow"]["current_identity"]
    );

    // The same drift without --advisory still fails the build as before.
    binary_cmd()
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
        ])
        .assert()
        .code(20);
}

#[test]
fn validate_json_failure_uses_stable_exit_code() {
    let host = fixtures_root().join("manifests/host_no_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    let assert = validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .code(30);

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("validate output should be valid utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("validate json output should parse");

    assert_eq!(payload["command"], "validate");
    assert_eq!(payload["status"], "incompatible");
    assert_eq!(payload["exit_code"], 30);
    assert_eq!(payload["compatible"], false);
    assert_eq!(payload["failure_count"], 1);
    assert_eq!(payload["degraded_count"], 0);
    let checks = payload["checks"]
        .as_array()
        .expect("validate checks should be an array");
    assert!(checks.iter().any(|check| {
        check["axis"].as_str().expect("axis should be a string") == "protocol"
            && check["status"].as_str().expect("status should be a string") == "fail"
            && check["code"].as_str().expect("code should be a string") == "protocol_range_mismatch"
    }));
}

#[test]
fn validate_json_incompatible_matches_golden_contract_fixture() {
    let host = fixtures_root().join("manifests/host_no_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    let assert = validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .code(30);

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("validate output should be valid utf8");
    let mut payload: Value =
        serde_json::from_str(&stdout).expect("validate json output should parse");
    normalize_contract_output(&mut payload);

    assert_eq!(payload, load_contract_json("validate_incompatible.json"));
}

#[test]
fn validate_json_degraded_reports_shimmed_protocol_axis() {
    let host = fixtures_root().join("manifests/host_with_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    let assert = validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("validate output should be valid utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("validate json output should parse");

    assert_eq!(payload["command"], "validate");
    assert_eq!(payload["status"], "degraded");
    assert_eq!(payload["exit_code"], 0);
    assert_eq!(payload["compatible"], true);
    assert_eq!(payload["degraded"], true);
    assert_eq!(payload["failure_count"], 0);
    assert_eq!(payload["degraded_count"], 1);
    let checks = payload["checks"]
        .as_array()
        .expect("validate checks should be an array");
    assert!(checks.iter().any(|check| {
        check["axis"].as_str().expect("axis should be a string") == "protocol"
            && check["status"].as_str().expect("status should be a string") == "degraded"
            && check["code"].as_str().expect("code should be a string") == "protocol_range_shimmed"
    }));
}

#[test]
fn validate_json_degraded_matches_golden_contract_fixture() {
    let host = fixtures_root().join("manifests/host_with_shim.json");
    let extension = fixtures_root().join("manifests/extension_out_of_range.json");

    let mut validate = binary_cmd();
    let assert = validate
        .args([
            "validate",
            "--host-manifest",
            host.to_str().expect("non-utf8 path"),
            "--extension-manifest",
            extension.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("validate output should be valid utf8");
    let mut payload: Value =
        serde_json::from_str(&stdout).expect("validate json output should parse");
    normalize_contract_output(&mut payload);

    assert_eq!(payload, load_contract_json("validate_degraded.json"));
}

#[test]
fn report_json_returns_stable_manifest_diff_shape() {
    let base = fixtures_root().join("manifests/report_base.json");
    let target = fixtures_root().join("manifests/report_target.json");

    let mut report = binary_cmd();
    let assert = report
        .args([
            "report",
            "--base-manifest",
            base.to_str().expect("non-utf8 path"),
            "--target-manifest",
            target.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("report output should be utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("report json output should parse");

    assert_eq!(payload["command"], "report");
    assert_eq!(payload["status"], "changed");
    assert_eq!(payload["exit_code"], 0);
    assert_eq!(payload["change_count"], 22);
    let sections = payload["changed_sections"]
        .as_array()
        .expect("changed sections should be an array");
    assert!(sections.iter().any(|item| item == "identity"));
    assert!(sections.iter().any(|item| item == "scan_policy"));
    assert!(sections.iter().any(|item| item == "evidence"));
}

#[test]
fn report_json_matches_golden_contract_fixture() {
    let base = fixtures_root().join("manifests/report_base.json");
    let target = fixtures_root().join("manifests/report_target.json");

    let mut report = binary_cmd();
    let assert = report
        .args([
            "report",
            "--base-manifest",
            base.to_str().expect("non-utf8 path"),
            "--target-manifest",
            target.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout = String::from_utf8(assert.get_output().stdout.clone())
        .expect("report output should be utf8");
    let mut payload: Value =
        serde_json::from_str(&stdout).expect("report json output should parse");
    normalize_contract_output(&mut payload);

    assert_eq!(payload, load_contract_json("report_manifest_diff.json"));
}

#[test]
fn scoped_public_api_root_ignores_internal_public_api_drift() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.ts",
        ])
        .assert()
        .success();

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["public_api_roots"][0],
        "src/api.ts"
    );

    let lib_file = project_root.join("src/lib.rs");
    let updated = format!(
        "{}\npub fn internal_probe(seed: u64) -> u64 {{ seed + 1 }}\n",
        fs::read_to_string(&lib_file).expect("failed to read lib file")
    );
    fs::write(&lib_file, updated).expect("failed to write internal api drift");

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lint passed"));
}

#[test]
fn public_api_include_filters_persist_and_ignore_non_contract_drift() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.ts",
            "--public-api-include",
            "ts/js:function login*",
        ])
        .assert()
        .success();

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["public_api_includes"][0],
        "ts/js:function login*"
    );
    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert_eq!(inventory.len(), 1);
    assert!(inventory[0]["signature"]
        .as_str()
        .expect("signature should be a string")
        .starts_with("ts/js:function login("));

    let api_file = project_root.join("src/api.ts");
    let updated = fs::read_to_string(&api_file)
        .expect("failed to read api file")
        .replace(
            "export interface Session",
            "export interface SessionPayload",
        )
        .replace("export const buildSession", "export const buildSessionV2");
    fs::write(&api_file, updated).expect("failed to write non-contract drift");

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lint passed"))
    .stdout(contains("Public API includes"));
}

#[test]
fn lint_json_boundary_debug_reports_included_and_excluded_rules() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.ts",
            "--public-api-include",
            "ts/js:function login*",
            "--public-api-exclude",
            "ts/js:const buildSession",
            "--format",
            "json",
        ])
        .assert()
        .success();

    let mut lint = binary_cmd();
    let assert = lint
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout =
        String::from_utf8(assert.get_output().stdout.clone()).expect("lint output should be utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("lint json output should parse");

    assert_eq!(payload["status"], "passed");
    assert_eq!(payload["boundary_debug"]["included_count"], 1);
    assert_eq!(payload["boundary_debug"]["excluded_count"], 5);
    assert_eq!(payload["boundary_debug"]["excluded_path_count"], 0);

    let included = payload["boundary_debug"]["included"]
        .as_array()
        .expect("boundary debug included should be an array");
    assert!(included.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .starts_with("ts/js:function login(")
            && entry["file_reason"] == "public_api_root"
            && entry["file_rule"] == "src/api.ts"
            && entry["item_reason"] == "included_by_rule"
            && entry["item_rule"] == "ts/js:function login*"
    }));

    let excluded = payload["boundary_debug"]["excluded"]
        .as_array()
        .expect("boundary debug excluded should be an array");
    assert!(excluded.iter().any(|entry| {
        entry["signature"] == "ts/js:const buildSession"
            && entry["item_reason"] == "excluded_by_rule"
            && entry["item_rule"] == "ts/js:const buildSession"
    }));
    assert!(excluded.iter().any(|entry| {
        entry["signature"] == "ts/js:interface Session"
            && entry["item_reason"] == "missing_include_match"
            && entry.get("item_rule").is_none()
    }));
    assert!(excluded.iter().any(|entry| {
        entry["file"] == "src/lib.rs"
            && entry["file_reason"] == "outside_public_api_roots"
            && entry["item_reason"] == "skipped_file_boundary"
    }));

    let mut normalized = payload.clone();
    normalize_contract_output(&mut normalized);
    assert_eq!(normalized, load_contract_json("lint_boundary_debug.json"));
}

#[test]
fn lint_json_boundary_debug_reports_default_and_policy_excluded_paths() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src/generated")).expect("failed to create generated dir");
    fs::create_dir_all(project_root.join("tests")).expect("failed to create tests dir");

    fs::write(
        project_root.join("src/api.ts"),
        r#"
        // @mvs-feature("auth_flow")
        // @mvs-protocol("auth-api-v1")
        export function login(username: string): string {
          return username;
        }
    "#,
    )
    .expect("failed to write api fixture");
    fs::write(
        project_root.join("src/generated/client.ts"),
        r#"
        // @mvs-feature("generated_api")
        // @mvs-protocol("generated-api")
        export function request(path: string): string {
          return path;
        }
    "#,
    )
    .expect("failed to write generated fixture");
    fs::write(
        project_root.join("tests/api.ts"),
        r#"
        // @mvs-feature("test_only")
        export function helper(): string {
          return "test";
        }
    "#,
    )
    .expect("failed to write tests fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.ts",
            "--exclude-path",
            "src/generated",
        ])
        .assert()
        .success();

    let mut lint = binary_cmd();
    let assert = lint
        .args([
            "lint",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--format",
            "json",
        ])
        .assert()
        .success();

    let stdout =
        String::from_utf8(assert.get_output().stdout.clone()).expect("lint output should be utf8");
    let payload: Value = serde_json::from_str(&stdout).expect("lint json output should parse");

    assert_eq!(payload["boundary_debug"]["excluded_path_count"], 2);
    let excluded_paths = payload["boundary_debug"]["excluded_paths"]
        .as_array()
        .expect("excluded paths should be an array");
    assert!(excluded_paths.iter().any(|entry| {
        entry["path"] == "src/generated"
            && entry["kind"] == "directory"
            && entry["reason"] == "scan_policy_exclude_path"
            && entry["rule"] == "src/generated"
    }));
    assert!(excluded_paths.iter().any(|entry| {
        entry["path"] == "tests"
            && entry["kind"] == "directory"
            && entry["reason"] == "default_ignored_directory"
            && entry["rule"] == "tests"
    }));

    let mut normalized = payload.clone();
    normalize_contract_output(&mut normalized);
    assert_eq!(
        normalized,
        load_contract_json("lint_excluded_paths_debug.json")
    );
}

#[test]
fn ts_export_following_persists_and_resolves_relative_barrels() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create src");

    fs::write(
        project_root.join("src/auth.ts"),
        r#"
        export function login(username: string): string {
          return username;
        }

        export interface Session {
          token: string;
        }
    "#,
    )
    .expect("failed to write auth fixture");

    fs::write(
        project_root.join("src/index.ts"),
        r#"
        export { login as authenticate, Session as ActiveSession } from "./auth";
        export * from "./auth";
    "#,
    )
    .expect("failed to write barrel fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/index.ts",
            "--ts-export-following",
            "relative-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["ts_export_following"],
        "relative_only"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:function authenticate(username: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:interface ActiveSession"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export * from \"./auth\""
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("TS/JS export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn ts_export_following_workspace_only_persists_and_resolves_workspace_facades() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create src");

    fs::write(
        project_root.join("package.json"),
        r#"
        {
          "name": "@demo/sdk",
          "exports": {
            "./auth": "./src/auth.ts"
          }
        }
    "#,
    )
    .expect("failed to write package.json");

    fs::write(
        project_root.join("tsconfig.json"),
        r#"
        {
          "compilerOptions": {
            "baseUrl": ".",
            "paths": {
              "@/*": ["src/*"]
            }
          }
        }
    "#,
    )
    .expect("failed to write tsconfig.json");

    fs::write(
        project_root.join("src/auth.ts"),
        r#"
        export function login(username: string): string {
          return username;
        }
    "#,
    )
    .expect("failed to write auth fixture");

    fs::write(
        project_root.join("src/session.ts"),
        r#"
        export interface Session {
          token: string;
        }
    "#,
    )
    .expect("failed to write session fixture");

    fs::write(
        project_root.join("src/index.ts"),
        r#"
        export { login as authenticate } from "@demo/sdk/auth";
        export * from "@/session";
    "#,
    )
    .expect("failed to write barrel fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/index.ts",
            "--ts-export-following",
            "workspace-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["ts_export_following"],
        "workspace_only"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:function authenticate(username: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:interface Session"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export { login as authenticate } from \"@demo/sdk/auth\""
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export * from \"@/session\""
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("TS/JS export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn ts_export_following_workspace_only_prefers_conditioned_root_and_wildcard_exports() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src/features")).expect("failed to create src/features");
    fs::create_dir_all(project_root.join("dist/features")).expect("failed to create dist/features");

    fs::write(
        project_root.join("package.json"),
        r#"
        {
          "name": "@demo/sdk",
          "exports": {
            ".": {
              "default": "./dist/index.js",
              "import": "./src/root.ts"
            },
            "./features/*": {
              "default": "./dist/features/*.js",
              "import": "./src/features/*.ts"
            }
          }
        }
    "#,
    )
    .expect("failed to write package.json");

    fs::write(
        project_root.join("src/root.ts"),
        r#"
        export function createKit(name: string): string {
          return name;
        }
    "#,
    )
    .expect("failed to write root fixture");

    fs::write(
        project_root.join("src/features/session.ts"),
        r#"
        export interface SessionFeature {
          token: string;
        }
    "#,
    )
    .expect("failed to write feature fixture");

    fs::write(
        project_root.join("src/index.ts"),
        r#"
        export { createKit } from "@demo/sdk";
        export * from "@demo/sdk/features/session";
    "#,
    )
    .expect("failed to write barrel fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/index.ts",
            "--ts-export-following",
            "workspace-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:function createKit(name: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:interface SessionFeature"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("dist/index.js")
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("dist/features")
    }));
}

#[test]
fn ts_export_following_workspace_only_resolves_package_imports_maps() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src/internal/features"))
        .expect("failed to create src/internal/features");
    fs::create_dir_all(project_root.join("dist/internal/features"))
        .expect("failed to create dist/internal/features");

    fs::write(
        project_root.join("package.json"),
        r##"
        {
          "name": "@demo/sdk",
          "imports": {
            "#core": {
              "default": "./dist/internal/core.js",
              "import": "./src/internal/core.ts"
            },
            "#features/*": {
              "default": "./dist/internal/features/*.js",
              "import": "./src/internal/features/*.ts"
            }
          }
        }
    "##,
    )
    .expect("failed to write package.json");

    fs::write(
        project_root.join("src/internal/core.ts"),
        r#"
        export function boot(target: string): string {
          return target;
        }
    "#,
    )
    .expect("failed to write core fixture");

    fs::write(
        project_root.join("src/internal/features/session.ts"),
        r#"
        export interface InternalSession {
          token: string;
        }
    "#,
    )
    .expect("failed to write feature fixture");

    fs::write(
        project_root.join("src/index.ts"),
        r##"
        export { boot } from "#core";
        export * from "#features/session";
    "##,
    )
    .expect("failed to write barrel fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/index.ts",
            "--ts-export-following",
            "workspace-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:function boot(target: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:interface InternalSession"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export { boot } from \"#core\""
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export * from \"#features/session\""
    }));
}

#[test]
fn ts_export_following_workspace_only_resolves_monorepo_package_self_references() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("packages/sdk/src"))
        .expect("failed to create packages/sdk/src");

    fs::write(
        project_root.join("package.json"),
        r#"
        {
          "private": true,
          "workspaces": ["packages/*"]
        }
    "#,
    )
    .expect("failed to write monorepo package.json");

    fs::write(
        project_root.join("packages/sdk/package.json"),
        r#"
        {
          "name": "@demo/sdk",
          "exports": {
            "./auth": "./src/auth.ts"
          }
        }
    "#,
    )
    .expect("failed to write package fixture");

    fs::write(
        project_root.join("packages/sdk/src/auth.ts"),
        r#"
        export function login(username: string): string {
          return username;
        }
    "#,
    )
    .expect("failed to write auth fixture");

    fs::write(
        project_root.join("packages/sdk/src/index.ts"),
        r#"
        export { login as authenticate } from "@demo/sdk/auth";
    "#,
    )
    .expect("failed to write index fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "packages/sdk/src/index.ts",
            "--ts-export-following",
            "workspace-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["ts_export_following"],
        "workspace_only"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "packages/sdk/src/index.ts"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "ts/js:function authenticate(username: string): string"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ts/js:export { login as authenticate } from \"@demo/sdk/auth\""
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("TS/JS export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn ts_export_following_workspace_only_covers_release_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("release_ts_workspace");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "packages/sdk/src/index.ts",
            "--ts-export-following",
            "workspace-only",
        ])
        .assert()
        .success()
        .stdout(contains("TS/JS export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["ts_export_following"],
        "workspace_only"
    );
    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "packages/sdk/src/index.ts"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "ts/js:function authenticate(username: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "packages/sdk/src/index.ts"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "ts/js:interface Session"
    }));
    assert!(!inventory.iter().any(|entry| {
        let signature = entry["signature"]
            .as_str()
            .expect("signature should be a string");
        signature == "ts/js:export { login as authenticate } from \"@demo/sdk/auth\""
            || signature == "ts/js:export * from \"#session\""
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("TS/JS export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn go_export_following_package_only_persists_and_expands_package_siblings() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create src");

    fs::write(
        project_root.join("src/api.go"),
        r#"
        package demo

        func Connect(target string) error {
            return nil
        }
    "#,
    )
    .expect("failed to write go api fixture");

    fs::write(
        project_root.join("src/types.go"),
        r#"
        package demo

        type Session struct {
            Token string
        }
    "#,
    )
    .expect("failed to write go types fixture");

    fs::write(
        project_root.join("src/api_test.go"),
        r#"
        package demo

        const TestHelper string = "ignored"
    "#,
    )
    .expect("failed to write go test fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/api.go",
            "--go-export-following",
            "package-only",
        ])
        .assert()
        .success()
        .stdout(contains("Go export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["go_export_following"],
        "package_only"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/types.go"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "go:type Session struct"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("TestHelper")
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Go export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn rust_export_following_public_modules_persists_and_expands_rooted_lib_rs_modules() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src/facade")).expect("failed to create rust facade dir");

    fs::write(
        project_root.join("src/lib.rs"),
        r#"
        pub fn handshake(version: u32) -> bool { version > 0 }

        pub mod api;
        mod internal;

        pub mod facade {
            pub mod http;
        }
    "#,
    )
    .expect("failed to write rust root fixture");

    fs::write(
        project_root.join("src/api.rs"),
        r#"
        pub struct Session;
    "#,
    )
    .expect("failed to write rust api fixture");

    fs::write(
        project_root.join("src/internal.rs"),
        r#"
        pub struct Hidden;
    "#,
    )
    .expect("failed to write rust internal fixture");

    fs::write(
        project_root.join("src/facade/http.rs"),
        r#"
        pub fn respond(status: u16) -> bool { status > 0 }
    "#,
    )
    .expect("failed to write rust nested fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/lib.rs",
            "--rust-export-following",
            "public-modules",
        ])
        .assert()
        .success()
        .stdout(contains("Rust export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["rust_export_following"],
        "public_modules"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/api.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct Session"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/facade/http.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn respond(status: u16) -> bool"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/internal.rs"
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Rust export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn rust_export_following_public_modules_resolves_direct_pub_use_facades() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create rust src dir");

    fs::write(
        project_root.join("src/lib.rs"),
        r#"
        pub use internal::{Hidden as Visible, connect as open};

        mod internal;
    "#,
    )
    .expect("failed to write rust root fixture");

    fs::write(
        project_root.join("src/internal.rs"),
        r#"
        pub struct Hidden;

        impl Hidden {
            pub fn ping(&self) -> bool { true }
        }

        pub fn connect(target: u32) -> bool { target > 0 }
    "#,
    )
    .expect("failed to write rust internal fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/lib.rs",
            "--rust-export-following",
            "public-modules",
        ])
        .assert()
        .success()
        .stdout(contains("Rust export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct Visible"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:impl-fn Visible::ping(&self) -> bool"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn open(target: u32) -> bool"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("Hidden")
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/internal.rs"
    }));
}

#[test]
fn rust_export_following_public_modules_resolves_chained_pub_use_facades() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create rust src dir");

    fs::write(
        project_root.join("src/lib.rs"),
        r#"
        pub use facade::{PublicSession as Session, open as connect};
        pub use facade::*;

        pub mod facade;
        mod internal;
    "#,
    )
    .expect("failed to write rust root fixture");

    fs::write(
        project_root.join("src/facade.rs"),
        r#"
        pub use crate::internal::{Hidden as PublicSession, start as open};
    "#,
    )
    .expect("failed to write rust facade fixture");

    fs::write(
        project_root.join("src/internal.rs"),
        r#"
        pub struct Hidden;

        impl Hidden {
            pub fn ping(&self) -> bool { true }
        }

        pub fn start(target: u32) -> bool { target > 0 }
    "#,
    )
    .expect("failed to write rust internal fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/lib.rs",
            "--rust-export-following",
            "public-modules",
        ])
        .assert()
        .success()
        .stdout(contains("Rust export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct Session"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:impl-fn Session::ping(&self) -> bool"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn connect(target: u32) -> bool"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct PublicSession"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn open(target: u32) -> bool"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("Hidden")
    }));
}

#[test]
fn rust_workspace_members_persist_and_resolve_cross_crate_reexports() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("app/src")).expect("failed to create app/src");
    fs::create_dir_all(project_root.join("shared/src")).expect("failed to create shared/src");

    fs::write(
        project_root.join("app/Cargo.toml"),
        r#"
        [package]
        name = "app"
    "#,
    )
    .expect("failed to write app Cargo.toml");

    fs::write(
        project_root.join("shared/Cargo.toml"),
        r#"
        [package]
        name = "shared-contract"
    "#,
    )
    .expect("failed to write shared Cargo.toml");

    fs::write(
        project_root.join("app/src/lib.rs"),
        r#"
        pub use shared_contract::{Hidden as Session, connect as open};
    "#,
    )
    .expect("failed to write app rust root fixture");

    fs::write(
        project_root.join("shared/src/lib.rs"),
        r#"
        pub struct Hidden;

        impl Hidden {
            pub fn ping(&self) -> bool { true }
        }

        pub fn connect(target: u32) -> bool { target > 0 }
    "#,
    )
    .expect("failed to write shared rust fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "app/src/lib.rs",
            "--rust-export-following",
            "public-modules",
            "--rust-workspace-member",
            "shared",
        ])
        .assert()
        .success()
        .stdout(contains("Rust export following"))
        .stdout(contains("Rust workspace members"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["rust_workspace_members"][0],
        "shared"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct Session"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:impl-fn Session::ping(&self) -> bool"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn open(target: u32) -> bool"
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Rust export following"))
    .stdout(contains("Rust workspace members"))
    .stdout(contains("Lint passed"));
}

#[test]
fn rust_workspace_members_cover_deeper_workspace_facade_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("release_rust_workspace");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "app/src/lib.rs",
            "--rust-export-following",
            "public-modules",
            "--rust-workspace-member",
            "sdk",
            "--rust-workspace-member",
            "shared",
        ])
        .assert()
        .success()
        .stdout(contains("Rust export following"))
        .stdout(contains("Rust workspace members"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    let members = generated["scan_policy"]["rust_workspace_members"]
        .as_array()
        .expect("workspace members should be an array");
    assert_eq!(members.len(), 2);
    assert_eq!(members[0], "sdk");
    assert_eq!(members[1], "shared");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:struct PublicSession"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:impl-fn PublicSession::ping(&self) -> bool"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/src/lib.rs"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "rust:fn open(target: u32) -> bool"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("Hidden")
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Rust export following"))
    .stdout(contains("Rust workspace members"))
    .stdout(contains("Lint passed"));
}

#[test]
fn python_module_roots_persist_and_enable_cross_module_python_exports() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("app/pkg")).expect("failed to create python package");

    fs::write(
        project_root.join("app/pkg/core.py"),
        r#"
        __all__ = ("login",)

        def login(username: str) -> str:
            return username
    "#,
    )
    .expect("failed to write python core fixture");

    fs::write(
        project_root.join("app/api.py"),
        r#"
        from pkg.core import __all__ as CORE_EXPORTS
        from pkg.core import *

        __all__ = CORE_EXPORTS
    "#,
    )
    .expect("failed to write python facade fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--python-export-following",
            "roots-only",
            "--python-module-root",
            "app",
        ])
        .assert()
        .success()
        .stdout(contains("Python export following"))
        .stdout(contains("Python module roots"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(
        generated["scan_policy"]["python_export_following"],
        "roots_only"
    );
    assert_eq!(generated["scan_policy"]["python_module_roots"][0], "app");
    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "python:from pkg.core import login"
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Python export following"))
    .stdout(contains("Python module roots"))
    .stdout(contains("Lint passed"));
}

#[test]
fn python_module_roots_cover_multi_root_release_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("release_python_multi_root");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "app/api.py",
            "--python-export-following",
            "roots-only",
            "--python-module-root",
            "app",
            "--python-module-root",
            "services",
        ])
        .assert()
        .success()
        .stdout(contains("Python export following"))
        .stdout(contains("Python module roots"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    let roots = generated["scan_policy"]["python_module_roots"]
        .as_array()
        .expect("python module roots should be an array");
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0], "app");
    assert_eq!(roots[1], "services");

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/api.py"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "python:from service_api import authorize"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/api.py"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "python:from service_api import SessionToken"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "app/api.py"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "python:def login(username: str) -> str"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "services/internal/auth.py"
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Python export following"))
    .stdout(contains("Python module roots"))
    .stdout(contains("Lint passed"));
}

#[test]
fn ruby_and_lua_export_following_modes_persist_and_shape_runtime_exports() {
    let temp = TempWorkspace::new();
    let project_root = temp.path().join("project");
    fs::create_dir_all(project_root.join("src")).expect("failed to create src");

    fs::write(
        project_root.join("src/api.rb"),
        r#"
        module Demo
          SECRET = "hidden"
          private_constant :SECRET

          module_function

          def build(token)
            token
          end
        end
    "#,
    )
    .expect("failed to write ruby fixture");

    fs::write(
        project_root.join("src/api.luau"),
        r#"
        export type Session = {
            token: string,
        }

        function connect(target: string): boolean
            return target ~= ""
        end
    "#,
    )
    .expect("failed to write luau fixture");

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--ruby-export-following",
            "off",
            "--lua-export-following",
            "returned-root-only",
        ])
        .assert()
        .success()
        .stdout(contains("Lua export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert_eq!(generated["scan_policy"]["ruby_export_following"], "off");
    assert_eq!(
        generated["scan_policy"]["lua_export_following"],
        "returned_root_only"
    );

    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ruby:const Demo::SECRET"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ruby:def Demo#build(token)"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "ruby:def Demo.build(token)"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "luau:export type Session={ token: string }"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            == "luau:function connect(target: string): boolean"
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Ruby export following"))
    .stdout(contains("Lua export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn ruby_and_lua_export_following_cover_release_fixture() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("release_ruby_luau");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--ruby-export-following",
            "heuristic",
            "--lua-export-following",
            "returned-root-only",
        ])
        .assert()
        .success()
        .stdout(contains("Lua export following"));

    let generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    assert!(generated["scan_policy"]["ruby_export_following"].is_null());
    assert_eq!(
        generated["scan_policy"]["lua_export_following"],
        "returned_root_only"
    );
    let inventory = generated["evidence"]["public_api_inventory"]
        .as_array()
        .expect("public api inventory should be an array");
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/api.rb"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "ruby:def Demo#build(token)"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("SECRET")
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/runtime.luau"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "luau:function Runtime.connect(target: string): boolean"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/runtime.luau"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "luau:function Runtime:refresh(token: string): string"
    }));
    assert!(inventory.iter().any(|entry| {
        entry["file"].as_str().expect("file should be a string") == "src/runtime.luau"
            && entry["signature"]
                .as_str()
                .expect("signature should be a string")
                == "luau:export type Session={ token: string }"
    }));
    assert!(!inventory.iter().any(|entry| {
        entry["signature"]
            .as_str()
            .expect("signature should be a string")
            .contains("leak")
    }));

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lua export following"))
    .stdout(contains("Lint passed"));
}

#[test]
fn lint_accepts_legacy_rust_signature_format_and_generate_rewrites_it() {
    let temp = TempWorkspace::new();
    let fixture_project = fixtures_root().join("generator_project");
    let project_root = temp.path().join("project");
    copy_dir_recursive(&fixture_project, &project_root);

    let manifest_path = temp.path().join("mvs.json");

    let mut generate = binary_cmd();
    generate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/lib.rs",
            "--public-api-include",
            "rust:fn *",
        ])
        .assert()
        .success();

    let mut generated: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest should be valid JSON");
    let legacy_signature = "rust:fn fn handshake(version: u32) -> bool";
    generated["evidence"]["public_api_inventory"] = serde_json::json!([
        {
            "file": "src/lib.rs",
            "signature": legacy_signature
        }
    ]);
    generated["evidence"]["public_api_hash"] =
        Value::String(hash_items([format!("src/lib.rs|{legacy_signature}")]));

    fs::write(
        &manifest_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&generated).expect("failed to serialize manifest")
        ),
    )
    .expect("failed to write legacy-format manifest");

    let mut lint = binary_cmd();
    lint.args([
        "lint",
        "--root",
        project_root.to_str().expect("non-utf8 path"),
        "--manifest",
        manifest_path.to_str().expect("non-utf8 path"),
    ])
    .assert()
    .success()
    .stdout(contains("Lint passed"));

    let mut regenerate = binary_cmd();
    regenerate
        .args([
            "generate",
            "--root",
            project_root.to_str().expect("non-utf8 path"),
            "--manifest",
            manifest_path.to_str().expect("non-utf8 path"),
            "--context",
            "cli",
            "--public-api-root",
            "src/lib.rs",
            "--public-api-include",
            "rust:fn *",
        ])
        .assert()
        .success();

    let rewritten: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read rewritten manifest"),
    )
    .expect("rewritten manifest should be valid JSON");
    assert_eq!(rewritten["identity"]["mvs"], "0.1.0.0-cli");
    assert_eq!(rewritten["identity"]["prot"], 0);
    assert_eq!(rewritten["identity"]["fix"], 0);
    assert_eq!(rewritten["$schema"], "https://mvs.dev/schema/v3");
    assert_eq!(
        rewritten["evidence"]["public_api_inventory"][0]["signature"],
        "rust:fn handshake(version: u32) -> bool"
    );
}

#[test]
fn doctor_json_includes_version_and_compatibility_fields() {
    let output = binary_cmd()
        .args(["doctor", "--format", "json", "--root", "."])
        .output()
        .expect("doctor should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let payload: Value = serde_json::from_slice(&output.stdout).expect("doctor json should parse");
    assert_eq!(payload["command"], "doctor");
    assert!(payload["version"].is_string());
    assert!(payload["current_exe"].is_string());
    assert!(payload["repo_slug"].is_string());
    assert!(payload["github_latest_release_url"].is_string());
    assert!(payload["self_update_install"].is_string());
    assert!(payload["tools"].is_object());
}

#[test]
fn convert_version_auto_detects_semver_and_maps_default_axes() {
    let output = binary_cmd()
        .args([
            "convert-version",
            "--version",
            "1.4.2",
            "--context",
            "cli",
            "--format",
            "json",
        ])
        .output()
        .expect("convert-version should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("convert-version json should parse");
    assert_eq!(payload["command"], "convert-version");
    assert_eq!(payload["scheme"], "semver");
    assert_eq!(payload["scheme_forced"], false);
    assert_eq!(payload["mapping_source"], "default");
    assert_eq!(payload["axes"]["arch"], 1);
    assert_eq!(payload["axes"]["feat"], 4);
    assert_eq!(payload["axes"]["prot"], 0);
    assert_eq!(payload["axes"]["fix"], 2);
    assert_eq!(payload["identity"], "1.4.0.2-cli");
    assert_eq!(payload["semver_projection"], "1.4.2");
}

#[test]
fn convert_version_pep440_epoch_folds_into_arch_and_prot_override_applies() {
    let output = binary_cmd()
        .args([
            "convert-version",
            "--version",
            "1!2.3.4rc1",
            "--prot",
            "9",
            "--format",
            "json",
        ])
        .output()
        .expect("convert-version should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("convert-version json should parse");
    assert_eq!(payload["scheme"], "pep440");
    assert_eq!(payload["epoch"], 1);
    assert_eq!(payload["prerelease"], "rc1");
    // major(2) + epoch(1) folded into arch, prot overridden to 9.
    assert_eq!(payload["axes"]["arch"], 3);
    assert_eq!(payload["axes"]["prot"], 9);
}

#[test]
fn convert_version_custom_scheme_requires_named_regex_groups() {
    let output = binary_cmd()
        .args([
            "convert-version",
            "--version",
            "R7-F12-P3",
            "--scheme",
            "custom",
            "--scheme-regex",
            r"R(?P<arch>\d+)-F(?P<feat>\d+)-P(?P<prot>\d+)",
            "--format",
            "json",
        ])
        .output()
        .expect("convert-version should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("convert-version json should parse");
    assert_eq!(payload["scheme"], "custom");
    assert_eq!(payload["scheme_forced"], true);
    assert_eq!(payload["axes"]["arch"], 7);
    assert_eq!(payload["axes"]["feat"], 12);
    assert_eq!(payload["axes"]["prot"], 3);
}

#[test]
fn convert_version_unparseable_input_fails_with_scheme_exit_code() {
    let output = binary_cmd()
        .args(["convert-version", "--version", "not-a-version"])
        .output()
        .expect("convert-version should run");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(82));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("could not auto-detect"));
}

// ── migrate ───────────────────────────────────────────────────────────────

fn run_git_in(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap_or_else(|error| panic!("failed to run git {args:?}: {error}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A minimal legacy Rust project: `Cargo.toml` at `1.2.3`, tagged `v1.2.3`.
fn init_migrate_fixture(root: &Path) {
    run_git_in(root, &["init", "-q", "-b", "main"]);
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.2.3\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src").join("lib.rs"), "pub fn hello() {}\n").unwrap();
    run_git_in(root, &["add", "-A"]);
    run_git_in(root, &["commit", "-q", "-m", "v1.2.3"]);
    run_git_in(root, &["tag", "v1.2.3"]);
}

fn skip_without_git() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .map(|o| !o.status.success())
        .unwrap_or(true)
}

#[test]
fn migrate_detect_reports_git_tags_and_version_sources() {
    if skip_without_git() {
        eprintln!("skipping: git not available");
        return;
    }
    let temp = TempWorkspace::new();
    init_migrate_fixture(temp.path());

    let output = binary_cmd()
        .args(["migrate", "detect", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate detect should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("migrate detect json should parse");
    assert_eq!(payload["is_git_repo"], true);
    assert_eq!(payload["tag_count"], 1);
    assert_eq!(payload["latest_tag"], "v1.2.3");
    assert_eq!(payload["detected_scheme"], "semver");
    assert_eq!(payload["version_sources"][0]["path"], "Cargo.toml");
    assert_eq!(payload["version_sources"][0]["current_version"], "1.2.3");
    assert_eq!(payload["version_sources_agree"], true);
}

#[test]
fn migrate_plan_previews_without_writing_any_file() {
    if skip_without_git() {
        eprintln!("skipping: git not available");
        return;
    }
    let temp = TempWorkspace::new();
    init_migrate_fixture(temp.path());

    let output = binary_cmd()
        .args(["migrate", "plan", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate plan should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("migrate plan json should parse");
    assert_eq!(payload["source_version"], "v1.2.3");
    assert_eq!(payload["source_label"], "latest_git_tag");
    assert_eq!(payload["scheme"], "semver");
    assert_eq!(payload["axes"]["arch"], 1);
    assert_eq!(payload["axes"]["feat"], 2);
    assert_eq!(payload["axes"]["fix"], 3);
    assert_eq!(payload["identity"], "1.2.0.3-cli");
    assert_eq!(payload["invariant_ok"], true);

    assert!(!temp.path().join("mvs.json").exists());
}

#[test]
fn migrate_apply_then_rollback_round_trips_cleanly() {
    if skip_without_git() {
        eprintln!("skipping: git not available");
        return;
    }
    let temp = TempWorkspace::new();
    init_migrate_fixture(temp.path());
    let original_cargo_toml = fs::read_to_string(temp.path().join("Cargo.toml")).unwrap();

    let apply_output = binary_cmd()
        .args(["migrate", "apply", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate apply should run");
    assert!(
        apply_output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&apply_output.stderr)
    );
    let apply_payload: Value =
        serde_json::from_slice(&apply_output.stdout).expect("migrate apply json should parse");
    assert_eq!(apply_payload["identity"], "1.2.0.3-cli");

    let manifest_path = temp.path().join("mvs.json");
    assert!(manifest_path.exists());
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    assert_eq!(manifest["identity"]["mvs"], "1.2.0.3-cli");
    assert_eq!(
        manifest["release"]["version_files"][0]["path"],
        "Cargo.toml"
    );
    assert!(temp
        .path()
        .join(".mvs")
        .join("migration-snapshot.json")
        .exists());
    // Cargo.toml was already at the projected SemVer, so apply shouldn't rewrite it.
    assert_eq!(
        fs::read_to_string(temp.path().join("Cargo.toml")).unwrap(),
        original_cargo_toml
    );

    // Re-running apply without --force must fail rather than clobber the manifest.
    let second_apply = binary_cmd()
        .args(["migrate", "apply", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("second migrate apply should run");
    assert!(!second_apply.status.success());
    assert_eq!(second_apply.status.code(), Some(83));

    let rollback_output = binary_cmd()
        .args(["migrate", "rollback", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate rollback should run");
    assert!(
        rollback_output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rollback_output.stderr)
    );

    assert!(!manifest_path.exists());
    assert!(!temp
        .path()
        .join(".mvs")
        .join("migration-snapshot.json")
        .exists());
    assert_eq!(
        fs::read_to_string(temp.path().join("Cargo.toml")).unwrap(),
        original_cargo_toml
    );

    // A second rollback has nothing left to restore.
    let second_rollback = binary_cmd()
        .args(["migrate", "rollback", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("second migrate rollback should run");
    assert!(!second_rollback.status.success());
    assert_eq!(second_rollback.status.code(), Some(83));
}

#[test]
fn migrate_backfill_reports_transitions_between_tags() {
    if skip_without_git() {
        eprintln!("skipping: git not available");
        return;
    }
    let temp = TempWorkspace::new();
    let root = temp.path();
    run_git_in(root, &["init", "-q", "-b", "main"]);

    fs::write(
        root.join("lib.rs"),
        "/// @mvs-protocol(\"core\")\npub fn core_fn() {}\n",
    )
    .unwrap();
    run_git_in(root, &["add", "-A"]);
    run_git_in(root, &["commit", "-q", "-m", "v1.0.0"]);
    run_git_in(root, &["tag", "v1.0.0"]);

    fs::write(root.join("lib.rs"), "pub fn core_fn() {}\n").unwrap();
    run_git_in(root, &["add", "-A"]);
    run_git_in(root, &["commit", "-q", "-m", "v1.0.1"]);
    run_git_in(root, &["tag", "v1.0.1"]);

    let output = binary_cmd()
        .args(["migrate", "backfill", "--root", ".", "--format", "json"])
        .current_dir(root)
        .output()
        .expect("migrate backfill should run");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value =
        serde_json::from_slice(&output.stdout).expect("migrate backfill json should parse");
    assert_eq!(payload["resolved_scheme"], "semver");
    assert_eq!(payload["violation_count"], 1);
    let transition = &payload["transitions"][0];
    assert_eq!(transition["from_tag"], "v1.0.0");
    assert_eq!(transition["to_tag"], "v1.0.1");
    assert_eq!(transition["bump_level"], "patch");
    assert_eq!(transition["protocols_removed"], 1);
    assert!(transition["violation"].is_string());
}

// ── suggest-decorators ───────────────────────────────────────────────────

#[test]
fn suggest_decorators_previews_then_writes_then_is_idempotent() {
    let temp = TempWorkspace::new();
    fs::create_dir_all(temp.path().join("src/auth")).unwrap();
    fs::write(temp.path().join("src/auth/login.rs"), "pub fn login() {}\n").unwrap();
    fs::write(
        temp.path().join("src/auth/logout.rs"),
        "pub fn logout() {}\n",
    )
    .unwrap();

    let preview = binary_cmd()
        .args(["suggest-decorators", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("suggest-decorators preview should run");
    assert!(
        preview.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let preview_payload: Value =
        serde_json::from_slice(&preview.stdout).expect("suggest-decorators json should parse");
    assert_eq!(preview_payload["status"], "suggested");
    assert_eq!(preview_payload["write"], false);
    assert_eq!(
        preview_payload["protocol_suggestions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        preview_payload["feature_suggestions"][0]["directory"],
        "src/auth"
    );
    assert_eq!(preview_payload["feature_suggestions"][0]["name"], "auth");
    // Preview must not touch the files.
    assert_eq!(
        fs::read_to_string(temp.path().join("src/auth/login.rs")).unwrap(),
        "pub fn login() {}\n"
    );

    let write_output = binary_cmd()
        .args([
            "suggest-decorators",
            "--root",
            ".",
            "--write",
            "--format",
            "json",
        ])
        .current_dir(temp.path())
        .output()
        .expect("suggest-decorators --write should run");
    assert!(
        write_output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&write_output.stderr)
    );
    let write_payload: Value =
        serde_json::from_slice(&write_output.stdout).expect("suggest-decorators json should parse");
    assert_eq!(write_payload["status"], "written");
    assert!(write_payload["protocol_suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["written"] == true));

    let login_contents = fs::read_to_string(temp.path().join("src/auth/login.rs")).unwrap();
    assert!(login_contents.contains("/// @mvs-protocol(\"auth_login\")"));
    assert!(login_contents.contains("/// @mvs-feature(\"auth\")"));
    assert!(login_contents.contains("pub fn login() {}"));
    let logout_contents = fs::read_to_string(temp.path().join("src/auth/logout.rs")).unwrap();
    assert!(logout_contents.contains("/// @mvs-protocol(\"auth_logout\")"));

    // Second run: nothing left to suggest.
    let second = binary_cmd()
        .args(["suggest-decorators", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("second suggest-decorators run should succeed");
    assert!(second.status.success());
    let second_payload: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(second_payload["status"], "no_suggestions");
}

// ── range ────────────────────────────────────────────────────────────────

fn manifest_with_history(path: &Path) {
    use mvs_manager::mvs::manifest::{HistoryEntry, Identity, Manifest};

    let mut manifest = Manifest::default_for_context("cli");
    manifest.identity = Identity {
        mvs: Identity::format_mvs(2, 3, 1, 4, "cli"),
        arch: 2,
        feat: 3,
        prot: 1,
        fix: 4,
        cont: "cli".to_string(),
    };
    manifest.compatibility.host_range.min_prot = 0;
    manifest.compatibility.host_range.max_prot = 1;
    manifest.history = vec![
        HistoryEntry {
            mvs: Identity::format_mvs(2, 0, 0, 0, "cli"),
            arch: 2,
            feat: 0,
            prot: 0,
            fix: 0,
            cont: "cli".to_string(),
            reasons: vec!["initial".to_string()],
            classification: mvs_manager::mvs::manifest::HistoryClassification::default(),
            changed_at_unix: 1,
        },
        HistoryEntry {
            mvs: Identity::format_mvs(2, 1, 1, 0, "cli"),
            arch: 2,
            feat: 1,
            prot: 1,
            fix: 0,
            cont: "cli".to_string(),
            reasons: vec!["protocol change".to_string()],
            classification: mvs_manager::mvs::manifest::HistoryClassification::default(),
            changed_at_unix: 2,
        },
        HistoryEntry {
            mvs: Identity::format_mvs(2, 3, 1, 4, "cli"),
            arch: 2,
            feat: 3,
            prot: 1,
            fix: 4,
            cont: "cli".to_string(),
            reasons: vec!["feature additions".to_string()],
            classification: mvs_manager::mvs::manifest::HistoryClassification::default(),
            changed_at_unix: 3,
        },
    ];
    manifest
        .write(path)
        .expect("failed to write fixture manifest");
}

#[test]
fn range_resolves_bounded_and_open_ended_constraints_from_history() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    // PROT 0 only matches the very first entry, bounded above by the next
    // entry where PROT left that range.
    let bounded = binary_cmd()
        .args([
            "range",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--min-prot",
            "0",
            "--max-prot",
            "0",
            "--for",
            "npm,cargo,pip,maven",
            "--format",
            "json",
        ])
        .output()
        .expect("range should run");
    assert!(
        bounded.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&bounded.stderr)
    );
    let bounded_payload: Value = serde_json::from_slice(&bounded.stdout).unwrap();
    assert_eq!(bounded_payload["lower_bound"], "2.0.0");
    assert_eq!(bounded_payload["upper_bound"], "2.1.0");
    assert_eq!(bounded_payload["matched_versions"], 1);
    let constraints = bounded_payload["constraints"].as_array().unwrap();
    assert_eq!(constraints[0]["ecosystem"], "npm");
    assert_eq!(constraints[0]["constraint"], ">=2.0.0 <2.1.0");
    assert_eq!(constraints[1]["constraint"], ">=2.0.0, <2.1.0");
    assert_eq!(constraints[2]["constraint"], ">=2.0.0,<2.1.0");
    assert_eq!(constraints[3]["constraint"], "[2.0.0,2.1.0)");

    // --host uses compatibility.host_range (0..=1) and reaches the current
    // (still-PROT-1) version, so the range is open-ended.
    let open = binary_cmd()
        .args([
            "range",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--host",
            "--for",
            "npm",
            "--format",
            "json",
        ])
        .output()
        .expect("range --host should run");
    assert!(open.status.success());
    let open_payload: Value = serde_json::from_slice(&open.stdout).unwrap();
    assert_eq!(open_payload["source"], "compatibility.host_range");
    assert_eq!(open_payload["lower_bound"], "2.0.0");
    assert!(open_payload["upper_bound"].is_null());
    assert_eq!(open_payload["constraints"][0]["constraint"], ">=2.0.0");
}

#[test]
fn range_rejects_conflicting_and_missing_bound_flags() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    let missing = binary_cmd()
        .args([
            "range",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--for",
            "npm",
        ])
        .output()
        .expect("range should run");
    assert!(!missing.status.success());
    assert_eq!(missing.status.code(), Some(85));

    let conflicting = binary_cmd()
        .args([
            "range",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--min-prot",
            "0",
            "--max-prot",
            "0",
            "--host",
            "--for",
            "npm",
        ])
        .output()
        .expect("range should run");
    assert!(!conflicting.status.success());
    assert_eq!(conflicting.status.code(), Some(85));
}

// ── golden contract fixtures for phase 1-5 commands ─────────────────────────

#[test]
fn convert_version_json_matches_golden_contract_fixture() {
    let output = binary_cmd()
        .args([
            "convert-version",
            "--version",
            "1.4.2",
            "--context",
            "cli",
            "--format",
            "json",
        ])
        .output()
        .expect("convert-version should run");
    assert!(output.status.success());
    let payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload, load_contract_json("convert_version_semver.json"));
}

#[test]
fn range_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    let output = binary_cmd()
        .args([
            "range",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--min-prot",
            "0",
            "--max-prot",
            "0",
            "--for",
            "npm,cargo,pip,maven",
            "--format",
            "json",
        ])
        .output()
        .expect("range should run");
    assert!(output.status.success());
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("range_bounded.json"));
}

fn sync_fixture_workspace(temp: &TempWorkspace) -> PathBuf {
    use mvs_manager::mvs::manifest::{
        Identity, Manifest, VersionFileEntry, VersionFileKind, VersionProjection,
    };

    fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.1.1\"\nedition = \"2021\"\n",
    )
    .unwrap();

    let mut manifest = Manifest::default_for_context("cli");
    manifest.identity = Identity {
        mvs: Identity::format_mvs(2, 1, 0, 1, "cli"),
        arch: 2,
        feat: 1,
        prot: 0,
        fix: 1,
        cont: "cli".to_string(),
    };
    manifest.release.version_files = vec![VersionFileEntry {
        path: "Cargo.toml".to_string(),
        kind: VersionFileKind::CargoToml,
        projection: VersionProjection::Semver,
    }];

    let manifest_path = temp.path().join("mvs.json");
    manifest.write(&manifest_path).unwrap();
    manifest_path
}

#[test]
fn sync_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let manifest_path = sync_fixture_workspace(&temp);

    let output = binary_cmd()
        .args([
            "sync",
            "--root",
            temp.path().to_str().unwrap(),
            "--manifest",
            manifest_path.file_name().unwrap().to_str().unwrap(),
            "--check",
            "--format",
            "json",
        ])
        .output()
        .expect("sync should run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("sync_in_sync.json"));
}

#[test]
fn lint_advisory_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);

    binary_cmd()
        .args([
            "generate",
            "--root",
            project_root.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let api_file = project_root.join("src/api.ts");
    let updated = format!(
        "{}\nexport function rotateToken(token: string): string {{ return token; }}\n",
        fs::read_to_string(&api_file).unwrap()
    );
    fs::write(&api_file, updated).unwrap();

    let output = binary_cmd()
        .args([
            "lint",
            "--root",
            project_root.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--advisory",
            "--format",
            "json",
        ])
        .output()
        .expect("lint --advisory should run");
    assert!(output.status.success());
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("lint_advisory_drift.json"));
}

#[test]
fn suggest_decorators_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    fs::create_dir_all(temp.path().join("src/auth")).unwrap();
    fs::write(temp.path().join("src/auth/login.rs"), "pub fn login() {}\n").unwrap();
    fs::write(
        temp.path().join("src/auth/logout.rs"),
        "pub fn logout() {}\n",
    )
    .unwrap();

    let output = binary_cmd()
        .args(["suggest-decorators", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("suggest-decorators should run");
    assert!(output.status.success());
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(
        payload,
        load_contract_json("suggest_decorators_preview.json")
    );
}

/// A small, fully deterministic git repo for the `migrate` golden fixtures:
/// explicit, day-spaced commit dates so `--sort=creatordate` tag ordering
/// can never depend on how fast the test happens to run.
fn init_deterministic_migrate_repo(root: &Path) {
    fn commit_at(root: &Path, message: &str, date: &str) {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["commit", "-q", "-m", message])
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .status()
            .expect("failed to run git commit");
        assert!(status.success());
    }
    fn run(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .status()
            .expect("failed to run git");
        assert!(status.success());
    }

    run(root, &["init", "-q", "-b", "main"]);
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("lib.rs"), "pub fn core_fn() {}\n").unwrap();
    run(root, &["add", "-A"]);
    commit_at(root, "v1.0.0", "2024-01-01T00:00:00");
    run(root, &["tag", "v1.0.0"]);

    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        root.join("lib.rs"),
        "pub fn core_fn() {}\n\npub fn extra_fn() {}\n",
    )
    .unwrap();
    run(root, &["add", "-A"]);
    commit_at(root, "v1.1.0", "2024-02-01T00:00:00");
    run(root, &["tag", "v1.1.0"]);
}

#[test]
fn migrate_detect_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    init_deterministic_migrate_repo(temp.path());

    let output = binary_cmd()
        .args(["migrate", "detect", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate detect should run");
    assert!(output.status.success());
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("migrate_detect.json"));
}

#[test]
fn migrate_plan_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    init_deterministic_migrate_repo(temp.path());

    let output = binary_cmd()
        .args([
            "migrate",
            "plan",
            "--root",
            ".",
            "--context",
            "lib",
            "--format",
            "json",
        ])
        .current_dir(temp.path())
        .output()
        .expect("migrate plan should run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("migrate_plan.json"));
}

#[test]
fn migrate_backfill_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    init_deterministic_migrate_repo(temp.path());

    let output = binary_cmd()
        .args(["migrate", "backfill", "--root", ".", "--format", "json"])
        .current_dir(temp.path())
        .output()
        .expect("migrate backfill should run");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("migrate_backfill.json"));
}

#[test]
fn semver_prints_bare_projection_for_scripting() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    let output = binary_cmd()
        .args(["semver", "--manifest", manifest_path.to_str().unwrap()])
        .output()
        .expect("semver should run");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "2.3.4\n");
}

#[test]
fn semver_single_target_with_prot_and_prerelease() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    let output = binary_cmd()
        .args([
            "semver",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--for",
            "git-tag",
            "--prerelease",
            "rc.1",
            "--with-prot",
            "--build",
            "sha.abc1234",
        ])
        .output()
        .expect("semver should run");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "v2.3.4-rc.1+prot.1.sha.abc1234\n"
    );
}

#[test]
fn semver_rejects_unknown_target_and_invalid_prerelease() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    for extra in [["--for", "nuget"], ["--prerelease", "rc_1"]] {
        let output = binary_cmd()
            .args(["semver", "--manifest", manifest_path.to_str().unwrap()])
            .args(extra)
            .output()
            .expect("semver should run");
        assert_eq!(output.status.code(), Some(86), "{extra:?}");
    }
}

#[test]
fn semver_json_matches_golden_contract_fixture() {
    let temp = TempWorkspace::new();
    let manifest_path = temp.path().join("mvs.json");
    manifest_with_history(&manifest_path);

    let output = binary_cmd()
        .args([
            "semver",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--for",
            "all",
            "--prerelease",
            "rc.1",
            "--with-prot",
            "--with-context",
            "--format",
            "json",
        ])
        .output()
        .expect("semver should run");
    assert!(output.status.success());
    let mut payload: Value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_contract_output(&mut payload);
    assert_eq!(payload, load_contract_json("semver_all_targets.json"));
}

fn write_check_manifest(path: &Path, arch: u64, prot: u64, requires_json: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("failed to create manifest directory");
    }
    let body = format!(
        r#"{{
  "$schema": "https://mvs.dev/schema/v3",
  "identity": {{
    "mvs": "{arch}.0.{prot}.0-lib",
    "arch": {arch},
    "feat": 0,
    "prot": {prot},
    "fix": 0,
    "cont": "lib"
  }}{requires_json}
}}
"#
    );
    fs::write(path, body).expect("failed to write check manifest");
}

#[test]
fn check_fails_when_upstream_prot_is_below_min_prot() {
    let temp = TempWorkspace::new();
    let root = temp.path();
    write_check_manifest(&root.join("vendor/upstream/mvs.json"), 1, 2, "");
    write_check_manifest(
        &root.join("mvs.json"),
        0,
        0,
        r#",
  "requires": [
    { "name": "upstream", "path": "vendor/upstream", "arch": 1, "min_prot": 3 }
  ]"#,
    );

    binary_cmd()
        .args([
            "check",
            "--root",
            root.to_str().expect("non-utf8 path"),
            "--manifest",
            root.join("mvs.json").to_str().expect("non-utf8 path"),
        ])
        .assert()
        .code(30)
        .stdout(contains("PROT >= 3"));
}

#[test]
fn check_fails_closed_when_the_upstream_manifest_is_missing() {
    let temp = TempWorkspace::new();
    let root = temp.path();
    write_check_manifest(
        &root.join("mvs.json"),
        0,
        0,
        r#",
  "requires": [
    { "name": "upstream", "path": "vendor/missing", "arch": 1, "min_prot": 0 }
  ]"#,
    );

    binary_cmd()
        .args([
            "check",
            "--root",
            root.to_str().expect("non-utf8 path"),
            "--manifest",
            root.join("mvs.json").to_str().expect("non-utf8 path"),
        ])
        .assert()
        .code(40)
        .stdout(contains("missing"));
}

#[test]
fn check_accepts_a_directory_package_and_an_open_upper_bound() {
    let temp = TempWorkspace::new();
    let root = temp.path();
    write_check_manifest(&root.join("vendor/upstream/mvs.json"), 1, 4, "");
    write_check_manifest(
        &root.join("mvs.json"),
        0,
        0,
        r#",
  "requires": [
    { "name": "upstream", "path": "vendor/upstream", "arch": 1, "min_prot": 3 }
  ]"#,
    );

    binary_cmd()
        .args([
            "check",
            "--root",
            root.to_str().expect("non-utf8 path"),
            "--manifest",
            root.join("mvs.json").to_str().expect("non-utf8 path"),
        ])
        .assert()
        .success()
        .stdout(contains("1 requirement"));
}

#[test]
fn editing_a_data_contract_fails_lint_and_leaves_arch_until_break() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let schema_dir = project_root.join("schemas");
    fs::create_dir_all(&schema_dir).expect("failed to create schemas");
    let schema_path = schema_dir.join("user.json");
    fs::write(
        &schema_path,
        "{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"string\"}}}\n",
    )
    .expect("failed to write schema");

    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
            "--data-contract-root",
            "schemas",
        ])
        .assert()
        .success();

    let before: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest json");
    assert_eq!(before["identity"]["arch"], 0);
    assert_eq!(
        before["evidence"]["data_contract_inventory"][0]["path"],
        "schemas/user.json"
    );
    let recorded_hash = before["evidence"]["data_contract_hash"]
        .as_str()
        .expect("data contract hash")
        .to_string();

    fs::write(
        &schema_path,
        "{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\"}}}\n",
    )
    .expect("failed to edit schema");

    binary_cmd()
        .args(["lint", "--root", root, "--manifest", manifest])
        .assert()
        .code(20)
        .stdout(contains("schemas/user.json"))
        .stdout(contains("--arch-break"));

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
        ])
        .assert()
        .success();

    let after_plain: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read manifest after plain generate"),
    )
    .expect("manifest json");
    assert_eq!(after_plain["identity"]["arch"], 0);
    assert_eq!(after_plain["evidence"]["data_contract_hash"], recorded_hash);

    binary_cmd()
        .args([
            "watch",
            "--root",
            root,
            "--manifest",
            manifest,
            "--once",
            "--remediate",
        ])
        .assert()
        .code(20);

    let after_watch: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read manifest after watch"),
    )
    .expect("manifest json");
    assert_eq!(after_watch["identity"]["arch"], 0);
    assert_eq!(after_watch["evidence"]["data_contract_hash"], recorded_hash);

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
            "--arch-break",
            "--arch-reason",
            "user schema id type changed",
        ])
        .assert()
        .success();

    let after_break: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read manifest after arch break"),
    )
    .expect("manifest json");
    assert_eq!(after_break["identity"]["arch"], 1);
    assert_ne!(after_break["evidence"]["data_contract_hash"], recorded_hash);

    binary_cmd()
        .args(["lint", "--root", root, "--manifest", manifest])
        .assert()
        .success();
}

#[test]
fn removing_an_ai_schema_entry_fails_lint_and_names_the_entry() {
    let temp = TempWorkspace::new();
    let (project_root, manifest_path) = generator_fixture_workspace(&temp);
    let ai_schema_path = project_root.join("tool_schema.json");
    let root = project_root.to_str().expect("non-utf8 path");
    let manifest = manifest_path.to_str().expect("non-utf8 path");
    let schema = ai_schema_path.to_str().expect("non-utf8 path");

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
            "--ai-schema",
            schema,
        ])
        .assert()
        .success();

    let before: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read generated manifest"),
    )
    .expect("generated manifest json");
    assert_eq!(before["identity"]["mvs"], "0.1.0.0-cli");
    assert_eq!(before["identity"]["prot"], 0);

    fs::write(
        &ai_schema_path,
        r#"{
  "title": "MVS Tool Contract",
  "type": "object",
  "properties": {
    "intent": { "type": "string" }
  },
  "required": ["intent"]
}
"#,
    )
    .expect("failed to remove AI schema property");

    binary_cmd()
        .args([
            "lint",
            "--root",
            root,
            "--manifest",
            manifest,
            "--ai-schema",
            schema,
        ])
        .assert()
        .code(20)
        .stdout(contains("AI schema removals: property context"));

    binary_cmd()
        .args([
            "generate",
            "--root",
            root,
            "--manifest",
            manifest,
            "--context",
            "cli",
            "--ai-schema",
            schema,
        ])
        .assert()
        .success();

    let after: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path).expect("failed to read manifest after removal"),
    )
    .expect("manifest json");
    assert_eq!(after["identity"]["prot"], 1);
    assert_eq!(
        after["history"]
            .as_array()
            .and_then(|history| history.last())
            .and_then(|entry| entry["classification"]["ai_schema_removed"].as_array())
            .and_then(|removed| removed.first())
            .map(|item| item["id"].clone()),
        Some(Value::String("property context".to_string()))
    );
    let reasons = after["history"]
        .as_array()
        .and_then(|history| history.last())
        .and_then(|entry| entry["reasons"].as_array())
        .expect("history reasons");
    assert!(reasons.iter().any(|reason| {
        reason
            .as_str()
            .unwrap_or_default()
            .contains("AI schema removals: property context")
    }));
    assert!(!reasons
        .iter()
        .any(|reason| { reason.as_str().unwrap_or_default().contains("hash drift") }));

    binary_cmd()
        .args([
            "lint",
            "--root",
            root,
            "--manifest",
            manifest,
            "--ai-schema",
            schema,
        ])
        .assert()
        .success();
}

#[test]
fn check_succeeds_when_requires_is_empty() {
    let temp = TempWorkspace::new();
    let root = temp.path();
    write_check_manifest(&root.join("mvs.json"), 0, 0, "");

    binary_cmd()
        .args([
            "check",
            "--root",
            root.to_str().expect("non-utf8 path"),
            "--manifest",
            root.join("mvs.json").to_str().expect("non-utf8 path"),
        ])
        .assert()
        .success()
        .stdout(contains("no requirements"));
}
