//! Lints of logic that can't do what it says: triggers that are never or
//! always true, branches that never run, fields the game ignores where they
//! are, and effects that undo themselves.

use crate::cst::{Block, Entry, OpKind, Value};
use crate::lint::{self, Finding, Lint, Script};
use crate::schema::{EVENT_TYPES, ROOT_FOCUS_KEYS};
use crate::walk::{self, Area, Context, Kind, Node};
use std::collections::{HashMap, HashSet};

/// Triggers that hold one value at a time: two different values of one in
/// an AND are never both true.
const SINGLE_VALUED: &[&str] = &[
    "has_country_leader_ideology",
    "has_government",
    "original_tag",
    "tag",
];

/// Triggers that check what changes in play, which a decision's `allowed`
/// (checked once, when the game starts) doesn't see change.
const DYNAMIC_TRIGGERS: &[&str] = &[
    "check_variable",
    "controls_state",
    "date",
    "has_army_manpower",
    "has_capitulated",
    "has_completed_focus",
    "has_country_flag",
    "has_global_flag",
    "has_government",
    "has_idea",
    "has_manpower",
    "has_opinion",
    "has_political_power",
    "has_stability",
    "has_war",
    "has_war_support",
    "is_in_faction",
    "is_puppet",
    "is_subject",
    "num_of_civilian_factories",
    "num_of_factories",
    "num_of_military_factories",
    "owns_state",
];

/// Fields of a mission, which a decision without `days_mission_timeout`
/// ignores.
const MISSION_FIELDS: &[&str] = &["activation", "selectable_mission", "timeout_effect"];

/// The fields of an event fire that delay it.
const DELAYS: &[&str] = &[
    "days",
    "hours",
    "months",
    "random",
    "random_days",
    "random_hours",
];

/// Runs this module's lints over `script`.
pub fn check(script: Script<'_, '_>, out: &mut Vec<Finding>) {
    let src = script.src();
    walk::walk(script.doc, script.area, &mut |node, parents| {
        if node.context == Context::Trigger {
            if node.kind.is_and() {
                contradictions(src, node.block, out);
            }
            if node.kind == Kind::Or {
                tautology(src, node, out);
            }
            if node.kind != Kind::Count {
                duplicates(src, node.block, out);
            }
            if node.kind == Kind::CustomTooltip {
                for entry in &node.block.entries {
                    if entry.key_str(src) == Some("hidden_trigger")
                        && let Value::Block(hidden) = &entry.value
                    {
                        out.push(
                            Finding::new(
                                Lint::TooltipHidesHidden,
                                entry.key.map_or(entry.span, |key| key.span),
                                format!(
                                    "`{}` hides its triggers already, so this `hidden_trigger` \
                                     changes nothing",
                                    node.key
                                ),
                            )
                            .help("unwrap its triggers")
                            .fix(lint::unwrap_edit(src, entry, hidden)),
                        );
                    }
                }
            }
        }
        if matches!(node.context, Context::Trigger | Context::Effect) {
            branches(src, node.block, out);
        }
        if node.context == Context::Effect {
            effects(src, node.block, out);
        }
        if matches!(script.area, Area::Decisions | Area::DecisionCategories)
            && node.context == Context::Trigger
            && let Some(root) = parents.first().copied().or(Some(*node))
            && root.key == "allowed"
            && root.kind == Kind::Definition
        {
            allowed(src, node.block, out);
        }
    });
    match script.area {
        Area::Events => events(src, &script.doc.root, out),
        Area::Decisions => decisions(src, &script.doc.root, out),
        Area::NationalFocus => {
            focus_order(src, &script.doc.root, out);
            crate::focus_grid::check(src, &script.doc.root, out);
        }
        Area::Characters
        | Area::DecisionCategories
        | Area::DynamicModifiers
        | Area::Ideas
        | Area::OnActions
        | Area::OpinionModifiers
        | Area::Other
        | Area::ScriptedEffects
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Buildings
        | Area::Ideologies
        | Area::Resources
        | Area::ScriptedLocalisation
        | Area::Technologies => {}
    }
}

/// Reports two values of a single-valued trigger in `block`, an AND.
fn contradictions(src: &str, block: &Block, out: &mut Vec<Finding>) {
    let mut first: HashMap<&str, (&str, &Entry)> = HashMap::new();
    for entry in &block.entries {
        let Some(key) = entry.key_str(src) else {
            continue;
        };
        if !SINGLE_VALUED.contains(&key) || entry.op.map(|op| op.kind) != Some(OpKind::Eq) {
            continue;
        }
        let Some(value) = lint::scalar(src, entry) else {
            continue;
        };
        // A scope (`tag = ROOT`) or variable may hold either value.
        let literal = if key.ends_with("tag") {
            walk::is_tag(value)
        } else {
            !value.contains([':', '.', '@', '[']) && value.bytes().any(|b| b.is_ascii_lowercase())
        };
        if !literal {
            continue;
        }
        match first.get(key) {
            Some(&(other, _)) if !other.eq_ignore_ascii_case(value) => out.push(
                Finding::new(
                    Lint::ContradictoryAnd,
                    entry.span,
                    format!(
                        "`{key}` can't be both `{other}` and `{value}`, so these triggers are \
                         never all true"
                    ),
                )
                .help("to accept either, put both in an `OR`"),
            ),
            Some(_) => {}
            None => {
                first.insert(key, (value, entry));
            }
        }
    }
}

/// Reports an `OR` (`node`) holding a trigger set both to `yes` and `no`.
fn tautology(src: &str, node: &Node<'_>, out: &mut Vec<Finding>) {
    let mut seen: HashMap<&str, bool> = HashMap::new();
    for entry in &node.block.entries {
        let (Some(key), Some(op)) = (entry.key_str(src), entry.op) else {
            continue;
        };
        let Some(value) = lint::scalar(src, entry).filter(|value| lint::is_bool(value)) else {
            continue;
        };
        if op.kind != OpKind::Eq {
            continue;
        }
        let yes = value.eq_ignore_ascii_case("yes");
        if seen.get(key).is_some_and(|&other| other != yes) {
            out.push(
                Finding::new(
                    Lint::TautologicalOr,
                    node.entry.span,
                    format!(
                        "this `OR` has both `{key} = yes` and `{key} = no`, so it is always true"
                    ),
                )
                .help("check which of its triggers was meant"),
            );
            return;
        }
        seen.insert(key, yes);
    }
}

/// Reports a trigger written twice in the trigger block `block`.
fn duplicates(src: &str, block: &Block, out: &mut Vec<Finding>) {
    let mut seen: HashSet<String> = HashSet::new();
    for entry in &block.entries {
        if entry.key.is_none() {
            continue;
        }
        let text = lint::normalised(src, entry);
        if !seen.insert(text) {
            out.push(
                Finding::new(
                    Lint::DuplicateCondition,
                    entry.span,
                    "this trigger is written twice in the same block, so one of them does nothing"
                        .to_owned(),
                )
                .help("remove it, or write the trigger that was meant"),
            );
        }
    }
}

/// Reports, in each `if` .. `else_if` chain of `block`, an `else_if` whose
/// `limit` implies an earlier branch's, which therefore never runs.
fn branches(src: &str, block: &Block, out: &mut Vec<Finding>) {
    // The limits of the chain so far.
    let mut chain: Vec<&Block> = Vec::new();
    for entry in &block.entries {
        let key = entry.key_str(src);
        let Value::Block(branch) = &entry.value else {
            chain.clear();
            continue;
        };
        let limit = lint::field(src, branch, "limit").and_then(|limit| limit.value.as_block());
        match key {
            Some("if") => {
                chain.clear();
                chain.extend(limit);
            }
            Some("else_if") => {
                if let Some(limit) = limit {
                    if !limit.entries.is_empty()
                        && chain.iter().any(|earlier| implies(src, limit, earlier))
                    {
                        out.push(
                            Finding::new(
                                Lint::ShadowedBranch,
                                entry.key.map_or(entry.span, |key| key.span),
                                "this `else_if` never runs: whenever its `limit` is true, the \
                                 `limit` of a branch above it is too, and the first branch that \
                                 matches wins"
                                    .to_owned(),
                            )
                            .help("put the narrower branch first"),
                        );
                    }
                    chain.push(limit);
                } else {
                    chain.clear();
                }
            }
            _ => chain.clear(),
        }
    }
}

/// Whether the triggers of `later` (an AND) can only be true when those of
/// `earlier` are: each trigger of `earlier` is written in `later` too, or
/// implied by a comparison of `later` with a stricter number.
fn implies(src: &str, later: &Block, earlier: &Block) -> bool {
    !earlier.entries.is_empty()
        && earlier.entries.iter().all(|wanted| {
            let text = lint::normalised(src, wanted);
            later
                .entries
                .iter()
                .any(|given| lint::normalised(src, given) == text || stricter(src, given, wanted))
        })
}

/// Whether the comparison `given` (`x > 10`) implies `wanted` (`x > 5`):
/// the same key compared the same way with a strictly stricter number.
/// Whether `>` is strict varies between triggers, so only a number strictly
/// past the other counts.
fn stricter(src: &str, given: &Entry, wanted: &Entry) -> bool {
    let (Some(key), Some(other)) = (given.key_str(src), wanted.key_str(src)) else {
        return false;
    };
    let (Some(given_op), Some(wanted_op)) = (given.op, wanted.op) else {
        return false;
    };
    let (Some(a), Some(b)) = (
        lint::scalar(src, given).and_then(lint::number),
        lint::scalar(src, wanted).and_then(lint::number),
    ) else {
        return false;
    };
    let above = |op: OpKind| matches!(op, OpKind::Gt | OpKind::Ge);
    let below = |op: OpKind| matches!(op, OpKind::Lt | OpKind::Le);
    key == other
        && ((above(given_op.kind) && above(wanted_op.kind) && a > b)
            || (below(given_op.kind) && below(wanted_op.kind) && a < b))
}

/// The effect lints of the effect block `block`.
fn effects(src: &str, block: &Block, out: &mut Vec<Finding>) {
    for entry in &block.entries {
        let Value::Block(inner) = &entry.value else {
            continue;
        };
        match entry.key_str(src) {
            Some("swap_ideas") => {
                if let (Some(removed), Some(added)) = (
                    lint::field_value(src, inner, "remove_idea"),
                    lint::field_value(src, inner, "add_idea"),
                ) && removed == added
                {
                    out.push(
                        Finding::new(
                            Lint::NoopEffect,
                            entry.span,
                            format!("this `swap_ideas` removes `{removed}` and adds it back"),
                        )
                        .help("swap it for the idea that was meant, or remove it"),
                    );
                }
            }
            Some("add_building_construction") => {
                for selector in &inner.entries {
                    if selector.key_str(src) != Some("province") {
                        continue;
                    }
                    let Value::Block(provinces) = &selector.value else {
                        continue;
                    };
                    for province in &provinces.entries {
                        if province.key_str(src) == Some("province") {
                            out.push(
                                Finding::new(
                                    Lint::ConstructionProvince,
                                    province.span,
                                    "the `province` block of `add_building_construction` takes \
                                     provinces as `id`, so nothing is built here"
                                        .to_owned(),
                                )
                                .help("write `id = <province>`")
                                .fix(lint::rename_key(province, "id")),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Reports triggers in a decision's `allowed` (or a trigger block inside
/// it, `block`) that check what changes in play.
fn allowed(src: &str, block: &Block, out: &mut Vec<Finding>) {
    for entry in &block.entries {
        if let Some(key) = entry.key_str(src)
            && DYNAMIC_TRIGGERS.contains(&key)
        {
            out.push(
                Finding::new(
                    Lint::AllowedIsStatic,
                    entry.span,
                    format!(
                        "`allowed` is checked once, when the game starts, so `{key}` here never \
                         sees a change in play"
                    ),
                )
                .help("move it to `visible` or `available`"),
            );
        }
    }
}

/// The event lints of an event file whose root is `root`.
fn events(src: &str, root: &Block, out: &mut Vec<Finding>) {
    for entry in &root.entries {
        let (Some(event_type), Value::Block(event)) = (entry.key_str(src), &entry.value) else {
            continue;
        };
        if !EVENT_TYPES.contains(&event_type) {
            continue;
        }
        let Some(id) = lint::field_value(src, event, "id") else {
            continue;
        };
        if let Some(immediate) =
            lint::field(src, event, "immediate").and_then(|e| e.value.as_block())
        {
            self_fires(src, id, immediate, out);
        }
    }
}

/// Reports, in an event's `immediate` (or a `hidden_effect` in it,
/// `block`), a fire of the event itself (`id`) with no delay.
fn self_fires(src: &str, id: &str, block: &Block, out: &mut Vec<Finding>) {
    for entry in &block.entries {
        let Some(key) = entry.key_str(src) else {
            continue;
        };
        if key == "hidden_effect"
            && let Value::Block(hidden) = &entry.value
        {
            self_fires(src, id, hidden, out);
            continue;
        }
        if !EVENT_TYPES.contains(&key) {
            continue;
        }
        let fired = match &entry.value {
            Value::Scalar(scalar) => Some(scalar.unquoted(src)),
            Value::Block(fire) => {
                if DELAYS
                    .iter()
                    .any(|delay| lint::field(src, fire, delay).is_some())
                {
                    None
                } else {
                    lint::field_value(src, fire, "id")
                }
            }
            Value::Tagged { .. } => None,
        };
        if fired == Some(id) {
            out.push(
                Finding::new(
                    Lint::SelfFiringEvent,
                    entry.span,
                    format!(
                        "event `{id}` fires itself from its `immediate` with no delay, every \
                         time, so it never stops"
                    ),
                )
                .help("give the fire a delay (`days = 1`) or a condition, if it should repeat"),
            );
        }
    }
}

/// The decision lints of a decisions file whose root is `root`.
fn decisions(src: &str, root: &Block, out: &mut Vec<Finding>) {
    for category in &root.entries {
        let Value::Block(decisions) = &category.value else {
            continue;
        };
        for decision in &decisions.entries {
            let Value::Block(fields) = &decision.value else {
                continue;
            };
            let name = decision.key_str(src).unwrap_or_default();
            if lint::field(src, fields, "days_mission_timeout").is_none() {
                for field in &fields.entries {
                    // `selectable_mission = no` is the default, which the
                    // redundant-field lint reports.
                    if let Some(key) = field.key_str(src)
                        && MISSION_FIELDS.contains(&key)
                        && !(key == "selectable_mission"
                            && lint::scalar(src, field)
                                .is_some_and(|value| value.eq_ignore_ascii_case("no")))
                    {
                        out.push(
                            Finding::new(
                                Lint::DecisionFieldKind,
                                field.key.map_or(field.span, |key| key.span),
                                format!(
                                    "`{key}` is a field of a mission, and `{name}` has no \
                                     `days_mission_timeout`, so the game ignores it"
                                ),
                            )
                            .help("give the decision a `days_mission_timeout`, or remove it"),
                        );
                    }
                }
            }
            if let Some(field) = lint::field(src, fields, "cancel_if_not_visible")
                && lint::scalar(src, field).is_some_and(|value| value.eq_ignore_ascii_case("yes"))
                && lint::field(src, fields, "visible").is_none()
            {
                out.push(
                    Finding::new(
                        Lint::DecisionFieldKind,
                        field.span,
                        format!(
                            "`{name}` has no `visible`, so it is always visible and \
                             `cancel_if_not_visible` never cancels it"
                        ),
                    )
                    .help("give it a `visible`, or remove `cancel_if_not_visible`"),
                );
            }
        }
    }
}

/// Reports a focus positioned relative to a focus later in the file: the
/// game places focuses in file order, so the later one has no position yet.
fn focus_order(src: &str, root: &Block, out: &mut Vec<Finding>) {
    // Each focus's own block, in file order.
    let mut focuses: Vec<&Block> = Vec::new();
    for entry in &root.entries {
        let Value::Block(block) = &entry.value else {
            continue;
        };
        match entry.key_str(src) {
            Some("focus_tree") => focuses.extend(block.entries.iter().filter_map(|focus| {
                (focus.key_str(src) == Some("focus"))
                    .then(|| focus.value.as_block())
                    .flatten()
            })),
            Some(key) if ROOT_FOCUS_KEYS.contains(&key) => focuses.push(block),
            _ => {}
        }
    }
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (index, focus) in focuses.iter().enumerate() {
        if let Some(id) = lint::field_value(src, focus, "id") {
            first.entry(id).or_insert(index);
        }
    }
    for (index, focus) in focuses.iter().enumerate() {
        let Some(field) = lint::field(src, focus, "relative_position_id") else {
            continue;
        };
        let Some(other) = lint::scalar(src, field) else {
            continue;
        };
        if first.get(other).is_some_and(|&at| at > index) {
            out.push(
                Finding::new(
                    Lint::OutOfOrder,
                    field.span,
                    format!(
                        "this focus is placed relative to `{other}`, which comes later in the \
                         file: the game places focuses in file order"
                    ),
                )
                .help("move this focus after it (`hearty --format` sorts focuses so)"),
            );
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;
    use crate::cst;
    use crate::schema::FileKind;
    use std::path::Path;

    /// The findings of this module's lints in `src`, a file at `relative`,
    /// as `id: text`.
    fn findings_in(relative: &str, kind: FileKind, src: &str) -> Vec<String> {
        let doc = cst::parse(src).unwrap();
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

    fn findings(src: &str) -> Vec<String> {
        findings_in("common/scripted_effects/a.txt", FileKind::Other, src)
    }

    #[test]
    fn contradictions_only_in_an_and() {
        assert_eq!(
            findings("e = { if = { limit = { tag = USA tag = CHI } } }\n"),
            ["contradictory_and: tag = CHI"]
        );
        for fine in [
            "e = { if = { limit = { OR = { tag = USA tag = CHI } } } }\n",
            "e = { if = { limit = { NOT = { tag = USA tag = CHI } } } }\n",
            "e = { if = { limit = { tag = USA tag = ROOT } } }\n",
            "e = { if = { limit = { tag = USA USA = { tag = CHI } } } }\n",
        ] {
            assert_eq!(findings(fine), Vec::<String>::new(), "{fine}");
        }
    }

    #[test]
    fn tautologies_and_duplicates() {
        assert_eq!(
            findings("e = { if = { limit = { OR = { has_war = yes has_war = no } } } }\n"),
            ["tautological_or: OR = { has_war = yes has_war = no }"]
        );
        assert_eq!(
            findings(
                "e = { if = { limit = { OR = { has_war = yes is_ai = no has_war = yes } } } }\n"
            ),
            ["duplicate_condition: has_war = yes"]
        );
        // Counted triggers may repeat; effects may run twice.
        assert_eq!(
            findings(
                "e = { if = { limit = { count_triggers = { amount = 2 a = yes a = yes } } } add_stability = 0.1 add_stability = 0.1 }\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn shadowed_branches() {
        assert_eq!(
            findings(
                "e = { if = { limit = { x > 5 } } else_if = { limit = { x > 10 } } else_if = { limit = { x < 2 } } }\n"
            ),
            ["shadowed_branch: else_if"]
        );
        assert_eq!(
            findings(
                "e = { if = { limit = { has_war = yes } } else_if = { limit = { has_war = yes is_ai = no } } }\n"
            ),
            ["shadowed_branch: else_if"]
        );
        for fine in [
            // `>` may mean `>=` for some triggers: only a stricter number counts.
            "e = { if = { limit = { x > 5 } } else_if = { limit = { x >= 5 } } }\n",
            "e = { if = { limit = { x > 10 } } else_if = { limit = { x > 5 } } }\n",
            "e = { if = { limit = { has_war = yes is_ai = no } } else_if = { limit = { has_war = yes } } }\n",
            "e = { if = { limit = { a = yes } } b = c else_if = { limit = { a = yes } } }\n",
        ] {
            assert_eq!(findings(fine), Vec::<String>::new(), "{fine}");
        }
    }

    #[test]
    fn tooltips_and_noops() {
        assert_eq!(
            findings(
                "e = { if = { limit = { custom_trigger_tooltip = { tooltip = t hidden_trigger = { a = b } } } } swap_ideas = { remove_idea = x add_idea = x } add_building_construction = { type = bunker province = { province = 12 } } }\n"
            ),
            [
                "tooltip_hides_hidden: hidden_trigger",
                "noop_effect: swap_ideas = { remove_idea = x add_idea = x }",
                "construction_province: province = 12",
            ]
        );
    }

    #[test]
    fn self_firing_events() {
        let src = "country_event = { id = e.1 immediate = { country_event = e.1 hidden_effect = { country_event = { id = e.1 } } country_event = { id = e.1 days = 1 } } option = { country_event = e.1 } }\n";
        assert_eq!(
            findings_in("events/e.txt", FileKind::Events, src),
            [
                "self_firing_event: country_event = e.1",
                "self_firing_event: country_event = { id = e.1 }",
            ]
        );
    }

    #[test]
    fn decisions() {
        let src = "cat = { dec = { allowed = { tag = GER has_war = yes } timeout_effect = { } cancel_if_not_visible = yes } mission = { days_mission_timeout = 30 timeout_effect = { } visible = { a = b } cancel_if_not_visible = yes } }\n";
        assert_eq!(
            findings_in("common/decisions/a.txt", FileKind::Decisions, src),
            [
                "allowed_is_static: has_war = yes",
                "decision_field_kind: timeout_effect",
                "decision_field_kind: cancel_if_not_visible = yes",
            ]
        );
    }

    #[test]
    fn focuses_out_of_order() {
        let src = "focus_tree = { focus = { id = b relative_position_id = a } focus = { id = a } focus = { id = c relative_position_id = a x = 2 } }\n";
        assert_eq!(
            findings_in("common/national_focus/a.txt", FileKind::NationalFocus, src),
            ["out_of_order: relative_position_id = a"]
        );
    }
}
