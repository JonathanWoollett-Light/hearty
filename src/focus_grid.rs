//! Lints of where focuses sit on their tree's grid: two focuses drawn over
//! each other, and a prerequisite's line drawn through a focus between the
//! two it joins.
//!
//! A focus is at its `x` and `y` (0 if not written), counted from the focus
//! its `relative_position_id` names, if any. Only positions this file
//! settles count: a focus with an `offset` (which moves it when its trigger
//! holds), a coordinate that isn't a whole number, or a chain of
//! `relative_position_id` leading out of its grid or to a focus later in
//! the file (which the game hasn't placed yet) has no position here.
//!
//! Each `focus_tree` is a grid of its own. The `shared_focus` and
//! `joint_focus` blocks of a file go into whichever trees name them, so they
//! share a grid only with those they are linked to by a prerequisite or
//! `relative_position_id`: the focuses a tree pulls in along with them.
//!
//! A focus is drawn two columns wide and one row high, so two focuses in a
//! row overlap unless their columns are at least two apart. A focus hidden
//! by an `allow_branch` (its own or a prerequisite's) may be an alternative
//! to another hidden one drawn in its place, so two such focuses are never
//! reported against each other.

use crate::cst::{Block, Entry, Span, Value};
use crate::lint::{self, Finding, Lint};
use crate::schema::ROOT_FOCUS_KEYS;
use std::collections::{BTreeMap, HashMap};

/// A focus of the file.
struct Focus<'src> {
    /// Whether it has an `allow_branch`.
    allow_branch: bool,
    /// The grid it is drawn on.
    grid: usize,
    id: Option<&'src str>,
    /// Its own `x` and `y` and the focus they count from, or `None` if the
    /// file doesn't settle them.
    offset: Option<(i64, i64, Option<&'src str>)>,
    /// Where findings about it point: its `x`, else its `id`, else the whole
    /// focus.
    place: Span,
    /// The prerequisites it is drawn joined to, with the entries naming
    /// them.
    prerequisites: Vec<(&'src str, Span)>,
}

/// Runs this module's lints over the national focus file whose root is
/// `root`.
pub fn check(src: &str, root: &Block, out: &mut Vec<Finding>) {
    let focuses = collect(src, root);
    // The focus of each id in each grid (the first, if written twice).
    let mut by_id: HashMap<(usize, &str), usize> = HashMap::new();
    for (index, focus) in focuses.iter().enumerate() {
        if let Some(id) = focus.id {
            by_id.entry((focus.grid, id)).or_insert(index);
        }
    }
    let positions = positions(&focuses, &by_id);
    let hidden = hidden(&focuses, &by_id);
    overlaps(&focuses, &positions, &hidden, out);
    lines(&focuses, &by_id, &positions, &hidden, out);
}

/// The focuses of the file whose root is `root`, in file order, each on its
/// grid.
fn collect<'src>(src: &'src str, root: &Block) -> Vec<Focus<'src>> {
    let mut focuses = Vec::new();
    // Root-level focuses, linked into grids below.
    let mut shared = Vec::new();
    let mut grids = 0_usize;
    for entry in &root.entries {
        let Value::Block(block) = &entry.value else {
            continue;
        };
        match entry.key_str(src) {
            Some("focus_tree") => {
                for focus in &block.entries {
                    if focus.key_str(src) == Some("focus")
                        && let Value::Block(fields) = &focus.value
                    {
                        focuses.push(read(src, focus, fields, grids));
                    }
                }
                grids += 1;
            }
            Some(key) if ROOT_FOCUS_KEYS.contains(&key) => {
                shared.push(focuses.len());
                focuses.push(read(src, entry, block, usize::MAX));
            }
            _ => {}
        }
    }
    // Link the root-level focuses into grids: those joined by a
    // prerequisite or a position share one.
    let mut parent: Vec<usize> = (0..shared.len()).collect();
    let mut of_id: HashMap<&str, usize> = HashMap::new();
    for (at, &index) in shared.iter().enumerate() {
        if let Some(id) = focuses.get(index).and_then(|focus| focus.id) {
            of_id.entry(id).or_insert(at);
        }
    }
    for (at, &index) in shared.iter().enumerate() {
        let Some(focus) = focuses.get(index) else {
            continue;
        };
        let relative = focus.offset.and_then(|(_, _, relative)| relative);
        for other in focus
            .prerequisites
            .iter()
            .map(|(id, _)| *id)
            .chain(relative)
        {
            if let Some(&linked) = of_id.get(other) {
                let (a, b) = (find(&mut parent, at), find(&mut parent, linked));
                if let Some(slot) = parent.get_mut(a) {
                    *slot = b;
                }
            }
        }
    }
    for (at, &index) in shared.iter().enumerate() {
        let grid = grids + find(&mut parent, at);
        if let Some(focus) = focuses.get_mut(index) {
            focus.grid = grid;
        }
    }
    focuses
}

/// The root of `at` in the union-find forest `parent`.
fn find(parent: &mut [usize], mut at: usize) -> usize {
    while let Some(&up) = parent.get(at)
        && up != at
    {
        let grand = parent.get(up).copied().unwrap_or(up);
        if let Some(slot) = parent.get_mut(at) {
            *slot = grand;
        }
        at = up;
    }
    at
}

/// The focus `entry`, whose fields are `fields`, on grid `grid`.
fn read<'src>(src: &'src str, entry: &Entry, fields: &Block, grid: usize) -> Focus<'src> {
    let coordinate = |key: &str| match lint::field(src, fields, key) {
        None => Some(0),
        Some(field) => lint::scalar(src, field)?.parse::<i64>().ok(),
    };
    let relative = lint::field_value(src, fields, "relative_position_id");
    let offset = match (coordinate("x"), coordinate("y")) {
        (Some(x), Some(y)) if lint::field(src, fields, "offset").is_none() => {
            Some((x, y, relative))
        }
        _ => None,
    };
    let mut prerequisites = Vec::new();
    for field in &fields.entries {
        if field.key_str(src) == Some("prerequisite")
            && let Value::Block(required) = &field.value
        {
            for focus in &required.entries {
                if focus.key_str(src) == Some("focus")
                    && let Some(id) = lint::scalar(src, focus)
                {
                    prerequisites.push((id, focus.span));
                }
            }
        }
    }
    let place = lint::field(src, fields, "x")
        .or_else(|| lint::field(src, fields, "id"))
        .map_or(entry.span, |field| field.span);
    Focus {
        allow_branch: lint::field(src, fields, "allow_branch").is_some(),
        grid,
        id: lint::field_value(src, fields, "id"),
        offset,
        place,
        prerequisites,
    }
}

/// Each focus's place on its grid, if the file settles it. The game places
/// focuses in file order, so a focus placed relative to a later one (which
/// `out_of_order` reports) has no place here.
fn positions(
    focuses: &[Focus<'_>],
    by_id: &HashMap<(usize, &str), usize>,
) -> Vec<Option<(i64, i64)>> {
    let mut positions: Vec<Option<(i64, i64)>> = Vec::with_capacity(focuses.len());
    for (index, focus) in focuses.iter().enumerate() {
        let placed = focus.offset.and_then(|(x, y, relative)| {
            let Some(relative) = relative else {
                return Some((x, y));
            };
            let &base = by_id.get(&(focus.grid, relative))?;
            if base >= index {
                return None;
            }
            let (base_x, base_y) = positions.get(base).copied().flatten()?;
            Some((base_x + x, base_y + y))
        });
        positions.push(placed);
    }
    positions
}

/// Whether each focus may be hidden by an `allow_branch`: its own, or a
/// prerequisite's on its grid.
fn hidden(focuses: &[Focus<'_>], by_id: &HashMap<(usize, &str), usize>) -> Vec<bool> {
    let mut hidden: Vec<bool> = focuses.iter().map(|focus| focus.allow_branch).collect();
    // Spread to the focuses requiring them until nothing changes; each
    // round marks at least one more, so this ends.
    loop {
        let mut changed = false;
        for (index, focus) in focuses.iter().enumerate() {
            if hidden.get(index).copied().unwrap_or(true) {
                continue;
            }
            let requires_hidden = focus.prerequisites.iter().any(|(id, _)| {
                by_id
                    .get(&(focus.grid, *id))
                    .is_some_and(|&other| hidden.get(other).copied().unwrap_or(false))
            });
            if requires_hidden && let Some(slot) = hidden.get_mut(index) {
                *slot = true;
                changed = true;
            }
        }
        if !changed {
            return hidden;
        }
    }
}

/// The name of `focus` in a message.
fn name(focus: &Focus<'_>) -> String {
    focus
        .id
        .map_or_else(|| "a focus with no id".to_owned(), |id| format!("`{id}`"))
}

/// Reports each focus drawn over an earlier one in the file.
fn overlaps(
    focuses: &[Focus<'_>],
    positions: &[Option<(i64, i64)>],
    hidden: &[bool],
    out: &mut Vec<Finding>,
) {
    // The placed focuses of each grid's rows, by column.
    let mut rows: BTreeMap<(usize, i64), Vec<(i64, usize)>> = BTreeMap::new();
    for (index, focus) in focuses.iter().enumerate() {
        if let Some(Some((x, y))) = positions.get(index) {
            rows.entry((focus.grid, *y)).or_default().push((*x, index));
        }
    }
    let mut pairs = Vec::new();
    for row in rows.values_mut() {
        row.sort_unstable();
        for (at, &(x, index)) in row.iter().enumerate() {
            for &(other_x, other) in row.iter().skip(at + 1) {
                if other_x - x > 1 {
                    break;
                }
                let both_hidden = hidden.get(index).copied().unwrap_or(false)
                    && hidden.get(other).copied().unwrap_or(false);
                if !both_hidden {
                    pairs.push((index.min(other), index.max(other)));
                }
            }
        }
    }
    pairs.sort_unstable();
    for (earlier, later) in pairs {
        let (Some(first), Some(second)) = (focuses.get(earlier), focuses.get(later)) else {
            continue;
        };
        let (Some(Some((x, y))), Some(Some((other_x, _)))) =
            (positions.get(earlier), positions.get(later))
        else {
            continue;
        };
        let message = if x == other_x {
            format!(
                "{} is drawn at ({other_x}, {y}), where {} is drawn too",
                name(second),
                name(first)
            )
        } else {
            format!(
                "{} is drawn at ({other_x}, {y}), one column from {} at ({x}, {y}): a focus is \
                 two columns wide, so they overlap",
                name(second),
                name(first)
            )
        };
        out.push(
            Finding::new(Lint::OverlappingFocuses, second.place, message)
                .help("move one of them, so their columns are at least two apart"),
        );
    }
}

/// Reports each prerequisite in the same column as the focus requiring it
/// whose line, drawn straight between them, goes through a focus in a row
/// between them.
fn lines(
    focuses: &[Focus<'_>],
    by_id: &HashMap<(usize, &str), usize>,
    positions: &[Option<(i64, i64)>],
    hidden: &[bool],
    out: &mut Vec<Finding>,
) {
    // The placed focuses of each grid's columns.
    let mut columns: BTreeMap<(usize, i64), Vec<(i64, usize)>> = BTreeMap::new();
    for (index, focus) in focuses.iter().enumerate() {
        if let Some(Some((x, y))) = positions.get(index) {
            columns
                .entry((focus.grid, *x))
                .or_default()
                .push((*y, index));
        }
    }
    for column in columns.values_mut() {
        column.sort_unstable();
    }
    for (index, focus) in focuses.iter().enumerate() {
        let Some(Some((x, y))) = positions.get(index).copied() else {
            continue;
        };
        let focus_hidden = hidden.get(index).copied().unwrap_or(false);
        for &(required, span) in &focus.prerequisites {
            let Some(&other) = by_id.get(&(focus.grid, required)) else {
                continue;
            };
            let Some(Some((other_x, other_y))) = positions.get(other).copied() else {
                continue;
            };
            if other_x != x {
                continue;
            }
            let (top, bottom) = (y.min(other_y), y.max(other_y));
            let Some(column) = columns.get(&(focus.grid, x)) else {
                continue;
            };
            let crossed = column.iter().find(|&&(row, between)| {
                row > top
                    && row < bottom
                    && between != index
                    && between != other
                    && !(focus_hidden && hidden.get(between).copied().unwrap_or(false))
            });
            if let Some(&(row, between)) = crossed {
                let Some(through) = focuses.get(between) else {
                    continue;
                };
                out.push(
                    Finding::new(
                        Lint::LineThroughFocus,
                        span,
                        format!(
                            "the line from `{required}` to {} runs straight through {} at \
                             ({x}, {row}), which sits between them in the same column",
                            name(focus),
                            name(through)
                        ),
                    )
                    .help("move one of the focuses to another column"),
                );
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;
    use crate::cst;

    /// The findings in the focus file `src`, as `id: text`.
    fn findings(src: &str) -> Vec<String> {
        let doc = cst::parse(src).unwrap();
        let mut out = Vec::new();
        check(src, &doc.root, &mut out);
        out.iter()
            .map(|finding| format!("{}: {}", finding.lint.id(), finding.span.text(src)))
            .collect()
    }

    /// A focus tree of `focuses`.
    fn tree(focuses: &[&str]) -> String {
        let mut src = String::from("focus_tree = {\n\tid = t\n");
        for focus in focuses {
            src.push_str("\tfocus = { ");
            src.push_str(focus);
            src.push_str(" }\n");
        }
        src.push_str("}\n");
        src
    }

    #[test]
    fn overlapping_focuses() {
        assert_eq!(
            findings(&tree(&[
                "id = a x = 0 y = 0",
                "id = b x = 2 y = 0",
                "id = c x = 4 y = 0",
                "id = d x = 4 y = 1",
                "id = e relative_position_id = a x = 5",
            ])),
            ["overlapping_focuses: x = 5"]
        );
        let found = findings(&tree(&["id = a x = 0 y = 0", "id = b x = 1 y = 0"]));
        assert_eq!(found, ["overlapping_focuses: x = 1"]);
        // A missing coordinate is 0; relative positions add up.
        assert_eq!(
            findings(&tree(&[
                "id = a x = 4",
                "id = b relative_position_id = a x = -2 y = 1",
                "id = c relative_position_id = b x = 2 y = -1",
            ])),
            ["overlapping_focuses: x = 2"]
        );
    }

    #[test]
    fn unsettled_or_alternative_focuses_dont_overlap() {
        for fine in [
            // Moved by an offset.
            tree(&["id = a x = 0", "id = b x = 1 offset = { x = 5 trigger = { a = b } }"]),
            // A coordinate that isn't a whole number.
            tree(&["id = a x = 0", "id = b x = @col"]),
            // Placed by a focus of another file.
            tree(&["id = a x = 0", "id = b relative_position_id = elsewhere x = 1"]),
            // Both may be hidden.
            tree(&[
                "id = a x = 0 allow_branch = { a = b }",
                "id = b x = 4 allow_branch = { c = d }",
                "id = c x = 1 prerequisite = { focus = b }",
            ]),
            // Placed by a focus later in the file, or in a cycle.
            tree(&["id = b relative_position_id = a x = 1", "id = a x = 0"]),
            tree(&[
                "id = a relative_position_id = b",
                "id = b relative_position_id = a",
            ]),
            // Separate trees.
            "focus_tree = { focus = { id = a x = 0 } }\nfocus_tree = { focus = { id = b x = 0 } }\n"
                .to_owned(),
            // Shared focuses that aren't linked go into trees of their own.
            "shared_focus = { id = a x = 0 }\nshared_focus = { id = b x = 1 }\n".to_owned(),
        ] {
            assert_eq!(findings(&fine), Vec::<String>::new(), "{fine}");
        }
        assert_eq!(
            findings(
                "shared_focus = { id = a x = 0 }\nshared_focus = { id = b x = 1 prerequisite = { focus = a } }\n"
            ),
            ["overlapping_focuses: x = 1"]
        );
    }

    #[test]
    fn lines_through_focuses() {
        assert_eq!(
            findings(&tree(&[
                "id = a x = 0 y = 0",
                "id = b x = 0 y = 1 prerequisite = { focus = a }",
                "id = c x = 0 y = 2 prerequisite = { focus = a } prerequisite = { focus = b }",
            ])),
            ["line_through_focus: focus = a"]
        );
        for fine in [
            // Nothing between them.
            tree(&[
                "id = a x = 0 y = 0",
                "id = b x = 2 y = 1",
                "id = c x = 0 y = 2 prerequisite = { focus = a }",
            ]),
            // Another column: where the line bends isn't known.
            tree(&[
                "id = a x = 0 y = 0",
                "id = b x = 0 y = 1",
                "id = c x = 2 y = 2 prerequisite = { focus = a }",
            ]),
            // Both may be hidden.
            tree(&[
                "id = a x = 0 y = 0",
                "id = b x = 0 y = 1 allow_branch = { a = b }",
                "id = c x = 0 y = 2 prerequisite = { focus = a } allow_branch = { c = d }",
            ]),
        ] {
            assert_eq!(findings(&fine), Vec::<String>::new(), "{fine}");
        }
    }
}
