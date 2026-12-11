//! The rules crate stays a library the app release never ships: unpublished, versioned on its
//! own, linking only the contract, and named by no release trigger or build.

use serde_json::{Value, json};

use crate::graph::normal_tree;

/// The workspace package named `name`, from `cargo metadata`.
fn package(name: &str) -> Value {
    let meta = xtask::cargo_metadata().unwrap();
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not a workspace member"))
        .clone()
}

/// The quoted entries of every `tags: [...]` list in a workflow file.
fn tag_patterns(workflow: &str) -> Vec<String> {
    workflow
        .lines()
        .filter_map(|line| line.trim().strip_prefix("tags:"))
        .flat_map(|list| {
            list.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|p| p.trim().trim_matches('"').trim_matches('\'').to_owned())
                .collect::<Vec<_>>()
        })
        .filter(|p| !p.is_empty())
        .collect()
}

#[test]
fn the_rules_crate_links_only_the_contract() {
    assert_eq!(
        normal_tree("placemat-rules"),
        ["placemat-rules", "potluck-kind"]
    );
}

#[test]
fn the_rules_crate_is_unpublished_and_versioned_on_its_own() {
    let pkg = package("placemat-rules");
    assert_eq!(pkg["publish"], json!([]), "publish = false");
    assert_eq!(pkg["version"], "0.1.0");
    assert_eq!(pkg["repository"], "https://github.com/PhongGuy/placemat");
    assert_eq!(pkg["license"], "MIT OR Apache-2.0");
    let dir = xtask::workspace_root().join("crates/placemat-rules");
    let manifest: toml::Table = std::fs::read_to_string(dir.join("Cargo.toml"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        manifest["package"]["version"].as_str(),
        Some("0.1.0"),
        "its own version, not the workspace's"
    );
    for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
        assert!(
            dir.join(file).is_file(),
            "{file} missing beside the manifest"
        );
    }
}

#[test]
fn potluck_kind_is_pinned_by_tag_and_semver() {
    let pkg = package("placemat-rules");
    let dep = pkg["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "potluck-kind")
        .unwrap()
        .clone();
    assert_eq!(
        (dep["source"].as_str(), dep["req"].as_str()),
        (
            Some("git+https://github.com/PhongGuy/potluck?tag=potluck-kind-v0.1.0"),
            Some("^0.1")
        )
    );
    let lock = std::fs::read_to_string(xtask::workspace_root().join("Cargo.lock")).unwrap();
    assert!(
        lock.contains("source = \"git+https://github.com/PhongGuy/potluck?tag=potluck-kind-v0.1.0#e56d4285233ee8a03119d3bd812ad94300602a59\""),
        "Cargo.lock must pin the tag's commit"
    );
}

#[test]
fn no_release_trigger_or_build_names_the_rules_crate() {
    let root = xtask::workspace_root();
    let workflow = std::fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    let patterns = tag_patterns(&workflow);
    assert!(!patterns.is_empty(), "release.yml lists no tag pattern");
    for pattern in &patterns {
        let prefix = pattern.trim_end_matches('*');
        assert!(
            !"placemat-rules-v0.1.0".starts_with(prefix),
            "release.yml's tag pattern {pattern:?} matches a rules tag"
        );
    }
    let script = std::fs::read_to_string(root.join("scripts/release.sh")).unwrap();
    let builds: Vec<&str> = script
        .lines()
        .filter(|l| l.contains("cargo build"))
        .collect();
    assert!(!builds.is_empty(), "scripts/release.sh builds nothing");
    for line in builds {
        assert!(
            line.contains("-p placemat-app")
                && !line.contains("--workspace")
                && !line.contains("placemat-rules"),
            "scripts/release.sh: {line}"
        );
    }
}
