//! The one table of names Windows opens as devices.

use placemat_core::board::is_windows_reserved;

/// The 28 device names: four plain ones, and COM and LPT with 1 to 9 or a superscript 1 to 3.
fn devices() -> Vec<String> {
    let mut names: Vec<String> = ["CON", "PRN", "AUX", "NUL"].map(String::from).to_vec();
    for port in ["COM", "LPT"] {
        names.extend((1..=9).map(|n| format!("{port}{n}")));
        names.extend(['¹', '²', '³'].map(|n| format!("{port}{n}")));
    }
    names
}

#[test]
fn a_device_name_is_reserved_in_any_case_and_with_any_extension() {
    let names = devices();
    assert_eq!(names.len(), 28);
    for name in &names {
        let lower = name.to_lowercase();
        let mixed = format!("{}{}", &lower[..1], &name[1..]);
        let forms = [
            name.clone(),
            lower,
            mixed,
            format!("{name}.board"),
            format!("{name}.tar.gz"),
            format!("{name} "),
            format!("{name}  .txt"),
        ];
        for form in forms {
            assert!(is_windows_reserved(&form), "{form:?}");
        }
    }
}

#[test]
fn other_names_are_not_reserved() {
    let rows = [
        "",
        ".",
        "..",
        "a",
        "a.board",
        "console",
        "CONS",
        "COM",
        "LPT",
        "COM10",
        "LPT10",
        "COM1x",
        "xCON",
        " CON",
        ".CON",
        "a.CON",
        "board.nul",
        "NULL",
        "AUX1",
        "COM⁴",
        "con-",
        "con_.txt",
    ];
    for name in rows {
        assert!(!is_windows_reserved(name), "{name:?}");
    }
}
