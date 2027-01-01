//! The committed packager metadata of placemat-app, read through the real `cargo metadata`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

/// The raw `[package.metadata.packager]` section and placemat-app's manifest directory.
fn section() -> (Value, PathBuf) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(xtask::workspace_root())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let metadata: Value = serde_json::from_slice(&out.stdout).unwrap();
    let package = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "placemat-app")
        .expect("placemat-app is a workspace member")
        .clone();
    let dir = Path::new(package["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap()
        .to_path_buf();
    (package["metadata"]["packager"].clone(), dir)
}

#[test]
fn identity_and_binaries() {
    let (c, _) = section();
    assert_eq!(c["productName"], "Placemat");
    assert_eq!(c["identifier"], "dev.placemat.app");
    assert_eq!(c["category"], "Productivity");
    assert_eq!(
        c["binaries"],
        json!([
            { "path": "placemat-app", "main": true },
            { "path": "placemat", "main": false }
        ])
    );
    assert!(
        c.get("formats").is_none(),
        "formats are chosen per OS on the command line"
    );
}

#[test]
fn the_installer_carries_one_pre_install_section_under_the_key_the_packager_reads() {
    let (c, _) = section();
    let nsis = c["nsis"].as_object().expect("an nsis table");
    let keys: Vec<&str> = nsis.keys().map(String::as_str).collect();
    assert_eq!(keys, ["preinstallSection"]);
    let text = nsis["preinstallSection"].as_str().unwrap();
    assert!(text.contains("\nSection PlacematMoveOldGui\n"), "{text}");
    assert!(text.trim_end().ends_with("\nSectionEnd"), "{text}");
    // cargo-packager turns the two characters `$\n` into a line break before NSIS reads the text.
    assert!(!text.contains("$\\n"), "{text}");
    // The old GUI is overwritten or moved aside, never deleted where it stands.
    assert!(
        !text
            .lines()
            .any(|l| l.trim_start().starts_with("Delete")
                && l.trim_end().ends_with("placemat.exe\"")),
        "{text}"
    );
}

#[test]
fn nothing_secret_or_derived_is_committed() {
    let (c, _) = section();
    for key in ["name", "version", "binariesDir", "outDir"] {
        assert!(
            c.get(key).is_none(),
            "{key} is filled by cargo xtask packager-config"
        );
    }
    assert!(
        c.get("macos").is_none() && c.get("windows").is_none(),
        "signing comes from the environment"
    );
}

#[test]
fn deb_declares_the_gpui_libraries_and_the_cpp_runtime() {
    let (c, _) = section();
    assert_eq!(
        c["deb"]["depends"],
        json!([
            "libxcb1",
            "libxkbcommon0",
            "libxkbcommon-x11-0",
            "libvulkan1",
            "libwayland-client0",
            "libwayland-egl1",
            "libegl1",
            "libstdc++6"
        ])
    );
    assert_eq!(c["deb"]["section"], "graphics");
}

#[test]
fn the_desktop_template_names_the_window_class() {
    let (c, dir) = section();
    assert_eq!(c["deb"]["desktopTemplate"], "packaging/placemat.desktop");
    let path = dir.join("packaging/placemat.desktop");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for want in [
        "[Desktop Entry]",
        "Exec={{exec}} {{exec_arg}}",
        "Icon={{icon}}",
        "Name={{name}}",
        "StartupWMClass=placemat-app",
        "Type=Application",
    ] {
        assert!(
            lines.contains(&want),
            "{want} missing from {}",
            path.display()
        );
    }
}

#[test]
fn resources_ship_every_licence_text() {
    let (c, dir) = section();
    assert_eq!(c["resources"], json!(["../../licenses/*.txt"]));
    let mut names: Vec<String> = std::fs::read_dir(dir.join("../../licenses"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".txt"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["Inter-OFL.txt", "Lucide-ISC.txt", "PlacematHand-OFL.txt"]
    );
}

#[test]
fn the_hand_font_licence_is_the_ofl_with_the_excalifont_copyright() {
    let dir = xtask::workspace_root().join("licenses");
    let hand = std::fs::read_to_string(dir.join("PlacematHand-OFL.txt")).unwrap();
    let inter = std::fs::read_to_string(dir.join("Inter-OFL.txt")).unwrap();
    let body = |s: &str| s[s.find("-----").unwrap()..].to_owned();
    assert_eq!(body(&hand), body(&inter), "the OFL 1.1 text, unchanged");
    let head = &hand[..hand.find("-----").unwrap()];
    assert!(head.contains("Copyright"), "a copyright line: {head}");
    assert!(
        head.contains("Excalifont"),
        "the copyright names the source font: {head}"
    );
    assert!(
        head.contains("SIL Open Font License, Version 1.1"),
        "{head}"
    );
}

/// The installer text, and the body of one of its sections, trimmed line by line.
fn installer_section(name: &str) -> (String, Vec<String>) {
    let (c, _) = section();
    let text = c["nsis"]["preinstallSection"].as_str().unwrap().to_owned();
    let body = text
        .split_once(&format!("\nSection {name}\n"))
        .unwrap_or_else(|| panic!("the installer has no section {name}"))
        .1
        .split_once("\nSectionEnd")
        .unwrap()
        .0
        .lines()
        .map(|l| l.trim().to_owned())
        .collect();
    (text, body)
}

/// The position of the only line that starts with `start`.
fn only(body: &[String], start: &str) -> usize {
    let at: Vec<usize> = (0..body.len())
        .filter(|&i| body[i].starts_with(start))
        .collect();
    assert_eq!(at.len(), 1, "lines starting {start}: {body:#?}");
    at[0]
}

// A section that can still refuse must come first, or a refused run has changed the registry.
#[test]
fn the_file_type_sections_run_after_the_ones_that_can_refuse() {
    let (text, _) = installer_section("PlacematFileType");
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("Section "))
        .collect();
    assert_eq!(
        names,
        [
            "PlacematWaitForWindows",
            "PlacematMoveOldGui",
            "PlacematFileType",
            "un.PlacematWaitForWindows",
            "un.PlacematSweepOldGui",
            "un.PlacematFileType",
        ]
    );
}

#[test]
fn a_board_opens_with_quoted_paths_behind_the_end_of_the_options() {
    let (_, body) = installer_section("PlacematFileType");
    for want in [
        r#"WriteRegStr SHCTX "Software\Classes\Placemat.Board\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" -- "%1"'"#,
        r#"WriteRegStr SHCTX "Software\Classes\Placemat.Board\DefaultIcon" "" '"$INSTDIR\${MAINBINARYNAME}.exe",0'"#,
    ] {
        assert!(body.iter().any(|l| l == want), "{want} not in {body:#?}");
    }
}

// A default anyone has is never replaced, so both places are read before `.board` is written.
#[test]
fn a_default_in_either_hive_is_read_before_board_is_claimed() {
    let (text, body) = installer_section("PlacematFileType");
    let user = only(&body, r#"ReadRegStr $0 HKCU "Software\Classes\.board" """#);
    let machine = only(&body, r#"ReadRegStr $1 HKLM "Software\Classes\.board" """#);
    let condition = only(&body, r#"${If} "$0$1" == """#);
    let claim = only(
        &body,
        r#"WriteRegStr SHCTX "Software\Classes\.board" "" "Placemat.Board""#,
    );
    assert!(user < condition && machine < condition, "{body:#?}");
    assert_eq!(claim, condition + 1, "{body:#?}");
    assert_eq!(body[claim + 1], "${EndIf}");
    let writes = body
        .iter()
        .filter(|l| l.starts_with("WriteReg") && l.contains(r#""Software\Classes\.board"#));
    assert_eq!(writes.count(), 1, "{body:#?}");
    assert!(!text.contains("HKCR"), "{text}");
}

// A second program offered for boards makes Windows ask which one to use, even when another
// program is the default.
#[test]
fn placemat_is_not_offered_beside_another_program() {
    let (text, _) = installer_section("PlacematFileType");
    for name in ["OpenWithProgids", "Applications\\"] {
        assert!(!text.contains(name), "{name} in {text}");
    }
}

// The packager's own macro flushes, which waits between our check for open windows and its own.
#[test]
fn explorer_is_told_without_waiting_for_it() {
    for name in ["PlacematFileType", "un.PlacematFileType"] {
        let (text, body) = installer_section(name);
        let notify = only(&body, "System::Call");
        assert_eq!(
            body[notify],
            "System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'"
        );
        assert_eq!(body[notify + 1..], ["ClearErrors"]);
        assert!(!text.contains("UPDATEFILEASSOC"), "{text}");
    }
}

#[test]
fn an_uninstall_removes_only_what_is_still_ours() {
    let (_, body) = installer_section("un.PlacematFileType");
    let deletes: Vec<&String> = body.iter().filter(|l| l.starts_with("Delete")).collect();
    assert_eq!(
        deletes,
        [
            r#"DeleteRegValue SHCTX "Software\Classes\.board" """#,
            r#"DeleteRegKey SHCTX "Software\Classes\Placemat.Board""#,
        ]
    );
    let read = only(&body, r#"ReadRegStr $0 SHCTX "Software\Classes\.board" """#);
    assert_eq!(body[read + 1], r#"${If} $0 == "Placemat.Board""#);
    assert_eq!(&body[read + 2], deletes[0]);
    assert_eq!(body[read + 3], "${EndIf}");
}
