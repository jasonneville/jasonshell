// Value export of Tauri's `Channel` for the one surface that registers a native channel.
// Kept apart from invoke.ts so suites that mock `invoke` alone never touch `Channel`.
export { Channel } from '@tauri-apps/api/core';
