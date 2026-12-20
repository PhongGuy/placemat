//! Tool errors and their wire form: fixed codes a model can read and act on, never board text.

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
    /// The tool failed in a way the caller cannot fix.
    Internal,
    /// The arguments did not decode; `reason` is the decoder's message about them.
    InvalidArguments { reason: String },
}

impl ToolError {
    /// The answer body: `{"error":{"code":..}}`, plus `reason` for `invalid_arguments`.
    pub(crate) fn body(&self) -> Value {
        match self {
            ToolError::NotFound => json!({"error": {"code": "not_found"}}),
            ToolError::Internal => json!({"error": {"code": "internal"}}),
            ToolError::InvalidArguments { reason } => {
                json!({"error": {"code": "invalid_arguments", "reason": reason}})
            }
        }
    }
}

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
