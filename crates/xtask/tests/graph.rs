//! The shipped dependency graph, read through `cargo tree` without the network.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

/// Runs `cargo <args> --locked --offline` at the workspace root and returns its stdout.
pub fn cargo(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO"))
        .args(args)
        .args(["--locked", "--offline"])
        .current_dir(xtask::workspace_root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "cargo {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Every crate name in `package`'s normal dependency tree on every target, sorted, once each.
pub fn normal_tree(package: &str) -> Vec<String> {
    let mut names: Vec<String> = cargo(&[
        "tree", "-p", package, "-e", "normal", "--target", "all", "--prefix", "none",
    ])
    .lines()
    .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
    .collect();
    names.sort();
    names.dedup();
    names
}

// The notices page is rendered from this graph, so a crate that never ships stays off it.
#[test]
fn the_shipped_graph_holds_no_crate_that_never_ships() {
    let names = normal_tree("placemat-shipped");
    assert!(names.iter().any(|n| n == "placemat-core"), "{names:?}");
    for never_ships in ["placemat-rules", "potluck-kind", "xtask", "ico", "icns"] {
        assert!(
            !names.iter().any(|n| n == never_ships),
            "{never_ships} in the shipped graph: {names:?}"
        );
    }
}

// The command line's own crates are linked by no other binary, so the page needs its graph too.
#[test]
fn the_shipped_graph_holds_the_command_line_parser() {
    let names = normal_tree("placemat-shipped");
    assert!(names.iter().any(|n| n == "clap"), "{names:?}");
}

// The packager's binary list says what ships; the notices root must reach exactly the packages
// that build those binaries, as they are built, or a crate goes missing from the page.
#[test]
fn the_notices_root_depends_on_exactly_the_packages_that_ship_a_binary() {
    let meta: Value =
        serde_json::from_str(&cargo(&["metadata", "--no-deps", "--format-version", "1"])).unwrap();
    let packages = meta["packages"].as_array().unwrap();
    let package = |name: &str| -> &Value {
        packages
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not a workspace member"))
    };

    let binaries = package("placemat-app")["metadata"]["packager"]["binaries"]
        .as_array()
        .expect("the packager's binary list");
    assert!(!binaries.is_empty(), "the packager ships no binary");
    let mut owners = BTreeSet::new();
    for binary in binaries {
        let name = binary["path"].as_str().expect("a binary's name");
        let owning: Vec<&str> = packages
            .iter()
            .filter(|p| {
                p["targets"].as_array().unwrap().iter().any(|t| {
                    t["name"] == name && t["kind"].as_array().unwrap().iter().any(|k| k == "bin")
                })
            })
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(owning.len(), 1, "packages building {name}: {owning:?}");
        owners.insert(owning[0].to_owned());
    }

    let root = package("placemat-shipped");
    let root_dir = Path::new(root["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap();
    let mut reached = BTreeSet::new();
    for dep in root["dependencies"].as_array().unwrap() {
        let name = dep["name"].as_str().unwrap();
        assert!(dep["kind"].is_null(), "{name} is not a normal dependency");
        assert!(dep["target"].is_null(), "{name} is limited to a target");
        assert!(dep["path"].is_string(), "{name} is not a path dependency");
        assert_eq!(dep["optional"], false, "{name} is optional");
        assert_eq!(dep["features"], json!([]), "{name} turns features on");
        assert_eq!(
            dep["uses_default_features"], true,
            "{name} turns the default features off"
        );
        reached.insert(name.to_owned());
    }
    assert_eq!(reached, owners, "the notices root against what ships");
    // A feature of the root's own could turn on what no dependency line shows.
    assert_eq!(root["features"], json!({}), "the notices root has features");
    assert!(
        root_dir.join("src/lib.rs").is_file(),
        "the notices root is a library"
    );
    assert_eq!(root["publish"], json!([]), "publish = false");
}

// The command line must start without a GPU stack.
#[test]
fn the_command_line_links_no_gui() {
    let names = normal_tree("placemat-cli");
    assert!(names.iter().any(|n| n == "placemat-core"), "{names:?}");
    for never in ["placemat-app", "gpui", "gpui-kit"] {
        assert!(
            !names.iter().any(|n| n == never),
            "{never} in the command line's graph: {names:?}"
        );
    }
}
