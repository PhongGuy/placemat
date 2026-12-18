//! The Windows build of `placemat-app.exe` carries the Placemat icon and version resources.
#![cfg(windows)]
// Test helpers may panic on a malformed exe; clippy's in-tests exemption covers only #[test] fns.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use object::LittleEndian as LE;
use object::pe;
use object::read::pe::PeFile64;

const ICO: &[u8] = include_bytes!("../../../assets/icon/generated/placemat.ico");

fn exe() -> Vec<u8> {
    std::fs::read(env!("CARGO_BIN_EXE_placemat-app")).unwrap()
}

/// Every payload of one resource type, walking type -> name -> language as the PE tree nests them.
fn payloads(exe: &[u8], kind: u16) -> Vec<Vec<u8>> {
    let file = PeFile64::parse(exe).unwrap();
    let sections = file.section_table();
    let dir = file
        .data_directories()
        .resource_directory(exe, &sections)
        .unwrap()
        .expect("placemat-app.exe has no resource directory");
    let mut found = Vec::new();
    for ty in dir.root().unwrap().entries {
        if ty.name_or_id().id() != Some(kind) {
            continue;
        }
        let names = ty
            .data(dir)
            .unwrap()
            .table()
            .expect("type entry is a table");
        for name in names.entries {
            let langs = name
                .data(dir)
                .unwrap()
                .table()
                .expect("name entry is a table");
            for lang in langs.entries {
                let entry = lang
                    .data(dir)
                    .unwrap()
                    .data()
                    .expect("language entry is data");
                let size = entry.size.get(LE) as usize;
                let bytes = sections
                    .pe_data_at(exe, entry.offset_to_data.get(LE))
                    .expect("resource payload lies outside every section");
                found.push(bytes[..size].to_vec());
            }
        }
    }
    found
}

/// The image blobs of an .ico file, from its ICONDIR (6 bytes) and 16-byte ICONDIRENTRYs.
fn ico_images(ico: &[u8]) -> Vec<Vec<u8>> {
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    (0..count)
        .map(|i| {
            let entry = &ico[6 + 16 * i..6 + 16 * (i + 1)];
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            ico[offset..offset + len].to_vec()
        })
        .collect()
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The value of one StringFileInfo entry: the NUL-terminated key, padding to a 32-bit boundary,
/// then the NUL-terminated UTF-16 value. Alignment counts from the payload start, VS_VERSIONINFO.
fn version_string(blob: &[u8], key: &str) -> String {
    let mut needle = utf16le(key);
    needle.extend([0, 0]);
    let start = blob
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("VERSIONINFO has no {key:?} entry"));
    let value = (start + needle.len()).next_multiple_of(4);
    let units: Vec<u16> = blob[value..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn one_icon_group_lists_every_image_in_the_ico() {
    let groups = payloads(&exe(), pe::RT_GROUP_ICON);
    assert_eq!(groups.len(), 1, "expected exactly one RT_GROUP_ICON");
    // GRPICONDIR shares ICONDIR's 6-byte header, so the image counts sit at the same offset.
    assert_eq!(
        groups[0][4..6],
        ICO[4..6],
        "group image count differs from the .ico"
    );
}

#[test]
fn the_embedded_icon_images_are_the_committed_ico() {
    let mut embedded = payloads(&exe(), pe::RT_ICON);
    let mut expected = ico_images(ICO);
    assert_eq!(expected.len(), 7, "placemat.ico should hold 7 sizes");
    embedded.sort();
    expected.sort();
    assert!(
        embedded == expected,
        "RT_ICON payloads differ from placemat.ico's images"
    );
}

#[test]
fn the_version_info_names_placemat_and_the_crate_version() {
    let versions = payloads(&exe(), pe::RT_VERSION);
    assert_eq!(versions.len(), 1, "expected exactly one RT_VERSION");
    assert_eq!(version_string(&versions[0], "ProductName"), "Placemat");
    assert_eq!(
        version_string(&versions[0], "OriginalFilename"),
        "placemat-app.exe"
    );
    assert_eq!(version_string(&versions[0], "InternalName"), "placemat-app");
    for text in [
        "Placemat",
        "placemat-app.exe",
        "The Placemat authors",
        env!("CARGO_PKG_VERSION"),
    ] {
        assert!(
            contains(&versions[0], &utf16le(text)),
            "VERSIONINFO lacks {text:?}"
        );
    }
}

// The subsystem follows `windows_subsystem` in main.rs: GUI in a release build, console in debug.
#[test]
fn a_release_build_has_no_console_and_a_debug_build_keeps_one() {
    let bytes = exe();
    let file = PeFile64::parse(&*bytes).unwrap();
    let want = if cfg!(debug_assertions) {
        pe::IMAGE_SUBSYSTEM_WINDOWS_CUI
    } else {
        pe::IMAGE_SUBSYSTEM_WINDOWS_GUI
    };
    assert_eq!(
        file.nt_headers().optional_header.subsystem.get(LE).0,
        want.0
    );
}
