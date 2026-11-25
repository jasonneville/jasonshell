import assert from 'node:assert/strict';
import test from 'node:test';
import * as sizeReport from '../scripts/release/sizeReport.mjs';

// Tier 3 item 5: exe size analysis without extra tools (no cargo-bloat): a PE section-table parser plus a deterministic
// report. The fixtures below build minimal but structurally valid PE32+ images in memory.
const MIB = 1024 * 1024;

function buildPe(sections, { machine = 0x8664, sizeOfImage = 0x2000000, magic = 0x20b } = {}) {
  const lfanew = 0x80;
  const optionalSize = magic === 0x20b ? 0xf0 : 0xe0;
  const tableStart = lfanew + 4 + 20 + optionalSize;
  const buffer = Buffer.alloc(tableStart + sections.length * 40 + 16);
  buffer.write('MZ', 0, 'latin1');
  buffer.writeUInt32LE(lfanew, 0x3c);
  buffer.write('PE\0\0', lfanew, 'latin1');
  buffer.writeUInt16LE(machine, lfanew + 4);
  buffer.writeUInt16LE(sections.length, lfanew + 6);
  buffer.writeUInt16LE(optionalSize, lfanew + 20);
  const optional = lfanew + 24;
  buffer.writeUInt16LE(magic, optional);
  buffer.writeUInt32LE(sizeOfImage, optional + 56);
  sections.forEach((section, index) => {
    const at = tableStart + index * 40;
    buffer.write(section.name, at, 'latin1');
    buffer.writeUInt32LE(section.virtualSize, at + 8);
    buffer.writeUInt32LE(0x1000 * (index + 1), at + 12);
    buffer.writeUInt32LE(section.rawSize, at + 16);
  });
  return buffer;
}

const SECTIONS = [
  { name: '.text', virtualSize: 9 * MIB, rawSize: 9 * MIB },
  { name: '.rdata', virtualSize: 3 * MIB, rawSize: 3 * MIB },
  { name: '.data', virtualSize: 400000, rawSize: 100000 },
  { name: '.pdata', virtualSize: 600000, rawSize: 600000 },
  { name: '.rsrc', virtualSize: 70000, rawSize: 70000 },
];

test('parsePeSections reads machine, image size and every section in table order', () => {
  const parsed = sizeReport.parsePeSections(buildPe(SECTIONS));
  assert.equal(parsed.machine, 'x64');
  assert.equal(parsed.sizeOfImage, 0x2000000);
  assert.deepEqual(parsed.sections.map((section) => section.name), ['.text', '.rdata', '.data', '.pdata', '.rsrc']);
  assert.deepEqual(parsed.sections[2], { name: '.data', virtualSize: 400000, rawSize: 100000 });
});

test('machine names: x64 and arm64; unknown machines are reported as hex, not guessed', () => {
  assert.equal(sizeReport.parsePeSections(buildPe([], { machine: 0xaa64 })).machine, 'arm64');
  assert.equal(sizeReport.parsePeSections(buildPe([], { machine: 0x1234 })).machine, '0x1234');
});

test('PE32 (32-bit optional header) is parsed too', () => {
  const parsed = sizeReport.parsePeSections(buildPe(SECTIONS.slice(0, 2), { magic: 0x10b, machine: 0x14c }));
  assert.equal(parsed.machine, 'x86');
  assert.equal(parsed.sections.length, 2);
});

test('malformed input is rejected with a typed error, never an out-of-range read', () => {
  const good = buildPe(SECTIONS);
  const cases = {
    empty: Buffer.alloc(0),
    tiny: Buffer.from('MZ'),
    'not MZ': Buffer.concat([Buffer.from('ZZ'), good.subarray(2)]),
    'bad PE signature': (() => { const copy = Buffer.from(good); copy.write('XX', 0x80, 'latin1'); return copy; })(),
    'lfanew beyond the file': (() => { const copy = Buffer.from(good); copy.writeUInt32LE(0xfffffff0, 0x3c); return copy; })(),
    'section table truncated': good.subarray(0, good.length - 60),
    'absurd section count': (() => { const copy = Buffer.from(good); copy.writeUInt16LE(5000, 0x80 + 6); return copy; })(),
    'unknown optional header magic': buildPe(SECTIONS, { magic: 0x999 }),
  };
  for (const [name, buffer] of Object.entries(cases)) {
    assert.throws(() => sizeReport.parsePeSections(buffer), (error) => error instanceof sizeReport.SizeReportError, name);
  }
});

test('formatBytes uses binary units with two decimals', () => {
  assert.equal(sizeReport.formatBytes(0), '0 B');
  assert.equal(sizeReport.formatBytes(1023), '1023 B');
  assert.equal(sizeReport.formatBytes(1536), '1.50 KiB');
  assert.equal(sizeReport.formatBytes(12 * MIB), '12.00 MiB');
  assert.equal(sizeReport.formatBytes(3 * 1024 * MIB), '3.00 GiB');
});

const exe = () => ({ name: 'jason-shell.exe', bytes: 13 * MIB, sections: sizeReport.parsePeSections(buildPe(SECTIONS)).sections });

test('buildSizeReport sorts sections by raw size (ties by name) and computes shares of raw bytes', () => {
  const report = sizeReport.buildSizeReport({ exe: exe(), installer: { name: 'JasonShell_0.1.0_x64-setup.exe', bytes: 6 * MIB } });
  assert.deepEqual(report.exe.sections.map((section) => section.name), ['.text', '.rdata', '.pdata', '.data', '.rsrc']);
  const total = SECTIONS.reduce((sum, section) => sum + section.rawSize, 0);
  assert.equal(report.exe.sections[0].share, Math.round((9 * MIB / total) * 10000) / 10000);
  assert.deepEqual(report.installer, { name: 'JasonShell_0.1.0_x64-setup.exe', bytes: 6 * MIB });
  assert.equal(report.exe.bytes, 13 * MIB);
});

test('installer is optional (exe-only report)', () => {
  assert.equal(sizeReport.buildSizeReport({ exe: exe(), installer: null }).installer, null);
});

test('formatSizeReport is deterministic, lists exe, installer and largest section first', () => {
  const report = sizeReport.buildSizeReport({ exe: exe(), installer: { name: 'setup.exe', bytes: 6 * MIB } });
  const text = sizeReport.formatSizeReport(report);
  assert.equal(text, sizeReport.formatSizeReport(report));
  assert.ok(text.endsWith('\n') && !text.includes('\r'));
  const lines = text.split('\n');
  const at = (needle) => lines.findIndex((line) => line.includes(needle));
  assert.ok(at('jason-shell.exe') >= 0 && at('13.00 MiB') >= 0, 'exe line with size');
  assert.ok(at('setup.exe') >= 0 && at('6.00 MiB') >= 0, 'installer line with size');
  assert.ok(at('.text') > 0 && at('.text') < at('.rdata') && at('.rdata') < at('.rsrc'), 'sections by size');
});
