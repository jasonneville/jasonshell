const TEXT_INPUT_TYPES: ReadonlySet<string> = new Set([
  'text',
  'search',
  'email',
  'url',
  'tel',
  'password',
  'number'
]);

const KNOWN_NON_TEXT_INPUT_TYPES: ReadonlySet<string> = new Set([
  'hidden', 'checkbox', 'radio', 'range', 'button', 'submit', 'reset', 'image', 'color', 'file', 'date',
  'datetime-local', 'month', 'time', 'week'
]);

const EDITABLE_VALUES: ReadonlySet<string> = new Set(['', 'true', 'plaintext-only']);

function originOf(event: Event): EventTarget | null {
  const path = typeof event.composedPath === 'function' ? event.composedPath() : [];
  return path[0] ?? event.target;
}

function isTextInput(element: Element): boolean {
  if (element.localName !== 'input') return false;
  const type = (element.getAttribute('type') ?? 'text').trim().toLowerCase();
  // Unknown types fall back to text per the HTML spec.
  return TEXT_INPUT_TYPES.has(type) || !KNOWN_NON_TEXT_INPUT_TYPES.has(type);
}

function isEditableRegion(origin: Element): boolean {
  for (let node: Element | null = origin; node; node = node.parentElement) {
    const attr = node.getAttribute('contenteditable')?.trim().toLowerCase();
    if (attr === undefined) continue;
    if (EDITABLE_VALUES.has(attr)) return true;
    if (attr === 'false') return false;
    // Invalid values inherit: keep walking up.
  }
  return (origin as HTMLElement).isContentEditable === true;
}

/** True when the window handler must preventDefault; false leaves the native edit menu alone. */
export function shouldSuppressNativeContextMenu(event: Event): boolean {
  const origin = originOf(event);
  if (!(origin instanceof Element)) return true;
  if (origin.localName === 'textarea') return false;
  if (isTextInput(origin)) return false;
  return !isEditableRegion(origin);
}
