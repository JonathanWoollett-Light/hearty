//! Formatter rules of whitespace and layout: splitting definitions written on
//! one line, blank lines between definitions, indentation, blank lines, and
//! the whitespace at the ends of lines and of the file.
//!
//! None of them changes a token: they only rewrite the whitespace between
//! tokens, and never inside a quoted string that spans lines (whose lines
//! are text the game shows) or a comment.

use crate::cst::{self, Block, Document, Edit, Span, Value};
use crate::inline;
use crate::schema::{self, BlockKind, FileKind};

/// The UTF-8 byte order mark, which belongs to no line.
const BOM: char = '\u{feff}';

/// Which of its rules [`whitespace`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhitespaceRules {
    /// End the file with one line break (`final_newline`).
    pub final_newline: bool,
    /// Give every line the file's majority line ending (`line_endings`).
    pub line_endings: bool,
    /// Remove trailing spaces and tabs (`trailing_whitespace`).
    pub trailing: bool,
}

impl WhitespaceRules {
    /// Every rule.
    #[cfg(test)]
    pub const ALL: Self = Self {
        final_newline: true,
        line_endings: true,
        trailing: true,
    };
}

/// What [`whitespace`] changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WhitespaceStats {
    /// Whether the file's end was given exactly one line break.
    pub final_newline: bool,
    /// Line breaks of the minority kind rewritten.
    pub line_endings: usize,
    /// Lines whose trailing spaces and tabs were removed.
    pub trailing: usize,
}

/// Byte length of a leading BOM (0 if there is none).
fn bom_len(src: &str) -> usize {
    if src.starts_with(BOM) {
        BOM.len_utf8()
    } else {
        0
    }
}

/// The spans of the quoted strings of `doc` that span lines, in source
/// order.
fn multiline_strings(doc: &Document<'_>) -> Vec<Span> {
    let src = doc.src;
    let mut spans = Vec::new();
    let mut stack = vec![&doc.root];
    while let Some(block) = stack.pop() {
        for entry in &block.entries {
            for scalar in entry.key.iter().chain(match &entry.value {
                Value::Scalar(scalar) => Some(scalar),
                Value::Tagged { tag, .. } => Some(tag),
                Value::Block(_) => None,
            }) {
                if scalar.quoted && scalar.text(src).contains('\n') {
                    spans.push(scalar.span);
                }
            }
            if let Some(inner) = entry.value.as_block() {
                stack.push(inner);
            }
        }
    }
    spans.sort_by_key(|span| span.start);
    spans
}

/// Whether `pos` is inside (past the start of) one of `strings`, sorted.
fn in_string(strings: &[Span], pos: usize) -> bool {
    let index = strings.partition_point(|span| span.start < pos);
    index
        .checked_sub(1)
        .and_then(|index| strings.get(index))
        .is_some_and(|span| pos < span.end)
}

/// The line terminator the file is written with: `\r\n` if more of its lines
/// end so than with a bare `\n`, else `\n`.
pub fn newline(src: &str) -> &'static str {
    let crlf = src.matches("\r\n").count();
    let lf = src.matches('\n').count() - crlf;
    if crlf > lf { "\r\n" } else { "\n" }
}

/// Splits each definition written on one line (an idea, a technology, a
/// decision, ...) with two or more fields, putting each field on a line of
/// its own. Returns the new text and how many definitions were split, or
/// `None` if there are none.
pub fn split_definitions(doc: &Document<'_>, file: FileKind) -> Option<(String, usize)> {
    let src = doc.src;
    let newline = newline(src);
    let mut edits = Vec::new();
    cst::visit_blocks(doc, &mut |path, _, block| {
        let splits = schema::block_kind(file, path).is_some_and(|kind| {
            !matches!(
                kind,
                BlockKind::EventDesc
                    | BlockKind::FocusInlayWindow
                    | BlockKind::FocusOffset
                    | BlockKind::FocusShortcut
                    | BlockKind::TechnologyFolder
                    | BlockKind::TechnologyPath
            )
        });
        if !splits || block.entries.len() < 2 || !block.is_single_line(src) {
            return;
        }
        let Some(span) = block.span() else { return };
        // The fields go one tab in from the line the block is on.
        let line_start = cst::line_start(src, span.start).max(bom_len(src));
        let indentation = src
            .get(line_start..span.start)
            .and_then(|line| {
                let rest = line.trim_start_matches([' ', '\t']);
                line.get(..line.len() - rest.len())
            })
            .unwrap_or_default();
        let mut replacement = String::from("{");
        for entry in &block.entries {
            replacement.push_str(newline);
            replacement.push_str(indentation);
            replacement.push('\t');
            replacement.push_str(entry.span.text(src));
        }
        replacement.push_str(newline);
        replacement.push_str(indentation);
        replacement.push('}');
        edits.push(Edit { replacement, span });
    });
    // A split block's own fields are copied whole, so a definition inside
    // another split one (never in practice) is left for the next run.
    let edits = outermost(edits);
    let count = edits.len();
    if count == 0 {
        return None;
    }
    Some((cst::apply_edits(src, edits)?, count))
}

/// `edits` without those inside another, in source order.
fn outermost(mut edits: Vec<Edit>) -> Vec<Edit> {
    edits.sort_by_key(|edit| (edit.span.start, std::cmp::Reverse(edit.span.end)));
    let mut kept: Vec<Edit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if kept
            .last()
            .is_none_or(|last: &Edit| edit.span.start >= last.span.end)
        {
            kept.push(edit);
        }
    }
    kept
}

/// Puts one blank line between the definitions of a decision category, and
/// between technologies: each gap of only whitespace between two of them
/// becomes one blank line. Blocks whose entries share lines are left as they
/// are. Returns the new text and how many gaps changed, or `None` if none.
pub fn definition_separators(doc: &Document<'_>, file: FileKind) -> Option<(String, usize)> {
    let src = doc.src;
    let newline = newline(src);
    let mut edits = Vec::new();
    let mut separate = |block: &Block| {
        let Some(units) = cst::line_units(src, block) else {
            return;
        };
        for pair in units.windows(2) {
            let [first, second] = pair else { continue };
            let both_blocks = [first.entry, second.entry].iter().all(|&index| {
                block
                    .entries
                    .get(index)
                    .is_some_and(|entry| matches!(entry.value, Value::Block(_)))
            });
            let gap = Span {
                end: second.start,
                start: first.end,
            };
            let text = gap.text(src);
            if both_blocks && text.trim().is_empty() && text != newline {
                edits.push(Edit {
                    replacement: newline.to_owned(),
                    span: gap,
                });
            }
        }
    };
    match file {
        FileKind::Decisions => {
            for category in &doc.root.entries {
                if let Value::Block(block) = &category.value {
                    separate(block);
                }
            }
        }
        FileKind::Technologies => {
            for entry in &doc.root.entries {
                if entry.key_str(src) == Some("technologies")
                    && let Value::Block(block) = &entry.value
                {
                    separate(block);
                }
            }
        }
        FileKind::Characters
        | FileKind::DecisionCategories
        | FileKind::DynamicModifiers
        | FileKind::Events
        | FileKind::Ideas
        | FileKind::Localisation
        | FileKind::MilitaryIndustrialOrganizations
        | FileKind::NationalFocus
        | FileKind::Other => {}
    }
    let count = edits.len();
    if count == 0 {
        return None;
    }
    Some((cst::apply_edits(src, edits)?, count))
}

/// Indents each line with one tab per level of brace depth: a line starting
/// with `}` sits one level out, a line opening two blocks counts both for
/// the lines after it, and a line inside a quoted string that spans lines
/// keeps its indentation. A run of comment lines moves as one: its least
/// indented line takes the depth, and the others keep how much further in
/// they are (as tabs, then spaces), so a banner or commented-out code keeps
/// its shape. Blank lines are left to [`whitespace`]. Returns the new text
/// and how many lines were re-indented, or `None` if none.
pub fn indent(doc: &Document<'_>) -> Option<(String, usize)> {
    let src = doc.src;
    let strings = multiline_strings(doc);
    let mut opens = Vec::new();
    let mut closes = Vec::new();
    let mut stack = vec![&doc.root];
    while let Some(block) = stack.pop() {
        for entry in &block.entries {
            if let Some(inner) = entry.value.as_block() {
                opens.extend(inner.open);
                closes.extend(inner.close);
                stack.push(inner);
            }
        }
    }
    opens.sort_unstable();
    closes.sort_unstable();

    let mut edits = Vec::new();
    // The comment lines since the last other line: each line's indentation.
    let mut comments: Vec<Span> = Vec::new();
    let mut comments_depth = 0;
    let mut line_start = bom_len(src);
    loop {
        let at_end = line_start >= src.len();
        let line_end = cst::line_end(src, line_start);
        let line = src.get(line_start..line_end)?;
        let content = line.trim_start_matches([' ', '\t']);
        let first = line_start + line.len() - content.len();
        let indents = !at_end && !content.trim().is_empty() && !in_string(&strings, line_start);
        // Blocks open at the line's first token, the `}` closing one of
        // them aside.
        let opened_before = opens.partition_point(|&pos| pos < first);
        let closed_before = closes.partition_point(|&pos| pos <= first);
        let depth = opened_before.saturating_sub(closed_before);
        let indentation = Span {
            end: first,
            start: line_start,
        };
        if indents && content.starts_with('#') {
            comments.push(indentation);
            comments_depth = depth;
        } else {
            reindent_comments(src, &comments, comments_depth, &mut edits);
            comments.clear();
            if indents {
                reindent(src, indentation, &"\t".repeat(depth), &mut edits);
            }
        }
        if at_end {
            break;
        }
        line_start = next_line(src, line_end);
    }
    let count = edits.len();
    if count == 0 {
        return None;
    }
    Some((cst::apply_edits(src, edits)?, count))
}

/// Pushes an edit making the indentation at `span` `wanted`, unless it is.
fn reindent(src: &str, span: Span, wanted: &str, edits: &mut Vec<Edit>) {
    if span.text(src) != wanted {
        edits.push(Edit {
            replacement: wanted.to_owned(),
            span,
        });
    }
}

/// Pushes the edits indenting a run of comment lines, whose indentations
/// are `run`, at `depth`: see [`indent`].
fn reindent_comments(src: &str, run: &[Span], depth: usize, edits: &mut Vec<Edit>) {
    let width = |span: &Span| inline::columns(&[span.text(src)]);
    let Some(least) = run.iter().map(width).min() else {
        return;
    };
    for span in run {
        let further = width(span) - least;
        let wanted = format!(
            "{}{}",
            "\t".repeat(depth + further / inline::TAB_WIDTH),
            " ".repeat(further % inline::TAB_WIDTH)
        );
        reindent(src, *span, &wanted, edits);
    }
}

/// The start of the line after the one ending at `line_end` (where its
/// terminator starts), or `src.len()` on the last line.
pub fn next_line(src: &str, line_end: usize) -> usize {
    match src.as_bytes().get(line_end) {
        Some(b'\r') => line_end + 2,
        Some(_) => line_end + 1,
        None => src.len(),
    }
}

/// Removes blank lines that separate nothing: all but one of two or more in
/// a row, those at the start of the file, those just after a `{` that ends
/// its line and those just before a `}` that starts its line. Lines inside a
/// quoted string that spans lines are kept. Returns the new text and how
/// many lines were removed, or `None` if none.
pub fn blank_lines(doc: &Document<'_>) -> Option<(String, usize)> {
    let src = doc.src;
    let strings = multiline_strings(doc);
    // The lines of the file: (start, end of terminator), and whether blank.
    let mut lines: Vec<(usize, usize, bool)> = Vec::new();
    let mut start = bom_len(src);
    while start < src.len() {
        let end = cst::line_end(src, start);
        let next = next_line(src, end);
        let blank = src.get(start..end)?.trim().is_empty() && !in_string(&strings, start);
        lines.push((start, next, blank));
        start = next;
    }
    let line_of = |pos: usize| lines.partition_point(|&(_, next, _)| next <= pos);
    let mut remove = vec![false; lines.len()];
    // Two or more in a row, and those starting the file.
    let mut previous_blank = true;
    for (index, &(_, _, blank)) in lines.iter().enumerate() {
        if blank
            && previous_blank
            && let Some(slot) = remove.get_mut(index)
        {
            *slot = true;
        }
        previous_blank = blank;
    }
    // Next to braces.
    let mut stack = vec![&doc.root];
    while let Some(block) = stack.pop() {
        for entry in &block.entries {
            let Some(inner) = entry.value.as_block() else {
                continue;
            };
            stack.push(inner);
            let (Some(open), Some(close)) = (inner.open, inner.close) else {
                continue;
            };
            let open_line = line_of(open);
            let close_line = line_of(close);
            if open_line == close_line {
                continue;
            }
            let ends_line = lines
                .get(open_line)
                .and_then(|&(_, next, _)| src.get(open + 1..next))
                .is_some_and(|rest| rest.trim().is_empty());
            if ends_line {
                for index in open_line + 1..close_line {
                    if !lines.get(index).is_some_and(|&(_, _, blank)| blank) {
                        break;
                    }
                    if let Some(slot) = remove.get_mut(index) {
                        *slot = true;
                    }
                }
            }
            let starts_line = lines
                .get(close_line)
                .and_then(|&(start, _, _)| src.get(start..close))
                .is_some_and(|before| before.trim().is_empty());
            if starts_line {
                for index in (open_line + 1..close_line).rev() {
                    if !lines.get(index).is_some_and(|&(_, _, blank)| blank) {
                        break;
                    }
                    if let Some(slot) = remove.get_mut(index) {
                        *slot = true;
                    }
                }
            }
        }
    }
    // Blank lines ending the file are the final newline's.
    for index in (0..lines.len()).rev() {
        if !lines.get(index).is_some_and(|&(_, _, blank)| blank) {
            break;
        }
        if let Some(slot) = remove.get_mut(index) {
            *slot = false;
        }
    }
    let edits: Vec<Edit> = lines
        .iter()
        .zip(&remove)
        .filter(|&(_, &remove)| remove)
        .map(|(&(start, next, _), _)| Edit {
            replacement: String::new(),
            span: Span { end: next, start },
        })
        .collect();
    let count = edits.len();
    if count == 0 {
        return None;
    }
    Some((cst::apply_edits(src, edits)?, count))
}

/// Removes the spaces and tabs ending each line (but inside a quoted string
/// that spans lines), gives every line the file's majority line ending, and
/// ends the file with exactly one line break (an empty file stays empty),
/// as `rules` ask. Returns the new text and what changed, or `None` if
/// nothing did.
pub fn whitespace(doc: &Document<'_>, rules: WhitespaceRules) -> Option<(String, WhitespaceStats)> {
    let src = doc.src;
    let strings = multiline_strings(doc);
    let newline = newline(src);
    let mut stats = WhitespaceStats::default();
    let mut out = String::with_capacity(src.len() + 2);
    let bom = bom_len(src);
    out.push_str(src.get(..bom)?);
    let mut start = bom;
    while start < src.len() {
        let end = cst::line_end(src, start);
        let next = next_line(src, end);
        let line = src.get(start..end)?;
        // Inside a string, the line's end is text the game shows.
        let kept = if !rules.trailing || in_string(&strings, end) {
            line
        } else {
            line.trim_end_matches([' ', '\t'])
        };
        if kept.len() != line.len() {
            stats.trailing += 1;
        }
        out.push_str(kept);
        let terminator = src.get(end..next)?;
        if !rules.line_endings {
            out.push_str(terminator);
        } else if !terminator.is_empty() {
            if terminator != newline {
                stats.line_endings += 1;
            }
            out.push_str(newline);
        }
        start = next;
    }
    // Exactly one line break at the end.
    let content_end = out.trim_end_matches(['\r', '\n']).len();
    if rules.final_newline {
        if content_end > bom {
            let wanted = content_end + newline.len();
            if out.len() != wanted || !out.ends_with(newline) {
                out.truncate(content_end);
                out.push_str(newline);
                stats.final_newline = true;
            }
        } else if out.len() > bom {
            out.truncate(bom);
            stats.final_newline = true;
        }
    }
    (out != src).then_some((out, stats))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;

    fn indented(src: &str) -> String {
        let doc = cst::parse(src).unwrap();
        indent(&doc).map_or_else(|| src.to_owned(), |(text, _)| text)
    }

    fn blanks(src: &str) -> String {
        let doc = cst::parse(src).unwrap();
        blank_lines(&doc).map_or_else(|| src.to_owned(), |(text, _)| text)
    }

    fn spaces(src: &str) -> String {
        let doc = cst::parse(src).unwrap();
        whitespace(&doc, WhitespaceRules::ALL).map_or_else(|| src.to_owned(), |(text, _)| text)
    }

    #[test]
    fn indents_by_depth() {
        assert_eq!(
            indented("a = {\n  b = {\n c = d\n    }\n    # note\n}\ne = f\n"),
            "a = {\n\tb = {\n\t\tc = d\n\t}\n\t# note\n}\ne = f\n"
        );
        // A line opening two blocks counts both, and a line starting with
        // `}` sits one level out however many follow; `{` on its own line
        // sits with its key.
        assert_eq!(
            indented("if = { limit = {\na = b\n} }\nx =\n{\ny = z\n}\n"),
            "if = { limit = {\n\t\ta = b\n\t} }\nx =\n{\n\ty = z\n}\n"
        );
        // Lines inside a quoted string keep their indentation.
        assert_eq!(
            indented("a = {\nb = \"one\n   two\"\n}\n"),
            "a = {\n\tb = \"one\n   two\"\n}\n"
        );
        assert_eq!(
            indented("\u{feff}a = {\n b = c\n}\r\n"),
            "\u{feff}a = {\n\tb = c\n}\r\n"
        );
        // A run of comments moves as one, keeping its shape.
        assert_eq!(
            indented("a = {\n # banner\n##########\n  #  b = c\n\n    # alone\n}\n"),
            "a = {\n\t # banner\n\t##########\n\t  #  b = c\n\n\t# alone\n}\n"
        );
        assert_eq!(
            indented("a = {\n\t\t#x = {\n\t\t\t#y = z\n\t\t#}\n}\n"),
            "a = {\n\t#x = {\n\t\t#y = z\n\t#}\n}\n"
        );
        let src = "a = {\n\tb = c\n}\n";
        assert!(indent(&cst::parse(src).unwrap()).is_none());
    }

    #[test]
    fn removes_blank_lines_that_separate_nothing() {
        assert_eq!(
            blanks("\n\na = {\n\n\tb = c\n\n\n\td = e\n\n}\n\n\nf = g\n"),
            "a = {\n\tb = c\n\n\td = e\n}\n\nf = g\n"
        );
        // Blank lines in a string stay; so do those ending the file, which
        // are the final newline's.
        assert_eq!(blanks("a = \"x\n\n\ny\"\n\n\n"), "a = \"x\n\n\ny\"\n\n\n");
        // Not after a `{` followed by a comment, nor before `}` after an
        // entry on its line.
        assert_eq!(
            blanks("a = { # c\n\n\tb = c\n\n\td = e }\n"),
            "a = { # c\n\n\tb = c\n\n\td = e }\n"
        );
    }

    #[test]
    fn whitespace_at_line_and_file_ends() {
        assert_eq!(spaces("a = b  \t\nc = d"), "a = b\nc = d\n");
        assert_eq!(spaces("a = b\n\n\n"), "a = b\n");
        assert_eq!(
            spaces("a = b\r\nc = d\r\ne = f\n"),
            "a = b\r\nc = d\r\ne = f\r\n"
        );
        assert_eq!(spaces("a = \"x  \ny\"  \n"), "a = \"x  \ny\"\n");
        assert_eq!(spaces("\n\n"), "");
        assert_eq!(spaces(""), "");
        assert_eq!(spaces("\u{feff}a = b"), "\u{feff}a = b\n");
        let doc = cst::parse("a = b\n").unwrap();
        assert!(whitespace(&doc, WhitespaceRules::ALL).is_none());
    }

    #[test]
    fn splits_definitions_on_one_line() {
        let src = "technologies = {\n\tmy_tech = { research_cost = 1 start_year = 2000 }\n\tother = { research_cost = 1 }\n}\n";
        let doc = cst::parse(src).unwrap();
        let (text, count) = split_definitions(&doc, FileKind::Technologies).unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            text,
            "technologies = {\n\tmy_tech = {\n\t\tresearch_cost = 1\n\t\tstart_year = 2000\n\t}\n\tother = { research_cost = 1 }\n}\n"
        );
        // A technology's path is not a definition of its own.
        let src = "technologies = {\n\tt = {\n\t\tpath = { leads_to_tech = u research_cost_coeff = 1 }\n\t}\n}\n";
        assert!(split_definitions(&cst::parse(src).unwrap(), FileKind::Technologies).is_none());
    }

    #[test]
    fn separates_definitions() {
        let src = "cat = {\n\ta = {\n\t\tcost = 1\n\t}\n\tb = {\n\t\tcost = 1\n\t}\n\n\n\tc = {\n\t}\n}\n";
        let doc = cst::parse(src).unwrap();
        let (text, count) = definition_separators(&doc, FileKind::Decisions).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            text,
            "cat = {\n\ta = {\n\t\tcost = 1\n\t}\n\n\tb = {\n\t\tcost = 1\n\t}\n\n\tc = {\n\t}\n}\n"
        );
        assert!(definition_separators(&doc, FileKind::Ideas).is_none());
    }
}

#[cfg(test)]
#[expect(clippy::print_stdout, reason = "a corpus survey prints what it finds")]
mod corpus {
    use super::*;
    use rayon::prelude::*;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// The rules checked, each on its own.
    const RULES: [Rule; 5] = [
        ("split_definitions", split_definitions),
        ("definition_separators", definition_separators),
        ("indent", |doc, _| indent(doc)),
        ("blank_lines", |doc, _| blank_lines(doc)),
        ("whitespace", |doc, _| {
            whitespace(doc, WhitespaceRules::ALL).map(|(text, stats)| {
                (
                    text,
                    stats.trailing + stats.line_endings + usize::from(stats.final_newline),
                )
            })
        }),
    ];

    /// A file, per rule the count of its changes or why its output is
    /// wrong, and the kinds of definition it writes on one line.
    type FileResult = (PathBuf, Vec<Result<usize, String>>, Vec<BlockKind>);

    /// One rule of this module: its name and what it makes of a document,
    /// with a count of what it changed.
    type Rule = (
        &'static str,
        fn(&Document<'_>, FileKind) -> Option<(String, usize)>,
    );

    /// Every script file under `root`, with its kind.
    fn script_files(root: &Path) -> Vec<(PathBuf, FileKind)> {
        let mut files = Vec::new();
        for dir in ["common", "events", "history"] {
            for entry in walkdir::WalkDir::new(root.join(dir))
                .into_iter()
                .filter_map(Result::ok)
            {
                let path = entry.into_path();
                if let Some(kind) = path.strip_prefix(root).ok().and_then(schema::file_kind) {
                    files.push((path, kind));
                }
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    /// What is wrong with `rule`'s output `out` for `src`, if anything: it
    /// must parse, change only whitespace, and be a fixed point.
    fn problem(rule: &Rule, src: &str, out: &str, kind: FileKind) -> Option<String> {
        let Ok(doc) = cst::parse(out) else {
            return Some("output doesn't parse".to_owned());
        };
        let words = |text: &str| {
            text.strip_prefix(BOM)
                .unwrap_or(text)
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        if words(src) != words(out) {
            return Some("output changes more than whitespace".to_owned());
        }
        (rule.1)(&doc, kind).map(|_| "a second run changes the output".to_owned())
    }

    /// For each `;`-separated root in `HEARTY_CORPUS`, runs each rule of this
    /// module on every script file and checks that its output parses,
    /// differs from the input only in whitespace, and is a fixed point.
    /// Prints how many files and changes each rule makes, and the kinds of
    /// definition split.
    ///
    /// Run with `cargo test --release layout::corpus -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<root>;<root>;... pointing at HOI4 / mod directories"]
    fn corpus_layout_is_whitespace_only_and_idempotent() {
        let Ok(roots) = std::env::var("HEARTY_CORPUS") else {
            println!("HEARTY_CORPUS is not set; nothing to check");
            return;
        };
        let mut failures = Vec::new();
        for root in roots
            .split(';')
            .map(str::trim)
            .filter(|root| !root.is_empty())
        {
            let files = script_files(Path::new(root));
            // Per file: per rule, the count of changes or a failure; and
            // the kinds of definition written on one line.
            let results: Vec<FileResult> = files
                .par_iter()
                .filter_map(|(path, kind)| {
                    let text = std::fs::read_to_string(path).ok()?;
                    let doc = cst::parse(&text).ok()?;
                    let outcomes = RULES
                        .iter()
                        .map(|rule| match (rule.1)(&doc, *kind) {
                            None => Ok(0),
                            Some((out, count)) => {
                                problem(rule, &text, &out, *kind).map_or(Ok(count), Err)
                            }
                        })
                        .collect();
                    let mut split = Vec::new();
                    cst::visit_blocks(&doc, &mut |path, _, block| {
                        if let Some(block_kind) = schema::block_kind(*kind, path)
                            && block.entries.len() > 1
                            && block.is_single_line(&text)
                        {
                            split.push(block_kind);
                        }
                    });
                    Some((path.clone(), outcomes, split))
                })
                .collect();
            println!("{root}: {} files", results.len());
            for (index, rule) in RULES.iter().enumerate() {
                let (mut files_changed, mut changes) = (0_usize, 0_usize);
                for (path, outcomes, _) in &results {
                    match outcomes.get(index) {
                        Some(Ok(count)) => {
                            files_changed += usize::from(*count > 0);
                            changes += count;
                        }
                        Some(Err(problem)) => {
                            failures.push(format!("{}: {}: {problem}", rule.0, path.display()));
                        }
                        None => {}
                    }
                }
                println!("    {}: {files_changed} files, {changes} changes", rule.0);
            }
            let mut one_line: BTreeMap<String, usize> = BTreeMap::new();
            for (_, _, kinds) in &results {
                for kind in kinds {
                    *one_line.entry(format!("{kind:?}")).or_default() += 1;
                }
            }
            println!("    definitions on one line with 2+ fields: {one_line:?}");
        }
        for failure in failures.iter().take(30) {
            println!("FAILURE {failure}");
        }
        assert!(
            failures.is_empty(),
            "{} failures; see the report above",
            failures.len()
        );
    }
}
