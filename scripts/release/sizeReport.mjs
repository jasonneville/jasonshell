// Executable size analysis without extra tools: a PE section-table parser and a deterministic report. A section view is
// enough to see whether code (.text), read-only data (.rdata, where the static ONNX Runtime payload and string tables
// live), unwind tables (.pdata) or resources (.rsrc) dominate. It is not a per-crate breakdown (that needs cargo-bloat).
//
// CLI: node scripts/release/sizeReport.mjs --exe <jason-shell.exe> [--installer <setup.exe>]
import { readFileSync, statSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export class SizeReportError extends Error {
  constructor(message) {
    super(message);
    this.name = 'SizeReportError';
  }
}

const MAX_SECTIONS = 96; // the PE format allows 96 section headers on Windows
const SECTION_HEADER = 40;
const MACHINES = new Map([[0x8664, 'x64'], [0xaa64, 'arm64'], [0x14c, 'x86']]);

/** Machine, image size and section table of a PE32 or PE32+ image. Throws `SizeReportError` on any malformed input. */
export function parsePeSections(buffer) {
  if (!Buffer.isBuffer(buffer)) throw new SizeReportError('a Buffer is required');
  const need = (end, what) => {
    if (end > buffer.length) throw new SizeReportError(`truncated image: ${what} lies beyond the end of the file`);
  };
  need(0x40, 'the DOS header');
  if (buffer.toString('latin1', 0, 2) !== 'MZ') throw new SizeReportError('not a PE image: missing MZ signature');
  const peOffset = buffer.readUInt32LE(0x3c);
  need(peOffset + 24, 'the PE header');
  if (buffer.toString('latin1', peOffset, peOffset + 4) !== 'PE\0\0') throw new SizeReportError('not a PE image: missing PE signature');
  const machine = buffer.readUInt16LE(peOffset + 4);
  const sectionCount = buffer.readUInt16LE(peOffset + 6);
  const optionalSize = buffer.readUInt16LE(peOffset + 20);
  if (sectionCount > MAX_SECTIONS) throw new SizeReportError(`implausible section count ${sectionCount}`);
  const optional = peOffset + 24;
  need(optional + Math.max(optionalSize, 60), 'the optional header');
  const magic = buffer.readUInt16LE(optional);
  if (magic !== 0x10b && magic !== 0x20b) throw new SizeReportError(`unknown optional header magic 0x${magic.toString(16)}`);
  const sizeOfImage = buffer.readUInt32LE(optional + 56);
  const tableStart = optional + optionalSize;
  need(tableStart + sectionCount * SECTION_HEADER, 'the section table');
  const sections = [];
  for (let index = 0; index < sectionCount; index += 1) {
    const at = tableStart + index * SECTION_HEADER;
    const rawName = buffer.toString('latin1', at, at + 8);
    const nul = rawName.indexOf('\0');
    sections.push({
      name: nul === -1 ? rawName : rawName.slice(0, nul),
      virtualSize: buffer.readUInt32LE(at + 8),
      rawSize: buffer.readUInt32LE(at + 16),
    });
  }
  return { machine: MACHINES.get(machine) ?? `0x${machine.toString(16).padStart(4, '0')}`, sizeOfImage, sections };
}

export function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  let value = bytes;
  let unit = -1;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(2)} ${units[unit]}`;
}

export function buildSizeReport({ exe, installer }) {
  const total = exe.sections.reduce((sum, section) => sum + section.rawSize, 0);
  const sections = exe.sections
    .map((section) => ({
      name: section.name,
      virtualSize: section.virtualSize,
      rawSize: section.rawSize,
      share: total === 0 ? 0 : Math.round((section.rawSize / total) * 10000) / 10000,
    }))
    .sort((a, b) => b.rawSize - a.rawSize || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  return {
    exe: { name: exe.name, bytes: exe.bytes, sections },
    installer: installer ? { name: installer.name, bytes: installer.bytes } : null,
  };
}

export function formatSizeReport(report) {
  const lines = ['JasonShell size report', ''];
  lines.push(`executable: ${report.exe.name}  ${formatBytes(report.exe.bytes)} (${report.exe.bytes} bytes)`);
  lines.push(report.installer
    ? `installer:  ${report.installer.name}  ${formatBytes(report.installer.bytes)} (${report.installer.bytes} bytes)`
    : 'installer:  not measured');
  lines.push('', `sections of ${report.exe.name}, largest raw size first:`);
  const width = Math.max(8, ...report.exe.sections.map((section) => section.name.length));
  for (const section of report.exe.sections) {
    lines.push(`  ${section.name.padEnd(width)}  raw ${formatBytes(section.rawSize).padStart(10)}  ${(section.share * 100).toFixed(1).padStart(5)}%  virtual ${formatBytes(section.virtualSize).padStart(10)}`);
  }
  lines.push('');
  return lines.join('\n');
}

function main(argv) {
  const options = {};
  for (let index = 0; index < argv.length; index += 2) {
    const flag = argv[index];
    const value = argv[index + 1];
    if ((flag !== '--exe' && flag !== '--installer') || value === undefined || value.startsWith('--')) {
      console.error('usage: node scripts/release/sizeReport.mjs --exe <jason-shell.exe> [--installer <setup.exe>]');
      return 2;
    }
    options[flag.slice(2)] = resolve(value);
  }
  if (!options.exe) {
    console.error('usage: node scripts/release/sizeReport.mjs --exe <jason-shell.exe> [--installer <setup.exe>]');
    return 2;
  }
  try {
    const { sections } = parsePeSections(readFileSync(options.exe));
    const installer = options.installer ? { name: basename(options.installer), bytes: statSync(options.installer).size } : null;
    const exe = { name: basename(options.exe), bytes: statSync(options.exe).size, sections };
    process.stdout.write(formatSizeReport(buildSizeReport({ exe, installer })));
    return 0;
  } catch (error) {
    console.error(`size report failed: ${error.message}`);
    return 1;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}
