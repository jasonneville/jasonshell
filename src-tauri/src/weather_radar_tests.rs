//! Island radar-map backend unit tests (no network): `jsmap://` resource grammar, upstream URL rebuilding, TileJSON rewrite,
//! gzip inflation, frame selection. RED until `weather_radar.rs` gains the API below.
//!
//! Required API (reached through `use super::*;`):
//!   * `#[derive(Debug, Clone, PartialEq, Eq)] enum MapResource { Planet, Tile { version: String, z: u8, x: u32, y: u32 },
//!       Glyphs { stack: String, start: u32, end: u32 }, Radar { id: String, z: u8, x: u32, y: u32 } }`
//!     (`stack` is the percent-DEcoded font name, e.g. "Noto Sans Regular")
//!   * `fn parse_map_resource(url: &str) -> Result<MapResource, WeatherError>` (every rejection is `WeatherError::InvalidInput`)
//!   * `impl MapResource { fn upstream_url(&self) -> String }`
//!   * `fn rewrite_tilejson(body: &[u8]) -> Result<Vec<u8>, WeatherError>` (rejection is `WeatherError::BadResponse`)
//!   * `fn inflate_tile(bytes: Vec<u8>, cap: usize) -> Result<Vec<u8>, WeatherError>`
//!   * `#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct RadarFrameRef { pub time: u32, pub id: String }`
//!   * kept: `Frame { time: i64, path: String }`, `latest_frames`, `valid_frame_path`, `is_png`

use super::*;
use flate2::{write::GzEncoder, Compression};
use std::io::Write as _;

const VER: &str = "20240101_001001_pt";

fn frame(time: i64, path: &str) -> Frame {
    Frame {
        time,
        path: path.to_owned(),
    }
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn tile(z: u8, x: u32, y: u32) -> MapResource {
    MapResource::Tile {
        version: VER.to_owned(),
        z,
        x,
        y,
    }
}

fn radar(id: &str, z: u8, x: u32, y: u32) -> MapResource {
    MapResource::Radar {
        id: id.to_owned(),
        z,
        x,
        y,
    }
}

fn glyphs(stack: &str, start: u32, end: u32) -> MapResource {
    MapResource::Glyphs {
        stack: stack.to_owned(),
        start,
        end,
    }
}

// ---- parse_map_resource: accept ---------------------------------------------------------------

#[test]
fn every_resource_shape_parses_and_rebuilds_the_exact_upstream_url() {
    let cases: Vec<(String, MapResource, String)> = vec![
        (
            "jsmap://ofm/planet".into(),
            MapResource::Planet,
            "https://tiles.openfreemap.org/planet".into(),
        ),
        (
            format!("jsmap://ofm/planet/{VER}/0/0/0.pbf"),
            tile(0, 0, 0),
            format!("https://tiles.openfreemap.org/planet/{VER}/0/0/0.pbf"),
        ),
        (
            format!("jsmap://ofm/planet/{VER}/5/10/12.pbf"),
            tile(5, 10, 12),
            format!("https://tiles.openfreemap.org/planet/{VER}/5/10/12.pbf"),
        ),
        (
            format!("jsmap://ofm/planet/{VER}/14/16383/16383.pbf"),
            tile(14, 16383, 16383),
            format!("https://tiles.openfreemap.org/planet/{VER}/14/16383/16383.pbf"),
        ),
        (
            "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf".into(),
            glyphs("Noto Sans Regular", 0, 255),
            "https://tiles.openfreemap.org/fonts/Noto%20Sans%20Regular/0-255.pbf".into(),
        ),
        (
            "jsmap://ofm/fonts/Noto%20Sans%20Bold/65280-65535.pbf".into(),
            glyphs("Noto Sans Bold", 65280, 65535),
            "https://tiles.openfreemap.org/fonts/Noto%20Sans%20Bold/65280-65535.pbf".into(),
        ),
        (
            "jsmap://ofm/fonts/Noto%20Sans%20Regular/12800-13055.pbf".into(),
            glyphs("Noto Sans Regular", 12800, 13055),
            "https://tiles.openfreemap.org/fonts/Noto%20Sans%20Regular/12800-13055.pbf".into(),
        ),
        (
            "jsmap://rv/abc123/0/0/0".into(),
            radar("abc123", 0, 0, 0),
            "https://tilecache.rainviewer.com/v2/radar/abc123/256/0/0/0/2/1_1.png".into(),
        ),
        (
            "jsmap://rv/1733650800/7/127/127".into(),
            radar("1733650800", 7, 127, 127),
            "https://tilecache.rainviewer.com/v2/radar/1733650800/256/7/127/127/2/1_1.png".into(),
        ),
        (
            format!("jsmap://rv/{}/3/4/5", "a".repeat(32)),
            radar(&"a".repeat(32), 3, 4, 5),
            format!("https://tilecache.rainviewer.com/v2/radar/{}/256/3/4/5/2/1_1.png", "a".repeat(32)),
        ),
        (
            "jsmap://rv/a/1/1/1".into(),
            radar("a", 1, 1, 1),
            "https://tilecache.rainviewer.com/v2/radar/a/256/1/1/1/2/1_1.png".into(),
        ),
    ];
    for (url, want, upstream) in cases {
        let got = parse_map_resource(&url).unwrap_or_else(|e| panic!("{url} must parse, got {e:?}"));
        assert_eq!(got, want, "{url}");
        assert_eq!(got.upstream_url(), upstream, "{url}");
        assert!(upstream.starts_with("https://tiles.openfreemap.org/") || upstream.starts_with("https://tilecache.rainviewer.com/"));
        for bad in ["..", "?", "#", "\\", "@", "jsmap"] {
            assert!(!upstream.contains(bad), "{upstream} leaks {bad}");
        }
    }
}

#[test]
fn the_extent_checks_are_inclusive_exclusive_at_the_world_edge() {
    assert!(parse_map_resource(&format!("jsmap://ofm/planet/{VER}/3/7/7.pbf")).is_ok());
    assert!(parse_map_resource("jsmap://rv/ab/3/7/7").is_ok());
    assert!(parse_map_resource("jsmap://rv/ab/3/0/0").is_ok());
}

// ---- parse_map_resource: reject ---------------------------------------------------------------

fn assert_rejected(url: &str) {
    assert_eq!(parse_map_resource(url), Err(WeatherError::InvalidInput), "{url:?} must be rejected");
}

#[test]
fn foreign_schemes_hosts_and_userinfo_are_rejected() {
    for bad in [
        "",
        "jsmap://",
        "jsmap://ofm",
        "jsmap://ofm/",
        "jsmap://ofm/planet/",
        "JSMAP://ofm/planet",
        "Jsmap://ofm/planet",
        "jsmap:/ofm/planet",
        "jsmap:ofm/planet",
        "//ofm/planet",
        "ofm/planet",
        "http://tiles.openfreemap.org/planet",
        "https://tiles.openfreemap.org/planet",
        "https://tilecache.rainviewer.com/v2/radar/ab/256/3/1/1/2/1_1.png",
        "https://tile.openstreetmap.org/3/1/1.png",
        "jsmap://evil/planet",
        "jsmap://evil/ofm/planet",
        "jsmap://OFM/planet",
        "jsmap://RV/ab/3/1/1",
        "jsmap://ofm.evil.com/planet",
        "jsmap://tiles.openfreemap.org/planet",
        "jsmap://user@ofm/planet",
        "jsmap://ofm@evil/planet",
        "jsmap://ofm:80/planet",
        "jsmap://rv@evil/ab/3/1/1",
        "jsmap://ofm/planet@evil",
        "jsmap://ofm/other",
        "jsmap://ofm/satellite",
        "jsmap://rv/",
        "jsmap://rv",
        "jsmap:///ofm/planet",
        " jsmap://ofm/planet",
        "jsmap://ofm/planet ",
        "jsmap://ofm/planet\n",
        "jsmap://ofm/pla\u{0}net",
    ] {
        assert_rejected(bad);
    }
}

#[test]
fn traversal_encoding_query_fragment_and_backslash_are_rejected() {
    for bad in [
        "jsmap://ofm/planet?x=1",
        "jsmap://ofm/planet#frag",
        "jsmap://ofm/planet/",
        "jsmap://ofm//planet",
        "jsmap://ofm/planet\\x",
        "jsmap://ofm/../planet",
        "jsmap://ofm/planet/..",
        "jsmap://ofm/planet/./",
        "jsmap://ofm/%70lanet",
        "jsmap://ofm/planet%2f",
        "jsmap://ofm/planet%2F20240101_001001_pt/1/0/0.pbf",
        &format!("jsmap://ofm/planet/{VER}/1/0/0.pbf?x=1"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0.pbf#x"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0.pbf/"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0.pbf\\"),
        &format!("jsmap://ofm/planet/{VER}/1/../0.pbf"),
        &format!("jsmap://ofm/planet/{VER}/../1/0/0.pbf"),
        &format!("jsmap://ofm/planet/{VER}//1/0/0.pbf"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0.PBF"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0.png"),
        &format!("jsmap://ofm/planet/{VER}/1/0/.pbf"),
        &format!("jsmap://ofm/planet/{VER}/1/0.pbf"),
        &format!("jsmap://ofm/planet/{VER}/1/0/0/0.pbf"),
        &format!("jsmap://ofm/planet/{VER}/%31/0/0.pbf"),
        &format!("jsmap://ofm/planet/{VER}/1/%30/0.pbf"),
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf?x",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf#x",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/..%2f0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%2f..%2f..%2fplanet/0-255.pbf",
        "jsmap://ofm/fonts/Noto%2fSans/0-255.pbf",
        "jsmap://ofm/fonts/Noto%2FSans%20Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto%5cSans%20Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf%00",
        "jsmap://ofm/fonts/Noto%00Sans%20Regular/0-255.pbf",
        "jsmap://ofm/fonts/../planet/0-255.pbf",
        "jsmap://ofm/fonts//0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular//0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf/",
        "jsmap://rv/ab/3/1/1?x=1",
        "jsmap://rv/ab/3/1/1#x",
        "jsmap://rv/ab/3/1/1/",
        "jsmap://rv/ab/3/1/1.png",
        "jsmap://rv/ab/3/1/1\\",
        "jsmap://rv/ab/../3/1/1",
        "jsmap://rv/../ab/3/1/1",
        "jsmap://rv//3/1/1",
        "jsmap://rv/ab//3/1/1",
        "jsmap://rv/ab/3//1",
        "jsmap://rv/ab%2f3/1/1/1",
        "jsmap://rv/%61b/3/1/1",
        "jsmap://rv/ab/%33/1/1",
        "jsmap://rv/ab/3/1",
        "jsmap://rv/ab/3/1/1/1",
        "jsmap://rv/ab/3/1/1/2/1_1.png",
    ] {
        assert_rejected(bad);
    }
}

#[test]
fn numeric_segments_are_plain_in_range_ascii_digits() {
    for bad in [
        // out of range planet tiles
        format!("jsmap://ofm/planet/{VER}/15/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/255/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/256/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/0/1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/0/0/1.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/8/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/0/8.pbf"),
        format!("jsmap://ofm/planet/{VER}/14/16384/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/14/0/16384.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/99999999999/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/4294967296/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/18446744073709551616/0.pbf"),
        // sign, leading zeros, whitespace, non digits
        format!("jsmap://ofm/planet/{VER}/-1/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/-1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/+3/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/+1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/1/+1.pbf"),
        format!("jsmap://ofm/planet/{VER}/03/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/01/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/1/01.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/00/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/00/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/1.0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/0x1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/1e1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/ 1/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/1 /0.pbf"),
        format!("jsmap://ofm/planet/{VER}/3/١/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/z/0/0.pbf"),
        format!("jsmap://ofm/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf"),
        // radar
        "jsmap://rv/ab/8/0/0".into(),
        "jsmap://rv/ab/14/0/0".into(),
        "jsmap://rv/ab/0/1/0".into(),
        "jsmap://rv/ab/0/0/1".into(),
        "jsmap://rv/ab/7/128/0".into(),
        "jsmap://rv/ab/7/0/128".into(),
        "jsmap://rv/ab/3/8/0".into(),
        "jsmap://rv/ab/3/0/8".into(),
        "jsmap://rv/ab/3/99999999999/0".into(),
        "jsmap://rv/ab/-1/0/0".into(),
        "jsmap://rv/ab/3/-1/0".into(),
        "jsmap://rv/ab/+3/1/1".into(),
        "jsmap://rv/ab/3/+1/1".into(),
        "jsmap://rv/ab/03/1/1".into(),
        "jsmap://rv/ab/3/01/1".into(),
        "jsmap://rv/ab/3/1/01".into(),
        "jsmap://rv/ab/3/00/0".into(),
        "jsmap://rv/ab/3/1/1x".into(),
        "jsmap://rv/ab/3/ 1/1".into(),
        "jsmap://rv/ab/3//1".into(),
    ] {
        assert_rejected(&bad);
    }
}

#[test]
fn the_planet_version_token_is_exactly_digits_underscore_digits_pt() {
    for bad in [
        "",
        "latest",
        "20240101_001001",
        "20240101_001001_PT",
        "20240101_001001_pt_",
        "20240101_001001_ptx",
        "2024010_001001_pt",
        "202401011_001001_pt",
        "20240101_00100_pt",
        "20240101_0010011_pt",
        "20240101-001001_pt",
        "20240101_001001-pt",
        "2024010a_001001_pt",
        "20240101_00100a_pt",
        "..",
        "20240101_001001_pt%2f..",
        "20240101%5f001001_pt",
        "+0240101_001001_pt",
        "-0240101_001001_pt",
        " 0240101_001001_pt",
        "20240101_001001_pt ",
    ] {
        assert_rejected(&format!("jsmap://ofm/planet/{bad}/1/0/0.pbf"));
    }
}

#[test]
fn fonts_are_allowlisted_single_stacks_with_aligned_glyph_ranges() {
    for bad in [
        // not allowlisted
        "jsmap://ofm/fonts/Arial/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Italic/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%20/0-255.pbf",
        "jsmap://ofm/fonts/%20Noto%20Sans%20Regular/0-255.pbf",
        "jsmap://ofm/fonts/noto%20sans%20regular/0-255.pbf",
        "jsmap://ofm/fonts/NOTO%20SANS%20REGULAR/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%20Bold/0-255.pbf",
        "jsmap://ofm/fonts/Noto+Sans+Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto_Sans_Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto%2520Sans%2520Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto Sans Regular/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%2/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%zz/0-255.pbf",
        "jsmap://ofm/fonts//0-255.pbf",
        // comma joined stacks (MapLibre joins fallbacks with commas)
        "jsmap://ofm/fonts/Noto%20Sans%20Regular,Noto%20Sans%20Bold/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular%2CNoto%20Sans%20Bold/0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular,/0-255.pbf",
        "jsmap://ofm/fonts/,Noto%20Sans%20Regular/0-255.pbf",
        // misaligned / malformed ranges
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/1-256.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-254.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-256.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-511.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/255-510.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/256-256.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/256-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/100-355.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/65536-65791.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/65280-65536.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/99999999999-100000000254.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/00-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-0255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/+0-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/-256-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-+255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0_255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.PBF",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-255.pbf.gz",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/{start}-{end}.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/-255.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/0-.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/.pbf",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular",
        "jsmap://ofm/fonts/Noto%20Sans%20Regular/",
        "jsmap://ofm/fonts",
        "jsmap://ofm/fonts/",
    ] {
        assert_rejected(bad);
    }
}

#[test]
fn rainviewer_ids_are_one_to_thirty_two_hex_digits() {
    let long = "a".repeat(33);
    let too_long = format!("jsmap://rv/{long}/3/1/1");
    for bad in [
        too_long.as_str(),
        "jsmap://rv//3/1/1",
        "jsmap://rv/g/3/1/1",
        "jsmap://rv/xyz/3/1/1",
        "jsmap://rv/ab-cd/3/1/1",
        "jsmap://rv/ab_cd/3/1/1",
        "jsmap://rv/ab.cd/3/1/1",
        "jsmap://rv/ab%20cd/3/1/1",
        "jsmap://rv/+ab/3/1/1",
        "jsmap://rv/-ab/3/1/1",
        "jsmap://rv/0x1f/3/1/1",
        "jsmap://rv/%2e%2e/3/1/1",
        "jsmap://rv/../3/1/1",
        "jsmap://rv/./3/1/1",
        "jsmap://rv/ab\u{0}/3/1/1",
        "jsmap://rv/é/3/1/1",
    ] {
        assert_rejected(bad);
    }
}

#[test]
fn urls_over_two_hundred_characters_are_rejected_even_when_otherwise_shaped() {
    let ok = format!("jsmap://rv/{}/3/1/1", "a".repeat(32));
    assert!(ok.len() <= 200 && parse_map_resource(&ok).is_ok());
    // 200 chars exactly still parses when the grammar allows it (the longest legal tile url is far below the cap) ...
    let longest_tile = format!("jsmap://ofm/planet/{VER}/14/16383/16383.pbf");
    assert!(longest_tile.len() <= 200 && parse_map_resource(&longest_tile).is_ok());
    // ... and anything past it is refused regardless of shape.
    for bad in [
        format!("jsmap://ofm/planet{}", "/".repeat(200)),
        format!("jsmap://rv/{}/3/1/1", "a".repeat(200)),
        format!("jsmap://ofm/fonts/{}/0-255.pbf", "Noto%20Sans%20Regular".repeat(12)),
        format!("jsmap://ofm/planet/{VER}/3/1/1.pbf{}", "a".repeat(200)),
        format!("jsmap://{}", "a".repeat(10_000)),
    ] {
        assert!(bad.len() > 200);
        assert_rejected(&bad);
    }
}

#[test]
fn parsing_never_panics_on_hostile_input() {
    let junk = [
        "\u{0}",
        "\u{ffff}",
        "jsmap://ofm/planet/\u{1F600}",
        "jsmap://ofm/fonts/%/0-255.pbf",
        "jsmap://ofm/fonts/%f/0-255.pbf",
        "jsmap://ofm/fonts/%ff%fe/0-255.pbf",
        "jsmap://ofm/fonts/%c0%af/0-255.pbf",
        "jsmap://rv/ab/3/1/\u{0661}",
        "jsmap://ofm/planet/20240101_001001_pt/3/1/\u{0661}.pbf",
        "jsmap://\u{202e}ofm/planet",
    ];
    for url in junk {
        let _ = parse_map_resource(url);
    }
}

// ---- rewrite_tilejson -------------------------------------------------------------------------

fn planet_tilejson(tiles: &str) -> Vec<u8> {
    format!(r#"{{"tilejson":"3.0.0","name":"OpenFreeMap","tiles":[{tiles}],"minzoom":0,"maxzoom":14,"attribution":"x"}}"#).into_bytes()
}

#[test]
fn a_valid_planet_tilejson_is_replaced_by_a_rust_built_jsmap_document() {
    let upstream = planet_tilejson(&format!(r#""https://tiles.openfreemap.org/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf""#));
    let out = rewrite_tilejson(&upstream).expect("valid tilejson");
    let value: serde_json::Value = serde_json::from_slice(&out).expect("output is JSON");
    assert_eq!(
        value,
        serde_json::json!({
            "tilejson": "3.0.0",
            "tiles": [format!("jsmap://ofm/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf")],
            "minzoom": 0,
            "maxzoom": 14
        })
    );
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("https://") && !text.contains("openfreemap.org"), "no upstream host leaks into the renderer: {text}");
}

#[test]
fn the_rewritten_template_resolves_to_a_resource_the_parser_accepts() {
    let upstream = planet_tilejson(&format!(r#""https://tiles.openfreemap.org/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf""#));
    let value: serde_json::Value = serde_json::from_slice(&rewrite_tilejson(&upstream).unwrap()).unwrap();
    let template = value["tiles"][0].as_str().unwrap();
    let url = template.replace("{z}", "3").replace("{x}", "4").replace("{y}", "5");
    assert_eq!(parse_map_resource(&url), Ok(tile(3, 4, 5)));
}

#[test]
fn a_tilejson_with_any_other_tile_template_is_a_bad_response() {
    let bad_templates = [
        r#""https://evil.example/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""http://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org.evil.example/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://evil.example@tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org@evil.example/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org:8443/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""//tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""jsmap://ofm/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/latest/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf?key=1""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf#x""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf/extra""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.png""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{y}/{x}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/1/2/3.pbf""#,
        r#""https://tiles.openfreemap.org/planet/../planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf\n""#,
        r#""https://tiles.openfreemap.org/fonts/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""https://TILES.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf""#,
        r#""""#,
        r#"null"#,
        r#"42"#,
        r#"["https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf"]"#,
    ];
    for tiles in bad_templates {
        assert_eq!(rewrite_tilejson(&planet_tilejson(tiles)), Err(WeatherError::BadResponse), "{tiles}");
    }
}

#[test]
fn a_tilejson_that_is_not_the_expected_document_is_a_bad_response() {
    let ok_template = format!(r#""https://tiles.openfreemap.org/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf""#);
    let bodies: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"not json".to_vec(),
        b"<html>nope</html>".to_vec(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"\"tiles\"".to_vec(),
        b"{}".to_vec(),
        br#"{"tilejson":"3.0.0"}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":[]}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":"https://tiles.openfreemap.org/planet/20240101_001001_pt/{z}/{x}/{y}.pbf"}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":null}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":{}}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":[7]}"#.to_vec(),
        br#"{"tilejson":"3.0.0","tiles":[null]}"#.to_vec(),
        format!(r#"{{"tilejson":"3.0.0","tiles":[null,{ok_template}]}}"#).into_bytes(),
        vec![0xff, 0xfe, 0x00],
        gzip(b"{}"),
    ];
    for body in bodies {
        assert_eq!(rewrite_tilejson(&body), Err(WeatherError::BadResponse), "{:?}", String::from_utf8_lossy(&body));
    }
}

#[test]
fn only_the_first_tile_template_is_trusted_and_extra_fields_never_reach_the_output() {
    let body = format!(
        r#"{{"tilejson":"3.0.0","tiles":[{ok},"https://evil.example/{{z}}/{{x}}/{{y}}.pbf"],"vector_layers":[{{"id":"x"}}],"center":[0,0,0],"minzoom":3,"maxzoom":99}}"#,
        ok = format!(r#""https://tiles.openfreemap.org/planet/{VER}/{{z}}/{{x}}/{{y}}.pbf""#)
    );
    let value: serde_json::Value = serde_json::from_slice(&rewrite_tilejson(body.as_bytes()).unwrap()).unwrap();
    assert_eq!(value["tiles"].as_array().map(Vec::len), Some(1), "{value}");
    assert_eq!((value["minzoom"].as_u64(), value["maxzoom"].as_u64()), (Some(0), Some(14)), "zooms are Rust constants, not upstream values");
    assert!(value.get("vector_layers").is_none() && value.get("center").is_none(), "{value}");
    assert!(!value.to_string().contains("evil.example"));
}

// ---- inflate_tile -----------------------------------------------------------------------------

#[test]
fn gzip_tiles_are_inflated_and_plain_bytes_pass_through() {
    let payload: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    let packed = gzip(&payload);
    assert_eq!(&packed[..2], &[0x1f, 0x8b]);
    assert_eq!(inflate_tile(packed, 1 << 20), Ok(payload.clone()));
    assert_eq!(inflate_tile(payload.clone(), 1 << 20), Ok(payload), "non-gzip bytes are returned untouched");
    assert_eq!(inflate_tile(Vec::new(), 16), Ok(Vec::new()));
    assert_eq!(inflate_tile(vec![0x1f], 16), Ok(vec![0x1f]), "a single 0x1f is not a gzip header");
    assert_eq!(inflate_tile(vec![0x8b, 0x1f, 7], 16), Ok(vec![0x8b, 0x1f, 7]), "reversed magic is not gzip");
    let png = [0x89, b'P', b'N', b'G'];
    assert_eq!(inflate_tile(png.to_vec(), 16), Ok(png.to_vec()));
}

#[test]
fn inflated_output_is_limited_by_the_cap_inclusively() {
    let payload = vec![7u8; 1000];
    assert_eq!(inflate_tile(gzip(&payload), 1000), Ok(payload.clone()), "exactly the cap is allowed");
    assert!(inflate_tile(gzip(&payload), 999).is_err(), "one byte over the cap fails");
    assert!(inflate_tile(gzip(&payload), 0).is_err());
    assert_eq!(inflate_tile(gzip(&[]), 0), Ok(Vec::new()), "an empty body inflates to nothing");
}

#[test]
fn a_gzip_bomb_is_refused_by_the_cap() {
    // 8 MiB of zeros compresses to ~8 KiB; a 4 MiB cap must refuse it.
    let bomb = gzip(&vec![0u8; 8 * 1024 * 1024]);
    assert!(bomb.len() < 64 * 1024, "the fixture is genuinely a bomb ({} bytes)", bomb.len());
    assert!(inflate_tile(bomb, 4 * 1024 * 1024).is_err());
}

#[test]
fn corrupt_or_truncated_gzip_is_an_error_not_passthrough() {
    let mut truncated = gzip(&vec![9u8; 5000]);
    truncated.truncate(truncated.len() / 2);
    assert!(inflate_tile(truncated, 1 << 20).is_err());
    assert!(inflate_tile(vec![0x1f, 0x8b], 1 << 20).is_err());
    assert!(inflate_tile(vec![0x1f, 0x8b, 0x08, 0x00, 0xde, 0xad, 0xbe, 0xef, 0x00, 0x03, 0x01, 0x02], 1 << 20).is_err());
}

// ---- wire type --------------------------------------------------------------------------------

#[test]
fn radar_frame_refs_serialize_as_time_and_id_only() {
    let reference = RadarFrameRef {
        time: 1_733_650_800,
        id: "abc123".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(&reference).unwrap(),
        serde_json::json!({ "time": 1_733_650_800u32, "id": "abc123" })
    );
}

// ---- frames (kept) ----------------------------------------------------------------------------

#[test]
fn frame_paths_accept_only_the_rainviewer_radar_shape() {
    for ok in ["/v2/radar/1733650800", "/v2/radar/a1b2c3d4e5f6", "/v2/radar/0", "/v2/radar/ABCDEF0123"] {
        assert!(valid_frame_path(ok), "{ok}");
    }
    let long = format!("/v2/radar/{}", "a".repeat(64));
    for bad in [
        "",
        "/",
        "/v2/radar/",
        "/v2/radar",
        "v2/radar/123",
        "/v2/radar/../etc",
        "/v2/radar/..",
        "/v2/radar/12/../34",
        "//v2/radar/123",
        "/v2//radar/123",
        "/v2/radar//123",
        "/v2/radar/123?x=1",
        "/v2/radar/123#frag",
        "/v2/radar/123/",
        "/v2/radar/123/256/1/2/3",
        "/v2/radar/12 3",
        "/v2/radar/zzzz",
        "/v2/radar/12\\34",
        "/v2/satellite/123",
        "/v3/radar/123",
        "/other/v2/radar/123",
        "https://tilecache.rainviewer.com/v2/radar/123",
        "http://evil.example/v2/radar/123",
        "//evil.example/v2/radar/123",
        "evil.example/v2/radar/123",
        "/v2/radar/123\n",
        "/v2/radar/12\u{0}3",
        long.as_str(),
    ] {
        assert!(!valid_frame_path(bad), "{bad:?} must be rejected");
    }
}

#[test]
fn png_bytes_need_the_eight_byte_signature() {
    let sig = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    assert!(is_png(&sig));
    let mut more = sig.to_vec();
    more.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
    assert!(is_png(&more));
    for bad in [
        &b""[..],
        &b"\x89PNG"[..],
        &b"\x89PNG\r\n\x1a"[..],
        &b"GIF89a......"[..],
        &b"<html>nope</html>"[..],
        &b"\xff\xd8\xff\xe0\x00\x10JFIF"[..],
        &b"\x89PNG\r\n\x1b\n"[..],
        &b"xPNG\r\n\x1a\n"[..],
    ] {
        assert!(!is_png(bad), "{bad:?}");
    }
}

#[test]
fn the_newest_six_valid_past_frames_are_kept_in_ascending_time() {
    let past: Vec<Frame> = (0..10).map(|i| frame(1_733_650_000 + i * 600, &format!("/v2/radar/{}", 1_733_650_000 + i * 600))).collect();
    let kept = latest_frames(&past, 6);
    assert_eq!(kept.len(), 6);
    assert_eq!(kept.first().unwrap().time, 1_733_650_000 + 4 * 600);
    assert_eq!(kept.last().unwrap().time, 1_733_650_000 + 9 * 600);
    assert!(kept.windows(2).all(|w| w[0].time < w[1].time), "ascending");
}

#[test]
fn frame_selection_sorts_unordered_input_and_drops_invalid_paths() {
    let past = vec![
        frame(300, "/v2/radar/300"),
        frame(100, "/v2/radar/100"),
        frame(500, "/v2/radar/../500"),
        frame(200, "https://evil.example/v2/radar/200"),
        frame(400, "/v2/radar/400?x=1"),
        frame(600, "/v2/radar/600"),
    ];
    let kept = latest_frames(&past, 6);
    assert_eq!(kept.iter().map(|f| f.time).collect::<Vec<_>>(), vec![100, 300, 600]);
    assert!(kept.iter().all(|f| valid_frame_path(&f.path)));
}

#[test]
fn frame_selection_handles_empty_short_and_zero_max() {
    assert!(latest_frames(&[], 6).is_empty());
    let two = vec![frame(1, "/v2/radar/1"), frame(2, "/v2/radar/2")];
    assert_eq!(latest_frames(&two, 6), two);
    assert!(latest_frames(&two, 0).is_empty());
    assert_eq!(latest_frames(&two, 1), vec![frame(2, "/v2/radar/2")]);
}

#[test]
fn invalid_newer_frames_do_not_displace_valid_older_ones() {
    let mut past: Vec<Frame> = (1..=6).map(|i| frame(i, &format!("/v2/radar/{i}"))).collect();
    past.push(frame(7, "/v2/radar/../7"));
    past.push(frame(8, "/bad"));
    let kept = latest_frames(&past, 6);
    assert_eq!(kept.iter().map(|f| f.time).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5, 6]);
}

// ---- budget cache -----------------------------------------------------------------------------

const HOUR: Duration = Duration::from_secs(60 * 60);

#[test]
fn an_empty_tile_is_cached_with_the_short_empty_ttl_and_served_within_it() {
    assert!(EMPTY_TILE_TTL > Duration::ZERO && EMPTY_TILE_TTL <= HOUR, "short, at most one hour");
    assert!(EMPTY_TILE_TTL < VECTOR_TILE_TTL, "shorter than a real tile");
    let mut cache = BudgetCache::new(1024, 10);
    cache.store("u", &[], EMPTY_TILE_TTL);
    assert_eq!(cache.lookup("u"), Some(Vec::new()), "a zero-byte entry is a hit, not a miss");
    assert_eq!(cache.bytes, 0);
    assert_eq!(cache.entries.get("u").map(|entry| entry.ttl), Some(EMPTY_TILE_TTL));
}

#[test]
fn an_expired_entry_is_a_miss_and_is_evicted_with_its_bytes() {
    let mut cache = BudgetCache::new(1024, 10);
    cache.store("gone", &[1, 2, 3], Duration::ZERO);
    assert_eq!(cache.bytes, 3);
    assert_eq!(cache.lookup("gone"), None);
    assert!(cache.entries.is_empty());
    assert_eq!(cache.bytes, 0);
    cache.store("empty", &[], Duration::ZERO);
    assert_eq!(cache.lookup("empty"), None, "an expired empty tile is refetched");
    assert!(cache.entries.is_empty());
}

#[test]
fn the_byte_budget_evicts_the_oldest_entries_first() {
    let mut cache = BudgetCache::new(10, 100);
    cache.store("a", &[0; 4], HOUR);
    cache.store("b", &[0; 4], HOUR);
    cache.store("c", &[0; 4], HOUR);
    assert_eq!(cache.lookup("a"), None, "oldest evicted");
    assert!(cache.lookup("b").is_some());
    assert!(cache.lookup("c").is_some());
    assert_eq!(cache.bytes, 8);
    assert!(cache.bytes <= cache.max_bytes);
}

#[test]
fn the_entry_budget_evicts_the_oldest_entries_first() {
    let mut cache = BudgetCache::new(1024, 2);
    cache.store("a", &[1], HOUR);
    cache.store("b", &[2], HOUR);
    cache.store("c", &[], HOUR);
    assert_eq!(cache.entries.len(), 2);
    assert_eq!(cache.lookup("a"), None);
    assert_eq!(cache.lookup("b"), Some(vec![2]));
    assert_eq!(cache.lookup("c"), Some(Vec::new()));
}

#[test]
fn an_oversized_entry_is_refused_and_evicts_nothing() {
    let mut cache = BudgetCache::new(8, 10);
    cache.store("keep", &[0; 8], HOUR);
    cache.store("big", &[0; 9], HOUR);
    assert_eq!(cache.lookup("big"), None);
    assert!(cache.lookup("keep").is_some());
    assert_eq!(cache.bytes, 8);
}

#[test]
fn restoring_a_key_replaces_it_and_keeps_the_byte_count_exact() {
    let mut cache = BudgetCache::new(100, 10);
    cache.store("k", &[0; 50], HOUR);
    cache.store("k", &[7; 20], HOUR);
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(cache.bytes, 20);
    assert_eq!(cache.lookup("k"), Some(vec![7; 20]));
    cache.store("k", &[], HOUR);
    assert_eq!(cache.bytes, 0);
    assert_eq!(cache.lookup("k"), Some(Vec::new()));
}

#[test]
fn expired_entries_are_dropped_before_live_ones_when_the_budget_is_full() {
    let mut cache = BudgetCache::new(8, 10);
    cache.store("live", &[0; 4], HOUR);
    cache.store("stale", &[0; 4], Duration::ZERO);
    cache.store("new", &[0; 4], HOUR);
    assert!(cache.lookup("live").is_some(), "the live entry survives");
    assert!(cache.lookup("new").is_some());
    assert_eq!(cache.lookup("stale"), None);
}

#[test]
fn the_host_ttls_and_permit_wait_are_bounded() {
    assert!(PERMIT_WAIT_TIMEOUT > Duration::ZERO && PERMIT_WAIT_TIMEOUT <= Duration::from_secs(60));
    assert_eq!(tile(1, 0, 0).ttl(), VECTOR_TILE_TTL);
    assert_eq!(radar("1", 1, 0, 0).ttl(), RADAR_TTL);
}

// ---- radar recolour (Universal Blue -> classic) ----

fn encode_rgba(width: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, (pixels.len() as u32) / width);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let flat: Vec<u8> = pixels.iter().flatten().copied().collect();
        writer.write_image_data(&flat).unwrap();
    }
    out
}

fn decode_rgba(bytes: &[u8]) -> Vec<[u8; 4]> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buf[..info.buffer_size()].chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
}

#[test]
fn recolour_maps_universal_blue_to_a_green_to_red_radar_palette() {
    let input = encode_rgba(
        8,
        &[
            [0xce, 0xc0, 0x87, 0x96], // 10 dBZ tan
            [0x00, 0x55, 0x88, 0xff], // 30 dBZ blue
            [0xff, 0xaa, 0x00, 0xff], // 40 dBZ orange
            [0xc1, 0x00, 0x00, 0xff], // 50 dBZ red
            [0x00, 0x00, 0x00, 0x00], // transparent
            [0x5f, 0x9f, 0xff, 0xff], // snow 25 dBZ
            [0xff, 0xee, 0x00, 0xff], // 35 dBZ yellow
            [0x00, 0x4a, 0x70, 0xff], // 33 dBZ dark blue
        ],
    );
    let out = decode_rgba(&recolour_radar_png(&input));
    assert_eq!(out.len(), 8);
    let [light, mid, orange, red, clear, snow, yellow, dark] = <[[u8; 4]; 8]>::try_from(out).unwrap();
    assert!(light[1] > light[0] && light[1] > light[2], "light rain is green: {light:?}");
    assert!(light[3] > 0 && light[3] < 0xe0, "light rain stays translucent: {light:?}");
    assert!(mid[1] > mid[0] && mid[1] > mid[2] && mid[3] > 0xc0, "moderate rain is green: {mid:?}");
    assert!(dark[1] > dark[0] && dark[1] > dark[2], "heavier green stays green: {dark:?}");
    assert!(mid[1] > dark[1], "green darkens with intensity: {mid:?} {dark:?}");
    assert!(yellow[0] > 200 && yellow[1] > 200 && yellow[2] < 80, "35 dBZ is yellow: {yellow:?}");
    assert!(orange[0] > 200 && orange[1] > 100 && orange[1] < yellow[1] && orange[2] < 80, "40 dBZ orange: {orange:?}");
    assert!(red[0] > 180 && red[1] < 60 && red[2] < 60 && red[3] == 0xff, "50 dBZ red: {red:?}");
    assert_eq!(clear[3], 0, "transparent stays transparent");
    assert!(snow[2] > snow[1] - 1 && snow[2] >= 200 && snow[3] > 0, "snow is a pale blue/white ramp: {snow:?}");
    assert!(snow[1] > mid[1] || snow[0] > mid[0], "snow is distinct from rain greens: {snow:?} {mid:?}");
}

#[test]
fn recolour_keeps_dimensions_and_png_validity() {
    let input = encode_rgba(2, &[[0, 0x55, 0x88, 0xff]; 4]);
    let out = recolour_radar_png(&input);
    assert!(is_png(&out));
    assert_eq!(decode_rgba(&out).len(), 4);
}

#[test]
fn recolour_returns_corrupt_or_non_png_bytes_unchanged() {
    let good = encode_rgba(2, &[[0, 0x55, 0x88, 0xff]; 4]);
    let truncated = good[..good.len() / 2].to_vec();
    assert_eq!(recolour_radar_png(&truncated), truncated);
    let junk = vec![1u8, 2, 3, 4];
    assert_eq!(recolour_radar_png(&junk), junk);
    assert_eq!(recolour_radar_png(&[]), Vec::<u8>::new());
}

fn encode_raw(width: u32, height: u32, color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color);
        encoder.set_depth(depth);
        encoder.write_header().unwrap().write_image_data(data).unwrap();
    }
    out
}

#[test]
fn the_embedded_palettes_have_the_expected_shape() {
    assert_eq!(UB_RAIN.len(), 65);
    assert_eq!(UB_SNOW.len(), 84);
    assert_eq!(UB_RAIN[30], 0x0055_88ff, "30 dBZ");
    assert_eq!(UB_RAIN[40], 0xffaa_00ff, "40 dBZ");
    assert_eq!(UB_RAIN[50], 0xc100_00ff, "50 dBZ");
    assert_eq!(UB_SNOW[9], 0xc7ff_ff7f, "snow 0 dBZ");
    assert_eq!(UB_SNOW[34], 0x5f9f_ffff, "snow 25 dBZ");
    assert!(UB_RAIN[15..].iter().all(|c| c & 0xff == 0xff), "rain from 15 dBZ is opaque");
    assert!(UB_SNOW.iter().all(|c| c & 0xff != 0), "no transparent entries");
    let mut ramp_alpha = 0.0;
    for dbz in 0..=65 {
        let a = classic_rain(dbz as f32)[3];
        assert!((0.0..=255.0).contains(&a) && a >= ramp_alpha - 0.01, "rain alpha is monotonic at {dbz}");
        ramp_alpha = a;
    }
}

#[test]
fn exact_rain_and_snow_entries_map_to_exact_classic_colours() {
    let input = encode_rgba(2, &[[0x00, 0x55, 0x88, 0xff], [0x5f, 0x9f, 0xff, 0xff]]);
    let out = decode_rgba(&recolour_radar_png(&input));
    assert_eq!(out[0], [17, 146, 43, 246], "30 dBZ rain");
    assert_eq!(out[1], [210, 231, 255, 181], "25 dBZ snow");
}

#[test]
fn a_partially_transparent_pixel_keeps_its_fade() {
    let input = encode_rgba(2, &[[0x00, 0x55, 0x88, 0x7f], [0x00, 0x55, 0x88, 0xff]]);
    let out = decode_rgba(&recolour_radar_png(&input));
    assert_eq!(out[0][..3], out[1][..3], "same colour");
    assert!((122..=123).contains(&out[0][3]), "alpha roughly halves: {:?}", out[0]);
    assert_eq!(out[1][3], 246);
}

#[test]
fn rgb_without_alpha_and_sixteen_bit_input_are_recoloured() {
    let rgb = encode_raw(1, 1, png::ColorType::Rgb, png::BitDepth::Eight, &[0x00, 0x55, 0x88]);
    assert_eq!(decode_rgba(&recolour_radar_png(&rgb))[0], [17, 146, 43, 246]);
    let deep = encode_raw(
        1,
        1,
        png::ColorType::Rgba,
        png::BitDepth::Sixteen,
        &[0x00, 0x00, 0x55, 0x55, 0x88, 0x88, 0xff, 0xff],
    );
    assert_eq!(decode_rgba(&recolour_radar_png(&deep))[0], [17, 146, 43, 246]);
}

#[test]
fn tiles_over_the_pixel_cap_are_returned_unchanged() {
    let big = encode_raw(513, 512, png::ColorType::Rgba, png::BitDepth::Eight, &vec![0u8; 513 * 512 * 4]);
    assert_eq!(recolour_radar_png(&big), big);
    let ok = encode_raw(512, 512, png::ColorType::Rgba, png::BitDepth::Eight, &vec![0u8; 512 * 512 * 4]);
    assert!(is_png(&recolour_radar_png(&ok)));
}
