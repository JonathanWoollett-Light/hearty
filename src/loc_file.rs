//! The mod's localisation files, `localisation/**/*l_<language>.yml`, as
//! lines of text: the layout `--format` gives them, and the mistakes the lint
//! finds in them.
//!
//! A localisation file starts with a byte order mark and a header naming its
//! language, `l_english:`, and then defines a key on each line as
//! ` key:0 "value"`: the key, a colon, an optional version number and the
//! value in double quotes, which runs to the last quote of the line, so a
//! value may hold quotes of its own. Lines may also be blank or comments
//! (`#`), and a comment may follow a value.
//!
//! The formatter gives the file one byte order mark, writes the header
//! without indentation, indents every later line by one space and puts one
//! space between `key:0` and the value; as for scripts, it also removes
//! trailing spaces, gives every line the file's majority line ending and
//! ends the file with one line break. A line that is not a key and a value
//! of its own (a value missing its closing quote, say) is left as it is,
//! for the lint reports it.

use crate::cst::Span;
use crate::files::ScriptFile;
use crate::index::{FileIndex, Kind as IndexKind};
use crate::layout;
use crate::lint::{Finding, Lint};
use crate::pipeline::{Outcome, Settings, WriteFailure};
use crate::report::{Change, Changes, FileChange};
use crate::rules::{Rule, Skip};
use std::path::Path;

/// The byte order mark the game needs at the start of a localisation file.
const BOM: char = '\u{feff}';

/// Words that are always typos when written twice in a row: `the the`.
pub const DOUBLED: &[&str] = &["a", "an", "and", "of", "our", "the", "their"];

/// Misspellings of English words, with the word, sorted for binary search.
/// Only words that are misspelt in every sense are here: none is a word in
/// English or in the other languages whose names turn up in English text
/// (`agression` is French, `comunist` Romanian), nor a spelling some
/// dictionaries accept (`acknowledgement`, `publically`).
pub const MISSPELLINGS: &[(&str, &str)] = &[
    ("accomodate", "accommodate"),
    ("accomodation", "accommodation"),
    ("acheive", "achieve"),
    ("acheived", "achieved"),
    ("acheivement", "achievement"),
    ("alot", "a lot"),
    ("ammount", "amount"),
    ("apparantly", "apparently"),
    ("arguement", "argument"),
    ("artilery", "artillery"),
    ("assasinate", "assassinate"),
    ("assasinated", "assassinated"),
    ("assasination", "assassination"),
    ("beacuse", "because"),
    ("becuase", "because"),
    ("begining", "beginning"),
    ("beleive", "believe"),
    ("beleived", "believed"),
    ("benificial", "beneficial"),
    ("beuracracy", "bureaucracy"),
    ("buisness", "business"),
    ("bureacracy", "bureaucracy"),
    ("catagory", "category"),
    ("cemetary", "cemetery"),
    ("collegue", "colleague"),
    ("comittee", "committee"),
    ("comming", "coming"),
    ("commitee", "committee"),
    ("concensus", "consensus"),
    ("concious", "conscious"),
    ("critisism", "criticism"),
    ("definately", "definitely"),
    ("dissapear", "disappear"),
    ("dissapoint", "disappoint"),
    ("econimic", "economic"),
    ("economicaly", "economically"),
    ("embarass", "embarrass"),
    ("enemey", "enemy"),
    ("ennemy", "enemy"),
    ("enviroment", "environment"),
    ("excercise", "exercise"),
    ("existance", "existence"),
    ("explaination", "explanation"),
    ("facist", "fascist"),
    ("facists", "fascists"),
    ("foriegn", "foreign"),
    ("fourty", "forty"),
    ("freind", "friend"),
    ("garantee", "guarantee"),
    ("gaurd", "guard"),
    ("goverment", "government"),
    ("govermental", "governmental"),
    ("goverments", "governments"),
    ("greatful", "grateful"),
    ("harrass", "harass"),
    ("heirarchy", "hierarchy"),
    ("immediatly", "immediately"),
    ("knowlege", "knowledge"),
    ("maintainance", "maintenance"),
    ("maintenence", "maintenance"),
    ("millitary", "military"),
    ("miltary", "military"),
    ("neccesary", "necessary"),
    ("neccessary", "necessary"),
    ("noticable", "noticeable"),
    ("occassion", "occasion"),
    ("occurance", "occurrence"),
    ("occured", "occurred"),
    ("occurence", "occurrence"),
    ("occuring", "occurring"),
    ("parliment", "parliament"),
    ("peice", "piece"),
    ("persue", "pursue"),
    ("politcal", "political"),
    ("poltical", "political"),
    ("posession", "possession"),
    ("priviledge", "privilege"),
    ("propoganda", "propaganda"),
    ("reccomend", "recommend"),
    ("recieve", "receive"),
    ("recieved", "received"),
    ("recieving", "receiving"),
    ("recomend", "recommend"),
    ("refered", "referred"),
    ("relevent", "relevant"),
    ("religous", "religious"),
    ("resistence", "resistance"),
    ("seperate", "separate"),
    ("seperated", "separated"),
    ("seperately", "separately"),
    ("seperation", "separation"),
    ("sieze", "seize"),
    ("siezed", "seized"),
    ("similiar", "similar"),
    ("soveriegn", "sovereign"),
    ("soverign", "sovereign"),
    ("speach", "speech"),
    ("strenght", "strength"),
    ("succesful", "successful"),
    ("succesfull", "successful"),
    ("succesfully", "successfully"),
    ("successfull", "successful"),
    ("supress", "suppress"),
    ("supressed", "suppressed"),
    ("tendancy", "tendency"),
    ("teritory", "territory"),
    ("thier", "their"),
    ("threshhold", "threshold"),
    ("tommorow", "tomorrow"),
    ("truely", "truly"),
    ("unforseen", "unforeseen"),
    ("untill", "until"),
    ("wierd", "weird"),
    ("writting", "writing"),
];

/// Whole values that only stand in for text not yet written, compared
/// ASCII case-insensitively.
pub const PLACEHOLDERS: &[&str] = &["FIXME", "PLACEHOLDER", "TBD", "TODO", "WIP"];

/// The colours of the base game's `textcolors` in `interface/core.gfx`.
pub const VANILLA_COLOURS: &str = "0123456789BCGHLORTWYbgt";

/// The colour codes (`§Y`) the game knows: the keys of every `textcolors`
/// block in the `interface/*.gfx` files of the game and the mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colours {
    /// The ASCII keys, a bit for each.
    ascii: u128,
    /// Whether a key outside ASCII is defined. Such codes are then never
    /// reported, rather than kept in a set that would make the type no
    /// longer `Copy`.
    other: bool,
}

impl Colours {
    /// The base game's colours, [`VANILLA_COLOURS`].
    pub const VANILLA: Self = {
        let mut ascii = 0_u128;
        let mut rest = VANILLA_COLOURS.as_bytes();
        while let [first, tail @ ..] = rest {
            ascii |= 1_u128 << *first;
            rest = tail;
        }
        Self {
            ascii,
            other: false,
        }
    };

    /// Adds the colour `key`.
    fn add(&mut self, key: char) {
        if key.is_ascii() {
            self.ascii |= 1_u128 << u32::from(key);
        } else {
            self.other = true;
        }
    }

    /// Whether `key` is a colour.
    fn has(self, key: char) -> bool {
        if key.is_ascii() {
            self.ascii & (1_u128 << u32::from(key)) != 0
        } else {
            self.other
        }
    }
}

impl Default for Colours {
    /// The base game's colours.
    fn default() -> Self {
        Self::VANILLA
    }
}

/// What [`lint`] collects from a file besides its findings.
#[derive(Debug, Default)]
struct Collected<'src> {
    /// The localisation commands of its values (see [`commands`]).
    commands: Vec<(IndexKind, &'src str, Span)>,
    /// The keys it defines with a quoted value, and where.
    keys: Vec<(&'src str, Span)>,
    /// Its values, between their quotes.
    values: Vec<&'src str>,
}

/// What [`lint_file`] found in a localisation file.
#[derive(Debug, Default)]
pub struct Linted {
    pub findings: Vec<Finding>,
    /// The localisation commands it uses (see [`commands`]).
    pub index: FileIndex,
    /// The keys it defines, and where.
    pub keys: Vec<(Box<str>, Span)>,
    /// The keys its values nest (see [`crate::unused::value_references`]).
    pub words: crate::unused::Words,
}

/// A line of a localisation file, without its terminator.
#[derive(Debug, Clone, Copy)]
struct Line<'src> {
    /// The length of its indentation, the spaces and tabs it starts with.
    indent: usize,
    kind: Kind,
    /// Where it starts in the file.
    start: usize,
    text: &'src str,
}

impl Line<'_> {
    /// The line without its indentation or trailing spaces.
    fn content(&self) -> &str {
        self.text
            .get(self.indent..)
            .unwrap_or_default()
            .trim_end_matches([' ', '\t'])
    }

    /// The span of the line's content.
    fn content_span(&self) -> Span {
        self.span(self.indent, self.indent + self.content().len())
    }

    /// The span of `start..end` of the line in the file.
    const fn span(&self, start: usize, end: usize) -> Span {
        Span {
            end: self.start + end,
            start: self.start + start,
        }
    }
}

/// What a line holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Blank,
    Comment,
    /// `key:0 "value"`, or something like it.
    Entry(Entry),
    /// Text that is not a key with a colon after it.
    Other,
}

/// A key and what follows its colon. Offsets are within the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    /// The end of the colon and the version number after it.
    head_end: usize,
    /// The end of the key: the colon's offset.
    key_end: usize,
    /// The start of what follows the spaces after the version.
    rest: usize,
    value: Value,
}

/// What follows a key's colon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Value {
    /// Nothing but, maybe, a comment.
    Missing,
    /// A quoted value whose closing quote is the line's last. `end` is the
    /// offset after it.
    Quoted { end: usize },
    /// An opening quote and no closing one.
    Unclosed,
    /// Text not in double quotes.
    Unquoted,
}

impl Entry {
    /// Whether the line is a key and its value, with at most a comment
    /// after.
    fn is_sound(&self, line: &Line<'_>) -> bool {
        match self.value {
            Value::Quoted { end } => after_value(line.text, end).is_none(),
            Value::Missing | Value::Unclosed | Value::Unquoted => false,
        }
    }
}

/// The text after a value ending at `end` in `line` that is neither spaces
/// nor a comment, as its offset and the text (trailing spaces trimmed).
fn after_value(line: &str, end: usize) -> Option<(usize, &str)> {
    let after = line.get(end..)?;
    let text = after.trim_start_matches([' ', '\t']);
    let start = end + after.len() - text.len();
    let text = text.trim_end_matches([' ', '\t']);
    (!text.is_empty() && !text.starts_with('#')).then_some((start, text))
}

/// Parses `text`, a line starting at `start` in the file.
fn parse_line(text: &str, start: usize) -> Line<'_> {
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    let content = text.get(indent..).unwrap_or_default();
    let kind = if content.trim_end_matches([' ', '\t']).is_empty() {
        Kind::Blank
    } else if content.starts_with('#') {
        Kind::Comment
    } else {
        parse_entry(text, indent).map_or(Kind::Other, Kind::Entry)
    };
    Line {
        indent,
        kind,
        start,
        text,
    }
}

/// The key and value of `line`, whose content starts at `indent`, if it
/// starts with a key and a colon.
fn parse_entry(line: &str, indent: usize) -> Option<Entry> {
    let content = line.get(indent..)?;
    let ends_key = |c: char| c.is_whitespace() || matches!(c, ':' | '"' | '#');
    // Keys are almost always ASCII, so bytes are searched first; past a
    // byte outside ASCII, characters are (a key may start with a
    // non-breaking space, which ends it).
    let ascii = content
        .bytes()
        .position(|byte| !byte.is_ascii() || ends_key(char::from(byte)))
        .unwrap_or(content.len());
    let key_len = if content
        .as_bytes()
        .get(ascii)
        .is_some_and(|byte| !byte.is_ascii())
    {
        content
            .get(ascii..)?
            .find(ends_key)
            .map_or(content.len(), |end| ascii + end)
    } else {
        ascii
    };
    if key_len == 0 || !content.get(key_len..)?.starts_with(':') {
        return None;
    }
    let key_end = indent + key_len;
    let version = line
        .get(key_end + 1..)?
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let head_end = key_end + 1 + version;
    let after_head = line.get(head_end..)?;
    let rest = head_end + after_head.len() - after_head.trim_start_matches([' ', '\t']).len();
    let tail = line.get(rest..)?.trim_end_matches([' ', '\t']);
    let value = if tail.is_empty() || tail.starts_with('#') {
        Value::Missing
    } else if let Some(quoted) = tail.strip_prefix('"') {
        quoted
            .rfind('"')
            .map_or(Value::Unclosed, |last| Value::Quoted {
                end: rest + 1 + last + 1,
            })
    } else {
        Value::Unquoted
    };
    Some(Entry {
        head_end,
        key_end,
        rest,
        value,
    })
}

/// The lines of `text`, a whole file: each with the start of the next.
fn lines(text: &str) -> impl Iterator<Item = (Line<'_>, usize)> {
    let mut start = 0;
    std::iter::from_fn(move || {
        (start < text.len()).then(|| {
            let end = crate::cst::line_end(text, start);
            let next = layout::next_line(text, end);
            let line = parse_line(text.get(start..end).unwrap_or_default(), start);
            start = next;
            (line, next)
        })
    })
}

/// Formats `text`, a localisation file (see the module docs), but for the
/// rules `skip` turns off. Returns the new text and what changed, or `None`
/// if it is formatted already. An empty file stays empty.
pub fn format(text: &str, skip: Skip) -> Option<(String, Changes)> {
    let body = text.trim_start_matches(BOM);
    if body.is_empty() {
        return None;
    }
    let mut changes = Changes::default();
    let mut out = String::with_capacity(text.len() + 16);
    if skip.rule(Rule::ByteOrderMark) {
        out.push_str(text.get(..text.len() - body.len()).unwrap_or_default());
    } else {
        if text.len() - body.len() != BOM.len_utf8() {
            changes.add(Change::ByteOrderMark, 1);
        }
        out.push(BOM);
    }
    let bom = out.len();
    let newline = layout::newline(body);
    let (mut laid_out, mut trailing, mut endings) = (0, 0, 0);
    let mut header_seen = false;
    for (line, next) in lines(body) {
        let content = line.content();
        let untrimmed = line.text.trim_end_matches([' ', '\t']);
        // Written into `out` straight away, rather than allocated line by
        // line: the largest mods have millions of lines.
        let written_from = out.len();
        let laid = match line.kind {
            Kind::Blank => true,
            Kind::Comment => {
                if header_seen {
                    out.push(' ');
                }
                out.push_str(content);
                true
            }
            Kind::Entry(entry) if !header_seen => {
                header_seen = true;
                // The header keeps its spacing, and what stands in for it
                // is left alone.
                let header = matches!(entry.value, Value::Missing);
                out.push_str(if header { content } else { line.text });
                header
            }
            Kind::Entry(entry) if entry.is_sound(&line) => {
                let head = line.text.get(line.indent..entry.head_end);
                let rest = line.text.get(entry.rest..);
                if let (Some(head), Some(rest)) = (head, rest) {
                    out.push(' ');
                    out.push_str(head);
                    out.push(' ');
                    out.push_str(rest.trim_end_matches([' ', '\t']));
                    true
                } else {
                    out.push_str(line.text);
                    false
                }
            }
            Kind::Entry(_) | Kind::Other => {
                header_seen = true;
                out.push_str(line.text);
                false
            }
        };
        if laid {
            if skip.rule(Rule::LocLayout) {
                out.truncate(written_from);
                out.push_str(untrimmed);
            }
            // A line only trimmed is counted as trimmed, not laid out.
            if out.get(written_from..) != Some(untrimmed) {
                laid_out += 1;
            }
            if untrimmed.len() < line.text.len() {
                if skip.rule(Rule::TrailingWhitespace) {
                    out.push_str(line.text.get(untrimmed.len()..).unwrap_or_default());
                } else {
                    trailing += 1;
                }
            }
        }
        let terminator = body
            .get(line.start + line.text.len()..next)
            .unwrap_or_default();
        if skip.rule(Rule::LineEndings) {
            out.push_str(terminator);
        } else if !terminator.is_empty() {
            if terminator != newline {
                endings += 1;
            }
            out.push_str(newline);
        }
    }
    // Exactly one line break at the end, or none after nothing but blank
    // lines.
    let content_end = out.trim_end_matches(['\r', '\n']).len();
    let has_content = content_end > bom;
    let wanted = content_end + if has_content { newline.len() } else { 0 };
    if !skip.rule(Rule::FinalNewline)
        && (out.len() != wanted || (has_content && !out.ends_with(newline)))
    {
        out.truncate(content_end);
        if has_content {
            out.push_str(newline);
        }
        changes.add(Change::FinalNewline, 1);
    }
    changes.add(Change::LocalisationLaidOut, laid_out);
    changes.add(Change::TrailingWhitespace, trailing);
    changes.add(Change::LineEndingsFixed, endings);
    (out != text).then_some((out, changes))
}

/// The findings of the localisation lints in `text`, a file of `language`
/// (as file names write it: `english`), in source order. `colours` are the
/// colour codes the game knows. The localisation commands of the file's
/// values (see [`commands`]), its keys and its values are collected into
/// `found`, if given, in the same pass.
fn lint<'src>(
    text: &'src str,
    language: &str,
    colours: Colours,
    mut found: Option<&mut Collected<'src>>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let bom = text.len() - text.trim_start_matches(BOM).len();
    let mut header_seen = false;
    for (mut line, _) in lines(text.get(bom..).unwrap_or_default()) {
        line.start += bom;
        match line.kind {
            Kind::Blank | Kind::Comment => {}
            _ if !header_seen => {
                header_seen = true;
                check_header(&line, language, &mut findings);
            }
            Kind::Other => findings.push(
                Finding::new(
                    Lint::LocLine,
                    line.content_span(),
                    "this line isn't a key and a value, so the game skips it".to_owned(),
                )
                .help("write it as ` key:0 \"value\"`, or make it a comment with `#`"),
            ),
            Kind::Entry(entry) => {
                check_entry(&line, entry, &mut findings);
                if let Value::Quoted { end } = entry.value {
                    let value_start = entry.rest + 1;
                    if let Some(value) = line.text.get(value_start..end - 1) {
                        let at = line.start + value_start;
                        check_value(value, at, colours, &mut findings);
                        if let Some(found) = found.as_deref_mut() {
                            commands(value, at, &mut found.commands);
                            if let Some(key) = line.text.get(line.indent..entry.key_end) {
                                found
                                    .keys
                                    .push((key, line.span(line.indent, entry.key_end)));
                            }
                            found.values.push(value);
                        }
                        if language == "english" {
                            check_spelling(value, at, &mut findings);
                        }
                    }
                }
            }
        }
    }
    findings.sort_by_key(|finding| (finding.span.start, finding.span.end, finding.lint));
    findings
}

/// Reports `line`, the file's first line that is neither blank nor a
/// comment, unless it is the header of `language`.
fn check_header(line: &Line<'_>, language: &str, findings: &mut Vec<Finding>) {
    let wanted = format!("l_{language}");
    let header = match line.kind {
        Kind::Entry(
            entry @ Entry {
                value: Value::Missing,
                ..
            },
        ) => line.text.get(line.indent..entry.key_end),
        Kind::Blank | Kind::Comment | Kind::Entry(_) | Kind::Other => None,
    };
    match header {
        Some(header) if header == wanted => {}
        Some(header) if header.starts_with("l_") => findings.push(
            Finding::new(
                Lint::LocHeader,
                line.span(line.indent, line.indent + header.len()),
                format!("the header is `{header}:`, but the file's name says it holds {language}"),
            )
            .help(format!(
                "make the header `{wanted}:`, or rename the file to end in `{header}.yml`"
            )),
        ),
        Some(_) | None => findings.push(
            Finding::new(
                Lint::LocHeader,
                line.content_span(),
                format!("the file doesn't start with the header `{wanted}:`"),
            )
            .help(format!(
                "put `{wanted}:` on a line of its own before the first key"
            )),
        ),
    }
}

/// Reports `entry`, of `line`, unless it is a key and a quoted value.
fn check_entry(line: &Line<'_>, entry: Entry, findings: &mut Vec<Finding>) {
    let key = line
        .text
        .get(line.indent..entry.key_end)
        .unwrap_or_default();
    let rest_end = line.indent + line.content().len();
    let finding = match entry.value {
        Value::Quoted { end } => {
            let Some((start, after)) = after_value(line.text, end) else {
                return;
            };
            Finding::new(
                Lint::LocLine,
                line.span(start, start + after.len()),
                format!("this text follows the closing quote of `{key}`, so the game drops it"),
            )
            .help(
                "a value runs to the last `\"` of its line: move the text inside the quotes, or \
                 make it a comment with `#`",
            )
        }
        Value::Missing => Finding::new(
            Lint::LocLine,
            line.span(line.indent, entry.head_end),
            format!("`{key}` has no value"),
        )
        .help("give it a value in double quotes, or remove the line"),
        Value::Unclosed => Finding::new(
            Lint::LocLine,
            line.span(entry.rest, rest_end),
            format!("the value of `{key}` has no closing quote"),
        )
        .help("end it with `\"` on the same line: a value can't span lines"),
        Value::Unquoted => Finding::new(
            Lint::LocLine,
            line.span(entry.rest, rest_end),
            format!("the value of `{key}` isn't in double quotes"),
        )
        .help("put the value in double quotes"),
    };
    findings.push(finding);
}

/// Reports the colour codes, brackets and placeholder text of `value`, the
/// text between a value's quotes, starting at `at` in the file.
fn check_value(value: &str, at: usize, colours: Colours, findings: &mut Vec<Finding>) {
    let span = |start: usize, len: usize| Span {
        end: at + start + len,
        start: at + start,
    };
    let c = '§';
    // Where the next `§` may be: past the code of the last.
    let mut from = 0;
    // A value of a lone `§` shows nothing: the base game blanks the
    // English ordinals of its Spanish dates so.
    while value != "§"
        && let Some(found) = value.get(from..).and_then(|rest| rest.find(c))
    {
        let offset = from + found;
        let after = offset + c.len_utf8();
        let next = value.get(after..).and_then(|rest| rest.chars().next());
        from = after + next.map_or(0, char::len_utf8);
        match next.map(|code| (offset, code)) {
            // `§§` is a `§` shown as it is; `§[...]` a colour a command
            // gives.
            Some((_, '!' | '[' | '§')) => {}
            Some((_, code)) if colours.has(code) => {}
            Some((_, code)) if !code.is_whitespace() => findings.push(
                Finding::new(
                    Lint::LocColourCode,
                    span(offset, c.len_utf8() + code.len_utf8()),
                    format!("`§{code}` isn't a colour the game or the mod defines"),
                )
                .help(
                    "use a key of a `textcolors` block in `interface/*.gfx`, or `§!` to end a \
                     colour",
                ),
            ),
            Some(_) | None => findings.push(
                Finding::new(
                    Lint::LocColourCode,
                    span(offset, c.len_utf8()),
                    "this `§` has no colour after it".to_owned(),
                )
                .help("put a colour's key after the `§`, or `§!` to end a colour"),
            ),
        }
    }
    let mut open: Vec<usize> = Vec::new();
    // Most values hold no bracket: two fast searches rule them out.
    let first = [value.find('['), value.find(']')]
        .into_iter()
        .flatten()
        .min();
    for (offset, byte) in value.bytes().enumerate().skip(first.unwrap_or(value.len())) {
        match byte {
            b'[' => open.push(offset),
            b']' if open.pop().is_none() => findings.push(
                Finding::new(
                    Lint::LocBracket,
                    span(offset, 1),
                    "this `]` closes no `[`".to_owned(),
                )
                .help("add the `[` it closes, or remove it"),
            ),
            _ => {}
        }
    }
    for offset in open {
        findings.push(
            Finding::new(
                Lint::LocBracket,
                span(offset, 1),
                "this `[` is never closed, so the game shows the text after it as is".to_owned(),
            )
            .help("close it with `]`"),
        );
    }
    let trimmed = value.trim();
    if PLACEHOLDERS
        .iter()
        .any(|placeholder| trimmed.eq_ignore_ascii_case(placeholder))
    {
        let start = value.len() - value.trim_start().len();
        findings.push(
            Finding::new(
                Lint::LocPlaceholder,
                span(start, trimmed.len()),
                format!("`{trimmed}` stands in for text not yet written"),
            )
            .help("write the text players should see"),
        );
    }
}

/// Reports the misspelt and doubled words of `value`, the text between an
/// English value's quotes, starting at `at` in the file.
fn check_spelling(value: &str, at: usize, findings: &mut Vec<Finding>) {
    let words = words(value);
    for &(offset, word) in &words {
        let bare = word.trim_matches('\'');
        let bare = bare.strip_suffix("'s").unwrap_or(bare);
        // No misspelling is shorter or longer, and most words are not
        // ASCII-only or are, so they are ruled out before the search.
        if !(4..=12).contains(&bare.len()) || !bare.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            continue;
        }
        let Ok(index) = MISSPELLINGS.binary_search_by(|&(wrong, _)| {
            wrong
                .bytes()
                .cmp(bare.bytes().map(|byte| byte.to_ascii_lowercase()))
        }) else {
            continue;
        };
        let Some(&(_, right)) = MISSPELLINGS.get(index) else {
            continue;
        };
        let start = at + offset + (word.len() - word.trim_start_matches('\'').len());
        findings.push(
            Finding::new(
                Lint::LocSpelling,
                Span {
                    end: start + bare.len(),
                    start,
                },
                format!("`{bare}` is misspelt"),
            )
            .help(format!("write `{}`", same_case(bare, right))),
        );
    }
    for pair in words.windows(2) {
        let [(first_at, first), (second_at, second)] = pair else {
            continue;
        };
        let between = value.get(first_at + first.len()..*second_at);
        let doubled = between == Some(" ")
            && DOUBLED.contains(second)
            && (first == second || same_case(second, second) == *first);
        if doubled {
            findings.push(
                Finding::new(
                    Lint::LocSpelling,
                    Span {
                        end: at + second_at + second.len(),
                        start: at + first_at,
                    },
                    format!("`{second}` is written twice"),
                )
                .help("remove one"),
            );
        }
    }
}

/// `word` written in the case of `like`: all capitals, a capital first, or
/// as it is.
fn same_case(like: &str, word: &str) -> String {
    let mut chars = like.chars();
    let first_upper = chars.next().is_some_and(|c| c.is_ascii_uppercase());
    if first_upper && like.len() > 1 && chars.all(|c| c.is_ascii_uppercase()) {
        word.to_ascii_uppercase()
    } else if first_upper || like == word {
        // A lowercase `like` equal to `word` asks for the capitalised form,
        // to compare `The` with `the`.
        let mut out = String::with_capacity(word.len());
        let mut rest = word.chars();
        out.extend(rest.next().map(|c| c.to_ascii_uppercase()));
        out.extend(rest);
        out
    } else {
        word.to_owned()
    }
}

/// The words of `value`, the text of a localisation value, each with its
/// offset: runs of letters, digits, `_` and `'` outside its markup, the
/// `[...]` commands, `$...$` keys, `£icon£` icons, `§x` colour codes and
/// `\x` escapes.
fn words(value: &str) -> Vec<(usize, &str)> {
    /// Ends the word of `value` started at `word`, if any, at `end`.
    fn end_word<'value>(
        value: &'value str,
        word: &mut Option<usize>,
        out: &mut Vec<(usize, &'value str)>,
        end: usize,
    ) {
        if let Some(start) = word.take()
            && let Some(text) = value.get(start..end)
        {
            out.push((start, text));
        }
    }
    let mut out = Vec::new();
    let mut word: Option<usize> = None;
    let mut chars = value.char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        if c.is_alphanumeric() || c == '_' || c == '\'' {
            word.get_or_insert(offset);
            continue;
        }
        end_word(value, &mut word, &mut out, offset);
        match c {
            '§' | '\\' => {
                chars.next();
            }
            '[' | '$' => {
                let close = if c == '[' { ']' } else { '$' };
                while chars.next_if(|&(_, next)| next != close).is_some() {}
                chars.next();
            }
            '£' => {
                while chars
                    .next_if(|&(_, next)| next.is_alphanumeric() || next == '_')
                    .is_some()
                {}
                chars.next_if(|&(_, next)| next == '£');
            }
            _ => {}
        }
    }
    end_word(value, &mut word, &mut out, value.len());
    out
}

/// The colours the game knows given `roots`, the game's folder and the
/// mod's: the base game's and the keys of each `textcolors` block in their
/// `interface/**/*.gfx` files.
pub fn colours(roots: &[&Path], span: &tracing::Span) -> Colours {
    let mut colours = Colours::default();
    for root in roots {
        for found in crate::files::walk(&root.join("interface"), span) {
            let is_gfx = found
                .path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gfx"));
            let Some(bytes) = is_gfx.then(|| std::fs::read(&found.path).ok()).flatten() else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            if !text.contains("textcolors") {
                continue;
            }
            let Ok(doc) = crate::cst::parse(&text) else {
                continue;
            };
            crate::cst::visit_blocks(&doc, &mut |path, _, block| {
                if path
                    .last()
                    .is_some_and(|key| key.eq_ignore_ascii_case("textcolors"))
                {
                    for entry in &block.entries {
                        let mut key = entry.key_str(doc.src).unwrap_or_default().chars();
                        if let (Some(colour), None) = (key.next(), key.next()) {
                            colours.add(colour);
                        }
                    }
                }
            });
        }
    }
    colours
}

/// Collects the localisation commands of `value`, the text between a
/// value's quotes, starting at `at` in the file: the name each `[...]`
/// ends with, `GetName` of `[ROOT.GetName|Y]`. Left out: variables
/// (`[?x]`), what a scripted effect's parameter (`$x$`) or a tag's `@`
/// builds, and a plain word, all lowercase or uppercase or capitalised
/// (`[TODO]`, `[unbound]`, `[Redacted]`), which reads as text meant to be
/// shown, whatever the game makes of it. A name with a scope before it,
/// an underscore or a capital within it is taken for a command.
fn commands<'src>(value: &'src str, at: usize, found: &mut Vec<(IndexKind, &'src str, Span)>) {
    let mut from = 0;
    while let Some(open) = value.get(from..).and_then(|rest| rest.find('[')) {
        let start = from + open + 1;
        let Some(rest) = value.get(start..) else {
            return;
        };
        let Some(close) = rest.find([']', '[']) else {
            return;
        };
        from = start + close;
        if !rest.get(close..).is_some_and(|rest| rest.starts_with(']')) {
            continue;
        }
        let command = rest.get(..close).unwrap_or_default();
        let command = command.split('|').next().unwrap_or_default();
        if command.starts_with(['?', '!']) || command.contains(['$', '@']) {
            continue;
        }
        let (scoped, name) = command
            .rsplit_once('.')
            .map_or((false, command), |(_, name)| (true, name));
        let is_name = name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        let camel = name
            .as_bytes()
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a.is_ascii_lowercase() && b.is_ascii_uppercase()));
        if is_name && (scoped || camel || name.contains('_')) {
            let offset = start + command.len() - name.len();
            found.push((
                IndexKind::LocCommand,
                name,
                Span {
                    end: at + offset + name.len(),
                    start: at + offset,
                },
            ));
        }
    }
}

/// The lints of `text`, a localisation file of `language` (see [`lint`]),
/// the localisation commands it uses (see [`commands`]), and, if `usage`,
/// the keys it defines and nests (see [`crate::unused`]).
pub fn lint_file(text: &str, language: &str, colours: Colours, usage: bool) -> Linted {
    let mut found = Collected::default();
    let findings = lint(text, language, colours, Some(&mut found));
    let index = FileIndex {
        uses: crate::index::uses(found.commands),
        ..FileIndex::default()
    };
    if !usage {
        return Linted {
            findings,
            index,
            ..Linted::default()
        };
    }
    Linted {
        findings,
        index,
        keys: found
            .keys
            .into_iter()
            .map(|(key, span)| (key.into(), span))
            .collect(),
        words: crate::unused::value_references(found.values),
    }
}

/// Formats and lints `file`, a localisation file, as `settings` ask; see
/// [`crate::pipeline::process`]. Nothing here is fixed by `--fix`.
pub fn process(file: &ScriptFile, settings: Settings) -> Outcome {
    let mut outcome = Outcome::default();
    let Ok(mut text) = tracing::info_span!("read").in_scope(|| std::fs::read_to_string(&file.path))
    else {
        // Unreadable, or not UTF-8: left alone.
        return outcome;
    };
    let format_span = || tracing::info_span!("localisation format");
    if settings.format
        && let Some((formatted, changes)) = format_span().in_scope(|| format(&text, settings.skip))
    {
        outcome.formatted = Some(FileChange::new(
            file.relative.clone(),
            &text,
            &formatted,
            changes,
        ));
        match tracing::info_span!("write").in_scope(|| std::fs::write(&file.path, &formatted)) {
            Ok(()) => text = formatted,
            Err(error) => {
                outcome.write_failure = Some(WriteFailure {
                    error,
                    fixed: false,
                    formatted: outcome.formatted.take().is_some(),
                });
            }
        }
    }
    if settings.check
        && let Some((formatted, changes)) = format_span().in_scope(|| format(&text, settings.skip))
    {
        outcome.would_format = Some(FileChange::new(
            file.relative.clone(),
            &text,
            &formatted,
            changes,
        ));
    }
    if settings.lint {
        let language = file
            .relative
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(crate::localisation::language)
            .unwrap_or_default();
        let linted = tracing::info_span!("localisation lints")
            .in_scope(|| lint_file(&text, language, settings.colours, settings.usage));
        outcome.lints = linted.findings;
        outcome
            .lints
            .retain(|finding| !settings.skip.lint(finding.lint));
        outcome.index = linted.index;
        outcome.loc_keys = linted.keys;
        outcome.words = linted.words;
    }
    outcome
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::{Colours, DOUBLED, MISSPELLINGS, PLACEHOLDERS, format, lint_file, words};
    use crate::lint::Finding;
    use crate::report::Change;
    use crate::rules::Skip;

    /// `text` formatted, or as it is.
    fn formatted(text: &str) -> String {
        format(text, Skip::default()).map_or_else(|| text.to_owned(), |(text, _)| text)
    }

    /// The findings of the lints of `text`, a file of `language`.
    fn lint(text: &str, language: &str, colours: Colours) -> Vec<Finding> {
        super::lint(text, language, colours, None)
    }

    /// The messages of the lints of `text`, an English file, with the text
    /// each points at.
    fn messages(text: &str) -> Vec<(String, String)> {
        lint(text, "english", Colours::default())
            .into_iter()
            .map(|finding| {
                let at = text.get(finding.span.start..finding.span.end).unwrap();
                (finding.message, at.to_owned())
            })
            .collect()
    }

    #[test]
    fn commands_are_collected() {
        let text = "\u{feff}l_english:\n \
                    a:0 \"[ROOT.GetName] and [GER.Capital.GetName|Y] of [GetDateText]\"\n \
                    b:0 \"[?my_var] [$KEY$.GetName] [TODO] [unbound] [Redacted] [my_scripted_loc]\"\n \
                    c:0 \"[GetCrisisName] [195.getnamedef] [not a command] [ROOT.GetNmae\"\n \
                    # d:0 \"[ROOT.InComment]\"\n";
        let found = lint_file(text, "english", Colours::default(), false).index;
        let mut names: Vec<&str> = Vec::new();
        for used in &found.uses {
            for span in &used.spans {
                // Each place is the name itself.
                assert_eq!(text.get(span.start..span.end), Some(&*used.name));
                names.push(&used.name);
            }
        }
        // Sorted by name, then place; a plain word, a variable and what
        // `$KEY$` builds aren't commands to look up, nor is an unclosed
        // bracket's text.
        assert_eq!(
            names,
            [
                "GetCrisisName",
                "GetDateText",
                "GetName",
                "GetName",
                "getnamedef",
                "my_scripted_loc",
            ]
        );
    }

    #[test]
    fn lists_are_sorted() {
        // `check_spelling` looks up only words of these lengths.
        assert!(
            MISSPELLINGS
                .iter()
                .all(|(wrong, _)| (4..=12).contains(&wrong.len()))
        );
        assert!(MISSPELLINGS.is_sorted_by_key(|&(wrong, _)| wrong));
        assert!(DOUBLED.is_sorted());
        assert!(PLACEHOLDERS.is_sorted());
    }

    #[test]
    fn lays_out_lines() {
        let text = "l_english:\n# top\n\tkey:0 \"A\"  \n    other:\"B\" # note\n\n  ##x\n";
        assert_eq!(
            formatted(text),
            "\u{feff}l_english:\n # top\n key:0 \"A\"\n other: \"B\" # note\n\n ##x\n"
        );
        let (_, changes) = format(text, Skip::default()).unwrap();
        let changes: Vec<(Change, usize)> = changes.iter().collect();
        assert_eq!(
            changes,
            [
                (Change::ByteOrderMark, 1),
                (Change::LocalisationLaidOut, 4),
                (Change::TrailingWhitespace, 1),
            ]
        );
    }

    #[test]
    fn leaves_formatted_and_broken_lines() {
        let text = "\u{feff}# about\nl_english:\n key:0 \"A \"quoted\" B\"\n";
        assert_eq!(format(text, Skip::default()), None);
        // A line that isn't a sound key and value keeps its spacing.
        let text = "\u{feff}l_english:\n   key:0 \"open  \n\tbad line  \n  k:0 \"a\" tail \n";
        assert_eq!(formatted(text), text);
        // An empty file stays empty, without a byte order mark, and one of
        // blank lines keeps just the mark.
        assert_eq!(format("", Skip::default()), None);
        assert_eq!(formatted("\u{feff}\n  \n"), "\u{feff}");
    }

    #[test]
    fn mends_the_byte_order_mark_line_endings_and_end() {
        assert_eq!(
            formatted("\u{feff}\u{feff}l_english:\r\n key:0 \"A\"\r\n b:0 \"B\"\n"),
            "\u{feff}l_english:\r\n key:0 \"A\"\r\n b:0 \"B\"\r\n"
        );
        assert_eq!(
            formatted("\u{feff}l_english:\n key:0 \"A\"\n\n\n"),
            "\u{feff}l_english:\n key:0 \"A\"\n"
        );
        assert_eq!(
            formatted("\u{feff}l_english:\n key:0 \"A\""),
            "\u{feff}l_english:\n key:0 \"A\"\n"
        );
    }

    #[test]
    fn headers() {
        assert_eq!(messages("\u{feff}# c\nl_english:\n"), []);
        assert_eq!(
            messages("\u{feff}l_german:\n key:0 \"A\"\n"),
            [(
                "the header is `l_german:`, but the file's name says it holds english".to_owned(),
                "l_german".to_owned()
            )]
        );
        assert_eq!(
            messages("\u{feff}\n key:0 \"A\"\n"),
            [(
                "the file doesn't start with the header `l_english:`".to_owned(),
                "key:0 \"A\"".to_owned()
            )]
        );
        // A file of nothing but comments has no header to check.
        assert_eq!(messages("# nothing\n"), []);
    }

    #[test]
    fn broken_lines() {
        let text = "l_english:\n a:0 \"open\n b:0\n c:0 bare\"\n d:0 \"x \"y\" z\n stray\n \
                    e:0 \"fine\" # note\n f:\"fine\"\n";
        assert_eq!(
            messages(text),
            [
                (
                    "the value of `a` has no closing quote".to_owned(),
                    "\"open".to_owned()
                ),
                ("`b` has no value".to_owned(), "b:0".to_owned()),
                (
                    "the value of `c` isn't in double quotes".to_owned(),
                    "bare\"".to_owned()
                ),
                (
                    "this text follows the closing quote of `d`, so the game drops it".to_owned(),
                    "z".to_owned()
                ),
                (
                    "this line isn't a key and a value, so the game skips it".to_owned(),
                    "stray".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn colour_codes() {
        let text = "l_english:\n a:0 \"§Yok§! §[GetColour]x§! §Qbad §\"\n b:0 \"end §\"\n \
                    c:0 \"§§ is shown\"\n d:0 \"§\"\n";
        assert_eq!(
            messages(text),
            [
                (
                    "`§Q` isn't a colour the game or the mod defines".to_owned(),
                    "§Q".to_owned()
                ),
                ("this `§` has no colour after it".to_owned(), "§".to_owned()),
                ("this `§` has no colour after it".to_owned(), "§".to_owned()),
            ]
        );
        // A colour the mod defines is known.
        let mut colours = Colours::default();
        colours.add('Q');
        assert_eq!(lint(text, "english", colours).len(), 2);
    }

    #[test]
    fn brackets_and_placeholders() {
        let text = "l_english:\n a:0 \"[ROOT.GetName] and [THIS.GetName\"\n b:0 \"x] [y]\"\n \
                    c:0 \" todo \"\n d:0 \"TODO: more\"\n";
        assert_eq!(
            messages(text),
            [
                (
                    "this `[` is never closed, so the game shows the text after it as is"
                        .to_owned(),
                    "[".to_owned()
                ),
                ("this `]` closes no `[`".to_owned(), "]".to_owned()),
                (
                    "`todo` stands in for text not yet written".to_owned(),
                    "todo".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn spelling() {
        let text = "l_english:\n a:0 \"The Goverment's SEPERATE plan\\nRecieve the the [goverment] \
                    $thier$ £alot£ ITA_untill\"\n b:0 \"The the end, a an, had had\"\n";
        let found: Vec<(String, String)> = lint(text, "english", Colours::default())
            .into_iter()
            .map(|finding| {
                let at = text.get(finding.span.start..finding.span.end).unwrap();
                (at.to_owned(), finding.help.unwrap())
            })
            .collect();
        assert_eq!(
            found,
            [
                ("Goverment".to_owned(), "write `Government`".to_owned()),
                ("SEPERATE".to_owned(), "write `SEPARATE`".to_owned()),
                ("Recieve".to_owned(), "write `Receive`".to_owned()),
                ("the the".to_owned(), "remove one".to_owned()),
                ("The the".to_owned(), "remove one".to_owned()),
            ]
        );
        // Only English is checked.
        let french = text.replace("l_english", "l_french");
        assert_eq!(lint(&french, "french", Colours::default()), []);
    }

    #[test]
    fn words_skip_markup() {
        let found: Vec<&str> = words("a [b c] $d$ £e£ £f g §Yh\\ni don't")
            .into_iter()
            .map(|(_, word)| word)
            .collect();
        assert_eq!(found, ["a", "g", "h", "i", "don't"]);
    }
}

#[cfg(test)]
mod corpus {
    use super::{BOM, colours, format, lint};
    use crate::Language;
    use rayon::prelude::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    /// A file's path, the format's count of changes or why its output is
    /// wrong, and the lints' findings: each lint's id and its message with
    /// the text it points at.
    type FileResult = (String, Result<usize, String>, Vec<(&'static str, String)>);

    /// For each `;`-separated root in `HEARTY_CORPUS`: formats every
    /// localisation file, checking that the output differs from the input
    /// only in whitespace and byte order marks and is a fixed point, and
    /// lints it, with the colours of the root's own `interface` folder.
    /// Prints how many files and changes the format makes and the findings
    /// of each lint, with samples (`HEARTY_CORPUS_SAMPLES` of them, 5 by
    /// default).
    ///
    /// Run with `cargo test --release loc_file::corpus -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<root>;<root>;... pointing at HOI4 / mod directories"]
    fn corpus_localisation() {
        let Ok(roots) = std::env::var("HEARTY_CORPUS") else {
            println!("HEARTY_CORPUS is not set; nothing to check");
            return;
        };
        let samples: usize = std::env::var("HEARTY_CORPUS_SAMPLES")
            .ok()
            .and_then(|samples| samples.parse().ok())
            .unwrap_or(5);
        let words = |text: &str| -> String {
            text.chars()
                .filter(|&c| c != BOM && !c.is_whitespace())
                .collect()
        };
        let mut failures = Vec::new();
        for root in roots
            .split(';')
            .map(str::trim)
            .filter(|root| !root.is_empty())
        {
            let root = Path::new(root);
            let span = tracing::Span::none();
            let known = colours(&[root], &span);
            let files = crate::localisation::files(root, &Language::ALL, &span);
            let results: Vec<FileResult> = files
                .par_iter()
                .filter_map(|file| {
                    let text = std::fs::read_to_string(&file.path).ok()?;
                    let formatted = match format(&text, crate::rules::Skip::default()) {
                        None => Ok(0),
                        Some((out, changes)) => {
                            if words(&text) != words(&out) {
                                Err("output changes more than whitespace".to_owned())
                            } else if format(&out, crate::rules::Skip::default()).is_some() {
                                Err("a second run changes the output".to_owned())
                            } else {
                                Ok(changes.iter().map(|(_, count)| count).sum())
                            }
                        }
                    };
                    let language = file
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(crate::localisation::language)?;
                    let findings = lint(&text, language, known, None)
                        .into_iter()
                        .map(|finding| {
                            let at = text
                                .get(finding.span.start..finding.span.end)
                                .unwrap_or_default();
                            let at: String = at.chars().take(60).collect();
                            (finding.lint.id(), format!("{}: {at}", finding.message))
                        })
                        .collect();
                    let name = file.relative.display().to_string();
                    Some((name, formatted, findings))
                })
                .collect();
            let (mut files_changed, mut changes) = (0_usize, 0_usize);
            for (path, formatted, _) in &results {
                match formatted {
                    Ok(count) => {
                        files_changed += usize::from(*count > 0);
                        changes += count;
                    }
                    Err(problem) => failures.push(format!("{path}: {problem}")),
                }
            }
            println!(
                "{}: {} files; format: {files_changed} files, {changes} changes",
                root.display(),
                results.len()
            );
            let mut by_lint: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for (path, _, findings) in &results {
                for (id, text) in findings {
                    by_lint
                        .entry(id)
                        .or_default()
                        .push(format!("{path}: {text}"));
                }
            }
            for (id, found) in &by_lint {
                println!("    {id}: {}", found.len());
                for sample in found.iter().take(samples) {
                    println!("        {sample}");
                }
            }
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
