//! Lints of script the game reads otherwise than it looks: a trigger under a
//! name that isn't one, a `limit` in an `else`, a lone word, a value on the
//! wrong scale. Each parses, and most give no error in-game.

use crate::cst::{Edit, Entry, OpKind, Value};
use crate::lint::{self, Finding, Lint, Script};
use crate::walk::{self, Context, Kind, Node};

/// Triggers under the name of something else, and the trigger meant. The
/// stats are game variables: their triggers are `has_<stat>`, except
/// for those whose trigger is the bare name.
const MISNAMED_TRIGGERS: &[(&str, &str)] = &[
    ("air_experience", "has_air_experience"),
    ("army_experience", "has_army_experience"),
    ("fuel", "has_fuel"),
    ("has_command_power", "command_power"),
    ("has_surrender_progress", "surrender_progress"),
    ("has_threat", "threat"),
    ("is_at_war", "has_war"),
    ("legitimacy", "has_legitimacy"),
    ("manpower", "has_manpower"),
    ("navy_experience", "has_navy_experience"),
    ("political_power", "has_political_power"),
    ("stability", "has_stability"),
    ("war_support", "has_war_support"),
];

/// Effects under the name of something else, and the effect meant.
const MISNAMED_EFFECTS: &[(&str, &str)] = &[
    ("event_country", "country_event"),
    ("event_news", "news_event"),
    ("event_state", "state_event"),
];

/// Scope iterators that don't exist, and the nearest that do. They aren't
/// renamed by `--fix`: the nearest goes through more states.
const MISNAMED_ITERATORS: &[(&str, &str, Context)] = &[
    (
        "any_owned_controlled_state",
        "any_controlled_state",
        Context::Trigger,
    ),
    (
        "every_owned_controlled_state",
        "every_controlled_state",
        Context::Effect,
    ),
];

/// Triggers comparing a value from 0 to 1. (The game's documentation says
/// so of `threat` too, but vanilla compares it with percentages as often.)
const FRACTION_TRIGGERS: &[&str] = &["has_stability", "has_war_support"];

/// Effects taking a fraction of 1 (0.05 is 5%).
const FRACTION_EFFECTS: &[&str] = &[
    "add_stability",
    "add_war_support",
    "set_stability",
    "set_war_support",
];

/// Effects setting or changing a variable, whose value may be a block of
/// arithmetic.
const VARIABLE_EFFECTS: &[&str] = &[
    "add_to_temp_variable",
    "add_to_variable",
    "divide_temp_variable",
    "divide_variable",
    "modulo_temp_variable",
    "modulo_variable",
    "multiply_temp_variable",
    "multiply_variable",
    "set_temp_variable",
    "set_variable",
    "subtract_from_temp_variable",
    "subtract_from_variable",
];

/// The operations of a block of arithmetic.
const MATH_OPERATIONS: &[&str] = &[
    "add", "divide", "max", "min", "modulo", "multiply", "subtract",
];

/// The fields of the long form of `check_variable`.
const CHECK_VARIABLE_FIELDS: &[&str] = &["compare", "tooltip", "value", "var"];

/// Runs this module's lints over `script`.
pub fn check(script: Script<'_, '_>, out: &mut Vec<Finding>) {
    let src = script.src();
    walk::walk(script.doc, script.area, &mut |node, _| {
        if node.kind == Kind::Else
            && let Some(limit) = lint::field(src, node.block, "limit")
        {
            out.push(
                Finding::new(
                    Lint::LimitInElse,
                    limit.span,
                    "an `else` takes no `limit`: the game logs an error rather than read it as \
                     a condition"
                        .to_owned(),
                )
                .help("to run the branch only when the limit is true, make it an `else_if`")
                .fix(lint::rename_key(node.entry, "else_if")),
            );
        }
        if node.context == Context::Weight {
            return;
        }
        for entry in &node.block.entries {
            let Some(key) = entry.key_str(src) else {
                bare_word(src, entry, out);
                continue;
            };
            misnamed(src, node, key, entry, out);
            match node.context {
                Context::Trigger => trigger(src, key, entry, out),
                Context::Effect => effect(src, key, entry, out),
                Context::Weight => {}
            }
        }
    });
}

/// Reports a lone word (`entry` has no key) where a trigger or effect
/// belongs.
fn bare_word(src: &str, entry: &Entry, out: &mut Vec<Finding>) {
    let Value::Scalar(word) = &entry.value else {
        return;
    };
    let text = word.text(src);
    let message = if word.quoted {
        format!("`{text}` stands alone where a trigger or effect belongs, so the game ignores it")
    } else {
        format!("`{text}` stands alone: a trigger or effect needs a value, so the game ignores it")
    };
    out.push(
        Finding::new(Lint::BareWord, entry.span, message).help(if word.quoted {
            "a quote inside a quoted string ends it early: remove the inner quotes".to_owned()
        } else {
            format!("give it a value, as in `{text} = yes`")
        }),
    );
}

/// Reports a trigger or effect of `node` (`entry`, keyed `key`) written
/// under the name of something else.
fn misnamed(src: &str, node: &Node<'_>, key: &str, entry: &Entry, out: &mut Vec<Finding>) {
    let table = match node.context {
        Context::Trigger => MISNAMED_TRIGGERS,
        Context::Effect => MISNAMED_EFFECTS,
        Context::Weight => return,
    };
    let context = match node.context {
        Context::Effect => "an effect",
        Context::Trigger | Context::Weight => "a trigger",
    };
    if let Some(&(_, meant)) = table.iter().find(|&&(name, _)| name == key) {
        out.push(
            Finding::new(
                Lint::Misnamed,
                entry.key.map_or(entry.span, |key| key.span),
                format!("`{key}` isn't {context}, so the game ignores it"),
            )
            .help(format!("use `{meant}`"))
            .fix(lint::rename_key(entry, meant)),
        );
    } else if let Some(&(_, nearest, _)) = MISNAMED_ITERATORS
        .iter()
        .find(|&&(name, _, context)| name == key && context == node.context)
    {
        out.push(
            Finding::new(
                Lint::Misnamed,
                entry.key.map_or(entry.span, |key| key.span),
                format!("`{key}` isn't {context}, so the game ignores the block"),
            )
            .help(format!(
                "use `{nearest}`, with a `limit` for the states it shouldn't go through"
            )),
        );
    } else if node.context == Context::Trigger
        && key == "is_in_faction"
        && lint::scalar(src, entry).is_some_and(|value| !lint::is_bool(value))
    {
        out.push(
            Finding::new(
                Lint::Misnamed,
                entry.key.map_or(entry.span, |key| key.span),
                "`is_in_faction` takes `yes` or `no`, not a country".to_owned(),
            )
            .help("use `is_in_faction_with` to check for a faction with a country")
            .fix(lint::rename_key(entry, "is_in_faction_with")),
        );
    }
}

/// The trigger lints of one trigger `entry` keyed `key`.
#[expect(
    clippy::float_arithmetic,
    reason = "a percentage shown as a fraction, in a message"
)]
fn trigger(src: &str, key: &str, entry: &Entry, out: &mut Vec<Finding>) {
    if FRACTION_TRIGGERS.contains(&key)
        && let Some(value) = lint::scalar(src, entry).and_then(lint::number)
        && value > 1.0_f64
    {
        out.push(
            Finding::new(
                Lint::FractionScale,
                entry.span,
                format!("`{key}` is a value from 0 to 1, so it is never {value}"),
            )
            .help(format!(
                "write a fraction: {} is {value}%",
                value / 100.0_f64
            )),
        );
    }
    if key == "check_variable"
        && let Value::Block(block) = &entry.value
    {
        let only = block.entries.len() == 1;
        for inner in &block.entries {
            let Some(op) = inner.op else { continue };
            let Some(name) = inner.key_str(src) else {
                continue;
            };
            let compare = match op.kind {
                OpKind::Ge => "greater_than_or_equals",
                OpKind::Le => "less_than_or_equals",
                OpKind::Eq
                | OpKind::EqEq
                | OpKind::Exists
                | OpKind::Gt
                | OpKind::Lt
                | OpKind::NotEq => continue,
            };
            if CHECK_VARIABLE_FIELDS.contains(&name) {
                continue;
            }
            let value = inner.value.span().text(src);
            let fix = only.then(|| Edit {
                replacement: format!("var = {name} value = {value} compare = {compare}"),
                span: inner.span,
            });
            out.push(
                Finding::new(
                    Lint::VariableComparison,
                    inner.span,
                    format!(
                        "the short form of `check_variable` takes `=`, `<` or `>`, not `{}`, \
                         and is never true",
                        op.kind.as_str()
                    ),
                )
                .help(format!(
                    "use `var = {name} value = {value} compare = {compare}`"
                ))
                .fix(fix),
            );
        }
    }
}

/// The effect lints of one effect `entry` keyed `key`.
#[expect(
    clippy::float_arithmetic,
    reason = "a fraction shown as a percentage, in a message"
)]
fn effect(src: &str, key: &str, entry: &Entry, out: &mut Vec<Finding>) {
    if FRACTION_EFFECTS.contains(&key)
        && let Some(value) = lint::scalar(src, entry).and_then(lint::number)
        && value.abs() > 1.0_f64
    {
        out.push(
            Finding::new(
                Lint::StatEffectMagnitude,
                entry.span,
                format!(
                    "`{key}` takes a fraction (0.05 is 5%), so {value} is {:.0}%, past the cap \
                     of 100%",
                    value * 100.0_f64
                ),
            )
            .help(format!(
                "write a fraction: {value}% is {}",
                value / 100.0_f64
            )),
        );
    }
    let Value::Block(block) = &entry.value else {
        return;
    };
    if VARIABLE_EFFECTS.contains(&key) && lint::field(src, block, "value").is_some() {
        for inner in &block.entries {
            if let Some(operation) = inner.key_str(src)
                && MATH_OPERATIONS.contains(&operation)
            {
                out.push(
                    Finding::new(
                        Lint::MathBesideValue,
                        inner.span,
                        format!(
                            "`{operation}` beside `value` isn't arithmetic, so `{key}` ignores it"
                        ),
                    )
                    .help(format!(
                        "put the arithmetic inside the value: `value = {{ value = .. \
                         {operation} = .. }}`"
                    )),
                );
            }
        }
    }
    if matches!(key, "clamp_variable" | "clamp_temp_variable")
        && let (Some(min), Some(max)) = (
            lint::field_value(src, block, "min").and_then(lint::number),
            lint::field_value(src, block, "max").and_then(lint::number),
        )
        && min > max
    {
        out.push(
            Finding::new(
                Lint::ClampBounds,
                entry.span,
                format!("`{key}` has a `min` of {min} above its `max` of {max}"),
            )
            .help("swap them: the variable always ends up at `min`"),
        );
    }
    if key == "while_loop_effect"
        && let Some(field) = lint::field(src, block, "max_iterations")
    {
        out.push(
            Finding::new(
                Lint::EffectArgument,
                field.span,
                "`while_loop_effect` has no `max_iterations`: the game stops every loop after \
                 1,000 iterations"
                    .to_owned(),
            )
            .help("remove it, and end the loop with its `limit` or `break`"),
        );
    }
    if let Some(field) = lint::field(src, block, "random_select_amount")
        && let Some(amount) = lint::scalar(src, field).and_then(lint::number)
        && amount.fract() != 0.0_f64
    {
        out.push(
            Finding::new(
                Lint::EffectArgument,
                field.span,
                format!("`random_select_amount` is a number of scopes, so {amount} isn't one"),
            )
            .help("give a whole number"),
        );
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;
    use crate::cst;
    use crate::schema::FileKind;
    use crate::walk::Area;
    use std::path::Path;

    /// The findings of this module's lints in `src`, a scripted effects file
    /// unless it holds events, as `id: message`.
    fn findings(src: &str) -> Vec<String> {
        let doc = cst::parse(src).unwrap();
        let (relative, kind) = if src.contains("country_event") && src.contains("id =") {
            ("events/a.txt", FileKind::Events)
        } else {
            ("common/scripted_effects/a.txt", FileKind::Other)
        };
        let script = Script {
            area: Area::of(Path::new(relative), kind),
            doc: &doc,
        };
        let mut out = Vec::new();
        check(script, &mut out);
        out.sort_by_key(|finding| finding.span.start);
        out.iter()
            .map(|finding| format!("{}: {}", finding.lint.id(), finding.span.text(src)))
            .collect()
    }

    /// The text of `src` after every fix of this module's lints.
    fn fixed(src: &str) -> String {
        let doc = cst::parse(src).unwrap();
        let script = Script {
            area: Area::ScriptedEffects,
            doc: &doc,
        };
        let mut out = Vec::new();
        check(script, &mut out);
        cst::apply_edits(
            src,
            out.into_iter().filter_map(|finding| finding.fix).collect(),
        )
        .unwrap()
    }

    #[test]
    fn limit_in_else() {
        let src =
            "e = { if = { limit = { has_war = yes } } else = { limit = { has_war = no } } }\n";
        assert_eq!(findings(src), ["limit_in_else: limit = { has_war = no }"]);
        assert_eq!(
            fixed(src),
            "e = { if = { limit = { has_war = yes } } else_if = { limit = { has_war = no } } }\n"
        );
        assert_eq!(
            findings("e = { if = { limit = { a = b } } else = { c = d } }\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn bare_words_only_where_triggers_and_effects_go() {
        assert_eq!(
            findings("e = { if = { limit = { NOT = { my_trigger } } } \"broken\" }\n"),
            ["bare_word: my_trigger", "bare_word: \"broken\""]
        );
        // Lists in the arguments of an effect are fine.
        assert_eq!(
            findings("e = { add_ideas = { a b } give_resource_rights = { 1 2 } }\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn misnamed_triggers_and_effects() {
        let src = "e = { if = { limit = { is_at_war = yes stability > 0.5 has_command_power > 5 \
                   is_in_faction = GER is_in_faction = yes } event_country = x.1 } \
                   every_owned_controlled_state = { add_manpower = 1 } }\n";
        assert_eq!(
            findings(src),
            [
                "misnamed: is_at_war",
                "misnamed: stability",
                "misnamed: has_command_power",
                "misnamed: is_in_faction",
                "misnamed: event_country",
                "misnamed: every_owned_controlled_state",
            ]
        );
        assert_eq!(
            fixed(src),
            "e = { if = { limit = { has_war = yes has_stability > 0.5 command_power > 5 \
             is_in_faction_with = GER is_in_faction = yes } country_event = x.1 } \
             every_owned_controlled_state = { add_manpower = 1 } }\n"
        );
        // Effects named like the stats are fine; so are variables named so.
        assert_eq!(
            findings(
                "e = { army_experience = 10 if = { limit = { check_variable = { stability > 0.5 } } } }\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn values_on_the_wrong_scale() {
        assert_eq!(
            findings(
                "e = { add_stability = 5 add_war_support = -0.1 set_stability = 80 if = { limit = { has_stability > 50 has_war_support < 0.5 threat > 20 } } }\n"
            ),
            [
                "stat_effect_magnitude: add_stability = 5",
                "stat_effect_magnitude: set_stability = 80",
                "fraction_scale: has_stability > 50",
            ]
        );
    }

    #[test]
    fn variable_comparisons() {
        let src = "e = { if = { limit = { check_variable = { x >= 5 } check_variable = { var = x value = 5 compare = greater_than } check_variable = { y > 1 } } } }\n";
        assert_eq!(findings(src), ["variable_comparison: x >= 5"]);
        assert_eq!(
            fixed(src),
            "e = { if = { limit = { check_variable = { var = x value = 5 compare = greater_than_or_equals } check_variable = { var = x value = 5 compare = greater_than } check_variable = { y > 1 } } } }\n"
        );
    }

    #[test]
    fn arithmetic_beside_value_and_bad_bounds() {
        assert_eq!(
            findings(
                "e = { set_variable = { var = x value = 5 add = 3 } set_variable = { x = { value = 5 add = 3 } } clamp_variable = { var = x min = 10 max = 1 } clamp_variable = { var = x min = 1 max = 10 } }\n"
            ),
            [
                "math_beside_value: add = 3",
                "clamp_bounds: clamp_variable = { var = x min = 10 max = 1 }"
            ]
        );
    }

    #[test]
    fn effect_arguments() {
        assert_eq!(
            findings(
                "e = { while_loop_effect = { limit = { a = b } max_iterations = 5 } every_owned_state = { random_select_amount = 2.5 } every_owned_state = { random_select_amount = 2 } }\n"
            ),
            [
                "effect_argument: max_iterations = 5",
                "effect_argument: random_select_amount = 2.5"
            ]
        );
    }
}
