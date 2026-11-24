// Component-test seam for the Rust relay (`relay_shell_event`). In production Rust validates the event and
// delivers it to fixed windows; in a mocked-IPC test the faithful stand-in is "the target window receives
// this event", so a relayed event is forwarded to the test's emit double with the same target the Rust
// router uses (src-tauri/src/ipc/relay.rs). Every other command passes through untouched, with the exact
// arity the caller used (a missing argument stays missing).
type RelayArgs = { event: { event: string; payload?: unknown } };
type Emit = (target: string, event: string, payload?: unknown) => unknown;

export function relayTarget(relayed: RelayArgs['event']): string {
  switch (relayed.event) {
    case 'context-menu-overlay:open':
      return 'context-menu-overlay';
    case 'context-menu-overlay:select':
      return String((relayed.payload as { source?: string } | undefined)?.source ?? 'top-bar');
    case 'taskbar:refresh-windows':
    case 'task-preview:hover-enter':
      return 'bottom-bar';
    case 'task-preview:hide-request':
      return 'bottom-bar';
    default:
      return 'top-bar';
  }
}

export function relayAwareInvoke(invoke: (...args: any[]) => unknown, emit: Emit) {
  return (command: string, args?: unknown, options?: unknown) => {
    if (command === 'relay_shell_event') {
      const relayed = (args as RelayArgs).event;
      return Promise.resolve(emit(relayTarget(relayed), relayed.event, relayed.payload));
    }
    if (options !== undefined) return invoke(command, args, options);
    return args === undefined ? invoke(command) : invoke(command, args);
  };
}
