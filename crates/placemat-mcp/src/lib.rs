//! MCP server for Placemat: serves the boards in one folder to an AI client, with every answer
//! marked as untrusted data. The command line that starts it lives elsewhere.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)
)]

mod beneath;
mod blocking;
mod confine;
#[cfg(unix)]
mod create;
#[cfg(unix)]
mod edit;
mod error;
mod fence;
mod lanes;
mod read;
mod render;
mod server;
mod shape;
#[cfg(unix)]
mod slot;
mod walk;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rmcp::ServiceExt as _;

#[cfg(unix)]
#[doc(hidden)]
pub use beneath::WriteStep;
pub use server::PlacematServer;

/// The folder to serve and how to serve it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct McpOptions {
    root: PathBuf,
    read_only: bool,
    idle: Duration,
    release: fn(),
    render: render::Limits,
    #[cfg(unix)]
    write: slot::Limits,
    #[cfg(unix)]
    steps: beneath::Steps,
}

impl McpOptions {
    /// Serve `root`, which the caller has already made canonical and checked is a folder.
    pub fn new(root: PathBuf) -> Self {
        McpOptions {
            root,
            read_only: false,
            idle: lanes::IDLE,
            release: || {},
            render: render::Limits::default(),
            #[cfg(unix)]
            write: slot::Limits::default(),
            #[cfg(unix)]
            steps: beneath::Steps::default(),
        }
    }

    /// Ask for read-only serving: the tools that write are not offered, and calling one is a
    /// protocol error, as for any unknown tool.
    pub fn read_only(mut self, on: bool) -> Self {
        self.read_only = on;
        self
    }

    /// Calls `release` each time the server has had no board work for a while, about ten seconds,
    /// so the caller can give free memory back to the system. It runs on a thread of the server's
    /// own, and calls are still served, so it must be safe to run beside them and beside itself.
    /// Without this nothing is called.
    pub fn when_idle(mut self, release: fn()) -> Self {
        self.release = release;
        self
    }

    /// Sets how long a worker thread waits for its next call before it ends. For tests.
    #[doc(hidden)]
    pub fn lane_idle(mut self, idle: Duration) -> Self {
        self.idle = idle;
        self
    }

    /// Sets how long a render may run before it answers `timed_out`. For tests.
    #[doc(hidden)]
    pub fn render_deadline(mut self, deadline: Duration) -> Self {
        self.render.deadline = deadline;
        self
    }

    /// Sets how long a call waits for the render slot before it answers `busy`. For tests.
    #[doc(hidden)]
    pub fn render_queue_wait(mut self, wait: Duration) -> Self {
        self.render.queue_wait = wait;
        self
    }

    /// Sets the most bytes a rendered PNG may have before it answers `too_large`. For tests.
    #[doc(hidden)]
    pub fn render_png_bytes_max(mut self, bytes: usize) -> Self {
        self.render.png_bytes_max = bytes;
        self
    }

    /// Runs `hook` at every stop check of a render, before the deadline and cancel are read.
    /// For tests.
    #[doc(hidden)]
    pub fn render_stop_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.render.hook = Some(render::Hook(Arc::new(hook)));
        self
    }

    /// Sets how long a write may run before it answers `timed_out`. For tests.
    #[cfg(unix)]
    #[doc(hidden)]
    pub fn write_deadline(mut self, deadline: Duration) -> Self {
        self.write.deadline = deadline;
        self
    }

    /// Sets how long a call waits for the write slot before it answers `busy`. For tests.
    #[cfg(unix)]
    #[doc(hidden)]
    pub fn write_queue_wait(mut self, wait: Duration) -> Self {
        self.write.queue_wait = wait;
        self
    }

    /// Runs `hook` before every step of a write; it may hold the step, and an errno it returns
    /// fails the step in place of the system call. For tests.
    #[cfg(unix)]
    #[doc(hidden)]
    pub fn write_step_hook(
        mut self,
        hook: impl Fn(WriteStep) -> Option<i32> + Send + Sync + 'static,
    ) -> Self {
        self.steps = beneath::Steps::new(hook);
        self
    }

    /// The folder being served.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether read-only serving was asked for.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
}

/// Why serving stopped.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum McpError {
    /// The session could not be set up over stdio, or the task serving it failed. A client that
    /// goes away later is a disconnect, not an error.
    #[error("the connection failed: {0}")]
    Transport(String),
}

/// Serves until the client disconnects. Writes nothing but the protocol, to standard output.
pub async fn serve_stdio(server: PlacematServer) -> Result<(), McpError> {
    let running = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| McpError::Transport(e.to_string()))?;
    running
        .waiting()
        .await
        .map_err(|e| McpError::Transport(e.to_string()))?;
    Ok(())
}
