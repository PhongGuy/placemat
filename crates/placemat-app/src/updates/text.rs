//! The words and buttons of the update notice.

use placemat_core::update::ReleaseNotes;

use super::Notice;
use crate::viewer::notice::clean;

/// The notice's sentence for `notice`, with the version cleaned of newlines and hidden code
/// points. A how-to reason supplies its own clause; no reason means the release's format
/// cannot replace this install.
pub fn notice_text(notice: &Notice<'_>) -> String {
    match notice {
        Notice::Offered(v) => format!("Placemat {} is available.", clean(v)),
        Notice::Downloading(v) => format!("Downloading Placemat {}\u{2026}", clean(v)),
        Notice::Ready(v) => format!("Placemat {} installs when you quit.", clean(v)),
        Notice::ReadyAtLast(v) => format!(
            "Placemat {} installs when you quit your last window.",
            clean(v)
        ),
        Notice::OthersOpen(v) => format!(
            "Placemat {} is ready. Close your other Placemat windows, then choose Restart now. \
             If you see none, someone else signed in to this computer may have one open, or one \
             has stopped responding.",
            clean(v)
        ),
        Notice::DownloadFailed {
            version,
            retry: true,
        } => format!("Could not download Placemat {}.", clean(version)),
        Notice::DownloadFailed {
            version,
            retry: false,
        } => format!(
            "The Placemat {} download failed its check; get it from the download page.",
            clean(version)
        ),
        Notice::HowTo {
            version,
            reason: Some(reason),
        } => format!("Placemat {} is available, but {reason}.", clean(version)),
        Notice::HowTo {
            version,
            reason: None,
        } => format!(
            "Placemat {} is available; download it from the release page.",
            clean(version)
        ),
    }
}

/// A button the update notice can offer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeButton {
    /// Downloads the offered release.
    Install,
    /// Quits and relaunches into the staged release.
    Restart,
    /// Downloads the same offer again after a retryable failure.
    Retry,
    /// Opens the release page in the browser.
    DownloadPage,
    /// Hides the notice for the session.
    Later,
}

impl NoticeButton {
    /// The element and accessibility id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Install => "update-install",
            Self::Restart => "update-restart",
            Self::Retry => "update-retry",
            Self::DownloadPage => "update-download-page",
            Self::Later => "update-later",
        }
    }

    /// The visible label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Restart => "Restart now",
            Self::Retry => "Retry",
            Self::DownloadPage => "Download page",
            Self::Later => "Later",
        }
    }
}

/// The buttons `notice` offers, in display order; Retry only for a retryable failure.
pub fn notice_buttons(notice: &Notice<'_>) -> &'static [NoticeButton] {
    use NoticeButton::{DownloadPage, Install, Later, Restart, Retry};
    match notice {
        Notice::Offered(_) => &[Install, Later],
        Notice::Downloading(_) => &[],
        Notice::Ready(_) | Notice::ReadyAtLast(_) | Notice::OthersOpen(_) => &[Restart, Later],
        Notice::DownloadFailed { retry: true, .. } => &[Retry, DownloadPage, Later],
        Notice::DownloadFailed { retry: false, .. } | Notice::HowTo { .. } => {
            &[DownloadPage, Later]
        }
    }
}

/// One group of changes in the notes dialog.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLines {
    /// The group's title.
    pub title: String,
    /// The group's changes, in the notes' order.
    pub items: Vec<ItemLines>,
}

/// One change in the notes dialog.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemLines {
    /// The change's bulleted line, with its pull request number when present.
    pub text: String,
    /// One bulleted line per issue the change fixed, with its number when present.
    pub issues: Vec<String>,
}

/// One release in the notes dialog.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseLines {
    /// "Placemat X.Y.Z", with the date in brackets when the notes give one.
    pub heading: String,
    /// The release's opening sentence, if any.
    pub intro: Option<String>,
    /// The groups of changes, in the notes' order.
    pub groups: Vec<GroupLines>,
}

/// The words of the notes dialog.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesBody {
    /// The releases newer than the install, newest first.
    pub releases: Vec<ReleaseLines>,
    /// Whether some releases are missing and the dialog points at the release list.
    pub older: bool,
}

/// The dialog's words for the releases in `notes` newer than `installed`. Core has already
/// cleaned the text, so this only lays it out.
pub fn notes_body(notes: &ReleaseNotes, installed: &str) -> NotesBody {
    let between = notes.between(installed);
    let releases = between
        .releases()
        .iter()
        .map(|r| ReleaseLines {
            heading: match r.date() {
                Some(date) => format!("Placemat {} ({date})", r.version()),
                None => format!("Placemat {}", r.version()),
            },
            intro: r.intro().map(str::to_owned),
            groups: r
                .groups()
                .iter()
                .map(|g| GroupLines {
                    title: g.title().to_owned(),
                    items: g
                        .items()
                        .iter()
                        .map(|i| ItemLines {
                            text: bullet(i.text(), i.pr()),
                            issues: i
                                .issues()
                                .iter()
                                .map(|issue| bullet(issue.text(), issue.number()))
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    NotesBody {
        releases,
        older: between.older_on_release_page(),
    }
}

/// `text` as a bulleted line, with `number` in brackets when there is one.
fn bullet(text: &str, number: Option<u64>) -> String {
    match number {
        Some(n) => format!("\u{2022} {text} (#{n})"),
        None => format!("\u{2022} {text}"),
    }
}

/// The element id of the `n`th release in the dialog, counting from the newest.
pub fn release_id(n: usize) -> String {
    format!("update-notes-release:{n}")
}

/// The element id of a change's line: `item` counts from 0 over all groups of `release`.
pub fn item_id(release: usize, item: usize) -> String {
    format!("update-notes-item:{release}:{item}")
}

/// The element id of the line for the `issue`th issue under a change.
pub fn issue_id(release: usize, item: usize, issue: usize) -> String {
    format!("update-notes-issue:{release}:{item}:{issue}")
}
