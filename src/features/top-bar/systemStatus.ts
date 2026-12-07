// Pure helpers for the top-bar status widgets (PRD-34): strict parsing of the `system-status` feed payload and the
// text / accessible-label formatters the widgets render. No DOM, no feed access: the widgets own those.
import { IPC_COMMANDS } from '../../ipc/commands.js';
import { invoke } from '../../ipc/invoke.js';
import type {
  AdapterDetails,
  AdapterPresence,
  Battery,
  Disk,
  Network,
  NetworkConnectivity,
  NetworkDetails,
  NetworkKind,
  NetworkState,
  SystemStatus,
  WifiBand,
  WifiDetails
} from '../../ipc/bindings.js';

export type {
  AdapterDetails,
  AdapterPresence,
  Battery,
  Disk,
  Network,
  NetworkConnectivity,
  NetworkDetails,
  NetworkKind,
  NetworkState,
  SystemStatus,
  WifiBand,
  WifiDetails
};

export type BatteryLevel = 'critical' | 'low' | 'medium' | 'high' | 'full';

const NETWORK_STATES: readonly string[] = ['connected', 'offline', 'unknown'];
const NETWORK_KINDS: readonly string[] = ['ethernet', 'wifi', 'cellular', 'other'];

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const isPercent = (value: unknown): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= 100;

function parseBattery(value: unknown): Battery | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { percent, charging, onAc, saver, minutesRemaining } = value;
  if (!isPercent(percent)) return undefined;
  if (typeof charging !== 'boolean' || typeof onAc !== 'boolean' || typeof saver !== 'boolean') return undefined;
  if (minutesRemaining !== null && !(typeof minutesRemaining === 'number' && Number.isInteger(minutesRemaining) && minutesRemaining >= 0)) {
    return undefined;
  }
  return { percent, charging, onAc, saver, minutesRemaining: minutesRemaining as number | null };
}

function parseNetwork(value: unknown): Network | undefined {
  if (!isRecord(value)) return undefined;
  const { state, kind } = value;
  if (typeof state !== 'string' || !NETWORK_STATES.includes(state)) return undefined;
  if (kind !== null && !(typeof kind === 'string' && NETWORK_KINDS.includes(kind))) return undefined;
  return { state: state as NetworkState, kind: kind as NetworkKind | null };
}

function parseDisk(value: unknown): Disk | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { root, freePercent, freeBytes } = value;
  if (typeof root !== 'string' || !isPercent(freePercent)) return undefined;
  if (typeof freeBytes !== 'number' || !Number.isFinite(freeBytes) || freeBytes < 0) return undefined;
  return { root, freePercent, freeBytes };
}

/** The feed payload as a `SystemStatus`, or null when any field is missing, out of range or mistyped. */
export function parseSystemStatus(value: unknown): SystemStatus | null {
  if (!isRecord(value)) return null;
  const battery = parseBattery(value.battery);
  const network = parseNetwork(value.network);
  const disk = parseDisk(value.disk);
  const { cpuPercent, memoryPercent } = value;
  if (battery === undefined || network === undefined || disk === undefined) return null;
  if (cpuPercent !== null && !isPercent(cpuPercent)) return null;
  if (!isPercent(memoryPercent)) return null;
  return { battery, network, cpuPercent: cpuPercent as number | null, memoryPercent, disk };
}

export function batteryLevel(battery: Battery): BatteryLevel {
  const { percent } = battery;
  if (percent <= 10) return 'critical';
  if (percent <= 20) return 'low';
  if (percent <= 60) return 'medium';
  if (percent < 90) return 'high';
  return 'full';
}

export const batteryText = (battery: Battery): string => `${battery.percent}%`;

const plural = (count: number, unit: string): string => `${count} ${unit}${count === 1 ? '' : 's'}`;

function remainingText(minutes: number): string {
  if (minutes < 1) return 'less than a minute remaining';
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  const parts = [hours > 0 ? plural(hours, 'hour') : '', rest > 0 ? plural(rest, 'minute') : ''].filter(Boolean);
  return `${parts.join(' ')} remaining`;
}

export function batteryAriaLabel(battery: Battery): string {
  const parts = [`Battery ${battery.percent}%`];
  if (battery.charging) parts.push('charging');
  else if (battery.onAc) parts.push('plugged in');
  if (battery.saver) parts.push('battery saver on');
  // A discharge estimate means nothing while on AC power.
  if (battery.minutesRemaining !== null && !battery.charging && !battery.onAc) parts.push(remainingText(battery.minutesRemaining));
  return parts.join(', ');
}

export const cpuText = (percent: number): string => `CPU ${percent}%`;
export const memoryText = (percent: number): string => `RAM ${percent}%`;
export const cpuAriaLabel = (percent: number): string => `CPU usage ${percent} percent`;
export const memoryAriaLabel = (percent: number): string => `Memory usage ${percent} percent`;

const driveName = (disk: Disk): string => disk.root.replace(/\\+$/, '');

export const diskText = (disk: Disk): string => `${driveName(disk)} ${disk.freePercent}% free`;

function sizeText(bytes: number): string {
  const GB = 1024 ** 3;
  const TB = 1024 ** 4;
  const MB = 1024 ** 2;
  const trim = (value: number): string => String(Number(value.toFixed(1)));
  if (bytes >= TB) return `${trim(bytes / TB)} TB`;
  if (bytes >= GB) return `${trim(bytes / GB)} GB`;
  return `${trim(bytes / MB)} MB`;
}

export const diskAriaLabel = (disk: Disk): string =>
  `Disk ${driveName(disk)}, ${disk.freePercent} percent free, ${sizeText(disk.freeBytes)} free`;

export function networkAriaLabel(network: Network): string {
  if (network.state === 'offline') return 'Network offline';
  if (network.state === 'unknown') return 'Network status unknown';
  switch (network.kind) {
    case 'wifi':
      return 'Network connected, Wi-Fi';
    case 'ethernet':
      return 'Network connected, Ethernet';
    case 'cellular':
      return 'Network connected, cellular';
    default:
      return 'Network connected';
  }
}

// ---- Network hover card ("Spec sheet") -------------------------------------------------------------------------

/** On-demand `get_network_details` read; the caller parses the result with `parseNetworkDetails`. */
export function fetchNetworkDetails(): Promise<unknown> {
  return invoke(IPC_COMMANDS.getNetworkDetails, {});
}

const CONNECTIVITIES: readonly string[] = ['internet', 'constrained', 'local', 'none', 'unknown'];
const PRESENCES: readonly string[] = ['connected', 'disconnected', 'absent'];
const WIFI_BANDS: readonly string[] = ['2.4 GHz', '5 GHz', '6 GHz'];
const MAX_DNS = 4;

const isNonNegativeInteger = (value: unknown): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= 0;
const isStringOrNull = (value: unknown): value is string | null => value === null || typeof value === 'string';

function parseWifiDetails(value: unknown): WifiDetails | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { ssid, signalQuality, band, channel, standard, security } = value;
  if (!isStringOrNull(ssid) || !isStringOrNull(standard) || !isStringOrNull(security)) return undefined;
  if (signalQuality !== null && !isPercent(signalQuality)) return undefined;
  if (band !== null && !(typeof band === 'string' && WIFI_BANDS.includes(band))) return undefined;
  if (channel !== null && !isNonNegativeInteger(channel)) return undefined;
  return { ssid, signalQuality, band: band as WifiBand | null, channel, standard, security };
}

function parseAdapterDetails(value: unknown): AdapterDetails | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { kind, name, description, linkSpeedBps, ipv4, ipv6, gateway, dns, wifi } = value;
  if (typeof kind !== 'string' || !NETWORK_KINDS.includes(kind)) return undefined;
  if (typeof name !== 'string' || typeof description !== 'string') return undefined;
  if (linkSpeedBps !== null && !isNonNegativeInteger(linkSpeedBps)) return undefined;
  if (!isStringOrNull(ipv4) || !isStringOrNull(ipv6) || !isStringOrNull(gateway)) return undefined;
  if (!Array.isArray(dns) || dns.length > MAX_DNS || !dns.every((entry) => typeof entry === 'string')) return undefined;
  const wifiDetails = parseWifiDetails(wifi);
  if (wifiDetails === undefined) return undefined;
  return {
    kind: kind as NetworkKind,
    name,
    description,
    linkSpeedBps,
    ipv4,
    ipv6,
    gateway,
    dns: [...(dns as string[])],
    wifi: wifiDetails
  };
}

/** The `get_network_details` payload, or null when any known field is missing or mistyped. Unknown keys are dropped. */
export function parseNetworkDetails(value: unknown): NetworkDetails | null {
  if (!isRecord(value)) return null;
  const { connectivity, metered, primary, wifi, ethernet } = value;
  if (typeof connectivity !== 'string' || !CONNECTIVITIES.includes(connectivity)) return null;
  if (metered !== null && typeof metered !== 'boolean') return null;
  if (typeof wifi !== 'string' || !PRESENCES.includes(wifi)) return null;
  if (typeof ethernet !== 'string' || !PRESENCES.includes(ethernet)) return null;
  const adapter = parseAdapterDetails(primary);
  if (adapter === undefined) return null;
  return {
    connectivity: connectivity as NetworkConnectivity,
    metered,
    primary: adapter,
    wifi: wifi as AdapterPresence,
    ethernet: ethernet as AdapterPresence
  };
}

/** "1.2 Gbps", "866 Mbps", "56 Kbps"; empty for a missing or non-positive speed. */
export function linkSpeedText(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return '';
  const mbps = Math.round(bps / 1e6);
  if (bps >= 1e9 || mbps >= 1000) return `${Number((bps / 1e9).toFixed(1))} Gbps`;
  if (bps >= 1e6) return `${mbps} Mbps`;
  if (bps >= 1e3) return `${Math.round(bps / 1e3)} Kbps`;
  return `${Math.round(bps)} bps`;
}

/** "< 1 m", "26 m", "2 h 14 m", "3 d 6 h"; zero units are dropped. */
export function durationText(ms: number): string {
  if (!Number.isFinite(ms) || ms < 60_000) return '< 1 m';
  const totalMinutes = Math.floor(ms / 60_000);
  if (totalMinutes < 60) return `${totalMinutes} m`;
  const totalHours = Math.floor(totalMinutes / 60);
  if (totalHours < 24) {
    const minutes = totalMinutes % 60;
    return minutes > 0 ? `${totalHours} h ${minutes} m` : `${totalHours} h`;
  }
  const days = Math.floor(totalHours / 24);
  const hours = totalHours % 24;
  return hours > 0 ? `${days} d ${hours} h` : `${days} d`;
}

/** What the renderer itself saw happen to the network this session; the backend never reports durations. */
export type ObservedNetwork = {
  connectedForMs: number | null;
  disconnectedForMs: number | null;
  lastName: string | null;
};

export type NetworkCardModel = {
  kind: 'wifi' | 'ethernet' | 'cellular' | 'other' | 'offline' | 'unknown';
  /** Wifi only: lit bars 1-4 (unknown quality shows the full glyph). */
  signalBars: 1 | 2 | 3 | 4 | null;
  title: string;
  subtitle: string;
  chip: { tone: 'ok' | 'warn' | 'neutral'; text: string; shield: boolean } | null;
  rows: Array<{ label: string; value: string }>;
};

/** The limits the native card window enforces (`src-tauri/src/network_card/model.rs`). */
export const NETWORK_CARD_LIMITS = { rows: 8, title: 96, subtitle: 96, chip: 32, label: 32, value: 128 } as const;

const CONTROL_CHARS = /[\u0000-\u001f\u007f-\u009f]/g;
const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g;

/** Control characters become one space, lone surrogates U+FFFD; over-limit text is cut to limit-1 code points plus an ellipsis. */
function clean(text: string, limit: number): string {
  const points = Array.from(text.replace(CONTROL_CHARS, ' ').replace(LONE_SURROGATE, '�').trim());
  return points.length <= limit ? points.join('') : `${points.slice(0, limit - 1).join('')}…`;
}

const KIND_TITLES: Record<NetworkKind, string> = {
  wifi: 'Wi-Fi',
  ethernet: 'Ethernet',
  cellular: 'Cellular',
  other: 'Network'
};

const PRESENCE_WORDS: Record<AdapterPresence, string> = {
  connected: 'Connected',
  disconnected: 'Not connected',
  absent: 'No adapter'
};

function signalBarsFor(quality: number | null): 1 | 2 | 3 | 4 {
  if (quality === null) return 4;
  if (quality >= 75) return 4;
  if (quality >= 50) return 3;
  if (quality >= 25) return 2;
  return 1;
}

function adapterRows(adapter: AdapterDetails): Array<{ label: string; value: string }> {
  const rows: Array<{ label: string; value: string }> = [];
  const add = (label: string, value: string | null | undefined): void => {
    const text = value ? clean(value, NETWORK_CARD_LIMITS.value) : '';
    if (text) rows.push({ label, value: text });
  };
  if (adapter.kind === 'wifi' && adapter.wifi) {
    add('Band / ch', [adapter.wifi.band, adapter.wifi.channel === null ? null : String(adapter.wifi.channel)].filter(Boolean).join(' · '));
    add('Standard', adapter.wifi.standard);
  }
  add('Link speed', adapter.linkSpeedBps === null ? null : linkSpeedText(adapter.linkSpeedBps));
  add('IPv4', adapter.ipv4);
  add('IPv6', adapter.ipv6);
  add('Gateway', adapter.gateway);
  add('DNS', adapter.dns.join(', '));
  add('Adapter', adapter.description);
  return rows.slice(0, NETWORK_CARD_LIMITS.rows);
}

function connectedSubtitle(details: NetworkDetails | null, observed: ObservedNetwork): string {
  let text = 'Connected';
  if (details?.connectivity === 'local' || details?.connectivity === 'none') text = 'Connected, no internet';
  else if (details?.connectivity === 'constrained') text = 'Connected, limited internet';
  return clean(observed.connectedForMs === null ? text : `${text} · ${durationText(observed.connectedForMs)}`, NETWORK_CARD_LIMITS.subtitle);
}

function connectedChip(details: NetworkDetails, adapter: AdapterDetails): NetworkCardModel['chip'] {
  if (details.connectivity === 'local' || details.connectivity === 'none') return { tone: 'warn', text: 'No internet', shield: false };
  if (details.metered === true) return { tone: 'warn', text: 'Metered', shield: false };
  const security = adapter.kind === 'wifi' && adapter.wifi?.security ? clean(adapter.wifi.security, NETWORK_CARD_LIMITS.chip) : '';
  if (security) return { tone: 'neutral', text: security, shield: true };
  return { tone: 'ok', text: 'Online', shield: false };
}

/** Everything the spec-sheet card renders, so the Svelte file stays thin. Never throws, never prints null/undefined. */
export function networkCardModel(network: Network, details: NetworkDetails | null, observed: ObservedNetwork): NetworkCardModel {
  if (network.state === 'offline') {
    const rows: NetworkCardModel['rows'] = [];
    const last = observed.lastName ? clean(observed.lastName, NETWORK_CARD_LIMITS.value) : '';
    if (last) rows.push({ label: 'Last network', value: last });
    if (observed.disconnectedForMs !== null) rows.push({ label: 'Disconnected', value: `${durationText(observed.disconnectedForMs)} ago` });
    if (details) {
      rows.push({ label: 'Wi-Fi', value: PRESENCE_WORDS[details.wifi] });
      rows.push({ label: 'Ethernet', value: PRESENCE_WORDS[details.ethernet] });
    }
    return { kind: 'offline', signalBars: null, title: 'Offline', subtitle: 'No connection', chip: null, rows };
  }
  if (network.state === 'unknown') {
    return {
      kind: 'unknown',
      signalBars: null,
      title: 'Network',
      subtitle: 'Status unknown',
      chip: null,
      rows: details?.primary ? adapterRows(details.primary) : []
    };
  }
  const primary = details?.primary ?? null;
  if (!details || !primary) {
    const kind: NetworkKind = network.kind ?? 'other';
    return {
      kind,
      signalBars: null,
      title: KIND_TITLES[kind],
      subtitle: 'Connected',
      chip: null,
      rows: []
    };
  }
  const wifi = primary.kind === 'wifi' ? primary.wifi : null;
  const title =
    [wifi?.ssid, primary.name]
      .map((candidate) => (candidate ? clean(candidate, NETWORK_CARD_LIMITS.title) : ''))
      .find(Boolean) ?? KIND_TITLES[primary.kind];
  return {
    kind: primary.kind,
    signalBars: primary.kind === 'wifi' ? signalBarsFor(wifi?.signalQuality ?? null) : null,
    title,
    subtitle: connectedSubtitle(details, observed),
    chip: connectedChip(details, primary),
    rows: adapterRows(primary)
  };
}
