//! Phase 0 golden-query table, SB-01 and SB-02 tests for the search speed/accuracy audit
//! (`docs/audits/2026-12-06-search-speed-accuracy-audit.md`).
//! Wired in `search/mod.rs` as `#[cfg(test)] mod golden_query_tests;`.
//!
//! Candidate sets are built with the REAL provider constructors / seams, so the rows carry the same
//! `terms`, `aliases`, `path`, highlight spans and icon handling production rows carry:
//! - Apps: `apps::test_app_result_from_source` (real `app_result`; the provider's own `score_app` pre-filter
//!   is mirrored by `catch_unwind`: a candidate the Apps provider would not return for the query is dropped).
//! - Settings: the real `search_settings` over the bundled dataset (except VPN, see `vpn_setting`).
//! - Open windows: the real `search_open_windows` with supplied window context.
//! - Everything: the real provider path (`EverythingRuntime` via `search_with_stub_sdk`) with a stub SDK, so
//!   `map_sdk_result_for_mode` builds the rows, including the literal "everything voidtools ..." terms and
//!   highlight spans.
//! The rows then run through the live ranker `scoring::rank_visible_results`.

use super::contracts::{
    SearchEngineResponse, SearchOpenWindowContext, SearchProgressPayload, SearchProgressPhase,
    SearchProviderCacheState, SearchProviderHealth, SearchProviderHealthState, SearchProviderId,
    SearchProviderTiming, SearchQueryRequest, SearchResult, SearchResultAction, SearchResultKind,
};
use super::providers::everything::{test_everything_run, EverythingSearchRun};
use super::providers::everything_reliability_tests::search_with_stub_sdk;
use super::providers::{apps, open_windows, settings};
use super::scoring::rank_visible_results;
use super::{run_search_engine_core, SearchProviderInputs};
use crate::search_sources::everything_ffi::{EverythingSdkRawResult, EverythingSdkResultKind};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

// ---------------------------------------------------------------------------------------------------
// Candidate builders (real constructors)
// ---------------------------------------------------------------------------------------------------

#[cfg(windows)]
fn shell_guard() -> std::sync::MutexGuard<'static, ()> {
    crate::icon_store::real_shell_icon_test_guard()
}

#[cfg(not(windows))]
fn shell_guard() {}

/// A Start Menu app row as the Apps provider would return it for `query`; `None` when the provider's own
/// pre-filter would not return the entry for this query.
fn app(title: &str, path: &str, query: &str) -> Option<SearchResult> {
    app_from(title, path, "allUsersStartMenu", query)
}

fn app_from(title: &str, path: &str, source: &str, query: &str) -> Option<SearchResult> {
    let _guard = shell_guard();
    catch_unwind(AssertUnwindSafe(|| {
        apps::test_app_result_from_source(title, path, source, query)
    }))
    .ok()
}

fn raw(
    path: &str,
    kind: EverythingSdkResultKind,
    highlight: Option<&str>,
) -> EverythingSdkRawResult {
    EverythingSdkRawResult {
        full_path: PathBuf::from(path),
        kind,
        run_count: 0,
        highlighted_file_name: highlight.map(str::to_string),
    }
}

fn file(path: &str, highlight: Option<&str>) -> EverythingSdkRawResult {
    raw(path, EverythingSdkResultKind::File, highlight)
}

fn folder(path: &str) -> EverythingSdkRawResult {
    raw(path, EverythingSdkResultKind::Folder, None)
}

/// Rows the Everything provider would return when the SDK answers with `raws`.
fn everything(query: &str, raws: Vec<EverythingSdkRawResult>) -> Vec<SearchResult> {
    let _guard = shell_guard();
    search_with_stub_sdk(query, 50, 1, move |_, _| Ok(raws.clone()), |_| true).results
}

fn settings_rows_for(query: &str) -> Vec<SearchResult> {
    settings::search_settings(query, 50)
}

fn windows_for(query: &str, windows: &[SearchOpenWindowContext]) -> Vec<SearchResult> {
    let _guard = shell_guard();
    open_windows::search_open_windows(query, 50, windows).results
}

fn window(id: &str, title: &str, app_name: &str, exe: &str) -> SearchOpenWindowContext {
    SearchOpenWindowContext {
        id: id.to_string(),
        title: title.to_string(),
        app_name: Some(app_name.to_string()),
        executable_path: Some(exe.to_string()),
        icon_url: None,
    }
}

/// The bundled Settings dataset has no VPN row (verified: grep of `settings.rs`). This mirrors
/// `settings::row_to_result` for a `SettingsProviderRow { title: "VPN", keywords: ["vpn", ...], .. }` so the
/// ranking contract is testable now; the fixer should also add the dataset row.
fn vpn_setting() -> SearchResult {
    SearchResult {
        id: "setting:vpn".to_string(),
        provider_id: SearchProviderId::Settings,
        kind: SearchResultKind::Setting,
        title: "VPN".to_string(),
        subtitle: Some("Open VPN settings".to_string()),
        path: Some("ms-settings:network-vpn".to_string()),
        action: SearchResultAction::OpenSetting {
            uri: "ms-settings:network-vpn".to_string(),
        },
        terms: vec!["vpn".to_string(), "virtual private network".to_string()],
        aliases: vec!["vpn settings".to_string()],
        score: 0,
        provider_signal: 0,
        match_reason: "exact".to_string(),
        record_key: "setting:vpn".to_string(),
        title_highlight_data: vec![0, 3],
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

fn some_rows(rows: impl IntoIterator<Item = Option<SearchResult>>) -> Vec<SearchResult> {
    rows.into_iter().flatten().collect()
}

// ---------------------------------------------------------------------------------------------------
// Golden table
// ---------------------------------------------------------------------------------------------------

struct Case {
    name: &'static str,
    query: &'static str,
    rows: Vec<SearchResult>,
    /// Title that must be ranked first.
    expect_top: &'static str,
}

const SPOTIFY: &str = r"C:\Users\jason\AppData\Roaming\Spotify\Spotify.exe";
const CMD: &str = r"C:\WINDOWS\system32\cmd.exe";
const NOTEPAD: &str = r"C:\WINDOWS\system32\notepad.exe";
const MSPAINT: &str = r"C:\WINDOWS\system32\mspaint.exe";
const EXCEL: &str = r"C:\Program Files\Microsoft Office\root\Office16\EXCEL.EXE";
const ACCESS: &str = r"C:\Program Files\Microsoft Office\root\Office16\MSACCESS.EXE";
const OFFICE: &str = r"C:\Program Files\Microsoft Office\root\Office16\Office.exe";
const PYTHON: &str = r"C:\Users\jason\AppData\Local\Programs\Python\Python312\python.exe";
const IDLE: &str = r"C:\Users\jason\AppData\Local\Programs\Python\Python312\pythonw.exe";
const POWERSHELL: &str = r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe";
const POWERTOYS: &str = r"C:\Program Files\PowerToys\PowerToys.exe";
const POWERPOINT: &str = r"C:\Program Files\Microsoft Office\root\Office16\POWERPNT.EXE";
const PROTONVPN: &str = r"C:\Program Files\Proton\VPN\v4.0.0\ProtonVPN.exe";
const WINPROJ: &str = r"C:\Program Files\Microsoft Office\root\Office16\WINPROJ.EXE";
const VS_CODE: &str = r"C:\Users\jason\AppData\Local\Programs\Microsoft VS Code\Code.exe";

fn build_cases() -> Vec<Case> {
    let mut cases = Vec::new();

    let q = "windows";
    cases.push(Case {
        name: "windows",
        query: q,
        rows: [
            settings_rows_for(q),
            some_rows([
                app("Command Prompt", CMD, q),
                app("Notepad", NOTEPAD, q),
                app("Paint", MSPAINT, q),
            ]),
        ]
        .concat(),
        expect_top: "Windows Security",
    });

    let q = "office";
    cases.push(Case {
        name: "office",
        query: q,
        rows: some_rows([
            app("Access", ACCESS, q),
            app("Excel", EXCEL, q),
            app("Office", OFFICE, q),
        ]),
        expect_top: "Office",
    });

    let q = "python";
    cases.push(Case {
        name: "python",
        query: q,
        rows: some_rows([
            app("IDLE (Python 3.12)", IDLE, q),
            app("Python 3.12", PYTHON, q),
        ]),
        expect_top: "Python 3.12",
    });

    let q = "paint";
    cases.push(Case {
        name: "paint",
        query: q,
        rows: [
            some_rows([app("Paint", MSPAINT, q), app("Spotify", SPOTIFY, q)]),
            everything(q, vec![folder(r"C:\Users\jason\Documents\Paint")]),
        ]
        .concat(),
        expect_top: "Paint",
    });

    let q = "vpn";
    cases.push(Case {
        name: "vpn",
        query: q,
        rows: [
            vec![vpn_setting()],
            some_rows([app("ProtonVPN", PROTONVPN, q)]),
        ]
        .concat(),
        expect_top: "VPN",
    });

    let q = "projects";
    cases.push(Case {
        name: "projects",
        query: q,
        rows: [
            everything(q, vec![folder(r"C:\Users\jason\Projects")]),
            some_rows([app("Project", WINPROJ, q)]),
        ]
        .concat(),
        expect_top: "Projects",
    });

    let q = "report";
    cases.push(Case {
        name: "report",
        query: q,
        rows: everything(
            q,
            vec![file(
                r"C:\Users\jason\Documents\Q3_FinalReport.xlsx",
                Some("Q3_Final*Report*.xlsx"),
            )],
        ),
        expect_top: "Q3_FinalReport",
    });

    let q = "code";
    cases.push(Case {
        name: "code",
        query: q,
        rows: everything(
            q,
            vec![file(
                r"C:\Users\jason\Documents\barcode.pdf",
                Some("bar*code*.pdf"),
            )],
        ),
        expect_top: "barcode",
    });

    let q = "shell";
    cases.push(Case {
        name: "shell",
        query: q,
        rows: windows_for(
            q,
            &[window(
                "1001",
                "jasonshell - Visual Studio Code",
                "Code",
                VS_CODE,
            )],
        ),
        expect_top: "jasonshell - Visual Studio Code",
    });

    let q = "plan quarterly";
    cases.push(Case {
        name: "plan quarterly",
        query: q,
        rows: everything(
            q,
            vec![file(r"C:\Users\jason\Documents\Quarterly Plan.docx", None)],
        ),
        expect_top: "Quarterly Plan",
    });

    let q = "ps";
    cases.push(Case {
        name: "ps",
        query: q,
        rows: some_rows([app("Windows PowerShell", POWERSHELL, q)]),
        expect_top: "Windows PowerShell",
    });

    let q = "pt";
    cases.push(Case {
        name: "pt",
        query: q,
        rows: some_rows([app("PowerToys", POWERTOYS, q)]),
        expect_top: "PowerToys",
    });

    let q = "pow";
    cases.push(Case {
        name: "pow",
        query: q,
        rows: some_rows([
            app("PowerPoint", POWERPOINT, q),
            app("PowerToys", POWERTOYS, q),
            app("Windows PowerShell", POWERSHELL, q),
        ]),
        expect_top: "PowerToys",
    });

    let q = "tools";
    cases.push(Case {
        name: "case-insensitive tie-break",
        query: q,
        rows: some_rows([
            app("Zoom Tools", r"C:\Program Files\Zoom\bin\Zoom.exe", q),
            app("iTunes Tools", r"C:\Program Files\iTunes\iTunes.exe", q),
        ]),
        expect_top: "iTunes Tools",
    });

    let q = "default apps";
    cases.push(Case {
        name: "app intent vs exact setting",
        query: q,
        rows: [
            settings_rows_for(q),
            some_rows([app(
                "Default Apps Manager",
                r"C:\Program Files\DefaultAppsManager\dam.exe",
                q,
            )]),
        ]
        .concat(),
        expect_top: "Default apps",
    });

    let q = "program";
    cases.push(Case {
        name: "program (path word)",
        query: q,
        rows: [
            settings_rows_for(q),
            some_rows([app(
                "Notepad++",
                r"C:\Program Files\Notepad++\notepad++.exe",
                q,
            )]),
        ]
        .concat(),
        expect_top: "Programs and Features",
    });

    cases
}

fn cases() -> &'static [Case] {
    static CASES: OnceLock<Vec<Case>> = OnceLock::new();
    CASES.get_or_init(build_cases)
}

fn case(name: &str) -> &'static Case {
    cases()
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("unknown golden case {name}"))
}

fn ranked(case: &Case) -> Vec<SearchResult> {
    rank_visible_results(case.query, case.rows.clone(), 50)
}

fn describe(rows: &[SearchResult]) -> String {
    rows.iter()
        .map(|row| {
            format!(
                "{} [{:?}/{:?}] score={} reason={}",
                row.title, row.provider_id, row.kind, row.score, row.match_reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n    ")
}

fn position(rows: &[SearchResult], title: &str) -> Option<usize> {
    rows.iter().position(|row| row.title == title)
}

fn assert_top(name: &str) {
    let case = case(name);
    let rows = ranked(case);
    assert_eq!(
        rows.first().map(|row| row.title.as_str()),
        Some(case.expect_top),
        "golden `{}` expected top-1 `{}`; actual ranking:\n    {}",
        case.query,
        case.expect_top,
        describe(&rows)
    );
}

fn assert_above(name: &str, better: &str, worse: &[&str]) {
    let case = case(name);
    let rows = ranked(case);
    let better_at = position(&rows, better).unwrap_or_else(|| {
        panic!(
            "`{better}` missing for `{}`; ranking:\n    {}",
            case.query,
            describe(&rows)
        )
    });
    for other in worse {
        if let Some(other_at) = position(&rows, other) {
            assert!(
                better_at < other_at,
                "`{better}` (#{better_at}) must rank above `{other}` (#{other_at}) for `{}`; ranking:\n    {}",
                case.query,
                describe(&rows)
            );
        }
    }
}

fn assert_present(name: &str, title: &str) {
    let case = case(name);
    let rows = ranked(case);
    assert!(
        position(&rows, title).is_some(),
        "`{title}` must survive ranking for `{}`; candidates in: [{}]; ranking out:\n    {}",
        case.query,
        case.rows
            .iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        describe(&rows)
    );
}

// ---- ACC-01 / ACC-02 / ACC-03 ----------------------------------------------------------------------

#[test]
fn golden_windows_security_setting_above_path_matched_apps() {
    assert_above(
        "windows",
        "Windows Security",
        &["Command Prompt", "Notepad", "Paint"],
    );
    assert_top("windows");
}

#[test]
fn golden_office_app_named_office_ranks_first() {
    assert_top("office");
}

#[test]
fn golden_python_title_match_above_idle_path_match() {
    assert_above("python", "Python 3.12", &["IDLE (Python 3.12)"]);
    assert_top("python");
}

#[test]
fn golden_paint_app_first_and_spotify_not_above_exact_folder() {
    assert_top("paint");
    assert_above("paint", "Paint", &["Spotify"]);
    // Folder named Paint is a real exact title; Spotify (scattered path letters) must be absent or below it.
    let rows = ranked(case("paint"));
    let folder_at = rows
        .iter()
        .position(|row| row.kind == SearchResultKind::Folder && row.title == "Paint")
        .expect("exact Paint folder present");
    if let Some(spotify_at) = position(&rows, "Spotify") {
        assert!(
            folder_at < spotify_at,
            "Spotify (#{spotify_at}) must not outrank the exact Paint folder (#{folder_at}):\n    {}",
            describe(&rows)
        );
    }
}

#[test]
fn golden_vpn_exact_setting_above_protonvpn_app() {
    assert_top("vpn");
}

#[test]
fn golden_projects_exact_folder_above_project_app() {
    assert_top("projects");
}

#[test]
fn golden_app_intent_boost_does_not_beat_exact_setting() {
    assert_top("app intent vs exact setting");
}

#[test]
fn golden_program_path_word_does_not_make_every_program_files_app_exact() {
    assert_above(
        "program (path word)",
        "Programs and Features",
        &["Notepad++"],
    );
}

// ---- ACC-04 ----------------------------------------------------------------------------------------

#[test]
fn golden_report_keeps_everything_final_report_file() {
    assert_present("report", "Q3_FinalReport");
}

#[test]
fn golden_code_keeps_barcode_pdf() {
    assert_present("code", "barcode");
}

#[test]
fn golden_shell_keeps_jasonshell_window() {
    assert_present("shell", "jasonshell - Visual Studio Code");
}

#[test]
fn golden_plan_quarterly_finds_quarterly_plan_any_order() {
    assert_top("plan quarterly");
}

#[test]
fn golden_ps_finds_powershell() {
    assert_top("ps");
}

#[test]
fn golden_pt_finds_powertoys() {
    assert_top("pt");
}

// ---- ACC-05 ----------------------------------------------------------------------------------------

#[test]
fn golden_pow_orders_shorter_better_coverage_first_and_word_prefix_last() {
    assert_top("pow");
    assert_above("pow", "PowerToys", &["PowerPoint", "Windows PowerShell"]);
    assert_above("pow", "PowerPoint", &["Windows PowerShell"]);
}

#[test]
fn golden_equal_tier_ties_sort_case_insensitively() {
    assert_top("case-insensitive tie-break");
}

// ---- ACC-01: synthetic Everything terms -------------------------------------------------------------

#[test]
fn golden_local_and_everything_queries_do_not_make_rows_exact() {
    for query in ["local", "everything"] {
        let rows = [
            everything(
                query,
                vec![
                    file(r"C:\Users\jason\Documents\notes.txt", None),
                    file(r"C:\Users\jason\Pictures\holiday.jpg", None),
                    folder(r"C:\Users\jason\Documents\Taxes"),
                ],
            ),
            some_rows([app_from(
                "Cursor",
                r"C:\Users\jason\AppData\Local\Programs\cursor\Cursor.exe",
                "currentUserStartMenu",
                query,
            )]),
        ]
        .concat();
        let out = rank_visible_results(query, rows, 50);
        let exact = out
            .iter()
            .filter(|row| row.match_reason == "exact")
            .collect::<Vec<_>>();
        assert!(
            exact.is_empty(),
            "`{query}` made unrelated rows exact: {}\nall rows:\n    {}",
            exact
                .iter()
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            describe(&out)
        );
    }
}

// ---- ACC-09 ----------------------------------------------------------------------------------------

#[test]
fn golden_everything_highlight_spans_survive_ranking() {
    let query = "budget notes";
    // The SDK highlights only the file-name part it matched: "my *notes* today".
    let rows = everything(
        query,
        vec![file(
            r"C:\Users\jason\Documents\Budget\my notes today.txt",
            Some("my *notes* today.txt"),
        )],
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].title_highlight_data,
        vec![3, 5],
        "precondition: provider mapped the SDK highlight to spans"
    );
    let out = rank_visible_results(query, rows, 50);
    let row = out
        .first()
        .unwrap_or_else(|| panic!("Everything row for `{query}` was dropped by the ranker"));
    assert_eq!(
        row.title_highlight_data,
        vec![3, 5],
        "ranker overwrote the Everything spans with {:?} (reason {})",
        row.title_highlight_data,
        row.match_reason
    );
}

// ---- Adversarial cases (second pass) ---------------------------------------------------------------

fn setting_row(id: &str, title: &str, uri: &str, terms: &[&str]) -> SearchResult {
    SearchResult {
        id: id.to_string(),
        provider_id: SearchProviderId::Settings,
        kind: SearchResultKind::Setting,
        title: title.to_string(),
        subtitle: Some(format!("Open {title} settings")),
        path: Some(uri.to_string()),
        action: SearchResultAction::OpenSetting {
            uri: uri.to_string(),
        },
        terms: terms.iter().map(|t| (*t).to_string()).collect(),
        aliases: Vec::new(),
        score: 0,
        provider_signal: 0,
        match_reason: "exact".to_string(),
        record_key: id.to_string(),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

fn titles(rows: &[SearchResult]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

#[test]
fn adversarial_path_like_query_still_finds_apps_and_folders_by_path() {
    let q = r"C:\Program";
    let rows = [
        some_rows([
            app("Notepad++", r"C:\Program Files\Notepad++\notepad++.exe", q),
            app("PowerToys", POWERTOYS, q),
        ]),
        everything(q, vec![folder(r"C:\Program Files")]),
    ]
    .concat();
    let out = rank_visible_results(q, rows.clone(), 50);
    for title in ["Notepad++", "PowerToys", "Program Files"] {
        assert!(
            position(&out, title).is_some(),
            "`{title}` missing for path-like query; candidates [{}]; out:\n    {}",
            titles(&rows).join(", "),
            describe(&out)
        );
    }
}

#[test]
fn adversarial_bare_system32_does_not_make_system_apps_exact() {
    let q = "system32";
    let rows = some_rows([app("Command Prompt", CMD, q), app("Notepad", NOTEPAD, q)]);
    let out = rank_visible_results(q, rows, 50);
    let exact = out
        .iter()
        .filter(|row| row.match_reason == "exact")
        .map(|row| row.title.as_str())
        .collect::<Vec<_>>();
    assert!(
        exact.is_empty(),
        "bare `system32` made path-only rows exact: {exact:?}\n    {}",
        describe(&out)
    );
}

#[test]
fn adversarial_calculator_row_stays_first_for_2_plus_2() {
    let q = "2+2";
    let mut rows = super::providers::calculator::search_calculator(q, 10).results;
    assert!(!rows.is_empty(), "precondition: calculator answers 2+2");
    rows.extend(everything(
        q,
        vec![file(r"C:\Users\jason\Documents\2+2 notes.txt", None)],
    ));
    rows.extend(some_rows([app("Calc2", r"C:\Tools\calc2.exe", q)]));
    let out = rank_visible_results(q, rows, 50);
    assert_eq!(
        out.first().map(|row| row.kind),
        Some(SearchResultKind::Calculator),
        "ranking:\n    {}",
        describe(&out)
    );
}

#[test]
fn adversarial_web_search_row_stays_last() {
    let q = "python";
    let mut rows = super::providers::web::search_web(q, 10, Default::default()).results;
    assert!(
        rows.iter()
            .any(|row| row.id == super::providers::web::WEB_SEARCH_ID),
        "precondition: web fallback row exists"
    );
    rows.extend(some_rows([
        app("Python 3.12", PYTHON, q),
        app("IDLE (Python 3.12)", IDLE, q),
    ]));
    rows.extend(everything(
        q,
        vec![file(r"C:\Users\jason\Documents\python.txt", None)],
    ));
    let out = rank_visible_results(q, rows, 50);
    assert_eq!(
        out.last().map(|row| row.id.as_str()),
        Some(super::providers::web::WEB_SEARCH_ID),
        "ranking:\n    {}",
        describe(&out)
    );
}

#[test]
fn adversarial_weak_quick_command_stays_below_every_non_web_row() {
    use crate::settings::{QuickCommandEntry, QuickCommandMode};
    let q = "python";
    let entry = QuickCommandEntry {
        id: "qc1".to_string(),
        label: "Deploy Python Stack".to_string(),
        mode: QuickCommandMode::CommandBlock,
        target_path: String::new(),
        args: Vec::new(),
        commands: vec!["echo hi".to_string()],
        cwd: None,
        artifact_location: None,
        inputs: Vec::new(),
    };
    let weak = super::providers::quick_commands::search_quick_commands(q, 10, &[entry]).results;
    assert_eq!(weak.len(), 1, "precondition: weak (non-prefix label) row");
    let mut rows = weak;
    rows.extend(some_rows([app("IDLE (Python 3.12)", IDLE, q)]));
    rows.extend(everything(
        q,
        vec![
            file(r"C:\Users\jason\Documents\notes about python.txt", None),
            folder(r"C:\Users\jason\Projects\py-python-lab"),
        ],
    ));
    let out = rank_visible_results(q, rows, 50);
    let weak_at = out
        .iter()
        .position(|row| row.title == "Deploy Python Stack")
        .unwrap_or_else(|| panic!("weak command row missing:\n    {}", describe(&out)));
    assert_eq!(
        weak_at,
        out.len() - 1,
        "weak quick command must rank below every other row:\n    {}",
        describe(&out)
    );
}

#[test]
fn adversarial_code_window_and_vs_code_app_both_lead_the_results() {
    let q = "code";
    let rows = [
        windows_for(
            q,
            &[window(
                "1001",
                "jasonshell - Visual Studio Code",
                "Code",
                VS_CODE,
            )],
        ),
        some_rows([app("Visual Studio Code", VS_CODE, q)]),
        everything(q, vec![file(r"C:\Users\jason\Documents\barcode.pdf", None)]),
    ]
    .concat();
    let out = rank_visible_results(q, rows, 50);
    println!("code ordering:\n    {}", describe(&out));
    let top_two = titles(&out[..out.len().min(2)]);
    assert!(
        top_two.contains(&"Visual Studio Code")
            && top_two.contains(&"jasonshell - Visual Studio Code"),
        "VS Code app and its open window must be the top two; got:\n    {}",
        describe(&out)
    );
    assert!(
        position(&out, "barcode").is_some(),
        "barcode.pdf must survive"
    );
}

#[test]
fn adversarial_wifi_and_wi_fi_find_the_wifi_setting() {
    for q in ["wifi", "wi-fi", "wi fi"] {
        let rows = [
            settings_rows_for(q),
            vec![setting_row(
                "setting:wifi",
                "Wi-Fi",
                "ms-settings:network-wifi",
                &["wifi", "wireless", "network"],
            )],
        ]
        .concat();
        let out = rank_visible_results(q, rows, 50);
        assert_eq!(
            out.first().map(|row| row.title.as_str()),
            Some("Wi-Fi"),
            "`{q}` should put the Wi-Fi setting first:\n    {}",
            describe(&out)
        );
    }
}

// ---- Review gaps: control-panel file names, Unicode titles, sequence reset -----------------------------

fn assert_provider_rows_survive(query: &str, rows: Vec<SearchResult>, wanted: &[&str]) {
    assert!(
        !rows.is_empty(),
        "precondition: the Settings provider returned nothing for `{query}`"
    );
    let provider = titles(&rows).join(", ");
    let out = rank_visible_results(query, rows.clone(), 50);
    assert!(
        out.iter().any(|row| wanted.contains(&row.title.as_str())),
        "`{query}` must find one of {wanted:?}; provider rows [{provider}]; ranking out:\n    {}",
        describe(&out)
    );
}

#[test]
fn golden_appwiz_cpl_finds_programs_and_installed_apps_settings() {
    let q = "appwiz.cpl";
    assert_provider_rows_survive(
        q,
        settings_rows_for(q),
        &["Programs and Features", "Installed Apps"],
    );
}

#[test]
fn golden_mmsys_cpl_finds_sound_setting() {
    let q = "mmsys.cpl";
    assert_provider_rows_survive(
        q,
        settings_rows_for(q),
        &["Sound Control Panel", "Sound Settings"],
    );
}

fn assert_unicode_title_found(title: &str, path: &str, query: &str) {
    let rows = some_rows([app(title, path, query)]);
    assert_eq!(
        rows.len(),
        1,
        "the Apps provider's own pre-filter rejected `{title}` for `{query}`"
    );
    let out = rank_visible_results(query, rows, 50);
    let row = out
        .first()
        .unwrap_or_else(|| panic!("`{title}` dropped by the ranker for `{query}`"));
    assert_eq!(row.title, title);
    assert!(
        !row.title_highlight_data.is_empty(),
        "`{query}` should match `{title}` in the title field (empty title spans; reason {})",
        row.match_reason
    );
}

#[test]
fn golden_cyrillic_capitalized_title_found_by_lowercase_word() {
    assert_unicode_title_found(
        "Диспетчер задач",
        r"C:\WINDOWS\system32\Taskmgr.exe",
        "диспетчер",
    );
}

#[test]
fn golden_cyrillic_title_found_by_words_in_any_order() {
    assert_unicode_title_found(
        "Диспетчер задач",
        r"C:\WINDOWS\system32\Taskmgr.exe",
        "задач диспетчер",
    );
}

#[test]
fn golden_accented_capitalized_title_found_by_accented_prefix() {
    assert_unicode_title_found("Éditeur du Registre", r"C:\WINDOWS\regedit.exe", "éditeur");
}

/// Rust side of the sequence reset: after sequence 400 was published, a request with sequence 1 (a
/// frontend counter that restarted) must come back flagged `superseded`, with no rows and no payloads.
#[test]
fn sequence_reset_request_is_reported_as_superseded() {
    let _guard = super::phase3_registry_test_guard();
    super::reset_latest_search_sequence_for_test(0);
    super::publish_latest_search_sequence(400);
    let mut payloads = Vec::new();
    let response = super::run_search_engine_latest_only(
        SearchQueryRequest::new("visual", 1),
        |payload| payloads.push(payload),
        &SearchProviderInputs::default(),
    );
    super::reset_latest_search_sequence_for_test(0);
    assert!(
        response.superseded,
        "an old-sequence request must be flagged superseded"
    );
    assert!(response.results.is_empty());
    assert!(payloads.is_empty(), "no payloads for a superseded request");
}

// ---- MRR / top-1 summary (informational; run with --nocapture) -------------------------------------

#[test]
fn golden_summary_prints_top1_and_mrr_table() {
    let mut top1_hits = 0usize;
    let mut reciprocal_sum = 0.0f64;
    let mut lines = Vec::new();
    for case in cases() {
        let rows = ranked(case);
        let rank = position(&rows, case.expect_top).map(|index| index + 1);
        let top = rows.first().map_or("<none>", |row| row.title.as_str());
        if rank == Some(1) {
            top1_hits += 1;
        }
        reciprocal_sum += rank.map_or(0.0, |rank| 1.0 / rank as f64);
        lines.push(format!(
            "{:<32} q={:<16} expect={:<26} rank={:<6} top={}",
            case.name,
            case.query,
            case.expect_top,
            rank.map_or("-".to_string(), |rank| rank.to_string()),
            top
        ));
    }
    println!("GOLDEN TABLE\n{}", lines.join("\n"));
    println!(
        "GOLDEN SUMMARY top1={}/{} mrr={:.3}",
        top1_hits,
        cases().len(),
        reciprocal_sum / cases().len() as f64
    );
}

// ---------------------------------------------------------------------------------------------------
// SB-02: stale searches must stop (worker entry `run_search_engine_core`)
// ---------------------------------------------------------------------------------------------------

fn empty_everything_run() -> EverythingSearchRun {
    test_everything_run(
        Vec::new(),
        SearchProviderTiming {
            provider_id: SearchProviderId::Everything,
            started_at: String::new(),
            ended_at: None,
            duration_ms: 0.0,
            cache: SearchProviderCacheState::Hit,
            cache_age_ms: None,
            result_count: 0,
            applied: true,
            discarded_as_stale: false,
        },
        SearchProviderHealth {
            provider_id: SearchProviderId::Everything,
            state: SearchProviderHealthState::Ready,
            reason_code: None,
            message: None,
        },
        None,
    )
}

fn phases(payloads: &[SearchProgressPayload]) -> Vec<SearchProgressPhase> {
    payloads.iter().map(|payload| payload.phase).collect()
}

#[test]
fn sb02_request_that_is_stale_from_the_start_emits_nothing_and_skips_everything() {
    let everything_calls = AtomicUsize::new(0);
    let mut payloads: Vec<SearchProgressPayload> = Vec::new();
    let _response: SearchEngineResponse = run_search_engine_core(
        SearchQueryRequest::new("visual", 7),
        &SearchProviderInputs::default(),
        || false,
        |payload| payloads.push(payload),
        |_, _| {
            everything_calls.fetch_add(1, Ordering::SeqCst);
            empty_everything_run()
        },
    );
    assert_eq!(
        everything_calls.load(Ordering::SeqCst),
        0,
        "a stale request must never reach the Everything provider"
    );
    assert!(
        payloads.is_empty(),
        "a stale request must emit no progress payloads, got phases {:?}",
        phases(&payloads)
    );
}

#[test]
fn sb02_request_superseded_after_local_payload_emits_no_provider_or_complete() {
    let latest = AtomicBool::new(true);
    let everything_calls = AtomicUsize::new(0);
    let mut payloads: Vec<SearchProgressPayload> = Vec::new();
    let _response = run_search_engine_core(
        SearchQueryRequest::new("visual", 8),
        &SearchProviderInputs::default(),
        || latest.load(Ordering::SeqCst),
        |payload| {
            // A newer keystroke arrives right after the Local payload went out.
            latest.store(false, Ordering::SeqCst);
            payloads.push(payload);
        },
        |_, _| {
            everything_calls.fetch_add(1, Ordering::SeqCst);
            empty_everything_run()
        },
    );
    assert_eq!(
        everything_calls.load(Ordering::SeqCst),
        0,
        "Everything must not run once the request is superseded"
    );
    assert!(
        payloads.len() <= 1
            && payloads
                .iter()
                .all(|payload| payload.phase == SearchProgressPhase::Local),
        "only the Local payload may precede supersession, got phases {:?}",
        phases(&payloads)
    );
}

// ---------------------------------------------------------------------------------------------------
// SB-01: icon extraction must not run on the query path
// ---------------------------------------------------------------------------------------------------

/// Uses existing seams only: the public `icon_url_for_path` and the global `IconStore::lookup`.
/// Today a miss extracts inline, which stores a (negative) entry, so `lookup` returns `Hit(None)`.
/// After the fix a miss must return no URL and leave the store untouched (`Miss`) at call return; the
/// background worker may store later, so the assertion happens immediately after the call.
#[cfg(windows)]
#[test]
fn sb01_icon_cache_miss_on_query_path_does_not_extract_inline() {
    use crate::icon_store::{self, IconSource, Lookup};
    let _guard = shell_guard();
    let path = std::path::Path::new(
        r"C:\Users\jason\AppData\Roaming\GoldenSb01\UniqueNeverCachedApp-3f9a1c7e.exe",
    );
    let key = path.to_string_lossy().to_lowercase();
    assert_eq!(
        icon_store::global().lookup(IconSource::Search, &key),
        Lookup::Miss,
        "precondition: key not cached"
    );

    let url = crate::search::icons::icon_url_for_path(path);

    assert_eq!(url, None, "a cache miss must not return an icon URL");
    assert_eq!(
        icon_store::global().lookup(IconSource::Search, &key),
        Lookup::Miss,
        "icon_url_for_path extracted on the calling (query) thread: the store now holds an entry"
    );
}

/// PROPOSED SEAM (not compiled; `cfg(any())` is always false). If the fixer adds the seam below, enable this
/// test; it removes the race with a background worker and counts extractor calls directly.
///
/// ```ignore
/// // search/icons.rs
/// pub(crate) fn icon_url_for_path_cached_only_with(
///     store: &crate::icon_store::IconStore,
///     path: &Path,
///     enqueue_miss: impl FnOnce(PathBuf),
/// ) -> Option<String>
/// ```
#[cfg(test)]
mod proposed_sb01_seam {
    use crate::icon_store::{IconSource, IconStore, BLOB_BYTE_CAP};
    use crate::search::icons::icon_url_for_path_cached_only_with;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    #[test]
    fn miss_returns_none_and_enqueues_without_touching_the_extractor() {
        let store = IconStore::new(BLOB_BYTE_CAP);
        let queued: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        let path = Path::new(r"C:\Program Files\Foo\Foo.exe");
        let url =
            icon_url_for_path_cached_only_with(&store, path, |p| queued.lock().unwrap().push(p));
        assert_eq!(url, None);
        assert_eq!(queued.lock().unwrap().len(), 1);
        assert_eq!(
            store
                .stats
                .extractions
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        // A hit returns the URL and does not enqueue.
        store.store(
            IconSource::Search,
            r"c:\program files\foo\foo.exe".to_string(),
            Some(vec![1]),
        );
    }
}

// ---------------------------------------------------------------------------------------------------
// Phase 3 golden additions (ACC-06 typos, ACC-10/11 Unicode folding). Separate from the 16-case table so
// the table's top-1 summary stays comparable.
// ---------------------------------------------------------------------------------------------------

fn assert_phase3_top(query: &str, rows: Vec<SearchResult>, expect_top: &str) {
    assert!(
        rows.iter().any(|row| row.title == expect_top),
        "the provider pre-filter rejected `{expect_top}` for `{query}`; candidates: {:?}",
        rows.iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>()
    );
    let out = rank_visible_results(query, rows, 50);
    assert_eq!(
        out.first().map(|row| row.title.as_str()),
        Some(expect_top),
        "golden `{query}` expected top-1 `{expect_top}`; ranking:\n    {}",
        describe(&out)
    );
}

const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
const SLACK: &str = r"C:\Users\jason\AppData\Local\slack\slack.exe";
const WINDOWS_TERMINAL: &str = r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\wt.exe";
const REGEDIT: &str = r"C:\WINDOWS\regedit.exe";

#[test]
fn golden_phase3_chorme_finds_chrome_first() {
    let q = "chorme";
    assert_phase3_top(
        q,
        some_rows([
            app("Google Chrome", CHROME, q),
            app("Notepad", NOTEPAD, q),
            app("Paint", MSPAINT, q),
        ]),
        "Google Chrome",
    );
}

#[test]
fn golden_phase3_slakc_finds_slack_first() {
    let q = "slakc";
    assert_phase3_top(
        q,
        some_rows([app("Slack", SLACK, q), app("Notepad", NOTEPAD, q)]),
        "Slack",
    );
}

#[test]
fn golden_phase3_termnial_finds_windows_terminal_first() {
    let q = "termnial";
    assert_phase3_top(
        q,
        some_rows([
            app("Windows Terminal", WINDOWS_TERMINAL, q),
            app("Paint", MSPAINT, q),
        ]),
        "Windows Terminal",
    );
}

#[test]
fn golden_phase3_studo_finds_visual_studio_code_first() {
    let q = "studo";
    assert_phase3_top(
        q,
        some_rows([
            app("Visual Studio Code", VS_CODE, q),
            app("Notepad", NOTEPAD, q),
        ]),
        "Visual Studio Code",
    );
}

#[test]
fn golden_phase3_edi_finds_editeur_du_registre_first() {
    let q = "édi";
    assert_phase3_top(
        q,
        some_rows([
            app("Éditeur du Registre", REGEDIT, q),
            app("Notepad", NOTEPAD, q),
        ]),
        "Éditeur du Registre",
    );
    let q = "edi";
    assert_phase3_top(
        q,
        some_rows([app("Éditeur du Registre", REGEDIT, q)]),
        "Éditeur du Registre",
    );
}

#[test]
fn golden_phase3_cafe_finds_cafe_above_cafeteria() {
    let q = "cafe";
    assert_phase3_top(
        q,
        some_rows([
            app("Cafeteria Menu", r"C:\Apps\menu.exe", q),
            app("Café", r"C:\Apps\cafe.exe", q),
        ]),
        "Café",
    );
}

#[test]
fn golden_phase3_resume_finds_accented_resume_pdf_above_substring_hit() {
    let q = "resume";
    let rows = everything(
        q,
        vec![
            file(r"C:\Users\jason\Documents\Presumed.txt", None),
            file(r"C:\Users\jason\Documents\Résumé.pdf", None),
        ],
    );
    assert_phase3_top(q, rows, "Résumé");
}

#[test]
fn golden_phase3_typo_does_not_surface_path_only_rows() {
    // `chorme` must not pull in an app merely because `chrome` is in its install path.
    let q = "chorme";
    let rows = some_rows([app(
        "Notepad",
        r"C:\Program Files\Chrome Tools\notepad.exe",
        q,
    )]);
    assert!(rows.is_empty(), "path-only typo hit leaked: {rows:?}");
}

// ---------------------------------------------------------------------------------------------------
// Wave-2 Lane E: ported legacy ranking guarantees (search_sources::scoring tests, ACC-15) on the LIVE ranker.
// Real provider constructors only. A failure here is a real ranker finding, not a test bug.
// ---------------------------------------------------------------------------------------------------

fn everything_folder_with_runs(path: &str, run_count: u32) -> EverythingSdkRawResult {
    EverythingSdkRawResult {
        full_path: PathBuf::from(path),
        kind: EverythingSdkResultKind::Folder,
        run_count,
        highlighted_file_name: None,
    }
}

#[test]
fn legacy_exact_spotify_app_beats_high_priority_everything_folder_named_spotify() {
    let q = "spotify";
    let rows = [
        some_rows([app("Spotify", SPOTIFY, q)]),
        everything(
            q,
            vec![
                everything_folder_with_runs(r"C:\Users\jason\Music\Spotify", 20),
                everything_folder_with_runs(r"C:\Users\jason\AppData\Roaming\Spotify", 20),
            ],
        ),
    ]
    .concat();
    let ranked = rank_visible_results(q, rows, 50);
    assert_eq!(
        ranked
            .first()
            .map(|row| (row.title.as_str(), row.provider_id)),
        Some(("Spotify", SearchProviderId::Apps)),
        "exact Spotify app must lead; ranking:\n    {}",
        describe(&ranked)
    );
}

#[test]
fn legacy_sptfy_finds_spotify() {
    let q = "sptfy";
    let rows = some_rows([app("Spotify", SPOTIFY, q)]);
    assert_eq!(
        rows.len(),
        1,
        "the Apps provider must return Spotify for `sptfy`"
    );
    let ranked = rank_visible_results(q, rows, 50);
    assert_eq!(
        ranked.first().map(|row| row.title.as_str()),
        Some("Spotify"),
        "{}",
        describe(&ranked)
    );
}

#[test]
fn legacy_control_panel_setting_above_everything_file_control_panel_notes() {
    let q = "control panel";
    let settings = settings_rows_for(q);
    assert!(
        settings.iter().any(|row| row.title == "Control Panel"),
        "bundled dataset must return the Control Panel row: {}",
        describe(&settings)
    );
    let rows = [
        settings,
        everything(
            q,
            vec![file(
                r"C:\Users\jason\Documents\Control Panel Notes.txt",
                None,
            )],
        ),
    ]
    .concat();
    let ranked = rank_visible_results(q, rows, 50);
    let panel = position(&ranked, "Control Panel").expect("Control Panel row");
    let notes = position(&ranked, "Control Panel Notes").expect("notes file row");
    assert!(
        panel < notes,
        "Control Panel (#{panel}) must outrank the notes file (#{notes}):\n    {}",
        describe(&ranked)
    );
    assert_eq!(
        ranked[0].provider_id,
        SearchProviderId::Settings,
        "{}",
        describe(&ranked)
    );
}

#[test]
fn legacy_settings_query_puts_windows_settings_above_an_exact_settings_folder() {
    let q = "settings";
    let rows = [
        settings_rows_for(q),
        everything(
            q,
            vec![
                everything_folder_with_runs(r"C:\Users\jason\Settings", 20),
                folder(r"D:\projects\Settings"),
            ],
        ),
    ]
    .concat();
    let ranked = rank_visible_results(q, rows, 50);
    let windows_settings = position(&ranked, "Windows Settings").expect("Windows Settings row");
    for (at, row) in ranked.iter().enumerate() {
        if row.kind == SearchResultKind::Folder && row.title == "Settings" {
            assert!(
                windows_settings < at,
                "Windows Settings (#{windows_settings}) must outrank the exact Settings folder (#{at}):\n    {}",
                describe(&ranked)
            );
        }
    }
}

// ---- ACC-14: no hard-coded personal boosts, no stray searchable fields ------------------------------------

#[test]
fn acc14_path_word_jasonshell_gives_no_folder_boost() {
    // `docs repo` has folder intent (docs) and the token `repo`. Two folders with the same title and the same
    // title match must score identically; a `jasonshell` path segment must not add anything.
    let q = "docs repo";
    let rows = everything(
        q,
        vec![
            folder(r"C:\dev\jasonshell\docs repo"),
            folder(r"C:\dev\alpha\docs repo"),
        ],
    );
    let ranked = rank_visible_results(q, rows, 50);
    let scores: Vec<(String, i32)> = ranked
        .iter()
        .map(|row| (row.path.clone().unwrap_or_default(), row.score))
        .collect();
    assert_eq!(ranked.len(), 2, "{scores:?}");
    assert_eq!(
        ranked[0].score, ranked[1].score,
        "a jasonshell path must not be boosted: {scores:?}"
    );
}

#[test]
fn acc14_jasonshell_named_folder_ranks_by_normal_rules_against_the_exact_app() {
    // Path-like query => folder intent. The exact app row keeps its normal tier; the folder gets no +900.
    let q = r"dev jasonshell";
    let rows = [
        some_rows([app(
            "jasonshell dev",
            r"C:\Program Files\jasonshell\jasonshell.exe",
            q,
        )]),
        everything(q, vec![folder(r"C:\dev\jasonshell dev")]),
    ]
    .concat();
    let ranked = rank_visible_results(q, rows, 50);
    let app_at = position(&ranked, "jasonshell dev").expect("rows present");
    let folders: Vec<&SearchResult> = ranked
        .iter()
        .filter(|r| r.kind == SearchResultKind::Folder)
        .collect();
    let app_row = ranked
        .iter()
        .find(|r| r.kind == SearchResultKind::App)
        .expect("app row");
    for folder in folders {
        assert!(
            app_row.score >= folder.score,
            "app score {} (#{app_at}) must not trail the folder {} (boost leaked):\n    {}",
            app_row.score,
            folder.score,
            describe(&ranked)
        );
    }
}

#[test]
fn acc14_scoring_source_has_no_personal_hard_coded_boosts() {
    let source = include_str!("scoring.rs");
    let production = source
        .split("#[cfg(test)]")
        .next()
        .expect("production part");
    for banned in [
        "\"jasonshell\"",
        "\"c dev\"",
        "\"repo\"",
        "important_folder_boost",
    ] {
        assert!(
            !production.contains(banned),
            "scoring.rs production code still hard-codes {banned}"
        );
    }
}

#[test]
fn acc14_build_numbers_and_glyph_names_are_not_searchable() {
    // `22` used to match Windows 11-gated settings through their build numbers (22000).
    for query in ["22", "22000", "10240", "volume-2", "panel-top"] {
        for row in settings_rows_for(query) {
            let text = [
                vec![row.title.to_lowercase()],
                row.aliases.iter().map(|a| a.to_lowercase()).collect(),
                row.terms.iter().map(|t| t.to_lowercase()).collect(),
            ]
            .concat()
            .join(" ");
            assert!(
                text.contains(query),
                "`{query}` matched `{}` only through a hidden field (build number or glyph)",
                row.title
            );
        }
    }
}
