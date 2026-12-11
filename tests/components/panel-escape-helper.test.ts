import { describe, expect, it, vi } from 'vitest';
import { handlePanelEscape } from '../../src/lib/panelEscape';

// Contract (fix #3 item 5): `handlePanelEscape(event: KeyboardEvent, close: () => void): boolean`
//  * returns false and does nothing for any key that is not Escape;
//  * returns false and does nothing when `event.defaultPrevented` (an inner layer consumed it);
//  * `event.repeat`: preventDefault, do not call `close`, return true (consumed, held key never closes);
//  * otherwise preventDefault, call `close` exactly once, return true.
const key = (init: KeyboardEventInit & { key: string }) => new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });

describe('handlePanelEscape', () => {
  it('closes on a plain Escape, prevents the default action and reports it handled', () => {
    const close = vi.fn();
    const event = key({ key: 'Escape' });
    expect(handlePanelEscape(event, close)).toBe(true);
    expect(close).toHaveBeenCalledTimes(1);
    expect(event.defaultPrevented).toBe(true);
  });

  it('ignores every other key without touching the event', () => {
    const close = vi.fn();
    for (const name of ['a', 'Enter', 'Esc', 'Tab', 'escape']) {
      const event = key({ key: name });
      expect(handlePanelEscape(event, close), name).toBe(false);
      expect(event.defaultPrevented, name).toBe(false);
    }
    expect(close).not.toHaveBeenCalled();
  });

  it('skips an Escape that was already handled by an inner layer', () => {
    const close = vi.fn();
    const event = key({ key: 'Escape' });
    event.preventDefault();
    expect(handlePanelEscape(event, close)).toBe(false);
    expect(close).not.toHaveBeenCalled();
  });

  it('swallows a held Escape (repeat) without closing', () => {
    const close = vi.fn();
    const event = key({ key: 'Escape', repeat: true });
    expect(handlePanelEscape(event, close)).toBe(true);
    expect(close).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(true);
  });

  it('a repeat that was already handled by an inner layer is left alone', () => {
    const close = vi.fn();
    const event = key({ key: 'Escape', repeat: true });
    event.preventDefault();
    expect(handlePanelEscape(event, close)).toBe(false);
    expect(close).not.toHaveBeenCalled();
  });

  it('calls close once per Escape press, not once per handler it is shared with', () => {
    const close = vi.fn();
    handlePanelEscape(key({ key: 'Escape' }), close);
    handlePanelEscape(key({ key: 'Escape' }), close);
    expect(close).toHaveBeenCalledTimes(2);
  });
});
