// Test-only native boundary. Theme modules and browser channels are NOT mocked.
const handlers = new Map();
let state = { status: 'recording', nonce: 7 };
// The Rust state feed, reduced to what these surfaces subscribe to: one ordered snapshot stream per topic over a
// Channel (the first frame is the current state; a status change publishes the next version). Topics this
// harness does not serve are refused like any other unexpected native call.
class Channel { onmessage = () => {}; }
const feedSubscribers = new Map();
const feedVersions = new Map();
const feedPayload = async (topic) => {
  if (topic === 'speech-status') return state;
  if (topic === 'speech-model') return { state: 'missing', source: null, error: null };
  if (topic === 'updater') return { state: 'idle', currentVersion: '0.1.0' };
  if (topic === 'settings') return (await import('../../src/lib/settings')).defaultShellSettings();
  throw new Error('Unexpected state feed topic in theme E2E: ' + topic);
};
async function publishFeed(topic) {
  const version = (feedVersions.get(topic) ?? -1) + 1;
  feedVersions.set(topic, version);
  const payload = await feedPayload(topic);
  for (const subscriber of feedSubscribers.get(topic) ?? []) {
    subscriber.channel.onmessage({ kind: 'snapshot', topic, owner: subscriber.owner, epoch: 1, version, payload });
  }
}
let voiceTimer;
window.__speechThemeVoice = (level) => {
  clearInterval(voiceTimer);
  const send = () => {
    for (const handler of handlers.get('speech:voice-level') ?? []) handler({ payload: { nonce: 7, level } });
  };
  send();
  if (level > 0) voiceTimer = setInterval(send, 50);
};
window.__speechThemeStatus = (status) => {
  clearInterval(voiceTimer);
  state = { status, nonce: status === 'recording' ? 7 : null };
  void publishFeed('speech-status');
};
export async function listen(event, handler) {
  if (!handlers.has(event)) handlers.set(event, new Set());
  handlers.get(event).add(handler);
  return () => handlers.get(event).delete(handler);
}
export async function emitTo() { /* No native event destinations in browser test. */ }
export async function emit() { /* No native event publication in browser test. */ }
export function getCurrentWindow() {
  return { label: new URL(location.href).searchParams.get('surface'),
    show: async () => {}, hide: async () => {} };
}
export async function invoke(command, args = {}) {
  if (command === 'subscribe_state') {
    const { topic, owner, channel } = args;
    await feedPayload(topic); // refuses an unserved topic before registering
    const subscribers = (feedSubscribers.get(topic) ?? []).filter((entry) => entry.channel !== channel);
    subscribers.push({ owner, channel });
    feedSubscribers.set(topic, subscribers);
    const version = feedVersions.get(topic) ?? 0;
    feedVersions.set(topic, version);
    queueMicrotask(async () => channel.onmessage({ kind: 'snapshot', topic, owner, epoch: 1, version, payload: await feedPayload(topic) }));
    return { epoch: 1, version };
  }
  if (command === 'ack_state') return undefined;
  if (command === 'unsubscribe_state') {
    feedSubscribers.set(args.topic, (feedSubscribers.get(args.topic) ?? []).filter((entry) => entry.owner !== args.owner));
    return undefined;
  }
  throw new Error(`Unexpected native command in theme E2E: ${command}`);
}
export { Channel };
export function convertFileSrc(path) { return path; }
