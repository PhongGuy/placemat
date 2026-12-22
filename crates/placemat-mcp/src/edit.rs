//! `edit_board`: a list of changes to one board, applied in order and saved as one atomic
//! replace, or not saved at all.

mod args;
mod fields;
#[cfg_attr(not(test), expect(dead_code, reason = "called by the commit path"))]
mod ops;
#[cfg(test)]
mod tests;

use serde_json::Value;

pub(crate) use args::EditArgs;

use crate::error::ToolError;

/// Checks every op against the fields its row takes; the first that breaks a rule refuses the
/// call under its index. Nothing is applied yet, so a call that passes answers `internal`.
pub(crate) fn edit_board(args: &EditArgs) -> Result<Value, ToolError> {
    for (index, op) in args.ops.iter().enumerate() {
        fields::check(op).map_err(|refusal| refusal.at(index))?;
    }
    Err(ToolError::Internal)
}
