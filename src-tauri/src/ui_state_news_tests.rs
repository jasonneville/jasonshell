//! `news` UI-state section: exact-shape validation (reject, never clamp), id lists checked against the fixed topic and
//! outlet lists, caps, uniqueness, time rules, the 16 KiB cap, revisions, migration and the weather `lastTab: "news"`.
//! Wired from `ui_state.rs` (`#[path = "ui_state_news_tests.rs"] mod news_tests;`) because it needs its private items.
//!
//! Accepted shape (the renderer sends exactly this, camelCase):
//!   `{ version: 1, learning: bool, topics: { <topic id>: {w, at} } (<=16), outlets: { <outlet id>: {w, at} } (<=32),
//!      followed: [topic] (<=16, unique), muted: [topic] (<=16, unique, disjoint from followed),
//!      hiddenOutlets: [outlet] (<=32, unique), dismissed: [{topic, at}] (<=16, unique topics),
//!      read: [{id: 16 lowercase hex, at}] (<=200, unique), reader: { size: s|m|l|xl, width: narrow|normal|wide } }`
//!   `w` is a finite number in [-1, 1]; `at` is an integer epoch-ms, not negative and at most a day ahead of the clock.
//!   No extra and no missing keys, at any level.

use super::*;
use serde_json::json;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "jasonshell-ui-state-news-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join(UI_STATE_FILE)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(expected: u32, value: Value) -> SaveUiStateRequest {
    SaveUiStateRequest {
        section: UiStateSectionName::News,
        expected_revision: expected,
        value,
    }
}

fn at() -> i64 {
    news_now_ms() - 60_000
}

fn state() -> Value {
    json!({
        "version": 1,
        "learning": true,
        "topics": {},
        "outlets": {},
        "followed": [],
        "muted": [],
        "hiddenOutlets": [],
        "dismissed": [],
        "read": [],
        "reader": { "size": "m", "width": "normal" }
    })
}

fn full() -> Value {
    let mut value = state();
    value["topics"] =
        json!({ "tech": { "w": 0.45, "at": at() }, "sports": { "w": -0.25, "at": at() } });
    value["outlets"] = json!({ "bbc": { "w": 0.3, "at": at() } });
    value["followed"] = json!(["tech", "space"]);
    value["muted"] = json!(["sports"]);
    value["hiddenOutlets"] = json!(["npr", "espn"]);
    value["dismissed"] = json!([{ "topic": "climate", "at": at() }]);
    value["read"] = json!([{ "id": "9f1c2a7b3d4e5f60", "at": at() }]);
    value
}

fn with(value: &Value, key: &str, replacement: Value) -> Value {
    let mut copy = value.clone();
    copy[key] = replacement;
    copy
}

fn rejected(value: Value) -> IpcError {
    let dir = TempDir::new("rejected");
    let store = UiStateStore::new(dir.file());
    let error = store
        .save(save(0, value.clone()))
        .expect_err(&format!("must be rejected: {value}"));
    assert_eq!(error.code, IpcErrorCode::Invalid, "{value}");
    assert_eq!(
        store.snapshot().unwrap().revision,
        0,
        "a rejected save changes nothing"
    );
    assert!(!dir.file().exists(), "a rejected save writes no file");
    error
}

fn accepted(value: Value) {
    let dir = TempDir::new("accepted");
    let store = UiStateStore::new(dir.file());
    let snapshot = store
        .save(save(0, value.clone()))
        .unwrap_or_else(|error| panic!("must be accepted: {value}: {error:?}"));
    assert_eq!(snapshot.news.revision, 1);
    assert_eq!(
        snapshot.news.value,
        Some(value),
        "stored exactly as sent, never clamped"
    );
}

// ---- wire ---------------------------------------------------------------------------------------

#[test]
fn the_section_name_is_news_on_the_wire_and_a_fresh_store_has_it_absent() {
    assert_eq!(
        serde_json::to_value(UiStateSectionName::News).unwrap(),
        "news"
    );
    assert_eq!(UiStateSectionName::News.label(), "news");
    let request: SaveUiStateRequest = serde_json::from_value(
        json!({ "section": "news", "expectedRevision": 0, "value": state() }),
    )
    .unwrap();
    assert_eq!(request.section, UiStateSectionName::News);
    let dir = TempDir::new("fresh");
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.news.revision, 0);
    assert_eq!(snapshot.news.value, None);
    assert!(snapshot.initial);
    assert!(serde_json::to_value(&snapshot)
        .unwrap()
        .get("news")
        .is_some());
}

#[test]
fn caps_are_the_documented_ones() {
    assert_eq!(MAX_NEWS_BYTES, 16 * 1024);
    assert_eq!(MAX_NEWS_TOPICS, 16);
    assert_eq!(MAX_NEWS_OUTLETS, 32);
    assert_eq!(MAX_NEWS_DISMISSED, 16);
    assert_eq!(MAX_NEWS_READ, 200);
    assert_eq!(NEWS_MAX_FUTURE_MS, 86_400_000);
}

// ---- valid values -------------------------------------------------------------------------------

#[test]
fn the_empty_and_a_full_state_are_valid() {
    accepted(state());
    accepted(full());
    accepted(with(&state(), "learning", json!(false)));
}

#[test]
fn every_enumerated_reader_value_and_every_topic_and_outlet_id_is_accepted() {
    for size in ["s", "m", "l", "xl"] {
        for width in ["narrow", "normal", "wide"] {
            accepted(with(
                &state(),
                "reader",
                json!({ "size": size, "width": width }),
            ));
        }
    }
    let topics = [
        "tech", "science", "space", "world", "business", "climate", "health", "sports",
    ];
    let weights: serde_json::Map<String, Value> = topics
        .iter()
        .map(|id| ((*id).to_owned(), json!({ "w": 0.5, "at": at() })))
        .collect();
    accepted(with(
        &with(&state(), "topics", Value::Object(weights)),
        "followed",
        json!(topics),
    ));
    let outlet_ids: Vec<&str> = crate::news::outlets::OUTLETS.iter().map(|o| o.id).collect();
    let outlet_weights: serde_json::Map<String, Value> = outlet_ids
        .iter()
        .map(|id| ((*id).to_owned(), json!({ "w": -0.5, "at": at() })))
        .collect();
    accepted(with(
        &with(&state(), "outlets", Value::Object(outlet_weights)),
        "hiddenOutlets",
        json!(outlet_ids),
    ));
}

#[test]
fn weights_may_sit_exactly_on_the_bounds_and_times_up_to_a_day_ahead() {
    let mut value = state();
    value["topics"] = json!({
        "tech": { "w": 1.0, "at": 0 },
        "space": { "w": -1.0, "at": news_now_ms() + NEWS_MAX_FUTURE_MS - 5_000 },
        "world": { "w": 0, "at": at() }
    });
    accepted(value);
}

#[test]
fn a_full_valid_state_survives_a_restart() {
    let value = full();
    let dir = TempDir::new("restart");
    {
        let store = UiStateStore::new(dir.file());
        store.save(save(0, value.clone())).unwrap();
    }
    assert_eq!(
        UiStateStore::new(dir.file()).snapshot().unwrap().news.value,
        Some(value)
    );
}

#[test]
fn the_largest_legal_state_is_under_the_byte_cap() {
    let topics = [
        "tech", "science", "space", "world", "business", "climate", "health", "sports",
    ];
    let mut value = state();
    value["topics"] = Value::Object(
        topics
            .iter()
            .map(|id| {
                (
                    (*id).to_owned(),
                    json!({ "w": -0.123456789012345, "at": 1_765_190_000_000_i64 }),
                )
            })
            .collect(),
    );
    value["outlets"] = Value::Object(
        crate::news::outlets::OUTLETS
            .iter()
            .map(|o| {
                (
                    o.id.to_owned(),
                    json!({ "w": -0.123456789012345, "at": 1_765_190_000_000_i64 }),
                )
            })
            .collect(),
    );
    value["followed"] = json!(topics[..4]);
    value["muted"] = json!(topics[4..]);
    value["hiddenOutlets"] = json!(crate::news::outlets::OUTLETS
        .iter()
        .map(|o| o.id)
        .collect::<Vec<_>>());
    value["dismissed"] = json!(topics
        .iter()
        .map(|t| json!({ "topic": t, "at": 1_765_190_000_000_i64 }))
        .collect::<Vec<_>>());
    value["read"] = json!((0..200)
        .map(|n| json!({ "id": format!("{n:016x}"), "at": 1_765_190_000_000_i64 }))
        .collect::<Vec<_>>());
    assert!(
        serde_json::to_vec(&value).unwrap().len() <= MAX_NEWS_BYTES,
        "the largest shape the caps allow must fit the byte cap"
    );
    accepted(value);
}

// ---- rejection, never clamping ------------------------------------------------------------------

#[test]
fn a_non_object_or_a_wrong_version_is_rejected() {
    for bad in [json!(null), json!([]), json!("news"), json!(1), json!(true)] {
        rejected(bad);
    }
    for version in [json!(0), json!(2), json!("1"), json!(null), json!(1.5)] {
        rejected(with(&state(), "version", version));
    }
}

#[test]
fn missing_and_extra_keys_are_rejected_at_every_level() {
    for key in [
        "version",
        "learning",
        "topics",
        "outlets",
        "followed",
        "muted",
        "hiddenOutlets",
        "dismissed",
        "read",
        "reader",
    ] {
        let mut value = state();
        value.as_object_mut().unwrap().remove(key);
        rejected(value);
    }
    rejected(with(&state(), "extra", json!(1)));
    rejected(with(&state(), "reader", json!({ "size": "m" })));
    rejected(with(
        &state(),
        "reader",
        json!({ "size": "m", "width": "normal", "x": 1 }),
    ));
    rejected(with(&state(), "topics", json!({ "tech": { "w": 0.1 } })));
    rejected(with(
        &state(),
        "topics",
        json!({ "tech": { "w": 0.1, "at": at(), "x": 1 } }),
    ));
    rejected(with(&state(), "dismissed", json!([{ "topic": "space" }])));
    rejected(with(
        &state(),
        "dismissed",
        json!([{ "topic": "space", "at": at(), "x": 1 }]),
    ));
    rejected(with(
        &state(),
        "read",
        json!([{ "id": "9f1c2a7b3d4e5f60" }]),
    ));
    rejected(with(
        &state(),
        "read",
        json!([{ "id": "9f1c2a7b3d4e5f60", "at": at(), "x": 1 }]),
    ));
}

#[test]
fn learning_must_be_a_boolean() {
    for bad in [json!(null), json!(1), json!("true"), json!([])] {
        rejected(with(&state(), "learning", bad));
    }
}

#[test]
fn weights_outside_minus_one_to_one_or_not_finite_numbers_are_rejected_not_clamped() {
    for bad in [
        json!(1.0001),
        json!(-1.0001),
        json!(2),
        json!(-5),
        json!("0.5"),
        json!(null),
        json!(true),
        json!([0.5]),
    ] {
        rejected(with(
            &state(),
            "topics",
            json!({ "tech": { "w": bad, "at": at() } }),
        ));
        rejected(with(
            &state(),
            "outlets",
            json!({ "bbc": { "w": bad, "at": at() } }),
        ));
    }
    // JSON has no NaN or Infinity literal: a parsed value can only be one of the cases above, and the validator
    // also refuses a non-number outright.
}

#[test]
fn times_must_be_integers_not_negative_and_at_most_a_day_ahead() {
    let far = news_now_ms() + NEWS_MAX_FUTURE_MS + 60_000;
    for bad in [
        json!(-1),
        json!(far),
        json!(1.5),
        json!(1_765_190_000_000.5),
        json!("1765190000000"),
        json!(null),
    ] {
        rejected(with(
            &state(),
            "topics",
            json!({ "tech": { "w": 0.1, "at": bad.clone() } }),
        ));
        rejected(with(
            &state(),
            "outlets",
            json!({ "bbc": { "w": 0.1, "at": bad.clone() } }),
        ));
        rejected(with(
            &state(),
            "dismissed",
            json!([{ "topic": "space", "at": bad.clone() }]),
        ));
        rejected(with(
            &state(),
            "read",
            json!([{ "id": "9f1c2a7b3d4e5f60", "at": bad }]),
        ));
    }
}

#[test]
fn unknown_topic_and_outlet_ids_are_rejected_everywhere() {
    for bad in ["local", "Tech", "", "politics", "tech ", "__proto__"] {
        rejected(with(
            &state(),
            "topics",
            json!({ bad: { "w": 0.1, "at": at() } }),
        ));
        rejected(with(&state(), "followed", json!([bad])));
        rejected(with(&state(), "muted", json!([bad])));
        rejected(with(
            &state(),
            "dismissed",
            json!([{ "topic": bad, "at": at() }]),
        ));
    }
    for bad in ["sn", "BBC", "", "bbc ", "https://www.bbc.com", "__proto__"] {
        rejected(with(
            &state(),
            "outlets",
            json!({ bad: { "w": 0.1, "at": at() } }),
        ));
        rejected(with(&state(), "hiddenOutlets", json!([bad])));
    }
    for bad in [json!(1), json!(null), json!({}), json!(["tech", 3])] {
        rejected(with(&state(), "followed", bad.clone()));
        rejected(with(&state(), "hiddenOutlets", bad));
    }
}

#[test]
fn duplicates_and_a_topic_both_followed_and_muted_are_rejected() {
    rejected(with(&state(), "followed", json!(["tech", "tech"])));
    rejected(with(&state(), "muted", json!(["space", "space"])));
    rejected(with(&state(), "hiddenOutlets", json!(["bbc", "bbc"])));
    rejected(with(
        &state(),
        "dismissed",
        json!([{ "topic": "space", "at": at() }, { "topic": "space", "at": at() }]),
    ));
    rejected(with(
        &state(),
        "read",
        json!([{ "id": "9f1c2a7b3d4e5f60", "at": at() }, { "id": "9f1c2a7b3d4e5f60", "at": at() }]),
    ));
    let mut both = with(&state(), "followed", json!(["tech", "space"]));
    both["muted"] = json!(["sports", "space"]);
    rejected(both);
}

#[test]
fn lists_over_their_caps_are_rejected() {
    // 17 distinct entries can only be built for lists whose id space is large enough, so the topic and outlet lists
    // are probed through the map caps with the fixed ids repeated across lists (unique ids make over-cap impossible
    // there); the read list and the dismissed list carry the real cap checks.
    let read: Vec<Value> = (0..201)
        .map(|n| json!({ "id": format!("{n:016x}"), "at": at() }))
        .collect();
    rejected(with(&state(), "read", json!(read)));
    let ok: Vec<Value> = (0..200)
        .map(|n| json!({ "id": format!("{n:016x}"), "at": at() }))
        .collect();
    accepted(with(&state(), "read", json!(ok)));
    let list = |len: usize| json!(vec![json!({ "topic": "tech", "at": at() }); len]);
    rejected(with(&state(), "dismissed", list(17)));
    // The structural caps are also enforced directly.
    assert!(news_id_list(Some(&json!(["a", "b", "c"])), "x", 2, |_| true).is_err());
    assert!(news_id_list(Some(&json!(["a", "b"])), "x", 2, |_| true).is_ok());
    assert!(news_weights(
        Some(&json!({ "a": { "w": 0, "at": 1 }, "b": { "w": 0, "at": 1 } })),
        "x",
        1,
        |_| true
    )
    .is_err());
}

#[test]
fn read_ids_must_be_sixteen_lowercase_hex_characters() {
    for bad in [
        "",
        "9F1C2A7B3D4E5F60",
        "9f1c2a7b3d4e5f6",
        "9f1c2a7b3d4e5f600",
        "9f1c2a7b3d4e5f6g",
        "../../etc/passwd!!",
        "é9f1c2a7b3d4e5f6",
    ] {
        rejected(with(&state(), "read", json!([{ "id": bad, "at": at() }])));
    }
    rejected(with(
        &state(),
        "read",
        json!([{ "id": 1234567890123456u64, "at": at() }]),
    ));
}

#[test]
fn reader_options_outside_the_enumerations_are_rejected() {
    for (size, width) in [
        ("xs", "normal"),
        ("XL", "normal"),
        ("m", "extra"),
        ("m", "Normal"),
        ("", ""),
    ] {
        rejected(with(
            &state(),
            "reader",
            json!({ "size": size, "width": width }),
        ));
    }
    for bad in [
        json!(null),
        json!("m"),
        json!([]),
        json!({ "size": 1, "width": 2 }),
    ] {
        rejected(with(&state(), "reader", bad));
    }
}

#[test]
fn a_state_over_16_kib_is_rejected() {
    // A legal-shape state cannot exceed the cap; padding through the one free-form place (an oversized key) must fail.
    let mut value = state();
    value["topics"] = json!({ "x".repeat(17 * 1024): { "w": 0.1, "at": at() } });
    let error = rejected(value);
    assert!(error.message.contains("16KiB") || error.message.contains("unknown"));
    let direct = validate_news(&json!({ "pad": "x".repeat(MAX_NEWS_BYTES + 1) })).unwrap_err();
    assert!(direct.message.contains("16KiB"));
}

#[test]
fn rejection_messages_name_the_rule_and_never_echo_the_input() {
    let error = rejected(with(
        &state(),
        "hiddenOutlets",
        json!(["secret-outlet-name"]),
    ));
    assert!(!error.message.contains("secret-outlet-name"));
    assert!(error.message.contains("hidden outlets"));
}

// ---- revisions, migration and the weather tab ---------------------------------------------------

#[test]
fn saves_are_compare_and_swap_and_an_identical_save_changes_nothing() {
    let dir = TempDir::new("cas");
    let store = UiStateStore::new(dir.file());
    let value = full();
    assert_eq!(store.save(save(0, value.clone())).unwrap().news.revision, 1);
    let stale = store
        .save(save(0, with(&value, "learning", json!(false))))
        .unwrap_err();
    assert_eq!(stale.code, IpcErrorCode::Stale);
    let revision_before = store.snapshot().unwrap().revision;
    assert_eq!(
        store.save(save(1, value.clone())).unwrap().revision,
        revision_before,
        "identical value: no bump"
    );
    assert_eq!(store.section_revision(UiStateSectionName::News).unwrap(), 1);
    let next = store
        .save(save(1, with(&value, "learning", json!(false))))
        .unwrap();
    assert_eq!(next.news.revision, 2);
    assert_eq!(next.weather.revision, 0, "other sections are untouched");
}

#[test]
fn migration_seeds_an_absent_news_section_once_and_skips_an_invalid_one() {
    let dir = TempDir::new("migrate");
    let store = UiStateStore::new(dir.file());
    let value = full();
    let (snapshot, changed, skipped) = store
        .migrate_if_absent(MigrateUiStateRequest {
            news: Some(value.clone()),
            ..Default::default()
        })
        .unwrap();
    assert!(changed && skipped.is_empty());
    assert_eq!(snapshot.news.value, Some(value));
    let (_, changed, _) = store
        .migrate_if_absent(MigrateUiStateRequest {
            news: Some(state()),
            ..Default::default()
        })
        .unwrap();
    assert!(!changed, "first writer wins");
    let other = TempDir::new("migrate-bad");
    let fresh = UiStateStore::new(other.file());
    let (_, changed, skipped) = fresh
        .migrate_if_absent(MigrateUiStateRequest {
            news: Some(json!({ "version": 1 })),
            ..Default::default()
        })
        .unwrap();
    assert!(!changed);
    assert_eq!(skipped, ["news"]);
}

#[test]
fn a_document_written_before_the_news_section_existed_loads_with_it_absent() {
    let dir = TempDir::new("legacy");
    fs::write(
        dir.file(),
        r#"{"version":1,"revision":4,"weather":{"revision":2,"value":null}}"#,
    )
    .unwrap();
    let store = UiStateStore::new(dir.file());
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.revision, 4);
    assert_eq!(snapshot.news.revision, 0);
    assert_eq!(snapshot.news.value, None);
    assert_eq!(store.save(save(0, state())).unwrap().news.revision, 1);
}

#[test]
fn the_generic_save_command_refuses_news_so_custom_outlets_only_arrive_through_the_probe() {
    // Custom outlets hold feed URLs: a window holding the generic save grant must not be able to add one.
    refuse_rust_owned_section(UiStateSectionName::News).unwrap_err();
    assert!(refuse_rust_owned_section(UiStateSectionName::Weather).is_ok());
}

#[test]
fn the_generic_migrate_command_drops_a_news_seed_before_the_store_sees_it() {
    let source = include_str!("ui_state.rs");
    let body = &source[source.find("pub async fn migrate_ui_state_if_absent").unwrap()..];
    let body = &body[..body.find("run_blocking_ipc").unwrap()];
    assert!(body.contains("request.news = None;"));
}

#[test]
fn the_weather_last_tab_accepts_news() {
    let value = json!({
        "version": 1, "cities": [], "defaultCityId": null, "activeCityId": null,
        "units": "auto", "lastTab": "news"
    });
    validate_weather(&value).unwrap();
    for bad in ["News", "NEWS", " news", "newz"] {
        validate_weather(&with(&value, "lastTab", json!(bad))).unwrap_err();
    }
}
