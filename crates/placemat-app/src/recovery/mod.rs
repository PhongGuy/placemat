//! The recovery copies an earlier run left: what each one is, and what the window says about it.

mod offers;
mod text;

pub use offers::Kind;
pub use text::{
    age_text, discard_question, gone_text, look_failed_text, moved_text, offer_text, stuck_text,
};
