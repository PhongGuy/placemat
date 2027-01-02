//! Which panics a report names, and when one is worth a write and a wait. Decisions only: the time
//! is passed in, and nothing here touches a file or a clock.

use std::time::Instant;

use placemat_core::crash::{Place, Report, SHORTLY, TAKEN_BACK, Thread};

/// How many panics in a row are written.
const IN_A_ROW: u32 = 5;

/// One panic. Without a place when nothing recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Note {
    pub thread: Thread,
    pub place: Option<Place>,
    pub at: Instant,
}

/// The last panic that was reported.
#[derive(Debug, Default)]
pub(super) struct Notes(Option<Note>);

impl Notes {
    /// The report of `note`, which names the one reported before it if that came at most
    /// [`SHORTLY`] earlier. `note` is kept for the next report.
    pub fn report(&mut self, note: Note) -> Report {
        let report = Report::new(note.thread, note.place.clone());
        let (at, earlier) = (note.at, self.0.replace(note));
        let Some(Note {
            thread,
            place: Some(place),
            at: before,
        }) = earlier
        else {
            return report;
        };
        // Zero for a later one: two threads raced, and both are told.
        let gap = at.saturating_duration_since(before);
        if gap > SHORTLY {
            return report;
        }
        report.with_earlier(thread, place, gap)
    }
}

/// What came of one thread's own panics.
#[derive(Debug, Default)]
pub(super) struct Mine {
    /// When one was last sent to be reported.
    sent: Option<Instant>,
    /// The newest one that was not sent since.
    unsent: Option<Note>,
}

impl Mine {
    pub const fn new() -> Self {
        Self {
            sent: None,
            unsent: None,
        }
    }

    /// Records that a panic at `at` was sent.
    pub fn sent(&mut self, at: Instant) {
        self.sent = Some(at);
        self.unsent = None;
    }

    /// Records a panic that was not sent, in case std aborts because of it.
    pub fn unsent(&mut self, note: Note) {
        self.unsent = Some(note);
    }

    /// What to send when std says that it aborts this thread; `None` when that is reported already.
    pub fn at_abort(&mut self, thread: Thread, now: Instant) -> Option<Note> {
        let recent = |at: Instant| now.saturating_duration_since(at) <= SHORTLY;
        if self.sent.is_some_and(recent) {
            return None;
        }
        // Without a panic of this thread it was an exception from foreign code, which has no place.
        let note = self
            .unsent
            .take()
            .filter(|note| recent(note.at))
            .unwrap_or(Note {
                thread,
                place: None,
                at: now,
            });
        self.sent(now);
        Some(note)
    }
}

/// How often panics in a row may cost a write, and a wait that runs out. It keeps a loop of caught
/// panics from being felt.
#[derive(Debug)]
pub(super) struct Pace {
    in_a_row: u32,
    last: Option<Instant>,
    ran_out: Option<Instant>,
}

impl Pace {
    pub const fn new() -> Self {
        Self {
            in_a_row: 0,
            last: None,
            ran_out: None,
        }
    }

    /// Counts a panic and says whether it is written: the first five in a row are. A row ends after
    /// [`TAKEN_BACK`] without any panic.
    pub fn writes(&mut self, now: Instant) -> bool {
        if !within(self.last, now) {
            self.in_a_row = 0;
        }
        self.last = Some(now);
        self.in_a_row = self.in_a_row.saturating_add(1);
        self.in_a_row <= IN_A_ROW
    }

    /// Whether a panic may wait for its report and the writes under way: not within
    /// [`TAKEN_BACK`] of a wait that ran out.
    pub fn waits(&self, now: Instant) -> bool {
        !within(self.ran_out, now)
    }

    /// Records that a wait ran out.
    pub fn ran_out(&mut self, now: Instant) {
        self.ran_out = Some(now);
    }
}

/// Whether `now` is less than [`TAKEN_BACK`] after `then`.
fn within(then: Option<Instant>, now: Instant) -> bool {
    then.is_some_and(|then| now.saturating_duration_since(then) < TAKEN_BACK)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use placemat_core::crash::{Place, Report, Thread};

    use super::{Mine, Note, Notes, Pace};

    const MS: Duration = Duration::from_millis(1);
    const MAIN: Thread = Thread::Main;
    const JOB: Thread = Thread::Background;

    fn place(line: u32) -> Place {
        Place::new("crates/a.rs", line, 1)
    }

    fn note(thread: Thread, line: u32, at: Instant) -> Note {
        Note {
            thread,
            place: Some(place(line)),
            at,
        }
    }

    #[test]
    fn a_report_names_the_panic_before_it_with_its_own_thread_and_time() {
        let (mut notes, start) = (Notes::default(), Instant::now());
        let first = Report::new(JOB, Some(place(1)));
        assert_eq!(notes.report(note(JOB, 1, start)), first);
        let second = Report::new(MAIN, Some(place(2))).with_earlier(JOB, place(1), MS * 7);
        assert_eq!(notes.report(note(MAIN, 2, start + MS * 7)), second);
        // Only the one just before it, and two of one thread too.
        let third = Report::new(MAIN, Some(place(3))).with_earlier(MAIN, place(2), Duration::ZERO);
        assert_eq!(notes.report(note(MAIN, 3, start + MS * 7)), third);
    }

    #[test]
    fn a_panic_over_five_seconds_older_is_not_told() {
        let start = Instant::now();
        for (gap, told) in [(5_000, true), (5_001, false)] {
            let mut notes = Notes::default();
            notes.report(note(JOB, 1, start));
            let bare = Report::new(MAIN, Some(place(2)));
            let want = if told {
                bare.with_earlier(JOB, place(1), MS * gap)
            } else {
                bare
            };
            assert_eq!(notes.report(note(MAIN, 2, start + MS * gap)), want, "{gap}");
        }
    }

    #[test]
    fn two_that_race_are_both_told_and_one_without_a_place_is_not() {
        let (mut notes, start) = (Notes::default(), Instant::now());
        notes.report(note(JOB, 1, start + MS * 3));
        let raced = Report::new(MAIN, Some(place(2))).with_earlier(JOB, place(1), Duration::ZERO);
        assert_eq!(notes.report(note(MAIN, 2, start)), raced);
        let unplaced = Note {
            thread: JOB,
            place: None,
            at: start,
        };
        let bare = Report::new(JOB, None).with_earlier(MAIN, place(2), Duration::ZERO);
        assert_eq!(notes.report(unplaced), bare);
        let after = Report::new(MAIN, Some(place(3)));
        assert_eq!(notes.report(note(MAIN, 3, start)), after);
    }

    #[test]
    fn an_abort_is_skipped_only_within_five_seconds_of_a_sent_panic() {
        let start = Instant::now();
        let unknown = |at| Note {
            thread: JOB,
            place: None,
            at,
        };
        let mut mine = Mine::new();
        mine.sent(start);
        assert_eq!(mine.at_abort(JOB, start + MS * 5_000), None);
        let late = start + MS * 5_001;
        assert_eq!(mine.at_abort(JOB, late), Some(unknown(late)));
        // That one is sent now, so std saying it again adds nothing.
        assert_eq!(mine.at_abort(JOB, late), None);
        assert_eq!(Mine::new().at_abort(JOB, start), Some(unknown(start)));
    }

    #[test]
    fn an_abort_sends_the_panic_that_was_held_back() {
        let start = Instant::now();
        let held = note(JOB, 1, start);
        let mut mine = Mine::new();
        mine.unsent(note(JOB, 9, start));
        mine.unsent(held.clone());
        assert_eq!(mine.at_abort(JOB, start + MS * 5_000), Some(held.clone()));

        let (mut old, late) = (Mine::new(), start + MS * 5_001);
        old.unsent(held.clone());
        let sent = old.at_abort(JOB, late).unwrap();
        assert_eq!((sent.place, sent.at), (None, late));

        // The fifth in a row was sent, the later ones were held back: first its report stands, then
        // the newest is sent.
        let mut row = Mine::new();
        row.sent(start);
        row.unsent(note(JOB, 2, start + MS * 4_000));
        assert_eq!(row.at_abort(JOB, start + MS * 4_001), None);
        let newest = note(JOB, 3, start + MS * 5_500);
        row.unsent(newest.clone());
        assert_eq!(row.at_abort(JOB, start + MS * 5_501), Some(newest));
    }

    #[test]
    fn from_the_sixth_in_a_row_nothing_is_written_until_seven_quiet_seconds() {
        let (mut pace, mut now) = (Pace::new(), Instant::now());
        for _ in 0..2 {
            for n in 1..=5 {
                assert!(pace.writes(now), "number {n}");
                now += MS * 6_999;
            }
            // Each of these starts the seven seconds again.
            for n in 6..=8 {
                assert!(!pace.writes(now), "number {n}");
                now += MS * 6_999;
            }
            now += MS;
        }
    }

    #[test]
    fn a_wait_that_ran_out_is_not_repeated_for_seven_seconds() {
        let (mut pace, start) = (Pace::new(), Instant::now());
        assert!(pace.waits(start), "the first");
        pace.ran_out(start);
        assert!(!pace.waits(start + MS * 6_999), "too soon");
        assert!(pace.waits(start + MS * 7_000), "never again");
    }
}
