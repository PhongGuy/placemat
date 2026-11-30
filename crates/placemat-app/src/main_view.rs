//! The main window's content: the title bar over the board editor, or over a centred empty
//! state offering to make or open a board while none is open.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, TitleBar};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, PromptLevel,
    Render, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div,
};
use placemat_core::board::Access;
use placemat_core::scene::TextMeasure;

use crate::lifecycle;
use crate::theme;
use crate::updates::{self, Notice, Updater, notice_text};
use crate::viewer::editor::BoardEditor;
use crate::viewer::measure::GpuiMeasure;
use crate::viewer::notice::{self, Tickets, WarningList, error_text, readonly_text, warning_list};
use crate::viewer::open::{OpenedBoard, open_board};
use crate::viewer::{FitBoard, KEY_CONTEXT, NewBoard, OpenBoard, SaveBoard, SaveBoardAs};

/// The file the shown board belongs to.
struct FileState {
    /// The path a save writes to.
    path: PathBuf,
}

/// The window's only view, which also keeps the theme on the OS appearance.
pub struct MainView {
    board: Option<Entity<BoardEditor>>,
    /// The shown board's file; None while no board is shown or the board has no file yet.
    file: Option<FileState>,
    /// Re-renders on the board editor's changes, so the title follows its unsaved state.
    _board_changes: Option<Subscription>,
    error: Option<SharedString>,
    /// Why the last save failed, until a save succeeds or it is dismissed.
    save_error: Option<SharedString>,
    /// The title last handed to the window, so it is set only when it changes.
    window_title: String,
    warnings: Option<WarningList>,
    readonly: Option<SharedString>,
    focus: FocusHandle,
    tickets: Tickets,
    _appearance: Subscription,
    _focus_lost: Subscription,
    _updates: Subscription,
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
        let mut view = MainView {
            board: None,
            file: None,
            _board_changes: None,
            error: None,
            save_error: None,
            window_title: String::new(),
            warnings: None,
            readonly: None,
            focus,
            tickets: Tickets::default(),
            _appearance: appearance,
            _focus_lost: focus_lost,
            _updates: updates,
        };
        if let Some(path) = path {
            view.open(path, cx);
        }
        view
    }

    /// Opens the board at `path` in the background and shows it once it loads, unless a later
    /// open has started meanwhile. A board that fails to open keeps the shown one and its notes
    /// and says why in the error banner; one that opens clears the error and shows its own notes.
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let ticket = self.tickets.issue();
        let measure: Arc<dyn TextMeasure> =
            Arc::new(GpuiMeasure::new(Arc::clone(cx.text_system())));
        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    let measure = Arc::clone(&measure);
                    async move { open_board(path, measure) }
                })
                .await;
            // The window may have closed while the board loaded; then there is nothing to
            // show it in.
            let _ = this.update(cx, |view, cx| {
                if !view.tickets.is_latest(ticket) {
                    return;
                }
                match opened {
                    Ok(opened) => view.show(opened, measure, cx),
                    Err(e) => view.error = Some(error_text(&path, &e).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows `opened` in place of the shown board, with its file and notes; clears the error
    /// and the last save's failure, which belonged to the board it replaces.
    fn show(&mut self, opened: OpenedBoard, measure: Arc<dyn TextMeasure>, cx: &mut Context<Self>) {
        self.file = opened.path.clone().map(|path| FileState { path });
        self.save_error = None;
        self.warnings = warning_list(&opened.loaded.warnings);
        self.readonly = match opened.loaded.access {
            Access::ReadOnly { found } => Some(readonly_text(found).into()),
            Access::ReadWrite | _ => None,
        };
        let editor = cx.new(|cx| BoardEditor::new(opened, measure, cx));
        self._board_changes = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
        self.board = Some(editor);
        self.error = None;
    }

    /// Replaces the shown board with a new, empty one that has no file yet. It takes an open
    /// ticket, so an open still in flight from before no longer lands over it.
    fn new_board(&mut self, cx: &mut Context<Self>) {
        self.tickets.issue();
        let measure: Arc<dyn TextMeasure> =
            Arc::new(GpuiMeasure::new(Arc::clone(cx.text_system())));
        let opened = OpenedBoard::empty(measure.as_ref());
        self.show(opened, measure, cx);
        cx.notify();
    }

    /// Asks for one board file through the system dialog and opens it. A cancel or a dropped
    /// reply does nothing; a dialog the platform cannot show is reported in the error banner,
    /// and an open still in flight from before it no longer lands.
    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let reply = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open board".into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match reply.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(e)) => {
                    let _ = this.update(cx, |view, cx| {
                        view.error = Some(view.tickets.dialog_failed(&e).into());
                        cx.notify();
                    });
                    return;
                }
                Ok(Ok(None)) | Err(_) => None,
            };
            let Some(path) = path else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.open(path, cx));
        })
        .detach();
    }

    /// Writes the shown board to its file, or asks for one as `save_as` does while it has none.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.file {
            Some(file) => {
                let path = file.path.clone();
                self.write_to(path, cx);
            }
            None => self.save_as(window, cx),
        }
    }

    /// Asks for a new file beside the board's own (or in the working directory for a board
    /// without one), gives the name the board extension, and saves there. A name that only
    /// exists once the extension is appended is replaced only after asking, since the dialog
    /// never saw it. A cancel or a dropped reply does nothing.
    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.board.is_none() {
            return;
        }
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
            let picked = match reply.await {
                Ok(Ok(Some(picked))) => picked,
                Ok(Err(e)) => {
                    let text = notice::clean(&format!("Could not show the save dialog: {e}"));
                    let _ = this.update(cx, |view, cx| {
                        view.save_error = Some(text.into());
                        cx.notify();
                    });
                    return;
                }
                Ok(Ok(None)) | Err(_) => return,
            };
            let path = lifecycle::with_board_extension(&picked);
            if path != picked && path.exists() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let message = format!("Replace {}?", notice::clean(&name));
                let answer = this.update_in(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        &message,
                        Some("A file with that name already exists."),
                        &["Replace", "Cancel"],
                        cx,
                    )
                });
                let Ok(answer) = answer else {
                    return;
                };
                if !matches!(answer.await, Ok(0)) {
                    return;
                }
            }
            let _ = this.update(cx, |view, cx| view.write_to(path, cx));
        })
        .detach();
    }

    /// Writes the shown board to `path`, which becomes its file once the write lands. A failure
    /// keeps the board dirty and shows why until a later save succeeds or it is dismissed.
    fn write_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(editor) = &self.board else {
            return;
        };
        match editor.update(cx, |editor, cx| editor.save_to(&path, cx)) {
            Ok(_) => {
                self.file = Some(FileState { path });
                self.save_error = None;
            }
            Err(e) => self.save_error = Some(notice::clean(&e.to_string()).into()),
        }
        cx.notify();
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
        let notice = cx.try_global::<Updater>()?.model().notice()?;
        let theme = cx.theme();
        let fg = theme.info_foreground;
        let button = |id: &'static str, label: &'static str, click: fn(&mut App)| {
            named_button(id)
                .ghost()
                .small()
                .label(label)
                .text_color(fg)
                .on_click(move |_, _, cx| click(cx))
        };
        let later = button("update-later", "Later", updates::dismiss);
        let buttons = match notice {
            Notice::Offered(_) => vec![
                button("update-install", "Install", updates::start_install),
                later,
            ],
            Notice::Downloading(_) => vec![],
            Notice::Ready(_) => vec![
                button("update-restart", "Restart now", updates::restart_now),
                later,
            ],
            Notice::DownloadFailed(_) | Notice::HowTo { .. } => vec![
                button(
                    "update-download-page",
                    "Download page",
                    updates::open_download_page,
                ),
                later,
            ],
        };
        let text = SharedString::from(notice_text(&notice));
        let row = banner("update-notice", Role::Status, &text, theme.info, fg)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(div().flex().gap_1().children(buttons));
        Some(row.test_support().into_any_element())
    }

    /// The banner saying why the last open failed, while it stands.
    fn error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let text = self.error.clone()?;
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
                named_button("board-save-error-dismiss")
                    .ghost()
                    .small()
                    .label("Dismiss")
                    .text_color(theme.danger_foreground)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.save_error = None;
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
                named_button("board-warnings-dismiss")
                    .ghost()
                    .small()
                    .label("Dismiss")
                    .text_color(theme.warning_foreground)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.warnings = None;
                        cx.notify();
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
            None => div()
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
                        .child(
                            named_button("new-board")
                                .label("New board")
                                .on_click(cx.listener(|view, _, _, cx| view.new_board(cx))),
                        )
                        .child(
                            named_button("open-board")
                                .primary()
                                .label("Open board")
                                .on_click(cx.listener(|view, _, _, cx| view.prompt_open(cx))),
                        ),
                )
                .into_any_element(),
        }
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title(cx);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title.clone_from(&title);
        }
        #[cfg(target_os = "macos")]
        window.set_window_edited(self.is_dirty(cx));
        let theme = cx.theme();
        div()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|view, _: &OpenBoard, _, cx| view.prompt_open(cx)))
            .on_action(cx.listener(|view, _: &FitBoard, _, cx| view.fit_board(cx)))
            .on_action(cx.listener(|view, _: &SaveBoard, window, cx| view.save(window, cx)))
            .on_action(cx.listener(|view, _: &SaveBoardAs, window, cx| view.save_as(window, cx)))
            .on_action(cx.listener(|view, _: &NewBoard, _, cx| view.new_board(cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    div()
                        .id("window-title")
                        .aria_label(title.clone())
                        .test_support()
                        .text_sm()
                        .child(title),
                ),
            )
            .children(self.update_banner(cx))
            .children(self.error_banner(cx))
            .children(self.save_error_banner(cx))
            .children(self.readonly_banner(cx))
            .children(self.warnings_banner(cx))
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

/// A kit button whose session (accessibility) id equals its element id `id`, so session and
/// headless trees name it alike.
#[allow(clippy::disallowed_methods)]
fn named_button(id: &'static str) -> Button {
    Button::new(id).accessibility_id(id)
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
    use gpui_kit::accesskit::Node;
    use gpui_kit::{Hsla, Role, SharedString};

    use super::{banner, frame};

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
}
