//! Baselines, for differential checking: `--write-baseline FILE` records the
//! lint's findings, and `--baseline FILE` hides those a later run finds
//! again, so only new ones are reported (and fail the run).
//!
//! A finding is recorded by its rule, its file (relative to the mod's
//! folder, with `/`) and a text that says what it is about without saying
//! where: the key of a missing or unused localisation, the field of a
//! redundant field, and otherwise the message and the start of the text at
//! fault, whitespace collapsed. So a finding stays known when lines are
//! added above it, its file's line endings change or its block moves; and
//! one that occurs several times in a file is matched by how many times.
//! Known findings are taken in the order the lint reports them.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// The format of the baseline file, written into it.
const FORMAT: u64 = 1;

/// The most characters of a finding's text kept in its fingerprint: a
/// finding about a whole event shouldn't change with every line of it.
const MAX_SNIPPET: usize = 80;

/// What identifies a finding: its rule, file and text (see the module
/// docs).
type Fingerprint = (String, String, String);

/// The findings a baseline file records, and how often each.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Baseline {
    counts: BTreeMap<Fingerprint, usize>,
}

impl Baseline {
    /// Forgets the findings of the rules `skip` turns off: a run that
    /// doesn't look for them neither hides nor misses them.
    pub fn forget_skipped(&mut self, skip: crate::rules::Skip) {
        self.counts.retain(|(rule, ..), _| !skip.has(rule));
    }

    /// How many findings it records.
    pub fn len(&self) -> usize {
        self.counts.values().sum()
    }

    /// The baseline in `path`, or why it can't be read.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        if value.get("hearty_baseline").and_then(Value::as_u64) != Some(FORMAT) {
            return Err(format!(
                "not a baseline of this version of hearty (no \"hearty_baseline\": {FORMAT})"
            ));
        }
        let mut counts = BTreeMap::new();
        for finding in value
            .get("findings")
            .and_then(Value::as_array)
            .ok_or("no \"findings\" list")?
        {
            let field = |name: &str| {
                finding
                    .get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("a finding has no \"{name}\""))
            };
            let count = finding
                .get("count")
                .and_then(Value::as_u64)
                .and_then(|count| usize::try_from(count).ok())
                .unwrap_or(1);
            *counts
                .entry((field("rule")?, field("file")?, field("text")?))
                .or_default() += count;
        }
        Ok(Self { counts })
    }

    /// Records a finding of `rule` in `file` about `text`.
    pub fn record(&mut self, rule: &str, file: &Path, text: &str) {
        *self
            .counts
            .entry(fingerprint(rule, file, text))
            .or_default() += 1;
    }

    /// Whether it records a finding of `rule` in `file` about `text` not yet
    /// taken, taking it if so.
    pub fn take(&mut self, rule: &str, file: &Path, text: &str) -> bool {
        let key = fingerprint(rule, file, text);
        match self.counts.get_mut(&key) {
            Some(count) if *count > 1 => {
                *count -= 1;
                true
            }
            Some(_) => {
                self.counts.remove(&key);
                true
            }
            None => false,
        }
    }

    /// Writes it to `path`, sorted, one finding to a line, so a baseline
    /// kept in git changes by the lines of the findings that changed.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut out = format!("{{\n  \"hearty_baseline\": {FORMAT},\n  \"findings\": [");
        for (index, ((rule, file, text), count)) in self.counts.iter().enumerate() {
            let mut finding = json!({ "rule": rule, "file": file, "text": text });
            if *count > 1
                && let Some(object) = finding.as_object_mut()
            {
                object.insert("count".to_owned(), json!(count));
            }
            out.push_str(if index == 0 { "\n    " } else { ",\n    " });
            out.push_str(&finding.to_string());
        }
        out.push_str(if self.counts.is_empty() {
            "]\n}\n"
        } else {
            "\n  ]\n}\n"
        });
        std::fs::write(path, out)
    }
}

/// Where the lint's findings go when a baseline is read or written: each
/// is recorded for the baseline written, and hidden if the baseline read
/// knows it.
#[derive(Debug, Default)]
pub struct Gate {
    /// The findings found, to write as a baseline.
    pub found: Option<Baseline>,
    /// How many findings were hidden.
    pub hidden: u64,
    /// The baseline read, less the findings found so far.
    pub known: Option<Baseline>,
}

impl Gate {
    /// Whether to report a finding of `rule` in `file` about `text`: not if
    /// the baseline read knows it. Either way, it is recorded for the
    /// baseline written.
    pub fn admit(&mut self, rule: &str, file: &Path, text: &str) -> bool {
        if let Some(found) = &mut self.found {
            found.record(rule, file, text);
        }
        let known = self
            .known
            .as_mut()
            .is_some_and(|known| known.take(rule, file, text));
        if known {
            self.hidden += 1;
        }
        !known
    }

    /// Whether a baseline is read or written, so that findings need their
    /// fingerprints.
    pub const fn is_active(&self) -> bool {
        self.found.is_some() || self.known.is_some()
    }
}

/// What identifies a finding of `rule` in `file` about `text`: `file` with
/// `/` between its parts, and `text` with its whitespace collapsed and cut
/// to [`MAX_SNIPPET`] characters.
fn fingerprint(rule: &str, file: &Path, text: &str) -> Fingerprint {
    let file = file
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let text: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_SNIPPET)
        .collect();
    (rule.to_owned(), file, text)
}

/// The text of a finding of a script or localisation lint, for its
/// fingerprint: its message, and the text at fault in `src`.
pub fn lint_text(message: &str, src: &str, span: crate::cst::Span) -> String {
    format!(
        "{message} | {}",
        src.get(span.start..span.end).unwrap_or_default()
    )
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::{Baseline, MAX_SNIPPET};
    use std::path::Path;

    #[test]
    fn findings_are_matched_by_rule_file_and_text_as_often_as_recorded() {
        let mut baseline = Baseline::default();
        let file = Path::new("events").join("a.txt");
        baseline.record("bare_word", &file, "a  b\r\nc");
        baseline.record("bare_word", &file, "a b c");
        assert_eq!(baseline.len(), 2);
        // Whitespace and path separators don't matter.
        assert!(baseline.take("bare_word", Path::new("events/a.txt"), "a b\nc"));
        assert!(baseline.take("bare_word", &file, "a b c"));
        assert!(
            !baseline.take("bare_word", &file, "a b c"),
            "taken twice already"
        );
        assert!(!baseline.take("misnamed", &file, "x"));
        assert_eq!(baseline.len(), 0);
    }

    #[test]
    fn long_texts_are_cut() {
        let mut baseline = Baseline::default();
        let long = "x".repeat(MAX_SNIPPET);
        baseline.record("rule", Path::new("f"), &format!("{long} first"));
        assert!(baseline.take("rule", Path::new("f"), &format!("{long} second")));
    }

    #[test]
    fn baselines_round_trip_through_their_file() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("baseline.json");
        let mut baseline = Baseline::default();
        Baseline::default().write(&path).unwrap();
        assert_eq!(Baseline::read(&path).unwrap(), baseline);
        baseline.record("b", Path::new("x/y.txt"), "say \"hi\"");
        baseline.record("a", Path::new("z.yml"), "k");
        baseline.record("a", Path::new("z.yml"), "k");
        baseline.write(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "{\n  \"hearty_baseline\": 1,\n  \"findings\": [\n    \
             {\"count\":2,\"file\":\"z.yml\",\"rule\":\"a\",\"text\":\"k\"},\n    \
             {\"file\":\"x/y.txt\",\"rule\":\"b\",\"text\":\"say \\\"hi\\\"\"}\n  ]\n}\n"
        );
        assert_eq!(Baseline::read(&path).unwrap(), baseline);
        std::fs::write(&path, "{\"findings\": []}").unwrap();
        assert!(
            Baseline::read(&path)
                .unwrap_err()
                .contains("not a baseline")
        );
    }
}
