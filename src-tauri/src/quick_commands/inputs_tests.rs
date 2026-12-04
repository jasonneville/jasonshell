//! Quick Commands declared inputs, Phase 1 (data model, validation, placeholder parser, render helpers).
//!
//! Plan: `docs/plans/quick-commands-console-input-editor.md` sections 0, 2 and 9 (D1-D11 accepted).
//! Wired in `quick_commands.rs` via `pub(crate) mod inputs;` and `#[cfg(test)] mod inputs_tests;`
//! (this file lives at `quick_commands/inputs_tests.rs`).
//!
//! API these tests assume (see the handoff report for details):
//! - `crate::settings::QuickCommandInput` (`Text` / `Secret`), `QuickCommandEntry.inputs: Vec<_>`.
//! - `validate_quick_command_entry` validates inputs (and placeholders only when inputs are non-empty).
//! - `inputs::parse_placeholders(&str) -> Vec<String>`.
//! - `inputs::rewrite_block_placeholders(&str) -> String`.
//! - `inputs::render_launch(&QuickCommandEntry, &HashMap<String, String>) -> inputs::RenderedLaunch`
//!   with `commands: Vec<String>`, `args: Vec<String>`, `env: Vec<inputs::RenderedEnv>`;
//!   `RenderedEnv { name: String, value: String, secret: bool }` (secret values are real here; they are
//!   never serialized or shown).
//! - `inputs::derived_env_name(&str) -> String` (`JS_INPUT_<UPPER>`).

use super::inputs::{
    derived_env_name, parse_placeholders, render_launch, rewrite_block_placeholders,
};
use crate::settings::{validate_quick_command_entry, QuickCommandEntry, QuickCommandInput};
use serde_json::{json, Value};
use std::collections::HashMap;

const FIXTURE: &str = include_str!("../../../tests/fixtures/quick-command-inputs.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("quick-command-inputs fixture json")
}

fn block_entry(commands: Value, inputs: Value) -> Value {
    json!({
        "id": "qc", "label": "QC", "mode": "commandBlock", "targetPath": "", "args": [],
        "commands": commands, "cwd": null, "artifactLocation": null, "inputs": inputs
    })
}

/// Deserialize then validate, flattening both failure stages into one lowercase message.
fn load_and_validate(entry: &Value) -> Result<QuickCommandEntry, String> {
    let parsed: QuickCommandEntry =
        serde_json::from_value(entry.clone()).map_err(|error| error.to_string().to_lowercase())?;
    validate_quick_command_entry(&parsed).map_err(|error| error.to_lowercase())
}

fn expect_error(entry: &Value, fragment: &str) {
    let error = load_and_validate(entry).expect_err(&format!("{fragment}: must be rejected"));
    assert!(
        error.contains(&fragment.to_lowercase()),
        "expected fragment {fragment:?} in error {error:?}"
    );
}

fn values(map: &Value) -> HashMap<String, String> {
    map.as_object()
        .expect("values object")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("string value").to_string()))
        .collect()
}

// ---- serde shape

#[test]
fn inputs_round_trip_with_internal_kind_tag_and_camel_case_fields() {
    let wire = json!([
        { "kind": "text", "name": "tag", "label": "Tag", "required": true, "maxLength": 64, "default": "v1" },
        { "kind": "secret", "name": "pw", "label": "Password", "required": false, "maxLength": 128, "env": "MY_PW" }
    ]);
    let inputs: Vec<QuickCommandInput> =
        serde_json::from_value(wire.clone()).expect("inputs parse");
    assert_eq!(inputs.len(), 2);
    assert!(matches!(inputs[0], QuickCommandInput::Text { .. }));
    assert!(matches!(inputs[1], QuickCommandInput::Secret { .. }));
    let back = serde_json::to_value(&inputs).expect("inputs serialize");
    assert_eq!(
        back, wire,
        "serialization must keep kind tag and camelCase keys"
    );
    let again: Vec<QuickCommandInput> = serde_json::from_value(back).expect("second parse");
    assert_eq!(again, inputs);
}

#[test]
fn entry_without_inputs_deserializes_empty_and_is_not_serialized() {
    let legacy = json!({
        "id": "qc", "label": "QC", "mode": "direct", "targetPath": "git.exe",
        "args": ["status"], "commands": [], "cwd": null
    });
    let entry: QuickCommandEntry = serde_json::from_value(legacy.clone()).expect("legacy entry");
    assert!(entry.inputs.is_empty());
    let validated = validate_quick_command_entry(&entry).expect("legacy validates");
    assert!(validated.inputs.is_empty());
    let serialized = serde_json::to_value(&validated).expect("serialize");
    assert!(
        serialized.get("inputs").is_none(),
        "empty inputs must not be written to disk: {serialized}"
    );
}

#[test]
fn entry_with_inputs_survives_validation_and_serializes_them() {
    let entry = block_entry(
        json!(["echo {tag}"]),
        json!([{ "kind": "text", "name": "tag", "label": "Tag", "required": false }]),
    );
    let validated = load_and_validate(&entry).expect("valid entry");
    assert_eq!(validated.inputs.len(), 1);
    let serialized = serde_json::to_value(&validated).expect("serialize");
    assert_eq!(serialized["inputs"][0]["kind"], "text");
    assert_eq!(serialized["inputs"][0]["name"], "tag");
}

#[test]
fn secret_default_and_text_env_are_refused_by_deny_unknown_fields() {
    let secret_default = json!({ "kind": "secret", "name": "pw", "label": "pw", "required": false, "default": "hunter2" });
    let err =
        serde_json::from_value::<QuickCommandInput>(secret_default).expect_err("secret default");
    assert!(err.to_string().contains("unknown field"), "{err}");
    let text_env =
        json!({ "kind": "text", "name": "t", "label": "t", "required": false, "env": "FOO" });
    assert!(serde_json::from_value::<QuickCommandInput>(text_env).is_err());
    let unknown_kind = json!({ "kind": "choice", "name": "t", "label": "t", "required": false });
    assert!(serde_json::from_value::<QuickCommandInput>(unknown_kind).is_err());
    let stray = json!({ "kind": "text", "name": "t", "label": "t", "required": false, "bogus": 1 });
    assert!(serde_json::from_value::<QuickCommandInput>(stray).is_err());
}

// ---- validation rules (explicit, beyond fixture parity)

#[test]
fn error_messages_carry_the_stable_input_prefix() {
    let entry = block_entry(
        json!(["echo hi"]),
        json!([{ "kind": "text", "name": "Bad Name", "label": "x", "required": false }]),
    );
    let error = load_and_validate(&entry).expect_err("bad name");
    assert!(
        error.starts_with("quick command 'qc' input 'bad name': "),
        "stable prefix expected, got {error:?}"
    );
}

#[test]
fn reserved_env_names_are_refused_case_insensitively() {
    const RESERVED: &[&str] = &[
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "WINDIR",
        "SYSTEMDRIVE",
        "COMSPEC",
        "PSMODULEPATH",
        "PSEXECUTIONPOLICYPREFERENCE",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "USERNAME",
        "USERDOMAIN",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "COMMONPROGRAMFILES",
        "ALLUSERSPROFILE",
        "PUBLIC",
        "OS",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "COMPUTERNAME",
    ];
    for name in RESERVED {
        for variant in [name.to_string(), name.to_lowercase()] {
            let entry = block_entry(
                json!(["echo hi"]),
                json!([{ "kind": "secret", "name": "pw", "label": "pw", "required": false, "env": variant }]),
            );
            expect_error(&entry, "reserved env");
        }
    }
}

#[test]
fn reserved_env_prefixes_are_refused_case_insensitively() {
    for prefix in [
        "PSMODULE",
        "POWERSHELL_",
        "__PS",
        "COR_",
        "CORECLR_",
        "DOTNET_",
        "COMPlus_",
        "JASONSHELL",
        "WEBVIEW2_",
    ] {
        for variant in [
            format!("{prefix}X"),
            format!("{}X", prefix.to_lowercase()),
            format!("{}X", prefix.to_uppercase()),
        ] {
            let entry = block_entry(
                json!(["echo hi"]),
                json!([{ "kind": "secret", "name": "pw", "label": "pw", "required": false, "env": variant }]),
            );
            let error = load_and_validate(&entry).expect_err(&format!("{variant} must be refused"));
            assert!(error.contains("reserved env"), "{variant}: {error}");
        }
    }
}

#[test]
fn leading_equals_env_name_is_refused() {
    let entry = block_entry(
        json!(["echo hi"]),
        json!([{ "kind": "secret", "name": "pw", "label": "pw", "required": false, "env": "=C:" }]),
    );
    assert!(load_and_validate(&entry).is_err());
}

#[test]
fn derived_env_names_are_upper_cased_with_prefix() {
    assert_eq!(derived_env_name("tag"), "JS_INPUT_TAG");
    assert_eq!(derived_env_name("my_name_2"), "JS_INPUT_MY_NAME_2");
}

#[test]
fn text_default_uses_secret_scanner_and_max_length_in_chars_not_bytes() {
    // 3 chars, 6 bytes: must fit maxLength 3.
    let entry = block_entry(
        json!(["echo {a}"]),
        json!([{ "kind": "text", "name": "a", "label": "a", "required": false, "maxLength": 3, "default": "ééé" }]),
    );
    load_and_validate(&entry).expect("char-counted default fits");
}

#[test]
fn legacy_brace_content_is_valid_without_inputs_but_not_with_them() {
    let legacy = block_entry(json!(["if ($x) {exit}"]), json!([]));
    load_and_validate(&legacy).expect("D1: no inputs, no placeholder checks");
    let with_inputs = block_entry(
        json!(["if ($x) {exit}"]),
        json!([{ "kind": "text", "name": "tag", "label": "t", "required": false }]),
    );
    expect_error(&with_inputs, "unknown placeholder");
}

#[test]
fn inputs_are_preserved_in_normalized_entry_order() {
    let entry = block_entry(
        json!(["echo {b} {a}"]),
        json!([
            { "kind": "text", "name": "b", "label": "B", "required": false },
            { "kind": "text", "name": "a", "label": "A", "required": true }
        ]),
    );
    let validated = load_and_validate(&entry).expect("valid");
    let names: Vec<_> = validated
        .inputs
        .iter()
        .map(|input| match input {
            QuickCommandInput::Text { name, .. } | QuickCommandInput::Secret { name, .. } => {
                name.clone()
            }
        })
        .collect();
    assert_eq!(names, ["b", "a"]);
}

// ---- parser and render helpers

#[test]
fn parse_placeholders_matches_fixture() {
    for case in fixture()["parse"].as_array().expect("parse cases") {
        let text = case["text"].as_str().expect("text");
        let expected: Vec<String> = case["names"]
            .as_array()
            .expect("names")
            .iter()
            .map(|name| name.as_str().expect("name").to_string())
            .collect();
        assert_eq!(parse_placeholders(text), expected, "parse {text:?}");
    }
}

#[test]
fn rewrite_block_placeholders_uses_braced_env_refs() {
    assert_eq!(
        rewrite_block_placeholders("git tag {tag}.zip"),
        "git tag ${env:JS_INPUT_TAG}.zip"
    );
    assert_eq!(rewrite_block_placeholders("echo {{x}"), "echo {x}");
    assert_eq!(
        rewrite_block_placeholders("echo { 1 } {} ${env:FOO}"),
        "echo { 1 } {} ${env:FOO}"
    );
    assert_eq!(rewrite_block_placeholders("no braces"), "no braces");
}

#[test]
fn render_never_includes_secret_values_outside_the_env_list() {
    let entry = load_and_validate(&block_entry(
        json!(["echo {tag}"]),
        json!([
            { "kind": "text", "name": "tag", "label": "t", "required": false },
            { "kind": "secret", "name": "pw", "label": "p", "required": false }
        ]),
    ))
    .expect("valid");
    let rendered = render_launch(
        &entry,
        &values(&json!({ "tag": "v1", "pw": "hunter2-value" })),
    );
    assert!(rendered
        .commands
        .iter()
        .all(|c| !c.contains("hunter2-value") && !c.contains("v1")));
    assert!(rendered.args.is_empty());
    let secret = rendered
        .env
        .iter()
        .find(|e| e.secret)
        .expect("secret env entry");
    assert_eq!(secret.name, "JS_INPUT_PW");
    assert_eq!(secret.value.as_str(), "hunter2-value");
}

// ---- shared fixture parity

#[test]
fn validation_cases_match_shared_fixture() {
    let fixture = fixture();
    let cases = fixture["validation"].as_array().expect("validation cases");
    assert!(cases.len() >= 40, "fixture must stay comprehensive");
    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let result = load_and_validate(&case["entry"]);
        match (
            case["expect"]["ok"].as_bool(),
            case["expect"]["error"].as_str(),
        ) {
            (Some(true), _) => {
                result.unwrap_or_else(|error| panic!("{name}: expected ok, got {error:?}"));
            }
            (_, Some(fragment)) => {
                let error = result.expect_err(&format!("{name}: expected error"));
                assert!(
                    error.contains(&fragment.to_lowercase()),
                    "{name}: expected {fragment:?} in {error:?}"
                );
            }
            _ => panic!("{name}: malformed expectation"),
        }
    }
}

#[test]
fn render_cases_match_shared_fixture() {
    let fixture = fixture();
    for case in fixture["render"].as_array().expect("render cases") {
        let name = case["name"].as_str().expect("case name");
        let entry = load_and_validate(&case["entry"])
            .unwrap_or_else(|error| panic!("{name}: entry must validate: {error}"));
        let rendered = render_launch(&entry, &values(&case["values"]));
        let expect = &case["expect"];
        let strings = |key: &str| -> Vec<String> {
            expect[key]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: missing {key}"))
                .iter()
                .map(|v| v.as_str().expect("string").to_string())
                .collect()
        };
        assert_eq!(rendered.commands, strings("commands"), "{name}: commands");
        assert_eq!(rendered.args, strings("args"), "{name}: args");
        let expected_env = expect["env"].as_array().expect("env");
        assert_eq!(rendered.env.len(), expected_env.len(), "{name}: env length");
        for (actual, wanted) in rendered.env.iter().zip(expected_env) {
            assert_eq!(
                actual.name,
                wanted["name"].as_str().expect("env name"),
                "{name}: env name"
            );
            let secret = wanted["secret"].as_bool().expect("secret flag");
            assert_eq!(
                actual.secret, secret,
                "{name}: secret flag of {}",
                actual.name
            );
            if !secret {
                assert_eq!(
                    actual.value.as_str(),
                    wanted["value"].as_str().expect("env value"),
                    "{name}: value of {}",
                    actual.name
                );
            }
        }
    }
}
