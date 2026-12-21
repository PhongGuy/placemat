//! MCP server for Placemat: serves the boards in one folder to an AI client, read-only, with
//! every answer marked as untrusted data. The command line that starts it lives elsewhere.

#![deny(missing_docs)]

mod beneath;
mod blocking;
mod confine;
mod error;
mod fence;
mod read;
mod server;
mod shape;
mod walk;

use std::path::{Path, PathBuf};

use rmcp::ServiceExt as _;

pub use server::PlacematServer;

/// The folder to serve and how to serve it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct McpOptions {
    root: PathBuf,
    read_only: bool,
}

impl McpOptions {
    /// Serve `root`, which the caller has already made canonical and checked is a folder.
    pub fn new(root: PathBuf) -> Self {
        McpOptions {
            root,
            read_only: false,
        }
    }

    /// Ask for read-only serving. Every tool so far only reads, so this changes nothing yet.
    pub fn read_only(mut self, on: bool) -> Self {
        self.read_only = on;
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
