//! Whether other Placemat windows are open, which an install on Windows waits for.

use std::ffi::OsStr;

/// What is known about Placemat windows other than this process.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherWindows {
    /// No other window is open.
    None,
    /// At least one other window is open.
    Some,
    /// The processes could not be listed.
    Unknown,
}

/// Looks for other Placemat windows; tests pass a fake.
pub trait Windows {
    /// What is known about the other windows right now.
    fn others(&self) -> OtherWindows;
}

/// The real one: by process name on Windows. Elsewhere an install ends no process, so there is
/// nothing to wait for and the answer is `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemWindows;

impl Windows for SystemWindows {
    #[cfg(windows)]
    fn others(&self) -> OtherWindows {
        // The name the installer looks for too, so both agree on what a window is.
        others_named("placemat-app.exe")
    }

    #[cfg(not(windows))]
    fn others(&self) -> OtherWindows {
        OtherWindows::None
    }
}

/// The rule, over a listing of (pid, name): `Unknown` when it lacks `own`, else `Some` when
/// another process has `name`, ignoring ASCII case.
pub fn others_in<'a>(
    listing: impl IntoIterator<Item = (u32, &'a OsStr)>,
    own: u32,
    name: &str,
) -> OtherWindows {
    // This process is always running, so a listing without it is broken and proves nothing.
    let (mut listed, mut other) = (false, false);
    for (pid, process) in listing {
        if pid == own {
            listed = true;
        } else if process.eq_ignore_ascii_case(name) {
            other = true;
        }
    }
    match (listed, other) {
        (false, _) => OtherWindows::Unknown,
        (true, true) => OtherWindows::Some,
        (true, false) => OtherWindows::None,
    }
}

/// `others_in` over this computer's processes.
#[cfg(windows)]
pub fn others_named(name: &str) -> OtherWindows {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

    let Ok(mut system) = System::new() else {
        return OtherWindows::Unknown;
    };
    // Names come with the listing itself, so nothing more is asked of each process. A listing
    // that fails leaves the list empty, which `others_in` reports as `Unknown`.
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let listing = system
        .processes()
        .iter()
        .map(|(pid, process)| (pid.as_u32(), process.name()));
    others_in(listing, std::process::id(), name)
}
