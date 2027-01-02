//! Refuses a release build whose compiled-in update keys the app would not trust, so no shipped
//! binary can trust nothing. The release workflow sets PLACEMAT_RELEASE_BUILD=1.

#[path = "src/update/keys.rs"]
mod keys;

const KEYS: &str = "../../assets/update/keys.txt";

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed={KEYS}");
    println!("cargo:rerun-if-changed=src/update/keys.rs");
    println!("cargo:rerun-if-env-changed=PLACEMAT_RELEASE_BUILD");
    if std::env::var("PLACEMAT_RELEASE_BUILD").as_deref() != Ok("1") {
        return Ok(());
    }
    let text = std::fs::read_to_string(KEYS).map_err(|e| format!("reading {KEYS}: {e}"))?;
    keys::trusted_keys(&text)
        .map(drop)
        .map_err(|e| format!("{KEYS}: {e}; see RELEASING.md, Keys"))
}
