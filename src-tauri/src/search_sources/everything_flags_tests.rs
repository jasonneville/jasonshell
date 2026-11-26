//! RS-39: the Everything SDK only fills highlighted file names when
//! EVERYTHING_REQUEST_HIGHLIGHTED_FILE_NAME (0x2000) is requested.
//! Contract: `everything_ffi::request_flags(sort: EverythingSortMode) -> u32` computes the flags
//! passed to `Everything_SetRequestFlags`.

use super::request_flags;
use crate::settings::EverythingSortMode;

const FULL_PATH_AND_FILE_NAME: u32 = 0x0000_0004;
const RUN_COUNT: u32 = 0x0000_0400;
const HIGHLIGHTED_FILE_NAME: u32 = 0x0000_2000;

#[test]
fn run_count_sort_requests_highlight_path_and_run_count() {
    let flags = request_flags(EverythingSortMode::RunCountDesc);
    assert_eq!(
        flags & HIGHLIGHTED_FILE_NAME,
        HIGHLIGHTED_FILE_NAME,
        "flags={flags:#x}"
    );
    assert_eq!(flags & FULL_PATH_AND_FILE_NAME, FULL_PATH_AND_FILE_NAME);
    assert_eq!(flags & RUN_COUNT, RUN_COUNT);
}

#[test]
fn other_sorts_request_highlight_and_path_without_run_count() {
    for sort in [
        EverythingSortMode::NameAsc,
        EverythingSortMode::PathAsc,
        EverythingSortMode::DateModifiedDesc,
    ] {
        let flags = request_flags(sort);
        assert_eq!(
            flags & HIGHLIGHTED_FILE_NAME,
            HIGHLIGHTED_FILE_NAME,
            "{sort:?} flags={flags:#x}"
        );
        assert_eq!(flags & FULL_PATH_AND_FILE_NAME, FULL_PATH_AND_FILE_NAME);
        assert_eq!(
            flags & RUN_COUNT,
            0,
            "{sort:?}: run count only for RunCountDesc"
        );
    }
}

#[test]
fn flags_are_exactly_the_documented_set() {
    assert_eq!(
        request_flags(EverythingSortMode::RunCountDesc),
        FULL_PATH_AND_FILE_NAME | RUN_COUNT | HIGHLIGHTED_FILE_NAME
    );
    assert_eq!(
        request_flags(EverythingSortMode::NameAsc),
        FULL_PATH_AND_FILE_NAME | HIGHLIGHTED_FILE_NAME
    );
}
