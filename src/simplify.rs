//! Lints of script that could be shorter with the same meaning: an `OR` of
//! one trigger, an `AND` where triggers are AND-ed already, the long form of
//! an effect, adjacent blocks of one scope. Where the shorter form is
//! certain, `--fix` writes it.

use crate::cst::{Block, Edit, Entry, Value};
use crate::lint::{self, Finding, Lint, Script};
use crate::schema::EVENT_TYPES;
use crate::walk::{self, Context, Kind, Node};

/// Flag effects and triggers whose long form `{ flag = x }` can be written
/// `= x`.
const FLAG_FORMS: &[(&str, Context)] = &[
    ("clr_character_flag", Context::Effect),
    ("clr_country_flag", Context::Effect),
    ("clr_global_flag", Context::Effect),
    ("clr_state_flag", Context::Effect),
    ("has_character_flag", Context::Trigger),
    ("has_country_flag", Context::Trigger),
    ("has_global_flag", Context::Trigger),
    ("has_state_flag", Context::Trigger),
    ("set_character_flag", Context::Effect),
    ("set_country_flag", Context::Effect),
    ("set_global_flag", Context::Effect),
    ("set_state_flag", Context::Effect),
];

/// Runs this module's lints over `script`.
pub fn check(script: Script<'_, '_>, out: &mut Vec<Finding>) {
    let src = script.src();
    walk::walk(script.doc, script.area, &mut |node, parents| {
        let parent = parents.last();
        match node.kind {
            Kind::Or if node.block.entries.len() == 1 && node.block.comments.is_empty() => {
                out.push(
                    Finding::new(
                        Lint::SingleConditionOr,
                        node.entry.key.map_or(node.entry.span, |key| key.span),
                        "this `OR` holds one trigger, which needs no `OR`".to_owned(),
                    )
                    .help("unwrap the trigger")
                    .fix(lint::unwrap_edit(src, node.entry, node.block)),
                );
            }
            Kind::And if parent.is_some_and(|parent| parent.kind.is_and()) => {
                out.push(
                    Finding::new(
                        Lint::RedundantAnd,
                        node.entry.key.map_or(node.entry.span, |key| key.span),
                        "triggers here are AND-ed already, so this `AND` changes nothing"
                            .to_owned(),
                    )
                    .help("unwrap its triggers")
                    .fix(lint::unwrap_edit(src, node.entry, node.block)),
                );
            }
            Kind::Scope if node.key == "THIS" => this(src, node, parent, out),
            Kind::And
            | Kind::Count
            | Kind::CustomTooltip
            | Kind::Definition
            | Kind::Else
            | Kind::ElseIf
            | Kind::Hidden
            | Kind::If
            | Kind::Iterator
            | Kind::Limit
            | Kind::Not
            | Kind::Option
            | Kind::Or
            | Kind::Random
            | Kind::RandomList
            | Kind::RandomListBucket
            | Kind::Scope
            | Kind::WeightModifier => {}
        }
        if node.context == Context::Weight {
            return;
        }
        for entry in &node.block.entries {
            short_forms(src, node.context, entry, out);
            if node.context == Context::Trigger {
                exists_scope(src, entry, out);
            }
        }
        let merges = match node.context {
            Context::Trigger => node.kind.is_and(),
            Context::Effect => node.kind != Kind::RandomList,
            Context::Weight => false,
        };
        if merges {
            mergeable(src, node.block, out);
        }
        if node.context == Context::Effect {
            effects(src, node.block, out);
        }
    });
}

/// Reports `THIS = { .. }` (`node`), which opens the scope it is in.
fn this(src: &str, node: &Node<'_>, parent: Option<&Node<'_>>, out: &mut Vec<Finding>) {
    // `PREV` inside reads the scope before `THIS`, which unwrapping changes.
    let text = node.entry.span.text(src);
    if text.to_ascii_uppercase().contains("PREV") || node.block.entries.is_empty() {
        return;
    }
    let groups = parent.is_some_and(|parent| !parent.kind.is_and());
    let (fix, help) = if groups {
        (
            lint::rename_key(node.entry, "AND"),
            "make it an `AND`, which groups its triggers",
        )
    } else {
        (
            lint::unwrap_edit(src, node.entry, node.block),
            "unwrap what it holds",
        )
    };
    out.push(
        Finding::new(
            Lint::RedundantThis,
            node.entry.key.map_or(node.entry.span, |key| key.span),
            "`THIS` opens the scope this block is in already".to_owned(),
        )
        .help(help)
        .fix(fix),
    );
}

/// Reports the long form of an event fire, a flag effect or a flag trigger
/// (`entry`, in a block of `context`) that the short form says as well.
fn short_forms(src: &str, context: Context, entry: &Entry, out: &mut Vec<Finding>) {
    let (Some(key), Value::Block(block)) = (entry.key_str(src), &entry.value) else {
        return;
    };
    let [only] = block.entries.as_slice() else {
        return;
    };
    if !block.comments.is_empty() {
        return;
    }
    let field = if context == Context::Effect && EVENT_TYPES.contains(&key) {
        "id"
    } else if FLAG_FORMS.contains(&(key, context)) {
        "flag"
    } else {
        return;
    };
    if only.key_str(src) != Some(field) || only.op.map(|op| op.kind) != Some(crate::cst::OpKind::Eq)
    {
        return;
    }
    let Value::Scalar(value) = &only.value else {
        return;
    };
    let value = value.text(src);
    out.push(
        Finding::new(
            Lint::ShortForm,
            entry.span,
            format!("`{key} = {{ {field} = {value} }}` can be written `{key} = {value}`"),
        )
        .help(format!("write `{key} = {value}`"))
        .fix(Some(Edit {
            replacement: value.to_owned(),
            span: entry.value.span(),
        })),
    );
}

/// Reports adjacent blocks of one scope in `block`, which can be one block.
fn mergeable(src: &str, block: &Block, out: &mut Vec<Finding>) {
    for pair in block.entries.windows(2) {
        let [first, second] = pair else { continue };
        let (Some(key), Some(other)) = (first.key_str(src), second.key_str(src)) else {
            continue;
        };
        // Named scopes (`event_target:x`) and scope words (`capital_scope`)
        // may change between the blocks.
        let fixed = walk::is_tag(key)
            || ["ROOT", "FROM", "THIS"]
                .iter()
                .any(|link| key.split('.').next() == Some(*link));
        if key == other
            && fixed
            && matches!(first.value, Value::Block(_))
            && matches!(second.value, Value::Block(_))
        {
            out.push(
                Finding::new(
                    Lint::MergeableScopes,
                    second.key.map_or(second.span, |key| key.span),
                    format!("this `{key}` block follows another, so the two can be one"),
                )
                .help(format!("move what it holds into the `{key}` block above")),
            );
        }
    }
}

/// The effect simplifications of the effect block `block`.
fn effects(src: &str, block: &Block, out: &mut Vec<Finding>) {
    let mut run_start: Option<(usize, String)> = None;
    let mut run = 0_usize;
    let entries = &block.entries;
    for (index, entry) in entries.iter().enumerate() {
        let key = entry.key_str(src);
        if key == Some("random_list")
            && let Value::Block(list) = &entry.value
        {
            random_list(src, entry, list, out);
        }
        // Runs of identical `create_unit`s.
        let text = (key == Some("create_unit")
            && entry
                .value
                .as_block()
                .is_some_and(|unit| lint::field(src, unit, "count").is_none()))
        .then(|| lint::normalised(src, entry));
        match (&run_start, text) {
            (Some((_, current)), Some(text)) if *current == text => run += 1,
            (_, text) => {
                report_units(entries, run_start.take().map(|(first, _)| first), run, out);
                run = usize::from(text.is_some());
                run_start = text.map(|text| (index, text));
            }
        }
    }
    report_units(entries, run_start.map(|(first, _)| first), run, out);
}

/// Reports a run of `count` identical `create_unit`s of `entries` starting
/// at index `start`.
fn report_units(entries: &[Entry], start: Option<usize>, count: usize, out: &mut Vec<Finding>) {
    let Some(first) = start else { return };
    let (Some(head), Some(last)) = (entries.get(first), entries.get(first + count - 1)) else {
        return;
    };
    if count > 1 {
        out.push(
            Finding::new(
                Lint::RepeatedCreateUnit,
                crate::cst::Span {
                    end: last.span.end,
                    start: head.span.start,
                },
                format!("these {count} `create_unit` blocks are the same"),
            )
            .help(format!("write one, with `count = {count}`")),
        );
    }
}

/// Reports a `random_list` (`entry`, whose block is `list`) of two buckets,
/// one of them empty, which `random` says more simply.
#[expect(
    clippy::float_arithmetic,
    reason = "the chance of the `random`, from the weights of the buckets"
)]
fn random_list(src: &str, entry: &Entry, list: &Block, out: &mut Vec<Finding>) {
    let [first, second] = list.entries.as_slice() else {
        return;
    };
    let bucket = |entry: &Entry| -> Option<(f64, usize)> {
        let weight = lint::number(entry.key_str(src)?)?;
        let Value::Block(effects) = &entry.value else {
            return None;
        };
        if lint::field(src, effects, "modifier").is_some() || !effects.comments.is_empty() {
            return None;
        }
        Some((weight, effects.entries.len()))
    };
    let (Some((a, a_len)), Some((b, b_len))) = (bucket(first), bucket(second)) else {
        return;
    };
    let chance = match (a_len, b_len) {
        (1.., 0) => a / (a + b) * 100.0_f64,
        (0, 1..) => b / (a + b) * 100.0_f64,
        _ => return,
    };
    if !chance.is_finite() {
        return;
    }
    let chance = (chance * 100.0_f64).round() / 100.0_f64;
    out.push(
        Finding::new(
            Lint::RandomListToRandom,
            entry.key.map_or(entry.span, |key| key.span),
            "this `random_list` runs its effects or nothing, which `random` says more simply"
                .to_owned(),
        )
        .help(format!(
            "write `random = {{ chance = {chance} ... }}` with its effects"
        )),
    );
}

/// Reports `GER = { exists = yes }` as `country_exists = GER` (`entry` of a
/// trigger block).
fn exists_scope(src: &str, entry: &Entry, out: &mut Vec<Finding>) {
    let (Some(tag), Value::Block(block)) = (entry.key_str(src), &entry.value) else {
        return;
    };
    let [only] = block.entries.as_slice() else {
        return;
    };
    if !walk::is_tag(tag)
        || !block.comments.is_empty()
        || only.key_str(src) != Some("exists")
        || !lint::scalar(src, only).is_some_and(|value| value.eq_ignore_ascii_case("yes"))
    {
        return;
    }
    out.push(
        Finding::new(
            Lint::ExistsScope,
            entry.span,
            format!("`{tag} = {{ exists = yes }}` can be written `country_exists = {tag}`"),
        )
        .help(format!("write `country_exists = {tag}`"))
        .fix(Some(Edit {
            replacement: format!("country_exists = {tag}"),
            span: entry.span,
        })),
    );
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;
    use crate::cst;
    use crate::walk::Area;

    fn run(src: &str) -> Vec<Finding> {
        let doc = cst::parse(src).unwrap();
        let script = Script {
            area: Area::ScriptedEffects,
            doc: &doc,
        };
        let mut out = Vec::new();
        check(script, &mut out);
        out.sort_by_key(|finding| finding.span.start);
        out
    }

    fn findings(src: &str) -> Vec<String> {
        run(src)
            .iter()
            .map(|finding| format!("{}: {}", finding.lint.id(), finding.span.text(src)))
            .collect()
    }

    fn fixed(src: &str) -> String {
        let edits = run(src)
            .into_iter()
            .filter_map(|finding| finding.fix)
            .collect();
        cst::apply_edits(src, edits).unwrap()
    }

    #[test]
    fn single_condition_ors_and_redundant_ands() {
        let src = "e = { if = { limit = { OR = { a = yes } AND = { b = yes c = yes } NOT = { AND = { d = yes e = yes } } } } }\n";
        assert_eq!(
            findings(src),
            ["single_condition_or: OR", "redundant_and: AND"]
        );
        assert_eq!(
            fixed(src),
            "e = { if = { limit = { a = yes b = yes c = yes NOT = { AND = { d = yes e = yes } } } } }\n"
        );
        // An AND groups triggers in an OR or count_triggers.
        assert_eq!(
            findings(
                "e = { if = { limit = { OR = { AND = { a = b c = d } e = f } count_triggers = { amount = 1 AND = { a = b c = d } } } } }\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn short_forms() {
        let src = "e = { country_event = { id = x.1 } country_event = { id = x.2 days = 3 } set_country_flag = { flag = f } set_country_flag = { flag = f days = 3 } if = { limit = { has_country_flag = { flag = f } } } }\n";
        assert_eq!(
            findings(src),
            [
                "short_form: country_event = { id = x.1 }",
                "short_form: set_country_flag = { flag = f }",
                "short_form: has_country_flag = { flag = f }",
            ]
        );
        assert_eq!(
            fixed(src),
            "e = { country_event = x.1 country_event = { id = x.2 days = 3 } set_country_flag = f set_country_flag = { flag = f days = 3 } if = { limit = { has_country_flag = f } } }\n"
        );
    }

    #[test]
    fn this_blocks() {
        let src = "e = { THIS = { add_stability = 0.1 } if = { limit = { OR = { THIS = { a = b c = d } e = f } THIS = { PREV = { g = h } } } } }\n";
        assert_eq!(
            findings(src),
            ["redundant_this: THIS", "redundant_this: THIS"]
        );
        assert_eq!(
            fixed(src),
            "e = { add_stability = 0.1 if = { limit = { OR = { AND = { a = b c = d } e = f } THIS = { PREV = { g = h } } } } }\n"
        );
    }

    #[test]
    fn mergeable_scopes() {
        assert_eq!(
            findings(
                "e = { GER = { a = b } GER = { c = d } capital_scope = { e = f } capital_scope = { g = h } if = { limit = { OR = { GER = { a = b } GER = { c = d } } } } }\n"
            ),
            ["mergeable_scopes: GER"]
        );
    }

    #[test]
    fn random_lists_and_units() {
        assert_eq!(
            findings(
                "e = { random_list = { 30 = { add_stability = 0.1 } 70 = { } } random_list = { 30 = { modifier = { factor = 2 } a = b } 70 = { } } create_unit = { division = x owner = GER } create_unit = { division = x owner = GER } create_unit = { division = y owner = GER } }\n"
            ),
            [
                "random_list_to_random: random_list",
                "repeated_create_unit: create_unit = { division = x owner = GER } create_unit = { division = x owner = GER }",
            ]
        );
    }
}
