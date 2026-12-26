//! The update notice's states over the plain model the app keeps in a global: what a check
//! result shows, what Install downloads, and what stays armed for quit.

use std::path::PathBuf;

use placemat_app::updates::{Failed, Notice, Offer, UpdateModel};
use placemat_core::update::{CheckError, Format, InstallKind, Reason};

type Model = UpdateModel<&'static str, &'static str>;

fn appimage() -> InstallKind {
    InstallKind::AppImage(PathBuf::from("/opt/Placemat.AppImage"))
}

/// A successful check offering `version` as `format`; the payload is the version itself.
fn found(version: &'static str, format: Format) -> Result<Option<Offer<&'static str>>, CheckError> {
    Ok(Some(Offer::new(version, format, version)))
}

#[test]
fn install_offered_only_when_kind_accepts_format() {
    let mut m = Model::new(appimage());
    assert_eq!(m.notice(), None, "nothing before a check");
    m.checked(found("1.2.0", Format::AppImage));
    assert_eq!(m.notice(), Some(Notice::Offered("1.2.0")));
    assert_eq!(
        m.start_download(),
        Some("1.2.0"),
        "Install downloads the offer"
    );
    assert_eq!(m.notice(), Some(Notice::Downloading("1.2.0")));
    assert_eq!(m.start_download(), None, "one download at a time");
    for (kind, format) in [
        (
            InstallKind::MacApp(PathBuf::from("/Applications/Placemat.app")),
            Format::App,
        ),
        (InstallKind::WindowsNsis, Format::Nsis),
    ] {
        let mut m = Model::new(kind);
        m.checked(found("1.2.0", format));
        assert_eq!(m.notice(), Some(Notice::Offered("1.2.0")), "{format:?}");
    }
}

#[test]
fn notowned_and_wrong_format_give_howto() {
    for reason in [
        Reason::SourceBuild,
        Reason::SystemPackage,
        Reason::ReadOnlyVolume,
        Reason::Translocated,
        Reason::Unrecognised,
    ] {
        let mut m = Model::new(InstallKind::NotOwned(reason));
        m.checked(found("1.2.0", Format::AppImage));
        let want = Notice::HowTo {
            version: "1.2.0",
            reason: Some(reason),
        };
        assert_eq!(m.notice(), Some(want));
        assert_eq!(m.start_download(), None, "{reason:?} must never download");
        assert!(m.take_armed().is_none(), "{reason:?} armed an install");
    }
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::App));
    assert_eq!(
        m.notice(),
        Some(Notice::HowTo {
            version: "1.2.0",
            reason: None
        })
    );
    assert_eq!(
        m.start_download(),
        None,
        "a refused format must never download"
    );
}

#[test]
fn later_hides_for_session_and_ticks_stay_quiet() {
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    m.later();
    assert_eq!(m.notice(), None);
    assert!(!m.should_check(), "a dismissed notice needs no more checks");
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), None, "a later tick brought the notice back");
    assert_eq!(
        m.start_download(),
        None,
        "a dismissed offer cannot be installed"
    );

    let mut m = Model::new(InstallKind::NotOwned(Reason::SystemPackage));
    m.checked(found("1.2.0", Format::AppImage));
    m.later();
    m.checked(found("1.2.0", Format::AppImage));
    assert_eq!(m.notice(), None, "the how-to came back");

    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    assert!(m.start_download().is_some(), "an offered release downloads");
    m.downloaded(Err(Failed::Retryable));
    let failed = Notice::DownloadFailed {
        version: "1.2.0",
        retry: true,
    };
    assert_eq!(m.notice(), Some(failed));
    assert!(!m.should_check(), "a failed download needs no more checks");
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), Some(failed), "a tick hid the failure");
    m.later();
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), None, "the failure came back");
}

#[test]
fn a_failed_or_empty_check_changes_nothing() {
    let mut m = Model::new(appimage());
    m.checked(Err(CheckError::Offline("connection refused".into())));
    m.checked(Err(CheckError::Http(503)));
    m.checked(Ok(None));
    assert_eq!(m.notice(), None);
    assert!(m.should_check(), "the next tick retries");
    m.checked(found("1.2.0", Format::AppImage));
    m.checked(Err(CheckError::Timeout));
    m.checked(Ok(None));
    assert_eq!(
        m.notice(),
        Some(Notice::Offered("1.2.0")),
        "a quiet tick hid the offer"
    );
    assert_eq!(m.start_download(), Some("1.2.0"));
}

#[test]
fn a_newer_tick_replaces_the_offer() {
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    assert!(m.should_check(), "an open offer keeps checking");
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), Some(Notice::Offered("1.3.0")));
    assert_eq!(
        m.start_download(),
        Some("1.3.0"),
        "Install downloads the offer it shows"
    );
}

#[test]
fn a_tick_while_downloading_changes_nothing() {
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    assert_eq!(m.start_download(), Some("1.2.0"));
    assert!(!m.should_check(), "no check while downloading");
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), Some(Notice::Downloading("1.2.0")));
    m.downloaded(Ok("staged-1.2.0"));
    assert_eq!(
        m.notice(),
        Some(Notice::Ready("1.2.0")),
        "the 1.2.0 download landed"
    );
}

#[test]
fn ready_skips_further_checks() {
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    assert!(m.start_download().is_some(), "an offered release downloads");
    m.downloaded(Ok("staged-1.2.0"));
    assert_eq!(m.notice(), Some(Notice::Ready("1.2.0")));
    assert!(!m.should_check(), "no check while an install is armed");
    m.checked(found("1.3.0", Format::AppImage));
    assert_eq!(m.notice(), Some(Notice::Ready("1.2.0")));
    m.later();
    assert_eq!(m.notice(), None);
    let armed = m.take_armed().expect("Later keeps the install armed");
    assert_eq!(armed.staged, "staged-1.2.0");
    assert!(!armed.restart, "Later is not Restart now");
    assert_eq!(armed.reopen, None);
}

#[test]
fn restart_now_arms_the_relaunch_only_when_ready() {
    let mut m = Model::new(appimage());
    assert!(!m.restart_now(None), "nothing offered");
    m.checked(found("1.2.0", Format::AppImage));
    assert!(!m.restart_now(None), "nothing staged");
    assert!(m.start_download().is_some(), "an offered release downloads");
    m.downloaded(Ok("staged-1.2.0"));
    let board = PathBuf::from("/boards/a.board");
    assert!(m.restart_now(Some(board.clone())), "it is staged");
    let armed = m.take_armed().expect("armed");
    assert!(armed.restart, "Restart now was pressed");
    assert_eq!(armed.reopen, Some(board));
    assert!(m.take_armed().is_none(), "an install is taken once");
}

#[test]
fn install_outside_an_offer_changes_nothing() {
    let mut downloading = Model::new(appimage());
    downloading.checked(found("1.2.0", Format::AppImage));
    assert!(
        downloading.start_download().is_some(),
        "an offered release downloads"
    );

    let mut ready = Model::new(appimage());
    ready.checked(found("1.2.0", Format::AppImage));
    assert!(
        ready.start_download().is_some(),
        "an offered release downloads"
    );
    ready.downloaded(Ok("staged-1.2.0"));

    let mut failed = Model::new(appimage());
    failed.checked(found("1.2.0", Format::AppImage));
    assert!(
        failed.start_download().is_some(),
        "an offered release downloads"
    );
    failed.downloaded(Err(Failed::Final));

    for (name, mut m) in [
        ("downloading", downloading),
        ("ready", ready),
        ("failed", failed),
    ] {
        let before = format!("{:?}", m.notice());
        assert_eq!(m.start_download(), None, "{name} started a download");
        assert_eq!(format!("{:?}", m.notice()), before, "{name} notice moved");
    }
}

/// A model whose 1.2.0 AppImage download has just failed as `how`.
fn failed(how: Failed) -> Model {
    let mut m = Model::new(appimage());
    m.checked(found("1.2.0", Format::AppImage));
    assert_eq!(m.start_download(), Some("1.2.0"), "the offer downloads");
    m.downloaded(Err(how));
    m
}

#[test]
fn a_retryable_failure_retries_the_same_offer() {
    let mut m = failed(Failed::Retryable);
    assert_eq!(
        m.notice(),
        Some(Notice::DownloadFailed {
            version: "1.2.0",
            retry: true
        })
    );
    assert_eq!(
        m.start_download(),
        Some("1.2.0"),
        "Retry downloads the offer"
    );
    assert_eq!(m.notice(), Some(Notice::Downloading("1.2.0")));
    assert_eq!(m.start_download(), None, "one download at a time");
    m.downloaded(Ok("staged-1.2.0"));
    assert_eq!(m.notice(), Some(Notice::Ready("1.2.0")));
    assert_eq!(m.take_armed().expect("armed").staged, "staged-1.2.0");
}

#[test]
fn a_final_failure_offers_no_retry() {
    let mut m = failed(Failed::Final);
    let want = Notice::DownloadFailed {
        version: "1.2.0",
        retry: false,
    };
    assert_eq!(m.notice(), Some(want));
    assert_eq!(m.start_download(), None, "a final failure downloaded again");
    assert_eq!(m.notice(), Some(want), "the failure moved");
}

#[test]
fn a_dismissed_failure_does_not_retry() {
    let mut m = failed(Failed::Retryable);
    m.later();
    assert_eq!(m.start_download(), None);
    assert_eq!(m.notice(), None);
}

#[test]
fn a_failed_download_stops_the_feed_checks() {
    for how in [Failed::Retryable, Failed::Final] {
        let m = failed(how);
        assert!(!m.should_check(), "{how:?} re-opened the feed checks");
    }
}

#[test]
fn every_notice_names_its_version() {
    let notices = [
        Notice::Offered("1.2.0"),
        Notice::Downloading("1.2.0"),
        Notice::Ready("1.2.0"),
        Notice::DownloadFailed {
            version: "1.2.0",
            retry: true,
        },
        Notice::HowTo {
            version: "1.2.0",
            reason: None,
        },
    ];
    for n in notices {
        assert_eq!(n.version(), "1.2.0", "{n:?}");
    }
}

#[test]
fn a_check_that_is_not_taken_reports_false() {
    let mut m = Model::new(appimage());
    assert!(
        m.checked(found("1.2.0", Format::AppImage)),
        "idle takes the offer"
    );
    assert!(
        m.checked(found("1.3.0", Format::AppImage)),
        "an offer is replaced"
    );
    assert!(!m.checked(Ok(None)), "an empty check is not an offer");

    let mut downloading = Model::new(appimage());
    downloading.checked(found("1.2.0", Format::AppImage));
    assert_eq!(downloading.start_download(), Some("1.2.0"));
    let mut ready = Model::new(appimage());
    ready.checked(found("1.2.0", Format::AppImage));
    ready.start_download();
    ready.downloaded(Ok("staged-1.2.0"));
    let mut dismissed = Model::new(appimage());
    dismissed.checked(found("1.2.0", Format::AppImage));
    dismissed.later();
    for (name, mut m) in [
        ("downloading", downloading),
        ("ready", ready),
        ("failed", failed(Failed::Retryable)),
        ("dismissed", dismissed),
    ] {
        let before = format!("{:?}", m.notice());
        assert!(
            !m.checked(found("1.4.0", Format::AppImage)),
            "{name} took it"
        );
        assert_eq!(format!("{:?}", m.notice()), before, "{name} notice moved");
    }
}

/// A model whose 1.2.0 download for `kind`, packaged as `format`, is staged.
fn staged_as(kind: InstallKind, format: Format) -> Model {
    let mut m = Model::new(kind);
    m.checked(found("1.2.0", format));
    assert!(m.start_download().is_some(), "the kind accepts its format");
    m.downloaded(Ok("staged"));
    m
}

#[test]
fn a_windows_install_waits_for_the_last_window() {
    let m = staged_as(InstallKind::WindowsNsis, Format::Nsis);
    assert_eq!(m.notice(), Some(Notice::ReadyAtLast("1.2.0")));
    let m = staged_as(appimage(), Format::AppImage);
    assert_eq!(m.notice(), Some(Notice::Ready("1.2.0")));
}

#[test]
fn a_refused_restart_says_so_and_leaves_the_update_armed_without_a_relaunch() {
    let mut m = staged_as(InstallKind::WindowsNsis, Format::Nsis);
    m.others_open(true);
    assert_eq!(m.notice(), Some(Notice::OthersOpen("1.2.0")));
    assert!(m.is_ready());
    let armed = m.take_armed().unwrap();
    assert!(!armed.restart);
    assert!(!m.is_ready());
}

#[test]
fn others_open_means_nothing_without_a_staged_update() {
    let mut m = Model::new(InstallKind::WindowsNsis);
    m.others_open(true);
    assert!(!m.is_ready());
    assert_eq!(m.notice(), None);
}

#[test]
fn a_look_that_finds_no_other_window_ends_the_refusal() {
    let mut m = staged_as(InstallKind::WindowsNsis, Format::Nsis);
    m.others_open(true);
    m.others_open(false);
    assert_eq!(m.notice(), Some(Notice::ReadyAtLast("1.2.0")));
}
