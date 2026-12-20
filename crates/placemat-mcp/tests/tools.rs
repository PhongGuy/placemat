//! The handshake, the tool list and the wrapper, before any tool reads a file.

use crate::common::{Harness, NOTICE};

#[tokio::test]
async fn the_server_names_itself_and_carries_the_notice() {
    let h = Harness::start(&[]).await;
    let info = h.info();
    let server = info.server_info.as_ref().unwrap();
    assert_eq!(server.name, "placemat");
    assert_eq!(server.version, env!("CARGO_PKG_VERSION"));
    assert!(info.instructions.as_deref().unwrap().contains(NOTICE));
}
