//! How long a copy takes on this system. It prints and judges nothing: the disks of CI's
//! machines vary, and a person compares the numbers with the 3 s the quit hook waits.

use std::time::{Duration, Instant};

use placemat_core::board::{Board, Element, Kind, Path, Point, write};
use placemat_core::recovery::{Keeper, Status};

use crate::board_util::{id, limits_board, seed, z};
use crate::util::named;

/// About 1 MiB of ink.
fn ink() -> Board {
    let mut b = Board::new();
    for i in 0..330 {
        let points = (0..280).map(|n| Point::new((n * 37) % 5003, (n * 41) % 5003));
        let path = Path::new(Point::new(0, 0), points.collect());
        b.insert(Element::new(
            id(&format!("e{i:05}")),
            seed(i),
            z("a1"),
            Kind::Freedraw(path),
        ))
        .unwrap();
    }
    b
}

#[test]
#[ignore = "prints timings; CI runs it on macOS and Windows"]
fn copy_times() {
    let dir = tempfile::tempdir().unwrap();
    println!("recovery copies in {}", dir.path().display());
    for (what, board) in [("1 MiB of ink", ink()), ("fullest board", limits_board())] {
        let keeper = Keeper::new(Some(dir.path().to_path_buf()));
        let bytes = write(&board).unwrap().len();
        let mut times: Vec<Duration> = (0..30)
            .map(|_| {
                let last = Some((board.clone(), named("x.board")));
                let start = Instant::now();
                assert_eq!(keeper.finish(last, Duration::from_secs(60)), Status::Idle);
                start.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "{what}: {bytes} bytes, quit flush n=30 median {:.1?} worst {:.1?}",
            times[15], times[29]
        );
    }
}
