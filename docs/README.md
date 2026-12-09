# JasonShell docs index

Status: current index. Use it to choose what to read. Do not treat every file in `docs/` as current product truth.

## Always read first

- `AGENTS.md`: agent intake and validation rules.
- `docs/current-state-brief.md`: concise current-state guide and lookup map.
- `README.md`: active product, setup, caveats, and exact package scripts.
- `master_spec.md`: current architecture and behavior reference. Read targeted sections unless the task is architecture, security, persistence, native Windows, or cross-cutting.

## Current references

- `smoke-test-windows.md`: Windows smoke guidance, including the pending Tier 3 live acceptance checklist. Use only when live smoke is approved.
- Settings graceful-exit contract: [`README.md#settings-only-graceful-exit`](../README.md#settings-only-graceful-exit) and [`master_spec.md#settings-only-graceful-exit`](../master_spec.md#settings-only-graceful-exit); acceptance remains consent-gated and pending in [`smoke-test-windows.md#settings-graceful-exit-acceptance-pending--not-run`](smoke-test-windows.md#settings-graceful-exit-acceptance-pending--not-run).
- `release.md`: release process: `npm run release:build`, environment names, GitHub `release` environment requirements, unsigned default, installer/updater behavior, and live checks still pending.
- `search-plugins.md`: search plugin manifest schema v1, caps, matching rules, and examples.
- `search-ranking.md`: search worker latest-only contract, ranking tiers, icon worker, stale-while-revalidate frontend, and search test map.
- `performance/2026-11-24-tier3-windows.md`: lazy-window memory and first-open latency measurements (isolated harness; evidence, not a certification).
- `adding-svg-icons.md`: icon addition workflow.
- `terminal-panel-prewarm-idle-policy.md`: terminal prewarm/idle policy.
- `architecture/movable-panels.md`: movable/resizable top-bar panels (geometry command, bounds, `panelGeometry` persistence, gestures, keyboard, coverage, risks).
- `architecture/phase-9-multi-monitor-architecture.md`: planning reference for multi-monitor work. Current runtime remains primary-monitor unless source/tests show otherwise.
- `plans/performance-regression/`: active plan set for performance hardening when the task touches those specific areas.
- `remediation-plans/`: ordered audit remediation plans. Read a plan only when doing that plan or touching its named issue.

## Current evidence and audits

These docs capture evidence at a point in time. Use them for leads, then confirm against source/tests.

- `current-state-technical-audit-2026-08-28.md`
- `dependency-usage-audit-2026-08-30.md`
- [UI consistency matrix](ui-consistency-matrix.md): 20 shipped surfaces, nested ownership, and renderer/native evidence boundaries.
- `performance-memory-lab.md`: living memory-first experiment ledger; isolated measurements are not native release acceptance.
- `stack-text-editor-*-evidence.md`

Scheduled reports are point-in-time evidence, not current product truth. Use them for leads, then confirm against source/tests.

- `scheduled/11162026_WEEKLY_HEALTH_AUDIT.md`: original weekly audit snapshot; not current validation status.
- `weekly-health-remediation-2026-11-16.md`: remediation evidence, reproducible gates, and consent-gated native acceptance checklist.

## Plans and research

These are not current behavior. Read only when the task names the feature or issue.

- `rust-ui-frontend-feasibility-2026-10-07.md`: dated Rust/UI/Dioxus versus Tauri and browser-free native migration feasibility; research, not a migration decision or benchmark.
- `plans/egui-bottom-bar-prototype.md`: draft source-grounded native bottom-bar experiment/spec, complete feature inventory and separate standalone/integration evidence tracks; pending approval, not authorization to build or smoke.
- `plans/quick-commands-console-input-editor.md`: Quick Commands console, declared inputs and in-place editor plan; implemented on `feat/quick-commands-inputs-editor`, current behavior is in `master_spec.md` and `README.md`.
- `stack-browser-*research*.md`
- `stack-browser-*plan*.md`
- `stack-text-editor-p*.md`
- `search-functionality-investigation.md`
- `search-functionality-implementation-plan.md` (older plan; shipped search behavior is in `master_spec.md` and `search-plugins.md`)
- `taskbar-*-brainstorm.md`
- `wmux-feature-inspiration-for-jasonshell.md`

## Historical archive

- `archive/master_spec_full_legacy_2026-09-23.md`: previous full master spec. Historical snapshot from 2026-09-23. Use targeted keyword search for legacy detail after checking current `master_spec.md`, nearby source, and tests.
- `archive/master_spec_detail_2026-12-06.md`: verbatim pre-condense text of `master_spec.md` entries over the 1200-character cap, grouped by section. Historical detail only; current truth is `master_spec.md` plus source and tests.
- `archive/root-plans-2026/README.md`: one-off root plans, audits, and agent handoffs moved from the repo root on 2026-12-06. Not current truth; use targeted keyword search only.

## Blocked or superseded docs

- `graceful-exit-implementation-contract.md`: superseded historical draft; use the current [`master_spec.md#settings-only-graceful-exit`](../master_spec.md#settings-only-graceful-exit) instead.
- No root index can safely mark every older plan as blocked or superseded without re-auditing source. When status is not explicit in the file or this index, treat it as unverified planning/history, not current truth.

## Read by task type

- Small bug/doc/test task: read `AGENTS.md`, current-state brief, README section if relevant, nearby source/tests/module docs, and targeted `master_spec.md` excerpts.
- Feature behavior change: add targeted `master_spec.md`, current tests, and any named plan/evidence doc.
- Architecture/security/persistence/native Windows/cross-cutting change: read full current `master_spec.md`, relevant legacy/history excerpts, and focused plans/audits.
- Changelog/history question: read `CHANGELOG_POLICY.md`, then keyword-search `changelog.md` or the archive for the exact topic.
