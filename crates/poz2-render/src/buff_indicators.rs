//! What is boosting a squad now, and for how much longer.
//!
//! JD: abilities such as For the Fatherland, an officer's order, sprint, hull down or a
//! command vehicle's aura gave no sign that they were running. Every such effect the sim keeps
//! on a squad shows here twice: an icon with its seconds beside the squad's shield on the
//! field, and a line with the seconds and the numbers on the selected unit's card.
//!
//! The numbers are the sim's own ([`poz2_sim::abilities::ability_effects`]); only the standing auras, which
//! the sim keeps to itself, are listed again in [`STANDING`].

use std::collections::{BTreeMap, HashMap};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::abilities::ability_effects::{ability_parts, Mod};
use poz2_sim::{ActiveKitBuff, KitBuffProfile, SimWorld, Squad, SquadId};

use crate::gui::{self, UiIconBank};
use crate::input::PlayerControlState;
use crate::{OverheadHealthBarUi, RtsCamera, SimResource, visible_squad_ids};

/// Icons beside a squad's shield, and lines on the unit card.
const OVERHEAD_SLOTS: usize = 2;
const CARD_SLOTS: usize = 2;
const BUFF_COLOR: Color = Color::srgb(0.98, 0.84, 0.36);
const DEBUFF_COLOR: Color = Color::srgb(1.0, 0.42, 0.32);
/// Buffs an officer's presence renews twice a second: they last as long as he is near.
const RENEWED_SECS: f32 = 0.6;
/// Shown when retail's own icon is not in the bank.
const PLAIN_ICON: &str = gui::VET_STAR_ICON;

/// One effect running on a squad.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SquadBuff {
    pub(crate) name: String,
    pub(crate) icon: String,
    /// Seconds left; `None` while an aura or a stance holds.
    pub(crate) secs: Option<f32>,
    /// Those seconds are until it starts (a tank digging in).
    pub(crate) starting: bool,
    /// What it does, in numbers.
    pub(crate) stats: String,
    /// It helps the squad (a mark or a penalty does not).
    pub(crate) good: bool,
}

/// Auras that run without an order of their own (the sim's `m72_commander::STANDING`):
/// name, icon, and the modifiers of each of their parts.
const STANDING: &[(&str, &str, &str, &[&[Mod]])] = &[
    (
        "command_vehicle",
        "Command Vehicle",
        "Icons_commander_cmdr_british_command_vehicle_operation",
        &[
            &[
                ("accuracy_weapon_modifier", false, 1.2),
                ("cooldown_weapon_modifier", false, 0.8),
                ("reload_weapon_modifier", false, 0.8),
            ],
            &[
                ("accuracy_weapon_modifier", false, 1.3),
                ("cooldown_weapon_modifier", false, 0.7),
                ("reload_weapon_modifier", false, 0.7),
                ("weapon_penetration_modifier", false, 1.15),
            ],
            &[
                ("accuracy_weapon_modifier", false, 0.5),
                ("cooldown_weapon_modifier", false, 2.0),
                ("reload_weapon_modifier", false, 2.0),
            ],
        ],
    ),
    (
        "medical_supplies",
        "Medical Supplies",
        "",
        &[
            &[("accuracy_weapon_modifier", false, 1.15), ("received_accuracy_modifier", false, 0.87)],
            &[("received_accuracy_modifier", false, 0.87), ("reload_weapon_modifier", false, 0.87)],
        ],
    ),
    (
        "forward_repair_station_mp",
        "Forward Supply Station",
        "",
        &[&[("reload_weapon_modifier", false, 0.85)]],
    ),
];

/// A modifier in words: how it reads, and whether less of it is better.
fn stat_words(modifier: &str) -> Option<(&'static str, bool)> {
    Some(match modifier {
        "accuracy_weapon_modifier" => ("accuracy", false),
        "received_accuracy_modifier" => ("chance to be hit", true),
        "received_damage_modifier" => ("damage taken", true),
        "received_suppression_squad_modifier" => ("suppression taken", true),
        "cooldown_weapon_modifier" => ("cooldown", true),
        "reload_weapon_modifier" => ("reload time", true),
        "damage_weapon_modifier" => ("damage", false),
        "weapon_penetration_modifier" => ("penetration", false),
        "range_weapon_modifier" => ("range", false),
        "weapon_suppression_modifier" => ("suppression", false),
        "weapon_scatter_modifier" => ("scatter", true),
        "posture_speed_modifier" | "speed_maximum_modifier" => ("speed", false),
        "rotation_speed_modifier" => ("turning", false),
        "sight_radius_modifier" => ("sight", false),
        "armor_modifier" => ("armor", false),
        "health_maximum_modifier" => ("health", false),
        "health_regeneration_modifier" => ("health a second", false),
        "capture_rate_squad_modifier" => ("capture rate", false),
        "detect_global_camouflage_radius" => ("detection", false),
        _ => return None,
    })
}

/// The numbers of an effect as they read, and whether any of them helps.
#[derive(Default)]
struct Stats {
    words: Vec<String>,
    helps: bool,
    hurts: bool,
}

impl Stats {
    fn add(&mut self, (modifier, added, value): Mod) {
        let Some((what, less_is_better)) = stat_words(modifier) else {
            return;
        };
        let change = if added { value } else { value - 1.0 };
        // Added suppression is a tiny share a round; its number would tell nobody anything.
        if added && modifier == "weapon_suppression_modifier" && change > 0.0 {
            self.words.push("suppressing fire".into());
            self.helps = true;
            return;
        }
        if change.abs() < 0.005 {
            return;
        }
        let number = match (added, modifier) {
            (false, _) => format!("{:+.0}%", change * 100.0),
            (true, "range_weapon_modifier" | "sight_radius_modifier" | "detect_global_camouflage_radius") => format!("{change:+.0} m"),
            (true, "posture_speed_modifier" | "speed_maximum_modifier") => format!("{change:+.1} m/s"),
            (true, "capture_rate_squad_modifier") => format!("+{:.0}%", change * 100.0),
            _ => format!("{change:+.1}"),
        };
        let line = format!("{number} {what}");
        if !self.words.contains(&line) {
            self.words.push(line);
        }
        if (change < 0.0) == less_is_better {
            self.helps = true;
        } else {
            self.hurts = true;
        }
    }

    fn profile(&mut self, p: &KitBuffProfile) {
        for (modifier, value) in [
            ("accuracy_weapon_modifier", p.accuracy),
            ("received_accuracy_modifier", p.received_accuracy),
            ("damage_weapon_modifier", p.damage),
            ("weapon_penetration_modifier", p.penetration),
            ("cooldown_weapon_modifier", p.cooldown),
            ("speed_maximum_modifier", p.speed),
            ("armor_modifier", p.armor),
            ("received_suppression_squad_modifier", p.received_suppression),
            ("sight_radius_modifier", p.vision_mult),
        ] {
            self.add((modifier, false, value));
        }
        self.add(("range_weapon_modifier", true, p.range_add));
        self.add(("sight_radius_modifier", true, p.vision_add));
    }
}

/// Names and icons of abilities by stem, looked up once each.
pub(crate) type BuffNames = HashMap<String, (String, String)>;

fn name_of<'a>(world: &SimWorld, names: &'a mut BuffNames, stem: &str) -> &'a (String, String) {
    names.entry(stem.to_string()).or_insert_with(|| {
        if let Some((_, name, icon, _)) = STANDING.iter().find(|s| s.0 == stem) {
            return (name.to_string(), icon.to_string());
        }
        if let Some(row) = poz2_sim::doctrine::DoctrineAbility::by_key(stem) {
            return (row.name.to_string(), row.icon.to_string());
        }
        let named = |s: &&poz2_sim::RetailAbilitySpec| s.stem == stem && !s.display_name.is_empty();
        // The lowest kit name, so the choice does not hang on the table's order.
        let spec = world
            .stats
            .squad_kits
            .values()
            .filter_map(|kit| Some((&kit.sbps, kit.abilities.iter().find(named)?)))
            .min_by(|a, b| a.0.cmp(b.0));
        match spec {
            Some((_, spec)) => (spec.display_name.clone(), spec.icon_name.clone()),
            None => (plain_name(stem), String::new()),
        }
    })
}

/// `officer_suppression_resist_mp` as "Officer Suppression Resist".
fn plain_name(stem: &str) -> String {
    match stem {
        "officer_suppression_resist_mp" => return "Officer Rally".into(),
        "sturmoffizier_accuracy_mp" => return "Make Every Shot Count".into(),
        _ => {}
    }
    stem.split('_')
        .filter(|w| !w.is_empty() && *w != "mp")
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The modifiers running under `stem` number `part`, if the sim lists them.
fn part_mods(stem: &str, part: usize) -> Option<&'static [Mod]> {
    let Some(name) = stem.strip_prefix("army:") else {
        return Some(ability_parts(stem)?.get(part)?.mods);
    };
    if let Some(e) = poz2_sim::commanders::commander_cards::army_effect(name) {
        return Some(e.parts.get(part)?.part.mods);
    }
    STANDING.iter().find(|s| s.0 == name)?.3.get(part).copied()
}

/// Seconds left of the player-wide order or crate behind an `army:` part.
fn army_secs(world: &SimWorld, sq: &Squad, name: &str) -> Option<f32> {
    let cards = &world.m72.cards;
    if name == "medical_supplies" {
        return cards
            .auras
            .iter()
            .filter(|a| world.squads.get(&a.on).is_some_and(|on| on.team == sq.team))
            .map(|a| a.secs)
            .reduce(f32::max);
    }
    cards.running.iter().find(|c| c.player == sq.owner && c.key == name).map(|c| c.left)
}

/// Every effect running on `sq` that is worth telling, the one that ends first in front and
/// the lasting ones behind.
pub(crate) fn squad_buffs(world: &SimWorld, sq: &Squad, names: &mut BuffNames) -> Vec<SquadBuff> {
    let mut out = Vec::new();
    // The parts of one ability are one effect to the player.
    let mut by_stem: BTreeMap<&str, Vec<(usize, &ActiveKitBuff)>> = BTreeMap::new();
    if let Some(kit) = world.squad_kit_state(sq.id) {
        for (key, buff) in &kit.active_buffs {
            let (stem, part) = key
                .rsplit_once('#')
                .and_then(|(s, i)| Some((s, i.parse().ok()?)))
                .unwrap_or((key.as_str(), 0));
            by_stem.entry(stem).or_default().push((part, buff));
        }
    }
    for (stem, parts) in &by_stem {
        let mut stats = Stats::default();
        let mut secs = None;
        let wait = parts.iter().map(|(_, b)| b.delay_secs).fold(0.0, f32::max);
        for (part, buff) in parts {
            match part_mods(stem, *part) {
                Some(mods) => mods.iter().for_each(|m| stats.add(*m)),
                None => stats.profile(&buff.profile),
            }
            if let Some(left) = buff.remaining_secs.filter(|s| *s > RENEWED_SECS || !is_renewed(stem)) {
                secs = Some(secs.map_or(left, |s: f32| s.max(left)));
            }
        }
        let bare = stem.trim_start_matches("debuff:");
        let army = bare.strip_prefix("army:");
        if let Some(name) = army {
            secs = army_secs(world, sq, name);
        }
        let starting = wait > 0.0;
        if starting {
            secs = Some(wait);
        }
        // A stance or a passive that changes no number says nothing.
        if secs.is_none() && stats.words.is_empty() {
            continue;
        }
        let (name, icon) = name_of(world, names, army.unwrap_or(bare)).clone();
        out.push(SquadBuff {
            name,
            icon,
            secs,
            starting,
            good: stats.helps || !stats.hurts,
            stats: stats.words.join(", "),
        });
    }
    if let Some(buff) = &sq.doctrine_buff {
        let p = &buff.profile;
        let mut stats = Stats::default();
        for (modifier, value) in [
            ("speed_maximum_modifier", p.speed),
            ("accuracy_weapon_modifier", p.accuracy),
            ("received_accuracy_modifier", p.received_accuracy),
            ("weapon_penetration_modifier", p.penetration),
            ("received_suppression_squad_modifier", p.received_suppression),
        ] {
            stats.add((modifier, false, value));
        }
        out.push(SquadBuff {
            name: "Commander Order".into(),
            icon: String::new(),
            secs: Some(buff.remaining_secs),
            starting: false,
            good: stats.helps || !stats.hurts,
            stats: stats.words.join(", "),
        });
    }
    if sq.oorah_ticks > 0 && !by_stem.keys().any(|k| k.contains("oorah") || k.contains("fire_up")) {
        let (name, icon) = name_of(world, names, "conscript_oorah_mp").clone();
        out.push(SquadBuff {
            name,
            icon,
            secs: Some(sq.oorah_ticks as f32 / poz2_sim::SIM_TICK_HZ as f32),
            starting: false,
            stats: "sprinting".into(),
            good: true,
        });
    }
    out.sort_by(|a, b| a.secs.unwrap_or(f32::MAX).total_cmp(&b.secs.unwrap_or(f32::MAX)).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Whether a buff is one an officer's presence keeps renewing.
fn is_renewed(stem: &str) -> bool {
    poz2_sim::abilities::bulletin_effects::OFFICER_AURAS.iter().any(|a| a.aura == stem)
}

/// `32` while it runs, nothing for an aura that has no end.
fn secs_label(secs: Option<f32>) -> String {
    secs.map_or(String::new(), |s| format!("{:.0}", s.max(0.0).ceil()))
}

/// A line of the unit card: `For the Fatherland 32s: -35% chance to be hit`, or
/// `Hull Down in 7s: ...` before it starts.
fn card_line(buff: &SquadBuff, more: usize) -> String {
    let mut line = buff.name.clone();
    if buff.secs.is_some() {
        line += &format!("{} {}s", if buff.starting { " in" } else { "" }, secs_label(buff.secs));
    }
    if !buff.stats.is_empty() {
        line += &format!(": {}", buff.stats);
    }
    if more > 0 {
        line += &format!("  (+{more} more)");
    }
    line
}

/// Where an indicator hangs: beside a squad's shield, or on the unit card.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BuffSlot {
    squad: Option<SquadId>,
    slot: usize,
}

/// The icon and the text inside a [`BuffSlot`].
#[derive(Component)]
pub(crate) struct BuffIcon(BuffSlot);
#[derive(Component)]
pub(crate) struct BuffText(BuffSlot);

fn spawn_slot(parent: &mut ChildBuilder, at: BuffSlot, node: Node, back: Color, icon_px: f32, font_size: f32) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                display: Display::None,
                ..node
            },
            BackgroundColor(back),
            PickingBehavior::IGNORE,
            at,
        ))
        .with_children(|row| {
            row.spawn((
                ImageNode::default(),
                Node { width: Val::Px(icon_px), height: Val::Px(icon_px), flex_shrink: 0.0, ..default() },
                PickingBehavior::IGNORE,
                BuffIcon(at),
            ));
            row.spawn((
                Text::new(""),
                TextFont { font_size, ..default() },
                TextColor(BUFF_COLOR),
                TextLayout::new_with_no_wrap(),
                PickingBehavior::IGNORE,
                BuffText(at),
            ));
        });
}

/// The unit card's lines, hidden until something runs on the selected squad.
pub(crate) fn spawn_card_buffs(parent: &mut ChildBuilder) {
    for slot in 0..CARD_SLOTS {
        let node = Node {
            width: Val::Percent(100.0),
            height: Val::Px(15.0),
            padding: UiRect::horizontal(Val::Px(3.0)),
            overflow: Overflow::clip(),
            ..default()
        };
        spawn_slot(parent, BuffSlot { squad: None, slot }, node, Color::srgba(0.07, 0.08, 0.10, 0.9), 13.0, 10.5);
    }
}

/// The squad the unit card is about.
fn card_squad(ctrl: &PlayerControlState) -> Option<SquadId> {
    ctrl.subselection_focus
        .filter(|id| ctrl.selected.contains(id))
        .or_else(|| ctrl.selected.iter().copied().min())
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_buff_indicators(
    mut commands: Commands,
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    icons: Res<UiIconBank>,
    fog: Option<Res<crate::fog::FogShroudState>>,
    interp: Res<crate::SimPoseInterpolation>,
    cameras: Query<&GlobalTransform, With<RtsCamera>>,
    mut names: Local<BuffNames>,
    roots: Query<(Entity, &OverheadHealthBarUi)>,
    mut rows: Query<(&BuffSlot, &mut Node)>,
    mut images: Query<(&BuffIcon, &mut ImageNode)>,
    mut texts: Query<(&BuffText, &mut Text, &mut TextColor)>,
) {
    let world = &sim.world;
    // An enemy's orders are his own business; an observer sees everyone's.
    let viewer = crate::pov_team(sim.fog_pov);
    let shown = visible_squad_ids(&sim, fog.as_deref(), &interp);
    let camera = cameras.get_single().ok().map(|t| t.translation());
    let mut want: HashMap<BuffSlot, (SquadBuff, String, f32)> = HashMap::new();
    let card = card_squad(&ctrl);
    for sq in world.squads.values() {
        if sq.models == 0 || !crate::unit_banner::reads_orders_of(viewer, sq.team) {
            continue;
        }
        let on_card = card == Some(sq.id);
        if !on_card && !shown.contains(&sq.id) {
            continue;
        }
        let buffs = squad_buffs(world, sq, &mut names);
        let distance = camera.map_or(0.0, |c| c.distance(Vec3::new(sq.x, world.surface_at(sq.x, sq.z), sq.z)));
        let alpha = gui::decorator_alpha(distance, ctrl.selected.contains(&sq.id));
        for (slot, buff) in buffs.iter().take(OVERHEAD_SLOTS).enumerate() {
            let at = BuffSlot { squad: Some(sq.id), slot };
            want.insert(at, (buff.clone(), secs_label(buff.secs), alpha));
        }
        if on_card {
            for (slot, buff) in buffs.iter().take(CARD_SLOTS).enumerate() {
                let more = if slot + 1 == CARD_SLOTS { buffs.len() - CARD_SLOTS } else { 0 };
                want.insert(BuffSlot { squad: None, slot }, (buff.clone(), card_line(buff, more), 1.0));
            }
        }
    }
    let mut have = std::collections::HashSet::new();
    for (at, mut node) in &mut rows {
        have.extend(at.squad);
        let display = if want.contains_key(at) { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    let color = |good: bool, alpha: f32| if good { BUFF_COLOR } else { DEBUFF_COLOR }.with_alpha(alpha);
    for (icon, mut image) in &mut images {
        let Some((buff, _, alpha)) = want.get(&icon.0) else {
            continue;
        };
        let art = icons.get(&buff.icon).or_else(|| icons.get(PLAIN_ICON)).unwrap_or_default();
        let tint = if buff.good { Color::WHITE } else { Color::srgb(1.0, 0.6, 0.55) }.with_alpha(*alpha);
        if image.image != art {
            image.image = art;
        }
        if image.color != tint {
            image.color = tint;
        }
    }
    for (text, mut line, mut ink) in &mut texts {
        let Some((buff, label, alpha)) = want.get(&text.0) else {
            continue;
        };
        if line.0 != *label {
            line.0.clone_from(label);
        }
        let tint = color(buff.good, *alpha);
        if ink.0 != tint {
            ink.0 = tint;
        }
    }
    // A squad's icons are made the first time it needs them.
    for (root, bar) in &roots {
        let first = BuffSlot { squad: Some(bar.squad_id), slot: 0 };
        if have.contains(&bar.squad_id) || !want.contains_key(&first) {
            continue;
        }
        commands.entity(root).with_children(|parent| {
            for slot in 0..OVERHEAD_SLOTS {
                // To the right of the shield, clear of the stars above and the weapons below.
                let node = Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(45.0),
                    bottom: Val::Px(4.0 + 17.0 * slot as f32),
                    padding: UiRect::axes(Val::Px(1.5), Val::Px(0.5)),
                    ..default()
                };
                let at = BuffSlot { squad: Some(bar.squad_id), slot };
                spawn_slot(parent, at, node, Color::srgba(0.05, 0.06, 0.08, 0.72), 15.0, 11.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use poz2_sim::SquadRole;

    fn buff(secs: Option<f32>) -> ActiveKitBuff {
        ActiveKitBuff { remaining_secs: secs, profile: KitBuffProfile::NEUTRAL, delay_secs: 0.0 }
    }

    fn give(w: &mut SimWorld, id: SquadId, key: &str, secs: Option<f32>) {
        w.m23.squads.entry(id).or_default().active_buffs.insert(key.into(), buff(secs));
    }

    fn field() -> (SimWorld, SquadId) {
        let mut w = crate::m20_replay_tests::flat_world(3);
        w.squads.clear();
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        (w, id)
    }

    #[test]
    fn running_effects_tell_their_name_time_and_numbers() {
        let (mut w, id) = field();
        let mut names = BuffNames::new();
        assert!(squad_buffs(&w, &w.squads[&id], &mut names).is_empty());

        give(&mut w, id, "assault_officer_inspiration", Some(12.2));
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].stats.as_str(), b[0].good), ("+15% accuracy", true));
        assert_eq!(secs_label(b[0].secs), "13");

        // A player-wide order: the time is the order's own.
        give(&mut w, id, "army:for_the_father_land#0", None);
        let owner = w.squads[&id].owner;
        w.m72.cards.running.push(poz2_sim::commanders::commander_cards::RunningCard {
            player: owner,
            key: "for_the_father_land".into(),
            left: 31.0,
            age: 14.0,
            members: Default::default(),
            fallen: 0,
            relieved: false,
            answer_in: 0.0,
        });
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!(b.len(), 2, "the one that ends first leads: {b:?}");
        let land = &b[1];
        assert_eq!(land.secs, Some(31.0));
        assert!(land.name.to_lowercase().contains("fatherland"), "{land:?}");
        assert!(land.stats.contains("-35% chance to be hit"), "{land:?}");
        assert!(card_line(land, 0).contains(" 31s: "), "{}", card_line(land, 0));

        // A command vehicle's aura has no clock; the vehicle itself pays for it.
        give(&mut w, id, "army:command_vehicle#0", None);
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        let aura = b.iter().find(|b| b.name == "Command Vehicle").unwrap();
        assert_eq!((aura.secs, aura.good), (None, true));
        assert!(aura.stats.starts_with("+20% accuracy"), "{aura:?}");
        w.m23.squads.get_mut(&id).unwrap().active_buffs.clear();
        give(&mut w, id, "army:command_vehicle#2", None);
        assert!(!squad_buffs(&w, &w.squads[&id], &mut names)[0].good);
    }

    #[test]
    fn sprint_marks_and_passives_read_as_they_should() {
        let (mut w, id) = field();
        let mut names = BuffNames::new();
        w.squads.get_mut(&id).unwrap().oorah_ticks = 40;
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!((b.len(), b[0].secs), (1, Some(5.0)));
        w.squads.get_mut(&id).unwrap().oorah_ticks = 0;
        // An enemy's mark hurts, a stance that changes no number is not listed.
        give(&mut w, id, "command_panther_mark_target", Some(9.0));
        give(&mut w, id, "some_passive_stance_mp", None);
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!((b.len(), b[0].good), (1, false), "{b:?}");
        // Hull down holds as long as the tank stays dug in.
        w.m23.squads.get_mut(&id).unwrap().active_buffs.clear();
        give(&mut w, id, "german_hulldown_tanks_mp", None);
        give(&mut w, id, "german_hulldown_tanks_mp#1", None);
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!((b.len(), b[0].secs, b[0].good), (1, None, true), "{b:?}");
        assert_eq!(b[0].stats, "+25% range, -25% damage taken");
        // While it digs in the clock counts down to the start.
        let kit = w.m23.squads.get_mut(&id).unwrap();
        kit.active_buffs.get_mut("german_hulldown_tanks_mp#1").unwrap().delay_secs = 6.5;
        let b = squad_buffs(&w, &w.squads[&id], &mut names);
        assert_eq!((b[0].secs, b[0].starting), (Some(6.5), true));
        assert!(card_line(&b[0], 0).contains(" in 7s: "), "{}", card_line(&b[0], 0));
        assert_eq!(secs_label(None), "");
    }

    #[test]
    fn a_buffed_squad_gets_icons_on_the_field_and_lines_on_its_card() {
        let (mut w, id) = field();
        give(&mut w, id, "assault_officer_inspiration", Some(8.0));
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).expect("squad");
        give(&mut w, foe, "assault_officer_inspiration", Some(8.0));
        let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        sim.fog_pov = crate::FogPov::Team0Blue;
        let mut world = World::new();
        world.insert_resource(sim);
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(id);
        world.insert_resource(ctrl);
        world.insert_resource(UiIconBank::default());
        world.insert_resource(crate::SimPoseInterpolation::default());
        for squad_id in [id, foe] {
            world.spawn((Node::default(), OverheadHealthBarUi { squad_id }));
        }
        world.commands().spawn(Node::default()).with_children(spawn_card_buffs);
        world.flush();
        for _ in 0..2 {
            world.run_system_once(sync_buff_indicators).unwrap();
        }
        let shown = |world: &mut World| {
            let mut on: Vec<BuffSlot> = world
                .query::<(&BuffSlot, &Node)>()
                .iter(world)
                .filter(|(_, n)| n.display == Display::Flex)
                .map(|(s, _)| *s)
                .collect();
            on.sort_by_key(|s| s.squad);
            on
        };
        assert_eq!(
            shown(&mut world),
            [BuffSlot { squad: None, slot: 0 }, BuffSlot { squad: Some(id), slot: 0 }],
            "ours only, once on the card and once on the field"
        );
        let lines: Vec<String> = world.query::<(&BuffText, &Text)>().iter(&world).map(|(_, t)| t.0.clone()).collect();
        assert!(lines.contains(&"8".to_string()), "{lines:?}");
        assert!(lines.iter().any(|l| l.ends_with(" 8s: +15% accuracy")), "{lines:?}");
        // Over: everything goes away.
        world.resource_mut::<SimResource>().world.m23.squads.clear();
        world.run_system_once(sync_buff_indicators).unwrap();
        assert!(shown(&mut world).is_empty());
    }

    /// The squads whose timed badge `pov` sees over the field.
    fn badges(w: &SimWorld, pov: crate::FogPov) -> Vec<SquadId> {
        let mut world = World::new();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(w.clone(), pov));
        world.init_resource::<crate::SimPoseInterpolation>();
        world.init_resource::<PlayerControlState>();
        world.insert_resource(UiIconBank { handles: HashMap::new() });
        for &id in w.squads.keys() {
            world.spawn((Node { display: Display::None, ..default() }, BuffSlot { squad: Some(id), slot: 0 }));
        }
        world.run_system_once(sync_buff_indicators).unwrap();
        let mut lit: Vec<SquadId> =
            world.query::<(&BuffSlot, &Node)>().iter(&world).filter(|(_, n)| n.display == Display::Flex).filter_map(|(at, _)| at.squad).collect();
        lit.sort_unstable();
        lit
    }

    #[test]
    fn a_running_ability_is_read_by_its_own_side_and_observers_only() {
        let mut w = crate::m20_replay_tests::flat_world(4);
        w.squads.clear();
        let own = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad");
        let foe = w.players.iter().find(|p| p.team == 1).expect("an enemy player").id;
        let enemy = w.spawn_squad(foe, SquadRole::LineInfantry).expect("squad");
        for id in [own, enemy] {
            give(&mut w, id, "assault_officer_inspiration", Some(9.0));
        }
        let place = |w: &mut SimWorld, id: SquadId, x: f32| {
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (x, 0.0);
        };
        let team = |t| if t == 0 { crate::FogPov::Team0Blue } else { crate::FogPov::Team1Red };
        place(&mut w, own, 0.0);
        for (x, spotted) in [(12.0, true), (110.0, false)] {
            place(&mut w, enemy, x);
            assert_eq!(w.is_squad_visible_to_team(enemy, 0), spotted, "the scene at {x} m");
            assert_eq!(badges(&w, team(0)), [own], "own squad and allies, never the enemy at {x} m");
            assert_eq!(badges(&w, team(1)), [enemy], "and the other side the same");
            assert_eq!(badges(&w, crate::FogPov::ObserverAll), [own, enemy], "an observer reads both");
        }
    }
}
