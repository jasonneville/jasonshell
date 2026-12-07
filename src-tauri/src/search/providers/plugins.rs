//! Declarative plugin entries as search rows. A plugin only produces rows once its id is enabled in
//! Settings. Static entries match through the shared matcher; template entries match only as
//! `<keyword> <text>` and carry the already expanded, re-validated URL.

use super::applied_timing;
use crate::search::contracts::{
    iso_now, SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState,
    SearchProviderId, SearchProviderTiming, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::search::matcher::{best_match, query_tokens};
use crate::search_plugins::{expand_template_url, PluginAction, PluginEntry, PluginManifest};
use std::time::Instant;

pub(crate) const PLUGIN_ROW_PREFIX: &str = "plugin:";
pub(crate) const PLUGIN_TEMPLATE_REASON: &str = "template";
pub(crate) const MAX_ROWS_PER_PLUGIN: usize = 5;
/// Template rows show the typed text; keep the title one readable line.
const MAX_TEMPLATE_TITLE_TEXT_CHARS: usize = 60;

#[derive(Clone, Copy, Debug)]
pub(crate) struct PluginsSearchInput<'a> {
    pub plugins: &'a [PluginManifest],
    /// `search.enabledPlugins`: ids the user switched on.
    pub enabled: &'a [String],
}

#[derive(Clone, Debug)]
pub(crate) struct PluginsSearchRun {
    pub results: Vec<SearchResult>,
    pub timing: SearchProviderTiming,
    pub health: SearchProviderHealth,
}

fn row_for(
    plugin: &PluginManifest,
    entry: &PluginEntry,
    id: String,
    title: String,
    action: &PluginAction,
    expanded_url: Option<String>,
    match_reason: &str,
) -> SearchResult {
    let (kind, result_action, path) = match action {
        PluginAction::OpenUrl(url) => (
            SearchResultKind::Web,
            SearchResultAction::OpenWebUrl {
                url: expanded_url.unwrap_or_else(|| url.clone()),
            },
            None,
        ),
        PluginAction::OpenPath(path) => {
            // Answered from the load-time probe: a search never touches the disk for a plugin path.
            let (kind, action) = if crate::search_plugins::is_probed_folder(path) {
                (
                    SearchResultKind::Folder,
                    SearchResultAction::OpenFolder { path: path.clone() },
                )
            } else {
                (
                    SearchResultKind::File,
                    SearchResultAction::OpenFile { path: path.clone() },
                )
            };
            (kind, action, Some(path.clone()))
        }
        PluginAction::RunQuickCommand(command_id) => (
            SearchResultKind::Command,
            SearchResultAction::RunCommand {
                command_id: format!("quick:{command_id}"),
            },
            None,
        ),
    };
    SearchResult {
        record_key: id.clone(),
        id,
        provider_id: SearchProviderId::Plugins,
        kind,
        title,
        subtitle: Some(plugin.name.clone()),
        path,
        action: result_action,
        terms: entry.keywords.clone(),
        aliases: Vec::new(),
        score: 0,
        provider_signal: 0,
        match_reason: match_reason.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

/// `<keyword> <text>` with a non-empty text, keyword compared ASCII case-insensitively.
fn template_text<'q>(entry: &PluginEntry, query: &'q str) -> Option<&'q str> {
    let keyword = entry.keyword.as_deref()?;
    let (first, rest) = query.split_once(char::is_whitespace)?;
    let text = rest.trim();
    (first.eq_ignore_ascii_case(keyword) && !text.is_empty()).then_some(text)
}

fn plugin_rows(plugin: &PluginManifest, query: &str, tokens: &[String]) -> Vec<SearchResult> {
    let mut scored: Vec<(i32, SearchResult)> = Vec::new();
    for entry in &plugin.entries {
        let id = format!("{PLUGIN_ROW_PREFIX}{}:{}", plugin.id, entry.id);
        if entry.is_template {
            let (Some(text), PluginAction::OpenUrl(template)) =
                (template_text(entry, query), &entry.action)
            else {
                continue;
            };
            let Ok(url) = expand_template_url(template, text) else {
                continue;
            };
            let shown: String = text.chars().take(MAX_TEMPLATE_TITLE_TEXT_CHARS).collect();
            scored.push((
                i32::MAX,
                row_for(
                    plugin,
                    entry,
                    // The typed text is part of the key: a stale activation can never open a newer search.
                    format!("{id}:{text}"),
                    format!("{}: {shown}", entry.title),
                    &entry.action,
                    Some(url),
                    PLUGIN_TEMPLATE_REASON,
                ),
            ));
            continue;
        }
        let Some(matched) = best_match(&entry.title, None, &entry.keywords, query, tokens, false)
        else {
            continue;
        };
        scored.push((
            matched.score,
            row_for(
                plugin,
                entry,
                id,
                entry.title.clone(),
                &entry.action,
                None,
                matched.reason,
            ),
        ));
    }
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored
        .into_iter()
        .take(MAX_ROWS_PER_PLUGIN)
        .map(|(_, row)| row)
        .collect()
}

pub(crate) fn search_plugins(
    query: &str,
    limit: usize,
    input: &PluginsSearchInput<'_>,
) -> PluginsSearchRun {
    let started_at = iso_now();
    let started = Instant::now();
    let query = query.trim();
    let tokens = query_tokens(query);
    let mut results = Vec::new();
    if !query.is_empty() && !tokens.is_empty() {
        for plugin in input
            .plugins
            .iter()
            .filter(|plugin| input.enabled.iter().any(|id| id == &plugin.id))
        {
            results.extend(plugin_rows(plugin, query, &tokens));
        }
    }
    results.truncate(limit);
    let enabled = !input.enabled.is_empty();
    let count = results.len();
    PluginsSearchRun {
        results,
        timing: applied_timing(
            SearchProviderId::Plugins,
            started,
            started_at,
            if enabled {
                SearchProviderCacheState::Hit
            } else {
                SearchProviderCacheState::Disabled
            },
            count,
        ),
        health: SearchProviderHealth {
            provider_id: SearchProviderId::Plugins,
            state: if enabled {
                SearchProviderHealthState::Ready
            } else {
                SearchProviderHealthState::Disabled
            },
            reason_code: None,
            message: (!enabled).then(|| "No search plugin is enabled".to_string()),
        },
    }
}
