//! Tier 3 item 3 (R1) RED tests: per-kind result actions, registry resolution, confirmation gate, planning.
//!
//! UNWIRED on purpose. Wire in `search/mod.rs`:
//!   `pub(crate) mod actions;`
//!   `#[cfg(test)] mod actions_tier3_tests;`
//! Seams are specified in the item-3 contract (R1). Pure only: no Win32, no Tauri.

use super::actions::{
    actions_for, plan_action, ActionContext, ActionPlan, ConfirmationGate, PlanRefusal,
    RegisteredResult, RegisteredSearch, ResolveError, ResultActionId, ResultRegistry,
    WindowIdentity, CONFIRMATION_TTL, MAX_REGISTERED_RESULTS,
};
use super::contracts::{SearchProviderId, SearchResult, SearchResultAction, SearchResultKind};
use crate::window_snap::SnapAction;
use std::time::{Duration, Instant};
use ResultActionId::*;

fn result(
    id: &str,
    provider: SearchProviderId,
    kind: SearchResultKind,
    title: &str,
    path: Option<&str>,
    action: SearchResultAction,
) -> SearchResult {
    SearchResult {
        id: id.to_string(),
        provider_id: provider,
        kind,
        title: title.to_string(),
        subtitle: None,
        path: path.map(str::to_string),
        action,
        terms: Vec::new(),
        aliases: Vec::new(),
        score: 100,
        provider_signal: 0,
        match_reason: "prefix".to_string(),
        record_key: id.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

fn registered(result: SearchResult) -> RegisteredResult {
    RegisteredResult {
        result,
        window_identity: None,
    }
}

fn app() -> SearchResult {
    result(
        "app:code",
        SearchProviderId::Apps,
        SearchResultKind::App,
        "Visual Studio Code",
        Some("C:\\Apps\\Code.lnk"),
        SearchResultAction::OpenApp {
            path: "C:\\Apps\\Code.lnk".to_string(),
        },
    )
}

fn folder() -> SearchResult {
    result(
        "folder:work",
        SearchProviderId::LocalFolders,
        SearchResultKind::Folder,
        "Work",
        Some("C:\\Users\\me\\Work"),
        SearchResultAction::OpenFolder {
            path: "C:\\Users\\me\\Work".to_string(),
        },
    )
}

fn file() -> SearchResult {
    result(
        "everything:report",
        SearchProviderId::Everything,
        SearchResultKind::File,
        "report.docx",
        Some("C:\\data\\report.docx"),
        SearchResultAction::OpenFile {
            path: "C:\\data\\report.docx".to_string(),
        },
    )
}

fn window_row() -> SearchResult {
    result(
        "window:4660",
        SearchProviderId::OpenWindows,
        SearchResultKind::Window,
        "Notes - Editor",
        Some("C:\\Apps\\editor.exe"),
        SearchResultAction::FocusWindow {
            window_id: "4660".to_string(),
        },
    )
}

fn quick() -> SearchResult {
    result(
        "quick:build",
        SearchProviderId::Commands,
        SearchResultKind::Command,
        "Build all",
        None,
        SearchResultAction::RunCommand {
            command_id: "quick:build".to_string(),
        },
    )
}

fn builtin() -> SearchResult {
    result(
        "command:open-settings",
        SearchProviderId::Commands,
        SearchResultKind::Command,
        "Open settings",
        None,
        SearchResultAction::RunCommand {
            command_id: "command:open-settings".to_string(),
        },
    )
}

fn calculator() -> SearchResult {
    result(
        "calculator",
        SearchProviderId::Calculator,
        SearchResultKind::Calculator,
        "42",
        None,
        SearchResultAction::CopyText {
            text: "42".to_string(),
        },
    )
}

fn web(url: &str) -> SearchResult {
    result(
        "web:search",
        SearchProviderId::Web,
        SearchResultKind::Web,
        "Search the web",
        None,
        SearchResultAction::OpenWebUrl {
            url: url.to_string(),
        },
    )
}

fn bookmark() -> SearchResult {
    result(
        "bookmark:svelte",
        SearchProviderId::Bookmarks,
        SearchResultKind::Bookmark,
        "Svelte",
        None,
        SearchResultAction::OpenBookmark {
            url: "https://svelte.dev/".to_string(),
        },
    )
}

fn setting() -> SearchResult {
    result(
        "setting:display",
        SearchProviderId::Settings,
        SearchResultKind::Setting,
        "Display",
        None,
        SearchResultAction::OpenSetting {
            uri: "ms-settings:display".to_string(),
        },
    )
}

fn clipboard() -> SearchResult {
    result(
        "clipboard:c-1",
        SearchProviderId::Clipboard,
        SearchResultKind::Clipboard,
        "preview text",
        None,
        SearchResultAction::ClipboardEntry {
            entry_id: "c-1".to_string(),
        },
    )
}

fn window_action_row() -> SearchResult {
    result(
        "window-action:left",
        SearchProviderId::WindowActions,
        SearchResultKind::WindowAction,
        "Snap left",
        None,
        SearchResultAction::WindowSnap {
            action: SnapAction::Left,
        },
    )
}

fn ctx() -> ActionContext {
    ActionContext {
        has_previous_window: true,
    }
}

fn ids(result: &SearchResult, ctx: &ActionContext) -> Vec<ResultActionId> {
    actions_for(result, ctx).into_iter().map(|a| a.id).collect()
}

// ---- actions per kind -------------------------------------------------------------------------

#[test]
fn app_actions_in_order() {
    assert_eq!(
        ids(&app(), &ctx()),
        [
            Open,
            RunAsAdministrator,
            OpenFileLocation,
            CopyPath,
            CopyName
        ]
    );
}

#[test]
fn folder_actions_in_order() {
    assert_eq!(
        ids(&folder(), &ctx()),
        [
            Open,
            OpenInTerminal,
            OpenInStack,
            PinFolder,
            CopyPath,
            CopyName
        ]
    );
}

#[test]
fn file_actions_in_order() {
    assert_eq!(
        ids(&file(), &ctx()),
        [Open, OpenFileLocation, CopyPath, CopyName]
    );
}

#[test]
fn window_actions_in_order_with_danger_only_on_close() {
    let list = actions_for(&window_row(), &ctx());
    let order: Vec<_> = list.iter().map(|a| a.id).collect();
    assert_eq!(
        order,
        [
            Focus,
            Minimize,
            Maximize,
            Restore,
            SnapLeft,
            SnapRight,
            SnapTopLeft,
            SnapTopRight,
            SnapBottomLeft,
            SnapBottomRight,
            Center,
            RequestClose
        ]
    );
    let dangerous: Vec<_> = list.iter().filter(|a| a.danger).map(|a| a.id).collect();
    assert_eq!(dangerous, [RequestClose]);
}

#[test]
fn quick_command_and_builtin_command_actions() {
    assert_eq!(ids(&quick(), &ctx()), [Run, OpenInPanel, CopyLabel]);
    assert_eq!(ids(&builtin(), &ctx()), [Run, CopyLabel]);
}

#[test]
fn calculator_web_bookmark_and_setting_actions() {
    assert_eq!(ids(&calculator(), &ctx()), [CopyResult, CopyExpression]);
    assert_eq!(
        ids(&web("https://www.google.com/search?q=x"), &ctx()),
        [Open, CopyUrl]
    );
    assert_eq!(ids(&bookmark(), &ctx()), [Open, CopyUrl]);
    assert_eq!(ids(&setting(), &ctx()), [Open, CopyName]);
}

#[test]
fn clipboard_actions_depend_on_a_previous_window_and_delete_is_dangerous() {
    let with_target = actions_for(&clipboard(), &ctx());
    assert_eq!(
        with_target.iter().map(|a| a.id).collect::<Vec<_>>(),
        [Copy, PasteToPreviousWindow, Delete]
    );
    assert!(with_target.iter().find(|a| a.id == Delete).unwrap().danger);
    assert!(!with_target.iter().find(|a| a.id == Copy).unwrap().danger);
    let without = ids(
        &clipboard(),
        &ActionContext {
            has_previous_window: false,
        },
    );
    assert_eq!(without, [Copy, Delete]);
}

#[test]
fn window_action_provider_rows_only_run() {
    assert_eq!(ids(&window_action_row(), &ctx()), [Run]);
}

#[test]
fn plugin_rows_get_actions_from_their_action_kind() {
    let mut url = web("https://github.com/search?q=svelte");
    url.provider_id = SearchProviderId::Plugins;
    url.id = "plugin:links:gh:svelte".to_string();
    assert_eq!(ids(&url, &ctx()), [Open, CopyUrl]);
    let mut path = folder();
    path.provider_id = SearchProviderId::Plugins;
    assert_eq!(ids(&path, &ctx()).first(), Some(&Open));
    let mut command = quick();
    command.provider_id = SearchProviderId::Plugins;
    assert_eq!(ids(&command, &ctx()), [Run, OpenInPanel, CopyLabel]);
}

#[test]
fn every_descriptor_has_a_label_a_unique_id_and_no_empty_hint() {
    let rows = [
        app(),
        folder(),
        file(),
        window_row(),
        quick(),
        builtin(),
        calculator(),
        web("https://example.com/"),
        bookmark(),
        setting(),
        clipboard(),
        window_action_row(),
    ];
    for row in rows {
        let list = actions_for(&row, &ctx());
        assert!(!list.is_empty(), "{}", row.id);
        let mut seen = std::collections::HashSet::new();
        for action in &list {
            assert!(!action.label.trim().is_empty(), "{:?}", action.id);
            assert!(
                seen.insert(action.id),
                "duplicate {:?} for {}",
                action.id,
                row.id
            );
            if let Some(hint) = &action.shortcut_hint {
                assert!(!hint.trim().is_empty(), "{:?}", action.id);
            }
        }
    }
}

#[test]
fn descriptors_serialize_camel_case() {
    let list = actions_for(&window_row(), &ctx());
    let json = serde_json::to_value(&list[0]).unwrap();
    assert_eq!(json["id"], "focus");
    assert!(json.get("shortcut_hint").is_none());
    assert_eq!(json["danger"], false);
    let close = serde_json::to_value(list.last().unwrap()).unwrap();
    assert_eq!(close["id"], "requestClose");
    assert_eq!(close["danger"], true);
    assert_eq!(serde_json::to_value(SnapTopLeft).unwrap(), "snapTopLeft");
}

#[test]
fn snap_ids_map_to_geometry_actions() {
    assert_eq!(SnapLeft.snap_action(), Some(SnapAction::Left));
    assert_eq!(SnapBottomRight.snap_action(), Some(SnapAction::BottomRight));
    assert_eq!(SnapCenterThird.snap_action(), Some(SnapAction::CenterThird));
    assert_eq!(Maximize.snap_action(), Some(SnapAction::Maximize));
    assert_eq!(Restore.snap_action(), Some(SnapAction::Restore));
    assert_eq!(Center.snap_action(), Some(SnapAction::Center));
    assert_eq!(Open.snap_action(), None);
    assert_eq!(Minimize.snap_action(), None);
}

// ---- registry ---------------------------------------------------------------------------------

fn search(sequence: u64, rows: Vec<SearchResult>) -> RegisteredSearch {
    RegisteredSearch {
        sequence,
        query: "q".to_string(),
        results: rows.into_iter().map(registered).collect(),
    }
}

#[test]
fn resolve_returns_the_row_for_the_current_sequence() {
    let mut registry = ResultRegistry::new();
    assert!(registry.record(search(5, vec![app(), folder()])));
    let found = registry.resolve("folder:work", "folder:work", 5).unwrap();
    assert_eq!(found.result.title, "Work");
}

#[test]
fn resolve_distinguishes_gone_stale_and_record_key_mismatch() {
    let mut registry = ResultRegistry::new();
    registry.record(search(5, vec![app()]));
    assert_eq!(
        registry.resolve("nope", "nope", 5).unwrap_err(),
        ResolveError::Gone
    );
    assert_eq!(
        registry.resolve("app:code", "app:code", 4).unwrap_err(),
        ResolveError::StaleSequence
    );
    assert_eq!(
        registry.resolve("app:code", "app:code", 6).unwrap_err(),
        ResolveError::StaleSequence
    );
    assert_eq!(
        registry.resolve("app:code", "app:other", 5).unwrap_err(),
        ResolveError::RecordKeyMismatch
    );
}

#[test]
fn an_older_sequence_never_replaces_a_newer_one() {
    let mut registry = ResultRegistry::new();
    assert!(registry.record(search(9, vec![app()])));
    assert!(!registry.record(search(8, vec![folder()])));
    assert!(registry.resolve("app:code", "app:code", 9).is_ok());
    assert!(registry.resolve("folder:work", "folder:work", 8).is_err());
}

#[test]
fn the_same_sequence_replaces_so_interim_results_become_final() {
    let mut registry = ResultRegistry::new();
    assert!(registry.record(search(3, vec![app()])));
    assert!(registry.record(search(3, vec![app(), folder()])));
    assert!(registry.resolve("folder:work", "folder:work", 3).is_ok());
}

#[test]
fn a_newer_sequence_invalidates_every_older_activation() {
    let mut registry = ResultRegistry::new();
    registry.record(search(3, vec![app()]));
    registry.record(search(4, vec![folder()]));
    assert_eq!(
        registry.resolve("app:code", "app:code", 3).unwrap_err(),
        ResolveError::StaleSequence
    );
}

#[test]
fn duplicate_ids_are_told_apart_by_record_key() {
    let mut first = app();
    first.record_key = "app:first".to_string();
    let mut second = app();
    second.record_key = "app:second".to_string();
    second.title = "Second".to_string();
    let mut registry = ResultRegistry::new();
    registry.record(search(1, vec![first, second]));
    assert_eq!(
        registry
            .resolve("app:code", "app:second", 1)
            .unwrap()
            .result
            .title,
        "Second"
    );
    assert_eq!(
        registry
            .resolve("app:code", "app:first", 1)
            .unwrap()
            .result
            .title,
        "Visual Studio Code"
    );
}

#[test]
fn the_registry_is_bounded_and_clear_empties_it() {
    let mut registry = ResultRegistry::new();
    let rows: Vec<SearchResult> = (0..(MAX_REGISTERED_RESULTS + 50))
        .map(|index| {
            let mut row = file();
            row.id = format!("file:{index}");
            row.record_key = row.id.clone();
            row
        })
        .collect();
    registry.record(search(1, rows));
    assert!(registry.resolve("file:0", "file:0", 1).is_ok());
    assert!(registry
        .resolve(
            &format!("file:{}", MAX_REGISTERED_RESULTS + 10),
            &format!("file:{}", MAX_REGISTERED_RESULTS + 10),
            1
        )
        .is_err());
    registry.clear();
    assert_eq!(
        registry.resolve("file:0", "file:0", 1).unwrap_err(),
        ResolveError::Gone
    );
}

#[test]
fn the_registry_keeps_the_query_for_copy_expression() {
    let mut registry = ResultRegistry::new();
    registry.record(RegisteredSearch {
        sequence: 1,
        query: "  2+40  ".to_string(),
        results: vec![registered(calculator())],
    });
    assert_eq!(registry.query(), "  2+40  ");
}

// ---- confirmation gate ------------------------------------------------------------------------

#[test]
fn a_confirmation_token_is_single_use_and_bound_to_result_and_action() {
    let now = Instant::now();
    let mut gate = ConfirmationGate::new();
    let token = gate.issue("window:4660", "window:4660", RequestClose, now);
    assert!(!token.is_empty());
    assert!(!gate.consume(&token, "window:4660", "window:4660", Delete, now));
    let token = gate.issue("window:4660", "window:4660", RequestClose, now);
    assert!(!gate.consume(&token, "window:other", "window:4660", RequestClose, now));
    let token = gate.issue("window:4660", "window:4660", RequestClose, now);
    assert!(!gate.consume(&token, "window:4660", "window:changed", RequestClose, now));
    let token = gate.issue("window:4660", "window:4660", RequestClose, now);
    assert!(gate.consume(&token, "window:4660", "window:4660", RequestClose, now));
    assert!(
        !gate.consume(&token, "window:4660", "window:4660", RequestClose, now),
        "tokens are single use"
    );
}

#[test]
fn a_confirmation_token_expires() {
    let now = Instant::now();
    let mut gate = ConfirmationGate::new();
    assert_eq!(CONFIRMATION_TTL, Duration::from_secs(10));
    let token = gate.issue("w", "w", RequestClose, now);
    assert!(!gate.consume(
        &token,
        "w",
        "w",
        RequestClose,
        now + CONFIRMATION_TTL + Duration::from_millis(1)
    ));
    let token = gate.issue("w", "w", RequestClose, now);
    assert!(gate.consume(
        &token,
        "w",
        "w",
        RequestClose,
        now + CONFIRMATION_TTL - Duration::from_millis(1)
    ));
}

#[test]
fn issuing_a_new_token_invalidates_the_previous_one_and_tokens_differ() {
    let now = Instant::now();
    let mut gate = ConfirmationGate::new();
    let first = gate.issue("w", "w", RequestClose, now);
    let second = gate.issue("w", "w", RequestClose, now);
    assert_ne!(first, second);
    assert!(!gate.consume(&first, "w", "w", RequestClose, now));
    assert!(gate.consume(&second, "w", "w", RequestClose, now));
}

#[test]
fn unknown_and_empty_tokens_are_rejected() {
    let now = Instant::now();
    let mut gate = ConfirmationGate::new();
    assert!(!gate.consume("", "w", "w", RequestClose, now));
    gate.issue("w", "w", RequestClose, now);
    assert!(!gate.consume("guess", "w", "w", RequestClose, now));
}

// ---- planning ---------------------------------------------------------------------------------

fn identity() -> WindowIdentity {
    WindowIdentity {
        hwnd: 0x1234,
        process_id: 77,
        creation_time: 9,
    }
}

fn with_identity(result: SearchResult) -> RegisteredResult {
    RegisteredResult {
        result,
        window_identity: Some(identity()),
    }
}

#[test]
fn copy_actions_copy_exactly_the_documented_text() {
    let plan = |row: SearchResult, action| plan_action(&registered(row), "2+40", action, &ctx());
    assert_eq!(
        plan(file(), CopyPath),
        Ok(ActionPlan::CopyText("C:\\data\\report.docx".to_string()))
    );
    assert_eq!(
        plan(file(), CopyName),
        Ok(ActionPlan::CopyText("report.docx".to_string()))
    );
    assert_eq!(
        plan(folder(), CopyName),
        Ok(ActionPlan::CopyText("Work".to_string()))
    );
    assert_eq!(
        plan(app(), CopyName),
        Ok(ActionPlan::CopyText("Visual Studio Code".to_string()))
    );
    assert_eq!(
        plan(quick(), CopyLabel),
        Ok(ActionPlan::CopyText("Build all".to_string()))
    );
    assert_eq!(
        plan(calculator(), CopyResult),
        Ok(ActionPlan::CopyText("42".to_string()))
    );
    assert_eq!(
        plan(calculator(), CopyExpression),
        Ok(ActionPlan::CopyText("2+40".to_string()))
    );
    assert_eq!(
        plan(bookmark(), CopyUrl),
        Ok(ActionPlan::CopyText("https://svelte.dev/".to_string()))
    );
}

#[test]
fn copy_expression_trims_the_recorded_query() {
    assert_eq!(
        plan_action(
            &registered(calculator()),
            "  2+40 \n",
            CopyExpression,
            &ctx()
        ),
        Ok(ActionPlan::CopyText("2+40".to_string()))
    );
}

#[test]
fn open_and_reveal_plans_use_the_row_path() {
    let plan = |row: SearchResult, action| plan_action(&registered(row), "q", action, &ctx());
    assert_eq!(
        plan(file(), Open),
        Ok(ActionPlan::OpenPath("C:\\data\\report.docx".to_string()))
    );
    assert_eq!(
        plan(file(), OpenFileLocation),
        Ok(ActionPlan::RevealInExplorer(
            "C:\\data\\report.docx".to_string()
        ))
    );
    assert_eq!(
        plan(app(), RunAsAdministrator),
        Ok(ActionPlan::RunElevated("C:\\Apps\\Code.lnk".to_string()))
    );
    assert_eq!(
        plan(folder(), PinFolder),
        Ok(ActionPlan::PinFolder("C:\\Users\\me\\Work".to_string()))
    );
    assert_eq!(
        plan(folder(), OpenInTerminal),
        Ok(ActionPlan::OpenInTerminal(
            "C:\\Users\\me\\Work".to_string()
        ))
    );
    assert_eq!(
        plan(folder(), OpenInStack),
        Ok(ActionPlan::OpenInStack("C:\\Users\\me\\Work".to_string()))
    );
}

#[test]
fn command_plans_split_quick_and_builtin_and_panel_reveal() {
    let plan = |row: SearchResult, action| plan_action(&registered(row), "q", action, &ctx());
    assert_eq!(
        plan(quick(), Run),
        Ok(ActionPlan::RunQuickCommand("build".to_string()))
    );
    assert_eq!(
        plan(quick(), OpenInPanel),
        Ok(ActionPlan::RevealQuickCommand("build".to_string()))
    );
    assert_eq!(
        plan(builtin(), Run),
        Ok(ActionPlan::RunBuiltinCommand(
            "command:open-settings".to_string()
        ))
    );
    assert_eq!(plan(builtin(), OpenInPanel), Err(PlanRefusal::NotOffered));
}

#[test]
fn an_action_not_offered_for_the_row_is_refused() {
    let plan = |row: SearchResult, action| plan_action(&registered(row), "q", action, &ctx());
    assert_eq!(
        plan(file(), RunAsAdministrator),
        Err(PlanRefusal::NotOffered)
    );
    assert_eq!(plan(calculator(), Open), Err(PlanRefusal::NotOffered));
    assert_eq!(
        plan(web("https://example.com/"), Delete),
        Err(PlanRefusal::NotOffered)
    );
    assert_eq!(plan(app(), RequestClose), Err(PlanRefusal::NotOffered));
    assert_eq!(plan(clipboard(), CopyPath), Err(PlanRefusal::NotOffered));
}

#[test]
fn paste_is_not_offered_without_a_previous_window() {
    let no_target = ActionContext {
        has_previous_window: false,
    };
    assert_eq!(
        plan_action(
            &registered(clipboard()),
            "clip x",
            PasteToPreviousWindow,
            &no_target
        ),
        Err(PlanRefusal::NotOffered)
    );
    assert_eq!(
        plan_action(
            &registered(clipboard()),
            "clip x",
            PasteToPreviousWindow,
            &ctx()
        ),
        Ok(ActionPlan::ClipboardPaste("c-1".to_string()))
    );
}

#[test]
fn clipboard_plans_carry_only_the_entry_id() {
    let plan = |action| plan_action(&registered(clipboard()), "clip x", action, &ctx());
    assert_eq!(plan(Copy), Ok(ActionPlan::ClipboardCopy("c-1".to_string())));
    assert_eq!(
        plan(Delete),
        Ok(ActionPlan::ClipboardDelete("c-1".to_string()))
    );
}

#[test]
fn window_actions_require_a_captured_identity() {
    let row = window_row();
    for action in [
        Focus,
        Minimize,
        Maximize,
        Restore,
        SnapLeft,
        Center,
        RequestClose,
    ] {
        assert_eq!(
            plan_action(&registered(row.clone()), "q", action, &ctx()),
            Err(PlanRefusal::IdentityMissing),
            "{action:?}"
        );
    }
    let ok = with_identity(row);
    let target = match plan_action(&ok, "q", Focus, &ctx()).unwrap() {
        ActionPlan::FocusWindow(target) => target,
        other => panic!("{other:?}"),
    };
    assert_eq!(target.identity, identity());
    assert!(matches!(
        plan_action(&ok, "q", SnapRight, &ctx()),
        Ok(ActionPlan::SnapWindow {
            action: SnapAction::Right,
            ..
        })
    ));
    assert!(matches!(
        plan_action(&ok, "q", RequestClose, &ctx()),
        Ok(ActionPlan::RequestCloseWindow(_))
    ));
    assert!(matches!(
        plan_action(&ok, "q", Maximize, &ctx()),
        Ok(ActionPlan::MaximizeWindow(_))
    ));
}

#[test]
fn urls_are_validated_when_planning_open_and_copy() {
    for bad in [
        "javascript:alert(1)",
        "file:///C:/Windows/System32/cmd.exe",
        "ms-settings:display",
        "https://user:pw@example.com/",
        "https://exa mple.com/",
    ] {
        let row = registered(web(bad));
        assert_eq!(
            plan_action(&row, "q", Open, &ctx()),
            Err(PlanRefusal::UnsafeUrl),
            "{bad}"
        );
        assert_eq!(
            plan_action(&row, "q", CopyUrl, &ctx()),
            Err(PlanRefusal::UnsafeUrl),
            "{bad}"
        );
    }
    assert_eq!(
        plan_action(
            &registered(web("https://example.com/a?b=c")),
            "q",
            Open,
            &ctx()
        ),
        Ok(ActionPlan::OpenUrl("https://example.com/a?b=c".to_string()))
    );
}

#[test]
fn empty_paths_are_refused() {
    let mut row = file();
    row.action = SearchResultAction::OpenFile {
        path: "   ".to_string(),
    };
    row.path = None;
    assert_eq!(
        plan_action(&registered(row), "q", Open, &ctx()),
        Err(PlanRefusal::EmptyPath)
    );
}

#[test]
fn window_snap_provider_rows_plan_against_the_previous_window_identity() {
    let row = with_identity(window_action_row());
    assert!(matches!(
        plan_action(&row, "snap left", Run, &ctx()),
        Ok(ActionPlan::SnapWindow {
            action: SnapAction::Left,
            ..
        })
    ));
    assert_eq!(
        plan_action(&registered(window_action_row()), "snap left", Run, &ctx()),
        Err(PlanRefusal::IdentityMissing)
    );
}

// ---- wire -------------------------------------------------------------------------------------

#[test]
fn new_row_kinds_and_providers_serialize_camel_case() {
    assert_eq!(
        serde_json::to_value(SearchResultKind::Clipboard).unwrap(),
        "clipboard"
    );
    assert_eq!(
        serde_json::to_value(SearchResultKind::WindowAction).unwrap(),
        "windowAction"
    );
    assert_eq!(
        serde_json::to_value(SearchProviderId::Clipboard).unwrap(),
        "clipboard"
    );
    assert_eq!(
        serde_json::to_value(SearchProviderId::WindowActions).unwrap(),
        "windowActions"
    );
    assert_eq!(
        serde_json::to_value(SearchProviderId::Plugins).unwrap(),
        "plugins"
    );
    assert_eq!(
        serde_json::to_value(SearchResultAction::ClipboardEntry {
            entry_id: "c-1".to_string()
        })
        .unwrap(),
        serde_json::json!({ "kind": "clipboardEntry", "entryId": "c-1" })
    );
    assert_eq!(
        serde_json::to_value(SearchResultAction::WindowSnap {
            action: SnapAction::TopLeft
        })
        .unwrap(),
        serde_json::json!({ "kind": "windowSnap", "action": "topLeft" })
    );
}

#[test]
fn new_actions_are_safe_only_with_well_formed_payloads() {
    assert!(SearchResultAction::ClipboardEntry {
        entry_id: "c-1".to_string()
    }
    .is_safe());
    assert!(!SearchResultAction::ClipboardEntry {
        entry_id: String::new()
    }
    .is_safe());
    assert!(!SearchResultAction::ClipboardEntry {
        entry_id: "bad id with spaces".to_string()
    }
    .is_safe());
    assert!(SearchResultAction::WindowSnap {
        action: SnapAction::Maximize
    }
    .is_safe());
}
