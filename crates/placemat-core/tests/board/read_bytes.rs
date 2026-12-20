//! read_bytes: the opening half of read_file_stamped, with no loader behind it.

use std::io::ErrorKind;

use placemat_core::board::{
    LIMITS, LoadError, OpenError, VERSION, load, read_bytes, read_file_stamped,
};

const BOARD: &str = "placemat-board version=1\n";

#[test]
fn the_bytes_and_the_handles_metadata_come_back_unloaded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"not a board").unwrap();
    let (bytes, meta) = read_bytes(&path).unwrap();
    assert_eq!(bytes, b"not a board");
    assert!(meta.is_file());
    assert_eq!(meta.len(), 11);
}

#[test]
fn a_missing_path_is_an_io_error_and_a_directory_is_not_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let missing = read_bytes(&dir.path().join("nope.board"));
    assert!(
        matches!(&missing, Err(OpenError::Io(e)) if e.kind() == ErrorKind::NotFound),
        "{missing:?}"
    );
    assert!(matches!(read_bytes(dir.path()), Err(OpenError::NotAFile)));
}

#[test]
fn the_cap_is_the_loaders() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.board");
    std::fs::write(&path, vec![b'\n'; LIMITS.hard_bytes]).unwrap();
    assert_eq!(read_bytes(&path).unwrap().0.len(), LIMITS.hard_bytes);
    std::fs::write(&path, vec![b'\n'; LIMITS.hard_bytes + 1]).unwrap();
    assert!(matches!(read_bytes(&path), Err(OpenError::TooLarge)));
    let mut newer = format!("placemat-board version={}\n", VERSION + 1).into_bytes();
    newer.resize(LIMITS.hard_bytes + 1, b'\n');
    std::fs::write(&path, newer).unwrap();
    let got = read_bytes(&path);
    assert!(
        matches!(&got, Err(OpenError::Load(LoadError::Newer { found })) if *found == VERSION + 1),
        "{:?}",
        got.map(|(bytes, _)| bytes.len())
    );
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.board");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(matches!(read_bytes(&fifo), Err(OpenError::NotAFile)));
    });
    let refused = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap_or_else(|_| panic!("read_bytes blocked on a FIFO"));
    assert!(refused, "a FIFO was not refused as not a file");
}

#[cfg(unix)]
#[test]
fn the_metadata_carries_the_opened_files_identity() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.board");
    std::fs::write(&path, BOARD).unwrap();
    let (_, meta) = read_bytes(&path).unwrap();
    let stat = std::fs::metadata(&path).unwrap();
    assert_eq!((meta.dev(), meta.ino()), (stat.dev(), stat.ino()));
}

#[test]
fn read_file_stamped_loads_what_read_bytes_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.board");
    std::fs::write(&path, BOARD).unwrap();
    let (bytes, _) = read_bytes(&path).unwrap();
    let (loaded, stamp) = read_file_stamped(&path).unwrap();
    assert_eq!(loaded, load(&bytes).unwrap());
    assert_eq!(stamp.target(), std::fs::canonicalize(&path).unwrap());
}
