//! The export suite: one binary, one module per concern. A new file must be declared below.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod generator;
mod golden;
mod measure;
mod png;
mod render;
mod shapes;
mod text;
mod util;
mod view;
mod worst;

#[allow(dead_code)]
#[path = "../scene/util.rs"]
mod scene_util;
