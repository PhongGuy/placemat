//! The shipped dependency graph, read through `cargo tree` without the network.

use std::process::Command;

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
fn the_app_graph_holds_no_crate_that_never_ships() {
    let names = normal_tree("placemat-app");
    assert!(names.iter().any(|n| n == "placemat-core"), "{names:?}");
    for never_ships in ["placemat-rules", "potluck-kind", "xtask", "ico", "icns"] {
        assert!(
            !names.iter().any(|n| n == never_ships),
            "{never_ships} in the app graph: {names:?}"
        );
    }
}

// The command line must start without a GPU stack, and clap arrives with the first subcommand.
#[test]
fn the_command_line_links_no_gui_and_no_argument_parser() {
    let names = normal_tree("placemat-cli");
    assert!(names.iter().any(|n| n == "placemat-core"), "{names:?}");
    for never in ["placemat-app", "gpui", "gpui-kit", "clap"] {
        assert!(
            !names.iter().any(|n| n == never),
            "{never} in the command line's graph: {names:?}"
        );
    }
}
