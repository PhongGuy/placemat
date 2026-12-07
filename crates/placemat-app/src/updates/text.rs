//! The words and buttons of the update notice.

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
        Notice::Ready(_) => &[Restart, Later],
        Notice::DownloadFailed { retry: true, .. } => &[Retry, DownloadPage, Later],
        Notice::DownloadFailed { retry: false, .. } | Notice::HowTo { .. } => {
            &[DownloadPage, Later]
        }
    }
}
