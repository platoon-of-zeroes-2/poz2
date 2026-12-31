//! Playing from the tactical map: what the mouse does over the open tactical map and the
//! second-monitor one, and what the map says about squads and their queued orders.
//!
//! Left click or drag selects, right click orders (attack, capture, move, Shift queues),
//! the middle button moves the camera. On the second monitor's map a left drag moves the camera
//! too, and Shift with it draws the selection box. Orders and abilities armed by hotkey or command card
//! (`A` attack-move, smoke, grenades, barrages, strikes) are aimed by handing
//! [`PlayerControlState::map_cursor`] to [`crate::input::handle_player_rts_input`], so the
//! map and the battlefield share one set of rules. Retreat and Reinforce need no target:
//! their keys work on whatever is selected here.

use std::collections::HashSet;

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::{BuildingId, OrderKind, PlayerId, SimCommand, SimWorld, Squad, SquadId};

use crate::audio::GameSfx;
use crate::camera::RtsCamera;
use crate::input::{
    PlayerControlState, armed_click_wants_unit, building_selectable, clear_enemy_inspection, click_is_armed,
    is_double_click, queue_shift_order, same_squad_type, select_building, squad_is_idle, squad_world_pickable,
};
use crate::keybinds::{KeyAction, KeybindConfig};
use crate::minimap::{PointSnap, turned};
use crate::{SimResource, set_neq};

/// A left-button drag over the map, in world metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapDrag {
    pub start: (f32, f32),
    pub end: (f32, f32),
    /// How far a click may miss a building's icon.
    pub reach: f32,
    /// How far it may miss a squad's, whose size the player sets.
    pub squad_reach: f32,
    pub does: DragDoes,
    /// How far (rad, clockwise) the map is turned: a box lies along the screen, not the ground.
    pub turn: f32,
}

/// What a left drag is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragDoes {
    /// It draws a selection box; without moving, it is a click.
    Select,
    /// It began on something of the player's own: a click takes that, a drag looks around.
    Pick,
    /// The camera goes along.
    Look,
}

impl MapDrag {
    /// The box to draw, its corners one after the other.
    pub fn select_box(&self) -> Option<[(f32, f32); 4]> {
        let (a, b) = (turned(self.start, self.turn), turned(self.end, self.turn));
        let corners = [a, (b.0, a.1), b, (a.0, b.1)].map(|at| turned(at, -self.turn));
        (self.does == DragDoes::Select).then_some(corners)
    }

    /// The pointer hardly moved: a click, not a box.
    fn is_click(&self) -> bool {
        is_click(self.start, self.end, self.reach)
    }
}

/// Whether a button that went down at `from` and is at `to` has not been dragged yet.
fn is_click(from: (f32, f32), to: (f32, f32), reach: f32) -> bool {
    dist_sq(from, to) <= (reach * 0.6).powi(2)
}

/// The map under the pointer this frame.
pub struct MapPointer<'a> {
    /// World point under the cursor.
    pub at: (f32, f32),
    /// How far a click may miss a building's icon, in metres.
    pub reach: f32,
    /// How far it may miss a squad's, whose size the player sets, in metres.
    pub squad_reach: f32,
    /// How near a right click has to come to a capture point to mean it.
    pub snap: PointSnap,
    /// A left drag moves the camera, and only with Shift draws a box.
    pub left_looks: bool,
    /// The squads the map draws; nothing else can be aimed at.
    pub shown: &'a HashSet<SquadId>,
    /// How far (rad, clockwise) the map is turned on the screen.
    pub turn: f32,
}

/// What a left click on the map did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapClick {
    Squads,
    Building(BuildingId),
    /// Nothing there: the camera goes to it and the selection stays.
    Ground,
}

fn dist_sq(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

/// The nearest thing of `all` within `reach` of `at`, and its distance squared.
fn nearest<T>(all: impl Iterator<Item = (T, (f32, f32))>, at: (f32, f32), reach: f32) -> Option<(T, f32)> {
    all.map(|(id, p)| (id, dist_sq(p, at)))
        .filter(|(_, d2)| *d2 <= reach * reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

fn own_squads(world: &SimWorld, pid: PlayerId) -> impl Iterator<Item = &Squad> {
    world.squads.values().filter(move |s| s.owner == pid && s.models > 0 && squad_world_pickable(world, s))
}

fn drop_other_selections(ctrl: &mut PlayerControlState) {
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    clear_enemy_inspection(ctrl);
}

fn own_squad_under(world: &SimWorld, pid: PlayerId, at: (f32, f32), reach: f32) -> Option<SquadId> {
    nearest(own_squads(world, pid).map(|s| (s.id, (s.x, s.z))), at, reach).map(|(id, _)| id)
}

/// One the map shows ([`crate::minimap::building_on_map`]).
fn own_building_under(world: &SimWorld, pid: PlayerId, at: (f32, f32), reach: f32) -> Option<BuildingId> {
    let own = world.buildings.iter().filter(|b| b.owner == pid && building_selectable(b));
    let own = own.filter(|b| crate::minimap::building_on_map(world, b, true));
    nearest(own.map(|b| (b.id, (b.x, b.z))), at, reach).map(|(id, _)| id)
}

/// A left click at `at`: the nearest own squad, else an own building. Shift adds a squad to
/// the selection or takes it out, a double click takes every squad of its type. The reaches
/// are how far it may miss a squad and a building.
pub fn click_select(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &mut PlayerControlState,
    at: (f32, f32),
    (squad_reach, reach): (f32, f32),
    shift: bool,
    now: f64,
) -> MapClick {
    if let Some(id) = own_squad_under(world, pid, at, squad_reach) {
        drop_other_selections(ctrl);
        ctrl.human_playing_team0 = true;
        if is_double_click(ctrl.last_select_click.take(), now, id) {
            let clicked = &world.squads[&id];
            let kin = own_squads(world, pid).filter(|s| same_squad_type(s, clicked)).map(|s| s.id);
            ctrl.selected.extend(kin);
            return MapClick::Squads;
        }
        ctrl.last_select_click = Some((now, id));
        if !shift {
            ctrl.selected.clear();
            ctrl.subselection_focus = None;
            ctrl.selected.insert(id);
        } else if !ctrl.selected.remove(&id) {
            ctrl.selected.insert(id);
        }
        return MapClick::Squads;
    }
    ctrl.last_select_click = None;
    if !shift && let Some(id) = own_building_under(world, pid, at, reach) {
        select_building(ctrl, id);
        return MapClick::Building(id);
    }
    MapClick::Ground
}

/// A box dragged from `a` to `b` over a map that is turned by `turn`: every own squad in it.
/// Shift adds them; without Shift an empty box clears the selection, as on the battlefield.
pub fn box_select(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &mut PlayerControlState,
    (a, b): ((f32, f32), (f32, f32)),
    turn: f32,
    shift: bool,
) -> usize {
    let within = |v: f32, p: f32, q: f32| v >= p.min(q) && v <= p.max(q);
    let (a, b) = (turned(a, turn), turned(b, turn));
    let inside = |s: &Squad| {
        let (x, y) = turned((s.x, s.z), turn);
        within(x, a.0, b.0) && within(y, a.1, b.1)
    };
    let caught: Vec<SquadId> = own_squads(world, pid).filter(|s| inside(s)).map(|s| s.id).collect();
    if !shift {
        ctrl.selected.clear();
        ctrl.subselection_focus = None;
    }
    ctrl.last_select_click = None;
    if !caught.is_empty() {
        drop_other_selections(ctrl);
        ctrl.human_playing_team0 = true;
        ctrl.selected.extend(&caught);
    }
    caught.len()
}

/// What a right click on the map strikes, and where it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Strike {
    Squad(SquadId),
    Building(BuildingId),
}

/// The enemy under a right click: a squad the map shows or a base building that is scouted. A
/// point still to be taken wins when the click means it and it is closer.
fn strike_at(world: &SimWorld, team: u8, ptr: &MapPointer) -> Option<(Strike, (f32, f32))> {
    let squads = ptr.shown.iter().filter_map(|id| world.squads.get(id));
    let squads = squads
        .filter(|s| s.team != team && s.models > 0)
        .map(|s| ((Strike::Squad(s.id), (s.x, s.z)), (s.x, s.z)));
    let bases = world.placed_buildings_for_viewer(Some(team)).into_iter().filter(|b| b.team != team && b.hp > 0.0);
    let bases = bases.filter(|b| crate::minimap::building_on_map(world, b, true));
    let bases = bases.map(|b| ((Strike::Building(b.id), (b.x, b.z)), (b.x, b.z)));
    let under = [nearest(squads, ptr.at, ptr.squad_reach), nearest(bases, ptr.at, ptr.reach)];
    let (hit, d2) = under.into_iter().flatten().min_by(|a, b| a.1.total_cmp(&b.1))?;
    let to_take = world.points.iter().filter(|p| p.owner_team != Some(team));
    let to_take = to_take.map(|p| (dist_sq((p.x, p.z), ptr.at), ptr.snap.reach(p.kind)));
    let nearer_point = to_take.into_iter().any(|(p, snap)| p < d2 && p <= snap * snap);
    (!nearer_point).then_some(hit)
}

/// A right click on the map: attack the enemy under it, take the point, move there, or
/// with only a building selected set its rally point. Shift queues. Returns the sound.
pub fn right_click(
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    ptr: &MapPointer,
    shift: bool,
) -> Option<GameSfx> {
    let mut ids: Vec<SquadId> = ctrl.selected.iter().copied().filter(|id| sim.world.squads.contains_key(id)).collect();
    ids.sort_unstable();
    let Some(lead) = ids.first().and_then(|id| sim.world.squads.get(id)) else {
        return crate::minimap::issue_minimap_right_click(sim, ctrl, ptr.at, shift, ptr.snap);
    };
    let said = GameSfx::UnitOrder {
        role: lead.role,
        name: lead.display_name.clone(),
        is_mortar: lead.weapon.is_mortar,
        retail_squad: crate::audio::voice_stem(lead).to_string(),
    };
    let team = lead.team;
    // The squads go and see for themselves that a remembered building is gone.
    let stands = |strike: &Strike| match strike {
        Strike::Building(id) => sim.world.buildings.iter().any(|b| b.id == *id),
        Strike::Squad(_) => true,
    };
    let Some((strike, at)) = strike_at(&sim.world, team, ptr).filter(|(strike, _)| stands(strike)) else {
        if !crate::input::inside_playable(&sim.world, ptr.at.0, ptr.at.1) {
            return None;
        }
        crate::minimap::issue_minimap_right_click(sim, ctrl, ptr.at, shift, ptr.snap);
        return Some(said);
    };
    let cmds: Vec<SimCommand> = ids
        .into_iter()
        .map(|squad_id| match strike {
            Strike::Squad(target_id) => SimCommand::AttackSquad { squad_id, target_id },
            Strike::Building(building_id) => SimCommand::AttackBuilding { squad_id, building_id },
        })
        .map(|cmd| queue_shift_order(shift, cmd))
        .collect();
    ctrl.human_playing_team0 = true;
    ctrl.order_ping = Some((at.0, at.1, 0.9, true));
    sim.issue_player_commands(&cmds);
    Some(said)
}

/// Where an armed click goes: the point under the cursor, or for an order that needs a
/// unit the nearest squad the map shows.
fn aim_point(world: &SimWorld, ctrl: &PlayerControlState, ptr: &MapPointer) -> (f32, f32) {
    if !armed_click_wants_unit(ctrl) {
        return ptr.at;
    }
    let shown = ptr.shown.iter().filter_map(|id| world.squads.get(id)).filter(|s| s.models > 0);
    nearest(shown.map(|s| ((s.x, s.z), (s.x, s.z))), ptr.at, ptr.squad_reach).map_or(ptr.at, |(at, _)| at)
}

fn shift_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
}

/// Start of the frame: forget the last cursor, and finish a drag whose button came up. A
/// drag that ends off the map keeps its last point, so an aimed line still commits there.
pub fn begin_map_frame(
    sim: &SimResource,
    ctrl: &mut PlayerControlState,
    cam: Option<&mut RtsCamera>,
    mouse: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    now: f64,
) -> Option<GameSfx> {
    if ctrl.map_cursor.is_some() && !mouse.just_released(MouseButton::Left) {
        ctrl.map_cursor = None;
    }
    if mouse.pressed(MouseButton::Left) {
        return None;
    }
    let drag = ctrl.map_drag.take()?;
    let (pid, shift) = (sim.local_player_id, shift_held(keys));
    if drag.does == DragDoes::Look {
        return None;
    }
    if !drag.is_click() {
        let caught = box_select(&sim.world, pid, ctrl, (drag.start, drag.end), drag.turn, shift);
        return (caught > 0).then(|| selection_sound(&sim.world, ctrl)).flatten();
    }
    match click_select(&sim.world, pid, ctrl, drag.start, (drag.squad_reach, drag.reach), shift, now) {
        MapClick::Squads => selection_sound(&sim.world, ctrl),
        MapClick::Building(_) => Some(GameSfx::UiClick),
        MapClick::Ground => {
            ctrl.camera_glide = None;
            if let Some(cam) = cam {
                crate::minimap::aim_camera_at_ground(cam, &sim.world, drag.start.0, drag.start.1);
            }
            None
        }
    }
}

fn selection_sound(world: &SimWorld, ctrl: &PlayerControlState) -> Option<GameSfx> {
    let sq = ctrl.selected.iter().min().and_then(|id| world.squads.get(id))?;
    Some(GameSfx::UnitSelect {
        role: sq.role,
        name: sq.display_name.clone(),
        is_mortar: sq.weapon.is_mortar,
        retail_squad: crate::audio::voice_stem(sq).to_string(),
    })
}

/// The pointer is over the map. Returns the sound to play.
pub fn drive_map_pointer(
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    mut cam: Option<&mut RtsCamera>,
    mouse: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    ptr: &MapPointer,
) -> Option<GameSfx> {
    // A hand never holds still over a map, where a pixel is metres of ground: near where a line
    // was begun it has no direction yet, and the click is a plain one (#130).
    let at = aim_point(&sim.world, ctrl, ptr);
    let began = crate::input::aim_stroke_start(ctrl).filter(|from| is_click(*from, at, ptr.reach));
    ctrl.map_cursor = Some(began.unwrap_or(at));
    if mouse.pressed(MouseButton::Middle) {
        if ctrl.map_pan.is_none()
            && let Some(cam) = cam.as_deref_mut()
        {
            crate::minimap::aim_camera_at_ground(cam, &sim.world, ptr.at.0, ptr.at.1);
        }
        crate::minimap::pan_on_map(ctrl, ptr.at);
    }
    if click_is_armed(ctrl) {
        // `handle_player_rts_input` takes this frame's clicks, the right one to cancel.
        ctrl.map_drag = None;
        return None;
    }
    if mouse.just_pressed(MouseButton::Left) {
        let (world, pid) = (&sim.world, sim.local_player_id);
        let does = if !ptr.left_looks || shift_held(keys) {
            DragDoes::Select
        } else if own_squad_under(world, pid, ptr.at, ptr.squad_reach).is_some()
            || own_building_under(world, pid, ptr.at, ptr.reach).is_some()
        {
            DragDoes::Pick
        } else {
            // On open ground the button goes there at once.
            if let Some(cam) = cam {
                crate::minimap::aim_camera_at_ground(cam, world, ptr.at.0, ptr.at.1);
            }
            DragDoes::Look
        };
        let (reach, squad_reach) = (ptr.reach, ptr.squad_reach);
        ctrl.map_drag = Some(MapDrag { start: ptr.at, end: ptr.at, reach, squad_reach, does, turn: ptr.turn });
    } else if let Some(drag) = ctrl.map_drag.as_mut() {
        (drag.end, drag.turn) = (ptr.at, ptr.turn);
        if drag.does == DragDoes::Pick && !drag.is_click() {
            drag.does = DragDoes::Look;
        }
    }
    if ctrl.map_drag.is_some_and(|drag| drag.does == DragDoes::Look) {
        crate::minimap::pan_on_map(ctrl, ptr.at);
    }
    if mouse.just_pressed(MouseButton::Right) {
        return right_click(sim, ctrl, ptr, shift_held(keys));
    }
    None
}

/// What a squad's map badge says it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeState {
    Busy,
    Idle,
    Fighting,
    Retreating,
}

/// What a squad's symbol on the maps says beside what the squad is ([`crate::map_glyphs`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SquadBadge {
    pub state: BadgeState,
    /// `0..=1` of full strength, lost soldiers counted.
    pub health: f32,
}

/// Fought within this long: the badge shows it.
const FIGHTING_TICKS: u64 = 2 * poz2_sim::SIM_TICK_HZ as u64;

/// The badge of `sq`. Only its own player (`mine`) learns that a squad has nothing to do.
pub fn squad_badge(world: &SimWorld, sq: &Squad, mine: bool) -> SquadBadge {
    let state = if sq.retreating {
        BadgeState::Retreating
    } else if crate::minimap::in_recent_combat(sq, world.tick, FIGHTING_TICKS) {
        BadgeState::Fighting
    } else if mine && squad_is_idle(sq) && world.idle_auto_capture_point(sq).is_none() {
        BadgeState::Idle
    } else {
        BadgeState::Busy
    };
    let full = sq.max_models.max(1) as f32 * sq.hp_per_model.max(1.0);
    SquadBadge { state, health: (sq.total_hp() / full).clamp(0.0, 1.0) }
}

/// What a squad does on one leg of its orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegKind {
    Move,
    Attack,
    Capture,
}

impl LegKind {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Move => [64, 240, 255],
            Self::Attack => [255, 92, 64],
            Self::Capture => [255, 210, 64],
        }
    }

    fn of(cmd: &SimCommand, world: &SimWorld) -> Self {
        match cmd {
            SimCommand::Queued(inner) => Self::of(inner, world),
            SimCommand::QueueOrder { squad_id, order } => {
                Self::of(&world.queued_order_command(*squad_id, order), world)
            }
            SimCommand::Capture { .. } => Self::Capture,
            SimCommand::AttackMove { .. }
            | SimCommand::AttackGround { .. }
            | SimCommand::AttackSquad { .. }
            | SimCommand::AttackBuilding { .. }
            | SimCommand::AttackDrop { .. }
            | SimCommand::Barrage { .. }
            | SimCommand::CreepingBarrage { .. }
            | SimCommand::ThrowGrenade { .. }
            | SimCommand::ThrowAtGrenade { .. } => Self::Attack,
            _ => Self::Move,
        }
    }
}

/// One leg of a squad's orders, ending at stop `number` (1 is the running order).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrderLeg {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub kind: LegKind,
    pub number: u32,
}

/// The running order of each selected squad and everything queued behind it, leg by leg.
pub fn order_legs(world: &SimWorld, selected: &HashSet<SquadId>) -> Vec<Vec<OrderLeg>> {
    let mut ids: Vec<SquadId> = selected.iter().copied().collect();
    ids.sort_unstable();
    ids.iter()
        .filter_map(|id| world.squads.get(id))
        .filter(|sq| SimWorld::squad_has_active_order(sq) || !sq.order_queue.is_empty())
        .map(|sq| {
            let taking = sq.capturing_point.and_then(|id| world.points.iter().find(|p| p.id == id));
            let running = match taking {
                Some(p) => ((p.x, p.z), LegKind::Capture),
                None => {
                    let last = sq.waypoints.last().copied();
                    let kind = match sq.order {
                        OrderKind::AttackMove { .. }
                        | OrderKind::AttackGround { .. }
                        | OrderKind::AttackSquad(_)
                        | OrderKind::AttackBuilding(_)
                        | OrderKind::AttackDrop(_)
                        | OrderKind::AttackAbandonedWeapon(_)
                        | OrderKind::AttackDemoCharge(_) => LegKind::Attack,
                        _ => LegKind::Move,
                    };
                    (crate::active_order_point(world, sq.x, sq.z, last, sq.target_pos, sq.order), kind)
                }
            };
            let queued = sq
                .order_queue
                .iter()
                .filter_map(|cmd| Some((crate::command_ground_point(world, cmd)?, LegKind::of(cmd, world))));
            let mut from = (sq.x, sq.z);
            std::iter::once(running)
                .chain(queued)
                .zip(1..)
                .map(|((to, kind), number)| OrderLeg { from: std::mem::replace(&mut from, to), to, kind, number })
                .collect()
        })
        .collect()
}

/// Queued attacks of the selection on the battlefield: a red sight round the stop, where
/// captures already wear a gold ring and moves a plain pip.
pub fn draw_queued_attack_stops(mut gizmos: Gizmos, sim: Res<SimResource>, ctrl: Res<PlayerControlState>) {
    const LIFT: f32 = 0.6;
    let red = Color::srgb(1.0, 0.36, 0.25);
    for leg in order_legs(&sim.world, &ctrl.selected).iter().filter(|legs| legs.len() > 1).flatten() {
        if leg.kind != LegKind::Attack {
            continue;
        }
        let (x, z) = leg.to;
        crate::draw_terrain_circle(&mut gizmos, &sim.world, x, z, 1.4, LIFT, 20, red);
        for (dx, dz) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let at = |r: f32| {
                let (px, pz) = (x + dx * r, z + dz * r);
                Vec3::new(px, sim.world.surface_at(px, pz) + LIFT, pz)
            };
            gizmos.line(at(0.9), at(2.1), red);
        }
    }
}

/// The controls line above the tactical map.
#[derive(Component)]
pub struct TacticalMapHint;

/// Keys as the player has them bound. An order whose key moves with its command-card tile is
/// left out.
pub fn map_hint(keybinds: &KeybindConfig) -> String {
    let orders: String = [
        (KeyAction::AttackMove, "Attack-Move"),
        (KeyAction::Retreat, "Retreat"),
        (KeyAction::Reinforce, "Reinforce"),
    ]
    .into_iter()
    .filter_map(|(action, name)| Some(format!("{} {name} | ", keybinds.order_chord(action)?.label())))
    .collect();
    format!("LMB Select | RMB Order | {orders}MMB Look | {} Close", keybinds.label(KeyAction::ToggleTacticalMap))
}

pub fn sync_tactical_map_hint(
    keybinds: Res<KeybindConfig>,
    mut hint: Query<&mut Text, With<TacticalMapHint>>,
    added: Query<(), Added<TacticalMapHint>>,
) {
    if keybinds.is_changed() || !added.is_empty() {
        for mut text in &mut hint {
            set_neq!(text.0, map_hint(&keybinds));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::window::{PrimaryWindow, WindowResolution};
    use poz2_sim::{CapturePoint, PointKind, SquadRole};

    use super::*;
    use crate::input::PlacementMode;
    use crate::ui_button::Interaction;
    use crate::input::m44_lane_b_input_tests::{squad_at, world as match_world};

    /// Texel reach of the real map on a 200 m field, near enough.
    const REACH: f32 = 4.0;
    /// 6 m, or a third of a metre for each unit of an icon.
    const SNAP: PointSnap = PointSnap { metres: 6.0, icon_unit: 0.33 };

    /// A match with no squads on the field.
    fn world() -> SimWorld {
        let mut w = match_world();
        w.squads.clear();
        w.points.clear();
        w
    }

    fn point(id: u32, kind: PointKind, x: f32, z: f32) -> CapturePoint {
        CapturePoint {
            id,
            kind,
            x,
            z,
            sector_id: 0,
            owner_team: None,
            capture_progress: 0.0,
            capturing_team: None,
            contested: false,
        }
    }

    fn sim_resource(world: SimWorld) -> SimResource {
        SimResource {
            world,
            ais: Vec::new(),
            ai1_model_bridge: None,
            paused: false,
            speed_mult: 1.0,
            accumulator: 0.0,
            fog_pov: crate::FogPov::Team0Blue,
            show_gizmos: false,
            use_splat_ground: false,
            active_net: crate::lobby::NetMode::Offline,
            local_player_id: 0,
            slot_controllers: Vec::new(),
            pending_net_cmds: Vec::new(),
        }
    }

    /// Where the test's mouse is on the map, and what the map shows.
    #[derive(Resource)]
    struct Pointer(Option<(f32, f32)>, HashSet<SquadId>);

    /// The map is the second monitor's.
    #[derive(Resource)]
    struct SecondMonitor;

    /// The map half of `handle_minimap_interactions`, without the pixels.
    fn map_mouse(
        ptr: Res<Pointer>,
        second: Option<Res<SecondMonitor>>,
        mouse: Res<ButtonInput<MouseButton>>,
        keys: Res<ButtonInput<KeyCode>>,
        time: Res<Time>,
        mut sim: ResMut<SimResource>,
        mut ctrl: ResMut<PlayerControlState>,
        mut cam: Query<&mut RtsCamera>,
    ) {
        ctrl.ui_pointer_busy = ptr.0.is_some();
        let mut cam = cam.single_mut().unwrap();
        if ctrl.map_pan.is_some() && !mouse.any_pressed([MouseButton::Left, MouseButton::Middle]) {
            ctrl.map_pan = None;
        }
        begin_map_frame(&sim, &mut ctrl, Some(&mut cam), &mouse, &keys, time.elapsed_secs_f64());
        if let Some(at) = ptr.0 {
            let left_looks = second.is_some();
            let shown = &ptr.1;
            let ptr = MapPointer { at, reach: REACH, squad_reach: REACH, snap: SNAP, left_looks, shown, turn: 0.0 };
            drive_map_pointer(&mut sim, &mut ctrl, Some(&mut cam), &mouse, &keys, &ptr);
        }
    }

    /// The map's mouse and the match's whole input system, in their real order.
    struct Match(App);

    impl Match {
        fn new(world: SimWorld, selected: &[SquadId]) -> Self {
            let shown = world.squads.keys().copied().collect();
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<ButtonInput<MouseButton>>()
                .insert_resource(sim_resource(world))
                .insert_resource(PlayerControlState {
                    show_tactical_map: true,
                    selected: selected.iter().copied().collect(),
                    ..Default::default()
                })
                .insert_resource(KeybindConfig::default())
                .insert_resource(Pointer(None, shown))
                .add_message::<GameSfx>()
                .add_systems(Update, (map_mouse, crate::input::handle_player_rts_input).chain());
            app.world_mut().spawn((
                Window { resolution: WindowResolution::new(1280, 720), ..default() },
                PrimaryWindow,
            ));
            let rts = RtsCamera {
                focus: Vec3::ZERO,
                distance: 40.0,
                yaw: 0.0,
                pitch: 1.0,
                bounds_half_x: 100.0,
                bounds_half_z: 100.0,
                base_elevation: 0.0,
            };
            app.world_mut().spawn((Camera::default(), rts.compute_transform(), rts));
            app.update();
            Self(app)
        }

        fn frame(&mut self) {
            self.0.update();
            self.0.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
            self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        }

        fn at(&mut self, x: f32, z: f32) -> &mut Self {
            self.0.world_mut().resource_mut::<Pointer>().0 = Some((x, z));
            self
        }

        fn tap(&mut self, keys: &[KeyCode]) {
            for key in keys {
                self.0.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(*key);
            }
            self.frame();
            for key in keys {
                self.0.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(*key);
            }
            self.frame();
        }

        fn click(&mut self, button: MouseButton) {
            self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
            self.frame();
            self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(button);
            self.frame();
        }

        fn drag(&mut self, a: (f32, f32), b: (f32, f32)) {
            self.at(a.0, a.1);
            self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            self.frame();
            self.at(b.0, b.1).frame();
            self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
            self.frame();
        }

        fn hold(&mut self, key: KeyCode) {
            self.0.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        }

        fn ctrl(&self) -> &PlayerControlState {
            self.0.world().resource::<PlayerControlState>()
        }

        fn squad(&self, id: SquadId) -> &Squad {
            &self.0.world().resource::<SimResource>().world.squads[&id]
        }

        fn sim(&mut self) -> Mut<'_, SimResource> {
            self.0.world_mut().resource_mut::<SimResource>()
        }

        fn camera(&mut self) -> Vec3 {
            self.0.world_mut().query::<&RtsCamera>().single(self.0.world()).unwrap().focus
        }

        fn selected(&self) -> Vec<SquadId> {
            let mut ids: Vec<_> = self.ctrl().selected.iter().copied().collect();
            ids.sort_unstable();
            ids
        }
    }

    fn near(a: Option<(f32, f32)>, b: (f32, f32), slack: f32) -> bool {
        a.is_some_and(|a| dist_sq(a, b) <= slack * slack)
    }

    #[test]
    fn left_click_and_drag_select_on_the_map() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let b = squad_at(&mut w, 0, SquadRole::LineInfantry, -20.0, 8.0);
        let tank = squad_at(&mut w, 0, SquadRole::LightTank, 40.0, 0.0);
        let enemy = squad_at(&mut w, 1, SquadRole::LineInfantry, -25.0, 4.0);
        let mut m = Match::new(w, &[]);
        m.at(-28.5, 1.0).click(MouseButton::Left);
        assert_eq!(m.selected(), vec![a], "a click takes the nearest own squad");
        m.hold(KeyCode::ShiftLeft);
        m.at(40.0, 1.0).click(MouseButton::Left);
        assert_eq!(m.selected(), vec![a, tank], "Shift adds");
        m.at(-30.0, 0.0).click(MouseButton::Left);
        assert_eq!(m.selected(), vec![tank], "and takes out");
        m.0.world_mut().resource_mut::<ButtonInput<KeyCode>>().release_all();
        m.drag((-35.0, -5.0), (-10.0, 12.0));
        assert_eq!(m.selected(), vec![a, b], "a box takes own squads only, not {enemy}");
        // Empty ground: the camera goes there and the selection stays.
        m.at(10.0, -50.0).click(MouseButton::Left);
        assert_eq!(m.selected(), vec![a, b]);
        assert_eq!((m.camera().x, m.camera().z), (10.0, -50.0));
        // An empty box lets go.
        m.drag((60.0, 60.0), (80.0, 80.0));
        assert!(m.selected().is_empty());
        // A double click takes the whole kind.
        m.at(-30.0, 0.0).click(MouseButton::Left);
        m.click(MouseButton::Left);
        assert_eq!(m.selected(), vec![a, b]);
    }

    #[test]
    fn right_click_moves_captures_and_attacks_what_the_map_shows() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let enemy = squad_at(&mut w, 1, SquadRole::LineInfantry, 50.0, 40.0);
        let flag = point(700, PointKind::Fuel, 30.0, -30.0);
        w.points.push(flag);
        let mut m = Match::new(w, &[a]);
        m.at(0.0, 45.0).click(MouseButton::Right);
        assert!(near(m.squad(a).target_pos, (0.0, 45.0), 3.0), "move: {:?}", m.squad(a).target_pos);
        m.at(33.0, -28.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).capturing_point, Some(700));
        m.at(51.0, 41.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).order, OrderKind::AttackSquad(enemy));
        // An enemy the map does not show gives nothing away: that click is a move.
        m.0.world_mut().resource_mut::<Pointer>().1.remove(&enemy);
        m.click(MouseButton::Right);
        assert_eq!(m.squad(a).order, OrderKind::None);
        assert!(near(m.squad(a).target_pos, (51.0, 41.0), 3.0));
        // Shift queues behind it.
        m.hold(KeyCode::ShiftLeft);
        m.at(30.0, -30.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).order_queue.len(), 1);
    }

    #[test]
    fn an_enemy_on_a_flag_is_attacked_only_when_nearer_to_the_click() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let enemy = squad_at(&mut w, 1, SquadRole::LineInfantry, 33.0, 0.0);
        w.points.push(point(700, PointKind::Victory, 30.0, 0.0));
        let mut m = Match::new(w, &[a]);
        m.at(30.2, 0.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).capturing_point, Some(700));
        m.at(33.5, 0.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).order, OrderKind::AttackSquad(enemy));
    }

    /// The bunkers round a base are not on the map, so a click there means the ground.
    #[test]
    fn a_click_never_means_a_bunker_the_map_does_not_show() {
        use poz2_sim::{BuildingKind, PlacedBuilding};
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let mut put = |owner: u8, id: u32, kind: BuildingKind, x: f32, z: f32| {
            let hq = w.buildings.iter().find(|b| b.owner == owner && b.kind == BuildingKind::Hq).expect("an HQ").clone();
            w.buildings.push(PlacedBuilding { id, kind, x, z, hp: 500.0, ..hq });
        };
        put(1, 9001, BuildingKind::BaseBunker, 20.0, 30.0);
        put(1, 9002, BuildingKind::Barracks, 20.0, -30.0);
        put(0, 9003, BuildingKind::BaseBunker, -20.0, 30.0);
        put(0, 9004, BuildingKind::Barracks, -20.0, -30.0);
        // Both of the enemy's have been scouted.
        for z in [30.0, -30.0] {
            squad_at(&mut w, 0, SquadRole::LineInfantry, 12.0, z);
        }
        w.step();
        let mut m = Match::new(w, &[a]);
        m.at(20.0, 30.0).click(MouseButton::Right);
        assert!(!matches!(m.squad(a).order, OrderKind::AttackBuilding(_)), "{:?}", m.squad(a).order);
        m.at(20.0, -30.0).click(MouseButton::Right);
        assert_eq!(m.squad(a).order, OrderKind::AttackBuilding(9002));
        m.at(-20.0, 30.0).click(MouseButton::Left);
        assert_eq!(m.ctrl().selected_building, None);
        m.at(-20.0, -30.0).click(MouseButton::Left);
        assert_eq!(m.ctrl().selected_building, Some(9004));
    }

    #[test]
    fn attack_move_retreat_and_reinforce_work_from_the_map() {
        let mut w = world();
        let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).expect("a base");
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, hq.0 + 4.0, hq.1 + 4.0);
        let sq = w.squads.get_mut(&a).unwrap();
        sq.models -= 1;
        *sq.model_hps.last_mut().unwrap() = 0.0;
        w.players[0].resources.manpower = 1000.0;
        let mut m = Match::new(w, &[a]);
        // Classic, where each order has a key of its own. In the other layouts these three are on
        // the command card's tiles, which stays on screen under the map (`gui::card_key_tests`).
        m.0.world_mut().resource_mut::<KeybindConfig>().set_preset(crate::keybinds::HotkeyPreset::Classic);
        m.at(0.0, 20.0);
        m.tap(&[KeyCode::KeyR]);
        assert!(m.squad(a).reinforce_queue > 0 || m.squad(a).reinforce_timer_secs > 0.0, "reinforcing");
        // `A`, then a click on the map: the click is the order, not a selection or a look.
        let before = m.camera();
        m.tap(&[KeyCode::KeyA]);
        assert_eq!(m.ctrl().mode, PlacementMode::AttackMove);
        m.click(MouseButton::Left);
        assert_eq!(m.ctrl().mode, PlacementMode::Normal);
        assert_eq!(m.selected(), vec![a]);
        assert_eq!(m.camera(), before);
        let OrderKind::AttackMove { x, z } = m.squad(a).order else {
            panic!("{:?}", m.squad(a).order);
        };
        assert!(near(Some((x, z)), (0.0, 20.0), 2.0));
        // A right click puts an armed order away without giving another.
        m.tap(&[KeyCode::KeyA]);
        m.at(-50.0, -20.0).click(MouseButton::Right);
        assert_eq!(m.ctrl().mode, PlacementMode::Normal);
        assert!(matches!(m.squad(a).order, OrderKind::AttackMove { x, .. } if (x - 0.0).abs() < 2.0));
        m.tap(&[KeyCode::KeyT]);
        assert!(m.squad(a).retreating);
    }

    #[test]
    fn a_barrage_is_aimed_on_the_map() {
        let mut w = world();
        let mortar = squad_at(&mut w, 0, SquadRole::Mortar, -30.0, 0.0);
        let mut m = Match::new(w, &[mortar]);
        // Classic, where Attack Ground has a key of its own: in the Grid layout it is on the
        // command card's tile.
        m.0.world_mut().resource_mut::<KeybindConfig>().set_preset(crate::keybinds::HotkeyPreset::Classic);
        m.at(20.0, 5.0);
        m.tap(&[KeyCode::KeyG]);
        assert_eq!(m.ctrl().mode, PlacementMode::AttackGround);
        m.click(MouseButton::Left);
        assert_eq!(m.ctrl().mode, PlacementMode::Normal);
        let sq = m.squad(mortar);
        let aimed = match sq.order {
            OrderKind::AttackGround { x, z } => Some((x, z)),
            _ => sq.pending_barrage.or(sq.active_barrage.as_ref().map(|_| (20.0, 5.0))),
        };
        assert!(near(aimed, (20.0, 5.0), 1.0), "{:?} {:?}", sq.order, sq.pending_barrage);
    }

    #[test]
    fn the_legs_of_a_shift_queued_chain_tell_moves_captures_and_attacks_apart() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -60.0, 0.0);
        w.points.push(point(700, PointKind::Munition, 20.0, 30.0));
        let mut m = Match::new(w, &[a]);
        assert!(order_legs(&m.sim().world, &[a].into()).is_empty(), "no orders, no line");
        // Move, then Shift: capture, attack-move.
        m.at(-20.0, 0.0).click(MouseButton::Right);
        m.hold(KeyCode::ShiftLeft);
        m.at(20.0, 30.0).click(MouseButton::Right);
        m.sim().issue_player_commands(&[SimCommand::Queued(Box::new(SimCommand::AttackMove {
            squad_id: a,
            x: 50.0,
            z: -10.0,
        }))]);
        let chains = order_legs(&m.sim().world, &[a].into());
        assert_eq!(chains.len(), 1);
        let kinds: Vec<_> = chains[0].iter().map(|l| (l.number, l.kind)).collect();
        assert_eq!(kinds, vec![(1, LegKind::Move), (2, LegKind::Capture), (3, LegKind::Attack)]);
        assert_eq!(chains[0][0].from, (-60.0, 0.0), "the line starts at the squad");
        for pair in chains[0].windows(2) {
            assert_eq!(pair[0].to, pair[1].from, "and is unbroken");
        }
        assert_eq!(chains[0][1].to, (20.0, 30.0));
        assert!(near(Some(chains[0][2].to), (50.0, -10.0), 1.0));
        // The battlefield's numbered markers agree with the map's.
        let stops = crate::queue_stops(&m.sim().world, &[a].into());
        assert_eq!(stops.iter().map(|s| s.number).collect::<Vec<_>>(), vec![1, 2, 3]);
        // Only selected squads show theirs.
        assert!(order_legs(&m.sim().world, &HashSet::new()).is_empty());
    }

    #[test]
    fn badges_tell_health_and_what_a_squad_is_doing() {
        let mut w = world();
        w.tick = 1000;
        let a = squad_at(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
        let whole = squad_badge(&w, &w.squads[&a], true);
        assert_eq!(whole.state, BadgeState::Idle);
        assert!(whole.health > 0.99);
        assert_eq!(squad_badge(&w, &w.squads[&a], false).state, BadgeState::Busy, "an enemy's idling is his secret");
        w.squads.get_mut(&a).unwrap().last_combat_tick = Some(999);
        assert_eq!(squad_badge(&w, &w.squads[&a], true).state, BadgeState::Fighting);
        let sq = w.squads.get_mut(&a).unwrap();
        sq.retreating = true;
        for hp in &mut sq.model_hps {
            *hp *= 0.5;
        }
        let hurt = squad_badge(&w, &w.squads[&a], true);
        assert_eq!(hurt.state, BadgeState::Retreating);
        assert!((hurt.health - 0.5).abs() < 0.05, "{}", hurt.health);
    }

    #[test]
    fn a_double_tapped_control_group_glides_the_camera_to_its_middle() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -40.0, 10.0);
        let b = squad_at(&mut w, 0, SquadRole::LineInfantry, -20.0, 30.0);
        let other = squad_at(&mut w, 0, SquadRole::LineInfantry, 50.0, 0.0);
        let mut m = Match::new(w, &[a, b]);
        m.tap(&[KeyCode::ControlLeft, KeyCode::Digit3]);
        m.0.world_mut().resource_mut::<PlayerControlState>().selected = [other].into();
        m.tap(&[KeyCode::Digit3]);
        assert_eq!(m.selected(), vec![a, b], "one tap selects");
        assert_eq!(m.camera(), Vec3::ZERO, "and leaves the camera");
        m.tap(&[KeyCode::Digit3]);
        let to_go = |m: &mut Match| (m.camera().x + 30.0).hypot(m.camera().z - 20.0);
        assert!(to_go(&mut m) > 1.0, "it does not snap");
        let begun = std::time::Instant::now();
        while to_go(&mut m) > 0.5 && begun.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            m.0.update();
        }
        assert!(to_go(&mut m) <= 0.5, "{:?}", m.camera());
        assert_eq!(m.selected(), vec![a, b]);
    }

    /// The squad picked with Tab goes with its group: a new group that has it too starts without
    /// a pick, or an upgrade would be bought for that squad alone. Shift only adds to the group.
    #[test]
    fn a_new_group_forgets_the_squad_picked_out_of_the_old_one() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let b = squad_at(&mut w, 0, SquadRole::LineInfantry, -20.0, 8.0);
        let c = squad_at(&mut w, 0, SquadRole::LineInfantry, 20.0, 8.0);
        let tanks = [40.0, 50.0].map(|x| squad_at(&mut w, 0, SquadRole::LightTank, x, 0.0));
        let ways: [(&str, SquadId, Vec<SquadId>, fn(&mut Match)); 4] = [
            ("control group", b, vec![b, c], |m| m.tap(&[KeyCode::Digit3])),
            ("all infantry", b, vec![a, b, c], |m| m.tap(&[KeyCode::ControlLeft, KeyCode::Period])),
            ("all vehicles", tanks[1], tanks.to_vec(), |m| m.tap(&[KeyCode::ControlLeft, KeyCode::Slash])),
            ("a box", b, vec![a, b], |m| m.drag((-35.0, -5.0), (-10.0, 12.0))),
        ];
        for (what, picked, group, select) in ways {
            let mut m = Match::new(w.clone(), &[b, c]);
            m.tap(&[KeyCode::ControlLeft, KeyCode::Digit3]);
            let other = if picked == b { a } else { tanks[0] };
            m.0.world_mut().resource_mut::<PlayerControlState>().selected = [other, picked].into();
            m.tap(&[KeyCode::Tab]);
            assert_eq!(m.ctrl().picked_squad(), Some(picked), "{what}");
            select(&mut m);
            assert_eq!(m.selected(), group, "{what}");
            assert_eq!(m.ctrl().picked_squad(), None, "{what}");
        }

        let mut m = Match::new(w, &[a, b]);
        m.tap(&[KeyCode::Tab]);
        m.hold(KeyCode::ShiftLeft);
        m.at(20.0, 8.0).click(MouseButton::Left);
        assert_eq!((m.selected(), m.ctrl().picked_squad()), (vec![a, b, c], Some(b)), "a group that grew keeps it");
    }

    /// #33: between the edge of the playable map and the end of the picture a click orders
    /// nothing, what is armed stays armed, and the cursor says no.
    #[test]
    fn past_the_edge_of_the_map_nothing_is_ordered() {
        use crate::gui::cursor::{CursorKind, cursor_context_from_world, select_cursor_kind};
        let mut w = world();
        w.playable_frame =
            Some(poz2_map::PlayableBounds { min_x: -60.0, max_x: 60.0, min_z: -60.0, max_z: 60.0 });
        let id = squad_at(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let mut m = Match::new(w, &[id]);
        let mut window = m.0.world_mut().query::<&mut Window>();
        window.single_mut(m.0.world_mut()).unwrap().set_cursor_position(Some(Vec2::new(640.0, 360.0)));
        let sign = |m: &Match| {
            select_cursor_kind(&cursor_context_from_world(m.ctrl(), m.0.world().resource::<SimResource>(), None))
        };
        m.at(75.0, 0.0).click(MouseButton::Right);
        assert_eq!(m.sim().world.squads[&id].target_pos, None, "not to the nearest edge either");
        assert_eq!(sign(&m), CursorKind::CantMove);

        m.0.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::AttackMove;
        m.at(75.0, 0.0).click(MouseButton::Left);
        assert_eq!(m.sim().world.squads[&id].target_pos, None);
        assert_eq!(m.ctrl().mode, PlacementMode::AttackMove, "still armed");
        assert_eq!(sign(&m), CursorKind::CantMove);

        m.at(50.0, 0.0).click(MouseButton::Left);
        assert!(m.sim().world.squads[&id].target_pos.is_some(), "on the map it goes");
        assert_ne!(sign(&m), CursorKind::CantMove);

        // A line drawn over the edge is called off, and what it was for stays armed.
        let armed = PlacementMode::RetailCommanderAbility(0);
        m.0.world_mut().resource_mut::<PlayerControlState>().mode = armed;
        m.0.world_mut().resource_mut::<PlayerControlState>().smoke_run_drag_start = Some((40.0, 0.0));
        m.0.world_mut().resource_mut::<PlayerControlState>().kit_drag_start = Some((40.0, 0.0));
        m.at(75.0, 0.0);
        m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
        m.frame();
        assert_eq!((m.ctrl().smoke_run_drag_start, m.ctrl().kit_drag_start), (None, None));
        assert_eq!(m.ctrl().mode, armed);
    }

    #[test]
    fn camera_spots_save_and_jump_back_within_one_match() {
        let mut m = Match::new(world(), &[]);
        let look = |m: &mut Match, x: f32, yaw: f32, distance: f32| {
            let mut q = m.0.world_mut().query::<&mut RtsCamera>();
            let mut cam = q.single_mut(m.0.world_mut()).unwrap();
            (cam.focus, cam.yaw, cam.distance) = (Vec3::new(x, 0.0, -x), yaw, distance);
        };
        let spots = [KeyCode::Numpad1, KeyCode::Numpad2, KeyCode::Numpad3, KeyCode::Numpad4];
        for (i, key) in spots.into_iter().enumerate() {
            look(&mut m, 10.0 * (i + 1) as f32, i as f32 * 0.5, 30.0 + i as f32);
            m.tap(&[KeyCode::ControlLeft, key]);
        }
        look(&mut m, -70.0, 2.0, 60.0);
        for (i, key) in spots.into_iter().enumerate() {
            m.tap(&[key]);
            let x = 10.0 * (i + 1) as f32;
            assert_eq!(m.camera(), Vec3::new(x, 0.0, -x), "spot {}", i + 1);
            let cam = m.0.world_mut().query::<&RtsCamera>().single(m.0.world()).unwrap();
            assert_eq!((cam.yaw, cam.distance), (i as f32 * 0.5, 30.0 + i as f32));
        }
        // The next match starts without them.
        m.sim().world.seed ^= 1;
        m.tap(&[KeyCode::Numpad1]);
        assert_eq!(m.camera().x, 40.0, "still at the last spot");
    }

    #[test]
    fn idle_keys_skip_busy_squads_and_a_double_tap_glides_over() {
        let mut w = world();
        let mut foot = |x: f32| squad_at(&mut w, 0, SquadRole::LineInfantry, x, 0.0);
        let (a, home, busy, b) = (foot(-40.0), foot(-10.0), foot(0.0), foot(40.0));
        let builder = squad_at(&mut w, 0, SquadRole::Pioneer, 0.0, 40.0);
        let tank = squad_at(&mut w, 0, SquadRole::LightTank, 0.0, -40.0);
        let hull = squad_at(&mut w, 0, SquadRole::LightTank, 10.0, -40.0);
        w.squads.get_mut(&home).unwrap().retreating = true;
        w.squads.get_mut(&busy).unwrap().target_pos = Some((9.0, 9.0));
        w.squads.get_mut(&hull).unwrap().abandoned_vehicle = true;
        let mut m = Match::new(w, &[]);
        let mut seen = Vec::new();
        for _ in 0..4 {
            m.tap(&[KeyCode::AltLeft, KeyCode::Period]);
            seen.extend(m.selected());
            assert_eq!(m.camera(), Vec3::ZERO, "a tap only selects");
            // Past the double-tap window (one frame's clock step is capped at 250 ms).
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(160));
                m.frame();
            }
        }
        assert_eq!(seen, vec![a, b, builder, a]);
        m.tap(&[KeyCode::AltLeft, KeyCode::Slash]);
        assert_eq!(m.selected(), vec![tank], "a hull without a crew is no idle vehicle");
        m.tap(&[KeyCode::AltLeft, KeyCode::Comma]);
        assert_eq!(m.selected(), vec![builder]);
        m.tap(&[KeyCode::AltLeft, KeyCode::Comma]);
        assert_eq!(m.selected(), vec![builder], "the second tap keeps it");
        let first = m.camera().z;
        assert!(first < 39.0, "no jump: {first}");
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            m.frame();
        }
        assert!((m.camera().z - 40.0).abs() < 1.0, "it arrives: {}", m.camera().z);
        assert!(m.ctrl().camera_glide.is_none());
    }

    /// The left button on the second monitor's map: open ground takes the camera there at once
    /// and along with a drag, a unit's badge is picked by a click and never by a drag, and Shift
    /// still draws a box.
    #[test]
    fn a_left_drag_on_the_second_monitor_moves_the_camera() {
        use bevy::input::mouse::{MouseMotion, MouseWheel};
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let b = squad_at(&mut w, 0, SquadRole::LineInfantry, -20.0, 8.0);
        let mut m = Match::new(w, &[b]);
        m.0.insert_resource(SecondMonitor);
        m.0.add_message::<MouseMotion>().add_message::<MouseWheel>().add_systems(
            Update,
            crate::camera::update_rts_camera.after(crate::input::handle_player_rts_input),
        );
        let hold = |m: &mut Match, at: (f32, f32), frames: usize| {
            for _ in 0..frames {
                std::thread::sleep(std::time::Duration::from_millis(4));
                m.at(at.0, at.1).frame();
            }
        };
        let press = |m: &mut Match| m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        let let_go = |m: &mut Match| {
            m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
            m.frame();
        };
        press(&mut m);
        hold(&mut m, (20.0, -40.0), 1);
        assert_eq!((m.camera().x, m.camera().z), (20.0, -40.0), "at once, with the button still down");
        assert!(m.ctrl().map_drag.unwrap().select_box().is_none(), "no box is drawn");
        let mut last = m.camera().x;
        for step in 1..=30 {
            hold(&mut m, (20.0 + step as f32, -40.0), 1);
            let now = m.camera().x;
            assert!(now >= last && now <= 20.0 + step as f32 + 0.01, "it follows the pointer: {last} then {now}");
            last = now;
        }
        assert!(last > 30.0, "{last}");
        let_go(&mut m);
        assert!((m.camera().x - last).abs() < 5.0, "letting go does not throw it back to the start: {}", m.camera().x);
        assert_eq!(m.selected(), vec![b], "and nothing was selected or let go");

        // A click on a badge picks the unit and leaves the camera.
        let before = m.camera();
        m.at(-30.0, 0.5).click(MouseButton::Left);
        assert_eq!((m.selected(), m.camera()), (vec![a], before));
        // A drag that begins on one looks around instead.
        press(&mut m);
        hold(&mut m, (-20.0, 8.0), 1);
        assert_eq!(m.camera(), before, "still a click");
        hold(&mut m, (-60.0, 30.0), 30);
        let_go(&mut m);
        assert_eq!(m.selected(), vec![a]);
        assert!(m.camera().x < before.x - 10.0, "{:?} from {before:?}", m.camera());
        // Shift draws the box.
        m.hold(KeyCode::ShiftLeft);
        press(&mut m);
        hold(&mut m, (-35.0, -5.0), 1);
        hold(&mut m, (-10.0, 12.0), 1);
        assert!(m.ctrl().map_drag.unwrap().select_box().is_some());
        let_go(&mut m);
        assert_eq!(m.selected(), vec![a, b]);
    }

    /// An armed order keeps the left button on either map.
    #[test]
    fn an_armed_order_is_aimed_on_the_second_monitor_too() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let mut m = Match::new(w, &[a]);
        m.0.insert_resource(SecondMonitor);
        let before = m.camera();
        m.0.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::AttackMove;
        m.at(0.0, 20.0).click(MouseButton::Left);
        assert!(matches!(m.squad(a).order, OrderKind::AttackMove { .. }), "{:?}", m.squad(a).order);
        assert_eq!(m.camera(), before);
    }

    /// The real mouse on a real tactical map that turns with a camera at `yaw`: the overlay's, or
    /// with `second` the other monitor's.
    struct TurnedMap {
        app: App,
        second: bool,
    }

    impl TurnedMap {
        const MIDDLE: Vec2 = Vec2::new(420.0, 380.0);
        const SIDE: f32 = 600.0;

        fn new(w: SimWorld, yaw: f32, second: bool) -> Self {
            use crate::minimap::*;
            let mut m = Match::new(w.clone(), &[]);
            let app = &mut m.0;
            let world = app.world_mut();
            world.query::<&mut RtsCamera>().single_mut(world).unwrap().yaw = yaw;
            let state = init_minimap_state(w.map(), None, 512, &mut Assets::<Image>::default());
            let mut other = crate::second_monitor_window::SecondMap::default();
            other.live = second;
            let options = crate::lobby::GameOptions { minimap_turns: true, ..default() };
            app.insert_resource(state).insert_resource(other).insert_resource(options).init_resource::<UiScale>();
            // One mouse a frame: the test's own stays off the map.
            let mouse = (turn_minimap, handle_minimap_interactions, handle_second_monitor_tacmap).chain();
            app.add_systems(Update, mouse.after(map_mouse).before(crate::input::handle_player_rts_input));
            let world = app.world_mut();
            let place = UiGlobalTransform::from_translation(Self::MIDDLE);
            let mut size = ComputedNode::default();
            let bevy::reflect::ReflectMut::Struct(node) = size.reflect_mut() else { unreachable!() };
            // The size of a node is the layout's to give.
            *node.field_mut("size").and_then(|f| f.try_downcast_mut::<Vec2>()).expect("its size") = Vec2::splat(Self::SIDE);
            if second {
                let resolution = WindowResolution::new(900, 900);
                world.spawn((Window { resolution, ..default() }, SecondMonitorTacMapWindow));
                world.spawn((size, place, UiTransform::default(), PlaneSky::Tactical, SecondMonitorTacMapImage));
            } else {
                world.spawn((size, place, Interaction::Hovered, MinimapInteractive, TacticalMapSurface));
            }
            m.frame();
            Self { app: m.0, second }
        }

        /// The pointer to where the turned map shows `(x, z)`.
        fn at(&mut self, (x, z): (f32, f32)) {
            let uv = self.app.world().resource::<crate::minimap::MinimapState>().map_uv(true, x, z);
            assert!(uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all(), "({x}, {z}) is shown: {uv}");
            let at = Self::MIDDLE + (uv - 0.5) * Self::SIDE;
            let mut windows = self.app.world_mut().query::<(&mut Window, Has<PrimaryWindow>)>();
            for (mut window, primary) in windows.iter_mut(self.app.world_mut()) {
                window.set_cursor_position((primary != self.second).then_some(at));
            }
        }

        fn stroke(&mut self, button: MouseButton, from: (f32, f32), to: (f32, f32)) {
            self.at(from);
            for (down, at) in [(true, from), (true, to), (false, to)] {
                self.at(at);
                let mut mouse = self.app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
                if down { mouse.press(button) } else { mouse.release(button) }
                self.app.update();
                self.app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
            }
            self.app.update();
        }

        fn selected(&self) -> Vec<SquadId> {
            let mut ids: Vec<_> = self.app.world().resource::<PlayerControlState>().selected.iter().copied().collect();
            ids.sort_unstable();
            ids
        }

        fn camera(&mut self) -> (f32, f32) {
            let focus = self.app.world_mut().query::<&RtsCamera>().single(self.app.world()).unwrap().focus;
            (focus.x, focus.z)
        }
    }

    /// Every way a map can be turned, on both tactical maps: a click takes the squad it is on, an
    /// order goes to the ground under it, and the camera jumps to where the map was clicked.
    #[test]
    fn a_turned_map_takes_clicks_and_orders_where_it_shows_things() {
        for (second, yaw) in [false, true].into_iter().flat_map(|s| [0.0f32, 0.7, 1.571, -2.4, 3.1].map(|yaw| (s, yaw))) {
            let what = format!("second monitor {second}, turned by {yaw}");
            let mut w = world();
            let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 12.0);
            squad_at(&mut w, 0, SquadRole::LineInfantry, 30.0, -12.0);
            squad_at(&mut w, 1, SquadRole::LineInfantry, 44.0, 38.0);
            w.step();
            let mut m = TurnedMap::new(w, yaw, second);
            let home = (-30.0, 12.0);
            m.stroke(MouseButton::Left, home, home);
            assert_eq!(m.selected(), [a], "{what}");
            for to in [(8.0, -46.0), (-52.0, 31.0)] {
                m.stroke(MouseButton::Right, to, to);
                let sq = &m.app.world().resource::<SimResource>().world.squads[&a];
                assert!(near(sq.target_pos, to, 1.5), "{what}: {to:?}, not {:?}", sq.target_pos);
            }
            let ground = (12.0, 55.0);
            m.stroke(MouseButton::Left, ground, ground);
            assert!(near(Some(m.camera()), ground, 1.0), "{what}: the camera is at {:?}", m.camera());
            assert_eq!(m.selected(), [a], "{what}: and nothing is let go");
            // An armed order is aimed there too.
            m.app.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::AttackMove;
            m.stroke(MouseButton::Left, (-6.0, -33.0), (-6.0, -33.0));
            let order = m.app.world().resource::<SimResource>().world.squads[&a].order;
            assert!(matches!(order, OrderKind::AttackMove { x, z } if near(Some((x, z)), (-6.0, -33.0), 1.5)), "{what}: {order:?}");
        }
    }

    /// A selection box lies along the screen: on a turned map it takes the squads that are drawn
    /// in it, and not those in the box of the same corners along the map's own sides.
    #[test]
    fn a_box_on_a_turned_map_takes_what_is_drawn_in_it() {
        let yaw = std::f32::consts::FRAC_PI_4;
        // In the screen's directions, to the right and down.
        let on_screen = |x: f32, y: f32| turned((x, y), -yaw);
        let mut w = world();
        let mut foot = |at: (f32, f32)| squad_at(&mut w, 0, SquadRole::LineInfantry, at.0, at.1);
        let inside = [foot(on_screen(-25.0, 8.0)), foot(on_screen(25.0, -8.0))];
        let outside = foot(on_screen(0.0, 24.0));
        let mut m = TurnedMap::new(w, yaw, false);
        m.stroke(MouseButton::Left, on_screen(-35.0, -14.0), on_screen(35.0, 14.0));
        assert_eq!(m.selected(), inside, "not {outside}");
        let drag = |turn: f32| MapDrag {
            start: on_screen(-35.0, -14.0),
            end: on_screen(35.0, 14.0),
            reach: 1.0,
            squad_reach: 1.0,
            does: DragDoes::Select,
            turn,
        };
        let drawn = drag(yaw).select_box().unwrap();
        for (corner, want) in drawn.into_iter().zip([(-35.0, -14.0), (35.0, -14.0), (35.0, 14.0), (-35.0, 14.0)]) {
            assert!(near(Some(turned(corner, yaw)), want, 0.01), "{corner:?} for {want:?}");
        }
        let level = drag(0.0).select_box().unwrap();
        assert_eq!((level[0], level[2]), (drag(0.0).start, drag(0.0).end));
        assert_eq!(level[1], (level[2].0, level[0].1));
    }

    /// A right click beside a flag is a move to that spot; on the flag, or on its icon where that
    /// is drawn larger, it takes the point.
    #[test]
    fn a_right_click_takes_a_point_only_when_it_is_on_it() {
        for (dx, captures) in [(0.0, true), (5.5, true), (7.0, false), (12.0, false), (25.0, false)] {
            let mut w = world();
            let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
            // An enemy out of the click's reach has no part in it.
            squad_at(&mut w, 1, SquadRole::LineInfantry, 80.0, 80.0);
            w.points.push(point(700, PointKind::Fuel, 30.0, -30.0));
            let mut m = Match::new(w, &[a]);
            m.at(30.0 + dx, -30.0).click(MouseButton::Right);
            assert_eq!(m.squad(a).capturing_point, captures.then_some(700), "{dx} m off");
            if !captures {
                assert!(near(m.squad(a).target_pos, (30.0 + dx, -30.0), 1.0), "{dx}: {:?}", m.squad(a).target_pos);
            }
        }
        let wide = PointSnap { metres: 6.0, icon_unit: 1.5 };
        assert!(wide.reach(PointKind::Victory) > 11.0, "all of a star that is drawn 11 m wide");
        assert!(wide.reach(PointKind::Strategic) < wide.reach(PointKind::Victory));
    }

    /// A drag over many frames, on the tactical map (middle button) and on the minimap (left):
    /// the camera goes one way, whatever else was moving it, and nothing gets selected.
    #[test]
    fn a_drag_on_a_map_carries_the_camera_without_a_shake() {
        use bevy::input::mouse::{MouseMotion, MouseWheel};
        for button in [MouseButton::Middle, MouseButton::Left] {
            let mut w = world();
            squad_at(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
            let mut m = Match::new(w, &[]);
            m.0.add_message::<MouseMotion>().add_message::<MouseWheel>().add_systems(
                Update,
                crate::camera::update_rts_camera.after(crate::input::handle_player_rts_input),
            );
            m.frame();
            m.0.world_mut().resource_mut::<PlayerControlState>().camera_glide = Some(crate::input::CameraGlide::to(-60.0, 0.0));
            m.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
            let start = -30.0;
            let mut last = None;
            for step in 0..40 {
                let x = start + step as f32 * 1.5;
                if button == MouseButton::Middle {
                    m.at(x, 0.0);
                } else {
                    // The minimap's half of `handle_minimap_interactions`: no armed clicks there.
                    let ctrl = &mut *m.0.world_mut().resource_mut::<PlayerControlState>();
                    ctrl.ui_pointer_busy = true;
                    crate::minimap::pan_on_map(ctrl, (x, 0.0));
                    if step == 0 {
                        // The press itself jumps.
                        let mut cams = m.0.world_mut().query::<&mut RtsCamera>();
                        cams.single_mut(m.0.world_mut()).unwrap().focus.x = x;
                    }
                }
                // The hand's own motion must not drag the camera the other way.
                m.0.world_mut().write_message(MouseMotion { delta: Vec2::new(3.0, 0.0) });
                std::thread::sleep(std::time::Duration::from_millis(4));
                m.frame();
                let now = m.camera().x;
                assert!(now <= x + 0.01, "{button:?}: never past the pointer ({now} of {x})");
                if let Some(last) = last.filter(|_| step > 1) {
                    assert!(now >= last, "{button:?}: {last} then {now}");
                }
                last = Some(now);
                assert!(m.ctrl().camera_glide.is_none() && m.ctrl().drag_start.is_none());
            }
            assert!(m.selected().is_empty());
            assert!(last.unwrap() > start + 10.0, "{button:?}: it follows ({last:?})");
        }
    }
}
