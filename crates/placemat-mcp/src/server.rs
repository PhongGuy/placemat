//! The MCP server: the handshake that names it and warns the client about board content, and
//! the three read-only tools with their arguments.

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
use crate::read::Query;
use crate::render;

/// Serves the boards under one root. On Unix that is the folder found there when the server was
/// built, and no other that takes its place. Every call reads the disk afresh.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PlacematServer {
    options: McpOptions,
    root: Root,
    /// The one render slot, shared by every clone of the server.
    renders: Arc<Semaphore>,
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
            options,
            renders: Arc::new(Semaphore::new(1)),
            tool_router: Self::tool_router(),
            reads: Arc::new(Semaphore::new(READS_MAX)),
            hook: None,
        }
    }

    /// The options it was started with.
    pub fn options(&self) -> &McpOptions {
        &self.options
    }

    /// Answers `work` from a blocking thread under one of the session's read permits.
    async fn run(
        &self,
        work: impl FnOnce() -> Result<Value, ToolError> + Send + 'static,
    ) -> Result<CallToolResult, ErrorData> {
        run(Arc::clone(&self.reads), self.hook.clone(), work).await
    }
}

/// Optional fields keep `#[serde(default)]` so they stay out of `required`, which makes
/// schemars write `"default": null`; strict clients reject that word, so it is removed here.
fn no_null_defaults(schema: &mut schemars::Schema) {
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
        // The open root borrows the root, so a clone moves to the blocking thread and opens there.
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
        // The board is read here, since the open root borrows the server; only the draw moves
        // to the worker.
        let region = args.region.map(rect);
        let job = self
            .root
            .open()
            .and_then(|root| render::prepare(&root, &args.path, region, args.max_side));
        match job {
            Ok(job) => {
                let ended =
                    render::run(job, &self.options.render, Arc::clone(&self.renders), ct).await;
                render::answer(ended)
            }
            Err(error) => answer(Err(error)),
        }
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
    use std::sync::Arc;
    use std::time::Duration;

    use rmcp::ServiceExt as _;
    use rmcp::model::CallToolRequestParams;

    use super::PlacematServer;
    use crate::McpOptions;
    use crate::blocking::tests::{HANG, gate, next};
    use crate::blocking::{READS_MAX, Stage};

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
            .unwrap()
            .unwrap();
        assert_eq!(tools.len(), 3);
        release.send(()).unwrap();
        release.send(()).unwrap();
        for call in calls {
            let result = tokio::time::timeout(HANG, call)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let text = result.content[0].as_text().unwrap().text.clone();
            assert_ne!(result.is_error, Some(true), "{text}");
            assert!(text.contains(r#""boards":[]"#), "{text}");
        }
        assert_eq!(reads.available_permits(), READS_MAX);
    }
}
