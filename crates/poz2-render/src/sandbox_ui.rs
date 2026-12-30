//! The sandbox panel: field any unit at the cursor, set veterancy, heal, delete, fill the
//! bank, lift the fog, freeze the enemy, and read how one squad fares against another.
//!
//! Every tool is a [`SandboxAction`] handed to [`SimWorld::sandbox_apply`], which refuses a
//! networked match and a replay itself. This module never shows the panel there either, and
//! asks for nothing it was not shown for.

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use poz2_sim::sandbox::{
    EnemyStance, Matchup, SANDBOX_GRANT, SANDBOX_MAX_VET, SandboxAction, SandboxClass, SandboxOutcome, SandboxOwner,
    SandboxUnit, SandboxVenue, sandbox_catalog,
};
use poz2_sim::{CoverLevel, Faction, SimWorld, SquadId};

use crate::camera::RtsCamera;
use crate::gui::{self, PauseMenuState};
use crate::input::{EnemyInspectTarget, PlacementMode, PlayerControlState, claim_ui_pointer, handle_player_rts_input};
use crate::lobby::{LobbyState, NetMode};
use crate::observer_hud::{in_match, set_text, spawn_line};
use crate::postgame::clip_chars;
use crate::ui_chrome::{Chrome, Plate};
use crate::ui_button::{Button, Interaction};
use crate::{FogPov, ReplayRecorder, SimResource};

/// Units listed at a time where the screen has the height; at least [`FEWEST_ROWS`].
const ROWS: usize = 10;
const FEWEST_ROWS: usize = 3;
const ROW_H: f32 = 22.0;
/// Height of the panel around its list: whole, and on a short canvas, where its two parts take
/// turns.
const PANEL_REST_H: f32 = 364.0;
const SHORT_REST_H: f32 = 202.0;
const PANEL_W: f32 = 372.0;
/// Right of the PLAYERS chip and of the TEAM pill below it.
const PANEL_LEFT: f32 = 120.0;
const CHIP_TOP: f32 = 22.0;
const PANEL_TOP: f32 = 48.0;
const PANEL_GAP: f32 = 4.0;
const PANEL_Z: i32 = 47;
const INSPECTOR_W: f32 = 330.0;
/// Above the command card's tabs and the stance chip.
const INSPECTOR_LIFT: f32 = 44.0;
const QUERY_MAX: usize = 32;
/// How near the cursor an enemy has to stand to be read, with the fog lifted.
const HOVER_M: f32 = 4.0;

const PANEL_BG: Color = Color::srgba(0.05, 0.06, 0.075, 0.95);
const EDGE: Color = Color::srgb(0.42, 0.46, 0.50);
const BUTTON: Color = Color::srgba(0.13, 0.15, 0.17, 0.95);
const BUTTON_HOVER: Color = Color::srgba(0.24, 0.27, 0.30, 0.98);
const BUTTON_ON: Color = Color::srgba(0.42, 0.33, 0.10, 0.98);
const GOLD: Color = Color::srgb(0.98, 0.82, 0.32);
const TEXT: Color = Color::srgb(0.90, 0.92, 0.90);
const DIM: Color = Color::srgb(0.60, 0.64, 0.66);
const GOOD: Color = Color::srgb(0.55, 0.86, 0.48);
const BAD: Color = Color::srgb(0.96, 0.46, 0.38);

/// A button of the sandbox.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// The chip that opens and closes the panel.
    Panel,
    /// Show the other part of the panel on a short canvas.
    Part(Part),
    Search,
    Army(Option<Faction>),
    Class(Option<SandboxClass>),
    Owner(SandboxOwner),
    /// A line of the unit list.
    Unit(usize),
    Page(bool),
    /// Field the armed unit where the camera looks.
    AtCamera,
    Vet(u8),
    Heal,
    Delete,
    Grant,
    Fill,
    Instant,
    Fog,
    Stance,
}

/// The two parts of the panel. A big HUD on a small screen has no room for both above the
/// minimap.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Part {
    /// Pick a unit and field it.
    #[default]
    Units,
    /// What is done to squads and to the match.
    Tools,
}

/// Shown on the short panel only (the tabs), or on the whole one only (the heading they replace).
#[derive(Component)]
struct ShortOnly(bool);

#[derive(Component)]
struct ToolText(Tool);

#[derive(Component)]
pub struct SandboxPanel;

#[derive(Component)]
struct SandboxNote;

#[derive(Component)]
struct UnitList;

#[derive(Component)]
pub struct MatchupPanel;

/// A value of the inspector.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Attacker,
    Target,
    Distance,
    Accuracy,
    Penetration,
    Cover,
    Dps,
    Bands,
    Kill,
}

/// What the panel is set to.
#[derive(Resource, Debug, Default)]
pub struct SandboxUi {
    pub open: bool,
    catalog: Vec<SandboxUnit>,
    /// The match the catalogue was read from.
    catalog_seed: Option<u64>,
    query: String,
    typing: bool,
    army: Option<Faction>,
    class: Option<SandboxClass>,
    owner: SandboxOwner,
    /// First listed unit.
    first: usize,
    /// Rows short of [`ROWS`] on this screen.
    rows_cut: usize,
    /// Whether only `part` of the panel fits this screen.
    short: bool,
    part: Part,
    /// Unit the next click on the battlefield fields.
    armed: Option<(String, String)>,
    note: String,
    queue: Vec<SandboxAction>,
}

/// How many units the panel lists on a canvas (UI px), and whether it has to be the short panel:
/// it ends above the largest minimap.
fn rows_on(canvas: Vec2) -> (usize, bool) {
    let map = gui::MINIMAP_BOX_PX.1 * crate::hud_scale::minimap_factor(crate::hud_scale::MinimapSize::ExtraLarge, canvas);
    let room = |rest: f32| ((canvas.y - map - PANEL_TOP - rest) / ROW_H).max(0.0) as usize;
    let whole = room(PANEL_REST_H);
    let short = whole < FEWEST_ROWS;
    let rows = if short { room(SHORT_REST_H) } else { whole };
    (rows.clamp(FEWEST_ROWS, ROWS), short)
}

impl SandboxUi {
    fn rows(&self) -> usize {
        ROWS - self.rows_cut
    }

    fn listed(&self) -> Vec<&SandboxUnit> {
        self.catalog
            .iter()
            .filter(|u| self.army.is_none_or(|a| u.faction == a) && self.class.is_none_or(|c| u.class == c))
            .filter(|u| u.matches(&self.query))
            .collect()
    }

    /// Move the list by `steps` units, keeping it full.
    fn scroll(&mut self, steps: i32) {
        let last = self.listed().len().saturating_sub(self.rows());
        self.first = self.first.saturating_add_signed(steps as isize).min(last);
    }

    /// Everything a match leaves behind goes with it.
    fn put_away(&mut self) {
        if self.open || self.typing || self.armed.is_some() || !self.queue.is_empty() || self.catalog_seed.is_some() {
            *self = Self {
                army: self.army,
                class: self.class,
                owner: self.owner,
                rows_cut: self.rows_cut,
                short: self.short,
                ..Self::default()
            };
        }
    }
}

// ---- who may use it ----------------------------------------------------------------------

fn venue_of(net: &NetMode, session: bool, replay: bool) -> SandboxVenue {
    if replay {
        SandboxVenue::Replay
    } else if session || !matches!(net, NetMode::Offline) {
        SandboxVenue::Networked
    } else {
        SandboxVenue::Offline
    }
}

fn venue(sim: &SimResource) -> SandboxVenue {
    venue_of(&sim.active_net, crate::session_peer_active(), crate::replay_playback_active())
}

// ---- what the tools act on ---------------------------------------------------------------

/// The selected squads, else the enemy squad being inspected.
fn chosen_squads(ctrl: &PlayerControlState) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = ctrl.selected.iter().copied().collect();
    ids.sort_unstable();
    if ids.is_empty() {
        ids.extend(ctrl.inspected_enemy);
    }
    ids
}

/// The squad whose fire the inspector reads.
fn reading_attacker(world: &SimWorld, ctrl: &PlayerControlState) -> Option<SquadId> {
    let alive = |id: &SquadId| world.squads.get(id).is_some_and(|s| s.models > 0);
    ctrl.focus_order().into_iter().find(alive)
}

/// The enemy under the cursor, else the one the squad was told to attack.
fn reading_target(sim: &SimResource, ctrl: &PlayerControlState, attacker: SquadId) -> Option<SquadId> {
    let world = &sim.world;
    let me = world.squads.get(&attacker)?;
    let at = ctrl.hover_world.filter(|_| !ctrl.ui_pointer_busy);
    let hovered = at.and_then(|at| {
        if sim.fog_pov != FogPov::ObserverAll {
            let ground = Some((at.x, at.z));
            return match crate::input::enemy_inspect_pick(sim, sim.local_player_id, ground, None) {
                Some(EnemyInspectTarget::Squad(id)) => Some(id),
                _ => None,
            };
        }
        let away = |x: f32, z: f32| (x - at.x).hypot(z - at.z);
        world
            .squads
            .values()
            .filter(|s| s.team != me.team && s.models > 0 && s.boarded_in.is_none() && away(s.x, s.z) < HOVER_M)
            .min_by(|a, b| away(a.x, a.z).total_cmp(&away(b.x, b.z)).then(a.id.cmp(&b.id)))
            .map(|s| s.id)
    });
    let team = me.team;
    let seen = |id: &SquadId| sim.fog_pov == FogPov::ObserverAll || world.is_squad_visible_to_team(*id, team);
    hovered.or_else(|| me.focus_target.filter(seen))
}

// ---- input -------------------------------------------------------------------------------

/// Typing in the search field. It runs before anything reads the keyboard and leaves no key
/// behind, so a name typed here is never a hotkey.
pub(crate) fn type_search(mut ui: ResMut<SandboxUi>, mut keys: ResMut<ButtonInput<KeyCode>>, mut typed: MessageReader<KeyboardInput>) {
    if !ui.typing {
        typed.clear();
        // Escape puts the armed unit down before it means anything else.
        if ui.armed.is_some() && keys.just_pressed(KeyCode::Escape) {
            keys.clear_just_pressed(KeyCode::Escape);
            ui.armed = None;
        }
        return;
    }
    let mut query = ui.query.clone();
    for event in typed.read().filter(|e| e.state == ButtonState::Pressed) {
        match &event.logical_key {
            Key::Enter | Key::Escape => ui.typing = false,
            Key::Backspace => {
                query.pop();
            }
            Key::Space => query.push(' '),
            Key::Character(t) => query.push_str(t.as_str()),
            _ => {}
        }
    }
    if query != ui.query {
        ui.query = query.chars().filter(|c| !c.is_control()).take(QUERY_MAX).collect();
        ui.first = 0;
    }
    keys.reset_all();
}

/// Clicks on the panel, and on the battlefield while a unit is armed.
#[allow(clippy::too_many_arguments)]
fn use_sandbox(
    sim: Res<SimResource>,
    lobby: Option<Res<LobbyState>>,
    pause: Option<Res<PauseMenuState>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    cameras: Query<&RtsCamera>,
    panels: Query<&Interaction, With<SandboxPanel>>,
    tools: Query<(&Tool, &Interaction)>,
    pressed: Query<(&Tool, &Interaction), Changed<Interaction>>,
    mut ui: ResMut<SandboxUi>,
    mut ctrl: ResMut<PlayerControlState>,
    mut sfx: MessageWriter<crate::audio::GameSfx>,
) {
    let notches: f32 = wheel.read().map(|w| w.y).sum();
    let playing = in_match(lobby.as_deref()) && !pause.is_some_and(|p| p.open) && ctrl.human_playing_team0;
    if sim.world.sandbox_allowed(venue(&sim)).is_err() || !in_match(lobby.as_deref()) {
        ui.put_away();
        return;
    }
    if !playing {
        ui.typing = false;
        return;
    }
    if ui.catalog_seed != Some(sim.world.seed) {
        ui.catalog = sandbox_catalog(&sim.world.stats);
        ui.catalog_seed = Some(sim.world.seed);
    }
    let over = |i: &Interaction| *i != Interaction::None;
    let on_panel = panels.iter().any(over) || tools.iter().any(|(_, i)| over(i));
    // Read before this panel claims it: the command card or the minimap is under the pointer.
    let elsewhere = ctrl.ui_pointer_busy || on_panel;
    claim_ui_pointer(&mut ctrl, on_panel);
    if on_panel && notches.abs() > 0.01 {
        ui.scroll(if notches > 0.0 { -3 } else { 3 });
    }
    let press = mouse.just_pressed(MouseButton::Left) || mouse.just_pressed(MouseButton::Right);
    if press && ui.typing && !tools.iter().any(|(t, i)| *t == Tool::Search && over(i)) {
        ui.typing = false;
    }
    let clicks: Vec<Tool> = pressed.iter().filter(|(_, i)| **i == Interaction::Pressed).map(|(t, _)| *t).collect();
    for tool in clicks {
        sfx.write(crate::audio::GameSfx::UiClick);
        press_tool(&mut ui, &sim, &ctrl, cameras.single().ok(), tool);
    }

    // A build order or an ability in hand takes the cursor back.
    if ctrl.mode != PlacementMode::Normal || !ui.open {
        ui.armed = None;
    }
    let Some((key, _)) = ui.armed.clone() else { return };
    let buttons = [MouseButton::Left, MouseButton::Right];
    // The click that fields a unit selects and orders nothing.
    claim_ui_pointer(&mut ctrl, mouse.any_pressed(buttons) || mouse.any_just_released(buttons));
    if elsewhere {
        return;
    }
    if mouse.just_pressed(MouseButton::Right) {
        ui.armed = None;
    } else if let Some(at) = ctrl.hover_world.filter(|_| mouse.just_pressed(MouseButton::Left)) {
        let owner = ui.owner;
        ui.queue.push(SandboxAction::Spawn { key, owner, x: at.x, z: at.z });
    }
}

fn press_tool(ui: &mut SandboxUi, sim: &SimResource, ctrl: &PlayerControlState, camera: Option<&RtsCamera>, tool: Tool) {
    let squads = || chosen_squads(ctrl);
    let action = match tool {
        Tool::Panel => {
            ui.open = !ui.open;
            ui.typing = false;
            return;
        }
        Tool::Part(part) => {
            ui.part = part;
            return;
        }
        Tool::Search => {
            ui.typing = true;
            return;
        }
        Tool::Army(army) => {
            (ui.army, ui.first) = (army, 0);
            return;
        }
        Tool::Class(class) => {
            (ui.class, ui.first) = (class, 0);
            return;
        }
        Tool::Owner(owner) => {
            ui.owner = owner;
            return;
        }
        Tool::Page(next) => {
            let page = ui.rows() as i32;
            ui.scroll(if next { page } else { -page });
            return;
        }
        Tool::Unit(row) => {
            let unit = ui.listed().get(ui.first + row).map(|u| (u.key.clone(), u.name.clone()));
            // A second click on the armed unit puts it down.
            ui.armed = unit.filter(|unit| ui.armed.as_ref() != Some(unit));
            return;
        }
        Tool::AtCamera => {
            let (Some((key, _)), Some(camera)) = (ui.armed.clone(), camera) else {
                ui.note = "Pick a unit from the list first.".into();
                return;
            };
            SandboxAction::Spawn { key, owner: ui.owner, x: camera.focus.x, z: camera.focus.z }
        }
        Tool::Vet(level) => SandboxAction::SetVeterancy { squads: squads(), level },
        Tool::Heal => SandboxAction::Heal { squads: squads() },
        Tool::Delete => {
            SandboxAction::Delete { squads: squads(), defenses: ctrl.selected_defense.into_iter().collect() }
        }
        Tool::Grant => SandboxAction::GiveResources,
        Tool::Fill => SandboxAction::FillResources,
        Tool::Instant => {
            SandboxAction::SetInstantProduction(!sim.world.sandbox.instant_production.contains(&sim.local_player_id))
        }
        Tool::Fog => SandboxAction::SetFogRevealed(sim.fog_pov != FogPov::ObserverAll),
        Tool::Stance => SandboxAction::SetEnemyStance(sim.world.sandbox.enemy_stance.next()),
    };
    ui.queue.push(action);
}

/// Hand the queued tools to the simulation. After its step, before the corpses are drawn: a
/// deleted squad leaves none.
fn apply_sandbox(
    mut ui: ResMut<SandboxUi>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    recorder: Option<ResMut<ReplayRecorder>>,
) {
    let venue = venue(&sim);
    if let Some(mut recorder) = recorder
        && recorder.setup.is_some()
        && sim.world.sandbox_allowed(venue).is_ok()
    {
        // The tools are no orders and are on no tape, so a replay would show another match.
        drop(recorder.disarm(sim.world.tick, crate::lobby::unix_now()));
    }
    if ui.queue.is_empty() {
        return;
    }
    let pid = sim.local_player_id;
    for action in std::mem::take(&mut ui.queue) {
        let done = sim.world.sandbox_apply(pid, action.clone(), venue);
        if done.is_ok() {
            match &action {
                SandboxAction::SetFogRevealed(on) => {
                    let own = match sim.world.players.get(usize::from(pid)).map(|p| p.team) {
                        Some(1) => FogPov::Team1Red,
                        _ => FogPov::Team0Blue,
                    };
                    sim.fog_pov = if *on { FogPov::ObserverAll } else { own };
                }
                SandboxAction::Delete { squads, .. } => {
                    ctrl.selected.retain(|id| !squads.contains(id));
                    ctrl.selected_defense = None;
                    ctrl.inspected_enemy = ctrl.inspected_enemy.filter(|id| !squads.contains(id));
                }
                _ => {}
            }
        }
        ui.note = match done {
            Ok(outcome) => note_of(&action, outcome, ui.armed.as_ref().map(|(_, name)| name.as_str())),
            Err(refusal) => refusal.message().to_string(),
        };
    }
}

fn note_of(action: &SandboxAction, outcome: SandboxOutcome, armed: Option<&str>) -> String {
    let squads = |n: usize| if n == 1 { "1 squad".to_string() } else { format!("{n} squads") };
    match (action, outcome) {
        (SandboxAction::Spawn { owner, .. }, _) => {
            format!("Fielded {} ({}).", clip_chars(armed.unwrap_or("unit"), 28), owner.label())
        }
        (SandboxAction::SetVeterancy { level, .. }, SandboxOutcome::Changed(n)) => {
            format!("{} at veterancy {level}.", squads(n))
        }
        (SandboxAction::Heal { .. }, SandboxOutcome::Changed(n)) => format!("{} back to full health.", squads(n)),
        (SandboxAction::Delete { .. }, SandboxOutcome::Changed(n)) => format!("Removed {n}."),
        (SandboxAction::GiveResources | SandboxAction::FillResources, _) => "Resources added.".into(),
        (SandboxAction::SetInstantProduction(on), _) => {
            format!("Production and recharges are {}.", if *on { "instant" } else { "back to normal" })
        }
        (SandboxAction::SetFogRevealed(on), _) => if *on { "Fog of war lifted." } else { "Fog of war is back." }.into(),
        (SandboxAction::SetEnemyStance(stance), _) => format!("Enemy: {}.", stance.label()),
        _ => String::new(),
    }
}

// ---- the picture -------------------------------------------------------------------------

fn army_tab(army: Option<Faction>) -> &'static str {
    match army {
        None => "All",
        Some(Faction::Soviet) => "SOV",
        Some(Faction::Wehrmacht) => "OST",
        Some(Faction::UsForces) => "USF",
        Some(Faction::Okw) => "OKW",
        Some(Faction::British) => "UKF",
    }
}

/// A button's caption, and whether it is lit.
fn tool_look(ui: &SandboxUi, sim: &SimResource, listed: &[&SandboxUnit], tool: Tool) -> (String, bool) {
    let world = &sim.world;
    let on_off = |on: bool| if on { "On" } else { "Off" };
    let (text, lit) = match tool {
        Tool::Panel => ("SANDBOX", ui.open),
        Tool::Part(Part::Units) => ("Units", ui.part == Part::Units),
        Tool::Part(Part::Tools) => ("Squads & match", ui.part == Part::Tools),
        Tool::Search if ui.typing => return (format!("{}|", ui.query), true),
        Tool::Search if ui.query.is_empty() => ("Search units...", false),
        Tool::Search => return (ui.query.clone(), false),
        Tool::Army(army) => (army_tab(army), ui.army == army),
        Tool::Class(class) => (class.map_or("All", SandboxClass::label), ui.class == class),
        Tool::Owner(owner) => (owner.label(), ui.owner == owner),
        Tool::Unit(row) => {
            let Some(unit) = listed.get(ui.first + row) else { return Default::default() };
            let lit = ui.armed.as_ref().is_some_and(|(key, _)| *key == unit.key);
            return (format!("{}  {}", army_tab(Some(unit.faction)), clip_chars(&unit.name, 38)), lit);
        }
        Tool::Page(false) => ("<", false),
        Tool::Page(true) => (">", false),
        Tool::AtCamera => ("Field at camera", false),
        Tool::Vet(level) => return (format!("Vet {level}"), false),
        Tool::Heal => ("Full heal", false),
        Tool::Delete => ("Delete", false),
        Tool::Grant => {
            let (manpower, munitions, fuel) = SANDBOX_GRANT;
            return (format!("+{manpower:.0} MP / +{munitions:.0} Mun / +{fuel:.0} Fuel"), false);
        }
        Tool::Fill => ("Fill max", false),
        Tool::Instant => {
            let on = world.sandbox.instant_production.contains(&sim.local_player_id);
            return (format!("Instant build & recharge: {}", on_off(on)), on);
        }
        Tool::Fog => {
            let lifted = sim.fog_pov == FogPov::ObserverAll;
            return (format!("Fog: {}", on_off(!lifted)), lifted);
        }
        Tool::Stance => {
            let stance = world.sandbox.enemy_stance;
            return (format!("Enemy: {}", stance.label()), stance != EnemyStance::Active);
        }
    };
    (text.to_string(), lit)
}

fn note_text(ui: &SandboxUi) -> String {
    match &ui.armed {
        Some((_, name)) if ui.note.is_empty() || !ui.note.starts_with("Fielded") => {
            format!("Click the ground to field {}. Right click stops.", clip_chars(name, 24))
        }
        _ if ui.note.is_empty() => "Pick a unit, then click the ground.".into(),
        _ => ui.note.clone(),
    }
}

fn percent(share: f32) -> String {
    format!("{:.0}%", share * 100.0)
}

/// A line of the inspector: its text and colour.
fn reading(m: &Matchup, line: Reading) -> (String, Color) {
    let shoots = m.guns.first().is_some_and(|g| g.guns > 0);
    match line {
        Reading::Attacker => (clip_chars(&m.attacker, 30), GOLD),
        Reading::Target => (clip_chars(&m.target, 30), BAD),
        Reading::Distance if m.in_range() => (format!("{:.1} m of {:.0} m", m.distance, m.max_range), TEXT),
        Reading::Distance if m.distance < m.min_range => {
            (format!("{:.1} m, too close (min {:.0} m)", m.distance, m.min_range), BAD)
        }
        Reading::Distance => (format!("{:.1} m, out of range ({:.0} m)", m.distance, m.max_range), BAD),
        Reading::Accuracy => (percent(m.hit_chance()), TEXT),
        Reading::Penetration => {
            let plate = if m.rear { "rear armor" } else { "armor" };
            let tint = if m.pen_chance() >= 0.5 { GOOD } else { BAD };
            (format!("{:.0} vs {plate} {:.0}: {}", m.penetration, m.armor, percent(m.pen_chance())), tint)
        }
        Reading::Cover => {
            let name = match (m.garrisoned, m.negative_cover, m.cover) {
                (true, ..) => "Garrison",
                (_, true, _) => "Exposed (red)",
                (_, _, CoverLevel::Open) => "None",
                (_, _, CoverLevel::Light) => "Light",
                (_, _, CoverLevel::Heavy) => "Heavy",
            };
            (format!("{name}: acc x{:.2}, dmg x{:.2}", m.cover_accuracy, m.cover_damage), TEXT)
        }
        Reading::Dps if !shoots => ("Fires on order only".into(), DIM),
        Reading::Dps if m.blast_radius > 0.0 => (format!("{:.1} + blast {:.1} m", m.dps(), m.blast_radius), GOLD),
        Reading::Dps => (format!("{:.1}", m.dps()), GOLD),
        Reading::Bands => {
            let at: Vec<String> = m.bands.iter().map(|(_, dps)| format!("{dps:.1}")).collect();
            let far: Vec<String> = m.bands.iter().map(|(dist, _)| format!("{dist:.0}")).collect();
            (format!("{} ({} m)", at.join(" / "), far.join("/")), TEXT)
        }
        Reading::Kill => match m.time_to_kill() {
            Some(secs) if secs < 600.0 => (format!("{secs:.1} s for {:.0} HP", m.target_hp), GOOD),
            _ => (format!("Never ({:.0} HP)", m.target_hp), BAD),
        },
    }
}

fn show(node: &mut Mut<Node>, shown: bool) {
    let display = if shown { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
}

/// Fit the panel and its list to the window.
fn fit_list(
    windows: Query<&Window, With<PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    mut ui: ResMut<SandboxUi>,
    mut lists: Query<&mut Node, With<UnitList>>,
) {
    let (Ok(window), Some(scale)) = (windows.single(), scale) else { return };
    let (rows, short) = rows_on(window.size() / scale.0.max(0.01));
    if ui.short != short {
        ui.short = short;
    }
    if ui.rows() != rows {
        ui.rows_cut = ROWS - rows;
        ui.scroll(0);
    }
    let height = Val::Px(rows as f32 * ROW_H);
    for mut list in &mut lists {
        if list.height != height {
            list.height = height;
        }
    }
}

type PanelNodes = (With<SandboxPanel>, Without<Tool>, Without<MatchupPanel>);
type PartNodes = (Or<(With<Part>, With<ShortOnly>)>, Without<SandboxPanel>, Without<Tool>, Without<MatchupPanel>);
type InspectorNodes = (With<MatchupPanel>, Without<Tool>);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn paint_sandbox(
    sim: Res<SimResource>,
    ui: Res<SandboxUi>,
    ctrl: Res<PlayerControlState>,
    lobby: Option<Res<LobbyState>>,
    pause: Option<Res<PauseMenuState>>,
    mut panels: Query<&mut Node, PanelNodes>,
    mut parts: Query<(Option<&Part>, Option<&ShortOnly>, &mut Node), PartNodes>,
    mut inspectors: Query<&mut Node, InspectorNodes>,
    mut tools: Query<(&Tool, &Interaction, &mut Node, &mut BackgroundColor)>,
    mut captions: Query<(&ToolText, &mut Text, &mut TextColor), Without<SandboxNote>>,
    mut notes: Query<(&mut Text, &mut TextColor), With<SandboxNote>>,
    mut readings: Query<(&Reading, &mut Text, &mut TextColor), (Without<ToolText>, Without<SandboxNote>)>,
) {
    let offered = sim.world.sandbox_allowed(venue(&sim)).is_ok()
        && in_match(lobby.as_deref())
        && !pause.is_some_and(|p| p.open)
        && ctrl.human_playing_team0;
    let open = offered && ui.open;
    for mut node in &mut panels {
        show(&mut node, open);
    }
    for (part, only, mut node) in &mut parts {
        let turn = part.is_none_or(|part| !ui.short || *part == ui.part);
        show(&mut node, turn && only.is_none_or(|only| only.0 == ui.short));
    }
    let matchup = offered
        .then(|| reading_attacker(&sim.world, &ctrl))
        .flatten()
        .and_then(|a| sim.world.matchup(a, reading_target(&sim, &ctrl, a)?));
    for mut node in &mut inspectors {
        show(&mut node, matchup.is_some());
    }
    if let Some(m) = &matchup {
        for (line, mut text, mut color) in &mut readings {
            let (want, tint) = reading(m, *line);
            set_text(&mut text, &mut color, want, tint);
        }
    }
    let listed = if open { ui.listed() } else { Vec::new() };
    for (tool, interaction, mut node, mut fill) in &mut tools {
        let shown = match tool {
            Tool::Panel => offered,
            Tool::Unit(row) => *row < ui.rows() && ui.first + row < listed.len(),
            _ => true,
        };
        show(&mut node, shown);
        let (_, lit) = tool_look(&ui, &sim, &listed, *tool);
        let want = match (*interaction != Interaction::None, lit) {
            (true, _) => BUTTON_HOVER,
            (_, true) => BUTTON_ON,
            _ => BUTTON,
        };
        fill.set_if_neq(BackgroundColor(want));
    }
    if !offered {
        return;
    }
    let ally = sim.world.sandbox_owner(sim.local_player_id, SandboxOwner::Ally).is_some();
    for (ToolText(tool), mut text, mut color) in &mut captions {
        let (want, lit) = tool_look(&ui, &sim, &listed, *tool);
        let tint = match tool {
            Tool::Owner(SandboxOwner::Ally) if !ally => DIM,
            Tool::Search if !lit && ui.query.is_empty() => DIM,
            _ if lit => GOLD,
            _ => TEXT,
        };
        set_text(&mut text, &mut color, want, tint);
    }
    for (mut text, mut color) in &mut notes {
        let shown = (ui.first + ui.rows()).min(listed.len());
        let count = match listed.len() {
            0 => "No unit matches".to_string(),
            all => format!("{}-{shown} of {all}", ui.first + 1),
        };
        set_text(&mut text, &mut color, format!("{count}\n{}", note_text(&ui)), DIM);
    }
}

// ---- the panel ---------------------------------------------------------------------------

fn button(parent: &mut ChildSpawnerCommands<'_>, tool: Tool, grow: f32, plate: Option<Plate>) {
    let left = matches!(tool, Tool::Unit(_) | Tool::Search);
    let mut spawned = parent.spawn((
        Button,
        tool,
        Node {
            height: Val::Px(21.0),
            flex_grow: grow,
            padding: UiRect::horizontal(Val::Px(if left { 7.0 } else { 5.0 })),
            border: UiRect::all(Val::Px(1.0)),
            align_items: AlignItems::Center,
            justify_content: if left { JustifyContent::FlexStart } else { JustifyContent::Center },
            ..default()
        },
        BackgroundColor(BUTTON),
        BorderColor::all(EDGE),
    ));
    if let Some(plate) = plate {
        spawned.insert(Chrome::Plate(plate));
    }
    spawned.with_children(|b| spawn_line(b, ToolText(tool), if left { 11.5 } else { 11.0 }, TEXT, None));
}

fn row(parent: &mut ChildSpawnerCommands<'_>, tools: impl IntoIterator<Item = Tool>) {
    let node = Node { column_gap: Val::Px(3.0), flex_shrink: 0.0, ..default() };
    parent.spawn((node, FocusPolicy::Pass)).with_children(|line| {
        for tool in tools {
            button(line, tool, 1.0, None);
        }
    });
}

fn heading(parent: &mut ChildSpawnerCommands<'_>, text: &str) {
    parent.spawn((
        Text::new(text),
        TextFont { font_size: FontSize::Px(11.0), ..default() },
        TextColor(GOLD),
        TextLayout::no_wrap(),
        FocusPolicy::Pass,
    ));
}

/// A stack of rows, as far apart as those of the panel.
fn stack() -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(PANEL_GAP), flex_shrink: 0.0, ..default() }
}

fn frame(node: Node) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(9.0)),
            border: UiRect::all(Val::Px(1.0)),
            display: Display::None,
            ..node
        },
        BackgroundColor(PANEL_BG),
        BorderColor::all(EDGE),
        Chrome::Plate(Plate::Panel),
    )
}

fn spawn_unit_part(part: &mut ChildSpawnerCommands<'_>) {
    let title = (ShortOnly(false), stack(), FocusPolicy::Pass);
    part.spawn(title).with_children(|title| heading(title, "FIELD A UNIT"));
    button(part, Tool::Search, 0.0, Some(Plate::Well));
    let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
    row(part, std::iter::once(None).chain(armies.map(Some)).map(Tool::Army));
    row(part, std::iter::once(None).chain(SandboxClass::ALL.map(Some)).map(Tool::Class));
    row(part, SandboxOwner::ALL.map(Tool::Owner));
    let list = Node {
        flex_direction: FlexDirection::Column,
        height: Val::Px(ROWS as f32 * ROW_H),
        row_gap: Val::Px(1.0),
        flex_shrink: 0.0,
        ..default()
    };
    part.spawn((UnitList, list, FocusPolicy::Pass)).with_children(|list| {
        for at in 0..ROWS {
            button(list, Tool::Unit(at), 0.0, Some(Plate::Card));
        }
    });
    row(part, [Tool::Page(false), Tool::AtCamera, Tool::Page(true)]);
    spawn_line(part, SandboxNote, 11.0, DIM, None);
}

fn spawn_tool_part(part: &mut ChildSpawnerCommands<'_>) {
    heading(part, "SELECTED SQUADS");
    row(part, (0..=SANDBOX_MAX_VET).map(Tool::Vet));
    row(part, [Tool::Heal, Tool::Delete]);
    heading(part, "MATCH");
    row(part, [Tool::Grant, Tool::Fill]);
    row(part, [Tool::Instant, Tool::Fog]);
    row(part, [Tool::Stance]);
}

fn spawn_sandbox(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(PANEL_LEFT),
                top: Val::Px(CHIP_TOP),
                ..default()
            },
            GlobalZIndex(PANEL_Z),
            FocusPolicy::Pass,
        ))
        .with_children(|at| button(at, Tool::Panel, 0.0, None));
    let place = Node {
        left: Val::Px(PANEL_LEFT),
        top: Val::Px(PANEL_TOP),
        width: Val::Px(PANEL_W),
        row_gap: Val::Px(PANEL_GAP),
        ..default()
    };
    // An `Interaction` of its own, so a click between two buttons stays on the panel.
    commands
        .spawn((SandboxPanel, frame(place), Interaction::default(), FocusPolicy::Block, GlobalZIndex(PANEL_Z)))
        .with_children(|panel| {
            panel.spawn((ShortOnly(true), stack(), FocusPolicy::Pass)).with_children(|tabs| {
                row(tabs, [Part::Units, Part::Tools].map(Tool::Part));
            });
            panel.spawn((Part::Units, stack(), FocusPolicy::Pass)).with_children(spawn_unit_part);
            panel.spawn((Part::Tools, stack(), FocusPolicy::Pass)).with_children(spawn_tool_part);
        });
    let place = Node {
        right: Val::Px(12.0),
        bottom: Val::Px(crate::command_tooltip::command_tooltip_bottom_px() + INSPECTOR_LIFT),
        width: Val::Px(INSPECTOR_W),
        row_gap: Val::Px(3.0),
        ..default()
    };
    commands.spawn((MatchupPanel, crate::hud_layout::ClearOfCallIns(12.0), frame(place), FocusPolicy::Pass, ZIndex(20))).with_children(|panel| {
        for (label, line) in [
            ("Squad", Reading::Attacker),
            ("Against", Reading::Target),
            ("Distance", Reading::Distance),
            ("Accuracy", Reading::Accuracy),
            ("Penetration", Reading::Penetration),
            ("Cover", Reading::Cover),
            ("DPS here", Reading::Dps),
            ("Near/mid/far", Reading::Bands),
            ("Time to kill", Reading::Kill),
        ] {
            let node = Node { height: Val::Px(17.0), align_items: AlignItems::Center, ..default() };
            panel.spawn((node, FocusPolicy::Pass)).with_children(|row| {
                row.spawn((
                    Text::new(label),
                    TextFont { font_size: FontSize::Px(11.0), ..default() },
                    TextColor(DIM),
                    TextLayout::no_wrap(),
                    Node { width: Val::Px(88.0), flex_shrink: 0.0, ..default() },
                    FocusPolicy::Pass,
                ));
                spawn_line(row, line, 12.0, TEXT, None);
            });
        }
    });
}

pub struct SandboxUiPlugin;

impl Plugin for SandboxUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SandboxUi>()
            .add_systems(Startup, spawn_sandbox)
            .add_systems(PreUpdate, type_search.after(bevy::input::InputSystems))
            .add_systems(
                Update,
                (
                    use_sandbox
                        .after(gui::handle_command_gui_clicks)
                        .after(crate::minimap::handle_minimap_interactions)
                        .before(handle_player_rts_input),
                    (apply_sandbox, fit_list, paint_sandbox)
                        .chain()
                        .after(crate::step_simulation)
                        .after(handle_player_rts_input)
                        .before(crate::sync_corpses_and_gore),
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::m31_lane_c_hud_tests::sim_resource;
    use crate::hud_scale::{HudScale, MinimapSize, ui_scale_for};
    use crate::lobby::GameOptions;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};
    use poz2_sim::SquadRole;

    const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

    fn sandbox_sim() -> SimResource {
        let mut world = crate::m20_replay_tests::flat_world(77);
        world.rules.sandbox_mode = true;
        sim_resource(world)
    }

    /// The panel's systems without a window; the tools are pressed by [`press`].
    fn tool_app(sim: SimResource) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<SandboxUi>()
            .init_resource::<PlayerControlState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<crate::audio::GameSfx>()
            .add_message::<MouseWheel>()
            .add_message::<KeyboardInput>()
            .insert_resource(sim)
            .add_systems(Update, (type_search, use_sandbox, apply_sandbox, paint_sandbox).chain());
        app.world_mut().resource_mut::<PlayerControlState>().human_playing_team0 = true;
        app.world_mut().run_system_cached(spawn_sandbox).unwrap();
        app.update();
        app
    }

    fn button_of(app: &mut App, tool: Tool) -> Entity {
        let mut tools = app.world_mut().query::<(Entity, &Tool)>();
        tools.iter(app.world()).find(|(_, t)| **t == tool).map(|(e, _)| e).unwrap_or_else(|| panic!("no {tool:?}"))
    }

    fn press(app: &mut App, tool: Tool) {
        let button = button_of(app, tool);
        app.world_mut().entity_mut(button).insert(Interaction::Pressed);
        app.update();
        app.world_mut().entity_mut(button).insert(Interaction::None);
        app.world_mut().resource_mut::<PlayerControlState>().ui_pointer_busy = false;
        app.update();
    }

    fn click_ground(app: &mut App, button: MouseButton, x: f32, z: f32) {
        app.world_mut().resource_mut::<PlayerControlState>().hover_world = Some(Vec3::new(x, 0.0, z));
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
        app.update();
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.reset_all();
        app.update();
        app.world_mut().resource_mut::<PlayerControlState>().ui_pointer_busy = false;
    }

    fn sim(app: &App) -> &SimResource {
        app.world().resource::<SimResource>()
    }

    fn ui(app: &App) -> &SandboxUi {
        app.world().resource::<SandboxUi>()
    }

    fn chip_shown(app: &mut App) -> bool {
        let chip = button_of(app, Tool::Panel);
        app.world().get::<Node>(chip).unwrap().display == Display::Flex
    }

    fn typed(app: &mut App, code: KeyCode, key: Key) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(code);
        app.world_mut().write_message(KeyboardInput {
            text: None,
            key_code: code,
            logical_key: key,
            state: ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }

    #[test]
    fn only_an_offline_match_is_a_sandbox() {
        assert_eq!(venue_of(&NetMode::Offline, false, false), SandboxVenue::Offline);
        assert_eq!(venue_of(&NetMode::Offline, true, false), SandboxVenue::Networked, "a session");
        assert_eq!(venue_of(&NetMode::Offline, false, true), SandboxVenue::Replay);
        let host = || {
            let lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
            NetMode::Host(poz2_net::NetHost::bind("127.0.0.1:0", lobby.lobby).expect("a loopback host"))
        };
        assert_eq!(venue_of(&host(), false, false), SandboxVenue::Networked, "a LAN host");

        // A match start that carries the rule over a network loses it; the lobby's own keeps it.
        let rules = sandbox_sim().world.rules.clone();
        assert!(!crate::m41_launch_rules(None, Some(&rules), None).sandbox_mode);
        let own = crate::ActiveMatchRules(rules);
        assert!(crate::m41_launch_rules(None, None, Some(&own)).sandbox_mode);

        // Even with the rule on: nothing to see on a LAN match, and nothing gets through.
        let mut app = tool_app(SimResource { active_net: host(), ..sandbox_sim() });
        let before = sim(&app).world.state_hash();
        assert!(!chip_shown(&mut app));
        press(&mut app, Tool::Panel);
        press(&mut app, Tool::Fill);
        assert!(!ui(&app).open && ui(&app).queue.is_empty());
        app.world_mut().resource_mut::<SandboxUi>().queue.push(SandboxAction::FillResources);
        app.world_mut().run_system_cached(apply_sandbox).unwrap();
        assert_eq!(sim(&app).world.state_hash(), before, "refused");
        assert!(ui(&app).note.contains("offline") || !ui(&app).note.is_empty());

        // And an ordinary offline match has no sandbox either.
        let mut plain = sandbox_sim();
        plain.world.rules.sandbox_mode = false;
        let mut app = tool_app(plain);
        assert!(!chip_shown(&mut app));
        let mut app = tool_app(sandbox_sim());
        assert!(chip_shown(&mut app));
    }

    #[test]
    fn a_unit_picked_from_the_list_is_fielded_by_each_click_on_the_ground() {
        let mut app = tool_app(sandbox_sim());
        press(&mut app, Tool::Panel);
        assert!(ui(&app).open && ui(&app).catalog.len() > 50);
        press(&mut app, Tool::Class(Some(SandboxClass::Vehicle)));
        press(&mut app, Tool::Owner(SandboxOwner::Enemy));
        press(&mut app, Tool::Unit(1));
        let (_, name) = ui(&app).armed.clone().expect("a tank in hand");
        let before = sim(&app).world.squads.len();
        click_ground(&mut app, MouseButton::Left, 20.0, 10.0);
        click_ground(&mut app, MouseButton::Left, 30.0, -10.0);
        let world = &sim(&app).world;
        assert_eq!(world.squads.len(), before + 2, "{}", ui(&app).note);
        let tank = world.squads.values().max_by_key(|s| s.id).unwrap();
        assert_eq!((tank.team, tank.display_name.clone()), (1, name));
        assert!((tank.x - 30.0).hypot(tank.z + 10.0) < 6.0, "at the cursor: {} {}", tank.x, tank.z);

        // Not through the command card, and no more after a right click.
        app.world_mut().resource_mut::<PlayerControlState>().ui_pointer_busy = true;
        click_ground(&mut app, MouseButton::Left, 0.0, 0.0);
        click_ground(&mut app, MouseButton::Right, 0.0, 0.0);
        assert!(ui(&app).armed.is_none());
        click_ground(&mut app, MouseButton::Left, 0.0, 0.0);
        assert_eq!(sim(&app).world.squads.len(), before + 2);
    }

    #[test]
    fn a_name_typed_in_the_search_field_is_no_hotkey() {
        let mut app = tool_app(sandbox_sim());
        press(&mut app, Tool::Panel);
        press(&mut app, Tool::Search);
        let all = ui(&app).listed().len();
        for (code, c) in [(KeyCode::KeyM, "m"), (KeyCode::KeyO, "o"), (KeyCode::KeyR, "r"), (KeyCode::KeyT, "t")] {
            typed(&mut app, code, Key::Character(c.into()));
            let keys = app.world().resource::<ButtonInput<KeyCode>>();
            assert!(!keys.just_pressed(code) && !keys.pressed(code), "{c} reached the game");
        }
        assert_eq!(ui(&app).query, "mort");
        let found = ui(&app).listed();
        assert!(!found.is_empty() && found.len() < all);
        assert!(found.iter().all(|u| u.matches("mort")));
        typed(&mut app, KeyCode::Escape, Key::Escape);
        assert!(!ui(&app).typing);
        typed(&mut app, KeyCode::KeyA, Key::Character("a".into()));
        assert_eq!(ui(&app).query, "mort", "the field is closed");
        assert!(app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyCode::KeyA), "the game has its keys back");
    }

    #[test]
    fn the_buttons_work_on_the_selection_the_bank_the_fog_and_the_enemy() {
        let mut state = sandbox_sim();
        let mine = state.world.spawn_squad(0, SquadRole::LineInfantry).expect("a squad");
        state.world.squads.get_mut(&mine).unwrap().models = 2;
        state.world.players[0].resources.fuel = 0.0;
        let mut app = tool_app(state);
        app.world_mut().resource_mut::<PlayerControlState>().selected.insert(mine);
        press(&mut app, Tool::Panel);
        press(&mut app, Tool::Vet(3));
        press(&mut app, Tool::Heal);
        press(&mut app, Tool::Grant);
        press(&mut app, Tool::Instant);
        press(&mut app, Tool::Stance);
        press(&mut app, Tool::Fog);
        let s = sim(&app);
        let squad = &s.world.squads[&mine];
        assert_eq!((squad.vet_level, squad.models), (3, squad.max_models));
        assert_eq!(s.world.players[0].resources.fuel, SANDBOX_GRANT.2);
        assert!(s.world.sandbox.instant_production.contains(&0));
        assert_eq!(s.world.sandbox.enemy_stance, EnemyStance::Frozen);
        assert_eq!(s.fog_pov, FogPov::ObserverAll);
        press(&mut app, Tool::Fog);
        assert_eq!(sim(&app).fog_pov, FogPov::Team0Blue);
        press(&mut app, Tool::Delete);
        assert!(!sim(&app).world.squads.contains_key(&mine));
        assert!(app.world().resource::<PlayerControlState>().selected.is_empty());
        press(&mut app, Tool::Heal);
        assert_eq!(ui(&app).note, poz2_sim::sandbox::SandboxRefusal::NothingSelected.message());
    }

    /// A tank on one side and infantry on the other, `gap` metres apart, the infantry hovered.
    fn duel(app: &mut App, gap: f32) -> (SquadId, SquadId) {
        let mut state = app.world_mut().resource_mut::<SimResource>();
        let tank = state.world.spawn_squad(0, SquadRole::LightTank).expect("a tank");
        let enemy = state.world.spawn_squad(1, SquadRole::LineInfantry).expect("an enemy");
        for (id, x) in [(tank, 0.0), (enemy, gap)] {
            let squad = state.world.squads.get_mut(&id).unwrap();
            (squad.x, squad.z) = (x, 0.0);
        }
        state.fog_pov = FogPov::ObserverAll;
        let mut ctrl = app.world_mut().resource_mut::<PlayerControlState>();
        ctrl.selected.insert(tank);
        ctrl.hover_world = Some(Vec3::new(gap + 0.5, 0.0, 0.5));
        (tank, enemy)
    }

    fn read(app: &mut App, line: Reading) -> String {
        let mut lines = app.world_mut().query::<(&Reading, &Text)>();
        lines.iter(app.world()).find(|(r, _)| **r == line).map(|(_, t)| t.0.clone()).expect("a reading")
    }

    #[test]
    fn the_inspector_reads_the_hovered_enemy() {
        let mut app = tool_app(sandbox_sim());
        let (tank, enemy) = duel(&mut app, 20.0);
        app.update();
        let m = sim(&app).world.matchup(tank, enemy).expect("a matchup");
        let panel = with::<MatchupPanel>(&mut app)[0];
        assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::Flex);
        assert!(read(&mut app, Reading::Distance).starts_with("20.0 m of"));
        assert_eq!(read(&mut app, Reading::Accuracy), percent(m.hit_chance()));
        assert!(read(&mut app, Reading::Penetration).ends_with(&percent(m.pen_chance())));
        assert!(read(&mut app, Reading::Dps).starts_with(&format!("{:.1}", m.dps())));
        let secs = m.time_to_kill().expect("a tank kills infantry");
        assert!(read(&mut app, Reading::Kill).starts_with(&format!("{secs:.1} s")));

        // Nobody under the cursor and nobody ordered shot at: nothing to read.
        app.world_mut().resource_mut::<PlayerControlState>().hover_world = Some(Vec3::new(-60.0, 0.0, 50.0));
        app.update();
        assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::None);
        app.world_mut().resource_mut::<SimResource>().world.squads.get_mut(&tank).unwrap().focus_target = Some(enemy);
        app.update();
        assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::Flex, "the squad's target");
        // Under the fog an unseen enemy is not given away.
        let mut state = app.world_mut().resource_mut::<SimResource>();
        state.fog_pov = FogPov::Team0Blue;
        state.world.squads.get_mut(&enemy).unwrap().x = 115.0;
        app.update();
        assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::None);
    }

    /// A sandbox match leaves no recording: its tools are on no tape.
    #[test]
    fn a_sandbox_match_is_not_recorded() {
        let mut app = tool_app(sandbox_sim());
        let setup = poz2_sim::MatchSetup { seed: 1, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] };
        app.insert_resource(ReplayRecorder { setup: Some(setup.clone()), ..Default::default() });
        app.update();
        assert!(app.world().resource::<ReplayRecorder>().setup.is_none());
        app.world_mut().resource_mut::<SimResource>().world.rules.sandbox_mode = false;
        app.world_mut().resource_mut::<ReplayRecorder>().setup = Some(setup);
        app.update();
        assert!(app.world().resource::<ReplayRecorder>().setup.is_some(), "a plain match is");
    }

    /// Both plugins find their place in the client's order of systems, without a cycle.
    #[test]
    fn the_plugins_fit_the_order_of_the_client() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SandboxUiPlugin, crate::coop_hud::CoopHudPlugin)).add_systems(
            Update,
            (
                gui::handle_command_gui_clicks,
                crate::minimap::handle_minimap_interactions,
                handle_player_rts_input,
                crate::step_simulation,
                crate::drive_session_peer,
                crate::sync_replay_session,
                crate::sync_corpses_and_gore,
            )
                .chain(),
        );
        app.world_mut().schedule_scope(Update, |world, schedule| schedule.initialize(world).expect("an order"));
    }

    /// Lay out the panel, the chip and the inspector at `scale` with the match HUD and the largest
    /// minimap around them, check that everything fits, and return the listed rows and whether
    /// the panel is the short one.
    fn check_fit(w: f32, h: f32, scale: HudScale, map: MinimapSize) -> (usize, bool) {
        let at = format!("{w}x{h} {} {map:?}", scale.label());
        let mut app = ui_app(w, h);
        let k = ui_scale_for(Vec2::new(w, h), scale, true);
        app.insert_resource(UiScale(k));
        app.insert_resource(GameOptions { hud_scale: scale, minimap_size: map, ..Default::default() });
        app.init_resource::<PlayerControlState>().init_resource::<SandboxUi>().insert_resource(sandbox_sim());
        app.world_mut().resource_mut::<PlayerControlState>().human_playing_team0 = true;
        duel(&mut app, 20.0);
        let state = app.world().resource::<SimResource>();
        let mut catalog = sandbox_catalog(&state.world.stats);
        // The longest names first, as the tightest fit.
        catalog.sort_by_key(|u| std::cmp::Reverse(u.name.chars().count()));
        let armed = catalog.first().map(|u| (u.key.clone(), u.name.clone()));
        app.insert_resource(SandboxUi { open: true, catalog, armed, ..Default::default() });
        let mut state = app.world_mut().resource_mut::<SimResource>();
        state.world.sandbox.enemy_stance = EnemyStance::Targets;
        app.add_systems(Update, (crate::hud_scale::sync_minimap_size, (fit_list, paint_sandbox).chain()));
        spawn_screen(&mut app, |commands, icons| {
            crate::spawn_hud(commands, icons);
            gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
            commands.queue(|world: &mut World| world.run_system_cached(spawn_sandbox).unwrap());
        });
        let screen = Vec2::new(w, h) / k;
        let short = app.world().resource::<SandboxUi>().short;
        let mut seen = std::collections::HashSet::new();
        for part in [Part::Units, Part::Tools] {
            app.world_mut().resource_mut::<SandboxUi>().part = part;
            for _ in 0..3 {
                app.update();
            }
            let at = format!("{at} {part:?}");
            let panel = with::<SandboxPanel>(&mut app)[0];
            let panel = rect_of(app.world(), panel).expect("the panel");
            let inspector = with::<MatchupPanel>(&mut app)[0];
            let inspector = rect_of(app.world(), inspector).expect("the inspector");
            let chip = button_of(&mut app, Tool::Panel);
            let chip = rect_of(app.world(), chip).expect("the chip");
            assert!(!overlap(panel, chip) && !overlap(panel, inspector), "{at}");
            let rest = if short { SHORT_REST_H } else { PANEL_REST_H };
            let most = rest + app.world().resource::<SandboxUi>().rows() as f32 * ROW_H;
            assert!(panel.height() <= most, "{at}: {} px high, reckoned with {most}", panel.height());
            // Above the minimap at its size, and above the command card.
            let map = gui::MINIMAP_BOX_PX.1 * crate::hud_scale::minimap_factor(map, screen);
            assert!(panel.max.y < screen.y - map, "{at}: {panel:?} over the minimap");
            let drawn = with::<gui::MinimapButtonsRoot>(&mut app)[0];
            let drawn = rect_of(app.world(), drawn).expect("the minimap's rim");
            assert!((drawn.height() - map).abs() < 1.0 && !overlap(panel, drawn), "{at}: {panel:?} over {drawn:?}");
            let card = crate::command_tooltip::command_tooltip_bottom_px();
            assert!(inspector.max.y < screen.y - card, "{at}: {inspector:?} over the command card");
            assert!(inspector.min.x > 0.0 && inspector.max.x < screen.x, "{at}: {inspector:?}");
            assert!(inspector.min.y > 0.0, "{at}: {inspector:?}");
            for clock in with::<crate::VpAlliesText>(&mut app).into_iter().chain(with::<crate::HudTopText>(&mut app)) {
                let clock = rect_of(app.world(), clock).expect("the ticker");
                assert!(!overlap(panel, clock), "{at}: {panel:?} over the ticker {clock:?}");
            }
            // Every button and caption is inside its panel.
            for tool in with::<Tool>(&mut app) {
                let Some(rect) = rect_of(app.world(), tool).filter(|r| *r != chip) else { continue };
                let inside = rect.min.x >= panel.min.x && rect.max.x <= panel.max.x && rect.max.y <= panel.max.y;
                let tool = *app.world().get::<Tool>(tool).unwrap();
                assert!(inside, "{at}: {tool:?} {rect:?} leaves {panel:?}");
                seen.insert(format!("{tool:?}"));
            }
            for text in with::<ToolText>(&mut app) {
                let Some(caption) = rect_of(app.world(), text) else { continue };
                let around = app.world().get::<ChildOf>(text).unwrap().parent();
                let around = rect_of(app.world(), around).unwrap();
                let fits = caption.min.x >= around.min.x && caption.max.x <= around.max.x;
                assert!(fits, "{at}: {:?} {caption:?} in {around:?}", app.world().get::<Text>(text).unwrap().0);
            }
            for line in with::<Reading>(&mut app) {
                let line_rect = rect_of(app.world(), line).expect("a reading");
                let text = &app.world().get::<Text>(line).unwrap().0;
                assert!(line_rect.max.x <= inspector.max.x, "{at}: {text:?} {line_rect:?} in {inspector:?}");
            }
            let note = with::<SandboxNote>(&mut app)[0];
            let note = rect_of(app.world(), note);
            assert_eq!(note.is_some(), !short || part == Part::Units, "{at}");
            assert!(note.is_none_or(|note| note.max.x <= panel.max.x && note.max.y <= panel.max.y), "{at}: {note:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{at}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{at}");
        }
        let rows = app.world().resource::<SandboxUi>().rows();
        // Between them the parts show every tool: the unlisted rows and, on a tall screen, the
        // tabs are all that is missing.
        let hidden = (ROWS - rows) + if short { 0 } else { 2 };
        assert_eq!(seen.len() + 1 + hidden, with::<Tool>(&mut app).len(), "{at}: {seen:?}");
        (rows, short)
    }

    #[test]
    fn the_panel_and_the_inspector_fit_at_every_resolution() {
        for (w, h) in SCREENS {
            let (rows, short) = check_fit(w, h, HudScale::Auto, MinimapSize::Compact);
            assert!(rows >= if h > 1000.0 { ROWS } else { FEWEST_ROWS }, "{w}x{h}: {rows} rows");
            assert!(!short, "{w}x{h}: all of it at once");
            // The largest minimap may cost it some rows, never the room it needs.
            let (rows, short) = check_fit(w, h, HudScale::Auto, MinimapSize::ExtraLarge);
            assert!(rows >= FEWEST_ROWS && !short, "{w}x{h}: {rows} rows, short: {short}");
        }
    }

    /// BUG-726: at 150% and 175% the canvas is as low as 617 px, and the whole panel ran down
    /// over the minimap.
    #[test]
    fn the_panel_stays_off_the_minimap_with_a_big_hud() {
        // And a 21:9 screen, whose minimap keeps its full size.
        for (w, h) in SCREENS.into_iter().chain([(3440.0, 1440.0)]) {
            for scale in [HudScale::P150, HudScale::P175] {
                let (rows, short) = check_fit(w, h, scale, MinimapSize::ExtraLarge);
                assert!(short && rows >= FEWEST_ROWS, "{w}x{h} {}: {rows} rows, short: {short}", scale.label());
            }
        }
        // A size between keeps the whole panel.
        assert!(!check_fit(1920.0, 1080.0, HudScale::P125, MinimapSize::ExtraLarge).1);
    }

    #[test]
    fn the_tabs_of_the_short_panel_change_its_part() {
        let mut app = tool_app(sandbox_sim());
        press(&mut app, Tool::Panel);
        let shown = |app: &mut App| -> Vec<Part> {
            let mut parts = app.world_mut().query::<(&Part, &Node)>();
            parts.iter(app.world()).filter(|(_, n)| n.display == Display::Flex).map(|(p, _)| *p).collect()
        };
        assert_eq!(shown(&mut app).len(), 2, "both where there is room");
        app.world_mut().resource_mut::<SandboxUi>().short = true;
        app.update();
        assert_eq!(shown(&mut app), [Part::Units]);
        press(&mut app, Tool::Part(Part::Tools));
        assert_eq!(shown(&mut app), [Part::Tools]);
        press(&mut app, Tool::Part(Part::Units));
        assert_eq!(shown(&mut app), [Part::Units]);
    }
}
