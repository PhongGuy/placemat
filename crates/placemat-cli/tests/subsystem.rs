//! The Windows build of `placemat.exe` is a console program in every profile.
#![cfg(windows)]

/// The Subsystem field of a PE image's optional header: 2 is GUI, 3 is console.
fn subsystem(exe: &[u8]) -> u16 {
    let nt = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&exe[nt..nt + 4], b"PE\0\0", "no PE signature");
    u16::from_le_bytes(exe[nt + 92..nt + 94].try_into().unwrap())
}

#[test]
fn the_command_line_is_a_console_program() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_placemat")).unwrap();
    assert_eq!(subsystem(&exe), 3);
}
