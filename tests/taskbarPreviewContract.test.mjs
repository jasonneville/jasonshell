import { resolveDesignTokens } from './support/designTokens.mjs';
import assert from 'node:assert/strict';
import postcss from 'postcss';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  isNativeLiveTaskPreviewPayload,
  TASK_PREVIEW_SOURCES
} from '../dist-tests/lib/taskbarPreview.js';
import { extractFunction as extractRustFunction } from './support/sourceExtract.mjs';

const taskbarPreviewSource = readFileSync(new URL('../src/lib/taskbarPreview.ts', import.meta.url), 'utf8');
const taskPreviewSurfaceSource = readFileSync(
  new URL('../src/components/TaskPreviewSurface.svelte', import.meta.url),
  'utf8'
);
const taskPreviewCssSource = readFileSync(
  new URL('../src/components/TaskPreviewSurface.css', import.meta.url),
  'utf8'
);
const bottomBarCssSource = readFileSync(new URL('../src/components/BottomBar.css', import.meta.url), 'utf8');
const shellWindowsSource = readFileSync(new URL('../src-tauri/src/shell_windows.rs', import.meta.url), 'utf8');
const taskPreviewRustSource = readFileSync(new URL('../src-tauri/src/task_preview.rs', import.meta.url), 'utf8');
const taskWindowsRustSource = readFileSync(new URL('../src-tauri/src/task_windows/mod.rs', import.meta.url), 'utf8');
const bottomBarSource = readFileSync(new URL('../src/components/BottomBar.svelte', import.meta.url), 'utf8');

const basePayload = {
  hwnd: '1234',
  title: 'Example',
  processName: 'example.exe',
  iconUrl: 'data:image/png;base64,icon',
  isMinimized: false
};

// H4/H7 frontend contracts (no allocate IPC, optional ids, 180/30/250 timing) are behavioural: see
// tests/components/taskbar-hover-timing.test.ts and taskbar-gallery-hover.test.ts. Types are checked against the bindings.
test('rust still exposes the compatibility allocator', () => {
  assert.match(taskPreviewRustSource, /pub fn allocate_task_preview_request_id/);
  assert.match(taskPreviewRustSource, /next_task_preview_request_id\(&state\)/);
});

test('task preview native window has no rectangular shadow behind rounded surface', () => {
  // The preview is lazy: its settings are its `LazySpec` entry plus the shared lazy builder.
  const previewSpec = shellWindowsSource.match(/LazySpec \{\s*label: TASK_PREVIEW_LABEL,[^]*?\n    \},/)?.[0] ?? '';
  assert.match(previewSpec, /shadow: false,\s*transparent: true,/);
  const previewBuilder = extractRustFunction(shellWindowsSource, 'build_lazy_window');
  assert.match(previewBuilder, /WebviewWindowBuilder::new\(app, spec\.label,[^]*\.decorations\(false\)[^]*\.shadow\(spec\.shadow\)[^]*\.transparent\(spec\.transparent\)/);
  assert.match(resolveDesignTokens(taskPreviewCssSource), /\.preview-surface\s*\{[^}]*border-radius:\s*8px;[^}]*overflow:\s*hidden;/);
});

test('taskbar preview identity state stays safe without a visual seam connector', () => {
  const queuePreview = bottomBarSource.match(/function queuePreview\([\s\S]*?(?=\n  async function refreshTaskbarWindows\()/)?.[0];
  const hidePreview = bottomBarSource.match(/async function hidePreview\([\s\S]*?(?=\n  function schedulePreviewHide\()/)?.[0];
  const barMarkup = bottomBarSource.slice(bottomBarSource.indexOf('<div class="surface bottom-bar"'));
  const barRule = bottomBarCssSource.match(/\.bottom-bar\.surface\s*\{([^}]*)\}/)?.[1];
  assert.match(barMarkup, /--preview-connector-left:/);
  assert.match(barMarkup, /--preview-connector-width:/);
  assert.match(barMarkup, /--preview-connector-color:/);
  assert.doesNotMatch(bottomBarCssSource, /--preview-connector-(?:left|width|color)/, 'floating preview has no painted seam bridge');
  assert.match(bottomBarCssSource, /(?:height:\s*1px|border-top:\s*1px)/);
  assert.match(barRule ?? '', /border-top:\s*1px solid var\(--js-taskbar-border\)/);
  assert.doesNotMatch(barRule ?? '', /border-top:\s*(?:0|none)|border:\s*(?:0|none)/);
});

test('floating task preview leaves source tile normal border and bevel untouched', () => {
  const directTile = bottomBarSource.match(/\{#each group\.windows as taskWindow \(taskWindow\.hwnd\)\}([\s\S]*?)\{\/each\}/)?.[1];
  assert.ok(directTile, 'source task tile markup exists');
  assert.match(directTile, /class=\{`task-button[^`]*task-button-preview-connected[^`]*`\}/,
    'direct task tile receives a dedicated preview-connected class');

  const ordinary = bottomBarCssSource.match(/\.bottom-bar \.task-button\s*\{([^}]*)\}/)?.[1];
  const active = bottomBarCssSource.match(/\.bottom-bar \.task-button-active\s*\{([^}]*)\}/)?.[1];
  const connected = bottomBarCssSource.match(/\.bottom-bar \.task-button\.task-button-preview-connected\s*\{([^}]*)\}/)?.[1];
  const connectedActive = bottomBarCssSource.match(/\.bottom-bar \.task-button(?:\.task-button-active)?\.task-button-preview-connected\.task-button-active\s*\{([^}]*)\}|\.bottom-bar \.task-button\.task-button-active\.task-button-preview-connected\s*\{([^}]*)\}/)?.slice(1).find(Boolean);
  assert.match(ordinary ?? '', /box-shadow:\s*var\(--js-inset-highlight\)/, 'ordinary tiles retain top highlight');
  assert.match(active ?? '', /box-shadow:\s*var\(--js-inset-highlight\);/, 'active tiles retain the highlight');
  const declared = (selector) => {
    const props = [];
    postcss.parse(bottomBarCssSource).walkRules(selector, (rule) => { rule.walkDecls(({ prop }) => { props.push(prop); }); });
    return props;
  };
  assert.deepEqual(declared('.bottom-bar .task-button-active'), ['background', 'background-color', 'box-shadow'],
    'active tiles are marked by fill, never an outline');
  // The fill is declared twice on purpose: a color-mix fallback, then the light-dark() step for dark themes.
  assert.deepEqual([...new Set(declared('.bottom-bar .task-button:hover:not(:disabled)'))], ['background'],
    'hover changes the fill only, never an outline');
  assert.equal(connected, undefined, 'preview state must not override ordinary tile chrome');
  assert.equal(connectedActive, undefined, 'preview state must not override active tile chrome');
});

test('preview-connected task tile preserves attention styling', () => {
  const attention = bottomBarCssSource.match(/\.bottom-bar \.task-button\.task-window-attention\s*\{([^}]*)\}/)?.[1];
  const connectedAttention = bottomBarCssSource.match(/\.bottom-bar \.task-button\.task-window-attention\.task-button-preview-connected\s*\{([^}]*)\}/)?.[1];
  assert.match(attention ?? '', /box-shadow:\s*var\(--task-attention-band\)/);
  const band = bottomBarCssSource.match(/--task-attention-band:\s*([^;]+);/)?.[1];
  assert.equal(band, 'inset 0 4px 0 var(--js-taskbar-attention)', 'attention band token is a 4px inset stripe reading the taskbar attention slot');
  assert.equal(connectedAttention, undefined, 'preview state inherits normal attention styling');
  const connectedActiveAttention = bottomBarCssSource.match(/\.bottom-bar \.task-button\.task-button-active\.task-window-attention\.task-button-preview-connected\s*\{([^}]*)\}/)?.[1];
  assert.equal(connectedActiveAttention, undefined, 'preview state inherits normal active attention styling');
  assert.match(bottomBarCssSource, /\.task-button-active\.task-window-attention\s*\{[^}]*box-shadow:\s*var\(--task-attention-band\), var\(--js-inset-highlight\);/, 'active attention keeps warning without an accent outline');
});

test('task preview payload contract exposes native live thumbnail flag and source', () => {
  assert.deepEqual(TASK_PREVIEW_SOURCES, {
    capturedImage: 'captured-image',
    nativeDwmThumbnail: 'native-dwm-thumbnail',
    unavailable: 'unavailable'
  });

  assert.match(taskbarPreviewSource, /previewSource\?: TaskPreviewSource \| null/);
  assert.match(taskbarPreviewSource, /nativeLiveThumbnailActive\?: boolean \| null/);
  assert.equal(
    isNativeLiveTaskPreviewPayload({
      ...basePayload,
      previewSource: TASK_PREVIEW_SOURCES.nativeDwmThumbnail,
      nativeLiveThumbnailActive: false
    }),
    true
  );
  assert.equal(
    isNativeLiveTaskPreviewPayload({
      ...basePayload,
      previewSource: TASK_PREVIEW_SOURCES.capturedImage,
      nativeLiveThumbnailActive: true
    }),
    true
  );
  assert.equal(
    isNativeLiveTaskPreviewPayload({
      ...basePayload,
      previewSource: TASK_PREVIEW_SOURCES.capturedImage,
      imageUrl: 'data:image/png;base64,capture'
    }),
    false
  );
});

test('task preview surface gives native DWM thumbnails an unobstructed frame', () => {
  assert.match(taskPreviewSurfaceSource, /isNativeLiveTaskPreviewPayload/);
  assert.match(taskPreviewSurfaceSource, /emitPreviewHideRequest|TASK_PREVIEW_HIDE_REQUEST_EVENT/);
  assert.match(taskPreviewSurfaceSource, /requestPreviewHide\('schedule'\)/);
  assert.match(taskPreviewSurfaceSource, /requestPreviewHide\('immediate'\)/);
  assert.match(taskPreviewSurfaceSource, /class=\{previewSurfaceClass\}/);
  assert.match(
    taskPreviewSurfaceSource,
    /\{#if isNativeLivePreview\}[\s\S]*class="preview-frame preview-frame-native"[\s\S]*\{:else if preview\.imageUrl\}/
  );
  assert.doesNotMatch(
    taskPreviewSurfaceSource,
    /\{#if preview\.imageUrl\}[\s\S]*\{:else if isNativeLivePreview\}/
  );
  assert.match(taskPreviewSurfaceSource, /<div class="preview-frame preview-frame-native" aria-hidden="true"><\/div>/);
  // Native DWM transparency belongs to the interior; inset chrome/perimeter stays visible.
  assert.match(taskPreviewCssSource, /\.preview-surface-native\s*\{[^}]*background:\s*var\(--js-bg-surface\)/);
  assert.match(taskPreviewCssSource, /\.preview-surface-native \.preview-frame-native\s*\{[^}]*background:\s*transparent;[^}]*border-color:\s*color-mix\(in srgb, var\(--js-bg-surface\)[^;]*var\(--js-color-text-muted\)/);
  assert.match(taskPreviewCssSource, /\.preview-surface-native\s*\{[^}]*background:\s*var\(--js-bg-surface\) var\(--preview-chrome\)/);
  assert.match(shellWindowsSource, /TASK_PREVIEW_LABEL[\s\S]*\.transparent\(true\)[\s\S]*\.visible\(false\)/);
  // C8: the preview body restores/focuses like a tile click; it never maximizes.
  assert.match(taskPreviewSurfaceSource, /activateTaskWindow\(preview\.hwnd, false\)/);
  assert.doesNotMatch(taskPreviewSurfaceSource, /maximizeTaskWindow/);
  assert.match(taskbarPreviewSource, /galleryNonce\?: string \| null/);
  assert.match(taskPreviewSurfaceSource, /closePreviewedTaskWindow\(preview\.hwnd, preview\.galleryNonce\)/);
  assert.match(taskPreviewSurfaceSource, /event\.key !== 'Enter' && event\.key !== ' '/);
});

// The publish path (single freshness check + emit/position/show in one UI-thread
// closure, no state lock held across a window call) is covered by the behavioural
// `ordering_tests` in src-tauri/src/task_preview.rs; the hide path below is unchanged.
test('task preview hide path releases the runtime mutex before touching the window', () => {
  const hideFunction = extractRustFunction(taskPreviewRustSource, 'hide_task_window_preview');
  assert.match(
    hideFunction,
    /let mut state = state[\s\S]*?claim_hide\(&mut state, request_id\.map\(\|id\| id\.0\)\)[\s\S]*?\}\s*;\s*if !should_hide[\s\S]*?let preview_window = app_handle/,
    'hide_task_window_preview should close the runtime state lock scope before reading/using the preview window'
  );
  // The preview is lazy: an absent window has nothing to clear, so the emit is conditional on it existing.
  assert.match(hideFunction, /if !ensure_preview_request_is_current\(&state, request_id\)\? \{[\s\S]*?return Ok\(\(\)\);[\s\S]*?\}\s*if let Some\(preview_window\) = &preview_window \{\s*crate::ipc::emit::to_label\(\s*preview_window/);
  assert.match(hideFunction, /if !ensure_preview_request_is_current\(&state, request_id\)\? \{[\s\S]*?return Ok\(\(\)\);[\s\S]*?\}\s*\}\s*(?:\/\/[^\n]*\s*)*let hidden = crate::lazy_windows::hide_window\(&app_handle, TASK_PREVIEW_LABEL\)/);
  assert.match(taskPreviewRustSource, /fn claim_hide\([\s\S]*?clear_active_live_thumbnail\(state\);/);
});

test('task window close path skips preview validator while preview capture still uses it', () => {
  const closeFunction = extractRustFunction(taskWindowsRustSource, 'close_task_window');
  assert.doesNotMatch(closeFunction, /validate_task_window_preview_source/);
  assert.match(taskPreviewRustSource, /validate_task_window_preview_source\(source_hwnd\)\?/);
});
