//! The `unused_localisation` lint: keys the mod's localisation files define
//! that nothing uses.
//!
//! A key is used where its name is written. So every word of the mod's text
//! files outside `localisation/` is collected ([`script_words`]): its script
//! files, the files of those folders the script pass doesn't handle, and its
//! interface, music and tutorial files (see [`crate::files::usage`]), less
//! comments; and every `$KEY$` nested in a localisation value
//! ([`value_references`]). Words are compared in any case, and kept as
//! hashes, as a large mod writes millions of them.
//!
//! The game also builds keys from names ([`Used::is_used`]): `<focus>_desc`,
//! `<TAG>_ADJ`, `<TAG>_<ideology>_party_long`, `STATE_<id>`. And a mod builds
//! them as it runs: `custom_effect_tooltip = [ROOT.GetTag]_mobilised_tt`, or
//! `$NAME$_tt` in a scripted effect, which are kept as patterns. A key the
//! base game's localisation defines too is used by the game itself: the mod
//! overrides it. So the game's keys count as names, from which the mod may
//! build keys of its own, such as a country's name for a piece of the
//! game's equipment. Without the game, these can't be told, so the lint
//! only runs where hearty finds it.

use crate::cst::Span;
use crate::lint::{Finding, Lint};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// The last parts of a key the game builds from a name: `<focus>_desc`,
/// `<TAG>_DEF`, `<TAG>_<ideology>_party_long`, `<equipment>_short`,
/// `<building>_plural`, `<ideology>_noun`, `<achievement>_NAME`, and a
/// subject's name, `<TAG>_subject`.
const DERIVED: &[&str] = &[
    "adj", "def", "desc", "long", "name", "noun", "party", "plural", "short", "subject",
];

/// The prefixes of keys the game builds from names, lowercase: a game
/// rule's of `common/game_rules` (`RULE_<rule>`, `RULE_<rule>_<option>_DESC`,
/// `RULE_OPTION_<option>`, `RULE_GROUP_<group>`), a war's between two
/// countries (`WAR_NAME_<TAG>_<TAG>`, `CIVIL_WAR_NAME_<TAG>_<TAG>`) and a
/// country's divisions' (`UNIT_GENERIC_NAME_<TAG>`).
const ENGINE_PREFIXES: &[&str] = &[
    "civil_war_name_",
    "rule_",
    "rule_group_",
    "rule_option_",
    "unit_generic_name_",
    "war_name_",
];

/// The most country tags [`Used::is_tagged`] takes off the front of a key:
/// a subject's and its overlord's.
const MAX_TAGS: usize = 2;

/// The length of the shortest name a key may add any one part to and be
/// taken as built from it (`my_idea_tt` from `my_idea`). Shorter names are
/// most often country tags, which name a great many keys of their own
/// (`GER_rearmament`), so only [`DERIVED`] parts and ideologies are added
/// to them.
const MIN_STEM: usize = 4;

/// The fewest letters and digits a pattern must hold to be kept: `$A$_$B$`
/// would match nearly every key.
const MIN_PATTERN_LITERALS: usize = 3;

/// What a file uses: the hashes of its words (see [`hash`]), sorted and
/// without repeats, and the patterns of the names it builds, lowercase,
/// with `*` for what is built.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Words {
    pub hashes: Vec<u64>,
    pub patterns: Vec<Box<str>>,
}

impl Words {
    /// The words of `names`, each a word.
    pub fn names<'name, I>(names: I) -> Self
    where
        I: IntoIterator<Item = &'name str>,
    {
        let mut hashes: Vec<u64> = names
            .into_iter()
            .map(|name| hash(name.as_bytes()))
            .collect();
        hashes.par_sort_unstable();
        hashes.dedup();
        Self {
            hashes,
            patterns: Vec::new(),
        }
    }

    /// The words of `tokens`, each a word or, if it holds a `$PARAM$`,
    /// `[command]` or `@scope`, a pattern.
    fn of<'token, I>(tokens: I) -> Self
    where
        I: IntoIterator<Item = &'token [u8]>,
    {
        let mut words = Self::default();
        for token in tokens {
            if token
                .iter()
                .any(|byte| matches!(byte, b'$' | b'[' | b']' | b'@'))
            {
                words.patterns.extend(pattern(token));
            } else {
                words.hashes.push(hash(token));
            }
        }
        words.hashes.sort_unstable();
        words.hashes.dedup();
        words.patterns.sort_unstable();
        words.patterns.dedup();
        words
    }
}

/// Everything the mod uses, gathered from the [`Words`] of its files.
#[derive(Debug, Default)]
pub struct Used {
    /// The patterns not starting with `*`, by their first byte.
    by_first: HashMap<u8, Vec<Box<str>>>,
    /// The parts the game adds to a name to make a key (see [`DERIVED`]),
    /// with the ideologies of the mod and the game, lowercase.
    derived: HashSet<String>,
    /// Every word, sorted.
    hashes: Vec<u64>,
    /// Patterns starting with `*`.
    open: Vec<Box<str>>,
}

impl Used {
    /// Whether `word` (lowercase) is written somewhere.
    fn has(&self, word: &str) -> bool {
        self.hashes.binary_search(&hash(word.as_bytes())).is_ok()
    }

    /// Whether `key` (lowercase) is a name written with parts after it:
    /// parts the game adds (see [`DERIVED`]), `<idea>_desc` or
    /// `<TAG>_<ideology>_DEF`; or, if `any`, those and any one part of
    /// another kind among them, after a name of at least [`MIN_STEM`]
    /// characters (`my_idea_tt`, `RULE_<rule>_<option>_DESC`).
    fn is_built(&self, key: &str, any: bool) -> bool {
        key.match_indices('_').any(|(at, _)| {
            let (Some(stem), Some(rest)) = (key.get(..at), key.get(at + 1..)) else {
                return false;
            };
            !stem.is_empty() && self.has(stem) && self.is_tail(rest, any && stem.len() >= MIN_STEM)
        })
    }

    /// Whether `part` (lowercase) is a part the game adds to a name: one of
    /// [`DERIVED`], an ideology, or an autonomy state written in the mod,
    /// as a subject's name holds (`<TAG>_<OVERLORD>_autonomy_dominion`).
    fn is_derived(&self, part: &str) -> bool {
        self.derived.contains(part) || (part.starts_with("autonomy_") && self.has(part))
    }

    /// Whether `part` (lowercase) may be the one part of another kind in a
    /// tail (see [`Self::is_tail`]): a part with no `_`, or a name written
    /// (a game rule's option, `SOME_OPTION`).
    fn is_other_part(&self, part: &str) -> bool {
        !part.is_empty() && (!part.contains('_') || self.has(part))
    }

    /// Whether `key` (lowercase) is a name, or one the game builds with
    /// [`DERIVED`] parts, after up to `tags` country tags or other names
    /// with no `_`: the game looks for a country's own name for a piece of
    /// equipment (`<TAG>_<equipment>_short`), and a subject's for its
    /// overlord and autonomy (`<TAG>_<OVERLORD>_<autonomy>_DEF`).
    fn is_tagged(&self, key: &str, tags: usize) -> bool {
        let Some((tag, rest)) = key.split_once('_') else {
            return false;
        };
        tags > 0
            && !tag.is_empty()
            && self.has(tag)
            && (self.has(rest) || self.is_built(rest, false) || self.is_tagged(rest, tags - 1))
    }

    /// Whether `tail` (lowercase) is made of parts the game adds to a name
    /// (see [`DERIVED`]; an ideology may hold `_`, `radical_socialist`),
    /// with, if `any`, one part of another kind among them (see
    /// [`Self::is_other_part`]).
    fn is_tail(&self, tail: &str, any: bool) -> bool {
        if self.is_derived(tail) || (any && self.is_other_part(tail)) {
            return true;
        }
        tail.match_indices('_').any(|(at, _)| {
            let (Some(part), Some(rest)) = (tail.get(..at), tail.get(at + 1..)) else {
                return false;
            };
            if self.is_derived(part) {
                self.is_tail(rest, any)
            } else {
                any && self.is_other_part(part) && self.is_tail(rest, false)
            }
        })
    }

    /// Whether `key` is used (see the module docs): its name is written;
    /// it ends in a number that is (`STATE_12`, `VICTORY_POINTS_3360`); it
    /// is built from a name (see [`Self::is_built`]), maybe after country
    /// tags (see [`Self::is_tagged`]) or after a prefix of the game's (see
    /// [`ENGINE_PREFIXES`]); or a pattern matches it.
    pub fn is_used(&self, key: &str) -> bool {
        let key = key.to_ascii_lowercase();
        if self.has(&key) {
            return true;
        }
        let number = key.trim_end_matches(|c: char| c.is_ascii_digit());
        if number.len() < key.len()
            && !number.is_empty()
            && key
                .get(number.len()..)
                .is_some_and(|digits| self.has(digits))
        {
            return true;
        }
        if self.is_built(&key, true) || self.is_tagged(&key, MAX_TAGS) {
            return true;
        }
        let prefixed = ENGINE_PREFIXES.iter().any(|prefix| {
            key.strip_prefix(prefix).is_some_and(|rest| {
                self.has(rest) || self.is_built(rest, true) || self.is_tagged(rest, MAX_TAGS)
            })
        });
        if prefixed {
            return true;
        }
        let bytes = key.as_bytes();
        self.open
            .iter()
            .chain(
                bytes
                    .first()
                    .and_then(|first| self.by_first.get(first))
                    .into_iter()
                    .flatten(),
            )
            .any(|pattern| matches(pattern.as_bytes(), bytes))
    }

    /// What `files` use, with `ideologies`, the names of the mod's and the
    /// game's ideologies.
    pub fn new<'words, F, I>(files: F, ideologies: I) -> Self
    where
        F: IntoIterator<Item = &'words Words>,
        I: IntoIterator<Item = &'words str>,
    {
        let mut used = Self {
            derived: DERIVED
                .iter()
                .map(|&part| part.to_owned())
                .chain(ideologies.into_iter().map(str::to_ascii_lowercase))
                .collect(),
            ..Self::default()
        };
        let mut patterns: Vec<&str> = Vec::new();
        for words in files {
            used.hashes.extend_from_slice(&words.hashes);
            patterns.extend(words.patterns.iter().map(|pattern| &**pattern));
        }
        used.hashes.par_sort_unstable();
        used.hashes.dedup();
        patterns.sort_unstable();
        patterns.dedup();
        for pattern in patterns {
            match pattern.bytes().next() {
                Some(b'*') => used.open.push(pattern.into()),
                Some(first) => used.by_first.entry(first).or_default().push(pattern.into()),
                None => {}
            }
        }
        used
    }
}

/// The modifiers the game documents in `documentation/modifiers_documentation.md`
/// in `game`, its folder, each of which it shows by its name: the names as
/// words, and families written with a placeholder,
/// `module_<EquipmentModule>_design_cost_factor`, as patterns. None if the
/// file can't be read.
pub fn documented_modifiers(game: &std::path::Path) -> Words {
    let text = std::fs::read_to_string(
        game.join("documentation")
            .join("modifiers_documentation.md"),
    )
    .unwrap_or_default();
    let mut words = Words::default();
    for line in text.lines() {
        let Some(heading) = line.strip_prefix("## ") else {
            continue;
        };
        // `<span id=".."></span>name`
        let name = heading
            .rsplit_once("</span>")
            .map_or(heading, |(_, name)| name)
            .trim();
        if name.is_empty() || name.contains(' ') {
            continue;
        }
        if name.contains('<') {
            let mut out = String::new();
            let mut rest = name;
            while let Some((before, after)) = rest.split_once('<') {
                out.push_str(before);
                out.push('*');
                rest = after.split_once('>').map_or("", |(_, after)| after);
            }
            out.push_str(rest);
            let literals = out.bytes().filter(u8::is_ascii_alphanumeric).count();
            if literals >= MIN_PATTERN_LITERALS {
                words.patterns.push(out.to_ascii_lowercase().into());
            }
        } else {
            words.hashes.push(hash(name.as_bytes()));
        }
    }
    words.hashes.sort_unstable();
    words.hashes.dedup();
    words.patterns.sort_unstable();
    words.patterns.dedup();
    words
}

/// A 64-bit FNV-1a hash of `word` in lowercase. Two words colliding would
/// only hide an unused key.
pub fn hash(word: &[u8]) -> u64 {
    word.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Whether `byte` separates the words of a script file.
const fn separates(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'=' | b'{'
                | b'}'
                | b'"'
                | b'<'
                | b'>'
                | b'!'
                | b','
                | b';'
                | b'('
                | b')'
                | b'|'
                | b':'
                | b'/'
                | b'\\'
        )
}

/// The words of `text`, a script, interface or other text file: what
/// [`separates`] leaves, less comments (from a `#` outside quotes to the
/// end of its line).
pub fn script_words(text: &[u8]) -> Words {
    let mut tokens: Vec<&[u8]> = Vec::new();
    let mut quoted = false;
    let mut start: Option<usize> = None;
    let mut index = 0;
    while let Some(&byte) = text.get(index) {
        let comment = byte == b'#' && !quoted;
        if byte == b'#' || separates(byte) {
            if let Some(from) = start.take() {
                tokens.extend(text.get(from..index));
            }
            if byte == b'"' {
                quoted = !quoted;
            } else if byte == b'\n' {
                // A quote left open doesn't run past its line in practice,
                // and must not hide the rest of the file.
                quoted = false;
            }
            if comment {
                index = text
                    .get(index..)
                    .and_then(|rest| rest.iter().position(|&byte| byte == b'\n'))
                    .map_or(text.len(), |end| index + end);
                continue;
            }
        } else if start.is_none() {
            start = Some(index);
        }
        index += 1;
    }
    if let Some(from) = start {
        tokens.extend(text.get(from..));
    }
    Words::of(tokens)
}

/// The keys `values` (localisation values) nest with `$KEY$`, or
/// `$KEY|Y$` with a format.
pub fn value_references<'value, I>(values: I) -> Words
where
    I: IntoIterator<Item = &'value str>,
{
    let mut tokens: Vec<&[u8]> = Vec::new();
    for value in values {
        let mut parts = value.split('$');
        // Between each pair of `$`s.
        parts.next();
        while let (Some(inside), Some(_)) = (parts.next(), parts.next()) {
            let key = inside.split('|').next().unwrap_or_default();
            if !key.is_empty() && !key.contains(char::is_whitespace) {
                tokens.push(key.as_bytes());
            }
        }
    }
    Words::of(tokens)
}

/// `token` as a pattern, lowercase: each `$PARAM$`, `[command]` and
/// `@scope` becomes `*`. `None` if too little of it is written (see
/// [`MIN_PATTERN_LITERALS`]).
fn pattern(token: &[u8]) -> Option<Box<str>> {
    let mut out = String::new();
    let mut literals = 0_usize;
    let mut rest = token;
    let star = |out: &mut String| {
        if !out.ends_with('*') {
            out.push('*');
        }
    };
    while let Some((&byte, after)) = rest.split_first() {
        rest = match byte {
            b'$' => {
                star(&mut out);
                after
                    .iter()
                    .position(|&byte| byte == b'$')
                    .map_or(&[], |end| after.get(end + 1..).unwrap_or_default())
            }
            b'[' => {
                star(&mut out);
                after
                    .iter()
                    .position(|&byte| byte == b']')
                    .map_or(&[], |end| after.get(end + 1..).unwrap_or_default())
            }
            b'@' => {
                star(&mut out);
                let name = after
                    .iter()
                    .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
                    .unwrap_or(after.len());
                after.get(name..).unwrap_or_default()
            }
            // A `]` that closes nothing.
            b']' => after,
            _ => {
                literals += usize::from(byte.is_ascii_alphanumeric());
                out.push(char::from(byte.to_ascii_lowercase()));
                after
            }
        };
    }
    (literals >= MIN_PATTERN_LITERALS && out.is_ascii()).then(|| out.into())
}

/// Whether `text` matches `pattern`, in which `*` stands for any text.
fn matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    // The last `*` seen, and where in `text` its match ends so far.
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(&byte) if text.get(t) == Some(&byte) => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((star, end)) => {
                    p = star + 1;
                    t = end + 1;
                    backtrack = Some((star, end + 1));
                }
                None => return false,
            },
        }
    }
    pattern
        .get(p..)
        .unwrap_or_default()
        .iter()
        .all(|&byte| byte == b'*')
}

/// The findings of the lint: each of `keys` (each a file's index, the key
/// and where it is defined) that `used` doesn't use.
pub fn check(keys: &[(usize, &str, Span)], used: &Used) -> Vec<(usize, Finding)> {
    keys.par_iter()
        .filter(|&&(_, key, _)| !used.is_used(key))
        .map(|&(file, key, span)| {
            (
                file,
                Finding::new(
                    Lint::UnusedLocalisation,
                    span,
                    format!("nothing uses the localisation key `{key}`"),
                )
                .help("remove it, or use it where it was meant to be shown"),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Used, Words, hash, matches, pattern, script_words, value_references};

    /// What `script` (a script file) and `values` (localisation values) use,
    /// with the ideology `communism`.
    fn used(script: &str, values: &[&str]) -> Used {
        let files = [
            script_words(script.as_bytes()),
            value_references(values.iter().copied()),
        ];
        Used::new(&files, ["communism", "radical_socialist"])
    }

    #[test]
    fn words_skip_comments_but_not_quoted_hashes() {
        let words = script_words(b"a = b # c\nd = \"e # f\" g\r\n#h\ni");
        let expected: Vec<u64> = {
            let mut hashes: Vec<u64> = ["a", "b", "d", "e", "f", "g", "i"]
                .iter()
                .map(|word| hash(word.as_bytes()))
                .collect();
            hashes.sort_unstable();
            hashes
        };
        assert_eq!(words.hashes, expected);
        assert_eq!(words.patterns, Vec::<Box<str>>::new());
    }

    #[test]
    fn built_names_are_patterns() {
        assert_eq!(
            pattern(b"[ROOT.GetTag]_Mobilised_tt").as_deref(),
            Some("*_mobilised_tt")
        );
        assert_eq!(pattern(b"my_$NAME$_tt").as_deref(), Some("my_*_tt"));
        assert_eq!(pattern(b"flag_@ROOT").as_deref(), Some("flag_*"));
        assert_eq!(pattern(b"$A$$B$_x").as_deref(), None, "too little written");
        assert_eq!(pattern(b"$A$_$B$"), None);
        let words = script_words(b"custom_effect_tooltip = \"[ROOT.GetTag]_tt_x\"");
        assert_eq!(words.patterns, ["*_tt_x".into()]);
    }

    #[test]
    fn patterns_match() {
        for (pattern, text, expected) in [
            ("*_tt", "ger_tt", true),
            ("*_tt", "ger_tt_x", false),
            ("my_*_tt", "my_a_b_tt", true),
            ("my_*", "my_", true),
            ("a*b*c", "aXbYbc", true),
            ("a*b*c", "aXbYb", false),
            ("abc", "abc", true),
        ] {
            assert_eq!(
                matches(pattern.as_bytes(), text.as_bytes()),
                expected,
                "{pattern} {text}"
            );
        }
    }

    #[test]
    fn nested_keys_are_used() {
        let words = value_references(["See $KEY_A$ and $KEY_B|Y$, $ broken", "$"]);
        let mut expected = vec![hash(b"key_a"), hash(b"key_b")];
        expected.sort_unstable();
        assert_eq!(
            words,
            Words {
                hashes: expected,
                patterns: Vec::new()
            }
        );
    }

    #[test]
    fn keys_written_or_built_are_used() {
        let used = used(
            "focus = { id = MY_FOCUS }\nGER = \"countries/Germany.txt\"\nSOV = x\n\
             game_rule = { name = MY_RULE option = { name = SOME_OPTION } }\n\
             autonomy_state = { id = autonomy_dominion }\n\
             custom_effect_tooltip = \"[ROOT.GetTag]_mobilised_tt\"\nid = 12\n\
             effect = { custom_effect_tooltip = rate_$WHO$_up }\n# commented_key\n",
            &["$NESTED$"],
        );
        for key in [
            "MY_FOCUS",
            "my_focus",
            "MY_FOCUS_desc",
            "MY_FOCUS_tt",
            "GER",
            "GER_DEF",
            "GER_ADJ",
            "GER_communism",
            "GER_communism_party_long",
            "SOV_mobilised_tt",
            "STATE_12",
            "rate_war_up",
            "NESTED",
            "SOV_MY_FOCUS",
            "SOV_GER_MY_FOCUS_DEF",
            "GER_subject",
            "GER_radical_socialist_DEF",
            "MY_FOCUS_tt_desc",
            "RULE_MY_RULE",
            "RULE_MY_RULE_SOME_OPTION_DESC",
            "RULE_OPTION_SOME_OPTION",
            "WAR_NAME_GER_SOV",
            "SOV_GER_communism_autonomy_dominion_DEF",
        ] {
            assert!(used.is_used(key), "{key}");
        }
        for key in [
            "commented_key",
            "MY_FOCUS_a_b",
            "GER_rearmament",
            "GER_unused_key",
            "STATE_13",
            "SOV_mobilised",
            "rate_war_down",
            "unrelated",
            "SOV_GER_GER_MY_FOCUS",
            "GER_MY_FOCUS_tt",
            "MY_FOCUS_tt_tt",
            "RULE_OTHER_RULE",
            "WAR_NAME_GER_ITA",
            "SOV_GER_autonomy_kingdom",
        ] {
            assert!(!used.is_used(key), "{key}");
        }
    }
}
