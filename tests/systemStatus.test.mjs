// PRD-34 top-bar status widgets: pure formatters and payload parsing (RED until src/features/top-bar/systemStatus.ts exists).
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  batteryAriaLabel,
  batteryLevel,
  batteryText,
  cpuAriaLabel,
  cpuText,
  diskAriaLabel,
  diskText,
  memoryAriaLabel,
  memoryText,
  networkAriaLabel,
  parseSystemStatus
} from '../dist-tests/features/top-bar/systemStatus.js';

const battery = (over = {}) => ({ percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null, ...over });
const status = (over = {}) => ({
  battery: battery(),
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 },
  ...over
});

test('batteryLevel buckets at 10/20/60/90 with inclusive upper edges', () => {
  const at = (percent) => batteryLevel(battery({ percent }));
  assert.equal(at(0), 'critical');
  assert.equal(at(10), 'critical');
  assert.equal(at(11), 'low');
  assert.equal(at(20), 'low');
  assert.equal(at(21), 'medium');
  assert.equal(at(60), 'medium');
  assert.equal(at(61), 'high');
  assert.equal(at(89), 'high');
  assert.equal(at(90), 'full');
  assert.equal(at(100), 'full');
});

test('batteryText is the bare rounded percent', () => {
  assert.equal(batteryText(battery({ percent: 80 })), '80%');
  assert.equal(batteryText(battery({ percent: 0 })), '0%');
  assert.equal(batteryText(battery({ percent: 100 })), '100%');
});

test('batteryAriaLabel names the percent and every state that is true', () => {
  assert.match(batteryAriaLabel(battery()), /^Battery 80%/);
  assert.doesNotMatch(batteryAriaLabel(battery()), /charging|plugged|saver|remaining/i);
  assert.match(batteryAriaLabel(battery({ charging: true, onAc: true })), /charging/i);
  assert.match(batteryAriaLabel(battery({ onAc: true })), /plugged in/i);
  assert.doesNotMatch(batteryAriaLabel(battery({ onAc: true })), /charging/i);
  assert.match(batteryAriaLabel(battery({ saver: true })), /battery saver on/i);
});

test('batteryAriaLabel reports time remaining in hours and minutes only when known and discharging', () => {
  assert.match(batteryAriaLabel(battery({ minutesRemaining: 90 })), /1 hour 30 minutes remaining/);
  assert.match(batteryAriaLabel(battery({ minutesRemaining: 45 })), /45 minutes remaining/);
  assert.match(batteryAriaLabel(battery({ minutesRemaining: 120 })), /2 hours remaining/);
  assert.match(batteryAriaLabel(battery({ minutesRemaining: 1 })), /1 minute remaining/);
  assert.doesNotMatch(batteryAriaLabel(battery({ minutesRemaining: null })), /remaining/);
  assert.doesNotMatch(batteryAriaLabel(battery({ charging: true, onAc: true, minutesRemaining: 90 })), /remaining/, 'no discharge estimate while charging');
});

test('cpu and memory text and labels', () => {
  assert.equal(cpuText(12), 'CPU 12%');
  assert.equal(cpuText(0), 'CPU 0%');
  assert.equal(cpuText(100), 'CPU 100%');
  assert.equal(memoryText(63), 'RAM 63%');
  assert.equal(cpuAriaLabel(12), 'CPU usage 12 percent');
  assert.equal(memoryAriaLabel(63), 'Memory usage 63 percent');
});

test('disk text drops the trailing backslash and states free space', () => {
  const disk = { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 };
  assert.equal(diskText(disk), 'C: 41% free');
  assert.equal(diskText({ ...disk, root: 'D:\\', freePercent: 0 }), 'D: 0% free');
  const label = diskAriaLabel(disk);
  assert.match(label, /^Disk C:/);
  assert.match(label, /41 percent free/);
  assert.match(label, /120 GB free/);
  assert.match(diskAriaLabel({ ...disk, freeBytes: 536870912 }), /MB free|0\.5 GB free/);
  assert.match(diskAriaLabel({ ...disk, freeBytes: 2 * 1024 ** 4 }), /(2 TB|2048 GB) free/);
});

test('networkAriaLabel covers every state and kind', () => {
  assert.equal(networkAriaLabel({ state: 'offline', kind: null }), 'Network offline');
  assert.equal(networkAriaLabel({ state: 'unknown', kind: null }), 'Network status unknown');
  assert.equal(networkAriaLabel({ state: 'connected', kind: 'wifi' }), 'Network connected, Wi-Fi');
  assert.equal(networkAriaLabel({ state: 'connected', kind: 'ethernet' }), 'Network connected, Ethernet');
  assert.equal(networkAriaLabel({ state: 'connected', kind: 'cellular' }), 'Network connected, cellular');
  assert.equal(networkAriaLabel({ state: 'connected', kind: 'other' }), 'Network connected');
  assert.equal(networkAriaLabel({ state: 'connected', kind: null }), 'Network connected');
});

test('parseSystemStatus accepts the Rust wire shape, including explicit nulls', () => {
  assert.deepEqual(parseSystemStatus(status()), status());
  const bare = status({ battery: null, cpuPercent: null, disk: null, network: { state: 'offline', kind: null } });
  assert.deepEqual(parseSystemStatus(bare), bare);
});

test('parseSystemStatus rejects malformed payloads as null instead of throwing or rendering NaN', () => {
  const bad = [
    undefined, null, 0, 'x', [], {},
    status({ memoryPercent: 101 }),
    status({ memoryPercent: -1 }),
    status({ memoryPercent: Number.NaN }),
    status({ memoryPercent: '63' }),
    status({ cpuPercent: 101 }),
    status({ cpuPercent: 1.5 }),
    status({ network: { state: 'online', kind: null } }),
    status({ network: { state: 'connected', kind: 'satellite' } }),
    status({ network: null }),
    status({ battery: { ...battery(), percent: 255 } }),
    status({ battery: { ...battery(), charging: 'yes' } }),
    status({ battery: 5 }),
    status({ disk: { root: 'C:\\', freePercent: 120, freeBytes: 1 } }),
    status({ disk: { root: 7, freePercent: 1, freeBytes: 1 } }),
    status({ disk: { root: 'C:\\', freePercent: 1, freeBytes: -5 } })
  ];
  for (const payload of bad) assert.equal(parseSystemStatus(payload), null, JSON.stringify(payload));
});
