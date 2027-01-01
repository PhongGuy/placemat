# The `.board` format, version 1

A `.board` file holds one Placemat whiteboard as plain KDL text. This reference states what a
reader or writer of version 1 must do. In it, `VERSION` is the version the reader itself writes,
which is 1 for every implementation of this document.

```kdl
placemat-board version=1

rect "3kTq8wZp" {
    at 80 120
    seed 1640275519
    size 200 100
    fill "#a5d8ff" style=hachure
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    label "Web client"
    z "a1"
}

arrow "9rLm2xQe" {
    from "3kTq8wZp" x=1 y=0.5
    seed 905113748
    to 120 340
    head start=none end=arrow
    stroke "#1e1e1e" width=2 roughness=1 dash=solid
    z "a2"
}
```

## Header and versioning

The first node of every board, in every version, is the header: `placemat-board version=N`.

- The node is named `placemat-board`, has no type annotation and no block, and holds exactly one
  `version` property. Its value is a bare number made only of ASCII digits that fits an
  unsigned 32-bit integer, with no type annotation. Anything else is not a board.
- Version 0 is read exactly as version 1, and may be saved; saving writes version 1. No writer
  ever writes version 0.
- A board whose version is above `VERSION` is newer (see Newer boards).
- Every other header entry, positional or property, is unknown data: it is kept and written back
  after `version`, in source order.

## Syntax

The file is KDL v2 in UTF-8. The writer never writes a byte-order mark. The reader refuses input
that is not UTF-8 and input that breaks these bounds:

| Bound | Value |
|---|---|
| `max_depth` | 4 |
| `max_nodes` | 1000000 |
| `max_entries` | 4000000 |
| `max_string_bytes` | 1048576 |

`max_depth` counts open blocks: an element's own block is one, so four nested blocks load and a
fifth is a syntax error. `max_nodes` and `max_entries` count the whole document. `max_string_bytes`
caps each name, key, type annotation, string value and number text.

## Elements and lines

Every top-level node after the header whose name is `rect`, `ellipse`, `diamond`, `line`,
`freedraw`, `arrow` or `text` is an element:

```kdl
KIND "ID" {
    LINE ...
}
```

- `ID` is the node's first entry: a positional string with no type annotation, 1 to 32 characters
  of `0-9`, `A-Z`, `a-z`, `_` and `-`. Ids are unique within a board (see Tolerance and repair).
- The element node has no type annotation. Entries after the id are unknown data, kept and
  written after the id in source order.
- Each kind holds these lines, written in this order:

| Kind | Lines |
|---|---|
| `rect`, `ellipse`, `diamond` | `at`, `seed`, `size`, `fill`, `stroke`, `label`, `z` |
| `line`, `freedraw` | `at`, `seed`, `points`, `stroke`, `z` |
| `arrow` | `from`, `seed`, `to`, `head`, `stroke`, `label`, `z` |
| `text` | `at`, `seed`, `content`, `font`, `stroke`, `z` |

- Every line is required except `label`. The reader accepts the lines in any order; a known line
  appearing twice is refused.
- The known lines take these values (formats in Value formats and ranges):

| Line | Form |
|---|---|
| `at` | `at X Y`: two coordinates, the top-left corner or the path origin |
| `seed` | `seed N` |
| `size` | `size W H`: two coordinates |
| `fill` | `fill none`, or `fill COLOUR style=STYLE` |
| `stroke` | `stroke COLOUR width=TENTHS roughness=TENTHS dash=DASH` |
| `label` | `label STRING`, written whenever a label is present, even an empty one |
| `points` | `points X Y X Y ...`: zero or more pairs of tenths, relative to `at` |
| `from`, `to` | a bound end `"ID" x=ANCHOR y=ANCHOR`, or a free end `X Y` in coordinates |
| `head` | `head start=HEAD end=HEAD` |
| `content` | `content STRING` |
| `font` | `font family=FAMILY size=TENTHS align=ALIGN` |
| `z` | `z ZKEY` |

- An arrow end is bound when the line's first entry, positional or property, holds a string;
  otherwise it is free. The form is chosen by that entry alone, so `to k="s" 5 6` reads as a bound
  end (and is refused for its missing `x`), and `from k=1 "a" x=0 y=0` reads as a free end (and is
  refused for its `x`). A bound end's target need not exist (see Tolerance and repair).
- `fill` is `fill none` when the line's first entry is the positional string `none`; otherwise it
  is the colour form, so `fill k=1 none` is refused for its missing `style`.
- On a known line: no type annotation, no block, no type annotation on a known value, no known
  property twice and no missing property. A property of the other form of the same line
  (`style` on `fill none`, `x` or `y` on a free end) is refused. Properties may come in any order,
  except that on `from`, `to` and `fill` the first entry decides the form, as above.
- Positional values beyond a line's own and properties it does not know are unknown entries:
  kept, and written after the known entries in source order. On `from` and `to`, unknown entries
  named `float` come first, then `port`, then the rest, each group in source order. `float` and
  `port` on arrow ends are reserved for a later version.
- A child line whose name the kind does not hold is an unknown line: kept whole and written,
  in source order, after the known lines and before `z`.
- Every other top-level node is an unknown node, kept whole. One whose first entry is a positional
  string is keyed by that string; the rest are unkeyed. Placement is in Canonical text.

## Value formats and ranges

- **Numbers** are read as `[+-]?[0-9]+(\.[0-9]+)?`, with at most the fraction digits the value
  allows; exponents, radix prefixes, underscores and keywords are refused. The writer spells them
  as below.
- **Coordinates** (`at`, `size`, free ends) are integers in board units from -16777216 to
  16777216 (±2^24). Sizes may be negative.
- **Tenths** take at most one fraction digit. Path points range from -167772160 to 167772160
  tenths (±10 × 2^24). Stroke `width` and font `size` range from 0 to 100; `roughness` from 0
  to 10.
- **Anchors** (`x` and `y` on a bound end) take at most four fraction digits and range from 0
  to 1, as a fraction of the target's width and height from its top-left corner.
- **Seed** is any integer from 0 to 18446744073709551615 (any unsigned 64-bit value). A seed
  above 2147483647 (2^31 - 1) is clamped to it (see Tolerance and repair).
- **Colours** are strings `#rrggbb` or `#rrggbbaa`, hex digits of either case. The writer uses
  lowercase and keeps an alpha pair when one was given, even `ff`.
- **Z keys** are strings of 1 to 64 characters of `0-9`, `A-Z`, `a-z` (base62 in that order), not
  ending in `0`. Elements paint in z key order, comparing bytes, ties broken by id; the empty key
  paints after every other.
- **Strings** may use any KDL v2 string form when read. `label` and `content` are the only free
  text; their length counts toward the string limits after escaping.
- **Words** are strings from a closed set:

| Field | Words |
|---|---|
| `dash` | `solid`, `dashed`, `dotted` |
| `style` | `hachure`, `cross-hatch`, `solid`, `zigzag` |
| `head` | `none`, `arrow`, `triangle`, `bar`, `dot` |
| `family` | `hand`, `normal`, `code` |
| `align` | `left`, `center`, `right` |

- A word that is not a string is refused at every version.
- **Label font.** Box and arrow labels have no font line: they are set in `hand`, size 20,
  `center`.
- **Label breaks.** A box label that does not fit its shape is broken into rows when it is drawn.
  Where it breaks is not part of the format and is never written: `label` holds only the line
  breaks someone typed.

## Canonical text

The writer produces exactly one text for a board:

- Lines end in a single LF; there is no trailing whitespace, and the file ends with one LF.
- Line 1 is `placemat-board version=1`, then each unknown header entry after one space.
- Every later top-level node follows one blank line.
- Elements come in id order, comparing bytes. A keyed unknown node goes before the first element
  whose id is greater than its key, so an element comes first when id and key are equal; nodes
  sharing a key keep source order. Keyed unknown nodes keep key order among themselves, comparing
  bytes. Unkeyed unknown nodes come last, in source order.
- An element is `KIND "ID"`, its unknown opener entries, ` {`, its lines each indented four
  spaces, then `}`.
- Entries are separated by one space. Property values for words are bare (`dash=solid`), and
  `fill none` is bare; ids, colours, labels, contents and z keys are quoted strings.
- Integers are plain decimal with a `-` for negatives. Tenths and anchors are the shortest exact
  decimal: no `+`, no trailing fraction zeros, no trailing point (`2`, `2.5`, `-0.5`, `0.05`).
- A quoted string escapes `\` as `\\`, `"` as `\"`, LF as `\n`, CR as `\r`, tab as `\t`,
  U+0008 as `\b` and U+000C as `\f`. These are written as `\u{hex}`, lowercase and unpadded:
  every other code point in U+0000 to U+001F and U+007F to U+009F, and U+200E, U+200F, U+2028,
  U+2029, U+202A to U+202E, U+2066 to U+2069 and U+FEFF. Every hidden code point is written as
  `\u{hex}` too, unless its context keeps it raw; every other character is written as itself.
- The hidden code points are U+0000 to U+0008, U+000B to U+001F, U+007F to U+009F, U+00AD,
  U+034F, U+115F to U+1160, U+17B4 to U+17B5, U+180B to U+180F, U+200B, U+2028 to U+202E,
  U+2060 to U+206F, U+3164, U+FE00 to U+FE0F, U+FEFF, U+FFA0, U+FFF0 to U+FFFB, U+1BCA0 to
  U+1BCA3, U+1D173 to U+1D17A and U+E0000 to U+E0FFF. Context keeps raw:
  - U+034F, U+180B to U+180D, U+180F and U+FE00 to U+FE0F directly after a code point that is
    not hidden (whether it is written raw or escaped) and is not LF, tab, one of these
    selectors or an ideographic one;
  - U+E0100 to U+E01EF directly after a Unicode 16.0 unified ideograph;
  - a whole subdivision flag: U+1F3F4, then 3 to 7 of U+E0030 to U+E0039 and U+E0061 to
    U+E007A, then U+E007F. A selector of the first kind directly after such a flag is kept
    raw too.
- Unknown data is written in its normal form: entries separated by one space; strings quoted
  and escaped as above; numbers in their source spelling; `#true`, `#false`, `#null`; names,
  keys and type annotations bare when they start with an ASCII letter or `_`, continue with
  ASCII letters, digits, `_` or `-` and are not `true`, `false`, `null`, `inf` or `nan`, quoted
  otherwise; a block as ` {`, each child on its own line four spaces deeper, then `}` at the
  node's own indentation. Unknown lines sit four spaces deeper than the element.

## Tolerance and repair

A reader loads these cases, repairs them as stated and warns; it never refuses them.

- **Seed** above 2147483647: clamped to 2147483647.
- **Malformed z key** (a string that is not a valid key): replaced by the empty key, written
  `z ""`, which paints last. A z value that is not a string is refused.
- **Duplicate ids.** Ids are claimed in file order by elements and by keyed unknown nodes; the
  first claimant keeps an id. A later element repeating a claimed id is renamed; an unknown node
  is never renamed. So when an element and a later keyed unknown node share an id, the element
  keeps it and the node is kept unchanged under its key; when the node comes first, the element is
  renamed. The rename tries `n = 1, 2, 3, ...` and takes the first candidate that no
  element or keyed unknown node anywhere in the file holds and no earlier rename took. The
  candidate is FNV-1a-64 (offset basis `0xcbf29ce484222325`, prime `0x100000001b3`) over the
  original id's bytes, one `0x00` byte and `n` in decimal ASCII, written in base62 with the digits
  `0-9`, `A-Z`, `a-z`, most significant first, with no leading zeros (`0` for a zero hash).
- **Dangling arrow ends.** After renaming, an end bound to an id that no element or keyed
  unknown node holds becomes a free end, and the unknown entries on its line are dropped. It is
  placed at the other end's point: a free end's point; for a bound rect, ellipse or diamond,
  `at + floor(size × anchor / 10000)` on each axis, the anchor in units of 1/10000; for a bound
  line, freedraw or text, its `at`; for a bound arrow or unknown node, `0 0`. When both ends
  dangle, both become `0 0`. Each coordinate is clamped to ±16777216.
- **Unknown words.** In a board whose version is above `VERSION`, an unknown word reads as the
  field's default: `dash` `solid`, `style` `hachure`, `head` `none` for `start` and `arrow` for
  `end`, `family` `hand`, `align` `left`. At or below `VERSION` an unknown word is refused.

## Limits

A board stays within these limits on load, on every edit and on save:

| Limit | Value |
|---|---|
| `hard_bytes` | 16777216 |
| `elements` | 10000 |
| `points_total` | 250000 |
| `points_per_element` | 10000 |
| `string_bytes_total` | 1048576 |
| `string_bytes_each` | 65536 |
| `unknown_bytes_total` | 1048576 |

`hard_bytes` caps the file in bytes, read or written. Points count `points` pairs.
String bytes count `label` and `content` after escaping, without the quotes. Unknown bytes count
the unknown data of the header, the elements and the unknown nodes as written. Raising any limit
is a version bump.

Placemat also warns when a board is over 1048576 bytes (1 MiB), too large to share comfortably.
That warning is policy, not format: it never refuses a board.

## Newer boards

A board whose version is above `VERSION` that loads within this reference is opened read-only:
it is shown, and never written back. A board that fails to load is checked against the header
sniff; when the sniff finds a version above `VERSION`, the reader reports that the board was made
by a newer Placemat instead of the original error.

| Bound | Value |
|---|---|
| `sniff_bytes` | 64 |

The sniff reads at most the first 64 bytes of the raw file, whatever its total size. It matches only when the bytes start exactly with `placemat-board version=` followed by 1 to 9 ASCII digits and then one of: space, tab, `\r`, `\n` or `;`. No byte-order mark, leading whitespace or comment is allowed, since the writer never produces them. The digits parse as a `u32`. End of file is not a terminator: a file that is only the header loads without error, so the sniff never runs on it. Anything else (no match, more digits, a number not above `VERSION`) returns the original load error unchanged. Entries after the version (a newer board's own header entries) are not inspected. Potluck's server may share the rule; that is its decision.

## Growth rule

- A change an older reader can keep and write back is a new property, header entry, line or node,
  omitted when it holds its default. It needs no version bump.
- A change of meaning bumps the version: a new word, a new required line, a changed range or
  limit, a changed repair. Older readers then open the board read-only, or report it as newer
  when they cannot load it.
- Placemat's clipboard payload is a board in this format and follows the same rules.
