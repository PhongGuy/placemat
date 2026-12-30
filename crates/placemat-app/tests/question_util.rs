//! Every kind of question the window asks, each brought up the way a user does.

use std::path::PathBuf;

use gpui_kit::{App, TestAppContext, VisualTestContext};
use placemat_core::board::write;
use tempfile::TempDir;

use crate::recovery_timer::{opened, turn};
use crate::recovery_util::{boxes, click, copies, draw_box, leave_at, put, shapes, title};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Whether to save before a new board replaces the shown one.
    SaveChanges,
    /// Whether to save over a file that changed outside.
    Overwrite,
    /// Whether to replace the file a new name leads to.
    Replace,
    /// Whether to reload a file that changed under unsaved edits.
    Changed,
    /// Whether to remove an offered recovery copy.
    Discard,
}

pub const ALL: [Question; 5] = [
    Question::SaveChanges,
    Question::Overwrite,
    Question::Replace,
    Question::Changed,
    Question::Discard,
];

/// What an answer may change: how many shapes each file has, the title, and whether the offered
/// copy is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub file: usize,
    pub other: usize,
    pub title: String,
    pub copy: bool,
}

/// A window with an unsaved `mine.board` of two boxes, whose file has one.
pub struct Asked {
    pub window: VisualTestContext,
    pub file: PathBuf,
    other: PathBuf,
    copy: PathBuf,
    dir: TempDir,
}

impl Asked {
    /// The window before any question.
    pub fn unasked(cx: &mut TestAppContext) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.board");
        put(&other, &write(&boxes(3)).unwrap());
        let copy = leave_at(&dir.path().join("recovery"), 'a', "old.board", 1);
        let (mut window, file, _) = opened(cx, dir.path());
        draw_box(&mut window);
        assert_eq!(
            title(&mut window),
            "*mine.board - Placemat",
            "nothing drawn"
        );
        Self {
            window,
            file,
            other,
            copy,
            dir,
        }
    }

    /// The window with `question` up, asked after `prepare` ran.
    pub fn new(
        cx: &mut TestAppContext,
        question: Question,
        prepare: impl FnOnce(&mut App),
    ) -> Self {
        let mut asked = Self::unasked(cx);
        cx.update(prepare);
        asked.ask(cx, question);
        asked
    }

    /// Brings `question` up.
    pub fn ask(&mut self, cx: &mut TestAppContext, question: Question) {
        match question {
            Question::SaveChanges => self.window.simulate_keystrokes("secondary-n"),
            Question::Overwrite => {
                self.change_the_file();
                self.window.simulate_keystrokes("secondary-s");
            }
            Question::Replace => self.pick(cx, |_| {}),
            Question::Changed => {
                self.change_the_file();
                turn(&self.window, cx);
            }
            Question::Discard => click(&mut self.window, "recovery-discard"),
        }
        self.window.run_until_parked();
    }

    /// Brings up [`Question::Replace`], running `behind` while the file dialog is open.
    pub fn pick(&mut self, cx: &mut TestAppContext, behind: impl FnOnce(&mut Self)) {
        self.window.simulate_keystrokes("secondary-shift-s");
        behind(self);
        // The dialog never sees the name with its extension.
        let picked = self.dir.path().join("other");
        cx.simulate_new_path_selection(|_| Some(picked));
        self.window.run_until_parked();
    }

    /// The recovery copy of the shown board, which is not the one on offer.
    pub fn own_copy(&self) -> PathBuf {
        let mut own = copies(&self.own_folder());
        own.retain(|copy| *copy != self.copy);
        let [own] = own.try_into().expect("not one copy");
        own
    }

    /// The recovery folder.
    pub fn own_folder(&self) -> PathBuf {
        self.dir.path().join("recovery")
    }

    /// Changes the board's file outside the window.
    pub fn change_the_file(&self) {
        put(&self.file, &write(&boxes(4)).unwrap());
    }

    /// Closes the window, so that the test can go on with another.
    pub fn close(mut self) {
        self.window.update(|window, _| window.remove_window());
        self.window.run_until_parked();
    }

    pub fn state(&mut self) -> State {
        State {
            file: shapes(&self.file),
            other: shapes(&self.other),
            title: title(&mut self.window),
            copy: self.copy.is_file(),
        }
    }
}
