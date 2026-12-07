// Network hover card ("Spec sheet"): strict parsing of the `get_network_details` payload, the pure formatters and the card model.
// RED until src/features/top-bar/systemStatus.ts exports them.
//
// Exports the renderer must add to src/features/top-bar/systemStatus.ts (pinned here, the component and browser tests rely on them):
//   parseNetworkDetails(value: unknown): NetworkDetails | null          strict; unknown extra keys are dropped, any bad known field -> null
//   linkSpeedText(bps: number): string                                   '' for non-finite or <= 0
//   durationText(ms: number): string                                     '< 1 m' | 'N m' | 'N h[ M m]' | 'N d[ M h]'; zero units are dropped
//   networkCardModel(network: Network, details: NetworkDetails | null, observed: ObservedNetwork): NetworkCardModel
//   NETWORK_CARD_LIMITS = { rows: 8, title: 96, subtitle: 96, chip: 32, label: 32, value: 128 }   (== Rust model.rs consts, pinned in network_card_model.rs)
//   networkCardModel ALWAYS returns a model Rust's `validate()` accepts: strings are counted in code points (never splitting a surrogate
//   pair), over-long text is cut to limit-1 code points + '…', every control character (C0, DEL, C1) becomes ONE space, a title that is
//   empty after that falls back to the adapter name then the kind title, and a row whose value is empty is omitted.
//   ObservedNetwork = { connectedForMs: number | null; disconnectedForMs: number | null; lastName: string | null }
//   NetworkCardModel = {
//     kind: 'wifi' | 'ethernet' | 'cellular' | 'other' | 'offline' | 'unknown';   // header disc family
//     signalBars: 1 | 2 | 3 | 4 | null;     // wifi only: quality 0-24 -> 1, 25-49 -> 2, 50-74 -> 3, 75-100 -> 4, unknown quality -> 4
//     title: string; subtitle: string;
//     chip: { tone: 'ok' | 'warn' | 'neutral'; text: string; shield: boolean } | null;
//     rows: Array<{ label: string; value: string }>;
//   }
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  NETWORK_CARD_LIMITS,
  durationText,
  linkSpeedText,
  networkCardModel,
  parseNetworkDetails
} from '../dist-tests/features/top-bar/systemStatus.js';

const wifiDetails = (over = {}) => ({
  ssid: 'Home-5G',
  signalQuality: 87,
  band: '5 GHz',
  channel: 44,
  standard: 'Wi-Fi 6',
  security: 'WPA3',
  ...over
});
const adapter = (over = {}) => ({
  kind: 'wifi',
  name: 'Wi-Fi',
  description: 'Intel(R) Wi-Fi 6 AX201 160MHz',
  linkSpeedBps: 866_000_000,
  ipv4: '192.168.1.23/24',
  ipv6: '2001:db8::42',
  gateway: '192.168.1.1',
  dns: ['1.1.1.1', '8.8.8.8'],
  wifi: wifiDetails(),
  ...over
});
const details = (over = {}) => ({
  connectivity: 'internet',
  metered: false,
  primary: adapter(),
  wifi: 'connected',
  ethernet: 'absent',
  ...over
});
const ethernetAdapter = (over = {}) => adapter({ kind: 'ethernet', name: 'Ethernet', description: 'Realtek PCIe GbE', linkSpeedBps: 1_000_000_000, ipv6: null, wifi: null, ...over });
const connected = (kind = 'wifi') => ({ state: 'connected', kind });
const offline = { state: 'offline', kind: null };
const unknown = { state: 'unknown', kind: null };
const NONE_OBSERVED = { connectedForMs: null, disconnectedForMs: null, lastName: null };
const observed = (over = {}) => ({ ...NONE_OBSERVED, ...over });
const rowMap = (model) => Object.fromEntries(model.rows.map((row) => [row.label, row.value]));
const labels = (model) => model.rows.map((row) => row.label);

test('parseNetworkDetails accepts a complete payload and an offline payload and returns equal data', () => {
  assert.deepEqual(parseNetworkDetails(details()), details());
  const off = details({ connectivity: 'none', metered: null, primary: null, wifi: 'disconnected', ethernet: 'absent' });
  assert.deepEqual(parseNetworkDetails(off), off);
  const noWifi = details({ primary: ethernetAdapter() });
  assert.deepEqual(parseNetworkDetails(noWifi), noWifi);
});

test('parseNetworkDetails accepts null fields inside the adapter and the wifi block', () => {
  const sparse = details({
    metered: null,
    primary: adapter({ linkSpeedBps: null, ipv4: null, ipv6: null, gateway: null, dns: [], wifi: wifiDetails({ ssid: null, signalQuality: null, band: null, channel: null, standard: null, security: null }) })
  });
  assert.deepEqual(parseNetworkDetails(sparse), sparse);
});

test('parseNetworkDetails drops unknown extra keys (forward compatible) without leaking them', () => {
  const parsed = parseNetworkDetails({ ...details(), bssid: 'aa:bb:cc', primary: { ...adapter(), mac: 'aa:bb', wifi: { ...wifiDetails(), bssid: 'aa:bb' } } });
  assert.deepEqual(parsed, details());
});

test('parseNetworkDetails rejects non-objects and missing top-level fields', () => {
  for (const value of [null, undefined, 42, 'x', [], true]) assert.equal(parseNetworkDetails(value), null, String(value));
  for (const key of ['connectivity', 'metered', 'primary', 'wifi', 'ethernet']) {
    const { [key]: _omitted, ...rest } = details();
    assert.equal(parseNetworkDetails(rest), null, `missing ${key}`);
  }
});

test('parseNetworkDetails rejects bad enums and mistyped top-level fields', () => {
  assert.equal(parseNetworkDetails(details({ connectivity: 'full' })), null);
  assert.equal(parseNetworkDetails(details({ connectivity: null })), null);
  assert.equal(parseNetworkDetails(details({ metered: 'yes' })), null);
  assert.equal(parseNetworkDetails(details({ wifi: 'up' })), null);
  assert.equal(parseNetworkDetails(details({ ethernet: true })), null);
  assert.equal(parseNetworkDetails(details({ primary: 'wifi' })), null);
  for (const connectivity of ['internet', 'constrained', 'local', 'none', 'unknown']) assert.ok(parseNetworkDetails(details({ connectivity })), connectivity);
});

test('parseNetworkDetails rejects a malformed adapter', () => {
  const bad = (over) => parseNetworkDetails(details({ primary: adapter(over) }));
  assert.equal(bad({ kind: 'satellite' }), null);
  assert.equal(bad({ name: 5 }), null);
  assert.equal(bad({ description: null }), null);
  assert.equal(bad({ linkSpeedBps: -1 }), null);
  assert.equal(bad({ linkSpeedBps: 1.5 }), null);
  assert.equal(bad({ linkSpeedBps: Number.NaN }), null);
  assert.equal(bad({ linkSpeedBps: '100' }), null);
  assert.equal(bad({ ipv4: 4 }), null);
  assert.equal(bad({ gateway: {} }), null);
  assert.equal(bad({ dns: '1.1.1.1' }), null);
  assert.equal(bad({ dns: [1] }), null);
  assert.equal(bad({ dns: ['1.1.1.1', '1.0.0.1', '8.8.8.8', '8.8.4.4', '9.9.9.9'] }), null, 'more than 4 DNS entries violates the contract');
  assert.equal(bad({ wifi: 'x' }), null);
  assert.equal(parseNetworkDetails(details({ primary: (({ dns: _dns, ...rest }) => rest)(adapter()) })), null, 'dns is required');
});

test('parseNetworkDetails rejects a malformed wifi block', () => {
  const bad = (over) => parseNetworkDetails(details({ primary: adapter({ wifi: wifiDetails(over) }) }));
  assert.equal(bad({ signalQuality: 101 }), null);
  assert.equal(bad({ signalQuality: -1 }), null);
  assert.equal(bad({ signalQuality: 50.5 }), null);
  assert.equal(bad({ band: '60 GHz' }), null);
  assert.equal(bad({ band: 5 }), null);
  assert.equal(bad({ channel: 1.5 }), null);
  assert.equal(bad({ channel: '44' }), null);
  assert.equal(bad({ ssid: 12 }), null);
  assert.equal(bad({ standard: false }), null);
  assert.equal(bad({ security: [] }), null);
  for (const band of ['2.4 GHz', '5 GHz', '6 GHz']) assert.ok(bad({ band }), band);
});

test('linkSpeedText: Gbps with one trimmed decimal, whole Mbps otherwise', () => {
  assert.equal(linkSpeedText(1_200_000_000), '1.2 Gbps');
  assert.equal(linkSpeedText(1_000_000_000), '1 Gbps');
  assert.equal(linkSpeedText(2_500_000_000), '2.5 Gbps');
  assert.equal(linkSpeedText(10_000_000_000), '10 Gbps');
  assert.equal(linkSpeedText(866_000_000), '866 Mbps');
  assert.equal(linkSpeedText(866_700_000), '867 Mbps');
  assert.equal(linkSpeedText(100_000_000), '100 Mbps');
  assert.equal(linkSpeedText(54_000_000), '54 Mbps');
  assert.equal(linkSpeedText(1_000_000), '1 Mbps');
  assert.equal(linkSpeedText(56_000), '56 Kbps');
});

test('linkSpeedText returns an empty string for zero, negative and non-finite input', () => {
  for (const value of [0, -5, Number.NaN, Number.POSITIVE_INFINITY]) assert.equal(linkSpeedText(value), '', String(value));
});

test('durationText: minutes, hours with minutes, days with hours; zero units dropped', () => {
  const minute = 60_000;
  const hour = 60 * minute;
  const day = 24 * hour;
  assert.equal(durationText(26 * minute), '26 m');
  assert.equal(durationText(minute), '1 m');
  assert.equal(durationText(59 * minute + 59_000), '59 m');
  assert.equal(durationText(60 * minute), '1 h');
  assert.equal(durationText(2 * hour + 14 * minute), '2 h 14 m');
  assert.equal(durationText(2 * hour), '2 h');
  assert.equal(durationText(3 * day + 6 * hour), '3 d 6 h');
  assert.equal(durationText(3 * day), '3 d');
  assert.equal(durationText(day + 45 * minute), '1 d', 'minutes are dropped once days show');
});

test('durationText under a minute, negative and non-finite input read "< 1 m"', () => {
  for (const value of [0, 1, 59_999, -1000, Number.NaN]) assert.equal(durationText(value), '< 1 m', String(value));
});

test('card model: connected wifi has glyph kind, SSID title, spec rows in order and a security chip', () => {
  const model = networkCardModel(connected(), details(), NONE_OBSERVED);
  assert.equal(model.kind, 'wifi');
  assert.equal(model.title, 'Home-5G');
  assert.equal(model.subtitle, 'Connected');
  assert.equal(model.signalBars, 4);
  assert.deepEqual(model.chip, { tone: 'neutral', text: 'WPA3', shield: true });
  assert.deepEqual(model.rows, [
    { label: 'Band / ch', value: '5 GHz · 44' },
    { label: 'Standard', value: 'Wi-Fi 6' },
    { label: 'Link speed', value: '866 Mbps' },
    { label: 'IPv4', value: '192.168.1.23/24' },
    { label: 'IPv6', value: '2001:db8::42' },
    { label: 'Gateway', value: '192.168.1.1' },
    { label: 'DNS', value: '1.1.1.1, 8.8.8.8' },
    { label: 'Adapter', value: 'Intel(R) Wi-Fi 6 AX201 160MHz' }
  ]);
});

test('card model: wifi title falls back to the adapter name when the SSID is unknown', () => {
  const model = networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ ssid: null }) }) }), NONE_OBSERVED);
  assert.equal(model.title, 'Wi-Fi');
  const noWifiBlock = networkCardModel(connected(), details({ primary: adapter({ wifi: null }) }), NONE_OBSERVED);
  assert.equal(noWifiBlock.title, 'Wi-Fi');
  assert.equal(noWifiBlock.signalBars, 4, 'unknown quality shows the full glyph');
  assert.deepEqual(noWifiBlock.chip, { tone: 'ok', text: 'Online', shield: false });
  assert.ok(!labels(noWifiBlock).includes('Band / ch') && !labels(noWifiBlock).includes('Standard'));
});

test('card model: signal quality buckets map to 1-4 lit bars', () => {
  const bars = (signalQuality) => networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ signalQuality }) }) }), NONE_OBSERVED).signalBars;
  assert.equal(bars(0), 1);
  assert.equal(bars(24), 1);
  assert.equal(bars(25), 2);
  assert.equal(bars(49), 2);
  assert.equal(bars(50), 3);
  assert.equal(bars(74), 3);
  assert.equal(bars(75), 4);
  assert.equal(bars(100), 4);
  assert.equal(bars(null), 4);
});

test('card model: band without channel shows only the band, channel without band shows only the channel', () => {
  const row = (wifi) => rowMap(networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails(wifi) }) }), NONE_OBSERVED))['Band / ch'];
  assert.equal(row({ channel: null }), '5 GHz');
  assert.equal(row({ band: null }), '44');
  assert.equal(row({ band: null, channel: null }), undefined, 'row omitted when both are missing');
});

test('card model: null rows are omitted and an empty DNS list drops the DNS row', () => {
  const model = networkCardModel(
    connected(),
    details({ primary: adapter({ linkSpeedBps: null, ipv4: null, ipv6: null, gateway: null, dns: [], wifi: wifiDetails({ standard: null }) }) }),
    NONE_OBSERVED
  );
  assert.deepEqual(labels(model), ['Band / ch', 'Adapter']);
  for (const row of model.rows) assert.ok(row.value && !/null|undefined|NaN/.test(row.value), row.label);
});

test('card model: connected ethernet shows its own rows, no signal bars and an Online chip', () => {
  const model = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter(), wifi: 'absent', ethernet: 'connected' }), NONE_OBSERVED);
  assert.equal(model.kind, 'ethernet');
  assert.equal(model.title, 'Ethernet');
  assert.equal(model.subtitle, 'Connected');
  assert.equal(model.signalBars, null);
  assert.deepEqual(model.chip, { tone: 'ok', text: 'Online', shield: false });
  assert.deepEqual(model.rows, [
    { label: 'Link speed', value: '1 Gbps' },
    { label: 'IPv4', value: '192.168.1.23/24' },
    { label: 'Gateway', value: '192.168.1.1' },
    { label: 'DNS', value: '1.1.1.1, 8.8.8.8' },
    { label: 'Adapter', value: 'Realtek PCIe GbE' }
  ]);
});

test('card model: cellular and other adapters use the generic rows', () => {
  const cellular = networkCardModel(connected('cellular'), details({ primary: adapter({ kind: 'cellular', name: 'Cellular', description: 'Fibocom L850-GL', linkSpeedBps: 150_000_000, ipv6: null, wifi: null }), wifi: 'absent' }), NONE_OBSERVED);
  assert.equal(cellular.kind, 'cellular');
  assert.equal(cellular.title, 'Cellular');
  assert.equal(cellular.signalBars, null);
  assert.deepEqual(labels(cellular), ['Link speed', 'IPv4', 'Gateway', 'DNS', 'Adapter']);
  const other = networkCardModel(connected('other'), details({ primary: adapter({ kind: 'other', name: 'Ethernet 3', description: 'RNDIS Gadget', wifi: null }) }), NONE_OBSERVED);
  assert.equal(other.kind, 'other');
  assert.equal(other.title, 'Ethernet 3');
  assert.equal(rowMap(other).Adapter, 'RNDIS Gadget');
});

test('card model: limited connectivity changes the subtitle and chip', () => {
  const local = networkCardModel(connected(), details({ connectivity: 'local' }), NONE_OBSERVED);
  assert.equal(local.subtitle, 'Connected, no internet');
  assert.deepEqual(local.chip, { tone: 'warn', text: 'No internet', shield: false });
  const none = networkCardModel(connected('ethernet'), details({ connectivity: 'none', primary: ethernetAdapter() }), NONE_OBSERVED);
  assert.equal(none.subtitle, 'Connected, no internet');
  assert.equal(none.chip.text, 'No internet');
  const constrained = networkCardModel(connected(), details({ connectivity: 'constrained' }), NONE_OBSERVED);
  assert.equal(constrained.subtitle, 'Connected, limited internet');
  assert.notEqual(constrained.chip?.text, 'No internet');
  const unknownLevel = networkCardModel(connected(), details({ connectivity: 'unknown' }), NONE_OBSERVED);
  assert.equal(unknownLevel.subtitle, 'Connected');
});

test('card model: chip priority is no internet, then metered, then security, then online', () => {
  const secured = details();
  assert.equal(networkCardModel(connected(), { ...secured, connectivity: 'local', metered: true }, NONE_OBSERVED).chip.text, 'No internet');
  assert.deepEqual(networkCardModel(connected(), { ...secured, metered: true }, NONE_OBSERVED).chip, { tone: 'warn', text: 'Metered', shield: false });
  assert.deepEqual(networkCardModel(connected(), secured, NONE_OBSERVED).chip, { tone: 'neutral', text: 'WPA3', shield: true });
  const openWifi = details({ primary: adapter({ wifi: wifiDetails({ security: null }) }) });
  assert.deepEqual(networkCardModel(connected(), openWifi, NONE_OBSERVED).chip, { tone: 'ok', text: 'Online', shield: false });
  assert.equal(networkCardModel(connected(), { ...openWifi, metered: false }, NONE_OBSERVED).chip.text, 'Online', 'metered false is not metered');
  assert.equal(networkCardModel(connected(), { ...openWifi, metered: null }, NONE_OBSERVED).chip.text, 'Online', 'unknown cost is not metered');
});

test('card model: the observed connected duration is appended to the subtitle only when the renderer saw the transition', () => {
  assert.equal(networkCardModel(connected(), details(), observed({ connectedForMs: 26 * 60_000 })).subtitle, 'Connected · 26 m');
  assert.equal(networkCardModel(connected(), details({ connectivity: 'local' }), observed({ connectedForMs: 134 * 60_000 })).subtitle, 'Connected, no internet · 2 h 14 m');
  assert.equal(networkCardModel(connected(), details(), NONE_OBSERVED).subtitle, 'Connected');
});

test('card model: offline names the last network, how long ago, and both transports', () => {
  const off = details({ connectivity: 'none', primary: null, wifi: 'disconnected', ethernet: 'absent' });
  const model = networkCardModel(offline, off, observed({ lastName: 'Home-5G', disconnectedForMs: 26 * 60_000 }));
  assert.equal(model.kind, 'offline');
  assert.equal(model.title, 'Offline');
  assert.equal(model.subtitle, 'No connection');
  assert.equal(model.chip, null);
  assert.equal(model.signalBars, null);
  assert.deepEqual(model.rows, [
    { label: 'Last network', value: 'Home-5G' },
    { label: 'Disconnected', value: '26 m ago' },
    { label: 'Wi-Fi', value: 'Not connected' },
    { label: 'Ethernet', value: 'No adapter' }
  ]);
});

test('card model: offline presence words and omitted unobserved rows', () => {
  const word = (presence) => rowMap(networkCardModel(offline, details({ primary: null, wifi: presence, ethernet: presence }), NONE_OBSERVED));
  assert.deepEqual(word('connected'), { 'Wi-Fi': 'Connected', Ethernet: 'Connected' });
  assert.deepEqual(word('disconnected'), { 'Wi-Fi': 'Not connected', Ethernet: 'Not connected' });
  assert.deepEqual(word('absent'), { 'Wi-Fi': 'No adapter', Ethernet: 'No adapter' });
  const noLast = networkCardModel(offline, details({ primary: null, wifi: 'absent', ethernet: 'absent' }), observed({ disconnectedForMs: 5 * 60_000 }));
  assert.deepEqual(labels(noLast), ['Disconnected', 'Wi-Fi', 'Ethernet']);
});

test('card model: offline without details still shows what the renderer observed but no transport rows', () => {
  const model = networkCardModel(offline, null, observed({ lastName: 'Office LAN', disconnectedForMs: 2 * 3_600_000 }));
  assert.equal(model.title, 'Offline');
  assert.equal(model.subtitle, 'No connection');
  assert.deepEqual(model.rows, [{ label: 'Last network', value: 'Office LAN' }, { label: 'Disconnected', value: '2 h ago' }]);
  assert.deepEqual(networkCardModel(offline, null, NONE_OBSERVED).rows, []);
});

test('card model: unknown state is a header, plus rows only when details name a primary adapter', () => {
  const bare = networkCardModel(unknown, null, NONE_OBSERVED);
  assert.equal(bare.kind, 'unknown');
  assert.equal(bare.title, 'Network');
  assert.equal(bare.subtitle, 'Status unknown');
  assert.deepEqual(bare.rows, []);
  assert.equal(bare.chip, null);
  const noPrimary = networkCardModel(unknown, details({ primary: null, wifi: 'disconnected' }), NONE_OBSERVED);
  assert.deepEqual(noPrimary.rows, []);
  const withPrimary = networkCardModel(unknown, details({ primary: ethernetAdapter() }), NONE_OBSERVED);
  assert.equal(withPrimary.subtitle, 'Status unknown');
  assert.ok(labels(withPrimary).includes('Adapter'));
});

test('card model: missing details (not loaded or failed) is header only, titled from the feed kind', () => {
  const titles = { wifi: 'Wi-Fi', ethernet: 'Ethernet', cellular: 'Cellular', other: 'Network' };
  for (const [kind, title] of Object.entries(titles)) {
    const model = networkCardModel(connected(kind), null, NONE_OBSERVED);
    assert.equal(model.title, title, kind);
    assert.equal(model.subtitle, 'Connected', kind);
    assert.deepEqual(model.rows, [], kind);
    assert.equal(model.chip, null, kind);
  }
  assert.equal(networkCardModel({ state: 'connected', kind: null }, null, NONE_OBSERVED).title, 'Network');
});

test('card model: a header-only card never shows signal bars and never carries the observed duration', () => {
  const seen = observed({ connectedForMs: 26 * 60_000 });
  for (const model of [
    networkCardModel(connected(), null, seen),
    networkCardModel(connected(), details({ primary: null }), seen),
    networkCardModel(connected('ethernet'), null, seen)
  ]) {
    assert.equal(model.signalBars, null);
    assert.equal(model.subtitle, 'Connected');
    assert.ok(!model.subtitle.includes('·'));
    assert.deepEqual(model.rows, []);
    assert.equal(model.chip, null);
  }
  assert.equal(networkCardModel(connected(), details(), seen).subtitle, 'Connected · 26 m', 'with details the duration is kept');
});

test('card model: details without a primary adapter while the feed says connected stay header only', () => {
  const model = networkCardModel(connected(), details({ primary: null }), NONE_OBSERVED);
  assert.equal(model.title, 'Wi-Fi');
  assert.equal(model.subtitle, 'Connected');
  assert.deepEqual(model.rows, []);
});

test('card model never leaks "undefined", "null" or "NaN" into any text', () => {
  const samples = [
    networkCardModel(connected(), details(), observed({ connectedForMs: 5000 })),
    networkCardModel(connected(), details({ primary: adapter({ linkSpeedBps: null, wifi: wifiDetails({ ssid: null, band: null, channel: null }) }) }), NONE_OBSERVED),
    networkCardModel(offline, details({ primary: null }), observed({ lastName: null, disconnectedForMs: 0 })),
    networkCardModel(unknown, null, NONE_OBSERVED)
  ];
  for (const model of samples) {
    const text = [model.title, model.subtitle, model.chip?.text ?? '', ...model.rows.flatMap((row) => [row.label, row.value])].join('|');
    assert.ok(!/undefined|null|NaN/.test(text), text);
  }
});

// ---- Rust-acceptable model: limits, control characters, code points ----
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/u;
const points = (text) => Array.from(text).length;
/** Mirrors `ShowNetworkCardRequest::validate` in src-tauri/src/network_card/model.rs. */
function assertAcceptable(model, context = '') {
  const where = `${context} ${JSON.stringify(model).slice(0, 160)}`;
  const text = (value, max, name, required) => {
    assert.equal(typeof value, 'string', `${name} is a string ${where}`);
    assert.ok(points(value) <= max, `${name} has ${points(value)} > ${max} code points ${where}`);
    assert.ok(!CONTROL.test(value), `${name} contains a control character ${where}`);
    assert.ok(value.isWellFormed(), `${name} has a lone surrogate ${where}`);
    if (required) assert.ok(value.length > 0, `${name} is empty ${where}`);
  };
  assert.ok(['wifi', 'ethernet', 'cellular', 'other', 'offline', 'unknown'].includes(model.kind), where);
  assert.ok(model.signalBars === null || [1, 2, 3, 4].includes(model.signalBars), where);
  text(model.title, NETWORK_CARD_LIMITS.title, 'title', true);
  text(model.subtitle, NETWORK_CARD_LIMITS.subtitle, 'subtitle', false);
  if (model.chip !== null) {
    assert.ok(['ok', 'warn', 'neutral'].includes(model.chip.tone), where);
    text(model.chip.text, NETWORK_CARD_LIMITS.chip, 'chip text', true);
  }
  assert.ok(model.rows.length <= NETWORK_CARD_LIMITS.rows, `rows ${model.rows.length} ${where}`);
  for (const row of model.rows) {
    text(row.label, NETWORK_CARD_LIMITS.label, 'row label', true);
    text(row.value, NETWORK_CARD_LIMITS.value, 'row value', true);
  }
}

test('NETWORK_CARD_LIMITS equals the Rust limits (network_card_model.rs pins the same numbers)', () => {
  assert.deepEqual({ ...NETWORK_CARD_LIMITS }, { rows: 8, title: 96, subtitle: 96, chip: 32, label: 32, value: 128 });
});

test('model limits: 256-char adapter name and description are cut with an ellipsis inside the limits', () => {
  const long = (letter) => letter.repeat(256);
  const eth = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ name: long('N'), description: long('D') }) }), NONE_OBSERVED);
  assertAcceptable(eth, 'ethernet');
  assert.equal(points(eth.title), 96);
  assert.ok(eth.title.endsWith('…') && eth.title.startsWith('N'.repeat(95)));
  assert.equal(points(rowMap(eth).Adapter), 128);
  assert.ok(rowMap(eth).Adapter.endsWith('…'));
  const wifi = networkCardModel(connected(), details({ primary: adapter({ name: long('A'), description: long('B'), wifi: wifiDetails({ ssid: null }) }) }), NONE_OBSERVED);
  assertAcceptable(wifi, 'wifi, no ssid');
  assert.equal(points(wifi.title), 96);
});

test('model limits: text at exactly the limit is untouched (no ellipsis)', () => {
  const exact = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ name: 'n'.repeat(96), description: 'd'.repeat(128) }) }), NONE_OBSERVED);
  assert.equal(exact.title, 'n'.repeat(96));
  assert.equal(rowMap(exact).Adapter, 'd'.repeat(128));
});

test('model limits: four full-length IPv6 DNS servers are cut to the value limit', () => {
  const v6 = ['2001:0db8:85a3:0000:0000:8a2e:0370:7334', '2001:0db8:85a3:0000:0000:8a2e:0370:7335', '2001:0db8:85a3:0000:0000:8a2e:0370:7336', '2001:0db8:85a3:0000:0000:8a2e:0370:7337'];
  const model = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ dns: v6 }) }), NONE_OBSERVED);
  assertAcceptable(model, 'dns');
  const dns = rowMap(model).DNS;
  assert.equal(points(dns), 128);
  assert.ok(dns.endsWith('…'));
  assert.ok(dns.startsWith(v6[0]), 'the first server stays whole');
});

test('model limits: control characters in the SSID are replaced by a space, never passed on', () => {
  const model = networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ ssid: 'Ho\nme\t5G\u0007' }) }) }), NONE_OBSERVED);
  assertAcceptable(model, 'ssid');
  assert.ok(model.title.startsWith('Ho me 5G'), model.title);
  for (const bad of ['\u0000', '\u001b[31m', '\u007f', '\u0085', '\u009f', '\r\n']) {
    const m = networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ ssid: `a${bad}b` }) }) }), NONE_OBSERVED);
    assertAcceptable(m, JSON.stringify(bad));
    assert.ok(m.title.startsWith('a') && m.title.includes('b'));
  }
});

test('model limits: a whitespace/control-only SSID falls back to the adapter name so the title is never empty', () => {
  const model = networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ ssid: '\n\t\u0007' }) }) }), NONE_OBSERVED);
  assertAcceptable(model, 'blank ssid');
  assert.equal(model.title, 'Wi-Fi');
});

test('model limits: control characters and length in every adapter field and in the observed last network', () => {
  const dirty = (field) => `x\n${field}\u0007\t`;
  const wifi = networkCardModel(connected(), details({
    primary: adapter({ name: dirty('name'), description: dirty('desc'), ipv4: dirty('v4'), ipv6: dirty('v6'), gateway: dirty('gw'), dns: [dirty('d1'), dirty('d2')],
      wifi: wifiDetails({ standard: dirty('std'), security: dirty('sec'), band: '5 GHz' }) })
  }), NONE_OBSERVED);
  assertAcceptable(wifi, 'dirty adapter');
  const off = networkCardModel(offline, details({ primary: null, wifi: 'disconnected', ethernet: 'absent' }), observed({ lastName: `Ca\nfé\u0007${'z'.repeat(300)}`, disconnectedForMs: 60_000 }));
  assertAcceptable(off, 'dirty last network');
  assert.equal(points(rowMap(off)['Last network']), 128);
  assert.ok(rowMap(off)['Last network'].startsWith('Ca fé'));
});

test('model limits: long security text keeps the chip within 32 code points', () => {
  const model = networkCardModel(connected(), details({ primary: adapter({ wifi: wifiDetails({ security: 'WPA3-Enterprise-'.repeat(8) }) }) }), NONE_OBSERVED);
  assertAcceptable(model, 'chip');
  assert.equal(points(model.chip.text), 32);
  assert.ok(model.chip.text.endsWith('…'));
});

test('model limits count code points: astral characters are never split and the limits are met in code points, not UTF-16 units', () => {
  const emoji = '😀';
  const model = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ name: emoji.repeat(300), description: emoji.repeat(300) }) }), NONE_OBSERVED);
  assertAcceptable(model, 'emoji');
  assert.equal(points(model.title), 96);
  assert.equal(points(rowMap(model).Adapter), 128);
  const exact = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ name: emoji.repeat(96) }) }), NONE_OBSERVED);
  assert.equal(exact.title, emoji.repeat(96), '96 astral characters are exactly at the limit, so untouched');
});

test('model limits: an empty value after cleaning drops the row instead of sending an empty string Rust rejects', () => {
  const model = networkCardModel(connected('ethernet'), details({ primary: ethernetAdapter({ gateway: '', ipv4: '', description: '' }) }), NONE_OBSERVED);
  assertAcceptable(model, 'empty values');
  assert.ok(!labels(model).includes('Gateway') && !labels(model).includes('IPv4') && !labels(model).includes('Adapter'));
});

test('model limits: every model the card can show is acceptable, at most 8 rows', () => {
  const states = [
    [connected(), details()],
    [connected('ethernet'), details({ primary: ethernetAdapter() })],
    [connected('cellular'), details({ primary: adapter({ kind: 'cellular', name: 'Cellular', wifi: null }) })],
    [connected('other'), details({ primary: adapter({ kind: 'other', wifi: null }) })],
    [connected(), null],
    [offline, details({ primary: null })],
    [offline, null],
    [unknown, null],
    [unknown, details({ primary: ethernetAdapter() })]
  ];
  for (const [network, info] of states) {
    for (const seen of [NONE_OBSERVED, observed({ connectedForMs: 10 ** 12, disconnectedForMs: 10 ** 12, lastName: 'Home' })]) {
      assertAcceptable(networkCardModel(network, info, seen), `${network.state}/${network.kind}`);
    }
  }
});
