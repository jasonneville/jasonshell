// Pure helpers for the top-bar status widgets (PRD-34): strict parsing of the `system-status` feed payload and the
// text / accessible-label formatters the widgets render. No DOM, no feed access: the widgets own those.
import type { Battery, Disk, Network, NetworkKind, NetworkState, SystemStatus } from '../../ipc/bindings.js';

export type { Battery, Disk, Network, NetworkKind, NetworkState, SystemStatus };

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
