//! PRD-32 / BB-09 / WIN-25 notification center + Do Not Disturb: Rust-side wiring contracts (source-text level, no
//! Win32). They pin where each piece must be registered so the feed topic, the commands, the window, the setting, the
//! banner gate and the privacy rules cannot drift apart. Behaviour: `notification_center_model.rs`, `state_feed_acl.rs`,
//! the component tests and the Chromium fixture. Whitespace-insensitive where rustfmt may reflow.
use std::{fs, path::PathBuf};

fn read(rel: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel))
        .unwrap_or_else(|_| panic!("{rel} must exist"))
        .replace("\r\n", "\n")
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Text from `signature` to the next top-level item (a line starting at column 0 with `}` closes the function).
fn fn_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Text from `start` (inclusive) up to `end` (exclusive) looked up after `start`.
fn between(source: &str, start: &str, end: &str) -> String {
    let from = source
        .find(start)
        .unwrap_or_else(|| panic!("`{start}` not found"));
    let rest = &source[from..];
    let to = rest
        .find(end)
        .unwrap_or_else(|| panic!("`{end}` not found after `{start}`"));
    rest[..to].to_string()
}

fn contains_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back().is_none_or(|c| !is_word(c));
        let after = text[at + word.len()..]
            .chars()
            .next()
            .is_none_or(|c| !is_word(c));
        before && after
    })
}

const COMMANDS: [&str; 7] = [
    "activate_notification",
    "show_notification_center",
    "hide_notification_center",
    "dismiss_notification",
    "clear_notifications",
    "mark_notifications_read",
    "set_do_not_disturb",
];

#[test]
fn the_pure_model_is_std_and_serde_only_so_it_stays_testable_without_win32() {
    let source = read("src/notification_center/model.rs");
    assert!(!source.contains("crate::"), "no crate:: import");
    assert!(
        !source.contains("windows::") && !source.contains("tauri::"),
        "no windows/tauri import"
    );
    assert!(source.contains("MAX_ENTRIES: usize = 100"));
}

#[test]
fn the_topic_is_named_notification_center_in_the_enum_and_all_capped_at_512_kib() {
    let source = compact(&read("src/state_feed/mod.rs"));
    assert!(source.contains("StateTopic::NotificationCenter=>\"notification-center\""));
    let all = between(&source, "pubconstALL:[StateTopic;", "];");
    assert!(all.contains("StateTopic::NotificationCenter"));
    let topic_enum = between(&source, "pubenumStateTopic{", "}");
    assert!(topic_enum.contains("NotificationCenter"));
    let code: String = read("src/state_feed/mod.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let source = compact(&code);
    let cap = &source[source.find("fnmax_frame_bytes").expect("max_frame_bytes")..];
    let capped = cap.match_indices("=>512*1024").any(|(arm_end, _)| {
        let arm_start = cap[..arm_end].rfind([',', '{']).map_or(0, |i| i + 1);
        cap[arm_start..arm_end].contains("StateTopic::NotificationCenter")
    });
    assert!(capped, "frame cap 512 KiB");
}

#[test]
fn the_topic_inventory_authorises_the_top_bar_and_the_flyout_only() {
    assert!(compact(&read("src/state_feed/topics.rs"))
        .contains("(\"notification-center\",&[\"notification-center\",\"top-bar\"])"));
}

#[test]
fn sources_delegates_the_snapshot_to_notification_center_and_has_no_poll_arm_of_its_own() {
    let source = read("src/state_feed/sources.rs");
    assert!(source.contains("StateTopic::NotificationCenter"));
    assert!(source.contains("notification_center::"));
    let at = source.find("fn poll_interval").expect("poll_interval");
    let poll: String = source[at..].chars().take(600).collect();
    assert!(
        !poll.contains("NotificationCenter"),
        "event driven: the existing notification poller notifies the topic"
    );
}

#[test]
fn generated_bindings_list_the_snapshot_type() {
    assert!(compact(&read("src/ipc/bindings.rs"))
        .contains(".typ::<crate::notification_center::NotificationCenterSnapshot>()"));
}

#[test]
fn every_handler_is_an_async_specta_command_that_authorizes_its_caller() {
    let source = read("src/notification_center.rs");
    for name in COMMANDS {
        let at = source
            .find(&format!("fn {name}"))
            .unwrap_or_else(|| panic!("fn {name}"));
        let before = &source[at.saturating_sub(160)..at];
        assert!(
            before.contains("#[tauri::command]") && before.contains("specta::specta"),
            "{name} attributes"
        );
        assert!(source[..at].ends_with("async "), "{name} is async");
        assert!(
            fn_body(&source[at..], &format!("fn {name}")).contains("authorize"),
            "{name} calls crate::ipc::policy::authorize"
        );
    }
}

#[test]
fn dismiss_notification_answers_an_unknown_id_with_not_found_and_removes_windows_toasts() {
    let source = read("src/notification_center.rs");
    let body = fn_body(&source, "fn dismiss_notification");
    assert!(body.contains("NotFound") || body.contains("not_found") || body.contains("notFound"));
    assert!(
        source.contains("RemoveNotification"),
        "Windows entries call UserNotificationListener.RemoveNotification"
    );
}

#[test]
fn the_show_request_carries_anchor_left_anchor_width_and_toggle_on_the_wire() {
    let source = compact(&read("src/notification_center.rs"));
    assert!(source.contains("rename_all=\"camelCase\""));
    for field in ["anchor_left:f64", "anchor_width:f64", "toggle:bool"] {
        assert!(source.contains(field), "{field}");
    }
}

#[test]
fn notification_text_is_never_persisted_or_logged() {
    for file in [
        "src/notification_center.rs",
        "src/task_windows/notifications.rs",
    ] {
        let source = read(file);
        for banned in ["std::fs", "File::create", "OpenOptions", "fs::write"] {
            assert!(!source.contains(banned), "{file} must not contain {banned}");
        }
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let logs = [
                "tracing::",
                "info!(",
                "debug!(",
                "warn!(",
                "error!(",
                "trace!(",
                "println!(",
                "eprintln!(",
            ]
            .iter()
            .any(|m| line.contains(m));
            if !logs {
                continue;
            }
            let joined = lines[index..(index + 5).min(lines.len())].join(" ");
            let statement = joined.split(';').next().unwrap_or("").to_lowercase();
            for word in ["title", "body", "app_name", "display_name", "text"] {
                assert!(
                    !contains_word(&statement, word),
                    "{file}:{} logs `{word}`",
                    index + 1
                );
            }
        }
    }
}

#[test]
fn the_existing_poller_extracts_text_reconciles_removals_and_records_through_the_center() {
    let source = read("src/task_windows/notifications.rs");
    assert!(
        source.contains("DisplayInfo") || source.contains("AppInfo"),
        "app display name"
    );
    assert!(
        [
            "GetBindingAsync",
            "GetToastBinding",
            "NotificationKinds::Toast",
            "ToastGeneric"
        ]
        .iter()
        .any(|n| source.contains(n)),
        "toast binding text"
    );
    assert!(
        source.contains("GetTextElements") || source.contains("TextElements"),
        "text elements"
    );
    assert!(
        source.contains("notification_center::"),
        "delegates to the center"
    );
    assert!(source.contains("reconcile"), "detects removed toasts");
    assert!(
        source.contains("paused()"),
        "still paused with the shell lifecycle"
    );
    assert!(
        source.contains("Duration::from_secs(1)") || source.contains("POLL_INTERVAL"),
        "poll cadence unchanged"
    );
}

#[test]
fn the_center_reads_text_only_when_access_was_granted() {
    let source = read("src/notification_center.rs") + &read("src/task_windows/notifications.rs");
    assert!(
        source.contains("AccessState::Granted")
            || source.contains("UserNotificationListenerAccessStatus::Allowed")
    );
}

#[test]
fn the_do_not_disturb_setting_is_rust_owned_with_serde_defaults() {
    let source = read("src/settings.rs");
    let squashed = compact(&source);
    assert!(squashed.contains("pubstructNotificationSettings"));
    assert!(squashed.contains("#[serde(default)]pubnotifications:NotificationSettings"));
    let at = source
        .find("pub struct NotificationSettings")
        .expect("struct");
    let attrs = &source[source[..at].rfind("#[derive").expect("derive")..at];
    let block = compact(&source[at..(at + 400).min(source.len())]);
    assert!(
        attrs.contains("rename_all = \"camelCase\""),
        "camelCase wire names"
    );
    assert!(block.contains("pubdo_not_disturb:bool"));
    assert!(
        block.contains("#[serde(default=\"default_true\")]pubfollow_focus_assist:bool"),
        "followFocusAssist defaults to true"
    );
    assert!(
        attrs.contains("Default") || source.contains("impl Default for NotificationSettings"),
        "Default derive or impl"
    );
}

#[test]
fn set_do_not_disturb_persists_through_the_settings_store_and_republishes_the_topic() {
    let body = fn_body(&read("src/notification_center.rs"), "fn set_do_not_disturb");
    assert!(
        body.contains("settings::"),
        "goes through the settings store"
    );
    assert!(
        ["notify", "publish", "state_feed"]
            .iter()
            .any(|n| body.contains(n)),
        "republishes the notification-center topic"
    );
}

#[test]
fn focus_assist_is_read_with_shquery_user_notification_state_and_mapped_by_the_pure_model() {
    let glue = read("src/notification_center.rs");
    assert!(glue.contains("SHQueryUserNotificationState"));
    assert!(glue.contains("focus_assist_from_quns"));
    let model = compact(&read("src/notification_center/model.rs"));
    assert!(model.contains("pubfnshould_suppress_banner("));
}

#[test]
fn the_banner_and_chime_consult_should_suppress_banner_while_the_entry_is_still_recorded() {
    let source = read("src/quick_command_notification.rs");
    let complete = fn_body(&source, "pub fn complete");
    assert!(
        complete.contains("notification_center::record_quick_command_completion"),
        "every completion is recorded"
    );
    let show = fn_body(&source, "fn show_candidate");
    let decision = show
        .find("should_suppress_banner")
        .expect("show_candidate asks the pure decision");
    assert!(
        decision
            < show
                .find("position_window(app, true)")
                .expect("position_window"),
        "the gate runs before the banner window is shown"
    );
    assert!(
        decision < show.find("audio.send").expect("audio.send"),
        "the gate runs before the chime is sent"
    );
    let record = complete.find("record_quick_command_completion").unwrap();
    assert!(
        !complete[..record].contains("should_suppress_banner"),
        "recording is not behind the suppression decision"
    );
}

#[test]
fn recorded_completions_are_labelled_finished_or_failed() {
    let source = read("src/notification_center.rs");
    assert!(source.contains("finished") && source.contains("failed"));
}

#[test]
fn the_notification_center_window_is_registered_like_the_other_flyouts() {
    let source = read("src/shell_windows.rs");
    assert!(source.contains("NOTIFICATION_CENTER_LABEL: &str = \"notification-center\""));
    assert!(
        compact(&source).contains("label:NOTIFICATION_CENTER_LABEL"),
        "LAZY_SPECS entry"
    );
}

#[test]
fn it_is_lazy_stateless_and_a_closing_motion_participant() {
    let lazy = read("src/lazy_windows/policy.rs");
    assert!(
        between(
            &lazy,
            "pub const LAZY_LABELS",
            "pub const IDLE_TEARDOWN_LABELS"
        )
        .contains("\"notification-center\""),
        "LAZY_LABELS"
    );
    let teardown_start = lazy
        .find("pub const IDLE_TEARDOWN_LABELS")
        .expect("IDLE_TEARDOWN_LABELS");
    let teardown = between(
        &lazy[teardown_start..],
        "pub const IDLE_TEARDOWN_LABELS",
        "];",
    );
    assert!(
        teardown.contains("\"notification-center\""),
        "IDLE_TEARDOWN_LABELS"
    );
    let hide = read("src/surface_hide/policy.rs");
    assert!(
        between(&hide, "pub const PARTICIPANTS", "];").contains("\"notification-center\""),
        "surface_hide PARTICIPANTS"
    );
}

#[test]
fn show_orders_against_hide_like_the_other_flyouts_and_the_events_exist() {
    assert!(compact(&read("src/lazy_windows.rs"))
        .contains("(\"show_notification_center\",\"notification-center\")"));
    let contracts = compact(&read("src/contracts.rs"));
    assert!(contracts.contains("\"notification-center:open\""));
    assert!(contracts.contains("\"notification-center:closed\""));
}

#[test]
fn every_entry_source_attaches_an_icon_url_from_the_icon_store() {
    // JasonShell completions carry the shell's own icon; Windows toasts carry the app's logo interned in the icon store.
    // Both go through `with_icon_url`, so a source that forgets the icon would ship `iconUrl: ""` for everything.
    let center = compact(&read("src/notification_center.rs"));
    assert!(
        center.contains(".with_icon_url("),
        "the center attaches an icon url (JasonShell entries get the shell icon)"
    );
    assert!(
        center.contains("icon_store"),
        "icon urls come from the icon store, never an inline data URL"
    );
    let poller = compact(&read("src/task_windows/notifications.rs"));
    assert!(
        poller.contains("icon_store"),
        "the Windows poller interns the toast app logo in the icon store and hands the url to the center"
    );
    let model = compact(&read("src/notification_center/model.rs"));
    assert!(
        model.contains("pubicon_url:String"),
        "the wire model carries icon_url"
    );
    assert!(
        model.contains("MAX_ICON_URL_CHARS"),
        "the icon url is bounded like every other text field"
    );
    assert!(
        !model.contains("crate::"),
        "the model stays std + serde only"
    );
}

#[test]
fn generated_bindings_carry_the_entry_icon_url() {
    let bindings = read("../src/ipc/bindings.ts");
    let entry = between(&bindings, "export type NotificationEntry =", "};");
    assert!(
        entry.contains("iconUrl: string"),
        "bindings:generate must be rerun: {entry}"
    );
}

#[test]
fn activate_notification_answers_unknown_ids_and_hides_with_the_activation_reason() {
    let source = read("src/notification_center.rs");
    let body = fn_body(&source, "fn activate_notification");
    assert!(body.contains("authorize"), "authorizes the caller first");
    assert!(body.contains("NotFound"), "an unknown id answers notFound");
    assert!(
        body.contains("Activation") || source.contains("Reason::Activation"),
        "the flyout hides with surface_hide Reason::Activation"
    );
    assert!(
        body.contains("try_begin"),
        "a second activation of the same id while one is in flight is refused through InFlightIds::try_begin"
    );
    assert!(
        source.contains("is_safe_aumid"),
        "a launch goes through icon_store::hicon::is_safe_aumid"
    );
    assert!(
        read("src/contracts.rs").contains("\"notification-center:open-command-panel\""),
        "the top-bar open-command-panel event is declared"
    );
}
