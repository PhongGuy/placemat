# <img src="assets/icon/placemat-32.svg" alt="" width="40" height="40" align="top"> Placemat

**A repo-native whiteboard.** Placemat is a free, open-source desktop app for hand-drawn boards, diagrams with snapping connectors, ERD tables from DBML, and markdown pages that embed boards. Everything is a plain file in your own git repository, so boards are reviewed, branched and merged like code. It is written in Rust and drawn on the GPU with GPUI: no Electron, no webview. Teams will sync through a Potluck server.

## Status

Boards work; the rest is still to come. You can make a new board or open a `.board` file, pan and zoom around it, and draw rectangles, ellipses, diamonds, lines, arrows, text and freehand ink from the toolbar or by key (V, R, D, O, A, L, T, P or 1 to 8, with Shift for squares and 15 degree angles). Arrows attach to the shapes they point at and stay attached while you move them; hold Ctrl (Cmd on macOS) to drop an end without attaching it. Double-click a shape or arrow to label it, or empty canvas to add text; Enter edits the text of the selected one. A label too long for its shape wraps inside it, as you type, on the canvas and in exports, and the file keeps only the line breaks you typed. You can select, move, resize and delete shapes, restyle them from the style card (stroke and fill colour, fill pattern, width, roughness, dash and arrowheads), copy, cut, paste and duplicate them (Ctrl+C, X, V and D), undo and redo, save, and export a board as SVG (Ctrl+E) or PNG (Ctrl+Shift+E). Ctrl+0 fits the board to the window, and once you have drawn on a board, resizing the window leaves the view where it is. A long PNG export can be cancelled.

From a terminal, the `placemat` command opens a board, exports it as SVG or PNG without opening a window, and prints shell completions. `placemat mcp` lets an AI client list, read and see your boards, and on Linux and macOS make new ones and change them.

Strokes are drawn to look hand-made but tidy: dashed and dotted lines come out as single clean marks, wide strokes have round ends, arrowheads stay clean on rough arrows, shape corners stay joined as Excalidraw draws them, and freehand ink keeps an even width through sharp corners. Curves stay smooth however far you zoom in, and panning around a large board is faster. The window opens at a size that fits your screen, and dark mode is as readable as light mode.

Labels are checked for things that are easy to miss in review. A banner says when labels hold hidden characters (shown on the canvas as `<U+...>` tags) or mix lookalike scripts in one word, such as `pаypal` with a Cyrillic `а`, and a wavy line marks that word on the canvas; Show and Next step through each one. Screen readers can read a shape's full label, even when its short name leaves part of it out.

The window asks before discarding unsaved changes and reloads a board that git or another program changed on disk. While you work it keeps a [recovery copy](#recovery-copies) of them, and offers it at the next start after a crash, along with a short [crash report](#crash-reports) that you can read and send, or not. A board made by a newer Placemat opens read-only rather than losing what this version does not understand. The file format is frozen at version 1 and described in [FORMAT.md](crates/placemat-core/FORMAT.md).

A Potluck server can take pushes of a Placemat repository and checks each board before it accepts it. Syncing from inside the app, diagrams with snapping connectors, ERD tables from DBML and markdown pages are not built yet. The plan lives in the [issue tracker](https://github.com/PhongGuy/placemat/issues).

## Install

Download Placemat for Linux, macOS or Windows from the [latest release](https://github.com/PhongGuy/placemat/releases/latest). The release notes say which file to pick and what to do the first time you open it.

On Windows the installer makes Placemat the program for `.board` files if no other program is, so a double-click opens a board in its own window. If another program has that file type, it keeps it. To use Placemat instead, choose Open with on a board and pick `placemat-app.exe` in Placemat's install folder (`%LOCALAPPDATA%\Placemat` unless you chose another). Uninstalling removes what the installer added for `.board` files. It leaves your boards alone, and a program you have since made the default stays the default.

## Build and run

You need Rust 1.101 or newer, a C compiler, and on Linux the system libraries listed in [CONTRIBUTING.md](CONTRIBUTING.md#requirements). From a checkout:

    make

That installs `placemat-app` and the `placemat` command line that starts it in `~/.cargo/bin` (or `PREFIX=<dir>` for `<dir>/bin`) and, on Linux, adds a desktop entry and icons under `~/.local/share`. When that `bin` folder is not on your `PATH`, the install ends by telling you the line to add to your shell's startup file. `make uninstall` removes them.

Up to 0.2.0 a source install was one binary named `placemat`. To move over, run `make` from the new checkout: it installs `placemat-app`, replaces the old launcher entry with `placemat-app.desktop`, asks cargo which package owns `placemat`, and replaces the one an earlier Placemat source install left with the command line, saying so. A `placemat` that belongs to another cargo package, or that cargo did not install, is never overwritten: the install stops with a message that says which it is and what to do, and the app and its launcher entry are already in place by then. `make uninstall` removes every Placemat source install cargo has on record, whatever version or checkout it came from.

`make run` builds and opens the app without installing it, the same as `cargo run -p placemat-app`. `cargo build --release` puts `placemat-app` and `placemat` in `target/release`.

## Command line

The `.deb` puts `placemat` on your `PATH`, and so does a source install once its `bin` folder is on `PATH`. On macOS it is `/Applications/Placemat.app/Contents/MacOS/placemat`, and on Windows `placemat.exe` sits in the install folder beside `placemat-app.exe`; neither is added to `PATH`. The AppImage has no command line. `placemat --help` (or `placemat help`) lists the commands, `placemat <command> --help` explains one, and `placemat --version` prints the version.

Open a board from a terminal with `placemat board.board` or `placemat open board.board`. The prompt returns as soon as the app has started. A missing file is refused before the app starts, and so is a folder for now: name a `.board` file.

`placemat export board.board` writes a board as an image. It opens no window, needs no display and makes no network request, so it also runs in scripts. `-f svg` or `-f png` picks the format, `-o <file>` names the output and `-o -` writes to standard output, and `--scale 1` or `--scale 2` sets the pixels per board unit of a PNG (2 when not given). Without `-f`, the format comes from the output's extension, and `-o -` gives an SVG. Without `-o`, the image is an SVG, or a PNG with `-f png`, named after the board in the current folder, such as `board.svg`. An existing image is replaced, unless it is read-only. A board is never replaced, by name or through a link: the output is checked before rendering and again just before the image is written, and if another program moved the output's folder or pointed a link at the output in between, the export stops and replaces nothing. A hidden `.<name>.<8 characters>.tmp` file holding the image can then be left in that folder; it is safe to delete. An output that is a folder or has no folder to be written in is refused, and so is a PNG to a terminal. Exit status 0 means the image was written, 1 that the board could not be exported or the image could not be written, 2 that the command line was refused. Repairs made while loading, a board written by a newer Placemat, and characters with no glyph in the bundled fonts are warned about on standard error; a warning does not fail the export, which still exits 0. A PNG of a very large board can take about an hour, or longer on a slow machine, so a script should wrap the command in `timeout`. Ctrl-C during an export can leave a `.<name>.<8 characters>.tmp` file beside the output, which is safe to delete.

`placemat completions <shell>` prints a completion script for bash, zsh, fish or PowerShell. With it, Tab offers the subcommands, `.board` files and folders where a board goes, `export`'s flags and their values, and folders after `mcp`. Load it once per shell:

- bash (4 or newer): `mkdir -p ~/.local/share/bash-completion/completions && placemat completions bash > ~/.local/share/bash-completion/completions/placemat`. That needs the bash-completion package; without it, add `source <(placemat completions bash)` to `~/.bashrc`. On macOS the stock bash is 3.2, where the script loads nothing: use zsh or a newer bash.
- zsh: add `source <(placemat completions zsh)` to `~/.zshrc`, after the line that runs `compinit`. A fresh account has no such line; these two do it:

      autoload -U compinit && compinit
      source <(placemat completions zsh)

  Or save it where zsh loads completions from on demand: `mkdir -p ~/.zfunc && placemat completions zsh > ~/.zfunc/_placemat`, with `fpath=(~/.zfunc $fpath)` in `~/.zshrc` before the line that runs `compinit`.
- fish: `mkdir -p ~/.config/fish/completions && placemat completions fish > ~/.config/fish/completions/placemat.fish`
- PowerShell 7 and Windows PowerShell 5.1: add this line to your profile, the file `$PROFILE` names. The two have separate profiles. If the file is missing, `New-Item -ItemType File -Force $PROFILE` creates it.

      placemat completions powershell | Out-String | Invoke-Expression

  On Windows `placemat.exe` is not on `PATH`, so give its full path in the install folder there:

      & 'C:\path\to\Placemat\placemat.exe' completions powershell | Out-String | Invoke-Expression

  Windows PowerShell 5.1 blocks profiles by default on Windows clients; `Set-ExecutionPolicy RemoteSigned -Scope CurrentUser` allows yours. It also cannot complete a word that is only one or two dashes, or one dash and letters, such as `-f`; type two dashes and a letter, as in `--f`, and Tab works.

### MCP server

`placemat mcp [ROOT]` serves the boards under one folder to an AI client over the Model Context Protocol, on standard input and output. It opens no network connection. On Linux and macOS it can also make new boards in that folder and change the boards there; on Windows it only reads. `ROOT` is the folder whose boards are served, the current folder when not given, and it is never widened to the git repository around it. Your home folder, a folder that contains it, a whole file system such as `/` or a drive, and anything that is not a folder are refused. With `--read-only` the tools that write are not offered at all. To set it up, give your client the command and its arguments. Most take them as JSON:

    { "mcpServers": { "placemat": { "command": "placemat", "args": ["mcp", "/path/to/repo"] } } }

- `list_boards` lists the `.board` files under the folder, or under the folder named in `under`, with each one's path and size. It stops at 500 boards, 64 KiB of JSON, 16 levels down or 50,000 files and folders looked at, and then says `truncated`: pass `under` to look nearer the boards. One folder that is over a limit by itself cannot be listed whole.
- `read_board` returns a board's elements in paint order: ids, positions, labels and any style that is not the default. `region` keeps the elements that touch a rectangle, and `offset` and `limit` page through a large board, 200 elements at a time unless you ask for up to 500. A page also ends at 64 KiB of JSON, and `next_offset` says where the next one starts. `revision` changes when the file does, and `read_only` says the board was written by a newer Placemat.
- `render_board` draws a board as a PNG image, whole or only the part inside `region`, so the model can see what it changed. The image's long side is at most `max_side` pixels (1568 unless you ask for less, never under 256) and it is never drawn at more than 2 pixels per board unit; a region shows detail. The text after it gives the `scale`, the `region` shown in board units, the image size and how many elements were drawn. One render runs at a time: a call that waits 10 seconds for another answers `busy`, and a render that takes longer than 10 seconds answers `timed_out`. A render stopped at its deadline or cancelled still holds the render slot and one processor until it can stop: reading, loading and outlining the board cannot be interrupted, drawing stops only once the current shape is done, and writing the PNG runs to its end. `too_large` says which limit in `cap`: `detail` (too many shapes or too much text; narrow `region`), `png_bytes` (the image would pass 3,750,000 bytes; lower `max_side`), `pixels`, or `file` (the board file is over 16 MiB). One call can take about 20 seconds, 10 waiting for another render and 10 rendering, so give the client a timeout longer than that for this tool.
- `create_board` makes a new, empty board at `path`, and the folders on the way that are missing. It never replaces anything: when a file, a folder or a link already has the name it answers `exists`. A link among the path's folders answers `not_found`, also one that stays inside the served folder, and a path of more than 16 parts answers `invalid_path`. So does a path with a part that holds something which displays as nothing or reorders text: a control character, a hidden character such as a zero-width space, a direction mark, a noncharacter, or white space or a joiner at its start or end. A folder name over 255 bytes or a board name over 241 bytes answers `invalid_path` too. Folders that are there already are checked as well, but boards in them are still read, listed and edited. The answer gives the `revision` that `read_board` returns for the new board. `unconfirmed: true` in the answer means the board is whole but the system could not confirm it is safely on disk. One write runs at a time: a call that waits 10 seconds for another answers `busy`, and a write that takes longer than 10 seconds answers `timed_out`. `write_failed` says why in `class`: `denied`, `no_space` or `io`. Linux and macOS only, and not under `--read-only`.
- `edit_board` changes one board. `ops` is a list of up to 200 changes, applied in order and saved in one write, or not at all: the first change that is refused refuses the call, and `index` says which one. `add` makes a `rect`, `ellipse`, `diamond`, `text` or `line` at `x`, `y`: a box takes `w` and `h` or fits its `label`, a text takes `content` and, of the style fields, only `stroke_colour`, a line takes `to`, the point where it ends. `connect` draws an arrow `from` one end `to` another; an end is an element, `{"id": "a"}`, optionally with an `anchor`, or a point, `{"x": 0, "y": 0}`, and without an anchor the arrow leaves by the side that faces the other end. `move` shifts the elements in `ids` by `dx`, `dy`. `place` puts one element at `x`, `y` as `read_board` reports them, and can set the `w` and `h` of a box. `restyle` sets `stroke_colour`, `width`, `roughness`, `dash`, `fill_colour`, `fill_style`, `start_head` or `end_head` on the elements in `ids`; it skips a listed element a field does not suit, and refuses a field that suits none of them, or a `fill_style` alone when no listed box is filled. `label` sets a text's content, or the label of a box or an arrow. `delete` removes the elements in `ids`; an arrow bound to one stays, with that end left where it was. `add` and `connect` can name the new element with `id`, for later changes in the same call. A field a change does not take is refused, and so is a key the tool does not know: the style names are not the ones `read_board` prints, which nests them under `stroke`, `fill` and `heads`. An arrow's ends and a line's shape cannot be changed; delete it and make it again. The answer gives the new `revision`, `changed`, the `ids` it made, the element `count` and `warnings`, and a call that changes nothing writes nothing. `unconfirmed: true` in the answer means the edit is in the file but the system could not confirm it is safely on disk. Pass the `revision` from `read_board` as `if_revision`, and the call answers `conflict`, with the file's `revision`, when the file has changed since. A `conflict` without a `revision` means the board or its folder changed while the call ran. Nothing is written in either case. Other errors: `not_found` when the path names no board in the folder; `load_failed`, as `read_board` answers it, for a board that does not load; `invalid_arguments`, with a `reason`, for arguments of the wrong type, a key the tool does not know or an empty `ops`; `invalid_op`, with a `reason` (`missing_field`, `unexpected_field`, `unknown_id`, `id_taken`, `bad_id`, `bad_colour`, `unbindable`, `hidden_text`, `blank_text`, `no_extent`, `wrong_kind` or `out_of_range`) and the `field` at fault when there is one; `board_read_only` for a board written by a newer Placemat; `too_large`, with `cap` `ops`, `ids` (500 in one change), `id_refs` (2,000 in one call), `text` (64 KiB in one call) or `file`; `limit` when the board is full; `invalid_path` for a path that is not a board's path inside the folder, or whose file name is longer than 241 bytes, which cannot be edited; `root_unavailable` when the served folder is gone, or when the board's folder was moved as the edit was saved; `internal` for a failure in the server itself. It waits its turn with `create_board` and answers `busy`, `timed_out` and `write_failed` as that tool does; a board the server may not write to, such as a read-only one, is `write_failed` with class `denied`. Linux and macOS only, and not under `--read-only`.

Files and folders whose names start with a dot, `.git` among them, are not listed, read, made or edited, and neither are names that Windows does not allow, such as `con.board`. `read_board`, `edit_board` and `under` follow a link, relative or absolute, when what it names is inside the folder; a link that leads out answers `not_found`. `list_boards` leaves links out of its list.

On Linux, macOS and Windows, a path is resolved and checked, then opened from the served folder one step at a time without following links. This is tested on all three. A file or folder swapped for a link after the check therefore answers `not_found`. If the served folder itself is deleted or replaced while the server runs, every tool answers `root_unavailable`. On Windows a name matches whatever its case, and a short 8.3 name opens the file it stands for; the answer gives the path as it is on disk, and a short name for a dot folder answers `not_found`.

Limits of that protection:

- A program that moves files around in the folder while the server runs can still make it read a hidden (dot) folder inside the served folder. On Linux and Windows it cannot make it read a file or list a board outside through a link. A hard link is not such a link: one in the folder to a file outside is read as an ordinary file.
- On Windows, a file or folder that shows as a reparse point, such as one made by Windows Server data deduplication, the Projected File System or a Windows container layer, is not read or listed: Placemat cannot tell such a file from a link without trusting the program behind it.
- On Linux and macOS, a board inside a folder the server can enter but not list answers `load_failed` with class `io`.

What `create_board` can leave behind:

- Folders it made for a create that then failed stay.
- If the server is killed in the middle of a create, an empty `.board` file can be left. `read_board` refuses it and `create_board` answers `exists` until you delete it.
- A create that answered `timed_out`, was cancelled, or whose answer was lost can still happen afterwards. Calling again then answers `exists`.
- A program that moves the new board's folder out of the served folder during a create takes the empty board with it. The server notices, removes the board and answers `root_unavailable`. If that program moves the folder again first, the board stays where it went; if it puts another file at the board's name first, that file can be the one removed.
- When the served folder itself is moved or replaced during a create, or the new board's folder is moved to another place inside it, no more than 16 folders down, the call answers `root_unavailable` and the empty board stays in the folder that was moved. Nothing is made in a folder put in its place.
- On macOS the board is written with `fsync`, which does not force the drive's own cache.
- Writing is tested on Linux and macOS. On Windows there are no tools that write.

What `edit_board` can do to a board:

- The first edit of a board that was edited by hand rewrites the whole file the way Placemat writes it: its comments and its layout are lost, and the answer carries the warning `normalised`. A board the load had to repair, such as one with a repeated id or an arrow bound to nothing, is written repaired, with the warning `repaired`.
- What a board says reaches the model, and a model that follows it can be led to empty a board over several calls. No call deletes, renames or creates a file, and one call names at most 2,000 elements, but a board that is not in git can be lost this way. Keep boards in git, or serve with `--read-only`.
- A save by the app or another program in the instant between the server's last look at the file and its rename is replaced by the edit. A save any earlier makes the edit answer `conflict`.
- An edit that answered `timed_out`, was cancelled, or whose answer was lost can still have been saved. Read the board again before trying again.
- A board whose folder, or the served folder itself, was moved or replaced after it was read is not saved: the call answers `conflict`, and the board is left as it was. In the short time between the server's last look at the folders and its rename, the edited board goes with the folder instead: the server answers `root_unavailable` and takes nothing back. The edit's temporary file can be in the folder for a moment after it was moved, also when it was moved out of the served folder; the server removes it there. The file stays if the folder loses write permission in the middle of the edit or the server is killed there: for `plan.board` it is a hidden file named like `.plan.board.1a2b3c4d.tmp`, which you can delete.
- A board the server may not write to, such as one set read-only, answers `write_failed` with class `denied`, also for a call that would change nothing. Root may write to any file, so a server run as root edits a read-only board, unless the file system is read-only. A board of another user that the server may write to is replaced by a file that belongs to the server's user.

What a board says reaches the model as data, inside a marked block under a notice not to follow instructions found there. Invisible characters and those that reorder text, such as the zero-width space and the right-to-left override, are written as `\uXXXX`; joiners, direction marks (U+200E, U+200F and U+061C), variation selectors and flag tags can pass as they are, because some scripts and emoji need them. Labels that mix lookalike scripts are flagged. A file that does not load is reported by a short code, with the line and column of a syntax error or an invalid value, and never by quoting it. A call with arguments of the wrong type is answered with what was wrong, so the model can correct it. A line that is not valid JSON gets no reply.

An image cannot be marked that way: the text after it, and the notice the server gives when a session starts, say that it is drawn from a board file and that any text in it is untrusted.

Closing standard input ends the session; calls not yet answered are dropped.

Exit status 1 means the connection failed before the `initialize` reply was sent: standard input closed before `initialize`, or standard output closed before the reply. 0 means the client closed standard input at any point after the reply, including before `initialized`, even if it had stopped reading the answers. 2 means the folder or the command line was refused, or the server could not start. On Linux and macOS, 129, 130 and 143 mean that SIGHUP, SIGINT or SIGTERM stopped it.

## Recovery copies

While a board has unsaved changes, Placemat keeps a copy of it outside your repository and renews it every two seconds. A crash, a shutdown or a killed app then costs a few seconds of drawing at most, and any text you were still typing. The next start offers what was left. The copy is removed once your save is on the disk or you choose Don't Save. One that is offered stays until you discard it, or restore it and then save or choose Don't Save. If no copy can be kept, the app says so.

Copies are ordinary `.board` files, not encrypted, in a folder only your user can open on Linux and macOS and with your profile's permissions on Windows:

- Linux: `~/.local/state/dev.placemat.app/recovery`, or under `$XDG_STATE_HOME` when that is set
- macOS: `~/Library/Application Support/dev.placemat.app/recovery`
- Windows: `%LOCALAPPDATA%\dev.placemat.app\recovery`

Uninstalling leaves them there. To remove them all, quit Placemat and delete that folder.

## Crash reports

After most crashes Placemat leaves a small report on your computer, and the next start offers it. The report names the version, the system and processor, and the place in the source code where it happened, on the main thread or in the background. If another error came shortly before, it names that place too, and the time between them. A crash that stops the app at once, such as one in a graphics driver, leaves no report. A report holds no board content, no error message and none of your file or folder names. Placemat never sends it. Report on GitHub shows you the whole text first, then opens the bug form in your browser with that text filled in, and nothing is posted until you submit the form. Copy details puts the text on the clipboard.

Don't show again turns reports off: none is written or offered from then on. The start screen then says so, with a button that turns them on again. Reports are in the folder `crashes` beside the `recovery` folder above, and an empty file named `off` in there is what turns them off.

## Updates

A release build checks GitHub for a newer release at launch and then every 24 hours while it runs. Each check fetches `latest.json` and its signature from the project's GitHub releases. The request sends your IP address and the User-Agent `placemat/<version>`, with only the `accept`, `accept-encoding` and `host` headers besides and no query string. Nothing else is sent. When a newer release exists, the app shows a notice. Its What's new button lists what changed since your version: only when you click it, the app fetches the release's `notes.json`, which must match the SHA-256 digest the signed manifest lists. The release itself is downloaded only when you click Install. Before anything is installed, the manifest's signature is checked and the download must match the SHA-256 digest the manifest lists. When you quit, the AppImage or the macOS app is replaced in place and the Windows installer runs; a `.deb` install is left to your package manager, so its notice links to the release page instead. Restart now installs the update in the same way, then starts the new version with the board you had open; a new board you chose not to save is gone, so the start screen shows. If another window has already updated the AppImage or the macOS app, that version stays and this window's download is dropped.

On Windows the update installs when you quit, if no other Placemat window is open. If others are open, it is kept on disk, and the last window to quit checks its signature and digest again and installs it, whichever window downloaded it. If two windows quit at the same moment, it can wait until the next time you quit Placemat with no other window open. If Windows signs out or shuts down first, nothing is installed then; the update is kept for the next time you quit Placemat. If the setup is cancelled or fails to start, that download is used up and the update is offered again the next time Placemat starts. The installer does not close an open window: it waits about ten seconds for it to quit, then asks you to save your boards and close every Placemat window. Nothing is installed until you do. A running `placemat mcp` server does not stop the update: its program is moved aside as `placemat.exe.old` (or `.old1` and so on), and a later update or the uninstaller removes it once the server has stopped. If the program cannot be moved, the installer asks you to close what is using it and try again; if you cancel, the setup ends with nothing installed and the update is offered again the next time Placemat starts.

A download is staged as `placemat-update-*` files beside the AppImage or app bundle, or in the temp directory for the Windows installer, and each launch cleans up what an earlier run left there. On a filesystem that refuses file locks, such as some NFS mounts, that cleanup keeps the files rather than deleting them; they are safe to delete by hand while Placemat is not running. A Windows update kept for the last window, or because Windows signed out or shut down, is a `placemat-pending-<version>` folder in the temp directory; a launch removes it if it is not newer than the running version.

Checks and downloads go through the HTTP proxy named in `ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY` (upper or lower case; the first in that order holding a valid proxy URL wins) and skip it for hosts listed in `NO_PROXY`. SOCKS proxies are not supported: a `socks` URL in one of these variables still wins, and the request then goes direct or fails.

Set `PLACEMAT_NO_UPDATE_CHECK=1` in the environment to turn the check off; a window started with it does not install an update another window left. Builds from source, `make install` included, never check unless `PLACEMAT_UPDATE_MANIFEST_URL` points them at a test feed, and a test feed never goes through a proxy.

## Contributing

Issues and pull requests from anyone are welcome, first ones included, and I'll help get a pull request over the line. Building from source, the layout, the checks, CI, the conventions for issues and pull requests, and the gpui-pilot setup are in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Placemat is dual-licensed under either of

- the MIT license ([LICENSE-MIT](LICENSE-MIT)), or
- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)),

at your option. The bundled fonts and icons keep their own licenses, in [licenses/](licenses/).
