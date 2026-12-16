//! The script pass: every script file processed end to end in memory, on
//! every core (see [`in_parallel`], which also schedules loading the
//! localisation alongside).
//!
//! Each file is read once, then (as the actions ask) fixed, formatted,
//! written once if that changed it, checked, and linted. Every stage after
//! the write sees the text on disk: the rewritten text, or the original one
//! if the write failed. A file's CST is parsed once and shared by the stages
//! until one changes the text; each rule that rewrites the text hands on the
//! parse of its result when it made one.

use crate::cst::{self, Block, Document};
use crate::files::ScriptFile;
use crate::keys::{self, KeyUse};
use crate::lint;
use crate::redundant::{self, Finding};
use crate::report::{Change, Changes, FileChange};
use crate::rules::{Rule, Skip};
use crate::schema::FileKind;
use crate::walk::Area;
use crate::{field_order, inline, layout, reflow, sort};
use std::cmp::Reverse;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// The formatter rules in the order [`format_doc`] runs them.
const STEPS: [Step; 9] = [
    sort_step,
    split_step,
    field_order_step,
    indent_step,
    inline_step,
    separators_step,
    blank_lines_step,
    reflow_step,
    whitespace_step,
];

/// One formatter rule run on `doc`, a script file of kind `kind`: the new
/// text and its parse (if the rule made one), or `None` if it changes
/// nothing, or if `skip` turns it off. It records what it changed in the
/// [`Changes`].
type Step =
    fn(&Document<'_>, FileKind, usize, Skip, &mut Changes) -> Option<(String, Option<Block>)>;

/// What the formatter rules made of a file.
#[derive(Debug)]
struct Formatted {
    changes: Changes,
    /// The parse of `text`, when a rule made it.
    root: Option<Block>,
    text: String,
}

/// What processing one script file did and found.
#[derive(Debug, Default)]
pub struct Outcome {
    /// What `--fix` changed, if the fixed file was written.
    pub fixed: Option<FileChange>,
    /// What `--format` changed, if the formatted file was written.
    pub formatted: Option<FileChange>,
    /// What the file defines and refers to, when linting.
    pub index: crate::index::FileIndex,
    /// The localisation keys the file uses, when linting.
    pub keys: Vec<KeyUse>,
    /// The findings of the single-file lints, when linting.
    pub lints: Vec<lint::Finding>,
    /// The keys the file defines, if it is a localisation file and
    /// [`Settings::usage`] asks.
    pub loc_keys: Vec<(Box<str>, crate::cst::Span)>,
    /// The redundant fields of the file, when linting.
    pub redundant: Vec<Finding>,
    /// Redundant fields `--fix` left because removing them would delete a
    /// comment.
    pub unfixed: usize,
    /// The words the file uses, if [`Settings::usage`] asks (see
    /// [`crate::unused`]).
    pub words: crate::unused::Words,
    /// What `--check` would change.
    pub would_format: Option<FileChange>,
    /// Why writing the fixed or formatted file failed, if it did.
    pub write_failure: Option<WriteFailure>,
}

/// A file's text and its CST, parsed on first use. A tree is only ever
/// paired with the text it was parsed from.
#[derive(Debug)]
struct Script {
    text: String,
    tree: Tree,
}

impl Script {
    /// The text, and its tree if parsed.
    fn into_parts(self) -> (String, Option<Block>) {
        match self.tree {
            Tree::Parsed(root) => (self.text, Some(root)),
            Tree::Unparsable | Tree::Unparsed => (self.text, None),
        }
    }

    /// The text with its tree, `root`, when it is known.
    fn new(text: String, root: Option<Block>) -> Self {
        Self {
            text,
            tree: root.map_or(Tree::Unparsed, Tree::Parsed),
        }
    }

    /// Runs `f` on the parse of the text (parsing it if need be); `None` if
    /// the text does not parse.
    fn with_doc<R, F>(&mut self, f: F) -> Option<R>
    where
        F: FnOnce(&Document<'_>) -> R,
    {
        let root = match std::mem::replace(&mut self.tree, Tree::Unparsable) {
            Tree::Parsed(root) => root,
            Tree::Unparsable => return None,
            Tree::Unparsed => cst::parse(&self.text).ok()?.root,
        };
        let doc = Document {
            root,
            src: &self.text,
        };
        let result = f(&doc);
        self.tree = Tree::Parsed(doc.root);
        Some(result)
    }
}

/// What is known of a [`Script`]'s CST.
#[derive(Debug)]
enum Tree {
    Parsed(Block),
    /// The text does not parse.
    Unparsable,
    Unparsed,
}

/// A fixed or formatted file that could not be written.
#[derive(Debug)]
pub struct WriteFailure {
    /// Why.
    pub error: std::io::Error,
    /// Whether `--fix` changed the file.
    pub fixed: bool,
    /// Whether `--format` changed the file.
    pub formatted: bool,
}

/// What the pass does to each file.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "fields are independent CLI actions, not a state machine"
)]
pub struct Settings {
    pub check: bool,
    /// The colour codes the game knows, for the localisation lints.
    pub colours: crate::loc_file::Colours,
    pub fix: bool,
    pub format: bool,
    /// Find redundant fields and the localisation keys used.
    pub lint: bool,
    /// See `--max-width`.
    pub max_width: usize,
    /// The rules `--skip` turns off.
    pub skip: Skip,
    /// Collect the words the files use and the keys the localisation files
    /// define, for the unused localisation (see [`crate::unused`]).
    pub usage: bool,
}

/// Runs every formatter rule but those `skip` turns off over `doc`, a
/// script file of kind `kind`, in the order of [`STEPS`], each on the text the one before left. Returns
/// `None` if the file is formatted already.
fn format_doc(
    kind: FileKind,
    doc: &Document<'_>,
    max_width: usize,
    skip: Skip,
) -> Option<Formatted> {
    let mut changes = Changes::default();
    let mut current: Option<Script> = None;
    for step in STEPS {
        let result = match current.as_mut() {
            None => step(doc, kind, max_width, skip, &mut changes),
            Some(script) => script
                .with_doc(|doc| step(doc, kind, max_width, skip, &mut changes))
                .flatten(),
        };
        if let Some((text, root)) = result {
            current = Some(Script::new(text, root));
        }
    }
    let (text, root) = current?.into_parts();
    Some(Formatted {
        changes,
        root,
        text,
    })
}

/// Step 1: focus files have their focuses sorted within each tree, event
/// files their events, so chains of events stay together (see [`sort`]).
fn sort_step(
    doc: &Document<'_>,
    kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    let (text, moved, change) = match kind {
        FileKind::NationalFocus if skip.rule(Rule::SortFocuses) => return None,
        FileKind::Events if skip.rule(Rule::SortEvents) => return None,
        FileKind::NationalFocus => tracing::info_span!("sort focuses")
            .in_scope(|| sort::focuses(doc))
            .map(|(text, moved)| (text, moved, Change::FocusesReordered))?,
        FileKind::Events => tracing::info_span!("sort events")
            .in_scope(|| sort::events(doc))
            .map(|(text, moved)| (text, moved, Change::EventsReordered))?,
        FileKind::Characters
        | FileKind::DecisionCategories
        | FileKind::Decisions
        | FileKind::DynamicModifiers
        | FileKind::Ideas
        | FileKind::Localisation
        | FileKind::MilitaryIndustrialOrganizations
        | FileKind::Other
        | FileKind::Technologies => return None,
    };
    if moved > 0 {
        changes.add(change, moved);
    } else {
        changes.add(Change::SeparatorsNormalised, 1);
    }
    Some((text, None))
}

/// Step 2: definitions written on one line are split, a field to a line
/// (see [`layout::split_definitions`]).
fn split_step(
    doc: &Document<'_>,
    kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::SplitDefinitions) {
        return None;
    }
    let (text, split) = tracing::info_span!("split definitions")
        .in_scope(|| layout::split_definitions(doc, kind))?;
    changes.add(Change::DefinitionsSplit, split);
    Some((text, None))
}

/// Step 3: the fields of definition blocks are sorted (see
/// [`field_order`]).
fn field_order_step(
    doc: &Document<'_>,
    kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::FieldOrder) {
        return None;
    }
    let (text, blocks, root) =
        tracing::info_span!("field order").in_scope(|| field_order::apply_doc(doc, kind))?;
    changes.add(Change::FieldsReordered, blocks);
    Some((text, root))
}

/// Step 4: lines are indented by brace depth (see [`layout::indent`]).
/// Before joining, which measures lines as indented.
fn indent_step(
    doc: &Document<'_>,
    _kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::Indent) {
        return None;
    }
    let (text, lines) = tracing::info_span!("indent").in_scope(|| layout::indent(doc))?;
    changes.add(Change::LinesIndented, lines);
    Some((text, None))
}

/// Step 5: short blocks are joined onto one line and spacing normalised
/// (see [`inline`]).
fn inline_step(
    doc: &Document<'_>,
    kind: FileKind,
    max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    let (text, stats, root) = tracing::info_span!("inline").in_scope(|| {
        inline::apply_doc(
            doc,
            kind,
            max_width,
            inline::Rules {
                join: !skip.rule(Rule::JoinShortBlocks),
                space: !skip.rule(Rule::NormaliseSpacing),
            },
        )
    })?;
    changes.add(Change::BlocksJoined, stats.joined);
    changes.add(Change::SpacingFixed, stats.respaced);
    Some((text, root))
}

/// Step 6: one blank line between the decisions of a category and between
/// technologies (see [`layout::definition_separators`]).
fn separators_step(
    doc: &Document<'_>,
    kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::BlankLineSeparators) {
        return None;
    }
    let (text, gaps) = tracing::info_span!("definition separators")
        .in_scope(|| layout::definition_separators(doc, kind))?;
    changes.add(Change::SeparatorsNormalised, gaps);
    Some((text, None))
}

/// Step 7: blank lines that separate nothing are removed (see
/// [`layout::blank_lines`]).
fn blank_lines_step(
    doc: &Document<'_>,
    _kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::BlankLines) {
        return None;
    }
    let (text, lines) = tracing::info_span!("blank lines").in_scope(|| layout::blank_lines(doc))?;
    changes.add(Change::BlankLinesRemoved, lines);
    Some((text, None))
}

/// Step 8: prose comments wider than `max_width` are rewrapped (see
/// [`reflow`]).
fn reflow_step(
    doc: &Document<'_>,
    _kind: FileKind,
    max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    if skip.rule(Rule::ReflowComments) {
        return None;
    }
    let (text, reflowed) =
        tracing::info_span!("reflow comments").in_scope(|| reflow::apply_doc(doc, max_width))?;
    changes.add(Change::CommentsReflowed, reflowed);
    Some((text, None))
}

/// Step 9: trailing spaces go, line endings agree, and the file ends with
/// one line break (see [`layout::whitespace`]).
fn whitespace_step(
    doc: &Document<'_>,
    _kind: FileKind,
    _max_width: usize,
    skip: Skip,
    changes: &mut Changes,
) -> Option<(String, Option<Block>)> {
    let rules = layout::WhitespaceRules {
        final_newline: !skip.rule(Rule::FinalNewline),
        line_endings: !skip.rule(Rule::LineEndings),
        trailing: !skip.rule(Rule::TrailingWhitespace),
    };
    let (text, stats) =
        tracing::info_span!("whitespace").in_scope(|| layout::whitespace(doc, rules))?;
    changes.add(Change::TrailingWhitespace, stats.trailing);
    changes.add(Change::LineEndingsFixed, stats.line_endings);
    changes.add(Change::FinalNewline, usize::from(stats.final_newline));
    Some((text, None))
}

/// [`format_doc`] on `text`: the formatted text (`text` itself if it does
/// not parse or is formatted already) and what changed.
#[cfg(test)]
pub fn format_text(kind: FileKind, text: &str, max_width: usize) -> (String, Changes) {
    cst::parse(text)
        .ok()
        .and_then(|doc| format_doc(kind, &doc, max_width, Skip::default()))
        .map_or_else(
            || (text.to_owned(), Changes::default()),
            |formatted| (formatted.text, formatted.changes),
        )
}

/// The order in which [`in_parallel`] hands out the files of `sizes` to
/// `threads` workers.
///
/// First come the files big enough to finish last if started late, those
/// over half a worker's fair share of all the bytes, largest first. (A
/// parallel iterator would not do: the thread that splits the list keeps the
/// largest files and runs them one after another.) The rest follow
/// interleaved from across the list: the first file of each of `threads`
/// equal runs, then the second of each, and so on. So the files in progress
/// at any moment come from all over the mod, and differ in size: on Windows,
/// writing files of one directory together made `--format` much slower, as
/// did formatting large files together (which contend for memory), so that
/// strictly largest-first took 25% longer on Millennium Dawn.
fn work_order(sizes: &[u64], threads: usize) -> Vec<usize> {
    let threads = threads.max(1);
    let total: u64 = sizes.iter().sum();
    let big_from = total / (2 * threads as u64);
    let size = |index: usize| sizes.get(index).copied().unwrap_or_default();
    let (mut order, others): (Vec<usize>, Vec<usize>) =
        (0..sizes.len()).partition(|&index| size(index) > big_from);
    order.sort_by_key(|&index| Reverse(size(index)));
    let run = others.len().div_ceil(threads);
    let others = others.as_slice();
    order.extend((0..run).flat_map(|offset| {
        (0..threads).filter_map(move |start| others.get(start * run + offset).copied())
    }));
    order
}

/// Locks `mutex`, carrying on if a panicking thread poisoned it.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Processes one script file (see the module docs).
pub fn process(file: &ScriptFile, settings: Settings) -> Outcome {
    if file.kind == FileKind::Localisation {
        return crate::loc_file::process(file, settings);
    }
    let mut outcome = Outcome::default();
    let Some(text) = read_text(file, settings, &mut outcome) else {
        // Unreadable, or not UTF-8: left alone.
        return outcome;
    };
    let mut disk = Script::new(text, None);
    // The fixed or formatted text, not yet written.
    let mut rewritten: Option<Script> = None;
    // The redundant fields of `disk`, once found.
    let mut disk_findings: Option<Vec<Finding>> = None;

    if settings.fix {
        let _span = tracing::info_span!("fix").entered();
        let findings = disk
            .with_doc(|doc| {
                if settings.skip.rule(Rule::RedundantFields) {
                    return Vec::new();
                }
                tracing::info_span!("redundant find")
                    .in_scope(|| redundant::find_doc(doc, file.kind))
            })
            .unwrap_or_default();
        if !findings.is_empty() {
            let (after, fixed) = tracing::info_span!("redundant fix")
                .in_scope(|| redundant::fix(&disk.text, &findings));
            outcome.unfixed = findings.len() - fixed;
            if after != disk.text {
                let mut changes = Changes::default();
                changes.add(Change::RedundantRemoved, fixed);
                outcome.fixed = Some(FileChange::new(
                    file.relative.clone(),
                    &disk.text,
                    &after,
                    changes,
                ));
                rewritten = Some(Script::new(after, None));
            }
        }
        disk_findings = Some(findings);
        let area = Area::of(&file.relative, file.kind);
        let current = rewritten.as_ref().map_or(&disk.text, |script| &script.text);
        if let Some((after, counts)) = tracing::info_span!("lint fix")
            .in_scope(|| lint::fix_text(current, area, settings.skip))
        {
            let mut changes = outcome
                .fixed
                .take()
                .map(|change| change.changes)
                .unwrap_or_default();
            for (fixed_lint, count) in counts {
                changes.add(Change::Fixed(fixed_lint), count);
            }
            outcome.fixed = Some(FileChange::new(
                file.relative.clone(),
                &disk.text,
                &after,
                changes,
            ));
            rewritten = Some(Script::new(after, None));
            // The redundant fields found were those of the text before.
            disk_findings = None;
        }
    }

    if settings.format {
        let _span = tracing::info_span!("format").entered();
        let current = rewritten.as_mut().unwrap_or(&mut disk);
        if let Some(formatted) = current
            .with_doc(|doc| format_doc(file.kind, doc, settings.max_width, settings.skip))
            .flatten()
        {
            // The old text's tree is not needed again (should the write fail,
            // the text is parsed anew), so it is freed now rather than held
            // through the line stats, the longest step.
            current.tree = Tree::Unparsed;
            outcome.formatted = Some(FileChange::new(
                file.relative.clone(),
                &current.text,
                &formatted.text,
                formatted.changes,
            ));
            rewritten = Some(Script::new(formatted.text, formatted.root));
        }
    }

    if let Some(new) = rewritten {
        match tracing::info_span!("write").in_scope(|| std::fs::write(&file.path, &new.text)) {
            Ok(()) => {
                disk = new;
                disk_findings = None;
            }
            Err(error) => {
                outcome.write_failure = Some(WriteFailure {
                    error,
                    fixed: outcome.fixed.take().is_some(),
                    formatted: outcome.formatted.take().is_some(),
                });
            }
        }
    }

    if settings.check {
        let _span = tracing::info_span!("check").entered();
        if let Some(Formatted {
            changes,
            root,
            text,
        }) = disk
            .with_doc(|doc| format_doc(file.kind, doc, settings.max_width, settings.skip))
            .flatten()
        {
            // Neither tree is needed for the line stats, the longest step, so
            // they are freed first: the formatted text's is never used, and
            // the file's only by the lint.
            drop(root);
            if !settings.lint {
                disk.tree = Tree::Unparsed;
            }
            outcome.would_format = Some(FileChange::new(
                file.relative.clone(),
                &disk.text,
                &text,
                changes,
            ));
        }
    }

    if settings.lint {
        let _span = tracing::info_span!("lint").entered();
        let area = Area::of(&file.relative, file.kind);
        let uses_keys = keys::uses_keys(area);
        let linted = disk.with_doc(|doc| {
            let findings = disk_findings.take().unwrap_or_else(|| {
                if settings.skip.rule(Rule::RedundantFields) {
                    return Vec::new();
                }
                tracing::info_span!("redundant find")
                    .in_scope(|| redundant::find_doc(doc, file.kind))
            });
            let keys = if uses_keys {
                tracing::info_span!("keys").in_scope(|| keys::from_doc(doc, area))
            } else {
                Vec::new()
            };
            let lints =
                tracing::info_span!("lints").in_scope(|| lint::check(doc, area, settings.skip));
            let index = tracing::info_span!("index").in_scope(|| crate::index::of(doc, area));
            (findings, keys, lints, index)
        });
        if let Some((findings, keys, lints, index)) = linted {
            outcome.redundant = findings;
            outcome.keys = keys;
            outcome.lints = lints;
            outcome.index = index;
        } else {
            (outcome.keys, outcome.index) = lint_unparsable(&disk.text, area);
        }
    }
    if settings.usage {
        outcome.words = tracing::info_span!("words")
            .in_scope(|| crate::unused::script_words(disk.text.as_bytes()));
    }
    outcome
}

/// The text of `file`, if it can be read and is UTF-8. The words of a file
/// that isn't UTF-8 are still collected into `outcome`, if `settings` ask:
/// what it names is used all the same.
fn read_text(file: &ScriptFile, settings: Settings, outcome: &mut Outcome) -> Option<String> {
    let bytes = tracing::info_span!("read").in_scope(|| std::fs::read(&file.path).ok())?;
    String::from_utf8(bytes)
        .map_err(|error| {
            if settings.usage {
                outcome.words = tracing::info_span!("words")
                    .in_scope(|| crate::unused::script_words(error.as_bytes()));
            }
        })
        .ok()
}

/// The localisation keys and the index of `text`, a script file of `area`
/// that doesn't parse.
fn lint_unparsable(text: &str, area: Area) -> (Vec<KeyUse>, crate::index::FileIndex) {
    let keys = if keys::uses_keys(area) {
        tracing::info_span!("keys").in_scope(|| keys::from_jomini(text, area))
    } else {
        Vec::new()
    };
    let index = tracing::info_span!("index").in_scope(|| crate::index::of_unparsable(text, area));
    (keys, index)
}

/// Runs `work` on every index of `sizes` (the sizes of the files to work
/// on, in path order) on every core, and returns the results in index
/// order. Each worker takes the next index of [`work_order`] until none is
/// left.
pub fn in_parallel<T, F>(sizes: &[u64], work: F) -> Vec<T>
where
    T: Default + Send,
    F: Fn(usize) -> T + Sync,
{
    let order = work_order(sizes, rayon::current_num_threads());
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(sizes.len()));
    rayon::scope(|scope| {
        for _ in 0..rayon::current_num_threads().min(sizes.len()) {
            scope.spawn(|_| {
                let mut mine = Vec::new();
                while let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    mine.push((index, work(index)));
                }
                lock(&done).extend(mine);
            });
        }
    });
    let mut results: Vec<T> = std::iter::repeat_with(T::default)
        .take(sizes.len())
        .collect();
    for (index, result) in done.into_inner().unwrap_or_else(PoisonError::into_inner) {
        if let Some(slot) = results.get_mut(index) {
            *slot = result;
        }
    }
    results
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "tests fail loudly on unexpected input by design"
)]
mod tests {
    use super::{Outcome, Settings, format_text, in_parallel, process, work_order};
    use crate::files::ScriptFile;
    use crate::report::Change;
    use crate::schema::FileKind;
    use std::path::{Path, PathBuf};

    /// An unformatted decision with a redundant field.
    const DECISION: &str = "cat = {\n\tdec = {\n\t\tcomplete_effect = {\n\t\t\tadd_political_power = 1\n\t\t}\n\t\tfire_only_once = no\n\t\ticon = x\n\t}\n}\n";

    /// [`DECISION`] fixed and formatted.
    const DONE: &str = "cat = {\n\tdec = {\n\t\ticon = x\n\t\tcomplete_effect = { add_political_power = 1 }\n\t}\n}\n";

    const EVERYTHING: Settings = Settings {
        check: true,
        colours: crate::loc_file::Colours::VANILLA,
        fix: true,
        format: true,
        lint: true,
        max_width: 100,
        skip: crate::rules::Skip::NONE,
        usage: true,
    };

    fn script(root: &Path, relative: &str, kind: FileKind, text: &str) -> ScriptFile {
        let path = root.join(relative);
        std::fs::write(&path, text).expect("written");
        ScriptFile {
            kind,
            path,
            relative: PathBuf::from(relative),
            size: text.len() as u64,
        }
    }

    /// Processes `files` as the pass does.
    fn run(files: &[ScriptFile], settings: Settings) -> Vec<Outcome> {
        let sizes: Vec<u64> = files.iter().map(|file| file.size).collect();
        in_parallel(&sizes, |index| {
            files
                .get(index)
                .map(|file| process(file, settings))
                .unwrap_or_default()
        })
    }

    /// The outcome of running the pass on `file` alone.
    fn run_one(file: &ScriptFile, settings: Settings) -> Outcome {
        let mut outcomes = run(std::slice::from_ref(file), settings);
        assert_eq!(outcomes.len(), 1, "one outcome per file");
        outcomes.pop().expect("an outcome")
    }

    fn read(file: &ScriptFile) -> String {
        std::fs::read_to_string(&file.path).expect("read")
    }

    /// Each file goes through every action in order, is written once, and
    /// is linted as written.
    #[test]
    fn every_action_in_order() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let file = script(dir.path(), "d.txt", FileKind::Decisions, DECISION);
        let outcome = run_one(&file, EVERYTHING);
        assert_eq!(read(&file), DONE);
        let fixed = outcome.fixed.expect("fixed");
        assert_eq!(
            fixed.changes.iter().collect::<Vec<_>>(),
            [(Change::RedundantRemoved, 1)]
        );
        assert!(outcome.formatted.is_some());
        assert!(outcome.would_format.is_none(), "formatted text is checked");
        assert!(outcome.redundant.is_empty(), "the fixed text is linted");
        assert!(outcome.write_failure.is_none());
        assert_eq!(outcome.unfixed, 0);
    }

    /// Without `--fix` and `--format` nothing is written; the check and the
    /// lint see the file as it is.
    #[test]
    fn check_and_lint_leave_files_alone() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let file = script(dir.path(), "d.txt", FileKind::Decisions, DECISION);
        let outcome = run_one(
            &file,
            Settings {
                fix: false,
                format: false,
                ..EVERYTHING
            },
        );
        assert_eq!(read(&file), DECISION);
        assert!(outcome.fixed.is_none() && outcome.formatted.is_none());
        assert!(outcome.would_format.is_some());
        assert_eq!(outcome.redundant.len(), 1);
    }

    /// A file that cannot be written counts as neither fixed nor formatted,
    /// but as a failure of the actions that changed it; the check and lint
    /// see it as it is on disk.
    #[test]
    fn a_failed_write_leaves_the_file_as_it_was() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let file = script(dir.path(), "d.txt", FileKind::Decisions, DECISION);
        let mut permissions = std::fs::metadata(&file.path)
            .expect("metadata")
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file.path, permissions.clone()).expect("read-only");
        // A privileged user writes read-only files anyway.
        let writable = std::fs::OpenOptions::new()
            .append(true)
            .open(&file.path)
            .is_ok();
        let outcome = run_one(&file, EVERYTHING);
        let format_only = run_one(
            &file,
            Settings {
                fix: false,
                ..EVERYTHING
            },
        );
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "only undoes the read-only flag set above"
        )]
        permissions.set_readonly(false);
        std::fs::set_permissions(&file.path, permissions).expect("writable");
        if writable {
            return;
        }
        let failure = outcome.write_failure.expect("a failed write");
        assert!(failure.fixed && failure.formatted, "{failure:?}");
        assert!(outcome.fixed.is_none() && outcome.formatted.is_none());
        assert!(outcome.would_format.is_some());
        assert_eq!(outcome.redundant.len(), 1);
        assert_eq!(read(&file), DECISION);
        let failure = format_only.write_failure.expect("a failed write");
        assert!(!failure.fixed && failure.formatted, "{failure:?}");
    }

    /// Outcomes come in the order of the files, whatever their sizes. A file
    /// that cannot be read is left alone, as is one that does not parse,
    /// whose keys are read with jomini.
    #[test]
    fn outcomes_follow_the_files() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let events = "country_event = {\n\tid = e.2\n\ttitle = e.2.t\n}\n\n\
            country_event = {\n\tid = e.1\n\ttitle = e.1.t\n}\n";
        let unclosed =
            "country_event = {\n\tid = u.2\n}\ncountry_event = {\n\tid = u.1\n\ttitle = u.1.t\n";
        let missing = ScriptFile {
            kind: FileKind::Other,
            path: dir.path().join("missing.txt"),
            relative: PathBuf::from("missing.txt"),
            size: 0,
        };
        let files = [
            script(dir.path(), "a.txt", FileKind::Other, "x={a=b}\n"),
            script(dir.path(), "b.txt", FileKind::Events, events),
            script(dir.path(), "c.txt", FileKind::Events, unclosed),
            script(
                dir.path(),
                "d.txt",
                FileKind::Other,
                &"x = 1\n".repeat(1_000),
            ),
            missing,
        ];
        let outcomes = run(&files, EVERYTHING);
        let formatted: Vec<bool> = outcomes.iter().map(|o| o.formatted.is_some()).collect();
        assert_eq!(formatted, [true, true, false, false, false]);
        let keys: Vec<Vec<&str>> = outcomes
            .iter()
            .map(|outcome| outcome.keys.iter().map(|used| used.key.as_str()).collect())
            .collect();
        // The events are sorted before their keys are read.
        assert_eq!(
            keys,
            [
                vec![],
                vec!["e.1.t", "e.2.t"],
                vec!["u.1.t"],
                vec![],
                vec![]
            ]
        );
        let [_, _, unclosed_file, ..] = &files;
        assert_eq!(read(unclosed_file), unclosed);
    }

    /// Files that could finish last go first, largest first; the others
    /// are dealt out from across the list.
    #[test]
    fn big_files_first_then_the_rest_interleaved() {
        // 1,000 bytes in all: over 125 is big for 4 workers. The other 9
        // make runs of 3: [0, 2, 3], [5, 6, 8] and [9, 10, 11].
        let sizes = [10, 400, 10, 10, 200, 10, 10, 126, 10, 10, 10, 10, 184];
        assert_eq!(
            work_order(&sizes, 4),
            [1, 4, 12, 7, 0, 5, 9, 2, 6, 10, 3, 8, 11]
        );
        assert_eq!(work_order(&[], 4), Vec::<usize>::new());
        // Every file once, whatever the sizes and workers.
        for threads in [0, 1, 3, 24] {
            let sizes: Vec<u64> = (0..50).map(|size| size * size % 17).collect();
            let mut order = work_order(&sizes, threads);
            order.sort_unstable();
            assert_eq!(order, (0..50).collect::<Vec<_>>());
        }
    }

    /// Comments are reflowed last, where the other rules left them, and
    /// counted with their changes.
    #[test]
    fn reflows_comments_last() {
        let src = "cat = {\n\tdec = {\n\t\tcomplete_effect = {\n\t\t\tadd_political_power = 1\n\t\t}\n\t\t# The icon shows in the decision list, next to its name and cost, so pick one that reads well.\n\t\ticon = x\n\t}\n}\n";
        let (formatted, changes) = format_text(FileKind::Decisions, src, 60);
        assert_eq!(
            formatted,
            "cat = {\n\tdec = {\n\t\t# The icon shows in the decision list, next to its\n\t\t# name and cost, so pick one that reads well.\n\t\ticon = x\n\t\tcomplete_effect = { add_political_power = 1 }\n\t}\n}\n"
        );
        assert_eq!(
            changes.iter().collect::<Vec<_>>(),
            [
                (Change::BlocksJoined, 1),
                (Change::CommentsReflowed, 1),
                (Change::FieldsReordered, 1)
            ]
        );
        // Only the comment: the text is not otherwise formatted.
        let (again, changes) = format_text(
            FileKind::Other,
            "# a b c d e f g h i j k l m n o p q r s t u v w x y z\n",
            30,
        );
        assert_eq!(
            again,
            "# a b c d e f g h i j k l m n\n# o p q r s t u v w x y z\n"
        );
        assert_eq!(
            changes.iter().collect::<Vec<_>>(),
            [(Change::CommentsReflowed, 1)]
        );
        assert_eq!(
            format_text(FileKind::Decisions, &formatted, 60).0,
            formatted
        );
    }

    #[test]
    fn format_text_leaves_unparsable_text_alone() {
        let unclosed = "country_event = {\n\tid = u.2\n}\ncountry_event = {\n\tid = u.1\n";
        assert_eq!(format_text(FileKind::Events, unclosed, 100).0, unclosed);
        let (formatted, changes) = format_text(FileKind::Decisions, DECISION, 100);
        assert_ne!(formatted, DECISION);
        assert!(
            changes
                .iter()
                .any(|(change, _)| change == Change::FieldsReordered)
        );
    }

    /// For each `;`-separated root in `HEARTY_CORPUS`, formats every script
    /// file and checks that the result parses and that formatting it again
    /// changes nothing: the rules, run in order, settle in one run.
    ///
    /// Run with `cargo test --release pipeline::tests::corpus -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<root>;<root>;... pointing at HOI4 / mod directories"]
    #[expect(clippy::print_stdout, reason = "a corpus survey prints what it finds")]
    fn corpus_formatting_settles_in_one_run() {
        use rayon::prelude::*;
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
            let root = Path::new(root);
            let mut files = Vec::new();
            for dir in ["common", "events", "history"] {
                for entry in walkdir::WalkDir::new(root.join(dir))
                    .into_iter()
                    .filter_map(Result::ok)
                {
                    let path = entry.into_path();
                    if let Some(kind) = path
                        .strip_prefix(root)
                        .ok()
                        .and_then(crate::schema::file_kind)
                    {
                        files.push((path, kind));
                    }
                }
            }
            let results: Vec<(PathBuf, bool, Option<String>)> = files
                .par_iter()
                .filter_map(|(path, kind)| {
                    let text = std::fs::read_to_string(path).ok()?;
                    crate::cst::parse(&text).ok()?;
                    let (once, _) = format_text(*kind, &text, 100);
                    let problem = if crate::cst::parse(&once).is_err() {
                        Some("the formatted file doesn't parse".to_owned())
                    } else {
                        let (twice, changes) = format_text(*kind, &once, 100);
                        (twice != once).then(|| format!("a second run changes it: {changes:?}"))
                    };
                    Some((path.clone(), once != text, problem))
                })
                .collect();
            let changed = results.iter().filter(|(_, changed, _)| *changed).count();
            println!(
                "{}: {} files, {changed} changed",
                root.display(),
                results.len()
            );
            failures.extend(results.into_iter().filter_map(|(path, _, problem)| {
                problem.map(|problem| format!("{}: {problem}", path.display()))
            }));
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
