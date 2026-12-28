//! The loader: untrusted bytes pass the byte cap, strict UTF-8 and the bounded KDL reader, then
//! the tree maps onto the model element by element, each refusal carrying its line and column.

use std::collections::BTreeMap;

use super::model::Unknown;
use super::repair::repair;
use super::write::{entry_text, node_text};
use super::{
    ANCHOR_MAX, Align, Anchor, Arrow, ArrowEnd, Board, Boxed, COORD_MAX, Colour, Dash, Element,
    ElementId, Fill, FillStyle, Font, FontFamily, Head, Heads, Kind, LIMITS, Limit, POINT_MAX,
    Path, Point, ROUGHNESS_MAX, Seed, Size, Stroke, TENTHS_MAX, Text, Usage, VERSION, ZKey,
    check_element,
};
use crate::kdl::{self, Entry, Node, ReadError, ReadErrorKind, ReadLimits, Value};

/// Unknown entries found on an element's known lines, by line name, in normal form.
type Extra = BTreeMap<String, Vec<String>>;

/// A loaded board with what the load repaired and whether it may be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Loaded {
    /// The board.
    pub board: Board,
    /// What was repaired or worth telling the user, in a fixed order.
    pub warnings: Vec<Warning>,
    /// Whether this build may write the board back.
    pub access: Access,
}

impl Loaded {
    /// A new, empty board with nothing repaired, which this build may save.
    pub fn empty() -> Self {
        Self {
            board: Board::new(),
            warnings: Vec::new(),
            access: Access::ReadWrite,
        }
    }
}

/// Whether a loaded board may be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Access {
    /// The board is at a version this build writes.
    ReadWrite,
    /// The board is newer than this build; it can be viewed but not saved.
    ReadOnly {
        /// The version the file declares.
        found: u32,
    },
}

/// One end of an arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// The start.
    From,
    /// The finish.
    To,
}

/// Something a load repaired or noticed, without refusing the board.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Warning {
    /// An arrow end was bound to an id the board does not hold and was freed.
    DanglingBinding {
        /// The arrow.
        arrow: ElementId,
        /// Which end.
        end: End,
        /// The missing target.
        target: ElementId,
    },
    /// A later element repeated an id and was renamed.
    DuplicateId {
        /// The repeated id.
        original: ElementId,
        /// The id it now has.
        renamed: ElementId,
    },
    /// A seed above [`Seed::MAX`] was clamped to it.
    SeedClamped {
        /// The element.
        id: ElementId,
    },
    /// A malformed z key was replaced by the empty key, which paints last.
    InvalidZ {
        /// The element.
        id: ElementId,
    },
    /// The board holds data this build does not understand, kept so a save writes it back.
    NewerData {
        /// Elements holding such data plus unknown top-level nodes; 0 when only the header has it.
        elements: usize,
    },
    /// The file is larger than [`LIMITS`]`.team_bytes`, too large to share comfortably.
    OverTeamLimit {
        /// The file's size.
        bytes: usize,
    },
}

/// Why bytes were not loaded as a board.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// The bytes are longer than [`LIMITS`]`.hard_bytes`.
    #[error("board is over the 16 MiB limit")]
    TooLarge,
    /// The bytes are not UTF-8.
    #[error("board is not UTF-8 text")]
    NotUtf8,
    /// The text does not start with a well-formed `placemat-board` header.
    #[error("not a Placemat board")]
    NotABoard,
    /// The text is not KDL the reader accepts.
    #[error("board syntax error at line {line}, column {col}: {msg}")]
    Syntax {
        /// 1-based line.
        line: u32,
        /// 1-based column, in characters.
        col: u32,
        /// What the reader found.
        msg: String,
    },
    /// The board holds more than [`LIMITS`] or the reader's bounds allow.
    #[error("board {limit} limit exceeded")]
    OverLimit {
        /// The exceeded [`super::Limits`] field, or `nodes` or `entries` for the reader's bounds,
        /// or `string_bytes_each` with no id for a string past the reader's bound. After the
        /// reader's whole-file checks, this names the first refusal in file order.
        limit: &'static str,
        /// The element that crossed a per-element or running limit.
        id: Option<ElementId>,
    },
    /// A node, line or value breaks the board format.
    #[error("invalid board at line {line}, column {col}: {msg}")]
    Invalid {
        /// The element it belongs to, when its id was readable.
        id: Option<ElementId>,
        /// 1-based line.
        line: u32,
        /// 1-based column, in characters.
        col: u32,
        /// What is wrong.
        msg: String,
    },
    /// The bytes do not load and their header names a version above [`VERSION`].
    #[error("board was made by a newer Placemat (version {found})")]
    Newer {
        /// The version the header names.
        found: u32,
    },
}

/// How many leading bytes the header sniff reads, whatever the file's size.
pub(crate) const SNIFF_BYTES: usize = 64;

/// The version a raw board's header names when it is above [`VERSION`], by the frozen rule:
/// exactly `placemat-board version=`, 1 to 9 ASCII digits, then a space, tab, CR, LF or `;`.
pub(crate) fn newer_than_build(bytes: &[u8]) -> Option<u32> {
    let head = bytes.get(..SNIFF_BYTES).unwrap_or(bytes);
    let rest = head.strip_prefix(b"placemat-board version=")?;
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    let (number, after) = rest.split_at_checked(digits)?;
    let ends = matches!(after.first(), Some(b' ' | b'\t' | b'\r' | b'\n' | b';'));
    if !(1..=9).contains(&digits) || !ends {
        return None;
    }
    let found: u32 = std::str::from_utf8(number).ok()?.parse().ok()?;
    (found > VERSION).then_some(found)
}

/// The version a raw board's header names when it is above [`VERSION`], in any spelling [`load`]
/// reads and whatever comes after it, even what no load accepts.
pub(crate) fn newer_header(bytes: &[u8]) -> Option<u32> {
    let text = bytes.utf8_chunks().next()?.valid();
    let header = kdl::first_node(text, &read_limits())?;
    version(&header).filter(|found| *found > VERSION)
}

/// Loads board bytes into the model, never panicking. A seed past [`Seed::MAX`] is clamped and
/// a malformed z key is replaced by the empty key (written `z ""`, painted last), each with a
/// warning. Later duplicate ids are renamed deterministically, and an arrow end bound to a
/// missing id becomes a free end at the arrow's other end, clamped to ±2^24, each with a warning.
/// A load that keeps unknown data reports one [`Warning::NewerData`] first.
///
/// After the reader's whole-file checks (syntax, `nodes`, `entries`, a string past the reader's
/// bound), the first refusal in file order wins: each element is checked against the per-element
/// limits and the running totals as it is read, before any later element. `unknown_bytes_total`
/// is a whole-board budget checked after every element, so an invalid element wins over it. A
/// running total crossed by a duplicate id names the id as written, since renaming comes later.
///
/// # Errors
///
/// Returns a [`LoadError`] for oversized, non-UTF-8, malformed or over-limit input, or
/// [`LoadError::Newer`] when such input's header names a version above [`VERSION`].
pub fn load(bytes: &[u8]) -> Result<Loaded, LoadError> {
    // A newer board that this build cannot read says so; one it can read is never touched.
    load_unsniffed(bytes).map_err(|e| match newer_than_build(bytes) {
        Some(found) => LoadError::Newer { found },
        None => e,
    })
}

/// The load itself, before a failure is checked against the header sniff.
fn load_unsniffed(bytes: &[u8]) -> Result<Loaded, LoadError> {
    if bytes.len() > LIMITS.hard_bytes {
        return Err(LoadError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| LoadError::NotUtf8)?;
    let nodes = kdl::parse(text, &read_limits()).map_err(|e| read_error(text, e))?;
    let (header, body) = nodes.split_first().ok_or(LoadError::NotABoard)?;
    let version = version(header).ok_or(LoadError::NotABoard)?;
    let header = header
        .entries
        .iter()
        .filter(|e| e.key.as_deref() != Some("version"))
        .map(entry_text)
        .collect();
    let (mut mapped, unknown_keys, keyed, unkeyed) = map(text, body, version)?;
    let board =
        Board::with_unknown(version, header, keyed, unkeyed).ok_or(LoadError::OverLimit {
            limit: Limit::UnknownBytesTotal.as_str(),
            id: None,
        })?;
    let mut warnings = repair(&mut mapped, &unknown_keys);
    warnings.extend(
        mapped
            .iter()
            .filter(|m| m.seed_clamped)
            .map(|m| Warning::SeedClamped {
                id: m.element.id.clone(),
            }),
    );
    warnings.extend(
        mapped
            .iter()
            .filter(|m| m.z_invalid)
            .map(|m| Warning::InvalidZ {
                id: m.element.id.clone(),
            }),
    );
    let board = assemble(text, board, mapped)?;
    if let Some(newer) = newer_data(&board) {
        warnings.insert(0, newer);
    }
    if bytes.len() > LIMITS.team_bytes {
        warnings.push(Warning::OverTeamLimit { bytes: bytes.len() });
    }
    let access = if version > VERSION {
        Access::ReadOnly { found: version }
    } else {
        Access::ReadWrite
    };
    Ok(Loaded {
        board,
        warnings,
        access,
    })
}

/// One warning for whatever unknown data the assembled board still holds, so entries a repair
/// dropped are not counted; `None` when it holds none.
fn newer_data(board: &Board) -> Option<Warning> {
    let elements = board
        .elements
        .values()
        .filter(|e| !e.unknown.is_empty())
        .count()
        + board.keyed.values().map(Vec::len).sum::<usize>()
        + board.unkeyed.len();
    (elements > 0 || !board.header.is_empty()).then_some(Warning::NewerData { elements })
}

/// The reader's bounds for a board: an element block holds lines, so depth 4 leaves room for
/// unknown nesting while the counts stay well above a board at its limits.
pub(super) fn read_limits() -> ReadLimits {
    ReadLimits::default()
        .with_max_depth(4)
        .with_max_nodes(1_000_000)
        .with_max_entries(4_000_000)
        .with_max_string_bytes(1 << 20)
}

fn read_error(text: &str, e: ReadError) -> LoadError {
    let limit = |limit| LoadError::OverLimit { limit, id: None };
    match e.kind {
        ReadErrorKind::Syntax | ReadErrorKind::UnexpectedEof | ReadErrorKind::TooDeep => {
            let (line, col) = kdl::line_col(text, e.offset);
            LoadError::Syntax {
                line,
                col,
                msg: e.kind.to_string(),
            }
        }
        ReadErrorKind::TooManyNodes => limit("nodes"),
        ReadErrorKind::TooManyEntries => limit("entries"),
        ReadErrorKind::StringTooLong => limit(Limit::StringBytesEach.as_str()),
    }
}

/// The header's version: a bare `placemat-board` node with exactly one `version` property
/// holding a plain non-negative integer that fits `u32`.
fn version(header: &Node) -> Option<u32> {
    if header.name != "placemat-board" || header.ty.is_some() || header.children.is_some() {
        return None;
    }
    let mut versions = header
        .entries
        .iter()
        .filter(|e| e.key.as_deref() == Some("version"));
    let entry = versions.next()?;
    if versions.next().is_some() || entry.ty.is_some() {
        return None;
    }
    match &entry.value {
        Value::Number(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            n.parse().ok()
        }
        Value::Number(_) | Value::String(_) | Value::Bool(_) | Value::Null => None,
    }
}

/// A refusal inside one element: the byte offset it points at and what is wrong.
struct Bad {
    at: u32,
    msg: String,
}

fn bad(at: u32, msg: impl Into<String>) -> Bad {
    Bad {
        at,
        msg: msg.into(),
    }
}

fn invalid(text: &str, id: Option<ElementId>, bad: Bad) -> LoadError {
    let (line, col) = kdl::line_col(text, bad.at);
    LoadError::Invalid {
        id,
        line,
        col,
        msg: bad.msg,
    }
}

/// One element as read, with where it sits and what the load repaired in it.
pub(crate) struct Mapped {
    pub(crate) element: Element,
    /// Its position among the top-level nodes after the header.
    pub(crate) index: usize,
    start: u32,
    seed_clamped: bool,
    z_invalid: bool,
}

/// The top-level nodes after the header: elements, the unknown nodes' keys with their
/// positions, unknown nodes keyed by their first string argument, and unkeyed unknown nodes.
type Mapping = (
    Vec<Mapped>,
    Vec<(String, usize)>,
    BTreeMap<String, Vec<String>>,
    Vec<String>,
);

/// Maps every top-level node after the header in file order, refusing at the first element
/// that is invalid or crosses a per-element, count or running total limit, so the first
/// refusal in the file wins and a huge file is not mapped in full first. Unknown nodes are kept
/// in normal form.
fn map(text: &str, body: &[Node], version: u32) -> Result<Mapping, LoadError> {
    let mut mapped = Vec::new();
    let (mut keyed, mut unkeyed) = (BTreeMap::<String, Vec<String>>::new(), Vec::new());
    let mut unknown_keys = Vec::new();
    let mut totals = Usage::default();
    for (index, node) in body.iter().enumerate() {
        let Some(shape) = Shape::of(&node.name) else {
            match node.entries.first() {
                Some(Entry {
                    key: None,
                    value: Value::String(key),
                    ..
                }) => {
                    unknown_keys.push((key.clone(), index));
                    keyed.entry(key.clone()).or_default().push(node_text(node));
                }
                _ => unkeyed.push(node_text(node)),
            }
            continue;
        };
        if mapped.len() >= LIMITS.elements {
            return Err(LoadError::OverLimit {
                limit: Limit::Elements.as_str(),
                id: None,
            });
        }
        let id = element_id(node).map_err(|b| invalid(text, None, b))?;
        let m = element(node, id.clone(), shape, index, version)
            .map_err(|b| invalid(text, Some(id), b))?;
        // Totals run on the ids as written: repair renames ids but never changes points or
        // strings, so they match what `assemble` counts. Checked in `Board::insert`'s order.
        let usage = check_element(&m.element)
            .map_err(|r| refused(text, m.element.id.clone(), m.start, r.limit))?;
        totals.points += usage.points;
        totals.string_bytes += usage.string_bytes;
        let crossed = if totals.points > LIMITS.points_total {
            Some(Limit::PointsTotal)
        } else if totals.string_bytes > LIMITS.string_bytes_total {
            Some(Limit::StringBytesTotal)
        } else {
            None
        };
        if let Some(limit) = crossed {
            return Err(refused(text, m.element.id.clone(), m.start, limit));
        }
        mapped.push(m);
    }
    Ok((mapped, unknown_keys, keyed, unkeyed))
}

/// Fills the board through [`Board::insert`], so its running totals match its elements. `map`
/// has already refused the per-element and running limits, so here `insert` is their backstop
/// and the one check of element unknown bytes, a whole-board budget that names no element.
fn assemble(text: &str, mut board: Board, mapped: Vec<Mapped>) -> Result<Board, LoadError> {
    for m in mapped {
        let (id, start) = (m.element.id.clone(), m.start);
        board
            .insert(m.element)
            .map_err(|r| refused(text, id, start, r.limit))?;
    }
    Ok(board)
}

/// The load refusal for an element that ran into `limit`: a value outside its format points at
/// the element's start, unknown bytes are a whole-board budget naming no element, and every
/// other limit names the element.
fn refused(text: &str, id: ElementId, start: u32, limit: Limit) -> LoadError {
    match limit {
        Limit::Range => invalid(text, Some(id), bad(start, "value out of range")),
        Limit::UnknownBytesTotal => LoadError::OverLimit {
            limit: limit.as_str(),
            id: None,
        },
        Limit::Elements
        | Limit::PointsTotal
        | Limit::PointsPerElement
        | Limit::StringBytesTotal
        | Limit::StringBytesEach
        | Limit::Order => LoadError::OverLimit {
            limit: limit.as_str(),
            id: Some(id),
        },
    }
}

/// The element kinds by node name, so mapping an element matches every kind by name.
#[derive(Clone, Copy)]
enum Shape {
    Rect,
    Ellipse,
    Diamond,
    Line,
    Freedraw,
    Arrow,
    Text,
}

impl Shape {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "rect" => Self::Rect,
            "ellipse" => Self::Ellipse,
            "diamond" => Self::Diamond,
            "line" => Self::Line,
            "freedraw" => Self::Freedraw,
            "arrow" => Self::Arrow,
            "text" => Self::Text,
            _ => return None,
        })
    }

    /// The line names this kind holds, in canonical order.
    fn lines(self) -> &'static [&'static str] {
        match self {
            Self::Rect | Self::Ellipse | Self::Diamond => {
                &["at", "seed", "size", "fill", "stroke", "label", "z"]
            }
            Self::Line | Self::Freedraw => &["at", "seed", "points", "stroke", "z"],
            Self::Arrow => &["from", "seed", "to", "head", "stroke", "label", "z"],
            Self::Text => &["at", "seed", "content", "font", "stroke", "z"],
        }
    }
}

/// The element's id: its one positional argument, a valid id string.
fn element_id(node: &Node) -> Result<ElementId, Bad> {
    let id = match node.entries.first() {
        Some(Entry {
            key: None,
            ty: None,
            value: Value::String(s),
            ..
        }) => ElementId::new(s),
        _ => None,
    };
    id.ok_or_else(|| bad(node.start, "expected a valid element id"))
}

/// One element node mapped onto the model, its lines found by name and each read in turn.
/// Entries after the id, unknown lines and unknown entries on known lines are kept.
fn element(
    node: &Node,
    id: ElementId,
    shape: Shape,
    index: usize,
    version: u32,
) -> Result<Mapped, Bad> {
    if node.ty.is_some() {
        return Err(bad(node.start, "type annotation on an element"));
    }
    let lines = Lines::find(node, shape.lines())?;
    let x = &mut Extra::new();
    let (seed, seed_clamped) = seed(lines.need("seed")?, x)?;
    let stroke = stroke(lines.need("stroke")?, x, version)?;
    let (z, z_invalid) = z(lines.need("z")?, x)?;
    let label = lines.get("label").map(|l| content(l, x)).transpose()?;
    let boxed = |x: &mut Extra| -> Result<Boxed, Bad> {
        let mut b = Boxed::new(point(lines.need("at")?, x)?, size(lines.need("size")?, x)?);
        b.fill = fill(lines.need("fill")?, x, version)?;
        b.label = label.clone();
        Ok(b)
    };
    let path = |x: &mut Extra| -> Result<Path, Bad> {
        Ok(Path::new(
            point(lines.need("at")?, x)?,
            points(lines.need("points")?, x)?,
        ))
    };
    let kind = match shape {
        Shape::Rect => Kind::Rect(boxed(x)?),
        Shape::Ellipse => Kind::Ellipse(boxed(x)?),
        Shape::Diamond => Kind::Diamond(boxed(x)?),
        Shape::Line => Kind::Line(path(x)?),
        Shape::Freedraw => Kind::Freedraw(path(x)?),
        Shape::Arrow => {
            let mut a = Arrow::new(
                arrow_end(lines.need("from")?, x)?,
                arrow_end(lines.need("to")?, x)?,
            );
            a.heads = heads(lines.need("head")?, x, version)?;
            a.label = label;
            Kind::Arrow(a)
        }
        Shape::Text => {
            let mut t = Text::new(
                point(lines.need("at")?, x)?,
                content(lines.need("content")?, x)?,
            );
            t.font = font(lines.need("font")?, x, version)?;
            Kind::Text(t)
        }
    };
    let mut element = Element::new(id, seed, z, kind);
    element.stroke = stroke;
    element.unknown = Unknown {
        opener: node.entries.iter().skip(1).map(entry_text).collect(),
        entries: std::mem::take(x),
        lines: lines.unknown,
    };
    Ok(Mapped {
        element,
        index,
        start: node.start,
        seed_clamped,
        z_invalid,
    })
}

/// An element's lines by name, with the lines outside the kind's table kept in normal form; a
/// known line seen twice is refused.
struct Lines<'n> {
    element: &'n Node,
    names: &'static [&'static str],
    found: Vec<Option<&'n Node>>,
    unknown: Vec<String>,
}

impl<'n> Lines<'n> {
    fn find(element: &'n Node, names: &'static [&'static str]) -> Result<Self, Bad> {
        let mut found = vec![None; names.len()];
        let mut unknown = Vec::new();
        for line in element.children.iter().flatten() {
            let Some(slot) = names
                .iter()
                .position(|n| *n == line.name)
                .and_then(|i| found.get_mut(i))
            else {
                unknown.push(node_text(line));
                continue;
            };
            if slot.replace(line).is_some() {
                return Err(bad(line.start, format!("repeated `{}` line", line.name)));
            }
        }
        Ok(Self {
            element,
            names,
            found,
            unknown,
        })
    }

    fn get(&self, name: &str) -> Option<&'n Node> {
        let i = self.names.iter().position(|n| *n == name)?;
        self.found.get(i).copied().flatten()
    }

    fn need(&self, name: &str) -> Result<&'n Node, Bad> {
        self.get(name)
            .ok_or_else(|| bad(self.element.start, format!("missing `{name}` line")))
    }
}

/// Splits a line into its first `max_args` positional arguments and the properties named by
/// `keys`, in that order; later arguments and other properties go to `x` as unknown entries.
/// Every known-line rule but presence lives here: no annotation, no block, no repeated property.
/// A property slot is `None` when the line lacks it; the caller decides whether that refuses.
fn split<'n, const K: usize>(
    line: &'n Node,
    keys: [&str; K],
    max_args: usize,
    x: &mut Extra,
) -> Result<(Vec<&'n Entry>, [Option<&'n Entry>; K]), Bad> {
    if line.ty.is_some() {
        return Err(bad(line.start, "type annotation on a line"));
    }
    if line.children.is_some() {
        return Err(bad(line.start, "a line takes no block"));
    }
    let mut args = Vec::new();
    let mut props: [Option<&Entry>; K] = [None; K];
    let mut unknown = Vec::new();
    for entry in &line.entries {
        let known_arg = entry.key.is_none() && args.len() < max_args;
        let prop = entry.key.as_ref().and_then(|key| {
            let slot = keys.iter().position(|k| k == key);
            slot.and_then(|i| props.get_mut(i)).map(|slot| (key, slot))
        });
        if !known_arg && prop.is_none() {
            unknown.push(entry_text(entry));
            continue;
        }
        if entry.ty.is_some() {
            return Err(bad(entry.start, "type annotation on a value"));
        }
        match prop {
            Some((key, slot)) => {
                if slot.replace(entry).is_some() {
                    return Err(bad(entry.start, format!("repeated property `{key}`")));
                }
            }
            None => args.push(entry),
        }
    }
    if !unknown.is_empty() {
        x.insert(line.name.clone(), unknown);
    }
    Ok((args, props))
}

/// [`split`] for a line with exactly `N` arguments and every one of its `K` properties. A
/// missing property is refused before a short argument list, naming the first missing key.
fn fixed_split<'n, const N: usize, const K: usize>(
    line: &'n Node,
    keys: [&str; K],
    x: &mut Extra,
) -> Result<([&'n Entry; N], [&'n Entry; K]), Bad> {
    let (args, slots) = split(line, keys, N, x)?;
    let props = slots
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| {
            let key = keys
                .iter()
                .zip(slots)
                .filter(|(_, s)| s.is_none())
                .map(|(k, _)| *k)
                .take(1)
                .collect::<String>();
            bad(line.start, format!("missing property `{key}`"))
        })?;
    let args = args
        .try_into()
        .map_err(|_| bad(line.start, "missing value"))?;
    Ok((args, props))
}

/// Refuses a key that belongs to another form of this line, such as `style` on `fill none`,
/// which would otherwise be kept as unknown data.
fn known_key_in_wrong_form(line: &Node, keys: &[&str]) -> Result<(), Bad> {
    match line
        .entries
        .iter()
        .find(|e| e.key.as_deref().is_some_and(|k| keys.contains(&k)))
    {
        Some(e) => Err(bad(e.start, "property not allowed in this form")),
        None => Ok(()),
    }
}

/// A number in `[+-]?[0-9]+(\.[0-9]+)?` with at most `digits` fraction digits, scaled by
/// `10^digits`. Exponents, radix prefixes, underscores and keywords are refused.
fn decimal(text: &str, digits: u32) -> Option<i128> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, frac) = match body.split_once('.') {
        Some((w, f)) if !f.is_empty() => (w, f),
        Some(_) => return None,
        None => (body, ""),
    };
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(frac) {
        return None;
    }
    let pad = digits.checked_sub(u32::try_from(frac.len()).ok()?)?;
    let frac = if frac.is_empty() {
        0
    } else {
        frac.parse::<i128>().ok()?
    };
    let scaled = whole
        .parse::<i128>()
        .ok()?
        .checked_mul(10_i128.pow(digits))?
        .checked_add(frac.checked_mul(10_i128.pow(pad))?)?;
    Some(if negative { -scaled } else { scaled })
}

/// The entry as a number with `digits` fraction digits, scaled, within `lo..=hi`.
fn number<T: TryFrom<i128>>(e: &Entry, digits: u32, lo: i128, hi: i128) -> Result<T, Bad> {
    let what = if digits == 0 {
        "an integer"
    } else {
        "a fixed-point number"
    };
    let n = match &e.value {
        Value::Number(s) => decimal(s, digits),
        Value::String(_) | Value::Bool(_) | Value::Null => None,
    }
    .ok_or_else(|| bad(e.start, format!("expected {what}")))?;
    if !(lo..=hi).contains(&n) {
        return Err(bad(e.start, "value out of range"));
    }
    T::try_from(n).map_err(|_| bad(e.start, "value out of range"))
}

fn coord(e: &Entry) -> Result<i32, Bad> {
    number(e, 0, (-COORD_MAX).into(), COORD_MAX.into())
}

fn tenths(e: &Entry, max: u16) -> Result<u16, Bad> {
    number(e, 1, 0, max.into())
}

fn string(e: &Entry) -> Result<&str, Bad> {
    match &e.value {
        Value::String(s) => Ok(s),
        Value::Number(_) | Value::Bool(_) | Value::Null => Err(bad(e.start, "expected a string")),
    }
}

fn colour(e: &Entry) -> Result<Colour, Bad> {
    Colour::parse(string(e)?).ok_or_else(|| bad(e.start, "expected a colour"))
}

/// The entry as one of a closed set of words. In a board above [`VERSION`] an unknown word
/// reads as `default`; at or below it the word is refused. A non-string is always refused.
fn word<T: Copy>(e: &Entry, table: &[(&str, T)], version: u32, default: T) -> Result<T, Bad> {
    let s = string(e)?;
    match table.iter().find(|(w, _)| *w == s) {
        Some((_, v)) => Ok(*v),
        None if version > VERSION => Ok(default),
        None => Err(bad(e.start, format!("unknown value `{s}`"))),
    }
}

/// The closed word sets of the enum fields, in the order the format lists them.
pub(super) const DASHES: [(&str, Dash); 3] = [
    ("solid", Dash::Solid),
    ("dashed", Dash::Dashed),
    ("dotted", Dash::Dotted),
];
pub(super) const FILL_STYLES: [(&str, FillStyle); 4] = [
    ("hachure", FillStyle::Hachure),
    ("cross-hatch", FillStyle::CrossHatch),
    ("solid", FillStyle::Solid),
    ("zigzag", FillStyle::Zigzag),
];
pub(super) const HEADS: [(&str, Head); 5] = [
    ("none", Head::None),
    ("arrow", Head::Arrow),
    ("triangle", Head::Triangle),
    ("bar", Head::Bar),
    ("dot", Head::Dot),
];
pub(super) const FAMILIES: [(&str, FontFamily); 3] = [
    ("hand", FontFamily::Hand),
    ("normal", FontFamily::Normal),
    ("code", FontFamily::Code),
];
pub(super) const ALIGNS: [(&str, Align); 3] = [
    ("left", Align::Left),
    ("center", Align::Center),
    ("right", Align::Right),
];

fn point(line: &Node, x: &mut Extra) -> Result<Point, Bad> {
    let ([px, py], []) = fixed_split(line, [], x)?;
    Ok(Point::new(coord(px)?, coord(py)?))
}

fn size(line: &Node, x: &mut Extra) -> Result<Size, Bad> {
    let p = point(line, x)?;
    Ok(Size::new(p.x, p.y))
}

/// The seed and whether it was clamped: any integer fitting `u64` loads, values above
/// [`Seed::MAX`] clamp to it.
fn seed(line: &Node, x: &mut Extra) -> Result<(Seed, bool), Bad> {
    let ([n], []) = fixed_split(line, [], x)?;
    let n: u64 = number(n, 0, 0, u64::MAX.into())?;
    let seed = Seed::clamped(u32::try_from(n).unwrap_or(u32::MAX));
    Ok((seed, u64::from(seed.get()) != n))
}

fn stroke(line: &Node, x: &mut Extra, version: u32) -> Result<Stroke, Bad> {
    let ([c], [width, roughness, dash]) = fixed_split(line, ["width", "roughness", "dash"], x)?;
    Ok(Stroke {
        colour: colour(c)?,
        width: tenths(width, TENTHS_MAX)?,
        roughness: tenths(roughness, ROUGHNESS_MAX)?,
        dash: word(dash, &DASHES, version, Stroke::default().dash)?,
    })
}

/// The z key and whether it was malformed; a malformed string becomes the empty key.
fn z(line: &Node, x: &mut Extra) -> Result<(ZKey, bool), Bad> {
    let ([k], []) = fixed_split(line, [], x)?;
    Ok(match ZKey::new(string(k)?) {
        Some(z) => (z, false),
        None => (ZKey::empty(), true),
    })
}

fn content(line: &Node, x: &mut Extra) -> Result<String, Bad> {
    let ([s], []) = fixed_split(line, [], x)?;
    Ok(string(s)?.to_owned())
}

/// `fill none`, or a colour with its style.
fn fill(line: &Node, x: &mut Extra, version: u32) -> Result<Fill, Bad> {
    if let Some(Entry {
        key: None,
        value: Value::String(s),
        ..
    }) = line.entries.first()
        && s == "none"
    {
        known_key_in_wrong_form(line, &["style"])?;
        fixed_split::<1, 0>(line, [], x)?;
        return Ok(Fill::None);
    }
    let ([c], [style]) = fixed_split(line, ["style"], x)?;
    Ok(Fill::Colour {
        colour: colour(c)?,
        // FillStyle has no Default; hachure is the style a new shape gets.
        style: word(style, &FILL_STYLES, version, FillStyle::Hachure)?,
    })
}

/// Path points: pairs of fixed-point tenths relative to the path's origin.
fn points(line: &Node, x: &mut Extra) -> Result<Vec<Point>, Bad> {
    let (args, _) = split(line, [], usize::MAX, x)?;
    let (pairs, []) = args.as_chunks::<2>() else {
        return Err(bad(line.start, "points come in pairs"));
    };
    let tenth = |e: &Entry| number(e, 1, (-POINT_MAX).into(), POINT_MAX.into());
    pairs
        .iter()
        .map(|[x, y]| Ok(Point::new(tenth(x)?, tenth(y)?)))
        .collect()
}

/// A bound end (`"id" x=.. y=..`) when the first argument is a string, else a free point.
fn arrow_end(line: &Node, x: &mut Extra) -> Result<ArrowEnd, Bad> {
    if !matches!(
        line.entries.first().map(|e| &e.value),
        Some(Value::String(_))
    ) {
        known_key_in_wrong_form(line, &["x", "y"])?;
        let at = point(line, x)?;
        canonical_end_entries(line, x);
        return Ok(ArrowEnd::Free(at));
    }
    let ([target], [ax, ay]) = fixed_split(line, ["x", "y"], x)?;
    canonical_end_entries(line, x);
    let id = ElementId::new(string(target)?).ok_or_else(|| bad(target.start, "expected an id"))?;
    let fraction = |e: &Entry| number(e, 4, 0, ANCHOR_MAX.into());
    Ok(ArrowEnd::Bound {
        target: id,
        anchor: Anchor::new(fraction(ax)?, fraction(ay)?),
    })
}

/// Orders an end line's kept unknown entries as a newer build writes them: `float`, then
/// `port`, then the rest, each group in source order, so the model only holds canonical form.
fn canonical_end_entries(line: &Node, x: &mut Extra) {
    let rank = |entry: &String| match entry {
        e if e.starts_with("float=") => 0,
        e if e.starts_with("port=") => 1,
        _ => 2,
    };
    if let Some(entries) = x.get_mut(&line.name) {
        entries.sort_by_key(rank);
    }
}

fn heads(line: &Node, x: &mut Extra, version: u32) -> Result<Heads, Bad> {
    let ([], [start, end]) = fixed_split(line, ["start", "end"], x)?;
    let default = Heads::default();
    Ok(Heads {
        start: word(start, &HEADS, version, default.start)?,
        end: word(end, &HEADS, version, default.end)?,
    })
}

fn font(line: &Node, x: &mut Extra, version: u32) -> Result<Font, Bad> {
    let ([], [family, size, align]) = fixed_split(line, ["family", "size", "align"], x)?;
    let default = Font::default();
    Ok(Font {
        family: word(family, &FAMILIES, version, default.family)?,
        size: tenths(size, TENTHS_MAX)?,
        align: word(align, &ALIGNS, version, default.align)?,
    })
}
