# stack-popup lane (StackPopupSurface characterization)

Replacement tests: `tests/components/stack-popup-file-operations.test.ts`, `stack-popup-navigation-selection.test.ts`, `stack-popup-editor-lifecycle.test.ts` (fixture: `tests/support/stackSurfaceHarness.ts`); existing `stack-*.test.ts` remain.

| Old test | Replacement / reason |
| --- | --- |
| tests/stackFileOperationProgress.test.mjs "clipboard copy/cut gives immediate item-count feedback in accessible toolbar status" | stack-popup-file-operations: "Copy and Cut report item counts and send selected paths..." plus stack-toolbar-status "clipboard ... preserves immediate singular/plural count feedback" (role=status live region). The `doesNotMatch progressbar` half was stale (determinate operations legitimately render a progressbar, asserted in the progress test). |

Retained text assertions (not deleted): the other tests in the files listed in the dispatch mix Rust/top-bar/native source checks with UI intent in the same test, or assert Rust emitter/auth wiring with no Rust unit test named as replacement. UI-only intents now additionally covered by behaviour tests: operation-id scoping and stale-progress rejection, single batch delete + failure summary, dirty-editor guard on typed path / breadcrumb / open request / native close, unhandled-free hide failure, watch retire on close.
