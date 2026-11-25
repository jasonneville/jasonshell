//! Tier 3 item 3 (R4) RED tests: the declarative plugin search provider.
//!
//! UNWIRED on purpose. Wire in `providers/mod.rs`:
//!   `pub(crate) mod plugins;`
//!   `#[cfg(test)] mod plugins_tier3_tests;`
//! Plugins are OFF until enabled by id; rows carry validated actions only.

use super::plugins::{search_plugins, PluginsSearchInput};
use crate::search::contracts::{
    SearchProviderHealthState, SearchProviderId, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::search_plugins::{parse_manifest, PluginManifest};
use serde_json::json;

fn plugin(id: &str, name: &str, entries: serde_json::Value) -> PluginManifest {
    let bytes = serde_json::to_vec(&json!({
        "schemaVersion": 1, "id": id, "name": name, "entries": entries
    }))
    .unwrap();
    parse_manifest(&bytes).expect("fixture manifest parses")
}

fn links() -> PluginManifest {
    plugin(
        "my-links",
        "My links",
        json!([
            { "kind": "static", "id": "docs", "title": "Team docs", "keywords": ["wiki"],
              "action": { "type": "openUrl", "url": "https://example.com/docs" } },
            { "kind": "static", "id": "proj", "title": "Project folder",
              "action": { "type": "openPath", "path": "C:\\Work\\proj" } },
            { "kind": "static", "id": "build", "title": "Build everything",
              "action": { "type": "runQuickCommand", "commandId": "build" } },
            { "kind": "template", "id": "gh", "title": "Search GitHub", "keyword": "gh",
              "action": { "type": "openUrl", "url": "https://github.com/search?q={query}" } }
        ]),
    )
}

fn run(query: &str, plugins: &[PluginManifest], enabled: &[&str]) -> Vec<SearchResult> {
    let enabled: Vec<String> = enabled.iter().map(|id| id.to_string()).collect();
    search_plugins(
        query,
        20,
        &PluginsSearchInput {
            plugins,
            enabled: &enabled,
        },
    )
    .results
}

#[test]
fn plugins_are_off_by_default() {
    let plugins = [links()];
    assert!(run("team docs", &plugins, &[]).is_empty());
    assert!(run("gh svelte", &plugins, &[]).is_empty());
}

#[test]
fn only_enabled_plugins_produce_rows() {
    let other = plugin(
        "other",
        "Other",
        json!([{ "kind": "static", "id": "docs", "title": "Team docs elsewhere",
            "action": { "type": "openUrl", "url": "https://other.example/docs" } }]),
    );
    let plugins = [links(), other];
    let rows = run("team docs", &plugins, &["other"]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "plugin:other:docs");
    assert!(run("team docs", &plugins, &["not-installed"]).is_empty());
}

#[test]
fn static_url_entries_match_title_and_keywords() {
    let plugins = [links()];
    for query in ["team docs", "team", "wiki"] {
        let rows = run(query, &plugins, &["my-links"]);
        let row = rows
            .iter()
            .find(|r| r.id == "plugin:my-links:docs")
            .unwrap_or_else(|| panic!("{query} should find the docs entry"));
        assert_eq!(row.provider_id, SearchProviderId::Plugins);
        assert_eq!(row.kind, SearchResultKind::Web);
        assert_eq!(row.title, "Team docs");
        assert_eq!(row.subtitle.as_deref(), Some("My links"));
        assert_eq!(row.record_key, row.id);
        assert_eq!(
            row.action,
            SearchResultAction::OpenWebUrl {
                url: "https://example.com/docs".to_string()
            }
        );
        assert!(row.action.is_safe());
    }
}

#[test]
fn path_entries_become_folder_or_file_rows_with_the_path_action() {
    let plugins = [links()];
    let rows = run("project folder", &plugins, &["my-links"]);
    let row = rows
        .iter()
        .find(|r| r.id == "plugin:my-links:proj")
        .unwrap();
    assert!(matches!(
        row.action,
        SearchResultAction::OpenFolder { .. } | SearchResultAction::OpenFile { .. }
    ));
    match &row.action {
        SearchResultAction::OpenFolder { path } | SearchResultAction::OpenFile { path } => {
            assert_eq!(path, "C:\\Work\\proj")
        }
        _ => unreachable!(),
    }
}

#[test]
fn quick_command_entries_run_the_saved_command_by_namespaced_id() {
    let plugins = [links()];
    let rows = run("build everything", &plugins, &["my-links"]);
    let row = rows
        .iter()
        .find(|r| r.id == "plugin:my-links:build")
        .unwrap();
    assert_eq!(row.kind, SearchResultKind::Command);
    assert_eq!(
        row.action,
        SearchResultAction::RunCommand {
            command_id: "quick:build".to_string()
        }
    );
    assert!(row.action.is_safe());
}

#[test]
fn template_entries_need_the_keyword_and_non_empty_text() {
    let plugins = [links()];
    assert!(run("gh", &plugins, &["my-links"])
        .iter()
        .all(|r| r.id != "plugin:my-links:gh"));
    assert!(run("gh   ", &plugins, &["my-links"])
        .iter()
        .all(|r| !r.id.starts_with("plugin:my-links:gh")));
    assert!(run("github svelte", &plugins, &["my-links"])
        .iter()
        .all(|r| !r.id.starts_with("plugin:my-links:gh")));
    let rows = run("gh svelte runes", &plugins, &["my-links"]);
    let row = rows
        .iter()
        .find(|r| r.id.starts_with("plugin:my-links:gh"))
        .expect("template row");
    assert_eq!(
        row.action,
        SearchResultAction::OpenWebUrl {
            url: "https://github.com/search?q=svelte%20runes".to_string()
        }
    );
    assert_eq!(row.kind, SearchResultKind::Web);
    assert!(row.action.is_safe());
}

#[test]
fn template_keyword_matching_is_ascii_case_insensitive() {
    let plugins = [links()];
    let rows = run("GH Svelte", &plugins, &["my-links"]);
    assert!(rows.iter().any(|r| r.id.starts_with("plugin:my-links:gh")));
}

#[test]
fn template_rows_encode_hostile_text_and_never_change_the_origin() {
    let plugins = [links()];
    let rows = run("gh @evil.com/\"><x>&q=1#", &plugins, &["my-links"]);
    let row = rows
        .iter()
        .find(|r| r.id.starts_with("plugin:my-links:gh"))
        .expect("template row");
    let SearchResultAction::OpenWebUrl { url } = &row.action else {
        panic!("{:?}", row.action);
    };
    assert!(url.starts_with("https://github.com/search?q="), "{url}");
    assert!(
        !url["https://github.com/search?q=".len()..].contains(['/', '@', '"', '<', '>', '&', '#'])
    );
    assert!(row.action.is_safe());
}

#[test]
fn template_rows_for_different_text_have_different_record_keys() {
    let plugins = [links()];
    let one = run("gh alpha", &plugins, &["my-links"]);
    let two = run("gh beta", &plugins, &["my-links"]);
    let key = |rows: &[SearchResult]| {
        rows.iter()
            .find(|r| r.id.starts_with("plugin:my-links:gh"))
            .unwrap()
            .record_key
            .clone()
    };
    assert_ne!(
        key(&one),
        key(&two),
        "a stale activation must not open a newer search"
    );
}

#[test]
fn each_plugin_is_capped_at_five_rows_and_the_limit_is_honoured() {
    let entries: Vec<_> = (0..12)
        .map(|index| {
            json!({ "kind": "static", "id": format!("e{index}"), "title": format!("Shared title {index}"),
                "action": { "type": "openUrl", "url": "https://example.com/" } })
        })
        .collect();
    let plugins = [plugin("big", "Big", json!(entries))];
    assert_eq!(run("shared title", &plugins, &["big"]).len(), 5);
    let two = [
        plugin("big", "Big", json!(entries)),
        plugin("big2", "Big 2", json!(entries)),
    ];
    assert_eq!(run("shared title", &two, &["big", "big2"]).len(), 10);
    let limited = search_plugins(
        "shared title",
        3,
        &PluginsSearchInput {
            plugins: &two,
            enabled: &["big".to_string(), "big2".to_string()],
        },
    );
    assert_eq!(limited.results.len(), 3);
}

#[test]
fn unrelated_and_empty_queries_return_nothing() {
    let plugins = [links()];
    for query in ["", "   ", "zzzz"] {
        assert!(run(query, &plugins, &["my-links"]).is_empty(), "{query:?}");
    }
}

#[test]
fn health_reports_ready_with_enabled_plugins_and_disabled_without() {
    let plugins = [links()];
    let enabled = vec!["my-links".to_string()];
    let ready = search_plugins(
        "team",
        10,
        &PluginsSearchInput {
            plugins: &plugins,
            enabled: &enabled,
        },
    );
    assert_eq!(ready.health.provider_id, SearchProviderId::Plugins);
    assert_eq!(ready.health.state, SearchProviderHealthState::Ready);
    let none: Vec<String> = Vec::new();
    let off = search_plugins(
        "team",
        10,
        &PluginsSearchInput {
            plugins: &plugins,
            enabled: &none,
        },
    );
    assert_eq!(off.health.state, SearchProviderHealthState::Disabled);
}

#[test]
fn rows_never_carry_manifest_file_paths_or_internal_fields() {
    let plugins = [links()];
    for row in run("team", &plugins, &["my-links"]) {
        let json = serde_json::to_string(&row).unwrap();
        assert!(!json.contains("search-plugins"), "{json}");
        assert!(!json.contains(".json"), "{json}");
    }
}
