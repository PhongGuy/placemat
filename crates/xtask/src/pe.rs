//! `cargo xtask pe-subsystem`: checks which subsystem a Windows executable was linked for.

use std::fmt;
use std::path::Path;

use anyhow::{Context, bail};

/// The subsystem a Windows executable was linked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Subsystem {
    /// A console program (IMAGE_SUBSYSTEM_WINDOWS_CUI, 3).
    Console,
    /// A GUI program (IMAGE_SUBSYSTEM_WINDOWS_GUI, 2).
    Gui,
}

impl fmt::Display for Subsystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Console => "console",
            Self::Gui => "gui",
        })
    }
}

// Where the DOS header keeps the offset of the PE signature.
const NT_OFFSET_AT: usize = 0x3c;
// From the signature to the field: 4 signature bytes, 20 of COFF header, then offset 68 in
// the optional header, the same for PE32 and PE32+.
const SUBSYSTEM_AFTER_NT: usize = 92;

/// Reads the Subsystem field of a PE image. Errors on anything that is not a PE image linked
/// as a console or GUI program; never panics on short or malformed input.
pub fn subsystem(image: &[u8]) -> anyhow::Result<Subsystem> {
    if image.get(..2) != Some(b"MZ".as_slice()) {
        bail!("not a Windows executable: no MZ header");
    }
    // The input is untrusted, so every read is bounds-checked and the header offset is
    // added without wrapping.
    let nt = image
        .get(NT_OFFSET_AT..NT_OFFSET_AT + 4)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_le_bytes)
        .and_then(|nt| usize::try_from(nt).ok())
        .context("not a Windows executable: the DOS header is cut short")?;
    let field = nt
        .checked_add(SUBSYSTEM_AFTER_NT)
        .context("not a Windows executable: the PE header offset is out of range")?;
    if nt.checked_add(4).and_then(|end| image.get(nt..end)) != Some(b"PE\0\0".as_slice()) {
        bail!("not a Windows executable: no PE signature");
    }
    let value = field
        .checked_add(2)
        .and_then(|end| image.get(field..end))
        .and_then(|b| <[u8; 2]>::try_from(b).ok())
        .map(u16::from_le_bytes)
        .context("not a Windows executable: the PE header is cut short")?;
    match value {
        3 => Ok(Subsystem::Console),
        2 => Ok(Subsystem::Gui),
        other => bail!("subsystem {other} is neither console nor gui"),
    }
}

/// Checks the file at `exe`: `Ok(0)` when it is `want`, `Ok(1)` after reporting a mismatch.
pub fn run(exe: &Path, want: Subsystem) -> anyhow::Result<i32> {
    let image = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let got = subsystem(&image).with_context(|| exe.display().to_string())?;
    if got == want {
        return Ok(0);
    }
    eprintln!("xtask: {} is a {got} program, want {want}", exe.display());
    Ok(1)
}
