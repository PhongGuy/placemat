//! The MCP server: the handshake that names it and warns the client about board content.

use rmcp::ServerHandler;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};

use crate::McpOptions;
use crate::fence::NOTICE;

/// Serves the boards under one root. It holds no state beyond its options: every call reads
/// the disk afresh.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PlacematServer {
    options: McpOptions,
}

impl PlacematServer {
    /// A server for the folder and settings in `options`.
    pub fn new(options: McpOptions) -> Self {
        PlacematServer { options }
    }

    /// The options it was started with.
    pub fn options(&self) -> &McpOptions {
        &self.options
    }
}

impl ServerHandler for PlacematServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().build())
            .with_server_info(Implementation::new("placemat", env!("CARGO_PKG_VERSION")))
            .with_instructions(NOTICE)
    }
}
