import { describe, expect, it } from 'vitest';
import { encodeTile, placeTile } from '../browser/support/mvt';

// The island radar fixture hand-encodes a Mapbox Vector Tile; MapLibre would silently draw nothing from a malformed one, so decode
// it back with an independent minimal protobuf reader and pin the structure.
type Field = { field: number; wire: number; value: number | Uint8Array };
function read(buffer: Uint8Array): Field[] {
  const out: Field[] = [];
  let i = 0;
  const varint = () => { let result = 0; let shift = 0; for (;;) { const byte = buffer[i++]!; result += (byte & 0x7f) * 2 ** shift; if (!(byte & 0x80)) return result; shift += 7; } };
  while (i < buffer.length) {
    const tag = varint();
    const wire = tag & 7;
    if (wire === 0) out.push({ field: tag >> 3, wire, value: varint() });
    else if (wire === 2) { const length = varint(); out.push({ field: tag >> 3, wire, value: buffer.subarray(i, i + length) }); i += length; }
    else throw new Error(`unsupported wire type ${wire}`);
  }
  return out;
}
const text = (value: number | Uint8Array) => new TextDecoder().decode(value as Uint8Array);
const packedVarints = (buffer: Uint8Array) => { const values: number[] = []; let i = 0; while (i < buffer.length) { let r = 0; let s = 0; for (;;) { const b = buffer[i++]!; r += (b & 0x7f) * 2 ** s; if (!(b & 0x80)) break; s += 7; } values.push(r); } return values; };

describe('placeTile fixture', () => {
  it('is one `place` layer (extent 4096, version 2) with a point feature whose properties resolve through the key/value tables', () => {
    const tile = read(placeTile());
    expect(tile).toHaveLength(1);
    expect(tile[0]!.field).toBe(3);
    const layer = read(tile[0]!.value as Uint8Array);
    expect(text(layer.find((f) => f.field === 1)!.value)).toBe('place');
    expect(layer.find((f) => f.field === 5)!.value).toBe(4096);
    expect(layer.find((f) => f.field === 15)!.value).toBe(2);
    const keys = layer.filter((f) => f.field === 3).map((f) => text(f.value));
    const values = layer.filter((f) => f.field === 4).map((f) => text(read(f.value as Uint8Array)[0]!.value));
    const features = layer.filter((f) => f.field === 2);
    expect(features).toHaveLength(1);
    const feature = read(features[0]!.value as Uint8Array);
    expect(feature.find((f) => f.field === 3)!.value).toBe(1);
    expect(packedVarints(feature.find((f) => f.field === 4)!.value as Uint8Array)).toEqual([9, 4096, 4096]);
    const tags = packedVarints(feature.find((f) => f.field === 2)!.value as Uint8Array);
    const properties = Object.fromEntries(Array.from({ length: tags.length / 2 }, (_, n) => [keys[tags[2 * n]!], values[tags[2 * n + 1]!]]));
    expect(properties).toMatchObject({ class: 'city', name: 'Fixtureburg', 'name:en': 'Fixtureburg', 'name:ja': 'フィクスチャ市', 'name:de': 'Fixturstadt', 'name:latin': 'Fixtureburg' });
  });

  it('shares identical strings between features (one key/value table entry)', () => {
    const layer = read(read(encodeTile('x', [{ x: 0, y: 0, properties: { a: 'b' } }, { x: 1, y: 1, properties: { a: 'b' } }]))[0]!.value as Uint8Array);
    expect(layer.filter((f) => f.field === 3)).toHaveLength(1);
    expect(layer.filter((f) => f.field === 4)).toHaveLength(1);
    expect(layer.filter((f) => f.field === 2)).toHaveLength(2);
  });
});
