// Panel-size seam for the island component tests. The surface measures its own root (`#island-panel`, content box = window minus
// the 2px border) with a ResizeObserver; jsdom has none, so `installPanelObserver()` stubs one that records the observers and lets
// a test deliver a content size (`fire(378, 598)` is the default 380x600 window). `setWindowSize` is the jsdom fallback source
// (window.innerWidth / innerHeight) used before any observer callback arrives. No test-runner imports besides vitest's `vi`.
import { vi } from 'vitest';

export const DEFAULT_WINDOW = { width: 380, height: 600 } as const;

/** window.innerWidth / innerHeight (jsdom reports 1024x768, which would put every panel test in the wide tier). */
export function setWindowSize(width: number, height: number) {
  Object.defineProperty(window, 'innerWidth', { configurable: true, writable: true, value: width });
  Object.defineProperty(window, 'innerHeight', { configurable: true, writable: true, value: height });
}

/** The default 380x600 flyout: call from `beforeEach` of every file that renders the panel without caring about size. */
export const useDefaultWindow = () => setWindowSize(DEFAULT_WINDOW.width, DEFAULT_WINDOW.height);

interface Registered { callback: ResizeObserverCallback; targets: Set<Element> }

export interface PanelObserver {
  /** Deliver a CONTENT-box size (window size minus 2px per axis) to every observer watching the panel root. */
  fire(contentWidth: number, contentHeight: number): void;
  /** Deliver the same size as a WINDOW size (what Rust set): content = window - 2. */
  fireWindow(windowWidth: number, windowHeight: number): void;
  /** Number of elements currently observed. */
  observed(): number;
}

export function installPanelObserver(): PanelObserver {
  const registered = new Set<Registered>();
  vi.stubGlobal('ResizeObserver', class {
    private entry: Registered;
    constructor(callback: ResizeObserverCallback) { this.entry = { callback, targets: new Set() }; registered.add(this.entry); }
    observe(target: Element) { this.entry.targets.add(target); }
    unobserve(target: Element) { this.entry.targets.delete(target); }
    disconnect() { this.entry.targets.clear(); registered.delete(this.entry); }
  });
  const fire = (width: number, height: number) => {
    for (const entry of [...registered]) {
      const hits = [...entry.targets].filter((target) => target.id === 'island-panel');
      if (!hits.length) continue;
      const rows = hits.map((target) => ({
        target,
        contentRect: { x: 0, y: 0, top: 0, left: 0, width, height, right: width, bottom: height, toJSON: () => ({}) },
        contentBoxSize: [{ inlineSize: width, blockSize: height }],
        borderBoxSize: [{ inlineSize: width + 2, blockSize: height + 2 }],
        devicePixelContentBoxSize: [{ inlineSize: width, blockSize: height }]
      })) as unknown as ResizeObserverEntry[];
      entry.callback(rows, {} as ResizeObserver);
    }
  };
  return {
    fire,
    fireWindow: (width, height) => fire(width - 2, height - 2),
    observed: () => [...registered].reduce((sum, entry) => sum + entry.targets.size, 0)
  };
}
