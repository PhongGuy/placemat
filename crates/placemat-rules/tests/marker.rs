//! The workspace marker: `detect_format` reads only the first line's version.

use placemat_rules::RULE_SET;

#[test]
fn a_well_formed_first_line_gives_its_digits_as_written() {
    let cases: &[(&[u8], &str)] = &[
        (b"placemat-workspace version=1\n", "1"),
        (b"placemat-workspace version=1", "1"),
        (b"placemat-workspace version=1 ", "1"),
        (b"placemat-workspace version=1\t", "1"),
        (b"placemat-workspace version=1\r\n", "1"),
        (b"placemat-workspace version=1;", "1"),
        (b"placemat-workspace version=2\n", "2"),
        (b"placemat-workspace version=007\n", "007"),
        (b"placemat-workspace version=123456789\n", "123456789"),
        (b"\xef\xbb\xbfplacemat-workspace version=1\n", "1"),
        (
            b"placemat-workspace version=1\nsync \"later\" {\n}\n\xff\x00",
            "1",
        ),
    ];
    for &(bytes, want) in cases {
        assert_eq!(
            RULE_SET.detect_format(bytes).as_deref(),
            Some(want),
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}

#[test]
fn anything_else_has_no_format() {
    let cases: &[&[u8]] = &[
        b"",
        b"\xef\xbb\xbf",
        b"placemat-workspace version=",
        b"placemat-workspace version=\n",
        b"placemat-workspace version=1234567890\n",
        b" placemat-workspace version=1\n",
        b"\nplacemat-workspace version=1\n",
        b"// marker\nplacemat-workspace version=1\n",
        b"/* c */ placemat-workspace version=1\n",
        b"placemat-workspace  version=1\n",
        b"placemat-workspace version = 1\n",
        b"placemat-workspace version=+1\n",
        b"placemat-workspace version=1x\n",
        b"placemat-workspace version=1.0\n",
        b"placemat-workspace version=\"1\"\n",
        b"Placemat-workspace version=1\n",
        b"placemat-board version=1\n",
        b"\xef\xbb\xbf\xef\xbb\xbfplacemat-workspace version=1\n",
        b"\xff\xfeplacemat-workspace version=1\n",
        b"placemat-workspace version=1\xff",
        b"placemat-workspace version=\xd9\xa1\n",
    ];
    for &bytes in cases {
        assert_eq!(
            RULE_SET.detect_format(bytes),
            None,
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}
