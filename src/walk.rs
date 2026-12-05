//! Where the game reads triggers and where it runs effects: a walk of the
//! trigger and effect blocks of a script file, for the lints.
//!
//! A definition's trigger and effect blocks are found by where they sit (an
//! event's `trigger` and `immediate`, a focus's `available` and
//! `completion_reward`, every block of a scripted effects file, ...; see
//! [`root`]). From there the walk only goes into blocks whose meaning is
//! certain: control flow (`AND`, `OR`, `NOT`, `if`, `limit`, ...), the
//! game's scope iterators (`any_owned_state`, `every_country`, ...) and
//! scopes (`GER`, `ROOT`, `FROM.FROM`, `capital_scope`, a state id, ...). Any
//! other block is a trigger's or an effect's arguments
//! (`add_opinion_modifier = { target = GER modifier = .. }`) and is not
//! walked: the lints then never mistake an argument for a trigger.

use crate::cst::{Block, Document, Entry, Value};
use crate::schema::{EVENT_TYPES, FileKind, ROOT_FOCUS_KEYS};
use std::path::{Component, Path};

/// The game's trigger scope iterators: blocks of triggers checked for each
/// scope they go through. (`any_war_score` and the like compare a number,
/// and are left out.)
const TRIGGER_ITERATORS: &[&str] = &[
    "all_active_scientist",
    "all_allied_country",
    "all_army_leader",
    "all_character",
    "all_claimant",
    "all_collection_elements",
    "all_controlled_state",
    "all_core_state",
    "all_country",
    "all_country_of",
    "all_country_with_original_tag",
    "all_enemy_country",
    "all_guaranteed_country",
    "all_military_industrial_organization",
    "all_navy_leader",
    "all_neighbor_country",
    "all_neighbor_state",
    "all_occupied_country",
    "all_of",
    "all_of_scopes",
    "all_operative_leader",
    "all_other_country",
    "all_owned_state",
    "all_purchase_contracts",
    "all_scientists",
    "all_state",
    "all_subject_countries",
    "all_unit_leader",
    "any_active_scientist",
    "any_allied_country",
    "any_army_leader",
    "any_character",
    "any_collection_element",
    "any_controlled_state",
    "any_core_state",
    "any_country",
    "any_country_division",
    "any_country_of",
    "any_country_with_core",
    "any_country_with_original_tag",
    "any_country_with_original_tag_of",
    "any_enemy_country",
    "any_guaranteed_country",
    "any_home_area_neighbor_country",
    "any_military_industrial_organization",
    "any_navy_leader",
    "any_neighbor_country",
    "any_neighbor_state",
    "any_occupied_country",
    "any_of",
    "any_of_scopes",
    "any_operative_leader",
    "any_other_country",
    "any_other_country_of",
    "any_other_country_with_original_tag_of",
    "any_owned_state",
    "any_purchase_contract",
    "any_scientist",
    "any_state",
    "any_state_division",
    "any_state_in",
    "any_state_of",
    "any_subject_country",
    "any_unit_leader",
];

/// The game's effect scope iterators: blocks of effects run in each scope
/// they go through.
const EFFECT_ITERATORS: &[&str] = &[
    "every_active_scientist",
    "every_allied_country",
    "every_army_leader",
    "every_character",
    "every_collection_element",
    "every_controlled_state",
    "every_core_state",
    "every_country",
    "every_country_division",
    "every_country_with_original_tag",
    "every_enemy_country",
    "every_faction_member",
    "every_military_industrial_organization",
    "every_navy_leader",
    "every_neighbor_country",
    "every_neighbor_state",
    "every_occupied_country",
    "every_operative",
    "every_other_country",
    "every_owned_state",
    "every_possible_country",
    "every_purchase_contract",
    "every_scientist",
    "every_state",
    "every_state_division",
    "every_subject_country",
    "every_unit_leader",
    "random_active_scientist",
    "random_allied_country",
    "random_army_leader",
    "random_character",
    "random_controlled_state",
    "random_core_state",
    "random_country",
    "random_country_division",
    "random_country_with_original_tag",
    "random_enemy_country",
    "random_military_industrial_organization",
    "random_navy_leader",
    "random_neighbor_country",
    "random_neighbor_state",
    "random_occupied_country",
    "random_operative",
    "random_other_country",
    "random_owned_controlled_state",
    "random_owned_state",
    "random_purchase_contract",
    "random_scientist",
    "random_scope_in_array",
    "random_state",
    "random_state_division",
    "random_subject_country",
    "random_unit_leader",
];

/// The effect loops over arrays and numbers, which run their effects
/// repeatedly in the same scope.
const EFFECT_LOOPS: &[&str] = &[
    "for_each_loop",
    "for_each_scope_loop",
    "for_loop_effect",
    "while_loop_effect",
];

/// Lower-case keys that open a scope.
const SCOPE_WORDS: &[&str] = &[
    "capital_scope",
    "controller",
    "faction_leader",
    "overlord",
    "owner",
];

/// The links of a scope chain (`ROOT.FROM`, `FROM.owner`): the first link
/// must be one of these, upper-case.
const SCOPE_LINKS: &[&str] = &["CONTROLLER", "FROM", "OWNER", "PREV", "ROOT", "THIS"];

/// The prefixes of a key opening a scope by name: `event_target:x`, `var:x`.
const SCOPE_PREFIXES: &[&str] = &["event_target:", "mio:", "sp:", "temp_var:", "var:"];

/// Script keywords that look like country tags.
const NOT_TAGS: &[&str] = &["AND", "LOG", "NOT", "OOB"];

/// Where a script file sits, which says what its top-level blocks are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// `common/buildings`: no trigger or effect blocks.
    Buildings,
    Characters,
    DecisionCategories,
    Decisions,
    DynamicModifiers,
    Events,
    Ideas,
    /// `common/ideologies`: no trigger or effect blocks.
    Ideologies,
    NationalFocus,
    OnActions,
    /// `common/opinion_modifiers`: no trigger or effect blocks.
    OpinionModifiers,
    /// No trigger or effect blocks this walk knows of.
    Other,
    /// `common/resources`: no trigger or effect blocks.
    Resources,
    ScriptedEffects,
    /// `common/scripted_localisation`: no trigger or effect blocks this
    /// walk knows of.
    ScriptedLocalisation,
    ScriptedTriggers,
    /// `common/modifiers`: no trigger or effect blocks.
    StaticModifiers,
    Technologies,
}

impl Area {
    /// The area of the script file at `relative` (to the mod's folder), of
    /// kind `kind`.
    pub fn of(relative: &Path, kind: FileKind) -> Self {
        match kind {
            FileKind::Characters => return Self::Characters,
            FileKind::DecisionCategories => return Self::DecisionCategories,
            FileKind::Decisions => return Self::Decisions,
            FileKind::DynamicModifiers => return Self::DynamicModifiers,
            FileKind::Events => return Self::Events,
            FileKind::Ideas => return Self::Ideas,
            FileKind::Localisation => return Self::Other,
            FileKind::NationalFocus => return Self::NationalFocus,
            FileKind::Technologies => return Self::Technologies,
            FileKind::MilitaryIndustrialOrganizations | FileKind::Other => {}
        }
        let dirs: Vec<&str> = relative
            .parent()
            .into_iter()
            .flat_map(Path::components)
            .filter_map(|component| match component {
                Component::Normal(name) => name.to_str(),
                Component::CurDir
                | Component::ParentDir
                | Component::Prefix(_)
                | Component::RootDir => None,
            })
            .collect();
        match dirs.as_slice() {
            ["common", "buildings"] => Self::Buildings,
            ["common", "ideologies"] => Self::Ideologies,
            ["common", "modifiers"] => Self::StaticModifiers,
            ["common", "resources"] => Self::Resources,
            ["common", "on_actions"] => Self::OnActions,
            ["common", "opinion_modifiers"] => Self::OpinionModifiers,
            ["common", "scripted_effects"] => Self::ScriptedEffects,
            ["common", "scripted_localisation"] => Self::ScriptedLocalisation,
            ["common", "scripted_triggers"] => Self::ScriptedTriggers,
            _ => Self::Other,
        }
    }
}

/// Whether the game reads a block's entries as triggers or runs them as
/// effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    Effect,
    Trigger,
    /// An AI weight or mean time to happen: a `factor` or `base`, `add`s,
    /// and `modifier` blocks of triggers.
    Weight,
}

/// What a walked block does with its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An explicit `AND`.
    And,
    /// `count_triggers`: true when `amount` of its triggers are.
    Count,
    /// `custom_trigger_tooltip` or `custom_override_tooltip`: its triggers
    /// or effects, shown as one line of its own.
    CustomTooltip,
    /// A definition's own trigger or effect block (`trigger`, `immediate`,
    /// `available`, a scripted effect, ...).
    Definition,
    Else,
    ElseIf,
    /// `hidden_trigger` or `hidden_effect`.
    Hidden,
    If,
    /// A scope iterator (`any_owned_state`, `every_country`, ...) or an
    /// effect loop (`while_loop_effect`, ...).
    Iterator,
    /// The `limit` of an `if`, `else_if`, iterator or loop, or an option's
    /// `trigger`.
    Limit,
    Not,
    /// An event's option.
    Option,
    Or,
    /// `random = { chance = .. }`.
    Random,
    /// `random_list`, whose entries are weighted buckets.
    RandomList,
    /// A bucket of a `random_list`.
    RandomListBucket,
    /// A scope: a country tag, a state id, `ROOT`, `capital_scope`, ...
    Scope,
    /// A `modifier` block of a weight: triggers with a `factor` or `add`.
    WeightModifier,
}

impl Kind {
    /// Whether the block's triggers must all be true (an AND): not `OR`,
    /// `NOT` or `count_triggers`.
    pub const fn is_and(self) -> bool {
        !matches!(self, Self::Count | Self::Not | Self::Or)
    }
}

/// A walked block: an entry whose value is a trigger, effect or weight
/// block.
#[derive(Debug, Clone, Copy)]
pub struct Node<'doc> {
    pub block: &'doc Block,
    pub context: Context,
    pub entry: &'doc Entry,
    /// The entry's key (unquoted).
    pub key: &'doc str,
    pub kind: Kind,
}

/// Visits every trigger, effect and weight block of `doc`, a file of
/// `area`, in pre-order. Each visit gets the block and the blocks enclosing
/// it up to its definition's own trigger or effect block, outermost first.
pub fn walk<'doc>(
    doc: &'doc Document<'_>,
    area: Area,
    visit: &mut dyn FnMut(&Node<'doc>, &[Node<'doc>]),
) {
    let src = doc.src;
    let mut path: Vec<&'doc str> = Vec::new();
    find_roots(src, &doc.root, area, &mut path, visit);
}

/// The context and kind of a definition's own block at `path` (keys from
/// the file's root to the block's own key) in a file of `area`.
fn root(area: Area, path: &[&str]) -> Option<(Context, Kind)> {
    use Context::{Effect, Trigger, Weight};
    let trigger = Some((Trigger, Kind::Definition));
    let effect = Some((Effect, Kind::Definition));
    let weight = Some((Weight, Kind::Definition));
    match (area, path) {
        (
            Area::Characters,
            ["characters", _, role, key] | ["characters", _, "instance", role, key],
        ) if *role != "instance" => match *key {
            "allowed" | "available" | "visible" | "can_be_fired" => trigger,
            "on_add" | "on_remove" => effect,
            "ai_will_do" => weight,
            _ => None,
        },
        (Area::Characters, ["characters", _, "allowed" | "allowed_civil_war"])
        | (Area::DecisionCategories, [_, "allowed" | "available" | "visible"])
        | (Area::DynamicModifiers, [_, "enable" | "remove_trigger"])
        | (Area::ScriptedTriggers, [_]) => trigger,
        (Area::Decisions, [_, _, key]) => match *key {
            "allowed"
            | "available"
            | "cancel_trigger"
            | "remove_trigger"
            | "target_root_trigger"
            | "target_trigger"
            | "visible" => trigger,
            "cancel_effect" | "complete_effect" | "remove_effect" | "timeout_effect" => effect,
            "ai_will_do" => weight,
            _ => None,
        },
        (Area::Events, [event, key]) if EVENT_TYPES.contains(event) => match *key {
            "trigger" => trigger,
            "immediate" | "after" => effect,
            "option" => Some((Effect, Kind::Option)),
            "mean_time_to_happen" => weight,
            _ => None,
        },
        (Area::Events, [event, "desc" | "title", "trigger"]) if EVENT_TYPES.contains(event) => {
            trigger
        }
        (Area::Ideas, ["ideas", _, _, key]) => match *key {
            "allowed" | "allowed_civil_war" | "available" | "cancel" | "visible" => trigger,
            "on_add" | "on_remove" => effect,
            "ai_will_do" => weight,
            _ => None,
        },
        (Area::NationalFocus, ["focus_tree", "focus", key]) => focus_field(key),
        (Area::NationalFocus, [focus, key]) if ROOT_FOCUS_KEYS.contains(focus) => focus_field(key),
        (Area::NationalFocus, ["focus_tree", "country"]) => weight,
        (Area::OnActions, ["on_actions", _, "effect"]) | (Area::ScriptedEffects, [_]) => effect,
        (Area::Technologies, ["technologies", _, key]) => match *key {
            "allow" | "allow_branch" => trigger,
            "on_research_complete" => effect,
            "ai_will_do" => weight,
            _ => None,
        },
        _ => None,
    }
}

/// The context and kind of a focus's field `key`, if a trigger, effect or
/// weight block.
fn focus_field(key: &str) -> Option<(Context, Kind)> {
    match key {
        "allow_branch" | "available" | "bypass" | "cancel" => {
            Some((Context::Trigger, Kind::Definition))
        }
        "completion_reward" | "select_effect" => Some((Context::Effect, Kind::Definition)),
        "ai_will_do" => Some((Context::Weight, Kind::Definition)),
        _ => None,
    }
}

/// Walks the blocks of `block` (at `path`) looking for definitions' own
/// trigger and effect blocks, walking each found.
fn find_roots<'doc>(
    src: &'doc str,
    block: &'doc Block,
    area: Area,
    path: &mut Vec<&'doc str>,
    visit: &mut dyn FnMut(&Node<'doc>, &[Node<'doc>]),
) {
    // Definitions nest at most a few levels deep.
    if path.len() > 6 {
        return;
    }
    for entry in &block.entries {
        let Value::Block(inner) = &entry.value else {
            continue;
        };
        let key = entry.key_str(src).unwrap_or_default();
        path.push(key);
        if let Some((context, kind)) = root(area, path) {
            let node = Node {
                block: inner,
                context,
                entry,
                key,
                kind,
            };
            let mut stack = Vec::new();
            walk_node(src, node, &mut stack, visit);
        } else {
            find_roots(src, inner, area, path, visit);
        }
        path.pop();
    }
}

/// Visits `node` and walks its children, with `stack` holding the nodes
/// enclosing it.
fn walk_node<'doc>(
    src: &'doc str,
    node: Node<'doc>,
    stack: &mut Vec<Node<'doc>>,
    visit: &mut dyn FnMut(&Node<'doc>, &[Node<'doc>]),
) {
    visit(&node, stack);
    stack.push(node);
    for entry in &node.block.entries {
        let Value::Block(inner) = &entry.value else {
            continue;
        };
        let Some(key) = entry.key_str(src) else {
            continue;
        };
        if let Some((context, kind)) = child(node.context, node.kind, key) {
            let child = Node {
                block: inner,
                context,
                entry,
                key,
                kind,
            };
            walk_node(src, child, stack, visit);
        }
    }
    stack.pop();
}

/// The context and kind of the block `key` in a block of `context` and
/// `kind`, or `None` if it is not walked (see the module docs).
pub fn child(context: Context, kind: Kind, key: &str) -> Option<(Context, Kind)> {
    use Context::{Effect, Trigger, Weight};
    let loop_limit = matches!(kind, Kind::If | Kind::ElseIf | Kind::Else | Kind::Iterator);
    match context {
        Trigger => Some((
            Trigger,
            match key {
                "AND" => Kind::And,
                "OR" => Kind::Or,
                "NOT" => Kind::Not,
                "count_triggers" => Kind::Count,
                "custom_override_tooltip" | "custom_trigger_tooltip" => Kind::CustomTooltip,
                "hidden_trigger" => Kind::Hidden,
                "if" => Kind::If,
                "else_if" => Kind::ElseIf,
                "else" => Kind::Else,
                "limit" if loop_limit => Kind::Limit,
                _ if TRIGGER_ITERATORS.contains(&key) => Kind::Iterator,
                _ if is_scope(key) => Kind::Scope,
                _ => return None,
            },
        )),
        Effect => match key {
            "if" => Some((Effect, Kind::If)),
            "else_if" => Some((Effect, Kind::ElseIf)),
            "else" => Some((Effect, Kind::Else)),
            "limit" if loop_limit => Some((Trigger, Kind::Limit)),
            "trigger" if kind == Kind::Option => Some((Trigger, Kind::Limit)),
            "ai_chance" if kind == Kind::Option => Some((Weight, Kind::Definition)),
            "modifier" if kind == Kind::RandomListBucket => Some((Trigger, Kind::WeightModifier)),
            "custom_override_tooltip" => Some((Effect, Kind::CustomTooltip)),
            "hidden_effect" => Some((Effect, Kind::Hidden)),
            "random" => Some((Effect, Kind::Random)),
            "random_list" => Some((Effect, Kind::RandomList)),
            _ if kind == Kind::RandomList => key
                .parse::<f64>()
                .is_ok()
                .then_some((Effect, Kind::RandomListBucket)),
            _ if EFFECT_ITERATORS.contains(&key) || EFFECT_LOOPS.contains(&key) => {
                Some((Effect, Kind::Iterator))
            }
            _ if is_scope(key) => Some((Effect, Kind::Scope)),
            _ => None,
        },
        Weight => (key == "modifier").then_some((Trigger, Kind::WeightModifier)),
    }
}

/// Whether `key` opens a scope: a country tag, a state id, a scope chain
/// (`ROOT`, `FROM.FROM`, `PREV.owner`), a scope word (`capital_scope`) or a
/// named scope (`event_target:x`, `var:x`).
pub fn is_scope(key: &str) -> bool {
    is_tag(key)
        || (!key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit()))
        || SCOPE_WORDS.contains(&key)
        || key
            .split('.')
            .next()
            .is_some_and(|first| SCOPE_LINKS.contains(&first))
        || SCOPE_PREFIXES.iter().any(|prefix| {
            key.strip_prefix(prefix)
                .is_some_and(|name| !name.is_empty())
        })
}

/// Whether `word` is written as a country tag: three upper-case letters or
/// digits, at least one a letter, and not a script keyword (`AND`, `NOT`).
pub fn is_tag(word: &str) -> bool {
    word.len() == 3
        && word
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && word.bytes().any(|byte| byte.is_ascii_uppercase())
        && !NOT_TAGS.contains(&word)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::*;
    use crate::cst;

    /// Every walked block of `src` (a file at `relative`) as `key:context`,
    /// indented by depth below its definition's block.
    fn walked(relative: &str, kind: FileKind, src: &str) -> Vec<String> {
        let doc = cst::parse(src).unwrap();
        let mut out = Vec::new();
        walk(
            &doc,
            Area::of(Path::new(relative), kind),
            &mut |node, parents| {
                out.push(format!(
                    "{}{}:{:?}:{:?}",
                    "  ".repeat(parents.len()),
                    node.key,
                    node.context,
                    node.kind
                ));
            },
        );
        out
    }

    #[test]
    fn walks_only_blocks_of_known_meaning() {
        let src = "country_event = {
	id = e.1
	trigger = { OR = { tag = GER GER = { has_war = yes } } has_opinion = { target = FRA value > 5 } }
	immediate = { add_opinion_modifier = { target = FRA modifier = m } if = { limit = { has_war = yes } every_owned_state = { limit = { is_core_of = ROOT } add_manpower = 1 } } }
	option = { name = e.1.a trigger = { has_war = no } ai_chance = { base = 1 modifier = { factor = 0 has_war = yes } } random_list = { 10 = { modifier = { factor = 2 } add_stability = 0.1 } 90 = { } } }
}
";
        assert_eq!(
            walked("events/e.txt", FileKind::Events, src),
            [
                "trigger:Trigger:Definition",
                "  OR:Trigger:Or",
                "    GER:Trigger:Scope",
                "immediate:Effect:Definition",
                "  if:Effect:If",
                "    limit:Trigger:Limit",
                "    every_owned_state:Effect:Iterator",
                "      limit:Trigger:Limit",
                "option:Effect:Option",
                "  trigger:Trigger:Limit",
                "  ai_chance:Weight:Definition",
                "    modifier:Trigger:WeightModifier",
                "  random_list:Effect:RandomList",
                "    10:Effect:RandomListBucket",
                "      modifier:Trigger:WeightModifier",
                "    90:Effect:RandomListBucket",
            ]
        );
    }

    #[test]
    fn finds_definitions_by_area() {
        let effects = "my_effect = { GER = { add_stability = 0.1 } }\n";
        assert_eq!(
            walked("common/scripted_effects/a.txt", FileKind::Other, effects),
            ["my_effect:Effect:Definition", "  GER:Effect:Scope"]
        );
        assert_eq!(
            walked("common/scripted_triggers/a.txt", FileKind::Other, effects),
            ["my_effect:Trigger:Definition", "  GER:Trigger:Scope"]
        );
        assert_eq!(
            walked("history/countries/GER.txt", FileKind::Other, effects),
            Vec::<String>::new()
        );
        let focus = "focus_tree = { focus = { id = f available = { has_war = yes } \
                     completion_reward = { ROOT = { add_stability = 0.1 } } } }\n";
        assert_eq!(
            walked(
                "common/national_focus/a.txt",
                FileKind::NationalFocus,
                focus
            ),
            [
                "available:Trigger:Definition",
                "completion_reward:Effect:Definition",
                "  ROOT:Effect:Scope",
            ]
        );
        let decision = "cat = { dec = { allowed = { tag = GER } complete_effect = { } } }\n";
        assert_eq!(
            walked("common/decisions/a.txt", FileKind::Decisions, decision),
            [
                "allowed:Trigger:Definition",
                "complete_effect:Effect:Definition"
            ]
        );
    }

    #[test]
    fn scopes_and_tags() {
        for scope in [
            "GER",
            "D01",
            "123",
            "ROOT",
            "FROM.FROM",
            "PREV.owner",
            "capital_scope",
            "event_target:x",
            "var:y",
        ] {
            assert!(is_scope(scope), "{scope}");
        }
        for other in [
            "NOT",
            "AND",
            "ger",
            "GERM",
            "123a",
            "event_target:",
            "has_war",
            "000",
        ] {
            assert!(!is_scope(other) || other == "000", "{other}");
        }
        assert!(!is_tag("000"));
        assert!(is_tag("D01"));
    }
}
