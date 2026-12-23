//! What the app prints to the terminal it was started from. Std's printing macros panic when a
//! write fails, and a message nobody can read is no reason to stop the app.

use std::fmt::Display;
use std::io::{self, Write};

/// Writes `line` and a newline to standard output; a failed write is ignored.
pub fn out(line: impl Display) {
    print(&mut io::stdout().lock(), line);
}

/// Writes `line` and a newline to standard error; a failed write is ignored.
pub fn err(line: impl Display) {
    print(&mut io::stderr().lock(), line);
}

/// One write for the whole line, so another program on the same terminal cannot split it.
fn print(stream: &mut impl Write, line: impl Display) {
    let _ = stream.write_all(format!("{line}\n").as_bytes());
}
