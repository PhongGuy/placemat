//! The pure parts of the file lifecycle: the title, the extension, the decisions and the texts.

use placemat_app::lifecycle::title;

#[test]
fn the_title_names_the_board_and_marks_unsaved_changes() {
    assert_eq!(title(None, false, false), "Placemat");
    assert_eq!(title(None, false, true), "Untitled - Placemat");
    assert_eq!(title(None, true, true), "*Untitled - Placemat");
    assert_eq!(title(Some("a.board"), false, true), "a.board - Placemat");
    assert_eq!(title(Some("a.board"), true, true), "*a.board - Placemat");
}

#[test]
fn a_hostile_name_is_cleaned_in_the_title() {
    assert_eq!(
        title(Some("a\u{202e}b.board"), false, true),
        "a<U+202E>b.board - Placemat"
    );
    assert_eq!(
        title(Some("a\nb.board"), false, true),
        "a b.board - Placemat"
    );
}
