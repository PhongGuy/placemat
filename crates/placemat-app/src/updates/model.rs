//! The update notice's states as plain Rust, generic over the download payload `A` and the
//! staged file `S` so tests can drive it without core's opaque types.

use std::mem;
use std::path::PathBuf;

use placemat_core::update::{CheckError, Format, InstallKind, Reason};

/// A release a check offered, paired with what Install downloads for it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer<A> {
    version: String,
    format: Format,
    payload: A,
}

impl<A> Offer<A> {
    /// An offer of `version`, packaged as `format`, downloaded through `payload`.
    pub fn new(version: impl Into<String>, format: Format, payload: A) -> Self {
        Self {
            version: version.into(),
            format,
            payload,
        }
    }

    /// The offered version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// How the offered release is packaged.
    pub fn format(&self) -> Format {
        self.format
    }
}

/// What the update notice shows, borrowed from the model.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<'a> {
    /// This version can be installed.
    Offered(&'a str),
    /// This version is downloading.
    Downloading(&'a str),
    /// This version is staged and installs at quit.
    Ready(&'a str),
    /// This version is staged and installs when the last window quits.
    ReadyAtLast(&'a str),
    /// Restart now was refused: this version waits for the other windows.
    OthersOpen(&'a str),
    /// This version failed to download.
    DownloadFailed {
        /// The offered version.
        version: &'a str,
        /// Whether downloading it again may succeed, so the notice offers Retry.
        retry: bool,
    },
    /// This version exists but the user installs it by hand.
    HowTo {
        /// The offered version.
        version: &'a str,
        /// Why the updater leaves this install alone, or `None` when the release's format
        /// cannot replace it.
        reason: Option<Reason>,
    },
}

impl<'a> Notice<'a> {
    /// The version this notice is about.
    pub fn version(&self) -> &'a str {
        match *self {
            Self::Offered(v)
            | Self::Downloading(v)
            | Self::Ready(v)
            | Self::ReadyAtLast(v)
            | Self::OthersOpen(v) => v,
            Self::DownloadFailed { version, .. } | Self::HowTo { version, .. } => version,
        }
    }
}

/// How a download failed: worth another try, or wrong in a way a retry cannot fix.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// A transient failure; Retry downloads the same offer again.
    Retryable,
    /// The server or the artifact is wrong; only the download page helps.
    Final,
}

/// A staged install for quit to swap in.
#[non_exhaustive]
#[derive(Debug)]
pub struct Armed<S> {
    /// The staged replacement.
    pub staged: S,
    /// Whether the user asked to relaunch after the install.
    pub restart: bool,
    /// The board to open again after the relaunch; `None` unless `restart`.
    pub reopen: Option<PathBuf>,
}

/// Where the notice stands. Offered covers the how-to too: the install kind decides which
/// one it shows, so a refused offer never downloads.
#[derive(Debug)]
enum State<A, S> {
    Idle,
    Offered(Offer<A>),
    Downloading(Offer<A>),
    Ready {
        version: String,
        staged: S,
        restart: bool,
        reopen: Option<PathBuf>,
        others_open: bool,
    },
    DownloadFailed {
        offer: Offer<A>,
        retry: bool,
    },
}

/// The update notice's state for one session.
#[derive(Debug)]
pub struct UpdateModel<A, S> {
    kind: InstallKind,
    state: State<A, S>,
    dismissed: bool,
}

impl<A, S> UpdateModel<A, S> {
    /// A model for an app installed as `kind`, showing nothing until a check finds a release.
    pub fn new(kind: InstallKind) -> Self {
        Self {
            kind,
            state: State::Idle,
            dismissed: false,
        }
    }

    /// How the running app is installed.
    pub fn kind(&self) -> &InstallKind {
        &self.kind
    }

    /// Whether a tick should check the feed: not while downloading, once staged, after a
    /// failed download (whose notice retries the same offer or links the download page), or
    /// once dismissed.
    pub fn should_check(&self) -> bool {
        !self.dismissed
            && !matches!(
                self.state,
                State::Downloading(_) | State::Ready { .. } | State::DownloadFailed { .. }
            )
    }

    /// Records a check result. Only a found release changes anything, and only while the
    /// notice is idle or still offering, so a newer release replaces the shown offer. True
    /// when the found release became the offer.
    pub fn checked(&mut self, result: Result<Option<Offer<A>>, CheckError>) -> bool {
        let Ok(Some(offer)) = result else {
            return false;
        };
        if self.dismissed || !matches!(self.state, State::Idle | State::Offered(_)) {
            return false;
        }
        self.state = State::Offered(offer);
        true
    }

    /// What the notice shows, or `None` while idle or dismissed.
    pub fn notice(&self) -> Option<Notice<'_>> {
        if self.dismissed {
            return None;
        }
        match &self.state {
            State::Idle => None,
            State::Offered(offer) if self.kind.accepts(offer.format) => {
                Some(Notice::Offered(&offer.version))
            }
            State::Offered(offer) => Some(Notice::HowTo {
                version: &offer.version,
                reason: self.reason(),
            }),
            State::Downloading(offer) => Some(Notice::Downloading(&offer.version)),
            State::Ready {
                version,
                others_open: true,
                ..
            } => Some(Notice::OthersOpen(version)),
            // The Windows installer does not run beside an open window, so the last one starts it.
            State::Ready { version, .. } if self.kind == InstallKind::WindowsNsis => {
                Some(Notice::ReadyAtLast(version))
            }
            State::Ready { version, .. } => Some(Notice::Ready(version)),
            State::DownloadFailed { offer, retry } => Some(Notice::DownloadFailed {
                version: &offer.version,
                retry: *retry,
            }),
        }
    }

    /// Hides the notice for the rest of the session; a staged install stays armed.
    pub fn later(&mut self) {
        self.dismissed = true;
    }

    /// Moves an installable offer, or a retryable failure, to Downloading and returns its
    /// payload; `None` when there is nothing this install may download.
    pub fn start_download(&mut self) -> Option<A>
    where
        A: Clone,
    {
        if self.dismissed {
            return None;
        }
        // Take the state to move the offer by value, and put it back on any mismatch.
        match mem::replace(&mut self.state, State::Idle) {
            State::Offered(offer)
            | State::DownloadFailed {
                offer, retry: true, ..
            } if self.kind.accepts(offer.format) => {
                let payload = offer.payload.clone();
                self.state = State::Downloading(offer);
                Some(payload)
            }
            other @ (State::Idle
            | State::Offered(_)
            | State::Downloading(_)
            | State::Ready { .. }
            | State::DownloadFailed { .. }) => {
                self.state = other;
                None
            }
        }
    }

    /// Records the download's outcome: the staged file arms the install, a failure shows
    /// the notice and keeps the offer for a retry. Ignored unless downloading.
    pub fn downloaded(&mut self, outcome: Result<S, Failed>) {
        // Take the state to move the offer by value, and put it back unless downloading.
        let offer = match mem::replace(&mut self.state, State::Idle) {
            State::Downloading(offer) => offer,
            other @ (State::Idle
            | State::Offered(_)
            | State::Ready { .. }
            | State::DownloadFailed { .. }) => {
                self.state = other;
                return;
            }
        };
        self.state = match outcome {
            Ok(staged) => State::Ready {
                version: offer.version,
                staged,
                restart: false,
                reopen: None,
                others_open: false,
            },
            Err(how) => State::DownloadFailed {
                offer,
                retry: how == Failed::Retryable,
            },
        };
    }

    /// Whether an update is staged.
    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready { .. })
    }

    /// Records whether Restart now found other windows open; nothing unless an update is staged.
    pub fn others_open(&mut self, open: bool) {
        if let State::Ready { others_open, .. } = &mut self.state {
            *others_open = open;
        }
    }

    /// Asks quit to relaunch after the install and open `board` again; false unless an update
    /// is staged.
    pub fn restart_now(&mut self, board: Option<PathBuf>) -> bool {
        if let State::Ready {
            restart, reopen, ..
        } = &mut self.state
        {
            *restart = true;
            *reopen = board;
            true
        } else {
            false
        }
    }

    /// Hands the staged install to quit, once; `None` unless an update is staged.
    pub fn take_armed(&mut self) -> Option<Armed<S>> {
        match mem::replace(&mut self.state, State::Idle) {
            State::Ready {
                staged,
                restart,
                reopen,
                ..
            } => Some(Armed {
                staged,
                restart,
                reopen,
            }),
            other @ (State::Idle
            | State::Offered(_)
            | State::Downloading(_)
            | State::DownloadFailed { .. }) => {
                self.state = other;
                None
            }
        }
    }

    /// The reason a not-owned install gives for leaving the update to the user.
    fn reason(&self) -> Option<Reason> {
        if let InstallKind::NotOwned(reason) = &self.kind {
            Some(*reason)
        } else {
            None
        }
    }
}
