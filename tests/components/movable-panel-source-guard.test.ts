// Source guard for the movable panels (kept in vitest, like island-source-guard.test.ts, because the Node text-assertion ratchet
// forbids new source-text assertions in tests/*.test.mjs). Behaviour lives in movable-panel-*.test.ts and
// tests/browser/specs/movable-panel.spec.mjs; this pins the seams between the surfaces and the shared modules:
// every one of the 7 surfaces wires the shared controller, grab dots, chip and a sibling chrome, adopts `panel-geometry:placed`,
// flushes a pending commit when it closes, and never moves or sizes its own window.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = join(__dirname, '..', '..');
const read = (relative: string) => readFileSync(join(root, relative), 'utf8');
const strip = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '').replace(/<!--[\s\S]*?-->/g, '');

const SURFACES: Array<[string, string]> = [
  ['terminal-panel', 'src/components/TerminalPanelSurface.svelte'],
  ['command-panel', 'src/components/CommandPanelSurface.svelte'],
  ['settings-panel', 'src/components/SettingsPanelSurface.svelte'],
  ['process-manager', 'src/components/ProcessManagerSurface.svelte'],
  ['speech-history-panel', 'src/components/SpeechHistoryPanelSurface.svelte'],
  ['island-panel', 'src/components/IslandPanelSurface.svelte'],
  ['search-panel', 'src/components/SearchPanelSurface.svelte']
];

describe('shared modules', () => {
  it.each([
    'src/lib/panelGeometry.ts',
    'src/lib/panelGeometryIpc.ts',
    'src/ui/movablePanel/MovablePanelController.svelte.ts',
    'src/ui/movablePanel/MovablePanelChrome.svelte',
    'src/ui/movablePanel/PanelGrabDots.svelte',
    'src/ui/movablePanel/PanelStateChip.svelte',
    'src/ui/movablePanel/PanelHeaderStrip.svelte',
    'src/ui/movablePanel/movablePanel.css'
  ])('%s exists', (file) => {
    expect(existsSync(join(root, file)), file).toBe(true);
  });

  it('the IPC wrapper sends set_panel_geometry and listens through the generated placed-event constant', () => {
    const text = strip(read('src/lib/panelGeometryIpc.ts'));
    expect(text).toMatch(/export (async )?function setPanelGeometry/);
    expect(text).toMatch(/export (async )?function listenPanelGeometryPlaced/);
    expect(text).toMatch(/set_panel_geometry/);
    expect(text).toMatch(/panelGeometryPlaced/);
  });

  it('the old size wrappers and the island grip controller are gone', () => {
    for (const file of ['src/lib/islandPanel.ts', 'src/lib/searchPanel.ts', 'src/lib/commandPanel.ts']) {
      expect(strip(read(file)), file).not.toMatch(/resizeIslandPanel|resizeSearchPanel|saveCommandPanelSize|resize_island_panel|resize_search_panel|save_command_panel_size/);
    }
    expect(existsSync(join(root, 'src/components/island/panelResizeController.svelte.ts'))).toBe(false);
  });

  it('panelGeometry is skipped by the one-time local-storage migration (Rust is the only writer)', () => {
    expect(strip(read('src/lib/uiState.ts'))).toMatch(/absentOnly[\s\S]{0,500}panelGeometry|panelGeometry[\s\S]{0,500}absentOnly|name === 'panelGeometry'/);
  });
});

describe.each(SURFACES)('%s', (label, file) => {
  const text = () => strip(read(file));
  it('constructs the shared controller and attaches its root to the panel', () => {
    expect(text()).toMatch(/MovablePanelController/);
    expect(text()).toMatch(/\{@attach\s+[\w.$]+\.root\}/);
  });
  it('marks a header as the handle (or uses the header strip) and shows grab dots and the state chip', () => {
    expect(text()).toMatch(/\{@attach\s+[\w.$]+\.handle\}|<PanelHeaderStrip/);
    expect(text()).toMatch(/PanelGrabDots|PanelHeaderStrip/);
    if (label === 'island-panel') expect(text(), 'the island header shows no state chip').not.toMatch(/PanelStateChip|chip\.state/);
    else expect(text()).toMatch(/PanelStateChip|PanelHeaderStrip/);
  });
  it('renders the chrome, adopts the placed geometry and flushes a pending commit on close', () => {
    expect(text()).toMatch(/MovablePanelChrome/);
    expect(text()).toMatch(/listenPanelGeometryPlaced/);
    expect(text()).toMatch(/\.flush\(\)/);
  });
  it('never moves or sizes its own window', () => {
    expect(text()).not.toMatch(/startResizeDragging|\.setSize\(|\.setPosition\(/);
  });
});

describe('surface specifics', () => {
  it('the island has no grip, size tag or local resize layout', () => {
    expect(strip(read('src/components/IslandPanelSurface.svelte'))).not.toMatch(/island-size-tag|Resize panel|gripKeySize|dragSize|panelResizeController|resizeIslandPanel/);
    expect(strip(read('src/features/island/panelLayout.ts'))).not.toMatch(/export (const|function) (dragSize|gripKeySize)\b/);
  });

  it('the search panel mounts the movable chrome only while centered and has no private grip', () => {
    const text = strip(read('src/components/SearchPanelSurface.svelte'));
    expect(text).toMatch(/presentation === 'centered'[\s\S]{0,300}MovablePanelChrome|MovablePanelChrome[\s\S]{0,300}presentation === 'centered'/);
    expect(text).not.toMatch(/Resize search panel|search-resize-grip/);
  });

  it('the terminal defers PTY resizes through the size-gesture hook and refits once at the end', () => {
    expect(strip(read('src/components/TerminalPanelSurface.svelte'))).toMatch(/onSizeGesture/);
    expect(strip(read('src/features/terminal/TerminalPanelController.svelte.ts'))).toMatch(/invalidateSize\(\)[\s\S]{0,400}resizeAllVisible\(\)|resizeAllVisible\(\)[\s\S]{0,400}invalidateSize\(\)/);
  });
});

describe('stylesheet', () => {
  const css = () => strip(read('src/ui/movablePanel/movablePanel.css'));
  it('keeps the mockup interaction cursors, the moving / wall-hit rings and the reduced-motion rule', () => {
    for (const cursor of ['grab', 'grabbing', 'ew-resize', 'ns-resize', 'nesw-resize', 'nwse-resize']) expect(css(), cursor).toMatch(new RegExp(`cursor:\\s*${cursor}\\b`));
    expect(css()).toMatch(/prefers-reduced-motion/);
    expect(css()).toMatch(/\.moving/);
    expect(css()).toMatch(/data-hitx/);
  });

  it('draws the resize rails in the muted neutral token, never the accent, and the moving ring in the subtle token', () => {
    const rules = (selector: RegExp) => css().split('}').filter((rule) => selector.test(rule.split('{')[0] ?? '')).join('}');
    const rails = rules(/\.movable-chrome \.h-(b|l|r|bl|br)::after/);
    expect(rails, 'rail ::after rules exist').toMatch(/\.h-bl::after/);
    expect(rails).not.toMatch(/--js-color-accent/);
    expect(rails.match(/var\(--js-color-text-muted\)/g)?.length, 'b, l, r backgrounds + bl, br borders (2 each)').toBe(7);
    for (const edge of ['b', 'l', 'r']) expect(rules(new RegExp(`\.h-${edge}::after`))).toMatch(/background:\s*var\(--js-color-text-muted\)/);
    for (const edge of ['bl', 'br']) expect(rules(new RegExp(`\.h-${edge}::after`))).toMatch(/border-(left|right):\s*2px solid var\(--js-color-text-muted\)[\s\S]*border-bottom:\s*2px solid var\(--js-color-text-muted\)/);
    const moving = css().split('}').filter((rule) => /\.moving/.test(rule.split('{')[0] ?? '') && /box-shadow/.test(rule));
    expect(moving.length, 'both moving rings exist').toBeGreaterThanOrEqual(2);
    for (const rule of moving) {
      expect(rule).toMatch(/var\(--js-color-text-subtle\)/);
      expect(rule).not.toMatch(/accent/);
    }
  });

  it('keeps the wall / limit hit states in the warning colour', () => {
    expect(css()).toMatch(/--js-status-warning/);
  });

  it('ships none of the mockup-only chrome', () => {
    for (const banned of ['.notch', '.movebar', '.alt-veil', '.grip-glyph', '.hud', '.chip.detach', '.ib.redock', '.leash', '.monitor2', '.legend', '.wa-note']) {
      expect(css().includes(banned), `${banned} is mockup-only`).toBe(false);
    }
  });
});
