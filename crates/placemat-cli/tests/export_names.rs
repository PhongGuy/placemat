//! Names Windows reads as a board although their text does not end in `.board`.

use placemat_cli::export::{check_output, windows_name};

#[test]
fn a_name_is_cut_down_to_the_file_windows_opens() {
    let rows = [
        ("x.board", "x.board"),
        ("x.board.", "x.board"),
        ("x.board ", "x.board"),
        ("x.board. . ..", "x.board"),
        ("x.board::$DATA", "x.board"),
        ("x.board:notes", "x.board"),
        ("x.board :s", "x.board"),
        (".board.", ".board"),
        ("x.png:y.board", "x.png"),
        ("a b.c.svg", "a b.c.svg"),
        (" x.board", " x.board"),
        ("", ""),
    ];
    for (typed, want) in rows {
        assert_eq!(windows_name(typed), want, "{typed:?}");
    }
}

/// Only Windows reads these as `x.board`; elsewhere each is a file of its own.
#[test]
fn the_cut_decides_what_is_a_board_on_windows_only() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["x.board.", "x.board ", "x.board::$DATA", ".BOARD."] {
        let out = dir.path().join(name);
        let refused = check_output(&out).err().is_some_and(|r| {
            r.to_string()
                .ends_with("is a board; an export never replaces one")
        });
        assert_eq!(refused, cfg!(windows), "{name:?}");
    }
}
