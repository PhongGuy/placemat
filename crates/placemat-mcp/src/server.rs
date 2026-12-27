//! The MCP server: the handshake that names it and warns the client about board content, and
//! the tools with their arguments.

use std::sync::Arc;

use placemat_core::scene::Rect;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::McpOptions;
use crate::beneath::Root;
use crate::blocking::{Hook, READS_MAX, run};
use crate::error::{ToolError, answer, standard};
use crate::fence::{IMAGES, NOTICE, caught};
use crate::lanes::Lanes;
use crate::read::Query;
use crate::render;
#[cfg(unix)]
use crate::slot;

/// Serves the boards under one root. On Unix that is the folder found there when the server was
/// built, and no other that takes its place. Every call reads the disk afresh.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PlacematServer {
    options: McpOptions,
    root: Root,
    /// Where every call's work runs, shared by every clone so calls made in turn share a thread.
    lanes: Lanes,
    /// The one render slot, shared by every clone of the server.
    renders: Arc<Semaphore>,
    /// The one write slot, shared by every clone of the server.
    #[cfg(unix)]
    writes: Arc<Semaphore>,
    tool_router: ToolRouter<Self>,
    /// Shared by every clone, so the cap holds across the whole session.
    reads: Arc<Semaphore>,
    /// Set only by unit tests, to hold a read at a stage they can watch.
    hook: Option<Hook>,
}

impl PlacematServer {
    /// A server for the folder and settings in `options`.
    pub fn new(options: McpOptions) -> Self {
        PlacematServer {
            root: Root::new(options.root().to_path_buf()),
            tool_router: Self::routes(&options),
            lanes: Lanes::new(options.idle, options.release),
            options,
            renders: Arc::new(Semaphore::new(1)),
            #[cfg(unix)]
            writes: Arc::new(Semaphore::new(1)),
            reads: Arc::new(Semaphore::new(READS_MAX)),
            hook: None,
        }
    }

    /// The tools this session offers: the ones that read, and on Unix the ones that write
    /// unless read-only serving was asked for.
    #[cfg(unix)]
    fn routes(options: &McpOptions) -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        if !options.read_only {
            router += Self::write_router();
        }
        router
    }

    /// The tools this session offers. Nothing writes here yet, whatever was asked for.
    #[cfg(not(unix))]
    fn routes(_options: &McpOptions) -> ToolRouter<Self> {
        Self::tool_router()
    }

    /// The options it was started with.
    pub fn options(&self) -> &McpOptions {
        &self.options
    }

    /// Answers `work` from a lane under one of the session's read permits.
    async fn run(
        &self,
        work: impl FnOnce() -> Result<Value, ToolError> + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
        let (lanes, reads) = (self.lanes.clone(), Arc::clone(&self.reads));
        run(lanes, reads, self.hook.clone(), work).await
    }
}

/// Optional fields keep `#[serde(default)]` so they stay out of `required`, which makes
/// schemars write `"default": null`; strict clients reject that word, so it is removed here.
pub(crate) fn no_null_defaults(schema: &mut schemars::Schema) {
    let Some(properties) = schema.get_mut("properties").and_then(|p| p.as_object_mut()) else {
        return;
    };
    for property in properties.values_mut() {
        if let Some(map) = property.as_object_mut()
            && map.get("default").is_some_and(|d| d.is_null())
        {
            map.remove("default");
        }
    }
}

/// `render_board` refuses a region without area, so its schema gives `w` and `h` a minimum of 1;
/// `read_board` shares the region type and keeps 0.
fn render_schema(schema: &mut schemars::Schema) {
    no_null_defaults(schema);
    for side in ["w", "h"] {
        let pointer = format!("/properties/region/properties/{side}");
        if let Some(Value::Object(map)) = schema.pointer_mut(&pointer) {
            map.insert("minimum".to_owned(), 1.into());
        }
    }
}

/// The arguments of `list_boards`.
#[derive(Deserialize, JsonSchema)]
#[schemars(transform = no_null_defaults)]
struct ListArgs {
    /// Folder under the root to list, relative with `/` separators; the root when omitted.
    #[serde(default)]
    #[schemars(with = "String")]
    under: Option<String>,
}

/// The arguments of `read_board`.
#[derive(Deserialize, JsonSchema)]
#[schemars(transform = no_null_defaults)]
struct ReadArgs {
    /// The board, relative to the root with `/` separators.
    path: String,
    /// Only elements whose bounds touch this rectangle.
    #[serde(default)]
    #[schemars(with = "Region")]
    region: Option<Region>,
    /// Elements to skip, in paint order.
    #[serde(default)]
    #[schemars(with = "u32")]
    offset: Option<u32>,
    /// Most elements to return, default 200, at most 500.
    #[serde(default)]
    #[schemars(with = "u32", range(min = 1, max = 500))]
    limit: Option<u32>,
}

/// The arguments of `render_board`.
#[derive(Deserialize, JsonSchema)]
#[schemars(transform = render_schema)]
struct RenderArgs {
    /// The board, relative to the root with `/` separators.
    path: String,
    /// Only the part inside this rectangle, in board units; `w` and `h` at least 1.
    #[serde(default)]
    #[schemars(with = "Region")]
    region: Option<Region>,
    /// The image's longest side in pixels: default 1568, from 256 to 1568.
    #[serde(default)]
    #[schemars(with = "u32", range(min = 256, max = 1568))]
    max_side: Option<u32>,
}

/// The arguments of `create_board`.
#[cfg(unix)]
#[derive(Deserialize, JsonSchema)]
struct CreateArgs {
    /// Where the new board goes, relative to the root with `/` separators; it must end in `.board`.
    path: String,
}

/// A rectangle in board units, written inline so the schema holds no reference.
#[derive(Deserialize, JsonSchema)]
#[schemars(inline)]
struct Region {
    /// Left edge.
    x: i32,
    /// Top edge.
    y: i32,
    /// Width.
    w: u32,
    /// Height.
    h: u32,
}

/// A region as a scene rectangle. The sums are taken in f64, so a region at the edge of i32
/// with a u32::MAX size holds.
fn rect(r: Region) -> Rect {
    let (x, y) = (f64::from(r.x), f64::from(r.y));
    Rect::new(x, y, x + f64::from(r.w), y + f64::from(r.h))
}

#[tool_router]
impl PlacematServer {
    #[tool(
        description = "List the .board files under the root folder, or under `under`: each board's path relative to the root and its size in bytes, at most 500 boards and 64 KiB of JSON. `truncated: true` means a limit left boards out or folders unread: pass `under` with a folder nearer the boards to see the rest. One folder that is over a limit by itself cannot be listed whole.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_boards(
        &self,
        Parameters(args): Parameters<ListArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // The open root borrows the root, so a clone moves to the lane and opens there.
        let root = self.root.clone();
        self.run(move || {
            let under = args.under.as_deref();
            root.open()
                .and_then(|root| crate::walk::list_boards(&root, under))
        })
        .await
    }

    #[tool(
        description = "Read one board: its elements in paint order (rect, ellipse, diamond, text, arrow, line, freedraw) with ids, positions in whole board units, labels and the style fields that are not the default. `revision` names the bytes that were read: when it differs between two pages the file changed, so start again at offset 0. `read_only: true` means the board was written by a newer Placemat. `count` is the number of elements on the board, or in `region` when given. When `next_offset` is present, call again with it as `offset`. `cut: true` marks a text that was shortened; `lookalike` names the scripts a text mixes in one word.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn read_board(
        &self,
        Parameters(args): Parameters<ReadArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let query = Query {
            region: args.region.map(rect),
            offset: args.offset.unwrap_or(0),
            limit: args.limit,
        };
        let root = self.root.clone();
        self.run(move || {
            root.open()
                .and_then(|root| crate::read::read_board(&root, &args.path, &query))
        })
        .await
    }

    #[tool(
        description = "Draw one board as a PNG image, whole or only the part inside `region` (board units), to check its layout. The image's longest side is at most `max_side` pixels (default 1568, from 256 to 1568), and it is never drawn at more than 2 pixels per board unit; use a region to see detail. The text after the image gives `revision`, `scale` (pixels per board unit), the `region` shown, `width`, `height` and how many elements were `drawn`. The image shows untrusted board content. Errors: `too_large` with `cap` \"detail\" (narrow `region`), \"png_bytes\" (lower `max_side`), \"pixels\" or \"file\"; `busy` (another render is running: call again); `timed_out`; `empty`.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn render_board(
        &self,
        Parameters(args): Parameters<RenderArgs>,
        ct: CancellationToken,
    ) -> Result<CallToolResult, ErrorData> {
        // A region without area draws nothing, so it is refused before the board is read.
        if args.region.as_ref().is_some_and(|r| r.w == 0 || r.h == 0) {
            let reason = "region w and h must be at least 1".to_owned();
            return answer(Err(ToolError::InvalidArguments { reason }));
        }
        // A queued call holds only its arguments: the worker opens and reads the board once
        // it has the permit, on the render's deadline.
        let region = args.region.map(rect);
        let root = self.root.clone();
        let prepare = move || {
            root.open()
                .and_then(|root| render::prepare(&root, &args.path, region, args.max_side))
        };
        let (lanes, renders) = (self.lanes.clone(), Arc::clone(&self.renders));
        render::answer(render::run(prepare, &self.options.render, lanes, renders, ct).await)
    }
}

#[cfg(unix)]
#[tool_router(router = write_router)]
impl PlacematServer {
    #[tool(
        description = "Make a new, empty board at `path`, a path relative to the root that ends in `.board` and has at most 16 parts; folders on the way that are missing are made. A part that holds a control character, a hidden character such as a zero-width space, a direction mark or a noncharacter, or that starts or ends with white space or a joiner, answers `invalid_path`, and so does a folder name over 255 bytes or a file name over 241 bytes; boards already in such a folder can still be read and edited. Nothing is ever replaced: `exists` means something already has that name, and it can be an entry `list_boards` does not show, such as a link or a folder. The answer gives the `path` and the `revision` that `read_board` will return for it; `unconfirmed: true` means the board is whole but the system could not confirm it is safely on disk. One write runs at a time: `busy` means another write held the turn for 10 seconds, so call again. After `timed_out`, a cancelled call or a lost answer the board may still have been made: call again, and `exists` then means the first call landed. After `root_unavailable` an empty board may remain in a folder that was moved while the call ran: at another path inside the root, or in the served folder itself, wherever that is now. `write_failed` says why in `class`: `denied`, `no_space` or `io`.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_board(
        &self,
        Parameters(args): Parameters<CreateArgs>,
        ct: CancellationToken,
    ) -> Result<CallToolResult, ErrorData> {
        let (root, steps) = (self.root.clone(), self.options.steps.clone());
        let work = move |stop: &dyn Fn() -> bool| {
            let note = |line| crate::create::note_to(&mut std::io::stderr(), line);
            crate::create::create_board(&root, &args.path, &steps, stop, &note)
        };
        let (lanes, writes) = (self.lanes.clone(), Arc::clone(&self.writes));
        slot::answer(slot::run(work, &self.options.write, lanes, writes, ct).await)
    }

    #[tool(
        description = "Change one board. `ops` are applied in order and saved in one write, or not at all: the first op that is refused refuses the whole call, and `index` in the error says which op. Each op is an object whose `op` is one of: `add` (`kind` rect, ellipse, diamond, text or line, with `x`, `y`; a text needs `content` and takes `stroke_colour` alone of the style fields, a line needs `to` as a point; a box takes `w` and `h` or fits its `label`), `connect` (an arrow `from` one end `to` another, each end `{\"id\"}`, `{\"id\", \"anchor\"}` or `{\"x\", \"y\"}`), `move` (`ids`, `dx`, `dy`), `place` (`id` at `x`, `y` as `read_board` gives them; `w`, `h` for a rect, ellipse or diamond), `restyle` (`ids` and at least one style field), `label` (`id`, `text`) or `delete` (`ids`). `add` and `connect` take an `id` for the new element, which later ops in the call can use. A field an op does not take is refused, never ignored. `restyle` skips listed elements a field does not suit, and refuses a field that suits none. The style fields are `stroke_colour`, `width`, `roughness`, `dash`, `fill_colour`, `fill_style`, `start_head` and `end_head`: not the names in `read_board`'s output, which nests them under `stroke`, `fill` and `heads`. An arrow's ends and a line's shape cannot be changed: delete it and make it again. The answer gives the new `revision`, `changed`, `ids` (the id each `add` and `connect` made, null for the other ops), `count` and `warnings`; a call that changes nothing writes nothing. Pass the `revision` from `read_board` as `if_revision`: `conflict` means the file has changed since and nothing was written, so read it again; one without a `revision` means the file, its folder or the served folder changed while the call ran. A board that is read-only for the server answers `write_failed` with class `denied`. After `root_unavailable` the edit may have been saved in a folder that was moved while the call ran. After `timed_out`, a cancelled call or a lost answer, read the board again before retrying: the edit may have been saved. The first edit of a board that was edited by hand rewrites the whole file in Placemat's own form, loses its comments and answers the warning `normalised`. A board whose file name is longer than 241 bytes cannot be edited: it answers `invalid_path`. Limits: 200 ops a call, 500 ids in one op, 2,000 ids in one call, 64 KiB of `label`, `content` and `text` in one call; the transport refuses a request over 16 MiB as error -32600.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn edit_board(
        &self,
        Parameters(args): Parameters<crate::edit::EditArgs>,
        ct: CancellationToken,
    ) -> Result<CallToolResult, ErrorData> {
        // The decoder has no rule for an empty list, so it is refused here.
        if args.ops.is_empty() {
            return answer(Err(ToolError::InvalidArguments {
                reason: "ops is empty".to_owned(),
            }));
        }
        let (root, steps) = (self.root.clone(), self.options.steps.clone());
        let work =
            move |stop: &dyn Fn() -> bool| crate::edit::edit_board(&root, &args, &steps, stop);
        let (lanes, writes) = (self.lanes.clone(), Arc::clone(&self.writes));
        slot::answer(slot::run(work, &self.options.write, lanes, writes, ct).await)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PlacematServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("placemat", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!("{NOTICE} {IMAGES}"))
    }

    // Every call runs under the panic guard, and a completed result the tools did not make
    // (arguments that did not decode) is rewritten into the standard wrapped error.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let response = caught(
            self.tool_router
                .call(ToolCallContext::new(self, request, context)),
        )
        .await?;
        let CallToolResponse::Complete(result) = response else {
            return Ok(response);
        };
        standard(result).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Mutex};
    use std::thread::current;
    use std::time::Duration;

    use rmcp::ServiceExt as _;
    use rmcp::model::CallToolRequestParams;

    use super::PlacematServer;
    use crate::McpOptions;
    use crate::blocking::tests::{HANG, gate, next};
    use crate::blocking::{Hook, READS_MAX, Stage};

    #[tokio::test]
    async fn a_tool_that_panics_answers_internal_and_the_server_keeps_answering() {
        let dir = tempfile::tempdir().unwrap();
        let mut server = PlacematServer::new(McpOptions::new(dir.path().to_path_buf()));
        // No tool has a known way to panic, so one route's body is swapped for one that does.
        server.tool_router.map.get_mut("read_board").unwrap().call =
            Arc::new(|_| Box::pin(async { panic!("payload that may quote a board") }));
        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_io).await.unwrap();
        let call = async |tool: &'static str| {
            let answer = client.peer().call_tool(CallToolRequestParams::new(tool));
            // An unguarded panic leaves the call unanswered for ever; the timeout makes it a failure.
            let result = tokio::time::timeout(Duration::from_secs(20), answer)
                .await
                .unwrap_or_else(|_| panic!("{tool} was never answered"))
                .unwrap();
            let text = result.content[0].as_text().unwrap().text.clone();
            (result.is_error == Some(true), text)
        };
        let (failed, text) = call("read_board").await;
        assert!(failed, "{text}");
        assert!(text.contains(r#"{"error":{"code":"internal"}}"#), "{text}");
        assert!(!text.contains("payload"), "{text}");
        let (failed, text) = call("list_boards").await;
        assert!(!failed, "{text}");
        assert!(text.contains(r#""boards":[]"#), "{text}");
    }

    #[tokio::test]
    async fn reads_hold_both_permits_off_the_runtime_thread_while_the_server_still_answers() {
        let dir = tempfile::tempdir().unwrap();
        let mut server = PlacematServer::new(McpOptions::new(dir.path().to_path_buf()));
        let (hook, release, mut heard) = gate();
        server.hook = Some(hook);
        let reads = Arc::clone(&server.reads);
        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_io).await.unwrap();
        let calls: Vec<_> = (0..2)
            .map(|_| {
                let peer = client.peer().clone();
                tokio::spawn(async move {
                    peer.call_tool(CallToolRequestParams::new("list_boards"))
                        .await
                })
            })
            .collect();
        let mut running = 0;
        while running < 2 {
            if next(&mut heard).await == Stage::Running {
                running += 1;
            }
        }
        assert_eq!(reads.available_permits(), 0);
        // This test runs on one thread: the list answers only because neither read is on it.
        let tools = tokio::time::timeout(HANG, client.peer().list_all_tools())
            .await
            .expect("the tool list was never answered")
            .unwrap();
        assert_eq!(tools.len(), if cfg!(unix) { 5 } else { 3 });
        release.send(()).unwrap();
        release.send(()).unwrap();
        for call in calls {
            let result = tokio::time::timeout(HANG, call)
                .await
                .expect("a read was never answered")
                .unwrap()
                .unwrap();
            let text = result.content[0].as_text().unwrap().text.clone();
            assert_ne!(result.is_error, Some(true), "{text}");
            assert!(text.contains(r#""boards":[]"#), "{text}");
        }
        assert_eq!(reads.available_permits(), READS_MAX);
    }

    #[tokio::test]
    async fn calls_in_turn_share_one_thread_even_after_two_ran_at_once() {
        const BOARD: &str = r##"placemat-board version=1

rect "a" {
    at 0 0
    seed 1
    size 200 100
    fill none
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a1"
}
"##;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::write(root.join("a.board"), BOARD).unwrap();
        // Which tool's work was seen, and on which threads.
        let (kinds, threads) = (Mutex::default(), Mutex::default());
        let seen = Arc::new((kinds, threads));
        let saw = |kind: &'static str| {
            let seen: Arc<(Mutex<HashSet<_>>, Mutex<HashSet<_>>)> = Arc::clone(&seen);
            move || {
                seen.0.lock().unwrap().insert(kind);
                seen.1.lock().unwrap().insert(current().id());
            }
        };
        let options = McpOptions::new(root).render_stop_hook(saw("render"));
        #[cfg(unix)]
        let options = options.write_step_hook({
            let saw = saw("write");
            move |_| {
                saw();
                None
            }
        });
        let mut server = PlacematServer::new(options);
        // The first two reads wait for each other, so two threads are there to choose from.
        let (read, reads, both) = (saw("read"), AtomicUsize::new(0), Barrier::new(2));
        server.hook = Some(Hook(Arc::new(move |stage| {
            if stage == Stage::Running {
                read();
                if reads.fetch_add(1, Ordering::SeqCst) < 2 {
                    both.wait();
                }
            }
        })));
        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_io).await.unwrap();
        let call = async |tool: &'static str, path: &str| {
            let arguments = serde_json::json!({"path": path});
            let arguments = arguments.as_object().unwrap().clone();
            let call = CallToolRequestParams::new(tool).with_arguments(arguments);
            let result = tokio::time::timeout(HANG, client.peer().call_tool(call))
                .await
                .unwrap_or_else(|_| panic!("{tool} was never answered"))
                .unwrap();
            assert_ne!(result.is_error, Some(true), "{tool}: {:?}", result.content);
        };
        tokio::join!(call("read_board", "a.board"), call("read_board", "a.board"));
        let at_once = std::mem::take(&mut *seen.1.lock().unwrap());
        assert_eq!(at_once.len(), 2);
        for round in 0..10 {
            call("read_board", "a.board").await;
            call("render_board", "a.board").await;
            if cfg!(unix) {
                call("create_board", &format!("made{round}.board")).await;
            }
        }
        let kinds = seen.0.lock().unwrap().len();
        assert_eq!(kinds, if cfg!(unix) { 3 } else { 2 });
        assert_eq!(seen.1.lock().unwrap().len(), 1, "threads used");
    }
}
