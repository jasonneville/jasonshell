// Minimal Mapbox Vector Tile (protobuf) encoder for the island radar fixture: one layer of point features with string
// properties. No dependency; just enough varint / length-delimited writing for spec 2.1 (version 2, extent 4096).

const bytes = (values: number[]) => Uint8Array.from(values);
const concat = (parts: Uint8Array[]) => {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) { out.set(part, offset); offset += part.length; }
  return out;
};
const varint = (input: number): Uint8Array => {
  const out: number[] = [];
  let value = input;
  while (value > 0x7f) { out.push((value & 0x7f) | 0x80); value = Math.floor(value / 128); }
  out.push(value);
  return bytes(out);
};
const zigzag = (value: number) => (value << 1) ^ (value >> 31);
const key = (field: number, wire: number) => varint((field << 3) | wire);
const lengthDelimited = (field: number, payload: Uint8Array) => concat([key(field, 2), varint(payload.length), payload]);
const text = (field: number, value: string) => lengthDelimited(field, new TextEncoder().encode(value));
const packed = (field: number, values: number[]) => lengthDelimited(field, concat(values.map(varint)));

export interface PointFeature {
  /** Tile coordinates, 0..4096. */
  x: number;
  y: number;
  properties: Record<string, string>;
}

/** One vector tile holding a single layer of point features (`place`-style labels). */
export function encodeTile(layer: string, features: PointFeature[]): Uint8Array {
  const keys: string[] = [];
  const values: string[] = [];
  const index = (list: string[], item: string) => { const found = list.indexOf(item); if (found >= 0) return found; list.push(item); return list.length - 1; };
  const encodedFeatures = features.map((feature, id) => {
    const tags = Object.entries(feature.properties).flatMap(([name, value]) => [index(keys, name), index(values, value)]);
    // type 1 = POINT; geometry: MoveTo(1) then one zigzag-encoded (x, y).
    return lengthDelimited(2, concat([key(1, 0), varint(id + 1), packed(2, tags), key(3, 0), varint(1), packed(4, [(1 & 0x7) | (1 << 3), zigzag(feature.x), zigzag(feature.y)])]));
  });
  const body = concat([
    text(1, layer),
    ...encodedFeatures,
    ...keys.map((name) => text(3, name)),
    ...values.map((value) => lengthDelimited(4, text(1, value))), // Value.string_value = field 1
    key(5, 0), varint(4096),
    key(15, 0), varint(2),
  ]);
  return lengthDelimited(3, body);
}

/** The island fixture tile: one `place` feature (class city) in the middle, named in several languages. */
export const placeTile = (): Uint8Array => encodeTile('place', [{
  x: 2048, y: 2048,
  properties: {
    class: 'city', name: 'Fixtureburg', 'name:en': 'Fixtureburg', 'name:ja': 'フィクスチャ市', 'name:de': 'Fixturstadt', 'name:latin': 'Fixtureburg'
  }
}]);
