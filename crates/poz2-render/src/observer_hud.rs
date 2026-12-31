//! The caster overlay: both teams side by side for whoever watches a match.
//!
//! In a replay, and for a session's spectators, every player gets a strip at the side of
//! the screen: army, population, bank, income, army value, commander and what is being
//! built. Under the right column a ticker lists the last squads and vehicles lost and how
//! fast Victory Points drain. The battlefield stays free and clicks go through.
//!
//! **Who may see it.** All of this is hidden from the players of a live match, so it hangs
//! on [`ViewerMode`], which starts and falls back to [`ViewerMode::Player`], and
//! [`observer_snapshot`] returns nothing at all for a player. The fog setting plays no part:
//! the debug keys can lift the fog in a live match without opening this.
//!
//! **How live it is.** A session's spectators are kept behind the players
//! ([`poz2_net::SessionConfig::spectator_delay_ticks`]). A badge beside the chips says by how
//! much, whether the overlay is open or not. Whoever comes in the middle of a match reads
//! there how far their screen has caught up with it.

use std::collections::{BTreeMap, VecDeque};

use bevy::prelude::*;
use bevy::image::TRANSPARENT_IMAGE_HANDLE;
use bevy::ui::FocusPolicy;
use poz2_net::SlotController;
use poz2_sim::{BuildingTech, FactionTech, PlayerId, PlayerState, PointKind, SIM_TICK_HZ, SimWorld, TechUpgrade};

use crate::keybinds::KeyAction;
use crate::accessibility::{NAME_GROUND, legible};
use crate::gui::{self, UiIconBank};
use crate::input::{PlayerControlState, claim_ui_pointer, handle_player_rts_input};
use crate::lobby::{LobbyState, NetMode, PAPER, ROW_BG, ReplayPlaybackState, STEEL_EDGE, button_hover_style};
use crate::party_and_ladder::min_sec;
use crate::player_loadouts_tab::commander_badge;
use crate::player_names::PlayerName;
use crate::postgame::{clip_chars, cpu_name, faction_crest_symbol, mmss_from_tick, seat_is_ai, seat_name};
use crate::tick_playout::CatchUp;
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{DarkGround, Face, HudWindow, PaintedBox, ThemedButton};
use crate::{SessionPeerBridge, SimResource};

/// Shows or hides the caster overlay.
pub const CASTER_KEY: KeyCode = KeyCode::KeyO;

/// Player strips a side.
pub const STRIPS: usize = 4;
/// Production tiles a strip; the rest are counted.
const TILES: usize = 11;
/// Losses the ticker shows, and for how long.
const FEED_LINES: usize = 5;
const FEED_TICKS: u64 = 20 * SIM_TICK_HZ as u64;
/// A world this many ticks ahead of the last look was skipped to, not played.
const FEED_GAP_TICKS: u64 = 40;
/// Width of a column. The replay bar (648 px, centred) clears it in the narrowest window.
const COLUMN_W: f32 = 412.0;
/// Below the status line and the chips.
const COLUMN_TOP: f32 = 48.0;
/// Above the HUD, below every menu and the scorecard.
const CASTER_Z: i32 = 44;
pub(crate) const CHIP_Z: i32 = 46;

const PANEL_BG: Color = Color::srgba(0.035, 0.045, 0.055, 0.90);
const TRACK: Color = Color::srgba(0.0, 0.0, 0.0, 0.75);
const GOLD: Color = Color::srgb(0.98, 0.82, 0.32);
const TEXT: Color = Color::srgb(0.90, 0.92, 0.90);
const DIM: Color = Color::srgb(0.62, 0.66, 0.68);
const RED: Color = Color::srgb(0.95, 0.42, 0.34);
/// Behind the live badge.
const LIVE_BG: Color = Color::srgb(0.62, 0.09, 0.08);

// =======================================================================================
// Who is watching
// =======================================================================================

/// What the person at this screen is to the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewerMode {
    /// Plays in it. Nothing the fog hides may be shown.
    #[default]
    Player,
    /// Watches a recording.
    Replay,
    /// Watches a live match without a seat in it.
    Spectator,
}

impl ViewerMode {
    pub fn sees_everything(self) -> bool {
        self != ViewerMode::Player
    }
}

/// The seat of the running session match: `None` outside one, `Some(None)` for a spectator.
type SessionSeatOf = Option<Option<PlayerId>>;

/// Work out the [`ViewerMode`]. Anything unclear is a player.
pub fn viewer_mode(replay: bool, session: SessionSeatOf, sim: &SimResource, human_playing: bool) -> ViewerMode {
    if replay {
        return ViewerMode::Replay;
    }
    if let Some(seat) = session {
        return if seat.is_none() { ViewerMode::Spectator } else { ViewerMode::Player };
    }
    // A match between computers, on this machine, with nobody at the controls.
    let computers_only = !sim.slot_controllers.is_empty()
        && !sim.slot_controllers.iter().any(|c| matches!(c, SlotController::Human { .. }));
    if matches!(sim.active_net, NetMode::Offline) && computers_only && !human_playing {
        ViewerMode::Spectator
    } else {
        ViewerMode::Player
    }
}

/// How far behind the players a session's spectator is, from `NetMsg::SpectatorFeed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LiveFeed {
    pub delay_ticks: u64,
    /// Until the match begins on this screen.
    pub starts_in_ticks: u64,
    /// The players have paused.
    pub on_hold: bool,
}

impl LiveFeed {
    /// `LIVE (-2m 00s)`.
    pub fn badge(&self) -> String {
        let mut badge = "LIVE".to_string();
        if self.delay_ticks > 0 {
            badge.push_str(&format!(" (-{})", min_sec(self.delay_ticks / u64::from(SIM_TICK_HZ))));
        }
        if self.on_hold {
            badge.push_str("  PLAYERS PAUSED");
        }
        badge
    }

    /// The same for the chat, which the lobby shows as well.
    pub fn note(&self) -> String {
        let time = |ticks: u64| min_sec(ticks.div_ceil(u64::from(SIM_TICK_HZ)));
        let mut note = format!("You watch {} behind the players.", time(self.delay_ticks));
        if self.starts_in_ticks > 0 {
            note.push_str(&format!(" The match begins here in {}.", time(self.starts_in_ticks)));
        }
        if self.on_hold {
            note.push_str(" They have paused.");
        }
        note
    }
}

/// The overlay's state.
#[derive(Resource, Debug)]
pub struct ObserverHud {
    pub mode: ViewerMode,
    /// The viewer wants it shown. On by default, so it opens by itself.
    pub open: bool,
    /// Set for a session's spectator.
    pub live: Option<LiveFeed>,
    /// Set while a spectator who came late is shown the match so far.
    pub(crate) catching_up: Option<CatchUp>,
}

impl Default for ObserverHud {
    fn default() -> Self {
        Self { mode: ViewerMode::Player, open: true, live: None, catching_up: None }
    }
}

/// Names the watched replay recorded, by seat.
#[derive(Resource, Debug, Default, Clone)]
pub struct ReplayNames {
    pub names: Vec<String>,
    pub computers: Vec<PlayerId>,
}

impl ReplayNames {
    /// Whether a computer had seat `index`. A file from before replays listed their computers
    /// calls them "CPU".
    pub fn is_computer(&self, index: usize) -> bool {
        self.computers.iter().any(|&p| usize::from(p) == index)
            || self.names.get(index).is_some_and(|name| name.trim() == "CPU")
    }
}

/// A seat's name as a watcher or player reads it. During a replay every seat is run by the
/// recording, so the names come from the file.
pub fn viewer_seat_name(sim: &SimResource, index: usize, replay: Option<&ReplayNames>) -> String {
    let Some(player) = sim.world.players.get(index) else {
        return String::new();
    };
    match replay {
        Some(saved) => match saved.names.get(index).map(|n| n.trim()).filter(|n| !n.is_empty()) {
            // What the file calls every computer without a general.
            Some("CPU") => cpu_name(index),
            Some(name) => name.to_string(),
            None if saved.is_computer(index) => cpu_name(index),
            None => format!("Player {}", index + 1),
        },
        None => seat_name(sim, index, player.faction),
    }
}

/// Whether the seat's crest is a computer's.
pub fn viewer_seat_is_ai(sim: &SimResource, index: usize, replay: Option<&ReplayNames>) -> bool {
    match replay {
        Some(saved) => saved.is_computer(index),
        None => seat_is_ai(sim, index),
    }
}

/// The colour of a seat for letters: its own, light enough for the dark of the HUD.
pub fn seat_ink(sim: &SimResource, index: usize) -> Color {
    legible(seat_color(sim, index), NAME_GROUND)
}

/// Seats in display order: the local (or viewed) player's team first, as the VP ticker.
pub fn seats_by_side(sim: &SimResource) -> [Vec<usize>; 2] {
    let players = &sim.world.players;
    let ours = players.get(usize::from(sim.local_player_id)).map_or(0, |p| p.team);
    let side = |mine: bool| {
        players.iter().enumerate().filter(|(_, p)| (p.team == ours) == mine).map(|(i, _)| i).take(STRIPS).collect()
    };
    [side(true), side(false)]
}

pub fn seat_color(sim: &SimResource, index: usize) -> Color {
    let local = sim.local_player_id;
    let ours = sim.world.players.get(usize::from(local)).map_or(0, |p| p.team);
    sim.world.players.get(index).map_or(TEXT, |p| crate::player_color_srgb(p.id, p.team, local, ours))
}

// =======================================================================================
// Reading the match
// =======================================================================================

/// `[manpower, munitions, fuel]` a minute for one player, by the sim's own economy step:
/// the team's supplied points for everyone, caches for their owner, upkeep per player.
pub fn player_income_per_min(world: &SimWorld, pid: PlayerId) -> [f32; 3] {
    let Some(player) = world.players.iter().find(|p| p.id == pid) else {
        return [0.0; 3];
    };
    let stats = &world.stats;
    let mults = [stats.manpower_income_mult, stats.munitions_income_mult, stats.fuel_income_mult];
    // `income_per_min` answers for the team's first player, whose caches it includes.
    let (_, team_mun, team_fuel) = world.income_per_min(player.team);
    let first = world.players.iter().find(|p| p.team == player.team).map_or(pid, |p| p.id);
    let (first_fuel, first_mun) = world.cache_income_per_min(first);
    let (own_fuel, own_mun) = world.cache_income_per_min(pid);
    let upkeep = (player.popcap_used as f32 * 1.5).min(200.0);
    let rate = world.rules.resource_rate.multiplier();
    [
        (300.0 - upkeep).max(100.0) * mults[0] * rate,
        (team_mun + (own_mun - first_mun) * mults[1]) * rate,
        (team_fuel + (own_fuel - first_fuel) * mults[2]) * rate,
    ]
}

/// Worth of a player's living squads and vehicles, as the scorecard's Army Value counts it.
pub fn army_value(world: &SimWorld, pid: PlayerId) -> f32 {
    let alive = world.squads.values().filter(|s| s.owner == pid && s.models > 0);
    alive.map(|s| s.cost_mp + 2.5 * s.cost_fuel).sum()
}

/// Victory Points each team loses a minute as the points stand.
pub fn vp_drain_per_min(world: &SimWorld) -> [i32; 2] {
    if !world.rules.victory_mode.drains_victory_points() || world.winner_team.is_some() {
        return [0, 0];
    }
    let held = |team: u8| {
        world.points.iter().filter(|p| p.kind == PointKind::Victory && p.owner_team == Some(team)).count() as i32
    };
    // The trailing team loses the difference every four seconds.
    let lead = (held(0) - held(1)) * 15;
    [(-lead).max(0), lead.max(0)]
}

/// Something a player is building, training or researching.
#[derive(Debug, Clone, PartialEq)]
pub struct ProductionTile {
    pub icon: &'static str,
    pub name: String,
    /// `0..=1`. Entries waiting behind another stay at `0`.
    pub progress: f32,
    /// It waits its turn in a queue.
    pub queued: bool,
}

/// Everything `pid` has under way: what trains now, what is being raised, what is being
/// researched, then what waits in the queues.
pub fn production_tiles(world: &SimWorld, pid: PlayerId) -> Vec<ProductionTile> {
    let Some(player) = world.players.iter().find(|p| p.id == pid) else {
        return Vec::new();
    };
    let faction = player.faction;
    let done = |left: f32, total: f32| if total > 0.0 { (1.0 - left / total).clamp(0.0, 1.0) } else { 1.0 };
    let (mut training, mut raising, mut waiting) = (Vec::new(), Vec::new(), Vec::new());
    for building in world.buildings.iter().filter(|b| b.owner == pid && b.hp > 0.0) {
        if building.build_progress < 0.999 {
            raising.push(ProductionTile {
                icon: gui::production_building_icon(faction, building.kind),
                name: poz2_sim::building_display_name(faction, building.kind).to_string(),
                progress: building.build_progress.clamp(0.0, 1.0),
                queued: false,
            });
        }
        for (place, item) in building.production_queue.iter().enumerate() {
            let tile = ProductionTile {
                icon: gui::queue_item_icon_symbol(faction, item),
                name: gui::queue_item_name(world, faction, item),
                progress: if place == 0 { done(item.remaining_secs, item.total_secs) } else { 0.0 },
                queued: place > 0,
            };
            if place == 0 { training.push(tile) } else { waiting.push(tile) }
        }
    }
    training.extend(raising);
    training.extend(research_tiles(player));
    training.extend(waiting);
    training
}

fn research_tiles(player: &PlayerState) -> Vec<ProductionTile> {
    let tile = |icon, name: &str, left: f32, total: f32| ProductionTile {
        icon,
        name: name.to_string(),
        progress: (1.0 - left / total.max(0.1)).clamp(0.0, 1.0),
        queued: false,
    };
    // `AtGrenades` is an alias of the Molotov package.
    let upgrades = [
        TechUpgrade::Molotov,
        TechUpgrade::FieldMedics,
        TechUpgrade::BritishPlatoonPost,
        TechUpgrade::BritishCompanyPost,
        TechUpgrade::BritishWeaponRacks,
    ];
    let mut out = Vec::new();
    for upgrade in upgrades {
        let (_, left) = gui::tech_upgrade_state(player, upgrade);
        if left > 0.0 {
            let icon = gui::tech_upgrade_icon(player.faction, upgrade);
            out.push(tile(icon, upgrade.label(player.faction), left, upgrade.research_secs()));
        }
    }
    let faction_techs = player.faction_tech_research.iter().filter(|(_, left)| **left > 0.0);
    out.extend(faction_techs.map(|(tech, left): (&FactionTech, _)| {
        tile(gui::faction_tech_icon(*tech), tech.label(), *left, tech.research_secs())
    }));
    let building_techs = player.building_tech_research.iter().filter(|(_, left)| **left > 0.0);
    out.extend(building_techs.map(|(tech, left): (&BuildingTech, _)| {
        tile(tech.icon_symbol(), tech.label(), *left, tech.research_secs())
    }));
    out
}

/// One player's strip.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerStrip {
    pub name: PlayerName,
    pub color: Color,
    pub crest: &'static str,
    pub popcap: (u32, u32),
    /// Manpower, munitions, fuel.
    pub bank: [f32; 3],
    pub income: [f32; 3],
    pub army_value: f32,
    /// Portrait of the commander, once picked.
    pub commander: Option<&'static str>,
    pub production: Vec<ProductionTile>,
}

/// What the overlay shows, the viewer's side first.
#[derive(Debug, Clone, PartialEq)]
pub struct ObserverView {
    pub sides: [Vec<PlayerStrip>; 2],
    pub vp: [i32; 2],
    pub drain: [i32; 2],
}

/// Read the whole match for a watcher. `None` for a player: the overlay then has nothing to
/// draw, whatever else goes wrong.
pub fn observer_snapshot(sim: &SimResource, mode: ViewerMode, names: &ReplayNames) -> Option<ObserverView> {
    if !mode.sees_everything() {
        return None;
    }
    let names = (mode == ViewerMode::Replay).then_some(names);
    let world = &sim.world;
    let strip = |index: usize| {
        let player = &world.players[index];
        let bank = &player.resources;
        PlayerStrip {
            name: PlayerName::of(sim, index, names),
            color: seat_color(sim, index),
            crest: faction_crest_symbol(player.faction, viewer_seat_is_ai(sim, index, names)),
            popcap: (player.popcap_used, player.popcap_max),
            bank: [bank.manpower, bank.munitions, bank.fuel],
            income: player_income_per_min(world, player.id),
            army_value: army_value(world, player.id),
            commander: commander_badge(player).map(|c| c.icon),
            production: production_tiles(world, player.id),
        }
    };
    let ours = world.players.get(usize::from(sim.local_player_id)).map_or(0, |p| usize::from(p.team.min(1)));
    let by_side = |v: [i32; 2]| [v[ours], v[1 - ours]];
    Some(ObserverView {
        sides: seats_by_side(sim).map(|side| side.into_iter().map(strip).collect()),
        vp: by_side(world.team_vp),
        drain: by_side(vp_drain_per_min(world)),
    })
}

// =======================================================================================
// Losses
// =======================================================================================

/// A squad or vehicle lost for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    pub tick: u64,
    /// Index of the player who lost it.
    pub owner: usize,
    pub unit: String,
    pub vehicle: bool,
    /// The unit type that finished it off, when only one can have.
    pub killer: Option<String>,
}

/// `(lost, wipes)` of every unit type of every player.
type Tally = Vec<BTreeMap<String, (u32, u32)>>;

/// The recent losses, found by comparing the scorecard's counts from one look to the next.
#[derive(Resource, Debug, Default)]
pub struct LossFeed {
    seen: Option<(u64, u64, Tally)>,
    losses: VecDeque<Loss>,
}

impl LossFeed {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The newest losses still worth showing, newest first.
    pub fn recent(&self, now: u64) -> impl Iterator<Item = &Loss> {
        self.losses.iter().rev().filter(move |l| now.saturating_sub(l.tick) <= FEED_TICKS).take(FEED_LINES)
    }

    pub fn update(&mut self, world: &SimWorld) {
        let now = world.tick;
        if self.seen.as_ref().is_some_and(|(seed, tick, _)| *seed == world.seed && *tick == now) {
            return;
        }
        let tally: Tally = world
            .match_stats
            .players
            .iter()
            .map(|p| p.unit_stats.iter().map(|(k, u)| (k.clone(), (u.lost, u.wipes))).collect())
            .collect();
        let before = self.seen.replace((world.seed, now, tally));
        let Some((seed, then, old)) = before else { return };
        if seed != world.seed || old.len() != world.match_stats.players.len() {
            self.losses.clear();
            return;
        }
        if now < then || now - then > FEED_GAP_TICKS {
            // Rewound or skipped: what happened in between was not watched.
            self.losses.retain(|l| l.tick <= now);
            return;
        }
        let was = |player: usize, unit: &str| old[player].get(unit).copied().unwrap_or((0, 0));
        let stats = || {
            world.match_stats.players.iter().enumerate().flat_map(|(i, p)| p.unit_stats.iter().map(move |u| (i, u)))
        };
        let team = |player: usize| world.players.get(player).map(|p| p.team);
        for (owner, (key, unit)) in stats() {
            let mut killers = stats().filter(|(i, (k, u))| team(*i) != team(owner) && u.wipes > was(*i, k).1);
            let killer = killers.next().filter(|_| killers.next().is_none());
            let killer = killer.map(|(_, (_, u))| u.unit_name.clone());
            for _ in was(owner, key).0..unit.lost {
                self.losses.push_back(Loss {
                    tick: now,
                    owner,
                    unit: unit.unit_name.clone(),
                    vehicle: unit.is_vehicle,
                    killer: killer.clone(),
                });
            }
        }
        while self.losses.len() > 32 {
            self.losses.pop_front();
        }
    }
}

// =======================================================================================
// Texts
// =======================================================================================

fn whole(value: f32) -> String {
    format!("{:.0}", if value.is_finite() { value.max(0.0).floor() } else { 0.0 })
}

/// `450 +287`: the bank and what a minute adds.
pub fn bank_text(bank: f32, income: f32) -> String {
    format!("{} +{}", whole(bank), whole(income.round()))
}

/// `VP 412 (-15/min) : 380`, the viewer's side first.
pub fn vp_text(view: &ObserverView) -> String {
    let side = |i: usize| {
        let vp = view.vp[i].max(0);
        if view.drain[i] > 0 { format!("{vp} (-{}/min)", view.drain[i]) } else { vp.to_string() }
    };
    format!("VP  {}  :  {}", side(0), side(1))
}

/// `04:12  Name lost Tiger (ZiS-3)`.
pub fn loss_text(loss: &Loss, owner: &str) -> String {
    let what = if loss.vehicle { "lost vehicle" } else { "lost" };
    let line = format!("{}  {} {what} {}", mmss_from_tick(loss.tick), crate::player_names::clip_name(owner, 12), clip_chars(&loss.unit, 24));
    match &loss.killer {
        Some(killer) => format!("{line} to {}", clip_chars(killer, 20)),
        None => line,
    }
}

// =======================================================================================
// Widgets
// =======================================================================================

#[derive(Component)]
pub(crate) struct CasterRoot;

/// How far behind the match a spectator is.
#[derive(Component)]
pub(crate) struct LiveBadge;

#[derive(Component)]
pub(crate) struct LiveBadgeText;

/// A button in the top left corner, under the status line, for whoever watches a match. A player
/// has no chips there, as in retail: `L` opens the players' loadouts, and the pad on the minimap's
/// rim the player list.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HudChip {
    Loadouts,
    Caster,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum CasterBox {
    Strip(u8, u8),
    Commander(u8, u8),
    Tile(u8, u8, u8),
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum CasterText {
    Name(u8, u8),
    Popcap(u8, u8),
    Army(u8, u8),
    Resource(u8, u8, u8),
    /// `+3` more tiles, or `Idle`.
    Overflow(u8, u8),
    Victory,
    Loss(u8),
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum CasterIcon {
    Crest(u8, u8),
    Commander(u8, u8),
    Tile(u8, u8, u8),
    Resource(u8),
}

/// Progress of a production tile.
#[derive(Component, Clone, Copy)]
struct CasterFill(u8, u8, u8);

/// Clipped, unwrapped text of a fixed width (`None`: its own).
pub(crate) fn spawn_line(
    parent: &mut ChildSpawnerCommands<'_>,
    marker: impl Bundle,
    size: f32,
    color: Color,
    width: Option<f32>,
) {
    let node = Node {
        width: width.map_or(Val::Auto, Val::Px),
        flex_shrink: 0.0,
        overflow: if width.is_some() { Overflow::clip() } else { Overflow::visible() },
        ..default()
    };
    parent.spawn((
        Text::default(),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::no_wrap(),
        node,
        Face::Strong,
        marker,
        FocusPolicy::Pass,
    ));
}

pub(crate) fn spawn_picture(parent: &mut ChildSpawnerCommands<'_>, marker: impl Bundle, size: f32) {
    parent.spawn((
        ImageNode::new(TRANSPARENT_IMAGE_HANDLE),
        Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, ..default() },
        marker,
        FocusPolicy::Pass,
    ));
}

fn row(gap: f32, height: f32) -> Node {
    Node {
        align_items: AlignItems::Center,
        column_gap: Val::Px(gap),
        height: Val::Px(height),
        flex_shrink: 0.0,
        ..default()
    }
}

/// Spawn the chips and the hidden overlay once at startup.
fn spawn_observer_hud(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(8.0),
                top: Val::Px(22.0),
                column_gap: Val::Px(4.0),
                ..default()
            },
            (HudWindow, DarkGround),
            GlobalZIndex(CHIP_Z),
            FocusPolicy::Pass,
        ))
        .with_children(|chips| {
            for (chip, label) in [(HudChip::Loadouts, "PLAYERS [L]"), (HudChip::Caster, "CASTER HUD [O]")] {
                chips
                    .spawn((
                        Button,
                        chip,
                        ThemedButton::Pill,
                        Node {
                            height: Val::Px(22.0),
                            padding: UiRect::horizontal(Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            align_items: AlignItems::Center,
                            display: Display::None,
                            ..default()
                        },
                        BackgroundColor(ROW_BG),
                        BorderColor::all(STEEL_EDGE),
                    ))
                    .with_children(|button| {
                        button.spawn((
                            Text::new(label),
                            TextFont { font_size: FontSize::Px(13.0), ..default() },
                            TextColor(PAPER),
                            FocusPolicy::Pass,
                        ));
                    });
            }
            let node = Node {
                height: Val::Px(22.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            };
            chips
                .spawn((LiveBadge, node, BackgroundColor(LIVE_BG), FocusPolicy::Pass))
                .with_children(|badge| spawn_line(badge, LiveBadgeText, 13.0, Color::WHITE, None));
        });
    commands
        .spawn((
            CasterRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                ..default()
            },
            GlobalZIndex(CASTER_Z),
            FocusPolicy::Pass,
        ))
        .with_children(|root| {
            for side in 0..2u8 {
                let (left, right) = if side == 0 { (Val::Px(8.0), Val::Auto) } else { (Val::Auto, Val::Px(8.0)) };
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(COLUMN_TOP),
                        left,
                        right,
                        width: Val::Px(COLUMN_W),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(2.0),
                        ..default()
                    },
                    FocusPolicy::Pass,
                ))
                .with_children(|column| {
                    for slot in 0..STRIPS as u8 {
                        spawn_strip(column, side, slot);
                    }
                    if side == 1 {
                        spawn_ticker(column);
                    }
                });
            }
        });
}

fn spawn_strip(column: &mut ChildSpawnerCommands<'_>, side: u8, slot: u8) {
    column
        .spawn((
            CasterBox::Strip(side, slot),
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                border: UiRect::left(Val::Px(3.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor::all(DIM),
            FocusPolicy::Pass,
        ))
        .with_children(|strip| {
            strip.spawn((row(5.0, 20.0), FocusPolicy::Pass)).with_children(|line| {
                spawn_picture(line, CasterIcon::Crest(side, slot), 18.0);
                spawn_line(line, CasterText::Name(side, slot), 14.0, TEXT, Some(168.0));
                spawn_line(line, CasterText::Popcap(side, slot), 13.0, TEXT, Some(74.0));
                spawn_line(line, CasterText::Army(side, slot), 13.0, GOLD, Some(82.0));
                line.spawn((CasterBox::Commander(side, slot), Node::default(), FocusPolicy::Pass)).with_children(
                    |well| {
                        spawn_picture(well, CasterIcon::Commander(side, slot), 19.0);
                    },
                );
            });
            strip.spawn((row(4.0, 17.0), FocusPolicy::Pass)).with_children(|line| {
                for resource in 0..3u8 {
                    spawn_picture(line, CasterIcon::Resource(resource), 14.0);
                    spawn_line(line, CasterText::Resource(side, slot, resource), 13.0, TEXT, Some(100.0));
                }
            });
            strip.spawn((row(3.0, 22.0), FocusPolicy::Pass)).with_children(|line| {
                for tile in 0..TILES as u8 {
                    line.spawn((
                        CasterBox::Tile(side, slot, tile),
                        Node {
                            width: Val::Px(28.0),
                            height: Val::Px(22.0),
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            display: Display::None,
                            ..default()
                        },
                        BackgroundColor(TRACK),
                        FocusPolicy::Pass,
                    ))
                    .with_children(|well| {
                        spawn_picture(well, CasterIcon::Tile(side, slot, tile), 18.0);
                        well.spawn((
                            Node { width: Val::Percent(100.0), height: Val::Px(4.0), ..default() },
                            BackgroundColor(TRACK),
                            FocusPolicy::Pass,
                        ))
                        .with_children(|track| {
                            track.spawn((
                                CasterFill(side, slot, tile),
                                Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                                BackgroundColor(GOLD),
                                FocusPolicy::Pass,
                            ));
                        });
                    });
                }
                spawn_line(line, CasterText::Overflow(side, slot), 13.0, DIM, None);
            });
        });
}

fn spawn_ticker(column: &mut ChildSpawnerCommands<'_>) {
    column
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(6.0), Val::Px(3.0)),
                row_gap: Val::Px(1.0),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            FocusPolicy::Pass,
        ))
        .with_children(|panel| {
            spawn_line(panel, CasterText::Victory, 15.0, GOLD, None);
            for line in 0..FEED_LINES as u8 {
                spawn_line(panel, CasterText::Loss(line), 13.0, TEXT, Some(COLUMN_W - 12.0));
            }
        });
}

// =======================================================================================
// Systems
// =======================================================================================

/// Whether no order is bound to `code`, so that [`bare_key`] answers to it.
pub(crate) fn key_is_free(code: KeyCode, keybinds: Option<&crate::keybinds::KeybindConfig>) -> bool {
    key_is_free_but_for(|_| false, code, keybinds)
}

/// The same when the actions that `idle` names cannot be given.
fn key_is_free_but_for(idle: impl Fn(KeyAction) -> bool, code: KeyCode, keybinds: Option<&crate::keybinds::KeybindConfig>) -> bool {
    let has_it = |(action, chord): (&KeyAction, &crate::keybinds::KeyChord)| {
        !idle(*action) && crate::keybinds::key_to_code(&chord.key) == Some(code)
    };
    !keybinds.is_some_and(|k| k.bindings.iter().any(has_it))
}

/// `code` pressed alone, by somebody who is not typing, for a key no order is bound to.
pub(crate) fn bare_key(
    keys: &ButtonInput<KeyCode>,
    code: KeyCode,
    keybinds: Option<&crate::keybinds::KeybindConfig>,
    chat: Option<&crate::chat_ping::ChatState>,
) -> bool {
    bare_key_but_for(|_| false, keys, code, keybinds, chat)
}

/// The same when the actions that `idle` names cannot be given.
fn bare_key_but_for(
    idle: impl Fn(KeyAction) -> bool,
    keys: &ButtonInput<KeyCode>,
    code: KeyCode,
    keybinds: Option<&crate::keybinds::KeybindConfig>,
    chat: Option<&crate::chat_ping::ChatState>,
) -> bool {
    use KeyCode::*;
    keys.just_pressed(code)
        && !keys.any_pressed([ControlLeft, ControlRight, ShiftLeft, ShiftRight, AltLeft, AltRight])
        && !chat.is_some_and(|c| c.typing)
        && !keybinds.is_some_and(|k| k.modal_open)
        && key_is_free_but_for(idle, code, keybinds)
}

/// Whether the match itself is on screen, not the menu or the loading screen.
pub(crate) fn in_match(lobby: Option<&LobbyState>) -> bool {
    !lobby.is_some_and(|l| l.open || l.loading_visible)
}

/// Keep the names of a replay about to start; the launch takes the recording away.
fn capture_replay_names(lobby: Res<LobbyState>, mut names: ResMut<ReplayNames>) {
    if let Some(saved) = lobby.pending_replay.as_ref() {
        *names = ReplayNames { names: saved.player_names.clone(), computers: saved.computer_players.clone() };
    }
}

/// Decide who is watching, and turn the overlay on or off.
#[allow(clippy::too_many_arguments)]
pub(crate) fn control_observer_hud(
    sim: Res<SimResource>,
    mut hud: ResMut<ObserverHud>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<LobbyState>>,
    replay: Option<Res<ReplayPlaybackState>>,
    bridge: Option<Res<SessionPeerBridge>>,
    keys: Res<ButtonInput<KeyCode>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    mut chip_q: Query<(&Interaction, &mut Node, &mut BackgroundColor, &PaintedBox), With<HudChip>>,
    pressed_q: Query<(&HudChip, &Interaction), Changed<Interaction>>,
    mut badge_q: Query<&mut Node, (With<LiveBadge>, Without<HudChip>)>,
    mut badge_text_q: Query<&mut Text, With<LiveBadgeText>>,
) {
    let session = crate::session_peer_active().then(|| {
        // No peer behind an active session: treat it as a player's, who may see less.
        let peer = bridge.as_deref().and_then(|b| b.peer.as_ref());
        peer.map_or(Some(0), |p| p.lock().unwrap_or_else(|poison| poison.into_inner()).player_id())
    });
    let mode = viewer_mode(replay.is_some_and(|r| r.active), session, &sim, ctrl.human_playing_team0);
    if hud.mode != mode {
        hud.mode = mode;
        hud.open = true;
    }
    let live = bridge.as_deref().and_then(|b| b.live_feed).filter(|_| session == Some(None));
    if hud.live != live {
        hud.live = live;
    }
    let watched = bridge.as_deref().filter(|_| session == Some(None));
    let catching_up = watched.and_then(|b| b.playout.progress(sim.world.tick));
    if hud.catching_up != catching_up {
        hud.catching_up = catching_up;
    }
    let in_match = in_match(lobby.as_deref());
    let offered = in_match && mode.sees_everything();
    let clicked = pressed_q.iter().any(|(c, i)| *c == HudChip::Caster && *i == Interaction::Pressed);
    // Who watches gives no orders, so one that is bound to the key does not take it.
    let orders = |action: KeyAction| crate::keybinds::UNIT_ORDERS.contains(&action);
    if offered && (clicked || bare_key_but_for(orders, &keys, CASTER_KEY, keybinds.as_deref(), chat.as_deref())) {
        hud.open = !hud.open;
    }
    for (interaction, mut node, mut fill, painted) in &mut chip_q {
        show(&mut node, offered);
        let hovered = offered && *interaction != Interaction::None;
        claim_ui_pointer(&mut ctrl, hovered);
        painted.give(&mut fill, button_hover_style(ROW_BG, STEEL_EDGE, *interaction).0);
    }
    paint_live_badge(live_badge(&hud).filter(|_| offered), &mut badge_q, &mut badge_text_q);
}

/// What the badge says: how far behind the players the feed is, or, until the screen has
/// caught up with that feed, how far it has come.
fn live_badge(hud: &ObserverHud) -> Option<String> {
    match hud.catching_up {
        Some(progress) => Some(progress.badge()),
        None => hud.live.map(|live| live.badge()),
    }
}

fn paint_live_badge(want: Option<String>, badges: &mut Query<&mut Node, (With<LiveBadge>, Without<HudChip>)>, texts: &mut Query<&mut Text, With<LiveBadgeText>>) {
    for mut node in badges {
        show(&mut node, want.is_some());
    }
    let Some(want) = want else { return };
    for mut text in texts {
        if text.0 != want {
            text.0.clone_from(&want);
        }
    }
}

pub(crate) fn show(node: &mut Mut<Node>, shown: bool) {
    let want = if shown { Display::Flex } else { Display::None };
    if node.display != want {
        node.display = want;
    }
}

pub(crate) fn set_picture(image: &mut Mut<ImageNode>, icons: &UiIconBank, symbol: Option<&str>) {
    let want = symbol.and_then(|s| icons.get(s)).unwrap_or(TRANSPARENT_IMAGE_HANDLE);
    if image.image != want {
        image.image = want;
    }
}

pub(crate) fn set_text(text: &mut Mut<Text>, color: &mut Mut<TextColor>, want: String, tint: Color) {
    if text.0 != want {
        text.0 = want;
    }
    if color.0 != tint {
        color.0 = tint;
    }
}

/// Redraw the overlay from the world of this frame.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn paint_observer_hud(
    sim: Res<SimResource>,
    hud: Res<ObserverHud>,
    names: Res<ReplayNames>,
    lobby: Option<Res<LobbyState>>,
    options: Option<Res<crate::lobby::GameOptions>>,
    icons: Option<Res<UiIconBank>>,
    mut feed: ResMut<LossFeed>,
    mut root_q: Query<&mut Node, With<CasterRoot>>,
    mut roster_q: Query<&mut Visibility, With<crate::qol::UnitBarRoot>>,
    mut team_pill_q: Query<(&gui::M41HudButton, &mut Visibility), Without<crate::qol::UnitBarRoot>>,
    mut box_q: Query<(&CasterBox, &mut Node, Option<&mut BorderColor>), Without<CasterRoot>>,
    mut fill_q: Query<(&CasterFill, &mut Node), (Without<CasterRoot>, Without<CasterBox>)>,
    mut text_q: Query<(&CasterText, &mut Text, &mut TextColor)>,
    mut icon_q: Query<(&CasterIcon, &mut ImageNode)>,
) {
    if hud.mode.sees_everything() {
        feed.update(&sim.world);
    } else if feed.seen.is_some() {
        feed.clear();
    }
    let wanted = hud.open && in_match(lobby.as_deref());
    let view = if wanted { observer_snapshot(&sim, hud.mode, &names) } else { None };
    for mut node in &mut root_q {
        show(&mut node, view.is_some());
    }
    // The unit cards' place at the top right is taken by the second team.
    let at_top = options.is_none_or(|o| {
        o.unit_bar() == crate::qol::UnitBarPosition::TopRight
    });
    let roster = if view.is_some() && at_top { Visibility::Hidden } else { Visibility::Inherited };
    for mut visibility in &mut roster_q {
        visibility.set_if_neq(roster);
    }
    // So is the TEAM pill's, by the fourth strip.
    let pill = if view.is_some() { Visibility::Hidden } else { Visibility::Inherited };
    for (button, mut visibility) in &mut team_pill_q {
        if *button == gui::M41HudButton::PinOverlay {
            visibility.set_if_neq(pill);
        }
    }
    let Some(view) = view else { return };

    let strip = |side: u8, slot: u8| view.sides[usize::from(side)].get(usize::from(slot));
    let tile = |side, slot, tile: u8| strip(side, slot).and_then(|s| s.production.get(usize::from(tile)));
    for (which, mut node, border) in &mut box_q {
        let shown = match *which {
            CasterBox::Strip(side, slot) => {
                if let (Some(s), Some(mut border)) = (strip(side, slot), border) {
                    border.set_if_neq(BorderColor::all(s.color));
                }
                strip(side, slot).is_some()
            }
            CasterBox::Commander(side, slot) => strip(side, slot).is_some_and(|s| s.commander.is_some()),
            CasterBox::Tile(side, slot, at) => tile(side, slot, at).is_some(),
        };
        show(&mut node, shown);
    }
    for (at, mut node) in &mut fill_q {
        let want = Val::Percent(tile(at.0, at.1, at.2).map_or(0.0, |t| (t.progress * 100.0).round()));
        if node.width != want {
            node.width = want;
        }
    }
    let watched = (hud.mode == ViewerMode::Replay).then_some(&*names);
    let losses: Vec<(String, Color)> = feed
        .recent(sim.world.tick)
        .map(|loss| (loss_text(loss, &viewer_seat_name(&sim, loss.owner, watched)), seat_ink(&sim, loss.owner)))
        .collect();
    for (which, mut text, mut color) in &mut text_q {
        let (want, tint) = match *which {
            CasterText::Victory => (vp_text(&view), GOLD),
            CasterText::Loss(line) => losses.get(usize::from(line)).cloned().unwrap_or((String::new(), TEXT)),
            CasterText::Name(side, slot)
            | CasterText::Popcap(side, slot)
            | CasterText::Army(side, slot)
            | CasterText::Resource(side, slot, _)
            | CasterText::Overflow(side, slot) => {
                let Some(s) = strip(side, slot) else { continue };
                strip_text(s, *which)
            }
        };
        set_text(&mut text, &mut color, want, tint);
    }
    let Some(icons) = icons else { return };
    for (which, mut image) in &mut icon_q {
        let symbol = match *which {
            CasterIcon::Crest(side, slot) => strip(side, slot).map(|s| s.crest),
            CasterIcon::Commander(side, slot) => strip(side, slot).and_then(|s| s.commander),
            CasterIcon::Tile(side, slot, at) => tile(side, slot, at).map(|t| t.icon),
            CasterIcon::Resource(kind) => Some(
                [gui::DECORATOR_MANPOWER_ICON, gui::DECORATOR_MUNITIONS_ICON, gui::DECORATOR_FUEL_ICON]
                    [usize::from(kind.min(2))],
            ),
        };
        set_picture(&mut image, &icons, symbol);
        if let CasterIcon::Tile(side, slot, at) = *which {
            // What waits its turn is drawn faded.
            let faded = tile(side, slot, at).is_some_and(|t| t.queued);
            let tint = Color::srgba(1.0, 1.0, 1.0, if faded { 0.45 } else { 1.0 });
            if image.color != tint {
                image.color = tint;
            }
        }
    }
}

fn strip_text(strip: &PlayerStrip, which: CasterText) -> (String, Color) {
    match which {
        // A tag is mostly narrow letters, so a name with one gets a little more room.
        CasterText::Name(..) => {
            let room = if strip.name.pilot.tag().is_empty() { 20 } else { 24 };
            (strip.name.fitted(room), legible(strip.color, NAME_GROUND))
        }
        CasterText::Popcap(..) => {
            let (used, max) = strip.popcap;
            (format!("Pop {used}/{max}"), if used >= max { RED } else { TEXT })
        }
        CasterText::Army(..) => (format!("Army {}", whole(strip.army_value)), GOLD),
        CasterText::Resource(_, _, kind) => {
            let kind = usize::from(kind.min(2));
            (bank_text(strip.bank[kind], strip.income[kind]), TEXT)
        }
        _ => match strip.production.len() {
            0 => ("Nothing in production".to_string(), DIM),
            n if n > TILES => (format!("+{}", n - TILES), TEXT),
            1 => (strip.production[0].name.clone(), DIM),
            _ => (String::new(), DIM),
        },
    }
}

pub struct ObserverHudPlugin;

impl Plugin for ObserverHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ObserverHud>()
            .init_resource::<ReplayNames>()
            .init_resource::<LossFeed>()
            .add_systems(Startup, spawn_observer_hud)
            .add_systems(
                Update,
                (
                    capture_replay_names
                        .after(crate::handle_lobby_ui_and_network)
                        .before(crate::sync_lobby_launch_and_chat),
                    control_observer_hud.after(gui::handle_command_gui_clicks).before(handle_player_rts_input),
                    paint_observer_hud.after(crate::drive_session_peer).after(crate::sync_replay_session),
                ),
            );
    }
}

#[cfg(test)]
#[path = "observer_hud_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
mod live_badge_tests {
    use super::*;
    use crate::lobby::GameOptions;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

    fn badge_app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>()
            .init_resource::<ObserverHud>()
            .init_resource::<ReplayNames>()
            .init_resource::<LossFeed>()
            .init_resource::<GameOptions>()
            .insert_resource(tests::four_v_four());
        app.add_systems(Update, |hud: Res<ObserverHud>, mut badge: Query<&mut Node, (With<LiveBadge>, Without<HudChip>)>, mut text: Query<&mut Text, With<LiveBadgeText>>, mut chips: Query<&mut Node, With<HudChip>>| {
            paint_live_badge(live_badge(&hud), &mut badge, &mut text);
            for mut node in &mut chips {
                show(&mut node, true);
            }
        });
        app.add_systems(Update, paint_observer_hud);
        spawn_screen(&mut app, |commands, _| {
            commands.queue(|world: &mut World| world.run_system_cached(spawn_observer_hud).unwrap());
        });
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..4 {
            app.update();
        }
    }

    #[test]
    fn the_badge_says_how_far_behind_the_picture_is() {
        let feed = LiveFeed { delay_ticks: poz2_net::SPECTATOR_DELAY_TICKS, ..LiveFeed::default() };
        assert_eq!(feed.badge(), "LIVE (-2m 00s)");
        assert_eq!(LiveFeed { delay_ticks: 0, ..feed }.badge(), "LIVE");
        assert_eq!(LiveFeed { delay_ticks: 45 * 8, on_hold: true, ..feed }.badge(), "LIVE (-0m 45s)  PLAYERS PAUSED");
        let note = LiveFeed { starts_in_ticks: 72 * 8, ..feed }.note();
        assert_eq!(note, "You watch 2m 00s behind the players. The match begins here in 1m 12s.");
    }

    /// While the screen catches up the badge says so, whether the feed's delay is known or not.
    #[test]
    fn the_badge_says_how_far_the_screen_has_caught_up() {
        let mut hud = ObserverHud { mode: ViewerMode::Spectator, ..ObserverHud::default() };
        assert_eq!(live_badge(&hud), None);
        hud.catching_up = Some(CatchUp { at: 252 * 8, to: 395 * 8 });
        assert_eq!(live_badge(&hud).as_deref(), Some("CATCHING UP 64% (04:12 / 06:35)"));
        assert_eq!(CatchUp { at: 9_999, to: 10_000 }.badge(), "CATCHING UP 99% (20:49 / 20:50)");
        hud.live = Some(LiveFeed { delay_ticks: 960, ..LiveFeed::default() });
        assert_eq!(live_badge(&hud).as_deref(), Some("CATCHING UP 64% (04:12 / 06:35)"));
        hud.catching_up = None;
        assert_eq!(live_badge(&hud).as_deref(), Some("LIVE (-2m 00s)"));
    }

    /// Clear of the chips and of the overlay's columns, and gone for everybody else.
    #[test]
    fn the_badge_fits_beside_the_open_overlay() {
        let sizes = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
        for ((w, h), catching_up) in sizes.into_iter().flat_map(|size| [(size, false), (size, true)]) {
            let mut app = badge_app(w, h);
            let badge = with::<LiveBadge>(&mut app)[0];
            assert!(rect_of(app.world(), badge).is_none(), "{w}x{h}: no badge for a player");
            let live = Some(LiveFeed { delay_ticks: 960, on_hold: true, ..LiveFeed::default() });
            let catching_up = catching_up.then_some(CatchUp { at: 90_000, to: 100_000 });
            app.insert_resource(ObserverHud { mode: ViewerMode::Spectator, open: true, live, catching_up });
            settle(&mut app);
            let rect = rect_of(app.world(), badge).expect("the badge");
            for chip in with::<HudChip>(&mut app) {
                assert!(!overlap(rect, rect_of(app.world(), chip).expect("a chip")), "{w}x{h}");
            }
            let mut strips = 0;
            for strip in with::<CasterBox>(&mut app) {
                if let Some(strip) = rect_of(app.world(), strip) {
                    assert!(!overlap(rect, strip), "{w}x{h}: {rect:?} over {strip:?}");
                    strips += 1;
                }
            }
            assert!(strips >= 8, "{w}x{h}: the overlay is open");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}
