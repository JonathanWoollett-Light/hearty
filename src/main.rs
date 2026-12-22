#![forbid(unsafe_code)]
#![warn(clippy::pedantic)]
#![warn(clippy::restriction)]
#![allow(
    unknown_lints,
    reason = "The list below names lints of the clippy in rust-toolchain.toml, which CI runs; an older one lacks some."
)]
#![allow(
    clippy::single_call_fn,
    clippy::implicit_return,
    clippy::absolute_paths,
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::missing_trait_methods,
    clippy::unseparated_literal_suffix,
    clippy::separated_literal_suffix,
    clippy::blanket_clippy_restriction_lints,
    clippy::else_if_without_else,
    clippy::question_mark_used,              // conflicts with unwrap_used; ? is idiomatic
    clippy::missing_docs_in_private_items,   // binary crate, no public API to document
    clippy::shadow_reuse,                    // intentional re-binding of `keys` after filtering
    clippy::shadow_unrelated,                // `_` reuse across nested loop levels is fine
    clippy::arithmetic_side_effects,         // checked arithmetic everywhere would be noise
    clippy::integer_division,                // intentional integer division in fmt_commas
    clippy::integer_division_remainder_used, // intentional modulo in fmt_commas
    clippy::non_ascii_literal,               // ⋮ truncation indicator is intentional
    clippy::use_debug,                       // Duration's Debug IS the human-readable format
    clippy::min_ident_chars,                 // |s| closure params are idiomatic Rust
    clippy::unwrap_in_result,                // unwrap_used already covers this
    clippy::as_conversions,                  // usize→u64 cast is safe on all target platforms
    clippy::pattern_type_mismatch,           // match ergonomics are idiomatic Rust
    clippy::doc_markdown,                    // displaydoc format strings use {field} syntax, not code
    clippy::too_many_lines,                  // line counts are a noisy proxy for complexity
    clippy::inline_modules,                  // each file's unit tests are in an inline `mod tests`
    clippy::rest_pattern_accessible_field,   // conflicts with unneeded_field_pattern
    reason = "Mitigates excessive and sometimes conflicting warnings from `clippy::restriction`."
)]

mod baseline;
mod cst;
mod docs;
mod field_order;
mod files;
mod focus_grid;
mod game;
mod index;
mod inline;
mod keys;
mod layout;
mod lint;
mod loc_file;
mod localisation;
mod logic;
mod misread;
mod pipeline;
mod redundant;
mod reflow;
mod report;
mod rules;
mod schema;
mod simplify;
mod sort;
mod timings;
mod unused;
mod version;
mod walk;

use clap::Parser;
use files::ScriptFile;
use localisation::LocFile;
use miette::{Diagnostic, NamedSource, SourceSpan};
use pipeline::{Outcome, Settings, WriteFailure};
use rayon::prelude::*;
use report::{FileChange, Verb};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The environment variable that, set to anything but `0`, makes hearty
/// print in colour even when its output is not a terminal (as clap does for
/// `--help`), unless [`NO_COLOR_VAR`] is set.
const FORCE_COLOR_VAR: &str = "CLICOLOR_FORCE";

/// Max number of diagnostics of each lint to print before truncating with ⋮.
const MAX_MISSING: u64 = 10;

/// The environment variable that, set to anything but an empty value, turns
/// colour off (see <https://no-color.org>).
const NO_COLOR_VAR: &str = "NO_COLOR";

/// mimalloc copes far better than the system allocator with every core
/// allocating at once, as the script pass does.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Debug, thiserror::Error)]
enum AppError {
    #[error("failed to read the baseline {0}: {1}")]
    BaselineRead(std::path::PathBuf, String),
    #[error("--baseline and --write-baseline need the lint: add --lint")]
    BaselineWithoutLint,
    #[error("failed to write the baseline {0}: {1}")]
    BaselineWrite(std::path::PathBuf, std::io::Error),
    #[error("failed to write the flamegraph: {0}")]
    Flamegraph(std::io::Error),
    #[error("formatting check failed: one or more files would be reformatted")]
    FormatDrift,
    #[error("lint found {0} problem(s)")]
    LintFindings(u64),
    #[error("{0} is not a mod directory (no descriptor.mod found)")]
    NotModDir(std::path::PathBuf),
    #[error("failed to render diagnostic: {0}")]
    ReportRender(#[from] std::fmt::Error),
    #[error("failed to write {0} file(s)")]
    WriteFailed(usize),
}

#[derive(Debug, Hash, PartialEq, Eq, Clone, Copy, clap::ValueEnum, PartialOrd, Ord)]
#[clap(rename_all = "snake_case")]
enum Language {
    BrazilianPortuguese,
    Chinese,
    English,
    French,
    German,
    Japanese,
    Korean,
    Polish,
    Russian,
    Spanish,
}

impl Language {
    /// Every language, in the order of `--all`.
    const ALL: [Self; 10] = [
        Self::BrazilianPortuguese,
        Self::Chinese,
        Self::English,
        Self::French,
        Self::German,
        Self::Japanese,
        Self::Korean,
        Self::Polish,
        Self::Russian,
        Self::Spanish,
    ];

    /// The language's name in localisation file names (`*l_<name>.yml`).
    const fn as_str(self) -> &'static str {
        match self {
            Self::BrazilianPortuguese => "braz_por",
            Self::Chinese => "simp_chinese",
            Self::English => "english",
            Self::French => "french",
            Self::German => "german",
            Self::Japanese => "japanese",
            Self::Korean => "korean",
            Self::Polish => "polish",
            Self::Russian => "russian",
            Self::Spanish => "spanish",
        }
    }
}

#[derive(Debug, Clone, Parser)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "fields are independent CLI flags, not a state machine"
)]
struct Args {
    /// Check all languages.
    #[arg(long, conflicts_with = "lang")]
    all: bool,

    /// Hide the lint's findings recorded in FILE by --write-baseline, so
    /// only new ones are reported and fail the run. A finding is matched by
    /// its rule, its file and what it is about, not its line.
    #[arg(long, value_name = "FILE")]
    baseline: Option<std::path::PathBuf>,

    /// Verify formatting without modifying files; exits non-zero on drift.
    #[arg(long)]
    check: bool,

    /// Automatically fix lint findings that support it (e.g. remove fields
    /// set to their default value).
    #[arg(long)]
    fix: bool,

    /// Write an SVG flamegraph of where the run's time went to FILE: each
    /// frame's width is the time threads spent in that part (see --timings).
    #[arg(long, value_name = "FILE")]
    flamegraph: Option<std::path::PathBuf>,

    /// Apply formatting across all supported file types.
    #[arg(long)]
    format: bool,

    /// Hearts of Iron IV's folder. The lints count what the base game
    /// defines (localisation keys, events, ideas, scripted triggers, ...) as
    /// defined, since a mod may use it, and look triggers, effects and
    /// localisation commands up in its documentation. Defaults to
    /// HEARTY_GAME_DIR, else the game's folder in a Steam library; an empty
    /// value leaves the base game out, and with it the lints of names.
    #[arg(long, value_name = "DIR")]
    game_dir: Option<std::path::PathBuf>,

    /// Languages to check. May be repeated: --lang english --lang german.
    /// Defaults to english if neither --lang nor --all is given.
    #[arg(long, value_enum, conflicts_with = "all")]
    lang: Vec<Language>,

    /// Run linting checks. Enabled by default when no action flag is given.
    #[arg(long)]
    lint: bool,

    /// Maximum line width (tabs count as 4 columns). Formatting joins a short
    /// block onto one line only if the line fits, and rewraps comments of
    /// prose with a line wider than this.
    #[arg(long, default_value_t = 100, value_name = "COLUMNS")]
    max_width: usize,

    /// Path to the mod directory. Defaults to the current directory.
    #[arg(default_value = ".")]
    path: std::path::PathBuf,

    /// Print the rules and options as JSON, for the rules site in `docs/`,
    /// and exit (see `src/docs.rs`).
    #[arg(long, hide = true)]
    rules_json: bool,

    /// Rules not to run, named as the rules site names them: lints and
    /// formatting rules. List several, or repeat it: --skip indent bare_word,
    /// --skip indent,bare_word or --skip indent --skip bare_word.
    #[arg(long, value_name = "RULE", num_args = 1.., value_delimiter = ',', value_parser = rule_id)]
    skip: Vec<String>,

    /// Print a breakdown of where the run's time went to stderr: for each
    /// part (action, file, formatter rule, parse, lint step), the time
    /// threads spent in it summed over threads, its calls and its share.
    #[arg(long)]
    timings: bool,

    /// Record the lint's findings in FILE, for --baseline, and exit
    /// successfully whatever they are.
    #[arg(long, value_name = "FILE")]
    write_baseline: Option<std::path::PathBuf>,
}

impl Args {
    /// Returns the actions to run after applying the defaulting rule: if no
    /// action flag is set, `--lint` is implicitly enabled; otherwise only the
    /// explicitly set flags are enabled.
    const fn actions(&self) -> Actions {
        if self.lint || self.format || self.check || self.fix {
            Actions {
                check: self.check,
                fix: self.fix,
                format: self.format,
                lint: self.lint,
            }
        } else {
            Actions {
                check: false,
                fix: false,
                format: false,
                lint: true,
            }
        }
    }

    /// The languages to check, sorted and without repeats.
    fn active_languages(&self) -> Vec<Language> {
        let mut languages = if self.all {
            Language::ALL.to_vec()
        } else if self.lang.is_empty() {
            vec![Language::English]
        } else {
            self.lang.clone()
        };
        languages.sort_unstable();
        languages.dedup();
        languages
    }

    /// The rules `--skip` names.
    fn skipped(&self) -> rules::Skip {
        rules::Skip::parse(self.skip.iter().map(String::as_str)).unwrap_or_default()
    }
}

/// "{key}" not localised in: {missing_langs}.
#[derive(displaydoc::Display, Debug, Diagnostic)]
#[diagnostic(severity(warning))]
struct MissingLocalisation {
    /// The localisation key.
    key: String,
    /// Languages missing this key, comma-separated.
    missing_langs: String,
    /// Byte span of the key in the source file.
    #[label("missing localisation")]
    span: SourceSpan,
    /// Source file containing the key reference.
    #[source_code]
    src: NamedSource<Arc<str>>,
}

impl std::error::Error for MissingLocalisation {}

/// `{text}` has no effect: {explanation}.
#[derive(displaydoc::Display, Debug, Diagnostic)]
#[diagnostic(severity(warning))]
struct RedundantField {
    /// Why the field has no effect.
    explanation: &'static str,
    #[help]
    help: Option<&'static str>,
    #[label("redundant")]
    span: SourceSpan,
    #[source_code]
    src: NamedSource<Arc<str>>,
    /// The field as written, whitespace collapsed.
    text: String,
}

impl std::error::Error for RedundantField {}

/// A finding of a script lint (see [`lint::Lint`]), drawn with its rule's id
/// as its code.
#[derive(Debug)]
struct LintFinding {
    help: Option<String>,
    id: &'static str,
    message: String,
    span: SourceSpan,
    src: NamedSource<Arc<str>>,
}

impl std::fmt::Display for LintFinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LintFinding {}

impl Diagnostic for LintFinding {
    fn code<'diag>(&'diag self) -> Option<Box<dyn std::fmt::Display + 'diag>> {
        Some(Box::new(self.id))
    }

    fn help<'diag>(&'diag self) -> Option<Box<dyn std::fmt::Display + 'diag>> {
        self.help
            .as_ref()
            .map(|help| Box::new(help) as Box<dyn std::fmt::Display>)
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = miette::LabeledSpan> + '_>> {
        Some(Box::new(std::iter::once(
            miette::LabeledSpan::new_with_span(None, self.span),
        )))
    }

    fn severity(&self) -> Option<miette::Severity> {
        Some(miette::Severity::Warning)
    }

    fn source_code(&self) -> Option<&dyn miette::SourceCode> {
        Some(&self.src)
    }
}

/// Which actions a run performs; see [`Args::actions`].
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "fields are independent CLI actions, not a state machine"
)]
struct Actions {
    check: bool,
    fix: bool,
    format: bool,
    lint: bool,
}

/// What processing one file of the pass produced.
#[derive(Debug, Default)]
enum Done {
    /// What a file of the base game defines.
    Game(index::GameFile),
    /// The keys a localisation file defines.
    Localisation(Vec<Box<str>>),
    #[default]
    Nothing,
    Script(Box<Outcome>),
    /// The words of a text file that isn't a script (see [`unused`]).
    Words(unused::Words),
}

/// What the lint needs besides the script pass's outcomes.
struct LintInputs<'run> {
    /// The baseline to hide findings of, and to write, if any.
    baseline: baseline::Gate,
    /// The keys each file of `localisation` defines.
    defined: Vec<Vec<Box<str>>>,
    /// The base game's definitions, if it was read.
    definitions: Option<index::Game>,
    /// The base game's folder, if found.
    game: Option<std::path::PathBuf>,
    /// The checked languages.
    languages: &'run [Language],
    /// The localisation files of the checked languages, the mod's and then
    /// the base game's.
    localisation: &'run [LocFile],
    /// The rules `--skip` turns off.
    skip: rules::Skip,
    /// The version check of `descriptor.mod`, running on its own thread.
    version: std::thread::JoinHandle<version::Report>,
    /// The words of the mod's text files besides its scripts and
    /// localisation (see [`files::usage`]), when the game was read.
    words: Vec<unused::Words>,
    /// Where to write the baseline, if anywhere.
    write_baseline: Option<&'run std::path::Path>,
}

/// What [`unused_localisation`] needs: the fields of [`LintInputs`] of the
/// same names.
struct Usage<'run> {
    defined: &'run [Vec<Box<str>>],
    definitions: Option<&'run index::Game>,
    game: Option<&'run std::path::Path>,
    languages: &'run [Language],
    localisation: &'run [LocFile],
    words: &'run [unused::Words],
}

/// A missing localisation to print: the key, the file defining it (an index
/// into the script files), where, and the languages it is missing from.
type MissingKey<'run> = (&'run str, usize, Option<cst::Span>, String);

/// `id` if it names a rule `--skip` can skip, else why not.
fn rule_id(id: &str) -> Result<String, String> {
    if rules::Skip::parse([id]).is_ok() {
        return Ok(id.to_owned());
    }
    let hint = if std::path::Path::new(id).is_dir() {
        " (to give the mod's folder after --skip, put `--` before it)"
    } else {
        ""
    };
    Err(format!(
        "no rule is named `{id}`{hint}; the rules are {}",
        rules::Skip::ids().join(", ")
    ))
}

fn fmt_commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn inner_main() -> Result<(), AppError> {
    let start = std::time::Instant::now();
    let args = Args::parse();
    if args.rules_json {
        print!("{}", docs::rules_json());
        return Ok(());
    }
    // Only a profiled run installs a subscriber: without one, every span
    // callsite is disabled and costs next to nothing.
    let profiler = if args.timings || args.flamegraph.is_some() {
        timings::Profiler::install(start)
    } else {
        None
    };
    let result = run(&args, start);
    // Report timings even when the actions found problems, as a lint run
    // with findings is still worth profiling; the actions' error wins.
    let reported = profiler.map_or(Ok(()), |profiler| {
        profiler
            .finish(args.timings, args.flamegraph.as_deref())
            .map_err(AppError::Flamegraph)
    });
    result.and(reported)
}

/// Prints the lint's findings: `descriptor.mod`'s version check, missing
/// localisations and redundant fields. `report` is the span of the report.
fn lint(
    files: &[ScriptFile],
    outcomes: &[Outcome],
    inputs: LintInputs<'_>,
    report: &tracing::Span,
) -> Result<(), AppError> {
    // Joined outside any span: waiting for the check is not work.
    if let Ok(version) = inputs.version.join() {
        print!("{}", version.stdout);
        eprint!("{}", version.stderr);
    }
    let mut baseline_gate = inputs.baseline;
    let path_of = |index: usize| {
        files
            .get(index)
            .map_or(std::path::Path::new(""), |file| file.relative.as_path())
    };
    let skip_missing = inputs.skip.rule(rules::Rule::MissingLocalisation);
    let skip_redundant = inputs.skip.rule(rules::Rule::RedundantFields);

    // The keys the scripts use, each with the file (in path order) and
    // place that first defines it: every use in path order, then source
    // order, stably sorted by key, keeping each key's first use. (A serial
    // `BTreeMap` of the ~70k keys of a large mod took a tenth of a lint.)
    let mut things: Vec<(&str, usize, Option<cst::Span>)> = outcomes
        .iter()
        .enumerate()
        .flat_map(|(index, outcome)| {
            outcome
                .keys
                .iter()
                .map(move |used| (used.key.as_str(), index, used.span))
        })
        .collect();
    if skip_missing {
        things.clear();
    }
    things.par_sort_by(|a, b| a.0.cmp(b.0));
    things.dedup_by(|later, first| later.0 == first.0);
    let wanted: Vec<&str> = things.iter().map(|&(key, ..)| key).collect();
    let masks = localisation::defined(
        &wanted,
        inputs.localisation,
        &inputs.defined,
        &tracing::info_span!(parent: report, "missing keys"),
    );
    let mut missing = 0_u64;
    let mut shown: Vec<MissingKey<'_>> = Vec::new();
    report.in_scope(|| {
        let _span = tracing::info_span!("missing keys").entered();
        for (&(key, file, span), mask) in things.iter().zip(masks) {
            let missing_langs: Vec<&str> = inputs
                .languages
                .iter()
                .enumerate()
                .filter(|&(bit, _)| (mask >> bit) & 1 == 0)
                .map(|(_, language)| language.as_str())
                .collect();
            if missing_langs.is_empty()
                || !baseline_gate.admit(rules::Rule::MissingLocalisation.id(), path_of(file), key)
            {
                continue;
            }
            missing += 1;
            if missing <= MAX_MISSING {
                shown.push((key, file, span, missing_langs.join(", ")));
            }
        }
    });

    let redundant_findings: Vec<(usize, &redundant::Finding)> = outcomes
        .iter()
        .enumerate()
        .flat_map(|(index, outcome)| {
            outcome
                .redundant
                .iter()
                .map(move |finding| (index, finding))
        })
        .filter(|&(index, finding)| {
            baseline_gate.admit(
                rules::Rule::RedundantFields.id(),
                path_of(index),
                &finding.text,
            )
        })
        .collect();
    let redundant = redundant_findings.len() as u64;
    let fixable = redundant_findings
        .iter()
        .filter(|(_, finding)| finding.fix.is_some())
        .count() as u64;
    let shown_redundant: Vec<(usize, &redundant::Finding)> = redundant_findings
        .iter()
        .take(usize::try_from(MAX_MISSING).unwrap_or(usize::MAX))
        .copied()
        .collect();

    // The findings of the lints of the whole mod.
    let mut across: Vec<(usize, lint::Finding)> = report.in_scope(|| {
        let _span = tracing::info_span!("index").entered();
        let paths: Vec<&std::path::Path> =
            files.iter().map(|file| file.relative.as_path()).collect();
        let indexes: Vec<&index::FileIndex> =
            outcomes.iter().map(|outcome| &outcome.index).collect();
        index::check(&paths, &indexes, inputs.definitions.as_ref())
    });
    across.retain(|(_, finding)| !inputs.skip.lint(finding.lint));
    let usage = Usage {
        defined: &inputs.defined,
        definitions: inputs.definitions.as_ref(),
        game: inputs.game.as_deref(),
        languages: inputs.languages,
        localisation: inputs.localisation,
        words: &inputs.words,
    };
    let unused = if inputs.skip.lint(lint::Lint::UnusedLocalisation) {
        Vec::new()
    } else {
        report.in_scope(|| {
            let _span = tracing::info_span!("unused localisation").entered();
            unused_localisation(files, outcomes, &usage)
        })
    };
    // The script lints' findings, by lint, file and place; the first
    // `MAX_MISSING` of each lint are shown.
    let mut lint_findings: Vec<(usize, &lint::Finding)> = outcomes
        .iter()
        .enumerate()
        .flat_map(|(index, outcome)| outcome.lints.iter().map(move |finding| (index, finding)))
        .chain(across.iter().map(|(index, finding)| (*index, finding)))
        .chain(unused.iter().map(|(index, finding)| (*index, finding)))
        .collect();
    lint_findings.sort_by_key(|&(file, finding)| {
        (
            finding.lint.is_localisation(),
            finding.lint,
            file,
            finding.span.start,
        )
    });
    // A baseline needs the text of each finding, so then every file with
    // one is read again; else only those of the findings shown.
    let mut texts: BTreeMap<usize, Arc<str>> = if baseline_gate.is_active() {
        let with_findings: BTreeSet<usize> = lint_findings.iter().map(|&(file, _)| file).collect();
        read_texts(files, with_findings, report)
    } else {
        BTreeMap::new()
    };
    if baseline_gate.is_active() {
        lint_findings.retain(|&(file, finding)| {
            let src = texts.get(&file).map_or("", |text| &**text);
            baseline_gate.admit(
                finding.lint.id(),
                path_of(file),
                &baseline::lint_text(&finding.message, src, finding.span),
            )
        });
    }
    let lint_problems = lint_findings.len() as u64;
    let localisation_problems = lint_findings
        .iter()
        .filter(|(_, finding)| finding.lint.is_localisation())
        .count() as u64;
    let lint_fixable = lint_findings
        .iter()
        .filter(|(_, finding)| finding.fix.is_some())
        .count() as u64;
    let mut shown_lints: Vec<(usize, &lint::Finding)> = Vec::new();
    let mut hidden_lints: Vec<(lint::Lint, u64)> = Vec::new();
    for group in lint_findings.chunk_by(|a, b| a.1.lint == b.1.lint) {
        let limit = usize::try_from(MAX_MISSING).unwrap_or(usize::MAX);
        shown_lints.extend(group.iter().take(limit).copied());
        if let (Some(&(_, first)), Some(more)) = (group.first(), group.len().checked_sub(limit))
            && more > 0
        {
            hidden_lints.push((first.lint, more as u64));
        }
    }

    // Only the files of the diagnostics printed are kept, read again here.
    let wanted: BTreeSet<usize> = shown
        .iter()
        .map(|&(_, file, ..)| file)
        .chain(shown_redundant.iter().map(|&(file, _)| file))
        .chain(shown_lints.iter().map(|&(file, _)| file))
        .filter(|file| !texts.contains_key(file))
        .collect();
    texts.extend(read_texts(files, wanted, report));

    report.in_scope(|| {
        let handler = report_handler();
        tracing::info_span!("missing keys").in_scope(|| {
            for (key, index, span, missing_langs) in shown {
                let (Some(file), Some(text)) = (files.get(index), texts.get(&index)) else {
                    continue;
                };
                let diag = MissingLocalisation {
                    key: key.to_owned(),
                    missing_langs,
                    span: key_span(text, key, span).into(),
                    // Named relative to the mod's folder, as every other
                    // diagnostic and summary names a file.
                    src: NamedSource::new(file.relative.display().to_string(), Arc::clone(text)),
                };
                let mut out = String::new();
                handler.render_report(&mut out, &diag)?;
                eprint!("{out}");
            }
            if missing > MAX_MISSING {
                eprintln!("⋮ ({} more not shown)", missing - MAX_MISSING);
            }
            match &inputs.game {
                Some(game) => println!(
                    "\nRead {} localisation files of the base game from {}.",
                    fmt_commas(
                        inputs
                            .localisation
                            .iter()
                            .filter(|file| file.game)
                            .count() as u64
                    ),
                    game.display()
                ),
                None => println!(
                    "\nThe base game was not read, so localisation keys only it defines are reported missing, and names (events, ideas, triggers, ...) aren't looked up (pass --game-dir or set {} to Hearts of Iron IV's folder).",
                    game::GAME_DIR_VAR
                ),
            }
            if !skip_missing {
                println!(
                    "Found {}/{} missing localisations.",
                    fmt_commas(missing),
                    fmt_commas(things.len() as u64)
                );
            }
            Ok::<(), AppError>(())
        })?;

        tracing::info_span!("redundant fields").in_scope(|| {
            for (index, finding) in shown_redundant {
                let (Some(file), Some(text)) = (files.get(index), texts.get(&index)) else {
                    continue;
                };
                let span = finding.span;
                let fits = text.get(span.start..span.end).is_some();
                let diag = RedundantField {
                    explanation: finding.explanation,
                    help: Some(if finding.fix.is_some() {
                        "remove it, or run `hearty --fix`"
                    } else {
                        "remove it (not auto-fixed because a comment would be lost)"
                    }),
                    span: if fits {
                        (span.start, span.end - span.start).into()
                    } else {
                        (0, 0).into()
                    },
                    src: NamedSource::new(file.relative.display().to_string(), Arc::clone(text)),
                    text: finding.text.clone(),
                };
                let mut out = String::new();
                handler.render_report(&mut out, &diag)?;
                eprint!("{out}");
            }
            if redundant > MAX_MISSING {
                eprintln!("⋮ ({} more not shown)", redundant - MAX_MISSING);
            }
            if !skip_redundant {
                println!(
                    "\nFound {} redundant fields ({} fixable with --fix).",
                    fmt_commas(redundant),
                    fmt_commas(fixable)
                );
            }
            Ok::<(), AppError>(())
        })?;

        tracing::info_span!("script lints").in_scope(|| {
            // Rendered on every core, and printed in order.
            let rendered: Vec<String> = shown_lints
                .par_iter()
                .map(|&(index, finding)| {
                    let (Some(file), Some(text)) = (files.get(index), texts.get(&index)) else {
                        return Ok(String::new());
                    };
                    let span = finding.span;
                    let fits = text.get(span.start..span.end).is_some();
                    let help = match (&finding.help, finding.fix.is_some()) {
                        (Some(help), true) => Some(format!("{help}, or run `hearty --fix`")),
                        (Some(help), false) => Some(help.clone()),
                        (None, true) => Some("run `hearty --fix`".to_owned()),
                        (None, false) => None,
                    };
                    let diag = LintFinding {
                        help,
                        id: finding.lint.id(),
                        message: finding.message.clone(),
                        span: if fits {
                            (span.start, span.end - span.start).into()
                        } else {
                            (0, 0).into()
                        },
                        src: NamedSource::new(
                            file.relative.display().to_string(),
                            Arc::clone(text),
                        ),
                    };
                    let mut out = String::new();
                    handler.render_report(&mut out, &diag)?;
                    Ok(out)
                })
                .collect::<Result<_, AppError>>()?;
            let mut hidden = hidden_lints.iter().peekable();
            for (position, (&(_, finding), out)) in shown_lints.iter().zip(rendered).enumerate() {
                eprint!("{out}");
                // After the last shown finding of a lint, how many more it has.
                let last_of_lint = shown_lints
                    .get(position + 1)
                    .is_none_or(|(_, next)| next.lint != finding.lint);
                if last_of_lint
                    && let Some(&&(lint, more)) = hidden.peek()
                    && lint == finding.lint
                {
                    eprintln!("⋮ ({} more {} not shown)", fmt_commas(more), lint.id());
                    hidden.next();
                }
            }
            println!(
                "Found {} script problems ({} fixable with --fix).",
                fmt_commas(lint_problems - localisation_problems),
                fmt_commas(lint_fixable)
            );
            println!(
                "Found {} problems in localisation files.",
                fmt_commas(localisation_problems)
            );
            Ok::<(), AppError>(())
        })
    })?;

    // The keys of every localisation file, millions with --all, took tens of
    // milliseconds to free one by one on this thread; the pool shares that.
    inputs.defined.into_par_iter().for_each(drop);

    if let Some(known) = &baseline_gate.known {
        println!(
            "Hid {} problems the baseline records.",
            fmt_commas(baseline_gate.hidden)
        );
        if known.len() > 0 {
            println!(
                "{} problems the baseline records no longer occur: run with --write-baseline to drop them.",
                fmt_commas(known.len() as u64)
            );
        }
    }
    if let (Some(found), Some(path)) = (&baseline_gate.found, inputs.write_baseline) {
        found
            .write(path)
            .map_err(|error| AppError::BaselineWrite(path.to_path_buf(), error))?;
        println!(
            "Wrote the {} problems found to the baseline {}.",
            fmt_commas(found.len() as u64),
            path.display()
        );
        return Ok(());
    }

    let problems = missing + redundant + lint_problems;
    if problems > 0 {
        Err(AppError::LintFindings(problems))
    } else {
        Ok(())
    }
}

/// The findings of `unused_localisation` (see [`unused`]), each with its
/// file's index in `files`: the keys the mod's localisation files of the
/// checked languages define that neither the mod uses nor the base game
/// defines. None unless the game was read, which defines many of the keys
/// mods override.
fn unused_localisation(
    files: &[ScriptFile],
    outcomes: &[Outcome],
    inputs: &Usage<'_>,
) -> Vec<(usize, lint::Finding)> {
    let Some(game) = inputs.definitions else {
        return Vec::new();
    };
    let checked: Vec<&str> = inputs
        .languages
        .iter()
        .map(|language| language.as_str())
        .collect();
    let keys: Vec<(usize, &str, cst::Span)> = files
        .iter()
        .zip(outcomes)
        .enumerate()
        .filter(|(_, (file, _))| {
            file.relative
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(localisation::language)
                .is_some_and(|language| checked.contains(&language))
        })
        .flat_map(|(index, (_, outcome))| {
            outcome
                .loc_keys
                .iter()
                .map(move |(key, span)| (index, &**key, *span))
        })
        .collect();
    let ideologies: Vec<&str> = outcomes
        .iter()
        .flat_map(|outcome| &outcome.index.defs)
        .filter(|def| def.kind == index::Kind::Ideology)
        .map(|def| &*def.name)
        .chain(game.names(index::Kind::Ideology))
        .collect();
    let first_game = inputs
        .localisation
        .iter()
        .position(|file| file.game)
        .unwrap_or(inputs.localisation.len());
    let game_defined = inputs.defined.get(first_game..).unwrap_or_default();
    // A key the game localises too is used by the game: the mod overrides
    // it. And the mod may build keys from it (`<TAG>_<equipment>_short`).
    let game_names = unused::Words::names(game_defined.iter().flatten().map(|key| &**key));
    let modifiers = inputs
        .game
        .map(unused::documented_modifiers)
        .unwrap_or_default();
    let used = unused::Used::new(
        outcomes
            .iter()
            .map(|outcome| &outcome.words)
            .chain(inputs.words)
            .chain([&game_names, &modifiers]),
        ideologies,
    );
    let mut findings = unused::check(&keys, &used);
    findings.sort_by_key(|(file, finding)| (*file, finding.span.start));
    findings
}

/// The text of each of `files` that `indices` name (indices into it), read
/// on every core. `report` is the span of the report.
fn read_texts(
    files: &[ScriptFile],
    indices: BTreeSet<usize>,
    report: &tracing::Span,
) -> BTreeMap<usize, Arc<str>> {
    indices
        .into_par_iter()
        .filter_map(|index| {
            let file = files.get(index)?;
            let _span = tracing::info_span!(parent: report, "read").entered();
            let text = std::fs::read_to_string(&file.path).unwrap_or_default();
            Some((index, Arc::from(text)))
        })
        .collect()
}

/// Where to point a missing key's diagnostic in `text`: at its definition if
/// that is where `span` says, else at its first appearance (or the start of
/// the file).
fn key_span(text: &str, key: &str, span: Option<cst::Span>) -> (usize, usize) {
    let offset = span
        .filter(|span| text.get(span.start..span.end) == Some(key))
        .map_or_else(|| text.find(key).unwrap_or(0), |span| span.start);
    if text.get(offset..offset + key.len()).is_some() {
        (offset, key.len())
    } else {
        (0, 0)
    }
}

fn main() -> Result<(), String> {
    inner_main().map_err(|err| format!("{err}"))
}

/// Prints the summaries of `--fix`, `--format` and `--check` (as `actions`
/// asks), and reports every file that could not be written. Returns whether
/// `--check` found drift, and how many files could not be written.
fn print_summaries(files: &[ScriptFile], outcomes: &[Outcome], actions: Actions) -> (bool, usize) {
    let mut write_failures = 0;
    for (file, outcome) in files.iter().zip(outcomes) {
        if let Some(failure) = &outcome.write_failure {
            eprintln!("failed to write {}: {}", file.path.display(), failure.error);
            write_failures += 1;
        }
    }
    let changes = |change: fn(&Outcome) -> Option<&FileChange>| -> Vec<FileChange> {
        outcomes.iter().filter_map(change).cloned().collect()
    };
    // How many files an action changed that could not be written.
    let unwritten = |lost: fn(&WriteFailure) -> bool| -> usize {
        outcomes
            .iter()
            .filter_map(|outcome| outcome.write_failure.as_ref())
            .filter(|&failure| lost(failure))
            .count()
    };
    if actions.fix {
        print!(
            "{}",
            report::summary(
                Verb::Fixed,
                &changes(|o| o.fixed.as_ref()),
                unwritten(|failure| failure.fixed)
            )
        );
        let unfixed: usize = outcomes.iter().map(|outcome| outcome.unfixed).sum();
        if unfixed > 0 {
            println!(
                "{} redundant field(s) left in place because removing them would delete a comment; run --lint to see them.",
                fmt_commas(unfixed as u64)
            );
        }
    }
    if actions.format {
        print!(
            "{}",
            report::summary(
                Verb::Formatted,
                &changes(|o| o.formatted.as_ref()),
                unwritten(|failure| failure.formatted)
            )
        );
    }
    let drift = actions.check && {
        let would_format = changes(|o| o.would_format.as_ref());
        print!("{}", report::summary(Verb::WouldFormat, &would_format, 0));
        !would_format.is_empty()
    };
    (drift, write_failures)
}

/// The handler rendering the lint's diagnostics: miette's default, which
/// draws in colour only when stdout and stderr are both terminals, except
/// that [`FORCE_COLOR_VAR`] forces colour (and Unicode) unless
/// [`NO_COLOR_VAR`] turns it off, as they do for clap's `--help`. CI logs
/// show colour, and the rules site shows the lint's real output.
fn report_handler() -> miette::GraphicalReportHandler {
    let set = |var: &str, off: &str| std::env::var_os(var).is_some_and(|value| value != off);
    if set(FORCE_COLOR_VAR, "0") && !set(NO_COLOR_VAR, "") {
        miette::GraphicalReportHandler::new_themed(miette::GraphicalTheme::unicode())
    } else {
        miette::GraphicalReportHandler::new()
    }
}

/// Runs the actions `args` asks for. Every script file is read once and
/// taken through the actions in order (fix, format, check, lint) in one
/// parallel pass, alongside loading the localisation; the results are then
/// printed in that order.
fn run(args: &Args, start: std::time::Instant) -> Result<(), AppError> {
    let actions = args.actions();
    let languages = args.active_languages();
    let skip = args.skipped();
    if !actions.lint && (args.baseline.is_some() || args.write_baseline.is_some()) {
        return Err(AppError::BaselineWithoutLint);
    }
    let baseline_gate = baseline::Gate {
        found: args
            .write_baseline
            .is_some()
            .then(baseline::Baseline::default),
        hidden: 0,
        known: args
            .baseline
            .as_deref()
            .map(|path| {
                let mut known = baseline::Baseline::read(path)
                    .map_err(|error| AppError::BaselineRead(path.to_path_buf(), error))?;
                known.forget_skipped(skip);
                Ok::<_, AppError>(known)
            })
            .transpose()?,
    };
    // The lint needs a `descriptor.mod`. Its version check may wait on the
    // network or steamcmd, so it starts now, on a thread of its own.
    let descriptor = actions
        .lint
        .then(|| std::fs::read_to_string(args.path.join("descriptor.mod")).ok())
        .flatten();
    // Without a `descriptor.mod` the lint fails at once, so the files are
    // only linted with one.
    let lint_files = descriptor.is_some();
    // The base game's localisation, minus the folders the mod replaces,
    // counts as the mod's.
    let game = lint_files
        .then(|| game::find(args.game_dir.as_deref()))
        .flatten()
        .map(|(dir, _)| dir);
    let replaced = descriptor
        .as_deref()
        .map(game::replaced_folders)
        .unwrap_or_default();
    let version = descriptor.map(|descriptor| version::spawn(descriptor, args.path.clone(), skip));

    let found = tracing::info_span!("find files");
    // The mod's localisation files are formatted and linted with its
    // scripts; the keys of those of the checked languages, and the game's,
    // are read besides for the missing localisations.
    let ((files, localisation_files), (colours, (mut game_files, documented))) = rayon::join(
        || {
            rayon::join(
                || {
                    let mut files = files::scripts(&args.path, &found);
                    if actions.format || actions.check || lint_files {
                        files.extend(files::localisation(&args.path, &found));
                        files.sort_by(|a, b| a.relative.cmp(&b.relative));
                    }
                    files
                },
                || {
                    if lint_files {
                        let mut files = localisation::files(&args.path, &languages, &found);
                        if let Some(game) = &game {
                            files.extend(localisation::game_files(
                                game, &languages, &replaced, &found,
                            ));
                        }
                        files
                    } else {
                        Vec::new()
                    }
                },
            )
        },
        || {
            rayon::join(
                || {
                    if lint_files {
                        let roots: Vec<&std::path::Path> = game
                            .iter()
                            .map(std::path::PathBuf::as_path)
                            .chain([args.path.as_path()])
                            .collect();
                        loc_file::colours(&roots, &found)
                    } else {
                        loc_file::Colours::VANILLA
                    }
                },
                || match &game {
                    Some(game) if lint_files => (
                        index::game_files(game, &replaced, &found),
                        index::documented(game),
                    ),
                    _ => (Vec::new(), Vec::new()),
                },
            )
        },
    );
    // The unused localisation needs the words of the mod's other text
    // files, and runs only with the game.
    let usage = game.is_some() && !skip.lint(lint::Lint::UnusedLocalisation);
    let usage_files = if usage {
        files::usage(&args.path, &files, &found)
    } else {
        Vec::new()
    };
    drop(found);
    index::drop_overridden(&mut game_files, &files);

    let settings = Settings {
        check: actions.check,
        colours,
        fix: actions.fix,
        format: actions.format,
        lint: lint_files,
        max_width: args.max_width,
        skip,
        usage,
    };
    // One pass over the script files and, alongside, the localisation
    // files, all on every core.
    let scripts = tracing::info_span!("scripts");
    let loading = lint_files.then(|| tracing::info_span!("localisation load"));
    let defining = tracing::info_span!("game definitions");
    let reading = tracing::info_span!("usage");
    let sizes: Vec<u64> = files
        .iter()
        .map(|file| file.size)
        .chain(localisation_files.iter().map(|file| file.size))
        .chain(game_files.iter().map(|file| file.size))
        .chain(usage_files.iter().map(|file| file.size))
        .collect();
    let done = pipeline::in_parallel(&sizes, |index| {
        if let Some(file) = files.get(index) {
            let _span =
                tracing::info_span!(parent: &scripts, "file", path = %file.relative.display())
                    .entered();
            Done::Script(Box::new(pipeline::process(file, settings)))
        } else if let (Some(file), Some(loading)) = (
            index
                .checked_sub(files.len())
                .and_then(|index| localisation_files.get(index)),
            &loading,
        ) {
            let _span =
                tracing::info_span!(parent: loading, "file", path = %file.relative.display())
                    .entered();
            Done::Localisation(localisation::load(file))
        } else if let Some(file) = index
            .checked_sub(files.len() + localisation_files.len())
            .and_then(|index| game_files.get(index))
        {
            let _span =
                tracing::info_span!(parent: &defining, "file", path = %file.relative.display())
                    .entered();
            Done::Game(index::game_file(file))
        } else if let Some(file) = index
            .checked_sub(files.len() + localisation_files.len() + game_files.len())
            .and_then(|index| usage_files.get(index))
        {
            let _span = tracing::info_span!(parent: &reading, "file", path = %file.path.display())
                .entered();
            let bytes = tracing::info_span!("read")
                .in_scope(|| std::fs::read(&file.path))
                .unwrap_or_default();
            Done::Words(tracing::info_span!("words").in_scope(|| unused::script_words(&bytes)))
        } else {
            Done::Nothing
        }
    });
    drop(scripts);
    drop(loading);
    drop(defining);
    drop(reading);
    let mut outcomes: Vec<Outcome> = Vec::with_capacity(files.len());
    let mut defined: Vec<Vec<Box<str>>> = Vec::with_capacity(localisation_files.len());
    let mut game_definitions: Vec<index::GameFile> = documented;
    let mut words: Vec<unused::Words> = Vec::with_capacity(usage_files.len());
    for result in done {
        match result {
            Done::Game(file) => game_definitions.push(file),
            Done::Localisation(keys) => defined.push(keys),
            Done::Nothing => {}
            Done::Script(outcome) => outcomes.push(*outcome),
            Done::Words(found) => words.push(found),
        }
    }

    let report = tracing::info_span!("report");
    let (drift, write_failures) = report.in_scope(|| {
        let _span = tracing::info_span!("summary").entered();
        print_summaries(&files, &outcomes, actions)
    });
    let linted = match version {
        _ if !actions.lint => Ok(()),
        None => Err(AppError::NotModDir(args.path.clone())),
        Some(version) => lint(
            &files,
            &outcomes,
            LintInputs {
                baseline: baseline_gate,
                defined,
                definitions: game.is_some().then(|| index::Game::new(game_definitions)),
                game,
                languages: &languages,
                localisation: &localisation_files,
                skip,
                version,
                words,
                write_baseline: args.write_baseline.as_deref(),
            },
            &report,
        ),
    };
    drop(report);

    if linted.is_ok() {
        println!("Finished in {:.2?}.", start.elapsed());
    }
    if write_failures > 0 {
        return Err(AppError::WriteFailed(write_failures));
    }
    linted?;
    if drift {
        return Err(AppError::FormatDrift);
    }
    Ok(())
}
