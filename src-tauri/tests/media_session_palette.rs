//! D1 duotone island panel: the pure album-art palette (`src-tauri/src/media_session/palette.rs`).
//!
//! # Seam the production code must provide
//!
//! `palette.rs` is `std` only plus the DTO in `super::model` (`ArtPalette { pub dominant: String, pub secondary:
//! String }`), so this test includes both files by path at the crate root (like `media_session_model.rs`).
//! `palette.rs` must therefore reach the DTO as `super::model::ArtPalette`, never `crate::media_session::model`.
//!
//! * `pub fn extract_palette(rgba: &[u8], width: u32, height: u32) -> Option<ArtPalette>`
//!   - `None` for a zero width/height, a buffer whose length is not `w * h * 4`, or art whose every pixel has
//!     alpha < 128 (alpha 128 and above counts).
//!   - dominant: the most populous quantised colour, weighted toward chromatic buckets so a grey frame does not beat
//!     a real hue that covers a meaningful share (>= ~15%).
//!   - secondary: the most populous bucket clearly distinct from the dominant; single-colour art falls back to the
//!     dominant darkened (~x0.35).
//!   - deterministic (independent of pixel order and call count); both colours are lowercase `#rrggbb`.
#![allow(dead_code)]
#[path = "../src/media_session/model.rs"]
mod model;
#[path = "../src/media_session/palette.rs"]
mod palette;

use palette::extract_palette;

type Rgb = (u8, u8, u8);

/// `parts` is a list of (colour, alpha, pixel count); pixels are laid out in that order in a `count x 1` image.
fn image(parts: &[(Rgb, u8, usize)]) -> (Vec<u8>, u32, u32) {
    let mut data = Vec::new();
    let mut pixels = 0usize;
    for &((r, g, b), a, count) in parts {
        for _ in 0..count {
            data.extend_from_slice(&[r, g, b, a]);
        }
        pixels += count;
    }
    (data, pixels as u32, 1)
}

fn run(parts: &[(Rgb, u8, usize)]) -> Option<(String, String)> {
    let (data, w, h) = image(parts);
    extract_palette(&data, w, h).map(|p| (p.dominant, p.secondary))
}

fn parse(hex: &str) -> Rgb {
    assert!(is_hex(hex), "`{hex}` must be lowercase #rrggbb");
    let n = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    (n(1), n(3), n(5))
}

fn is_hex(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn near(actual: Rgb, expected: Rgb, tolerance: i32) -> bool {
    let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs();
    d(actual.0, expected.0) <= tolerance
        && d(actual.1, expected.1) <= tolerance
        && d(actual.2, expected.2) <= tolerance
}

fn luma(c: Rgb) -> f64 {
    0.2126 * f64::from(c.0) + 0.7152 * f64::from(c.1) + 0.0722 * f64::from(c.2)
}

const RED: Rgb = (220, 30, 30);
const BLUE: Rgb = (30, 40, 220);
const GREY: Rgb = (128, 128, 128);

#[test]
fn none_for_zero_dimensions() {
    assert!(extract_palette(&[], 0, 0).is_none());
    assert!(extract_palette(&[0, 0, 0, 255], 0, 1).is_none());
    assert!(extract_palette(&[0, 0, 0, 255], 1, 0).is_none());
    assert!(extract_palette(&[0; 16], 0, 4).is_none());
}

#[test]
fn none_for_a_buffer_that_does_not_match_the_dimensions() {
    assert!(extract_palette(&[], 1, 1).is_none(), "empty buffer");
    assert!(
        extract_palette(&[255, 0, 0, 255], 2, 1).is_none(),
        "too short"
    );
    assert!(
        extract_palette(&[255; 12], 2, 1).is_none(),
        "one pixel too many"
    );
    assert!(extract_palette(&[255; 7], 1, 2).is_none(), "ragged length");
    assert!(
        extract_palette(&[255; 5], 1, 1).is_none(),
        "one byte too many"
    );
    // Dimensions whose product overflows u32 must not panic.
    assert!(extract_palette(&[255; 4], u32::MAX, u32::MAX).is_none());
}

#[test]
fn none_when_every_pixel_is_transparent() {
    assert!(run(&[(RED, 0, 16)]).is_none());
    assert!(
        run(&[(RED, 127, 16), (BLUE, 0, 16)]).is_none(),
        "alpha 127 is still transparent"
    );
}

#[test]
fn alpha_128_counts_as_opaque_enough() {
    let (dominant, _) = run(&[(RED, 128, 8)]).expect("alpha 128 counts");
    assert!(near(parse(&dominant), RED, 16), "{dominant}");
}

#[test]
fn transparent_pixels_are_ignored_even_when_they_are_the_majority() {
    let (dominant, _) = run(&[(RED, 0, 90), (BLUE, 255, 10)]).expect("some opaque pixels");
    assert!(
        near(parse(&dominant), BLUE, 16),
        "{dominant} should be the opaque blue, not the hidden red"
    );
}

#[test]
fn a_single_pixel_is_enough() {
    let palette = run(&[(RED, 255, 1)]).expect("1x1 art");
    assert!(is_hex(&palette.0) && is_hex(&palette.1));
}

#[test]
fn output_is_always_lowercase_seven_char_hex() {
    for parts in [
        vec![(RED, 255, 10)],
        vec![(RED, 255, 5), (BLUE, 255, 5)],
        vec![((255, 255, 255), 255, 4), ((0, 0, 0), 255, 4)],
        vec![((171, 205, 239), 255, 7), ((18, 52, 86), 255, 3)],
    ] {
        let (dominant, secondary) = run(&parts).unwrap();
        assert!(is_hex(&dominant), "{dominant}");
        assert!(is_hex(&secondary), "{secondary}");
    }
}

#[test]
fn single_colour_art_darkens_the_dominant_for_the_secondary() {
    let (dominant, secondary) = run(&[(RED, 255, 64)]).unwrap();
    let (d, s) = (parse(&dominant), parse(&secondary));
    assert!(
        near(d, RED, 16),
        "dominant {dominant} should be the art colour"
    );
    assert_ne!(
        dominant, secondary,
        "secondary must differ from the dominant"
    );
    assert!(
        s.0 <= d.0 && s.1 <= d.1 && s.2 <= d.2,
        "{secondary} must be a darker {dominant}"
    );
    assert!(
        luma(s) < luma(d) * 0.6,
        "secondary {secondary} must be clearly darker than {dominant}"
    );
}

#[test]
fn single_white_art_still_yields_a_darker_distinct_secondary() {
    let (dominant, secondary) = run(&[((255, 255, 255), 255, 16)]).unwrap();
    assert_ne!(dominant, secondary);
    assert!(luma(parse(&secondary)) < luma(parse(&dominant)));
}

#[test]
fn single_black_art_does_not_panic_and_stays_hex() {
    let (dominant, secondary) = run(&[((0, 0, 0), 255, 16)]).unwrap();
    assert!(is_hex(&dominant) && is_hex(&secondary));
}

#[test]
fn dominant_is_the_most_populous_colour_and_secondary_the_most_populous_distinct_one() {
    let green: Rgb = (30, 200, 60);
    let (dominant, secondary) = run(&[(RED, 255, 50), (BLUE, 255, 30), (green, 255, 20)]).unwrap();
    assert!(near(parse(&dominant), RED, 20), "{dominant}");
    assert!(near(parse(&secondary), BLUE, 20), "{secondary}");
}

#[test]
fn a_near_duplicate_shade_is_not_picked_as_the_secondary() {
    let near_red: Rgb = (226, 36, 36);
    let (dominant, secondary) =
        run(&[(RED, 255, 60), (near_red, 255, 30), (BLUE, 255, 10)]).unwrap();
    assert!(near(parse(&dominant), RED, 24), "{dominant}");
    let s = parse(&secondary);
    assert!(
        s.2 > s.0,
        "secondary {secondary} must be the clearly distinct blue, not a red shade"
    );
}

#[test]
fn a_strong_hue_beats_a_larger_grey_background() {
    // 70% grey, 30% red: the chromatic share is well above ~15%, so the hue wins.
    let (dominant, _) = run(&[(GREY, 255, 70), (RED, 255, 30)]).unwrap();
    assert!(
        near(parse(&dominant), RED, 24),
        "{dominant} should be the red hue, not the grey frame"
    );
    // Also at the share boundary region (20%), comfortably above 15%.
    let (dominant, _) = run(&[(GREY, 255, 80), (BLUE, 255, 20)]).unwrap();
    assert!(
        near(parse(&dominant), BLUE, 24),
        "{dominant} should be blue at a 20% share"
    );
}

#[test]
fn a_negligible_hue_does_not_beat_a_grey_background() {
    // 2% red is not a meaningful share: the grey stays dominant (weighting must not invent a hue from noise).
    let (dominant, _) = run(&[(GREY, 255, 98), (RED, 255, 2)]).unwrap();
    assert!(
        near(parse(&dominant), GREY, 24),
        "{dominant} should stay grey"
    );
}

#[test]
fn an_all_grey_image_keeps_the_grey_dominant() {
    let (dominant, secondary) = run(&[(GREY, 255, 50), ((40, 40, 40), 255, 50)]).unwrap();
    assert!(near(parse(&dominant), GREY, 24) || near(parse(&dominant), (40, 40, 40), 24));
    assert_ne!(dominant, secondary);
}

#[test]
fn identical_input_gives_identical_output() {
    let parts = [(RED, 255, 33), (BLUE, 255, 21), (GREY, 255, 17)];
    assert_eq!(run(&parts), run(&parts));
}

#[test]
fn the_result_does_not_depend_on_pixel_order() {
    let forward = [(RED, 255, 33), (BLUE, 255, 21), (GREY, 255, 17)];
    let reversed = [(GREY, 255, 17), (BLUE, 255, 21), (RED, 255, 33)];
    assert_eq!(run(&forward), run(&reversed));
}

#[test]
fn ties_resolve_the_same_way_regardless_of_order() {
    let a = [(RED, 255, 20), (BLUE, 255, 20)];
    let b = [(BLUE, 255, 20), (RED, 255, 20)];
    assert_eq!(
        run(&a),
        run(&b),
        "an exact tie must break on colour, not on pixel order"
    );
    assert_eq!(run(&a), run(&a));
}

#[test]
fn a_real_sized_gradient_thumbnail_does_not_panic() {
    let (w, h) = (48u32, 48u32);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[(x * 5) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255]);
        }
    }
    let palette = extract_palette(&data, w, h).expect("opaque gradient");
    assert!(is_hex(&palette.dominant) && is_hex(&palette.secondary));
}
