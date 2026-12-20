//! Tool errors and their wire form: fixed codes a model can read and act on, never board text.

use placemat_core::board::{LoadError, OpenError};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

use crate::fence::{NOTICE, fence};

/// The longest `reason` an `invalid_arguments` error carries, in characters.
pub(crate) const REASON_CHARS_MAX: usize = 200;

/// The library's own words before a decoder message; the one place its wording is matched.
const DECODE_PREFIX: &str = "failed to deserialize parameters:";

/// Why a tool call failed, as the client sees it.
#[derive(Debug)]
pub(crate) enum ToolError {
    /// The board or folder is not there, or not one the root serves.
    NotFound,
    /// The served folder is gone, or on Unix another folder or a link has taken its place.
    RootUnavailable,
    /// The tool failed in a way the caller cannot fix.
    Internal,
    /// The arguments did not decode; `reason` is the decoder's message about them.
    InvalidArguments { reason: String },
    /// The path broke a form rule.
    InvalidPath,
    /// The board is over the 16 MiB cap.
    TooLarge,
    /// The board holds more than a loader limit allows; `limit` is the loader's fixed name.
    Limit { limit: &'static str },
    /// The board did not load; `at` is the line and column, for `syntax` and `invalid` only.
    LoadFailed {
        class: &'static str,
        at: Option<(u32, u32)>,
    },
}

impl ToolError {
    /// The answer body: `{"error":{"code":..}}`, plus the fields its code carries.
    pub(crate) fn body(&self) -> Value {
        match self {
            ToolError::NotFound => json!({"error": {"code": "not_found"}}),
            ToolError::RootUnavailable => json!({"error": {"code": "root_unavailable"}}),
            ToolError::Internal => json!({"error": {"code": "internal"}}),
            ToolError::InvalidArguments { reason } => {
                json!({"error": {"code": "invalid_arguments", "reason": reason}})
            }
            ToolError::InvalidPath => json!({"error": {"code": "invalid_path"}}),
            ToolError::TooLarge => json!({"error": {"code": "too_large"}}),
            ToolError::Limit { limit } => json!({"error": {"code": "limit", "limit": limit}}),
            ToolError::LoadFailed { class, at: None } => {
                json!({"error": {"code": "load_failed", "class": class}})
            }
            ToolError::LoadFailed {
                class,
                at: Some((line, col)),
            } => {
                json!({"error": {"code": "load_failed", "class": class, "line": line, "col": col}})
            }
        }
    }
}

// Only fixed words and numbers cross over: no path, I/O text or loader message, since a loader
// message can quote the board.
impl From<OpenError> for ToolError {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::NotAFile => ToolError::NotFound,
            OpenError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => ToolError::NotFound,
            OpenError::Io(_) => ToolError::LoadFailed {
                class: "io",
                at: None,
            },
            OpenError::TooLarge => ToolError::TooLarge,
            OpenError::Load(load) => load.into(),
            _ => LATER,
        }
    }
}

impl From<LoadError> for ToolError {
    fn from(error: LoadError) -> Self {
        let class = match error {
            LoadError::TooLarge => return ToolError::TooLarge,
            LoadError::OverLimit { limit, .. } => return ToolError::Limit { limit },
            LoadError::NotUtf8 => "not_utf8",
            LoadError::NotABoard => "not_a_board",
            LoadError::Newer { .. } => "newer",
            LoadError::Syntax { line, col, .. } => {
                return ToolError::LoadFailed {
                    class: "syntax",
                    at: Some((line, col)),
                };
            }
            LoadError::Invalid { line, col, .. } => {
                return ToolError::LoadFailed {
                    class: "invalid",
                    at: Some((line, col)),
                };
            }
            _ => return LATER,
        };
        ToolError::LoadFailed { class, at: None }
    }
}

/// What a failure the core adds after this server was written answers.
const LATER: ToolError = ToolError::LoadFailed {
    class: "invalid",
    at: None,
};

/// Rewrites a result the tools did not make (the library's answer to arguments that do not
/// decode) as `InvalidArguments`; a result of ours passes through.
pub(crate) fn standard(result: CallToolResult) -> Result<CallToolResult, ErrorData> {
    // Every result a tool or the panic guard makes is one text block opening with the notice.
    let text = |block: &ContentBlock| block.as_text().map(|t| t.text.clone());
    if let [block] = result.content.as_slice()
        && text(block).is_some_and(|t| t.starts_with(NOTICE))
    {
        return Ok(result);
    }
    let message: String = result.content.iter().filter_map(text).collect();
    let reason = message
        .strip_prefix(DECODE_PREFIX)
        .unwrap_or(&message)
        .trim()
        .chars()
        .take(REASON_CHARS_MAX)
        .collect();
    answer(Err(ToolError::InvalidArguments { reason }))
}

/// Ok: `CallToolResult::success`, Err: `CallToolResult::error`; either way one fenced text block.
pub(crate) fn answer(result: Result<Value, ToolError>) -> Result<CallToolResult, ErrorData> {
    Ok(match result {
        Ok(body) => CallToolResult::success(vec![ContentBlock::text(fence(&body.to_string()))]),
        Err(error) => {
            CallToolResult::error(vec![ContentBlock::text(fence(&error.body().to_string()))])
        }
    })
}
