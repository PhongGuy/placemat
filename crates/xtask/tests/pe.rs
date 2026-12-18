//! `cargo xtask pe-subsystem`: the subsystem a Windows executable was linked for.

use xtask::pe::{Subsystem, run, subsystem};

/// The smallest image `subsystem` reads: a DOS header pointing at a PE signature, and room
/// up to the end of the Subsystem field.
fn image(value: u16) -> Vec<u8> {
    let mut b = vec![0u8; 0x40 + 94];
    b[..2].copy_from_slice(b"MZ");
    b[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    b[0x40..0x44].copy_from_slice(b"PE\0\0");
    b[0x40 + 92..0x40 + 94].copy_from_slice(&value.to_le_bytes());
    b
}

#[test]
fn reads_console_and_gui() {
    assert_eq!(subsystem(&image(3)).unwrap(), Subsystem::Console);
    assert_eq!(subsystem(&image(2)).unwrap(), Subsystem::Gui);
}

#[test]
fn refuses_what_is_not_a_console_or_gui_image() {
    let mut no_mz = image(3);
    no_mz[0] = b'X';
    let mut no_pe = image(3);
    no_pe[0x40] = b'X';
    let mut far = image(3);
    far[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
    let cut = image(3)[..0x40 + 93].to_vec();
    for (what, bytes) in [
        ("a native-subsystem image", image(1)),
        ("no MZ", no_mz),
        ("no PE signature", no_pe),
        ("a header offset past the end", far),
        ("a file cut inside the field", cut),
        ("an empty file", Vec::new()),
        ("an ELF", b"\x7fELF\x02\x01\x01".to_vec()),
    ] {
        assert!(subsystem(&bytes).is_err(), "{what} was accepted");
    }
}

#[test]
fn run_exits_0_on_a_match_and_1_on_a_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("x.exe");
    std::fs::write(&exe, image(2)).unwrap();
    assert_eq!(run(&exe, Subsystem::Gui).unwrap(), 0);
    assert_eq!(run(&exe, Subsystem::Console).unwrap(), 1);
    assert!(run(&dir.path().join("absent.exe"), Subsystem::Gui).is_err());
}

// The hand-built image is checked against a real one where a real one exists.
#[cfg(windows)]
#[test]
fn this_test_binary_is_a_console_image() {
    let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(subsystem(&me).unwrap(), Subsystem::Console);
}
