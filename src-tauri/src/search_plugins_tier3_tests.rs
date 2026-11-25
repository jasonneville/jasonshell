//! Tier 3 item 3 (R4) RED tests: declarative search plugin manifests (strict parse, caps, URL/path safety, directory loading).
//!
//! UNWIRED on purpose. Wire in `main.rs`:
//!   `mod search_plugins;`
//!   `#[cfg(test)] #[path = "search_plugins_tier3_tests.rs"] mod search_plugins_tier3_tests;`
//! No code is ever loaded: manifests are data, actions are open-URL / open-path / run-saved-Quick-Command-by-id only.

use crate::search_plugins::{
    dir_stamp, expand_template_url, load_plugins_from_dir, parse_manifest, plugins_dir,
    ManifestError, PluginAction, MAX_ENTRIES_PER_MANIFEST, MAX_MANIFESTS, MAX_MANIFEST_BYTES,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-search-plugins-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn write(&self, name: &str, value: &Value) {
        fs::write(self.0.join(name), serde_json::to_vec(value).unwrap()).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn manifest(entries: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "id": "my-links", "name": "My links", "entries": entries })
}

fn static_url(id: &str, url: &str) -> Value {
    json!({ "kind": "static", "id": id, "title": "Entry", "action": { "type": "openUrl", "url": url } })
}

fn static_path(id: &str, path: &str) -> Value {
    json!({ "kind": "static", "id": id, "title": "Entry", "action": { "type": "openPath", "path": path } })
}

fn template(id: &str, keyword: &str, url: &str) -> Value {
    json!({ "kind": "template", "id": id, "title": "Template", "keyword": keyword,
        "action": { "type": "openUrl", "url": url } })
}

fn parse(value: &Value) -> Result<crate::search_plugins::PluginManifest, ManifestError> {
    parse_manifest(&serde_json::to_vec(value).unwrap())
}

fn error_of(value: Value) -> ManifestError {
    parse(&value).expect_err("manifest should be rejected")
}

// ---- happy path -------------------------------------------------------------------------------

#[test]
fn a_complete_manifest_parses_into_typed_entries() {
    let parsed = parse(&json!({
        "schemaVersion": 1, "id": "my-links", "name": "My links", "description": "Links I use",
        "entries": [
            { "kind": "static", "id": "docs", "title": "Docs", "keywords": ["docs", "help"],
              "action": { "type": "openUrl", "url": "https://example.com/docs" } },
            static_path("proj", "C:\\Work\\proj"),
            template("gh", "gh", "https://github.com/search?q={query}"),
            { "kind": "static", "id": "build", "title": "Build",
              "action": { "type": "runQuickCommand", "commandId": "build" } }
        ]
    }))
    .unwrap();
    assert_eq!(parsed.id, "my-links");
    assert_eq!(parsed.name, "My links");
    assert_eq!(parsed.description.as_deref(), Some("Links I use"));
    assert_eq!(parsed.entries.len(), 4);
    assert_eq!(parsed.entries[0].keywords, ["docs", "help"]);
    assert!(!parsed.entries[0].is_template);
    assert_eq!(
        parsed.entries[0].action,
        PluginAction::OpenUrl("https://example.com/docs".to_string())
    );
    assert_eq!(
        parsed.entries[1].action,
        PluginAction::OpenPath("C:\\Work\\proj".to_string())
    );
    assert!(parsed.entries[2].is_template);
    assert_eq!(parsed.entries[2].keyword.as_deref(), Some("gh"));
    assert_eq!(
        parsed.entries[3].action,
        PluginAction::RunQuickCommand("build".to_string())
    );
}

// ---- strictness -------------------------------------------------------------------------------

#[test]
fn unknown_versions_are_refused() {
    for version in [0, 2, 99] {
        let mut value = manifest(vec![static_url("a", "https://example.com/")]);
        value["schemaVersion"] = json!(version);
        assert_eq!(error_of(value), ManifestError::UnsupportedVersion(version));
    }
}

#[test]
fn a_missing_or_non_numeric_version_is_refused() {
    let mut value = manifest(vec![static_url("a", "https://example.com/")]);
    value.as_object_mut().unwrap().remove("schemaVersion");
    assert!(matches!(
        error_of(value),
        ManifestError::MissingField | ManifestError::InvalidJson
    ));
    let mut value = manifest(vec![static_url("a", "https://example.com/")]);
    value["schemaVersion"] = json!("1");
    assert!(matches!(
        error_of(value),
        ManifestError::InvalidJson | ManifestError::UnsupportedVersion(_)
    ));
}

#[test]
fn unknown_fields_are_refused_at_every_level() {
    let mut top = manifest(vec![static_url("a", "https://example.com/")]);
    top["exec"] = json!("calc.exe");
    assert_eq!(error_of(top), ManifestError::UnknownField);

    let mut entry = static_url("a", "https://example.com/");
    entry["args"] = json!(["--evil"]);
    assert_eq!(error_of(manifest(vec![entry])), ManifestError::UnknownField);

    let mut action = static_url("a", "https://example.com/");
    action["action"]["shell"] = json!(true);
    assert_eq!(
        error_of(manifest(vec![action])),
        ManifestError::UnknownField
    );
}

#[test]
fn unknown_entry_kinds_and_action_types_are_refused() {
    let mut entry = static_url("a", "https://example.com/");
    entry["kind"] = json!("script");
    assert!(matches!(
        error_of(manifest(vec![entry])),
        ManifestError::InvalidJson | ManifestError::UnknownField
    ));
    for action_type in [
        "runExecutable",
        "runCommand",
        "exec",
        "powershell",
        "openApp",
    ] {
        let mut entry = static_url("a", "https://example.com/");
        entry["action"] = json!({ "type": action_type, "path": "C:\\Windows\\notepad.exe" });
        assert!(
            parse(&manifest(vec![entry])).is_err(),
            "{action_type} must not be a plugin action"
        );
    }
}

#[test]
fn malformed_json_and_non_utf8_are_refused() {
    assert_eq!(
        parse_manifest(b"{not json").unwrap_err(),
        ManifestError::InvalidJson
    );
    assert_eq!(parse_manifest(b"").unwrap_err(), ManifestError::InvalidJson);
    assert_eq!(
        parse_manifest(&[0xff, 0xfe, 0x00]).unwrap_err(),
        ManifestError::InvalidJson
    );
    assert_eq!(
        parse_manifest(b"[]").unwrap_err(),
        ManifestError::InvalidJson
    );
    assert_eq!(
        parse_manifest(b"null").unwrap_err(),
        ManifestError::InvalidJson
    );
}

#[test]
fn a_utf8_bom_never_crashes_the_parser() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend(
        serde_json::to_vec(&manifest(vec![static_url("a", "https://example.com/")])).unwrap(),
    );
    let _ = parse_manifest(&bytes);
}

// ---- caps -------------------------------------------------------------------------------------

#[test]
fn oversized_manifests_are_refused_before_parsing() {
    assert_eq!(MAX_MANIFEST_BYTES, 64 * 1024);
    let padding = " ".repeat(MAX_MANIFEST_BYTES);
    let bytes = format!(
        "{}{padding}",
        serde_json::to_string(&manifest(vec![static_url("a", "https://example.com/")])).unwrap()
    );
    assert_eq!(
        parse_manifest(bytes.as_bytes()).unwrap_err(),
        ManifestError::TooLarge
    );
}

#[test]
fn a_manifest_at_the_entry_cap_parses_and_one_more_is_refused() {
    assert_eq!(MAX_ENTRIES_PER_MANIFEST, 100);
    let entries = |count: usize| -> Vec<Value> {
        (0..count)
            .map(|index| static_url(&format!("e{index}"), "https://example.com/"))
            .collect()
    };
    assert_eq!(parse(&manifest(entries(100))).unwrap().entries.len(), 100);
    assert_eq!(
        error_of(manifest(entries(101))),
        ManifestError::TooManyEntries
    );
}

#[test]
fn a_manifest_without_entries_is_refused() {
    assert_eq!(error_of(manifest(vec![])), ManifestError::Empty);
}

#[test]
fn duplicate_entry_ids_are_refused() {
    let duplicate = manifest(vec![
        static_url("same", "https://example.com/a"),
        static_url("same", "https://example.com/b"),
    ]);
    assert_eq!(
        error_of(duplicate),
        ManifestError::DuplicateEntryId("same".to_string())
    );
}

#[test]
fn ids_titles_and_keywords_are_validated() {
    let long_id = "a".repeat(65);
    for bad in [
        "",
        "UPPER",
        "has space",
        "-leading",
        "../x",
        long_id.as_str(),
    ] {
        let mut value = manifest(vec![static_url("a", "https://example.com/")]);
        value["id"] = json!(bad);
        assert_eq!(
            error_of(value),
            ManifestError::InvalidId,
            "plugin id {bad:?}"
        );
        assert_eq!(
            error_of(manifest(vec![static_url(bad, "https://example.com/")])),
            ManifestError::InvalidId,
            "entry id {bad:?}"
        );
    }
    let long_title = "t".repeat(81);
    let mut title = static_url("a", "https://example.com/");
    for bad in ["", "\u{7}bell", long_title.as_str()] {
        title["title"] = json!(bad);
        assert_eq!(
            error_of(manifest(vec![title.clone()])),
            ManifestError::InvalidText,
            "{bad:?}"
        );
    }
    let mut keywords = static_url("a", "https://example.com/");
    for bad in [
        json!(["UPPER"]),
        json!([""]),
        json!(["has space"]),
        json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]),
    ] {
        keywords["keywords"] = bad.clone();
        assert_eq!(
            error_of(manifest(vec![keywords.clone()])),
            ManifestError::InvalidKeyword,
            "{bad}"
        );
    }
}

// ---- URL safety -------------------------------------------------------------------------------

#[test]
fn only_http_and_https_urls_are_accepted() {
    for url in [
        "javascript:alert(1)",
        "file:///C:/Windows/System32/cmd.exe",
        "data:text/html,<script>1</script>",
        "ms-settings:display",
        "ftp://example.com/",
        "calc://run",
        "//example.com/",
        "example.com",
        "https://user:pw@example.com/",
        "https://exa mple.com/",
        "https://example.com/\"quoted",
        "https://example.com/back\\slash",
    ] {
        assert_eq!(
            error_of(manifest(vec![static_url("a", url)])),
            ManifestError::InvalidUrl,
            "{url}"
        );
    }
    assert!(parse(&manifest(vec![static_url(
        "a",
        "http://localhost:8080/x?y=1#z"
    )]))
    .is_ok());
    assert!(parse(&manifest(vec![static_url("a", "https://example.com/")])).is_ok());
}

#[test]
fn static_urls_may_not_contain_braces() {
    assert_eq!(
        error_of(manifest(vec![static_url(
            "a",
            "https://example.com/{query}"
        )])),
        ManifestError::PlaceholderInStatic
    );
}

#[test]
fn templates_need_exactly_one_placeholder_outside_scheme_and_authority() {
    assert!(parse(&manifest(vec![template(
        "t",
        "gh",
        "https://github.com/search?q={query}"
    )]))
    .is_ok());
    for url in [
        "https://github.com/search",
        "https://github.com/{query}/{query}",
        "https://{query}.example.com/",
        "{query}://example.com/",
        "https://example.com@{query}/",
    ] {
        let error = error_of(manifest(vec![template("t", "gh", url)]));
        assert!(
            matches!(
                error,
                ManifestError::TemplateWithoutPlaceholder | ManifestError::InvalidUrl
            ),
            "{url} -> {error:?}"
        );
    }
}

#[test]
fn template_keywords_are_required_and_validated() {
    let mut entry = template("t", "gh", "https://github.com/search?q={query}");
    entry.as_object_mut().unwrap().remove("keyword");
    assert!(matches!(
        error_of(manifest(vec![entry])),
        ManifestError::MissingField | ManifestError::InvalidKeyword
    ));
    assert_eq!(
        error_of(manifest(vec![template(
            "t",
            "Has Space",
            "https://github.com/?q={query}"
        )])),
        ManifestError::InvalidKeyword
    );
}

#[test]
fn expand_template_percent_encodes_the_query_as_utf8() {
    let url = expand_template_url(
        "https://github.com/search?q={query}&type=code",
        "a b&c=d/é#x?",
    )
    .unwrap();
    assert_eq!(
        url,
        "https://github.com/search?q=a%20b%26c%3Dd%2F%C3%A9%23x%3F&type=code"
    );
}

#[test]
fn expand_template_keeps_unreserved_and_encodes_everything_else() {
    let url = expand_template_url("https://e.com/?q={query}", "AZaz09-._~").unwrap();
    assert_eq!(url, "https://e.com/?q=AZaz09-._~");
    let url = expand_template_url("https://e.com/?q={query}", "\"'<>\\%+").unwrap();
    assert_eq!(url, "https://e.com/?q=%22%27%3C%3E%5C%25%2B");
}

#[test]
fn expand_template_cannot_inject_a_host_scheme_or_second_placeholder() {
    let prefix = "https://e.com/?q=";
    for query in [
        "@evil.com",
        "//evil.com",
        "javascript:1",
        "{query}",
        "https://evil.com",
        "\r\nHost: evil",
    ] {
        let url = expand_template_url("https://e.com/?q={query}", query).unwrap();
        assert!(url.starts_with(prefix), "{url}");
        assert!(
            !url[prefix.len()..].contains(['/', '@', ':', '{', '}', '\r', '\n', ' ']),
            "{url}"
        );
    }
}

#[test]
fn expand_template_refuses_over_long_results_and_non_templates() {
    let long = "x".repeat(5000);
    assert!(expand_template_url("https://e.com/?q={query}", &long).is_err());
    assert!(expand_template_url("https://e.com/static", "q").is_err());
    assert!(expand_template_url("javascript:{query}", "q").is_err());
}

// ---- path safety ------------------------------------------------------------------------------

#[test]
fn only_absolute_drive_paths_are_accepted() {
    for path in [
        "C:\\Work\\proj",
        "D:\\",
        "C:\\Users\\me\\My Documents\\file.txt",
        "c:\\lower\\case",
    ] {
        assert!(
            parse(&manifest(vec![static_path("a", path)])).is_ok(),
            "{path}"
        );
    }
}

#[test]
fn unc_device_relative_and_traversal_paths_are_refused() {
    for path in [
        "\\\\server\\share\\x",
        "//server/share/x",
        "\\\\?\\C:\\Windows",
        "\\\\.\\PhysicalDrive0",
        "..\\x",
        ".\\x",
        "x\\y",
        "\\Windows",
        "C:relative",
        "C:\\Work\\..\\Windows",
        "C:\\Work\\.\\x",
        "C:\\Work\\<x>",
        "C:\\Work\\a|b",
        "C:\\Work\\a?b",
        "C:\\Work\\a*b",
        "C:\\Work\\\"quoted\"",
        "C:\\Work\\nul",
        "C:\\Work\\x\u{0}y",
        "",
        "   ",
        "ms-settings:display",
        "%SystemRoot%\\System32",
        "~\\x",
    ] {
        assert_eq!(
            error_of(manifest(vec![static_path("a", path)])),
            ManifestError::InvalidPath,
            "{path:?}"
        );
    }
    let long = format!("C:\\{}", "a".repeat(300));
    assert_eq!(
        error_of(manifest(vec![static_path("a", &long)])),
        ManifestError::InvalidPath
    );
}

#[test]
fn quick_command_ids_use_a_strict_charset() {
    let command = |id: &str| {
        json!({ "kind": "static", "id": "a", "title": "Run",
            "action": { "type": "runQuickCommand", "commandId": id } })
    };
    assert!(parse(&manifest(vec![command("build_all-2")])).is_ok());
    let long_id = "a".repeat(65);
    for bad in [
        "",
        "has space",
        "a;b",
        "..\\x",
        "quick:build",
        long_id.as_str(),
    ] {
        assert_eq!(
            error_of(manifest(vec![command(bad)])),
            ManifestError::InvalidCommandId,
            "{bad:?}"
        );
    }
}

#[test]
fn actions_accept_no_arguments() {
    let entry = json!({ "kind": "static", "id": "a", "title": "Run",
        "action": { "type": "runQuickCommand", "commandId": "build", "args": ["--x"] } });
    assert_eq!(error_of(manifest(vec![entry])), ManifestError::UnknownField);
    let entry = json!({ "kind": "static", "id": "a", "title": "Open",
        "action": { "type": "openPath", "path": "C:\\Work", "args": ["--x"] } });
    assert_eq!(error_of(manifest(vec![entry])), ManifestError::UnknownField);
}

// ---- directory loading ------------------------------------------------------------------------

#[test]
fn plugins_live_under_local_app_data_jasonshell_search_plugins() {
    let dir = plugins_dir(Path::new("C:\\Users\\me\\AppData\\Local"));
    assert_eq!(
        dir,
        PathBuf::from("C:\\Users\\me\\AppData\\Local")
            .join("JasonShell")
            .join("search-plugins")
    );
}

#[test]
fn loading_reads_only_json_files_and_reports_errors_by_file_name_only() {
    let dir = TempDir::new("load");
    dir.write(
        "good.json",
        &manifest(vec![static_url("a", "https://example.com/")]),
    );
    let mut bad = manifest(vec![static_url("a", "javascript:1")]);
    bad["id"] = json!("bad-plugin");
    dir.write("bad.json", &bad);
    fs::write(dir.path().join("notes.txt"), "not a manifest").unwrap();
    fs::create_dir_all(dir.path().join("nested.json")).unwrap();

    let loaded = load_plugins_from_dir(dir.path());
    assert_eq!(loaded.plugins.len(), 1);
    assert_eq!(loaded.plugins[0].id, "my-links");
    assert_eq!(loaded.errors.len(), 1);
    assert_eq!(loaded.errors[0].file, "bad.json");
    assert_eq!(loaded.errors[0].error, ManifestError::InvalidUrl);
    let rendered = format!("{:?}", loaded.errors);
    assert!(
        !rendered.contains(dir.path().to_str().unwrap()),
        "errors must not leak absolute paths: {rendered}"
    );
}

#[test]
fn a_missing_directory_is_an_empty_ok_result() {
    let dir = TempDir::new("missing");
    let loaded = load_plugins_from_dir(&dir.path().join("does-not-exist"));
    assert!(loaded.plugins.is_empty() && loaded.errors.is_empty());
}

#[test]
fn duplicate_plugin_ids_keep_the_first_file_by_name_and_report_the_rest() {
    let dir = TempDir::new("dupe");
    let mut first = manifest(vec![static_url("a", "https://example.com/first")]);
    first["name"] = json!("First");
    let mut second = manifest(vec![static_url("a", "https://example.com/second")]);
    second["name"] = json!("Second");
    dir.write("b.json", &second);
    dir.write("a.json", &first);
    let loaded = load_plugins_from_dir(dir.path());
    assert_eq!(loaded.plugins.len(), 1);
    assert_eq!(loaded.plugins[0].name, "First");
    assert_eq!(loaded.errors.len(), 1);
    assert_eq!(loaded.errors[0].file, "b.json");
    assert_eq!(loaded.errors[0].error, ManifestError::DuplicatePluginId);
}

#[test]
fn only_the_first_32_manifests_are_read() {
    assert_eq!(MAX_MANIFESTS, 32);
    let dir = TempDir::new("many");
    for index in 0..40 {
        let mut value = manifest(vec![static_url("a", "https://example.com/")]);
        value["id"] = json!(format!("plugin-{index:02}"));
        dir.write(&format!("p{index:02}.json"), &value);
    }
    let loaded = load_plugins_from_dir(dir.path());
    assert_eq!(loaded.plugins.len(), 32);
    assert_eq!(loaded.plugins.last().unwrap().id, "plugin-31");
}

#[test]
fn an_oversized_file_is_reported_as_too_large() {
    let dir = TempDir::new("big");
    fs::write(
        dir.path().join("huge.json"),
        vec![b' '; MAX_MANIFEST_BYTES + 10],
    )
    .unwrap();
    let loaded = load_plugins_from_dir(dir.path());
    assert!(loaded.plugins.is_empty());
    assert_eq!(loaded.errors[0].error, ManifestError::TooLarge);
}

#[test]
fn the_stamp_changes_when_a_file_is_added_changed_or_removed_and_not_otherwise() {
    let dir = TempDir::new("stamp");
    let empty = dir_stamp(dir.path());
    assert_eq!(empty, dir_stamp(dir.path()), "stable while nothing changes");
    dir.write(
        "a.json",
        &manifest(vec![static_url("a", "https://example.com/")]),
    );
    let one = dir_stamp(dir.path());
    assert_ne!(empty, one);
    assert_eq!(one, dir_stamp(dir.path()));
    dir.write(
        "a.json",
        &manifest(vec![
            static_url("a", "https://example.com/"),
            static_url("b", "https://example.com/b"),
        ]),
    );
    assert_ne!(one, dir_stamp(dir.path()), "a size change is detected");
    fs::remove_file(dir.path().join("a.json")).unwrap();
    assert_eq!(empty, dir_stamp(dir.path()));
    let missing = dir_stamp(&dir.path().join("nope"));
    assert_eq!(missing, dir_stamp(&dir.path().join("also-nope")));
}

#[test]
fn loaded_plugins_carry_the_stamp_taken_before_reading() {
    let dir = TempDir::new("stamp-load");
    dir.write(
        "a.json",
        &manifest(vec![static_url("a", "https://example.com/")]),
    );
    let stamp = dir_stamp(dir.path());
    assert_eq!(load_plugins_from_dir(dir.path()).stamp, stamp);
}
