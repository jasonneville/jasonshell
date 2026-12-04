//! Quick Commands declared inputs launch pipeline: run request, `resolve_inputs`, environment block, inputs
//! transcript line, entry-point planning, and (Windows) real contained spawns.
//!
//! Wired in `quick_commands.rs` as `#[cfg(test)] mod launch_inputs_tests;`.
//! Pure unless the module is `windows_spawn` (real `pwsh.exe` / `cmd.exe` through the contained-creation seam;
//! no Tauri app).

use super::inputs::{
    build_environment_block, inputs_transcript_entry, resolve_inputs, RenderedEnv,
};
use super::{
    automation_run_for_outcome, panel_open_event_payload, plan_quick_command_launch_with_memory,
    plan_search_quick_command_launch, prepare_launch, AutomationRun, OpenPanelReason,
    QuickCommandInputValue, RunQuickCommandRequest, SearchQuickCommandLaunch,
    SearchQuickCommandRunResult, SendQuickCommandInputRequest,
};
use crate::settings::{QuickCommandEntry, QuickCommandInput, QuickCommandMode, ShellSettings};
use serde_json::json;
use std::collections::HashMap;
use std::ffi::OsString;

// ---------------------------------------------------------------- fixtures

fn text(
    name: &str,
    required: bool,
    max_length: Option<u32>,
    default: Option<&str>,
) -> QuickCommandInput {
    QuickCommandInput::Text {
        name: name.into(),
        label: name.to_uppercase(),
        required,
        max_length,
        default: default.map(str::to_string),
    }
}

fn secret(name: &str, required: bool, env: Option<&str>) -> QuickCommandInput {
    QuickCommandInput::Secret {
        name: name.into(),
        label: name.to_uppercase(),
        required,
        max_length: None,
        env: env.map(str::to_string),
    }
}

fn block(id: &str, commands: &[&str], inputs: Vec<QuickCommandInput>) -> QuickCommandEntry {
    QuickCommandEntry {
        id: id.into(),
        label: id.into(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: Vec::new(),
        commands: commands.iter().map(|c| c.to_string()).collect(),
        cwd: None,
        artifact_location: None,
        inputs,
    }
}

fn direct(
    id: &str,
    target: &str,
    args: &[&str],
    inputs: Vec<QuickCommandInput>,
) -> QuickCommandEntry {
    QuickCommandEntry {
        id: id.into(),
        label: id.into(),
        mode: QuickCommandMode::Direct,
        target_path: target.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        commands: Vec::new(),
        cwd: None,
        artifact_location: None,
        inputs,
    }
}

fn values(pairs: &[(&str, &str)]) -> Vec<QuickCommandInputValue> {
    pairs
        .iter()
        .map(|(name, value)| QuickCommandInputValue::new(name, value))
        .collect()
}

fn memory(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn settings_with(entries: Vec<QuickCommandEntry>) -> ShellSettings {
    let mut settings = ShellSettings::default();
    settings.quick_commands.entries = entries;
    settings
}

fn render_env(name: &str, value: &str, secret: bool) -> RenderedEnv {
    RenderedEnv {
        name: name.into(),
        value: zeroize::Zeroizing::new(value.to_string()),
        secret,
    }
}

// ---------------------------------------------------------------- 1. run request and redacting Debug

#[test]
fn run_request_without_inputs_still_deserializes_and_defaults_to_empty() {
    let request: RunQuickCommandRequest = serde_json::from_str(r#"{"id":"build"}"#).unwrap();
    assert_eq!(request.id, "build");
    assert!(request.inputs.is_empty());
}

#[test]
fn run_request_carries_named_input_values() {
    let request: RunQuickCommandRequest = serde_json::from_str(
        r#"{"id":"build","inputs":[{"name":"tag","value":"v1.2.0"},{"name":"token","value":"s3cret"}]}"#,
    )
    .unwrap();
    assert_eq!(request.inputs.len(), 2);
    assert_eq!(request.inputs[0].name, "tag");
    assert_eq!(request.inputs[0].value.as_str(), "v1.2.0");
    assert_eq!(request.inputs[1].name, "token");
    assert_eq!(request.inputs[1].value.as_str(), "s3cret");
}

#[test]
fn debug_output_of_requests_and_values_never_contains_value_text() {
    let request: RunQuickCommandRequest = serde_json::from_str(
        r#"{"id":"build","inputs":[{"name":"token","value":"hunter2-do-not-log"}]}"#,
    )
    .unwrap();
    let rendered = format!("{request:?}");
    assert!(!rendered.contains("hunter2-do-not-log"), "{rendered}");
    assert!(rendered.contains("build"), "id stays visible: {rendered}");

    let value = QuickCommandInputValue::new("token", "hunter2-do-not-log");
    let rendered = format!("{value:?}");
    assert!(!rendered.contains("hunter2-do-not-log"), "{rendered}");

    let alternate = format!("{value:#?}");
    assert!(!alternate.contains("hunter2-do-not-log"), "{alternate}");

    let send: SendQuickCommandInputRequest = serde_json::from_str(
        r#"{"id":"build","processId":7,"runId":"run-1","requestId":"r1","value":"typed-secret-xyz"}"#,
    )
    .unwrap();
    let rendered = format!("{send:?}");
    assert!(!rendered.contains("typed-secret-xyz"), "{rendered}");
    assert!(rendered.contains("run-1"), "ids stay visible: {rendered}");
}

#[test]
fn render_env_debug_hides_secret_values_but_shows_text_values() {
    let rendered = format!(
        "{:?} {:?}",
        render_env("GH_TOKEN", "ghp_secretvalue", true),
        render_env("JS_INPUT_TAG", "v1.2.0", false)
    );
    assert!(!rendered.contains("ghp_secretvalue"), "{rendered}");
    assert!(rendered.contains("v1.2.0"), "{rendered}");
}

// ---------------------------------------------------------------- 2. resolve_inputs

#[test]
fn text_precedence_is_supplied_then_remembered_then_default() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, Some("dflt"))],
    );
    let supplied = resolve_inputs(
        &entry,
        &values(&[("tag", "from-user")]),
        &memory(&[("tag", "from-memory")]),
    )
    .unwrap();
    assert_eq!(supplied.get("tag").map(|v| v.as_str()), Some("from-user"));
    let remembered = resolve_inputs(&entry, &[], &memory(&[("tag", "from-memory")])).unwrap();
    assert_eq!(
        remembered.get("tag").map(|v| v.as_str()),
        Some("from-memory")
    );
    let defaulted = resolve_inputs(&entry, &[], &memory(&[])).unwrap();
    assert_eq!(defaulted.get("tag").map(|v| v.as_str()), Some("dflt"));
}

#[test]
fn an_explicitly_supplied_empty_optional_text_wins_over_remembered_and_default() {
    let entry = block(
        "build",
        &["echo {note}"],
        vec![text("note", false, None, Some("dflt"))],
    );
    let resolved = resolve_inputs(
        &entry,
        &values(&[("note", "")]),
        &memory(&[("note", "old")]),
    )
    .unwrap();
    assert_eq!(resolved.get("note").map(|v| v.as_str()), Some(""));
}

#[test]
fn an_unsupplied_optional_text_without_default_resolves_to_empty() {
    let entry = block(
        "build",
        &["echo {note}"],
        vec![text("note", false, None, None)],
    );
    let resolved = resolve_inputs(&entry, &[], &memory(&[])).unwrap();
    assert_eq!(resolved.get("note").map(|v| v.as_str()), Some(""));
}

#[test]
fn a_required_input_left_empty_is_an_error_naming_the_input() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", true, None, None)],
    );
    for supplied in [values(&[]), values(&[("tag", "")])] {
        let error = resolve_inputs(&entry, &supplied, &memory(&[])).unwrap_err();
        assert!(error.contains("tag"), "{error}");
    }
    let with_default = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", true, None, Some("dflt"))],
    );
    assert!(resolve_inputs(&with_default, &[], &memory(&[])).is_ok());
    let cleared = resolve_inputs(&with_default, &values(&[("tag", "")]), &memory(&[])).unwrap_err();
    assert!(cleared.contains("tag"), "{cleared}");

    let required_secret = block(
        "build",
        &["gh release"],
        vec![secret("token", true, Some("GH_TOKEN"))],
    );
    let error = resolve_inputs(&required_secret, &[], &memory(&[])).unwrap_err();
    assert!(error.contains("token"), "{error}");
}

#[test]
fn an_unsupplied_optional_secret_stays_absent_and_a_supplied_one_is_kept() {
    let entry = block(
        "build",
        &["gh release"],
        vec![secret("token", false, Some("GH_TOKEN"))],
    );
    let none = resolve_inputs(&entry, &[], &memory(&[])).unwrap();
    assert!(!none.contains_key("token"), "unset, not an empty variable");
    let empty = resolve_inputs(&entry, &values(&[("token", "")]), &memory(&[])).unwrap();
    assert!(!empty.contains_key("token"));
    let supplied = resolve_inputs(&entry, &values(&[("token", "ghp_abc")]), &memory(&[])).unwrap();
    assert_eq!(supplied.get("token").map(|v| v.as_str()), Some("ghp_abc"));
}

#[test]
fn remembered_values_never_satisfy_a_secret() {
    let entry = block("build", &["gh release"], vec![secret("token", true, None)]);
    let error =
        resolve_inputs(&entry, &[], &memory(&[("token", "remembered-secret")])).unwrap_err();
    assert!(error.contains("token"), "{error}");
    assert!(!error.contains("remembered-secret"), "{error}");
}

#[test]
fn errors_truncate_a_renderer_supplied_input_name_to_32_chars() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, None)],
    );
    let long = "abcdefghij".repeat(10);
    let first_32: String = long.chars().take(32).collect();
    let first_33: String = long.chars().take(33).collect();
    for supplied in [
        values(&[(&long, "x")]),
        values(&[(&long, "x"), (&long, "y")]),
    ] {
        let error = resolve_inputs(&entry, &supplied, &memory(&[])).unwrap_err();
        assert!(error.contains(&first_32), "{error}");
        assert!(!error.contains(&first_33), "{error}");
    }
    // A name with a very long multi-byte prefix is cut on a char boundary.
    let wide = "\u{e9}".repeat(100);
    let error = resolve_inputs(&entry, &values(&[(&wide, "x")]), &memory(&[])).unwrap_err();
    assert!(!error.contains(&"\u{e9}".repeat(33)), "{error}");
}

#[test]
fn unknown_and_duplicate_supplied_names_are_refused() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, None)],
    );
    let unknown = resolve_inputs(&entry, &values(&[("nope", "x")]), &memory(&[])).unwrap_err();
    assert!(unknown.contains("nope"), "{unknown}");
    let duplicate =
        resolve_inputs(&entry, &values(&[("tag", "a"), ("tag", "b")]), &memory(&[])).unwrap_err();
    assert!(duplicate.contains("tag"), "{duplicate}");
    assert!(
        !duplicate.contains("\"a\"") && !duplicate.contains("\"b\""),
        "{duplicate}"
    );

    let plain = block("plain", &["echo hi"], vec![]);
    assert!(resolve_inputs(&plain, &[], &memory(&[]))
        .unwrap()
        .is_empty());
    let stray = resolve_inputs(&plain, &values(&[("tag", "x")]), &memory(&[])).unwrap_err();
    assert!(stray.contains("tag"), "{stray}");
}

#[test]
fn values_over_max_length_are_refused_counting_chars_not_bytes() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, Some(3), None)],
    );
    assert!(resolve_inputs(
        &entry,
        &values(&[("tag", "\u{e9}\u{e9}\u{e9}")]),
        &memory(&[])
    )
    .is_ok());
    assert!(resolve_inputs(
        &entry,
        &values(&[("tag", "\u{1F600}\u{1F600}\u{1F600}")]),
        &memory(&[])
    )
    .is_ok());
    let error =
        resolve_inputs(&entry, &values(&[("tag", "leaky-value")]), &memory(&[])).unwrap_err();
    assert!(error.contains("tag"), "{error}");
    assert!(
        !error.contains("leaky-value"),
        "errors name the input, never the value: {error}"
    );

    // The default maximum is 1024 (D4).
    let unbounded = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, None)],
    );
    assert!(resolve_inputs(
        &unbounded,
        &values(&[("tag", &"x".repeat(1024))]),
        &memory(&[])
    )
    .is_ok());
    assert!(resolve_inputs(
        &unbounded,
        &values(&[("tag", &"x".repeat(1025))]),
        &memory(&[])
    )
    .is_err());

    let long_secret = block("build", &["gh release"], vec![secret("token", false, None)]);
    assert!(resolve_inputs(
        &long_secret,
        &values(&[("token", &"s".repeat(1025))]),
        &memory(&[])
    )
    .is_err());
}

#[test]
fn nul_and_line_breaks_are_refused_in_every_value_kind() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, None), secret("token", false, None)],
    );
    for hostile in ["a\0b", "a\nb", "a\rb", "a\r\nb", "\n"] {
        for name in ["tag", "token"] {
            let error = resolve_inputs(
                &entry,
                &values(&[(name, &format!("leak-me{hostile}"))]),
                &memory(&[]),
            )
            .unwrap_err();
            assert!(error.contains(name), "{error}");
            assert!(
                !error.contains("leak-me"),
                "errors name the input, never the value: {error:?}"
            );
        }
    }
    // Shell metacharacters are data (they never reach a shell); control characters are not.
    assert!(resolve_inputs(&entry, &values(&[("tag", "a b & c | d")]), &memory(&[])).is_ok());
}

#[test]
fn any_control_character_is_refused_in_runtime_values_without_echoing_them() {
    let entry = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", false, None, None), secret("token", false, None)],
    );
    for hostile in ["\u{1b}", "\t", "\u{85}", "\u{7f}"] {
        for name in ["tag", "token"] {
            let value = format!("leak-me{hostile}x");
            let error =
                resolve_inputs(&entry, &values(&[(name, &value)]), &memory(&[])).unwrap_err();
            assert!(error.contains(name), "{error:?}");
            assert!(!error.contains("leak-me"), "{error:?}");
        }
    }
    // Printable non-ASCII is fine.
    assert!(resolve_inputs(
        &entry,
        &values(&[("tag", "caf\u{e9} \u{1F600}")]),
        &memory(&[])
    )
    .is_ok());
}

#[test]
fn a_remembered_value_over_the_new_max_length_is_ignored_by_resolution() {
    let with_default = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", true, Some(50), Some("dflt"))],
    );
    let long = "x".repeat(200);
    let resolved = resolve_inputs(&with_default, &[], &memory(&[("tag", &long)])).unwrap();
    assert_eq!(resolved.get("tag").map(|v| v.as_str()), Some("dflt"));
    let without_default = block(
        "build",
        &["echo {tag}"],
        vec![text("tag", true, Some(50), None)],
    );
    let error = resolve_inputs(&without_default, &[], &memory(&[("tag", &long)])).unwrap_err();
    assert!(error.contains("tag"), "{error}");
    assert!(!error.contains("xxxx"), "{error}");
}

#[test]
fn an_over_long_remembered_value_does_not_satisfy_a_required_text_input_when_planning() {
    let settings = settings_with(vec![block(
        "needs-text",
        &["echo {tag}"],
        vec![text("tag", true, Some(50), None)],
    )]);
    let long = "x".repeat(200);
    assert_eq!(
        declared_reason(&settings, "needs-text", &memory(&[("tag", &long)])),
        Some(OpenPanelReason::DeclaredInputs)
    );
    assert_eq!(
        declared_reason(&settings, "needs-text", &memory(&[("tag", "short")])),
        None
    );
    // Control characters in a stored value disqualify it the same way.
    assert_eq!(
        declared_reason(&settings, "needs-text", &memory(&[("tag", "a\u{1b}b")])),
        Some(OpenPanelReason::DeclaredInputs)
    );
}

// ---------------------------------------------------------------- 3. environment block

fn os(name: &str, value: &str) -> (OsString, OsString) {
    (OsString::from(name), OsString::from(value))
}

fn entries_of(block: &[u16]) -> Vec<String> {
    assert!(
        block.len() >= 2 && block[block.len() - 2..] == [0, 0],
        "block ends with a double NUL"
    );
    block[..block.len() - 1]
        .split(|unit| *unit == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf16(entry).expect("valid UTF-16"))
        .collect()
}

#[test]
fn no_overrides_means_no_environment_block_so_launch_is_unchanged() {
    let base = [os("PATH", "C:\\bin")];
    assert!(build_environment_block(&base, &[]).unwrap().is_none());
}

#[test]
fn environment_block_overrides_ignoring_case_and_sorts_by_uppercase_name() {
    let base = [
        os("Path", "C:\\bin"),
        os("Foo", "old"),
        os("zeta", "1"),
        os("=C:", "C:\\work"),
    ];
    let overrides = [
        render_env("FOO", "new", false),
        render_env("alpha", "a", true),
    ];
    let block = build_environment_block(&base, &overrides)
        .unwrap()
        .expect("block");
    assert_eq!(
        entries_of(&block),
        vec![
            "=C:=C:\\work",
            "alpha=a",
            "FOO=new",
            "Path=C:\\bin",
            "zeta=1"
        ]
    );
}

#[test]
fn environment_block_is_utf16_with_surrogate_pairs_intact() {
    let overrides = [render_env("JS_INPUT_TAG", "caf\u{e9}-\u{1F600}", false)];
    let block = build_environment_block(&[], &overrides)
        .unwrap()
        .expect("block");
    let expected: Vec<u16> = "JS_INPUT_TAG=caf\u{e9}-\u{1F600}"
        .encode_utf16()
        .chain([0, 0])
        .collect();
    assert_eq!(&block[..], &expected[..]);
}

#[test]
fn environment_block_refuses_bad_names_and_values_without_echoing_the_value() {
    for bad_name in ["A=B", "A\0B", ""] {
        let overrides = [render_env(bad_name, "v", false)];
        assert!(
            build_environment_block(&[], &overrides).is_err(),
            "{bad_name:?}"
        );
    }
    let overrides = [render_env("TOKEN", "leak\0me-secret", true)];
    let error = build_environment_block(&[], &overrides).unwrap_err();
    assert!(!error.contains("leak"), "{error}");
}

#[test]
fn environment_block_caps_each_variable_not_the_whole_block() {
    // Each `NAME=VALUE` must stay under 32,767 UTF-16 units: "A=" + 32764 = 32766 fits, 32765 does not.
    let fits = [render_env("A", &"x".repeat(32764), false)];
    let block = build_environment_block(&[], &fits).unwrap().expect("block");
    assert_eq!(block.len(), 32766 + 2);
    let too_big = [render_env("A", &"x".repeat(32765), false)];
    let error = build_environment_block(&[], &too_big).unwrap_err();
    assert!(!error.contains("xxxx"), "{error}");

    // A large inherited environment of many ordinary variables plus small overrides succeeds.
    let base: Vec<_> = (0..100)
        .map(|i| os(&format!("INHERITED_{i:03}"), &"y".repeat(1000)))
        .collect();
    let small = [render_env("A", "1", false)];
    let block = build_environment_block(&base, &small)
        .unwrap()
        .expect("block");
    assert!(
        block.len() > 100_000,
        "the whole block is far over 32767 units"
    );
    assert!(entries_of(&block).contains(&"A=1".to_string()));
}

// ---------------------------------------------------------------- 5. transcript line

#[test]
fn inputs_transcript_entry_lists_text_values_and_masks_secrets() {
    let env = [
        render_env("JS_INPUT_TAG", "v1.2.0", false),
        render_env("GH_TOKEN", "ghp_supersecretvalue", true),
    ];
    let entry = inputs_transcript_entry(&env, 7, 1_000).expect("an entry");
    assert_eq!(entry.kind, "inputs");
    assert_eq!(entry.body, "JS_INPUT_TAG=v1.2.0\nGH_TOKEN=[secret]");
    assert!(!entry.pending);
    assert!(entry.request_id.is_none() && entry.prompt.is_none());
    assert_eq!((entry.sequence, entry.at_epoch_ms), (7, 1_000));
    assert!(!format!("{entry:?}").contains("supersecretvalue"));
    assert!(
        inputs_transcript_entry(&[], 8, 1_001).is_none(),
        "no inputs, no line"
    );
}

// ---------------------------------------------------------------- prepare_launch (render + plan, no process)

#[test]
fn block_launch_keeps_values_out_of_the_script_and_exports_them_as_env() {
    let entry = block(
        "release",
        &[
            "Write-Output \"tag={tag}\"",
            "gh release create $env:JS_INPUT_TAG",
        ],
        vec![
            text("tag", true, None, None),
            secret("token", true, Some("GH_TOKEN")),
        ],
    );
    let prepared = prepare_launch(
        &entry,
        &values(&[("tag", "v1.2.0"), ("token", "ghp_supersecretvalue")]),
        &memory(&[]),
    )
    .unwrap();
    let script = prepared.plan.args.join("\n");
    assert!(script.contains("${env:JS_INPUT_TAG}"), "{script}");
    assert!(
        !script.contains("v1.2.0"),
        "text values never enter the script"
    );
    assert!(!script.contains("ghp_supersecretvalue"));
    let names: Vec<&str> = prepared.env.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["JS_INPUT_TAG", "GH_TOKEN"]);
    assert!(
        !format!("{prepared:?}").contains("ghp_supersecretvalue"),
        "Debug is redacting"
    );
}

#[test]
fn a_launch_without_inputs_is_byte_identical_to_the_plain_spawn_plan() {
    let entry = block("plain", &["echo hi"], vec![]);
    let prepared = prepare_launch(&entry, &[], &memory(&[])).unwrap();
    assert!(prepared.env.is_empty());
    assert_eq!(prepared.plan, super::build_spawn_plan(&entry).unwrap());
}

#[test]
fn launch_errors_name_the_input_never_the_value() {
    let entry = block(
        "release",
        &["echo {tag}"],
        vec![text("tag", true, Some(4), None)],
    );
    let error = prepare_launch(
        &entry,
        &values(&[("tag", "way-too-long-secret")]),
        &memory(&[]),
    )
    .unwrap_err();
    assert!(error.contains("tag"), "{error}");
    assert!(!error.contains("way-too-long-secret"), "{error}");
}

#[test]
fn direct_launch_substitutes_inside_one_argument_and_drops_empty_optional_whole_arguments() {
    let entry = direct(
        "tagger",
        "git",
        &["tag", "{tag}", "--message=release {tag}", "{note}"],
        vec![
            text("tag", true, None, None),
            text("note", false, None, None),
        ],
    );
    let prepared = prepare_launch(&entry, &values(&[("tag", "v1 2")]), &memory(&[])).unwrap();
    assert_eq!(
        prepared.plan.args,
        vec!["tag", "v1 2", "--message=release v1 2"]
    );
    assert!(
        prepared
            .env
            .iter()
            .any(|e| e.name == "JS_INPUT_TAG" && e.value.as_str() == "v1 2"),
        "D7 exports text inputs"
    );
}

#[test]
fn double_quote_is_refused_for_batch_targets_with_a_trailing_dot_or_space() {
    for target in [r"C:\x\build.bat.", r"C:\x\build.cmd ", r"C:\x\build.CMD . "] {
        let entry = direct("bat", target, &["{v}"], vec![text("v", true, None, None)]);
        let error = prepare_launch(&entry, &values(&[("v", "a\"b")]), &memory(&[])).unwrap_err();
        assert!(error.contains('v'), "{target:?}: {error}");
    }
}

#[test]
fn double_quote_is_refused_for_batch_targets_but_not_for_normal_executables() {
    let batch = direct(
        "bat",
        "C:\\Tools\\build.bat",
        &["{v}"],
        vec![text("v", true, None, None)],
    );
    let error = prepare_launch(&batch, &values(&[("v", "say \"hi\"")]), &memory(&[])).unwrap_err();
    assert!(error.contains('v'), "{error}");
    assert!(!error.contains("say"), "{error}");
    let cmd = direct(
        "cmd",
        "C:\\Tools\\build.CMD",
        &["{v}"],
        vec![text("v", true, None, None)],
    );
    assert!(prepare_launch(&cmd, &values(&[("v", "a\"b")]), &memory(&[])).is_err());

    let exe = direct("exe", "git", &["{v}"], vec![text("v", true, None, None)]);
    assert_eq!(
        prepare_launch(&exe, &values(&[("v", "say \"hi\"")]), &memory(&[]))
            .unwrap()
            .plan
            .args,
        vec!["say \"hi\""]
    );
    let block_mode = block("blk", &["echo {v}"], vec![text("v", true, None, None)]);
    assert!(prepare_launch(&block_mode, &values(&[("v", "say \"hi\"")]), &memory(&[])).is_ok());
}

// ---------------------------------------------------------------- 7. entry points

fn declared_entries() -> ShellSettings {
    settings_with(vec![
        block(
            "needs-secret",
            &["gh release"],
            vec![secret("token", true, Some("GH_TOKEN"))],
        ),
        block(
            "needs-text",
            &["echo {tag}"],
            vec![text("tag", true, None, None)],
        ),
        block(
            "text-default",
            &["echo {tag}"],
            vec![text("tag", true, None, Some("main"))],
        ),
        block(
            "text-optional",
            &["echo {tag}"],
            vec![text("tag", false, None, None)],
        ),
        block(
            "secret-optional",
            &["gh release"],
            vec![secret("token", false, None)],
        ),
        block("plain", &["echo hi"], vec![]),
        block(
            "runtime",
            &["Request-JasonShellInput -RequestId a -Prompt Name"],
            vec![],
        ),
    ])
}

fn declared_reason(
    settings: &ShellSettings,
    id: &str,
    remembered: &HashMap<String, String>,
) -> Option<OpenPanelReason> {
    match plan_quick_command_launch_with_memory(settings, id, &[], remembered) {
        Ok(SearchQuickCommandLaunch::OpenPanel { reason, .. }) => Some(reason),
        Ok(SearchQuickCommandLaunch::Run(_)) => None,
        Err(error) => panic!("{id}: {error}"),
    }
}

#[test]
fn a_required_secret_always_opens_the_panel_even_with_remembered_values() {
    let settings = declared_entries();
    assert_eq!(
        declared_reason(&settings, "needs-secret", &memory(&[])),
        Some(OpenPanelReason::DeclaredInputs)
    );
    assert_eq!(
        declared_reason(&settings, "needs-secret", &memory(&[("token", "x")])),
        Some(OpenPanelReason::DeclaredInputs)
    );
}

#[test]
fn a_required_text_input_opens_the_panel_unless_remembered_or_defaulted() {
    let settings = declared_entries();
    assert_eq!(
        declared_reason(&settings, "needs-text", &memory(&[])),
        Some(OpenPanelReason::DeclaredInputs)
    );
    assert_eq!(
        declared_reason(&settings, "needs-text", &memory(&[("tag", "v1")])),
        None
    );
    assert_eq!(
        declared_reason(&settings, "text-default", &memory(&[])),
        None
    );
}

#[test]
fn optional_inputs_and_plain_commands_run_immediately() {
    let settings = declared_entries();
    for id in ["text-optional", "secret-optional", "plain"] {
        assert_eq!(declared_reason(&settings, id, &memory(&[])), None, "{id}");
    }
}

#[test]
fn the_marker_based_runtime_prompt_keeps_its_own_reason() {
    let settings = declared_entries();
    assert_eq!(
        declared_reason(&settings, "runtime", &memory(&[])),
        Some(OpenPanelReason::RuntimeInput)
    );
}

#[test]
fn the_plain_planner_has_no_memory_and_the_running_check_still_wins() {
    let settings = declared_entries();
    assert!(matches!(
        plan_search_quick_command_launch(&settings, "needs-text", &[]),
        Ok(SearchQuickCommandLaunch::OpenPanel {
            reason: OpenPanelReason::DeclaredInputs,
            ..
        })
    ));
    let error =
        plan_search_quick_command_launch(&settings, "needs-text", &["needs-text".to_string()])
            .unwrap_err();
    assert!(error.contains("already running"), "{error}");
    assert!(plan_quick_command_launch_with_memory(&settings, "gone", &[], &memory(&[])).is_err());
}

#[test]
fn open_panel_outcome_serializes_its_reason_additively() {
    let declared = serde_json::to_value(SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::DeclaredInputs,
    })
    .unwrap();
    assert_eq!(
        declared,
        json!({"outcome": "openPanel", "commandId": "build", "reason": "declaredInputs"})
    );
    let runtime = serde_json::to_value(SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::RuntimeInput,
    })
    .unwrap();
    assert_eq!(runtime["reason"], "runtimeInput");
}

#[test]
fn automation_open_panel_event_carries_focus_inputs_and_no_values() {
    assert_eq!(
        panel_open_event_payload("build", OpenPanelReason::DeclaredInputs),
        json!({"id": "build", "kind": "command", "focusInputs": true})
    );
    assert_eq!(
        panel_open_event_payload("build", OpenPanelReason::RuntimeInput),
        json!({"id": "build", "kind": "command", "focusInputs": false})
    );
    let started = SearchQuickCommandRunResult::Started {
        run_id: "r".into(),
        process_id: 1,
    };
    assert_eq!(automation_run_for_outcome(&started), AutomationRun::Started);
    let declared = SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::DeclaredInputs,
    };
    assert_eq!(
        automation_run_for_outcome(&declared),
        AutomationRun::PanelOpenRequired { focus_inputs: true }
    );
    let runtime = SearchQuickCommandRunResult::OpenPanel {
        command_id: "build".into(),
        reason: OpenPanelReason::RuntimeInput,
    };
    assert_eq!(
        automation_run_for_outcome(&runtime),
        AutomationRun::PanelOpenRequired {
            focus_inputs: false
        }
    );
}

#[test]
fn the_search_provider_still_matches_labels_only_and_never_serializes_input_data() {
    use crate::search::providers::quick_commands::search_quick_commands;
    let entry = block(
        "release",
        &["echo {tagname}"],
        vec![
            text("tagname", true, None, Some("hidden-default")),
            secret("apitoken", true, Some("HIDDEN_ENV")),
        ],
    );
    let mut labelled = entry.clone();
    labelled.label = "Publish release".into();
    for query in [
        "tagname",
        "hidden-default",
        "apitoken",
        "HIDDEN_ENV",
        "JS_INPUT",
    ] {
        assert!(
            search_quick_commands(query, 10, &[labelled.clone()])
                .results
                .is_empty(),
            "{query} must not match input metadata"
        );
    }
    let run = search_quick_commands("publish", 10, &[labelled]);
    assert_eq!(run.results.len(), 1);
    let wire = serde_json::to_string(&run.results).unwrap();
    for hidden in ["tagname", "hidden-default", "apitoken", "HIDDEN_ENV"] {
        assert!(!wire.contains(hidden), "{hidden} leaked into {wire}");
    }
}

// ---------------------------------------------------------------- 4. real Windows spawns (no Tauri app)

#[cfg(windows)]
mod windows_spawn {
    use super::*;
    use crate::quick_commands::masking::SecretMasker;
    use crate::quick_commands::{
        create_quick_command_job, decode_terminal_bytes, sanitize_terminal_text, windows_launch,
        PreparedLaunch, TerminateJobObject,
    };
    use std::io::Read;
    use std::path::PathBuf;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "jasonshell-launch-inputs-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Output {
        stdout: String,
        stderr: String,
        code: i32,
    }

    /// Spawns through the production contained-creation path (job list, private handle table, environment
    /// block) and reads both pipes to EOF. No AppHandle: only the process-creation seam is under test.
    fn run(prepared: &PreparedLaunch) -> Output {
        let job = create_quick_command_job().expect("job");
        let holder = create_quick_command_job().expect("holder job");
        struct Kill(windows::Win32::Foundation::HANDLE);
        impl Drop for Kill {
            fn drop(&mut self) {
                let _ = unsafe { TerminateJobObject(self.0, 1) };
            }
        }
        let _kill_job = Kill(job.0);
        let _kill_holder = Kill(holder.0);
        let (child, thread) =
            windows_launch::create_suspended(&prepared.plan, &prepared.env, job.0, holder.0)
                .unwrap_or_else(|error| panic!("create_suspended failed: {error}"));
        windows_launch::resume(&thread).expect("resume");
        let (process, _stdin, mut stdout, mut stderr) = child.into_parts();
        let err_reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            bytes
        });
        let mut out_bytes = Vec::new();
        let _ = stdout.read_to_end(&mut out_bytes);
        let err_bytes = err_reader.join().unwrap();
        let code = windows_launch::wait(&process).expect("wait");
        Output {
            stdout: sanitize_terminal_text(&decode_terminal_bytes(&out_bytes)),
            stderr: sanitize_terminal_text(&decode_terminal_bytes(&err_bytes)),
            code,
        }
    }

    const SECRET: &str = "ghp_T0pSecretValue-9";

    fn release_entry() -> QuickCommandEntry {
        block(
            "release",
            &[
                "Write-Output \"tag=[{tag}] tlen=$({tag}.Length)\"",
                "Write-Output \"toklen=$($env:GH_TOKEN.Length)\"",
                "Write-Output \"optunset=$($null -eq $env:OPT_TOKEN)\"",
                "Write-Output \"root=$($env:SystemRoot)\"",
            ],
            vec![
                text("tag", true, None, None),
                secret("token", true, Some("GH_TOKEN")),
                secret("opt", false, Some("OPT_TOKEN")),
            ],
        )
    }

    #[test]
    fn block_mode_delivers_text_and_secret_through_the_child_environment() {
        let prepared = prepare_launch(
            &release_entry(),
            &values(&[("tag", "v1.2.0"), ("token", SECRET)]),
            &memory(&[]),
        )
        .unwrap();
        let output = run(&prepared);
        assert_eq!(
            output.code, 0,
            "stdout={:?} stderr={:?}",
            output.stdout, output.stderr
        );
        assert!(
            output.stdout.contains("tag=[v1.2.0] tlen=6"),
            "{:?}",
            output.stdout
        );
        assert!(
            output
                .stdout
                .contains(&format!("toklen={}", SECRET.chars().count())),
            "{:?}",
            output.stdout
        );
        assert!(
            output.stdout.contains("optunset=True"),
            "unsupplied optional secret is unset: {:?}",
            output.stdout
        );
        let root = std::env::var("SystemRoot").unwrap();
        assert!(
            output.stdout.contains(&format!("root={root}")),
            "base environment is inherited: {:?}",
            output.stdout
        );

        // The secret is nowhere in what JasonShell could log or persist.
        assert!(!prepared.plan.args.join("\n").contains(SECRET));
        assert!(!prepared.plan.executable.contains(SECRET));
        assert!(!format!("{prepared:?}").contains(SECRET));
        assert!(!output.stdout.contains(SECRET) && !output.stderr.contains(SECRET));
        let line = inputs_transcript_entry(&prepared.env, 1, 1).unwrap();
        assert!(!line.body.contains(SECRET));
        assert_eq!(line.body, "JS_INPUT_TAG=v1.2.0\nGH_TOKEN=[secret]");
    }

    #[test]
    fn text_values_are_data_not_script_and_survive_utf16() {
        let entry = block(
            "echoer",
            &["Write-Output \"[{tag}] len=$({tag}.Length)\""],
            vec![text("tag", true, None, None)],
        );
        for (value, expected) in [
            ("a$(1+1)b `\"c; calc", "[a$(1+1)b `\"c; calc]"),
            ("it's \"quoted\"", "[it's \"quoted\"]"),
        ] {
            let prepared =
                prepare_launch(&entry, &values(&[("tag", value)]), &memory(&[])).unwrap();
            let output = run(&prepared);
            assert_eq!(output.code, 0, "{:?} {:?}", output.stdout, output.stderr);
            assert!(
                output.stdout.contains(expected),
                "{value:?} -> {:?}",
                output.stdout
            );
        }
        let prepared =
            prepare_launch(&entry, &values(&[("tag", "\u{e9}\u{1F600}")]), &memory(&[])).unwrap();
        let output = run(&prepared);
        assert!(
            output.stdout.contains("len=3"),
            "UTF-16 length of the value: {:?}",
            output.stdout
        );
    }

    #[test]
    fn a_script_that_echoes_the_secret_is_masked_even_when_the_value_is_split_across_chunks() {
        let entry = block(
            "leaky",
            &["Write-Output \"before $($env:GH_TOKEN) after\""],
            vec![secret("token", true, Some("GH_TOKEN"))],
        );
        let prepared = prepare_launch(&entry, &values(&[("token", SECRET)]), &memory(&[])).unwrap();
        let output = run(&prepared);
        assert!(
            output.stdout.contains(SECRET),
            "the child really received the secret: {:?}",
            output.stdout
        );

        let secrets = [SECRET.to_string()];
        for chunk_size in [1usize, 3, 7, SECRET.len() - 1, 1000] {
            let mut masker = SecretMasker::new(&secrets);
            let mut emitted = String::new();
            let chars: Vec<char> = output.stdout.chars().collect();
            for chunk in chars.chunks(chunk_size) {
                emitted.push_str(&masker.push(&chunk.iter().collect::<String>()));
            }
            emitted.push_str(&masker.finish());
            assert!(
                !emitted.contains(SECRET),
                "chunk size {chunk_size}: {emitted:?}"
            );
            assert!(
                emitted.contains("before [secret] after"),
                "chunk size {chunk_size}: {emitted:?}"
            );
        }
    }

    fn batch_script(scratch: &Scratch) -> String {
        let path = scratch.0.join("echo arg.bat");
        // `set JSQV` prints the value without re-parsing it, so metacharacters are observable verbatim.
        std::fs::write(&path, "@echo off\r\nset \"JSQV=%~1\"\r\nset JSQV\r\n").unwrap();
        path.to_string_lossy().into_owned()
    }

    fn batch_observes(value: &str) -> String {
        let scratch = Scratch::new("bat");
        let entry = direct(
            "bat",
            &batch_script(&scratch),
            &["{v}"],
            vec![text("v", true, None, None)],
        );
        let prepared = prepare_launch(&entry, &values(&[("v", value)]), &memory(&[]))
            .unwrap_or_else(|error| panic!("{value:?} refused: {error}"));
        let output = run(&prepared);
        assert_eq!(
            output.code, 0,
            "{value:?}: {:?} {:?}",
            output.stdout, output.stderr
        );
        output
            .stdout
            .lines()
            .find_map(|line| line.strip_prefix("JSQV=").map(str::to_string))
            .unwrap_or_else(|| panic!("{value:?}: no JSQV line in {:?}", output.stdout))
    }

    #[test]
    fn hostile_values_reach_batch_targets_literally() {
        for value in [
            "a&b",
            "a^b",
            "a!b",
            "50%",
            "%PATH%",
            "a|b<c>d",
            "two words",
            "a&echo INJECTED&b",
        ] {
            assert_eq!(batch_observes(value), value, "value {value:?}");
        }
    }

    #[test]
    fn batch_command_line_keeps_rust_std_quoting_including_the_doubled_trailing_backslash() {
        // Pinned on purpose: existing saved batch args must not change behaviour. A trailing backslash is
        // doubled before the closing quote (so `%~1` sees two); this limitation is documented, not fixed.
        let (_, line) = windows_launch::launch_arguments(
            std::path::Path::new(r"C:\Tools\build.bat"),
            &["C:\\dir\\".to_string(), "a&b".to_string()],
        )
        .expect("command line");
        let end = line
            .iter()
            .position(|unit| *unit == 0)
            .expect("NUL terminated");
        assert_eq!(
            String::from_utf16(&line[..end]).unwrap(),
            r#"cmd.exe /e:ON /v:OFF /d /c ""C:\Tools\build.bat" "C:\dir\\" "a&b"""#
        );
    }

    #[test]
    fn targets_with_a_trailing_dot_or_space_are_batch_targets_to_the_cmd_wrapper() {
        // Win32 strips trailing dots and spaces, so these name real batch files.
        for target in [r"C:\x\build.bat.", r"C:\x\build.cmd ", r"C:\x\BUILD.BAT. ."] {
            let (_, line) = windows_launch::launch_arguments(
                std::path::Path::new(target),
                &["a&b".to_string()],
            )
            .expect("command line");
            let end = line
                .iter()
                .position(|unit| *unit == 0)
                .expect("NUL terminated");
            let text = String::from_utf16(&line[..end]).unwrap();
            assert!(
                text.starts_with("cmd.exe /e:ON /v:OFF /d /c "),
                "{target:?} must use the batch wrapper: {text}"
            );
            assert!(text.contains("\"a&b\""), "{text}");
        }
    }

    #[test]
    fn a_double_quote_is_refused_for_a_real_batch_target() {
        let scratch = Scratch::new("bat-quote");
        let entry = direct(
            "bat",
            &batch_script(&scratch),
            &["{v}"],
            vec![text("v", true, None, None)],
        );
        let error = prepare_launch(
            &entry,
            &values(&[("v", "a\"b&echo INJECTED")]),
            &memory(&[]),
        )
        .unwrap_err();
        assert!(!error.contains("INJECTED"), "{error}");
    }
}
