// DOM anchors shared between the top bar views and its controllers. Plain fields: nothing renders from them.
export class TopBarRefs {
  root: HTMLElement | null = null;
  search: HTMLElement | null = null;
  pinRail: HTMLElement | null = null;
  controls: HTMLElement | null = null;
  terminal: HTMLElement | null = null;
  command: HTMLElement | null = null;
  tray: HTMLElement | null = null;
  processes: HTMLElement | null = null;
  sound: HTMLElement | null = null;
}

export type TopBarRefKey = keyof TopBarRefs;

/** Attachment that records an element in `refs` for its lifetime. */
export function trackRef(refs: TopBarRefs, key: TopBarRefKey) {
  return (node: HTMLElement) => {
    refs[key] = node;
    return () => {
      if (refs[key] === node) refs[key] = null;
    };
  };
}
