# <img src="assets/icon/placemat-32.svg" alt="" width="40" height="40" align="top"> Placemat

**A repo-native whiteboard.** Placemat is a free, open-source desktop app for hand-drawn boards, diagrams with snapping connectors, ERD tables from DBML, and markdown pages that embed boards. Everything is a plain file in your own git repository, so boards are reviewed, branched and merged like code. It is written in Rust and drawn on the GPU with GPUI: no Electron, no webview. Teams will sync through a Potluck server.

## Status

Early, with the first piece of boards in place. You can make a new board or open a `.board` file, draw rectangles, ellipses, diamonds, lines and arrows from the toolbar or by key (V, R, D, O, A, L or 1 to 6, with Shift for squares and 15 degree angles), select, move and delete shapes, undo and redo, and save. The window asks before discarding unsaved changes and reloads a board that git or another program changed on disk. Text, freehand drawing, styling, connectors, ERDs and pages are not built yet. The plan lives in the [issue tracker](https://github.com/PhongGuy/placemat/issues).

## Build and run

You need Rust 1.100 or newer, a C compiler, and on Linux the system libraries listed in [CONTRIBUTING.md](CONTRIBUTING.md#requirements). From a checkout:

    make

That installs `placemat` in `~/.cargo/bin` (or `PREFIX=<dir>` for `<dir>/bin`) and, on Linux, adds a desktop entry and icons under `~/.local/share`. `make uninstall` removes them.

`make run` builds and opens the app without installing it, the same as `cargo run -p placemat-app`. `cargo build --release` puts the `placemat` binary in `target/release`.

## Updates

A release build checks GitHub for a newer release at launch and then every 24 hours while it runs. Each check fetches `latest.json` and its signature from the project's GitHub releases. The request sends your IP address and the User-Agent `placemat/<version>`, with only the `accept`, `accept-encoding` and `host` headers besides and no query string. Nothing else is sent. When a newer release exists, the app shows a notice; the release itself is downloaded only when you click Install. For an install the updater manages, it replaces the app when you quit; otherwise the notice links to the release page.

A download is staged as `placemat-update-*` files beside the AppImage or app bundle, or in the temp directory for the Windows installer, and each launch cleans up what an earlier run left there. On a filesystem that refuses file locks, such as some NFS mounts, that cleanup keeps the files rather than deleting them; they are safe to delete by hand while Placemat is not running.

Checks and downloads go through the HTTP proxy named in `ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY` (upper or lower case; the first in that order holding a valid proxy URL wins) and skip it for hosts listed in `NO_PROXY`. SOCKS proxies are not supported: a `socks` URL in one of these variables still wins, and the request then goes direct or fails.

Set `PLACEMAT_NO_UPDATE_CHECK=1` in the environment to turn the check off. Builds from source, `make install` included, never check unless `PLACEMAT_UPDATE_MANIFEST_URL` points them at a test feed, and a test feed never goes through a proxy.

## Contributing

Issues and pull requests from anyone are welcome, first ones included, and I'll help get a pull request over the line. Building from source, the layout, the checks, CI, the conventions for issues and pull requests, and the gpui-pilot setup are in [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Placemat is dual-licensed under either of

- the MIT license ([LICENSE-MIT](LICENSE-MIT)), or
- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)),

at your option. The bundled fonts and icons keep their own licenses, in [licenses/](licenses/).
