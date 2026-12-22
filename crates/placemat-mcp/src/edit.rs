//! `edit_board`: a list of changes to one board, applied in order and saved as one atomic
//! replace, or not saved at all.

mod args;

pub(crate) use args::EditArgs;
