//! `render_board`: the board is read on the calling task, then drawn as a PNG on a blocking
//! worker that gives up when the call is cancelled, and answered as an image and its notice.

use base64::Engine as _;
use placemat_core::board::Board;
use placemat_core::export::{self, ExportError, Options, View};
use placemat_core::scene::Rect;
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::beneath::OpenRoot;
use crate::error::{ToolError, answer as text_answer};
use crate::fence::{IMAGE_NOTICE, fence};
use crate::read::{open_board, revision};
use crate::shape;

/// The longest side an image has when the caller names none, and the most it may ask for.
pub(crate) const MAX_SIDE: u32 = 1568;
/// The least longest side a caller may ask for; smaller requests are raised to it.
pub(crate) const MAX_SIDE_MIN: u32 = 256;

/// A board read and loaded, with the view to draw of it.
pub(crate) struct Job {
    pub(crate) rel: String,
    pub(crate) revision: String,
    pub(crate) board: Board,
    pub(crate) view: View,
}

/// Opens the board at `path` and frames `region` (the whole board for `None`) at `max_side`,
/// clamped to `MAX_SIDE_MIN..=MAX_SIDE` and `MAX_SIDE` when omitted.
pub(crate) fn prepare(
    root: &OpenRoot<'_>,
    path: &str,
    region: Option<Rect>,
    max_side: Option<u32>,
) -> Result<Job, ToolError> {
    let (rel, bytes, loaded) = open_board(root, path)?;
    let side = max_side.unwrap_or(MAX_SIDE).clamp(MAX_SIDE_MIN, MAX_SIDE);
    Ok(Job {
        rel,
        revision: revision(&bytes),
        board: loaded.board,
        view: View::new(region, side),
    })
}

/// A drawn image and the body that says what it shows.
pub(crate) struct Rendered {
    pub(crate) png: Vec<u8>,
    pub(crate) body: Value,
}

/// Why a draw produced no image.
pub(crate) enum Failed {
    /// `stop` said yes before the image was done.
    Stopped,
    /// A failure the caller is told about.
    Tool(ToolError),
}

/// Draws `job` on a white background, asking `stop` as the core goes.
pub(crate) fn draw(job: Job, stop: &dyn Fn() -> bool) -> Result<Rendered, Failed> {
    let (png, shown) = match export::render_view(&job.board, &job.view, &Options::default(), stop) {
        Ok(drawn) => drawn,
        Err(ExportError::Cancelled) => return Err(Failed::Stopped),
        // Any other failure is one the caller cannot act on.
        Err(
            ExportError::Empty
            | ExportError::TooLarge { .. }
            | ExportError::Io(_)
            | ExportError::Render,
        )
        | Err(_) => return Err(Failed::Tool(ToolError::Internal)),
    };
    let body = json!({
        "path": job.rel,
        "revision": job.revision,
        "scale": shown.scale,
        "region": shape::outward(shown.region),
        "width": shown.width,
        "height": shown.height,
        "drawn": shown.drawn,
    });
    Ok(Rendered { png, body })
}

/// How a render call ended: with an answer for the client, or cancelled by it.
pub(crate) enum Ended {
    Answer(Result<Rendered, ToolError>),
    Cancelled,
}

/// Draws `job` on a blocking worker that stops once `ct` is cancelled. A worker that panics
/// or is lost answers `internal`.
pub(crate) async fn run(job: Job, ct: CancellationToken) -> Ended {
    let worker = tokio::task::spawn_blocking(move || draw(job, &|| ct.is_cancelled()));
    match worker.await {
        Ok(Ok(rendered)) => Ended::Answer(Ok(rendered)),
        Ok(Err(Failed::Stopped)) => Ended::Cancelled,
        Ok(Err(Failed::Tool(error))) => Ended::Answer(Err(error)),
        Err(_) => Ended::Answer(Err(ToolError::Internal)),
    }
}

/// A success is the PNG as base64 then one text block: the image notice, a newline and the
/// fenced body. A failure is the usual fenced error; a cancelled call is a protocol error.
pub(crate) fn answer(ended: Ended) -> Result<CallToolResult, ErrorData> {
    match ended {
        Ended::Answer(Ok(Rendered { png, body })) => {
            let data = base64::engine::general_purpose::STANDARD.encode(png);
            let text = format!("{IMAGE_NOTICE}\n{}", fence(&body.to_string()));
            Ok(CallToolResult::success(vec![
                ContentBlock::image(data, "image/png"),
                ContentBlock::text(text),
            ]))
        }
        Ended::Answer(Err(error)) => text_answer(Err(error)),
        Ended::Cancelled => Err(ErrorData::internal_error("the call was cancelled", None)),
    }
}
