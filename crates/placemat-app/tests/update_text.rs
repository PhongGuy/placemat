//! The words the user sees about updates: the notice per state and reason, and the README's
//! account of what the check sends.

use placemat_app::updates::{
    GroupLines, Notice, NoticeButton, issue_id, item_id, notes_body, notice_buttons, notice_text,
    release_id,
};
use placemat_core::update::{Reason, ReleaseNotes};

#[test]
fn notice_text_per_state_and_reason() {
    assert_eq!(
        notice_text(&Notice::Offered("1.2.0")),
        "Placemat 1.2.0 is available."
    );
    assert_eq!(
        notice_text(&Notice::Downloading("1.2.0")),
        "Downloading Placemat 1.2.0\u{2026}"
    );
    assert_eq!(
        notice_text(&Notice::Ready("1.2.0")),
        "Placemat 1.2.0 installs when you quit."
    );
    assert_eq!(
        notice_text(&Notice::DownloadFailed {
            version: "1.2.0",
            retry: true
        }),
        "Could not download Placemat 1.2.0."
    );
    assert_eq!(
        notice_text(&Notice::DownloadFailed {
            version: "1.2.0",
            retry: false
        }),
        "The Placemat 1.2.0 download failed its check; get it from the download page."
    );
    let howto = |reason| {
        notice_text(&Notice::HowTo {
            version: "1.2.0",
            reason,
        })
    };
    let but = "Placemat 1.2.0 is available, but";
    let cases = [
        (
            Reason::SourceBuild,
            "this copy was built from source, so download releases by hand.",
        ),
        (
            Reason::SystemPackage,
            "this copy was installed by your package manager; download the new .deb.",
        ),
        (
            Reason::ReadOnlyVolume,
            "this copy runs from the disk image; move Placemat to Applications first.",
        ),
        (
            Reason::Translocated,
            "macOS runs this copy from a temporary location; move Placemat to Applications first.",
        ),
        (
            Reason::Unrecognised,
            "the updater does not manage this install layout.",
        ),
    ];
    for (reason, rest) in cases {
        assert_eq!(howto(Some(reason)), format!("{but} {rest}"), "{reason:?}");
    }
    assert_eq!(
        howto(None),
        "Placemat 1.2.0 is available; download it from the release page."
    );
}

#[test]
fn a_failed_download_offers_retry_only_when_retryable() {
    use NoticeButton::{DownloadPage, Later, Retry};
    let failed = |retry| {
        notice_buttons(&Notice::DownloadFailed {
            version: "1.2.0",
            retry,
        })
    };
    assert_eq!(failed(true), [Retry, DownloadPage, Later]);
    assert_eq!(failed(false), [DownloadPage, Later]);
    assert_eq!((Retry.id(), Retry.label()), ("update-retry", "Retry"));
}

#[test]
fn each_notice_offers_its_buttons() {
    use NoticeButton::{DownloadPage, Install, Later, Restart};
    assert_eq!(notice_buttons(&Notice::Offered("1.2.0")), [Install, Later]);
    assert_eq!(notice_buttons(&Notice::Downloading("1.2.0")), []);
    assert_eq!(notice_buttons(&Notice::Ready("1.2.0")), [Restart, Later]);
    let howto = Notice::HowTo {
        version: "1.2.0",
        reason: None,
    };
    assert_eq!(notice_buttons(&howto), [DownloadPage, Later]);
    let named = [Install, Restart, DownloadPage, Later].map(|b| (b.id(), b.label()));
    assert_eq!(
        named,
        [
            ("update-install", "Install"),
            ("update-restart", "Restart now"),
            ("update-download-page", "Download page"),
            ("update-later", "Later"),
        ]
    );
}

#[test]
fn notice_text_cleans_the_version() {
    let dirty = "1.2.0\n\u{202E}x";
    for notice in [
        Notice::Offered(dirty),
        Notice::ReadyAtLast(dirty),
        Notice::OthersOpen(dirty),
    ] {
        let text = notice_text(&notice);
        assert!(!text.contains('\n'), "{text}");
        assert!(text.contains("<U+202E>"), "{text}");
    }
}

#[test]
fn the_readme_says_what_the_update_check_sends_and_how_to_stop_it() {
    let readme = include_str!("../../../README.md");
    for needle in [
        "every 24 hours",
        "IP address",
        "placemat/<version>",
        "PLACEMAT_NO_UPDATE_CHECK=1",
    ] {
        assert!(readme.contains(needle), "README.md lacks {needle:?}");
    }
}

const TWO: &[u8] = br#"{"schema":1,"releases":[
  {"version":"0.3.0","previous":"0.2.0","date":"2026-12-20",
   "groups":[{"kind":"features","title":"New features",
              "items":[{"text":"Draw arrows","pr":123},{"text":"Snap"}]}]},
  {"version":"0.2.0","previous":"0.1.0","intro":"Boards.",
   "groups":[{"kind":"fixes","title":"","items":[{"text":"No crash","pr":7}]}]}]}"#;

/// The changes of `g`, without the issues under them.
fn texts(g: &GroupLines) -> Vec<&str> {
    g.items.iter().map(|i| i.text.as_str()).collect()
}

#[test]
fn the_body_lists_each_newer_release_with_its_groups() {
    let notes = ReleaseNotes::parse(TWO).unwrap();
    let body = notes_body(&notes, "0.1.0");
    assert!(!body.older, "0.2.0 follows the install");
    let [a, b] = body.releases.as_slice() else {
        panic!("{body:?}")
    };
    assert_eq!(a.heading, "Placemat 0.3.0 (2026-12-20)");
    assert_eq!(a.intro, None);
    assert_eq!(a.groups.len(), 1);
    assert_eq!(a.groups[0].title, "New features");
    assert_eq!(
        texts(&a.groups[0]),
        ["\u{2022} Draw arrows (#123)", "\u{2022} Snap"]
    );
    assert_eq!(b.heading, "Placemat 0.2.0");
    assert_eq!(b.intro.as_deref(), Some("Boards."));
    assert_eq!(
        b.groups[0].title, "Fixes",
        "an empty title falls back to the kind's"
    );
    assert_eq!(texts(&b.groups[0]), ["\u{2022} No crash (#7)"]);
}

#[test]
fn a_change_carries_the_issues_it_fixed_under_it() {
    let json = "{\"schema\":1,\"releases\":[{\"version\":\"0.5.0\",\"groups\":[{\"kind\":\"fixes\",\
                \"items\":[{\"text\":\"Safer updates\",\"pr\":473,\"issues\":[\
                {\"text\":\"Updating works\",\"issue\":454},\
                {\"text\":\"No older\u{202E} install\"}]},\
                {\"text\":\"Alone\",\"pr\":484}]}]}]}";
    let notes = ReleaseNotes::parse(json.as_bytes()).unwrap();
    let body = notes_body(&notes, "0.4.0");
    let [first, second] = body.releases[0].groups[0].items.as_slice() else {
        panic!("{body:?}")
    };
    assert_eq!(first.text, "\u{2022} Safer updates (#473)");
    assert_eq!(
        first.issues,
        [
            "\u{2022} Updating works (#454)",
            "\u{2022} No older<U+202E> install"
        ]
    );
    assert_eq!(second.text, "\u{2022} Alone (#484)");
    assert!(second.issues.is_empty(), "{second:?}");
}

#[test]
fn a_gap_before_the_oldest_listed_release_offers_the_release_page() {
    let notes = ReleaseNotes::parse(TWO).unwrap();
    let gap = notes_body(&notes, "0.0.5");
    assert!(gap.older, "0.1.0 is missing between the install and 0.2.0");
    assert_eq!(gap.releases.len(), 2);
    let between = notes_body(&notes, "0.2.0");
    assert!(!between.older);
    assert_eq!(between.releases.len(), 1);
    let odd = notes_body(&notes, "dev");
    assert!(
        odd.older,
        "an install that is not semver cannot tell what is missing"
    );
    assert_eq!(odd.releases.len(), 2);
}

#[test]
fn release_ids_count_from_the_newest() {
    assert_eq!(release_id(0), "update-notes-release:0");
    assert_eq!(release_id(11), "update-notes-release:11");
}

#[test]
fn item_and_issue_ids_name_their_release_and_change() {
    assert_eq!(item_id(1, 12), "update-notes-item:1:12");
    assert_eq!(issue_id(1, 12, 3), "update-notes-issue:1:12:3");
}

#[test]
fn hidden_code_points_reach_the_body_as_visible_tags() {
    let json = "{\"schema\":1,\"releases\":[{\"version\":\"0.3.0\",\"groups\":[{\"kind\":\"other\",\
                \"items\":[{\"text\":\"evil\u{202E}txt\"}]}]}]}";
    let notes = ReleaseNotes::parse(json.as_bytes()).unwrap();
    let body = notes_body(&notes, "0.1.0");
    assert_eq!(
        texts(&body.releases[0].groups[0]),
        ["\u{2022} evil<U+202E>txt"]
    );
}

#[test]
fn a_windows_update_names_the_last_window_and_the_open_ones() {
    assert_eq!(
        notice_text(&Notice::ReadyAtLast("1.2.0")),
        "Placemat 1.2.0 installs when you quit your last window."
    );
    assert_eq!(
        notice_text(&Notice::OthersOpen("1.2.0")),
        "Placemat 1.2.0 is ready. Close your other Placemat windows, then choose Restart now. \
         If you see none, someone else signed in to this computer may have one open, or one \
         has stopped responding."
    );
    for notice in [Notice::ReadyAtLast("1.2.0"), Notice::OthersOpen("1.2.0")] {
        assert_eq!(notice.version(), "1.2.0");
        assert_eq!(
            notice_buttons(&notice),
            [NoticeButton::Restart, NoticeButton::Later]
        );
    }
}
