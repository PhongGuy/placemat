//! The What's new cache over plain payloads: one fetch per offered version, a result for a
//! replaced offer dropped, and a failure kept for the offer it belongs to.

use placemat_app::updates::{Notes, NotesView};

type Cache = Notes<&'static str, &'static str>;

#[test]
fn nothing_listed_means_no_button_and_no_fetch() {
    let mut n = Cache::new();
    assert!(!n.listed("99.0.0"), "nothing before an offer");
    assert_eq!(n.view(), None);
    n.offered("99.0.0", None);
    assert!(!n.listed("99.0.0"));
    assert_eq!(n.start(), None, "no notes listed, nothing to fetch");
    assert_eq!(n.view(), None);
}

#[test]
fn a_listed_offer_fetches_once_and_keeps_the_result() {
    let mut n = Cache::new();
    n.offered("99.0.0", Some("payload"));
    assert!(n.listed("99.0.0"));
    assert!(!n.listed("98.0.0"), "listed only for its own version");
    assert_eq!(
        n.view(),
        Some(NotesView::Loading),
        "unfetched reads as loading"
    );
    assert_eq!(n.start(), Some(("99.0.0".to_owned(), "payload")));
    assert_eq!(n.view(), Some(NotesView::Loading));
    assert_eq!(n.start(), None, "one fetch per offer");
    n.finished("99.0.0", Some("notes"));
    assert_eq!(n.view(), Some(NotesView::Loaded(&"notes")));
    assert_eq!(n.start(), None, "a loaded result is cached");
    n.offered("99.0.0", Some("payload"));
    assert_eq!(
        n.view(),
        Some(NotesView::Loaded(&"notes")),
        "the same offer again keeps the cache"
    );
}

#[test]
fn a_failed_fetch_stays_failed_for_that_offer() {
    let mut n = Cache::new();
    n.offered("99.0.0", Some("payload"));
    assert!(n.start().is_some());
    n.finished("99.0.0", None);
    assert_eq!(n.view(), Some(NotesView::Failed));
    assert_eq!(n.start(), None, "no second fetch after a failure");
    assert!(n.listed("99.0.0"), "the button stays to show the failure");
}

#[test]
fn a_result_for_a_replaced_offer_is_dropped() {
    let mut n = Cache::new();
    n.offered("99.0.0", Some("old"));
    assert_eq!(n.start(), Some(("99.0.0".to_owned(), "old")));
    n.offered("99.1.0", Some("new"));
    assert!(!n.listed("99.0.0"));
    n.finished("99.0.0", Some("stale"));
    assert_eq!(
        n.view(),
        Some(NotesView::Loading),
        "the stale result never lands"
    );
    assert_eq!(
        n.start(),
        Some(("99.1.0".to_owned(), "new")),
        "the new offer fetches its own"
    );
    n.finished("99.0.0", Some("stale"));
    assert_eq!(
        n.view(),
        Some(NotesView::Loading),
        "a late result for the old offer never lands on the new fetch"
    );
    n.finished("99.1.0", Some("fresh"));
    assert_eq!(n.view(), Some(NotesView::Loaded(&"fresh")));
}

#[test]
fn a_result_nobody_asked_for_is_ignored() {
    let mut n = Cache::new();
    n.offered("99.0.0", Some("payload"));
    n.finished("99.0.0", Some("unasked"));
    assert_eq!(
        n.view(),
        Some(NotesView::Loading),
        "not loading, so nothing lands"
    );
    n.offered("99.1.0", None);
    assert!(!n.listed("99.0.0") && !n.listed("99.1.0"));
    assert_eq!(n.view(), None);
}
