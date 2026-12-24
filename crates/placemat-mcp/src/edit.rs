//! `edit_board`: a list of changes to one board, applied in order and saved as one atomic
//! replace, or not saved at all.

mod args;
mod fields;
mod ops;
#[cfg(test)]
mod tests;

use placemat_core::board::{self, Access, Loaded, Warning, WriteError};
use serde_json::{Value, json};

pub(crate) use args::EditArgs;
use args::{Op, Verb};

use crate::beneath::{Missing, Outcome, Root, Steps, WriteStep};
use crate::confine::{NAME_BYTES_MAX, confine_board};
use crate::create::refused;
use crate::error::{FILE_TOO_LARGE, ToolError};
use crate::read;
use crate::slot::Failed;

/// The most ops one call carries.
const OPS_MAX: usize = 200;
/// The most entries one op's `ids` lists.
const IDS_MAX: usize = 500;
/// The most existing elements one call names, counted each time they are named.
const ID_REFS_MAX: usize = 2_000;
/// The most bytes of `label`, `content` and `text` one call carries, as sent.
const TEXT_BYTES_MAX: usize = 65_536;

/// Applies `args.ops` to the board at `args.path` and replaces the file with the result, only
/// while it still holds the bytes that were read, in the folder they were read from. `stop` is
/// asked before each op and once more before the rename, never after it.
pub(crate) fn edit_board(
    root: &Root,
    args: &EditArgs,
    steps: &Steps,
    stop: &dyn Fn() -> bool,
) -> Result<Value, Failed> {
    within_caps(&args.ops)?;
    let open = root.open()?;
    let path = confine_board(open.path(), &args.path)?;
    let components: Vec<&str> = path.split('/').collect();
    let Some((name, folders)) = components.split_last() else {
        return Err(ToolError::InvalidPath.into());
    };
    if name.len() > NAME_BYTES_MAX {
        return Err(ToolError::InvalidPath.into());
    }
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
    let warnings = warnings(&loaded, &original.bytes);
    let edited = ops::apply_all(loaded, &args.ops, stop)?;
    let board = edited.batch.into_board();
    let answer = |revision: String, warnings: Vec<Value>| {
        json!({"path": path, "revision": revision, "changed": edited.changed,
               "ids": edited.ids, "count": board.len(), "warnings": warnings})
    };
    // A call that changed nothing leaves the file as it was, even one Placemat would rewrite.
    if !edited.changed {
        return Ok(answer(read_revision, Vec::new()));
    }
    let text = board::write(&board).map_err(|error| match error {
        WriteError::TooLarge { .. } => FILE_TOO_LARGE,
        WriteError::OverLimit { limit } => ToolError::Limit { limit, index: None },
        WriteError::ReadOnly { .. } => ToolError::BoardReadOnly,
        _ => ToolError::Internal,
    })?;
    // Both checks start from the root's path, not from `open`, so they see the root move too.
    let in_place = || root.still_at(folders, &parent, WriteStep::InPlace);
    let replaced = parent.replace(
        name,
        &original.bytes,
        original.mode,
        text.as_bytes(),
        stop,
        &in_place,
    );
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
    if !root.still_at(folders, &parent, WriteStep::Confirm) {
        return Err(ToolError::RootUnavailable.into());
    }
    let mut body = answer(read::revision(text.as_bytes()), warnings);
    if unconfirmed {
        body["unconfirmed"] = json!(true);
    }
    Ok(body)
}

/// What a write of `loaded` will tell the caller: `normalised` when Placemat's own form of the
/// board differs from the bytes read, then `repaired` with the count of the load's repairs.
fn warnings(loaded: &Loaded, read: &[u8]) -> Vec<Value> {
    let mut warnings = Vec::new();
    if !board::write(&loaded.board).is_ok_and(|text| text.as_bytes() == read) {
        warnings.push(json!({"code": "normalised"}));
    }
    let repaired = loaded
        .warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning,
                Warning::DanglingBinding { .. }
                    | Warning::DuplicateId { .. }
                    | Warning::SeedClamped { .. }
                    | Warning::InvalidZ { .. }
            )
        })
        .count();
    if repaired > 0 {
        warnings.push(json!({"code": "repaired", "count": repaired}));
    }
    warnings
}

/// Refuses a call over one of its caps, checked in the order `ops`, `ids`, `id_refs`, `text`.
/// It reads the ops as decoded, before the field rules, so it counts whatever fields are there.
fn within_caps(ops: &[Op]) -> Result<(), ToolError> {
    let over = |cap, index| Err(ToolError::TooLarge { cap, index });
    if ops.len() > OPS_MAX {
        return over("ops", None);
    }
    let listed = |op: &Op| op.ids.as_ref().map_or(0, Vec::len);
    if let Some(index) = ops.iter().position(|op| listed(op) > IDS_MAX) {
        return over("ids", Some(index));
    }
    // An `add` or `connect` gives its `id` to a new element, which names nothing yet.
    let refs = |op: &Op| {
        let own = matches!(op.op, Verb::Place | Verb::Label) && op.id.is_some();
        let ends = [&op.from, &op.to]
            .into_iter()
            .filter(|end| end.as_ref().is_some_and(|end| end.id.is_some()))
            .count();
        listed(op) + usize::from(own) + ends
    };
    if ops.iter().map(refs).sum::<usize>() > ID_REFS_MAX {
        return over("id_refs", None);
    }
    let bytes = |op: &Op| {
        [&op.label, &op.content, &op.text]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum::<usize>()
    };
    if ops.iter().map(bytes).sum::<usize>() > TEXT_BYTES_MAX {
        return over("text", None);
    }
    Ok(())
}
