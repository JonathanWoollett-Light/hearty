//! The script lints: what each reports, and how their findings are made,
//! fixed and counted.
//!
//! Each lint is a variant of [`Lint`], which `tests/docs.rs` holds to a rule
//! of the rules site. Every lint always runs: hearty is opinionated, and has
//! no lint a mod should turn off. A lint is here only if what it reports is
//! wrong, or can be written more simply with the same meaning, in any mod.
//! The single-file lints are in [`crate::misread`] (script the game reads
//! otherwise than it looks), [`crate::logic`] (logic that can't do what it
//! says) and [`crate::simplify`] (logic that could be shorter).

use crate::cst::{self, Block, Document, Edit, Entry, Span, Value};
use crate::rules::Skip;
use crate::walk::Area;

/// How many rounds [`fix_text`] goes: a fix can uncover another (an `OR`
/// left holding one condition once a duplicate goes), but never a chain
/// this long.
const MAX_FIX_ROUNDS: usize = 8;

/// A lint. See the rules site for what each reports and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lint {
    AllowedIsStatic,
    BareWord,
    ClampBounds,
    ConstructionProvince,
    ContradictoryAnd,
    DecisionFieldKind,
    DuplicateCondition,
    DuplicateDefinition,
    EffectArgument,
    ExistsScope,
    FractionScale,
    LimitInElse,
    LineThroughFocus,
    LocBracket,
    LocColourCode,
    LocHeader,
    LocLine,
    LocPlaceholder,
    LocSpelling,
    MathBesideValue,
    MergeableScopes,
    Misnamed,
    NoopEffect,
    OutOfOrder,
    OverlappingFocuses,
    RandomListToRandom,
    RedundantAnd,
    RedundantThis,
    RepeatedCreateUnit,
    SelfFiringEvent,
    ShadowedBranch,
    ShortForm,
    SingleConditionOr,
    StatEffectMagnitude,
    TautologicalOr,
    TooltipHidesHidden,
    UndefinedDecision,
    UndefinedEvent,
    UndefinedFocus,
    UndefinedIdea,
    UndefinedModifier,
    UnknownEffect,
    UnknownLocCommand,
    UnknownTrigger,
    UnusedLocalisation,
    VariableComparison,
}

impl Lint {
    /// Every lint.
    pub const ALL: [Self; 46] = [
        Self::AllowedIsStatic,
        Self::BareWord,
        Self::ClampBounds,
        Self::ConstructionProvince,
        Self::ContradictoryAnd,
        Self::DecisionFieldKind,
        Self::DuplicateCondition,
        Self::DuplicateDefinition,
        Self::EffectArgument,
        Self::ExistsScope,
        Self::FractionScale,
        Self::LimitInElse,
        Self::LineThroughFocus,
        Self::LocBracket,
        Self::LocColourCode,
        Self::LocHeader,
        Self::LocLine,
        Self::LocPlaceholder,
        Self::LocSpelling,
        Self::MathBesideValue,
        Self::MergeableScopes,
        Self::Misnamed,
        Self::NoopEffect,
        Self::OutOfOrder,
        Self::OverlappingFocuses,
        Self::RandomListToRandom,
        Self::RedundantAnd,
        Self::RedundantThis,
        Self::RepeatedCreateUnit,
        Self::SelfFiringEvent,
        Self::ShadowedBranch,
        Self::ShortForm,
        Self::SingleConditionOr,
        Self::StatEffectMagnitude,
        Self::TautologicalOr,
        Self::TooltipHidesHidden,
        Self::UndefinedDecision,
        Self::UndefinedEvent,
        Self::UndefinedFocus,
        Self::UndefinedIdea,
        Self::UndefinedModifier,
        Self::UnknownEffect,
        Self::UnknownLocCommand,
        Self::UnknownTrigger,
        Self::UnusedLocalisation,
        Self::VariableComparison,
    ];

    /// `count` fixes of this lint as a phrase for `--fix`'s summary, e.g. `2
    /// single-condition ORs unwrapped`.
    pub fn describe_fixes(self, count: usize) -> String {
        let (singular, plural) = match self {
            Self::ExistsScope => ("existence check shortened", "existence checks shortened"),
            Self::ConstructionProvince => ("province selector fixed", "province selectors fixed"),
            Self::LimitInElse => ("else made an else_if", "elses made else_ifs"),
            Self::Misnamed => ("misnamed trigger renamed", "misnamed triggers renamed"),
            Self::RedundantAnd => ("redundant AND unwrapped", "redundant ANDs unwrapped"),
            Self::RedundantThis => ("THIS block unwrapped", "THIS blocks unwrapped"),
            Self::ShortForm => ("block shortened", "blocks shortened"),
            Self::SingleConditionOr => (
                "single-condition OR unwrapped",
                "single-condition ORs unwrapped",
            ),
            Self::TooltipHidesHidden => ("hidden_trigger unwrapped", "hidden_triggers unwrapped"),
            Self::VariableComparison => ("comparison rewritten", "comparisons rewritten"),
            Self::AllowedIsStatic
            | Self::BareWord
            | Self::ClampBounds
            | Self::ContradictoryAnd
            | Self::DecisionFieldKind
            | Self::DuplicateCondition
            | Self::DuplicateDefinition
            | Self::EffectArgument
            | Self::FractionScale
            | Self::LineThroughFocus
            | Self::LocBracket
            | Self::LocColourCode
            | Self::LocHeader
            | Self::LocLine
            | Self::LocPlaceholder
            | Self::LocSpelling
            | Self::MathBesideValue
            | Self::MergeableScopes
            | Self::NoopEffect
            | Self::OutOfOrder
            | Self::OverlappingFocuses
            | Self::RandomListToRandom
            | Self::RepeatedCreateUnit
            | Self::SelfFiringEvent
            | Self::ShadowedBranch
            | Self::StatEffectMagnitude
            | Self::TautologicalOr
            | Self::UndefinedDecision
            | Self::UndefinedEvent
            | Self::UndefinedFocus
            | Self::UndefinedIdea
            | Self::UndefinedModifier
            | Self::UnknownEffect
            | Self::UnknownLocCommand
            | Self::UnknownTrigger
            | Self::UnusedLocalisation => ("problem fixed", "problems fixed"),
        };
        let noun = if count == 1 { singular } else { plural };
        format!("{} {noun}", crate::fmt_commas(count as u64))
    }

    /// The lint's id, as the rules site and the diagnostics name it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::AllowedIsStatic => "allowed_is_static",
            Self::BareWord => "bare_word",
            Self::ClampBounds => "clamp_bounds",
            Self::ConstructionProvince => "construction_province",
            Self::ContradictoryAnd => "contradictory_and",
            Self::DecisionFieldKind => "decision_field_kind",
            Self::DuplicateCondition => "duplicate_condition",
            Self::DuplicateDefinition => "duplicate_definition",
            Self::EffectArgument => "effect_argument",
            Self::ExistsScope => "exists_scope",
            Self::FractionScale => "fraction_scale",
            Self::LimitInElse => "limit_in_else",
            Self::LineThroughFocus => "line_through_focus",
            Self::LocBracket => "loc_bracket",
            Self::LocColourCode => "loc_colour_code",
            Self::LocHeader => "loc_header",
            Self::LocLine => "loc_line",
            Self::LocPlaceholder => "loc_placeholder",
            Self::LocSpelling => "loc_spelling",
            Self::MathBesideValue => "math_beside_value",
            Self::MergeableScopes => "mergeable_scopes",
            Self::Misnamed => "misnamed",
            Self::NoopEffect => "noop_effect",
            Self::OutOfOrder => "out_of_order",
            Self::OverlappingFocuses => "overlapping_focuses",
            Self::RandomListToRandom => "random_list_to_random",
            Self::RedundantAnd => "redundant_and",
            Self::RedundantThis => "redundant_this",
            Self::RepeatedCreateUnit => "repeated_create_unit",
            Self::SelfFiringEvent => "self_firing_event",
            Self::ShadowedBranch => "shadowed_branch",
            Self::ShortForm => "short_form",
            Self::SingleConditionOr => "single_condition_or",
            Self::StatEffectMagnitude => "stat_effect_magnitude",
            Self::TautologicalOr => "tautological_or",
            Self::TooltipHidesHidden => "tooltip_hides_hidden",
            Self::UndefinedDecision => "undefined_decision",
            Self::UndefinedEvent => "undefined_event",
            Self::UndefinedFocus => "undefined_focus",
            Self::UndefinedIdea => "undefined_idea",
            Self::UndefinedModifier => "undefined_modifier",
            Self::UnknownEffect => "unknown_effect",
            Self::UnknownLocCommand => "unknown_loc_command",
            Self::UnknownTrigger => "unknown_trigger",
            Self::UnusedLocalisation => "unused_localisation",
            Self::VariableComparison => "variable_comparison",
        }
    }

    /// Whether the lint checks localisation files (see [`crate::loc_file`])
    /// rather than scripts.
    pub const fn is_localisation(self) -> bool {
        matches!(
            self,
            Self::LocBracket
                | Self::LocColourCode
                | Self::LocHeader
                | Self::LocLine
                | Self::LocPlaceholder
                | Self::LocSpelling
                | Self::UnknownLocCommand
                | Self::UnusedLocalisation
        )
    }
}

/// What a lint found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The edit fixing it, if `--fix` can.
    pub fix: Option<Edit>,
    /// What to do about it.
    pub help: Option<String>,
    pub lint: Lint,
    /// What is wrong, as one sentence.
    pub message: String,
    /// Where: the entry or token at fault.
    pub span: Span,
}

impl Finding {
    /// The finding with the fix `fix`, if any.
    #[must_use]
    pub fn fix(mut self, fix: Option<Edit>) -> Self {
        self.fix = fix;
        self
    }

    /// The finding with `help`.
    #[must_use]
    pub fn help<T>(mut self, help: T) -> Self
    where
        T: Into<String>,
    {
        self.help = Some(help.into());
        self
    }

    /// A finding of `lint` at `span` saying `message`, with no help or fix.
    pub const fn new(lint: Lint, span: Span, message: String) -> Self {
        Self {
            fix: None,
            help: None,
            lint,
            message,
            span,
        }
    }
}

/// A script file being linted.
#[derive(Debug, Clone, Copy)]
pub struct Script<'doc, 'src> {
    pub area: Area,
    pub doc: &'doc Document<'src>,
}

impl<'src> Script<'_, 'src> {
    /// The source text.
    pub const fn src(&self) -> &'src str {
        self.doc.src
    }
}

/// Every single-file lint's findings in `doc`, a file of `area`, but those
/// of the lints `skip` turns off, in source order.
pub fn check(doc: &Document<'_>, area: Area, skip: Skip) -> Vec<Finding> {
    let script = Script { area, doc };
    let mut findings = Vec::new();
    crate::misread::check(script, &mut findings);
    crate::logic::check(script, &mut findings);
    crate::simplify::check(script, &mut findings);
    findings.retain(|finding| !skip.lint(finding.lint));
    findings.sort_by_key(|finding| (finding.span.start, finding.span.end, finding.lint));
    findings
}

/// Applies every fix of the single-file lints but those `skip` turns off to
/// `src` (a file of `area`),
/// round after round until none is left: each round applies the fixes that
/// don't overlap one another and lints the result again. Returns
/// the new text and how many fixes of each lint were made, or `None` if
/// nothing was fixed or `src` doesn't parse.
pub fn fix_text(src: &str, area: Area, skip: Skip) -> Option<(String, Vec<(Lint, usize)>)> {
    let mut text = src.to_owned();
    let mut counts: Vec<(Lint, usize)> = Vec::new();
    for _ in 0..MAX_FIX_ROUNDS {
        let doc = cst::parse(&text).ok()?;
        let findings = check(&doc, area, skip);
        let (edits, fixed) = accepted(&findings);
        if edits.is_empty() {
            break;
        }
        let Some(next) = cst::apply_edits(&text, edits) else {
            break;
        };
        // A fix must leave a file that parses; if one doesn't, keep what
        // the earlier rounds made.
        if cst::parse(&next).is_err() {
            break;
        }
        for lint in fixed {
            match counts.iter_mut().find(|(other, _)| *other == lint) {
                Some((_, count)) => *count += 1,
                None => counts.push((lint, 1)),
            }
        }
        text = next;
    }
    counts.sort_unstable();
    (!counts.is_empty()).then_some((text, counts))
}

/// The fixes of `findings` that don't overlap one another (the first in
/// source order wins, so an outer block's fix beats those inside it), and
/// the lints they fix.
fn accepted(findings: &[Finding]) -> (Vec<Edit>, Vec<Lint>) {
    let mut fixable: Vec<(&Edit, Lint)> = findings
        .iter()
        .filter_map(|finding| Some((finding.fix.as_ref()?, finding.lint)))
        .collect();
    fixable.sort_by_key(|(edit, _)| (edit.span.start, std::cmp::Reverse(edit.span.end)));
    let mut edits = Vec::new();
    let mut lints = Vec::new();
    let mut cursor = 0_usize;
    for (edit, lint) in fixable {
        if edit.span.start >= cursor {
            cursor = edit.span.end.max(edit.span.start + 1);
            edits.push(edit.clone());
            lints.push(lint);
        }
    }
    (edits, lints)
}

/// The entries of `block` as text with whitespace collapsed outside quoted
/// strings and comments dropped, for comparing entries as the game reads
/// them: `a = { b = c }` and `a={b=c}` read the same.
pub fn normalised(src: &str, entry: &Entry) -> String {
    let mut out = String::new();
    write_normalised(src, entry, &mut out);
    out
}

/// Appends [`normalised`] `entry` to `out`.
fn write_normalised(src: &str, entry: &Entry, out: &mut String) {
    if let Some(key) = entry.key {
        out.push_str(key.text(src));
    }
    if let Some(op) = entry.op {
        out.push_str(op.kind.as_str());
    }
    match &entry.value {
        Value::Scalar(scalar) => {
            if entry.key.is_some() {
                out.push_str(scalar.text(src));
            }
        }
        Value::Block(block) => write_block(src, block, out),
        Value::Tagged { block, tag } => {
            out.push_str(tag.text(src));
            write_block(src, block, out);
        }
    }
}

/// Appends `{` and the normalised entries of `block` and `}` to `out`.
fn write_block(src: &str, block: &Block, out: &mut String) {
    out.push('{');
    for (index, entry) in block.entries.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        write_normalised(src, entry, out);
    }
    out.push('}');
}

/// The scalar value of `entry`, unquoted, if it is `key = scalar`.
pub fn scalar<'src>(src: &'src str, entry: &Entry) -> Option<&'src str> {
    match &entry.value {
        Value::Scalar(scalar) => Some(scalar.unquoted(src)),
        Value::Block(_) | Value::Tagged { .. } => None,
    }
}

/// The first entry of `block` keyed `key`.
pub fn field<'block>(src: &str, block: &'block Block, key: &str) -> Option<&'block Entry> {
    block
        .entries
        .iter()
        .find(|entry| entry.key_str(src) == Some(key))
}

/// The scalar value of the first `key` entry of `block`.
pub fn field_value<'src>(src: &'src str, block: &Block, key: &str) -> Option<&'src str> {
    scalar(src, field(src, block, key)?)
}

/// Whether `text` is a yes/no value (`yes`, `no`, any case).
pub fn is_bool(text: &str) -> bool {
    text.eq_ignore_ascii_case("yes") || text.eq_ignore_ascii_case("no")
}

/// The edit replacing the entry `entry` (whose value is `block`) with the
/// entries inside `block`, or `None` if that can't be done safely: the
/// block is empty or holds a quoted string over several lines (which
/// re-indenting would change).
///
/// A block on one line becomes its entries as they are written; one over
/// several lines loses one level of indentation (a tab, or four spaces) from
/// each line inside it, and the lines holding its braces go.
pub fn unwrap_edit(src: &str, entry: &Entry, block: &Block) -> Option<Edit> {
    let (open, close) = (block.open?, block.close?);
    block.entries.first()?;
    let inner = src.get(open + 1..close)?;
    let replacement = if inner.contains('\n') {
        if has_multiline_string(src, block) {
            return None;
        }
        // Whole lines of the block, from the line after `{` to the line
        // before `}`; text on the brace lines must be blank or the block is
        // re-indented as it stands.
        let first_line = inner.find('\n').map_or(inner.len(), |end| end + 1);
        let last_line = inner.rfind('\n').unwrap_or(0);
        let head = inner.get(..first_line)?;
        let tail = inner.get(last_line..)?;
        if !head.trim().is_empty() || !tail.trim().is_empty() {
            let mut joined = String::new();
            for (index, line) in inner.trim().lines().enumerate() {
                if index > 0 {
                    joined.push('\n');
                }
                joined.push_str(if index == 0 { line } else { dedent(line) });
            }
            joined
        } else {
            let body = inner.get(first_line..last_line)?;
            let mut lines = Vec::new();
            for line in body.split('\n') {
                lines.push(dedent(line.trim_end_matches('\r')));
            }
            let newline = if body.contains('\r') { "\r\n" } else { "\n" };
            let text = lines.join(newline);
            // The entry's own indentation stays in front of it.
            text.trim_start_matches([' ', '\t']).to_owned()
        }
    } else {
        inner.trim().to_owned()
    };
    Some(Edit {
        replacement,
        span: entry.span,
    })
}

/// `line` with one level of indentation (a tab, or up to four spaces) taken
/// off.
fn dedent(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix('\t') {
        return rest;
    }
    let spaces = line.len() - line.trim_start_matches(' ').len();
    line.get(spaces.min(4)..).unwrap_or(line)
}

/// Whether a quoted scalar anywhere in `block` spans lines.
fn has_multiline_string(src: &str, block: &Block) -> bool {
    let mut stack = vec![block];
    while let Some(block) = stack.pop() {
        for entry in &block.entries {
            if entry
                .key
                .is_some_and(|key| key.quoted && key.text(src).contains('\n'))
            {
                return true;
            }
            match &entry.value {
                Value::Scalar(scalar) => {
                    if scalar.quoted && scalar.text(src).contains('\n') {
                        return true;
                    }
                }
                Value::Block(inner) | Value::Tagged { block: inner, .. } => stack.push(inner),
            }
        }
    }
    false
}

/// The edit renaming the key of `entry` to `name`.
pub fn rename_key(entry: &Entry, name: &str) -> Option<Edit> {
    Some(Edit {
        replacement: name.to_owned(),
        span: entry.key?.span,
    })
}

/// Parses `text` as a number, if it is one (`5`, `-0.5`, `1e3` aside).
pub fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let plain = !digits.is_empty()
        && digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && digits.bytes().filter(|&byte| byte == b'.').count() <= 1
        && digits.bytes().any(|byte| byte.is_ascii_digit());
    plain.then(|| text.parse().ok()).flatten()
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;

    /// `unwrap_edit` of the first entry of `src`, applied.
    fn unwrapped(src: &str) -> Option<String> {
        let doc = cst::parse(src).unwrap();
        let entry = doc.root.entries.first().unwrap();
        let edit = unwrap_edit(src, entry, entry.value.as_block()?)?;
        cst::apply_edits(src, vec![edit])
    }

    #[test]
    fn unwraps_blocks() {
        assert_eq!(unwrapped("OR = { a = b }\n").unwrap(), "a = b\n");
        assert_eq!(
            unwrapped("OR = {\n\ta = b\n\t# note\n\tc = { d = e }\n}\n").unwrap(),
            "a = b\n# note\nc = { d = e }\n"
        );
        assert_eq!(
            unwrapped("OR = {\r\n\ta = b\r\n\tc = d\r\n}\r\n").unwrap(),
            "a = b\r\nc = d\r\n"
        );
        assert_eq!(unwrapped("OR = { }\n"), None);
        assert_eq!(unwrapped("OR = {\n\ta = \"x\ny\"\n}\n"), None);
    }

    #[test]
    fn unwraps_nested_blocks_keeping_indentation() {
        let src = "x = {\n\tOR = {\n\t\ta = b\n\t\tc = d\n\t}\n}\n";
        let doc = cst::parse(src).unwrap();
        let outer = doc.root.entries.first().unwrap().value.as_block().unwrap();
        let entry = outer.entries.first().unwrap();
        let edit = unwrap_edit(src, entry, entry.value.as_block().unwrap()).unwrap();
        assert_eq!(
            cst::apply_edits(src, vec![edit]).unwrap(),
            "x = {\n\ta = b\n\tc = d\n}\n"
        );
    }

    #[test]
    fn normalises_entries() {
        let src = "a={b=c  d = \"e f\"} # x\n";
        let doc = cst::parse(src).unwrap();
        assert_eq!(
            normalised(src, doc.root.entries.first().unwrap()),
            "a={b=c d=\"e f\"}"
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(number("5"), Some(5.0_f64));
        assert_eq!(number("-0.5"), Some(-0.5_f64));
        assert_eq!(number("1e3"), None);
        assert_eq!(number("var"), None);
        assert_eq!(number("."), None);
        assert_eq!(number("1.2.3"), None);
    }
}

#[cfg(test)]
#[expect(clippy::print_stdout, reason = "a corpus survey prints what it finds")]
mod corpus {
    use super::*;
    use crate::schema;
    use rayon::prelude::*;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// A file's name, its findings (lint and text) and a violation, if any.
    type FileResult = (String, Vec<(Lint, String)>, Option<String>);

    /// Every script file under `root`, with its path relative to it.
    fn script_files(root: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut files = Vec::new();
        for dir in ["common", "events", "history"] {
            for entry in walkdir::WalkDir::new(root.join(dir))
                .into_iter()
                .filter_map(Result::ok)
            {
                let path = entry.into_path();
                if let Ok(relative) = path.strip_prefix(root)
                    && schema::file_kind(relative).is_some()
                {
                    files.push((path.clone(), relative.to_path_buf()));
                }
            }
        }
        files.sort();
        files
    }

    /// For each `;`-separated root in `HEARTY_CORPUS`: lints every script
    /// file and prints each lint's count and its first findings, to be
    /// read by hand; and checks that `--fix`'s rounds leave a file that
    /// parses and has nothing more to fix.
    ///
    /// Run with `cargo test --release corpus_lints -- --ignored --nocapture`,
    /// and set `HEARTY_CORPUS_SAMPLES` to show more findings of each lint.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<root>;<root>;... pointing at HOI4 / mod directories"]
    fn corpus_lints() {
        let Ok(roots) = std::env::var("HEARTY_CORPUS") else {
            println!("HEARTY_CORPUS is not set; nothing to check");
            return;
        };
        let samples: usize = std::env::var("HEARTY_CORPUS_SAMPLES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(5);
        let mut violations = Vec::new();
        for root in roots
            .split(';')
            .map(str::trim)
            .filter(|root| !root.is_empty())
        {
            let files = script_files(Path::new(root));
            let results: Vec<FileResult> = files
                .par_iter()
                .filter_map(|(path, relative)| {
                    let text = std::fs::read_to_string(path).ok()?;
                    let kind = schema::file_kind(relative)?;
                    let area = Area::of(relative, kind);
                    let doc = cst::parse(&text).ok()?;
                    let name = relative.display().to_string();
                    let found = check(&doc, area, Skip::default())
                        .into_iter()
                        .map(|finding| {
                            let line = text
                                .get(..finding.span.start)
                                .unwrap_or_default()
                                .lines()
                                .count();
                            let shown: String = finding
                                .span
                                .text(&text)
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            let shown: String = shown.chars().take(90).collect();
                            (finding.lint, format!("{name}:{line}: {shown}"))
                        })
                        .collect();
                    let violation =
                        fix_text(&text, area, Skip::default()).and_then(|(fixed, _)| {
                            if cst::parse(&fixed).is_err() {
                                Some(format!("{name}: fixed text doesn't parse"))
                            } else if fix_text(&fixed, area, Skip::default()).is_some() {
                                Some(format!("{name}: fixing again changes more"))
                            } else {
                                None
                            }
                        });
                    Some((name, found, violation))
                })
                .collect();
            let mut by_lint: BTreeMap<Lint, Vec<&str>> = BTreeMap::new();
            for (_, found, violation) in &results {
                for (lint, text) in found {
                    by_lint.entry(*lint).or_default().push(text);
                }
                violations.extend(violation.clone());
            }
            println!("\n== {root}: {} files", results.len());
            for (lint, found) in &by_lint {
                println!("  {:<24} {:>6}", lint.id(), found.len());
                for text in found.iter().take(samples) {
                    println!("      {text}");
                }
            }
        }
        println!("\nVIOLATIONS: {}", violations.len());
        for violation in violations.iter().take(50) {
            println!("    {violation}");
        }
        assert!(violations.is_empty(), "see the violations above");
    }
}
