//! `edit_board`: a list of changes to one board, applied in order and saved as one atomic
//! replace, or not saved at all.

mod args;
mod fields;
mod ops;
#[cfg(test)]
mod tests;

use placemat_core::board::{self, Access, WriteError};
use serde_json::{Value, json};

pub(crate) use args::EditArgs;

use crate::beneath::{Missing, Outcome, Root, Steps};
use crate::confine::confine_board;
use crate::create::refused;
use crate::error::ToolError;
use crate::read;
use crate::slot::Failed;

/// Applies `args.ops` to the board at `args.path` and replaces the file with the result, only
/// while it still holds the bytes that were read. `stop` is asked before each op and once more
/// before the rename, never after it.
pub(crate) fn edit_board(
    root: &Root,
    args: &EditArgs,
    steps: &Steps,
    stop: &dyn Fn() -> bool,
) -> Result<Value, Failed> {
    let open = root.open()?;
    let path = confine_board(open.path(), &args.path)?;
    let components: Vec<&str> = path.split('/').collect();
    let Some((name, folders)) = components.split_last() else {
        return Err(ToolError::InvalidPath.into());
    };
    let parent = open
        .parent(folders, Missing::Refuse, steps)
        .map_err(refused)?;
    let original = parent.read(name)?;
    let read_revision = read::revision(&original.bytes);
    if let Some(wanted) = &args.if_revision
        && *wanted != read_revision
    {
        return Err(ToolError::Conflict {
            revision: Some(read_revision),
        }
        .into());
    }
    let loaded = board::load(&original.bytes).map_err(ToolError::from)?;
    if matches!(loaded.access, Access::ReadOnly { .. }) {
        return Err(ToolError::BoardReadOnly.into());
    }
    let edited = ops::apply_all(loaded, &args.ops, stop)?;
    let board = edited.batch.into_board();
    let answer = |revision: String| {
        json!({"path": path, "revision": revision, "changed": edited.changed,
               "ids": edited.ids, "count": board.len(), "warnings": []})
    };
    // A call that changed nothing leaves the file as it was, even one Placemat would rewrite.
    if !edited.changed {
        return Ok(answer(read_revision));
    }
    let text = board::write(&board).map_err(|error| match error {
        WriteError::TooLarge { .. } => ToolError::TooLarge { cap: "file" },
        WriteError::OverLimit { limit } => ToolError::Limit { limit, index: None },
        WriteError::ReadOnly { .. } => ToolError::BoardReadOnly,
        _ => ToolError::Internal,
    })?;
    let replaced = parent.replace(name, &original.bytes, original.mode, text.as_bytes(), stop);
    let unconfirmed = match replaced {
        Outcome::Replaced { unconfirmed } => unconfirmed,
        Outcome::Changed => return Err(ToolError::Conflict { revision: None }.into()),
        Outcome::Stopped => return Err(Failed::Stopped),
        Outcome::Failed(class) => {
            let class = class.as_str();
            return Err(ToolError::WriteFailed { class }.into());
        }
    };
    // The board is replaced and stays so; the path just no longer names it once its folder moved.
    if !open.still_at(folders, &parent) {
        return Err(ToolError::RootUnavailable.into());
    }
    let mut body = answer(read::revision(text.as_bytes()));
    if unconfirmed {
        body["unconfirmed"] = json!(true);
    }
    Ok(body)
}
