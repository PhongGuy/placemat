//! Tool errors and their wire form: fixed codes a model can read and act on, never board text.

use placemat_core::board::{LoadError, OpenError};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Value, json};

use crate::fence::{IMAGE_NOTICE, NOTICE, fence};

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
    /// A cap was passed: "file" for the 16 MiB board cap, a render cap, or an edit call cap;
    /// `index` is the op at fault, for a cap one op passes alone.
    TooLarge {
        cap: &'static str,
        index: Option<usize>,
    },
    /// The whole board has nothing to draw.
    Empty,
    /// The board holds, or op `index` of an edit would make it hold, more than a board limit
    /// allows; `limit` is the limit's fixed name.
    Limit {
        limit: &'static str,
        index: Option<usize>,
    },
    /// The board did not load; `at` is the line and column, for `syntax` and `invalid` only.
    LoadFailed {
        class: &'static str,
        at: Option<(u32, u32)>,
    },
    /// A render ran past its deadline.
    TimedOut,
    /// Another render held the one render slot for the whole queue wait.
    Busy,
    /// Something is at the name a create was to make.
    #[cfg(unix)]
    Exists,
    /// A write failed; `class` is "denied", "no_space" or "io".
    #[cfg(unix)]
    WriteFailed { class: &'static str },
    /// Op `index` of an edit broke a rule: `reason` is the fixed word for it, `field` the one
    /// field at fault, `id` the well-formed id at fault.
    #[cfg(unix)]
    InvalidOp {
        index: usize,
        reason: &'static str,
        field: Option<&'static str>,
        id: Option<String>,
    },
    /// The board no longer holds the bytes the edit was checked against; `revision` names the
    /// file's when it is known.
    #[cfg(unix)]
    Conflict { revision: Option<String> },
    /// The board is of a newer format than this build writes.
    #[cfg(unix)]
    BoardReadOnly,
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
            ToolError::TimedOut => json!({"error": {"code": "timed_out"}}),
            ToolError::Busy => json!({"error": {"code": "busy"}}),
            #[cfg(unix)]
            ToolError::Exists => json!({"error": {"code": "exists"}}),
            #[cfg(unix)]
            ToolError::WriteFailed { class } => {
                json!({"error": {"code": "write_failed", "class": class}})
            }
            #[cfg(unix)]
            ToolError::InvalidOp {
                index,
                reason,
                field,
                id,
            } => {
                let mut error = json!({"code": "invalid_op", "index": index, "reason": reason});
                if let Some(field) = field {
                    error["field"] = json!(field);
                }
                if let Some(id) = id {
                    error["id"] = json!(id);
                }
                json!({"error": error})
            }
            #[cfg(unix)]
            ToolError::Conflict { revision } => {
                let mut error = json!({"code": "conflict"});
                if let Some(revision) = revision {
                    error["revision"] = json!(revision);
                }
                json!({"error": error})
            }
            #[cfg(unix)]
            ToolError::BoardReadOnly => json!({"error": {"code": "board_read_only"}}),
            ToolError::TooLarge { cap, index } => {
                let mut error = json!({"code": "too_large", "cap": cap});
                if let Some(index) = index {
                    error["index"] = json!(index);
                }
                json!({"error": error})
            }
            ToolError::Empty => json!({"error": {"code": "empty"}}),
            ToolError::Limit { limit, index } => {
                let mut error = json!({"code": "limit", "limit": limit});
                if let Some(index) = index {
                    error["index"] = json!(index);
                }
                json!({"error": error})
            }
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
            OpenError::TooLarge => FILE_TOO_LARGE,
            OpenError::Load(load) => load.into(),
            _ => LATER,
        }
    }
}

impl From<LoadError> for ToolError {
    fn from(error: LoadError) -> Self {
        let class = match error {
            LoadError::TooLarge => return FILE_TOO_LARGE,
            LoadError::OverLimit { limit, .. } => return ToolError::Limit { limit, index: None },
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

/// A board over the 16 MiB file cap, whether found on reading or on writing it.
pub(crate) const FILE_TOO_LARGE: ToolError = ToolError::TooLarge {
    cap: "file",
    index: None,
};

/// What a failure the core adds after this server was written answers.
const LATER: ToolError = ToolError::LoadFailed {
    class: "invalid",
    at: None,
};

/// Passes a result of ours unchanged: one text block opening with NOTICE, or an `image/png`
/// block followed by one text block opening with IMAGE_NOTICE, a newline and NOTICE. Rewrites
/// anything else (the library's answer to arguments that do not decode) as InvalidArguments.
pub(crate) fn standard(result: CallToolResult) -> Result<CallToolResult, ErrorData> {
    // Our results are exactly those two shapes; the library's never carries an image or the notice.
    let text = |block: &ContentBlock| block.as_text().map(|t| t.text.clone());
    let pictured = format!("{IMAGE_NOTICE}\n{NOTICE}");
    let ours = match result.content.as_slice() {
        [block] => text(block).is_some_and(|t| t.starts_with(NOTICE)),
        [ContentBlock::Image(image), block] => {
            image.mime_type == "image/png" && text(block).is_some_and(|t| t.starts_with(&pictured))
        }
        _ => false,
    };
    if ours {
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

#[cfg(test)]
mod tests {
    use rmcp::model::{CallToolResult, ContentBlock};

    use super::standard;
    use crate::fence::{IMAGE_NOTICE, fence};

    fn image(mime: &str) -> ContentBlock {
        ContentBlock::image("iVBORw0KGgo=", mime)
    }

    fn plain() -> ContentBlock {
        ContentBlock::text(fence("{}"))
    }

    fn pictured() -> ContentBlock {
        ContentBlock::text(format!("{IMAGE_NOTICE}\n{}", fence("{}")))
    }

    /// Whether `standard` rewrote a success holding `content` as `invalid_arguments`.
    fn rewritten(content: Vec<ContentBlock>) -> bool {
        let out = standard(CallToolResult::success(content)).unwrap();
        out.is_error == Some(true)
            && out.content.len() == 1
            && out.content[0]
                .as_text()
                .is_some_and(|t| t.text.contains(r#""code":"invalid_arguments""#))
    }

    #[test]
    fn a_plain_answer_and_an_image_before_its_notice_pass_unchanged() {
        assert!(!rewritten(vec![plain()]));
        let kept = standard(CallToolResult::success(vec![
            image("image/png"),
            pictured(),
        ]))
        .unwrap();
        assert_eq!(kept.content.len(), 2);
        assert!(
            kept.content[0]
                .as_image()
                .is_some_and(|i| i.data == "iVBORw0KGgo=")
        );
        assert!(
            kept.content[1]
                .as_text()
                .is_some_and(|t| t.text.starts_with(IMAGE_NOTICE))
        );
    }

    #[test]
    fn every_other_shape_is_rewritten() {
        let rows: [(&str, Vec<ContentBlock>); 10] = [
            ("nothing", vec![]),
            ("an image alone", vec![image("image/png")]),
            (
                "the notice before the image",
                vec![pictured(), image("image/png")],
            ),
            (
                "an image before a plain answer",
                vec![image("image/png"), plain()],
            ),
            ("the image notice alone", vec![pictured()]),
            ("two images", vec![image("image/png"), image("image/png")]),
            ("another format", vec![image("image/jpeg"), pictured()]),
            (
                "a third block",
                vec![image("image/png"), pictured(), plain()],
            ),
            (
                "the image notice without the data notice",
                vec![
                    image("image/png"),
                    ContentBlock::text(format!("{IMAGE_NOTICE}\n{{}}")),
                ],
            ),
            (
                "the image notice with no newline",
                vec![
                    image("image/png"),
                    ContentBlock::text(format!("{IMAGE_NOTICE}{}", fence("{}"))),
                ],
            ),
        ];
        for (name, content) in rows {
            assert!(rewritten(content), "{name}");
        }
    }
}
