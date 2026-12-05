//! The localisation keys a mod's script files use, all shown to the player
//! as they are when missing:
//!
//! - the `title`, `desc` and option `name`s of an event (`events/*.txt`)
//!   that isn't `hidden = yes`;
//! - a focus's `id`, or its `text` if it has one, the key the game shows in
//!   its place (`common/national_focus/*.txt`), in a focus tree or a shared
//!   or joint focus;
//! - every technology (`common/technologies/*.txt`);
//! - every idea (`common/ideas/*.txt`), or its `name` if it has one, but
//!   those of [`UNSHOWN_IDEAS`];
//! - every dynamic modifier with an `icon` (`common/dynamic_modifiers/*.txt`):
//!   the game shows only those;
//! - every opinion modifier (`common/opinion_modifiers/*.txt`);
//! - the key of a `custom_effect_tooltip`, and the `tooltip` and
//!   `not_tooltip` of a `custom_trigger_tooltip` or `custom_override_tooltip`,
//!   wherever the game reads triggers or effects (see [`walk`]): plain or as
//!   a block's `localization_key`.
//!
//! A value in square brackets (`title = "[GetTitle]"`) is not a key but
//! scripted localisation, which the game evaluates in place of the missing
//! key (vanilla does this), so it is skipped. So is a tooltip or an idea's
//! `name` that is a formatter (`idea_desc|my_idea`), raw text (with a space)
//! or a scripted effect's parameter (`$KEY$`).
//!
//! Decisions and decision categories aren't checked: a category's
//! `visible` can keep it and its decisions from the player (an AI's
//! categories, a debug one), often through a scripted trigger, so many of
//! them rightly have no localisation.
//!
//! Keys are read from the CST with the span that defines them. A file the
//! CST cannot parse is read with jomini instead, which accepts more malformed
//! input, so a stray brace does not hide a file's keys; those keys have no
//! span.

use crate::cst::{Block, Document, Scalar, Span, Value};
use crate::schema::{EVENT_TYPES, ROOT_FOCUS_KEYS};
use crate::walk::{self, Area, Context, Kind};
use jomini::Windows1252Encoding;
use jomini::text::ObjectReader;

/// The idea categories whose ideas the game doesn't show by name:
/// `hidden_ideas`, and the advisor slots of before characters, whose
/// advisors are named by their characters.
const UNSHOWN_IDEAS: &[&str] = &[
    "air_chief",
    "army_chief",
    "hidden_ideas",
    "high_command",
    "navy_chief",
    "political_advisor",
    "theorist",
];

/// A localisation key a script file uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyUse {
    /// The key, quotes stripped.
    pub key: String,
    /// Where the file defines it (quotes excluded), if known.
    pub span: Option<Span>,
}

/// The blocks among `values`.
fn blocks<'block, I>(values: I) -> impl Iterator<Item = &'block Block>
where
    I: Iterator<Item = &'block Value>,
{
    values.filter_map(|value| match value {
        Value::Block(block) => Some(block),
        Value::Scalar(_) | Value::Tagged { .. } => None,
    })
}

/// The values of the entries of `block` whose key is `key`.
fn entries<'block>(
    src: &str,
    block: &'block Block,
    key: &str,
) -> impl Iterator<Item = &'block Value> {
    block
        .entries
        .iter()
        .filter(move |entry| entry.key_str(src) == Some(key))
        .map(|entry| &entry.value)
}

/// The localisation keys `doc` (a script file of `area`) uses, in source
/// order.
pub fn from_doc(doc: &Document<'_>, area: Area) -> Vec<KeyUse> {
    let src = doc.src;
    let mut keys = Vec::new();
    let mut push = |scalar: &Scalar| {
        if is_key(scalar.unquoted(src)) {
            keys.push(key_use(src, scalar));
        }
    };
    match area {
        Area::Events => {
            for (key, event) in named(src, &doc.root) {
                let hidden = entries(src, event, "hidden").any(
                    |value| matches!(value, Value::Scalar(scalar) if scalar.unquoted(src) == "yes"),
                );
                if !EVENT_TYPES.contains(&key.unquoted(src)) || hidden {
                    continue;
                }
                for field in &event.entries {
                    match (field.key_str(src), &field.value) {
                        (Some("title" | "desc"), Value::Scalar(scalar)) => push(scalar),
                        (Some("option"), Value::Block(option)) => {
                            for name in entries(src, option, "name") {
                                if let Value::Scalar(scalar) = name {
                                    push(scalar);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Area::NationalFocus => {
            let in_trees = blocks(entries(src, &doc.root, "focus_tree"))
                .flat_map(|tree| blocks(entries(src, tree, "focus")));
            let shared = doc
                .root
                .entries
                .iter()
                .filter(|entry| {
                    entry
                        .key_str(src)
                        .is_some_and(|key| ROOT_FOCUS_KEYS.contains(&key))
                })
                .filter_map(|entry| entry.value.as_block());
            for focus in in_trees.chain(shared) {
                let shown = entries(src, focus, "text")
                    .next()
                    .or_else(|| entries(src, focus, "id").next());
                if let Some(Value::Scalar(scalar)) = shown {
                    push(scalar);
                }
            }
        }
        Area::OpinionModifiers => {
            for modifiers in blocks(entries(src, &doc.root, "opinion_modifiers")) {
                for (key, _) in named(src, modifiers) {
                    push(&key);
                }
            }
        }
        Area::Technologies => {
            for technologies in blocks(entries(src, &doc.root, "technologies")) {
                for technology in &technologies.entries {
                    if let Some(key) = technology.key
                        && !key.unquoted(src).starts_with('@')
                    {
                        push(&key);
                    }
                }
            }
        }
        Area::DynamicModifiers => {
            for (key, modifier) in named(src, &doc.root) {
                if entries(src, modifier, "icon").next().is_some() {
                    push(&key);
                }
            }
        }
        Area::Ideas => {
            for ideas in blocks(entries(src, &doc.root, "ideas")) {
                for (category, ideas) in named(src, ideas) {
                    if UNSHOWN_IDEAS.contains(&category.unquoted(src)) {
                        continue;
                    }
                    for (key, idea) in named(src, ideas) {
                        match entries(src, idea, "name").next() {
                            Some(Value::Scalar(name)) if is_plain_key(name.unquoted(src)) => {
                                push(name);
                            }
                            Some(_) => {}
                            None => push(&key),
                        }
                    }
                }
            }
        }
        Area::Characters
        | Area::DecisionCategories
        | Area::Decisions
        | Area::OnActions
        | Area::Other
        | Area::ScriptedEffects
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Buildings
        | Area::Ideologies
        | Area::Resources
        | Area::ScriptedLocalisation => {}
    }
    walk::walk(doc, area, &mut |node, _| tooltips(src, node, &mut push));
    keys.sort_by_key(|used| used.span.map(|span| span.start));
    keys
}

/// The localisation keys `text` (a script file of `area` that the CST
/// cannot parse) defines for what it defines, read with jomini, or nothing
/// if jomini cannot parse it either; tooltips aren't read. The keys have no
/// span.
pub fn from_jomini(text: &str, area: Area) -> Vec<KeyUse> {
    let Ok(tape) = jomini::TextTape::from_slice(text.as_bytes()) else {
        return Vec::new();
    };
    let reader = tape.windows1252_reader();
    let mut keys = Vec::new();
    let mut push = |key: String| {
        if is_key(&key) {
            keys.push(KeyUse { key, span: None });
        }
    };
    match area {
        Area::Events => jomini_events(&reader, &mut push),
        Area::NationalFocus => jomini_focuses(&reader, &mut push),
        Area::OpinionModifiers => {
            for (key, modifiers) in named_objects(&reader) {
                if key == "opinion_modifiers" {
                    for (modifier, _) in named_objects(&modifiers) {
                        push(modifier);
                    }
                }
            }
        }
        Area::Technologies => {
            for (key, _, value) in reader.fields() {
                if key.read_str() != "technologies" {
                    continue;
                }
                let Ok(block) = value.read_object() else {
                    continue;
                };
                for (technology, _, _) in block.fields() {
                    let technology = technology.read_str();
                    if !technology.starts_with('@') {
                        push(technology.into_owned());
                    }
                }
            }
        }
        Area::DynamicModifiers => {
            for (key, modifier) in named_objects(&reader) {
                if modifier
                    .fields()
                    .any(|(field, _, _)| field.read_str() == "icon")
                {
                    push(key);
                }
            }
        }
        Area::Ideas => {
            for (key, ideas) in named_objects(&reader) {
                if key != "ideas" {
                    continue;
                }
                for (category, ideas) in named_objects(&ideas) {
                    if UNSHOWN_IDEAS.contains(&category.as_str()) {
                        continue;
                    }
                    for (key, idea) in named_objects(&ideas) {
                        let name = idea
                            .fields()
                            .find(|(field, _, _)| field.read_str() == "name")
                            .map(|(_, _, value)| value.read_string());
                        match name {
                            Some(Ok(name)) if is_plain_key(&name) => push(name),
                            Some(_) => {}
                            None => push(key),
                        }
                    }
                }
            }
        }
        Area::Characters
        | Area::DecisionCategories
        | Area::Decisions
        | Area::OnActions
        | Area::Other
        | Area::ScriptedEffects
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Buildings
        | Area::Ideologies
        | Area::Resources
        | Area::ScriptedLocalisation => {}
    }
    keys
}

/// Pushes the keys of the events among `reader`'s fields, read with
/// jomini: the `title`, `desc` and option `name`s of each event that isn't
/// hidden.
fn jomini_events(reader: &ObjectReader<'_, '_, Windows1252Encoding>, push: &mut dyn FnMut(String)) {
    for (key, event) in named_objects(reader) {
        let hidden = event.fields().any(|(field, _, value)| {
            field.read_str() == "hidden" && value.read_str().is_ok_and(|value| value == "yes")
        });
        if !EVENT_TYPES.contains(&key.as_str()) || hidden {
            continue;
        }
        for (field, _, value) in event.fields() {
            match field.read_str().as_ref() {
                "title" | "desc" => {
                    if let Ok(scalar) = value.read_scalar() {
                        push(scalar.to_string());
                    }
                }
                "option" => {
                    let Ok(option) = value.read_object() else {
                        continue;
                    };
                    for (option_key, _, option_value) in option.fields() {
                        if option_key.read_str() == "name"
                            && let Ok(scalar) = option_value.read_scalar()
                        {
                            push(scalar.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Pushes the key each focus among `reader`'s fields shows, read with
/// jomini: its `text`, or else its `id`, in a focus tree or a shared or
/// joint focus.
fn jomini_focuses(
    reader: &ObjectReader<'_, '_, Windows1252Encoding>,
    push: &mut dyn FnMut(String),
) {
    let mut focuses = Vec::new();
    for (key, block) in named_objects(reader) {
        if key == "focus_tree" {
            focuses.extend(
                named_objects(&block)
                    .into_iter()
                    .filter(|(field, _)| field == "focus")
                    .map(|(_, focus)| focus),
            );
        } else if ROOT_FOCUS_KEYS.contains(&key.as_str()) {
            focuses.push(block);
        }
    }
    for focus in focuses {
        let field = |name: &str| {
            let (_, _, value) = focus.fields().find(|(key, _, _)| key.read_str() == name)?;
            value.read_string().ok()
        };
        if let Some(shown) = field("text").or_else(|| field("id")) {
            push(shown);
        }
    }
}

/// The blocks of `block`'s entries, with their keys, but `@` variables.
fn named<'block>(src: &str, block: &'block Block) -> Vec<(Scalar, &'block Block)> {
    block
        .entries
        .iter()
        .filter_map(|entry| Some((entry.key?, entry.value.as_block()?)))
        .filter(|(key, _)| !key.unquoted(src).starts_with('@'))
        .collect()
}

/// The objects among `reader`'s fields, with their keys, but `@`
/// variables.
fn named_objects<'data, 'tokens>(
    reader: &ObjectReader<'data, 'tokens, Windows1252Encoding>,
) -> Vec<(String, ObjectReader<'data, 'tokens, Windows1252Encoding>)> {
    reader
        .fields()
        .filter_map(|(key, _, value)| Some((key.read_string(), value.read_object().ok()?)))
        .filter(|(key, _)| !key.starts_with('@'))
        .collect()
}

/// Pushes the tooltip keys `node` holds: the key of each
/// `custom_effect_tooltip` among its effects, or its own `tooltip` and
/// `not_tooltip` if it is a custom trigger or effect tooltip. A key may be
/// written plain or as the `localization_key` of a block.
fn tooltips(src: &str, node: &walk::Node<'_>, push: &mut dyn FnMut(&Scalar)) {
    let mut push_tooltip = |value: &Value| {
        let scalar =
            match value {
                Value::Scalar(scalar) => Some(scalar),
                Value::Block(block) => block.entries.iter().find_map(|entry| {
                    match (entry.key_str(src), &entry.value) {
                        (Some("localization_key"), Value::Scalar(scalar)) => Some(scalar),
                        _ => None,
                    }
                }),
                Value::Tagged { .. } => None,
            };
        if let Some(scalar) = scalar
            && is_plain_key(scalar.unquoted(src))
        {
            push(scalar);
        }
    };
    if node.kind == Kind::CustomTooltip {
        for value in
            entries(src, node.block, "tooltip").chain(entries(src, node.block, "not_tooltip"))
        {
            push_tooltip(value);
        }
    }
    if node.context == Context::Effect {
        for value in entries(src, node.block, "custom_effect_tooltip") {
            push_tooltip(value);
        }
    }
}

/// Whether `value`, a tooltip or an idea's `name`, is a plain key: not a
/// formatter (`idea_desc|my_idea`), raw text, scripted localisation or a
/// scripted effect's parameter.
fn is_plain_key(value: &str) -> bool {
    !value.is_empty() && !value.contains(['|', '[', '$']) && !value.contains(char::is_whitespace)
}

/// Whether `value` (unquoted) is a localisation key: anything but
/// scripted localisation, `[...]` (see the module docs).
fn is_key(value: &str) -> bool {
    !value.starts_with('[')
}

/// The key a scalar holds, with the span of its text inside any quotes.
fn key_use(src: &str, scalar: &Scalar) -> KeyUse {
    let span = if scalar.quoted && scalar.span.end >= scalar.span.start + 2 {
        Span {
            end: scalar.span.end - 1,
            start: scalar.span.start + 1,
        }
    } else {
        scalar.span
    };
    KeyUse {
        key: scalar.unquoted(src).to_owned(),
        span: Some(span),
    }
}

/// Whether files of `area` may use localisation keys.
pub const fn uses_keys(area: Area) -> bool {
    !matches!(area, Area::Other)
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "tests fail loudly on unexpected input by design"
)]
mod tests {
    use super::{KeyUse, from_doc, from_jomini, uses_keys};
    use crate::cst::{self, Span};
    use crate::walk::Area;

    /// The keys of `src` with the text at each span, which must be the key.
    fn keys(src: &str, area: Area) -> Vec<String> {
        let doc = cst::parse(src).expect("parses");
        from_doc(&doc, area)
            .into_iter()
            .map(|KeyUse { key, span }| {
                let span = span.expect("a span");
                assert_eq!(span.text(src), key, "{src:?}");
                key
            })
            .collect()
    }

    #[test]
    fn event_titles_descriptions_and_option_names() {
        let src = "add_namespace = e\n\
            country_event = {\n\tid = e.1\n\ttitle = e.1.t\n\tdesc = \"e.1.d\"\n\
            \tdesc = { text = e.1.d2 trigger = { always = yes } }\n\
            \toption = { name = e.1.a }\n\toption = { name = e.1.b name = e.1.c }\n\
            \toption = odd\n}\n\
            news_event = { id = e.2 title = e.2.t }\n\
            other = { title = no }\n";
        assert_eq!(
            keys(src, Area::Events),
            ["e.1.t", "e.1.d", "e.1.a", "e.1.b", "e.1.c", "e.2.t"]
        );
        // Only in event files.
        assert_eq!(keys(src, Area::Other), Vec::<String>::new());
    }

    #[test]
    fn focus_ids_and_technologies() {
        let src = "focus_tree = {\n\tid = tree\n\tfocus = {\n\t\tid = a\n\t\tprerequisite = { focus = b }\n\t}\n\
            \tfocus = { id = \"b\" }\n}\nshared_focus = { id = s }\nfocus_tree = odd\n";
        assert_eq!(keys(src, Area::NationalFocus), ["a", "b", "s"]);
        let src = "technologies = {\n\t@cost = 1\n\ttech_a = { research_cost = @cost }\n\
            \t\"tech_b\" = { }\n\ttech_c = yes\n}\n";
        assert_eq!(
            keys(src, Area::Technologies),
            ["tech_a", "tech_b", "tech_c"]
        );
    }

    /// Scripted localisation in place of a key is not a key, quoted or not;
    /// jomini reads an unquoted one as `[`, which is skipped too.
    #[test]
    fn scripted_localisation_is_not_a_key() {
        let src = "country_event = {\n\tid = s.1\n\ttitle = \"[GetTitle]\"\n\tdesc = s.1.d\n\
            \toption = { name = [scripted_a] }\n\toption = { name = s.1.a }\n}\n";
        assert_eq!(keys(src, Area::Events), ["s.1.d", "s.1.a"]);
        let keys: Vec<String> = from_jomini(src, Area::Events)
            .into_iter()
            .map(|used| used.key)
            .collect();
        assert_eq!(keys, ["s.1.d", "s.1.a"]);
    }

    /// The span is where the key is defined, not where it first appears.
    #[test]
    fn spans_point_at_the_definition() {
        let src = "# e.1.t is the title\ncountry_event = {\n\tid = e.1\n\ttitle = e.1.t\n}\n";
        let doc = cst::parse(src).expect("parses");
        let found = from_doc(&doc, Area::Events);
        let start = src.rfind("e.1.t").expect("title");
        assert_eq!(
            found,
            [KeyUse {
                key: "e.1.t".to_owned(),
                span: Some(Span {
                    end: start + 5,
                    start
                })
            }]
        );
    }

    /// A file the CST rejects is read with jomini, which tolerates a
    /// missing closing brace.
    #[test]
    fn unparsable_files_fall_back_to_jomini() {
        let src =
            "country_event = {\n\tid = u.1\n\ttitle = u.1.t\n\toption = {\n\t\tname = u.1.a\n}\n";
        cst::parse(src).expect_err("the CST rejects it");
        let found: Vec<(String, Option<Span>)> = from_jomini(src, Area::Events)
            .into_iter()
            .map(|KeyUse { key, span }| (key, span))
            .collect();
        assert_eq!(
            found,
            [("u.1.t".to_owned(), None), ("u.1.a".to_owned(), None)]
        );
        let focus = "focus_tree = {\n\tfocus = {\n\t\tid = f\n\t}\n";
        assert_eq!(
            from_jomini(focus, Area::NationalFocus),
            [KeyUse {
                key: "f".to_owned(),
                span: None
            }]
        );
        let tech = "technologies = {\n\t@x = 1\n\tt = { }\n";
        assert_eq!(
            from_jomini(tech, Area::Technologies),
            [KeyUse {
                key: "t".to_owned(),
                span: None
            }]
        );
        assert_eq!(from_jomini("}}}", Area::Events), []);
        assert_eq!(from_jomini(focus, Area::Ideas), []);
    }

    /// Reads the keys of every events, focus and technology file of each
    /// `;`-separated root in `HEARTY_CORPUS` both from the CST and with
    /// jomini (as hearty did before it had a CST), and prints where they
    /// differ. Fails if a file jomini reads has keys the CST misses, other
    /// than jomini's misreadings: it splits `[scripted_loc]` scalars at `[`,
    /// and shows a non-ASCII scalar as `non-ascii string of N length`.
    ///
    /// Run with `cargo test --release corpus_keys -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<root>;<root>;... pointing at HOI4 / mod directories"]
    fn corpus_keys_match_jomini() {
        use rayon::prelude::*;
        use std::collections::BTreeSet;
        let Ok(roots) = std::env::var("HEARTY_CORPUS") else {
            println!("HEARTY_CORPUS is not set; nothing to check");
            return;
        };
        let mut missed = 0_usize;
        for root in roots
            .split(';')
            .map(str::trim)
            .filter(|root| !root.is_empty())
        {
            let root = std::path::Path::new(root);
            let files = crate::files::scripts(root, &tracing::Span::none());
            let reports: Vec<(usize, String)> = files
                .par_iter()
                .filter_map(|file| {
                    let area = Area::of(&file.relative, file.kind);
                    if !uses_keys(area) {
                        return None;
                    }
                    let text = std::fs::read_to_string(&file.path).ok()?;
                    let old: BTreeSet<String> = from_jomini(&text, area)
                        .into_iter()
                        .map(|used| used.key)
                        .collect();
                    let Ok(doc) = cst::parse(&text) else {
                        return Some((0, format!("{}: does not parse", file.relative.display())));
                    };
                    let new: BTreeSet<String> = from_doc(&doc, area)
                        .into_iter()
                        .map(|used| used.key)
                        .collect();
                    // jomini names a string it can't decode by its length,
                    // reads `[...]` apart and trims the spaces inside quotes
                    // (raw text, not a key).
                    let misread = |key: &&String| {
                        key.starts_with("non-ascii string of ")
                            || key.contains(['[', ']'])
                            || key.contains(char::is_whitespace)
                    };
                    let only_jomini: Vec<&String> = old.difference(&new).collect();
                    let missed = only_jomini.iter().filter(|key| !misread(key)).count();
                    // The CST reads tooltips too, so only what jomini reads
                    // and it doesn't is reported.
                    (!only_jomini.is_empty()).then(|| {
                        (
                            missed,
                            format!(
                                "{}: only jomini {only_jomini:?}, only CST {:?}",
                                file.relative.display(),
                                new.difference(&old).collect::<Vec<_>>()
                            ),
                        )
                    })
                })
                .collect();
            println!(
                "== {}: {} files where jomini reads more",
                root.display(),
                reports.len()
            );
            for (file_missed, report) in &reports {
                println!("    {report}");
                missed += file_missed;
            }
        }
        assert_eq!(missed, 0, "the CST misses keys jomini reads");
    }

    #[test]
    fn hidden_events_use_no_keys() {
        let src = "country_event = {\n\tid = e.1\n\ttitle = e.1.t\n\thidden = yes\n\toption = { name = e.1.a }\n}\n\
            country_event = { id = e.2 title = e.2.t hidden = no }\n";
        assert_eq!(keys(src, Area::Events), ["e.2.t"]);
        let found: Vec<String> = from_jomini(src, Area::Events)
            .into_iter()
            .map(|used| used.key)
            .collect();
        assert_eq!(found, ["e.2.t"]);
    }

    #[test]
    fn focus_text_and_shared_focuses() {
        let src = "focus_tree = {\n\tfocus = { id = f_a }\n\tfocus = { id = f_b text = shown_b }\n}\n\
            shared_focus = { id = f_c }\njoint_focus = { id = f_d text = shown_d }\n";
        assert_eq!(
            keys(src, Area::NationalFocus),
            ["f_a", "shown_b", "f_c", "shown_d"]
        );
        let mut found: Vec<String> = from_jomini(src, Area::NationalFocus)
            .into_iter()
            .map(|used| used.key)
            .collect();
        found.sort();
        assert_eq!(found, ["f_a", "f_c", "shown_b", "shown_d"]);
    }

    #[test]
    fn opinion_modifiers() {
        let src = "opinion_modifiers = {\n\t@value = 10\n\tmod_a = { value = @value }\n\
            \tmod_b = { trade = yes value = 5 }\n}\n";
        assert_eq!(keys(src, Area::OpinionModifiers), ["mod_a", "mod_b"]);
        let found: Vec<String> = from_jomini(src, Area::OpinionModifiers)
            .into_iter()
            .map(|used| used.key)
            .collect();
        assert_eq!(found, ["mod_a", "mod_b"]);
    }

    #[test]
    fn ideas_and_dynamic_modifiers() {
        // Only a dynamic modifier with an icon is shown.
        let src = "@cost = 5\nmodifier_a = { icon = GFX_a stability_factor = @cost }\n\
            \"modifier_b\" = { icon = GFX_b }\nunshown = { stability_factor = 0.1 }\nflag = yes\n";
        assert_eq!(
            keys(src, Area::DynamicModifiers),
            ["modifier_a", "modifier_b"]
        );
        let found: Vec<String> = from_jomini(src, Area::DynamicModifiers)
            .into_iter()
            .map(|used| used.key)
            .collect();
        assert_eq!(found, ["modifier_a", "modifier_b"]);
        // Decisions and their categories aren't checked.
        let src = "cat = {\n\tdec = { cost = 5 }\n}\n";
        assert_eq!(keys(src, Area::Decisions), Vec::<String>::new());
        assert_eq!(keys(src, Area::DecisionCategories), Vec::<String>::new());
        let src = "ideas = {\n\tcountry = {\n\t\tidea_a = { }\n\t\tidea_b = { name = shown_b }\n\
            \t\tidea_c = { name = \"Raw Text\" }\n\t}\n\
            \thidden_ideas = {\n\t\tidea_d = { }\n\t}\n\tpolitical_advisor = {\n\t\tidea_e = { }\n\t}\n}\n";
        assert_eq!(keys(src, Area::Ideas), ["idea_a", "shown_b"]);
        let found: Vec<String> = from_jomini(src, Area::Ideas)
            .into_iter()
            .map(|used| used.key)
            .collect();
        assert_eq!(found, ["idea_a", "shown_b"]);
    }

    #[test]
    fn custom_tooltips() {
        let src = "cat = {\n\tdec = {\n\t\tavailable = {\n\t\t\tcustom_trigger_tooltip = { tooltip = tt_a has_war = no }\n\t\t}\n\
            \t\tcomplete_effect = {\n\t\t\tcustom_effect_tooltip = tt_b\n\
            \t\t\tcustom_effect_tooltip = { localization_key = tt_c X = y }\n\
            \t\t\tcustom_effect_tooltip = idea_desc|my_idea\n\
            \t\t\tcustom_effect_tooltip = \"raw text\"\n\
            \t\t\tcustom_override_tooltip = { tooltip = tt_d not_tooltip = tt_e }\n\
            \t\t\tadd_opinion_modifier = { custom_effect_tooltip = no }\n\t\t}\n\t}\n}\n";
        assert_eq!(
            keys(src, Area::Decisions),
            ["tt_a", "tt_b", "tt_c", "tt_d", "tt_e"]
        );
        // A scripted effect's parameter isn't a key.
        let src = "my_effect = {\n\tcustom_effect_tooltip = $TOOLTIP$\n\tcustom_effect_tooltip = tt_f\n}\n";
        assert_eq!(keys(src, Area::ScriptedEffects), ["tt_f"]);
    }

    #[test]
    fn every_area_but_other_may_use_keys() {
        assert!(uses_keys(Area::Events));
        assert!(uses_keys(Area::ScriptedEffects));
        assert!(!uses_keys(Area::Other));
    }
}
