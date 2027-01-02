//! The pilot harness shared by the scenarios: a `gpui-pilot` server in a scratch project,
//! plus helpers that read the element tree.
#![allow(dead_code)]

pub mod dirty;
pub mod kept;
pub mod text;

#[path = "../../../../crates/placemat-app/tests/refusals.rs"]
pub mod refusals;

use std::fs::File;
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Instant;

use placemat_core::board::VERSION;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::Command;

/// `text` with its header moved one version past this build, so it loads read-only.
pub fn newer_board(text: &str) -> String {
    let now = format!("placemat-board version={VERSION}");
    assert!(
        text.starts_with(&now),
        "not a board at VERSION: {:?}",
        text.lines().next()
    );
    text.replacen(&now, &format!("placemat-board version={}", VERSION + 1), 1)
}

/// The server binary: `GPUI_PILOT_BIN`, else `gpui-pilot` on `PATH`.
pub fn server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("GPUI_PILOT_BIN") {
        return PathBuf::from(bin);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("gpui-pilot"))
        .find(|bin| bin.is_file())
        .expect("no gpui-pilot server: install it (see gpui-pilot.toml) or set GPUI_PILOT_BIN")
}

/// The optimised app the session backend launches (gpui-pilot.toml's session build). bwrap
/// binds it at its own path, so an existing binary is canonicalised to drop any `..`.
pub fn session_app() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let app = target.join("timing/placemat-app");
    std::fs::canonicalize(&app).unwrap_or(app)
}

pub struct Pilot {
    pub client: RunningService<RoleClient, ()>,
    _server: tokio::process::Child,
    _root: TempDir,
    _temp: TempDir,
    /// Stand-in session bus; nothing under the pilot may connect to it.
    bus: UnixListener,
}

impl Pilot {
    /// Starts the server in a scratch project whose config launches this package's binary
    /// headless and the optimised app in a session, with a cleared environment that points
    /// the session bus and displays at canaries.
    pub async fn start() -> Pilot {
        let (root, temp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let config = format!(
            "[headless]\nbinary = {:?}\n\n[session]\nbinary = {:?}\n",
            env!("CARGO_BIN_EXE_placemat-pilot"),
            session_app()
        );
        std::fs::write(root.path().join("gpui-pilot.toml"), config).unwrap();
        let bus_path = temp.path().join("session_bus");
        let bus = UnixListener::bind(&bus_path).unwrap();
        bus.set_nonblocking(true).unwrap();
        let mut command = Command::new(server_bin());
        command
            .arg("mcp")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root.path())
            .env("TMPDIR", temp.path())
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", bus_path.display()),
            )
            .env("DISPLAY", ":99")
            .env("WAYLAND_DISPLAY", "gpui-pilot-canary")
            .current_dir(root.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true);
        // A screenshot of a 2560 px window at scale 2 answers with more than the 16 MiB a line may
        // hold by default, and a longer line is dropped, which leaves the call waiting for ever.
        let mut server = command.spawn().unwrap();
        let (read, write) = (server.stdout.take().unwrap(), server.stdin.take().unwrap());
        let transport = AsyncRwTransport::new(read, write).with_max_line_length(64 << 20);
        let client = ().serve(transport).await.unwrap();
        Pilot {
            client,
            _server: server,
            _root: root,
            _temp: temp,
            bus,
        }
    }

    /// Calls `tool`, requires success, and returns the whole result.
    pub async fn call(&self, tool: &str, args: Value) -> CallToolResult {
        let Value::Object(args) = args else {
            panic!("arguments must be an object")
        };
        // Every call logs its wall time, so CI's output sizes the reply windows from evidence.
        let start = Instant::now();
        let result = self
            .client
            .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args))
            .await;
        let ms = start.elapsed().as_millis();
        eprintln!("pilot {tool}: {ms} ms");
        let result = result.unwrap_or_else(|e| panic!("{tool} after {ms} ms: {e}"));
        assert_ne!(
            result.is_error,
            Some(true),
            "{tool} failed after {ms} ms: {:?} {:?}",
            result.structured_content,
            result.content
        );
        result
    }

    pub async fn ok(&self, tool: &str, args: Value) -> Value {
        self.call(tool, args)
            .await
            .structured_content
            .expect("structured content")
    }

    /// Calls `tool`, requires a refusal, and returns what it says.
    pub async fn refused(&self, tool: &str, args: Value) -> String {
        let Value::Object(args) = args else {
            panic!("arguments must be an object")
        };
        let params = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        match self.client.call_tool(params).await {
            Ok(result) => {
                assert_eq!(
                    result.is_error,
                    Some(true),
                    "{tool} went through: {result:?}"
                );
                format!("{:?} {:?}", result.structured_content, result.content)
            }
            Err(e) => e.to_string(),
        }
    }

    pub fn assert_bus_untouched(&self) {
        match self.bus.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("something connected to the session bus: {other:?}"),
        }
    }
}

/// A launch in `mode` at 1280 x 800, scale 1, without a build.
pub fn launch_args(mode: &str) -> Value {
    json!({ "mode": mode, "build": false, "width": 1280, "height": 800, "scale": 1.0 })
}

/// A board fixture from placemat-core, as an absolute path.
pub fn fixture(rel: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/placemat-core/tests/fixtures/boards")
        .join(rel);
    std::fs::canonicalize(&path).unwrap_or(path)
}

/// `launch_args(mode)` with `paths` passed to the app.
pub fn launch_with(mode: &str, paths: &[&Path]) -> Value {
    let mut args = launch_args(mode);
    args["args"] = json!(
        paths
            .iter()
            .map(|p| p.to_str().unwrap())
            .collect::<Vec<_>>()
    );
    args
}

/// `launch_with(mode, paths)` at device `scale`.
pub fn launch_scaled(mode: &str, paths: &[&Path], scale: f64) -> Value {
    let mut args = launch_with(mode, paths);
    args["scale"] = json!(scale);
    args
}

/// Zooms in by `notches` wheel notches about `at`, one notch per `scroll` call, so each step
/// lands as the app's own single-notch zoom.
pub async fn zoom_to(pilot: &Pilot, at: (f64, f64), notches: u32) {
    for _ in 0..notches {
        pilot
            .ok(
                "scroll",
                json!({"target": {"x": at.0, "y": at.1}, "notches": -1}),
            )
            .await;
    }
}

/// Gives a directory its mode back on drop, even when an assertion panics, so its TempDir
/// can be removed.
pub struct Writable<'a>(&'a Path);

impl Drop for Writable<'_> {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o700));
    }
}

/// Makes `dir` read-only, so nothing can be written into it, until the returned guard drops.
pub fn read_only_dir(dir: &Path) -> Writable<'_> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    Writable(dir)
}

/// The tree node for element `id`, if any: a session node carries it as `id`, a headless
/// node as the last segment of its `path`.
pub fn find_node<'a>(tree: &'a Value, id: &str) -> Option<&'a Value> {
    tree["nodes"]
        .as_array()
        .expect("tree nodes")
        .iter()
        .find(|n| {
            n["id"] == json!(id) || n["path"].as_array().and_then(|p| p.last()) == Some(&json!(id))
        })
}

pub fn node<'a>(tree: &'a Value, id: &str) -> &'a Value {
    find_node(tree, id).unwrap_or_else(|| panic!("no {id} in the tree: {tree}"))
}

/// A node's logical bounds as (x, y, w, h).
pub fn rect(n: &Value) -> (f64, f64, f64, f64) {
    let b = &n["bounds"];
    let f = |k: &str| {
        b[k].as_f64()
            .unwrap_or_else(|| panic!("no bounds.{k}: {n}"))
    };
    (f("x"), f("y"), f("w"), f("h"))
}

/// The last path segment of a node, or "" for a numeric one.
pub fn segment(n: &Value) -> &str {
    n["path"]
        .as_array()
        .and_then(|p| p.last())
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// The canvas leaves, in the tree's order: pilot sorts by top, then left, never by push order.
pub fn leaves(tree: &Value) -> Vec<&Value> {
    tree["nodes"]
        .as_array()
        .expect("tree nodes")
        .iter()
        .filter(|n| segment(n).starts_with("shape-"))
        .collect()
}

/// Whether two (x, y, w, h) boxes share a point.
pub fn meets(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    a.0 <= b.0 + b.2 && b.0 <= a.0 + a.2 && a.1 <= b.1 + b.3 && b.1 <= a.1 + a.3
}

/// The launch width in logical pixels (`launch_args`).
pub const WINDOW_W: f64 = 1280.0;

/// A decoded screenshot: 8-bit samples, `samples` per pixel, rows `line` bytes apart.
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub samples: usize,
    pub line: usize,
    pub data: Vec<u8>,
}

pub fn decode(path: &Path) -> Shot {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).unwrap()));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    let samples = info.color_type.samples();
    assert!(samples >= 3, "a colour screenshot: {:?}", info.color_type);
    Shot {
        width: info.width,
        height: info.height,
        samples,
        line: info.line_size,
        data,
    }
}

/// The device-pixel span `(x0, y0, x1, y1)` of the logical box `b`, clipped to the shot.
fn span(shot: &Shot, b: (f64, f64, f64, f64)) -> (u32, u32, u32, u32) {
    let s = f64::from(shot.width) / WINDOW_W;
    let x0 = (b.0 * s).max(0.0) as u32;
    let y0 = (b.1 * s).max(0.0) as u32;
    let x1 = (((b.0 + b.2) * s) as u32).min(shot.width);
    let y1 = (((b.1 + b.3) * s) as u32).min(shot.height);
    (x0, y0, x1.max(x0), y1.max(y0))
}

/// How many device pixels the logical box `b` covers in the shot.
pub fn area(shot: &Shot, b: (f64, f64, f64, f64)) -> usize {
    let (x0, y0, x1, y1) = span(shot, b);
    (x1 - x0) as usize * (y1 - y0) as usize
}

/// The colours of the device pixels in the logical box `b`, row by row.
pub fn pixels(shot: &Shot, b: (f64, f64, f64, f64)) -> impl Iterator<Item = [u8; 3]> + '_ {
    let (x0, y0, x1, y1) = span(shot, b);
    (y0..y1).flat_map(move |y| {
        (x0..x1).map(move |x| {
            let i = y as usize * shot.line + x as usize * shot.samples;
            [shot.data[i], shot.data[i + 1], shot.data[i + 2]]
        })
    })
}

/// Whether the device pixel at (`x`, `y`) is within `tol` of `want` on every channel.
fn matches(shot: &Shot, x: u32, y: u32, want: [u8; 3], tol: u8) -> bool {
    let i = y as usize * shot.line + x as usize * shot.samples;
    shot.data[i..i + 3]
        .iter()
        .zip(want)
        .all(|(&a, b)| a.abs_diff(b) <= tol)
}

/// Pixels inside the logical box `b` within `tol` of `want` on every channel. Counting a
/// whole box, rather than probing one point, keeps glyph ink and antialiasing out of the call.
pub fn near(shot: &Shot, b: (f64, f64, f64, f64), want: [u8; 3], tol: u8) -> usize {
    let (x0, y0, x1, y1) = span(shot, b);
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if matches(shot, x, y, want, tol) {
                n += 1;
            }
        }
    }
    n
}

/// Where `ink` lies inside the logical box `b`: its leftmost column, rightmost column and
/// lowest row in device px, or None when no pixel is within `tol` of it.
pub fn ink_extent(
    shot: &Shot,
    b: (f64, f64, f64, f64),
    ink: [u8; 3],
    tol: u8,
) -> Option<(u32, u32, u32)> {
    let (x0, y0, x1, y1) = span(shot, b);
    let mut e: Option<(u32, u32, u32)> = None;
    for y in y0..y1 {
        for x in x0..x1 {
            if matches(shot, x, y, ink, tol) {
                let v = e.get_or_insert((x, x, y));
                *v = (v.0.min(x), v.1.max(x), v.2.max(y));
            }
        }
    }
    e
}

/// The share of light blue pixels, the hatching of `cross_hatched_boxes`, in the middle ninth of
/// a screenshot saved at `path`.
pub fn hatched_share(path: &Path) -> f64 {
    let shot = decode(path);
    let (x, y) = (shot.width / 3, shot.height / 3);
    let mut blue = 0_u32;
    for at in (y..2 * y).flat_map(|y| (x..2 * x).map(move |x| (x as usize, y as usize))) {
        let i = at.1 * shot.line + at.0 * shot.samples;
        blue += u32::from(shot.data[i + 2] > shot.data[i].saturating_add(40));
    }
    f64::from(blue) / f64::from(x * y)
}

/// The least `hatched_share` of a box that kept its hatching; an outline alone has none.
pub const HATCHED_MIN: f64 = 0.05;
