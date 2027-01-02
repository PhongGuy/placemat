//! The main window's content: the title bar over the board editor, or over a centred empty
//! state offering to make or open a board while none is open.

mod crash;
mod recovery;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{ActiveTheme as _, TitleBar};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, PromptButton,
    PromptLevel, Render, Role, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, Window, div,
};
use placemat_core::board::{Access, DiskCheck, DiskStamp, check};
use placemat_core::edit::StateId;
use placemat_core::export::ExportError;
use placemat_core::font::BundledMeasure;
use placemat_core::scene::TextMeasure;

use crate::export::{self, Failure, Format, default_name};
use crate::lifecycle::{self, Expected, Landing, Reaction, ReloadAnswer, SaveQuestion, Stamps};
use crate::recovery::{AMONG_COPIES, Recovery, clear, holds, replace, take_back, watch};
use crate::theme;
use crate::ui::{banner_button, named_button};
use crate::updates::{self, NoticeButton, Updater, notice_buttons, notice_text};
use crate::viewer::editor::BoardEditor;
use crate::viewer::findings::findings_text;
use crate::viewer::notice::{
    self, NoteKind, Tickets, WarningList, error_text, export_note, progress_text, readonly_text,
    warning_list,
};
use crate::viewer::open::{OpenedBoard, open_board};
use crate::viewer::{
    ExportPng, ExportSvg, FitBoard, KEY_CONTEXT, NewBoard, OpenBoard, Quit, SaveBoard, SaveBoardAs,
};

/// The file the shown board belongs to.
struct FileState {
    /// The path a save writes to.
    path: PathBuf,
    /// The file as last looked at, and as a save expects it.
    stamps: Stamps,
    /// The resolved file the user last chose to write; a save elsewhere asks first.
    target: PathBuf,
}

impl FileState {
    /// The state for `path` as `stamp` found it, with the stamp's file as the chosen target.
    fn new(path: PathBuf, stamp: DiskStamp) -> Self {
        let target = stamp.target().to_path_buf();
        FileState {
            path,
            stamps: Stamps::new(stamp),
            target,
        }
    }
}

/// How often the window looks at its board's file for outside changes.
const POLL_EVERY: Duration = Duration::from_secs(2);

/// The one window-level prompt or dialog that may be up at a time.
enum Pending {
    /// A system file dialog (Open or Save As) is open.
    Dialog,
    /// The guard is asking whether to save unsaved changes.
    Guard,
    /// Asking whether to reload a file that changed under unsaved edits.
    Reload,
    /// Reloading the file checked as `checked`, begun with the board at `from`; nothing saves
    /// or reacts meanwhile.
    Reloading { checked: DiskStamp, from: StateId },
    /// Asking whether to save over an outside change or through a moved link.
    Confirm,
}

/// What happened to the shown board's file outside Placemat; the newest fact replaces the older.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FileNote {
    /// The file was deleted or moved outside Placemat.
    Missing(SharedString),
    /// A reload of a changed file could not read it.
    ReloadFailed(SharedString),
}

/// What the error banner says.
struct OpenFailure {
    text: SharedString,
    /// The recovery copy whose offer this is about, and with which it goes.
    copy: Option<PathBuf>,
}

impl From<String> for OpenFailure {
    /// A failure that is about no offer.
    fn from(text: String) -> Self {
        Self {
            text: text.into(),
            copy: None,
        }
    }
}

/// What runs once the guard lets the shown board go, or once a save it asked for lands.
enum Then {
    Nothing,
    New,
    Land(Box<OpenedBoard>),
    /// Show a board read from its recovery copy, whose offer waits until then.
    Restore(Box<recovery::Restoring>),
    Close,
    Quit,
    Restart,
}

/// How one attempt to write the board ended.
enum Wrote {
    /// The board is in its file.
    Landed,
    /// Nothing was written, and a banner says why: the edit banner when the text being typed
    /// was refused, else the save banner.
    Failed,
    /// The file was not as expected; nothing was written until the user answers.
    Asks(Box<SaveQuestion>),
}

/// The export in flight; while one is, a second export is ignored.
enum Exporting {
    /// The save dialog is open; nothing is shown.
    Picking,
    /// The file is being written; `cancel` is Some for a PNG, whose banner offers Cancel.
    Writing {
        text: SharedString,
        cancel: Option<Arc<AtomicBool>>,
    },
    /// Cancel was pressed; the banner says so until the worker returns.
    Stopping,
}

/// The window's only view, which also keeps the theme on the OS appearance.
pub struct MainView {
    board: Option<Entity<BoardEditor>>,
    /// The shown board's file; None while no board is shown or the board has no file yet.
    file: Option<FileState>,
    /// Re-renders on the board editor's changes, so the title follows its unsaved state.
    _board_changes: Option<Subscription>,
    /// Why the last open or Restore failed, until a board is shown or the offer it is about is
    /// settled.
    error: Option<OpenFailure>,
    /// Why the last save failed, until a save succeeds or it is dismissed.
    save_error: Option<SharedString>,
    /// That the last save wrote a board too large for a team server, until dismissed.
    save_warning: Option<SharedString>,
    /// The export in flight, from the key press until its write ends.
    exporting: Option<Exporting>,
    /// Why the last export failed or went unconfirmed and how to show it, until an export
    /// succeeds, a board replaces the shown one or it is dismissed. An export that ends after
    /// its board was replaced leaves only a failure note.
    export_note: Option<(NoteKind, SharedString)>,
    /// What happened to the board's file outside Placemat, until a newer fact replaces it, a
    /// save writes the file again or a board replaces it.
    file_note: Option<FileNote>,
    /// Whether a look at the file is running on the background executor.
    checking: bool,
    /// The title last handed to the window, so it is set only when it changes.
    window_title: String,
    /// The edited flag last handed to the window, so it is set only when it changes.
    window_edited: Option<bool>,
    /// The prompt or dialog now up; while one is, no other starts and no board lands.
    pending: Option<Pending>,
    warnings: Option<WarningList>,
    readonly: Option<SharedString>,
    /// The recovery copies this window offers, and what it says about the others.
    copies: recovery::Copies,
    /// The crash report this window offers, and whether reports are off.
    crash: crash::Crash,
    focus: FocusHandle,
    tickets: Tickets,
    _appearance: Subscription,
    _focus_lost: Subscription,
    _updates: Subscription,
    _activation: Subscription,
    _poll: Task<()>,
}

impl MainView {
    /// The view for `window`, in the mode the OS asks for now and following its changes. It
    /// takes the window's focus so the open key works before any click, and takes it back
    /// whenever the focused element leaves the window. With a `path`, the board opens as `open`
    /// would open it.
    pub fn new(window: &mut Window, path: Option<PathBuf>, cx: &mut Context<Self>) -> MainView {
        theme::follow(window.appearance(), window, cx);
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            theme::follow(window.appearance(), window, cx);
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // A replaced board drops its focus with it; without a focused element keys dispatch at
        // the kit Root, outside this view's key context, so the open key would stop working.
        let focus_lost = cx.on_focus_lost(window, |view, window, cx| {
            window.focus(&view.focus, cx);
        });
        let updates = cx.observe_global::<Updater>(|_, cx| cx.notify());
        // Coming back to the window is when a checkout underneath it is likeliest; look at once.
        // Leaving it may swallow the release, so a gesture still running is dropped.
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active() {
                view.tick(window, cx);
            } else if let Some(board) = &view.board {
                board.update(cx, |editor, cx| editor.abandon_gesture(cx));
            }
        });
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                if this
                    .update_in(cx, |view, window, cx| view.tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut view = MainView {
            board: None,
            file: None,
            _board_changes: None,
            error: None,
            save_error: None,
            save_warning: None,
            exporting: None,
            export_note: None,
            file_note: None,
            checking: false,
            window_title: String::new(),
            window_edited: None,
            pending: None,
            warnings: None,
            readonly: None,
            copies: recovery::Copies::start(window, cx),
            crash: crash::Crash::start(cx),
            focus,
            tickets: Tickets::default(),
            _appearance: appearance,
            _focus_lost: focus_lost,
            _updates: updates,
            _activation: activation,
            _poll: poll,
        };
        // The OS close request asks the view first; a view already dropped lets the window go.
        let weak = cx.entity().downgrade();
        watch(cx, window.window_handle(), weak.clone());
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |view, cx| view.should_close(window, cx))
                .unwrap_or(true)
        });
        if let Some(path) = path {
            view.open(path, false, window, cx);
        }
        view
    }

    /// Whether the window may close now. A clean or empty window may; a dirty one may not, and
    /// the guard asks instead, closing it once the answer lets the board go. While another
    /// prompt or dialog is up the request is refused and nothing new is asked.
    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pending.is_some() || !self.end_text(window, cx) {
            return false;
        }
        if !self.is_dirty(cx) {
            // A clean board may still have a copy, when its save was not confirmed on disk.
            self.give_up_shown(window, cx);
            clear(cx);
            return true;
        }
        self.guard(Then::Close, window, cx);
        false
    }

    /// Opens the board at `path` in the background and lands it through the guard once it
    /// loads, unless a later open has started meanwhile. A board that fails to open keeps the
    /// shown one and its notes and says why in the error banner, without asking anything. A
    /// `reload` ends the `Reloading` hold and lands as `reload_landing` says, without the guard.
    /// Any other open of a file in the recovery folder lands as a board without a file.
    fn open(&mut self, path: PathBuf, reload: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ticket = if reload {
            self.tickets.issue()
        } else {
            self.tickets.issue_open()
        };
        let measure = measure();
        let copies = cx
            .try_global::<Recovery>()
            .filter(|_| !reload)
            .and_then(|recovery| recovery.folder().map(Path::to_path_buf));
        cx.spawn_in(window, async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    let measure = Arc::clone(&measure);
                    async move {
                        open_board(path, measure).map(|opened| {
                            // A save there would go with the copy's offer. The stamp's path is
                            // resolved, so a link to a copy is seen too.
                            let held = copies
                                .zip(opened.stamp.as_ref())
                                .is_some_and(|(folder, stamp)| holds(&folder, stamp.target()));
                            if held { opened.detached() } else { opened }
                        })
                    }
                })
                .await;
            // The window may have closed while the board loaded; then there is nothing to
            // show it in.
            let _ = this.update_in(cx, |view, window, cx| {
                // A user open ends here however it went, superseded included, so the poll resumes.
                if !reload {
                    view.tickets.settle(ticket);
                }
                let checked = if reload { view.end_reloading() } else { None };
                if !view.tickets.is_latest(ticket) {
                    cx.notify();
                    return;
                }
                match (opened, checked) {
                    (Ok(opened), None) => view.guard(Then::Land(Box::new(opened)), window, cx),
                    (Err(e), None) => view.error = Some(error_text(&path, &e).into()),
                    (opened, Some((checked, from))) => {
                        let edited = view.state(cx) != Some(from);
                        // A session opened during the load must commit first, so the reload waits.
                        let idle = view.is_idle(cx) && !view.is_editing_text(cx);
                        match (
                            lifecycle::reload_landing(opened.is_ok(), edited, idle),
                            opened,
                        ) {
                            (_, Err(e)) => {
                                // Seeing the checked stamp stops the poll retrying until the
                                // file changes again; a save still asks before replacing it.
                                let text = error_text(&path, &e).into();
                                view.set_file_note(Some(FileNote::ReloadFailed(text)), cx);
                                view.see(checked);
                                view.mark_diverged(cx);
                            }
                            (Landing::Show, Ok(opened)) => {
                                // Nobody chose the file a reload follows, so the target stays.
                                let kept = view.file.as_ref().map(|f| f.target.clone());
                                view.run_then(Then::Land(Box::new(opened)), window, cx);
                                if let (Some(file), Some(kept)) = (&mut view.file, kept) {
                                    file.target = kept;
                                }
                            }
                            // The stamp stays unseen, so the poll reloads again once idle.
                            (Landing::Retry, Ok(_)) => {}
                            (_, Ok(_)) => view.ask_reload(checked, window, cx),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `opened` in place of the shown board, with its file and notes; clears the error,
    /// the last save's failure and warning and the export note, which belonged to the board it
    /// replaces, and lets go of that board's recovery copy, or has a copy opened by hand written
    /// over it. One that no file holds shows as unsaved, and no undo makes it clean. Its own note
    /// on why it has no file replaces the last board's.
    fn show(
        &mut self,
        opened: OpenedBoard,
        measure: Arc<dyn TextMeasure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file = opened
            .path
            .clone()
            .zip(opened.stamp.clone())
            .map(|(path, stamp)| FileState::new(path, stamp));
        self.save_error = None;
        self.save_warning = None;
        self.export_note = None;
        self.copies.moved = opened.note.clone().map(Into::into);
        self.copies.name = opened.name.clone();
        self.copies.unconfirmed = false;
        self.set_file_note(None, cx);
        self.warnings = warning_list(&opened.loaded.warnings);
        self.readonly = match opened.loaded.access {
            Access::ReadOnly { found } => Some(readonly_text(found).into()),
            Access::ReadWrite | _ => None,
        };
        let unsaved = opened.unsaved;
        let by_hand = opened.by_hand;
        let editor = cx.new(|cx| BoardEditor::new(opened, measure, cx));
        // The shown board takes the keys at once, unless a prompt that is up holds them.
        if self.pending.is_none() {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        self._board_changes = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
        // Whoever shows a board has settled what becomes of the one before, so its copy may go.
        // That may be the very file a copy opened by hand was read from, so it is written over and
        // not removed first.
        if by_hand {
            let board = editor.read(cx).document().board().clone();
            replace(cx, board);
        } else {
            clear(cx);
        }
        self.board = Some(editor);
        if unsaved {
            self.mark_diverged(cx);
        }
        self.error = None;
    }

    /// Replaces the shown board with a new, empty one that has no file yet. It takes an open
    /// ticket, so an open still in flight from before no longer lands over it.
    fn new_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets.issue();
        let measure = measure();
        let opened = OpenedBoard::empty(measure.as_ref());
        self.show(opened, measure, window, cx);
        cx.notify();
    }

    /// Runs `then` once the shown board may go: at once when there is none or it is clean,
    /// otherwise after asking whether to save it. Save runs `then` only after a good save,
    /// Don't Save runs it, Cancel drops it. While another prompt or dialog is up it is dropped,
    /// so nothing replaces the board a dialog is about.
    fn guard(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || !self.end_text(window, cx) {
            return;
        }
        if !self.is_dirty(cx) {
            self.run_then(then, window, cx);
            return;
        }
        let message = format!("Save changes to {}?", self.name());
        let answer = self.ask(
            &message,
            "Your changes are lost if you don't save them.",
            &["Save", "Don't Save", "Cancel"],
            window,
            cx,
        );
        self.pending = Some(Pending::Guard);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending = None;
                match answer {
                    Some(0) => view.save(then, window, cx),
                    Some(1) => view.run_then(then, window, cx),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks a question about the shown board or its files. A drag that is under way is given up,
    /// and a pen stroke ends where it is. The index of the answer, or None when the question went
    /// away without one.
    fn ask<T: Clone + Into<PromptButton>>(
        &mut self,
        message: &str,
        detail: &str,
        answers: &[T],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Option<usize>> + use<T> {
        // A running drag follows the pointer wherever it goes, so covering the board with a
        // question would not stop it.
        if let Some(board) = &self.board {
            board.update(cx, |editor, cx| editor.abandon_gesture(cx));
        }
        let answer = window.prompt(PromptLevel::Warning, message, Some(detail), answers, cx);
        async move { answer.await.ok() }
    }

    /// Carries out a continuation the guard or a save let through.
    fn run_then(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            Then::Nothing => {}
            Then::New => self.new_board(window, cx),
            Then::Land(opened) => {
                self.show(*opened, measure(), window, cx);
                cx.notify();
            }
            Then::Restore(restoring) => self.land_restored(*restoring, window, cx),
            Then::Close => {
                self.give_up_shown(window, cx);
                clear(cx);
                window.remove_window();
            }
            // Quitting skips every window's close check, so it only ever runs past the guard.
            Then::Quit => {
                self.give_up_shown(window, cx);
                clear(cx);
                updates::quit_app(cx);
            }
            Then::Restart => {
                self.give_up_shown(window, cx);
                // Read only now, so a board saved on the way out reopens from its new file.
                let board = self.file.as_ref().map(|f| f.path.as_path());
                let reopen = board.and_then(|path| std::path::absolute(path).ok());
                if updates::restart_now(cx, reopen) {
                    clear(cx);
                } else {
                    // The board stays in the window and still needs its copy.
                    take_back(cx);
                }
            }
        }
    }

    /// Asks for one board file through the system dialog and opens it. A cancel or a dropped
    /// reply does nothing; a dialog the platform cannot show is reported in the error banner,
    /// and an open still in flight from before it no longer lands.
    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || !self.end_text(window, cx) {
            return;
        }
        self.pending = Some(Pending::Dialog);
        let reply = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open board".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let reply = reply.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending = None;
                match reply {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            view.open(path, false, window, cx);
                        }
                    }
                    Ok(Err(e)) => view.error = Some(view.tickets.dialog_failed(&e).into()),
                    Ok(Ok(None)) | Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the shown board to its file, or asks for one as `save_as` does while it has none,
    /// and runs `then` once a write lands. The save itself refuses a file that moved,
    /// cannot be read or holds other content than was accepted, and only a refusal asks.
    fn save(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        if self.file.is_none() {
            self.save_as(then, window, cx);
            return;
        }
        if self.pending.is_some() || !self.end_text(window, cx) {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        let path = file.path.clone();
        // Keeping changes, or a reload through a moved link, can leave a stamp of a file nobody
        // chose. Trying it would write there unasked, so that file is asked about first.
        match lifecycle::unchosen_question(&self.name(), &file.target, &file.stamps.accepted) {
            Some(question) => self.ask_save(question, path, then, window, cx),
            None => {
                let expected = Expected::seen(file.stamps.accepted.clone());
                self.try_save(path, &expected, then, window, cx);
            }
        }
    }

    /// Writes the board to `path` if the file is as `expected`, then runs `then`. A refusal asks
    /// and carries `then` along; a failure drops it.
    fn try_save(
        &mut self,
        path: PathBuf,
        expected: &Expected,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.write_to(path.clone(), Some(expected), window, cx) {
            Wrote::Landed => self.run_then(then, window, cx),
            Wrote::Asks(question) => self.ask_save(*question, path, then, window, cx),
            Wrote::Failed => {}
        }
    }

    /// Asks `question`. Its confirm button tries again, expecting what the question was about,
    /// so a later change asks again; anything else drops `then` and keeps the board unsaved.
    fn ask_save(
        &mut self,
        question: SaveQuestion,
        path: PathBuf,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = self.ask(
            &question.message,
            &question.detail,
            &["Cancel", question.confirm],
            window,
            cx,
        );
        self.pending = Some(Pending::Confirm);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending = None;
                if matches!(answer, Some(1)) {
                    view.try_save(path, &question.retry, then, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks for a new file beside the board's own (or in the working directory for a board
    /// without one), gives the name the board extension, and saves there. A name that only
    /// exists once the extension is appended is replaced only after asking, since the dialog
    /// never saw it. `then` runs once the write succeeds; a cancel or a dropped reply does
    /// nothing. The dialog holds `pending` until the write, so no other board lands meanwhile.
    fn save_as(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        if self.board.is_none() || self.pending.is_some() || !self.end_text(window, cx) {
            return;
        }
        self.pending = Some(Pending::Dialog);
        let (dir, name) = match &self.file {
            Some(file) => (
                file.path.parent().map(Path::to_path_buf),
                file.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
            ),
            None => (std::env::current_dir().ok(), None),
        };
        let dir = dir.unwrap_or_else(|| PathBuf::from("."));
        let name = name.unwrap_or_else(|| "Untitled.board".to_owned());
        let reply = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            // The picked path with the board extension, or None once anything declines.
            let target = async {
                let picked = match reply.await {
                    Ok(Ok(Some(picked))) => picked,
                    Ok(Err(e)) => {
                        let text = notice::clean(&format!("Could not show the save dialog: {e}"));
                        let _ = this.update(cx, |view, _| view.save_error = Some(text.into()));
                        return None;
                    }
                    Ok(Ok(None)) | Err(_) => return None,
                };
                let path = lifecycle::with_board_extension(&picked);
                if path != picked && path.exists() {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let message = format!("Replace {}?", notice::clean(&name));
                    let answer = this
                        .update_in(cx, |view, window, cx| {
                            view.ask(
                                &message,
                                "A file with that name already exists.",
                                &["Cancel", "Replace"],
                                window,
                                cx,
                            )
                        })
                        .ok()?;
                    if !matches!(answer.await, Some(1)) {
                        return None;
                    }
                }
                Some(path)
            }
            .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending = None;
                if let Some(path) = target
                    && matches!(view.write_to(path, None, window, cx), Wrote::Landed)
                {
                    view.run_then(then, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Exports a snapshot of the shown board as `format` to a file picked beside the board's own
    /// (or in the working directory), writing it on the background executor. Edits made while
    /// the dialog is open stay out of the file. A file in the recovery folder is refused and stays
    /// as it was. An empty board says so without a dialog; while an export or another prompt is
    /// up, it does nothing.
    fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting.is_some() || self.pending.is_some() || !self.end_text(window, cx) {
            return;
        }
        let Some(editor) = &self.board else {
            return;
        };
        let board = editor.read(cx).document().board().clone();
        // The editor's entity names the shown board, so a late result can tell it was replaced.
        let shown = editor.entity_id();
        let file = self.file.as_ref().map(|f| f.path.clone());
        let name = default_name(file.as_deref(), format);
        if board.is_empty() {
            let empty = Err(Failure::Export(ExportError::Empty));
            self.export_note = export_note(Path::new(&name), format, &empty, true, false)
                .map(|(kind, text)| (kind, text.into()));
            cx.notify();
            return;
        }
        let dir = match &file {
            Some(path) => path.parent().map(Path::to_path_buf),
            None => std::env::current_dir().ok(),
        }
        .unwrap_or_else(|| PathBuf::from("."));
        // Taken now, since the export goes on when the window closes under the dialog.
        let copies = cx
            .try_global::<Recovery>()
            .and_then(|recovery| recovery.folder().map(Path::to_path_buf));
        self.exporting = Some(Exporting::Picking);
        let reply = cx.prompt_for_new_path(&dir, Some(&name.to_string_lossy()));
        cx.spawn_in(window, async move |this, cx| {
            let path = match reply.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(e)) => {
                    let text = notice::clean(&format!("Could not show the save dialog: {e}"));
                    let _ = this.update(cx, |view, cx| {
                        view.exporting = None;
                        view.export_note = Some((NoteKind::Failure, text.into()));
                        cx.notify();
                    });
                    return;
                }
                Ok(Ok(None)) | Err(_) => {
                    let _ = this.update(cx, |view, cx| {
                        view.exporting = None;
                        cx.notify();
                    });
                    return;
                }
            };
            // Only a PNG renders long enough to be worth stopping, so only its banner gets the flag.
            let flag = Arc::new(AtomicBool::new(false));
            let writing = Exporting::Writing {
                text: progress_text(&path).into(),
                cancel: (format == Format::Png).then(|| Arc::clone(&flag)),
            };
            let _ = this.update(cx, |view, cx| {
                view.exporting = Some(writing);
                cx.notify();
            });
            let target = path.clone();
            let worker_flag = Arc::clone(&flag);
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    // An image over a copy would take the work in it along.
                    if copies.is_some_and(|folder| recovery::writes_into(&folder, &target)) {
                        return Err(Failure::AmongCopies);
                    }
                    export::run(&board, format, &target, &worker_flag)
                })
                .await;
            let stopping = flag.load(Ordering::Relaxed);
            let _ = this.update(cx, |view, cx| {
                let same_board = view.board.as_ref().map(Entity::entity_id) == Some(shown);
                view.exporting = None;
                view.export_note = export_note(&path, format, &outcome, same_board, stopping)
                    .map(|(kind, text)| (kind, text.into()));
                cx.notify();
            });
        })
        .detach();
    }

    /// Ends the text edit, then writes the shown board to `path`, if the file is as `expected` or
    /// whatever is there for None, and says how it ended. Refused text writes nothing. Once the
    /// write lands, `path` becomes the board's file and the written file its chosen target; it
    /// clears the notes about the file and warns while the board is over the team-server cap or the
    /// save went unconfirmed. A failure, which a file in the recovery folder always is, keeps the
    /// board dirty and shows why until a later save succeeds or it is dismissed; a file that was
    /// not as `expected` shows nothing, and the caller asks.
    fn write_to(
        &mut self,
        path: PathBuf,
        expected: Option<&Expected>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Wrote {
        // A prompt or picker does not keep the user off the canvas, so text may have been typed
        // since the save began.
        if !self.end_text(window, cx) {
            return Wrote::Failed;
        }
        let Some(editor) = &self.board else {
            return Wrote::Failed;
        };
        if recovery::is_among_copies(&path, cx) {
            self.save_error = Some(AMONG_COPIES.into());
            cx.notify();
            return Wrote::Failed;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let expect = expected.map(Expected::as_expect);
        let wrote = match editor.update(cx, |editor, cx| editor.save_to(&path, expect, cx)) {
            Ok(saved) => {
                let unconfirmed = saved.unconfirmed.is_some();
                self.save_warning =
                    lifecycle::save_warning_text(&name, saved.bytes, unconfirmed).map(Into::into);
                // A power cut could still take an unconfirmed save back, so the copy stays then.
                self.copies.unconfirmed = unconfirmed;
                if !unconfirmed {
                    clear(cx);
                }
                self.file = Some(FileState::new(path, saved.disk));
                self.save_error = None;
                self.copies.moved = None;
                // The board has a file again, which names it from now on.
                self.copies.name = None;
                self.set_file_note(None, cx);
                Wrote::Landed
            }
            Err(e) => {
                if let Some(question) =
                    expected.and_then(|x| lifecycle::refusal_question(&name, x, &e))
                {
                    return Wrote::Asks(Box::new(question));
                }
                let open = self
                    .file
                    .as_ref()
                    .and_then(|f| f.path.file_name())
                    .map_or_else(
                        || "Untitled".to_owned(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                self.save_error = Some(lifecycle::save_error_text(&name, &open, &e).into());
                Wrote::Failed
            }
        };
        cx.notify();
        wrote
    }

    /// Looks at the board's file on the background executor and reacts to what it finds,
    /// unless there is no file or a look is already running. A look made stale by a save or
    /// reload that landed meanwhile is dropped.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &self.file else {
            return;
        };
        if self.checking {
            return;
        }
        self.checking = true;
        let (path, known) = (file.path.clone(), file.stamps.seen.clone());
        cx.spawn_in(window, async move |this, cx| {
            let checked = cx
                .background_executor()
                .spawn({
                    let known = known.clone();
                    async move { check(&path, &known) }
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.checking = false;
                if view.file.as_ref().map(|f| &f.stamps.seen) != Some(&known) {
                    return;
                }
                // A file that cannot be read now is looked at again on the next tick.
                if let Ok(checked) = checked {
                    // A file that is back ends the missing note; a failed reload's note stays.
                    if checked != DiskCheck::Missing
                        && matches!(view.file_note, Some(FileNote::Missing(_)))
                    {
                        view.set_file_note(None, cx);
                    }
                    let dirty = view.is_dirty(cx);
                    let idle = view.is_idle(cx);
                    // A user open still loading will replace the board, so a change waits for it.
                    let held = view.pending.is_some() || view.tickets.is_opening();
                    let reaction = lifecycle::decide(dirty, checked, held, idle);
                    view.react(reaction, window, cx);
                }
            });
        })
        .detach();
    }

    /// Carries out what `decide` made of a look at the file.
    fn react(&mut self, reaction: Reaction, window: &mut Window, cx: &mut Context<Self>) {
        match reaction {
            Reaction::Adopt(stamp) => self.see(stamp),
            // The typed text lands before the file is looked at again; refused, or while an
            // input method is composing, the reaction is dropped and a later tick sees it again.
            Reaction::Reload(stamp) | Reaction::AskReload(stamp) if self.is_editing_text(cx) => {
                if !self.is_composing(cx) && self.end_text(window, cx) {
                    if self.is_dirty(cx) {
                        self.ask_reload(stamp, window, cx);
                    } else {
                        self.reload(stamp, window, cx);
                    }
                }
            }
            Reaction::Reload(stamp) => self.reload(stamp, window, cx),
            Reaction::AskReload(stamp) => self.ask_reload(stamp, window, cx),
            // A disappearance is reported once, not again on every tick while it lasts.
            Reaction::Missing if matches!(self.file_note, Some(FileNote::Missing(_))) => {}
            Reaction::Missing => {
                let text = format!(
                    "{} was deleted or moved outside Placemat. Saving writes it again.",
                    self.name()
                );
                self.set_file_note(Some(FileNote::Missing(text.into())), cx);
                self.mark_diverged(cx);
            }
            Reaction::Nothing | Reaction::Later => {}
        }
    }

    /// Sets the note and notifies when it changed.
    fn set_file_note(&mut self, note: Option<FileNote>, cx: &mut Context<Self>) {
        if self.file_note != note {
            self.file_note = note;
            cx.notify();
        }
    }

    /// Takes `stamp` as the last look at the board's file, which a save does not accept.
    fn see(&mut self, stamp: DiskStamp) {
        if let Some(file) = &mut self.file {
            file.stamps.see(stamp);
        }
    }

    /// Takes `stamp` as the last look at the board's file and as what a save may replace.
    fn accept(&mut self, stamp: DiskStamp) {
        if let Some(file) = &mut self.file {
            file.stamps.accept(stamp);
        }
    }

    /// Reloads the board from its file without asking. The window holds `Reloading` until the
    /// load ends, so no save writes the old board over the new file and no tick starts the same
    /// reload again; the stamp comes from what the load read.
    fn reload(&mut self, stamp: DiskStamp, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &self.file else {
            return;
        };
        let path = file.path.clone();
        let Some(from) = self.state(cx) else {
            return;
        };
        self.pending = Some(Pending::Reloading {
            checked: stamp,
            from,
        });
        self.open(path, true, window, cx);
    }

    /// Ends the `Reloading` hold and returns the stamp and board state it began with.
    fn end_reloading(&mut self) -> Option<(DiskStamp, StateId)> {
        match self.pending.take() {
            Some(Pending::Reloading { checked, from }) => Some((checked, from)),
            other => {
                self.pending = other;
                None
            }
        }
    }

    /// Asks whether to reload a file that changed under unsaved edits. Any answer but
    /// Reload marks the board unsaved and is not asked again for the same change, but only
    /// Keep my changes lets a save replace the file without a question.
    fn ask_reload(&mut self, stamp: DiskStamp, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("{} changed on disk.", self.name());
        let [not_now, reload, keep] = lifecycle::RELOAD_ANSWERS;
        // Only a cancelling answer is Escape's, and GPUI makes one by itself for "Cancel" alone.
        let answers = [PromptButton::cancel(not_now), reload.into(), keep.into()];
        let answer = self.ask(
            &message,
            "Reloading discards your unsaved changes.",
            &answers,
            window,
            cx,
        );
        self.pending = Some(Pending::Reload);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending = None;
                match lifecycle::reload_answer(answer) {
                    ReloadAnswer::Reload => view.reload(stamp, window, cx),
                    ReloadAnswer::Keep => {
                        view.accept(stamp);
                        view.mark_diverged(cx);
                    }
                    ReloadAnswer::Unanswered => {
                        view.see(stamp);
                        view.mark_diverged(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Marks the shown board as differing from its file.
    fn mark_diverged(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.board {
            editor.update(cx, |editor, cx| editor.mark_diverged(cx));
        }
        cx.notify();
    }

    /// The shown board's edit state, None while there is no board.
    fn state(&self, cx: &Context<Self>) -> Option<StateId> {
        self.board
            .as_ref()
            .map(|editor| editor.read(cx).document().state())
    }

    /// Commits the shown board's text session; true when none remains, so the caller may go on.
    fn end_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.board
            .clone()
            .is_none_or(|editor| editor.update(cx, |editor, cx| editor.end_text(window, cx)))
    }

    /// Whether a text session is open on the shown board.
    fn is_editing_text(&self, cx: &Context<Self>) -> bool {
        self.board
            .as_ref()
            .is_some_and(|editor| editor.read(cx).is_editing_text())
    }

    /// Whether the shown board's text session holds an unfinished input-method composition.
    fn is_composing(&self, cx: &Context<Self>) -> bool {
        self.board
            .as_ref()
            .and_then(|editor| editor.read(cx).text_input())
            .is_some_and(|input| input.read(cx).is_composing())
    }

    /// Whether no gesture is running on the shown board; true while there is none.
    fn is_idle(&self, cx: &Context<Self>) -> bool {
        self.board
            .as_ref()
            .is_none_or(|editor| editor.read(cx).is_idle())
    }

    /// The board's file name for prompts and banners, cleaned, or `Untitled` without a file.
    fn name(&self) -> String {
        let name = self
            .file
            .as_ref()
            .and_then(|f| f.path.file_name())
            .map_or_else(
                || "Untitled".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            );
        notice::clean(&name)
    }

    /// The window title for the shown board and its unsaved state.
    fn title(&self, cx: &Context<Self>) -> String {
        let name = self
            .file
            .as_ref()
            .and_then(|f| f.path.file_name())
            .map(|n| n.to_string_lossy());
        lifecycle::title(name.as_deref(), self.is_dirty(cx), self.board.is_some())
    }

    /// Whether the shown board has changes its file does not hold.
    fn is_dirty(&self, cx: &Context<Self>) -> bool {
        self.board
            .as_ref()
            .is_some_and(|editor| editor.read(cx).document().is_dirty())
    }

    /// Fits the open board to its canvas; with no board open the fit key does nothing.
    fn fit_board(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.board {
            editor.update(cx, |editor, cx| editor.fit(cx));
        }
    }

    /// The update notice with the buttons its state allows; absent without the updater or
    /// while nothing is offered.
    fn update_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let updater = cx.try_global::<Updater>()?;
        let notice = updater.model().notice()?;
        let theme = cx.theme();
        let fg = theme.info_foreground;
        let buttons = notice_buttons(&notice).iter().map(|&which| {
            let button = banner_button(which.id(), which.label(), theme.info, fg, cx);
            let click: fn(&mut App) = match which {
                // Restarting quits, so it asks about unsaved changes first, but not when other
                // windows would refuse it anyway.
                NoticeButton::Restart => {
                    return button.on_click(cx.listener(|view, _, window, cx| {
                        if updates::may_restart(cx) {
                            view.guard(Then::Restart, window, cx);
                        }
                    }));
                }
                NoticeButton::Install | NoticeButton::Retry => updates::start_install,
                NoticeButton::DownloadPage => updates::open_download_page,
                NoticeButton::Later => updates::dismiss,
            };
            button.on_click(move |_, _, cx| click(cx))
        });
        // The cache is keyed by version, so What's new shows in every state of a listed offer.
        let whats_new = updater.notes().listed(notice.version()).then(|| {
            banner_button("update-whats-new", "What's new", theme.info, fg, cx)
                .on_click(|_, window, cx| updates::open_notes(window, cx))
        });
        let text = SharedString::from(notice_text(&notice));
        let row = banner("update-notice", Role::Status, &text, theme.info, fg)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(div().flex().gap_1().children(buttons).children(whats_new));
        Some(row.test_support().into_any_element())
    }

    /// The banner saying why the last open or Restore failed, while it stands.
    fn error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.error.as_ref()?.text.clone();
        let theme = cx.theme();
        let row = banner(
            "board-error",
            Role::Alert,
            &text,
            theme.danger,
            theme.danger_foreground,
        );
        Some(row.test_support().into_any_element())
    }

    /// The file note while it stands: a missing file as a warning, a failed reload as an alert.
    fn file_note_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let row = match self.file_note.as_ref()? {
            FileNote::Missing(text) => banner(
                "board-missing",
                Role::Status,
                text,
                theme.warning,
                theme.warning_foreground,
            ),
            FileNote::ReloadFailed(text) => banner(
                "board-reload-error",
                Role::Alert,
                text,
                theme.danger,
                theme.danger_foreground,
            ),
        };
        Some(row.test_support().into_any_element())
    }

    /// The note that the shown board is read-only because a newer Placemat made it.
    fn readonly_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.readonly.clone()?;
        let theme = cx.theme();
        let row = banner(
            "board-readonly",
            Role::Status,
            &text,
            theme.info,
            theme.info_foreground,
        );
        Some(row.test_support().into_any_element())
    }

    /// Why the last save of the shown board failed, until a save succeeds or it is dismissed.
    fn save_error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.save_error.clone()?;
        let theme = cx.theme();
        let row = banner(
            "board-save-error",
            Role::Alert,
            &text,
            theme.danger,
            theme.danger_foreground,
        )
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            div().flex_none().child(
                banner_button(
                    "board-save-error-dismiss",
                    "Dismiss",
                    theme.danger,
                    theme.danger_foreground,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.save_error = None;
                    cx.notify();
                })),
            ),
        );
        Some(row.test_support().into_any_element())
    }

    /// Asks the PNG render in flight to stop before its next element; the banner says so until
    /// the worker returns. Does nothing unless a cancellable export is writing.
    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        let Some(Exporting::Writing {
            cancel: Some(flag), ..
        }) = &self.exporting
        else {
            return;
        };
        flag.store(true, Ordering::Relaxed);
        self.exporting = Some(Exporting::Stopping);
        cx.notify();
    }

    /// The notice naming the file an export is writing, with Cancel for a PNG, or saying the
    /// export is stopping once Cancel was pressed.
    fn export_progress_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (text, cancellable): (SharedString, bool) = match &self.exporting {
            Some(Exporting::Writing { text, cancel }) => (text.clone(), cancel.is_some()),
            Some(Exporting::Stopping) => ("Stopping\u{2026}".into(), false),
            Some(Exporting::Picking) | None => return None,
        };
        let theme = cx.theme();
        let fg = theme.info_foreground;
        let row = banner("board-export-progress", Role::Status, &text, theme.info, fg)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .children(cancellable.then(|| {
                div().flex_none().child(
                    banner_button("board-export-cancel", "Cancel", theme.info, fg, cx)
                        .on_click(cx.listener(|view, _, _, cx| view.cancel_export(cx))),
                )
            }));
        Some(row.test_support().into_any_element())
    }

    /// Why the last export failed or went unconfirmed, until an export succeeds, a board
    /// replaces the shown one or it is dismissed.
    fn export_note_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (kind, text) = self.export_note.clone()?;
        let theme = cx.theme();
        // A warning reads like the unconfirmed save's; only a failed write alerts.
        let (role, bg, fg) = match kind {
            NoteKind::Warning => (Role::Status, theme.warning, theme.warning_foreground),
            NoteKind::Failure => (Role::Alert, theme.danger, theme.danger_foreground),
        };
        let row = banner("board-export-note", role, &text, bg, fg)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(div().flex_none().child(
                banner_button("board-export-note-dismiss", "Dismiss", bg, fg, cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.export_note = None;
                        cx.notify();
                    }),
                ),
            ));
        Some(row.test_support().into_any_element())
    }

    /// Why the shown board's last shape could not be added, until an edit lands or it is
    /// dismissed.
    fn edit_error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.board.as_ref()?.read(cx).edit_error()?.clone();
        let theme = cx.theme();
        let row = banner(
            "board-edit-error",
            Role::Alert,
            &text,
            theme.danger,
            theme.danger_foreground,
        )
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            div().flex_none().child(
                banner_button(
                    "board-edit-error-dismiss",
                    "Dismiss",
                    theme.danger,
                    theme.danger_foreground,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    if let Some(editor) = view.board.clone() {
                        editor.update(cx, |e, cx| e.dismiss_edit_error(cx));
                    }
                })),
            ),
        );
        Some(row.test_support().into_any_element())
    }

    /// That the last save wrote a board over the team-server cap, until dismissed.
    fn save_warning_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.save_warning.clone()?;
        let theme = cx.theme();
        let row = banner(
            "board-save-warning",
            Role::Status,
            &text,
            theme.warning,
            theme.warning_foreground,
        )
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            div().flex_none().child(
                banner_button(
                    "board-save-warning-dismiss",
                    "Dismiss",
                    theme.warning,
                    theme.warning_foreground,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.save_warning = None;
                    cx.notify();
                })),
            ),
        );
        Some(row.test_support().into_any_element())
    }

    /// What the load repaired in the shown board, one repair per row, until dismissed.
    fn warnings_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let list = self.warnings.as_ref()?;
        let theme = cx.theme();
        let row = frame(
            "board-warnings",
            Role::Status,
            list.label().into(),
            theme.warning,
            theme.warning_foreground,
        )
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(warning_rows(list))
        .child(
            div().flex_none().child(
                banner_button(
                    "board-warnings-dismiss",
                    "Dismiss",
                    theme.warning,
                    theme.warning_foreground,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.warnings = None;
                    cx.notify();
                })),
            ),
        );
        Some(row.test_support().into_any_element())
    }

    /// How many labels hold hidden characters or mix lookalike scripts, with a button that
    /// steps to each in turn, until dismissed; it comes back when more labels are findings than
    /// at the dismissal.
    fn findings_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = self.board.as_ref()?.read(cx);
        let count = editor.finding_count();
        let (hidden, lookalike) = editor.finding_counts();
        let findings = editor.findings();
        if !findings.visible(count) {
            return None;
        }
        let text = SharedString::from(findings_text(hidden, lookalike));
        let step = SharedString::from(findings.button_label(count));
        let theme = cx.theme();
        let row = banner(
            "board-hidden",
            Role::Status,
            &text,
            theme.warning,
            theme.warning_foreground,
        )
        .flex()
        .items_start()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_none()
                .flex()
                .gap_1()
                .child(
                    banner_button(
                        "board-hidden-next",
                        step,
                        theme.warning,
                        theme.warning_foreground,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(editor) = view.board.clone() {
                            editor.update(cx, |e, cx| e.show_next_finding(cx));
                        }
                    })),
                )
                .child(
                    banner_button(
                        "board-hidden-dismiss",
                        "Dismiss",
                        theme.warning,
                        theme.warning_foreground,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(editor) = view.board.clone() {
                            editor.update(cx, |e, cx| e.dismiss_findings(cx));
                        }
                    })),
                ),
        );
        Some(row.test_support().into_any_element())
    }

    /// The open board's editor, or the empty state offering to make or open one while there is
    /// none.
    fn content(&self, cx: &Context<Self>) -> AnyElement {
        match &self.board {
            Some(editor) => editor.clone().into_any_element(),
            None => {
                div()
                    .id("placeholder")
                    .aria_label("Placemat")
                    .test_support()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .text_2xl()
                            .text_color(cx.theme().muted_foreground)
                            .child("Placemat"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(named_button("new-board").label("New board").on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.guard(Then::New, window, cx);
                                }),
                            ))
                            .child(
                                named_button("open-board")
                                    .primary()
                                    .label("Open board")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.prompt_open(window, cx);
                                    })),
                            ),
                    )
                    .children(self.reports_off_note(cx))
                    .into_any_element()
            }
        }
    }
}

/// Marks the window as holding unsaved changes; only macOS shows such a mark.
#[cfg(target_os = "macos")]
fn set_edited(window: &mut Window, edited: bool) {
    window.set_window_edited(edited);
}

/// Other platforms have no edited mark, so there is nothing to set.
#[cfg(not(target_os = "macos"))]
fn set_edited(_window: &mut Window, _edited: bool) {}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title(cx);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title.clone_from(&title);
        }
        let edited = self.is_dirty(cx);
        if self.window_edited != Some(edited) {
            set_edited(window, edited);
            self.window_edited = Some(edited);
        }
        let theme = cx.theme();
        div()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|view, _: &OpenBoard, window, cx| view.prompt_open(window, cx)))
            .on_action(cx.listener(|view, _: &FitBoard, _, cx| view.fit_board(cx)))
            .on_action(cx.listener(|view, _: &SaveBoard, window, cx| {
                view.save(Then::Nothing, window, cx);
            }))
            .on_action(cx.listener(|view, _: &SaveBoardAs, window, cx| {
                view.save_as(Then::Nothing, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ExportSvg, window, cx| {
                view.export(Format::Svg, window, cx);
            }))
            .on_action(cx.listener(|view, _: &ExportPng, window, cx| {
                view.export(Format::Png, window, cx);
            }))
            .on_action(cx.listener(|view, _: &NewBoard, window, cx| {
                view.guard(Then::New, window, cx);
            }))
            .on_action(cx.listener(|view, _: &Quit, window, cx| {
                view.guard(Then::Quit, window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                // Client-side decorations close from this button without asking the OS hook.
                TitleBar::new()
                    .on_close_window(cx.listener(|view, _, window, cx| {
                        if view.should_close(window, cx) {
                            window.remove_window();
                        }
                    }))
                    .child(
                        div()
                            .id("window-title")
                            .aria_label(title.clone())
                            .test_support()
                            .text_sm()
                            .child(title),
                    ),
            )
            .children(self.update_banner(cx))
            .children(self.copies_banners(cx))
            .children(self.crash_banner(cx))
            .children(self.error_banner(cx))
            .children(self.save_error_banner(cx))
            .children(self.export_note_banner(cx))
            .children(self.export_progress_banner(cx))
            .children(self.edit_error_banner(cx))
            .children(self.save_warning_banner(cx))
            .children(self.file_note_banner(cx))
            .children(self.readonly_banner(cx))
            .children(self.warnings_banner(cx))
            .children(self.findings_banner(cx))
            .child(
                div()
                    .id("main")
                    .test_support()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.content(cx)),
            )
    }
}

/// The measure a board is laid out with: core's own, so a label sits the same on every system
/// and in an export.
fn measure() -> Arc<dyn TextMeasure> {
    Arc::new(BundledMeasure)
}

/// `act` on a click, but not on the second half of a double click: the first half may have put
/// another row there, which nobody has read.
fn first_click(
    cx: &Context<MainView>,
    act: impl Fn(&mut MainView, &mut Window, &mut Context<MainView>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |view, click: &ClickEvent, window, cx| {
        if click.click_count() <= 1 {
            act(view, window, cx);
        }
    })
}

/// A full-width banner row named `id` whose accessible name is `text`, shown one line per row
/// so long notes wrap inside the window rather than clip. The caller adds `test_support` last.
fn banner(id: &'static str, role: Role, text: &SharedString, bg: Hsla, fg: Hsla) -> Stateful<Div> {
    frame(id, role, text.clone(), bg, fg).child(
        div().flex_1().min_w_0().flex().flex_col().children(
            text.lines()
                .map(|line| div().child(SharedString::from(line.to_owned()))),
        ),
    )
}

/// The empty banner row named `id` with its role, accessible name and colours; the caller adds
/// the body.
fn frame(id: &'static str, role: Role, label: SharedString, bg: Hsla, fg: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(role)
        .aria_label(label)
        .flex_none()
        .px_3()
        .py_1()
        .text_sm()
        .bg(bg)
        .text_color(fg)
}

/// One row per repair: a fixed marker, then a text column that shrinks and wraps on its own so
/// a wrapped line hangs under the text, not the marker. The overflow count has no marker.
fn warning_rows(list: &WarningList) -> Div {
    let rows = list.items.iter().enumerate().map(|(i, item)| {
        div()
            .id(i)
            .flex()
            .items_start()
            .gap_1()
            .child(
                div()
                    .id("marker")
                    .aria_label("\u{2022}")
                    .flex_none()
                    .child("\u{2022}")
                    .test_support(),
            )
            .child(
                div()
                    .id("text")
                    .aria_label(item.clone())
                    .flex_1()
                    .min_w_0()
                    .child(item.clone())
                    .test_support(),
            )
    });
    let more = (list.more > 0).then(|| {
        let text = SharedString::from(format!("and {} more", list.more));
        div()
            .id("more")
            .aria_label(text.clone())
            .child(text)
            .test_support()
    });
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .children(rows)
        .children(more)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui_kit::accesskit::Node;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Context, Entity, EntityInputHandler as _, Hsla, Role,
        SharedString, TestAppContext, Window, WindowOptions,
    };
    use placemat_core::board::{
        Board, Element, ElementId, Kind, Point, Seed, TEXT_LINE_CHARS_MAX, Text, ZKey, write,
    };
    use placemat_core::edit::{TextTarget, editable_text};

    use super::{BoardEditor, MainView, Then, banner, frame};

    /// The accessibility node `element` writes, under the role it reports.
    fn a11y(element: &impl gpui_kit::Element) -> Node {
        let mut node = Node::new(element.a11y_role().unwrap_or(Role::GenericContainer));
        element.write_a11y_info(&mut node);
        node
    }

    #[test]
    fn a_frame_names_its_session_node_by_its_element_id() {
        let row = frame(
            "board-warnings",
            Role::Status,
            "two repairs".into(),
            Hsla::default(),
            Hsla::default(),
        );
        let node = a11y(&row);
        assert_eq!(node.author_id(), Some("board-warnings"));
        assert_eq!(node.label(), Some("two repairs"));
    }

    #[test]
    fn a_banner_names_its_session_node_by_its_element_id() {
        let text = SharedString::from("made by a newer Placemat");
        let row = banner(
            "board-readonly",
            Role::Status,
            &text,
            Hsla::default(),
            Hsla::default(),
        );
        assert_eq!(a11y(&row).author_id(), Some("board-readonly"));
    }

    /// The main window showing `c.board`, whose one text, `t1`, reads "hello".
    struct Rig {
        dir: tempfile::TempDir,
        win: AnyWindowHandle,
        view: Entity<MainView>,
    }

    /// A board file whose one text, `t1`, reads `text`.
    fn board_file(text: &str) -> String {
        let mut board = Board::new();
        let kind = Kind::Text(Text::new(Point::new(0, 0), text.to_owned()));
        let (id, z) = (ElementId::new("t1").unwrap(), ZKey::new("a1").unwrap());
        board
            .insert(Element::new(id, Seed::new(1).unwrap(), z, kind))
            .unwrap();
        write(&board).unwrap()
    }

    fn rig(cx: &mut TestAppContext) -> Rig {
        cx.update(|cx| {
            crate::theme::init_kit(cx);
            crate::theme::install(cx);
            crate::viewer::init(cx);
        });
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("c.board");
        std::fs::write(&path, board_file("hello")).unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let opening = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let view = cx.new(|cx| MainView::new(window, Some(path), cx));
                tell.send(view.clone()).unwrap();
                view
            })
        });
        cx.run_until_parked();
        drop(opening);
        let (win, view) = (cx.windows()[0], told.recv().unwrap());
        cx.update_window(win, |_, w, _| w.activate_window())
            .unwrap();
        cx.run_until_parked();
        let rig = Rig { dir, win, view };
        assert_eq!(rig.text(cx), "hello", "the board opened");
        rig
    }

    impl Rig {
        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.path(name)).unwrap()
        }

        fn update(
            &self,
            cx: &mut TestAppContext,
            f: impl FnOnce(&mut MainView, &mut Window, &mut Context<MainView>),
        ) {
            cx.update_window(self.win, |_, w, cx| {
                self.view.update(cx, |v, cx| f(v, w, cx))
            })
            .unwrap();
            cx.run_until_parked();
        }

        fn editor(&self, cx: &TestAppContext) -> Entity<BoardEditor> {
            cx.read(|cx| self.view.read(cx).board.clone()).unwrap()
        }

        /// What `t1` reads on the board, whatever an open edit holds.
        fn text(&self, cx: &TestAppContext) -> String {
            let id = ElementId::new("t1").unwrap();
            let editor = self.editor(cx);
            cx.read(|cx| {
                let element = editor.read(cx).board().get(&id).unwrap();
                editable_text(element).unwrap().to_string()
            })
        }

        fn is_editing(&self, cx: &TestAppContext) -> bool {
            self.editor(cx).read_with(cx, |e, _| e.is_editing_text())
        }

        fn is_dirty(&self, cx: &TestAppContext) -> bool {
            self.editor(cx)
                .read_with(cx, |e, _| e.document().is_dirty())
        }

        /// Opens an edit of `t1` and types `text` over it. The edit is still open afterwards,
        /// so the board does not have the text yet.
        fn type_behind(&self, cx: &mut TestAppContext, text: &str) {
            let editor = self.editor(cx);
            self.update(cx, |_, window, cx| {
                let target = TextTarget::Element(ElementId::new("t1").unwrap());
                editor.update(cx, |e, cx| e.edit_text(target, window, cx));
                let input = editor.read(cx).text_input().unwrap();
                input.update(cx, |s, cx| s.replace_text_in_range(None, text, window, cx));
            });
            assert!(self.is_editing(cx), "nothing has ended the edit");
            assert_eq!(self.text(cx), "hello");
        }

        /// Saves over a file that changed outside, then runs `then`; the prompt is up.
        fn save_over_a_change(&self, cx: &mut TestAppContext, then: Then) {
            std::fs::write(self.path("c.board"), board_file("theirs")).unwrap();
            self.update(cx, |view, window, cx| view.save(then, window, cx));
            assert!(cx.has_pending_prompt(), "a changed file is asked about");
        }

        fn answer(&self, cx: &mut TestAppContext, button: &str) {
            cx.simulate_prompt_answer(button);
            cx.run_until_parked();
        }

        /// Draws a frame, as the app would, then presses undo with the focus left as it is.
        fn undo(&self, cx: &mut TestAppContext) {
            cx.update_window(self.win, |_, w, cx| w.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
            cx.simulate_keystrokes(self.win, "secondary-z");
        }

        /// The refused text is still being edited, off the board, and the banner says why.
        fn assert_refused(&self, cx: &TestAppContext) {
            assert!(self.is_editing(cx), "the edit stays open");
            let editor = self.editor(cx);
            let (typed, why) =
                editor.read_with(cx, |e, cx| (e.text_value(cx), e.edit_error().cloned()));
            assert_eq!(typed.as_deref(), Some(too_long().as_str()));
            assert!(why.is_some_and(|w| w.starts_with("Text can hold at most")));
            assert_eq!(self.text(cx), "hello");
        }
    }

    /// One character more than a line of text may hold.
    fn too_long() -> String {
        "x".repeat(TEXT_LINE_CHARS_MAX + 1)
    }

    #[gpui_kit::test]
    fn an_overwrite_with_refused_text_behind_its_prompt_writes_and_closes_nothing(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(cx);
        rig.save_over_a_change(cx, Then::Close);
        rig.type_behind(cx, &too_long());
        rig.answer(cx, "Overwrite");
        assert_eq!(rig.read("c.board"), board_file("theirs"));
        assert_eq!(cx.windows().len(), 1, "the window stays open");
        rig.assert_refused(cx);
        assert!(!cx.has_pending_prompt(), "the answer is used up");
    }

    #[gpui_kit::test]
    fn a_save_as_with_refused_text_behind_the_picker_creates_no_file(cx: &mut TestAppContext) {
        let rig = rig(cx);
        rig.update(cx, |view, window, cx| view.save_as(Then::Close, window, cx));
        rig.type_behind(cx, &too_long());
        let new = rig.path("new.board");
        cx.simulate_new_path_selection(|_| Some(new.clone()));
        cx.run_until_parked();
        assert!(!new.exists(), "no file is created");
        assert_eq!(cx.windows().len(), 1, "the window stays open");
        rig.assert_refused(cx);
    }

    #[gpui_kit::test]
    fn an_overwrite_takes_in_text_typed_behind_its_prompt(cx: &mut TestAppContext) {
        let rig = rig(cx);
        rig.save_over_a_change(cx, Then::Nothing);
        rig.type_behind(cx, "typed");
        rig.answer(cx, "Overwrite");
        assert_eq!(rig.read("c.board"), board_file("typed"));
        assert!(!rig.is_editing(cx) && !rig.is_dirty(cx));
        rig.undo(cx);
        assert_eq!(rig.text(cx), "hello", "one undo takes the text back");
    }

    #[gpui_kit::test]
    fn a_save_as_that_asks_to_replace_keeps_the_file_when_the_text_is_refused(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(cx);
        std::fs::write(rig.path("other.board"), board_file("theirs")).unwrap();
        rig.update(cx, |view, window, cx| view.save_as(Then::Close, window, cx));
        // The picker never saw the name with its extension, so the app asks about it.
        let picked = rig.path("other");
        cx.simulate_new_path_selection(|_| Some(picked));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "an existing file is asked about");
        rig.type_behind(cx, &too_long());
        rig.answer(cx, "Replace");
        assert_eq!(rig.read("other.board"), board_file("theirs"));
        assert_eq!(cx.windows().len(), 1, "the window stays open");
        rig.assert_refused(cx);
    }

    #[gpui_kit::test]
    fn text_typed_behind_a_prompt_stays_on_the_board_when_the_write_asks_again(
        cx: &mut TestAppContext,
    ) {
        let rig = rig(cx);
        rig.save_over_a_change(cx, Then::Close);
        rig.type_behind(cx, "typed");
        std::fs::write(rig.path("c.board"), board_file("theirs again")).unwrap();
        rig.answer(cx, "Overwrite");
        assert!(cx.has_pending_prompt(), "a second change asks again");
        assert_eq!(rig.read("c.board"), board_file("theirs again"));
        assert_eq!(rig.text(cx), "typed");
        assert!(!rig.is_editing(cx) && rig.is_dirty(cx));
        rig.undo(cx);
        assert_eq!(rig.text(cx), "hello", "one undo takes the text back");
    }

    #[gpui_kit::test]
    fn the_undo_key_works_right_after_the_save_key_ends_an_edit(cx: &mut TestAppContext) {
        let rig = rig(cx);
        rig.type_behind(cx, "typed");
        cx.simulate_keystrokes(rig.win, "secondary-s");
        assert_eq!(rig.read("c.board"), board_file("typed"));
        assert!(!rig.is_editing(cx));
        rig.undo(cx);
        assert_eq!(rig.text(cx), "hello", "the undo key reaches the board");
    }

    /// The test window's text system gives every letter 0.6 em, so a board laid out through the
    /// platform would be as wide in either face.
    #[gpui_kit::test]
    fn the_canvas_lays_text_out_as_an_export_does(cx: &mut TestAppContext) {
        use placemat_core::board::FontFamily;
        use placemat_core::font::BundledMeasure;
        use placemat_core::scene::TextMeasure as _;

        let rig = rig(cx);
        let editor = rig.editor(cx);
        for family in [FontFamily::Hand, FontFamily::Normal, FontFamily::Code] {
            for line in ["Wide iiii", "\u{6F22}\u{5B57}", "\u{645}\u{631}"] {
                let canvas = cx.read(|cx| editor.read(cx).measure().line_width(line, 20.0, family));
                let export = BundledMeasure.line_width(line, 20.0, family);
                assert_eq!(canvas, export, "{line:?} in {family:?}");
            }
        }
    }
}
