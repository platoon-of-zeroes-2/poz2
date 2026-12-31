use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use poz2_sim::{
    BuildingId, BuildingKind, CommanderAbilityKind, DoctrineTargetBlock, FieldDefenseKind, PointId,
    SimCommand, SquadId, SquadRole,
};

use crate::SimResource;
use crate::ice_surface::SurfaceHeight;
use crate::audio::GameSfx;
use crate::camera::RtsCamera;
use crate::keybinds::{KeyAction, KeybindConfig};
use crate::scouted::Known;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BuildSubmenu {
    #[default]
    None,
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlacementMode {
    #[default]
    Normal,
    Build(BuildingKind),
    BuildDefense(FieldDefenseKind),
    /// Milestone 25: placing a retail engineer construction, by its row in
    /// [`poz2_sim::offline_retail_constructions`] ([`retail_construction_ebp`]).
    BuildRetail(u16),
    /// Placing the headquarters an OKW supply truck drives to and sets up as.
    DeploySws(BuildingKind),
    AttackMove,
    AttackGround,
    ReverseMove,
    Repair,
    Smoke,
    Grenade,
    AtGrenade,
    CommanderAbility(CommanderAbilityKind),
    /// Aiming slot `n` (0..5) of the locked-in retail commander.
    RetailCommanderAbility(u8),
    /// Aiming a rocket artillery creeping barrage (Katyusha / Panzerwerfer / Stuka / Calliope / Land Mattress).
    CreepingBarrage,
}

#[derive(Resource, Default)]
pub struct PlayerControlState {
    /// Squads on their way to the US Forces weapon rack.
    pub(crate) rack_errands: crate::usf_rack::RackErrands,
    /// The pointer is on a weapon rack that a selected squad can take a weapon from.
    pub(crate) rack_hover: bool,
    /// When true, the human player commands Team 0 (Soviets); when false, AI-0 drives Team 0.
    pub human_playing_team0: bool,
    pub mode: PlacementMode,
    pub build_submenu: BuildSubmenu,
    /// BUG-010: page of the `[B]` Field Defenses card; 0 while closed.
    pub build_menu_page: usize,
    /// A command-card tile took this frame's key press, so no order hotkey runs on it as well
    /// (`gui::handle_command_gui_clicks` sets it every frame).
    pub card_took_key: bool,
    pub selected_building: Option<BuildingId>,
    pub selected_defense: Option<u32>,
    /// M68b (BUG-259 / BUG-264): the own radio beacon a left click selected, by
    /// `RadioBeacon::id`. The beacon card shows its HP, camouflage and the 5 s scuttle.
    pub selected_beacon: Option<u32>,
    /// The squad the player picked out of a group with Tab or on the selection strip. Everything
    /// that asks which squad has the focus reads [`Self::focused_squad`].
    pub subselection_focus: Option<SquadId>,
    pub idle_vehicle_cursor: usize,
    pub idle_infantry_cursor: usize,
    pub idle_builder_cursor: usize,
    pub show_tactical_map: bool,
    /// World `(x, z)` under the cursor on the open tactical map, this frame only. While it
    /// is set, armed orders and abilities aim there instead of at the 3D ground.
    pub map_cursor: Option<(f32, f32)>,
    /// Left-button drag on the tactical map: a click or a selection box in world metres.
    pub map_drag: Option<crate::tactical_map_orders::MapDrag>,
    /// The world `(x, z)` under the pointer while a button held on the minimap (left) or a
    /// tactical map (middle) drags the camera. It stays when the pointer slips off the map.
    pub map_pan: Option<(f32, f32)>,
    /// The left button went down over the bezel minimap to aim an armed ability there.
    pub minimap_stroke: bool,
    /// The left button went down to aim an armed ability, and is still held.
    pub aim_stroke: Option<AimStroke>,
    /// Saved camera views ([`crate::keybinds::CAMERA_SPOTS`]).
    pub camera_spots: [Option<CameraSpot>; 4],
    /// The camera easing over to a squad.
    pub camera_glide: Option<CameraGlide>,
    /// The last Next Idle key press, for the double tap that centres the camera.
    pub last_idle_tap: Option<(IdleKind, f64, SquadId)>,
    pub ui_pointer_busy: bool,
    pub selected: HashSet<SquadId>,
    pub control_groups: HashMap<u8, HashSet<SquadId>>,
    /// The buildings and emplacements of the groups, in the order they were added
    /// ([`crate::control_groups`]).
    pub structure_groups: HashMap<u8, Vec<crate::control_groups::GroupedStructure>>,
    pub drag_start: Option<Vec2>,
    pub drag_current: Option<Vec2>,
    /// Live ground point currently under the cursor (for CoH2-style cover preview dots).
    pub hover_world: Option<Vec3>,
    /// The bunker, gun position or wall whose model the pointer is on.
    pub hover_low: Option<crate::structure_pick::LowHit>,
    /// The pointer is on the battlefield window but past the edge of the playable map, or on
    /// the sky: no order goes there, no preview is drawn, and the cursor is the red no-entry
    /// sign.
    pub pointer_off_map: bool,
    /// The same on the corner minimap, whose picture runs on past that edge.
    pub minimap_off_map: bool,
    /// Right-click-and-drag facing order anchor: `(anchor_world_pos, current_drag_world_pos)`.
    pub rmb_drag: Option<(Vec3, Vec3)>,
    /// BUG-177: screen pixel where the right button went down, so a few pixels of mouse
    /// wobble at far zoom never turns a capture click into a drag-facing move.
    pub rmb_press_px: Option<Vec2>,
    /// The enemy the right button went down on, if it went down squarely on one.
    pub rmb_press_enemy: Option<SquadId>,
    /// Visual move/capture ping on terrain: `(world_x, world_z, remaining_secs, is_capture)`.
    pub order_ping: Option<(f32, f32, f32, bool)>,
    /// The place `(x, z)` and heading of the last move ordered with a dragged facing (PT-27),
    /// for the ping of that place.
    pub order_facing: Option<((f32, f32), f32)>,
    /// World `(x, z)` where LMB went down in `PlacementMode::Build` or `BuildDefense`.
    pub placement_drag_anchor: Option<(f32, f32)>,
    /// Live spline preview while dragging sandbags, wire, or tank traps: `(x, z, yaw)`.
    pub defense_drag_segments: Vec<(f32, f32, f32)>,
    /// Live preview while dragging a building or point defense to set facing: `(x, z, yaw)`.
    pub building_drag_preview: Option<(f32, f32, f32)>,
    /// Pathfinder radio beacon armed from the command card: the next battlefield left
    /// click plants it (`SimCommand::PlaceRadioBeacon`), a right click or Esc disarms it.
    /// A flag rather than a `PlacementMode` variant, so other `PlacementMode` matches
    /// stay as they are.
    pub arm_radio_beacon: bool,
    /// Why the point under the cursor refuses the off-map ability being aimed (fog of war
    /// or an HQ base sector). The HUD shows it in red at the cursor.
    pub target_block_hover: Option<DoctrineTargetBlock>,
    /// The refusal of the last off-map click and the seconds left to show it.
    pub target_block_flash: Option<(DoctrineTargetBlock, f32)>,
    /// Creeping barrage aim: world `(x, z)` where the left button went down. `main.rs`
    /// draws the directional arrow / corridor from here to [`Self::creeping_drag_end`].
    pub creeping_drag_start: Option<(f32, f32)>,
    /// Creeping barrage aim: the live cursor point while the left button is held.
    pub creeping_drag_end: Option<(f32, f32)>,
    /// Smoke bombing run aim (`row.is_smoke_plane_run()`): world `(x, z)` where the left
    /// button went down. `main.rs` draws the plane's flight corridor from here toward
    /// [`Self::smoke_run_drag_end`] ([`smoke_run_flight_line`] gives the line the sim flies).
    pub smoke_run_drag_start: Option<(f32, f32)>,
    /// Smoke bombing run aim: the live cursor point while the left button is held.
    pub smoke_run_drag_end: Option<(f32, f32)>,
    /// Milestone 55 (BUG-096): directional air strike aim
    /// (`SimWorld::ability_is_directional_air_strike`): world `(x, z)` where the left button
    /// went down, the corridor's centre. `main.rs` draws the corridor along the drag.
    pub air_strike_drag_start: Option<(f32, f32)>,
    /// Directional air strike aim: the live cursor point while the left button is held.
    pub air_strike_drag_end: Option<(f32, f32)>,
    /// A recon arrow's first click is down (issue #87): the next click is its nose. The tail
    /// is [`Self::air_strike_drag_start`] for a commander card, [`Self::kit_drag_start`] for a
    /// squad's ability.
    pub recon_tail_set: bool,
    /// Milestone 55 (BUG-108): the cursor is inside the aimed barrage's minimum range (the
    /// reticle turns red and the HUD says "Inside minimum range").
    pub min_range_hover: bool,
    /// Seconds left to show the last click refused inside the minimum range.
    pub min_range_flash: f32,
    /// Vet 1 Conscript Tripwire Flare armed from the card: the next ground click plants
    /// it (`SimCommand::PlantTripwireFlare`); right click or Esc disarms.
    pub arm_tripwire_flare: bool,
    /// Vet 1 PaK 40 Target Weak Point armed from the card: the next click on an enemy
    /// vehicle fires it (`SimCommand::TargetWeakPoint`); right click or Esc disarms.
    pub arm_target_weak_point: bool,
    /// Low cover under the cursor that a right click would vault the selected infantry over.
    pub vault_hover: Option<VaultTarget>,
    /// BUG-287: map barbed wire under the cursor, with what a right click does about it.
    pub wire_hover: Option<WireHover>,
    /// Decrewed team weapon under the cursor that a right click would crew: `(x, z)`.
    pub recrew_hover: Option<(f32, f32)>,
    /// British base 25-pounder mission armed from a command post card: the next ground
    /// click fires it (`SimCommand::FireBaseArtillery`); right click or Esc disarms. A
    /// flag rather than a `PlacementMode` variant, like the radio beacon.
    pub arm_base_artillery: Option<poz2_sim::BaseArtilleryMode>,
    /// Milestone 66b (BUG-239/248): a targeted British emplacement ability armed from the
    /// selected emplacement's card, as `(field defense id, ability)`. The next ground click
    /// inside its range fires it (`SimCommand::EmplacementAbility`); right click or Esc
    /// disarms, and so does selecting anything else.
    pub arm_emplacement_ability: Option<(u32, poz2_sim::construction::emplacement_abilities::EmplacementAbility)>,
    /// Milestone 66b (BUG-245), 69 (BUG-275): why the structure ghost under the cursor may
    /// not stand there by its territory rule; the HUD says so in red.
    pub territory_hover: Option<poz2_sim::TerritoryBlock>,
    /// Milestone 66b: the last refused click (a structure outside friendly territory, an
    /// emplacement ability out of range): its reason and the seconds left to show it.
    pub refusal_flash: Option<(&'static str, f32)>,
    /// Why the point under the cursor refuses the fuel / munitions cache being placed
    /// (no friendly strategic point there, not supplied, already taken). The HUD shows it
    /// in red at the cursor.
    pub cache_site_hover: Option<poz2_sim::CacheSiteBlock>,
    /// The refusal of the last cache click and the seconds left to show it.
    pub cache_site_flash: Option<(poz2_sim::CacheSiteBlock, f32)>,
    /// Milestone 23: retail kit ability armed from the command card, as
    /// `(squad, ability stem, target mode, range_max, aoe_radius)`. The next battlefield
    /// click (ground, unit, or a click-drag line) fires it
    /// (`SimCommand::ActivateSquadAbility`); right click or Esc disarms. `main.rs` draws its
    /// range ring, blast circle or corridor arrow.
    pub arm_kit_ability: Option<(SquadId, String, poz2_sim::AbilityTargetMode, f32, f32)>,
    /// Directional kit ability aim: world `(x, z)` where the left button went down.
    pub kit_drag_start: Option<(f32, f32)>,
    /// Directional kit ability aim: the live cursor point while the left button is held.
    pub kit_drag_end: Option<(f32, f32)>,
    /// Milestone 26: the downed (abandoned) team weapon a left click selected, by
    /// `DroppedWeapon::id`. The HUD shows its name and `HP / max_hp`.
    pub selected_abandoned_weapon: Option<u32>,
    /// The destroyed tank a left click selected, by `TankWreck::id`. The HUD shows its name
    /// and what is left of the hull.
    pub selected_wreck: Option<u32>,
    /// Milestone 26: the ambient garrisonable house a left click selected, by
    /// `WorldBuilding::id`. The HUD shows its HP, breaches, fire and garrison.
    pub selected_house: Option<u32>,
    /// Milestone 26: the Conscript Merge order is armed from the command card (the next
    /// click on a friendly squad merges into it). The cursor shows the ally pointer over
    /// a squad that can take the merge.
    pub merge_armed: bool,
    /// Milestone 35: "Set Rally Point" armed from the selected production building's
    /// action bar. The next battlefield left click sets that building's rally point
    /// ([`building_rally_command`]); a right click sets it too, Esc disarms.
    pub arm_building_rally: bool,
    /// Milestone 39: the AFK idle clock behind the AI Copilot auto-takeover.
    pub ai_copilot: AiCopilotIdle,
    /// Milestone 41: the `Tab` Team Status overlay (hold to peek, tap to pin).
    pub team_overlay: TeamOverlayState,
    /// Milestone 41: the typed ping an Alt+click places while Distinct Tactical Pings is
    /// on (`Alt+1..4` picks Attack / Defend / Need Help / Danger). `Default` reads as Attack.
    pub ping_selector: poz2_sim::TacticalPingKind,
    /// Milestone 44: the last left click that selected a squad, `(seconds, squad)`, for the
    /// double click that selects every on-screen squad of the same type.
    pub last_select_click: Option<(f64, SquadId)>,
    /// BUG-143: a visible enemy squad or vehicle a left click inspects read-only (retail
    /// shows its unit card, never an order). [`Self::selected`] stays friendly-only, so
    /// no order or hotkey can reach an enemy; cleared when it dies, slips into the fog,
    /// or the player clicks a friendly unit or empty ground ([`prune_enemy_inspection`]).
    pub inspected_enemy: Option<u32>,
    /// BUG-143: a visible enemy base building inspected read-only, like
    /// [`Self::inspected_enemy`].
    pub inspected_enemy_building: Option<u32>,
    /// M82: a teammate's base building or bunker a left click inspects read-only: its
    /// card and health bar show, never a production, rally, cancel or scuttle control
    /// ([`Self::selected_building`] stays the local player's own).
    pub inspected_allied_building: Option<u32>,
    /// A teammate's squad or vehicle a left click inspects read-only, like
    /// [`Self::inspected_enemy`].
    pub inspected_ally: Option<SquadId>,
}

impl PlayerControlState {
    /// The selected squad the unit card, the selection strip, its ring on the field and the
    /// orders of a single squad are about: the one the player picked out of the group, else the
    /// first of it.
    pub fn focused_squad(&self) -> Option<SquadId> {
        self.picked_squad().or_else(|| self.selected.iter().copied().min())
    }

    /// The squad picked out of the group, while it is still in it.
    pub fn picked_squad(&self) -> Option<SquadId> {
        self.subselection_focus.filter(|id| self.selected.contains(id))
    }

    /// The selection with the focused squad first and the others in id order: who is asked, in
    /// turn, to do what one squad does.
    pub fn focus_order(&self) -> Vec<SquadId> {
        let mut ids = sorted_selection(&self.selected);
        if let Some(at) = self.focused_squad().and_then(|focus| ids.iter().position(|id| *id == focus)) {
            ids[..=at].rotate_right(1);
        }
        ids
    }

    /// Gives `id` of the selection the focus and keeps the group. An ability armed for the squad
    /// that had it is put away.
    pub fn focus_on(&mut self, id: SquadId) {
        if self.selected.contains(&id) && self.focused_squad() != Some(id) {
            disarm_kit_ability(self);
        }
        self.subselection_focus = Some(id);
    }

    /// Moves the focus to the next squad of the group, or to the one before, round and round.
    pub(crate) fn cycle_focus(&mut self, forwards: bool) {
        let ids = sorted_selection(&self.selected);
        let Some(at) = self.focused_squad().and_then(|focus| ids.iter().position(|id| *id == focus)) else {
            return;
        };
        let step = if forwards { 1 } else { ids.len() - 1 };
        self.focus_on(ids[(at + step) % ids.len()]);
    }
}

// ---------------------------------------------------------------------------------------
// BUG-143: click an enemy squad, vehicle or building to inspect it (read-only).
// ---------------------------------------------------------------------------------------

/// What a left click inspects read-only: an enemy, or something of a teammate's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnemyInspectTarget {
    Squad(SquadId),
    Building(BuildingId),
    /// M82: a teammate's base building or bunker (HP and status, no orders).
    AlliedBuilding(BuildingId),
    /// A teammate's squad or vehicle.
    AlliedSquad(SquadId),
}

/// Whether the HUD shows a read-only card (an enemy's or a teammate's) this frame.
pub fn enemy_inspection_active(ctrl: &PlayerControlState) -> bool {
    ctrl.inspected_enemy.is_some()
        || ctrl.inspected_enemy_building.is_some()
        || ctrl.inspected_allied_building.is_some()
        || ctrl.inspected_ally.is_some()
}

/// Drop any read-only inspection (enemy or allied).
pub fn clear_enemy_inspection(ctrl: &mut PlayerControlState) {
    ctrl.inspected_enemy = None;
    ctrl.inspected_enemy_building = None;
    ctrl.inspected_allied_building = None;
    ctrl.inspected_ally = None;
}

/// Whether squad `id` is a teammate's that `pid` may inspect: alive, on the battlefield and
/// not riding in a transport. A team sees all of its own.
pub fn allied_squad_inspectable(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, id: SquadId) -> bool {
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    world
        .squads
        .get(&id)
        .is_some_and(|s| s.team == team && s.owner != pid && s.models > 0 && squad_world_pickable(world, s))
}

/// Whether enemy squad `id` may be inspected by `pid` now: alive, on the battlefield, not
/// riding in a transport, and visible to `pid`'s team (fog of war, smoke, camouflage).
pub fn enemy_squad_inspectable(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, id: SquadId) -> bool {
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    world.squads.get(&id).is_some_and(|s| {
        s.team != team
            && s.models > 0
            && squad_world_pickable(world, s)
            && world.is_squad_visible_to_team(id, team)
    })
}

/// Whether enemy building `id` may be inspected by `pid`: standing for all their team knows,
/// in sight or as it was last seen.
pub fn enemy_building_inspectable(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    id: BuildingId,
) -> bool {
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    Known::to_team(world, team).building(id).is_some_and(|b| {
        b.hp > 0.0 && world.players.get(b.owner as usize).is_some_and(|o| o.team != team)
    })
}

/// M82: whether `id` is a teammate's base building `pid` may inspect: on `pid`'s team,
/// owned by another player, and standing (or an HQ ruin). Allied bases are always in
/// sight (shared team vision), so there is no fog test.
pub fn allied_building_inspectable(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    id: BuildingId,
) -> bool {
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    world
        .buildings
        .iter()
        .any(|b| b.id == id && b.owner != pid && b.team == team && building_selectable(b))
}

/// M82: the teammate's base building or bunker a left click picks, exactly as
/// [`building_click_pick`] picks the local player's own: the nearest whose 3D pick volume
/// the click ray meets, else the nearest within [`BUILDING_CLICK_GROUND_RADIUS_M`] of the
/// ground point. Never the local player's own buildings, never an enemy's.
pub fn allied_building_click_pick(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<BuildingId> {
    let team = world.players.get(pid as usize).map(|p| p.team)?;
    pick_building_where(world, &world.buildings, ground, ray, |b| {
        b.owner != pid && b.team == team && building_selectable(b)
    })
}

/// The one of `buildings` passing `keep` that a click picks: the one whose 3D pick volume the click
/// `ray` meets (of several close together, the one whose middle it passes nearest), else the
/// one whose footprint the `ground` point is on or just beside, or for a building with no
/// measured footprint within [`BUILDING_CLICK_GROUND_RADIUS_M`]. Volumes and centres are
/// where the building is drawn ([`crate::building_draw_pose`]).
fn pick_building_where<'a>(
    world: &poz2_sim::SimWorld,
    buildings: impl IntoIterator<Item = &'a poz2_sim::PlacedBuilding>,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
    keep: impl Fn(&poz2_sim::PlacedBuilding) -> bool,
) -> Option<BuildingId> {
    let buildings: Vec<_> = buildings.into_iter().filter(|b| keep(b)).collect();
    if let Some((origin, dir)) = ray {
        let hits = buildings
            .iter()
            .filter_map(|b| ray_building_t(origin, dir, world, b).map(|t| (b, t)))
            .collect::<Vec<_>>();
        // A bunker stands low beside a headquarters several times its size, and lost its clicks
        // to it: on the bunker itself nothing but a building in front of it comes first.
        let bodies = buildings.iter().filter_map(|b| building_body_t(world, b, origin, dir).map(|t| (b, t)));
        if let Some((b, _)) = bodies.min_by(|a, b| a.1.total_cmp(&b.1))
            && b.kind == BuildingKind::BaseBunker
        {
            return Some(b.id);
        }
        // Of buildings that stand into each other or side by side the one whose middle the ray
        // passes nearest, measured by its size (a corner of one box in front of the next truck
        // does not take its click); else what the ray meets first hides the rest.
        if let Some(first) = hits.iter().min_by(|a, b| a.1.0.total_cmp(&b.1.0)) {
            let reach = first.1.1 + CLOSE_BY_ALONG_RAY / dir.length().max(1.0e-3);
            return hits
                .iter()
                .filter(|h| h.1.0 <= reach)
                .map(|(b, _)| (b.id, ray_offset_from_middle(origin, dir, world, b)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id);
        }
    }
    let (gx, gz) = ground?;
    // On a footprint first, then beside one, the nearest middle of each.
    buildings
        .iter()
        .filter_map(|b| {
            let pose = crate::building_draw_pose(world, b);
            match crate::long_footprint(world, b) {
                Some((lo, hi)) => {
                    let at = crate::world_to_building_frame(pose, gx, gz);
                    let beside = at.distance(at.clamp(lo, hi));
                    (beside <= FOOTPRINT_CLICK_MARGIN_M).then(|| (b.id, beside > 0.0, at.distance((lo + hi) * 0.5)))
                }
                None => {
                    let d = (pose.0 - gx).hypot(pose.1 - gz);
                    let inside = d <= building_pick_volume(b.kind).0;
                    (d <= BUILDING_CLICK_GROUND_RADIUS_M).then_some((b.id, !inside, d))
                }
            }
        })
        .min_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(id, ..)| id)
}

/// How high a base bunker, its gun and its sandbags stand (m), without its model at hand.
pub(crate) const BUNKER_BODY_HEIGHT_M: f32 = 3.0;

/// How far along the ray it meets the walls of building `b`, without the room its pick volume
/// leaves round them.
pub(crate) fn building_body_t(
    world: &poz2_sim::SimWorld,
    b: &poz2_sim::PlacedBuilding,
    origin: Vec3,
    dir: Vec3,
) -> Option<f32> {
    let half = poz2_sim::building_obstacle_radius(b.kind) + 0.6;
    let height = if b.kind == BuildingKind::BaseBunker { BUNKER_BODY_HEIGHT_M } else { pick_box(world, b).2 };
    let round = (Vec2::splat(-half), Vec2::splat(half));
    let (lo, hi) = crate::long_footprint(world, b).unwrap_or(round);
    ray_box_t(origin, dir, world, b, (lo, hi, height)).map(|t| t.0)
}

/// Metres behind one building within which the next still counts as standing beside it.
const CLOSE_BY_ALONG_RAY: f32 = 4.0;

/// How far the click ray passes from the middle of building `b`, as a share of its size.
fn ray_offset_from_middle(origin: Vec3, dir: Vec3, world: &poz2_sim::SimWorld, b: &poz2_sim::PlacedBuilding) -> f32 {
    let (lo, hi, height) = pick_box(world, b);
    let pose = crate::building_draw_pose(world, b);
    let (x, z) = crate::building_frame_to_world(pose, (lo + hi) * 0.5);
    let middle = Vec3::new(x, world.surface_at(pose.0, pose.1) + height * 0.4, z);
    let dir = dir.normalize_or_zero();
    let off = (middle - origin).reject_from_normalized(dir).length();
    off / (hi - lo).length().max(1.0)
}

/// The visible enemy squad (else enemy building) a left click at `ground` / along `ray`
/// lands on, scored like a friendly pick. Fogged, dead and boarded enemies are skipped.
pub fn enemy_inspect_pick(
    sim: &SimResource,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<EnemyInspectTarget> {
    let world = &sim.world;
    if let Some(id) = squad_under(sim, ground, ray, |id| enemy_squad_inspectable(world, pid, id)) {
        return Some(EnemyInspectTarget::Squad(id));
    }
    let team = world.players.get(pid as usize)?.team;
    let known = Known::to_team(world, team).buildings();
    pick_building_where(world, known, ground, ray, |b| enemy_building_inspectable(world, pid, b.id))
        .map(EnemyInspectTarget::Building)
}

/// What a left click that hits none of the player's own squads inspects: the enemy's or the
/// teammate's squad or vehicle it lands on, whichever is nearer, else an enemy building.
pub fn inspect_pick(
    sim: &SimResource,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<EnemyInspectTarget> {
    let world = &sim.world;
    let allied = |id| allied_squad_inspectable(world, pid, id);
    match squad_under(sim, ground, ray, |id| allied(id) || enemy_squad_inspectable(world, pid, id)) {
        Some(id) if allied(id) => Some(EnemyInspectTarget::AlliedSquad(id)),
        _ => enemy_inspect_pick(sim, pid, ground, ray),
    }
}

/// The squad passing `keep` that a click at `ground` / along `ray` lands on, scored like a pick
/// of one's own.
fn squad_under(
    sim: &SimResource,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
    keep: impl Fn(SquadId) -> bool,
) -> Option<SquadId> {
    let world = &sim.world;
    let mut best: Option<(SquadId, u8, f32)> = None;
    let mut ids: Vec<SquadId> = world.squads.keys().copied().filter(|&id| keep(id)).collect();
    ids.sort_unstable();
    for id in ids {
        let sq = &world.squads[&id];
        let points = squad_sample_xz(sq.x, sq.z, sq.models, &sq.model_hps, &sq.slot_offsets);
        let Some(score) = sample_hit_score(sim, &points, selection_hit_radius(sq.role), ground, ray) else {
            continue;
        };
        if better_score(score, best.map(|(_, rank, d2)| (rank, d2))) {
            best = Some((id, score.0, score.1));
        }
    }
    best.map(|(id, ..)| id)
}

/// What a drag box takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BoxPick {
    /// Every squad of the player's own in it.
    Own(Vec<SquadId>),
    /// None of those: the visible enemy or teammate's squad nearest the middle of the box.
    Inspect(EnemyInspectTarget),
    Nothing,
}

/// What the drag box `area` (window pixels) takes, `on_screen` saying where a point of the
/// world is drawn. The player's own squads always come first.
pub(crate) fn box_pick(
    sim: &SimResource,
    pid: poz2_sim::PlayerId,
    area: Rect,
    on_screen: impl Fn(Vec3) -> Option<Vec2>,
) -> BoxPick {
    let world = &sim.world;
    // How far from the middle of the box the nearest soldier in it stands.
    let inside = |sq: &poz2_sim::Squad| {
        squad_sample_xz(sq.x, sq.z, sq.models, &sq.model_hps, &sq.slot_offsets)
            .into_iter()
            .filter_map(|(x, z)| on_screen(Vec3::new(x, world.surface_at(x, z) + MODEL_AIM_HEIGHT, z)))
            .filter(|p| screen_rect_contains(area.min.x, area.max.x, area.min.y, area.max.y, p.x, p.y))
            .map(|p| p.distance(area.center()))
            .min_by(f32::total_cmp)
    };
    let mut own: Vec<SquadId> = world
        .squads
        .values()
        .filter(|s| s.owner == pid && squad_world_pickable(world, s) && inside(s).is_some())
        .map(|s| s.id)
        .collect();
    if !own.is_empty() {
        own.sort_unstable();
        return BoxPick::Own(own);
    }
    world
        .squads
        .values()
        .filter_map(|s| {
            let target = if allied_squad_inspectable(world, pid, s.id) {
                EnemyInspectTarget::AlliedSquad(s.id)
            } else if enemy_squad_inspectable(world, pid, s.id) {
                EnemyInspectTarget::Squad(s.id)
            } else {
                return None;
            };
            Some((inside(s)?, s.id, target))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map_or(BoxPick::Nothing, |(.., target)| BoxPick::Inspect(target))
}

/// Inspect `target` read-only: the friendly selection, building, defense and inspected
/// world objects drop out (so no order, hotkey or rally click can reach the enemy) and any
/// armed placement or ability is cancelled.
pub fn begin_enemy_inspection(ctrl: &mut PlayerControlState, target: EnemyInspectTarget) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.build_submenu = BuildSubmenu::None;
    ctrl.arm_building_rally = false;
    ctrl.rmb_drag = None;
    clear_enemy_inspection(ctrl);
    match target {
        EnemyInspectTarget::Squad(id) => ctrl.inspected_enemy = Some(id),
        EnemyInspectTarget::Building(id) => ctrl.inspected_enemy_building = Some(id),
        EnemyInspectTarget::AlliedBuilding(id) => ctrl.inspected_allied_building = Some(id),
        EnemyInspectTarget::AlliedSquad(id) => ctrl.inspected_ally = Some(id),
    }
}

/// Whether a right click may start a move / attack / facing order: friendly squads are
/// selected and no enemy is being inspected (BUG-143: inspecting sends no orders).
pub fn rmb_orders_allowed(ctrl: &PlayerControlState) -> bool {
    !ctrl.selected.is_empty() && !enemy_inspection_active(ctrl)
}

/// Per frame: drop the inspection once the enemy dies or slips into the fog, or as soon as
/// anything friendly is selected (a click, a drag box, a control group or a card).
pub fn prune_enemy_inspection(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, ctrl: &mut PlayerControlState) {
    if !enemy_inspection_active(ctrl) {
        return;
    }
    let friendly = !ctrl.selected.is_empty()
        || ctrl.selected_building.is_some()
        || ctrl.selected_defense.is_some()
        || ctrl.selected_abandoned_weapon.is_some()
        || ctrl.selected_wreck.is_some()
        || ctrl.selected_house.is_some()
        || ctrl.selected_beacon.is_some();
    if friendly {
        clear_enemy_inspection(ctrl);
        return;
    }
    if ctrl.inspected_enemy.is_some_and(|id| !enemy_squad_inspectable(world, pid, id)) {
        ctrl.inspected_enemy = None;
    }
    if ctrl
        .inspected_enemy_building
        .is_some_and(|id| !enemy_building_inspectable(world, pid, id))
    {
        ctrl.inspected_enemy_building = None;
    }
    if ctrl
        .inspected_allied_building
        .is_some_and(|id| !allied_building_inspectable(world, pid, id))
    {
        ctrl.inspected_allied_building = None;
    }
    if ctrl.inspected_ally.is_some_and(|id| !allied_squad_inspectable(world, pid, id)) {
        ctrl.inspected_ally = None;
    }
}

/// A saved camera view of one match.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSpot {
    /// The match it was saved in: a spot never carries over to the next one.
    match_seed: u64,
    focus: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
}

impl CameraSpot {
    pub fn of(cam: &RtsCamera, match_seed: u64) -> Self {
        Self { match_seed, focus: cam.focus, distance: cam.distance, yaw: cam.yaw, pitch: cam.pitch }
    }

    /// Put the view back; `false` (and no change) when it belongs to another match.
    pub fn recall(&self, cam: &mut RtsCamera, match_seed: u64) -> bool {
        if self.match_seed != match_seed {
            return false;
        }
        (cam.focus, cam.distance, cam.yaw, cam.pitch) = (self.focus, self.distance, self.yaw, self.pitch);
        true
    }
}

/// The camera easing over to world `(x, z)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraGlide {
    pub x: f32,
    pub z: f32,
    /// Seconds before it gives up (the map edge may keep it from arriving).
    pub left: f32,
}

/// Longest a [`CameraGlide`] runs, and how fast it closes in (per second).
const CAMERA_GLIDE_SECS: f32 = 0.8;
const CAMERA_GLIDE_RATE: f32 = 9.0;

impl CameraGlide {
    pub fn to(x: f32, z: f32) -> Self {
        Self { x, z, left: CAMERA_GLIDE_SECS }
    }

    /// One frame of the glide; `None` once it has arrived.
    fn step(mut self, cam: &mut RtsCamera, dt: f32) -> Option<Self> {
        self.left -= dt;
        let to = Vec2::new(self.x - cam.focus.x, self.z - cam.focus.z);
        if to.length() < 0.25 || self.left <= 0.0 {
            return None;
        }
        let by = to * (1.0 - (-dt * CAMERA_GLIDE_RATE).exp());
        cam.focus.x += by.x;
        cam.focus.z += by.y;
        Some(self)
    }
}

/// What a Next Idle key cycles through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleKind {
    Infantry,
    Builder,
    Vehicle,
}

impl IdleKind {
    fn takes(self, role: SquadRole) -> bool {
        match self {
            Self::Infantry => !role.is_vehicle(),
            Self::Builder => role == SquadRole::Pioneer,
            Self::Vehicle => role.is_vehicle(),
        }
    }
}

/// A living squad with nothing to do: no order running or queued, not capturing, not
/// building or repairing, not on the way home.
pub fn squad_is_idle(sq: &poz2_sim::Squad) -> bool {
    sq.models > 0 && !poz2_sim::SimWorld::squad_has_active_order(sq) && sq.order_queue.is_empty()
}

/// The idle squads of `pid` of one kind, by id. Dead and retreating squads, squads taking
/// the point they stand on, hulls without a crew and call-ins still off the map are never
/// among them.
pub fn idle_squads(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, kind: IdleKind) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = world
        .squads
        .values()
        .filter(|s| {
            s.owner == pid
                && kind.takes(s.role)
                && squad_is_idle(s)
                && !s.abandoned_vehicle
                && world.idle_auto_capture_point(s).is_none()
                && squad_selectable(world, s)
        })
        .map(|s| s.id)
        .collect();
    ids.sort_unstable();
    ids
}

/// One press of a Next Idle key at `now`: selects the next idle squad of that kind. The
/// second press of a double tap keeps the squad and returns where the camera should go.
pub fn next_idle_tap(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    kind: IdleKind,
    now: f64,
) -> Option<(f32, f32)> {
    if let Some((last_kind, at, id)) = ctrl.last_idle_tap.take()
        && last_kind == kind
        && (0.0..=crate::keybinds::DOUBLE_TAP_SECS).contains(&(now - at))
        && ctrl.selected.contains(&id)
        && let Some(sq) = world.squads.get(&id)
    {
        return Some((sq.x, sq.z));
    }
    let idle = idle_squads(world, pid, kind);
    if idle.is_empty() {
        return None;
    }
    let cursor = match kind {
        IdleKind::Infantry => &mut ctrl.idle_infantry_cursor,
        IdleKind::Builder => &mut ctrl.idle_builder_cursor,
        IdleKind::Vehicle => &mut ctrl.idle_vehicle_cursor,
    };
    let id = idle[*cursor % idle.len()];
    *cursor = cursor.wrapping_add(1);
    select_only_squad(ctrl, id);
    ctrl.last_idle_tap = Some((kind, now, id));
    None
}

/// Middle of the squads of `ids` that are still in the world.
pub fn squads_centroid(world: &poz2_sim::SimWorld, ids: &HashSet<SquadId>) -> Option<(f32, f32)> {
    let at: Vec<Vec2> = ids.iter().filter_map(|id| world.squads.get(id)).map(|s| Vec2::new(s.x, s.z)).collect();
    if at.is_empty() {
        return None;
    }
    let mid = at.iter().sum::<Vec2>() / at.len() as f32;
    Some((mid.x, mid.y))
}

/// Seconds `Tab` must be held before the Team Status overlay shows while several squads
/// are selected (a quicker tap keeps cycling the sub-selection).
pub const TEAM_OVERLAY_HOLD_SECS: f32 = 0.30;

/// Milestone 41 `Tab` Team Status overlay state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TeamOverlayState {
    /// Pinned open by a tap of `Tab` (no sub-selection to cycle) or the HUD `TEAM` button.
    pub pinned: bool,
    /// Seconds `Tab` has been held this press.
    pub held_secs: f32,
    /// `Tab` was down last frame.
    pub was_down: bool,
    /// The overlay shows this frame.
    pub visible: bool,
}

/// What the Team Status overlay sees this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TeamOverlayFrame {
    pub dt: f32,
    /// `Tab` (the Cycle Sub-Selection chord) is held.
    pub tab_down: bool,
    /// More than one squad is selected, so a `Tab` tap cycles the sub-selection.
    pub sub_selection: bool,
    /// The lobby, a modal or the chat bar owns the keyboard.
    pub blocked: bool,
}

/// Step the `Tab` overlay one frame. Without a sub-selection to cycle, holding `Tab`
/// peeks at once and a quick tap pins the overlay (another tap unpins it). With several
/// squads selected a tap still cycles the sub-selection, and only a hold of
/// [`TEAM_OVERLAY_HOLD_SECS`] peeks. Returns whether the overlay shows.
pub fn team_overlay_step(state: &mut TeamOverlayState, frame: TeamOverlayFrame) -> bool {
    if frame.blocked {
        state.held_secs = 0.0;
        state.was_down = false;
        state.visible = false;
        return false;
    }
    let released = state.was_down && !frame.tab_down;
    if frame.tab_down {
        if !state.was_down {
            state.held_secs = 0.0;
        }
        state.held_secs += frame.dt.max(0.0);
    }
    if released {
        if state.held_secs < TEAM_OVERLAY_HOLD_SECS && !frame.sub_selection {
            state.pinned = !state.pinned;
        }
        state.held_secs = 0.0;
    }
    state.was_down = frame.tab_down;
    let peek = frame.tab_down && (!frame.sub_selection || state.held_secs >= TEAM_OVERLAY_HOLD_SECS);
    state.visible = state.pinned || peek;
    state.visible
}

/// Keeps [`PlayerControlState::team_overlay`] in step with the `Tab` key. Registered by
/// [`crate::gui::M26HudPlugin`].
pub fn update_team_overlay_input(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    keybinds: Option<Res<KeybindConfig>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    ctrl: Option<ResMut<PlayerControlState>>,
    sim: Option<Res<SimResource>>,
) {
    let (Some(keys), Some(mut ctrl)) = (keys, ctrl) else {
        return;
    };
    // BUG-089: a tap of Tab on a lone occupied transport cycles its passengers.
    let transport_cycle = sim
        .as_deref()
        .is_some_and(|s| transport_of_selection(&s.world, s.local_player_id, &ctrl.selected).is_some());
    let building_cycle =
        sim.as_deref().is_some_and(|s| building_tab_next(&s.world, s.local_player_id, &ctrl, true).is_some());
    let tab_down = match keybinds.as_deref() {
        Some(kb) => kb.held(KeyAction::CycleSubSelection, &keys),
        None => keys.pressed(KeyCode::Tab),
    };
    let blocked = lobby.as_deref().is_some_and(|l| l.open)
        || keybinds.as_deref().is_some_and(|k| k.modal_open)
        || chat.as_deref().is_some_and(|c| c.typing);
    let frame = TeamOverlayFrame {
        dt: time.map(|t| t.delta_secs()).unwrap_or(0.0),
        tab_down,
        sub_selection: ctrl.selected.len() > 1 || transport_cycle || building_cycle,
        blocked,
    };
    let mut state = ctrl.team_overlay;
    team_overlay_step(&mut state, frame);
    if ctrl.team_overlay != state {
        ctrl.team_overlay = state;
    }
}

/// The ping keys pressed this frame (Milestone 41 typed pings).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PingKeyPresses {
    /// `KeyAction::PingAttack` (Ctrl+A).
    pub attack: bool,
    /// `KeyAction::PingDefend` (Ctrl+D).
    pub defend: bool,
    /// `KeyAction::PingCapture` (Ctrl+C).
    pub capture: bool,
    /// Ctrl+H: Need Help (typed pings only).
    pub need_help: bool,
    /// Ctrl+X: Danger (typed pings only).
    pub danger: bool,
    /// Alt+Left-click on the battlefield.
    pub alt_click: bool,
}

/// The ping a key press places: `(kind sent to the sim, local chat label)`. An empty
/// label is the classic "Pinged position" line.
///
/// Distinct Tactical Pings Off (the retail default): every ping is
/// [`poz2_sim::TacticalPingKind::Default`]; the hotkeys keep their local labels.
/// On: Ctrl+A Attack, Ctrl+D Defend, Ctrl+H Need Help, Ctrl+X Danger, Ctrl+C the classic
/// ping, and Alt+click the [`PlayerControlState::ping_selector`] kind.
pub fn resolve_ping_press(
    distinct: bool,
    keys: PingKeyPresses,
    selector: poz2_sim::TacticalPingKind,
) -> Option<(poz2_sim::TacticalPingKind, &'static str)> {
    use poz2_sim::TacticalPingKind as K;
    if !distinct {
        return if keys.attack {
            Some((K::Default, "ATTACK"))
        } else if keys.defend {
            Some((K::Default, "DEFEND"))
        } else if keys.capture {
            Some((K::Default, "CAPTURE"))
        } else if keys.alt_click {
            Some((K::Default, ""))
        } else {
            None
        };
    }
    if keys.attack {
        Some((K::Attack, "ATTACK"))
    } else if keys.defend {
        Some((K::Defend, "DEFEND"))
    } else if keys.need_help {
        Some((K::NeedHelp, "NEED HELP"))
    } else if keys.danger {
        Some((K::Danger, "DANGER"))
    } else if keys.capture {
        Some((K::Default, "CAPTURE"))
    } else if keys.alt_click {
        let kind = typed_ping_selector(selector);
        Some((kind, typed_ping_label(kind)))
    } else {
        None
    }
}

/// The selector's kind, with the classic `Default` read as Attack (the first typed ping).
pub fn typed_ping_selector(selector: poz2_sim::TacticalPingKind) -> poz2_sim::TacticalPingKind {
    if selector == poz2_sim::TacticalPingKind::Default {
        poz2_sim::TacticalPingKind::Attack
    } else {
        selector
    }
}

/// Chat label of a typed ping kind.
pub fn typed_ping_label(kind: poz2_sim::TacticalPingKind) -> &'static str {
    match kind {
        poz2_sim::TacticalPingKind::Default => "",
        poz2_sim::TacticalPingKind::Attack => "ATTACK",
        poz2_sim::TacticalPingKind::Defend => "DEFEND",
        poz2_sim::TacticalPingKind::NeedHelp => "NEED HELP",
        poz2_sim::TacticalPingKind::Danger => "DANGER",
    }
}

/// The typed ping `Alt+1..4` selects, if one of them went down this frame.
pub fn ping_selector_hotkey(keys: &ButtonInput<KeyCode>) -> Option<poz2_sim::TacticalPingKind> {
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if !alt {
        return None;
    }
    [
        (KeyCode::Digit1, poz2_sim::TacticalPingKind::Attack),
        (KeyCode::Digit2, poz2_sim::TacticalPingKind::Defend),
        (KeyCode::Digit3, poz2_sim::TacticalPingKind::NeedHelp),
        (KeyCode::Digit4, poz2_sim::TacticalPingKind::Danger),
    ]
    .into_iter()
    .find(|(code, _)| keys.just_pressed(*code))
    .map(|(_, kind)| kind)
}

/// `Ctrl` (either side) with `code` just pressed and no Shift or Alt.
pub fn ctrl_chord_just_pressed(keys: &ButtonInput<KeyCode>, code: KeyCode) -> bool {
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    ctrl && !shift && !alt && keys.just_pressed(code)
}

/// Milestone 39 AI Copilot idle clock: how long the local player has given no input,
/// where the pointer last was, and whether the AFK takeover already went out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AiCopilotIdle {
    /// Seconds of live, unpaused match time since the last input of any kind
    /// ([`afk_input_activity`]).
    pub idle_secs: f32,
    /// BUG-090: where the pointer was at the last counted move. A move counts once the
    /// pointer is more than [`AFK_POINTER_SLOP_PX`] from here (a jittery mouse does not).
    pub last_cursor: Option<Vec2>,
    /// BUG-090: raw mouse motion (px) since the last counted move, for a pointer outside
    /// the window or on the second-monitor tactical map.
    pub motion_px: f32,
    /// BUG-090: [`PLAYER_ORDERS_ISSUED`] when last seen (a new order is activity).
    pub orders_seen: u64,
    /// The AFK takeover was sent and no input has come since (sent once, not per frame,
    /// while a lockstep match carries it to the next tick).
    pub auto_sent: bool,
    /// BUG-090: last frame was live play the clock runs in (for the HUD warning).
    pub live: bool,
    /// BUG-090: last frame's AFK timeout (`None` = Off), for the HUD warning.
    pub timeout_secs: Option<f32>,
}

/// BUG-090: a pointer move shorter than this (px) is jitter, not a player.
pub const AFK_POINTER_SLOP_PX: f32 = 4.0;
/// BUG-090: the HUD counts down the last this many seconds before the AFK takeover.
pub const AFK_WARNING_SECS: f32 = 10.0;

/// BUG-090: every order the local player gave by hand ([`SimResource::issue_player_commands`]).
/// The AFK clock treats a new one as activity, whatever input produced it.
pub static PLAYER_ORDERS_ISSUED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// BUG-090: the raw input one frame saw, for [`afk_input_activity`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AfkInputSample {
    /// The pointer over the game window (`None` outside it).
    pub cursor: Option<Vec2>,
    /// Raw mouse motion this frame (px, summed `MouseMotion` lengths).
    pub motion_px: f32,
    /// Any mouse wheel turn this frame (scroll zoom).
    pub wheel: bool,
    /// Any key down this frame, held keys included (a held arrow key pans the camera).
    pub key_down: bool,
    /// Any mouse button down this frame, held ones included (box drag, middle-drag pan).
    pub button_down: bool,
    /// [`PLAYER_ORDERS_ISSUED`] now.
    pub orders_issued: u64,
}

/// BUG-090: whether this frame's input shows a player at the controls. Pointer moves past
/// [`AFK_POINTER_SLOP_PX`] (on the window, or raw motion off it), any wheel turn, any key
/// or mouse button down (held ones too) and any new order count; `idle` keeps the pointer
/// anchor and the order count between frames.
pub fn afk_input_activity(idle: &mut AiCopilotIdle, sample: &AfkInputSample) -> bool {
    let mut active = sample.wheel || sample.key_down || sample.button_down;
    if sample.orders_issued != idle.orders_seen {
        idle.orders_seen = sample.orders_issued;
        active = true;
    }
    match (sample.cursor, idle.last_cursor) {
        (Some(now), Some(anchor)) if now.distance(anchor) > AFK_POINTER_SLOP_PX => {
            idle.last_cursor = Some(now);
            active = true;
        }
        (Some(now), None) => idle.last_cursor = Some(now),
        _ => {}
    }
    idle.motion_px += sample.motion_px.max(0.0);
    if idle.motion_px > AFK_POINTER_SLOP_PX {
        active = true;
    }
    if active {
        idle.motion_px = 0.0;
        if let Some(now) = sample.cursor {
            idle.last_cursor = Some(now);
        }
    }
    active
}

impl AiCopilotIdle {
    /// BUG-090: seconds left before the AFK takeover, while the HUD should warn (the last
    /// [`AFK_WARNING_SECS`] of live idle play with the option on and the AI not in charge).
    pub fn afk_warning_secs_left(&self, takeover_on: bool) -> Option<f32> {
        let timeout = self.timeout_secs.filter(|t| *t > 0.0)?;
        if !self.live || takeover_on || self.auto_sent {
            return None;
        }
        let left = timeout - self.idle_secs;
        (left > 0.0 && left <= AFK_WARNING_SECS).then_some(left)
    }
}

/// What the AI Copilot clock sees this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AiCopilotFrame {
    pub dt: f32,
    /// Any click, key press or pointer move this frame.
    pub activity: bool,
    /// A running, unpaused match the local player commands (no menu, no replay).
    pub live: bool,
    /// The AI already commands the local player's army.
    pub takeover_on: bool,
    /// `GameOptions::afk_takeover_timeout_secs` (`None` = AFK takeover Off).
    pub afk_timeout_secs: Option<f32>,
    /// `KeyAction::ToggleAiTakeover` went down this frame.
    pub toggle_pressed: bool,
}

/// Step the AI Copilot clock one frame. Returns the `SetAiTakeover` to send, if any:
/// the hotkey flips the takeover; `afk_timeout_secs` of live idle time hands the army to
/// the AI once. Any activity restarts the clock (it never takes control back by itself:
/// a manual order does, [`with_ai_resume`]).
pub fn ai_copilot_step(idle: &mut AiCopilotIdle, frame: AiCopilotFrame) -> Option<SimCommand> {
    idle.live = frame.live;
    idle.timeout_secs = frame.afk_timeout_secs;
    if frame.toggle_pressed {
        idle.idle_secs = 0.0;
        idle.auto_sent = false;
        return Some(SimCommand::SetAiTakeover { enabled: !frame.takeover_on });
    }
    if frame.activity || !frame.live {
        // BUG-090: input restarts the clock, and so does any time that is not live play
        // (lobby, loading, replay, pause, match over, watching AI vs AI): coming back
        // from it never finds the clock already run down.
        idle.idle_secs = 0.0;
        if frame.activity {
            idle.auto_sent = false;
        }
        return None;
    }
    idle.idle_secs += frame.dt.max(0.0);
    let timed_out = frame.afk_timeout_secs.is_some_and(|t| t > 0.0 && idle.idle_secs >= t);
    if timed_out && !frame.takeover_on && !idle.auto_sent {
        idle.auto_sent = true;
        return Some(SimCommand::SetAiTakeover { enabled: true });
    }
    None
}

/// `cmds` as the local player sends them: while the AI Copilot holds the army, a manual
/// gameplay order ([`SimCommand::is_manual_gameplay`]) first takes control back, so the
/// order lands and the AI stops overriding it.
pub fn with_ai_resume(ai_takeover: bool, cmds: &[SimCommand]) -> Vec<SimCommand> {
    let mut out = Vec::with_capacity(cmds.len() + 1);
    if ai_takeover && cmds.iter().any(SimCommand::is_manual_gameplay) {
        out.push(SimCommand::SetAiTakeover { enabled: false });
    }
    out.extend_from_slice(cmds);
    out
}

impl SimResource {
    /// Send orders the local player gave by hand (clicks, hotkeys, the command card):
    /// [`with_ai_resume`] first hands the army back from the AI Copilot.
    pub fn issue_player_commands(&mut self, cmds: &[SimCommand]) {
        if cmds.is_empty() {
            return;
        }
        // BUG-225: a paused match takes no hand orders (command card, hotkeys, roster and
        // minimap included) unless its Match Rules allow orders while paused (M75b).
        if pause_drops_player_orders(self.paused, crate::replay_playback_active()) {
            return;
        }
        // The match has not begun: the opening still counts down.
        if crate::match_opening::orders_are_locked() {
            return;
        }
        PLAYER_ORDERS_ISSUED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let takeover = self.world.is_ai_takeover(self.local_player_id);
        let cmds = with_ai_resume(takeover, cmds);
        self.issue_local_commands(&cmds);
    }
}

/// Radius (m) around an armed friendly demolition charge in which a battlefield left click
/// fires it when no squad is closer (Milestone 35, JD: "hard to press the detonator").
pub const DEMO_CHARGE_PICK_RADIUS_M: f32 = 2.2;

/// The local player's armed (planted, player-triggered, not yet fired) demolition charge
/// nearest `(x, z)` within [`DEMO_CHARGE_PICK_RADIUS_M`], with its squared distance.
pub fn armed_demo_charge_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<(u32, f32)> {
    let r2 = DEMO_CHARGE_PICK_RADIUS_M * DEMO_CHARGE_PICK_RADIUS_M;
    world
        .demo_charges
        .iter()
        .filter(|c| c.owner == pid && c.is_armed())
        .map(|c| (c.id, (c.x - x).powi(2) + (c.z - z).powi(2)))
        .filter(|&(_, d2)| d2 <= r2)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The detonation a battlefield left click sends: an armed friendly charge lies within
/// [`DEMO_CHARGE_PICK_RADIUS_M`] of the clicked ground and no squad pick is closer
/// (`squad_pick_d2`: the squared distance of the best squad hit, if any).
pub fn demo_charge_click_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    squad_pick_d2: Option<f32>,
) -> Option<SimCommand> {
    let (x, z) = ground?;
    let (charge_id, d2) = armed_demo_charge_at(world, pid, x, z)?;
    if squad_pick_d2.is_some_and(|sd2| sd2 <= d2) {
        return None;
    }
    Some(SimCommand::DetonateDemoCharge { charge_id })
}

/// Milestone 39: the local team's targetable enemy demolition charge nearest `(x, z)`
/// within [`DEMO_CHARGE_PICK_RADIUS_M`]: one it sees (never under fog of war) whose retail
/// entity takes manual targeting (Ranger charges do not).
pub fn enemy_demo_charge_at(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, x: f32, z: f32) -> Option<u32> {
    let team = world.players.get(pid as usize)?.team;
    world.targetable_demo_charge_near(team, x, z, DEMO_CHARGE_PICK_RADIUS_M)
}

/// A selected squad that can shoot a demolition charge: the sim's own
/// `order_attack_demo_charge` gate (own, alive, not retreating, an armed weapon in action,
/// not riding in a transport).
pub fn squad_can_shoot_demo_charge(sq: &poz2_sim::Squad, pid: poz2_sim::PlayerId) -> bool {
    sq.owner == pid
        && sq.models > 0
        && !sq.retreating
        && sq.weapon_online()
        && sq.weapon.damage > 0.0
        && sq.boarded_in.is_none()
}

/// Right-click or `A`-click at `(x, z)` on a visible, targetable enemy demolition charge:
/// one `SimCommand::AttackDemoCharge` per selected combat squad (sorted by id). Empty when
/// no such charge is there or no selected squad can shoot.
pub fn attack_demo_charge_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Vec<SimCommand> {
    let Some(charge_id) = enemy_demo_charge_at(world, pid, x, z) else {
        return Vec::new();
    };
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| world.squads.get(id).is_some_and(|s| squad_can_shoot_demo_charge(s, pid)))
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|squad_id| SimCommand::AttackDemoCharge { squad_id, charge_id })
        .collect()
}

/// Arm "Set Rally Point" for the selected production building: every other armed click
/// ability and placement mode drops. Returns whether it armed (a friendly production
/// building is selected and no squad is).
pub fn arm_building_rally(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, ctrl: &mut PlayerControlState) -> bool {
    if building_rally_command(world, pid, ctrl.selected_building, !ctrl.selected.is_empty(), 0.0, 0.0)
        .is_none()
    {
        return false;
    }
    disarm_click_abilities(ctrl);
    clear_placement_preview(ctrl);
    ctrl.mode = PlacementMode::Normal;
    ctrl.arm_building_rally = true;
    true
}

/// Distance from the click to a low barrier that still counts as clicking it.
pub const VAULT_PICK_RADIUS_M: f32 = 1.6;
/// How far past the barrier line the squad lands.
pub const VAULT_LANDING_M: f32 = 1.6;
/// The selected infantry must already stand this close to the barrier to vault it; a
/// squad further away right-clicking the same barrier just moves into its cover.
pub const VAULT_REACH_M: f32 = 8.0;
/// M68 BUG-263b: the sim starts a `VaultCover` hop only from this close to the wall it
/// crosses (`poz2_sim` `VAULT_COVER_REACH_M`, 6 m, less a safety margin). A squad
/// further out walks to [`vault_approach_point`] first and vaults from there.
pub const VAULT_SIM_REACH_M: f32 = 5.6;
/// M68 BUG-263b: how far past a vaultable wall's far face (m) a ground click still
/// counts as clicking the wall: "over there, across the fence" vaults.
pub const VAULT_FAR_CORRIDOR_M: f32 = 1.8;
/// M68 BUG-263b: where a squad out of the sim's reach stops before the wall (m before
/// its near face).
pub const VAULT_APPROACH_M: f32 = 1.2;
/// Margin kept between an order target and the playable map edge.
pub const MAP_EDGE_ORDER_MARGIN_M: f32 = 2.0;
/// Conscript Tripwire Flare and PaK 40 Target Weak Point prices (munitions): the sim's
/// retail values, so the card, the click gate and the charge always agree.
pub use poz2_sim::{TARGET_WEAK_POINT_COST_MUN, TRIPWIRE_FLARE_COST_MUN};
/// Retail sbps stem of the Wehrmacht PaK 40.
pub const PAK40_SBPS: &str = "pak40_75mm_at_gun_squad_mp";
/// Retail sbps stem of the Soviet ZiS-3.
pub const ZIS3_SBPS: &str = "zis_3_76mm_at_gun_squad_mp";
/// Retail sbps stem of the US Forces M1 57mm anti-tank gun.
pub const M1_57MM_SBPS: &str = "m1_57mm_at_gun_squad_mp";
/// Retail sbps stem of the British QF 6-Pounder anti-tank gun.
pub const SIX_POUNDER_SBPS: &str = "brit_6_pounder_at_gun_squad_mp";
/// Retail sbps stem of the OKW Raketenwerfer 43 (keeps its manual Retreat).
pub const RAKETENWERFER_SBPS: &str = "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp";

/// Wheeled, towed anti-tank guns whose crews have no manual Retreat order: ZiS-3,
/// PaK 40, M1 57mm and 6-Pounder (the older `m1942_zis-3` stem is the same gun).
pub const WHEELED_AT_GUN_SBPS: [&str; 5] = [
    ZIS3_SBPS,
    "m1942_zis-3_76mm_at_gun_squad_mp",
    PAK40_SBPS,
    M1_57MM_SBPS,
    SIX_POUNDER_SBPS,
];

/// Lower-case display-name fragments of the same four guns, for squads spawned without
/// a retail sbps stem (skirmish fallbacks, old saves).
const WHEELED_AT_GUN_NAMES: [&str; 5] = ["zis-3", "zis3", "pak 40", "57mm anti-tank", "6-pounder"];

/// `true` for a wheeled anti-tank gun (ZiS-3, PaK 40, M1 57mm, 6-Pounder). The OKW
/// Raketenwerfer 43 is a light, crew-carried launcher and is not one.
pub fn is_wheeled_at_gun(retail_squad: &str, display_name: &str) -> bool {
    if retail_squad == RAKETENWERFER_SBPS || retail_squad.contains("raketenwerfer") {
        return false;
    }
    if WHEELED_AT_GUN_SBPS.contains(&retail_squad) {
        return true;
    }
    let name = display_name.to_ascii_lowercase();
    !name.contains("raketenwerfer") && WHEELED_AT_GUN_NAMES.iter().any(|n| name.contains(n))
}

/// Whether the player may order this squad back with the manual Retreat button or `[T]`:
/// every infantry squad and team weapon except the wheeled anti-tank guns.
pub fn manual_retreat_allowed(squad: &poz2_sim::Squad) -> bool {
    can_retreat(squad.role) && !is_wheeled_at_gun(&squad.retail_squad, &squad.display_name)
}

/// A right click on low cover that vaults the squad to the far side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VaultTarget {
    pub barrier_x: f32,
    pub barrier_z: f32,
    pub land_x: f32,
    pub land_z: f32,
}

/// `true` when `(x, z)` lies on the playable battlefield (walk-on troops start outside it):
/// inside the frame painted on the map, which is seldom centred on it.
pub fn inside_playable(world: &poz2_sim::SimWorld, x: f32, z: f32) -> bool {
    world.is_inside_playable(x, z)
}

/// A squad the player may select and order: not a walk-on call-in still entering the
/// battlefield ([`poz2_sim::SimWorld::is_entering_battlefield`], which the sim also uses
/// to refuse its orders).
/// Where Spacebar ("Jump to Last Event") takes the camera: the newer of the newest
/// local-team battlefield event and the newest under-attack alert, each `(tick, x, z)`.
/// An alert wins a tie: it names the squad in trouble.
pub fn last_event_jump_target(
    event: Option<(u64, f32, f32)>,
    alert: Option<(u64, f32, f32)>,
) -> Option<(f32, f32)> {
    match (event, alert) {
        (Some(e), Some(a)) if e.0 > a.0 => Some((e.1, e.2)),
        (_, Some(a)) => Some((a.1, a.2)),
        (Some(e), None) => Some((e.1, e.2)),
        (None, None) => None,
    }
}

/// Whether `sq` may enter a house: foot infantry and the MG and mortar teams. Vehicles and
/// towed guns (AT guns, howitzers) cannot.
pub fn squad_can_garrison(sq: &poz2_sim::Squad) -> bool {
    sq.models > 0 && !sq.role.is_vehicle() && sq.role != SquadRole::AtGun
}

/// The intact friendly or neutral garrisonable house under `(x, z)` a selected squad could
/// enter (the retail `modal_load` cursor). Enemy-held and collapsed houses and those without
/// a place for any of them do not count, nor does a selection without a squad that can
/// garrison.
pub fn garrison_hover_target(
    world: &poz2_sim::SimWorld,
    local_pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<u32> {
    // The walls the click goes by ([`house_to_enter`]), so the pointer never promises more.
    let house = house_at(world, x, z).filter(|b| b.footprint_contains(x, z, HOUSE_ENTER_MARGIN_M))?;
    if house.destroyed || house.hp <= 0.0 || house.num_squad_slots == 0 {
        return None;
    }
    // An enemy-held house is an attack, not a load.
    let any_can = selected.iter().filter_map(|id| world.squads.get(id)).any(|s| {
        s.owner == local_pid
            && squad_can_garrison(s)
            && s.garrisoned_in.is_none()
            && world.house_has_room_for(house, s)
    });
    any_can.then_some(house.id)
}

pub fn squad_selectable(world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad) -> bool {
    !world.is_entering_battlefield(sq)
}

/// BUG-089: whether a click or drag box on the battlefield may pick `sq`. A squad riding
/// in a transport sits on the vehicle, so a click there would often take the passenger
/// instead of the half-track (JD: "hard to select the HT vs the squad inside"). Only the
/// transport is picked on the map; its passengers are reached through the transport
/// panel's slot buttons or `Tab` ([`transport_tab_next`]).
pub fn squad_world_pickable(world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad) -> bool {
    squad_selectable(world, sq) && sq.boarded_in.is_none()
}

/// BUG-089: the transport a lone selection belongs to (itself, or the vehicle the
/// selected passenger rides) and its passengers, for `Tab` and the transport panel.
/// `None` unless exactly one of `pid`'s squads is selected and it is an occupied
/// transport or rides in one of `pid`'s transports.
pub fn transport_of_selection(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Option<(SquadId, Vec<SquadId>)> {
    if selected.len() != 1 {
        return None;
    }
    let id = *selected.iter().next()?;
    let sq = world.squads.get(&id).filter(|s| s.owner == pid)?;
    let transport = sq.boarded_in.unwrap_or(id);
    let t = world.squads.get(&transport).filter(|t| t.owner == pid && t.models > 0)?;
    let passengers = world.transport_passengers(t.id);
    (!passengers.is_empty()).then_some((t.id, passengers))
}

/// BUG-089: `Tab` with a lone transport (or one of its passengers) selected steps
/// transport -> first passenger -> next passenger -> transport. `None` when the selection
/// is not that (the plain multi-selection cycle applies).
pub fn transport_tab_next(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Option<SquadId> {
    let (transport, passengers) = transport_of_selection(world, pid, selected)?;
    let cur = *selected.iter().next()?;
    let mut ring = Vec::with_capacity(passengers.len() + 1);
    ring.push(transport);
    ring.extend(passengers);
    let at = ring.iter().position(|&id| id == cur)?;
    Some(ring[(at + 1) % ring.len()])
}

/// BUG-089: select `id` alone (a transport slot button or `Tab`), keeping the command
/// card on the squad card.
pub fn select_only_squad(ctrl: &mut PlayerControlState, id: SquadId) {
    ctrl.selected.clear();
    ctrl.selected.insert(id);
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.build_submenu = BuildSubmenu::None;
    ctrl.mode = PlacementMode::Normal;
    ctrl.human_playing_team0 = true;
}

/// Shift and a click on a squad's card or portrait: it joins the selection, or leaves it.
pub(crate) fn toggle_squad(ctrl: &mut PlayerControlState, id: SquadId) {
    if !ctrl.selected.remove(&id) {
        ctrl.selected.insert(id);
        crate::control_groups::clear_structures(ctrl);
    }
    if ctrl.subselection_focus == Some(id) {
        ctrl.subselection_focus = None;
    }
    // Neither an order armed for the old selection nor its build menu is one of the new.
    ctrl.mode = PlacementMode::Normal;
    ctrl.build_submenu = BuildSubmenu::None;
    ctrl.human_playing_team0 = true;
}

/// Tab with a building selected: the next one that trains or calls in units, or the one before,
/// round and round, in the order of the tabs over the card (`F1` to `F5`). `None` where there is
/// no other.
pub(crate) fn building_tab_next(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    forwards: bool,
) -> Option<crate::control_groups::GroupedStructure> {
    use crate::control_groups::GroupedStructure::{Building, Defense};
    if !ctrl.selected.is_empty() {
        return None;
    }
    let faction = world.players.get(usize::from(pid))?.faction;
    let tab = |kind: BuildingKind| (0..5).position(|index| crate::gui::base_tab_building(faction, index) == Some(kind));
    let own = world.buildings.iter().filter(|b| b.owner == pid && b.is_complete() && building_selectable(b));
    let mut ring: Vec<_> = own.filter_map(|b| Some(((tab(b.kind)?, b.id), Building(b.id)))).collect();
    ring.sort_unstable_by_key(|(place, _)| *place);
    let ring: Vec<_> = ring.into_iter().map(|(_, one)| one).chain(forward_bases(world, pid).map(Defense)).collect();
    let now = ctrl.selected_building.map(Building).or(ctrl.selected_defense.map(Defense))?;
    let at = ring.iter().position(|one| *one == now)?;
    let step = if forwards { 1 } else { ring.len() - 1 };
    Some(ring[(at + step) % ring.len()]).filter(|next| *next != now)
}

/// #35: a selected squad whose last men went over to crew a gun or a vehicle, or to fill up
/// another squad, hands the selection on to it, and the unit card shows that instead of nothing.
/// `went` is `(who went, where to)`, oldest first.
fn follow_recrews(
    world: &poz2_sim::SimWorld,
    player: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    went: impl IntoIterator<Item = (SquadId, SquadId)>,
) {
    for (donor, crew) in went {
        // Still there: it was not used up after all (a replay went back).
        if world.squads.contains_key(&donor)
            || world.squads.get(&crew).is_some_and(|crew| crew.owner != player)
            || !ctrl.selected.remove(&donor)
        {
            continue;
        }
        ctrl.selected.insert(crew);
        if ctrl.subselection_focus == Some(donor) {
            ctrl.subselection_focus = Some(crew);
        }
    }
}

/// #33: a line let go on the no-entry sign, past the edge of the map, is called off. What it was
/// drawn for stays armed.
fn call_off_drawn_line(ctrl: &mut PlayerControlState) {
    clear_placement_preview(ctrl);
    (ctrl.kit_drag_start, ctrl.kit_drag_end) = (None, None);
}

/// Milestone 26: an overlay button (minimap rim buttons, the overhead Demo Charge
/// "Detonate!" decorator) under the pointer owns this frame's clicks. Systems that run
/// after the command card and before [`handle_player_rts_input`] call this, so the press
/// never also starts a drag-select, selects a squad or issues an order.
pub fn claim_ui_pointer(ctrl: &mut PlayerControlState, hovered: bool) {
    if hovered {
        ctrl.ui_pointer_busy = true;
    }
}

/// BUG-166 (JD: "shouldn't be able to click off map to order troops there"): the order
/// target for a battlefield click at `(x, z)`. A click outside the playable map orders
/// nothing (`None`, and the pointer shows retail `cant_move`); a click on the map is pulled
/// [`MAP_EDGE_ORDER_MARGIN_M`] inside its edge like every other order target.
pub fn order_target_on_map(world: &poz2_sim::SimWorld, x: f32, z: f32) -> Option<(f32, f32)> {
    (x.is_finite() && z.is_finite() && inside_playable(world, x, z))
        .then(|| clamp_order_target(world, x, z))
}

/// The ground an order, an ability or a building is aimed at: `None` off the playable map,
/// where nothing is drawn under the cursor.
pub(crate) fn aim_ground(world: &poz2_sim::SimWorld, ctrl: &PlayerControlState) -> Option<Vec3> {
    ctrl.hover_world.filter(|at| !ctrl.pointer_off_map && inside_playable(world, at.x, at.z))
}

/// Where the move preview (formation circles, cover dots, facing arrow, firing wedge) stands
/// and the facing dragged so far; `None` while the pointer is off the playable map, during a
/// right-drag too.
pub(crate) fn move_preview_at(world: &poz2_sim::SimWorld, ctrl: &PlayerControlState) -> Option<(Vec3, Option<f32>)> {
    let Some((anchor, end)) = ctrl.rmb_drag else {
        return aim_ground(world, ctrl).map(|at| (at, None));
    };
    let on_map = !ctrl.pointer_off_map && inside_playable(world, anchor.x, anchor.z);
    let drag = Vec2::new(end.x - anchor.x, end.z - anchor.z);
    on_map.then(|| (anchor, (drag.length() >= 2.5).then(|| drag.x.atan2(drag.y))))
}

/// Pull an order target inside the playable map, [`MAP_EDGE_ORDER_MARGIN_M`] from its edge
/// (the sim's own `SimWorld::clamp_to_playable`, so the order ping and waypoint line end
/// exactly where the squad will stop).
pub fn clamp_order_target(world: &poz2_sim::SimWorld, x: f32, z: f32) -> (f32, f32) {
    let (x, z) = world.clamp_to_playable(x, z);
    // Non-finite input (a ray that missed) still lands on the map.
    let on_map = |v: f32| if v.is_finite() { v } else { 0.0 };
    world.playable_bounds().inset(MAP_EDGE_ORDER_MARGIN_M).clamp(on_map(x), on_map(z))
}

/// Can this squad vault: living, standing infantry (not a team weapon), not retreating,
/// not inside a building or a transport.
fn squad_can_vault(sq: &poz2_sim::Squad) -> bool {
    sq.models > 0
        && sq.role.is_infantry()
        && !sq.role.is_team_weapon()
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
}

fn is_light_cover_cell(world: &poz2_sim::SimWorld, x: f32, z: f32) -> bool {
    world
        .map()
        .cover
        .cover_at_world(x, z, world.playable_width, world.playable_height)
        == 1
}

/// The vault over the low barrier at `(x, z)` for squads gathered at `from`:
/// `(barrier, landing)` as a [`VaultTarget`].
///
/// A finished sandbag segment within [`VAULT_PICK_RADIUS_M`] lands
/// [`VAULT_LANDING_M`] past its wall line, on the side away from `from`. Otherwise a
/// light-cover map object (low fence or wall) counts only when it is a thin strip:
/// open ground must follow within 3.2 m beyond the click, so a click inside a wide
/// patch of light cover stays a normal move into cover. Heavy cover (hedgerows) and
/// buildings never vault.
#[cfg(test)]
pub fn vault_barrier_at(
    world: &poz2_sim::SimWorld,
    x: f32,
    z: f32,
    from: (f32, f32),
) -> Option<VaultTarget> {
    vault_barrier_kind_at(world, x, z, from).map(|(t, _)| t)
}

/// [`vault_barrier_at`], and whether the barrier is a finished sandbag wall (the sim's
/// own [`SimCommand::VaultBarrier`] vaults those, Milestone 55).
fn vault_barrier_kind_at(
    world: &poz2_sim::SimWorld,
    x: f32,
    z: f32,
    from: (f32, f32),
) -> Option<(VaultTarget, bool)> {
    let mut best: Option<(f32, f32, f32, f32)> = None;
    for d in &world.field_defenses {
        if d.kind != FieldDefenseKind::Sandbags || d.destroyed || d.build_progress < 0.999 {
            continue;
        }
        // The sim's own wall axis, so the vault picks the same diagonal the cover test and
        // the mesh use.
        let (ax, az) = poz2_sim::defense_axis(d.yaw);
        let half = world.sandbag_half_len(d.id);
        let along = ((x - d.x) * ax + (z - d.z) * az).clamp(-half, half);
        let (px, pz) = (d.x + ax * along, d.z + az * along);
        let d2 = xz_dist_sq(px, pz, x, z);
        if d2 <= VAULT_PICK_RADIUS_M * VAULT_PICK_RADIUS_M && best.is_none_or(|b| d2 < b.3) {
            best = Some((px, pz, d.yaw, d2));
        }
    }
    let (to_x, to_z) = (x - from.0, z - from.1);
    if let Some((bx, bz, yaw, _)) = best {
        // Wall normal, pointed away from the squads.
        let (mut nx, mut nz) = poz2_sim::defense_normal(yaw);
        if nx * (bx - from.0) + nz * (bz - from.1) < 0.0 {
            nx = -nx;
            nz = -nz;
        }
        return Some((
            VaultTarget {
                barrier_x: bx,
                barrier_z: bz,
                land_x: bx + nx * VAULT_LANDING_M,
                land_z: bz + nz * VAULT_LANDING_M,
            },
            true,
        ));
    }
    // M68 BUG-263b: any retail vaultable map wall (`vaultable_ext`: fences, low stone
    // walls, map sandbags), clicked on it or in the corridor just past it.
    if let Some(t) = vault_foot_wall_at(world, x, z, from) {
        return Some((t, false));
    }
    let len = (to_x * to_x + to_z * to_z).sqrt();
    if len < 0.5 || !inside_playable(world, x, z) || !is_light_cover_cell(world, x, z) {
        return None;
    }
    let on_building = world
        .world_buildings
        .iter()
        .any(|b| !b.destroyed && xz_dist_sq(b.x, b.z, x, z) <= b.radius * b.radius);
    if on_building {
        return None;
    }
    let (ux, uz) = (to_x / len, to_z / len);
    let mut t = 0.4;
    while t <= 3.2 + 1.0e-3 {
        let (px, pz) = (x + ux * t, z + uz * t);
        if !is_light_cover_cell(world, px, pz) {
            let reach = t + VAULT_LANDING_M * 0.5;
            return Some((
                VaultTarget {
                    barrier_x: x,
                    barrier_z: z,
                    land_x: x + ux * reach,
                    land_z: z + uz * reach,
                },
                false,
            ));
        }
        t += 0.4;
    }
    None
}

/// M68 BUG-263b: the retail vaultable map wall (`poz2_sim` `FootWall::vaultable`) a
/// ground click at `(x, z)` means, for squads gathered at `from`: on the wall (with
/// [`VAULT_PICK_MARGIN_M`]), or up to [`VAULT_FAR_CORRIDOR_M`] past its far face. A click
/// just in front of it on the squads' own side stays a move into its cover.
fn vault_foot_wall_at(world: &poz2_sim::SimWorld, x: f32, z: f32, from: (f32, f32)) -> Option<VaultTarget> {
    if !inside_playable(world, x, z) {
        return None;
    }
    let mut best: Option<(f32, VaultTarget)> = None;
    for wall in world.nav_grid().foot_walls().iter().filter(|w| w.vaultable) {
        let (along, across) = wall.local(x, z);
        if along.abs() > wall.half_len + VAULT_PICK_MARGIN_M {
            continue;
        }
        let (_, side) = wall.local(from.0, from.1);
        if side.abs() < 1.0e-3 {
            continue;
        }
        // `across` measured away from the squads: positive is the far side.
        let beyond = -across * side.signum();
        let reach = wall.half_depth + if beyond > 0.0 { VAULT_FAR_CORRIDOR_M } else { VAULT_PICK_MARGIN_M };
        if beyond.abs() > reach || best.as_ref().is_some_and(|(b, _)| beyond.abs() >= *b) {
            continue;
        }
        let a = along.clamp(-wall.half_len, wall.half_len);
        let (bx, bz) = wall.world(a, 0.0);
        let (lx, lz) = wall.world(a, -side.signum() * (wall.half_depth + VAULT_LANDING_M));
        best = Some((beyond.abs(), VaultTarget { barrier_x: bx, barrier_z: bz, land_x: lx, land_z: lz }));
    }
    best.map(|(_, t)| t)
}

/// M68 BUG-263b: where a squad too far from the wall for the sim's `VaultCover` stops
/// first: [`VAULT_APPROACH_M`] short of the barrier point on the line back from the
/// landing, on the squad's own side.
pub fn vault_approach_point(target: &VaultTarget) -> (f32, f32) {
    let (dx, dz) = (target.land_x - target.barrier_x, target.land_z - target.barrier_z);
    let len = (dx * dx + dz * dz).sqrt().max(1.0e-3);
    let back = VAULT_APPROACH_M + (len - VAULT_LANDING_M).max(0.0);
    (target.barrier_x - dx / len * back, target.barrier_z - dz / len * back)
}

/// The vault a right click at `(x, z)` would order for `selected`, and the squads that
/// go. `None` when no selected infantry stands within [`VAULT_REACH_M`] of a barrier.
///
/// Milestone 55 (BUG-105): with the player's Auto-Vault Off (the default) a click on a
/// finished sandbag wall sends the sim's explicit [`SimCommand::VaultBarrier`] (walk up to
/// the wall and hop it), since a plain move now walks round the wall end. Low map fences,
/// and sandbags with Auto-Vault On, keep `SimCommand::VaultCover` to the landing point.
pub fn vault_order_for_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(VaultTarget, Vec<SimCommand>)> {
    vault_order_with(world, pid, selected, x, z, |from| vault_barrier_kind_at(world, x, z, from))
}

/// The vault order for the barrier near `(x, z)` that `pick` finds for squads gathered
/// at `from`, shared by the ground and the ray pick.
fn vault_order_with(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
    pick: impl FnOnce((f32, f32)) -> Option<(VaultTarget, bool)>,
) -> Option<(VaultTarget, Vec<SimCommand>)> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid
                    && squad_can_vault(s)
                    && xz_dist_sq(s.x, s.z, x, z)
                        <= (VAULT_REACH_M + VAULT_PICK_RADIUS_M).powi(2)
            })
        })
        .collect();
    if ids.is_empty() {
        return None;
    }
    ids.sort_unstable();
    let n = ids.len() as f32;
    let from = ids.iter().fold((0.0, 0.0), |(ax, az), id| {
        let s = &world.squads[id];
        (ax + s.x / n, az + s.z / n)
    });
    let (mut target, sandbag) = pick(from)?;
    if xz_dist_sq(from.0, from.1, target.barrier_x, target.barrier_z) > VAULT_REACH_M * VAULT_REACH_M {
        return None;
    }
    let (lx, lz) = clamp_order_target(world, target.land_x, target.land_z);
    target.land_x = lx;
    target.land_z = lz;
    if sandbag && !world.auto_vault(pid) {
        let cmd = SimCommand::VaultBarrier {
            squad_ids: ids,
            x: target.barrier_x,
            z: target.barrier_z,
        };
        return Some((target, vec![cmd]));
    }
    // M68 BUG-263b: the sim hops only a squad already within its 6 m reach of the
    // wall; one further out walks up to it and the vault waits in its order queue, so
    // the click never vanishes.
    let (ax, az) = {
        let (ax, az) = vault_approach_point(&target);
        clamp_order_target(world, ax, az)
    };
    let mut cmds = Vec::with_capacity(ids.len());
    for squad_id in ids {
        let vault = SimCommand::VaultCover {
            squad_id,
            x: lx,
            z: lz,
        };
        let s = &world.squads[&squad_id];
        if xz_dist_sq(s.x, s.z, target.barrier_x, target.barrier_z) <= VAULT_SIM_REACH_M * VAULT_SIM_REACH_M {
            cmds.push(vault);
        } else {
            cmds.push(SimCommand::Move { squad_id, x: ax, z: az, facing: None });
            cmds.push(SimCommand::Queued(Box::new(vault)));
        }
    }
    Some((target, cmds))
}

/// BUG-230: height (m) of the top rail of a vaultable fence or sandbag wall above the
/// ground. Retail infantry fences and sandbag walls top out about here.
pub const VAULT_RAIL_HEIGHT_M: f32 = 1.35;
/// BUG-230: extra pick reach (m) around a vaultable barrier's real footprint, along
/// and across it, so a click that grazes a post or the rail still lands.
pub const VAULT_PICK_MARGIN_M: f32 = 0.6;
/// BUG-230: extra pick height (m) above [`VAULT_RAIL_HEIGHT_M`], so a click on the very
/// tip of a post or the top row of bags registers.
pub const VAULT_PICK_TOP_MARGIN_M: f32 = 0.5;
/// BUG-230: how far (m) the pick box reaches below the ground, for clicks on the foot.
const VAULT_PICK_FOOT_M: f32 = 0.3;
/// BUG-230: thickest map light-cover strip (half depth, m) that counts as a vaultable
/// fence or low wall; a wider light-cover patch stays a move into cover.
const VAULT_MAP_FENCE_MAX_HALF_DEPTH_M: f32 = 1.0;

/// A vaultable barrier as a 3D pick box: an oriented rectangle on the ground lifted from
/// just under the ground to above its top rail (BUG-230).
#[derive(Debug, Clone, Copy)]
struct VaultPickBox {
    x: f32,
    z: f32,
    /// Unit tangent along the barrier and unit normal across it.
    t: (f32, f32),
    n: (f32, f32),
    /// The barrier's real half length and half depth (the pick adds the margin).
    half_len: f32,
    half_depth: f32,
    /// `Some(id)` for a player-built sandbag wall, `None` for a map fence.
    sandbag: Option<u32>,
}

/// Entry parameter of the ray `origin + dir * t` into the slab `lo..=hi` of one axis,
/// narrowing `(t0, t1)`. `None` when the interval empties.
fn ray_slab(o: f32, d: f32, lo: f32, hi: f32, (t0, t1): (f32, f32)) -> Option<(f32, f32)> {
    if d.abs() < 1.0e-8 {
        return (lo..=hi).contains(&o).then_some((t0, t1));
    }
    let (a, b) = ((lo - o) / d, (hi - o) / d);
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let (t0, t1) = (t0.max(a), t1.min(b));
    (t0 <= t1).then_some((t0, t1))
}

/// Where the cursor ray first enters `b`'s full-height pick box: `t` along the ray.
fn vault_pick_box_entry(world: &poz2_sim::SimWorld, b: &VaultPickBox, origin: Vec3, dir: Vec3) -> Option<f32> {
    let (ox, oz) = (origin.x - b.x, origin.z - b.z);
    // Ray in the barrier's frame: along the rail, across it, then up.
    let (oa, da) = (ox * b.t.0 + oz * b.t.1, dir.x * b.t.0 + dir.z * b.t.1);
    let (on, dn) = (ox * b.n.0 + oz * b.n.1, dir.x * b.n.0 + dir.z * b.n.1);
    let half_len = b.half_len + VAULT_PICK_MARGIN_M;
    let half_depth = b.half_depth + VAULT_PICK_MARGIN_M;
    let span = ray_slab(oa, da, -half_len, half_len, (0.0, f32::INFINITY))?;
    let span = ray_slab(on, dn, -half_depth, half_depth, span)?;
    // Ground under both ends and the middle, so a fence on a slope keeps its full height.
    let ground = [-b.half_len, 0.0, b.half_len].map(|a| world.surface_at(b.x + b.t.0 * a, b.z + b.t.1 * a));
    let lo = ground.iter().copied().fold(f32::INFINITY, f32::min) - VAULT_PICK_FOOT_M;
    let hi = ground.iter().copied().fold(f32::NEG_INFINITY, f32::max) + VAULT_RAIL_HEIGHT_M + VAULT_PICK_TOP_MARGIN_M;
    ray_slab(origin.y, dir.y, lo, hi, span).map(|(t0, _)| t0)
}

/// Every vaultable barrier's pick box: finished, intact player sandbag walls and thin
/// light-cover map fences and low walls (the same props [`vault_barrier_kind_at`] vaults).
fn vault_pick_boxes(world: &poz2_sim::SimWorld) -> Vec<VaultPickBox> {
    let mut boxes: Vec<VaultPickBox> = world
        .field_defenses
        .iter()
        .filter(|d| d.kind == FieldDefenseKind::Sandbags && !d.destroyed && d.build_progress >= 0.999)
        .map(|d| VaultPickBox {
            x: d.x,
            z: d.z,
            t: poz2_sim::defense_axis(d.yaw),
            n: poz2_sim::defense_normal(d.yaw),
            half_len: world.sandbag_half_len(d.id),
            half_depth: world.sandbag_half_depth(d.id),
            sandbag: Some(d.id),
        })
        .collect();
    // M68 BUG-263b: every retail vaultable map wall the sim hops (`vaultable_ext`),
    // heavy stone walls and map sandbags included, not only thin light-cover strips.
    boxes.extend(world.nav_grid().foot_walls().iter().filter(|w| w.vaultable && w.half_len > 0.0).map(|w| {
        VaultPickBox {
            x: w.x,
            z: w.z,
            t: (w.tangent_x, w.tangent_z),
            n: (-w.tangent_z, w.tangent_x),
            half_len: w.half_len,
            half_depth: w.half_depth,
            sandbag: None,
        }
    }));
    boxes.extend(
        world
            .map()
            .cover
            .objects
            .iter()
            .filter(|o| {
                // The sim's own light-cover vault test wants a destructible strip.
                o.level == 1
                    && o.destructible
                    && !o.blocks_infantry
                    && o.half_depth <= VAULT_MAP_FENCE_MAX_HALF_DEPTH_M
                    && o.half_len > 0.0
            })
            .map(|o| VaultPickBox {
                x: o.x,
                z: o.z,
                t: (o.tangent_x, o.tangent_z),
                n: (o.normal_x, o.normal_z),
                half_len: o.half_len,
                half_depth: o.half_depth,
                sandbag: None,
            }),
    );
    boxes
}

/// BUG-230: the vaultable barrier the cursor ray points at, anywhere on it from its foot
/// to the tip of its top rail, as `(pick box, point on its centre line)`. The nearest box
/// along the ray wins, so the fence in front is picked, not one hidden behind it.
fn vault_barrier_on_ray(world: &poz2_sim::SimWorld, origin: Vec3, dir: Vec3) -> Option<(VaultPickBox, f32, f32)> {
    if dir.y >= -1.0e-4 {
        return None;
    }
    let mut best: Option<(f32, VaultPickBox)> = None;
    for b in vault_pick_boxes(world) {
        if let Some(t) = vault_pick_box_entry(world, &b, origin, dir)
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, b));
        }
    }
    let (t, b) = best?;
    let p = origin + dir * t;
    let along = ((p.x - b.x) * b.t.0 + (p.z - b.z) * b.t.1).clamp(-b.half_len, b.half_len);
    Some((b, b.x + b.t.0 * along, b.z + b.t.1 * along))
}

/// The vault over the barrier the cursor ray hits (BUG-230), for squads gathered at
/// `from`: `(target, is a sandbag wall)`. A map fence lands [`VAULT_LANDING_M`] past
/// its far face; a sandbag wall goes through [`vault_barrier_kind_at`], so it lands
/// exactly where a click on its line would.
fn vault_barrier_kind_on_ray(
    world: &poz2_sim::SimWorld,
    origin: Vec3,
    dir: Vec3,
    from: (f32, f32),
) -> Option<(VaultTarget, bool)> {
    let (b, bx, bz) = vault_barrier_on_ray(world, origin, dir)?;
    if b.sandbag.is_some() {
        return vault_barrier_kind_at(world, bx, bz, from);
    }
    if !inside_playable(world, bx, bz) {
        return None;
    }
    let on_building = world
        .world_buildings
        .iter()
        .any(|w| !w.destroyed && xz_dist_sq(w.x, w.z, bx, bz) <= w.radius * w.radius);
    if on_building {
        return None;
    }
    let (mut nx, mut nz) = b.n;
    if nx * (bx - from.0) + nz * (bz - from.1) < 0.0 {
        nx = -nx;
        nz = -nz;
    }
    let reach = b.half_depth + VAULT_LANDING_M;
    Some((
        VaultTarget {
            barrier_x: bx,
            barrier_z: bz,
            land_x: bx + nx * reach,
            land_z: bz + nz * reach,
        },
        false,
    ))
}

/// [`vault_order_for_click`] with the cursor ray (BUG-230): when the ray hits a fence or
/// sandbag wall anywhere on its full-height pick box (foot, body or top rail) that
/// barrier is vaulted, even though the ground under the pointer lies metres behind it.
/// Without a ray hit the ground point `(x, z)` decides, as before.
pub fn vault_order_for_ray_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
    ray: Option<(Vec3, Vec3)>,
) -> Option<(VaultTarget, Vec<SimCommand>)> {
    if let Some((origin, dir)) = ray
        && let Some((_, bx, bz)) = vault_barrier_on_ray(world, origin, dir)
        && let Some(order) = vault_order_with(world, pid, selected, bx, bz, |from| {
            vault_barrier_kind_on_ray(world, origin, dir, from)
        })
    {
        return Some(order);
    }
    vault_order_for_click(world, pid, selected, x, z)
}

/// Abandoned vehicle near `(x, z)` (either side's) that a selected squad may climb into
/// (`SimWorld::can_recrew_vehicle`): the recrew hint follows it, and a right click there
/// sends `RecrewVehicle` ([`recrew_order_for_click`]).
pub fn abandoned_vehicle_recrew_hover(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32)> {
    let team = world.players.get(pid as usize)?.team;
    world
        .squads
        .values()
        .filter(|v| v.models > 0 && v.role.is_vehicle() && v.abandoned_vehicle)
        .filter(|v| world.is_squad_visible_to_team(v.id, team))
        .map(|v| (v.id, v.x, v.z, xz_dist_sq(v.x, v.z, x, z)))
        .filter(|&(_, _, _, d2)| d2 <= RECREW_CLICK_RADIUS_M * RECREW_CLICK_RADIUS_M)
        .filter(|&(vid, _, _, _)| selected.iter().any(|&c| world.can_recrew_vehicle(pid, c, vid)))
        .min_by(|a, b| a.3.total_cmp(&b.3).then(a.0.cmp(&b.0)))
        .map(|(_, vx, vz, _)| (vx, vz))
}

/// `A`-click near an abandoned enemy vehicle: every selected squad that can fire attacks
/// it (`AttackSquad`) so it is destroyed instead of left for the enemy to recrew. Returns
/// the vehicle position for the order ping; `None` when no abandoned enemy vehicle is there.
pub fn attack_abandoned_vehicle_order(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let team = world.players.get(pid as usize)?.team;
    let (target_id, tx, tz, _) = world
        .squads
        .values()
        .filter(|v| v.role.is_vehicle() && v.abandoned_vehicle && enemy_seen_by(world, team, v))
        .map(|v| (v.id, v.x, v.z, xz_dist_sq(v.x, v.z, x, z)))
        .filter(|&(_, _, _, d2)| d2 <= RECREW_CLICK_RADIUS_M * RECREW_CLICK_RADIUS_M)
        .min_by(|a, b| a.3.total_cmp(&b.3).then(a.0.cmp(&b.0)))?;
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| world.squads.get(id).is_some_and(|s| s.owner == pid && s.models > 0))
        .collect();
    ids.sort_unstable();
    let cmds: Vec<SimCommand> = ids
        .into_iter()
        .map(|squad_id| SimCommand::AttackSquad { squad_id, target_id })
        .collect();
    (!cmds.is_empty()).then_some((tx, tz, cmds))
}

/// Decrewed team weapon (or abandoned friendly vehicle a selected crew may climb into)
/// near `(x, z)` that a selected infantry squad could crew.
pub fn recrew_hover_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32)> {
    if let Some(v) = abandoned_vehicle_recrew_hover(world, pid, selected, x, z) {
        return Some(v);
    }
    // Milestone 47d: a dropped LMG or other slot weapon a selected squad can take shows
    // the same retail pickup cursor.
    if let Some(item) = slot_item_hover_target(world, pid, selected, x, z) {
        return Some(item);
    }
    let crew = selected.iter().any(|id| {
        world.squads.get(id).is_some_and(|s| {
            s.owner == pid && s.models > 0 && s.role.is_infantry() && !s.role.is_team_weapon()
        })
    });
    if !crew {
        return None;
    }
    world
        .dropped_weapons
        .iter()
        .map(|d| (d.x, d.z, xz_dist_sq(d.x, d.z, x, z)))
        .filter(|&(_, _, d2)| d2 <= DROPPED_WEAPON_CLICK_RADIUS_M * DROPPED_WEAPON_CLICK_RADIUS_M)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(dx, dz, _)| (dx, dz))
}

/// Metres outside a house's footprint that a right click still counts as on it for a
/// garrisoned gun's facing order (the sim's `m47_click_on_own_house` margin).
pub const GARRISON_FACE_CLICK_GAP_M: f32 = 1.5;

/// Milestone 47d: a right click or right-drag that starts on (or right next to) the house
/// the selected garrisoned HMGs / AT guns hold re-faces them inside it
/// (`SimCommand::FaceGarrison`) instead of walking them out. The facing is the drag's
/// direction, or for a plain click the side of the house clicked (house centre toward the
/// click). Returns `(house x, house z, yaw, orders)`; `None` unless every selected squad
/// is such a gun in that house.
pub fn garrison_face_orders(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    anchor: (f32, f32),
    drag_end: (f32, f32),
) -> Option<(f32, f32, f32, Vec<SimCommand>)> {
    let mut ids: Vec<SquadId> = selected.iter().copied().collect();
    ids.sort_unstable();
    let mut house: Option<&poz2_sim::WorldBuilding> = None;
    for id in &ids {
        let sq = world.squads.get(id)?;
        if sq.owner != pid || sq.models == 0 || !matches!(sq.role, SquadRole::MachineGun | SquadRole::AtGun) {
            return None;
        }
        let bid = sq.garrisoned_in?;
        let b = world.world_buildings.iter().find(|b| b.id == bid && !b.destroyed)?;
        if house.is_some_and(|h| h.id != b.id) {
            return None;
        }
        house = Some(b);
    }
    let b = house?;
    if poz2_sim::abilities::satchel_charges::footprint_gap(b, anchor.0, anchor.1) > GARRISON_FACE_CLICK_GAP_M {
        return None;
    }
    let (dx, dz) = (drag_end.0 - anchor.0, drag_end.1 - anchor.1);
    let yaw = if dx * dx + dz * dz >= 2.5 * 2.5 {
        dx.atan2(dz)
    } else {
        let (cx, cz) = (anchor.0 - b.x, anchor.1 - b.z);
        if cx * cx + cz * cz < 0.01 {
            return None;
        }
        cx.atan2(cz)
    };
    let orders = ids
        .into_iter()
        .map(|squad_id| SimCommand::FaceGarrison { squad_id, yaw })
        .collect();
    Some((b.x, b.z, yaw, orders))
}

/// Radius around a decrewed team weapon that a right click crews it.
pub const DROPPED_WEAPON_CLICK_RADIUS_M: f32 = 3.8;

/// Owned Soviet Conscript squads in `selected` that may plant a Tripwire Flare (Vet 1),
/// lowest id first.
pub fn tripwire_flare_squads(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid
                    && s.models > 0
                    && !s.retreating
                    && s.vet_level >= 1
                    && poz2_sim::is_conscript_squad(s.origin_faction, s.role, &s.display_name)
            })
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// Owned PaK 40 squads in `selected` that may fire Target Weak Point (Vet 1), lowest first.
pub fn target_weak_point_squads(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid && s.models > 0 && s.vet_level >= 1 && s.retail_squad == PAK40_SBPS
            })
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// Enemy vehicle of `pid` nearest `(x, z)` within [`ENEMY_VEHICLE_HIT_RADIUS`].
pub fn enemy_vehicle_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<SquadId> {
    let team = world.players.get(pid as usize)?.team;
    world
        .squads
        .values()
        .filter(|s| s.role.is_vehicle() && enemy_seen_by(world, team, s))
        .map(|s| (s.id, xz_dist_sq(s.x, s.z, x, z)))
        .filter(|&(_, d2)| d2 <= ENEMY_VEHICLE_HIT_RADIUS * ENEMY_VEHICLE_HIT_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(id, _)| id)
}

/// The Tripwire Flare a ground click at `(x, z)` plants, for the first eligible Conscript
/// squad, when the player can pay for it.
pub fn tripwire_flare_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<SimCommand> {
    let mun = world.players.get(pid as usize)?.resources.munitions;
    if mun < TRIPWIRE_FLARE_COST_MUN {
        return None;
    }
    let squad_id = *tripwire_flare_squads(world, pid, selected).first()?;
    let (x, z) = clamp_order_target(world, x, z);
    Some(SimCommand::PlantTripwireFlare { squad_id, x, z })
}

/// The Target Weak Point a click at `(x, z)` fires: needs an enemy vehicle under the
/// cursor, a Vet 1 PaK 40 in the selection and 30 munitions.
pub fn target_weak_point_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<SimCommand> {
    let mun = world.players.get(pid as usize)?.resources.munitions;
    if mun < TARGET_WEAK_POINT_COST_MUN {
        return None;
    }
    let target_id = enemy_vehicle_at(world, pid, x, z)?;
    let squad_id = *target_weak_point_squads(world, pid, selected).first()?;
    Some(SimCommand::TargetWeakPoint { squad_id, target_id })
}

/// A standing building, or a destroyed HQ: its ruin stays selectable so the player can
/// read the repair note and send engineers to rebuild it.
pub fn building_selectable(b: &poz2_sim::PlacedBuilding) -> bool {
    b.hp > 0.0 || b.kind == BuildingKind::Hq
}

/// Engineers never place a new HQ; a destroyed HQ is repaired in place instead.
pub fn engineer_may_place(kind: BuildingKind) -> bool {
    kind != BuildingKind::Hq
}

/// The repair order for a right click on a friendly HQ that is damaged or destroyed
/// (`hp <= 0`): every selected engineer walks over and rebuilds it to full HP.
pub fn hq_repair_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let team = world.players.get(pid as usize)?.team;
    let hq = world.buildings.iter().find(|b| {
        b.kind == BuildingKind::Hq
            && b.team == team
            && (b.hp <= 0.0 || b.hp < b.max_hp || !b.is_complete())
            && xz_dist_sq(b.x, b.z, x, z) <= BUILDING_HIT_RADIUS * BUILDING_HIT_RADIUS
    })?;
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid && s.role == SquadRole::Pioneer && s.models > 0 && !s.retreating
            })
        })
        .collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return None;
    }
    let cmds = ids
        .into_iter()
        .map(|squad_id| SimCommand::ConstructBuilding {
            squad_id,
            building_id: hq.id,
        })
        .collect();
    Some((hq.x, hq.z, cmds))
}

/// Seconds a refused off-map click keeps its red status line on screen.
pub const TARGET_BLOCK_FLASH_SECS: f32 = 2.5;

/// Why `(x, z)` refuses the off-map ability `mode` aims (`SimWorld::*_target_block`), or
/// `None` when the point is fine or `mode` aims no off-map ability.
pub fn offmap_target_block(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    mode: PlacementMode,
    x: f32,
    z: f32,
) -> Option<DoctrineTargetBlock> {
    match mode {
        PlacementMode::CommanderAbility(ability) => {
            world.commander_ability_target_block(pid, ability, x, z)
        }
        // A smoke bombing run flies over the fog and reveals as it goes: only an HQ base
        // sector refuses it.
        PlacementMode::RetailCommanderAbility(slot) if is_smoke_run_slot(world, pid, slot) => world
            .retail_ability_target_block(pid, slot, x, z)
            .filter(|b| *b != DoctrineTargetBlock::FogOfWar),
        PlacementMode::RetailCommanderAbility(slot) => {
            world.retail_ability_target_block(pid, slot, x, z)
        }
        _ => None,
    }
}

/// Whether retail commander slot `slot` of `pid` is a directional smoke bombing run
/// (`stuka_smoke_bomb`, `stuka_smoke_bomb_okw`): aimed by click-and-drag.
pub fn is_smoke_run_slot(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, slot: u8) -> bool {
    world
        .active_retail_commander(pid)
        .and_then(|c| c.doctrine().get(slot as usize).copied())
        .is_some_and(|row| row.is_smoke_plane_run())
}

/// A drag shorter than this is a plain click: the sim flies the plane in from the
/// player's side across the point.
pub const SMOKE_RUN_DRAG_MIN_M: f32 = 1.5;

/// The aimed line of a smoke run dragged from `start` to `end`, as the sim flies it
/// (`SimWorld::launch_smoke_run`): clamped to `poz2_sim::SMOKE_RUN_MAX_LENGTH_M` from
/// `start`. `None` for a plain click (shorter than [`SMOKE_RUN_DRAG_MIN_M`]), whose line
/// the sim picks itself.
pub fn smoke_run_flight_line(
    start: (f32, f32),
    end: (f32, f32),
) -> Option<((f32, f32), (f32, f32))> {
    let (dx, dz) = (end.0 - start.0, end.1 - start.1);
    let len = (dx * dx + dz * dz).sqrt();
    if len < SMOKE_RUN_DRAG_MIN_M {
        return None;
    }
    let k = (poz2_sim::SMOKE_RUN_MAX_LENGTH_M / len).min(1.0);
    Some((start, (start.0 + dx * k, start.1 + dz * k)))
}

/// The order a smoke run aimed from `start` to `end` sends. A plain click sends the
/// point twice and the sim chooses the heading.
pub fn smoke_run_command(slot: u8, start: (f32, f32), end: (f32, f32)) -> SimCommand {
    let end = if smoke_run_flight_line(start, end).is_some() {
        end
    } else {
        start
    };
    SimCommand::UseDirectionalCommanderAbility {
        slot,
        start_x: start.0,
        start_z: start.1,
        end_x: end.0,
        end_z: end.1,
    }
}

// ---------------------------------------------------------------------------------------
// Milestone 55 (BUG-096): directional air strikes
// ---------------------------------------------------------------------------------------

/// A drag shorter than this (m) is a plain click: the aircraft comes in on the default
/// heading.
pub const AIR_STRIKE_DRAG_MIN_M: f32 = 2.0;

/// Flight heading (`atan2(dx, dz)`, the squad facing convention) of a drag from `target`
/// to `end`, or `None` for a plain click.
pub fn air_strike_drag_heading(target: (f32, f32), end: Option<(f32, f32)>) -> Option<f32> {
    let end = end?;
    let (dx, dz) = (end.0 - target.0, end.1 - target.1);
    (dx * dx + dz * dz >= AIR_STRIKE_DRAG_MIN_M * AIR_STRIKE_DRAG_MIN_M).then(|| dx.atan2(dz))
}

/// The heading a plain click flies, as the sim gives one (`m55_try_directional_strike`): in
/// from the caster's HQ across the target, toward the enemy.
pub fn default_air_strike_heading(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, target: (f32, f32)) -> f32 {
    let (hx, hz) = world.players.get(pid as usize).map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
    let (dx, dz) = (target.0 - hx, target.1 - hz);
    if dx * dx + dz * dz < 1.0 { 0.0 } else { dx.atan2(dz) }
}

/// The heading a directional strike aimed at `target` (dragged to `end`) flies.
pub fn air_strike_heading(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    target: (f32, f32),
    end: Option<(f32, f32)>,
) -> f32 {
    air_strike_drag_heading(target, end).unwrap_or_else(|| default_air_strike_heading(world, pid, target))
}

/// What one frame of aiming a directional air strike does.
#[derive(Debug, Clone, PartialEq)]
pub enum AirStrikeAimOutcome {
    Pending,
    /// The target refuses the strike (fog, a base sector): stay armed.
    Blocked(DoctrineTargetBlock),
    /// Send this `SimCommand::CallOffMapDirectional` and disarm.
    Fire(SimCommand),
}

/// One frame of aiming directional air strike slot `slot`: press sets the target, the
/// held drag the heading, release fires along it.
#[allow(clippy::too_many_arguments)]
pub fn air_strike_aim_step(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    slot: u8,
    left_pressed: bool,
    left_held: bool,
    left_released: bool,
    cursor: Option<(f32, f32)>,
) -> AirStrikeAimOutcome {
    if left_pressed {
        if let Some(c) = cursor {
            ctrl.air_strike_drag_start = Some(c);
            ctrl.air_strike_drag_end = Some(c);
        }
    } else if left_held && ctrl.air_strike_drag_start.is_some()
        && let Some(c) = cursor {
            ctrl.air_strike_drag_end = Some(c);
        }
    if !left_released {
        return AirStrikeAimOutcome::Pending;
    }
    let released_at = ctrl.air_strike_drag_end.take();
    let Some(target) = ctrl.air_strike_drag_start.take() else {
        return AirStrikeAimOutcome::Pending;
    };
    if let Some(block) = offmap_target_block(world, pid, PlacementMode::RetailCommanderAbility(slot), target.0, target.1) {
        return AirStrikeAimOutcome::Blocked(block);
    }
    let heading_rad = air_strike_heading(world, pid, target, cursor.or(released_at));
    AirStrikeAimOutcome::Fire(SimCommand::CallOffMapDirectional {
        slot,
        x: target.0,
        z: target.1,
        heading_rad,
    })
}

// ---------------------------------------------------------------------------------------
// Issue #87: recon sweeps, aimed as an arrow
// ---------------------------------------------------------------------------------------

/// One frame of laying an arrow on the ground: drag it from tail to nose, or click the tail
/// and then the nose, as in retail. `tail`, `nose` and `tail_set` are the state between
/// frames; the finished arrow comes back once, `(tail, nose)`.
fn arrow_aim_step(
    (tail, nose, tail_set): (&mut Option<(f32, f32)>, &mut Option<(f32, f32)>, &mut bool),
    (left_pressed, left_held, left_released): (bool, bool, bool),
    cursor: Option<(f32, f32)>,
) -> Option<((f32, f32), (f32, f32))> {
    *tail_set &= tail.is_some();
    if let Some(c) = cursor {
        if left_pressed && !*tail_set {
            *tail = Some(c);
        }
        if tail.is_some() && (left_pressed || left_held || left_released || *tail_set) {
            *nose = Some(c);
        }
    }
    if !left_released {
        return None;
    }
    let from = (*tail)?;
    let to = nose.unwrap_or(from);
    if !*tail_set && air_strike_drag_heading(from, Some(to)).is_none() {
        *tail_set = true;
        return None;
    }
    (*tail, *nose, *tail_set) = (None, None, false);
    Some((from, to))
}

/// The bearing of a recon arrow, for the preview and the order: along the arrow, or the way
/// the sim flies a call without one.
pub fn recon_heading(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    tail: (f32, f32),
    nose: Option<(f32, f32)>,
) -> f32 {
    air_strike_drag_heading(tail, nose).unwrap_or_else(|| world.recon_call_path(pid, tail, None).heading)
}

/// One frame of aiming the recon sweep in commander slot `slot`.
pub fn recon_aim_step(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    slot: u8,
    buttons: (bool, bool, bool),
    cursor: Option<(f32, f32)>,
) -> AirStrikeAimOutcome {
    let was_set = ctrl.recon_tail_set;
    let state = (&mut ctrl.air_strike_drag_start, &mut ctrl.air_strike_drag_end, &mut ctrl.recon_tail_set);
    let laid = arrow_aim_step(state, buttons, cursor);
    // A tail where the plane may not be called is refused at once, not after the second click.
    let new_tail = ctrl.air_strike_drag_start.filter(|_| ctrl.recon_tail_set && !was_set);
    if let Some(tail) = laid.map(|(tail, _)| tail).or(new_tail)
        && let Some(block) = offmap_target_block(world, pid, PlacementMode::RetailCommanderAbility(slot), tail.0, tail.1)
    {
        (ctrl.air_strike_drag_start, ctrl.air_strike_drag_end, ctrl.recon_tail_set) = (None, None, false);
        return AirStrikeAimOutcome::Blocked(block);
    }
    let Some((tail, nose)) = laid else {
        return AirStrikeAimOutcome::Pending;
    };
    AirStrikeAimOutcome::Fire(SimCommand::CallOffMapDirectional {
        slot,
        x: tail.0,
        z: tail.1,
        heading_rad: recon_heading(world, pid, tail, Some(nose)),
    })
}

// ---------------------------------------------------------------------------------------
// Milestone 55 (BUG-106): Attack-Move on a field defense
// ---------------------------------------------------------------------------------------

/// How near (m) an Attack-Move click must fall to a sandbag wall's line to target it.
pub const FIELD_DEFENSE_ATTACK_PICK_M: f32 = 1.8;

/// The field defense an Attack-Move click at `(x, z)` targets: a standing neutral
/// buildable (sandbags, wire, tank traps, slit trench) or an enemy defense that `pid`'s team
/// sees (`SimWorld::field_defense_attackable_by`), the nearest first: `(id, x, z)`.
pub fn attackable_field_defense_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<(u32, f32, f32)> {
    let team = world.players.get(pid as usize)?.team;
    let mut best: Option<(f32, u32, f32, f32)> = None;
    for d in &world.field_defenses {
        if d.destroyed || !world.field_defense_attackable_by(team, d.id) {
            continue;
        }
        let (d2, reach) = if d.kind == FieldDefenseKind::Sandbags {
            // The wall's own line, so a click anywhere along a long wall picks it.
            let (ax, az) = poz2_sim::defense_axis(d.yaw);
            let half = world.sandbag_half_len(d.id);
            let along = ((x - d.x) * ax + (z - d.z) * az).clamp(-half, half);
            (xz_dist_sq(d.x + ax * along, d.z + az * along, x, z), FIELD_DEFENSE_ATTACK_PICK_M)
        } else {
            (xz_dist_sq(d.x, d.z, x, z), defense_pick_radius(d.kind))
        };
        if d2 <= reach * reach && best.is_none_or(|b| d2 < b.0) {
            best = Some((d2, d.id, d.x, d.z));
        }
    }
    best.map(|(_, id, dx, dz)| (id, dx, dz))
}

/// Selected squads of `pid` that can shoot a field defense: alive, armed, not retreating
/// and not riding in a transport. Sorted.
fn field_defense_attackers(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid && s.models > 0 && !s.retreating && s.weapon.damage > 0.0 && s.boarded_in.is_none()
            })
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// The `SimCommand::AttackFieldDefense` an Attack-Move click at `(x, z)` sends, with the
/// defense's position for the order ping. A plain right click never calls this, so a
/// sandbag wall clicked for cover is never shot.
pub fn attack_field_defense_order(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32, SimCommand)> {
    let (defense_id, dx, dz) = attackable_field_defense_at(world, pid, x, z)?;
    let squad_ids = field_defense_attackers(world, pid, selected);
    if squad_ids.is_empty() {
        return None;
    }
    Some((dx, dz, SimCommand::AttackFieldDefense { squad_ids, defense_id }))
}

/// Whether the Attack-Move pointer at `(x, z)` shows the red attack cursor over a field
/// defense (the same cue as a decrewed AT gun).
pub fn attack_field_defense_hover(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> bool {
    attack_field_defense_order(world, pid, selected, x, z).is_some()
}

// ---------------------------------------------------------------------------------------
// M75b (BUG-411): slit trenches and fighting positions take a squad on right click
// ---------------------------------------------------------------------------------------

/// Half the length (m) of a slit trench a click along it picks (the dug recess runs about
/// 8 m), and how far either side of its line the click may land.
pub const SLIT_TRENCH_PICK_HALF_LEN_M: f32 = 4.0;
pub const SLIT_TRENCH_PICK_SIDE_M: f32 = 2.5;

/// Whether `sq` of `pid` may sit in a garrisonable position: the sim's own rule
/// (`SimWorld::order_garrison_fighting_position`): live, not retreating or riding, infantry,
/// and for a slit trench (`hold_heavy_machine_gun`) a machine-gun team too.
pub fn fighting_position_taker(sq: &poz2_sim::Squad, pid: poz2_sim::PlayerId, trench: bool) -> bool {
    sq.owner == pid
        && sq.models > 0
        && !sq.retreating
        && sq.boarded_in.is_none()
        && sq.role.is_infantry()
        && (!sq.role.is_team_weapon() || (trench && sq.role == SquadRole::MachineGun))
}

/// M75b (BUG-411): the finished friendly slit trench or fighting position under `(x, z)`
/// (`SimWorld::is_garrisonable_position`) that a selected squad can sit in, and is empty
/// or already held by a selected squad: `(defense id, x, z)`.
pub fn fighting_position_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(u32, f32, f32)> {
    let team = world.players.get(pid as usize)?.team;
    let mut best: Option<(f32, u32, f32, f32)> = None;
    for d in &world.field_defenses {
        if d.destroyed || d.team != team || d.build_progress < 0.999 || !world.is_garrisonable_position(d.id) {
            continue;
        }
        let trench = d.kind == FieldDefenseKind::SlitTrench;
        let (d2, reach) = if trench {
            // Anywhere along the dug trench, not only at its middle.
            let (ax, az) = poz2_sim::defense_axis(d.yaw);
            let along = ((x - d.x) * ax + (z - d.z) * az).clamp(-SLIT_TRENCH_PICK_HALF_LEN_M, SLIT_TRENCH_PICK_HALF_LEN_M);
            (xz_dist_sq(d.x + ax * along, d.z + az * along, x, z), SLIT_TRENCH_PICK_SIDE_M)
        } else {
            (xz_dist_sq(d.x, d.z, x, z), defense_pick_radius(d.kind))
        };
        if d2 > reach * reach || best.is_some_and(|b| d2 >= b.0) {
            continue;
        }
        let held_by_other = world
            .fighting_position_occupant(d.id)
            .is_some_and(|occ| !selected.contains(&occ) && world.squads.get(&occ).is_some_and(|s| s.models > 0));
        let any_taker = selected
            .iter()
            .filter_map(|id| world.squads.get(id))
            .any(|s| fighting_position_taker(s, pid, trench));
        if !held_by_other && any_taker {
            best = Some((d2, d.id, d.x, d.z));
        }
    }
    best.map(|(_, id, dx, dz)| (id, dx, dz))
}

/// M75b (BUG-411): a right click on a finished friendly slit trench or fighting position:
/// the squad already in it (else the first selected squad that may sit in it) takes it
/// (`SimCommand::GarrisonFightingPosition`). Returns `(x, z, command)`; the rest of the
/// selection walks up beside it.
pub fn fighting_position_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    sel_ids: &[SquadId],
    x: f32,
    z: f32,
) -> Option<(f32, f32, SimCommand)> {
    let selected: HashSet<SquadId> = sel_ids.iter().copied().collect();
    let (defense_id, dx, dz) = fighting_position_at(world, pid, &selected, x, z)?;
    let trench = poz2_sim::garrison::fighting_positions::is_slit_trench(world, defense_id);
    let occupant = world.fighting_position_occupant(defense_id).filter(|o| selected.contains(o));
    let squad_id = occupant.or_else(|| {
        sel_ids
            .iter()
            .copied()
            .find(|id| world.squads.get(id).is_some_and(|s| fighting_position_taker(s, pid, trench)))
    })?;
    Some((dx, dz, SimCommand::GarrisonFightingPosition { squad_id, defense_id }))
}

// ---------------------------------------------------------------------------------------
// Milestone 55 (BUG-108): minimum-range dead zones
// ---------------------------------------------------------------------------------------

/// Seconds the "Inside minimum range" cue stays after a refused click.
pub const MIN_RANGE_FLASH_SECS: f32 = 1.6;
/// The HUD cue of an aim inside the minimum range.
pub const MIN_RANGE_TEXT: &str = "Inside minimum range";

/// One firing unit's barrage reach while its barrage or rifle grenade is aimed: the inner
/// dead-zone ring (`min`) and the outer ring (`max`) around `from`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarrageAimBounds {
    pub squad_id: SquadId,
    pub from: (f32, f32),
    pub min: f32,
    pub max: f32,
}

impl BarrageAimBounds {
    /// Whether `(x, z)` lies in the dead zone.
    pub fn inside_min(&self, x: f32, z: f32) -> bool {
        self.min > 0.0 && xz_dist_sq(self.from.0, self.from.1, x, z) < self.min * self.min
    }
}

/// Retail `range/min` (m) of the rifle grenade squad `sq` of `pid` throws, as the sim's
/// `ThrowGrenade` refuses it: the Rear Echelon M17 (Urban Assault Kits) 20, the Grenadier
/// and Jaeger Command Kar 98k 15; 0 for a hand grenade.
pub fn rifle_grenade_min_range_for(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    sq: &poz2_sim::Squad,
) -> f32 {
    use poz2_sim::combat::minimum_range::{
        legacy_rifle_grenade_min_range, REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE,
    };
    if sq.commander_upgrades.contains(&poz2_sim::CommanderSquadUpgrade::RearEchelonRifleGrenade) {
        return REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE;
    }
    if poz2_sim::is_jaeger_command_squad(sq) {
        return poz2_sim::RIFLE_GRENADE_MIN_RANGE;
    }
    let Some(faction) = world.players.get(pid as usize).map(|p| p.faction) else {
        return 0.0;
    };
    match poz2_sim::squad_grenade(faction, sq.role) {
        Some(g) if g.payload == poz2_sim::GrenadePayload::RifleGrenade => legacy_rifle_grenade_min_range(g.name),
        _ => 0.0,
    }
}

/// Whether kit ability `stem` of `squad_id` aimed at `at` falls inside its retail minimum
/// range, as the sim refuses it (`m55_refuse_kit_ability`: ground-aimed barrages, airbursts
/// and rifle grenades; never off-map calls).
pub fn kit_aim_inside_min_range(world: &poz2_sim::SimWorld, squad_id: SquadId, stem: &str, at: (f32, f32)) -> bool {
    kit_min_range_bounds(world, squad_id, stem).is_some_and(|b| b.inside_min(at.0, at.1))
}

fn kit_min_range_bounds(world: &poz2_sim::SimWorld, squad_id: SquadId, stem: &str) -> Option<BarrageAimBounds> {
    use poz2_sim::AbilityTargetMode as M;
    let sq = world.squads.get(&squad_id)?;
    let spec = world.squad_kit(sq).and_then(|k| k.ability(stem));
    let rifle = poz2_sim::combat::minimum_range::rifle_grenade_min_range(stem).is_some();
    let barrage = spec.is_some_and(|a| {
        matches!(a.target_mode, M::GroundPoint | M::DirectionalLine | M::BuildingOrGround)
            && (a.archetype.is_barrage() || a.archetype == poz2_sim::AbilityArchetype::Airburst)
    });
    if !(rifle || barrage) {
        return None;
    }
    let (min, max) = world.unit_barrage_range_bounds(squad_id, Some(stem))?;
    Some(BarrageAimBounds { squad_id, from: (sq.x, sq.z), min, max })
}

/// The barrage reach of every unit whose barrage or rifle grenade the player is aiming
/// now: an armed kit barrage, the creeping barrage's rocket launchers, a barrage or attack
/// ground (`PlacementMode::AttackGround`, borrowed by the command card's Barrage), or a
/// rifle grenade. Empty when nothing with a reach is aimed.
pub fn barrage_aim_bounds(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
) -> Vec<BarrageAimBounds> {
    if let Some((squad_id, stem, ..)) = ctrl.arm_kit_ability.as_ref() {
        return kit_min_range_bounds(world, *squad_id, stem).into_iter().collect();
    }
    let mut ids: Vec<SquadId> = ctrl.selected.iter().copied().collect();
    ids.sort_unstable();
    let squad = |id: &SquadId| world.squads.get(id).filter(|s| s.owner == pid && s.models > 0);
    match ctrl.mode {
        PlacementMode::CreepingBarrage | PlacementMode::AttackGround => ids
            .iter()
            .filter_map(|id| {
                let sq = squad(id)?;
                if ctrl.mode == PlacementMode::CreepingBarrage && sq.role != SquadRole::RocketArtillery {
                    return None;
                }
                let (min, max) = world.unit_barrage_range_bounds(*id, None)?;
                Some(BarrageAimBounds { squad_id: *id, from: (sq.x, sq.z), min, max })
            })
            .collect(),
        PlacementMode::Grenade => throwing_squad(world, ctrl, ctrl.mode)
            .filter(|s| s.owner == pid)
            .and_then(|sq| {
                let min = rifle_grenade_min_range_for(world, pid, sq);
                (min > 0.0).then_some(BarrageAimBounds {
                    squad_id: sq.id,
                    from: (sq.x, sq.z),
                    min,
                    max: poz2_sim::RIFLE_GRENADE_RANGE,
                })
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether the cursor at `(x, z)` is inside the minimum range of every unit aiming now
/// (the reticle turns red and the click is refused).
pub fn cursor_inside_min_range(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    x: f32,
    z: f32,
) -> bool {
    let bounds = barrage_aim_bounds(world, pid, ctrl);
    let aim = if ctrl.arm_kit_ability.as_ref().is_some_and(|(.., mode, _, _)| *mode == poz2_sim::AbilityTargetMode::DirectionalLine) {
        ctrl.kit_drag_start.unwrap_or((x, z))
    } else if ctrl.mode == PlacementMode::CreepingBarrage {
        ctrl.creeping_drag_start.unwrap_or((x, z))
    } else {
        (x, z)
    };
    !bounds.is_empty() && bounds.iter().all(|b| b.inside_min(aim.0, aim.1))
}

/// Ground radius (m) around a base building's centre that a click selects it by.
pub const BUILDING_CLICK_GROUND_RADIUS_M: f32 = 9.0;

/// The pick volume of a base building around its centre: `(half width, height)` in
/// metres. Retail base models stand well beyond their obstacle disc.
pub fn building_pick_volume(kind: BuildingKind) -> (f32, f32) {
    let half = (poz2_sim::building_obstacle_radius(kind) * 1.6).max(6.0);
    let height = match kind {
        BuildingKind::Hq | BuildingKind::MotorPool | BuildingKind::TankDepot => 11.0,
        BuildingKind::BaseBunker => 4.0,
        _ => 9.0,
    };
    (half, height)
}

/// How far beside the walls of a building whose footprint is known a click still picks it (m).
const FOOTPRINT_CLICK_MARGIN_M: f32 = 1.2;

/// The pick box of building `b` in its own frame: its footprint if that is known, else a square
/// round its middle, and its height.
fn pick_box(world: &poz2_sim::SimWorld, b: &poz2_sim::PlacedBuilding) -> (Vec2, Vec2, f32) {
    let (half, height) = building_pick_volume(b.kind);
    let around = (Vec2::splat(-half), Vec2::splat(half));
    let (lo, hi) = crate::long_footprint(world, b).unwrap_or(around);
    (lo, hi, crate::footprint_height(world, b).unwrap_or(height))
}

/// Where along the click ray it enters and leaves building `b`'s pick volume (a box turned
/// with the building, standing where the building is drawn: [`crate::building_draw_pose`]), if
/// the ray meets it.
fn ray_building_t(
    origin: Vec3,
    dir: Vec3,
    world: &poz2_sim::SimWorld,
    b: &poz2_sim::PlacedBuilding,
) -> Option<(f32, f32)> {
    ray_box_t(origin, dir, world, b, pick_box(world, b))
}

/// [`ray_building_t`] for a box of one's own: low corner, high corner, height.
fn ray_box_t(
    origin: Vec3,
    dir: Vec3,
    world: &poz2_sim::SimWorld,
    b: &poz2_sim::PlacedBuilding,
    (lo, hi, height): (Vec2, Vec2, f32),
) -> Option<(f32, f32)> {
    let (bx, bz, byaw) = crate::building_draw_pose(world, b);
    let rot = Quat::from_rotation_y(-byaw);
    let o = rot * (origin - Vec3::new(bx, world.surface_at(bx, bz), bz));
    let d = rot * dir;
    let (min, max) = (Vec3::new(lo.x, -0.5, lo.y), Vec3::new(hi.x, height, hi.y));
    let mut t0 = 0.0f32;
    let mut t1 = f32::INFINITY;
    for axis in 0..3 {
        let (oa, da) = (o[axis], d[axis]);
        if da.abs() < 1.0e-6 {
            if oa < min[axis] || oa > max[axis] {
                return None;
            }
            continue;
        }
        let (mut a, mut c) = ((min[axis] - oa) / da, (max[axis] - oa) / da);
        if a > c {
            std::mem::swap(&mut a, &mut c);
        }
        t0 = t0.max(a);
        t1 = t1.min(c);
        if t0 > t1 {
            return None;
        }
    }
    Some((t0, t1))
}

/// The local player's base building a left click picks: the nearest whose 3D pick
/// volume the click ray meets, else the nearest within [`BUILDING_CLICK_GROUND_RADIUS_M`]
/// of the ground point.
pub fn building_click_pick(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<BuildingId> {
    pick_building_where(world, &world.buildings, ground, ray, |b| b.owner == pid && building_selectable(b))
}

/// Select base building `bid` alone: squads, defenses and inspected objects drop out, so
/// a right click on the ground sets its rally point.
pub fn select_building(ctrl: &mut PlayerControlState, bid: BuildingId) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = Some(bid);
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.build_submenu = BuildSubmenu::None;
    ctrl.human_playing_team0 = true;
}

/// The rally order a battlefield right click sends: a living friendly production building
/// is selected and no squad is (`SimCommand::SetBuildingRallyPoint`; the sim clamps the
/// point inside the map and refuses a base bunker).
pub fn building_rally_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_building: Option<BuildingId>,
    squads_selected: bool,
    x: f32,
    z: f32,
) -> Option<SimCommand> {
    if squads_selected {
        return None;
    }
    let building_id = selected_building?;
    world.buildings.iter().find(|b| {
        b.id == building_id && b.owner == pid && b.hp > 0.0 && b.kind != BuildingKind::BaseBunker
    })?;
    Some(SimCommand::SetBuildingRallyPoint { building_id, x, z })
}

/// Send a building rally order with its feedback: the order ping where the flag lands and
/// the crisp map-ping chime.
fn issue_building_rally(
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    sfx: &mut MessageWriter<GameSfx>,
    cmd: SimCommand,
) {
    ctrl.human_playing_team0 = true;
    if let Some((x, z)) = building_rally_target(&cmd) {
        ctrl.order_ping = Some((x, z, 1.0, true));
    }
    sim.issue_player_commands(&[cmd]);
    sfx.write(GameSfx::MapPing);
}

/// Where a building rally order puts the flag.
pub fn building_rally_target(cmd: &SimCommand) -> Option<(f32, f32)> {
    match *cmd {
        SimCommand::SetBuildingRally { x, z, .. } | SimCommand::SetBuildingRallyPoint { x, z, .. } => {
            Some((x, z))
        }
        _ => None,
    }
}

#[derive(Component)]
pub struct SelectionBoxUi;

#[derive(Component)]
pub struct HudSelectionText;

/// Ray-march against the real `.sgb` heightfield to find the exact 3D ground point under the mouse cursor.
pub fn cursor_world_pos(
    window: &Window,
    camera: &Camera,
    cam_tf: &GlobalTransform,
    sim: &SimResource,
) -> Option<Vec3> {
    let cursor = window.cursor_position()?;
    let ray = camera.viewport_to_world(cam_tf, cursor).ok()?;
    let origin = ray.origin;
    let dir = *ray.direction;
    if dir.y >= -0.01 {
        return None;
    }

    let mut prev_t = 0.0f32;
    let mut prev_above = origin.y - sim.world.surface_at(origin.x, origin.z);
    for step in 1..400 {
        let t = step as f32 * 2.0;
        let p = origin + dir * t;
        let above = p.y - sim.world.surface_at(p.x, p.z);
        if above <= 0.0 && prev_above >= 0.0 {
            let mut lo = prev_t;
            let mut hi = t;
            for _ in 0..10 {
                let mid = 0.5 * (lo + hi);
                let mp = origin + dir * mid;
                if mp.y - sim.world.surface_at(mp.x, mp.z) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return Some(origin + dir * (0.5 * (lo + hi)));
        }
        prev_t = t;
        prev_above = above;
    }
    None
}

/// Sandbags, barbed wire, and tank traps are dragged out as a line of segments.
/// Mines, bunkers, mortar pits, and PaK 43s are a single placed piece.
pub fn is_spline_defense(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire | FieldDefenseKind::TankTrap
    )
}

/// Where a fuel or munitions cache ordered at `(x, z)` by `pid` stands: the centre of the
/// nearest friendly, supplied strategic point without a cache (`SimWorld::cache_site`), or
/// why there is none.
///
/// Caches go on standard strategic points only: a click between a fuel (or munitions, or
/// victory) point and a strategic point snaps to the strategic one, and a click near
/// only a resource or victory point is refused (`CacheSiteBlock::ResourcePoint` /
/// `VictoryPoint`).
pub fn cache_placement(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Result<(f32, f32), poz2_sim::CacheSiteBlock> {
    let team = world
        .players
        .get(pid as usize)
        .map(|p| p.team)
        .ok_or(poz2_sim::CacheSiteBlock::NoPoint)?;
    let snap2 = poz2_sim::RESOURCE_CACHE_SNAP_M * poz2_sim::RESOURCE_CACHE_SNAP_M;
    let strategic = world
        .points
        .iter()
        .filter(|p| p.kind == poz2_sim::PointKind::Strategic)
        .filter(|p| xz_dist_sq(p.x, p.z, x, z) <= snap2)
        .min_by(|a, b| xz_dist_sq(a.x, a.z, x, z).total_cmp(&xz_dist_sq(b.x, b.z, x, z)));
    let (qx, qz) = strategic.map_or((x, z), |p| (p.x, p.z));
    let i = world.cache_site(team, qx, qz)?;
    let pt = &world.points[i];
    if pt.kind != poz2_sim::PointKind::Strategic {
        return Err(match pt.kind {
            poz2_sim::PointKind::Victory => poz2_sim::CacheSiteBlock::VictoryPoint,
            _ => poz2_sim::CacheSiteBlock::ResourcePoint,
        });
    }
    Ok((pt.x, pt.z))
}

/// Heading of an S-mine field anchored at `anchor`: its squares run along
/// `poz2_sim::defense_axis(yaw)`, so a drag lays them toward the cursor. A plain click
/// lays them straight away from `builder_xz` (the squad that lays it).
pub fn smine_field_yaw(
    anchor: (f32, f32),
    cursor: (f32, f32),
    builder_xz: Option<(f32, f32)>,
) -> f32 {
    let (dx, dz) = (cursor.0 - anchor.0, cursor.1 - anchor.1);
    if dx * dx + dz * dz >= FACING_DRAG_MIN_M * FACING_DRAG_MIN_M {
        return dz.atan2(dx);
    }
    match builder_xz {
        Some((bx, bz)) if (anchor.0 - bx).abs() + (anchor.1 - bz).abs() > 1.0e-3 => {
            (anchor.1 - bz).atan2(anchor.0 - bx)
        }
        _ => 0.0,
    }
}

/// The squares an S-mine field anchored at `anchor` with heading `yaw` lays, as preview
/// segments `(x, z, yaw)` (`poz2_sim::smine_square_center`).
pub fn smine_field_squares(anchor: (f32, f32), yaw: f32) -> Vec<(f32, f32, f32)> {
    (0..poz2_sim::SMINE_FIELD_SQUARES)
        .map(|i| {
            let (x, z) = poz2_sim::smine_square_center(anchor.0, anchor.1, yaw, i);
            (x, z, yaw)
        })
        .collect()
}

/// Center-to-center spacing for one spline segment, in meters.
fn spline_segment_spacing(kind: FieldDefenseKind) -> f32 {
    match kind {
        // The retail infantry fence (`german_sandbag_fence__construction__`): 4.92 m.
        FieldDefenseKind::Sandbags => 2.0 * poz2_sim::construction::sandbag_lines::FENCE_SANDBAG_HALF_LEN_M,
        FieldDefenseKind::BarbedWire => 4.5,
        FieldDefenseKind::TankTrap => 3.5,
        FieldDefenseKind::SMineField => poz2_sim::SMINE_SQUARE_SPACING_M,
        FieldDefenseKind::LandMine
        | FieldDefenseKind::Bunker
        | FieldDefenseKind::MortarPit
        | FieldDefenseKind::Pak43
        | FieldDefenseKind::SlitTrench
        | FieldDefenseKind::Bofors
        | FieldDefenseKind::SeventeenPounder
        | FieldDefenseKind::FuelCache
        | FieldDefenseKind::MunitionsCache
        | FieldDefenseKind::TellerMine => 4.0,
    }
}

const SPLINE_QUICK_CLICK_M: f32 = 1.5;
const SPLINE_MAX_LENGTH_M: f32 = 24.0;
const SPLINE_MAX_SEGMENTS: i32 = 6;
/// Drag at least this far before a building or emplacement uses the stroke as its facing.
const FACING_DRAG_MIN_M: f32 = 1.0;

/// Evenly spaced `(x, z, yaw)` samples from `anchor` toward `cursor`.
///
/// A stroke shorter than 1.5m is one segment on the anchor. Longer strokes step
/// by the kind's segment length (sandbags 4m, wire 4.5m, tank traps 3.5m),
/// clamped to `1..=6` segments and to 24m. Every segment shares the drag yaw
/// `(cursor_z - anchor_z).atan2(cursor_x - anchor_x)`.
///
/// `FieldDefense::yaw` is applied with `Quat::from_rotation_y`. Point defenses
/// and buildings use [`building_drag_yaw`] instead, which aims the squad forward
/// axis `(sin yaw, cos yaw)` down the drag.
pub fn compute_spline_defense_segments(
    kind: FieldDefenseKind,
    anchor_x: f32,
    anchor_z: f32,
    cursor_x: f32,
    cursor_z: f32,
) -> Vec<(f32, f32, f32)> {
    spline_segments_spaced(spline_segment_spacing(kind), anchor_x, anchor_z, cursor_x, cursor_z)
}

/// [`compute_spline_defense_segments`] with an explicit centre-to-centre `spacing` (m).
fn spline_segments_spaced(
    spacing: f32,
    anchor_x: f32,
    anchor_z: f32,
    cursor_x: f32,
    cursor_z: f32,
) -> Vec<(f32, f32, f32)> {
    let dx = cursor_x - anchor_x;
    let dz = cursor_z - anchor_z;
    let len = (dx * dx + dz * dz).sqrt();
    let yaw = spline_drag_yaw(dx, dz);
    if !len.is_finite() || len < SPLINE_QUICK_CLICK_M {
        return vec![(anchor_x, anchor_z, yaw)];
    }
    let capped = len.min(SPLINE_MAX_LENGTH_M);
    let spacing = spacing.max(0.05);
    let n = spline_segment_count(capped, spacing);
    let ux = dx / len;
    let uz = dz / len;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 * spacing;
        // Never step past the capped end of the stroke.
        let t = t.min(capped);
        out.push((anchor_x + ux * t, anchor_z + uz * t, yaw));
    }
    out
}

fn spline_drag_yaw(dx: f32, dz: f32) -> f32 {
    if dx * dx + dz * dz <= 1.0e-8 {
        0.0
    } else {
        // `(cz - az).atan2(cx - ax)`
        dz.atan2(dx)
    }
}

fn spline_segment_count(length: f32, spacing: f32) -> usize {
    let raw = length / spacing;
    let n = if (raw - raw.round()).abs() < 1.0e-3 {
        raw.round() as i32
    } else {
        raw.ceil() as i32
    };
    n.clamp(1, SPLINE_MAX_SEGMENTS) as usize
}

/// Facing for a building or point defense.
///
/// A drag of at least [`FACING_DRAG_MIN_M`] aims `forward = (sin yaw, cos yaw)`
/// along the stroke (`(cx - ax).atan2(cz - az)`). A click faces the map center.
pub fn building_drag_yaw(anchor_x: f32, anchor_z: f32, cursor_x: f32, cursor_z: f32) -> f32 {
    let dx = cursor_x - anchor_x;
    let dz = cursor_z - anchor_z;
    if dx * dx + dz * dz >= FACING_DRAG_MIN_M * FACING_DRAG_MIN_M {
        return dx.atan2(dz);
    }
    let fx = -anchor_x;
    let fz = -anchor_z;
    if fx * fx + fz * fz <= 1.0e-8 {
        0.0
    } else {
        fx.atan2(fz)
    }
}

/// The selected supply truck a headquarters placement sends: the lowest id.
pub fn sws_truck_to_send(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Option<SquadId> {
    selected
        .iter()
        .copied()
        .filter(|id| {
            world
                .squads
                .get(id)
                .is_some_and(|s| s.owner == pid && s.is_sws_truck() && s.models > 0 && !s.retreating)
        })
        .min()
}

/// Whether a right-button stroke is a placement's facing drag: from one point to another at
/// least [`FACING_DRAG_MIN_M`] off. A plain right click still puts the placement away.
fn is_facing_stroke(anchor: (f32, f32), cursor: (f32, f32)) -> bool {
    (cursor.0 - anchor.0).hypot(cursor.1 - anchor.1) >= FACING_DRAG_MIN_M
}

fn clear_placement_preview(ctrl: &mut PlayerControlState) {
    ctrl.placement_drag_anchor = None;
    ctrl.defense_drag_segments.clear();
    ctrl.building_drag_preview = None;
    ctrl.creeping_drag_start = None;
    ctrl.creeping_drag_end = None;
    ctrl.smoke_run_drag_start = None;
    ctrl.smoke_run_drag_end = None;
    ctrl.air_strike_drag_start = None;
    ctrl.air_strike_drag_end = None;
    ctrl.recon_tail_set = false;
}

/// BUG-225: the Match Rule "Allow Orders & Camera While Paused" is Off (M75b: a lobby
/// rule in `MatchRules`, no longer a local option), so a paused match drops hand orders.
/// [`crate::gui::handle_pause_menu`] mirrors `sim.world.rules` here every frame;
/// [`SimResource::issue_player_commands`] reads it.
static PAUSE_LOCKS_ORDERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// BUG-225: mirror the pause-lock rule (`true` = paused matches take no hand orders).
pub fn set_pause_locks_orders(locks: bool) {
    PAUSE_LOCKS_ORDERS.store(locks, std::sync::atomic::Ordering::Relaxed);
}

/// BUG-225: whether a hand order is dropped: the match is paused, it is not a replay, and
/// the pause-lock option is on.
pub fn pause_drops_player_orders(sim_paused: bool, replay_active: bool) -> bool {
    sim_paused && !replay_active && PAUSE_LOCKS_ORDERS.load(std::sync::atomic::Ordering::Relaxed)
}

/// BUG-225: Esc has something to back out of before it opens the pause menu: an armed
/// click ability, a placement ghost, the tactical map or a build submenu.
pub fn escape_cancels_targeting(ctrl: &PlayerControlState) -> bool {
    click_is_armed(ctrl) || ctrl.show_tactical_map || ctrl.build_submenu != BuildSubmenu::None
}

/// A stroke of the mouse that aims an armed ability.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AimStroke {
    /// It began on a map, not on the battlefield.
    on_map: bool,
    /// The last point `(x, z)` it had on the ground it began on.
    at: (f32, f32),
}

/// Follows the stroke that aims what is armed. Returns the point it is held at once the pointer
/// is off the ground it began on, over the HUD or beside the map: it is sent as it was drawn when
/// the button comes up there. It used to stay armed with its first point, or to end on whatever
/// ground of the battlefield lay under the pointer beside the map (#130).
fn follow_aim_stroke(
    ctrl: &mut PlayerControlState,
    mouse: &ButtonInput<MouseButton>,
    hit: Option<(f32, f32)>,
    blocked: bool,
) -> Option<(f32, f32)> {
    let on_map = ctrl.map_cursor.is_some();
    let held = mouse.pressed(MouseButton::Left) || mouse.just_released(MouseButton::Left);
    if !held || !click_is_armed(ctrl) || places_a_building(ctrl) {
        ctrl.aim_stroke = None;
        return None;
    }
    let hit = hit.filter(|_| !blocked);
    if mouse.just_pressed(MouseButton::Left) {
        ctrl.aim_stroke = hit.map(|at| AimStroke { on_map, at });
        return None;
    }
    let stroke = ctrl.aim_stroke.as_mut()?;
    if blocked || stroke.on_map != on_map {
        return Some(stroke.at);
    }
    stroke.at = hit.unwrap_or(stroke.at);
    None
}

/// Whether the armed click places a building or a defence.
fn places_a_building(ctrl: &PlayerControlState) -> bool {
    matches!(
        ctrl.mode,
        PlacementMode::Build(_)
            | PlacementMode::BuildDefense(_)
            | PlacementMode::BuildRetail(_)
            | PlacementMode::DeploySws(_)
    )
}

/// Where the line an ability is being aimed with began: a drag held now, or the first of the
/// two clicks of a reconnaissance.
pub fn aim_stroke_start(ctrl: &PlayerControlState) -> Option<(f32, f32)> {
    ctrl.placement_drag_anchor
        .or(ctrl.air_strike_drag_start)
        .or(ctrl.smoke_run_drag_start)
        .or(ctrl.kit_drag_start)
}

/// Whether the bezel minimap takes this frame's mouse for what is armed: anything but a
/// building, whose ghost nobody could place there. A drag stays where it began, on the minimap
/// or on the battlefield behind it.
pub fn aims_on_the_minimap(ctrl: &mut PlayerControlState, mouse: &ButtonInput<MouseButton>) -> bool {
    let armed = click_is_armed(ctrl) && !places_a_building(ctrl);
    if mouse.just_pressed(MouseButton::Left) {
        ctrl.minimap_stroke = armed;
    }
    let held = mouse.pressed(MouseButton::Left) || mouse.just_released(MouseButton::Left);
    armed && (!held || ctrl.minimap_stroke)
}

/// The next click is an order or ability waiting for its target, not a selection.
pub fn click_is_armed(ctrl: &PlayerControlState) -> bool {
    ctrl.mode != PlacementMode::Normal
        || ctrl.arm_radio_beacon
        || ctrl.arm_building_rally
        || ctrl.arm_tripwire_flare
        || ctrl.arm_target_weak_point
        || ctrl.arm_base_artillery.is_some()
        || ctrl.arm_emplacement_ability.is_some()
        || ctrl.arm_kit_ability.is_some()
}

/// BUG-225: back out of one targeting layer, innermost first (the steps
/// [`escape_cancels_targeting`] looks for). The selection stays.
pub fn cancel_escape_targeting(ctrl: &mut PlayerControlState) {
    if disarm_click_abilities(ctrl) {
    } else if ctrl.mode != PlacementMode::Normal {
        clear_placement_preview(ctrl);
        ctrl.mode = PlacementMode::Normal;
    } else if ctrl.show_tactical_map {
        ctrl.show_tactical_map = false;
    } else if ctrl.build_submenu != BuildSubmenu::None {
        ctrl.build_submenu = BuildSubmenu::None;
    }
}

/// Drop every armed single-click ability (radio beacon, tripwire flare, weak point, a
/// retail kit ability).
pub(crate) fn disarm_click_abilities(ctrl: &mut PlayerControlState) -> bool {
    let was = ctrl.arm_radio_beacon
        || ctrl.arm_building_rally
        || ctrl.arm_tripwire_flare
        || ctrl.arm_target_weak_point
        || ctrl.arm_base_artillery.is_some()
        || ctrl.arm_emplacement_ability.is_some()
        || ctrl.arm_kit_ability.is_some();
    ctrl.arm_radio_beacon = false;
    ctrl.arm_building_rally = false;
    ctrl.arm_tripwire_flare = false;
    ctrl.arm_target_weak_point = false;
    ctrl.arm_base_artillery = None;
    ctrl.arm_emplacement_ability = None;
    disarm_kit_ability(ctrl);
    was
}

/// The own squad under a click: on the cursor ray first, else on the ground point. The same
/// pick a plain left click makes.
fn own_squad_under(
    sim: &SimResource,
    pid: poz2_sim::PlayerId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<SquadId> {
    let mut best: Option<(SquadId, u8, f32)> = None;
    for sq in sim.world.squads.values() {
        if sq.owner != pid || !squad_world_pickable(&sim.world, sq) {
            continue;
        }
        let points = squad_sample_xz(sq.x, sq.z, sq.models, &sq.model_hps, &sq.slot_offsets);
        if let Some(score) = sample_hit_score(sim, &points, selection_hit_radius(sq.role), ground, ray)
            && better_score(score, best.map(|(_, rank, d2)| (rank, d2)))
        {
            best = Some((sq.id, score.0, score.1));
        }
    }
    best.map(|(id, _, _)| id)
}

/// The own squad standing at ground point `(x, z)` that is not selected yet: the squad a
/// refused ability click is taken to mean (PT-25).
pub fn other_own_squad_at(sim: &SimResource, ctrl: &PlayerControlState, x: f32, z: f32) -> Option<SquadId> {
    own_squad_under(sim, sim.local_player_id, Some((x, z)), None).filter(|id| !ctrl.selected.contains(id))
}

/// PT-25: an aimed ability that refuses a click must not eat it when the click was on
/// another of the player's own squads. The aim is put away and that squad is selected.
/// `false` when the click was on nothing of the sort; the ability then stays armed.
fn switch_to_clicked_squad(
    sim: &SimResource,
    ctrl: &mut PlayerControlState,
    sfx: &mut MessageWriter<GameSfx>,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> bool {
    let Some(id) = own_squad_under(sim, sim.local_player_id, ground, ray)
        .filter(|id| !ctrl.selected.contains(id))
    else {
        return false;
    };
    disarm_click_abilities(ctrl);
    clear_placement_preview(ctrl);
    select_only_squad(ctrl, id);
    clear_enemy_inspection(ctrl);
    if let Some(sq) = sim.world.squads.get(&id) {
        sfx.write(GameSfx::UnitSelect {
            role: sq.role,
            name: sq.display_name.clone(),
            is_mortar: sq.weapon.is_mortar,
            retail_squad: crate::audio::voice_stem(sq).to_string(),
        });
    }
    true
}

/// PT-25: whether an aiming mode has nobody left to carry it out: the squad died, or a
/// control group swapped it for one without the ability. Such a mode would only swallow
/// the next click.
fn aim_mode_is_orphaned(sim: &SimResource, ctrl: &PlayerControlState) -> bool {
    match ctrl.mode {
        PlacementMode::AttackMove | PlacementMode::Repair | PlacementMode::CreepingBarrage => {
            ctrl.selected.is_empty()
        }
        PlacementMode::ReverseMove => !any_selected(sim, &ctrl.selected, can_reverse),
        PlacementMode::Grenade | PlacementMode::AtGrenade | PlacementMode::Smoke => {
            throwing_squad(&sim.world, ctrl, ctrl.mode).is_none()
        }
        _ => false,
    }
}

/// Drop an armed retail kit ability and its drag.
pub fn disarm_kit_ability(ctrl: &mut PlayerControlState) {
    ctrl.arm_kit_ability = None;
    ctrl.kit_drag_start = None;
    ctrl.kit_drag_end = None;
    ctrl.recon_tail_set = false;
}

/// Arm a retail kit ability: every other armed click ability and placement mode drops.
pub fn arm_kit_ability(
    ctrl: &mut PlayerControlState,
    squad_id: SquadId,
    stem: String,
    mode: poz2_sim::AbilityTargetMode,
    range_max: f32,
    aoe_radius: f32,
) {
    clear_placement_preview(ctrl);
    ctrl.mode = PlacementMode::Normal;
    ctrl.build_submenu = BuildSubmenu::None;
    disarm_click_abilities(ctrl);
    let (mode, aoe_radius) = loiter_aim(&stem, mode, aoe_radius);
    // Issue #87: a recon sweep is aimed as an arrow, whatever its kit row says.
    let mode = if poz2_sim::commanders::recon_flights::is_directional_recon(&stem) {
        poz2_sim::AbilityTargetMode::DirectionalLine
    } else {
        mode
    };
    ctrl.arm_kit_ability = Some((squad_id, stem, mode, range_max, aoe_radius));
}

/// BUG-140: a loitering strike (the P-47 Rocket Strike, `poz2_sim::commanders::loiter_strikes::LOITER_STRIKES`)
/// is aimed as a circle, never a directional drag: a plain click casts it and the
/// reticle shows the whole loiter radius (50 m). Other abilities keep their own mode.
pub fn loiter_aim(
    stem: &str,
    mode: poz2_sim::AbilityTargetMode,
    aoe_radius: f32,
) -> (poz2_sim::AbilityTargetMode, f32) {
    match poz2_sim::commanders::loiter_strikes::ability_loiter_radius(stem) {
        Some(r) => (poz2_sim::AbilityTargetMode::GroundPoint, r.max(aoe_radius)),
        None => (mode, aoe_radius),
    }
}

/// BUG-140: the loiter radius of commander slot `slot`, when that slot casts a loitering
/// strike (P-47 Rocket Strike: 50 m).
pub fn loiter_slot_radius(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, slot: u8) -> Option<f32> {
    let row = world
        .active_retail_commander(pid)
        .and_then(|c| c.doctrine().get(slot as usize).copied())?;
    poz2_sim::commanders::loiter_strikes::ability_loiter_radius(row.rgd_path)
}

// ---------------------------------------------------------------------------------------
// Milestone 23: aiming retail kit abilities
// ---------------------------------------------------------------------------------------

/// Drag shorter than this (m) is a plain click on a directional kit ability.
pub const KIT_LINE_DRAG_MIN_M: f32 = 2.0;
/// Length (m) of a directional kit ability aimed with a plain click.
pub const KIT_LINE_DEFAULT_LEN_M: f32 = 12.0;
/// Pick radius (m) around a squad for a unit-targeted kit ability.
pub const KIT_UNIT_PICK_RADIUS_M: f32 = 3.0;

/// `SimCommand::ActivateSquadAbility` aimed at a ground point.
pub fn kit_ground_command(squad_id: SquadId, stem: &str, x: f32, z: f32) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id,
        ability_stem: stem.to_string(),
        target_x: x,
        target_z: z,
        target_squad: None,
        end_x: None,
        end_z: None,
    }
}

/// `SimCommand::ActivateSquadAbility` aimed at a unit.
pub fn kit_unit_command(squad_id: SquadId, stem: &str, target: &poz2_sim::Squad) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id,
        ability_stem: stem.to_string(),
        target_x: target.x,
        target_z: target.z,
        target_squad: Some(target.id),
        end_x: None,
        end_z: None,
    }
}

/// The far end of a directional kit ability: the drag end, or for a plain click a line
/// [`KIT_LINE_DEFAULT_LEN_M`] long leading away from the firing squad.
pub fn kit_line_end(
    squad_xz: (f32, f32),
    start: (f32, f32),
    drag_end: Option<(f32, f32)>,
) -> (f32, f32) {
    if let Some(end) = drag_end {
        let d = ((end.0 - start.0).powi(2) + (end.1 - start.1).powi(2)).sqrt();
        if d >= KIT_LINE_DRAG_MIN_M {
            return end;
        }
    }
    let (dx, dz) = (start.0 - squad_xz.0, start.1 - squad_xz.1);
    let len = (dx * dx + dz * dz).sqrt();
    let (fx, fz) = if len > 0.01 { (dx / len, dz / len) } else { (0.0, 1.0) };
    (
        start.0 + fx * KIT_LINE_DEFAULT_LEN_M,
        start.1 + fz * KIT_LINE_DEFAULT_LEN_M,
    )
}

/// `SimCommand::ActivateSquadAbility` along a line from `start` to `end`.
pub fn kit_line_command(
    squad_id: SquadId,
    stem: &str,
    start: (f32, f32),
    end: (f32, f32),
) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id,
        ability_stem: stem.to_string(),
        target_x: start.0,
        target_z: start.1,
        target_squad: None,
        end_x: Some(end.0),
        end_z: Some(end.1),
    }
}

/// Whether `target` is a valid pick for a unit-targeted kit ability of `pid`'s squad:
/// a live enemy (an enemy vehicle) the team can see, or a live friendly unit.
pub fn kit_target_fits(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    mode: poz2_sim::AbilityTargetMode,
    target: &poz2_sim::Squad,
) -> bool {
    use poz2_sim::AbilityTargetMode as M;
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    if target.models == 0 {
        return false;
    }
    let enemy = target.team != team;
    let seen = || world.is_point_visible_to_team(team, target.x, target.z);
    match mode {
        M::EnemyUnit => enemy && seen(),
        M::EnemyVehicle => enemy && target.role.is_vehicle() && seen(),
        M::FriendlyUnit => !enemy,
        _ => false,
    }
}

/// The squad a unit-targeted kit ability picks at `(x, z)`: the nearest fitting squad
/// within its hit radius.
pub fn kit_unit_target_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    mode: poz2_sim::AbilityTargetMode,
    x: f32,
    z: f32,
) -> Option<SquadId> {
    let mut best: Option<(f32, SquadId)> = None;
    let mut ids: Vec<&SquadId> = world.squads.keys().collect();
    ids.sort_unstable();
    for id in ids {
        let sq = &world.squads[id];
        if !kit_target_fits(world, pid, mode, sq) {
            continue;
        }
        let r = enemy_squad_hit_radius(sq.role).max(KIT_UNIT_PICK_RADIUS_M);
        let d2 = xz_dist_sq(sq.x, sq.z, x, z);
        if d2 <= r * r && best.is_none_or(|(b, _)| d2 < b) {
            best = Some((d2, *id));
        }
    }
    best.map(|(_, id)| id)
}

/// Whether the armed kit ability is still usable: its squad is selected, alive, owned and
/// not retreating.
pub fn kit_arm_still_valid(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
) -> bool {
    ctrl.arm_kit_ability.as_ref().is_some_and(|(id, ..)| {
        ctrl.selected.contains(id)
            && world
                .squads
                .get(id)
                .is_some_and(|s| s.owner == pid && s.models > 0 && !s.retreating)
    })
}

/// What a battlefield mouse event does while a kit ability is armed.
#[derive(Debug, Clone, PartialEq)]
pub enum KitAimOutcome {
    /// Nothing yet (waiting for a click, dragging).
    Pending,
    /// Fire this order and disarm.
    Fire(SimCommand),
    /// Send these orders and disarm.
    FireAll(Vec<SimCommand>),
    /// The click missed a valid target: stay armed.
    Miss,
    /// Milestone 55 (BUG-108): the aim point is inside the ability's retail minimum range:
    /// stay armed, the HUD says "Inside minimum range".
    TooClose,
    /// Disarm without firing.
    Cancel,
}

/// One frame of aiming an armed kit ability: right click cancels; a ground ability fires
/// on the left click, a unit ability on a left click over a fitting unit, a directional
/// one on the release of a click-drag.
#[allow(clippy::too_many_arguments)]
pub fn kit_aim_step(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    left_pressed: bool,
    left_held: bool,
    left_released: bool,
    right_pressed: bool,
    cursor: Option<(f32, f32)>,
) -> KitAimOutcome {
    use poz2_sim::AbilityTargetMode as M;
    let Some((squad_id, stem, mode, _, _)) = ctrl.arm_kit_ability.clone() else {
        return KitAimOutcome::Pending;
    };
    if right_pressed {
        disarm_kit_ability(ctrl);
        return KitAimOutcome::Cancel;
    }
    let Some(sq) = world.squads.get(&squad_id) else {
        disarm_kit_ability(ctrl);
        return KitAimOutcome::Cancel;
    };
    match mode {
        M::DirectionalLine if poz2_sim::commanders::recon_flights::is_directional_recon(&stem) => {
            let state = (&mut ctrl.kit_drag_start, &mut ctrl.kit_drag_end, &mut ctrl.recon_tail_set);
            let Some((tail, nose)) = arrow_aim_step(state, (left_pressed, left_held, left_released), cursor) else {
                return KitAimOutcome::Pending;
            };
            if kit_aim_inside_min_range(world, squad_id, &stem, tail) {
                return KitAimOutcome::TooClose;
            }
            // Two clicks on one spot leave the bearing to the sim.
            let cmd = match air_strike_drag_heading(tail, Some(nose)) {
                Some(_) => kit_line_command(squad_id, &stem, tail, nose),
                None => kit_ground_command(squad_id, &stem, tail.0, tail.1),
            };
            disarm_kit_ability(ctrl);
            KitAimOutcome::Fire(cmd)
        }
        M::DirectionalLine => {
            if left_pressed {
                if let Some(c) = cursor {
                    ctrl.kit_drag_start = Some(c);
                    ctrl.kit_drag_end = Some(c);
                }
                return KitAimOutcome::Pending;
            }
            if left_held && ctrl.kit_drag_start.is_some()
                && let Some(c) = cursor {
                    ctrl.kit_drag_end = Some(c);
                }
            if !left_released {
                return KitAimOutcome::Pending;
            }
            let Some(start) = ctrl.kit_drag_start.take() else {
                return KitAimOutcome::Pending;
            };
            let released_at = cursor.or(ctrl.kit_drag_end.take());
            if kit_aim_inside_min_range(world, squad_id, &stem, start) {
                return KitAimOutcome::TooClose;
            }
            let end = kit_line_end((sq.x, sq.z), start, released_at);
            let cmd = kit_line_command(squad_id, &stem, start, end);
            disarm_kit_ability(ctrl);
            KitAimOutcome::Fire(cmd)
        }
        M::EnemyUnit | M::EnemyVehicle | M::FriendlyUnit => {
            if !left_pressed {
                return KitAimOutcome::Pending;
            }
            let Some((x, z)) = cursor else {
                return KitAimOutcome::Pending;
            };
            match kit_unit_target_at(world, pid, mode, x, z).and_then(|t| world.squads.get(&t)) {
                Some(target) => {
                    let cmd = kit_unit_command(squad_id, &stem, target);
                    disarm_kit_ability(ctrl);
                    KitAimOutcome::Fire(cmd)
                }
                None => KitAimOutcome::Miss,
            }
        }
        _ => {
            if !left_pressed {
                return KitAimOutcome::Pending;
            }
            let Some((x, z)) = cursor else {
                return KitAimOutcome::Pending;
            };
            // BUG-109: a British coordinated-fire marker calls the 25-pounders (the post
            // guns and commander howitzers), not the kit's aura: it fires where a living
            // spotter's marker reaches, fog or no fog, and stays armed elsewhere.
            if crate::gui::is_british_he_order_stem(&stem) {
                return match british_he_click(world, pid, x, z) {
                    Some(cmd) => {
                        disarm_kit_ability(ctrl);
                        KitAimOutcome::Fire(cmd)
                    }
                    None => KitAimOutcome::Miss,
                };
            }
            if crate::beacon_ghost::is_retreat_point(&stem) {
                return match crate::beacon_ghost::retreat_point_commands(world, squad_id, x, z) {
                    Some(cmds) => {
                        disarm_kit_ability(ctrl);
                        KitAimOutcome::FireAll(cmds)
                    }
                    None => KitAimOutcome::Miss,
                };
            }
            if is_salvage_stem(&stem) {
                return match salvage_aim_site(world, squad_id, x, z) {
                    Some((wreck_id, ..)) => {
                        disarm_kit_ability(ctrl);
                        KitAimOutcome::Fire(SimCommand::SalvageWreck { squad_id, wreck_id })
                    }
                    None => KitAimOutcome::Miss,
                };
            }
            if kit_aim_inside_min_range(world, squad_id, &stem, (x, z)) {
                return KitAimOutcome::TooClose;
            }
            let cmd = kit_ground_command(squad_id, &stem, x, z);
            disarm_kit_ability(ctrl);
            KitAimOutcome::Fire(cmd)
        }
    }
}

/// Whether a kit ability is the engineers' Salvage.
pub(crate) fn is_salvage_stem(stem: &str) -> bool {
    stem.contains("salvage")
}

/// How far (m) outside a wreck's hull or an empty weapon a Salvage click still takes it.
const SALVAGE_AIM_SLACK_M: f32 = 2.0;

/// What an armed Salvage click at `(x, z)` takes apart: `(id, x, z)` of the wreck or the weapon
/// without a crew under the pointer, hull and all.
pub(crate) fn salvage_aim_site(world: &poz2_sim::SimWorld, squad_id: SquadId, x: f32, z: f32) -> Option<(u32, f32, f32)> {
    let found = world.salvage_near(squad_id, x, z, 10.0)?;
    let (.., gap) = world.salvage_site(found.0, x, z)?;
    (gap <= SALVAGE_AIM_SLACK_M).then_some(found)
}

/// The 25-pounder order a ground click at `(x, z)` sends for an armed `mode`, or why the
/// point refuses it: the sim fires smoke and counter-battery only at a point its team
/// sees. High explosive is [`british_he_click`] (spotter reach, fog allowed).
pub fn base_artillery_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    mode: poz2_sim::BaseArtilleryMode,
    x: f32,
    z: f32,
) -> Result<SimCommand, DoctrineTargetBlock> {
    let team = world.players.get(pid as usize).map_or(0, |p| p.team);
    if !world.is_point_visible_to_team(team, x, z) {
        return Err(DoctrineTargetBlock::FogOfWar);
    }
    let (x, z) = clamp_order_target(world, x, z);
    Ok(SimCommand::FireBaseArtillery { mode, x, z })
}

/// BUG-109: the British 25-pounder high-explosive call on `(x, z)`, or `None` when no
/// living spotter's coordinated-fire marker reaches it or no gun would answer
/// ([`poz2_sim::indirect::base_artillery::british_he_mission_at`]). Retail `can_target_in_fow` is true, so the
/// fog never refuses it.
pub fn british_he_click(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, x: f32, z: f32) -> Option<SimCommand> {
    let (x, z) = clamp_order_target(world, x, z);
    poz2_sim::indirect::base_artillery::british_he_mission_at(world, pid, x, z)?;
    Some(SimCommand::FireBaseArtillery {
        mode: poz2_sim::BaseArtilleryMode::HighExplosive,
        x,
        z,
    })
}

pub(crate) fn shift_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight)
}

fn ctrl_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight)
}

/// Right-click this close to a friendly open transport to board it.
const TRANSPORT_BOARD_RADIUS_M: f32 = 4.5;

/// One squad, reduced to the fields a board / unload click needs.
struct BoardClickSquad {
    id: SquadId,
    team: u8,
    x: f32,
    z: f32,
    /// Foot infantry that may board any hold (`Squad::can_board_transport`).
    can_board: bool,
    role: SquadRole,
    models: u32,
    /// A living team weapon crew not retreating or already aboard: rides only in a hold
    /// whose retail `acceptable_types` take it (M58 R4).
    team_weapon_free: bool,
    /// `is_transport_capable` and still alive.
    transport_capable: bool,
    occupant: Option<SquadId>,
    /// Squads riding besides `occupant` (the second seat of a 251, M3, M5 or Opel Blitz).
    extra_riders: usize,
    /// Squads the hold seats (`SimWorld::transport_capacity`: 2 in the 251, M3, M5 and
    /// Opel Blitz since M58, BUG-148).
    squad_slots: usize,
    /// Soldiers already aboard.
    models_aboard: u32,
    /// The vehicle's retail `hold_ext` (`poz2_sim::squads::retail_roster_tables::retail_hold`), if listed.
    hold: Option<&'static poz2_sim::squads::retail_roster_tables::RetailHold>,
    /// An M5 half-track (takes team weapons when its hold row is missing).
    is_m5: bool,
}

impl BoardClickSquad {
    /// Squads riding now.
    fn riders(&self) -> usize {
        usize::from(self.occupant.is_some()) + self.extra_riders
    }

    /// Whether a friendly transport has a free squad seat.
    fn has_room(&self) -> bool {
        self.transport_capable && self.riders() < self.squad_slots
    }

    /// Whether squad `s` may ride in this transport by type (the sim's `m53_can_board`):
    /// foot infantry boards any hold; an HMG or mortar team only a hold that takes it.
    fn takes(&self, s: &BoardClickSquad) -> bool {
        if s.can_board {
            return true;
        }
        let takes = match (s.role, self.hold) {
            (SquadRole::MachineGun, Some(h)) => h.machine_guns,
            (SquadRole::Mortar, Some(h)) => h.mortars,
            (SquadRole::MachineGun | SquadRole::Mortar, None) => self.is_m5,
            _ => false,
        };
        takes && s.team_weapon_free
    }
}

struct BoardOrder {
    x: f32,
    z: f32,
    cmds: Vec<SimCommand>,
}

fn board_click_view(sim: &SimResource) -> Vec<BoardClickSquad> {
    board_click_view_of(&sim.world)
}

fn board_click_view_of(world: &poz2_sim::SimWorld) -> Vec<BoardClickSquad> {
    world
        .squads
        .values()
        .map(|s| {
            let riders = world.transport_passengers(s.id);
            BoardClickSquad {
                id: s.id,
                team: s.team,
                x: s.x,
                z: s.z,
                can_board: s.can_board_transport(),
                role: s.role,
                models: s.models,
                team_weapon_free: s.role.is_team_weapon()
                    && s.models > 0
                    && !s.retreating
                    && s.boarded_in.is_none(),
                transport_capable: s.models > 0 && s.is_transport_capable(),
                occupant: s.transport_occupant,
                extra_riders: riders.len().saturating_sub(usize::from(s.transport_occupant.is_some())),
                squad_slots: poz2_sim::SimWorld::transport_capacity(s),
                models_aboard: riders.iter().filter_map(|id| world.squads.get(id)).map(|p| p.models).sum(),
                hold: poz2_sim::squads::retail_roster_tables::retail_hold(&s.retail_squad),
                is_m5: s.is_m5_halftrack(),
            }
        })
        .collect()
}

/// Right-click near a friendly transport with a free seat: every selected squad that can
/// ride gets `BoardTransport`, up to the free squad seats and soldier slots of its retail
/// hold (M58 R4, BUG-148: the 251, M3, M5 and Opel Blitz seat two squads). Tanks, team
/// weapons the hold does not take, and clicks farther than 4.5 m do not.
fn board_order_for_click(
    selected: &[SquadId],
    squads: &[BoardClickSquad],
    click_x: f32,
    click_z: f32,
    player_team: u8,
) -> Option<BoardOrder> {
    let transport = squads
        .iter()
        .filter(|s| s.has_room() && s.team == player_team)
        .min_by(|a, b| {
            let da = (a.x - click_x).powi(2) + (a.z - click_z).powi(2);
            let db = (b.x - click_x).powi(2) + (b.z - click_z).powi(2);
            da.total_cmp(&db)
        })?;
    let d2 = (transport.x - click_x).powi(2) + (transport.z - click_z).powi(2);
    if d2 > TRANSPORT_BOARD_RADIUS_M * TRANSPORT_BOARD_RADIUS_M {
        return None;
    }
    let mut seats = transport.squad_slots.saturating_sub(transport.riders());
    let mut men = transport
        .hold
        .map(|h| u32::from(h.model_slots).saturating_sub(transport.models_aboard));
    let mut cmds = Vec::new();
    for sid in selected {
        if seats == 0 {
            break;
        }
        let Some(s) = squads
            .iter()
            .find(|s| s.id == *sid && s.team == player_team && s.id != transport.id)
        else {
            continue;
        };
        if !transport.takes(s) || men.is_some_and(|m| s.models > m) {
            continue;
        }
        cmds.push(SimCommand::BoardTransport {
            squad_id: *sid,
            transport_id: transport.id,
        });
        seats -= 1;
        men = men.map(|m| m - s.models);
    }
    if cmds.is_empty() {
        None
    } else {
        Some(BoardOrder {
            x: transport.x,
            z: transport.z,
            cmds,
        })
    }
}

/// M58 R4: whether a right click at `(x, z)` would board a selected squad into a friendly
/// transport (the retail `modal_load` cursor over a 251, M3, M5 or Opel Blitz with room).
pub fn transport_board_hover(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &std::collections::HashSet<SquadId>,
    x: f32,
    z: f32,
) -> bool {
    let Some(team) = world.players.get(pid as usize).map(|p| p.team) else {
        return false;
    };
    let mut ids: Vec<SquadId> = selected.iter().copied().collect();
    ids.sort_unstable();
    board_order_for_click(&ids, &board_click_view_of(world), x, z, team).is_some()
}

/// Retail CoH2 unload (D) for every selected friendly transport that has passengers.
fn unload_commands(
    selected: &[SquadId],
    squads: &[BoardClickSquad],
    player_team: u8,
) -> Vec<SimCommand> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            squads.iter().any(|s| {
                s.id == *id && s.team == player_team && s.transport_capable && s.occupant.is_some()
            })
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .map(|transport_id| SimCommand::UnloadTransport { transport_id })
        .collect()
}

/// Click / box radius around one living soldier. Vehicles use the hull instead.
const SOLDIER_HIT_RADIUS: f32 = 1.8;
/// Friendly vehicle hull, in meters. A click on any part of the hull selects the squad.
const VEHICLE_HULL_RADIUS: f32 = 4.2;
/// Enemy tanks are a slightly larger right-click target than the friendly selection hull.
const ENEMY_VEHICLE_HIT_RADIUS: f32 = 4.5;
/// Enemy base buildings and field defenses.
const BUILDING_HIT_RADIUS: f32 = 6.5;
/// `dot(to_dest, forward) < -0.35` is just past ~110° off the hull's nose.
const REVERSE_BEHIND_DOT: f32 = -0.35;
/// How far behind a vehicle a move order still backs it up (m).
const REVERSE_MAX_DISTANCE: f32 = 18.0;
/// Chest height added on top of the terrain so the click ray meets the soldier, not the dirt.
const MODEL_AIM_HEIGHT: f32 = 1.2;

/// Right-click within this distance (m) of an empty friendly vehicle's centre recrews it.
const RECREW_CLICK_RADIUS_M: f32 = VEHICLE_HULL_RADIUS + 1.0;

/// Right-click near an abandoned vehicle with infantry selected (a dismounted US Medic
/// Squad or Vehicle Crew for its own hull, or since Milestone 33 any infantry squad for
/// either side's abandoned vehicle): the first squad that may climb in
/// (`SimWorld::can_recrew_vehicle`) gets `RecrewVehicle`. Returns the vehicle position for
/// the order ping.
fn recrew_order_for_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &[SquadId],
    click_x: f32,
    click_z: f32,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let team = world.players.get(pid as usize)?.team;
    let vehicle = world
        .squads
        .values()
        .filter(|v| v.models > 0 && v.role.is_vehicle() && v.abandoned_vehicle)
        .filter(|v| world.is_squad_visible_to_team(v.id, team))
        .map(|v| (v.id, v.x, v.z, xz_dist_sq(v.x, v.z, click_x, click_z)))
        .filter(|&(_, _, _, d2)| d2 <= RECREW_CLICK_RADIUS_M * RECREW_CLICK_RADIUS_M)
        .min_by(|a, b| a.3.total_cmp(&b.3).then(a.0.cmp(&b.0)))?;
    let (vehicle_id, vx, vz, _) = vehicle;
    // The vehicle's own dismounted crew first, then any US crew or medic squad, then
    // other infantry; lowest id breaks ties.
    let crew = selected
        .iter()
        .copied()
        .filter(|&id| world.can_recrew_vehicle(pid, id, vehicle_id))
        .min_by_key(|id| {
            let rank = world.squads.get(id).map_or(2u8, |c| {
                if c.crew_of_vehicle == Some(vehicle_id) {
                    0
                } else if c.retail_squad == poz2_sim::US_VEHICLE_CREW_SQUAD
                    || c.retail_squad == poz2_sim::US_MEDIC_SQUAD
                {
                    1
                } else {
                    2
                }
            });
            (rank, *id)
        })?;
    Some((
        vx,
        vz,
        vec![SimCommand::RecrewVehicle {
            squad_id: crew,
            vehicle_id,
        }],
    ))
}

/// The beacon order a battlefield left click sends while the Pathfinder radio beacon is
/// armed: the first selected Pathfinder squad off recharge that may plant at `(x, z)`.
pub fn radio_beacon_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<SimCommand> {
    let mut ids: Vec<SquadId> = selected.iter().copied().collect();
    ids.sort_unstable();
    ids.into_iter()
        .find(|&id| {
            world.radio_beacon_recharge_secs(id) <= 0.0
                && world.can_place_radio_beacon(pid, id, x, z)
        })
        .map(|squad_id| SimCommand::PlaceRadioBeacon { squad_id, x, z })
}

/// Whether the armed radio beacon still has a Pathfinder squad to plant it.
fn selection_has_pathfinder(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> bool {
    selected.iter().any(|id| {
        world
            .squads
            .get(id)
            .is_some_and(|s| s.owner == pid && s.models > 0 && poz2_sim::is_pathfinder(s))
    })
}

fn selection_hit_radius(role: SquadRole) -> f32 {
    if role.is_vehicle() {
        VEHICLE_HULL_RADIUS
    } else {
        SOLDIER_HIT_RADIUS
    }
}

fn enemy_squad_hit_radius(role: SquadRole) -> f32 {
    if role.is_vehicle() {
        ENEMY_VEHICLE_HIT_RADIUS
    } else {
        SOLDIER_HIT_RADIUS
    }
}

/// Whether `sq` backs up on a Reverse Move: a vehicle, or a gun its crew can pull back.
fn can_reverse(sq: &poz2_sim::Squad) -> bool {
    poz2_sim::combat::at_gun_handling::can_reverse_move(sq)
}

/// Smoke is an engineer ability, and British Commandos carry it too.
/// Conscripts (`LineInfantry`) and tanks never throw it.
fn can_smoke(role: SquadRole, display_name: &str) -> bool {
    role == SquadRole::Pioneer || display_name.contains("Commando")
}

fn can_grenade(role: SquadRole) -> bool {
    !role.is_vehicle()
}

fn can_reinforce(role: SquadRole) -> bool {
    !role.is_vehicle()
}

fn can_at_grenade(role: SquadRole) -> bool {
    role == SquadRole::LineInfantry
}

fn can_oorah(role: SquadRole) -> bool {
    role == SquadRole::LineInfantry
}

fn can_retreat(role: SquadRole) -> bool {
    !role.is_vehicle()
}

/// The selection as a sorted, de-duplicated id list (sim helpers take slices).
pub(crate) fn sorted_selection(selected: &HashSet<SquadId>) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = selected.iter().copied().collect();
    ids.sort_unstable();
    ids
}

/// M56 (BUG-120): the selected squads a right-click repair does not put to work. They walk
/// to the vehicle; the vehicle itself (when it is selected too) stays put.
pub(crate) fn right_click_repair_movers(
    sel_ids: &[SquadId],
    repairs: &[SimCommand],
    target: SquadId,
) -> Vec<SquadId> {
    let workers: HashSet<SquadId> = repairs.iter().filter_map(|c| c.squad_id()).collect();
    sel_ids
        .iter()
        .copied()
        .filter(|id| *id != target && !workers.contains(id))
        .collect()
}

/// M56 (BUG-120): the damaged friendly vehicle under the cursor that a right click would
/// repair with the current selection, for the wrench cursor.
pub(crate) fn repair_vehicle_hover_target(
    world: &poz2_sim::SimWorld,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<SquadId> {
    let sel = sorted_selection(selected);
    if !sel.iter().any(|id| world.can_squad_repair_vehicles(*id)) {
        return None;
    }
    let team = sel.iter().find_map(|id| world.squads.get(id)).map(|s| s.team)?;
    world
        .squads
        .values()
        .filter(|s| s.team == team && s.models > 0 && s.role.is_vehicle())
        .filter_map(|s| {
            let d2 = (s.x - x).powi(2) + (s.z - z).powi(2);
            (d2 <= VEHICLE_HULL_RADIUS * VEHICLE_HULL_RADIUS).then_some((s.id, d2))
        })
        .filter(|(id, _)| world.engineer_right_click_repair_target(&sel, *id))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(id, _)| id)
}

/// Click radius for selecting a finished field defense to inspect it.
fn defense_pick_radius(kind: FieldDefenseKind) -> f32 {
    match kind {
        FieldDefenseKind::Bunker
        | FieldDefenseKind::MortarPit
        | FieldDefenseKind::Pak43
        | FieldDefenseKind::Bofors
        | FieldDefenseKind::SeventeenPounder
        | FieldDefenseKind::FuelCache
        | FieldDefenseKind::MunitionsCache => 7.0,
        FieldDefenseKind::Sandbags
        | FieldDefenseKind::BarbedWire
        | FieldDefenseKind::TankTrap
        | FieldDefenseKind::SlitTrench => 3.0,
        // The field's anchor square; its other squares run on from there.
        FieldDefenseKind::SMineField => poz2_sim::SMINE_SQUARE_SPACING_M * 0.5,
        FieldDefenseKind::LandMine | FieldDefenseKind::TellerMine => 1.6,
    }
}

fn structure_needs_repair(hp: f32, max_hp: f32, build_progress: f32) -> bool {
    hp > 0.0 && (hp < max_hp || build_progress < 1.0)
}

// ---------------------------------------------------------------------------------------
// M82: the British Bren and PIAT racks. The weapons are no command-card buttons: a squad
// takes one by a right click on the rack that holds it. The order is the sim's
// `UpgradeSquad`; away from the rack the sim walks the squad over and hands the weapon
// out on arrival (BUG-463, `SimWorld::rack_walk_of`).
// ---------------------------------------------------------------------------------------

/// How close (m) a right click must land to a rack's middle to mean the rack.
pub const RACK_CLICK_RADIUS_M: f32 = 4.8;

/// How close (m) a 3D cursor ray must pass to a rack's upper body (`ground + 1.1 m`)
/// to pick it even when the ground hit behind the model lies further away.
const RACK_RAY_RADIUS_M: f32 = 4.2;

/// M83: the standing rack of `pid` under a right click — matches either the ground hit
/// `(x, z)` within [`RACK_CLICK_RADIUS_M`] or the 3D cursor `ray` passing within
/// [`RACK_RAY_RADIUS_M`] of the rack's raised body, so clicking the top of the rack
/// model or its floating badge always registers.
pub fn british_rack_at_ray(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
    ray: Option<(Vec3, Vec3)>,
) -> Option<crate::BritishRackSite> {
    let ground_r2 = RACK_CLICK_RADIUS_M * RACK_CLICK_RADIUS_M;
    let ray_r2 = RACK_RAY_RADIUS_M * RACK_RAY_RADIUS_M;
    crate::british_rack_sites(world, pid)
        .into_iter()
        .filter_map(|site| {
            let gd2 = xz_dist_sq(site.x, site.z, x, z);
            let mut best = (gd2 <= ground_r2).then_some(gd2);
            if let Some((origin, dir)) = ray {
                let dir_len2 = dir.length_squared();
                if dir_len2 > 1e-6 {
                    let dir_n = dir / dir_len2.sqrt();
                    let center = Vec3::new(site.x, world.surface_at(site.x, site.z) + 1.1, site.z);
                    let t = (center - origin).dot(dir_n).max(0.0);
                    let closest = origin + dir_n * t;
                    let rd2 = closest.distance_squared(center);
                    if rd2 <= ray_r2 {
                        best = Some(best.map_or(rd2, |g| g.min(rd2)));
                    }
                }
            }
            best.map(|d2| (site, d2))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(site, _)| site)
}

/// Whether `sq` may be sent to a rack for `upgrade`, by the sim's own rule for a rack
/// walk: one of `pid`'s Infantry Sections or Royal Engineers, fit to take orders, with a
/// free weapon slot (2-slot squads may carry a second Bren or PIAT; a flamethrower
/// engineer takes no PIAT).
pub fn rack_pickup_candidate(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    sq: &poz2_sim::Squad,
    upgrade: poz2_sim::SquadUpgrade,
) -> bool {
    sq.owner == pid
        && sq.models > 0
        && !sq.retreating
        && matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer)
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && crate::gui::upgrade_queue::takes_another_weapon(world, sq.id)
        && !(sq.role == SquadRole::Pioneer && sq.has_flamethrower && upgrade == poz2_sim::SquadUpgrade::Piat)
        && squad_selectable(world, sq)
}

/// M82: what a right click at `(x, z)` means when it lands on one of `pid`'s standing
/// racks with squads that could take its weapon selected: `(rack, squads to send)`.
/// `None` off a rack, or when no selected squad could take it (the click is then an
/// ordinary move).
#[cfg(test)]
pub fn rack_pickup_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(crate::BritishRackSite, Vec<SquadId>)> {
    rack_pickup_click_ray(world, pid, selected, x, z, None)
}

/// M83: 3D-ray-aware variant of [`rack_pickup_click`].
pub fn rack_pickup_click_ray(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
    ray: Option<(Vec3, Vec3)>,
) -> Option<(crate::BritishRackSite, Vec<SquadId>)> {
    let site = british_rack_at_ray(world, pid, x, z, ray)?;
    let takers: Vec<SquadId> = sorted_selection(selected)
        .into_iter()
        .filter_map(|id| world.squads.get(&id))
        .filter(|sq| rack_pickup_candidate(world, pid, sq, site.upgrade))
        .map(|sq| sq.id)
        .collect();
    (!takers.is_empty()).then_some((site, takers))
}

/// The orders of a rack click: each taker walks to the rack and takes its weapon.
pub fn rack_pickup_commands(site: &crate::BritishRackSite, takers: &[SquadId]) -> Vec<SimCommand> {
    takers
        .iter()
        .map(|&squad_id| SimCommand::UpgradeSquad { squad_id, upgrade: site.upgrade })
        .collect()
}

/// How close a click must land to a base module's pad to pick it.
pub const BASE_MODULE_PICK_RADIUS_M: f32 = 7.0;

/// Whether engineers can repair module `m`: a standing or wrecked module with hit points
/// (the US Forces racks have none) below full health. A wrecked husk counts at any health.
pub fn base_module_needs_repair(m: &poz2_sim::BaseModule) -> bool {
    m.max_hp > 0.0
        && matches!(
            m.state,
            poz2_sim::BaseModuleState::Built | poz2_sim::BaseModuleState::Wrecked
        )
        && m.hp < m.max_hp - 0.5
}

/// The damaged or wrecked base module of `pid` (US Forces or British) whose pad is nearest
/// `(x, z)` within [`BASE_MODULE_PICK_RADIUS_M`]: `(module id, x, z)`.
pub fn repairable_base_module_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<(u32, f32, f32)> {
    world
        .base_modules
        .iter()
        .filter(|m| m.owner == pid && base_module_needs_repair(m))
        .map(|m| (m, m.x, m.z, xz_dist_sq(m.x, m.z, x, z)))
        .filter(|(.., d2)| *d2 <= BASE_MODULE_PICK_RADIUS_M * BASE_MODULE_PICK_RADIUS_M)
        .min_by(|a, b| a.3.total_cmp(&b.3).then(a.0.id.cmp(&b.0.id)))
        .map(|(m, sx, sz, _)| (m.id, sx, sz))
}

/// The orders a repair click on base module `module_id` sends: every selected engineer
/// squad of `pid` repairs it (`SimCommand::RepairBaseModule`); nothing for other squads.
pub fn base_module_repair_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    module_id: u32,
) -> Vec<SimCommand> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid && s.role == SquadRole::Pioneer && s.models > 0 && !s.retreating
            })
        })
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|squad_id| SimCommand::RepairBaseModule {
            squad_id,
            module_id,
        })
        .collect()
}

/// World XZ of every living model. `models` is the alive count; a recorded hp of
/// `<= 0` drops that soldier. A missing slot stands on the squad anchor.
fn alive_model_positions(
    squad_x: f32,
    squad_z: f32,
    models: u32,
    model_hps: &[f32],
    slot_offsets: &[(f32, f32)],
) -> Vec<(f32, f32)> {
    let mut out = Vec::with_capacity(models as usize);
    for mi in 0..models as usize {
        if model_hps.get(mi).is_some_and(|hp| *hp <= 0.0) {
            continue;
        }
        let (ox, oz) = slot_offsets.get(mi).copied().unwrap_or((0.0, 0.0));
        out.push((squad_x + ox, squad_z + oz));
    }
    out
}

/// Living models plus the squad anchor, so a click on the banner or any one soldier hits.
fn squad_sample_xz(
    squad_x: f32,
    squad_z: f32,
    models: u32,
    model_hps: &[f32],
    slot_offsets: &[(f32, f32)],
) -> Vec<(f32, f32)> {
    let mut pts = alive_model_positions(squad_x, squad_z, models, model_hps, slot_offsets);
    if pts.is_empty() {
        return pts;
    }
    let on_anchor = pts.iter().any(|&(px, pz)| {
        let dx = px - squad_x;
        let dz = pz - squad_z;
        dx * dx + dz * dz <= 1.0e-8
    });
    if !on_anchor {
        pts.push((squad_x, squad_z));
    }
    pts
}

fn xz_dist_sq(ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    let dx = ax - bx;
    let dz = az - bz;
    dx * dx + dz * dz
}

/// Closest squared distance when `point` lies inside `radius` of any sample.
fn xz_hit_dist_sq(points: &[(f32, f32)], x: f32, z: f32, radius: f32) -> Option<f32> {
    let r2 = radius * radius;
    let mut best: Option<f32> = None;
    for &(px, pz) in points {
        let d2 = xz_dist_sq(px, pz, x, z);
        if d2 <= r2 && best.map(|b| d2 < b).unwrap_or(true) {
            best = Some(d2);
        }
    }
    best
}

/// Squared distance from `point` to the ray. `dir` need not be unit length.
/// `None` when the closest point on the ray is behind the origin.
fn ray_distance_sq(origin: Vec3, dir: Vec3, point: Vec3) -> Option<f32> {
    let len_sq = dir.length_squared();
    if len_sq <= 1.0e-8 {
        return None;
    }
    let dir = dir / len_sq.sqrt();
    let t = (point - origin).dot(dir);
    if t < 0.0 {
        return None;
    }
    Some((origin + dir * t).distance_squared(point))
}

fn ray_hit_dist_sq(origin: Vec3, dir: Vec3, points: &[Vec3], radius: f32) -> Option<f32> {
    let r2 = radius * radius;
    let mut best: Option<f32> = None;
    for &point in points {
        let Some(d2) = ray_distance_sq(origin, dir, point) else {
            continue;
        };
        if d2 <= r2 && best.map(|b| d2 < b).unwrap_or(true) {
            best = Some(d2);
        }
    }
    best
}

fn screen_rect_contains(min_x: f32, max_x: f32, min_y: f32, max_y: f32, x: f32, y: f32) -> bool {
    x >= min_x && x <= max_x && y >= min_y && y <= max_y
}

/// Short move behind a tank's nose. Forward is `(sin yaw, cos yaw)`, matching the sim.
fn vehicle_should_reverse(facing_yaw: f32, from_x: f32, from_z: f32, to_x: f32, to_z: f32) -> bool {
    let dx = to_x - from_x;
    let dz = to_z - from_z;
    let dist_sq = dx * dx + dz * dz;
    if !(dist_sq > 1.0e-6 && dist_sq <= REVERSE_MAX_DISTANCE * REVERSE_MAX_DISTANCE) {
        return false;
    }
    let inv = dist_sq.sqrt().recip();
    let forward_x = facing_yaw.sin();
    let forward_z = facing_yaw.cos();
    (dx * inv) * forward_x + (dz * inv) * forward_z < REVERSE_BEHIND_DOT
}

fn ground_move_command(
    squad_id: SquadId,
    role: SquadRole,
    facing_yaw: f32,
    from_x: f32,
    from_z: f32,
    to_x: f32,
    to_z: f32,
    facing: Option<f32>,
    smart_reverse: bool,
) -> SimCommand {
    // PT-27: a dragged heading is an order of its own. Backing up dropped it, so a tank sent a
    // short way behind it ended up facing wherever it had come from.
    if facing.is_none() && smart_reverse && role.is_vehicle() && vehicle_should_reverse(facing_yaw, from_x, from_z, to_x, to_z) {
        SimCommand::ReverseMove {
            squad_id,
            x: to_x,
            z: to_z,
        }
    } else {
        SimCommand::Move {
            squad_id,
            x: to_x,
            z: to_z,
            facing,
        }
    }
}

fn viewport_ray(camera: &Camera, cam_tf: &GlobalTransform, cursor: Vec2) -> Option<(Vec3, Vec3)> {
    let ray = camera.viewport_to_world(cam_tf, cursor).ok()?;
    let dir = *ray.direction;
    if dir.length_squared() <= 1.0e-8 {
        None
    } else {
        Some((ray.origin, dir))
    }
}

fn sample_aim_points(sim: &SimResource, points: &[(f32, f32)]) -> Vec<Vec3> {
    points
        .iter()
        .map(|&(x, z)| Vec3::new(x, sim.world.surface_at(x, z) + MODEL_AIM_HEIGHT, z))
        .collect()
}

/// Closest squared meters at which the click ray or the ground point meets a sample.
fn sample_hit_score(
    sim: &SimResource,
    points: &[(f32, f32)],
    radius: f32,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<(u8, f32)> {
    if points.is_empty() {
        return None;
    }
    let mut best: Option<(u8, f32)> = None;
    if let Some((origin, dir)) = ray
        && let Some(d2) = ray_hit_dist_sq(origin, dir, &sample_aim_points(sim, points), radius) {
            best = Some((0, d2));
        }
    if let Some((gx, gz)) = ground
        && let Some(d2) = xz_hit_dist_sq(points, gx, gz, radius)
            && best.map(|b| (1, d2) < b).unwrap_or(true) {
                best = Some((1, d2));
            }
    best
}

/// The enemy squad or vehicle a right click means, of those `viewer_team` sees: `(id, x, z)`
/// and its hit score. One in the fog is not there to click: the order goes to the ground, and
/// says nothing about who stands on it.
fn enemy_squad_under_click(
    sim: &SimResource,
    viewer_team: poz2_sim::TeamId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<(SquadId, f32, f32, u8, f32)> {
    let mut best: Option<(SquadId, f32, f32, u8, f32)> = None;
    for s in sim.world.squads.values() {
        if !enemy_seen_by(&sim.world, viewer_team, s) {
            continue;
        }
        let points = squad_sample_xz(s.x, s.z, s.models, &s.model_hps, &s.slot_offsets);
        let Some(score) = sample_hit_score(sim, &points, enemy_squad_hit_radius(s.role), ground, ray) else {
            continue;
        };
        if better_score(score, best.map(|(_, _, _, rank, d2)| (rank, d2))) {
            best = Some((s.id, s.x, s.z, score.0, score.1));
        }
    }
    best
}

/// [`enemy_squad_under_click`], only when the cursor is well on him and not merely near.
fn enemy_squarely_under_click(
    sim: &SimResource,
    viewer_team: poz2_sim::TeamId,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
) -> Option<(SquadId, f32, f32, u8, f32)> {
    enemy_squad_under_click(sim, viewer_team, ground, ray).filter(|&(id, _, _, rank, d2)| {
        let reach = sim.world.squads.get(&id).map_or(0.0, |s| enemy_squad_hit_radius(s.role)) * 0.6;
        rank == 0 && d2 <= reach * reach
    })
}

/// Whether `s` is a living enemy of `viewer_team` in its sight (fog, smoke, camouflage).
fn enemy_seen_by(world: &poz2_sim::SimWorld, viewer_team: poz2_sim::TeamId, s: &poz2_sim::Squad) -> bool {
    s.team != viewer_team && s.models > 0 && world.is_squad_visible_to_team(s.id, viewer_team)
}

fn better_score(score: (u8, f32), best: Option<(u8, f32)>) -> bool {
    best.map(|b| score < b).unwrap_or(true)
}

/// The selected squad that throws what the armed `mode` throws: the focused one when it has
/// such a thing, else line infantry before the rest, a gun's crew last. The aiming line starts
/// from the same squad as the throw. `None` in a mode without a throw.
pub(crate) fn throwing_squad<'a>(
    world: &'a poz2_sim::SimWorld,
    ctrl: &PlayerControlState,
    mode: PlacementMode,
) -> Option<&'a poz2_sim::Squad> {
    let can = |s: &&poz2_sim::Squad| {
        s.models > 0
            && match mode {
                PlacementMode::Grenade => can_grenade(s.role),
                PlacementMode::AtGrenade => can_at_grenade(s.role),
                PlacementMode::Smoke => can_smoke(s.role, &s.display_name),
                _ => false,
            }
    };
    let without_grenade = |s: &poz2_sim::Squad| {
        mode == PlacementMode::Grenade
            && world.players.get(s.owner as usize).is_some_and(|p| !crate::gui::role_throws_grenade(p.faction, s.role))
    };
    let focus = ctrl.focused_squad();
    let squads = ctrl.focus_order().into_iter().filter_map(|id| world.squads.get(&id)).filter(can);
    squads.min_by_key(|s| {
        (without_grenade(s), focus != Some(s.id), s.role.is_team_weapon(), s.role != SquadRole::LineInfantry)
    })
}

/// Whether a selected squad fits `pred`.
fn any_selected(sim: &SimResource, selected: &HashSet<SquadId>, pred: impl Fn(&poz2_sim::Squad) -> bool) -> bool {
    selected.iter().filter_map(|id| sim.world.squads.get(id)).any(pred)
}

fn selected_has_role(
    sim: &SimResource,
    selected: &HashSet<SquadId>,
    pred: impl Fn(SquadRole) -> bool,
) -> bool {
    selected
        .iter()
        .any(|id| sim.world.squads.get(id).is_some_and(|s| pred(s.role)))
}

/// Clearance kept between a move target and a base structure's obstacle disc.
const FOOTPRINT_CLEARANCE_M: f32 = 1.2;

/// A move target inside a base structure (HQ, barracks, depots, bunkers) is pushed to the
/// footprint edge so infantry stop beside the building instead of trying to stand in it.
/// `footprints` holds `(x, z, obstacle_radius)` for each standing structure.
fn push_out_of_footprints(footprints: &[(f32, f32, f32)], mut x: f32, mut z: f32) -> (f32, f32) {
    // Two passes settle targets that land in the overlap of neighbouring structures.
    for _ in 0..2 {
        for &(bx, bz, r) in footprints {
            let keep = r + FOOTPRINT_CLEARANCE_M;
            let dx = x - bx;
            let dz = z - bz;
            let d2 = dx * dx + dz * dz;
            if d2 < keep * keep {
                let d = d2.sqrt();
                let (nx, nz) = if d > 1e-3 {
                    (dx / d, dz / d)
                } else {
                    (0.0, -1.0)
                };
                x = bx + nx * keep;
                z = bz + nz * keep;
            }
        }
    }
    (x, z)
}

/// Whether the armed click wants a unit under it: the tactical map then snaps to the
/// nearest squad it draws, since a soldier is a pixel wide there.
pub fn armed_click_wants_unit(ctrl: &PlayerControlState) -> bool {
    use poz2_sim::AbilityTargetMode as M;
    ctrl.arm_target_weak_point
        || ctrl.mode == PlacementMode::Repair
        || ctrl
            .arm_kit_ability
            .as_ref()
            .is_some_and(|(_, _, mode, _, _)| matches!(mode, M::EnemyUnit | M::EnemyVehicle | M::FriendlyUnit))
}

/// Right-click strike resolved to a squad, a base building, or a field-defense point.
enum StrikeTarget {
    Squad(SquadId, f32, f32),
    Building(u32, f32, f32),
    /// Field defense: `AttackMove` onto the point (no per-defense attack command).
    Ground(f32, f32),
}

/// Where each of `ids` goes on a ground order to `anchor`: side by side across the dragged
/// `facing` (or along X on a plain click), 5 m apart, in order of id.
pub(crate) fn move_spread(mut ids: Vec<SquadId>, anchor: (f32, f32), facing: Option<f32>) -> Vec<(SquadId, f32, f32)> {
    ids.sort_unstable();
    let perp = facing.map_or(Vec2::X, |yaw| Vec2::new(yaw.cos(), -yaw.sin()));
    let mid = (ids.len() as f32 - 1.0) * 0.5;
    ids.into_iter()
        .enumerate()
        .map(|(i, id)| {
            let off = perp * (i as f32 - mid) * 5.0;
            (id, anchor.0 + off.x, anchor.1 + off.y)
        })
        .collect()
}

/// Like [`move_spread`], but keeps every squad's goal on passable ground on the clicked side of
/// walls, hedgerows and buildings so a multi-squad click near cover never sends a unit on a detour.
pub(crate) fn move_spread_on_world(
    world: &poz2_sim::SimWorld,
    ids: Vec<SquadId>,
    anchor: (f32, f32),
    facing: Option<f32>,
) -> Vec<(SquadId, f32, f32)> {
    move_spread(ids, anchor, facing)
        .into_iter()
        .map(|(id, x, z)| {
            let (sx, sz) = world.spread_destination_for(id, anchor, (x, z));
            (id, sx, sz)
        })
        .collect()
}

fn ground_move_for_squad(
    sim: &SimResource,
    squad_id: SquadId,
    x: f32,
    z: f32,
    facing: Option<f32>,
) -> SimCommand {
    let footprints: Vec<(f32, f32, f32)> = sim
        .world
        .buildings
        .iter()
        .filter(|b| b.hp > 0.0)
        .map(|b| (b.x, b.z, poz2_sim::building_obstacle_radius(b.kind)))
        .collect();
    let (x, z) = push_out_of_footprints(&footprints, x, z);
    // A formation spread near the edge never sends a squad off the playable map.
    let (x, z) = clamp_order_target(&sim.world, x, z);
    match sim.world.squads.get(&squad_id) {
        Some(sq) => ground_move_command(
            squad_id,
            sq.role,
            sq.facing_yaw,
            sq.x,
            sq.z,
            x,
            z,
            facing,
            crate::qol::smart_reverse(),
        ),
        None => SimCommand::Move {
            squad_id,
            x,
            z,
            facing,
        },
    }
}

/// M86: the box (length, width; m) `sq` walks its Creeping Barrage along: the retail box of its
/// kit's ability ([`poz2_sim::SimWorld::creep_box`]), 30 by 8 m for the Katyusha and 40 by 8 m
/// for the Walking Stuka, or the 30 m walk of a launcher whose kit has none. The preview drew
/// 28 m for them all.
pub fn creeping_barrage_box(world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad) -> (f32, f32) {
    // The ability the order activates (`SimCommand::CreepingBarrage`).
    world
        .squad_kit(sq)
        .and_then(|kit| {
            kit.abilities_of(poz2_sim::AbilityArchetype::BarrageCreeping)
                .min_by_key(|a| (a.vet_required, a.gates.len()))
        })
        .and_then(|a| world.creep_box(sq, &a.stem))
        .unwrap_or((poz2_sim::CREEPING_BARRAGE_LENGTH_M, 2.0 * poz2_sim::CREEPING_BARRAGE_SIDE_SCATTER_M))
}

/// A click-drag shorter than this aims the barrage away from the launcher instead.
const CREEP_DRAG_MIN_M: f32 = 1.5;

/// Shift+click queues these orders behind the squad's current one.
fn shift_queues_order(cmd: &SimCommand) -> bool {
    matches!(
        cmd,
        SimCommand::Move { .. }
            | SimCommand::ReverseMove { .. }
            | SimCommand::AttackMove { .. }
            | SimCommand::Capture { .. }
            | SimCommand::AttackSquad { .. }
            | SimCommand::AttackBuilding { .. }
            | SimCommand::AttackDrop { .. }
            | SimCommand::RecrewWeapon { .. }
            | SimCommand::PickupSlotItem { .. }
            | SimCommand::BoardTransport { .. }
            | SimCommand::ConstructBuilding { .. }
            | SimCommand::BuildStructure { .. }
            | SimCommand::BuildFieldDefense { .. }
            | SimCommand::BuildRetailConstruction { .. }
            | SimCommand::CreepingBarrage { .. }
            | SimCommand::Garrison { .. }
            | SimCommand::SalvageWreck { .. }
            | SimCommand::RepairBridge { .. }
            | SimCommand::CutMapWire { .. }
    )
}

/// Milestone 44: the typed [`poz2_sim::protocol::QueuedOrder`] a shift-clicked order rides
/// on (`SimCommand::QueueOrder`), for the eight orders the sim queues by target: move,
/// attack-move, reverse, capture, garrison, field defense, salvage and bridge repair.
pub fn typed_queued_order(cmd: &SimCommand) -> Option<(SquadId, poz2_sim::protocol::QueuedOrder)> {
    use poz2_sim::protocol::QueuedOrder;
    Some(match *cmd {
        SimCommand::Move { squad_id, x, z, facing } => (squad_id, QueuedOrder::Move { x, z, facing }),
        SimCommand::AttackMove { squad_id, x, z } => (squad_id, QueuedOrder::AttackMove { x, z }),
        SimCommand::ReverseMove { squad_id, x, z } => (squad_id, QueuedOrder::ReverseMove { x, z }),
        SimCommand::Capture { squad_id, point_id } => (squad_id, QueuedOrder::Capture { point_id }),
        SimCommand::Garrison { squad_id, building_id } => (squad_id, QueuedOrder::Garrison { building_id }),
        SimCommand::BuildFieldDefense { squad_id, kind, x, z, .. } => {
            (squad_id, QueuedOrder::BuildFieldDefense { kind, x, z })
        }
        SimCommand::SalvageWreck { squad_id, wreck_id } => (squad_id, QueuedOrder::SalvageWreck { wreck_id }),
        SimCommand::RepairBridge { squad_id, bridge_id } => (squad_id, QueuedOrder::RepairBridge { bridge_id }),
        _ => return None,
    })
}

/// Wrap a shift-click order so the sim runs it after the current one, as
/// `SimCommand::Queued` (the minimap's form; the sim files a `QueueOrder` in the same queue).
pub fn queue_shift_order(shift: bool, cmd: SimCommand) -> SimCommand {
    if shift && shift_queues_order(&cmd) && !matches!(cmd, SimCommand::Queued(_) | SimCommand::QueueOrder { .. }) {
        SimCommand::Queued(Box::new(cmd))
    } else {
        cmd
    }
}

/// Milestone 44 battlefield Shift+click: the eight typed orders go out as
/// `SimCommand::QueueOrder` ([`typed_queued_order`]); every other queueable order still
/// rides `SimCommand::Queued`. Without Shift the order replaces the current one.
pub fn queue_shift_order_typed(shift: bool, cmd: SimCommand) -> SimCommand {
    if !shift || matches!(cmd, SimCommand::Queued(_) | SimCommand::QueueOrder { .. }) {
        return cmd;
    }
    if let Some((squad_id, order)) = typed_queued_order(&cmd) {
        return SimCommand::QueueOrder { squad_id, order };
    }
    if shift_queues_order(&cmd) {
        SimCommand::Queued(Box::new(cmd))
    } else {
        cmd
    }
}

/// How close (m) a right click must land to a wreck's centre to salvage it.
pub const WRECK_CLICK_RADIUS_M: f32 = 3.8;
/// Extra reach (m) round a bridge deck that still counts as clicking the bridge.
pub const BRIDGE_CLICK_PAD_M: f32 = 1.5;

/// Milestone 44: what a plain right click at `(x, z)` salvages or repairs. A tank wreck
/// under the click with a selected salvager (`SimWorld::can_salvage_wrecks`) sends
/// `SimCommand::SalvageWreck`; a damaged or collapsed bridge with a selected engineer sends
/// `SimCommand::RepairBridge`. Returns the order point and the commands for the squads
/// that can do the job; the caller walks the rest of the selection there.
pub fn salvage_or_bridge_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let mut sel: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world
                .squads
                .get(id)
                .is_some_and(|s| s.owner == pid && s.models > 0 && !s.retreating)
        })
        .collect();
    sel.sort_unstable();
    let site = sel.iter().find_map(|&id| world.salvage_near(id, x, z, WRECK_CLICK_RADIUS_M));
    if let Some((wreck_id, wx, wz)) = site {
        // The weapon is for Sturmpioneers and the British only: ask for every squad.
        let cmds = sel
            .iter()
            .filter(|&&id| world.salvage_near(id, wx, wz, 0.5).is_some_and(|s| s.0 == wreck_id))
            .map(|&squad_id| SimCommand::SalvageWreck { squad_id, wreck_id })
            .collect();
        return Some((wx, wz, cmds));
    }
    let bridge = world.bridges.iter().find(|b| {
        if b.hp >= b.max_hp {
            return false;
        }
        let (a, c) = b.local(x, z);
        a.abs() <= b.half_len + BRIDGE_CLICK_PAD_M && c.abs() <= b.half_width + BRIDGE_CLICK_PAD_M
    })?;
    let cmds: Vec<SimCommand> = sel
        .iter()
        .filter(|id| world.squads.get(id).is_some_and(|s| s.role == SquadRole::Pioneer))
        .map(|&squad_id| SimCommand::RepairBridge { squad_id, bridge_id: bridge.id })
        .collect();
    (!cmds.is_empty()).then_some((bridge.x, bridge.z, cmds))
}

/// How close (m) the pointer must come to a piece of map barbed wire to pick it.
pub const WIRE_CLICK_RADIUS_M: f32 = 1.0;

/// What a right click on the barbed wire under the cursor would do (BUG-287).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireHover {
    /// A selected squad carries wire cutters and would cut it.
    Cut,
    /// The selected engineers get their wire cutters with an upgrade they lack.
    NeedsUpgrade,
}

/// The selected squads of `pid` that could be asked to cut wire, in id order.
fn wire_candidates<'a>(
    world: &'a poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &'a HashSet<SquadId>,
) -> impl Iterator<Item = SquadId> + 'a {
    sorted_selection(selected)
        .into_iter()
        .filter(move |id| world.squads.get(id).is_some_and(|s| s.owner == pid && s.models > 0 && !s.retreating))
}

/// BUG-287: a plain right click at `(x, z)` on map-placed barbed wire sends the first
/// selected squad with wire cutters to cut it ([`SimCommand::CutMapWire`]); one pair of
/// cutters is enough. Returns where the wire stands and the order; the caller walks the
/// rest of the selection there.
pub fn cut_wire_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32, SimCommand)> {
    let squad_id = wire_candidates(world, pid, selected).find(|&id| world.squad_can_cut_wire(id))?;
    let wire = world.map_wire_at(x, z, WIRE_CLICK_RADIUS_M)?;
    Some((wire.shape.x, wire.shape.z, SimCommand::CutMapWire { squad_id, prop_id: wire.prop_id }))
}

/// What the pointer says over map barbed wire at `(x, z)` with `selected` in hand.
pub fn wire_hover_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<WireHover> {
    let (mut cut, mut locked) = (false, false);
    for id in wire_candidates(world, pid, selected) {
        cut |= world.squad_can_cut_wire(id);
        locked |= world.squad_wire_cutters_locked(id);
    }
    let hover = if cut { WireHover::Cut } else { WireHover::NeedsUpgrade };
    ((cut || locked) && world.map_wire_at(x, z, WIRE_CLICK_RADIUS_M).is_some()).then_some(hover)
}

/// Seconds between two left clicks on the same squad that count as a double click.
pub const DOUBLE_CLICK_SECS: f64 = 0.40;

/// Whether a left click on `sid` at `now` completes a double click on the same squad.
pub fn is_double_click(last: Option<(f64, SquadId)>, now: f64, sid: SquadId) -> bool {
    last.is_some_and(|(t, id)| id == sid && now >= t && now - t <= DOUBLE_CLICK_SECS)
}

/// Whether two squads are the same unit type: the same retail squad blueprint, or (for
/// squads without one) the same role and name.
pub fn same_squad_type(a: &poz2_sim::Squad, b: &poz2_sim::Squad) -> bool {
    if !a.retail_squad.is_empty() || !b.retail_squad.is_empty() {
        return a.retail_squad == b.retail_squad;
    }
    a.role == b.role && a.display_name == b.display_name
}

/// Double-click selection: every selectable squad of `pid` of the same type as `sid`
/// whose position `in_view` puts on screen (the clicked squad always included).
pub fn same_type_squads_in_view(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    sid: SquadId,
    in_view: impl Fn(f32, f32) -> bool,
) -> Vec<SquadId> {
    let Some(clicked) = world.squads.get(&sid) else {
        return Vec::new();
    };
    let mut out: Vec<SquadId> = world
        .squads
        .values()
        .filter(|s| s.owner == pid && squad_world_pickable(world, s) && same_squad_type(s, clicked))
        .filter(|s| s.id == sid || in_view(s.x, s.z))
        .map(|s| s.id)
        .collect();
    out.sort_unstable();
    out
}

fn queue_shift_orders(shift: bool, cmds: Vec<SimCommand>) -> Vec<SimCommand> {
    cmds.into_iter()
        .map(|cmd| queue_shift_order_typed(shift, cmd))
        .collect()
}

/// Right-click radius around a capture-point flag: the sim's whole 10 m capture circle
/// plus a 2 m margin (Milestone 46, JD: "need to be able to queue capping objs"). At the
/// old 8.5 m a Shift+click on the circle's rim was a plain queued move: the squad walked
/// onto the circle, the move ended and the next queued order took it away before it capped.
pub const CAPTURE_CLICK_RADIUS_M: f32 = 12.0;
/// BUG-177: height (m) of the capture-point flag a right click can hit on screen: the
/// rendered pole is 10.5 m with its cloth at the top, so the pick runs a little higher.
pub const FLAG_PICK_HEIGHT_M: f32 = 11.0;
/// BUG-177: horizontal reach (m) round the pole that still counts as clicking the flag
/// (the 1.9 m cloth flies to one side of it).
pub const FLAG_PICK_RADIUS_M: f32 = 2.2;
/// BUG-177: a right-button drag must cover this many screen pixels (as well as 2.5 m of
/// ground) before it is a drag-facing order rather than a click.
pub const RMB_DRAG_MIN_PX: f32 = 12.0;
/// A right button pressed on an enemy and let go within this many pixels is a click on him.
const RMB_FLICK_PX: f32 = 36.0;

/// BUG-177 (JD: "how to shift-click to chain caps"): the capture point whose flag the view
/// ray `(origin, dir)` passes through. Clicking the cloth at the top of the 10.5 m pole
/// at a shallow camera angle lands the ground ray up to ~15 m past the flag, outside the
/// [`CAPTURE_CLICK_RADIUS_M`] circle, so without this the click was a plain move. Each
/// point is `(id, x, ground_y, z)`; the nearest flag along the ray wins.
pub fn capture_flag_on_ray(
    points: &[(PointId, f32, f32, f32)],
    origin: Vec3,
    dir: Vec3,
) -> Option<PointId> {
    if dir.y >= -1.0e-4 {
        return None;
    }
    let flat2 = dir.x * dir.x + dir.z * dir.z;
    let mut best: Option<(f32, PointId)> = None;
    for &(id, px, gy, pz) in points {
        // Ray parameters where it crosses the top and the foot of the flag.
        let t_top = (gy + FLAG_PICK_HEIGHT_M - origin.y) / dir.y;
        let t_foot = (gy - 0.5 - origin.y) / dir.y;
        if t_foot < 0.0 {
            continue;
        }
        let t_closest = if flat2 > 1.0e-8 {
            ((px - origin.x) * dir.x + (pz - origin.z) * dir.z) / flat2
        } else {
            t_top
        };
        let t = t_closest.clamp(t_top.max(0.0), t_foot);
        let hx = origin.x + dir.x * t - px;
        let hz = origin.z + dir.z * t - pz;
        if hx * hx + hz * hz > FLAG_PICK_RADIUS_M * FLAG_PICK_RADIUS_M {
            continue;
        }
        if best.is_none_or(|(bt, bid)| (t, id) < (bt, bid)) {
            best = Some((t, id));
        }
    }
    best.map(|(_, id)| id)
}

/// BUG-177: whether a right-button press-and-release is a drag-facing order: the ground
/// point moved at least 2.5 m and the pointer at least [`RMB_DRAG_MIN_PX`] pixels (a
/// press with no recorded pixel falls back to the ground test alone).
pub fn rmb_is_drag(ground_m: f32, press_px: Option<Vec2>, release_px: Option<Vec2>) -> bool {
    let far_enough = ground_m >= 2.5;
    match (press_px, release_px) {
        (Some(a), Some(b)) => far_enough && a.distance(b) >= RMB_DRAG_MIN_PX,
        _ => far_enough,
    }
}

/// Right-click radius around a dropped handheld (Bren, Sten, PIAT, ...).
const SLOT_PICKUP_CLICK_RADIUS_M: f32 = 4.2;
/// Same spacing the minimap uses when several squads share one move click.
const CLICK_FORMATION_SPACING_M: f32 = 5.0;

#[derive(Clone)]
struct ClickSquad {
    id: SquadId,
    role: SquadRole,
    #[allow(dead_code)]
    slots_used: u8,
    #[allow(dead_code)]
    slots_max: u8,
}

struct ClickPoint {
    id: PointId,
    x: f32,
    z: f32,
    owner_team: Option<u8>,
    /// The owner's meter (1.0 = fully held); below that a click on our own point recaps.
    capture_progress: f32,
}

struct ClickItem {
    id: u32,
    x: f32,
    z: f32,
}

fn formation_move_cmd(squad_id: SquadId, x: f32, z: f32, index: usize, count: usize) -> SimCommand {
    let offset = (index as f32 - (count as f32 - 1.0) * 0.5) * CLICK_FORMATION_SPACING_M;
    SimCommand::Move {
        squad_id,
        x: x + offset,
        z,
        facing: None,
    }
}

fn sorted_click_squads(squads: &[ClickSquad]) -> Vec<ClickSquad> {
    let mut squads = squads.to_vec();
    squads.sort_by_key(|s| s.id);
    squads.dedup_by_key(|s| s.id);
    squads
}

/// Nearest capture point inside [`CAPTURE_CLICK_RADIUS_M`], stable on a tie.
fn nearest_capture_point(points: &[ClickPoint], x: f32, z: f32) -> Option<&ClickPoint> {
    let radius2 = CAPTURE_CLICK_RADIUS_M * CAPTURE_CLICK_RADIUS_M;
    let mut best: Option<(f32, PointId, usize)> = None;
    for (i, pt) in points.iter().enumerate() {
        let dx = pt.x - x;
        let dz = pt.z - z;
        let d2 = dx * dx + dz * dz;
        if d2 > radius2 {
            continue;
        }
        let key = (d2, pt.id);
        if best.map(|(bd, bid, _)| key < (bd, bid)).unwrap_or(true) {
            best = Some((d2, pt.id, i));
        }
    }
    best.map(|(_, _, i)| &points[i])
}

/// Right-click near a capture point.
///
/// Neutral and enemy points: infantry (`!is_vehicle`) capture, vehicles move onto
/// the flag. A point this team already owns is a formation move for everyone.
/// `None` when the click is farther than [`CAPTURE_CLICK_RADIUS_M`] from every flag.
fn world_capture_orders(
    squads: &[ClickSquad],
    points: &[ClickPoint],
    player_team: u8,
    x: f32,
    z: f32,
) -> Option<(f32, f32, bool, Vec<SimCommand>)> {
    let pt = nearest_capture_point(points, x, z)?;
    let squads = sorted_click_squads(squads);
    if squads.is_empty() {
        return None;
    }
    // M60b: only a point we hold at 100% is a plain move; one of ours that is being
    // decapped (or refilling) is a capture order, so a Shift chain waits for the recap.
    let held = pt.owner_team == Some(player_team) && pt.capture_progress >= 0.999;
    if held {
        let count = squads.len();
        let commands = squads
            .iter()
            .enumerate()
            .map(|(i, sq)| formation_move_cmd(sq.id, pt.x, pt.z, i, count))
            .collect();
        return Some((pt.x, pt.z, false, commands));
    }
    let mut commands = Vec::new();
    let mut movers = Vec::new();
    for sq in &squads {
        if !sq.role.is_vehicle() {
            commands.push(SimCommand::Capture {
                squad_id: sq.id,
                point_id: pt.id,
            });
        } else {
            movers.push(sq.id);
        }
    }
    let count = movers.len();
    for (i, sid) in movers.into_iter().enumerate() {
        commands.push(formation_move_cmd(sid, pt.x, pt.z, i, count));
    }
    Some((pt.x, pt.z, true, commands))
}

#[cfg(test)]
fn squad_can_pickup_slot(sq: &ClickSquad, _: &ClickItem) -> bool {
    !sq.role.is_vehicle() && sq.slots_used < sq.slots_max
}

/// Milestone 47d: whether squad `squad_id` may pick up dropped slot item `item_id`, by
/// the sim's own rule ([`poz2_sim::SimWorld::slot_item_fits`]): infantry (no team weapon, sniper
/// or passenger) with the weapon slots left that the gun fills and a soldier who can take it.
pub fn squad_may_pick_up(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    squad_id: SquadId,
    item_id: u32,
) -> bool {
    let Some(item) = world.dropped_slot_items.iter().find(|d| d.id == item_id) else {
        return false;
    };
    world
        .squads
        .get(&squad_id)
        .is_some_and(|sq| sq.owner == pid && world.slot_item_fits(sq, item))
}

/// Milestone 47d: the dropped slot weapon (LMG, PTRS, Panzerschreck...) a selected squad
/// could pick up under `(x, z)`, for the retail `modal_pickup_slotitem` cursor.
pub fn slot_item_hover_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Option<(f32, f32)> {
    // M56 (BUG-119): the same item the right click takes (Lane A's `dropped_weapon_at`,
    // which skips expired drops), so the cursor and the order never disagree.
    let id = world.dropped_weapon_at(x, z, SLOT_PICKUP_CLICK_RADIUS_M)?;
    let d = world.dropped_slot_items.iter().find(|d| d.id == id)?;
    selected
        .iter()
        .any(|&sid| squad_may_pick_up(world, pid, sid, d.id))
        .then_some((d.x, d.z))
}

/// M56 (BUG-119): the right-click pickup of a dropped slot weapon. The item is Lane A's
/// [`poz2_sim::SimWorld::dropped_weapon_at`] within [`SLOT_PICKUP_CLICK_RADIUS_M`]; every
/// selected squad that may carry it gets `PickupSlotItem`, the rest walk onto it. `None`
/// when no live drop is under the click or nobody selected may carry it.
pub fn slot_pickup_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    sel_ids: &[SquadId],
    x: f32,
    z: f32,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let id = world.dropped_weapon_at(x, z, SLOT_PICKUP_CLICK_RADIUS_M)?;
    let d = world.dropped_slot_items.iter().find(|d| d.id == id)?;
    let squads: Vec<ClickSquad> = sel_ids
        .iter()
        .filter_map(|id| world.squads.get(id))
        .map(|s| ClickSquad {
            id: s.id,
            role: s.role,
            slots_used: s.weapon_slots_used,
            slots_max: s.weapon_slots_max,
        })
        .collect();
    let item = ClickItem { id: d.id, x: d.x, z: d.z };
    world_slot_pickup_orders(&squads, &[item], d.x, d.z, |sq, item| {
        squad_may_pick_up(world, pid, sq.id, item.id)
    })
}

/// M56 (BUG-119): which of a team-weapon recrew drop and a slot weapon wins a right click
/// that lands near both: the one nearer the click (the slot item on a tie, it is the
/// tighter target).
pub(crate) fn slot_pickup_beats_recrew(
    click: (f32, f32),
    slot_item: (f32, f32),
    team_weapon: Option<(f32, f32)>,
) -> bool {
    team_weapon.is_none_or(|(tx, tz)| {
        xz_dist_sq(slot_item.0, slot_item.1, click.0, click.1) <= xz_dist_sq(tx, tz, click.0, click.1)
    })
}

/// Right-click a dropped handheld. Squads `can_take` says may carry it pick it up;
/// everyone else in the selection moves onto the weapon. `None` when nobody selected
/// can carry it, or the click is farther than [`SLOT_PICKUP_CLICK_RADIUS_M`].
fn world_slot_pickup_orders(
    squads: &[ClickSquad],
    items: &[ClickItem],
    x: f32,
    z: f32,
    can_take: impl Fn(&ClickSquad, &ClickItem) -> bool,
) -> Option<(f32, f32, Vec<SimCommand>)> {
    let radius2 = SLOT_PICKUP_CLICK_RADIUS_M * SLOT_PICKUP_CLICK_RADIUS_M;
    let mut best: Option<(f32, u32, usize)> = None;
    for (i, item) in items.iter().enumerate() {
        let dx = item.x - x;
        let dz = item.z - z;
        let d2 = dx * dx + dz * dz;
        if d2 > radius2 {
            continue;
        }
        let key = (d2, item.id);
        if best.map(|(bd, bid, _)| key < (bd, bid)).unwrap_or(true) {
            best = Some((d2, item.id, i));
        }
    }
    let item = best.map(|(_, _, i)| &items[i])?;
    let squads = sorted_click_squads(squads);
    if !squads.iter().any(|sq| can_take(sq, item)) {
        return None;
    }
    let mut commands = Vec::new();
    let mut movers = Vec::new();
    for sq in &squads {
        if can_take(sq, item) {
            commands.push(SimCommand::PickupSlotItem {
                squad_id: sq.id,
                item_id: item.id,
            });
        } else {
            movers.push(sq.id);
        }
    }
    let count = movers.len();
    for (i, sid) in movers.into_iter().enumerate() {
        commands.push(formation_move_cmd(sid, item.x, item.z, i, count));
    }
    Some((item.x, item.z, commands))
}

fn aim_away_from_launcher(
    launcher_x: f32,
    launcher_z: f32,
    launcher_yaw: f32,
    aim_x: f32,
    aim_z: f32,
) -> (f32, f32) {
    let dx = aim_x - launcher_x;
    let dz = aim_z - launcher_z;
    if dx * dx + dz * dz < 0.25 {
        (launcher_yaw.sin(), launcher_yaw.cos())
    } else {
        (dx, dz)
    }
}

/// Start at the aim point and walk `length_m` ([`creeping_barrage_box`]) along the drag, or away
/// from the launcher on a click.
pub fn creeping_barrage_endpoints(
    launcher_x: f32,
    launcher_z: f32,
    launcher_yaw: f32,
    aim_x: f32,
    aim_z: f32,
    drag_end: Option<(f32, f32)>,
    length_m: f32,
) -> (f32, f32, f32, f32) {
    let (dx, dz) = if let Some((ex, ez)) = drag_end {
        let vx = ex - aim_x;
        let vz = ez - aim_z;
        if vx * vx + vz * vz >= CREEP_DRAG_MIN_M * CREEP_DRAG_MIN_M {
            (vx, vz)
        } else {
            aim_away_from_launcher(launcher_x, launcher_z, launcher_yaw, aim_x, aim_z)
        }
    } else {
        aim_away_from_launcher(launcher_x, launcher_z, launcher_yaw, aim_x, aim_z)
    };
    let len = (dx * dx + dz * dz).sqrt();
    let (ux, uz) = if len < 1.0e-4 {
        (launcher_yaw.sin(), launcher_yaw.cos())
    } else {
        (dx / len, dz / len)
    };
    (
        aim_x,
        aim_z,
        aim_x + ux * length_m,
        aim_z + uz * length_m,
    )
}

/// Peak lift of a hand-thrown grenade, Molotov, satchel, or smoke arc (metres).
pub const GRENADE_ARC_APEX_M: f32 = 3.5;

/// Samples of a parabolic throw. `y` is lift above the straight chord.
/// The endpoints sit on the ground and the midpoint rises `apex` metres.
pub fn parabolic_grenade_arc(
    from_x: f32,
    from_z: f32,
    to_x: f32,
    to_z: f32,
    samples: usize,
    apex: f32,
) -> Vec<(f32, f32, f32)> {
    let n = samples.max(2);
    let mut out = Vec::with_capacity(n);
    let last = (n - 1) as f32;
    for i in 0..n {
        let t = i as f32 / last;
        let lift = (t * std::f32::consts::PI).sin() * apex;
        out.push((
            from_x + (to_x - from_x) * t,
            lift,
            from_z + (to_z - from_z) * t,
        ));
    }
    out
}

/// True when the cursor is inside the squad's throw or barrage range.
pub fn throw_within_range(dist: f32, range: f32) -> bool {
    dist <= range.max(0.0) + 0.05
}

/// Three blast centres along a creeping-barrage corridor: start, middle, end.
pub fn creeping_barrage_stagger(sx: f32, sz: f32, ex: f32, ez: f32) -> [(f32, f32); 3] {
    [(sx, sz), ((sx + ex) * 0.5, (sz + ez) * 0.5), (ex, ez)]
}

/// One creeping-barrage order for a rocket launcher aimed at `aim`, optionally dragged.
#[allow(clippy::too_many_arguments)]
pub fn creeping_barrage_command(
    squad_id: SquadId,
    launcher_x: f32,
    launcher_z: f32,
    launcher_yaw: f32,
    aim_x: f32,
    aim_z: f32,
    drag_end: Option<(f32, f32)>,
    length_m: f32,
) -> SimCommand {
    let (start_x, start_z, end_x, end_z) =
        creeping_barrage_endpoints(launcher_x, launcher_z, launcher_yaw, aim_x, aim_z, drag_end, length_m);
    SimCommand::CreepingBarrage {
        squad_id,
        start_x,
        start_z,
        end_x,
        end_z,
    }
}

/// The first engineer or line infantry squad of `asked` ([`PlayerControlState::focus_order`]),
/// so the preview and the order agree on who lays a field defense.
pub fn defense_builder_id(world: &poz2_sim::SimWorld, asked: &[SquadId]) -> Option<SquadId> {
    asked.iter().copied().find(|id| {
        world.squads.get(id).is_some_and(|s| {
            s.role == SquadRole::Pioneer || s.role == SquadRole::LineInfantry
        })
    })
}

/// The squad of `asked` ([`PlayerControlState::focus_order`]) a `kind` order goes to: the first
/// that can raise it (BUG-276: a bunker order in a mixed selection must not go to a squad that
/// cannot build one), else [`defense_builder_id`].
pub fn defense_builder_for(
    world: &poz2_sim::SimWorld,
    asked: &[SquadId],
    kind: FieldDefenseKind,
) -> Option<SquadId> {
    asked
        .iter()
        .copied()
        .find(|id| {
            world
                .squads
                .get(id)
                .is_some_and(|s| !s.retreating && poz2_sim::squad_can_build_defense(s, kind))
        })
        .or_else(|| defense_builder_id(world, asked))
}

/// Conscripts lay sandbag walls twice as wide (`poz2_sim::CONSCRIPT_SANDBAG_HALF_LEN_M`):
/// `true` when `builder` is a Conscript squad and `kind` is sandbags.
pub fn builds_wide_sandbags(
    world: &poz2_sim::SimWorld,
    kind: FieldDefenseKind,
    builder: Option<SquadId>,
) -> bool {
    kind == FieldDefenseKind::Sandbags
        && builder
            .and_then(|id| world.squads.get(&id))
            .is_some_and(poz2_sim::lays_wide_sandbags)
}

/// Full length (m) of one sandbag piece `faction` lays: its blueprint's retail simbox
/// (BUG-079). Wehrmacht, OKW and British fences are 4.92 m, the Soviet wall 6 m, the US one 9.6 m.
pub fn sandbag_piece_len(faction: poz2_sim::Faction) -> f32 {
    let ebp = poz2_sim::defense_marker_ebp(faction, FieldDefenseKind::Sandbags);
    2.0 * poz2_sim::construction::sandbag_lines::sandbag_half_extents_for(ebp).0
}

/// Full length (m) of the sandbag piece `builder` would lay: a Conscript's wide wall, or
/// the retail piece of the builder's army.
pub fn builder_sandbag_len(world: &poz2_sim::SimWorld, builder: Option<SquadId>) -> f32 {
    if builds_wide_sandbags(world, FieldDefenseKind::Sandbags, builder) {
        return 2.0 * poz2_sim::CONSCRIPT_SANDBAG_HALF_LEN_M;
    }
    builder
        .and_then(|id| world.squads.get(&id))
        .map_or(spline_segment_spacing(FieldDefenseKind::Sandbags), |sq| {
            sandbag_piece_len(sq.origin_faction)
        })
}

/// Segments of a dragged defense line for `builder`. A sandbag line steps by the full
/// length of the piece the builder lays (a Soviet or US 9.6 m wall, a 4.92 m fence: [`builder_sandbag_len`]), so the sim's walls sit end to end
/// with no gap and no doubled-up overlap; everything else uses
/// [`compute_spline_defense_segments`].
pub fn defense_line_segments(
    world: &poz2_sim::SimWorld,
    kind: FieldDefenseKind,
    builder: Option<SquadId>,
    anchor: (f32, f32),
    cursor: (f32, f32),
) -> Vec<(f32, f32, f32)> {
    if kind == FieldDefenseKind::Sandbags {
        spline_segments_spaced(
            builder_sandbag_len(world, builder),
            anchor.0,
            anchor.1,
            cursor.0,
            cursor.1,
        )
    } else {
        compute_spline_defense_segments(kind, anchor.0, anchor.1, cursor.0, cursor.1)
    }
}

/// Row index of retail construction `ebp` in [`poz2_sim::offline_retail_constructions`]
/// (the first row naming it; shared blueprints such as razor wire share one index).
pub fn retail_construction_index(ebp: &str) -> Option<u16> {
    poz2_sim::offline_retail_constructions()
        .iter()
        .position(|row| row.spec.ebp == ebp)
        .and_then(|i| u16::try_from(i).ok())
}

/// Blueprint of [`PlacementMode::BuildRetail`] row `index`.
pub fn retail_construction_ebp(index: u16) -> Option<String> {
    poz2_sim::offline_retail_constructions()
        .get(index as usize)
        .map(|row| row.spec.ebp.clone())
}

/// The first squad of `asked` ([`PlayerControlState::focus_order`]) that builds retail
/// construction `ebp` now (its menu lists it unlocked).
pub fn retail_construction_builder(
    world: &poz2_sim::SimWorld,
    asked: &[SquadId],
    ebp: &str,
) -> Option<SquadId> {
    asked.iter().copied().find(|id| {
        world
            .squads
            .get(id)
            .is_some_and(|s| s.models > 0 && !s.retreating)
            && world
                .squad_retail_constructions(*id)
                .iter()
                .any(|v| v.spec.ebp == ebp && v.unlocked && v.simulated)
    })
}

/// The order a retail-construction placement sends: `None` when no squad of `asked` builds it.
pub fn retail_construction_command(
    world: &poz2_sim::SimWorld,
    asked: &[SquadId],
    index: u16,
    x: f32,
    z: f32,
    yaw: f32,
) -> Option<SimCommand> {
    let ebp = retail_construction_ebp(index)?;
    let squad_id = retail_construction_builder(world, asked, &ebp)?;
    Some(SimCommand::BuildRetailConstruction {
        squad_id,
        ebp,
        x,
        z,
        yaw,
    })
}

fn update_placement_preview(
    world: &poz2_sim::SimWorld,
    ctrl: &mut PlayerControlState,
    anchor: (f32, f32),
    cursor: (f32, f32),
) {
    match ctrl.mode {
        PlacementMode::BuildDefense(kind) if is_spline_defense(kind) => {
            let builder = defense_builder_for(world, &ctrl.focus_order(), kind);
            ctrl.defense_drag_segments = defense_line_segments(world, kind, builder, anchor, cursor);
            ctrl.building_drag_preview = None;
        }
        // An S-mine field previews its four squares along the drag.
        PlacementMode::BuildDefense(FieldDefenseKind::SMineField) => {
            let builder = defense_builder_id(world, &ctrl.focus_order())
                .and_then(|id| world.squads.get(&id))
                .map(|s| (s.x, s.z));
            let yaw = smine_field_yaw(anchor, cursor, builder);
            ctrl.defense_drag_segments = smine_field_squares(anchor, yaw);
            ctrl.building_drag_preview = None;
        }
        // A cache snaps onto the strategic point it will stand on.
        PlacementMode::BuildDefense(kind) if kind.is_resource_cache() => {
            let pid = defense_builder_id(world, &ctrl.focus_order())
                .and_then(|id| world.squads.get(&id))
                .map_or(0, |s| s.owner);
            ctrl.building_drag_preview = cache_placement(world, pid, anchor.0, anchor.1)
                .ok()
                .map(|(x, z)| (x, z, 0.0));
            ctrl.defense_drag_segments.clear();
        }
        PlacementMode::Build(_)
        | PlacementMode::BuildDefense(_)
        | PlacementMode::BuildRetail(_)
        | PlacementMode::DeploySws(_) => {
            let yaw = building_drag_yaw(anchor.0, anchor.1, cursor.0, cursor.1);
            ctrl.building_drag_preview = Some((anchor.0, anchor.1, yaw));
            ctrl.defense_drag_segments.clear();
        }
        _ => {}
    }
}

/// Milestone 46 (JD: "Engineers dont build the additional barbed wire laid, just 1 of a
/// series"): the commands for a dragged line of `segments` (anchor first).
///
/// Without Shift every segment goes down as a blueprint at once. Each plain order
/// replaces the one before, so the segments go out far end first and the builder's order
/// ends on the anchor segment; when he finishes it the sim walks him on to the next
/// unfinished segment of the line (`SimWorld::m46_continue_defense_line`).
///
/// With Shift the segments queue in line order behind the current order as
/// `SimCommand::Queued`, which keeps each segment's line yaw (the typed
/// `QueuedOrder::BuildFieldDefense` has none and would turn every segment to face the
/// squad).
pub fn defense_line_commands(
    squad_id: SquadId,
    kind: FieldDefenseKind,
    segments: &[(f32, f32, f32)],
    shift: bool,
) -> Vec<SimCommand> {
    let cmd = |&(x, z, yaw): &(f32, f32, f32)| SimCommand::BuildFieldDefense { squad_id, kind, x, z, yaw };
    if shift {
        segments.iter().map(|s| SimCommand::Queued(Box::new(cmd(s)))).collect()
    } else {
        segments.iter().rev().map(cmd).collect()
    }
}

/// A supply truck's headquarters refused for want of open ground.
const SWS_NO_ROOM_TEXT: &str = "Not enough open ground here";

fn commit_placement_drag(
    keys: &ButtonInput<KeyCode>,
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    anchor: (f32, f32),
    cursor: (f32, f32),
) {
    let (ax, az) = anchor;
    let (cx, cz) = cursor;
    ctrl.human_playing_team0 = true;
    // BUG-245 (M66b): a British emplacement, Forward Assembly or slit trench outside
    // friendly territory is refused here with the reason, and stays armed for another
    // click (the sim refuses it too).
    // BUG-275 (M69): so is a base building outside the base sector.
    if let Some(block) = placement_territory_block(&sim.world, sim.local_player_id, ctrl.mode, ax, az) {
        ctrl.refusal_flash = Some((block.text(), TARGET_BLOCK_FLASH_SECS));
        ctrl.defense_drag_segments.clear();
        ctrl.building_drag_preview = None;
        return;
    }
    match ctrl.mode {
        PlacementMode::Build(kind) if !engineer_may_place(kind) => {}
        PlacementMode::Build(kind) => {
            // `SimCommand::BuildStructure` is `{ kind, x, z }` — no yaw field.
            // `building_drag_preview` carries facing while the button is held.
            // Shift keeps the ghost up and queues the placement behind the current order.
            let shift = shift_held(keys);
            sim.issue_player_commands(&[queue_shift_order_typed(
                shift,
                SimCommand::BuildStructure { kind, x: ax, z: az },
            )]);
        }
        PlacementMode::BuildDefense(kind) if kind.is_resource_cache() => {
            let pid = sim.local_player_id;
            match cache_placement(&sim.world, pid, ax, az) {
                Ok((x, z)) => {
                    if let Some(squad_id) = defense_builder_id(&sim.world, &ctrl.focus_order()) {
                        sim.issue_player_commands(&[queue_shift_order_typed(
                            shift_held(keys),
                            SimCommand::BuildFieldDefense {
                                squad_id,
                                kind,
                                x,
                                z,
                                yaw: 0.0,
                            },
                        )]);
                        ctrl.order_ping = Some((x, z, 0.9, false));
                    }
                }
                Err(block) => {
                    // Refused away from an eligible friendly point: say why at the cursor
                    // and keep the cache armed for another click.
                    ctrl.cache_site_flash = Some((block, TARGET_BLOCK_FLASH_SECS));
                    ctrl.defense_drag_segments.clear();
                    ctrl.building_drag_preview = None;
                    return;
                }
            }
        }
        PlacementMode::BuildDefense(kind) => {
            let builder = defense_builder_for(&sim.world, &ctrl.focus_order(), kind);
            if let Some(squad_id) = builder {
                let shift = shift_held(keys);
                if kind == FieldDefenseKind::SMineField {
                    let from = sim.world.squads.get(&squad_id).map(|s| (s.x, s.z));
                    let yaw = smine_field_yaw((ax, az), (cx, cz), from);
                    sim.issue_player_commands(&[queue_shift_order_typed(
                        shift,
                        SimCommand::BuildFieldDefense {
                            squad_id,
                            kind,
                            x: ax,
                            z: az,
                            yaw,
                        },
                    )]);
                } else if is_spline_defense(kind) {
                    let segments =
                        defense_line_segments(&sim.world, kind, builder, (ax, az), (cx, cz));
                    sim.issue_player_commands(&defense_line_commands(squad_id, kind, &segments, shift));
                } else {
                    let yaw = building_drag_yaw(ax, az, cx, cz);
                    sim.issue_player_commands(&[queue_shift_order_typed(
                        shift,
                        SimCommand::BuildFieldDefense {
                            squad_id,
                            kind,
                            x: ax,
                            z: az,
                            yaw,
                        },
                    )]);
                }
            }
        }
        PlacementMode::BuildRetail(index) => {
            let yaw = building_drag_yaw(ax, az, cx, cz);
            if let Some(cmd) =
                retail_construction_command(&sim.world, &ctrl.focus_order(), index, ax, az, yaw)
            {
                sim.issue_player_commands(&[queue_shift_order_typed(shift_held(keys), cmd)]);
                ctrl.order_ping = Some((ax, az, 0.9, false));
            }
        }
        PlacementMode::DeploySws(kind) => {
            if !sim.world.base_building_placement_ok(sim.local_player_id, kind, ax, az) {
                ctrl.refusal_flash = Some((SWS_NO_ROOM_TEXT, TARGET_BLOCK_FLASH_SECS));
                ctrl.building_drag_preview = None;
                return;
            }
            if let Some(squad) = sws_truck_to_send(&sim.world, sim.local_player_id, &ctrl.selected) {
                let yaw = building_drag_yaw(ax, az, cx, cz);
                // The sim drives it there, turns it and sets it up.
                sim.issue_player_commands(&[SimCommand::SendSwsTruck { squad_id: squad, kind, x: ax, z: az, yaw }]);
                ctrl.order_ping = Some((ax, az, 0.9, false));
            }
        }
        _ => {}
    }
    ctrl.defense_drag_segments.clear();
    ctrl.building_drag_preview = None;
    // One truck sets up one headquarters: Shift has nothing to repeat there.
    if !shift_held(keys) || matches!(ctrl.mode, PlacementMode::DeploySws(_)) {
        ctrl.mode = PlacementMode::Normal;
        ctrl.build_submenu = BuildSubmenu::None;
    }
}

fn handle_structure_placement_drag(
    mouse: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    world_hit: Option<Vec3>,
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
) {
    let cursor = world_hit.map(|hit| (hit.x, hit.z));
    let buttons = [MouseButton::Left, MouseButton::Right];
    if mouse.any_just_pressed(buttons) {
        if let Some(cursor) = cursor {
            ctrl.placement_drag_anchor = Some(cursor);
            update_placement_preview(&sim.world, ctrl, cursor, cursor);
        }
    } else if mouse.any_pressed(buttons)
        && let (Some(anchor), Some(cursor)) = (ctrl.placement_drag_anchor, cursor) {
            update_placement_preview(&sim.world, ctrl, anchor, cursor);
        }
    if mouse.any_just_released(buttons)
        && let Some(anchor) = ctrl.placement_drag_anchor.take() {
            let cursor = cursor.unwrap_or(anchor);
            if mouse.just_released(MouseButton::Right) && !is_facing_stroke(anchor, cursor) {
                clear_placement_preview(ctrl);
                ctrl.mode = PlacementMode::Normal;
                return;
            }
            commit_placement_drag(keys, sim, ctrl, anchor, cursor);
        }
}

/// Click-and-drag a directional smoke bombing run: press sets the run's start, the drag
/// points its heading, release sends `SimCommand::UseDirectionalCommanderAbility`. A
/// refused line (its middle in an HQ base sector) flashes the reason and stays armed.
fn handle_smoke_run_aim(
    mouse: &ButtonInput<MouseButton>,
    world_hit: Option<Vec3>,
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    sfx: &mut MessageWriter<GameSfx>,
    slot: u8,
) {
    let cursor = world_hit.map(|hit| (hit.x, hit.z));
    if mouse.just_pressed(MouseButton::Left) {
        if let Some(cursor) = cursor {
            ctrl.smoke_run_drag_start = Some(cursor);
            ctrl.smoke_run_drag_end = Some(cursor);
        }
    } else if mouse.pressed(MouseButton::Left) && ctrl.smoke_run_drag_start.is_some()
        && let Some(cursor) = cursor {
            ctrl.smoke_run_drag_end = Some(cursor);
        }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let released_at = ctrl.smoke_run_drag_end.take();
    let Some(start) = ctrl.smoke_run_drag_start.take() else {
        return;
    };
    let end = cursor.or(released_at).unwrap_or(start);
    let cmd = smoke_run_command(slot, start, end);
    let SimCommand::UseDirectionalCommanderAbility {
        start_x,
        start_z,
        end_x,
        end_z,
        ..
    } = cmd
    else {
        return;
    };
    let (mx, mz) = ((start_x + end_x) * 0.5, (start_z + end_z) * 0.5);
    let pid = sim.local_player_id;
    if let Some(block) =
        offmap_target_block(&sim.world, pid, PlacementMode::RetailCommanderAbility(slot), mx, mz)
    {
        ctrl.target_block_flash = Some((block, TARGET_BLOCK_FLASH_SECS));
        sfx.write(GameSfx::UiClick);
        return;
    }
    ctrl.human_playing_team0 = true;
    sfx.write(GameSfx::CommanderIl2);
    sim.issue_player_commands(&[cmd]);
    ctrl.order_ping = Some((mx, mz, 0.9, true));
    ctrl.mode = PlacementMode::Normal;
}

/// Milestone 55 (BUG-096): click-drag a directional air strike. Press sets the target (the
/// corridor's centre), the drag sets the flight heading, release sends
/// `SimCommand::CallOffMapDirectional`. A refused target flashes the reason and stays armed.
/// A recon sweep is aimed the same way, or with two clicks ([`recon_aim_step`]).
fn handle_directional_air_strike_aim(
    mouse: &ButtonInput<MouseButton>,
    world_hit: Option<Vec3>,
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    sfx: &mut MessageWriter<GameSfx>,
    slot: u8,
) {
    let cursor = world_hit.map(|hit| (hit.x, hit.z));
    let pid = sim.local_player_id;
    let (pressed, held, released) = (
        mouse.just_pressed(MouseButton::Left),
        mouse.pressed(MouseButton::Left),
        mouse.just_released(MouseButton::Left),
    );
    let outcome = if sim.world.ability_is_directional_recon(pid, slot) {
        recon_aim_step(&sim.world, pid, ctrl, slot, (pressed, held, released), cursor)
    } else {
        air_strike_aim_step(&sim.world, pid, ctrl, slot, pressed, held, released, cursor)
    };
    match outcome {
        AirStrikeAimOutcome::Pending => {}
        AirStrikeAimOutcome::Blocked(block) => {
            ctrl.target_block_flash = Some((block, TARGET_BLOCK_FLASH_SECS));
            sfx.write(GameSfx::UiClick);
        }
        AirStrikeAimOutcome::Fire(cmd) => {
            if let SimCommand::CallOffMapDirectional { x, z, .. } = cmd {
                ctrl.order_ping = Some((x, z, 0.9, true));
            }
            ctrl.human_playing_team0 = true;
            sfx.write(GameSfx::CommanderIl2);
            sim.issue_player_commands(&[cmd]);
            ctrl.mode = PlacementMode::Normal;
        }
    }
}

/// Click or click-drag a creeping barrage. Shift keeps the mode and queues the order.
fn handle_creeping_barrage_aim(
    mouse: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    world_hit: Option<Vec3>,
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
) {
    let cursor = world_hit.map(|hit| (hit.x, hit.z));
    if mouse.just_pressed(MouseButton::Left) {
        if let Some(cursor) = cursor {
            ctrl.placement_drag_anchor = Some(cursor);
            ctrl.creeping_drag_start = Some(cursor);
            ctrl.creeping_drag_end = Some(cursor);
        }
    } else if mouse.pressed(MouseButton::Left) && ctrl.creeping_drag_start.is_some()
        && let Some(cursor) = cursor {
            ctrl.creeping_drag_end = Some(cursor);
        }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let released_at = ctrl.creeping_drag_end.take();
    ctrl.creeping_drag_start = None;
    let cursor = cursor.or(released_at);
    let Some(anchor) = ctrl.placement_drag_anchor.take().or(cursor) else {
        return;
    };
    let cursor = cursor.unwrap_or(anchor);
    let drag_len_sq = (cursor.0 - anchor.0).powi(2) + (cursor.1 - anchor.1).powi(2);
    let drag_end = if drag_len_sq >= CREEP_DRAG_MIN_M * CREEP_DRAG_MIN_M {
        Some(cursor)
    } else {
        None
    };
    let mut ids: Vec<SquadId> = ctrl
        .selected
        .iter()
        .copied()
        .filter(|id| {
            sim.world
                .squads
                .get(id)
                .is_some_and(|s| s.role == SquadRole::RocketArtillery && s.models > 0)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let shift = shift_held(keys);
    let mut cmds = Vec::new();
    let mut ping = None;
    let mut too_close = false;
    for squad_id in ids {
        let Some(sq) = sim.world.squads.get(&squad_id) else {
            continue;
        };
        let cmd = creeping_barrage_command(
            squad_id,
            sq.x,
            sq.z,
            sq.facing_yaw,
            anchor.0,
            anchor.1,
            drag_end,
            creeping_barrage_box(&sim.world, sq).0,
        );
        // Milestone 55 (BUG-108): a launcher whose first salvo would land inside its
        // retail minimum range keeps its order back.
        if let SimCommand::CreepingBarrage { start_x, start_z, .. } = &cmd
            && sim
                .world
                .unit_barrage_range_bounds(squad_id, None)
                .is_some_and(|(min, _)| min > 0.0 && xz_dist_sq(sq.x, sq.z, *start_x, *start_z) < min * min)
        {
            too_close = true;
            continue;
        }
        if ping.is_none()
            && let SimCommand::CreepingBarrage {
                start_x, start_z, ..
            } = &cmd
            {
                ping = Some((*start_x, *start_z));
            }
        cmds.push(queue_shift_order_typed(shift, cmd));
    }
    if cmds.is_empty() && too_close {
        // Every launcher is too close: stay armed and say why.
        ctrl.min_range_flash = MIN_RANGE_FLASH_SECS;
        return;
    }
    if !cmds.is_empty() {
        ctrl.human_playing_team0 = true;
        sim.issue_player_commands(&cmds);
        if let Some((x, z)) = ping {
            ctrl.order_ping = Some((x, z, 0.9, true));
        }
    }
    if !shift {
        ctrl.mode = PlacementMode::Normal;
    }
}

/// BUG-090: the AI Copilot hotkey and the AFK auto-takeover clock, once a frame before
/// [`handle_player_rts_input`].
///
/// The clock runs only in live play: a seat in a running, unpaused match the local player
/// commands, with no lobby, loading screen, Options or keybind modal, replay or result in
/// front of it. Any input [`afk_input_activity`] counts restarts it.
#[allow(clippy::too_many_arguments)]
pub fn update_ai_copilot_clock(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut motion: MessageReader<bevy::input::mouse::MouseMotion>,
    mut wheel: MessageReader<bevy::input::mouse::MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    keybinds: Res<KeybindConfig>,
    mut sfx: MessageWriter<GameSfx>,
    replay: Option<Res<crate::lobby::ReplayPlaybackState>>,
    options: Option<Res<crate::lobby::GameOptions>>,
    bridge: Option<Res<crate::SessionPeerBridge>>,
) {
    let replay_active = crate::gui::replay_playback_active(replay.as_deref());
    let sample = AfkInputSample {
        cursor: windows.single().ok().and_then(|w| w.cursor_position()),
        motion_px: motion.read().map(|ev| ev.delta.length()).sum(),
        wheel: wheel.read().any(|ev| ev.x != 0.0 || ev.y != 0.0),
        key_down: keys.get_pressed().next().is_some() || keys.get_just_pressed().next().is_some(),
        button_down: mouse.get_pressed().next().is_some() || mouse.get_just_pressed().next().is_some(),
        orders_issued: PLAYER_ORDERS_ISSUED.load(std::sync::atomic::Ordering::Relaxed),
    };
    let activity = afk_input_activity(&mut ctrl.ai_copilot, &sample);
    let typing = chat.as_deref().is_some_and(|c| c.typing);
    let menu_open = lobby
        .as_deref()
        .is_some_and(|l| l.open || l.loading_visible)
        || keybinds.modal_open;
    let local_pid = sim.local_player_id;
    let has_seat = sim.world.players.get(local_pid as usize).is_some();
    let frame = AiCopilotFrame {
        dt: time.delta_secs(),
        activity,
        live: has_seat
            && !sim.paused
            && !replay_active
            && !menu_open
            && sim.world.winner_team.is_none()
            && ctrl.human_playing_team0,
        takeover_on: sim.world.is_ai_takeover(local_pid),
        afk_timeout_secs: {
            let ranked = bridge
                .as_deref()
                .is_some_and(|b| b.is_attached() && b.is_playing_ranked());
            options.as_deref().map_or(
                Some(poz2_sim::match_play::ai_takeover::AI_TAKEOVER_AFK_DEFAULT_SECS),
                |o| o.afk_takeover_timeout_secs_for_match(ranked),
            )
        },
        toggle_pressed: has_seat
            && !typing
            && !menu_open
            && !replay_active
            && keybinds.just_pressed(KeyAction::ToggleAiTakeover, &keys),
    };
    if let Some(cmd) = ai_copilot_step(&mut ctrl.ai_copilot, frame) {
        if frame.toggle_pressed {
            sfx.write(GameSfx::UiClick);
        }
        sim.issue_local_commands(&[cmd]);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn handle_player_rts_input(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&Camera, &GlobalTransform, &mut RtsCamera)>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut keybinds: ResMut<KeybindConfig>,
    mut sfx: MessageWriter<GameSfx>,
    replay: Option<Res<crate::lobby::ReplayPlaybackState>>,
    alerts: Option<Res<crate::gui::UnderAttackAlerts>>,
    pause_menu: Option<Res<crate::gui::PauseMenuState>>,
    (rack_badges, unit_lib, options): (
        Option<Res<crate::usf_rack::RackBadgeRects>>,
        Option<Res<crate::units::UnitRenderLibrary>>,
        Option<Res<crate::GameOptions>>,
    ),
    interp: Option<ResMut<crate::SimPoseInterpolation>>,
) {
    let rack_badge_at = |cursor: Option<Vec2>| rack_badges.as_deref().and_then(|b| b.at(cursor));
    // Watching a replay: the camera, selection and HUD stay live, but no order is sent.
    let replay_active = crate::gui::replay_playback_active(replay.as_deref());
    // Milestone 39 AI Copilot: the hotkey toggle and the AFK clock run in
    // [`update_ai_copilot_clock`] (BUG-090), just before this system.
    ctrl.target_block_hover = None;
    ctrl.cache_site_hover = None;
    ctrl.territory_hover = None;
    if let Some((_, _, ref mut ttl, _)) = ctrl.order_ping {
        *ttl -= time.delta_secs();
        if *ttl <= 0.0 {
            ctrl.order_ping = None;
        }
    }

    let went = interp.map(|mut i| std::mem::take(&mut i.hand_overs)).unwrap_or_default();
    follow_recrews(&sim.world, sim.local_player_id, &mut ctrl, went.into_iter().chain(crate::hand_overs(&sim.world)));
    // Gone squads drop out, and so do walk-on call-ins still outside the battlefield
    // (control groups, squad cards and hotkeys included): they take no orders until in.
    ctrl.selected
        .retain(|id| sim.world.squads.get(id).is_some_and(|s| squad_selectable(&sim.world, s)));
    // BUG-143: an inspected enemy that died or slipped into the fog drops out.
    {
        let pid = sim.local_player_id;
        prune_enemy_inspection(&sim.world, pid, &mut ctrl);
    }
    if ctrl.selected.is_empty() {
        ctrl.build_submenu = BuildSubmenu::None;
    }
    // The squad picked out of the group died or was left out, or there is no group any more.
    // One picked for the old group must not come back with the next.
    if ctrl.selected.len() < 2 || ctrl.picked_squad().is_none() {
        ctrl.subselection_focus = None;
    }
    if ctrl.selected_building.is_some_and(|bid| {
        !sim.world
            .buildings
            .iter()
            .any(|b| b.id == bid && building_selectable(b))
    }) {
        ctrl.selected_building = None;
    }
    crate::control_groups::prune(&sim.world, sim.local_player_id, &mut ctrl);
    retain_m26_world_selection(&sim.world, &mut ctrl);
    // Attack Ground stays armed only while a selected squad can fire at the ground.
    if ctrl.mode == PlacementMode::AttackGround
        && !selection_can_attack_ground(&sim.world, &ctrl.selected)
    {
        ctrl.mode = PlacementMode::Normal;
    }
    if aim_mode_is_orphaned(&sim, &ctrl) {
        clear_placement_preview(&mut ctrl);
        ctrl.mode = PlacementMode::Normal;
    }
    // PT-25: a drag whose button is no longer down was never finished (the chat line, a
    // menu or an aimed ability took its release). It must not linger into the next click.
    if !mouse.pressed(MouseButton::Left) && !mouse.just_released(MouseButton::Left) {
        ctrl.drag_start = None;
        ctrl.drag_current = None;
    }
    if !mouse.pressed(MouseButton::Right) && !mouse.just_released(MouseButton::Right) {
        ctrl.rmb_drag = None;
    }
    if ctrl.arm_radio_beacon
        && (ctrl.mode != PlacementMode::Normal
            || !selection_has_pathfinder(&sim.world, sim.local_player_id, &ctrl.selected))
    {
        ctrl.arm_radio_beacon = false;
    }
    if ctrl.arm_base_artillery.is_some() && ctrl.mode != PlacementMode::Normal {
        ctrl.arm_base_artillery = None;
    }
    // M66b: an armed emplacement ability follows its emplacement's selection.
    if let Some((defense_id, _)) = ctrl.arm_emplacement_ability
        && (ctrl.mode != PlacementMode::Normal
            || ctrl.selected_defense != Some(defense_id)
            || british_gun_emplacement(&sim.world, sim.local_player_id, Some(defense_id)).is_none())
    {
        ctrl.arm_emplacement_ability = None;
    }
    if ctrl.arm_building_rally
        && (ctrl.mode != PlacementMode::Normal
            || building_rally_command(
                &sim.world,
                sim.local_player_id,
                ctrl.selected_building,
                !ctrl.selected.is_empty(),
                0.0,
                0.0,
            )
            .is_none())
    {
        ctrl.arm_building_rally = false;
    }
    if ctrl.arm_tripwire_flare
        && (ctrl.mode != PlacementMode::Normal
            || tripwire_flare_squads(&sim.world, sim.local_player_id, &ctrl.selected).is_empty())
    {
        ctrl.arm_tripwire_flare = false;
    }
    if ctrl.arm_target_weak_point
        && (ctrl.mode != PlacementMode::Normal
            || target_weak_point_squads(&sim.world, sim.local_player_id, &ctrl.selected)
                .is_empty())
    {
        ctrl.arm_target_weak_point = false;
    }
    if ctrl.arm_kit_ability.is_some()
        && (ctrl.mode != PlacementMode::Normal
            || !kit_arm_still_valid(&sim.world, sim.local_player_id, &ctrl))
    {
        disarm_kit_ability(&mut ctrl);
    }
    ctrl.vault_hover = None;
    ctrl.wire_hover = None;
    ctrl.recrew_hover = None;
    ctrl.rack_hover = false;
    if replay_active {
        if ctrl.mode != PlacementMode::Normal {
            clear_placement_preview(&mut ctrl);
            ctrl.mode = PlacementMode::Normal;
        }
        disarm_click_abilities(&mut ctrl);
        ctrl.rmb_drag = None;
        ctrl.build_submenu = BuildSubmenu::None;
    }

    if chat.as_deref().is_some_and(|c| c.typing)
        || lobby.as_deref().is_some_and(|l| l.open)
        || keybinds.modal_open
        || pause_menu.as_deref().is_some_and(|p| p.input_frozen)
    {
        // BUG-225: the pause menu, or a paused match, takes no orders: drop any drag.
        ctrl.rmb_drag = None;
        ctrl.drag_start = None;
        ctrl.drag_current = None;
        return;
    }

    let local_pid = sim.local_player_id;
    if keys.just_pressed(KeyCode::KeyP)
        && !ctrl_held(&keys)
        && !keybinds.key_is_taken(KeyCode::KeyP)
    {
        ctrl.human_playing_team0 = !ctrl.human_playing_team0;
    }

    // Clear selection / cancel mode. BUG-225: Esc itself belongs to the pause menu
    // (`gui::handle_pause_menu` backs out of targeting, then opens the menu); a
    // Clear Selection rebound to another key keeps this chain, and never opens the main
    // menu (that left a multiplayer session).
    if keybinds.just_pressed(KeyAction::ClearSelection, &keys) && !keys.just_pressed(KeyCode::Escape) {
        if disarm_click_abilities(&mut ctrl) {
        } else if ctrl.mode != PlacementMode::Normal {
            clear_placement_preview(&mut ctrl);
            ctrl.mode = PlacementMode::Normal;
        } else if ctrl.show_tactical_map {
            ctrl.show_tactical_map = false;
        } else if ctrl.build_submenu != BuildSubmenu::None {
            ctrl.build_submenu = BuildSubmenu::None;
        } else if !ctrl.selected.is_empty()
            || ctrl.selected_building.is_some()
            || ctrl.selected_abandoned_weapon.is_some()
            || ctrl.selected_wreck.is_some()
            || ctrl.selected_house.is_some()
            || ctrl.selected_beacon.is_some()
            || enemy_inspection_active(&ctrl)
        {
            ctrl.selected.clear();
            ctrl.selected_building = None;
            ctrl.selected_beacon = None;
            ctrl.subselection_focus = None;
            ctrl.selected_abandoned_weapon = None;
            ctrl.selected_wreck = None;
            ctrl.selected_house = None;
            clear_enemy_inspection(&mut ctrl);
        }
    }

    // [Delete] cancels the selected unfinished building or field defense for a full
    // refund, or scuttles selected finished sandbags / wire (the HUD Cancel button too). In a
    // finished building it takes the unit that was queued last out of the queue.
    if keybinds.just_pressed(KeyAction::CancelProduction, &keys) && !replay_active && ctrl.selected.is_empty() {
        let queued = ctrl.selected_building.and_then(|id| last_queued(&sim.world, local_pid, id));
        if let Some(target) =
            m26_cancel_target(&sim.world, local_pid, ctrl.selected_building, ctrl.selected_defense)
        {
            sim.issue_player_commands(&[target.command()]);
            ctrl.selected_building = None;
            ctrl.selected_defense = None;
            ctrl.selected_beacon = None;
            sfx.write(GameSfx::UiClick);
        // M68b (BUG-259): on a selected own beacon it starts (or cancels) its scuttle.
        } else if let Some(cmd) =
            queued.or_else(|| crate::radio_beacons::beacon_delete_key_command(&sim.world, local_pid, ctrl.selected_beacon))
        {
            sim.issue_player_commands(&[cmd]);
            sfx.write(GameSfx::UiClick);
        }
    }

    // Toggle Tactical Map (` or Numpad 0 by default)
    if keybinds.just_pressed(KeyAction::ToggleTacticalMap, &keys)
        || keybinds.just_pressed(KeyAction::ToggleTacticalMapAlt, &keys)
    {
        ctrl.show_tactical_map = !ctrl.show_tactical_map;
    }

    // BUG-089: Tab with a lone transport (or one of its passengers) selected steps
    // through the transport and the squads riding in it.
    let tab = keybinds.just_pressed(KeyAction::CycleSubSelection, &keys);
    let back = keybinds.cycles_focus_back(&keys);
    if tab && let Some(next) = transport_tab_next(&sim.world, local_pid, &ctrl.selected) {
        select_only_squad(&mut ctrl, next);
        sfx.write(GameSfx::UiClick);
    } else if (tab || back) && ctrl.selected.len() > 1 {
        // From the squad the card shows to the next one of the group, or back with Shift.
        ctrl.cycle_focus(tab);
        sfx.write(GameSfx::UiClick);
    } else if (tab || back) && let Some(next) = building_tab_next(&sim.world, local_pid, &ctrl, tab) {
        crate::control_groups::select_structure(&mut ctrl, next);
        sfx.write(GameSfx::UiClick);
    }

    // Select HQ / Tier 1..4 Buildings (F1..F5 by default) — right-clicking ground sets rally point!
    // M75 (BUG-422): each key selects its tab's building for this army (`gui::base_tabs`):
    // a British F3 is the Company Command Post.
    let local_faction = sim.world.players.get(local_pid as usize).map(|p| p.faction);
    let base_hotkeys = [
        KeyAction::SelectHq,
        KeyAction::SelectTier1,
        KeyAction::SelectTier2,
        KeyAction::SelectTier3,
        KeyAction::SelectTier4,
    ];
    for (index, act) in base_hotkeys.into_iter().enumerate() {
        if local_faction.is_some_and(|f| crate::gui::fob_tab(f) == Some(index)) {
            if keybinds.just_pressed(act, &keys) && select_forward_base(&sim.world, local_pid, &mut ctrl) {
                sfx.write(GameSfx::UiClick);
            }
            continue;
        }
        let Some(kind) = local_faction.and_then(|f| crate::gui::base_tab_building(f, index)) else {
            continue;
        };
        if keybinds.just_pressed(act, &keys)
            && let Some(b) = sim
                .world
                .buildings
                .iter()
                .find(|b| b.owner == local_pid && b.kind == kind && b.is_complete())
            {
                ctrl.selected.clear();
                // A Forward Assembly picked with F4 would keep the card.
                ctrl.subselection_focus = None;
                ctrl.selected_defense = None;
                ctrl.selected_beacon = None;
                ctrl.selected_abandoned_weapon = None;
                ctrl.selected_wreck = None;
                ctrl.selected_house = None;
                ctrl.selected_building = Some(b.id);
                ctrl.build_submenu = BuildSubmenu::None;
                ctrl.mode = PlacementMode::Normal;
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::UiClick);
            }
    }

    // Idle & All Vehicle / Infantry selection shortcuts (Alt+/, Alt+., Alt+, for builders,
    // Ctrl+/, Ctrl+.). An idle key tapped twice glides the camera to the squad it picked.
    let mut pan_to: Option<(f32, f32)> = None;
    for (act, kind) in [
        (KeyAction::NextIdleVehicle, IdleKind::Vehicle),
        (KeyAction::NextIdleInfantry, IdleKind::Infantry),
        (KeyAction::NextIdleBuilder, IdleKind::Builder),
    ] {
        if keybinds.just_pressed(act, &keys)
            && let Some((x, z)) = next_idle_tap(&sim.world, local_pid, &mut ctrl, kind, time.elapsed_secs_f64())
        {
            ctrl.camera_glide = Some(CameraGlide::to(x, z));
        }
    }
    if keybinds.just_pressed(KeyAction::AllVehicles, &keys) {
        ctrl.selected = sim
            .world
            .squads
            .values()
            .filter(|s| {
                s.owner == local_pid
                    && s.role.is_vehicle()
                    && s.models > 0
                    && squad_selectable(&sim.world, s)
            })
            .map(|s| s.id)
            .collect();
        ctrl.subselection_focus = None;
        crate::control_groups::clear_structures(&mut ctrl);
        ctrl.human_playing_team0 = true;
    }
    if keybinds.just_pressed(KeyAction::AllInfantry, &keys) {
        ctrl.selected = sim
            .world
            .squads
            .values()
            .filter(|s| {
                s.owner == local_pid
                    && !s.role.is_vehicle()
                    && s.models > 0
                    && squad_selectable(&sim.world, s)
            })
            .map(|s| s.id)
            .collect();
        ctrl.subselection_focus = None;
        crate::control_groups::clear_structures(&mut ctrl);
        ctrl.human_playing_team0 = true;
    }

    // [Space] Jump camera straight to the newest local-team battlefield event, or to the
    // squad of the newest "[!] <Squad> under attack!" alert when that is newer (retail
    // "Jump to Last Event").
    if keybinds.just_pressed(KeyAction::JumpToEvent, &keys) {
        let local_team = sim
            .world
            .players
            .get(local_pid as usize)
            .map(|p| p.team)
            .unwrap_or(0);
        let event = sim
            .world
            .events
            .iter()
            .rev()
            .find(|e| e.team == local_team && !alerts.as_deref().is_some_and(|a| a.is_retreat_event(e.id)))
            .map(|e| (e.tick, e.x, e.z));
        let alert = alerts.as_deref().and_then(|a| a.jump_target(&sim.world));
        if let Some(spot) = last_event_jump_target(event, alert) {
            pan_to = Some(spot);
            sfx.write(GameSfx::UiClick);
        }
    }

    // Primary unit order hotkeys (mappable via KeybindConfig!).
    // One press runs one order. A shared chord must not also queue a second ability,
    // and the command card's production keys (Q/W/E/R/A/…) stay in the GUI click path.
    // A key the command card shows on a tile was that tile's press (#126).
    let orders_open = !replay_active && !ctrl.card_took_key;
    // With an occupied house or fighting position selected, Retreat is for the squad inside. The
    // card shows its tile then; a key Retreat has of its own beside that does it too.
    let garrison_out = orders_open
        && keybinds.order_chord(KeyAction::Retreat).is_some_and(|chord| chord.just_pressed(&keys))
        && crate::qol::take_command_of_garrison(&sim.world, local_pid, &mut ctrl);
    if !ctrl.selected.is_empty() && orders_open {
        let mut hotkey_used = false;
        if !hotkey_used && keybinds.just_pressed(KeyAction::AttackMove, &keys) {
            hotkey_used = true;
            ctrl.mode = PlacementMode::AttackMove;
            sfx.write(GameSfx::UiClick);
        }
        // `G` does nothing unless a selected squad can fire at the ground.
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::AttackGround, &keys)
            && selection_can_attack_ground(&sim.world, &ctrl.selected)
        {
            hotkey_used = true;
            ctrl.mode = PlacementMode::AttackGround;
            sfx.write(GameSfx::UiClick);
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::ReverseDrive, &keys)
            && any_selected(&sim, &ctrl.selected, can_reverse)
        {
            hotkey_used = true;
            ctrl.mode = PlacementMode::ReverseMove;
            sfx.write(GameSfx::UiClick);
        }
        if !hotkey_used && keybinds.just_pressed(KeyAction::Stop, &keys) {
            hotkey_used = true;
            let cmds: Vec<SimCommand> = ctrl
                .selected
                .iter()
                .copied()
                .map(|squad_id| SimCommand::Stop { squad_id })
                .collect();
            sim.issue_player_commands(&cmds);
        }
        if !hotkey_used && (garrison_out || keybinds.just_pressed(KeyAction::Retreat, &keys)) {
            hotkey_used = true;
            ctrl.human_playing_team0 = true;
            let cmds: Vec<SimCommand> = ctrl
                .selected
                .iter()
                .copied()
                .filter(|id| {
                    sim.world
                        .squads
                        .get(id)
                        .is_some_and(manual_retreat_allowed)
                })
                .map(|squad_id| SimCommand::Retreat { squad_id })
                .collect();
            if !cmds.is_empty() {
                sfx.write(GameSfx::UnitRetreat);
                sim.issue_player_commands(&cmds);
            }
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::Reinforce, &keys)
            && selected_has_role(&sim, &ctrl.selected, can_reinforce)
        {
            hotkey_used = true;
            ctrl.human_playing_team0 = true;
            let mut ids: Vec<SquadId> = ctrl
                .selected
                .iter()
                .copied()
                .filter(|id| {
                    sim.world
                        .squads
                        .get(id)
                        .is_some_and(|s| can_reinforce(s.role))
                })
                .collect();
            ids.sort_unstable();
            ids.dedup();
            let cmds: Vec<SimCommand> = ids
                .into_iter()
                .map(|squad_id| SimCommand::Reinforce { squad_id })
                .collect();
            if !cmds.is_empty() {
                sfx.write(GameSfx::UiClick);
                sim.issue_player_commands(&cmds);
            }
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::PrimaryBuildMenu, &keys)
            && ctrl.selected.iter().any(|id| crate::gui::opens_production_buildings(&sim.world, *id))
        {
            hotkey_used = true;
            ctrl.build_submenu = if ctrl.build_submenu == BuildSubmenu::Primary {
                BuildSubmenu::None
            } else {
                BuildSubmenu::Primary
            };
            sfx.write(GameSfx::UiClick);
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::SecondaryBuildMenu, &keys)
            && ctrl.selected.iter().any(|id| crate::gui::opens_field_defenses(&sim.world, *id))
        {
            hotkey_used = true;
            ctrl.build_submenu = if ctrl.build_submenu == BuildSubmenu::Secondary {
                BuildSubmenu::None
            } else {
                BuildSubmenu::Secondary
            };
            sfx.write(GameSfx::UiClick);
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::ThrowGrenade, &keys)
            && selected_has_role(&sim, &ctrl.selected, can_grenade)
        {
            hotkey_used = true;
            ctrl.mode = PlacementMode::Grenade;
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::ThrowAtGrenade, &keys)
            && selected_has_role(&sim, &ctrl.selected, can_at_grenade)
        {
            hotkey_used = true;
            ctrl.mode = PlacementMode::AtGrenade;
        }
        if !hotkey_used
            && keybinds.just_pressed(KeyAction::Oorah, &keys)
            && selected_has_role(&sim, &ctrl.selected, can_oorah)
        {
            let mut ids: Vec<SquadId> = ctrl
                .selected
                .iter()
                .copied()
                .filter(|id| sim.world.squads.get(id).is_some_and(|s| can_oorah(s.role)))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            let cmds: Vec<SimCommand> = ids
                .into_iter()
                .map(|squad_id| SimCommand::ActivateOorah { squad_id })
                .collect();
            if !cmds.is_empty() {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::EventCue);
                sim.issue_player_commands(&cmds);
            }
        }
        // The stance chip's click, on a key.
        if !hotkey_used && keybinds.just_pressed(KeyAction::CycleStance, &keys) {
            hotkey_used = true;
            let squads = crate::attack_stance::stance_selection(&sim.world, local_pid, &ctrl.selected);
            let cmds = crate::attack_stance::stance_cycle_commands(&sim.world, &squads);
            if !cmds.is_empty() {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::UiClick);
                sim.issue_player_commands(&cmds);
            }
        }
        // Retail CoH2: D unloads infantry riding in the selected transport.
        if !hotkey_used && keybinds.just_pressed(KeyAction::UnloadTransport, &keys) {
            let local_team = sim
                .world
                .players
                .get(local_pid as usize)
                .map(|p| p.team)
                .unwrap_or(0);
            let view = board_click_view(&sim);
            let mut ids: Vec<SquadId> = ctrl.selected.iter().copied().collect();
            ids.sort_unstable();
            let mut cmds = unload_commands(&ids, &view, local_team);
            // And the squads that sit in a house come out of it.
            cmds.extend(leave_building_commands(&sim.world, local_pid, &ctrl.selected));
            if !cmds.is_empty() {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::UiClick);
                sim.issue_player_commands(&cmds);
            }
        }
    }

    // Control groups 0..9: Ctrl assigns, Shift adds, Alt moves, the number alone selects, and
    // tapped twice it glides the camera there.
    if let Some((gnum, is_assign)) = keybinds.control_group_just_pressed(&keys) {
        if is_assign {
            crate::control_groups::assign(&sim.world, local_pid, &mut ctrl, gnum);
        } else {
            let double = keybinds.control_group_is_double_tap(gnum, time.elapsed_secs_f64());
            let middle = crate::control_groups::recall(&sim.world, local_pid, &mut ctrl, gnum, double);
            if let Some((x, z)) = middle.filter(|_| double) {
                ctrl.camera_glide = Some(CameraGlide::to(x, z));
            }
        }
    } else if let Some(gnum) = keybinds.control_group_added_to(&keys) {
        crate::control_groups::add(&sim.world, local_pid, &mut ctrl, gnum);
    } else if options.is_some_and(|o| o.distinct_tactical_pings) && ping_selector_hotkey(&keys).is_some() {
        // With that option on, `Alt+1..4` choose the kind of ping and are no group's.
    } else if let Some(gnum) = keybinds.control_group_moved_to(&keys) {
        crate::control_groups::steal(&sim.world, local_pid, &mut ctrl, gnum);
    }

    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((camera, cam_tf, mut rts_cam)) = cameras.single_mut() else {
        return;
    };
    // Camera spots: Ctrl + the key saves the view, the key alone jumps back to it.
    if let Some((slot, save)) = keybinds.camera_spot_just_pressed(&keys) {
        let seed = sim.world.seed;
        if save {
            ctrl.camera_spots[slot] = Some(CameraSpot::of(&rts_cam, seed));
            sfx.write(GameSfx::UiClick);
        } else if ctrl.camera_spots[slot].is_some_and(|spot| spot.recall(&mut rts_cam, seed)) {
            ctrl.camera_glide = None;
            sfx.write(GameSfx::UiClick);
        }
    }
    if let Some((px, pz)) = pan_to {
        rts_cam.focus.x = px;
        rts_cam.focus.z = pz;
        ctrl.camera_glide = None;
    }
    if let Some(glide) = ctrl.camera_glide.take() {
        // The player's own panning always wins.
        let panning = crate::camera::keyboard_pan_axes(Some(&keybinds), &keys, replay_active) != (0.0, 0.0);
        if !panning {
            ctrl.camera_glide = glide.step(&mut rts_cam, time.delta_secs());
        }
    }

    // Over the open tactical map every aimed order goes to the point under the cursor
    // there; its plain clicks are `tactical_map_orders`' business.
    let on_map = ctrl.map_cursor.is_some();
    let mut world_hit = match ctrl.map_cursor {
        Some((x, z)) => Some(Vec3::new(x, sim.world.surface_at(x, z), z)),
        None => cursor_world_pos(window, camera, cam_tf, &sim),
    };
    let mut pointer_blocked = (ctrl.ui_pointer_busy || ctrl.map_pan.is_some()) && !on_map;
    if let Some((x, z)) =
        follow_aim_stroke(&mut ctrl, &mouse, world_hit.map(|hit| (hit.x, hit.z)), pointer_blocked)
        && aim_stroke_start(&ctrl).is_some()
    {
        world_hit = Some(Vec3::new(x, sim.world.surface_at(x, z), z));
        pointer_blocked = false;
    }
    ctrl.hover_world = world_hit;
    ctrl.hover_low = window
        .cursor_position()
        .filter(|_| !on_map && !pointer_blocked)
        .and_then(|cursor| viewport_ray(camera, cam_tf, cursor))
        .and_then(|ray| crate::structure_pick::under_ray(Known::of(&sim), unit_lib.as_deref(), ray));
    ctrl.pointer_off_map = !pointer_blocked
        && window.cursor_position().is_some()
        && world_hit.is_none_or(|hit| !inside_playable(&sim.world, hit.x, hit.z));
    // Low-cover vault and recrew hints follow the cursor while infantry is selected.
    if let Some(hit) = world_hit.filter(|_| {
        !on_map
            && !ctrl.ui_pointer_busy
            && !ctrl.selected.is_empty()
            && ctrl.mode == PlacementMode::Normal
            && !replay_active
    }) {
        let cursor = window.cursor_position();
        ctrl.rack_hover = crate::usf_rack::pickup_hover(
            &sim.world,
            local_pid,
            &ctrl.selected,
            Some((hit.x, hit.z)),
            cursor.and_then(|c| viewport_ray(camera, cam_tf, c)),
            rack_badge_at(cursor),
        );
        ctrl.recrew_hover = recrew_hover_target(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z);
        if ctrl.recrew_hover.is_none() {
            ctrl.wire_hover = wire_hover_target(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z);
        }
        if ctrl.recrew_hover.is_none() && ctrl.wire_hover != Some(WireHover::Cut) {
            // BUG-230: the cursor ray picks a fence or sandbag wall up to its top rail.
            let ray = window.cursor_position().and_then(|c| viewport_ray(camera, cam_tf, c));
            ctrl.vault_hover =
                vault_order_for_ray_click(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z, ray)
                    .map(|(target, _)| target);
        }
    }
    // The raw ground point still picks squads and buildings under the cursor.
    let select_hit = world_hit;
    // What a refused ability click is tested against (PT-25).
    let click_ground = select_hit.map(|hit| (hit.x, hit.z));
    let click_ray = window
        .cursor_position()
        .filter(|_| !on_map)
        .and_then(|c| viewport_ray(camera, cam_tf, c));
    // BUG-166: a click off the playable map orders nothing (no move, capture, attack-move,
    // queue, rally, ability or build); on the map orders stay 2 m inside its edge.
    let world_hit = world_hit.and_then(|hit| {
        order_target_on_map(&sim.world, hit.x, hit.z).map(|(x, z)| Vec3::new(x, hit.y, z))
    });
    if ctrl.pointer_off_map
        && ctrl.mode != PlacementMode::Normal
        && mouse.any_just_released([MouseButton::Left, MouseButton::Right])
    {
        call_off_drawn_line(&mut ctrl);
    }
    // Milestone 55 (BUG-108): aiming a barrage or rifle grenade inside its minimum range.
    ctrl.min_range_hover = !pointer_blocked
        && world_hit.is_some_and(|hit| cursor_inside_min_range(&sim.world, local_pid, &ctrl, hit.x, hit.z));
    // Aiming an off-map barrage or drop: say in red why the point under the cursor refuses.
    if !pointer_blocked {
        ctrl.target_block_hover = world_hit
            .and_then(|hit| offmap_target_block(&sim.world, local_pid, ctrl.mode, hit.x, hit.z));
        // Placing a cache: say in red why the point under the cursor refuses it.
        ctrl.cache_site_hover = match ctrl.mode {
            PlacementMode::BuildDefense(kind) if kind.is_resource_cache() => world_hit
                .and_then(|hit| cache_placement(&sim.world, local_pid, hit.x, hit.z).err()),
            _ => None,
        };
        // BUG-245 (M66b): a British emplacement, Forward Assembly or slit trench ghost
        // outside friendly territory says so in red.
        let mode = ctrl.mode;
        ctrl.territory_hover = world_hit
            .and_then(|hit| placement_territory_block(&sim.world, local_pid, mode, hit.x, hit.z));
    }

    let build_placing = matches!(
        ctrl.mode,
        PlacementMode::Build(_)
            | PlacementMode::BuildDefense(_)
            | PlacementMode::BuildRetail(_)
            | PlacementMode::DeploySws(_)
    );
    // The truck this headquarters was for is gone or no longer selected.
    if matches!(ctrl.mode, PlacementMode::DeploySws(_))
        && sws_truck_to_send(&sim.world, local_pid, &ctrl.selected).is_none()
    {
        clear_placement_preview(&mut ctrl);
        ctrl.mode = PlacementMode::Normal;
        return;
    }
    // (A creeping barrage holds its own drag in the same anchor.)
    if !build_placing
        && ctrl.mode != PlacementMode::CreepingBarrage
        && (ctrl.placement_drag_anchor.is_some()
            || !ctrl.defense_drag_segments.is_empty()
            || ctrl.building_drag_preview.is_some())
    {
        clear_placement_preview(&mut ctrl);
    }

    // Ignore world clicks while the pointer is over the HUD or the minimap.
    // `handle_minimap_interactions` runs earlier in this Update chain and sets
    // `ui_pointer_busy` when the cursor is on the minimap or tacmap, so a
    // right-click there is the minimap order and not also a ground move.
    // A structure drag that already started still has to preview and commit, and so does a
    // selection box or a facing drag (PT-25: a box let go over the HUD selected nothing).
    let drag_under_way =
        ctrl.mode == PlacementMode::Normal && (ctrl.drag_start.is_some() || ctrl.rmb_drag.is_some());
    if pointer_blocked && ctrl.placement_drag_anchor.is_none() && !drag_under_way {
        return;
    }

    // Special targeting modes (Building placement, Field Defenses, Attack Move/Ground, Reverse, Repair, Grenades, Commander!)
    if ctrl.mode != PlacementMode::Normal {
        // A headquarters truck's site is faced by a right-button drag too, so there the
        // right button puts the placement away only when it is let go without one.
        if mouse.just_pressed(MouseButton::Right) && !matches!(ctrl.mode, PlacementMode::DeploySws(_)) {
            clear_placement_preview(&mut ctrl);
            ctrl.mode = PlacementMode::Normal;
            return;
        }
        // PT-25: a plain click (no stroke) the ability turns down, on another own squad,
        // selects that squad. `mode` is still set after the release only when it was refused.
        let stroke_from = ctrl
            .placement_drag_anchor
            .or(ctrl.air_strike_drag_start)
            .or(ctrl.smoke_run_drag_start);
        let plain_release = mouse.just_released(MouseButton::Left)
            && !shift_held(&keys)
            && stroke_from
                .zip(click_ground)
                .is_some_and(|(from, to)| !is_facing_stroke(from, to));
        if build_placing {
            let mode = ctrl.mode;
            handle_structure_placement_drag(&mouse, &keys, world_hit, &mut sim, &mut ctrl);
            if plain_release && ctrl.mode == mode {
                switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray);
            }
            return;
        }
        if ctrl.mode == PlacementMode::CreepingBarrage {
            handle_creeping_barrage_aim(&mouse, &keys, world_hit, &mut sim, &mut ctrl);
            if plain_release && ctrl.mode == PlacementMode::CreepingBarrage {
                switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray);
            }
            return;
        }
        if let PlacementMode::RetailCommanderAbility(slot) = ctrl.mode
            // BUG-140: a loitering strike is a plain circular click, never a drag.
            && loiter_slot_radius(&sim.world, local_pid, slot).is_none()
        {
            // Milestone 55 (BUG-096): a directional air strike is aimed by click-drag.
            // Issue #87: and so is a recon sweep.
            if sim.world.ability_is_directional_air_strike(local_pid, slot).is_some()
                || sim.world.ability_is_directional_recon(local_pid, slot)
            {
                let mode = ctrl.mode;
                handle_directional_air_strike_aim(&mouse, world_hit, &mut sim, &mut ctrl, &mut sfx, slot);
                if plain_release && ctrl.mode == mode && !ctrl.recon_tail_set {
                    switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray);
                }
                return;
            }
            if is_smoke_run_slot(&sim.world, local_pid, slot) {
                let mode = ctrl.mode;
                handle_smoke_run_aim(&mouse, world_hit, &mut sim, &mut ctrl, &mut sfx, slot);
                if plain_release && ctrl.mode == mode {
                    switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray);
                }
                return;
            }
        }
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(hit) = world_hit {
                ctrl.human_playing_team0 = true;
                // A refused off-map point keeps the ability armed and flashes the reason
                // instead of failing silently.
                if let Some(block) =
                    offmap_target_block(&sim.world, local_pid, ctrl.mode, hit.x, hit.z)
                {
                    if switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) {
                        return;
                    }
                    ctrl.target_block_flash = Some((block, TARGET_BLOCK_FLASH_SECS));
                    sfx.write(GameSfx::UiClick);
                    return;
                }
                match ctrl.mode {
                    PlacementMode::AttackMove => {
                        // Milestone 39: `A`-click on a visible enemy demolition charge
                        // shoots it (the first penetrating hit sets it off).
                        let demo_cmds = attack_demo_charge_commands(
                            &sim.world,
                            local_pid,
                            &ctrl.selected,
                            hit.x,
                            hit.z,
                        );
                        // `A`-click on a downed team weapon: shoot it until it breaks.
                        let wreck = abandoned_weapon_at(&sim.world, hit.x, hit.z)
                            .map(|w| (w.id, w.x, w.z));
                        let wreck_cmds = wreck.map(|(id, _, _)| {
                            attack_abandoned_weapon_commands(&sim.world, local_pid, &ctrl.selected, id)
                        });
                        // `A`-click on an abandoned enemy vehicle: destroy it before
                        // the enemy recrews it.
                        let abandoned = attack_abandoned_vehicle_order(
                            &sim.world,
                            local_pid,
                            &ctrl.selected,
                            hit.x,
                            hit.z,
                        );
                        // Milestone 55 (BUG-106): `A`-click on a neutral sandbag wall,
                        // wire or tank trap (or an enemy defense): shoot it until it breaks.
                        let defense = attack_field_defense_order(
                            &sim.world,
                            local_pid,
                            &ctrl.selected,
                            hit.x,
                            hit.z,
                        );
                        if !demo_cmds.is_empty() {
                            sim.issue_player_commands(&demo_cmds);
                            ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                        } else if let (Some((_, wx, wz)), Some(cmds)) =
                            (wreck, wreck_cmds.filter(|c| !c.is_empty()))
                        {
                            sim.issue_player_commands(&cmds);
                            ctrl.order_ping = Some((wx, wz, 0.9, true));
                        } else if let Some((vx, vz, cmds)) = abandoned {
                            sim.issue_player_commands(&cmds);
                            ctrl.order_ping = Some((vx, vz, 0.9, true));
                        } else if let Some((dx, dz, cmd)) = defense {
                            sim.issue_player_commands(&[cmd]);
                            ctrl.order_ping = Some((dx, dz, 0.9, true));
                        } else {
                            let cmds: Vec<SimCommand> = ctrl
                                .selected
                                .iter()
                                .copied()
                                .map(|squad_id| SimCommand::AttackMove {
                                    squad_id,
                                    x: hit.x,
                                    z: hit.z,
                                })
                                .collect();
                            sim.issue_player_commands(&cmds);
                            ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                        }
                    }
                    PlacementMode::AttackGround => {
                        let cmds = attack_ground_commands(&sim.world, &ctrl.selected, hit.x, hit.z);
                        if !cmds.is_empty() {
                            sim.issue_player_commands(&cmds);
                            ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                        }
                    }
                    PlacementMode::ReverseMove => {
                        let mut ids: Vec<SquadId> = ctrl
                            .selected
                            .iter()
                            .copied()
                            .filter(|id| {
                                sim.world
                                    .squads
                                    .get(id)
                                    .is_some_and(can_reverse)
                            })
                            .collect();
                        ids.sort_unstable();
                        ids.dedup();
                        let cmds: Vec<SimCommand> = ids
                            .into_iter()
                            .map(|squad_id| SimCommand::ReverseMove {
                                squad_id,
                                x: hit.x,
                                z: hit.z,
                            })
                            .collect();
                        if !cmds.is_empty() {
                            sim.issue_player_commands(&cmds);
                            ctrl.order_ping = Some((hit.x, hit.z, 0.9, false));
                        }
                    }
                    PlacementMode::Repair => {
                        let target_tank = sim
                            .world
                            .squads
                            .values()
                            .filter(|s| {
                                s.team == sim.world.players[local_pid as usize].team
                                    && s.role.is_vehicle()
                                    && s.models > 0
                            })
                            .map(|s| {
                                let dx = s.x - hit.x;
                                let dz = s.z - hit.z;
                                (s.id, dx * dx + dz * dz)
                            })
                            .filter(|&(_, d2)| d2 <= 10.0 * 10.0)
                            .min_by(|a, b| {
                                a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
                            });
                        if target_tank.is_none() {
                            if let Some((hx, hz, cmds)) =
                                hq_repair_commands(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z)
                            {
                                sim.issue_player_commands(&cmds);
                                ctrl.order_ping = Some((hx, hz, 0.9, true));
                            } else if let Some((mid, mx, mz)) =
                                repairable_base_module_at(&sim.world, local_pid, hit.x, hit.z)
                            {
                                // A damaged or wrecked US Forces / British base module.
                                let cmds = base_module_repair_commands(
                                    &sim.world,
                                    local_pid,
                                    &ctrl.selected,
                                    mid,
                                );
                                if !cmds.is_empty() {
                                    sim.issue_player_commands(&cmds);
                                    ctrl.order_ping = Some((mx, mz, 0.9, true));
                                }
                            }
                        }
                        if let Some((tid, _)) = target_tank {
                            let cmds: Vec<SimCommand> = ctrl
                                .selected
                                .iter()
                                .copied()
                                .filter(|id| {
                                    sim.world
                                        .squads
                                        .get(id)
                                        .is_some_and(|s| s.role == SquadRole::Pioneer)
                                })
                                .map(|squad_id| SimCommand::RepairVehicle {
                                    squad_id,
                                    target_squad_id: tid,
                                })
                                .collect();
                            sim.issue_player_commands(&cmds);
                        }
                    }
                    PlacementMode::Smoke => {
                        if let Some(sid) = throwing_squad(&sim.world, &ctrl, ctrl.mode).map(|s| s.id) {
                            sim.issue_player_commands(&[SimCommand::ThrowSmoke {
                                squad_id: sid,
                                x: hit.x,
                                z: hit.z,
                            }]);
                        }
                    }
                    PlacementMode::Grenade => {
                        if let Some(sid) = throwing_squad(&sim.world, &ctrl, ctrl.mode).map(|s| s.id) {
                            // Milestone 55 (BUG-108): a rifle grenade inside its retail
                            // minimum range stays armed and says why.
                            if sim.world.squads.get(&sid).is_some_and(|sq| {
                                let min = rifle_grenade_min_range_for(&sim.world, local_pid, sq);
                                min > 0.0 && xz_dist_sq(sq.x, sq.z, hit.x, hit.z) < min * min
                            }) {
                                if switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) {
                                    return;
                                }
                                ctrl.min_range_flash = MIN_RANGE_FLASH_SECS;
                                sfx.write(GameSfx::UiClick);
                                return;
                            }
                            sfx.write(GameSfx::UnitMolotov);
                            sim.issue_player_commands(&[SimCommand::ThrowGrenade {
                                squad_id: sid,
                                x: hit.x,
                                z: hit.z,
                            }]);
                        }
                    }
                    PlacementMode::AtGrenade => {
                        if let Some(sid) = throwing_squad(&sim.world, &ctrl, ctrl.mode).map(|s| s.id) {
                            sfx.write(GameSfx::UnitAtGrenade);
                            sim.issue_player_commands(&[SimCommand::ThrowAtGrenade {
                                squad_id: sid,
                                x: hit.x,
                                z: hit.z,
                            }]);
                        }
                    }
                    PlacementMode::Build(_)
                    | PlacementMode::BuildDefense(_)
                    | PlacementMode::BuildRetail(_)
                    | PlacementMode::DeploySws(_) => {}
                    PlacementMode::CommanderAbility(ability) => {
                        if matches!(
                            ability,
                            CommanderAbilityKind::Il2ReconSmoke
                                | CommanderAbilityKind::Il2SturmovikRun
                        ) {
                            sfx.write(GameSfx::CommanderIl2);
                        } else {
                            sfx.write(GameSfx::EventCue);
                        }
                        sim.issue_player_commands(&[SimCommand::UseCommanderAbility {
                            ability,
                            x: hit.x,
                            z: hit.z,
                        }]);
                    }
                    PlacementMode::RetailCommanderAbility(slot) => {
                        let aircraft = sim
                            .world
                            .active_retail_commander(sim.local_player_id)
                            .and_then(|c| c.doctrine().get(slot as usize).copied())
                            .is_some_and(|row| {
                                let path = row.rgd_path;
                                [
                                    "il-2", "il2", "stuka", "strafe", "bomb", "p47", "typhoon",
                                    "air",
                                ]
                                .iter()
                                .any(|w| path.contains(w))
                            });
                        sfx.write(if aircraft {
                            GameSfx::CommanderIl2
                        } else {
                            GameSfx::EventCue
                        });
                        sim.issue_player_commands(&[SimCommand::UseRetailCommanderAbility {
                            slot,
                            x: hit.x,
                            z: hit.z,
                        }]);
                    }
                    PlacementMode::CreepingBarrage => {}
                    PlacementMode::Normal => {}
                }
                ctrl.mode = PlacementMode::Normal;
            }
            return;
        }
        return;
    }

    // Armed retail kit ability (Milestone 23): ground click, unit click or click-drag
    // line fires `SimCommand::ActivateSquadAbility`; right click disarms.
    if ctrl.arm_kit_ability.is_some() {
        let cursor = world_hit.map(|hit| (hit.x, hit.z));
        let outcome = kit_aim_step(
            &sim.world,
            local_pid,
            &mut ctrl,
            mouse.just_pressed(MouseButton::Left),
            mouse.pressed(MouseButton::Left),
            mouse.just_released(MouseButton::Left),
            mouse.just_pressed(MouseButton::Right),
            cursor,
        );
        match outcome {
            KitAimOutcome::Fire(cmd) => {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::EventCue);
                if let SimCommand::ActivateSquadAbility {
                    target_x, target_z, ..
                } = &cmd
                {
                    ctrl.order_ping = Some((*target_x, *target_z, 0.9, true));
                }
                sim.issue_player_commands(&[cmd]);
                return;
            }
            KitAimOutcome::FireAll(cmds) => {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::EventCue);
                ctrl.order_ping = cursor.map(|(x, z)| (x, z, 0.9, true));
                sim.issue_player_commands(&cmds);
                return;
            }
            KitAimOutcome::Miss | KitAimOutcome::TooClose
                if switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) =>
            {
                return;
            }
            KitAimOutcome::Miss => {
                if ctrl.arm_kit_ability.as_ref().is_some_and(|(_, stem, ..)| is_salvage_stem(stem)) {
                    ctrl.refusal_flash = Some(("Nothing to salvage here", TARGET_BLOCK_FLASH_SECS));
                }
                sfx.write(GameSfx::UiClick);
                return;
            }
            KitAimOutcome::TooClose => {
                ctrl.min_range_flash = MIN_RANGE_FLASH_SECS;
                sfx.write(GameSfx::UiClick);
                return;
            }
            KitAimOutcome::Cancel => return,
            KitAimOutcome::Pending => {
                if mouse.pressed(MouseButton::Left)
                    || mouse.just_released(MouseButton::Left)
                    || ctrl.kit_drag_start.is_some()
                {
                    return;
                }
            }
        }
    }

    // M66b (BUG-239/248): an armed British emplacement ability: left-click the ground in
    // range fires it, right-click disarms; a point out of range keeps it armed and says so.
    if let Some((defense_id, ability)) = ctrl.arm_emplacement_ability {
        if mouse.just_pressed(MouseButton::Right) {
            ctrl.arm_emplacement_ability = None;
            return;
        }
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(hit) = world_hit {
                match emplacement_ability_click(&sim.world, local_pid, defense_id, ability, hit.x, hit.z) {
                    Ok(cmd) => {
                        ctrl.human_playing_team0 = true;
                        sfx.write(GameSfx::EventCue);
                        sim.issue_player_commands(&[cmd]);
                        ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                        ctrl.arm_emplacement_ability = None;
                    }
                    Err(_) if switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) => {}
                    Err(reason) => {
                        ctrl.refusal_flash = Some((reason, TARGET_BLOCK_FLASH_SECS));
                        sfx.write(GameSfx::UiClick);
                    }
                }
            }
            return;
        }
    }
    // Armed British base 25-pounders: left-click the ground fires, right-click disarms.
    if let Some(mode) = ctrl.arm_base_artillery {
        if mouse.just_pressed(MouseButton::Right) {
            ctrl.arm_base_artillery = None;
            return;
        }
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(hit) = world_hit {
                // BUG-109: high explosive needs a spotter's reach, not sight of the ground.
                let click = if mode == poz2_sim::BaseArtilleryMode::HighExplosive {
                    british_he_click(&sim.world, local_pid, hit.x, hit.z).ok_or(None)
                } else {
                    base_artillery_click(&sim.world, local_pid, mode, hit.x, hit.z).map_err(Some)
                };
                match click {
                    Ok(cmd) => {
                        ctrl.human_playing_team0 = true;
                        sfx.write(GameSfx::EventCue);
                        sim.issue_player_commands(&[cmd]);
                        ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                        ctrl.arm_base_artillery = None;
                    }
                    Err(_) if switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) => {}
                    Err(block) => {
                        // Stays armed and says why, like a refused off-map click.
                        if let Some(block) = block {
                            ctrl.target_block_flash = Some((block, TARGET_BLOCK_FLASH_SECS));
                        }
                        sfx.write(GameSfx::UiClick);
                    }
                }
            }
            return;
        }
    }
    // Armed Conscript Tripwire Flare: left-click the ground plants it, right-click disarms.
    if ctrl.arm_tripwire_flare {
        if mouse.just_pressed(MouseButton::Right) {
            ctrl.arm_tripwire_flare = false;
            return;
        }
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(hit) = world_hit {
                if let Some(cmd) = tripwire_flare_command(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z) {
                    ctrl.human_playing_team0 = true;
                    sfx.write(GameSfx::UiClick);
                    sim.issue_player_commands(&[cmd]);
                    ctrl.order_ping = Some((hit.x, hit.z, 0.9, false));
                }
                ctrl.arm_tripwire_flare = false;
            }
            return;
        }
    }
    // Armed PaK 40 Target Weak Point: left-click an enemy vehicle fires it.
    if ctrl.arm_target_weak_point {
        if mouse.just_pressed(MouseButton::Right) {
            ctrl.arm_target_weak_point = false;
            return;
        }
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(hit) = world_hit {
                if let Some(cmd) =
                    target_weak_point_command(&sim.world, local_pid, &ctrl.selected, hit.x, hit.z)
                {
                    ctrl.human_playing_team0 = true;
                    sfx.write(GameSfx::EventCue);
                    sim.issue_player_commands(&[cmd]);
                    ctrl.order_ping = Some((hit.x, hit.z, 0.9, true));
                    ctrl.arm_target_weak_point = false;
                } else if !switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) {
                    // Not on an enemy vehicle: keep aiming.
                    sfx.write(GameSfx::UiClick);
                }
            }
            return;
        }
    }

    // Armed Pathfinder radio beacon: left-click the ground plants it, right-click disarms.
    if ctrl.arm_radio_beacon {
        use crate::beacon_ghost::{RadioBeaconClick, radio_beacon_click};
        let (left, right) = (mouse.just_pressed(MouseButton::Left), mouse.just_pressed(MouseButton::Right));
        let at = world_hit.map(|hit| (hit.x, hit.z));
        match radio_beacon_click(&sim.world, local_pid, &mut ctrl, left, right, at) {
            RadioBeaconClick::Plant(cmd) => {
                ctrl.human_playing_team0 = true;
                sfx.write(GameSfx::EventCue);
                sim.issue_player_commands(&[cmd]);
                ctrl.order_ping = at.map(|(x, z)| (x, z, 0.9, false));
            }
            // A click on another own squad picks that squad up; any other one keeps aiming.
            RadioBeaconClick::Blocked
                if !switch_to_clicked_squad(&sim, &mut ctrl, &mut sfx, click_ground, click_ray) =>
            {
                sfx.write(GameSfx::UiClick);
            }
            _ => {}
        }
        if left || right {
            return;
        }
    }

    // Armed "Set Rally Point" (M35): left-click the ground sets the selected production
    // building's rally point. A right click falls through to the rally right click below.
    if ctrl.arm_building_rally {
        if mouse.just_pressed(MouseButton::Right) {
            ctrl.arm_building_rally = false;
        } else if mouse.just_pressed(MouseButton::Left) {
            if let Some(cmd) = world_hit.and_then(|hit| {
                building_rally_command(
                    &sim.world,
                    local_pid,
                    ctrl.selected_building,
                    !ctrl.selected.is_empty(),
                    hit.x,
                    hit.z,
                )
            }) {
                issue_building_rally(&mut sim, &mut ctrl, &mut sfx, cmd);
            }
            // Past the edge of the map it waits for a better click.
            ctrl.arm_building_rally = world_hit.is_none();
            return;
        }
    }

    // Nothing is armed: a click on the tactical map is already dealt with.
    if on_map {
        return;
    }

    // Left-click / Box-drag selection
    if mouse.just_pressed(MouseButton::Left) && !pointer_blocked
        && let Some(pos) = window.cursor_position() {
            ctrl.drag_start = Some(pos);
            ctrl.drag_current = Some(pos);
        }
    if mouse.pressed(MouseButton::Left)
        && let Some(pos) = window.cursor_position() {
            ctrl.drag_current = Some(pos);
        }
    if mouse.just_released(MouseButton::Left)
        && let (Some(start), Some(end)) = (ctrl.drag_start.take(), ctrl.drag_current.take()) {
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            let prev_selected = ctrl.selected.clone();
            let prev_focus = ctrl.subselection_focus;
            if !shift {
                ctrl.selected.clear();
                ctrl.subselection_focus = None;
            }

            if start.distance(end) < 10.0 {
                let ground = select_hit.map(|hit| (hit.x, hit.z));
                let ray = viewport_ray(camera, cam_tf, end);
                // M35: a click on (or right next to) an armed friendly demolition charge
                // fires it, unless a squad sits closer to the click.
                let squad_pick_d2 = sim
                    .world
                    .squads
                    .values()
                    .filter(|s| s.owner == local_pid && squad_world_pickable(&sim.world, s))
                    .filter_map(|sq| {
                        let pts =
                            squad_sample_xz(sq.x, sq.z, sq.models, &sq.model_hps, &sq.slot_offsets);
                        sample_hit_score(&sim, &pts, selection_hit_radius(sq.role), ground, ray)
                    })
                    .map(|(_, d2)| d2)
                    .min_by(f32::total_cmp);
                if !replay_active
                    && let Some(cmd) =
                        demo_charge_click_command(&sim.world, local_pid, ground, squad_pick_d2)
                    {
                        if !shift {
                            ctrl.selected.extend(prev_selected.iter().copied());
                            ctrl.subselection_focus = prev_focus;
                        }
                        ctrl.human_playing_team0 = true;
                        sfx.write(GameSfx::EventCue);
                        sim.issue_player_commands(&[cmd]);
                        return;
                    }
                // A US Forces weapon rack, or the badge of a weapon over it, sends the squads
                // that were selected to fetch it.
                let badge = rack_badge_at(Some(end));
                let own_squad = own_squad_under(&sim, local_pid, ground, ray);
                let on_rack = badge.is_some()
                    || own_squad.is_none() && crate::usf_rack::rack_under(&sim.world, local_pid, ground, ray);
                let fetch = (on_rack && !shift && !replay_active)
                    .then(|| crate::usf_rack::takers(&sim.world, local_pid, &prev_selected, badge))
                    .flatten();
                // Walk-on troops are not selectable until they cross onto the battlefield;
                // a transport's passengers are picked through its panel (BUG-089).
                if let Some((gun, squads)) = fetch {
                    ctrl.selected = prev_selected;
                    ctrl.subselection_focus = prev_focus;
                    ctrl.human_playing_team0 = true;
                    let cmds = crate::usf_rack::pickup_commands(&sim.world, local_pid, gun, &squads, &mut ctrl.rack_errands);
                    sim.issue_player_commands(&cmds);
                    sfx.write(GameSfx::UiClick);
                } else if let Some(sid) = own_squad {
                    ctrl.selected.insert(sid);
                    // Milestone 44: a double click on a squad selects every squad of the
                    // same type on screen.
                    let now = time.elapsed_secs_f64();
                    if is_double_click(ctrl.last_select_click, now, sid) {
                        let (w, h) = (window.width(), window.height());
                        let in_view = |x: f32, z: f32| {
                            let y = sim.world.surface_at(x, z) + MODEL_AIM_HEIGHT;
                            camera
                                .world_to_viewport(cam_tf, Vec3::new(x, y, z))
                                .is_ok_and(|p| p.x >= 0.0 && p.y >= 0.0 && p.x <= w && p.y <= h)
                        };
                        ctrl.selected
                            .extend(same_type_squads_in_view(&sim.world, local_pid, sid, in_view));
                        ctrl.last_select_click = None;
                    } else {
                        ctrl.last_select_click = Some((now, sid));
                    }
                    ctrl.selected_building = None;
                    ctrl.selected_defense = None;
                    ctrl.selected_beacon = None;
                    ctrl.human_playing_team0 = true;
                    if let Some(sq) = sim.world.squads.get(&sid) {
                        sfx.write(GameSfx::UnitSelect {
                            role: sq.role,
                            name: sq.display_name.clone(),
                            is_mortar: sq.weapon.is_mortar,
                            retail_squad: crate::audio::voice_stem(sq).to_string(),
                        });
                    }
                } else if let Some(target) = (!shift)
                    .then(|| crate::structure_pick::inspected(&sim, local_pid, ground, ray, ctrl.hover_low))
                    .flatten()
                {
                    // BUG-143: a visible enemy squad, vehicle or building, or a teammate's
                    // squad or vehicle, opens its read-only card; the selection drops out.
                    begin_enemy_inspection(&mut ctrl, target);
                    ctrl.last_select_click = None;
                    sfx.write(GameSfx::UiClick);
                } else if ctrl
                    .hover_low
                    .is_some_and(|low| crate::structure_pick::select_own(&sim.world, local_pid, &mut ctrl, low.id))
                {
                    // A bunker, a gun position or a wall of one's own, clicked on its model.
                    sfx.write(GameSfx::UiClick);
                } else if let Some(hit) = select_hit {
                    if let Some(bid) = building_click_pick(&sim.world, local_pid, ground, ray) {
                        // Milestone 47d: a base building is picked by its 3D volume (the
                        // ground under a tall HQ roof lies well behind it), and it never
                        // shares the selection with squads, so the next right click is
                        // its rally point.
                        select_building(&mut ctrl, bid);
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(bid) = allied_building_click_pick(&sim.world, local_pid, ground, ray) {
                        // M82: a teammate's base building or bunker opens its read-only
                        // card (HP and status). It never becomes `selected_building`, so
                        // no production, rally, cancel or scuttle order can reach it.
                        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::AlliedBuilding(bid));
                        ctrl.last_select_click = None;
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(b) = crate::radio_beacons::own_beacon_at(&sim.world, local_pid, hit.x, hit.z) {
                        // M68b (BUG-259): an own radio beacon opens its card (HP,
                        // camouflage, Scuttle Beacon / Cancel Scuttle).
                        crate::radio_beacons::select_beacon(&mut ctrl, b.id);
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(d) = own_defense_at(&sim.world, local_pid, hit.x, hit.z) {
                        // Any own defense, finished or still being built (sandbags, wire,
                        // bunkers, caches, mines, retail constructions), can be clicked to
                        // inspect it and cancel or scuttle it; fences along their length.
                        crate::structure_pick::select_defense(&mut ctrl, d.id);
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(w) = abandoned_weapon_at(&sim.world, hit.x, hit.z) {
                        // A downed team weapon: its name and HP on the unit card.
                        ctrl.selected.clear();
                        ctrl.selected_building = None;
                        ctrl.selected_defense = None;
                        ctrl.selected_beacon = None;
                        ctrl.selected_house = None;
                        ctrl.selected_wreck = None;
                        ctrl.selected_abandoned_weapon = Some(w.id);
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(id) = wreck_at(&sim.world, ground, ray) {
                        // A destroyed tank: its name and what is left of the hull.
                        select_wreck(&mut ctrl, id);
                        sfx.write(GameSfx::UiClick);
                    } else if let Some(h) = house_at(&sim.world, hit.x, hit.z) {
                        // An ambient garrisonable house, empty or held: HP, breaches,
                        // fire and garrison on the unit card.
                        ctrl.selected.clear();
                        ctrl.selected_building = None;
                        ctrl.selected_defense = None;
                        ctrl.selected_beacon = None;
                        ctrl.selected_abandoned_weapon = None;
                        ctrl.selected_wreck = None;
                        ctrl.selected_house = Some(h.id);
                        sfx.write(GameSfx::UiClick);
                    } else {
                        ctrl.selected_building = None;
                        ctrl.selected_defense = None;
                        ctrl.selected_beacon = None;
                        ctrl.selected_abandoned_weapon = None;
                        ctrl.selected_wreck = None;
                        ctrl.selected_house = None;
                        // BUG-143: a click on empty ground ends an enemy inspection.
                        clear_enemy_inspection(&mut ctrl);
                    }
                }
            } else {
                // Logical cursor pixels, the same space as `cursor_position` and
                // `camera.world_to_viewport`. `UiScale` is applied only when this rect
                // is written into Bevy UI `Val::Px` (see `selection_box_node_rect`).
                let on_screen = |at: Vec3| camera.world_to_viewport(cam_tf, at).ok();
                let area = Rect::from_corners(start, end);
                let picked = box_pick(&sim, local_pid, area, on_screen);
                // With no squad of one's own in it, a box takes the bunker or gun position it is
                // drawn over.
                let gun = (!shift && !matches!(picked, BoxPick::Own(_)))
                    .then(|| {
                        let known = Known::of(&sim);
                        crate::structure_pick::in_box(known, unit_lib.as_deref(), local_pid, area, on_screen)
                    })
                    .flatten();
                if let Some(id) = gun {
                    crate::structure_pick::select_own(&sim.world, local_pid, &mut ctrl, id);
                    sfx.write(GameSfx::UiClick);
                } else if let BoxPick::Inspect(target) = picked
                    && ctrl.selected.is_empty()
                {
                    begin_enemy_inspection(&mut ctrl, target);
                    sfx.write(GameSfx::UiClick);
                }
                let picked_any = matches!(picked, BoxPick::Own(_));
                if let BoxPick::Own(ids) = picked {
                    ctrl.selected.extend(ids);
                }
                if picked_any {
                    ctrl.selected_building = None;
                    ctrl.selected_defense = None;
                    ctrl.human_playing_team0 = true;
                    if let Some(sq) = ctrl
                        .selected
                        .iter()
                        .next()
                        .and_then(|id| sim.world.squads.get(id))
                    {
                        sfx.write(GameSfx::UnitSelect {
                            role: sq.role,
                            name: sq.display_name.clone(),
                            is_mortar: sq.weapon.is_mortar,
                            retail_squad: crate::audio::voice_stem(sq).to_string(),
                        });
                    }
                }
            }
        }

    // Over the HUD only a drag that started on the battlefield is finished; no new right
    // click reaches the ground from here.
    if pointer_blocked && ctrl.rmb_drag.is_none() {
        return;
    }

    // Set the rally point on RMB when a friendly production building is selected and no
    // squad is (`SimCommand::SetBuildingRallyPoint`), with the move-marker ping and the
    // map-ping chime as feedback.
    if mouse.just_pressed(MouseButton::Right) && !replay_active
        && let Some(cmd) = world_hit.and_then(|hit| {
            building_rally_command(
                &sim.world,
                local_pid,
                ctrl.selected_building,
                !ctrl.selected.is_empty(),
                hit.x,
                hit.z,
            )
        }) {
            ctrl.arm_building_rally = false;
            issue_building_rally(&mut sim, &mut ctrl, &mut sfx, cmd);
        }

    // With an occupied house or fighting position selected, a right click orders the squad
    // inside: out to that point, or whatever else the click means for a selected squad.
    if mouse.just_pressed(MouseButton::Right) && !replay_active && world_hit.is_some() {
        crate::qol::take_command_of_garrison(&sim.world, local_pid, &mut ctrl);
    }

    // Right-click (and Right-Click-Drag for exact directional facing & cover positioning!)
    if mouse.just_pressed(MouseButton::Right) && rmb_orders_allowed(&ctrl) && !replay_active
        && let Some(hit) = world_hit {
            ctrl.rmb_drag = Some((hit, hit));
            ctrl.rmb_press_px = window.cursor_position();
            let team = sim.world.players.get(local_pid as usize).map_or(0, |p| p.team);
            let ray = window.cursor_position().and_then(|cursor| viewport_ray(camera, cam_tf, cursor));
            ctrl.rmb_press_enemy = enemy_squarely_under_click(&sim, team, Some((hit.x, hit.z)), ray).map(|e| e.0);
        }
    if mouse.pressed(MouseButton::Right)
        && let (Some((_, cur)), Some(hit)) = (&mut ctrl.rmb_drag, world_hit) {
            *cur = hit;
        }
    if mouse.just_released(MouseButton::Right)
        && let Some((anchor, drag_end)) = ctrl.rmb_drag.take()
        // Let go on the no-entry sign, the order is called off.
        && !ctrl.pointer_off_map {
            // Milestone 39: a plain right click on a visible enemy demolition charge
            // (within `DEMO_CHARGE_PICK_RADIUS_M`) has every selected combat squad shoot it.
            let press_px = ctrl.rmb_press_px.take();
            let rmb_dragged = rmb_is_drag(
                ((drag_end.x - anchor.x).powi(2) + (drag_end.z - anchor.z).powi(2)).sqrt(),
                press_px,
                window.cursor_position(),
            );
            let demo_cmds = if rmb_dragged {
                Vec::new()
            } else {
                attack_demo_charge_commands(&sim.world, local_pid, &ctrl.selected, anchor.x, anchor.z)
            };
            let face_orders = if demo_cmds.is_empty() {
                garrison_face_orders(
                    &sim.world,
                    local_pid,
                    &ctrl.selected,
                    (anchor.x, anchor.z),
                    (drag_end.x, drag_end.z),
                )
            } else {
                None
            };
            let fetch = rack_badge_at(press_px)
                .filter(|_| !rmb_dragged)
                .and_then(|gun| crate::usf_rack::takers(&sim.world, local_pid, &ctrl.selected, Some(gun)));
            if let Some((gun, squads)) = fetch {
                // The badge of a weapon over the US Forces rack.
                ctrl.human_playing_team0 = true;
                let cmds = crate::usf_rack::pickup_commands(&sim.world, local_pid, gun, &squads, &mut ctrl.rack_errands);
                sim.issue_player_commands(&cmds);
                sfx.write(GameSfx::UiClick);
            } else if !demo_cmds.is_empty() {
                ctrl.human_playing_team0 = true;
                sim.issue_player_commands(&demo_cmds);
                ctrl.order_ping = Some((anchor.x, anchor.z, 0.9, true));
                sfx.write(GameSfx::UiClick);
            } else if let Some((hx, hz, _, orders)) = face_orders {
                // Milestone 47d: re-face the garrisoned gun; it stays in the house.
                ctrl.human_playing_team0 = true;
                sim.issue_player_commands(&orders);
                ctrl.order_ping = Some((hx, hz, 0.9, true));
                sfx.write(GameSfx::UiClick);
            } else if !ctrl.selected.is_empty() {
                ctrl.human_playing_team0 = true;
                let dx_drag = drag_end.x - anchor.x;
                let dz_drag = drag_end.z - anchor.z;
                // BUG-177: the same pixel-and-ground drag test as above, so mouse wobble
                // on a Shift+right-click at a flag never becomes a facing move.
                let pressed_on = ctrl.rmb_press_enemy.take();
                let flicked = press_px.zip(window.cursor_position()).is_some_and(|(a, b)| a.distance(b) < RMB_FLICK_PX);
                // A hand in a hurry slides off the enemy it pressed on, or he runs out from
                // under it: that is still an attack, not a facing order.
                let dragged = rmb_dragged && !(pressed_on.is_some() && flicked);
                let facing = if dragged {
                    Some(dx_drag.atan2(dz_drag))
                } else {
                    None
                };

                let has_pioneer =
                    selected_has_role(&sim, &ctrl.selected, |role| role == SquadRole::Pioneer);
                let local_team = sim
                    .world
                    .players
                    .get(local_pid as usize)
                    .map(|p| p.team)
                    .unwrap_or(0);
                let ground = Some((anchor.x, anchor.z));
                let ray = window
                    .cursor_position()
                    .and_then(|cursor| viewport_ray(camera, cam_tf, cursor));

                // M56 (BUG-120): RMB on a damaged friendly vehicle with any selected repairer
                // (engineers, US crews, repair-kit Volks or conscripts) repairs it, no ability
                // button first. Lane A's `engineer_right_click_repair_target` decides; a
                // full-health transport is no target, so boarding still wins there.
                // Hull test uses every living model, not only the squad anchor.
                // An enemy squarely under the cursor is who the click means, whatever lies or
                // stands beside him: a dropped gun, a half-built wall, a halftrack to board.
                let struck = (!dragged)
                    .then(|| {
                        enemy_squarely_under_click(&sim, local_team, ground, ray).or_else(|| {
                            let s = pressed_on.and_then(|id| sim.world.squads.get(&id))?;
                            enemy_seen_by(&sim.world, local_team, s).then_some((s.id, s.x, s.z, 0, 0.0))
                        })
                    })
                    .flatten();
                let nearer_than_enemy = |d2: f32| struck.is_none_or(|e| d2 <= e.4);
                let repair_sel = sorted_selection(&ctrl.selected);
                let near_damaged_tank = if !dragged
                    && repair_sel
                        .iter()
                        .any(|id| sim.world.can_squad_repair_vehicles(*id))
                {
                    let tanks: Vec<(SquadId, f32, f32, Vec<(f32, f32)>)> = sim
                        .world
                        .squads
                        .values()
                        .filter(|s| {
                            s.team == local_team
                                && sim.world.engineer_right_click_repair_target(&repair_sel, s.id)
                        })
                        .map(|s| {
                            (
                                s.id,
                                s.x,
                                s.z,
                                squad_sample_xz(s.x, s.z, s.models, &s.model_hps, &s.slot_offsets),
                            )
                        })
                        .collect();
                    let mut best: Option<(SquadId, f32, f32, u8, f32)> = None;
                    for (id, x, z, points) in tanks {
                        let Some(score) =
                            sample_hit_score(&sim, &points, VEHICLE_HULL_RADIUS, ground, ray)
                        else {
                            continue;
                        };
                        if better_score(score, best.map(|(_, _, _, rank, d2)| (rank, d2))) {
                            best = Some((id, x, z, score.0, score.1));
                        }
                    }
                    best.filter(|b| nearer_than_enemy(b.4)).map(|(id, x, z, _, _)| (id, x, z))
                } else {
                    None
                };

                // Milestone 26: an unfinished or damaged friendly base building (a destroyed
                // HQ ruin too) or field defense (sandbags, wire, bunker, cache,
                // emplacement, mine, retail construction; fences along their length):
                // every selected squad that can work it builds, assists or repairs.
                let assist_site = if !dragged && near_damaged_tank.is_none() && struck.is_none() {
                    // On the model of a bunker or a wall it is that one, whatever ground
                    // lies behind it.
                    let site_at = |x: f32, z: f32| {
                        build_assist_site_at(&sim.world, local_pid, x, z).filter(|(site, _, _)| {
                            !build_assist_commands(&sim.world, local_pid, &ctrl.selected, *site)
                                .is_empty()
                        })
                    };
                    ctrl.hover_low
                        .and_then(|low| site_at(low.x, low.z))
                        .or_else(|| site_at(anchor.x, anchor.z))
                } else {
                    None
                };
                let near_repair_building = match assist_site {
                    Some((BuildAssistSite::Building(id), x, z)) => Some((id, x, z)),
                    _ => None,
                };

                // Damaged or wrecked US Forces / British base module (weapon racks, a
                // command post husk): engineers repair it back to full health.
                let near_repair_module = if !dragged
                    && has_pioneer
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                {
                    let sites: Vec<(u32, f32, f32)> = sim
                        .world
                        .base_modules
                        .iter()
                        .filter(|m| m.owner == local_pid && base_module_needs_repair(m))
                        .map(|m| (m.id, m.x, m.z))
                        .collect();
                    let mut best: Option<(u32, f32, f32, u8, f32)> = None;
                    for (id, x, z) in sites {
                        let Some(score) =
                            sample_hit_score(&sim, &[(x, z)], BUILDING_HIT_RADIUS, ground, ray)
                        else {
                            continue;
                        };
                        if better_score(score, best.map(|(_, _, _, rank, d2)| (rank, d2))) {
                            best = Some((id, x, z, score.0, score.1));
                        }
                    }
                    best.map(|(id, x, z, _, _)| (id, x, z))
                } else {
                    None
                };

                let near_repair_defense = match assist_site {
                    Some((BuildAssistSite::Defense(id), x, z)) => Some((id, x, z)),
                    _ => None,
                };

                // Right-click an enemy soldier, tank, building, or defense: focus fire.
                // Squads and base buildings keep their id so Shift+Click can queue
                // AttackSquad / AttackBuilding. Field defenses stay an AttackMove onto the point.
                let near_enemy = if !dragged
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                {
                    let best_squad = struck.or_else(|| enemy_squad_under_click(&sim, local_team, ground, ray));
                    let known = Known::to_team(&sim.world, local_team);
                    let enemy_buildings: Vec<(u32, f32, f32)> = known
                        .buildings()
                        .into_iter()
                        .filter(|b| b.team != local_team && b.hp > 0.0)
                        .map(|b| (b.id, b.x, b.z))
                        .collect();
                    let enemy_defenses: Vec<(f32, f32)> = known
                        .defenses()
                        .into_iter()
                        .filter(|d| d.team != local_team && !d.destroyed && d.hp > 0.0)
                        .map(|d| (d.x, d.z))
                        .collect();
                    #[derive(Clone, Copy)]
                    enum HitKind {
                        Squad(SquadId),
                        Building(u32),
                        Defense,
                    }
                    let mut chosen: Option<(HitKind, f32, f32, u8, f32)> =
                        best_squad.map(|(id, x, z, rank, d2)| (HitKind::Squad(id), x, z, rank, d2));
                    for (id, x, z) in enemy_buildings {
                        let Some(score) =
                            sample_hit_score(&sim, &[(x, z)], BUILDING_HIT_RADIUS, ground, ray)
                        else {
                            continue;
                        };
                        if better_score(score, chosen.map(|(_, _, _, rank, d2)| (rank, d2))) {
                            chosen = Some((HitKind::Building(id), x, z, score.0, score.1));
                        }
                    }
                    for (x, z) in enemy_defenses {
                        let Some(score) =
                            sample_hit_score(&sim, &[(x, z)], BUILDING_HIT_RADIUS, ground, ray)
                        else {
                            continue;
                        };
                        if better_score(score, chosen.map(|(_, _, _, rank, d2)| (rank, d2))) {
                            chosen = Some((HitKind::Defense, x, z, score.0, score.1));
                        }
                    }
                    chosen.map(|(kind, x, z, _, _)| match kind {
                        HitKind::Squad(id) => StrikeTarget::Squad(id, x, z),
                        // They go and see for themselves that a remembered one is gone.
                        HitKind::Building(id) if !sim.world.buildings.iter().any(|b| b.id == id) => {
                            StrikeTarget::Ground(x, z)
                        }
                        HitKind::Building(id) => StrikeTarget::Building(id, x, z),
                        HitKind::Defense => StrikeTarget::Ground(x, z),
                    })
                } else {
                    None
                };

                let near_dropped_weapon = if !dragged
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                {
                    sim.world
                        .dropped_weapons
                        .iter()
                        .map(|d| {
                            let dx = d.x - anchor.x;
                            let dz = d.z - anchor.z;
                            (d.id, d.x, d.z, dx * dx + dz * dz)
                        })
                        .filter(|&(_, _, _, d2)| d2 <= 3.8 * 3.8 && nearer_than_enemy(d2))
                        .min_by(|a, b| a.3.total_cmp(&b.3))
                } else {
                    None
                };

                let mut sel_ids: Vec<SquadId> = ctrl.selected.iter().copied().collect();
                sel_ids.sort_unstable();
                let house_order = (facing.is_none() && near_enemy.is_none())
                    .then(|| house_to_enter(&sim.world, anchor.x, anchor.z, ray))
                    .flatten()
                    .and_then(|b| {
                        let walls = |sid| ground_move_for_squad(&sim, sid, b.x, b.z, None);
                        let orders = enter_house_orders(&sim.world, local_pid, b, &sel_ids, walls)?;
                        Some((b.x, b.z, orders))
                    });
                sel_ids.dedup();
                let board_order = if !dragged
                    && struck.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                {
                    board_order_for_click(
                        &sel_ids,
                        &board_click_view(&sim),
                        anchor.x,
                        anchor.z,
                        local_team,
                    )
                } else {
                    None
                };
                let click_squads: Vec<ClickSquad> = sel_ids
                    .iter()
                    .filter_map(|id| {
                        sim.world.squads.get(id).map(|s| ClickSquad {
                            id: s.id,
                            role: s.role,
                            slots_used: s.weapon_slots_used,
                            slots_max: s.weapon_slots_max,
                        })
                    })
                    .collect();
                // A dropped handheld is a tighter target than a flag. Repairs, boarding and
                // enemy strikes still win when they already matched; a team-weapon recrew
                // drop loses to a slot weapon nearer the click (M56 BUG-119).
                let slot_pickup = if !dragged
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                    && board_order.is_none()
                    && near_enemy.is_none()
                {
                    slot_pickup_click(&sim.world, local_pid, &sel_ids, anchor.x, anchor.z).filter(
                        |(ix, iz, _)| {
                            slot_pickup_beats_recrew(
                                (anchor.x, anchor.z),
                                (*ix, *iz),
                                near_dropped_weapon.map(|(_, x, z, _)| (x, z)),
                            )
                        },
                    )
                } else {
                    None
                };
                let near_dropped_weapon = near_dropped_weapon.filter(|_| slot_pickup.is_none());
                // Neutral or enemy flags inside 12 m capture. An owned flag is a move.
                // This beats a plain ground move, and a drag-facing order does not snap.
                let capture_click = if slot_pickup.is_none()
                    && !dragged
                    && near_dropped_weapon.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                    && board_order.is_none()
                    && near_enemy.is_none()
                {
                    let points: Vec<ClickPoint> = sim
                        .world
                        .points
                        .iter()
                        .map(|p| ClickPoint {
                            id: p.id,
                            x: p.x,
                            z: p.z,
                            owner_team: p.owner_team,
                            capture_progress: p.capture_progress,
                        })
                        .collect();
                    // BUG-177: a click on the flag itself (pole or cloth, up to 11 m above
                    // the ground) captures that point even when the ground under the
                    // pointer lies past the capture circle.
                    let flags: Vec<(PointId, f32, f32, f32)> = sim
                        .world
                        .points
                        .iter()
                        .map(|p| (p.id, p.x, sim.world.surface_at(p.x, p.z), p.z))
                        .collect();
                    let (cx, cz) = ray
                        .and_then(|(o, d)| capture_flag_on_ray(&flags, o, d))
                        .and_then(|id| points.iter().find(|p| p.id == id))
                        .map_or((anchor.x, anchor.z), |p| (p.x, p.z));
                    world_capture_orders(&click_squads, &points, local_team, cx, cz)
                } else {
                    None
                };
                // Right-click directly on a low sandbag wall or fence the selected infantry
                // already stands at: vault to its far side (`SimCommand::VaultCover`).
                let vault_order = if !dragged
                    && near_dropped_weapon.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                    && board_order.is_none()
                    && near_enemy.is_none()
                    && slot_pickup.is_none()
                {
                    // BUG-230: the cursor ray picks the fence up to its top rail.
                    vault_order_for_ray_click(&sim.world, local_pid, &ctrl.selected, anchor.x, anchor.z, ray)
                } else {
                    None
                };
                // Infantry right-clicking an abandoned vehicle (its own dismounted crew
                // first) climbs in. This beats every other right-click target, so an
                // enemy's abandoned hull is recrewed, not shot; `A`-click destroys it.
                let recrew_order = if !dragged {
                    recrew_order_for_click(&sim.world, local_pid, &sel_ids, anchor.x, anchor.z)
                } else {
                    None
                };
                // BUG-287: engineers with wire cutters cut the map's barbed wire.
                let cut_wire_order = if !dragged {
                    cut_wire_click(&sim.world, local_pid, &ctrl.selected, anchor.x, anchor.z)
                } else {
                    None
                };
                // Milestone 44: a salvager on a tank wreck salvages it; an engineer on a
                // damaged or collapsed bridge repairs it.
                let salvage_repair_order = if !dragged {
                    salvage_or_bridge_click(&sim.world, local_pid, &ctrl.selected, anchor.x, anchor.z)
                } else {
                    None
                };
                // M75b (BUG-411): a finished friendly slit trench or fighting position takes
                // one selected squad (`SimCommand::GarrisonFightingPosition`).
                let position_order = if !dragged
                    && near_dropped_weapon.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_defense.is_none()
                    && board_order.is_none()
                    && near_enemy.is_none()
                    && slot_pickup.is_none()
                {
                    let enter = |x: f32, z: f32| fighting_position_click(&sim.world, local_pid, &sel_ids, x, z);
                    ctrl.hover_low.and_then(|low| enter(low.x, low.z)).or_else(|| enter(anchor.x, anchor.z))
                } else {
                    None
                };
                // M82: a standing Bren or PIAT rack of the local British base sends every
                // selected squad that could carry its weapon over to take it.
                let rack_pickup = if !dragged
                    && near_dropped_weapon.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_module.is_none()
                    && near_enemy.is_none()
                {
                    rack_pickup_click_ray(&sim.world, local_pid, &ctrl.selected, anchor.x, anchor.z, ray)
                } else {
                    None
                };
                // The US Forces rack, which holds every weapon of theirs.
                let queueing = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
                let usf_pickup = (!dragged
                    && !queueing
                    && near_dropped_weapon.is_none()
                    && near_damaged_tank.is_none()
                    && near_repair_building.is_none()
                    && near_repair_module.is_none()
                    && near_enemy.is_none()
                    && crate::usf_rack::rack_under(&sim.world, local_pid, ground, ray))
                .then(|| crate::usf_rack::takers(&sim.world, local_pid, &ctrl.selected, None))
                .flatten();
                let mut cmds = Vec::new();

                if let Some((vx, vz, recrew_cmds)) = recrew_order {
                    cmds = recrew_cmds;
                    ctrl.order_ping = Some((vx, vz, 0.9, true));
                } else if let Some((drop_id, dx, dz, _)) = near_dropped_weapon {
                    let mut recrew_assigned = false;
                    for sid in sel_ids {
                        let role = sim.world.squads.get(&sid).map(|s| s.role);
                        if !recrew_assigned
                            && role.is_some_and(|r| r.is_infantry() && !r.is_team_weapon())
                        {
                            cmds.push(SimCommand::RecrewWeapon {
                                squad_id: sid,
                                drop_id,
                            });
                            recrew_assigned = true;
                        } else if role.is_some_and(|r| r.is_vehicle() || r == SquadRole::AtGun) {
                            cmds.push(SimCommand::AttackDrop {
                                squad_id: sid,
                                drop_id,
                            });
                        } else {
                            cmds.push(ground_move_for_squad(&sim, sid, dx, dz, None));
                        }
                    }
                    ctrl.order_ping = Some((dx, dz, 0.9, true));
                } else if let Some((tid, tx, tz)) = near_damaged_tank {
                    let repairs = sim.world.engineer_right_click_repair_commands(&sel_ids, tid);
                    let movers = right_click_repair_movers(&sel_ids, &repairs, tid);
                    cmds = repairs;
                    for sid in movers {
                        cmds.push(ground_move_for_squad(&sim, sid, tx, tz, None));
                    }
                    ctrl.order_ping = Some((tx, tz, 0.9, true));
                } else if let Some((bid, bx, bz)) = near_repair_building {
                    // Builders work the site; anything else selected walks over.
                    cmds = build_assist_commands(
                        &sim.world,
                        local_pid,
                        &ctrl.selected,
                        BuildAssistSite::Building(bid),
                    );
                    let builders: HashSet<SquadId> = cmds.iter().filter_map(|c| c.squad_id()).collect();
                    for sid in sel_ids {
                        if !builders.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, bx, bz, None));
                        }
                    }
                    ctrl.order_ping = Some((bx, bz, 0.9, true));
                } else if let Some((mid, mx, mz)) = near_repair_module {
                    let repairers =
                        base_module_repair_commands(&sim.world, local_pid, &ctrl.selected, mid);
                    let engineers: HashSet<SquadId> =
                        repairers.iter().filter_map(|c| c.squad_id()).collect();
                    cmds = repairers;
                    for sid in sel_ids {
                        if !engineers.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, mx, mz, None));
                        }
                    }
                    ctrl.order_ping = Some((mx, mz, 0.9, true));
                } else if let Some((site, takers)) = rack_pickup {
                    // The takers walk to the rack and take the weapon on arrival (the sim's
                    // rack walk); the rest of the selection walks along.
                    cmds = rack_pickup_commands(&site, &takers);
                    for sid in sel_ids {
                        if !takers.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, site.x, site.z, None));
                        }
                    }
                    ctrl.order_ping = Some((site.x, site.z, 0.9, true));
                } else if let Some((gun, takers)) = usf_pickup {
                    cmds = crate::usf_rack::pickup_commands(&sim.world, local_pid, gun, &takers, &mut ctrl.rack_errands);
                    for sid in sel_ids {
                        if !takers.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, anchor.x, anchor.z, None));
                        }
                    }
                    ctrl.order_ping = Some((anchor.x, anchor.z, 0.9, true));
                } else if let Some((did, dx, dz)) = near_repair_defense {
                    cmds = build_assist_commands(
                        &sim.world,
                        local_pid,
                        &ctrl.selected,
                        BuildAssistSite::Defense(did),
                    );
                    let builders: HashSet<SquadId> = cmds.iter().filter_map(|c| c.squad_id()).collect();
                    for sid in sel_ids {
                        if !builders.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, dx, dz, None));
                        }
                    }
                    ctrl.order_ping = Some((dx, dz, 0.9, true));
                } else if let Some(order) = board_order {
                    cmds = order.cmds;
                    ctrl.order_ping = Some((order.x, order.z, 0.9, true));
                } else if let Some((ix, iz, pickup_cmds)) = slot_pickup {
                    cmds = pickup_cmds;
                    ctrl.order_ping = Some((ix, iz, 0.9, true));
                } else if let Some(strike) = near_enemy {
                    match strike {
                        StrikeTarget::Squad(tid, ex, ez) => {
                            for sid in sel_ids {
                                cmds.push(SimCommand::AttackSquad {
                                    squad_id: sid,
                                    target_id: tid,
                                });
                            }
                            ctrl.order_ping = Some((ex, ez, 0.9, true));
                        }
                        StrikeTarget::Building(bid, ex, ez) => {
                            for sid in sel_ids {
                                cmds.push(SimCommand::AttackBuilding {
                                    squad_id: sid,
                                    building_id: bid,
                                });
                            }
                            ctrl.order_ping = Some((ex, ez, 0.9, true));
                        }
                        StrikeTarget::Ground(ex, ez) => {
                            for sid in sel_ids {
                                cmds.push(SimCommand::AttackMove {
                                    squad_id: sid,
                                    x: ex,
                                    z: ez,
                                });
                            }
                            ctrl.order_ping = Some((ex, ez, 0.9, true));
                        }
                    }
                } else if let Some((wx, wz, job_cmds)) = salvage_repair_order {
                    let workers: HashSet<SquadId> =
                        job_cmds.iter().filter_map(|c| c.squad_id()).collect();
                    cmds = job_cmds;
                    for sid in sel_ids {
                        if !workers.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, wx, wz, None));
                        }
                    }
                    ctrl.order_ping = Some((wx, wz, 0.9, true));
                } else if let Some((wx, wz, cut)) = cut_wire_order {
                    let cutter = cut.squad_id();
                    cmds.push(cut);
                    for sid in sel_ids {
                        if Some(sid) != cutter {
                            cmds.push(ground_move_for_squad(&sim, sid, wx, wz, None));
                        }
                    }
                    ctrl.order_ping = Some((wx, wz, 0.9, true));
                } else if let Some((target, vault_cmds)) = vault_order {
                    // Vaultable infantry hop; anything else selected walks to the landing.
                    let vaulting: HashSet<SquadId> =
                        vault_cmds.iter().filter_map(|c| c.squad_id()).collect();
                    cmds = vault_cmds;
                    for sid in sel_ids {
                        if !vaulting.contains(&sid) {
                            cmds.push(ground_move_for_squad(&sim, sid, target.land_x, target.land_z, None));
                        }
                    }
                    ctrl.order_ping = Some((target.land_x, target.land_z, 0.9, false));
                } else if let Some((px, pz, seat)) = position_order {
                    let taker = seat.squad_id();
                    cmds.push(seat);
                    for sid in sel_ids {
                        if Some(sid) != taker {
                            cmds.push(ground_move_for_squad(&sim, sid, px, pz, None));
                        }
                    }
                    ctrl.order_ping = Some((px, pz, 0.9, true));
                } else if let Some((px, pz, attack_ping, cap_cmds)) = capture_click {
                    cmds = cap_cmds;
                    ctrl.order_ping = Some((px, pz, 0.9, attack_ping));
                } else if let Some((bx, bz, orders)) = house_order {
                    cmds = orders;
                    ctrl.order_ping = Some((bx, bz, 0.9, true));
                } else {
                    // Spread multiple squads perpendicular to facing (or along X if simple click),
                    // keeping every goal on the clicked side of walls and buildings.
                    // A short plain order behind a tank's nose reverses instead of pivoting the hull.
                    for (sid, x, z) in move_spread_on_world(&sim.world, sel_ids, (anchor.x, anchor.z), facing) {
                        cmds.push(ground_move_for_squad(&sim, sid, x, z, facing));
                    }
                    ctrl.order_facing = facing.map(|yaw| ((anchor.x, anchor.z), yaw));
                    ctrl.order_ping = Some((anchor.x, anchor.z, 0.9, false));
                }
                if !cmds.is_empty() {
                    let cmds = queue_shift_orders(shift_held(&keys), cmds);
                    if let Some(sq) = ctrl
                        .selected
                        .iter()
                        .next()
                        .and_then(|id| sim.world.squads.get(id))
                    {
                        sfx.write(GameSfx::UnitOrder {
                            role: sq.role,
                            name: sq.display_name.clone(),
                            is_mortar: sq.weapon.is_mortar,
                            retail_squad: crate::audio::voice_stem(sq).to_string(),
                        });
                    }
                    sim.issue_player_commands(&cmds);
                }
            }
        }
}

/// Drag-box rectangle in Bevy UI pixels.
///
/// `start` and `cur` are logical cursor pixels (`Window::cursor_position`). Bevy
/// multiplies `Val::Px` by [`UiScale`], so a 4K scale of ~1.7 would push a box
/// built from raw logical pixels down and to the right. Divide by `ui_scale`
/// here. Drag hit-testing stays in logical pixels and must not call this.
pub fn selection_box_node_rect(start: Vec2, cur: Vec2, ui_scale: f32) -> (f32, f32, f32, f32) {
    let scale = if ui_scale.is_finite() {
        ui_scale.max(0.01)
    } else {
        1.0
    };
    let min_x = start.x.min(cur.x) / scale;
    let min_y = start.y.min(cur.y) / scale;
    let w = (start.x - cur.x).abs() / scale;
    let h = (start.y - cur.y).abs() / scale;
    (min_x, min_y, w, h)
}

pub fn update_selection_box_ui(
    ctrl: Res<PlayerControlState>,
    ui_scale: Option<Res<UiScale>>,
    mut q: Query<(&mut Node, &mut Visibility), With<SelectionBoxUi>>,
) {
    let Ok((mut node, mut vis)) = q.single_mut() else {
        return;
    };
    if let (Some(a), Some(b)) = (ctrl.drag_start, ctrl.drag_current) {
        // The 10px click-versus-drag threshold stays in logical cursor pixels.
        if a.distance(b) >= 10.0 {
            let scale = ui_scale.as_ref().map(|s| s.0).unwrap_or(1.0);
            let (min_x, min_y, w, h) = selection_box_node_rect(a, b, scale);
            node.left = Val::Px(min_x);
            node.top = Val::Px(min_y);
            node.width = Val::Px(w);
            node.height = Val::Px(h);
            *vis = Visibility::Visible;
            return;
        }
    }
    *vis = Visibility::Hidden;
}

// ---------------------------------------------------------------------------------------
// Milestone 26 Pass 2B: cancel and scuttle, build assist, abandoned weapons, houses,
// Attack Ground gate.
// ---------------------------------------------------------------------------------------

/// A click this close (m) to the line of a sandbag, wire or tank-trap segment picks it:
/// the whole fence is clickable, not just its centre.
pub const DEFENSE_SEGMENT_PICK_M: f32 = 1.8;
/// A click this close (m) to a downed team weapon picks it.
pub const ABANDONED_WEAPON_PICK_M: f32 = 3.8;
/// Extra reach (m) around an ambient house's footprint for a click to pick it.
pub const HOUSE_PICK_MARGIN_M: f32 = 1.0;

/// Half the length (m) of a defense that is laid in a line, `None` for the others.
pub(crate) fn defense_segment_half_len(d: &poz2_sim::FieldDefense) -> Option<f32> {
    let len = match d.kind {
        FieldDefenseKind::Sandbags => sandbag_piece_len(d.faction),
        kind if is_spline_defense(kind) => spline_segment_spacing(kind),
        _ => return None,
    };
    Some(len * 0.5)
}

/// Squared distance from `(x, z)` to the clickable shape of `d`, or `None` when the click
/// misses it. Line defenses (sandbags, wire, tank traps) are hit along their whole
/// segment; point defenses within their pick radius.
pub fn defense_click_dist_sq(d: &poz2_sim::FieldDefense, x: f32, z: f32) -> Option<f32> {
    if let Some(half) = defense_segment_half_len(d) {
        let (ax, az) = poz2_sim::defense_axis(d.yaw);
        let along = ((x - d.x) * ax + (z - d.z) * az).clamp(-half, half);
        let d2 = xz_dist_sq(d.x + ax * along, d.z + az * along, x, z);
        (d2 <= DEFENSE_SEGMENT_PICK_M * DEFENSE_SEGMENT_PICK_M).then_some(d2)
    } else {
        let r = defense_pick_radius(d.kind);
        let d2 = xz_dist_sq(d.x, d.z, x, z);
        (d2 <= r * r).then_some(d2)
    }
}

/// The local player's own standing field defense under a left click, finished or still
/// under construction (so it can be inspected, cancelled or scuttled).
pub fn own_defense_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<&poz2_sim::FieldDefense> {
    world
        .field_defenses
        .iter()
        .filter(|d| d.owner == pid && !d.destroyed)
        .filter_map(|d| defense_click_dist_sq(d, x, z).map(|d2| (d, d2)))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
        .map(|(d, _)| d)
}

/// What the Cancel / Scuttle button (and the `Delete` key) does for the selected structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M26CancelTarget {
    /// An own base building still under construction: full refund.
    Building(BuildingId),
    /// An own field defense still under construction (sandbags, wire, bunker, cache,
    /// mine, retail construction): full refund.
    Defense(u32),
    /// Own finished sandbags or barbed wire: scuttled for nothing.
    Scuttle(u32),
}

impl M26CancelTarget {
    /// The order the button sends.
    pub fn command(self) -> SimCommand {
        match self {
            M26CancelTarget::Building(building_id) => SimCommand::CancelBuilding { building_id },
            M26CancelTarget::Defense(defense_id) | M26CancelTarget::Scuttle(defense_id) => {
                SimCommand::CancelFieldDefense { defense_id }
            }
        }
    }

    /// The button's label.
    pub fn label(self) -> &'static str {
        match self {
            M26CancelTarget::Building(_) | M26CancelTarget::Defense(_) => {
                "Cancel Construction (Full Refund)"
            }
            M26CancelTarget::Scuttle(_) => "Destroy / Scuttle",
        }
    }
}

/// The order that takes the unit queued last in `pid`'s building `id` out of the queue again.
fn last_queued(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, id: BuildingId) -> Option<SimCommand> {
    let building = world.buildings.iter().find(|b| b.id == id && b.owner == pid)?;
    let queue_index = building.production_queue.len().checked_sub(1)?;
    Some(SimCommand::CancelProduction { building_id: id, queue_index })
}

/// The cancel or scuttle the selected building (`selected_building`) or field defense
/// (`selected_defense`) offers the local player, if any.
pub fn m26_cancel_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_building: Option<BuildingId>,
    selected_defense: Option<u32>,
) -> Option<M26CancelTarget> {
    if let Some(bid) = selected_building
        && world.can_cancel_building(pid, bid) {
            return Some(M26CancelTarget::Building(bid));
        }
    let did = selected_defense?;
    let d = world
        .field_defenses
        .iter()
        .find(|d| d.id == did && d.owner == pid && !d.destroyed)?;
    if d.build_progress < 0.999 {
        Some(M26CancelTarget::Defense(did))
    } else if matches!(d.kind, FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire) {
        Some(M26CancelTarget::Scuttle(did))
    } else {
        None
    }
}

/// An own-team structure infantry can build on, help build or repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildAssistSite {
    Building(BuildingId),
    Defense(u32),
}

/// The unfinished or damaged friendly base building (a destroyed HQ ruin included) or
/// field defense under `(x, z)`: `(site, x, z)` of the nearest. Fences are hit along
/// their whole segment.
pub fn build_assist_site_at(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    x: f32,
    z: f32,
) -> Option<(BuildAssistSite, f32, f32)> {
    let team = world.players.get(pid as usize)?.team;
    let buildings = world
        .buildings
        .iter()
        .filter(|b| {
            b.team == team
                && (structure_needs_repair(b.hp, b.max_hp, b.build_progress)
                    || (b.kind == BuildingKind::Hq && b.hp <= 0.0))
        })
        .map(|b| (BuildAssistSite::Building(b.id), b.x, b.z, xz_dist_sq(b.x, b.z, x, z)))
        .filter(|s| s.3 <= BUILDING_HIT_RADIUS * BUILDING_HIT_RADIUS);
    let defenses = world
        .field_defenses
        .iter()
        .filter(|d| {
            d.team == team && !d.destroyed && (d.build_progress < 0.999 || d.hp < d.max_hp - 0.5)
        })
        .filter_map(|d| {
            let reach = defense_click_dist_sq(d, x, z).or_else(|| {
                // Emplacements and caches: anywhere on the site, like a building.
                let d2 = xz_dist_sq(d.x, d.z, x, z);
                (!is_spline_defense(d.kind) && d2 <= BUILDING_HIT_RADIUS * BUILDING_HIT_RADIUS)
                    .then_some(d2)
            })?;
            Some((BuildAssistSite::Defense(d.id), d.x, d.z, reach))
        });
    buildings
        .chain(defenses)
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .map(|(site, sx, sz, _)| (site, sx, sz))
}

/// The build / assist / repair orders a right click on `site` sends: every selected squad
/// of `pid` that can work it (`poz2_sim::construction::construction_orders::squad_can_build_building` for buildings,
/// `squad_can_build_defense` for an unfinished defense, engineers for a damaged one).
pub fn build_assist_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    site: BuildAssistSite,
) -> Vec<SimCommand> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world
                .squads
                .get(id)
                .is_some_and(|s| s.owner == pid && s.models > 0 && !s.retreating)
        })
        .collect();
    ids.sort_unstable();
    match site {
        BuildAssistSite::Building(building_id) => ids
            .into_iter()
            .filter(|id| world.squads.get(id).is_some_and(poz2_sim::squad_can_build_building))
            .map(|squad_id| SimCommand::ConstructBuilding {
                squad_id,
                building_id,
            })
            .collect(),
        BuildAssistSite::Defense(defense_id) => {
            let Some(d) = world.field_defenses.iter().find(|d| d.id == defense_id) else {
                return Vec::new();
            };
            let unfinished = d.build_progress < 0.999;
            ids.into_iter()
                .filter(|id| {
                    world.squads.get(id).is_some_and(|s| {
                        if unfinished {
                            poz2_sim::squad_can_build_defense(s, d.kind)
                        } else {
                            poz2_sim::squad_can_build_building(s)
                        }
                    })
                })
                .map(|squad_id| SimCommand::ConstructDefense {
                    squad_id,
                    defense_id,
                })
                .collect()
        }
    }
}

/// Whether a right click at `(x, z)` would send the selection to build, assist or repair
/// (the retail build / repair cursor shows).
pub fn build_assist_hover(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> bool {
    !selected.is_empty()
        && build_assist_site_at(world, pid, x, z)
            .is_some_and(|(site, _, _)| !build_assist_commands(world, pid, selected, site).is_empty())
}

/// The downed (abandoned) team weapon nearest `(x, z)` within [`ABANDONED_WEAPON_PICK_M`].
pub fn abandoned_weapon_at(world: &poz2_sim::SimWorld, x: f32, z: f32) -> Option<&poz2_sim::DroppedWeapon> {
    world
        .dropped_weapons
        .iter()
        .map(|d| (d, xz_dist_sq(d.x, d.z, x, z)))
        .filter(|(_, d2)| *d2 <= ABANDONED_WEAPON_PICK_M * ABANDONED_WEAPON_PICK_M)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
        .map(|(d, _)| d)
}

/// Height (m) of the box a click on a tank wreck is tested against.
const WRECK_PICK_HEIGHT_M: f32 = 2.3;

/// The tank wreck a click along `ray`, else at `ground`, lands on: its hull's own box, so the
/// ground between two hulls picks neither.
pub fn wreck_at(world: &poz2_sim::SimWorld, ground: Option<(f32, f32)>, ray: Option<(Vec3, Vec3)>) -> Option<u32> {
    use poz2_sim::vehicles::{vehicle_crush::hull_half_extents, vehicle_wrecks::wreck_profile};
    let hit = |w: &poz2_sim::TankWreck| {
        let (half_len, half_width) = hull_half_extents(wreck_profile(&w.retail_squad, &w.display_name).crush);
        let foot = Vec3::new(w.x, world.surface_at(w.x, w.z), w.z);
        let turn = Quat::from_rotation_y(-w.yaw);
        if let Some((origin, dir)) = ray {
            let (o, d) = (turn * (origin - foot), turn * dir.normalize_or_zero());
            let t = ray_slab(o.x, d.x, -half_width, half_width, (0.0, f32::INFINITY))
                .and_then(|t| ray_slab(o.z, d.z, -half_len, half_len, t))
                .and_then(|t| ray_slab(o.y, d.y, -0.3, WRECK_PICK_HEIGHT_M, t));
            return t.map(|(enter, _)| enter);
        }
        let (x, z) = ground?;
        let at = turn * Vec3::new(x - w.x, 0.0, z - w.z);
        (at.x.abs() <= half_width && at.z.abs() <= half_len).then(|| at.length())
    };
    world
        .wrecks
        .iter()
        .filter_map(|w| Some((hit(w)?, w.id)))
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// Select tank wreck `id` alone, for its card.
fn select_wreck(ctrl: &mut PlayerControlState, id: u32) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_house = None;
    clear_enemy_inspection(ctrl);
    ctrl.selected_wreck = Some(id);
}

/// `A`-click on a downed team weapon: every selected squad of `pid` with a working weapon
/// (tanks, AT guns, AT infantry, mortars, plain infantry) shoots it until it breaks
/// (`SimCommand::AttackAbandonedWeapon`).
pub fn attack_abandoned_weapon_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
    weapon_id: u32,
) -> Vec<SimCommand> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| {
            world.squads.get(id).is_some_and(|s| {
                s.owner == pid && s.models > 0 && !s.retreating && s.weapon_online()
            })
        })
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|squad_id| SimCommand::AttackAbandonedWeapon {
            squad_id,
            weapon_id,
        })
        .collect()
}

/// The ambient garrisonable house under `(x, z)` (standing, garrisoned or a collapsed
/// ruin), nearest first.
pub fn house_at(world: &poz2_sim::SimWorld, x: f32, z: f32) -> Option<&poz2_sim::WorldBuilding> {
    world
        .world_buildings
        .iter()
        .filter(|b| b.num_squad_slots > 0)
        .filter(|b| {
            b.footprint_contains(x, z, HOUSE_PICK_MARGIN_M)
                || xz_dist_sq(b.x, b.z, x, z) <= (b.radius + HOUSE_PICK_MARGIN_M).powi(2)
        })
        .min_by(|a, b| {
            xz_dist_sq(a.x, a.z, x, z)
                .total_cmp(&xz_dist_sq(b.x, b.z, x, z))
                .then(a.id.cmp(&b.id))
        })
}

/// Extra reach (m) round a house's walls for a move order to go inside.
pub const HOUSE_ENTER_MARGIN_M: f32 = 0.5;
/// How high (m) a house's walls stand for a click on them: its ground lies behind it.
pub(crate) const HOUSE_WALL_M: f32 = 3.0;

/// PT-05: the house a right click at `(x, z)` sends squads into, as many as fit
/// ([`squads_that_fit`]): the one under the pointer, by its own walls, seen along the
/// cursor's `ray` or standing on the point itself.
/// A click beside a house is a move order: it used to reach metres past the walls, so a squad
/// told to step out was sent into the house next door.
pub fn house_to_enter(
    world: &poz2_sim::SimWorld,
    x: f32,
    z: f32,
    ray: Option<(Vec3, Vec3)>,
) -> Option<&poz2_sim::WorldBuilding> {
    let at = |x: f32, z: f32, margin: f32| {
        world
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed && b.num_squad_slots > 0 && b.footprint_contains(x, z, margin))
            .min_by(|a, b| {
                xz_dist_sq(a.x, a.z, x, z).total_cmp(&xz_dist_sq(b.x, b.z, x, z)).then(a.id.cmp(&b.id))
            })
    };
    // Where the ray passes over the ground at the height of the walls, from their top down.
    let ground = world.surface_at(x, z);
    let on_wall = ray.filter(|(_, dir)| dir.y < -1.0e-3).and_then(|(from, dir)| {
        (1..=6).rev().find_map(|step| {
            let height = ground + HOUSE_WALL_M * step as f32 / 6.0;
            let p = from + dir * ((height - from.y) / dir.y);
            at(p.x, p.z, 0.0)
        })
    });
    on_wall.or_else(|| at(x, z, HOUSE_ENTER_MARGIN_M))
}

/// Of `selected`, taken in that order, the squads of `pid` that find a place in `house`
/// together. A squad inside already is not among them.
pub(crate) fn squads_that_fit(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    house: &poz2_sim::WorldBuilding,
    selected: &[SquadId],
) -> Vec<SquadId> {
    let mut coming: Vec<&poz2_sim::Squad> = Vec::new();
    for sq in selected.iter().filter_map(|id| world.squads.get(id)) {
        if sq.owner == pid
            && sq.models > 0
            && !sq.role.is_vehicle()
            && !matches!(sq.role, SquadRole::AtGun | SquadRole::Mortar)
            && sq.garrisoned_in != Some(house.id)
            && world.house_has_room_beside(house, sq, &coming)
        {
            coming.push(sq);
        }
    }
    coming.into_iter().map(|sq| sq.id).collect()
}

/// The orders of a right click on `house` with `selected`: in with those that fit, to its
/// walls with the rest. A squad inside already stays there.
/// `None` when nobody fits: the click is a move order like any other, so that a click on its
/// own house brings a squad out.
pub(crate) fn enter_house_orders(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    house: &poz2_sim::WorldBuilding,
    selected: &[SquadId],
    ground_move: impl Fn(SquadId) -> SimCommand,
) -> Option<Vec<SimCommand>> {
    let fit = squads_that_fit(world, pid, house, selected);
    if fit.is_empty() {
        return None;
    }
    let inside = |id: &SquadId| {
        world.squads.get(id).is_some_and(|s| s.garrisoned_in == Some(house.id))
    };
    let orders = selected.iter().filter(|id| !inside(id)).map(|&squad_id| {
        if fit.contains(&squad_id) {
            SimCommand::Garrison { squad_id, building_id: house.id }
        } else {
            ground_move(squad_id)
        }
    });
    Some(orders.collect())
}

/// PT-05: the orders that bring the selected squads out of the houses, trenches and fighting
/// positions they are in.
pub fn leave_building_commands(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected: &HashSet<SquadId>,
) -> Vec<SimCommand> {
    let inside = |id: &SquadId| {
        let sq = world.squads.get(id).filter(|s| s.owner == pid && s.models > 0 && !s.retreating);
        sq.is_some_and(|s| s.garrisoned_in.is_some()) || (sq.is_some() && world.in_fighting_position(*id))
    };
    let mut ids: Vec<SquadId> = selected.iter().copied().filter(inside).collect();
    ids.sort_unstable();
    ids.into_iter().map(|squad_id| SimCommand::Ungarrison { squad_id }).collect()
}

/// Whether any selected squad may Attack Ground (`poz2_sim::squad_can_attack_ground`):
/// cannons, mortars, flamers and hand-held AT. Small arms, MGs and snipers never can.
pub fn selection_can_attack_ground(world: &poz2_sim::SimWorld, selected: &HashSet<SquadId>) -> bool {
    selected
        .iter()
        .filter_map(|id| world.squads.get(id))
        .any(poz2_sim::squad_can_attack_ground)
}

/// The Attack Ground orders for a ground click: only the selected squads that can.
pub fn attack_ground_commands(
    world: &poz2_sim::SimWorld,
    selected: &HashSet<SquadId>,
    x: f32,
    z: f32,
) -> Vec<SimCommand> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| world.squads.get(id).is_some_and(poz2_sim::squad_can_attack_ground))
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|squad_id| SimCommand::AttackGround { squad_id, x, z })
        .collect()
}

/// Drop the abandoned-weapon and house selections when they are gone or something else
/// is selected.
fn retain_m26_world_selection(world: &poz2_sim::SimWorld, ctrl: &mut PlayerControlState) {
    let other = !ctrl.selected.is_empty() || ctrl.selected_building.is_some() || ctrl.selected_defense.is_some();
    // M68b: a beacon selection drops when anything else is selected or the beacon is gone.
    if other
        || ctrl
            .selected_beacon
            .is_some_and(|id| !world.radio_beacons.iter().any(|b| b.id == id && b.hp > 0.0))
    {
        ctrl.selected_beacon = None;
    }
    let other = other || ctrl.selected_beacon.is_some();
    if other
        || ctrl
            .selected_abandoned_weapon
            .is_some_and(|id| !world.dropped_weapons.iter().any(|d| d.id == id))
    {
        ctrl.selected_abandoned_weapon = None;
    }
    if other || ctrl.selected_wreck.is_some_and(|id| !world.wrecks.iter().any(|w| w.id == id)) {
        ctrl.selected_wreck = None;
    }
    if other
        || ctrl
            .selected_house
            .is_some_and(|id| !world.world_buildings.iter().any(|b| b.id == id))
    {
        ctrl.selected_house = None;
    }
}

// ===== Milestone 42b: British Brace Structure and the USF crew dismount gate =====

/// What the "Brace Structure" tile of a selected British emplacement shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BraceTileStatus {
    /// Ready: a click braces it (`SimCommand::BraceEmplacement`).
    Ready,
    /// Braced for this many more seconds (holds fire, takes a quarter damage).
    Braced(f32),
    /// Recharging for this many more seconds.
    Cooldown(f32),
}

impl BraceTileStatus {
    /// Badge under the tile: `Brace`, `Braced 12 s` or `Cooldown 40 s`.
    pub fn badge(self) -> String {
        match self {
            Self::Ready => "Brace".to_string(),
            Self::Braced(s) => format!("Braced {:.0} s", s.max(0.0).ceil()),
            Self::Cooldown(s) => format!("Cooldown {:.0} s", s.max(0.0).ceil()),
        }
    }

    pub fn is_ready(self) -> bool {
        self == Self::Ready
    }
}

/// The selected (`selected_defense`) finished British Bofors, 17-pounder or mortar pit
/// of `pid` that can brace (`brit_emplacement_braced_mp`), if any.
pub fn brace_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<&poz2_sim::FieldDefense> {
    let did = selected_defense?;
    world.field_defenses.iter().find(|d| {
        d.id == did
            && d.owner == pid
            && !d.destroyed
            && d.build_progress >= 0.999
            && d.faction == poz2_sim::Faction::British
            && poz2_sim::SimWorld::emplacement_can_brace(d.kind)
    })
}

/// Brace state of field defense `defense_id`: braced first, then recharging, else ready.
pub fn brace_tile_status(world: &poz2_sim::SimWorld, defense_id: u32) -> BraceTileStatus {
    let left = world.brace_remaining_secs(defense_id);
    if left > 0.0 {
        return BraceTileStatus::Braced(left);
    }
    // The sim's cooldown counts the 20 s brace plus the 75 s recharge.
    let cd = world.brace_cooldown_secs(defense_id);
    if cd > 0.0 {
        BraceTileStatus::Cooldown(cd)
    } else {
        BraceTileStatus::Ready
    }
}

/// The command a click on "Brace Structure" sends, when the selected emplacement is ready.
pub fn brace_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<SimCommand> {
    let d = brace_target(world, pid, selected_defense)?;
    brace_tile_status(world, d.id)
        .is_ready()
        .then_some(SimCommand::BraceEmplacement { defense_id: d.id })
}

// ===== Milestone 66b: British emplacement abilities, hold fire, Forward Assembly, territory =====

/// BUG-239/248: a refused emplacement ability click beyond the ability's range.
pub const EMPLACEMENT_OUT_OF_RANGE_TEXT: &str = "Target is out of range";

/// The field defense kind a structure placement lands as: a `[B]` field defense, or the
/// kind a retail construction (`brit_forward_hq_mp`, the emplacements) places.
pub fn placement_field_kind(mode: PlacementMode) -> Option<FieldDefenseKind> {
    match mode {
        PlacementMode::BuildDefense(kind) => Some(kind),
        PlacementMode::BuildRetail(index) => retail_construction_ebp(index)
            .and_then(|ebp| poz2_sim::construction_runtime(&ebp).field_kind()),
        _ => None,
    }
}

/// BUG-245 / BUG-275: why `pid` may not place the structure of `mode` at `(x, z)` by its
/// territory rule, or `None`: a base building needs its owner's base (an OKW headquarters
/// truck connected friendly ground), a field defense its kind's rule. The sim asks the
/// same two questions when the order arrives.
pub fn placement_territory_block(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    mode: PlacementMode,
    x: f32,
    z: f32,
) -> Option<poz2_sim::TerritoryBlock> {
    if let PlacementMode::Build(_) | PlacementMode::DeploySws(_) = mode {
        return world.base_building_territory_block(pid, x, z);
    }
    world.field_defense_territory_block(pid, placement_field_kind(mode)?, x, z)
}

/// The selected finished British Bofors, 17-pounder or mortar pit of `pid`: the
/// emplacements with abilities and hold fire (BUG-239, BUG-248).
pub fn british_gun_emplacement(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<&poz2_sim::FieldDefense> {
    let did = selected_defense?;
    world.field_defenses.iter().find(|d| {
        d.id == did
            && d.owner == pid
            && !d.destroyed
            && d.hp > 0.0
            && d.build_progress >= 0.999
            && d.faction == poz2_sim::Faction::British
            && matches!(
                d.kind,
                FieldDefenseKind::Bofors | FieldDefenseKind::SeventeenPounder | FieldDefenseKind::MortarPit
            )
    })
}

/// Ability `index` of the selected British emplacement's card
/// (`SimWorld::emplacement_abilities`), with the emplacement.
pub fn emplacement_ability_view(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
    index: usize,
) -> Option<(&poz2_sim::FieldDefense, poz2_sim::construction::emplacement_abilities::EmplacementAbilityView)> {
    let d = british_gun_emplacement(world, pid, selected_defense)?;
    let view = world.emplacement_abilities(d.id).get(index).copied()?;
    Some((d, view))
}

/// Why emplacement ability `view` cannot fire now (`None`: it can, given the munitions).
pub fn emplacement_ability_block(
    world: &poz2_sim::SimWorld,
    defense_id: u32,
    view: &poz2_sim::construction::emplacement_abilities::EmplacementAbilityView,
) -> Option<String> {
    if world.defense_braced(defense_id) {
        return Some("Braced: the emplacement holds every weapon until the brace ends.".to_string());
    }
    if view.active_secs > 0.05 {
        return Some(format!("Active: {:.0} s left.", view.active_secs.ceil()));
    }
    (view.cooldown_secs > 0.05).then(|| format!("Recharging: ready in {:.0} s.", view.cooldown_secs.ceil()))
}

/// The command a click on emplacement ability tile `index` sends at once (an untargeted
/// ability: the 17-pounder's Piercing Shot), when it is ready and paid for.
pub fn emplacement_instant_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
    index: usize,
) -> Option<SimCommand> {
    let (d, view) = emplacement_ability_view(world, pid, selected_defense, index)?;
    let mun = world.players.get(pid as usize)?.resources.munitions;
    (!view.targeted && emplacement_ability_block(world, d.id, &view).is_none() && mun >= view.cost_mun).then_some(
        SimCommand::EmplacementAbility { defense_id: d.id, ability: view.ability, x: d.x, z: d.z },
    )
}

/// A ground click with emplacement ability `ability` of `defense_id` armed: the command,
/// or why the point is refused (out of range).
pub fn emplacement_ability_click(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    defense_id: u32,
    ability: poz2_sim::construction::emplacement_abilities::EmplacementAbility,
    x: f32,
    z: f32,
) -> Result<SimCommand, &'static str> {
    let d = british_gun_emplacement(world, pid, Some(defense_id)).ok_or(EMPLACEMENT_OUT_OF_RANGE_TEXT)?;
    let (_, range, _) = ability.terms();
    if ability.targeted() && (x - d.x).hypot(z - d.z) > range {
        return Err(EMPLACEMENT_OUT_OF_RANGE_TEXT);
    }
    Ok(SimCommand::EmplacementAbility { defense_id, ability, x, z })
}

/// Arm (or, pressed again, disarm) the targeted emplacement ability `index` of the
/// selected emplacement. Returns whether it is armed now.
pub fn arm_emplacement_ability(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
    index: usize,
) -> bool {
    let Some((d, view)) = emplacement_ability_view(world, pid, ctrl.selected_defense, index) else {
        return false;
    };
    if !view.targeted || emplacement_ability_block(world, d.id, &view).is_some() {
        return false;
    }
    let want = (d.id, view.ability);
    if ctrl.arm_emplacement_ability == Some(want) {
        ctrl.arm_emplacement_ability = None;
        return false;
    }
    disarm_click_abilities(ctrl);
    ctrl.mode = PlacementMode::Normal;
    ctrl.arm_emplacement_ability = Some(want);
    true
}

/// Hold Fire on the selected British Bofors, 17-pounder or mortar pit
/// (`SimCommand::ToggleEmplacementHoldFire`).
pub fn emplacement_hold_fire_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<SimCommand> {
    british_gun_emplacement(world, pid, selected_defense)
        .map(|d| SimCommand::ToggleEmplacementHoldFire { defense_id: d.id })
}

/// The selected British Forward Assembly of `pid` (BUG-228), finished.
pub fn forward_assembly_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<&poz2_sim::FieldDefense> {
    let did = selected_defense?;
    world.field_defenses.iter().find(|d| {
        d.id == did
            && d.owner == pid
            && !d.destroyed
            && d.hp > 0.0
            && d.build_progress >= 0.999
            && world.is_forward_assembly(d.id)
    })
}

/// What the British FOB tab stands for: the finished Forward Assemblies and landed Glider
/// Headquarters of `pid`, in the order they were built.
pub fn forward_bases(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId) -> impl Iterator<Item = u32> + '_ {
    let glider = |id| world.retail_construction(id).is_some_and(|p| p.ebp == "glider_headquarters_mp");
    world
        .field_defenses
        .iter()
        .filter(move |d| d.owner == pid && !d.destroyed && d.hp > 0.0 && d.build_progress >= 0.999)
        .map(|d| d.id)
        .filter(move |id| world.is_forward_assembly(*id) || glider(*id))
}

/// Select the forward base of `pid`, or the next one when one is selected already. Whether
/// there is any.
pub fn select_forward_base(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &mut PlayerControlState,
) -> bool {
    let after = |id: &u32| ctrl.selected_defense.is_some_and(|at| *id > at);
    let Some(id) = forward_bases(world, pid).find(after).or_else(|| forward_bases(world, pid).next()) else {
        return false;
    };
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.selected_defense = Some(id);
    ctrl.build_submenu = BuildSubmenu::None;
    ctrl.mode = PlacementMode::Normal;
    ctrl.human_playing_team0 = true;
    true
}

/// The command a click on Forward Assembly upgrade `upgrade` sends: when the selected
/// assembly has no upgrade yet (they are exclusive) and the player can pay.
pub fn forward_assembly_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
    upgrade: poz2_sim::base::forward_assembly::ForwardAssemblyUpgrade,
) -> Option<SimCommand> {
    let d = forward_assembly_target(world, pid, selected_defense)?;
    if world.forward_assembly_status(d.id).upgrade.is_some() || assembly_repair_progress(world, d.id).is_some() {
        return None;
    }
    let r = &world.players.get(pid as usize)?.resources;
    let (mp, mun, _) = upgrade.terms();
    (r.manpower >= mp && r.munitions >= mun)
        .then_some(SimCommand::UpgradeForwardAssembly { defense_id: d.id, upgrade })
}

/// M74 (BUG-396): the selected finished British mortar pit of `pid`, with its second mortar.
pub fn second_mortar_view(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<(&poz2_sim::FieldDefense, poz2_sim::indirect::mortar_pit::SecondTubeStatus)> {
    let d = british_gun_emplacement(world, pid, selected_defense)?;
    Some((d, world.mortar_pit_second_tube(d.id)?))
}

/// The command a click on the second-mortar tile sends: once per pit, when the player can
/// pay.
pub fn second_mortar_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<SimCommand> {
    let (d, st) = second_mortar_view(world, pid, selected_defense)?;
    let manpower = world.players.get(pid as usize)?.resources.manpower;
    (!st.ordered && manpower >= poz2_sim::indirect::mortar_pit::SECOND_TUBE_COST_MP)
        .then_some(SimCommand::UpgradeMortarPit { defense_id: d.id })
}

/// M73: how far Forward Assembly `defense_id` is with Advanced Assembly's repair station,
/// `0..=1` (1 = the Royal Engineers work there); `None` when it was never ordered.
pub fn assembly_repair_progress(world: &poz2_sim::SimWorld, defense_id: u32) -> Option<f32> {
    let left = *world.m72.cards.assemblies.get(&defense_id)?;
    Some((1.0 - left / poz2_sim::commanders::commander_cards::ADVANCED_ASSEMBLY.2).clamp(0.0, 1.0))
}

/// M73: the selected Forward Assembly of a player who owns the Advanced Assembly card
/// (retail shows the upgrade only then, `usage_and_display`).
pub fn assembly_repair_target(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<&poz2_sim::FieldDefense> {
    let card = poz2_sim::DoctrineAbility::by_key("advanced_assembly")?;
    let owned = world.players.get(pid as usize)?.doctrine_unlocks.contains(card.rgd_path);
    forward_assembly_target(world, pid, selected_defense).filter(|_| owned)
}

/// The command a click on the Advanced Assembly tile sends: while the assembly has none of
/// its three exclusive upgrades and the player can pay.
pub fn assembly_repair_command(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    selected_defense: Option<u32>,
) -> Option<SimCommand> {
    let d = assembly_repair_target(world, pid, selected_defense)?;
    if world.forward_assembly_status(d.id).upgrade.is_some() || assembly_repair_progress(world, d.id).is_some() {
        return None;
    }
    let r = &world.players.get(pid as usize)?.resources;
    let (mp, mun, _) = poz2_sim::commanders::commander_cards::ADVANCED_ASSEMBLY;
    (r.manpower >= mp && r.munitions >= mun).then_some(SimCommand::UpgradeBunker {
        defense_id: d.id,
        upgrade: poz2_sim::BunkerUpgrade::Command,
    })
}

/// Whether `squad_id` is stopped enough to drop its crew (Milestone 42: the sim refuses
/// `DismountVehicleCrew` on a vehicle rolling faster than `DISMOUNT_MAX_SPEED_MPS`).
pub fn vehicle_stopped_for_dismount(world: &poz2_sim::SimWorld, squad_id: SquadId) -> bool {
    world
        .squads
        .get(&squad_id)
        .is_some_and(|s| s.cur_speed <= poz2_sim::vehicles::vehicle_crew_repair::DISMOUNT_MAX_SPEED_MPS)
}

/// Whether the local player's `squad_id` can drop its crew right now: a live, crewed,
/// stopped US vehicle (`SimWorld::can_dismount_crew` plus the stop gate).
pub fn can_dismount_crew_now(world: &poz2_sim::SimWorld, pid: poz2_sim::PlayerId, squad_id: SquadId) -> bool {
    world.can_dismount_crew(pid, squad_id) && vehicle_stopped_for_dismount(world, squad_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_box_node_rect_divides_logical_pixels_by_ui_scale() {
        let start = Vec2::new(100.0, 80.0);
        let cur = Vec2::new(270.0, 250.0);
        assert_eq!(
            selection_box_node_rect(start, cur, 1.0),
            (100.0, 80.0, 170.0, 170.0),
            "1080p UiScale leaves logical pixels unchanged"
        );
        let (x, y, w, h) = selection_box_node_rect(start, cur, 1.7);
        assert_eq!(x, 100.0 / 1.7);
        assert_eq!(y, 80.0 / 1.7);
        assert_eq!(w, 170.0 / 1.7);
        assert_eq!(h, 170.0 / 1.7);
        assert_eq!(
            selection_box_node_rect(cur, start, 1.7),
            (x, y, w, h),
            "a reversed drag uses the same min corner"
        );
    }

    #[test]
    fn move_targets_inside_base_structures_are_pushed_to_the_edge() {
        let fp = [(10.0, 10.0, 4.6)];
        let (x, z) = push_out_of_footprints(&fp, 12.0, 10.0);
        assert!((x - (10.0 + 4.6 + FOOTPRINT_CLEARANCE_M)).abs() < 1e-4);
        assert!((z - 10.0).abs() < 1e-4);
        // Targets already clear are untouched.
        assert_eq!(push_out_of_footprints(&fp, 30.0, 30.0), (30.0, 30.0));
        // Dead centre still resolves to a point outside the disc.
        let (cx, cz) = push_out_of_footprints(&fp, 10.0, 10.0);
        let d = ((cx - 10.0).powi(2) + (cz - 10.0).powi(2)).sqrt();
        assert!(d >= 4.6 + FOOTPRINT_CLEARANCE_M - 1e-4);
    }

    #[test]
    fn line_defenses_use_a_tight_pick_radius() {
        assert!(
            defense_pick_radius(FieldDefenseKind::BarbedWire)
                < defense_pick_radius(FieldDefenseKind::Bunker)
        );
        assert!(
            defense_pick_radius(FieldDefenseKind::LandMine)
                < defense_pick_radius(FieldDefenseKind::Sandbags)
        );
    }

    fn drag_yaw(ax: f32, az: f32, cx: f32, cz: f32) -> f32 {
        (cz - az).atan2(cx - ax)
    }

    fn assert_even_spacing(segs: &[(f32, f32, f32)], spacing: f32) {
        assert!(
            segs.len() >= 2,
            "need at least two segments, got {}",
            segs.len()
        );
        for w in segs.windows(2) {
            let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            assert!(
                (d - spacing).abs() < 1e-3,
                "spacing {d} != {spacing} between {:?} and {:?}",
                w[0],
                w[1]
            );
        }
    }

    #[test]
    fn spline_kinds_are_sandbags_wire_and_traps() {
        assert!(is_spline_defense(FieldDefenseKind::Sandbags));
        assert!(is_spline_defense(FieldDefenseKind::BarbedWire));
        assert!(is_spline_defense(FieldDefenseKind::TankTrap));
        assert!(!is_spline_defense(FieldDefenseKind::LandMine));
        assert!(!is_spline_defense(FieldDefenseKind::Bunker));
        assert!(!is_spline_defense(FieldDefenseKind::MortarPit));
        assert!(!is_spline_defense(FieldDefenseKind::Pak43));
    }

    #[test]
    fn quick_click_places_one_segment_on_the_anchor() {
        let segs =
            compute_spline_defense_segments(FieldDefenseKind::Sandbags, 10.0, 20.0, 10.4, 20.2);
        assert_eq!(segs.len(), 1);
        assert!((segs[0].0 - 10.0).abs() < 1e-4);
        assert!((segs[0].1 - 20.0).abs() < 1e-4);
        assert!((segs[0].2 - drag_yaw(10.0, 20.0, 10.4, 20.2)).abs() < 1e-4);

        let zero = compute_spline_defense_segments(FieldDefenseKind::TankTrap, 3.0, 4.0, 3.0, 4.0);
        assert_eq!(zero, vec![(3.0, 4.0, 0.0)]);
    }

    #[test]
    fn twelve_meter_drag_is_three_or_four_even_segments() {
        let cases = [
            // BUG-079: the retail 4.92 m infantry sandbag fence.
            (FieldDefenseKind::Sandbags, 4.92, 3usize),
            (FieldDefenseKind::BarbedWire, 4.5, 3),
            (FieldDefenseKind::TankTrap, 3.5, 4),
        ];
        for (kind, spacing, expect_n) in cases {
            let segs = compute_spline_defense_segments(kind, 0.0, 0.0, 12.0, 0.0);
            assert!(
                (3..=4).contains(&segs.len()),
                "{kind:?} produced {} segments",
                segs.len()
            );
            assert_eq!(segs.len(), expect_n, "{kind:?}");
            assert_even_spacing(&segs, spacing);
            assert!((segs[0].0).abs() < 1e-4 && (segs[0].1).abs() < 1e-4);
            let yaw = drag_yaw(0.0, 0.0, 12.0, 0.0);
            for seg in &segs {
                assert!((seg.2 - yaw).abs() < 1e-4);
                assert!(seg.0 >= -1e-3 && seg.0 <= 12.0 + 1e-3);
            }
        }
    }

    #[test]
    fn max_length_caps_at_six_segments() {
        for kind in [
            FieldDefenseKind::Sandbags,
            FieldDefenseKind::BarbedWire,
            FieldDefenseKind::TankTrap,
        ] {
            let segs = compute_spline_defense_segments(kind, -3.0, 8.0, -3.0 + 80.0, 8.0);
            // The 24 m cap: six wire or trap pieces, five 4.92 m sandbag fences (BUG-079).
            let want = if kind == FieldDefenseKind::Sandbags { 5 } else { 6 };
            assert_eq!(segs.len(), want, "{kind:?}");
            for seg in &segs {
                let d = ((seg.0 + 3.0).powi(2) + (seg.1 - 8.0).powi(2)).sqrt();
                assert!(d <= 24.0 + 1e-3, "{kind:?} segment {d}m past the 24m cap");
                assert!((seg.2 - drag_yaw(-3.0, 8.0, 77.0, 8.0)).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn yaw_matches_the_drag_vector() {
        let (ax, az) = (2.0, -4.0);
        let (cx, cz) = (ax + 9.0, az + 12.0);
        let segs = compute_spline_defense_segments(FieldDefenseKind::BarbedWire, ax, az, cx, cz);
        assert!(!segs.is_empty());
        let expect = drag_yaw(ax, az, cx, cz);
        for seg in &segs {
            assert!((seg.2 - expect).abs() < 1e-4, "yaw {} != {expect}", seg.2);
        }
        let (x1, z1, _) = segs[1];
        let step_yaw = (z1 - segs[0].1).atan2(x1 - segs[0].0);
        assert!((step_yaw - expect).abs() < 1e-4);
    }

    #[test]
    fn building_drag_faces_along_the_stroke_or_toward_map_center() {
        let along_x = building_drag_yaw(0.0, 0.0, 5.0, 0.0);
        assert!((along_x - 5.0f32.atan2(0.0)).abs() < 1e-5);
        let along_z = building_drag_yaw(1.0, 1.0, 1.0, 6.0);
        assert!((along_z - 0.0f32.atan2(5.0)).abs() < 1e-5);
        let click = building_drag_yaw(10.0, 0.0, 10.2, 0.0);
        assert!((click - (-10.0f32).atan2(0.0)).abs() < 1e-5);
        assert!((building_drag_yaw(0.0, 0.0, 0.2, 0.0)).abs() < 1e-5);
    }

    #[test]
    fn default_control_state_has_no_placement_drag() {
        let ctrl = PlayerControlState::default();
        assert!(ctrl.placement_drag_anchor.is_none());
        assert!(ctrl.defense_drag_segments.is_empty());
        assert!(ctrl.building_drag_preview.is_none());
    }

    #[test]
    fn selection_samples_each_living_model_and_skips_dead_models() {
        let points = alive_model_positions(
            10.0,
            20.0,
            3,
            &[1.0, 0.0, 1.0],
            &[(2.0, 0.0), (0.0, 3.0), (-4.0, 0.0)],
        );
        assert_eq!(points, vec![(12.0, 20.0), (6.0, 20.0)]);
        assert_eq!(
            xz_hit_dist_sq(&points, 6.0, 20.0, SOLDIER_HIT_RADIUS),
            Some(0.0)
        );
        assert_eq!(
            xz_hit_dist_sq(&points, 10.0, 20.0, SOLDIER_HIT_RADIUS),
            None
        );
    }

    #[test]
    fn short_move_behind_tank_reverses_but_infantry_does_not() {
        assert!(vehicle_should_reverse(0.0, 0.0, 0.0, 0.0, -10.0));
        assert!(!vehicle_should_reverse(0.0, 0.0, 0.0, 0.0, -25.0));
        assert!(!vehicle_should_reverse(0.0, 0.0, 0.0, 0.0, 10.0));
    }

    #[test]
    fn the_short_reverse_ends_at_18_metres_and_can_be_turned_off() {
        let order = |back: f32, smart: bool| {
            ground_move_command(3, SquadRole::LightTank, 0.0, 0.0, 0.0, 0.0, -back, None, smart)
        };
        assert!(matches!(order(17.0, true), SimCommand::ReverseMove { squad_id: 3, .. }));
        assert!(matches!(order(19.0, true), SimCommand::Move { .. }), "a long way back: it turns");
        assert!(matches!(order(17.0, false), SimCommand::Move { .. }), "option off: always turns");
    }

    fn flat_map() -> poz2_sim::SimWorld {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
        let map = ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    MapPoint {
                        x: -80.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 80.0,
                        y: 0.0,
                        owner_id: 1,
                        ebp_name: "starting_position".into(),
                    },
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 8,
                height: 8,
                cells: vec![0u8; 64],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        };
        let mut world = poz2_sim::SimWorld::from_map(map, 7);
        world.players[0].popcap_max = 200;
        world.players[1].popcap_max = 200;
        world
    }

    fn place(world: &mut poz2_sim::SimWorld, id: SquadId, x: f32, z: f32) {
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
    }

    #[test]
    fn right_click_near_m3a1_issues_board_transport() {
        let mut world = flat_map();
        let m3 = world.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
        let con = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let mg = world.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let enemy_car = world.spawn_squad(1, SquadRole::ScoutVehicle).unwrap();
        place(&mut world, m3, 0.0, 0.0);
        place(&mut world, con, 12.0, 0.0);
        place(&mut world, mg, 14.0, 2.0);
        place(&mut world, enemy_car, 30.0, 0.0);
        let m3_sq = &world.squads[&m3];
        assert!(
            m3_sq.display_name.to_ascii_lowercase().contains("m3a1"),
            "soviet scout is the M3A1 ({})",
            m3_sq.display_name
        );
        assert!(m3_sq.is_transport_capable());
        assert!(world.squads[&con].can_board_transport());
        assert!(!world.squads[&mg].can_board_transport());

        let sim = SimResource {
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
        };
        let view = board_click_view(&sim);
        let order = board_order_for_click(&[con], &view, 1.0, 0.5, 0).expect("click on the M3A1");
        assert!(matches!(
            order.cmds.as_slice(),
            [SimCommand::BoardTransport { squad_id, transport_id }]
                if *squad_id == con && *transport_id == m3
        ));
        assert!(order.x.abs() < 1e-3 && order.z.abs() < 1e-3);

        let mixed = board_order_for_click(&[con, mg], &view, 1.0, 0.0, 0).unwrap();
        assert_eq!(mixed.cmds.len(), 1, "the team weapon stays on foot");
        assert!(matches!(
            mixed.cmds[0],
            SimCommand::BoardTransport { squad_id, transport_id } if squad_id == con && transport_id == m3
        ));
        assert!(board_order_for_click(&[mg], &view, 0.0, 0.0, 0).is_none());
        assert!(
            board_order_for_click(&[con], &view, 6.0, 0.0, 0).is_none(),
            "6 m is outside the 4.5 m board radius"
        );
        assert!(
            board_order_for_click(&[con], &view, 30.0, 0.0, 0).is_none(),
            "an enemy car is not a friendly transport"
        );

        let mut loaded = view;
        for squad in &mut loaded {
            if squad.id == m3 {
                squad.occupant = Some(con);
            }
        }
        assert!(board_order_for_click(&[con], &loaded, 0.0, 0.0, 0).is_none());
        assert!(matches!(
            unload_commands(&[m3, con], &loaded, 0).as_slice(),
            [SimCommand::UnloadTransport { transport_id }] if *transport_id == m3
        ));
        assert!(unload_commands(&[con], &loaded, 0).is_empty());
    }

    #[test]
    fn spline_defense_drag_places_multiple_segments_along_stroke() {
        // BUG-079: sandbag fences step by their retail 4.92 m length.
        let segments =
            compute_spline_defense_segments(FieldDefenseKind::Sandbags, 0.0, 0.0, 10.0, 0.0);
        assert_eq!(segments.len(), 3);
        assert_eq!((segments[0].0, segments[0].1), (0.0, 0.0));
        assert!((segments[1].0 - 4.92).abs() < 1e-4 && segments[1].1 == 0.0);
        assert!((segments[2].0 - 9.84).abs() < 1e-4 && segments[2].1 == 0.0);
    }

    #[test]
    fn shift_click_wraps_queueable_orders_and_leaves_instant_orders_alone() {
        let move_cmd = SimCommand::Move {
            squad_id: 1,
            x: 4.0,
            z: 5.0,
            facing: None,
        };
        match queue_shift_order_typed(true, move_cmd.clone()) {
            SimCommand::QueueOrder {
                squad_id,
                order: poz2_sim::protocol::QueuedOrder::Move { x, z, facing },
            } => {
                assert_eq!(squad_id, 1);
                assert!((x - 4.0).abs() < 1e-4 && (z - 5.0).abs() < 1e-4);
                assert_eq!(facing, None);
            }
            other => panic!("expected a typed QueueOrder Move, got {other:?}"),
        }
        assert_eq!(queue_shift_order_typed(false, move_cmd.clone()), move_cmd);

        for cmd in [
            SimCommand::AttackSquad {
                squad_id: 2,
                target_id: 9,
            },
            SimCommand::AttackBuilding {
                squad_id: 2,
                building_id: 3,
            },
            SimCommand::AttackDrop {
                squad_id: 2,
                drop_id: 4,
            },
            SimCommand::RecrewWeapon {
                squad_id: 2,
                drop_id: 7,
            },
            SimCommand::BoardTransport {
                squad_id: 2,
                transport_id: 8,
            },
            SimCommand::ConstructBuilding {
                squad_id: 2,
                building_id: 5,
            },
            SimCommand::BuildStructure {
                kind: BuildingKind::Barracks,
                x: 1.0,
                z: 2.0,
            },
            SimCommand::CreepingBarrage {
                squad_id: 2,
                start_x: 1.0,
                start_z: 2.0,
                end_x: 3.0,
                end_z: 4.0,
            },
        ] {
            assert!(
                matches!(queue_shift_order_typed(true, cmd), SimCommand::Queued(_)),
                "shift should queue this order"
            );
        }

        let stop = SimCommand::Stop { squad_id: 2 };
        assert_eq!(queue_shift_order_typed(true, stop.clone()), stop);
        let retreat = SimCommand::Retreat { squad_id: 2 };
        assert_eq!(queue_shift_order_typed(true, retreat.clone()), retreat);

        let queued = SimCommand::Queued(Box::new(move_cmd));
        assert!(matches!(
            queue_shift_order_typed(true, queued),
            SimCommand::Queued(_)
        ));

        let pickup = SimCommand::PickupSlotItem {
            squad_id: 2,
            item_id: 11,
        };
        assert!(matches!(
            queue_shift_order_typed(true, pickup),
            SimCommand::Queued(_)
        ));
    }

    fn click_squad(id: SquadId, role: SquadRole, used: u8, max: u8) -> ClickSquad {
        ClickSquad {
            id,
            role,
            slots_used: used,
            slots_max: max,
        }
    }

    fn sample_points() -> Vec<ClickPoint> {
        vec![
            ClickPoint {
                id: 7,
                x: 40.0,
                z: -10.0,
                owner_team: None,
                capture_progress: 1.0,
            },
            ClickPoint {
                id: 8,
                x: 120.0,
                z: 80.0,
                owner_team: Some(1),
                capture_progress: 1.0,
            },
            ClickPoint {
                id: 9,
                x: -30.0,
                z: 20.0,
                owner_team: Some(0),
                capture_progress: 1.0,
            },
        ]
    }

    #[test]
    fn right_click_near_neutral_or_enemy_point_captures_infantry() {
        let points = sample_points();
        let infantry = [click_squad(5, SquadRole::LineInfantry, 0, 2)];
        // 11.9 m east of the neutral flag: on the capture circle's rim, inside the 12 m radius.
        let neutral =
            world_capture_orders(&infantry, &points, 0, 51.9, -10.0).expect("neutral cap");
        assert!(neutral.2);
        assert!(matches!(
            neutral.3.as_slice(),
            [SimCommand::Capture {
                squad_id: 5,
                point_id: 7
            }]
        ));
        assert!((neutral.0 - 40.0).abs() < 1e-3 && (neutral.1 + 10.0).abs() < 1e-3);
        let queued = queue_shift_orders(true, neutral.3);
        assert!(matches!(queued.as_slice(), [SimCommand::QueueOrder { .. }]));

        // Enemy-owned flag, still a capture. Shift wraps it.
        let enemy = world_capture_orders(&infantry, &points, 0, 120.0, 88.0).expect("enemy cap");
        assert!(matches!(
            enemy.3.as_slice(),
            [SimCommand::Capture {
                squad_id: 5,
                point_id: 8
            }]
        ));
        let queued = queue_shift_orders(true, enemy.3);
        assert!(matches!(
            &queued[0],
            SimCommand::QueueOrder {
                order: poz2_sim::protocol::QueuedOrder::Capture { point_id: 8 },
                ..
            }
        ));

        // 12.1 m is open ground: the caller falls through to a plain move.
        assert!(world_capture_orders(&infantry, &points, 0, 52.1, -10.0).is_none());

        // A point we already own is a move, not another capture.
        let owned = world_capture_orders(&infantry, &points, 0, -30.0, 20.0).expect("owned");
        assert!(!owned.2);
        assert!(matches!(
            owned.3.as_slice(),
            [SimCommand::Move { squad_id: 5, .. }]
        ));
        assert!(
            owned
                .3
                .iter()
                .all(|cmd| !matches!(cmd, SimCommand::Capture { .. }))
        );

        // Mixed selection: the squad caps, the tank drives onto the flag.
        let mixed = [
            click_squad(4, SquadRole::LightTank, 0, 0),
            click_squad(1, SquadRole::LineInfantry, 0, 2),
        ];
        let both = world_capture_orders(&mixed, &points, 0, 40.0, -10.0).expect("mixed");
        assert!(matches!(
            &both.3[0],
            SimCommand::Capture {
                squad_id: 1,
                point_id: 7
            }
        ));
        assert!(matches!(
            &both.3[1],
            SimCommand::Move { squad_id: 4, x, z, .. } if (*x - 40.0).abs() < 1e-3 && (*z + 10.0).abs() < 1e-3
        ));
        let queued = queue_shift_orders(true, both.3);
        assert!(
            queued
                .iter()
                .all(|cmd| matches!(cmd, SimCommand::QueueOrder { .. }))
        );
    }

    #[test]
    fn right_click_near_dropped_slot_weapon_picks_it_up() {
        let items = [ClickItem {
            id: 11,
            x: 6.0,
            z: 2.0,
        }];
        let open = [click_squad(3, SquadRole::LineInfantry, 0, 2)];
        let got = world_slot_pickup_orders(&open, &items, 8.0, 2.0, squad_can_pickup_slot).expect("within 4.2 m");
        assert!(matches!(
            got.2.as_slice(),
            [SimCommand::PickupSlotItem {
                squad_id: 3,
                item_id: 11
            }]
        ));
        let queued = queue_shift_orders(true, got.2);
        assert!(matches!(
            &queued[0],
            SimCommand::Queued(inner) if matches!(
                inner.as_ref(),
                SimCommand::PickupSlotItem { squad_id: 3, item_id: 11 }
            )
        ));

        // A full weapon rack does not steal the click from capture or move.
        let full = [click_squad(3, SquadRole::LineInfantry, 2, 2)];
        assert!(world_slot_pickup_orders(&full, &items, 6.0, 2.0, squad_can_pickup_slot).is_none());
        // 4.3 m is outside the pickup radius.
        assert!(world_slot_pickup_orders(&open, &items, 10.3, 2.0, squad_can_pickup_slot).is_none());
        // A tank cannot pick up a Sten.
        let tank = [click_squad(4, SquadRole::LightTank, 0, 0)];
        assert!(world_slot_pickup_orders(&tank, &items, 6.0, 2.0, squad_can_pickup_slot).is_none());
    }

    #[test]
    fn commandos_can_throw_smoke() {
        assert!(can_smoke(SquadRole::Pioneer, "Royal Engineers"));
        assert!(can_smoke(SquadRole::EliteInfantry, "Commando Squad"));
        assert!(can_smoke(SquadRole::LineInfantry, "Commandos"));
        assert!(!can_smoke(SquadRole::LineInfantry, "Infantry Section"));
        assert!(!can_smoke(SquadRole::EliteInfantry, "Panzergrenadiers"));
        assert!(!can_smoke(SquadRole::LightTank, "Cromwell"));
    }

    #[test]
    fn parabolic_grenade_arc_peaks_at_three_and_a_half_metres() {
        let arc = parabolic_grenade_arc(0.0, 0.0, 20.0, 0.0, 11, GRENADE_ARC_APEX_M);
        assert_eq!(arc.len(), 11);
        assert!(arc[0].1.abs() < 1.0e-4, "start lift {}", arc[0].1);
        assert!(arc[10].1.abs() < 1.0e-4, "end lift {}", arc[10].1);
        assert!((arc[0].0).abs() < 1.0e-4 && arc[0].2.abs() < 1.0e-4);
        assert!((arc[10].0 - 20.0).abs() < 1.0e-3 && arc[10].2.abs() < 1.0e-3);
        assert!(
            (arc[5].1 - GRENADE_ARC_APEX_M).abs() < 1.0e-3,
            "midpoint lift {}",
            arc[5].1
        );
        assert!((arc[5].0 - 10.0).abs() < 1.0e-3);
        assert!(arc[2].1 > 1.0 && arc[2].1 < GRENADE_ARC_APEX_M);
        assert!(throw_within_range(19.9, 20.0));
        assert!(!throw_within_range(21.0, 20.0));
        let stagger = creeping_barrage_stagger(0.0, 0.0, 30.0, 0.0);
        assert_eq!(stagger.len(), 3);
        assert!(stagger[0].0.abs() < 1.0e-4 && stagger[0].1.abs() < 1.0e-4);
        assert!((stagger[1].0 - 15.0).abs() < 1.0e-3);
        assert!((stagger[2].0 - 30.0).abs() < 1.0e-3);
    }

    #[test]
    fn creeping_barrage_click_aims_away_from_the_launcher() {
        let (sx, sz, ex, ez) = creeping_barrage_endpoints(0.0, 0.0, 0.0, 40.0, 0.0, None, 30.0);
        assert!((sx - 40.0).abs() < 1e-3 && sz.abs() < 1e-3);
        assert!((ex - 70.0).abs() < 1e-3, "end_x {ex}");
        assert!(ez.abs() < 1e-3, "end_z {ez}");
        match creeping_barrage_command(7, 0.0, 0.0, 0.0, 40.0, 0.0, None, 30.0) {
            SimCommand::CreepingBarrage {
                squad_id,
                start_x,
                start_z,
                end_x,
                end_z,
            } => {
                assert_eq!(squad_id, 7);
                assert!((start_x - 40.0).abs() < 1e-3 && start_z.abs() < 1e-3);
                assert!((end_x - 70.0).abs() < 1e-3 && end_z.abs() < 1e-3);
            }
            other => panic!("expected CreepingBarrage, got {other:?}"),
        }
    }

    #[test]
    fn creeping_barrage_drag_aims_along_the_stroke() {
        let (sx, sz, ex, ez) =
            creeping_barrage_endpoints(0.0, 0.0, 0.0, 10.0, 0.0, Some((10.0, 8.0)), 30.0);
        assert!((sx - 10.0).abs() < 1e-3 && sz.abs() < 1e-3);
        assert!((ex - 10.0).abs() < 1e-3, "end_x {ex}");
        assert!((ez - 30.0).abs() < 1e-3, "end_z {ez}");
        // A nudge shorter than 1.5 m is a click, aimed away from the launcher.
        let (_, _, ex2, ez2) =
            creeping_barrage_endpoints(0.0, 0.0, 0.0, 10.0, 0.0, Some((10.4, 0.0)), 30.0);
        assert!(
            (ex2 - 40.0).abs() < 1e-3,
            "short drag ignored, got end_x {ex2}"
        );
        assert!(ez2.abs() < 1e-3);
    }
}

#[cfg(test)]
mod milestone18_wave3_hud_tests {
    use super::*;

    pub(super) fn usf_world() -> poz2_sim::SimWorld {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
        let map = ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    MapPoint {
                        x: -80.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 80.0,
                        y: 0.0,
                        owner_id: 1,
                        ebp_name: "starting_position".into(),
                    },
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 8,
                height: 8,
                cells: vec![0u8; 64],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        };
        let mut world = poz2_sim::SimWorld::from_map(map, 7);
        world.players[0].faction = poz2_sim::Faction::UsForces;
        world.players[0].popcap_max = 200;
        world.players[1].popcap_max = 200;
        world
    }

    fn place(world: &mut poz2_sim::SimWorld, id: SquadId, x: f32, z: f32) {
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
    }

    fn roster(world: &mut poz2_sim::SimWorld, stem: &str) -> SquadId {
        let unit = poz2_sim::roster_unit(stem).expect("roster unit");
        let bp = world.stats.roster_blueprint(unit);
        world.spawn_blueprint(0, bp).expect("spawned")
    }

    /// Milestone 33: infantry hovering an abandoned vehicle gets the recrew hint and a
    /// right click recrews it; an `A`-click on an abandoned enemy hull attacks it instead.
    #[test]
    fn abandoned_vehicle_recrew_hint_right_click_recrews_and_a_click_destroys() {
        let mut world = usf_world();
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let tank = world.spawn_squad(0, SquadRole::LightTank).unwrap();
        let enemy = world.spawn_squad(1, SquadRole::LightTank).unwrap();
        place(&mut world, rifle, 0.0, 0.0);
        place(&mut world, tank, 12.0, 0.0);
        place(&mut world, enemy, 40.0, 0.0);
        let inf_sel: HashSet<SquadId> = [rifle].into_iter().collect();
        let tank_sel: HashSet<SquadId> = [tank].into_iter().collect();

        // Crewed vehicles: no recrew hint, no special A-click.
        assert_eq!(recrew_hover_target(&world, 0, &inf_sel, 40.5, 0.0), None);
        assert!(attack_abandoned_vehicle_order(&world, 0, &inf_sel, 40.5, 0.0).is_none());

        world.squads.get_mut(&enemy).unwrap().abandoned_vehicle = true;
        // Hovering the abandoned enemy hull with infantry: the recrew hint sits on it.
        assert_eq!(recrew_hover_target(&world, 0, &inf_sel, 40.5, 0.5), Some((40.0, 0.0)));
        // A tank cannot climb into another tank.
        assert_eq!(recrew_hover_target(&world, 0, &tank_sel, 40.5, 0.5), None);
        // Right-click: only the infantry gets the recrew order.
        let (vx, vz, cmds) =
            recrew_order_for_click(&world, 0, &[tank, rifle], 40.5, 0.5).expect("recrew order");
        assert_eq!((vx, vz), (40.0, 0.0));
        assert_eq!(cmds, vec![SimCommand::RecrewVehicle { squad_id: rifle, vehicle_id: enemy }]);
        // Far from the hull it is a plain move.
        assert!(recrew_order_for_click(&world, 0, &[rifle], 60.0, 0.0).is_none());

        // `A`-click on it: every selected squad attacks it.
        let both: HashSet<SquadId> = [rifle, tank].into_iter().collect();
        let (ax, az, cmds) =
            attack_abandoned_vehicle_order(&world, 0, &both, 40.5, 0.5).expect("attack order");
        assert_eq!((ax, az), (40.0, 0.0));
        let mut want = vec![
            SimCommand::AttackSquad { squad_id: rifle, target_id: enemy },
            SimCommand::AttackSquad { squad_id: tank, target_id: enemy },
        ];
        want.sort_by_key(|c| match c {
            SimCommand::AttackSquad { squad_id, .. } => *squad_id,
            _ => 0,
        });
        assert_eq!(cmds, want);
        // Our own abandoned tank is never an `A`-click target.
        world.squads.get_mut(&tank).unwrap().abandoned_vehicle = true;
        assert!(attack_abandoned_vehicle_order(&world, 0, &inf_sel, 12.5, 0.0).is_none());
        assert_eq!(recrew_hover_target(&world, 0, &inf_sel, 12.5, 0.0), Some((12.0, 0.0)));
    }

    #[test]
    fn right_click_on_an_empty_vehicle_with_its_dismounted_crew_recrews_it() {
        let mut world = usf_world();
        let sherman = roster(&mut world, "m4a3_sherman_squad_mp");
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        place(&mut world, sherman, 0.0, 0.0);
        place(&mut world, rifle, 15.0, 0.0);
        // Crewed: nothing to recrew.
        assert!(recrew_order_for_click(&world, 0, &[rifle], 0.5, 0.5).is_none());

        let before: HashSet<SquadId> = world.squads.keys().copied().collect();
        world.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: sherman }]);
        let crew = *world
            .squads
            .keys()
            .find(|id| !before.contains(id))
            .expect("vehicle crew");
        assert!(world.squads[&sherman].abandoned_vehicle);
        assert_eq!(world.squads[&crew].retail_squad, poz2_sim::US_VEHICLE_CREW_SQUAD);
        place(&mut world, crew, 10.0, 0.0);

        // Since Milestone 33 riflemen may recrew an abandoned tank too, but the vehicle's
        // own crew is picked first and only one squad gets the order.
        let (_, _, cmds) =
            recrew_order_for_click(&world, 0, &[rifle], 0.5, 0.5).expect("riflemen recrew");
        assert_eq!(cmds, vec![SimCommand::RecrewVehicle { squad_id: rifle, vehicle_id: sherman }]);
        let (vx, vz, cmds) =
            recrew_order_for_click(&world, 0, &[rifle, crew], 0.5, 0.5).expect("recrew order");
        assert_eq!((vx, vz), (0.0, 0.0));
        assert_eq!(
            cmds,
            vec![SimCommand::RecrewVehicle {
                squad_id: crew,
                vehicle_id: sherman
            }]
        );
        // A click far from the hull is an ordinary move.
        assert!(recrew_order_for_click(&world, 0, &[crew], 20.0, 0.0).is_none());
        // An enemy's abandoned vehicle may be taken over by our infantry.
        world.squads.get_mut(&sherman).unwrap().owner = 1;
        world.squads.get_mut(&sherman).unwrap().team = 1;
        let (_, _, cmds) =
            recrew_order_for_click(&world, 0, &[rifle], 0.5, 0.5).expect("capture the hull");
        assert_eq!(cmds, vec![SimCommand::RecrewVehicle { squad_id: rifle, vehicle_id: sherman }]);
        world.squads.get_mut(&sherman).unwrap().owner = 0;
        world.squads.get_mut(&sherman).unwrap().team = 0;

        // The WC54 medics climb back into the ambulance the same way.
        let amb = roster(&mut world, "dodge_wc51_ambulance_squad_mp");
        place(&mut world, amb, 40.0, 0.0);
        let before: HashSet<SquadId> = world.squads.keys().copied().collect();
        world.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: amb }]);
        let medics = *world
            .squads
            .keys()
            .find(|id| !before.contains(id))
            .expect("medic squad");
        assert_eq!(world.squads[&medics].retail_squad, poz2_sim::US_MEDIC_SQUAD);
        let (_, _, cmds) =
            recrew_order_for_click(&world, 0, &[medics], 40.5, 0.0).expect("medics recrew");
        assert_eq!(
            cmds,
            vec![SimCommand::RecrewVehicle {
                squad_id: medics,
                vehicle_id: amb
            }]
        );
    }

    #[test]
    fn armed_radio_beacon_plants_at_the_clicked_point_then_recharges() {
        let mut world = usf_world();
        let pf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        world.squads.get_mut(&pf).unwrap().retail_squad = "pathfinder_squad_mp".into();
        place(&mut world, pf, 0.0, 0.0);
        place(&mut world, rifle, 4.0, 0.0);
        let selected: HashSet<SquadId> = [pf, rifle].into_iter().collect();
        assert!(selection_has_pathfinder(&world, 0, &selected));
        assert!(!selection_has_pathfinder(&world, 0, &[rifle].into_iter().collect()));
        // Riflemen alone plant nothing.
        let only_rifle: HashSet<SquadId> = [rifle].into_iter().collect();
        assert!(radio_beacon_command(&world, 0, &only_rifle, 10.0, 12.0).is_none());

        let cmd = radio_beacon_command(&world, 0, &selected, 10.0, 12.0).expect("beacon order");
        assert_eq!(
            cmd,
            SimCommand::PlaceRadioBeacon {
                squad_id: pf,
                x: 10.0,
                z: 12.0
            }
        );
        // Off the playable map: refused.
        assert!(radio_beacon_command(&world, 0, &selected, 500.0, 0.0).is_none());
        world.apply_commands(0, &[cmd]);
        assert_eq!(world.radio_beacons.len(), 1);
        assert!(world.radio_beacon_recharge_secs(pf) > 0.0);
        assert!(
            radio_beacon_command(&world, 0, &selected, -10.0, 12.0).is_none(),
            "recharging"
        );
        // The flag defaults off, so `PlacementMode` matches elsewhere are untouched.
        assert!(!PlayerControlState::default().arm_radio_beacon);
    }
}

#[cfg(test)]
mod milestone20_lane_b_input_tests {
    use super::milestone18_wave3_hud_tests::usf_world;
    use super::*;

    #[test]
    fn right_click_with_a_building_selected_sets_its_rally_point() {
        let mut world = usf_world();
        let own = world
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.hp > 0.0)
            .map(|b| b.id)
            .expect("own HQ");
        let cmd = building_rally_command(&world, 0, Some(own), false, 12.0, -7.5);
        assert_eq!(
            cmd,
            Some(SimCommand::SetBuildingRallyPoint {
                building_id: own,
                x: 12.0,
                z: -7.5
            })
        );
        world.apply_commands(0, &[cmd.unwrap()]);
        let b = world.buildings.iter().find(|b| b.id == own).unwrap();
        assert_eq!(b.rally_point, Some((12.0, -7.5)));
        // Squads selected: the right click stays a squad order.
        assert_eq!(building_rally_command(&world, 0, Some(own), true, 1.0, 1.0), None);
        // Nothing selected, or someone else's building: no order.
        assert_eq!(building_rally_command(&world, 0, None, false, 1.0, 1.0), None);
        if let Some(enemy) = world.buildings.iter().find(|b| b.owner == 1).map(|b| b.id) {
            assert_eq!(building_rally_command(&world, 0, Some(enemy), false, 1.0, 1.0), None);
        }
        // A destroyed building takes no rally point.
        world.buildings.iter_mut().find(|b| b.id == own).unwrap().hp = 0.0;
        assert_eq!(building_rally_command(&world, 0, Some(own), false, 1.0, 1.0), None);
    }

    #[test]
    fn aiming_an_offmap_strike_into_fog_or_a_base_is_refused() {
        let world = usf_world();
        let strike = PlacementMode::CommanderAbility(CommanderAbilityKind::IncendiaryBarrage);
        let (ox, oz) = (world.players[0].hq_x, world.players[0].hq_z);
        // Far from anything team 0 sees: fog of war.
        assert_eq!(
            offmap_target_block(&world, 0, strike, -ox, 100.0),
            world.commander_ability_target_block(
                0,
                CommanderAbilityKind::IncendiaryBarrage,
                -ox,
                100.0
            )
        );
        assert_eq!(
            offmap_target_block(&world, 0, strike, -ox, 100.0),
            Some(DoctrineTargetBlock::FogOfWar)
        );
        // Beside its own HQ: a base sector.
        assert_eq!(
            offmap_target_block(&world, 0, strike, ox + 5.0, oz),
            Some(DoctrineTargetBlock::BaseSector)
        );
        // Other modes never refuse.
        for mode in [
            PlacementMode::Normal,
            PlacementMode::AttackMove,
            PlacementMode::Build(BuildingKind::Barracks),
        ] {
            assert_eq!(offmap_target_block(&world, 0, mode, -ox, 100.0), None, "{mode:?}");
        }
        assert!(TARGET_BLOCK_FLASH_SECS > 1.0);
    }

    #[test]
    fn replay_state_reports_playback_for_the_input_gate() {
        let mut replay = crate::lobby::ReplayPlaybackState::default();
        assert!(!crate::gui::replay_playback_active(Some(&replay)));
        replay.active = true;
        assert!(crate::gui::replay_playback_active(Some(&replay)));
    }
}

#[cfg(test)]
mod milestone21_lane_b_input_tests {
    use super::*;

    pub(super) fn flat_world() -> poz2_sim::SimWorld {
        flat_world_with_cover(8, vec![0u8; 64])
    }

    /// Square cover grid `side` x `side` over the 256 m map.
    fn flat_world_with_cover(side: usize, cells: Vec<u8>) -> poz2_sim::SimWorld {
        flat_world_with_cover_objects(side, cells, Vec::new())
    }

    /// [`flat_world_with_cover`] with map cover objects (fences, walls) on it.
    pub(super) fn flat_world_with_cover_objects(
        side: usize,
        cells: Vec<u8>,
        objects: Vec<poz2_map::CoverObject>,
    ) -> poz2_sim::SimWorld {
        flat_world_with_map_props(side, cells, objects, Vec::new())
    }

    /// [`flat_world_with_cover_objects`] with retail placed props (wall pieces) too.
    pub(super) fn flat_world_with_map_props(
        side: usize,
        cells: Vec<u8>,
        objects: Vec<poz2_map::CoverObject>,
        placed_entities: Vec<poz2_map::PlacedEntity>,
    ) -> poz2_sim::SimWorld {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
        // 8 x 8 cover cells over 256 m: 32 m per cell.
        let map = ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    MapPoint {
                        x: -80.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 80.0,
                        y: 0.0,
                        owner_id: 1,
                        ebp_name: "starting_position".into(),
                    },
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: side,
                height: side,
                cells,
                objects,
            },
            placed_entities,
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        };
        let mut world = poz2_sim::SimWorld::from_map(map, 7);
        world.players[0].popcap_max = 200;
        world.players[1].popcap_max = 200;
        world.players[0].faction = poz2_sim::Faction::Soviet;
        world.players[1].faction = poz2_sim::Faction::Wehrmacht;
        world
    }

    pub(super) fn put(world: &mut poz2_sim::SimWorld, id: SquadId, x: f32, z: f32) {
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
    }

    pub(super) fn sandbags(world: &mut poz2_sim::SimWorld, x: f32, z: f32, yaw: f32) {
        let kind = FieldDefenseKind::Sandbags;
        world.field_defenses.push(poz2_sim::FieldDefense {
            id: 900,
            owner: 0,
            team: world.players[0].team,
            faction: world.players[0].faction,
            kind,
            x,
            z,
            yaw,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
    }

    pub(super) fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    #[test]
    fn right_click_on_sandbags_vaults_to_the_far_side() {
        let mut world = flat_world();
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        // A wall along z: `defense_axis(PI / 2)` runs along +z, so its normal is +x / -x.
        sandbags(&mut world, 10.0, 0.0, std::f32::consts::FRAC_PI_2);
        put(&mut world, inf, 5.0, 0.0);
        let (target, cmds) =
            vault_order_for_click(&world, 0, &set(&[inf]), 10.2, 0.5).expect("vault");
        assert!((target.barrier_x - 10.0).abs() < 1e-3);
        assert!(target.land_x > 10.0 + 1.0, "lands past the wall: {target:?}");
        assert!((target.land_x - (10.0 + VAULT_LANDING_M)).abs() < 1e-3);
        // Milestone 55 (BUG-105): with Auto-Vault off (the default) a right-click on a
        // sandbag wall is the sim's explicit vault order over that barrier.
        assert!(!world.auto_vault(0));
        assert_eq!(
            cmds,
            vec![SimCommand::VaultBarrier {
                squad_ids: vec![inf],
                x: target.barrier_x,
                z: target.barrier_z,
            }]
        );
        // With Auto-Vault on, the sim vaults on its own: the click is a vault move.
        world.set_auto_vault(0, true);
        let (_, auto) = vault_order_for_click(&world, 0, &set(&[inf]), 10.2, 0.5).expect("vault");
        assert_eq!(
            auto,
            vec![SimCommand::VaultCover {
                squad_id: inf,
                x: target.land_x,
                z: target.land_z,
            }]
        );
        world.set_auto_vault(0, false);
        // From the other side the landing flips.
        put(&mut world, inf, 15.0, 0.0);
        let (back, _) = vault_order_for_click(&world, 0, &set(&[inf]), 10.0, 0.0).unwrap();
        assert!(back.land_x < 10.0 - 1.0, "{back:?}");
        // Too far from the barrier: a plain move into cover, not a vault.
        put(&mut world, inf, 10.0 - VAULT_REACH_M - 4.0, 0.0);
        assert!(vault_order_for_click(&world, 0, &set(&[inf]), 10.0, 0.0).is_none());
        // Clicking open ground beside nothing vaults nothing.
        put(&mut world, inf, 5.0, 0.0);
        assert!(vault_order_for_click(&world, 0, &set(&[inf]), 5.0, 30.0).is_none());
        // Team weapons and enemy squads never vault.
        let mg = world.spawn_squad(0, SquadRole::MachineGun).unwrap();
        put(&mut world, mg, 5.0, 0.0);
        assert!(vault_order_for_click(&world, 0, &set(&[mg]), 10.0, 0.0).is_none());
        assert!(vault_order_for_click(&world, 1, &set(&[inf]), 10.0, 0.0).is_none());
    }

    #[test]
    fn thin_light_cover_vaults_but_wide_cover_and_heavy_cover_do_not() {
        // Whole map in light cover: no open ground beyond the click, so no vault.
        // Heavy cover (hedgerow) never vaults, and open ground has nothing to vault.
        for cell in [1u8, 2, 0] {
            let mut world = flat_world_with_cover(8, vec![cell; 64]);
            let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            put(&mut world, inf, 0.0, 0.0);
            assert!(
                vault_order_for_click(&world, 0, &set(&[inf]), 2.0, 0.0).is_none(),
                "cover cell {cell}"
            );
        }
    }

    #[test]
    fn a_thin_low_wall_vaults_to_the_open_ground_beyond_it() {
        // 2 m cells; one light-cover column covering x in [12, 14).
        let side = 128;
        let mut cells = vec![0u8; side * side];
        for row in 0..side {
            cells[row * side + 70] = 1;
        }
        let mut world = flat_world_with_cover(side, cells);
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, inf, 5.0, 0.0);
        let (target, cmds) =
            vault_order_for_click(&world, 0, &set(&[inf]), 13.0, 0.0).expect("vault the wall");
        assert_eq!((target.barrier_x, target.barrier_z), (13.0, 0.0));
        assert!(target.land_x >= 14.0, "lands on the open side: {target:?}");
        assert!(target.land_z.abs() < 1e-3);
        // M68 BUG-263b: 8 m out is past the sim's 6 m hop reach, so the squad walks up
        // to the wall first and the vault waits in its order queue (the sim used to drop
        // the lone `VaultCover`).
        assert_eq!(cmds.len(), 2);
        assert!(matches!(cmds[0], SimCommand::Move { squad_id, .. } if squad_id == inf));
        assert!(matches!(&cmds[1], SimCommand::Queued(v) if matches!(**v, SimCommand::VaultCover { .. })));
    }

    #[test]
    fn walk_on_troops_cannot_be_picked_and_orders_stay_inside_the_map() {
        let world = flat_world();
        assert!(inside_playable(&world, 0.0, 0.0));
        assert!(inside_playable(&world, 128.0, -128.0));
        assert!(!inside_playable(&world, 131.0, 0.0));
        assert!(!inside_playable(&world, 0.0, -140.0));
        let edge = 128.0 - MAP_EDGE_ORDER_MARGIN_M;
        assert_eq!(clamp_order_target(&world, 500.0, -500.0), (edge, -edge));
        assert_eq!(clamp_order_target(&world, 10.0, -20.0), (10.0, -20.0));
        assert_eq!(clamp_order_target(&world, -127.0, 127.5), (-edge, edge));
    }

    /// Issue #33: retail paints the frame off the middle of most maps, so one side of the ground
    /// took orders the squads could not follow and the other refused good ones.
    #[test]
    fn orders_go_by_the_painted_frame_and_not_by_the_middle_of_the_map() {
        let mut world = flat_world();
        world.playable_frame = Some(poz2_map::PlayableBounds { min_x: -100.0, max_x: 60.0, min_z: -40.0, max_z: 120.0 });
        for (x, z, inside) in
            [(-99.0, 0.0, true), (99.0, 0.0, false), (61.0, 0.0, false), (0.0, 119.0, true), (0.0, -41.0, false)]
        {
            assert_eq!(inside_playable(&world, x, z), inside, "({x}, {z})");
        }
        let m = MAP_EDGE_ORDER_MARGIN_M;
        assert_eq!(clamp_order_target(&world, 500.0, -500.0), (60.0 - m, -40.0 + m));
        assert_eq!(clamp_order_target(&world, -500.0, 500.0), (-100.0 + m, 120.0 - m));
        assert_eq!(clamp_order_target(&world, f32::NAN, f32::INFINITY), (0.0, 0.0));
        // Middle of the map outside the frame: the nearest spot that is in it.
        world.playable_frame = Some(poz2_map::PlayableBounds { min_x: 20.0, max_x: 60.0, min_z: -40.0, max_z: 120.0 });
        assert_eq!(clamp_order_target(&world, f32::NAN, 5.0), (20.0 + m, 5.0));
    }

    /// A Conscript's sandbag drag steps by the sim's full wide wall (6 m) so walls sit
    /// end to end; an engineer's line keeps the ordinary spacing. Walk-on squads outside
    /// the battlefield are not selectable.
    #[test]
    fn conscript_sandbag_drag_uses_the_wide_wall_and_walk_ons_stay_unselectable() {
        let mut world = flat_world();
        let con = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let eng = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        assert!(poz2_sim::lays_wide_sandbags(&world.squads[&con]));
        assert!(!poz2_sim::lays_wide_sandbags(&world.squads[&eng]));
        let wide = 2.0 * poz2_sim::CONSCRIPT_SANDBAG_HALF_LEN_M;
        let bags = FieldDefenseKind::Sandbags;
        let segs = defense_line_segments(&world, bags, Some(con), (0.0, 0.0), (24.0, 0.0));
        assert_eq!(wide, poz2_sim::construction::sandbag_lines::SOVIET_SANDBAG_LEN_M);
        assert!((wide - 9.6).abs() < 1e-4, "{wide}");
        assert_eq!(segs.len(), 3, "24 m of 9.6 m walls: {segs:?}");
        for w in segs.windows(2) {
            assert!(((w[1].0 - w[0].0) - wide).abs() < 1e-4, "{segs:?}");
        }
        // BUG-079: an engineer's line steps by its own army's retail piece.
        let eng_len = sandbag_piece_len(world.squads[&eng].origin_faction);
        let segs = defense_line_segments(&world, bags, Some(eng), (0.0, 0.0), (24.0, 0.0));
        for w in segs.windows(2) {
            assert!(((w[1].0 - w[0].0) - eng_len).abs() < 1e-4, "{segs:?}");
        }
        assert!(!builds_wide_sandbags(&world, FieldDefenseKind::BarbedWire, Some(con)));
        assert_eq!(defense_builder_id(&world, &[con, eng]), Some(con), "the one with the focus");
        assert_eq!(defense_builder_id(&world, &[eng, con]), Some(eng));

        assert!(squad_selectable(&world, &world.squads[&con]));
        world.squads.get_mut(&con).unwrap().x = world.playable_width * 0.5 + 15.0;
        assert!(world.is_entering_battlefield(&world.squads[&con]));
        assert!(!squad_selectable(&world, &world.squads[&con]));
    }

    #[test]
    fn tripwire_flare_needs_a_vet1_conscript_and_ten_munitions() {
        let mut world = flat_world();
        let con = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let sq = &world.squads[&con];
        assert!(
            poz2_sim::is_conscript_squad(sq.origin_faction, sq.role, &sq.display_name),
            "{}",
            sq.display_name
        );
        world.players[0].resources.munitions = 50.0;
        let sel = set(&[con]);
        assert!(tripwire_flare_squads(&world, 0, &sel).is_empty(), "Vet 0 is locked");
        assert_eq!(tripwire_flare_command(&world, 0, &sel, 4.0, 4.0), None);
        world.squads.get_mut(&con).unwrap().vet_level = 1;
        assert_eq!(tripwire_flare_squads(&world, 0, &sel), vec![con]);
        assert_eq!(
            tripwire_flare_command(&world, 0, &sel, 4.0, 900.0),
            Some(SimCommand::PlantTripwireFlare {
                squad_id: con,
                x: 4.0,
                z: 128.0 - MAP_EDGE_ORDER_MARGIN_M,
            })
        );
        world.players[0].resources.munitions = TRIPWIRE_FLARE_COST_MUN - 1.0;
        assert_eq!(tripwire_flare_command(&world, 0, &sel, 4.0, 4.0), None);
    }

    #[test]
    fn target_weak_point_needs_a_vet1_pak40_an_enemy_vehicle_and_35_munitions() {
        let mut world = flat_world();
        let pak = world.spawn_squad(1, SquadRole::AtGun).unwrap();
        let tank = world.spawn_squad(0, SquadRole::LightTank).unwrap();
        put(&mut world, pak, 0.0, 0.0);
        put(&mut world, tank, 30.0, 0.0);
        world.squads.get_mut(&pak).unwrap().retail_squad = PAK40_SBPS.to_string();
        world.players[1].resources.munitions = 100.0;
        let sel = set(&[pak]);
        assert!(target_weak_point_squads(&world, 1, &sel).is_empty());
        world.squads.get_mut(&pak).unwrap().vet_level = 1;
        assert_eq!(target_weak_point_squads(&world, 1, &sel), vec![pak]);
        assert_eq!(enemy_vehicle_at(&world, 1, 30.5, 0.5), Some(tank));
        assert_eq!(
            target_weak_point_command(&world, 1, &sel, 30.5, 0.5),
            Some(SimCommand::TargetWeakPoint {
                squad_id: pak,
                target_id: tank,
            })
        );
        // Ground with no vehicle: no order.
        assert_eq!(target_weak_point_command(&world, 1, &sel, -60.0, 60.0), None);
        // A ZiS-3 never fires it.
        world.squads.get_mut(&pak).unwrap().retail_squad = ZIS3_SBPS.to_string();
        assert_eq!(target_weak_point_command(&world, 1, &sel, 30.5, 0.5), None);
        world.squads.get_mut(&pak).unwrap().retail_squad = PAK40_SBPS.to_string();
        world.players[1].resources.munitions = TARGET_WEAK_POINT_COST_MUN - 1.0;
        assert_eq!(target_weak_point_command(&world, 1, &sel, 30.5, 0.5), None);
    }

    #[test]
    fn recrew_hint_needs_infantry_beside_a_decrewed_weapon() {
        let mut world = flat_world();
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let mg = world.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let sel = set(&[inf]);
        assert_eq!(recrew_hover_target(&world, 0, &sel, 20.0, 20.0), None);
        world.dropped_weapons.push(poz2_sim::DroppedWeapon {
            id: 1,
            role: SquadRole::MachineGun,
            faction: poz2_sim::Faction::Wehrmacht,
            x: 20.0,
            z: 20.0,
            hp: 120.0,
            max_hp: 120.0,
            yaw: 0.0,
            display_name: "MG42".into(),
            weapon: None,
            retail_squad: String::new(),
        });
        assert_eq!(recrew_hover_target(&world, 0, &sel, 21.0, 21.0), Some((20.0, 20.0)));
        assert_eq!(recrew_hover_target(&world, 0, &sel, 30.0, 30.0), None);
        // A team weapon crew cannot pick up another weapon.
        assert_eq!(recrew_hover_target(&world, 0, &set(&[mg]), 20.0, 20.0), None);
    }

    #[test]
    fn engineers_never_place_an_hq_but_repair_a_ruined_one() {
        assert!(!engineer_may_place(BuildingKind::Hq));
        assert!(engineer_may_place(BuildingKind::Barracks));
        let mut world = flat_world();
        let eng = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let (hq_id, hx, hz) = world
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .map(|b| (b.id, b.x, b.z))
            .expect("own HQ");
        // A full-health HQ needs no repair.
        assert!(hq_repair_commands(&world, 0, &set(&[eng]), hx, hz).is_none());
        let hq = world.buildings.iter_mut().find(|b| b.id == hq_id).unwrap();
        hq.hp = 0.0;
        assert!(building_selectable(hq), "the ruin stays selectable");
        let (x, z, cmds) = hq_repair_commands(&world, 0, &set(&[eng, inf]), hx, hz).unwrap();
        assert_eq!((x, z), (hx, hz));
        assert_eq!(
            cmds,
            vec![SimCommand::ConstructBuilding {
                squad_id: eng,
                building_id: hq_id,
            }],
            "only engineers repair"
        );
        assert!(hq_repair_commands(&world, 0, &set(&[inf]), hx, hz).is_none());
        // Other ruins are not selectable.
        let mut other = world.buildings.iter().find(|b| b.id == hq_id).unwrap().clone();
        other.kind = BuildingKind::Barracks;
        assert!(!building_selectable(&other));
    }

    /// Bevy only reports overlapping queries when a system initializes.
    #[test]
    fn input_systems_have_no_conflicting_queries() {
        fn init<M>(sys: impl IntoSystem<(), (), M>) {
            let mut world = World::new();
            let mut sys = IntoSystem::into_system(sys);
            sys.initialize(&mut world);
        }
        init(handle_player_rts_input);
    }

    #[test]
    fn creeping_barrage_drag_clears_with_the_placement_preview() {
        let mut ctrl = PlayerControlState {
            creeping_drag_start: Some((1.0, 2.0)),
            creeping_drag_end: Some((5.0, 9.0)),
            ..Default::default()
        };
        clear_placement_preview(&mut ctrl);
        assert_eq!(ctrl.creeping_drag_start, None);
        assert_eq!(ctrl.creeping_drag_end, None);
    }
}

#[cfg(test)]
pub(crate) mod milestone22_lane_a_input_tests {
    use super::*;

    pub(crate) fn flat_world(f0: poz2_sim::Faction, f1: poz2_sim::Faction) -> poz2_sim::SimWorld {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
        let map = ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    MapPoint {
                        x: -80.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 80.0,
                        y: 0.0,
                        owner_id: 1,
                        ebp_name: "starting_position".into(),
                    },
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 8,
                height: 8,
                cells: vec![0u8; 64],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        };
        let mut world = poz2_sim::SimWorld::from_map(map, 7);
        for p in &mut world.players {
            p.popcap_max = 200;
            p.resources.manpower = 5000.0;
            p.resources.munitions = 1000.0;
            p.resources.fuel = 1000.0;
        }
        world.players[0].faction = f0;
        world.players[1].faction = f1;
        world
    }

    fn put(world: &mut poz2_sim::SimWorld, id: SquadId, x: f32, z: f32) {
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
    }

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    fn add_point(
        world: &mut poz2_sim::SimWorld,
        kind: poz2_sim::PointKind,
        x: f32,
        z: f32,
        owner: Option<poz2_sim::TeamId>,
    ) -> usize {
        let id = world.points.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        world.points.push(poz2_sim::CapturePoint {
            id,
            kind,
            x,
            z,
            sector_id: 0,
            owner_team: owner,
            capture_progress: if owner.is_some() { 1.0 } else { 0.0 },
            capturing_team: None,
            contested: false,
        });
        world.points.len() - 1
    }

    fn module(
        world: &mut poz2_sim::SimWorld,
        kind: poz2_sim::BaseModuleKind,
        state: poz2_sim::BaseModuleState,
        hp: f32,
        x: f32,
        z: f32,
    ) -> u32 {
        let id = world.base_modules.iter().map(|m| m.id).max().unwrap_or(0) + 1;
        world.base_modules.push(poz2_sim::BaseModule {
            id,
            owner: 0,
            team: world.players[0].team,
            kind,
            x,
            z,
            yaw: 0.0,
            state,
            progress: 1.0,
            hp,
            max_hp: 600.0,
            building_id: None,
        });
        id
    }

    /// A cache click snaps onto the nearest friendly strategic point (the sim's own
    /// `cache_site`) and refuses the rest with the reason the HUD shows.
    #[test]
    fn cache_placement_snaps_to_a_friendly_point_and_says_why_it_refuses() {
        use poz2_sim::{CacheSiteBlock, PointKind};
        let mut world = flat_world(poz2_sim::Faction::Wehrmacht, poz2_sim::Faction::Soviet);
        let team = world.players[0].team;
        let enemy_team = world.players[1].team;
        add_point(&mut world, PointKind::Strategic, -40.0, 40.0, Some(team));
        add_point(&mut world, PointKind::Strategic, 40.0, 40.0, Some(enemy_team));
        assert_eq!(cache_placement(&world, 0, -36.0, 43.0), Ok((-40.0, 40.0)));
        assert_eq!(
            cache_placement(&world, 0, 40.0, 40.0),
            Err(CacheSiteBlock::NotOwned)
        );
        assert_eq!(
            cache_placement(&world, 0, 0.0, -110.0),
            Err(CacheSiteBlock::NoPoint)
        );
        // An unknown player never builds one.
        assert_eq!(
            cache_placement(&world, 9, -40.0, 40.0),
            Err(CacheSiteBlock::NoPoint)
        );

        // Preview: the ghost stands on the flag, not under the cursor.
        let pioneer = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let mut ctrl = PlayerControlState {
            mode: PlacementMode::BuildDefense(FieldDefenseKind::FuelCache),
            selected: set(&[pioneer]),
            ..Default::default()
        };
        update_placement_preview(&world, &mut ctrl, (-37.0, 42.0), (-37.0, 42.0));
        assert_eq!(ctrl.building_drag_preview, Some((-40.0, 40.0, 0.0)));
        assert!(ctrl.defense_drag_segments.is_empty());
        update_placement_preview(&world, &mut ctrl, (0.0, -110.0), (0.0, -110.0));
        assert_eq!(ctrl.building_drag_preview, None, "no ghost off a point");

        // The refusal state clears with the rest of the HUD state.
        assert_eq!(PlayerControlState::default().cache_site_hover, None);
        assert_eq!(PlayerControlState::default().cache_site_flash, None);
    }

    /// An S-mine field lays its four squares 7 m apart along the drag; a plain click lays
    /// them straight away from the Pioneers.
    #[test]
    fn s_mine_field_drag_previews_four_squares_along_the_line() {
        let mut world = flat_world(poz2_sim::Faction::Wehrmacht, poz2_sim::Faction::Soviet);
        let pioneer = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        put(&mut world, pioneer, 0.0, -10.0);

        // Drag along +x.
        let yaw = smine_field_yaw((0.0, 0.0), (20.0, 0.0), Some((0.0, -10.0)));
        assert!(yaw.abs() < 1e-5, "{yaw}");
        let squares = smine_field_squares((0.0, 0.0), yaw);
        assert_eq!(squares.len(), poz2_sim::SMINE_FIELD_SQUARES as usize);
        for w in squares.windows(2) {
            let step = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            assert!((step - poz2_sim::SMINE_SQUARE_SPACING_M).abs() < 1e-3, "{squares:?}");
            assert!((w[1].1 - w[0].1).abs() < 1e-3, "runs along x: {squares:?}");
        }
        // Diagonal drag: every square on the line from the anchor toward the cursor.
        let yaw = smine_field_yaw((0.0, 0.0), (10.0, 10.0), None);
        for (x, z, y) in smine_field_squares((0.0, 0.0), yaw) {
            assert!((x - z).abs() < 1e-3, "({x}, {z})");
            assert_eq!(y, yaw);
        }
        // Plain click: away from the builder (it stands at -z, so the field runs +z).
        let yaw = smine_field_yaw((0.0, 0.0), (0.2, 0.1), Some((0.0, -10.0)));
        let (ax, az) = poz2_sim::defense_axis(yaw);
        assert!(az > 0.99 && ax.abs() < 1e-3, "({ax}, {az})");
        assert_eq!(smine_field_yaw((0.0, 0.0), (0.0, 0.0), None), 0.0);

        // The live preview uses the same squares.
        let mut ctrl = PlayerControlState {
            mode: PlacementMode::BuildDefense(FieldDefenseKind::SMineField),
            selected: set(&[pioneer]),
            ..Default::default()
        };
        update_placement_preview(&world, &mut ctrl, (0.0, 0.0), (20.0, 0.0));
        assert_eq!(ctrl.defense_drag_segments, smine_field_squares((0.0, 0.0), 0.0));
        assert_eq!(ctrl.building_drag_preview, None);
    }

    /// The new mines and caches have pick radii and line spacings of their own.
    #[test]
    fn new_defense_kinds_have_pick_radii_and_spacing() {
        for kind in [
            FieldDefenseKind::TellerMine,
            FieldDefenseKind::SMineField,
            FieldDefenseKind::FuelCache,
            FieldDefenseKind::MunitionsCache,
        ] {
            assert!(defense_pick_radius(kind) > 0.0, "{kind:?}");
            assert!(spline_segment_spacing(kind) > 0.0, "{kind:?}");
            assert!(!is_spline_defense(kind), "{kind:?} is one order");
        }
        assert_eq!(
            spline_segment_spacing(FieldDefenseKind::SMineField),
            poz2_sim::SMINE_SQUARE_SPACING_M
        );
    }

    /// #35: the selection goes on to the gun a squad was used up to crew, and no further.
    #[test]
    fn the_selection_follows_a_squad_into_its_gun() {
        let mut w = crate::m20_replay_tests::flat_world(35);
        let mut spawn = |player| w.spawn_squad(player, SquadRole::LineInfantry).unwrap();
        let (gun, foe, alive) = (spawn(0), spawn(1), spawn(0));
        let gone = |k: u32| 900 + k as SquadId;
        let picked = |went: Vec<(SquadId, SquadId)>, first: SquadId| {
            let mut ctrl = PlayerControlState { subselection_focus: Some(first), ..Default::default() };
            ctrl.selected.insert(first);
            follow_recrews(&w, 0, &mut ctrl, went);
            (ctrl.selected.iter().copied().collect::<Vec<_>>(), ctrl.subselection_focus)
        };
        assert_eq!(picked(vec![(gone(1), gun)], gone(1)), (vec![gun], Some(gun)));
        assert_eq!(picked(vec![(gone(1), gone(2)), (gone(2), gun)], gone(1)), (vec![gun], Some(gun)), "in turn");
        assert_eq!(picked(vec![(gone(1), foe)], gone(1)), (vec![gone(1)], Some(gone(1))), "not to an enemy's");
        assert_eq!(picked(vec![(alive, gun)], alive), (vec![alive], Some(alive)), "men are left in it");
    }

    /// A smoke bombing run is aimed by drag: the order carries both ends, a long drag is
    /// clamped to the sim's flight length, a click sends the point twice, and the fog never
    /// refuses the target.
    #[test]
    fn smoke_run_drag_sends_a_directional_order_and_ignores_the_fog() {
        assert_eq!(smoke_run_flight_line((0.0, 0.0), (0.5, 0.5)), None);
        let (s, e) = smoke_run_flight_line((0.0, 0.0), (10.0, 0.0)).unwrap();
        assert_eq!((s, e), ((0.0, 0.0), (10.0, 0.0)));
        let (_, e) = smoke_run_flight_line((0.0, 0.0), (100.0, 0.0)).unwrap();
        assert!((e.0 - poz2_sim::SMOKE_RUN_MAX_LENGTH_M).abs() < 1e-3, "{e:?}");
        assert_eq!(
            smoke_run_command(3, (1.0, 2.0), (11.0, 2.0)),
            SimCommand::UseDirectionalCommanderAbility {
                slot: 3,
                start_x: 1.0,
                start_z: 2.0,
                end_x: 11.0,
                end_z: 2.0,
            }
        );
        assert_eq!(
            smoke_run_command(3, (1.0, 2.0), (1.2, 2.1)),
            SimCommand::UseDirectionalCommanderAbility {
                slot: 3,
                start_x: 1.0,
                start_z: 2.0,
                end_x: 1.0,
                end_z: 2.0,
            }
        );

        // The drag state clears with the placement preview.
        let mut ctrl = PlayerControlState {
            smoke_run_drag_start: Some((1.0, 2.0)),
            smoke_run_drag_end: Some((5.0, 9.0)),
            ..Default::default()
        };
        clear_placement_preview(&mut ctrl);
        assert_eq!(ctrl.smoke_run_drag_start, None);
        assert_eq!(ctrl.smoke_run_drag_end, None);

        // A Wehrmacht commander with the Stuka smoke run: fog does not refuse it.
        let mut world = flat_world(poz2_sim::Faction::Wehrmacht, poz2_sim::Faction::Soviet);
        let Some((row, slot)) = poz2_sim::protocol::RETAIL_COMMANDERS.iter().find_map(|c| {
            (c.faction == poz2_sim::Faction::Wehrmacht)
                .then(|| c.doctrine().iter().position(|r| r.is_smoke_plane_run()))
                .flatten()
                .map(|slot| (c, slot as u8))
        }) else {
            panic!("a Wehrmacht commander carries the smoke run");
        };
        world.set_player_retail_commanders(0, [Some(row.server_id), None, None]);
        world.apply_commands(
            0,
            &[SimCommand::SelectRetailCommander {
                server_id: row.server_id,
            }],
        );
        assert!(is_smoke_run_slot(&world, 0, slot));
        assert!(!is_smoke_run_slot(&world, 1, slot), "no Soviet commander");
        let team = world.players[0].team;
        let (fx, fz) = (0.0, 100.0);
        assert!(!world.is_point_visible_to_team(team, fx, fz), "target in the fog");
        assert_ne!(
            offmap_target_block(
                &world,
                0,
                PlacementMode::RetailCommanderAbility(slot),
                fx,
                fz
            ),
            Some(DoctrineTargetBlock::FogOfWar)
        );
    }

    /// Engineers repair a damaged or wrecked US Forces / British base module; other squads
    /// do not, and a whole module or a bare pad is not a repair target.
    #[test]
    fn engineers_repair_damaged_and_wrecked_base_modules() {
        use poz2_sim::{BaseModuleKind, BaseModuleState};
        let mut world = flat_world(poz2_sim::Faction::British, poz2_sim::Faction::Wehrmacht);
        let wrecked = module(
            &mut world,
            BaseModuleKind::BritishPlatoonPost,
            BaseModuleState::Wrecked,
            0.0,
            -60.0,
            20.0,
        );
        let whole = module(
            &mut world,
            BaseModuleKind::BritishWeaponRack,
            BaseModuleState::Built,
            600.0,
            -60.0,
            -20.0,
        );
        let pad = module(
            &mut world,
            BaseModuleKind::BritishCompanyPost,
            BaseModuleState::Pad,
            0.0,
            -60.0,
            40.0,
        );
        let m = |id| world.base_modules.iter().find(|m| m.id == id).unwrap();
        assert!(base_module_needs_repair(m(wrecked)));
        assert!(!base_module_needs_repair(m(whole)));
        assert!(!base_module_needs_repair(m(pad)));
        assert_eq!(
            repairable_base_module_at(&world, 0, -59.0, 21.0),
            Some((wrecked, -60.0, 20.0))
        );
        assert_eq!(repairable_base_module_at(&world, 0, -60.0, -20.0), None);
        assert_eq!(repairable_base_module_at(&world, 0, -60.0, 40.0), None);
        assert_eq!(repairable_base_module_at(&world, 1, -60.0, 20.0), None, "not theirs");
        world
            .base_modules
            .iter_mut()
            .find(|m| m.id == whole)
            .unwrap()
            .hp = 300.0;
        assert_eq!(
            repairable_base_module_at(&world, 0, -60.0, -20.0).map(|t| t.0),
            Some(whole),
            "a damaged module counts too"
        );

        let sapper = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let tommy = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert_eq!(
            base_module_repair_commands(&world, 0, &set(&[sapper, tommy]), wrecked),
            vec![SimCommand::RepairBaseModule {
                squad_id: sapper,
                module_id: wrecked,
            }]
        );
        assert!(base_module_repair_commands(&world, 0, &set(&[tommy]), wrecked).is_empty());
        assert!(base_module_repair_commands(&world, 1, &set(&[sapper]), wrecked).is_empty());
    }

    /// A 25-pounder click fires on ground the team can see and is refused in the fog.
    #[test]
    fn base_artillery_click_fires_on_seen_ground_and_refuses_the_fog() {
        use poz2_sim::BaseArtilleryMode;
        let mut world = flat_world(poz2_sim::Faction::British, poz2_sim::Faction::Wehrmacht);
        let tommy = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, tommy, 0.0, 0.0);
        for mode in [BaseArtilleryMode::Smoke, BaseArtilleryMode::CounterBattery] {
            assert_eq!(
                base_artillery_click(&world, 0, mode, 5.0, 5.0),
                Ok(SimCommand::FireBaseArtillery { mode, x: 5.0, z: 5.0 })
            );
            assert_eq!(
                base_artillery_click(&world, 0, mode, 0.0, 110.0),
                Err(DoctrineTargetBlock::FogOfWar)
            );
        }
        // Arming the 25-pounders is one of the click abilities a fresh selection drops.
        let mut ctrl = PlayerControlState {
            arm_base_artillery: Some(BaseArtilleryMode::Smoke),
            ..Default::default()
        };
        disarm_click_abilities(&mut ctrl);
        assert_eq!(ctrl.arm_base_artillery, None);
    }

    /// The vault follows the sim's `defense_normal` on a diagonal wall too.
    #[test]
    fn a_diagonal_sandbag_wall_vaults_along_its_normal() {
        let mut world = flat_world(poz2_sim::Faction::Soviet, poz2_sim::Faction::Wehrmacht);
        let yaw = std::f32::consts::FRAC_PI_4;
        let kind = FieldDefenseKind::Sandbags;
        world.field_defenses.push(poz2_sim::FieldDefense {
            id: 901,
            owner: 0,
            team: world.players[0].team,
            faction: world.players[0].faction,
            kind,
            x: 10.0,
            z: 10.0,
            yaw,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        let (nx, nz) = poz2_sim::defense_normal(yaw);
        let from = (10.0 - nx * 4.0, 10.0 - nz * 4.0);
        let t = vault_barrier_at(&world, 10.0, 10.0, from).expect("vault the wall");
        let (lx, lz) = (t.land_x - t.barrier_x, t.land_z - t.barrier_z);
        assert!((lx - nx * VAULT_LANDING_M).abs() < 1e-3, "{t:?}");
        assert!((lz - nz * VAULT_LANDING_M).abs() < 1e-3, "{t:?}");
        // Along the wall axis the landing does not drift.
        let (ax, az) = poz2_sim::defense_axis(yaw);
        assert!((lx * ax + lz * az).abs() < 1e-3);
    }
}

#[cfg(test)]
mod m66_vault_pick_tests {
    use super::milestone21_lane_b_input_tests::{flat_world, flat_world_with_cover_objects, put, sandbags, set};
    use super::*;

    /// A cursor ray pitched `pitch_deg` below the horizon heading `heading` (x, z) that
    /// passes through `aim` (BUG-230 camera stand-in).
    fn m66_ray_through(aim: Vec3, heading: (f32, f32), pitch_deg: f32) -> (Vec3, Vec3) {
        let p = pitch_deg.to_radians();
        let dir = Vec3::new(heading.0 * p.cos(), -p.sin(), heading.1 * p.cos()).normalize();
        (aim - dir * 60.0, dir)
    }

    /// Where a ray meets flat ground at height 0.
    fn m66_ground_of(ray: (Vec3, Vec3)) -> (f32, f32) {
        let (o, d) = ray;
        let t = -o.y / d.y;
        (o.x + d.x * t, o.z + d.z * t)
    }

    /// A light-cover map fence along z at `(x, z)`.
    fn m66_fence(id: u32, x: f32, z: f32, half_len: f32) -> poz2_map::CoverObject {
        poz2_map::CoverObject {
            entity_id: id,
            destructible: true,
            x,
            z,
            tangent_x: 0.0,
            tangent_z: 1.0,
            normal_x: 1.0,
            normal_z: 0.0,
            half_len,
            half_depth: 0.2,
            level: 1,
            crush_tier: poz2_map::CrushTier::Light,
            hp: 100.0,
            max_hp: 100.0,
            blocks_infantry: false,
            ..Default::default()
        }
    }

    /// BUG-230: a click on the top rail of a sandbag wall at a shallow camera angle
    /// vaults it, although the ground under the pointer lies over 2 m behind the wall.
    #[test]
    fn m66_shallow_click_on_a_sandbag_top_rail_vaults_it() {
        let mut world = flat_world();
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        // Wall along z at x = 10; the squad waits on the -x side.
        sandbags(&mut world, 10.0, 0.0, std::f32::consts::FRAC_PI_2);
        put(&mut world, inf, 6.0, 0.0);
        let sel = set(&[inf]);
        for pitch in [25.0f32, 30.0, 40.0] {
            for rail in [1.2f32, VAULT_RAIL_HEIGHT_M, VAULT_RAIL_HEIGHT_M + 0.35] {
                let ray = m66_ray_through(Vec3::new(10.0, rail, 0.8), (1.0, 0.0), pitch);
                let (gx, gz) = m66_ground_of(ray);
                if pitch <= 30.0 {
                    assert!(gx - 10.0 > VAULT_PICK_RADIUS_M, "pitch {pitch}: the ground point {gx} is past the old pick");
                    assert!(
                        vault_order_for_click(&world, 0, &sel, gx, gz).is_none(),
                        "pitch {pitch} rail {rail}: the ground pick alone misses (the bug)"
                    );
                }
                let (target, cmds) = vault_order_for_ray_click(&world, 0, &sel, gx, gz, Some(ray))
                    .unwrap_or_else(|| panic!("pitch {pitch} rail {rail}: the rail click vaults"));
                assert!((target.barrier_x - 10.0).abs() < 1e-3, "{target:?}");
                assert!((target.barrier_z - 0.8).abs() < 0.5, "picked where the rail was clicked: {target:?}");
                assert!(target.land_x > 10.0 + 1.0, "lands on the far side: {target:?}");
                assert_eq!(
                    cmds,
                    vec![SimCommand::VaultBarrier { squad_ids: vec![inf], x: target.barrier_x, z: target.barrier_z }]
                );
            }
        }
        // Base and body of the wall, and a steep top-down click, all still vault.
        for (y, pitch) in [(0.05f32, 30.0f32), (0.7, 30.0), (0.7, 70.0)] {
            let ray = m66_ray_through(Vec3::new(10.0, y, -1.5), (1.0, 0.0), pitch);
            let (gx, gz) = m66_ground_of(ray);
            assert!(vault_order_for_ray_click(&world, 0, &sel, gx, gz, Some(ray)).is_some(), "y {y} pitch {pitch}");
        }
        // From the far side the camera looks back over the wall: the landing flips.
        let ray = m66_ray_through(Vec3::new(10.0, VAULT_RAIL_HEIGHT_M, 0.0), (-1.0, 0.0), 30.0);
        let (gx, gz) = m66_ground_of(ray);
        put(&mut world, inf, 14.0, 0.0);
        let (back, _) = vault_order_for_ray_click(&world, 0, &sel, gx, gz, Some(ray)).expect("vault back");
        assert!(back.land_x < 10.0 - 1.0, "{back:?}");
    }

    /// BUG-230: the pick box covers the whole wall, but a ray clearly above it or past its
    /// end picks nothing and the ground decides as before.
    #[test]
    fn m66_rays_that_miss_the_pick_box_fall_back_to_the_ground() {
        let mut world = flat_world();
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        sandbags(&mut world, 10.0, 0.0, std::f32::consts::FRAC_PI_2);
        put(&mut world, inf, 6.0, 0.0);
        let sel = set(&[inf]);
        let half = world.sandbag_half_len(900);
        // Over the top: 1 m above the margin.
        let top = VAULT_RAIL_HEIGHT_M + VAULT_PICK_TOP_MARGIN_M + 1.0;
        let ray = m66_ray_through(Vec3::new(10.0, top, 0.0), (1.0, 0.0), 30.0);
        assert!(vault_barrier_on_ray(&world, ray.0, ray.1).is_none());
        let (gx, gz) = m66_ground_of(ray);
        assert!(vault_order_for_ray_click(&world, 0, &sel, gx, gz, Some(ray)).is_none());
        // Past the wall's end and the margin.
        let ray = m66_ray_through(Vec3::new(10.0, 1.0, half + VAULT_PICK_MARGIN_M + 1.0), (1.0, 0.0), 30.0);
        assert!(vault_barrier_on_ray(&world, ray.0, ray.1).is_none());
        // Just inside the click margin at the end post still counts.
        let ray = m66_ray_through(Vec3::new(10.0, 1.0, half + VAULT_PICK_MARGIN_M * 0.5), (1.0, 0.0), 30.0);
        let (_, _, bz) = vault_barrier_on_ray(&world, ray.0, ray.1).expect("end post");
        assert!((bz - half).abs() < 1e-3, "clamped onto the wall's end: {bz}");
        // No ray at all keeps the ground pick.
        assert!(vault_order_for_ray_click(&world, 0, &sel, 10.2, 0.5, None).is_some());
    }

    /// BUG-230: a thin light-cover map fence clicked on its top rail at a shallow angle
    /// vaults over it to the far side; a hedgerow never does.
    #[test]
    fn m66_shallow_click_on_a_map_fence_rail_vaults_it() {
        let side = 128;
        let mut cells = vec![0u8; side * side];
        // 2 m cells: column 74 covers x in [20, 22).
        for row in 0..side {
            cells[row * side + 74] = 1;
        }
        let mut world = flat_world_with_cover_objects(side, cells.clone(), vec![m66_fence(77, 20.5, 0.0, 3.0)]);
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, inf, 16.0, 0.0);
        let sel = set(&[inf]);
        let ray = m66_ray_through(Vec3::new(20.5, VAULT_RAIL_HEIGHT_M, 1.0), (1.0, 0.0), 28.0);
        let (gx, gz) = m66_ground_of(ray);
        assert!(gx > 22.5, "the ground point {gx} is in the open past the fence");
        assert!(vault_order_for_click(&world, 0, &sel, gx, gz).is_none(), "ground pick misses (the bug)");
        let (target, cmds) = vault_order_for_ray_click(&world, 0, &sel, gx, gz, Some(ray)).expect("rail vaults");
        assert!((target.barrier_x - 20.5).abs() < 1e-3, "{target:?}");
        assert!((target.land_x - (20.5 + 0.2 + VAULT_LANDING_M)).abs() < 1e-3, "{target:?}");
        assert_eq!(cmds, vec![SimCommand::VaultCover { squad_id: inf, x: target.land_x, z: target.land_z }]);

        // A hedgerow (heavy, blocks infantry) is no vault target.
        let mut hedge = m66_fence(78, 20.5, 0.0, 3.0);
        hedge.level = 2;
        hedge.blocks_infantry = true;
        let world = {
            let mut w = flat_world_with_cover_objects(side, cells, vec![hedge]);
            let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            put(&mut w, inf, 16.0, 0.0);
            (w, inf)
        };
        assert!(vault_barrier_on_ray(&world.0, ray.0, ray.1).is_none());
    }

    /// BUG-230: with two fences in line the one in front of the camera is picked.
    #[test]
    fn m66_the_nearest_fence_along_the_ray_wins() {
        let mut world = flat_world_with_cover_objects(
            8,
            vec![0u8; 64],
            vec![m66_fence(80, 20.0, 0.0, 3.0), m66_fence(81, 21.2, 0.0, 3.0)],
        );
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, inf, 16.0, 0.0);
        let ray = m66_ray_through(Vec3::new(20.0, 1.0, 0.0), (1.0, 0.0), 20.0);
        let (b, bx, _) = vault_barrier_on_ray(&world, ray.0, ray.1).expect("a fence");
        assert_eq!(b.sandbag, None);
        assert!((bx - 20.0).abs() < 1e-3, "front fence picked, got x {bx}");
    }
}

#[cfg(test)]
mod m23_kit_aim_tests {
    use super::milestone18_wave3_hud_tests::usf_world;
    use super::*;
    use poz2_sim::AbilityTargetMode as M;

    /// A US squad at (-40, 30) and a Wehrmacht squad 8 m east of it (in sight).
    fn duel() -> (poz2_sim::SimWorld, SquadId, SquadId) {
        let mut w = usf_world();
        for p in &mut w.players {
            p.resources.manpower = 5000.0;
            p.resources.munitions = 2000.0;
        }
        let own = w.spawn_squad(0, SquadRole::LineInfantry).expect("own");
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).expect("foe");
        for (id, x) in [(own, -40.0), (foe, -32.0)] {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.x = x;
            sq.z = 30.0;
            sq.waypoints.clear();
            sq.target_pos = None;
        }
        (w, own, foe)
    }

    fn armed(own: SquadId, stem: &str, mode: M) -> PlayerControlState {
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(own);
        arm_kit_ability(&mut ctrl, own, stem.to_string(), mode, 60.0, 6.0);
        ctrl
    }

    #[test]
    fn ground_abilities_fire_on_the_click_and_right_click_cancels() {
        let (w, own, _) = duel();
        let mut ctrl = armed(own, "sync_mortar_barrage_mp", M::GroundPoint);
        assert!(kit_arm_still_valid(&w, 0, &ctrl));
        let c = Some((-10.0, 30.0));
        assert_eq!(kit_aim_step(&w, 0, &mut ctrl, false, false, false, false, c), KitAimOutcome::Pending);
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, c),
            KitAimOutcome::Fire(kit_ground_command(own, "sync_mortar_barrage_mp", -10.0, 30.0))
        );
        assert!(ctrl.arm_kit_ability.is_none(), "one shot");

        let mut ctrl = armed(own, "sync_mortar_barrage_mp", M::BuildingOrGround);
        assert_eq!(kit_aim_step(&w, 0, &mut ctrl, false, false, false, true, c), KitAimOutcome::Cancel);
        assert!(ctrl.arm_kit_ability.is_none());

        // Arming drops every other armed click ability and placement mode.
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(own);
        ctrl.arm_radio_beacon = true;
        ctrl.mode = PlacementMode::CreepingBarrage;
        arm_kit_ability(&mut ctrl, own, "x".into(), M::GroundPoint, 10.0, 2.0);
        assert!(!ctrl.arm_radio_beacon);
        assert_eq!(ctrl.mode, PlacementMode::Normal);
        // A deselected squad's arm is no longer valid.
        ctrl.selected.clear();
        assert!(!kit_arm_still_valid(&w, 0, &ctrl));
    }

    #[test]
    fn directional_abilities_fire_along_the_drag_or_a_default_line() {
        let (w, own, _) = duel();
        let stem = "katushya_creeping_barrage_mp";
        let mut ctrl = armed(own, stem, M::DirectionalLine);
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((0.0, 30.0))),
            KitAimOutcome::Pending
        );
        assert_eq!(ctrl.kit_drag_start, Some((0.0, 30.0)));
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, false, true, false, false, Some((0.0, 45.0))),
            KitAimOutcome::Pending
        );
        assert_eq!(ctrl.kit_drag_end, Some((0.0, 45.0)));
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, false, false, true, false, Some((0.0, 50.0))),
            KitAimOutcome::Fire(kit_line_command(own, stem, (0.0, 30.0), (0.0, 50.0)))
        );
        assert!(ctrl.arm_kit_ability.is_none() && ctrl.kit_drag_start.is_none());

        // A plain click lays a 12 m line leading away from the squad.
        let mut ctrl = armed(own, stem, M::DirectionalLine);
        kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((0.0, 30.0)));
        match kit_aim_step(&w, 0, &mut ctrl, false, false, true, false, Some((0.5, 30.0))) {
            KitAimOutcome::Fire(SimCommand::ActivateSquadAbility { end_x, end_z, target_x, .. }) => {
                assert_eq!(target_x, 0.0);
                assert!((end_x.unwrap() - KIT_LINE_DEFAULT_LEN_M).abs() < 1e-3, "{end_x:?}");
                assert!((end_z.unwrap() - 30.0).abs() < 1e-3);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(kit_line_end((0.0, 0.0), (0.0, 0.0), None), (0.0, KIT_LINE_DEFAULT_LEN_M));
    }

    #[test]
    fn unit_abilities_pick_a_fitting_unit_and_stay_armed_on_a_miss() {
        let (w, own, foe) = duel();
        let mut ctrl = armed(own, "wc51_mark_target", M::EnemyUnit);
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((20.0, -20.0))),
            KitAimOutcome::Miss
        );
        assert!(ctrl.arm_kit_ability.is_some(), "a miss keeps the cursor armed");
        // Clicking the friendly squad does not fit an enemy-unit ability.
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((-40.0, 30.0))),
            KitAimOutcome::Miss
        );
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((-32.5, 30.5))),
            KitAimOutcome::Fire(kit_unit_command(own, "wc51_mark_target", &w.squads[&foe]))
        );
        // Infantry is no vehicle target; a friendly-unit ability picks our own squad.
        assert_eq!(kit_unit_target_at(&w, 0, M::EnemyVehicle, -32.0, 30.0), None);
        assert_eq!(kit_unit_target_at(&w, 0, M::FriendlyUnit, -40.0, 30.0), Some(own));
        // A foe out of sight cannot be picked.
        let mut far = w.clone();
        {
            let sq = far.squads.get_mut(&foe).unwrap();
            sq.x = 100.0;
            sq.z = -100.0;
        }
        assert_eq!(kit_unit_target_at(&far, 0, M::EnemyUnit, 100.0, -100.0), None);
    }
}

#[cfg(test)]
mod m25_retreat_tests {
    use super::milestone18_wave3_hud_tests::usf_world;
    use super::*;

    fn crew(world: &mut poz2_sim::SimWorld, stem: &str, name: &str) -> poz2_sim::Squad {
        let id = world.spawn_squad(0, SquadRole::AtGun).expect("crew");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.retail_squad = stem.to_string();
        sq.display_name = name.to_string();
        sq.clone()
    }

    #[test]
    fn wheeled_at_guns_refuse_manual_retreat() {
        let mut world = usf_world();
        for (stem, name) in [
            (ZIS3_SBPS, "M1942 ZiS-3 76mm AT Gun"),
            (PAK40_SBPS, "PaK 40 75mm AT Gun"),
            (M1_57MM_SBPS, "M1 57mm Anti-Tank Gun"),
            (SIX_POUNDER_SBPS, "Ordnance QF 6-Pounder Anti-Tank Gun"),
        ] {
            let sq = crew(&mut world, stem, name);
            assert!(is_wheeled_at_gun(stem, name), "{stem}");
            assert!(!manual_retreat_allowed(&sq), "{stem} must not retreat by hand");
            // A squad without a retail stem is still caught by its display name.
            assert!(is_wheeled_at_gun("", name), "{name}");
        }
    }

    #[test]
    fn raketenwerfer_and_other_team_weapons_keep_retreat() {
        let mut world = usf_world();
        let raketen = crew(&mut world, RAKETENWERFER_SBPS, "Raketenwerfer 43 Anti-tank Gun");
        assert!(!is_wheeled_at_gun(RAKETENWERFER_SBPS, "Raketenwerfer 43 Anti-tank Gun"));
        assert!(manual_retreat_allowed(&raketen));
        let mg = world.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert!(manual_retreat_allowed(&world.squads[&mg]));
        assert!(manual_retreat_allowed(&world.squads[&rifle]));
        let car = world.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
        assert!(!manual_retreat_allowed(&world.squads[&car]), "vehicles never retreat");
    }
}

#[cfg(test)]
mod m25_retail_construction_input_tests {
    use super::milestone22_lane_a_input_tests::flat_world;
    use super::*;

    /// Dropping an armed retail construction (`PlacementMode::BuildRetail`) sends
    /// `SimCommand::BuildRetailConstruction` for the selected engineer, with the drag's facing.
    #[test]
    fn dropping_a_retail_construction_sends_build_retail_construction() {
        let mut world = flat_world(poz2_sim::Faction::Soviet, poz2_sim::Faction::Wehrmacht);
        for p in &mut world.players {
            p.resources.munitions = 500.0;
        }
        let row = poz2_sim::RETAIL_DOCTRINE_ABILITIES
            .iter()
            .find(|r| r.upgrade == "light_anti_vehicle_mines")
            .expect("PMD-6M commander upgrade");
        world.players[0].doctrine_unlocks.insert(row.rgd_path.to_string());
        let eng = world.spawn_squad(0, SquadRole::Pioneer).unwrap();
        world.squads.get_mut(&eng).unwrap().retail_squad = "combat_engineer_squad_mp".into();
        let index = retail_construction_index("light_anti_vehicle_mines").expect("table row");
        let mut sim = SimResource {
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
        };
        let mut ctrl = PlayerControlState {
            mode: PlacementMode::BuildRetail(index),
            ..Default::default()
        };
        ctrl.selected.insert(eng);
        let keys = ButtonInput::<KeyCode>::default();
        update_placement_preview(&sim.world, &mut ctrl, (10.0, 0.0), (10.0, 8.0));
        let (px, pz, yaw) = ctrl.building_drag_preview.expect("ghost preview");
        assert_eq!((px, pz), (10.0, 0.0));
        // The order the drop sends ...
        let cmd = retail_construction_command(&sim.world, &ctrl.focus_order(), index, px, pz, yaw)
            .expect("the selected engineer builds PMD-6M");
        match &cmd {
            SimCommand::BuildRetailConstruction {
                squad_id,
                ebp,
                x,
                z,
                yaw: sent_yaw,
            } => {
                assert_eq!(*squad_id, eng);
                assert_eq!(ebp, "light_anti_vehicle_mines");
                assert_eq!((*x, *z), (10.0, 0.0));
                assert!((sent_yaw - yaw).abs() < 1e-6);
            }
            other => panic!("{other:?}"),
        }
        assert!(shift_queues_order(&cmd), "shift+drop queues it");
        // ... and the drop itself: the sim lays the PMD-6M for 10 munitions.
        let placed = sim.world.field_defenses.len();
        commit_placement_drag(&keys, &mut sim, &mut ctrl, (10.0, 0.0), (10.0, 8.0));
        assert_eq!(sim.world.field_defenses.len(), placed + 1);
        let d = sim.world.field_defenses.last().unwrap();
        assert_eq!((d.x, d.z), (10.0, 0.0));
        assert!((d.yaw - yaw).abs() < 1e-6);
        assert_eq!(
            sim.world.retail_construction(d.id).map(|p| p.ebp.as_str()),
            Some("light_anti_vehicle_mines")
        );
        assert!((sim.world.players[0].resources.munitions - 490.0).abs() < 1e-3);
        // Without shift the placement ends.
        assert_eq!(ctrl.mode, PlacementMode::Normal);
    }
}

#[cfg(test)]
mod m26_pass_2b_input_tests {
    use super::milestone22_lane_a_input_tests::flat_world;
    use super::*;
    use poz2_sim::{CacheSiteBlock, Faction, PointKind};

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    fn squad_at(world: &mut poz2_sim::SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
        let id = world.spawn_squad(pid, role).unwrap();
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
        id
    }

    fn point(world: &mut poz2_sim::SimWorld, kind: PointKind, x: f32, z: f32, owner: Option<poz2_sim::TeamId>) {
        let id = world.points.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        world.points.push(poz2_sim::CapturePoint {
            id,
            kind,
            x,
            z,
            sector_id: 0,
            owner_team: owner,
            capture_progress: if owner.is_some() { 1.0 } else { 0.0 },
            capturing_team: None,
            contested: false,
        });
    }

    /// An unfinished own Barracks site (a copy of the HQ, half built).
    fn unfinished_barracks(world: &mut poz2_sim::SimWorld, pid: u8, x: f32, z: f32) -> BuildingId {
        let mut b = world
            .buildings
            .iter()
            .find(|b| b.owner == pid)
            .cloned()
            .expect("player has an HQ");
        let id = world.buildings.iter().map(|b| b.id).max().unwrap_or(0) + 100;
        b.id = id;
        b.kind = BuildingKind::Barracks;
        b.x = x;
        b.z = z;
        b.build_progress = 0.4;
        b.hp = b.max_hp * 0.4;
        b.production_queue.clear();
        world.buildings.push(b);
        id
    }

    fn sandbags(world: &mut poz2_sim::SimWorld, builder: SquadId, x: f32, z: f32) -> u32 {
        world.apply_commands(
            0,
            &[SimCommand::BuildFieldDefense {
                squad_id: builder,
                kind: FieldDefenseKind::Sandbags,
                x,
                z,
                yaw: 0.0,
            }],
        );
        world.field_defenses.last().expect("sandbags placed").id
    }

    #[test]
    fn cancel_construction_refunds_buildings_and_defenses_and_scuttles_finished_fences() {
        let mut world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let bid = unfinished_barracks(&mut world, 0, -40.0, 30.0);
        let t = m26_cancel_target(&world, 0, Some(bid), None).expect("site cancels");
        assert_eq!(t, M26CancelTarget::Building(bid));
        assert_eq!(t.command(), SimCommand::CancelBuilding { building_id: bid });
        assert_eq!(t.label(), "Cancel Construction (Full Refund)");
        // Not someone else's site.
        assert_eq!(m26_cancel_target(&world, 1, Some(bid), None), None);

        let con = squad_at(&mut world, 0, SquadRole::LineInfantry, -30.0, 20.0);
        let sb = sandbags(&mut world, con, -28.0, 20.0);
        let t = m26_cancel_target(&world, 0, None, Some(sb)).expect("unfinished sandbags cancel");
        assert_eq!(t, M26CancelTarget::Defense(sb));
        assert_eq!(t.command(), SimCommand::CancelFieldDefense { defense_id: sb });
        assert_eq!(t.label(), "Cancel Construction (Full Refund)");

        // Finished sandbags: Destroy / Scuttle.
        world.field_defenses.iter_mut().find(|d| d.id == sb).unwrap().build_progress = 1.0;
        let t = m26_cancel_target(&world, 0, None, Some(sb)).expect("finished sandbags scuttle");
        assert_eq!(t, M26CancelTarget::Scuttle(sb));
        assert_eq!(t.label(), "Destroy / Scuttle");
        assert_eq!(t.command(), SimCommand::CancelFieldDefense { defense_id: sb });
    }

    #[test]
    fn fences_are_picked_along_their_whole_segment() {
        let mut world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let con = squad_at(&mut world, 0, SquadRole::LineInfantry, -30.0, 20.0);
        let sb = sandbags(&mut world, con, -20.0, 20.0);
        let d = world.field_defenses.iter().find(|d| d.id == sb).unwrap().clone();
        let (ax, az) = poz2_sim::defense_axis(d.yaw);
        let half = spline_segment_spacing(d.kind) * 0.5;
        // Near one end of the segment, a little off its line, still hits.
        let (x, z) = (d.x + ax * half * 0.9 + 0.8, d.z + az * half * 0.9);
        assert_eq!(own_defense_at(&world, 0, x, z).map(|d| d.id), Some(sb));
        assert_eq!(own_defense_at(&world, 0, d.x + 30.0, d.z + 30.0).map(|d| d.id), None);
        // An enemy never selects our fence.
        assert_eq!(own_defense_at(&world, 1, d.x, d.z).map(|d| d.id), None);
    }

    #[test]
    fn right_click_on_unfinished_sites_sends_construct_orders_to_able_squads_only() {
        let mut world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let eng = squad_at(&mut world, 0, SquadRole::Pioneer, -45.0, 30.0);
        let con = squad_at(&mut world, 0, SquadRole::LineInfantry, -45.0, 32.0);
        let mg = squad_at(&mut world, 0, SquadRole::MachineGun, -45.0, 34.0);
        let bid = unfinished_barracks(&mut world, 0, -40.0, 30.0);
        let sel = set(&[eng, con, mg]);
        let (site, _, _) = build_assist_site_at(&world, 0, -40.0, 30.0).expect("site under cursor");
        assert_eq!(site, BuildAssistSite::Building(bid));
        assert_eq!(
            build_assist_commands(&world, 0, &sel, site),
            vec![SimCommand::ConstructBuilding {
                squad_id: eng,
                building_id: bid
            }],
            "only engineers build base structures"
        );
        assert!(build_assist_hover(&world, 0, &sel, -40.0, 30.0));
        assert!(!build_assist_hover(&world, 0, &set(&[mg]), -40.0, 30.0));

        // Unfinished sandbags: Conscripts and engineers both help.
        let sb = sandbags(&mut world, con, -20.0, 60.0);
        let (site, _, _) = build_assist_site_at(&world, 0, -20.0, 60.0).expect("fence site");
        assert_eq!(site, BuildAssistSite::Defense(sb));
        let mut cmds = build_assist_commands(&world, 0, &sel, site);
        cmds.sort_by_key(|c| match c {
            SimCommand::ConstructDefense { squad_id, .. } => *squad_id,
            _ => SquadId::MAX,
        });
        let mut want = vec![
            SimCommand::ConstructDefense {
                squad_id: eng,
                defense_id: sb,
            },
            SimCommand::ConstructDefense {
                squad_id: con,
                defense_id: sb,
            },
        ];
        want.sort_by_key(|c| match c {
            SimCommand::ConstructDefense { squad_id, .. } => *squad_id,
            _ => SquadId::MAX,
        });
        assert_eq!(cmds, want);

        // A damaged finished fence is repaired by engineers only.
        {
            let d = world.field_defenses.iter_mut().find(|d| d.id == sb).unwrap();
            d.build_progress = 1.0;
            d.hp = d.max_hp * 0.5;
        }
        assert_eq!(
            build_assist_commands(&world, 0, &sel, BuildAssistSite::Defense(sb)),
            vec![SimCommand::ConstructDefense {
                squad_id: eng,
                defense_id: sb
            }]
        );
        // A healthy finished fence is no build site.
        let full = world.field_defenses.iter_mut().find(|d| d.id == sb).unwrap();
        full.hp = full.max_hp;
        assert!(build_assist_site_at(&world, 0, -20.0, 60.0).is_none());
    }

    #[test]
    fn caches_snap_to_strategic_points_and_refuse_fuel_munition_and_victory_points() {
        let mut world = flat_world(Faction::Wehrmacht, Faction::Soviet);
        let team = world.players[0].team;
        point(&mut world, PointKind::Fuel, -40.0, 40.0, Some(team));
        point(&mut world, PointKind::Munition, 40.0, 40.0, Some(team));
        point(&mut world, PointKind::Victory, 0.0, 80.0, Some(team));
        assert_eq!(cache_placement(&world, 0, -40.0, 40.0), Err(CacheSiteBlock::ResourcePoint));
        assert_eq!(cache_placement(&world, 0, 40.0, 40.0), Err(CacheSiteBlock::ResourcePoint));
        assert_eq!(cache_placement(&world, 0, 0.0, 80.0), Err(CacheSiteBlock::VictoryPoint));
        assert_eq!(
            crate::gui::cache_site_block_text(CacheSiteBlock::ResourcePoint),
            "Caches can only be built on standard Strategic Points (not Fuel, Munitions, or Victory Points)"
        );
        // A Strategic point a little farther than the fuel point still wins the snap.
        point(&mut world, PointKind::Strategic, -40.0 + poz2_sim::RESOURCE_CACHE_SNAP_M * 0.8, 40.0, Some(team));
        let click = (-40.0 + poz2_sim::RESOURCE_CACHE_SNAP_M * 0.3, 40.0);
        assert_eq!(
            cache_placement(&world, 0, click.0, click.1),
            Ok((-40.0 + poz2_sim::RESOURCE_CACHE_SNAP_M * 0.8, 40.0))
        );
    }

    #[test]
    fn attack_ground_needs_a_squad_that_can_fire_on_the_ground() {
        let mut world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let shocks = squad_at(&mut world, 0, SquadRole::LineInfantry, -30.0, 0.0);
        {
            let s = world.squads.get_mut(&shocks).unwrap();
            s.display_name = "Shock Troops".into();
            s.retail_squad = "shock_troops_mp".into();
        }
        let mg = squad_at(&mut world, 0, SquadRole::MachineGun, -32.0, 0.0);
        let mortar = squad_at(&mut world, 0, SquadRole::Mortar, -34.0, 0.0);
        assert!(!poz2_sim::squad_can_attack_ground(&world.squads[&shocks]));
        assert!(!selection_can_attack_ground(&world, &set(&[shocks, mg])));
        assert!(attack_ground_commands(&world, &set(&[shocks]), 10.0, 10.0).is_empty());
        assert!(selection_can_attack_ground(&world, &set(&[shocks, mortar])));
        assert_eq!(
            attack_ground_commands(&world, &set(&[shocks, mortar]), 10.0, 10.0),
            vec![SimCommand::AttackGround {
                squad_id: mortar,
                x: 10.0,
                z: 10.0
            }]
        );
    }

    #[test]
    fn a_click_on_a_downed_weapon_attacks_it_and_houses_are_pickable() {
        let mut world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let con = squad_at(&mut world, 0, SquadRole::LineInfantry, -30.0, 0.0);
        world.dropped_weapons.push(poz2_sim::DroppedWeapon {
            id: 7,
            role: SquadRole::MachineGun,
            faction: Faction::Wehrmacht,
            x: 10.0,
            z: 10.0,
            hp: 80.0,
            max_hp: 120.0,
            yaw: 0.0,
            display_name: "MG42 Heavy Machine Gun".into(),
            weapon: None,
            retail_squad: String::new(),
        });
        let dw = abandoned_weapon_at(&world, 11.0, 11.0).expect("weapon under cursor");
        assert_eq!(dw.id, 7);
        assert!(abandoned_weapon_at(&world, 30.0, 30.0).is_none());
        assert_eq!(
            attack_abandoned_weapon_commands(&world, 0, &set(&[con]), 7),
            vec![SimCommand::AttackAbandonedWeapon {
                squad_id: con,
                weapon_id: 7
            }]
        );
        // Not the enemy's squads.
        assert!(attack_abandoned_weapon_commands(&world, 1, &set(&[con]), 7).is_empty());

        world.world_buildings.push(poz2_sim::WorldBuilding {
            id: 3,
            x: -60.0,
            z: 60.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            num_squad_slots: 2,
            half_w: 5.0,
            half_d: 4.0,
            ..Default::default()
        });
        assert_eq!(house_at(&world, -56.0, 62.0).map(|b| b.id), Some(3));
        assert_eq!(house_at(&world, 0.0, 0.0).map(|b| b.id), None);

        // Selecting a squad drops the house and weapon selections.
        let mut ctrl = PlayerControlState {
            selected_house: Some(3),
            selected_abandoned_weapon: Some(7),
            ..Default::default()
        };
        retain_m26_world_selection(&world, &mut ctrl);
        assert_eq!((ctrl.selected_house, ctrl.selected_abandoned_weapon), (Some(3), Some(7)));
        ctrl.selected.insert(con);
        retain_m26_world_selection(&world, &mut ctrl);
        assert_eq!((ctrl.selected_house, ctrl.selected_abandoned_weapon), (None, None));
    }

    #[test]
    fn ground_orders_are_clamped_inside_the_playable_map() {
        let world = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let (x, z) = clamp_order_target(&world, 10_000.0, -10_000.0);
        let (cx, cz) = world.clamp_to_playable(x, z);
        assert_eq!((cx, cz), (x, z), "already inside the playable area");
        assert!(x < 128.0 && z > -128.0);
        let (nx, nz) = clamp_order_target(&world, f32::NAN, 5.0);
        assert!(nx.is_finite() && nz.is_finite());
    }
}

#[cfg(test)]
mod m31_lane_c_input_tests {
    use super::*;
    use poz2_sim::Faction;

    fn world() -> poz2_sim::SimWorld {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(Faction::Soviet, Faction::Wehrmacht);
        w.squads.clear();
        w
    }

    fn squad(w: &mut poz2_sim::SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
        let id = w.spawn_squad(pid, role).expect("squad spawns");
        let s = w.squads.get_mut(&id).unwrap();
        s.x = x;
        s.z = z;
        s.target_pos = None;
        s.waypoints.clear();
        id
    }

    fn house(w: &mut poz2_sim::SimWorld, occupant: Option<SquadId>) {
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: 3,
            x: -60.0,
            z: 60.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            num_slots: 6,
            num_squad_slots: 1,
            half_w: 5.0,
            half_d: 4.0,
            occupants: occupant.into_iter().collect(),
            ..Default::default()
        });
    }

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    #[test]
    fn spacebar_jumps_to_the_newer_of_the_last_event_and_the_last_alert() {
        // No event, no alert: nowhere to go.
        assert_eq!(last_event_jump_target(None, None), None);
        // Only one of the two: it.
        assert_eq!(last_event_jump_target(Some((5, 1.0, 2.0)), None), Some((1.0, 2.0)));
        assert_eq!(last_event_jump_target(None, Some((5, 3.0, 4.0))), Some((3.0, 4.0)));
        // The newer wins; an alert wins a tie.
        assert_eq!(
            last_event_jump_target(Some((9, 1.0, 2.0)), Some((5, 3.0, 4.0))),
            Some((1.0, 2.0))
        );
        assert_eq!(
            last_event_jump_target(Some((5, 1.0, 2.0)), Some((9, 3.0, 4.0))),
            Some((3.0, 4.0))
        );
        assert_eq!(
            last_event_jump_target(Some((7, 1.0, 2.0)), Some((7, 3.0, 4.0))),
            Some((3.0, 4.0))
        );
    }

    #[test]
    fn spacebar_alert_target_follows_the_attacked_squad() {
        let mut w = world();
        let id = squad(&mut w, 0, SquadRole::LineInfantry, -30.0, 10.0);
        let mut alerts = crate::gui::UnderAttackAlerts::default();
        alerts.update(&w, 0, 0.1);
        w.tick += 1;
        w.squads.get_mut(&id).unwrap().model_hps[0] -= 20.0;
        alerts.update(&w, 0, 0.1);
        let (_, x, z) = alerts.jump_target(&w).expect("alert to jump to");
        assert_eq!((x, z), (-30.0, 10.0));
        // An older battlefield event does not beat the alert.
        let older = Some((w.tick.saturating_sub(4), 99.0, 99.0));
        assert_eq!(last_event_jump_target(older, alerts.jump_target(&w)), Some((-30.0, 10.0)));
    }

    #[test]
    fn garrison_cursor_target_is_an_intact_friendly_or_neutral_house_with_room() {
        let mut w = world();
        let inf = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 40.0);
        let at = squad(&mut w, 0, SquadRole::AtGun, -42.0, 40.0);
        let enemy = squad(&mut w, 1, SquadRole::LineInfantry, -60.0, 60.0);
        house(&mut w, None);
        // Neutral house, infantry selected.
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), Some(3));
        // Off the house, or only an AT gun selected: no load cursor.
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), 0.0, 0.0), None);
        assert_eq!(garrison_hover_target(&w, 0, &set(&[at]), -58.0, 61.0), None);
        assert_eq!(garrison_hover_target(&w, 0, &set(&[]), -58.0, 61.0), None);
        // Enemy-held: an attack, not a load.
        w.world_buildings[0].occupants = vec![enemy];
        w.squads.get_mut(&enemy).unwrap().garrisoned_in = Some(3);
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), None);
        // Collapsed: nothing.
        w.world_buildings[0].occupants.clear();
        w.squads.get_mut(&enemy).unwrap().garrisoned_in = None;
        w.world_buildings[0].destroyed = true;
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), None);
        // Friendly-held and full (one squad slot): no room left.
        w.world_buildings[0].destroyed = false;
        let mg = squad(&mut w, 0, SquadRole::MachineGun, -60.0, 60.0);
        w.squads.get_mut(&mg).unwrap().garrisoned_in = Some(3);
        w.world_buildings[0].occupants = vec![mg];
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), None);
        // A second squad slot is no use without room for the men.
        w.world_buildings[0].num_squad_slots = 2;
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), None);
        w.world_buildings[0].num_slots = 12;
        assert_eq!(garrison_hover_target(&w, 0, &set(&[inf]), -58.0, 61.0), Some(3));
    }

    /// PT-05: the walls decide, not a circle metres past them; and a click on the wall a
    /// player sees counts, though the ground under it lies behind the house.
    #[test]
    fn a_click_beside_a_house_is_no_order_to_go_in() {
        let mut w = world();
        house(&mut w, None);
        // 10 x 8 m round (-60, 60), its corners 6.4 m out.
        for (x, z, inside) in [
            (-60.0, 60.0, true),
            (-55.4, 60.0, true),
            (-54.0, 60.0, false),
            (-60.0, 65.5, false),
            (-52.0, 66.0, false),
        ] {
            assert_eq!(house_to_enter(&w, x, z, None).map(|b| b.id), inside.then_some(3), "({x}, {z})");
        }
        let ground = w.surface_at(-60.0, 60.0);
        // The camera looks north over the house and down at 45 degrees.
        let look = |z: f32| {
            let dir = Vec3::new(0.0, -1.0, 1.0).normalize();
            Some((Vec3::new(-60.0, ground + 20.0, z - 20.0), dir))
        };
        assert_eq!(house_to_enter(&w, -60.0, 66.0, look(66.0)).map(|b| b.id), Some(3), "its back wall is in the way");
        assert!(house_to_enter(&w, -60.0, 70.0, look(70.0)).is_none(), "behind the house");
        assert!(house_to_enter(&w, -60.0, 54.0, look(54.0)).is_none(), "in front of it");
        // Held by the enemy, it is no house to go into. A squad that is gone holds nothing.
        let inf = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 40.0);
        let enemy = squad(&mut w, 1, SquadRole::LineInfantry, -60.0, 60.0);
        w.world_buildings[0].occupants = vec![77];
        assert_eq!(squads_that_fit(&w, 0, &w.world_buildings[0], &[inf]), [inf]);
        w.squads.get_mut(&enemy).unwrap().garrisoned_in = Some(3);
        w.world_buildings[0].occupants = vec![enemy];
        assert!(squads_that_fit(&w, 0, &w.world_buildings[0], &[inf]).is_empty());
    }

    /// #123: one click sends in as many of the selected squads as the house has places for.
    #[test]
    fn several_selected_squads_go_into_one_house() {
        let mut w = world();
        house(&mut w, None);
        w.world_buildings[0].num_squad_slots = 2;
        w.world_buildings[0].num_slots = 12;
        let ids: Vec<SquadId> =
            (0..3).map(|i| squad(&mut w, 0, SquadRole::LineInfantry, -40.0 + i as f32, 40.0)).collect();
        let gun = squad(&mut w, 0, SquadRole::AtGun, -36.0, 40.0);
        let walls = |squad_id| SimCommand::Move { squad_id, x: -60.0, z: 60.0, facing: None };
        let go_in = |squad_id| SimCommand::Garrison { squad_id, building_id: 3 };
        let all = [ids[0], ids[1], ids[2], gun];
        let click = |w: &poz2_sim::SimWorld| enter_house_orders(w, 0, &w.world_buildings[0], &all, walls);
        assert_eq!(click(&w), Some(vec![go_in(ids[0]), go_in(ids[1]), walls(ids[2]), walls(gun)]));
        // The men count as well as the squads.
        w.world_buildings[0].num_slots = 11;
        assert_eq!(click(&w), Some(vec![go_in(ids[0]), walls(ids[1]), walls(ids[2]), walls(gun)]));
        // One inside already stays; one more fits beside it.
        w.world_buildings[0].num_slots = 12;
        w.squads.get_mut(&ids[1]).unwrap().garrisoned_in = Some(3);
        w.world_buildings[0].occupants = vec![ids[1]];
        assert_eq!(click(&w), Some(vec![go_in(ids[0]), walls(ids[2]), walls(gun)]));
    }

    #[test]
    fn a_squad_already_inside_steps_out_on_a_click() {
        let mut w = world();
        let inf = squad(&mut w, 0, SquadRole::LineInfantry, -60.0, 60.0);
        house(&mut w, Some(inf));
        w.world_buildings[0].num_squad_slots = 4;
        w.world_buildings[0].num_slots = 24;
        w.squads.get_mut(&inf).unwrap().garrisoned_in = Some(3);
        let stay = |squad_id| SimCommand::Stop { squad_id };
        assert_eq!(enter_house_orders(&w, 0, &w.world_buildings[0], &[inf], stay), None, "a move order");
    }

    #[test]
    fn a_squad_in_a_house_is_ordered_out() {
        let mut w = world();
        let (inf, other) = (
            squad(&mut w, 0, SquadRole::LineInfantry, -60.0, 60.0),
            squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 40.0),
        );
        house(&mut w, Some(inf));
        w.squads.get_mut(&inf).unwrap().garrisoned_in = Some(3);
        let orders = leave_building_commands(&w, 0, &set(&[inf, other]));
        assert_eq!(orders, vec![SimCommand::Ungarrison { squad_id: inf }]);
        assert!(leave_building_commands(&w, 1, &set(&[inf])).is_empty(), "not another player's");
        w.apply_commands(0, &orders);
        assert_eq!(w.squads[&inf].garrisoned_in, None);
        assert!(leave_building_commands(&w, 0, &set(&[inf, other])).is_empty());
    }
}

#[cfg(test)]
mod m35_lane_b_input_tests {
    use super::milestone18_wave3_hud_tests::usf_world;
    use super::*;

    fn charge(id: u32, owner: u8, x: f32, z: f32, arm_secs: f32) -> poz2_sim::DemoCharge {
        poz2_sim::DemoCharge {
            id,
            owner,
            team: owner,
            x,
            z,
            fuse_secs: 30.0,
            damage: 300.0,
            radius: 8.0,
            planted_by: 1,
            player_triggered: true,
            arm_secs,
            detonating: false,
        }
    }

    /// M35 (JD: "demolition charge is hard to press the detonator"): a left click on or
    /// right next to an armed friendly charge fires it, unless a squad is closer.
    #[test]
    fn m35_clicking_an_armed_charge_on_the_ground_detonates_it() {
        let mut w = usf_world();
        w.demo_charges = vec![
            charge(1, 0, 10.0, 10.0, 0.0),
            charge(2, 0, 40.0, 10.0, 4.0),
            charge(3, 1, 70.0, 10.0, 0.0),
        ];
        assert_eq!(
            demo_charge_click_command(&w, 0, Some((11.5, 10.5)), None),
            Some(SimCommand::DetonateDemoCharge { charge_id: 1 })
        );
        // Out of the 2.2 m pick radius.
        assert_eq!(demo_charge_click_command(&w, 0, Some((13.0, 10.0)), None), None);
        // Still being planted, or the enemy's: nothing.
        assert_eq!(demo_charge_click_command(&w, 0, Some((40.0, 10.0)), None), None);
        assert_eq!(demo_charge_click_command(&w, 0, Some((70.0, 10.0)), None), None);
        // A squad closer to the click than the charge wins the click.
        assert_eq!(demo_charge_click_command(&w, 0, Some((11.0, 10.0)), Some(0.25)), None);
        assert_eq!(
            demo_charge_click_command(&w, 0, Some((11.0, 10.0)), Some(4.0)),
            Some(SimCommand::DetonateDemoCharge { charge_id: 1 })
        );
        assert_eq!(demo_charge_click_command(&w, 0, None, None), None);
    }

    /// M35: "Set Rally Point" arms only on a selected friendly production building, drops
    /// every other armed click, and Esc-style disarming clears it.
    #[test]
    fn m35_set_rally_point_arms_on_a_production_building() {
        let w = usf_world();
        let own = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.hp > 0.0)
            .map(|b| b.id)
            .unwrap();
        let mut ctrl = PlayerControlState::default();
        assert!(!arm_building_rally(&w, 0, &mut ctrl), "nothing selected");
        ctrl.selected_building = Some(own);
        ctrl.arm_tripwire_flare = true;
        assert!(arm_building_rally(&w, 0, &mut ctrl));
        assert!(ctrl.arm_building_rally && !ctrl.arm_tripwire_flare);
        assert!(disarm_click_abilities(&mut ctrl));
        assert!(!ctrl.arm_building_rally);
        let cmd = building_rally_command(&w, 0, Some(own), false, 3.0, 4.0).unwrap();
        assert_eq!(building_rally_target(&cmd), Some((3.0, 4.0)));
        assert_eq!(
            building_rally_target(&SimCommand::SetBuildingRally { building_id: own, x: 1.0, z: 2.0 }),
            Some((1.0, 2.0))
        );
    }
}

#[cfg(test)]
mod m39_lane_b1_input_tests {
    use super::milestone18_wave3_hud_tests::usf_world;
    use super::*;

    fn frame() -> AiCopilotFrame {
        AiCopilotFrame {
            dt: 0.5,
            activity: false,
            live: true,
            takeover_on: false,
            afk_timeout_secs: Some(60.0),
            toggle_pressed: false,
        }
    }

    #[test]
    fn ai_copilot_hotkey_flips_the_takeover_and_restarts_the_idle_clock() {
        let mut idle = AiCopilotIdle { idle_secs: 42.0, ..Default::default() };
        let on = ai_copilot_step(&mut idle, AiCopilotFrame { toggle_pressed: true, ..frame() });
        assert_eq!(on, Some(SimCommand::SetAiTakeover { enabled: true }));
        assert_eq!(idle.idle_secs, 0.0);
        let off = ai_copilot_step(
            &mut idle,
            AiCopilotFrame { toggle_pressed: true, takeover_on: true, ..frame() },
        );
        assert_eq!(off, Some(SimCommand::SetAiTakeover { enabled: false }));
    }

    #[test]
    fn afk_timeout_hands_the_army_to_the_ai_once_and_input_restarts_the_clock() {
        let mut idle = AiCopilotIdle::default();
        // 59.5 s of idle play: nothing yet.
        for _ in 0..119 {
            assert_eq!(ai_copilot_step(&mut idle, frame()), None);
        }
        assert!((idle.idle_secs - 59.5).abs() < 1e-3);
        // The 60th second: the AI takes over, exactly once.
        assert_eq!(
            ai_copilot_step(&mut idle, frame()),
            Some(SimCommand::SetAiTakeover { enabled: true })
        );
        assert_eq!(ai_copilot_step(&mut idle, frame()), None, "sent once, not per frame");
        assert_eq!(
            ai_copilot_step(&mut idle, AiCopilotFrame { takeover_on: true, ..frame() }),
            None,
            "already on"
        );
        // A click restarts the clock (but does not take control back by itself).
        assert_eq!(ai_copilot_step(&mut idle, AiCopilotFrame { activity: true, ..frame() }), None);
        assert_eq!(idle.idle_secs, 0.0);
        assert!(!idle.auto_sent);
    }

    #[test]
    fn afk_clock_stops_while_paused_in_menus_or_when_the_option_is_off() {
        let mut idle = AiCopilotIdle::default();
        for _ in 0..400 {
            assert_eq!(ai_copilot_step(&mut idle, AiCopilotFrame { live: false, ..frame() }), None);
        }
        assert_eq!(idle.idle_secs, 0.0, "a paused match or open menu is not idle time");
        for _ in 0..400 {
            let off = AiCopilotFrame { afk_timeout_secs: None, ..frame() };
            assert_eq!(ai_copilot_step(&mut idle, off), None);
        }
        // The 2 min option fires later, once.
        let mut idle = AiCopilotIdle::default();
        let two = AiCopilotFrame { afk_timeout_secs: Some(120.0), ..frame() };
        let fired = (0..239).filter_map(|_| ai_copilot_step(&mut idle, two)).count();
        assert_eq!(fired, 0);
        let fired = (0..10).filter_map(|_| ai_copilot_step(&mut idle, two)).count();
        assert_eq!(fired, 1);
    }

    /// BUG-090: JD's "random" takeovers. The old clock counted only a newly pressed key or
    /// button and any change of the window pointer, so a player watching a fight while
    /// zooming with the wheel, panning with a held arrow key or the screen edge, or with
    /// the pointer on the second-monitor map went "idle". Every one of those now counts.
    #[test]
    fn bug090_every_kind_of_real_input_restarts_the_afk_clock() {
        let mut idle = AiCopilotIdle::default();
        let still = AfkInputSample { cursor: Some(Vec2::new(500.0, 400.0)), ..Default::default() };
        assert!(!afk_input_activity(&mut idle, &still), "first sight of the pointer sets its anchor");
        assert!(!afk_input_activity(&mut idle, &still), "a still pointer is not input");
        // Sub-4 px jitter is not a player; a real move is.
        let jitter = AfkInputSample { cursor: Some(Vec2::new(502.0, 401.0)), ..still };
        assert!(!afk_input_activity(&mut idle, &jitter));
        let moved = AfkInputSample { cursor: Some(Vec2::new(510.0, 400.0)), ..still };
        assert!(afk_input_activity(&mut idle, &moved));
        assert!(!afk_input_activity(&mut idle, &moved), "the anchor follows the pointer");
        // Small moves add up past the slop.
        let mut idle = AiCopilotIdle { last_cursor: Some(Vec2::ZERO), ..Default::default() };
        let mut x = 0.0;
        let mut fired = false;
        for _ in 0..3 {
            x += 2.0;
            fired |= afk_input_activity(&mut idle, &AfkInputSample { cursor: Some(Vec2::new(x, 0.0)), ..Default::default() });
        }
        assert!(fired, "6 px of creeping counts");
        // Off-window motion (second monitor, pointer outside), wheel zoom, a held key or
        // button and a new order each count.
        let base = AfkInputSample::default();
        for (what, sample) in [
            ("raw motion off the window", AfkInputSample { motion_px: 12.0, ..base }),
            ("wheel zoom", AfkInputSample { wheel: true, ..base }),
            ("held arrow key", AfkInputSample { key_down: true, ..base }),
            ("held mouse button", AfkInputSample { button_down: true, ..base }),
        ] {
            let mut idle = AiCopilotIdle::default();
            assert!(afk_input_activity(&mut idle, &sample), "{what}");
        }
        let mut idle = AiCopilotIdle { orders_seen: 4, ..Default::default() };
        assert!(afk_input_activity(&mut idle, &AfkInputSample { orders_issued: 5, ..base }), "new order");
        assert!(!afk_input_activity(&mut idle, &AfkInputSample { orders_issued: 5, ..base }));
        assert!(!afk_input_activity(&mut idle, &AfkInputSample { motion_px: 1.0, orders_issued: 5, ..base }), "1 px");

        // End to end: 59 s watching a fight with the wheel every 20 s never times out.
        let mut idle = AiCopilotIdle::default();
        for k in 0..600 {
            let sample = AfkInputSample { wheel: k % 40 == 0, ..base };
            let activity = afk_input_activity(&mut idle, &sample);
            assert_eq!(ai_copilot_step(&mut idle, AiCopilotFrame { activity, ..frame() }), None);
        }
    }

    /// BUG-090: time that is not live play (lobby, loading, replay, pause, match over,
    /// watching AI vs AI) resets the clock instead of only freezing it, and the HUD warns in
    /// the last ten seconds.
    #[test]
    fn bug090_clock_resets_outside_live_play_and_warns_before_the_takeover() {
        let mut idle = AiCopilotIdle::default();
        for _ in 0..100 {
            ai_copilot_step(&mut idle, frame());
        }
        assert!((idle.idle_secs - 50.0).abs() < 1e-3);
        assert_eq!(idle.afk_warning_secs_left(false), Some(10.0));
        assert_eq!(ai_copilot_step(&mut idle, AiCopilotFrame { live: false, ..frame() }), None);
        assert_eq!(idle.idle_secs, 0.0, "a pause or menu starts the minute over");
        assert_eq!(idle.afk_warning_secs_left(false), None, "no warning outside live play");
        for _ in 0..110 {
            ai_copilot_step(&mut idle, frame());
        }
        let left = idle.afk_warning_secs_left(false).expect("warning");
        assert!((left - 5.0).abs() < 1e-3);
        assert_eq!(idle.afk_warning_secs_left(true), None, "not once the AI holds the army");
    }

    #[test]
    fn a_manual_order_takes_control_back_from_the_ai_copilot() {
        let order = SimCommand::Stop { squad_id: 7 };
        assert!(order.is_manual_gameplay());
        assert_eq!(
            with_ai_resume(true, std::slice::from_ref(&order)),
            vec![SimCommand::SetAiTakeover { enabled: false }, order.clone()]
        );
        assert_eq!(with_ai_resume(false, std::slice::from_ref(&order)), vec![order.clone()]);
        // The takeover switch itself is not a manual order: nothing is prepended.
        let switch = SimCommand::SetAiTakeover { enabled: true };
        assert_eq!(with_ai_resume(true, std::slice::from_ref(&switch)), vec![switch]);
        assert!(with_ai_resume(true, &[]).is_empty());

        // Through the live resource: offline, the order lands and the AI lets go.
        let mut world = usf_world();
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        world.set_ai_takeover(0, true);
        let mut sim = SimResource {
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
        };
        sim.issue_player_commands(&[SimCommand::Stop { squad_id: rifle }]);
        assert!(!sim.world.is_ai_takeover(0), "a manual order resumes control");
        // The hotkey path (`issue_local_commands`) can switch it on without resuming.
        sim.issue_local_commands(&[SimCommand::SetAiTakeover { enabled: true }]);
        assert!(sim.world.is_ai_takeover(0));
    }

    fn plant(world: &mut poz2_sim::SimWorld, id: u32, owner: u8, x: f32, z: f32, stem: &str) {
        let team = world.players[owner as usize].team;
        world.demo_charges.push(poz2_sim::DemoCharge {
            id,
            owner,
            team,
            x,
            z,
            fuse_secs: 30.0,
            damage: 300.0,
            radius: 8.0,
            planted_by: 1,
            player_triggered: true,
            arm_secs: 0.0,
            detonating: false,
        });
        world.m39.demo_charge_stems.insert(id, stem.to_string());
    }

    #[test]
    fn right_or_a_click_on_a_visible_enemy_charge_attacks_it_but_fog_and_rangers_do_not() {
        let mut world = usf_world();
        world.squads.clear();
        let rifle = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let tank = world.spawn_squad(0, SquadRole::LightTank).unwrap();
        for (id, x) in [(rifle, -6.0), (tank, -10.0)] {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = x;
            sq.z = 0.0;
        }
        plant(&mut world, 11, 1, 0.0, 0.0, "pioneer_demo_charge_mp");
        plant(&mut world, 12, 1, 4.0, 110.0, "pioneer_demo_charge_mp");
        plant(&mut world, 13, 1, -6.0, 8.0, "ranger_limited_demo_mp");
        plant(&mut world, 14, 0, 6.0, -6.0, "engineer_demo_mp");
        let sel: HashSet<SquadId> = [rifle, tank].into_iter().collect();
        let mut want = vec![
            SimCommand::AttackDemoCharge { squad_id: rifle, charge_id: 11 },
            SimCommand::AttackDemoCharge { squad_id: tank, charge_id: 11 },
        ];
        want.sort_by_key(|c| c.squad_id());
        // On the charge, and within the 2.2 m pick radius.
        assert_eq!(attack_demo_charge_commands(&world, 0, &sel, 0.0, 0.0), want);
        assert_eq!(attack_demo_charge_commands(&world, 0, &sel, 1.5, 1.2), want);
        // Beyond the pick radius: an ordinary click.
        assert!(attack_demo_charge_commands(&world, 0, &sel, 3.0, 0.0).is_empty());
        // Under fog of war: hidden, not targetable.
        assert!(!world.is_point_visible_to_team(0, 4.0, 110.0));
        assert!(attack_demo_charge_commands(&world, 0, &sel, 4.0, 110.0).is_empty());
        // Ranger charges (`no_targeting`) cannot be targeted, even in plain sight.
        assert!(world.is_point_visible_to_team(0, -6.0, 8.0));
        assert!(attack_demo_charge_commands(&world, 0, &sel, -6.0, 8.0).is_empty());
        // Our own charge is never an attack target.
        assert!(attack_demo_charge_commands(&world, 0, &sel, 6.0, -6.0).is_empty());
        // A retreating squad sits it out; nothing selected sends nothing.
        world.squads.get_mut(&tank).unwrap().retreating = true;
        assert_eq!(
            attack_demo_charge_commands(&world, 0, &sel, 0.0, 0.0),
            vec![SimCommand::AttackDemoCharge { squad_id: rifle, charge_id: 11 }]
        );
        assert!(attack_demo_charge_commands(&world, 0, &HashSet::new(), 0.0, 0.0).is_empty());
        assert_eq!(enemy_demo_charge_at(&world, 0, 0.5, 0.5), Some(11));
        assert_eq!(enemy_demo_charge_at(&world, 1, 0.5, 0.5), None, "its own team");
    }
}

#[cfg(test)]
mod m41_input_tests {
    use super::*;
    use poz2_sim::TacticalPingKind as K;

    fn frame(dt: f32, tab_down: bool, sub_selection: bool) -> TeamOverlayFrame {
        TeamOverlayFrame { dt, tab_down, sub_selection, blocked: false }
    }

    #[test]
    fn tab_peeks_while_held_and_a_tap_pins_the_team_overlay() {
        let mut s = TeamOverlayState::default();
        assert!(!team_overlay_step(&mut s, frame(0.016, false, false)));
        // Hold with nothing to cycle: shows at once, hides on a long release.
        assert!(team_overlay_step(&mut s, frame(0.016, true, false)));
        for _ in 0..30 {
            assert!(team_overlay_step(&mut s, frame(0.016, true, false)));
        }
        assert!(!team_overlay_step(&mut s, frame(0.016, false, false)), "a long hold only peeks");
        assert!(!s.pinned);
        // A quick tap pins it; another tap unpins it.
        team_overlay_step(&mut s, frame(0.016, true, false));
        assert!(team_overlay_step(&mut s, frame(0.016, false, false)));
        assert!(s.pinned);
        assert!(team_overlay_step(&mut s, frame(0.5, false, false)), "stays pinned");
        team_overlay_step(&mut s, frame(0.016, true, false));
        assert!(!team_overlay_step(&mut s, frame(0.016, false, false)));
        assert!(!s.pinned);
    }

    #[test]
    fn with_a_sub_selection_tab_taps_cycle_and_only_a_hold_shows_the_overlay() {
        let mut s = TeamOverlayState::default();
        // A tap cycles the sub-selection: no overlay, no pin.
        assert!(!team_overlay_step(&mut s, frame(0.016, true, true)));
        assert!(!team_overlay_step(&mut s, frame(0.016, false, true)));
        assert!(!s.pinned);
        // A hold past the threshold peeks.
        let mut shown = false;
        for _ in 0..30 {
            shown = team_overlay_step(&mut s, frame(0.016, true, true));
        }
        assert!(shown && s.held_secs >= TEAM_OVERLAY_HOLD_SECS);
        assert!(!team_overlay_step(&mut s, frame(0.016, false, true)));
        // The chat bar or a menu blocks it, even when pinned.
        s.pinned = true;
        let blocked = TeamOverlayFrame { blocked: true, ..frame(0.016, true, false) };
        assert!(!team_overlay_step(&mut s, blocked));
        assert!(team_overlay_step(&mut s, frame(0.016, false, false)), "pinned again once unblocked");
    }

    #[test]
    fn classic_pings_send_the_default_kind_for_every_hotkey() {
        let press = |f: fn(&mut PingKeyPresses)| {
            let mut k = PingKeyPresses::default();
            f(&mut k);
            k
        };
        assert_eq!(resolve_ping_press(false, PingKeyPresses::default(), K::Attack), None);
        assert_eq!(resolve_ping_press(false, press(|k| k.attack = true), K::Attack), Some((K::Default, "ATTACK")));
        assert_eq!(resolve_ping_press(false, press(|k| k.defend = true), K::Attack), Some((K::Default, "DEFEND")));
        assert_eq!(resolve_ping_press(false, press(|k| k.capture = true), K::Attack), Some((K::Default, "CAPTURE")));
        assert_eq!(resolve_ping_press(false, press(|k| k.alt_click = true), K::Danger), Some((K::Default, "")));
        // Need Help / Danger only exist with typed pings on.
        assert_eq!(resolve_ping_press(false, press(|k| k.need_help = true), K::Attack), None);
        assert_eq!(resolve_ping_press(false, press(|k| k.danger = true), K::Attack), None);
    }

    #[test]
    fn typed_pings_map_hotkeys_and_the_alt_click_selector_to_their_kinds() {
        let press = |f: fn(&mut PingKeyPresses)| {
            let mut k = PingKeyPresses::default();
            f(&mut k);
            k
        };
        assert_eq!(resolve_ping_press(true, press(|k| k.attack = true), K::Default), Some((K::Attack, "ATTACK")));
        assert_eq!(resolve_ping_press(true, press(|k| k.defend = true), K::Default), Some((K::Defend, "DEFEND")));
        assert_eq!(resolve_ping_press(true, press(|k| k.need_help = true), K::Default), Some((K::NeedHelp, "NEED HELP")));
        assert_eq!(resolve_ping_press(true, press(|k| k.danger = true), K::Default), Some((K::Danger, "DANGER")));
        assert_eq!(resolve_ping_press(true, press(|k| k.capture = true), K::Default), Some((K::Default, "CAPTURE")));
        // Alt+click places the selected kind; an unset selector reads as Attack.
        assert_eq!(resolve_ping_press(true, press(|k| k.alt_click = true), K::Default), Some((K::Attack, "ATTACK")));
        assert_eq!(resolve_ping_press(true, press(|k| k.alt_click = true), K::NeedHelp), Some((K::NeedHelp, "NEED HELP")));

        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Digit3);
        assert_eq!(ping_selector_hotkey(&keys), None, "Alt is required");
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::AltLeft);
        keys.press(KeyCode::Digit4);
        assert_eq!(ping_selector_hotkey(&keys), Some(K::Danger));
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::ControlRight);
        keys.press(KeyCode::KeyH);
        assert!(ctrl_chord_just_pressed(&keys, KeyCode::KeyH));
        keys.press(KeyCode::ShiftLeft);
        assert!(!ctrl_chord_just_pressed(&keys, KeyCode::KeyH), "Ctrl+Shift+H is not the ping");
    }

    #[test]
    fn overlay_system_reads_tab_and_ignores_it_while_chatting() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(ButtonInput::<KeyCode>::default());
        app.insert_resource(PlayerControlState::default());
        app.add_systems(Update, update_team_overlay_input);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        app.update();
        assert!(app.world().resource::<PlayerControlState>().team_overlay.visible);
        app.insert_resource(crate::chat_ping::ChatState { typing: true, ..Default::default() });
        app.update();
        assert!(!app.world().resource::<PlayerControlState>().team_overlay.visible);
    }
}

#[cfg(test)]
mod m42b_brace_dismount_input_tests {
    use super::*;
    use poz2_sim::Faction;

    fn emplacement(w: &mut poz2_sim::SimWorld, owner: u8, faction: Faction, kind: FieldDefenseKind, x: f32) -> u32 {
        let id = 7700 + w.field_defenses.len() as u32;
        w.field_defenses.push(poz2_sim::FieldDefense {
            id,
            owner,
            team: owner,
            faction,
            kind,
            x,
            z: 0.0,
            yaw: 0.0,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: 1.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::protocol::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        id
    }

    #[test]
    fn brace_tile_targets_finished_british_emplacements_and_counts_down() {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(Faction::British, Faction::Wehrmacht);
        let bofors = emplacement(&mut w, 0, Faction::British, FieldDefenseKind::Bofors, 0.0);
        let pit = emplacement(&mut w, 0, Faction::British, FieldDefenseKind::MortarPit, 10.0);
        let pdr = emplacement(&mut w, 0, Faction::British, FieldDefenseKind::SeventeenPounder, 20.0);
        let bags = emplacement(&mut w, 0, Faction::British, FieldDefenseKind::Sandbags, 30.0);
        let foe = emplacement(&mut w, 1, Faction::British, FieldDefenseKind::Bofors, 40.0);
        for id in [bofors, pit, pdr] {
            assert!(brace_target(&w, 0, Some(id)).is_some(), "{id}");
        }
        assert!(brace_target(&w, 0, Some(bags)).is_none(), "sandbags never brace");
        assert!(brace_target(&w, 0, Some(foe)).is_none(), "only the owner");
        assert!(brace_target(&w, 0, None).is_none());
        // Unfinished: no tile.
        w.field_defenses.iter_mut().find(|d| d.id == pdr).unwrap().build_progress = 0.5;
        assert!(brace_target(&w, 0, Some(pdr)).is_none());

        assert_eq!(brace_tile_status(&w, bofors), BraceTileStatus::Ready);
        assert_eq!(BraceTileStatus::Ready.badge(), "Brace");
        let cmd = brace_command(&w, 0, Some(bofors)).expect("ready");
        assert_eq!(cmd, SimCommand::BraceEmplacement { defense_id: bofors });
        w.apply_commands(0, &[cmd]);
        assert!(w.defense_braced(bofors));
        match brace_tile_status(&w, bofors) {
            BraceTileStatus::Braced(s) => {
                assert!((s - poz2_sim::BRACE_DURATION_SECS).abs() < 0.5, "{s}");
                assert_eq!(BraceTileStatus::Braced(s).badge(), "Braced 20 s");
            }
            other => panic!("{other:?}"),
        }
        assert!(brace_command(&w, 0, Some(bofors)).is_none(), "already braced");
        for _ in 0..((poz2_sim::BRACE_DURATION_SECS + 1.0) * poz2_sim::SIM_TICK_HZ as f32) as usize {
            w.step();
        }
        match brace_tile_status(&w, bofors) {
            BraceTileStatus::Cooldown(s) => {
                assert!(s > 60.0 && s <= poz2_sim::BRACE_RECHARGE_SECS, "{s}");
                assert!(BraceTileStatus::Cooldown(s).badge().starts_with("Cooldown "));
            }
            other => panic!("{other:?}"),
        }
        assert!(brace_command(&w, 0, Some(bofors)).is_none(), "recharging");
    }

    #[test]
    fn crew_dismount_needs_a_stopped_live_vehicle() {
        let mut w = super::milestone18_wave3_hud_tests::usf_world();
        let unit = poz2_sim::roster_unit("m4a3_sherman_squad_mp").expect("roster unit");
        let bp = w.stats.roster_blueprint(unit);
        let tank = w.spawn_blueprint(0, bp).expect("spawned");
        w.squads.get_mut(&tank).unwrap().cur_speed = 0.0;
        assert!(can_dismount_crew_now(&w, 0, tank));
        assert!(!can_dismount_crew_now(&w, 1, tank), "not the enemy's");
        w.squads.get_mut(&tank).unwrap().cur_speed = 4.0;
        assert!(!vehicle_stopped_for_dismount(&w, tank));
        assert!(!can_dismount_crew_now(&w, 0, tank), "rolling");
        w.squads.get_mut(&tank).unwrap().cur_speed = 0.0;
        w.squads.get_mut(&tank).unwrap().models = 0;
        assert!(!can_dismount_crew_now(&w, 0, tank), "dead");
    }
}

#[cfg(test)]
pub(crate) mod m44_lane_b_input_tests {
    use super::*;
    use poz2_sim::protocol::QueuedOrder;
    use poz2_sim::{Faction, TankWreck};

    pub(crate) fn world() -> poz2_sim::SimWorld {
        super::milestone22_lane_a_input_tests::flat_world(Faction::UsForces, Faction::Wehrmacht)
    }

    pub(crate) fn squad_at(w: &mut poz2_sim::SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
        let id = w.spawn_squad(pid, role).expect("spawned");
        let sq = w.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.cur_speed = 0.0;
        id
    }

    pub(crate) fn sherman_wreck(w: &mut poz2_sim::SimWorld, id: u32, x: f32, z: f32) {
        w.wrecks.push(TankWreck {
            id,
            faction: Faction::UsForces,
            role: SquadRole::LightTank,
            display_name: "M4A3 Sherman".into(),
            x,
            z,
            yaw: 0.0,
            retail_squad: "m4a3_sherman_squad_mp".into(),
        });
    }

    #[test]
    fn a_click_on_a_tank_wreck_opens_its_card_until_the_hull_is_gone() {
        let mut w = crate::m20_replay_tests::flat_world(14);
        w.wrecks.clear();
        sherman_wreck(&mut w, 7, 20.0, 10.0);
        sherman_wreck(&mut w, 8, 26.0, 10.0);
        // The ground beside a hull is ground; the hull's own top is the hull, though the ray
        // comes down behind it.
        assert_eq!(wreck_at(&w, Some((20.5, 11.0)), None), Some(7));
        assert_eq!(wreck_at(&w, Some((23.0, 10.0)), None), None, "between the two");
        let foot = w.surface_at(20.0, 10.0);
        let eye = Vec3::new(20.0, foot + 30.0, -20.0);
        let ray = Some((eye, Vec3::new(20.0, foot + 2.0, 10.0) - eye));
        assert_eq!(wreck_at(&w, Some((20.0, 12.2)), ray), Some(7));
        let past = Some((eye, Vec3::new(23.0, foot, 10.0) - eye));
        assert_eq!(wreck_at(&w, Some((23.0, 10.0)), past), None);

        let mut ctrl = PlayerControlState { selected_house: Some(3), inspected_enemy: Some(4), ..Default::default() };
        select_wreck(&mut ctrl, 7);
        assert_eq!((ctrl.selected_house, ctrl.inspected_enemy, ctrl.selected_wreck), (None, None, Some(7)));
        retain_m26_world_selection(&w, &mut ctrl);
        let card = crate::gui::selected_world_object_card(&w, 0, &ctrl).expect("a card");
        assert!(card.title.contains("M4A3 Sherman"), "{}", card.title);
        assert_eq!(card.hp_ratio, 1.0);
        let max = w.wreck_card(7).unwrap().max_hp;
        w.m44.wreck_hp.insert(7, max * 0.25);
        let card = crate::gui::selected_world_object_card(&w, 0, &ctrl).unwrap();
        assert!((card.hp_ratio - 0.25).abs() < 1.0e-4);
        assert!(card.stats.contains(&format!("{:.0}", (max * 0.25).ceil())), "{}", card.stats);
        let bars = crate::gui::overhead_bars(&w, 0, &ctrl);
        assert!(bars.iter().any(|b| b.0 == crate::gui::OverheadBarTarget::Wreck(7) && (b.2 - 0.25).abs() < 1.0e-4));
        assert!(bars.iter().all(|b| b.0 != crate::gui::OverheadBarTarget::Wreck(8)), "only the picked one");

        w.wrecks.retain(|w| w.id != 7);
        retain_m26_world_selection(&w, &mut ctrl);
        assert_eq!(ctrl.selected_wreck, None, "crushed or salvaged");
    }

    #[test]
    fn shift_sends_the_eight_typed_orders_as_queue_orders() {
        let cases = [
            (
                SimCommand::Move { squad_id: 3, x: 1.0, z: 2.0, facing: Some(0.5) },
                QueuedOrder::Move { x: 1.0, z: 2.0, facing: Some(0.5) },
            ),
            (SimCommand::AttackMove { squad_id: 3, x: 1.0, z: 2.0 }, QueuedOrder::AttackMove { x: 1.0, z: 2.0 }),
            (SimCommand::ReverseMove { squad_id: 3, x: 1.0, z: 2.0 }, QueuedOrder::ReverseMove { x: 1.0, z: 2.0 }),
            (SimCommand::Capture { squad_id: 3, point_id: 4 }, QueuedOrder::Capture { point_id: 4 }),
            (SimCommand::Garrison { squad_id: 3, building_id: 9 }, QueuedOrder::Garrison { building_id: 9 }),
            (
                SimCommand::BuildFieldDefense {
                    squad_id: 3,
                    kind: FieldDefenseKind::Sandbags,
                    x: 5.0,
                    z: 6.0,
                    yaw: 1.0,
                },
                QueuedOrder::BuildFieldDefense { kind: FieldDefenseKind::Sandbags, x: 5.0, z: 6.0 },
            ),
            (SimCommand::SalvageWreck { squad_id: 3, wreck_id: 7 }, QueuedOrder::SalvageWreck { wreck_id: 7 }),
            (SimCommand::RepairBridge { squad_id: 3, bridge_id: 2 }, QueuedOrder::RepairBridge { bridge_id: 2 }),
        ];
        for (cmd, order) in cases {
            assert_eq!(
                queue_shift_order_typed(true, cmd.clone()),
                SimCommand::QueueOrder { squad_id: 3, order },
                "{cmd:?}"
            );
            // Without Shift the order replaces the current one.
            assert_eq!(queue_shift_order_typed(false, cmd.clone()), cmd);
        }
        // Untyped queueable orders keep riding `Queued`; a QueueOrder is never wrapped twice.
        let attack = SimCommand::AttackSquad { squad_id: 3, target_id: 8 };
        assert!(matches!(queue_shift_order_typed(true, attack), SimCommand::Queued(_)));
        let typed = SimCommand::QueueOrder { squad_id: 3, order: QueuedOrder::AttackMove { x: 0.0, z: 0.0 } };
        assert_eq!(queue_shift_order_typed(true, typed.clone()), typed);
        // The minimap keeps the `Queued` wrap (the sim files both in the same queue).
        assert!(matches!(
            queue_shift_order(true, SimCommand::Capture { squad_id: 3, point_id: 4 }),
            SimCommand::Queued(_)
        ));
    }

    #[test]
    fn shift_queued_orders_show_up_as_waypoints_in_the_sim() {
        let mut w = world();
        let eng = squad_at(&mut w, 0, SquadRole::Pioneer, -60.0, 0.0);
        w.apply_commands(0, &[SimCommand::Move { squad_id: eng, x: -40.0, z: 0.0, facing: None }]);
        let q = [
            queue_shift_order_typed(true, SimCommand::Move { squad_id: eng, x: -30.0, z: 10.0, facing: None }),
            queue_shift_order_typed(true, SimCommand::AttackMove { squad_id: eng, x: -20.0, z: 20.0 }),
        ];
        w.apply_commands(0, &q);
        let pts = w.queued_order_waypoints(eng);
        assert_eq!(pts.len(), 2, "{pts:?}");
        assert!((pts[0].0 + 30.0).abs() < 1e-3 && (pts[0].1 - 10.0).abs() < 1e-3);
        assert!((pts[1].0 + 20.0).abs() < 1e-3 && (pts[1].1 - 20.0).abs() < 1e-3);
    }

    #[test]
    fn right_click_on_a_wreck_salvages_and_on_a_damaged_bridge_repairs() {
        let mut w = world();
        let eng = squad_at(&mut w, 0, SquadRole::Pioneer, -40.0, 0.0);
        let rifles = squad_at(&mut w, 0, SquadRole::LineInfantry, -42.0, 0.0);
        sherman_wreck(&mut w, 11, -20.0, 5.0);
        let sel: HashSet<SquadId> = [eng, rifles].into_iter().collect();
        let (x, z, cmds) = salvage_or_bridge_click(&w, 0, &sel, -21.0, 6.0).expect("wreck click");
        assert_eq!((x, z), (-20.0, 5.0));
        assert_eq!(cmds, vec![SimCommand::SalvageWreck { squad_id: eng, wreck_id: 11 }]);
        // Riflemen alone cannot salvage: the click falls through to a move.
        let only_rifles: HashSet<SquadId> = [rifles].into_iter().collect();
        assert!(salvage_or_bridge_click(&w, 0, &only_rifles, -21.0, 6.0).is_none());
        // Too far from the hull.
        assert!(salvage_or_bridge_click(&w, 0, &sel, -10.0, 6.0).is_none());
        // Not the enemy's engineers.
        assert!(salvage_or_bridge_click(&w, 1, &sel, -21.0, 6.0).is_none());

        // The armed Salvage takes the wreck under the pointer, and stays armed over nothing.
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(eng);
        let mut aim = |at: (f32, f32)| {
            let mode = poz2_sim::AbilityTargetMode::GroundPoint;
            ctrl.arm_kit_ability = Some((eng, "salvage_mp".into(), mode, 0.0, 0.0));
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some(at))
        };
        assert_eq!(aim((-21.0, 6.0)), KitAimOutcome::Fire(SimCommand::SalvageWreck { squad_id: eng, wreck_id: 11 }));
        assert_eq!(aim((5.0, 40.0)), KitAimOutcome::Miss);

        let bridge = w.add_bridge(30.0, 30.0, 0.0, 12.0, 3.0, 1000.0);
        // An intact bridge is just ground.
        assert!(salvage_or_bridge_click(&w, 0, &sel, 30.0, 34.0).is_none());
        w.bridges.iter_mut().find(|b| b.id == bridge).unwrap().hp = 400.0;
        let (_, _, cmds) = salvage_or_bridge_click(&w, 0, &sel, 30.0, 34.0).expect("bridge click");
        assert_eq!(cmds, vec![SimCommand::RepairBridge { squad_id: eng, bridge_id: bridge }]);
        assert!(salvage_or_bridge_click(&w, 0, &only_rifles, 30.0, 34.0).is_none());
        // Shift+right click queues it.
        assert!(matches!(
            queue_shift_order_typed(true, cmds[0].clone()),
            SimCommand::QueueOrder { order: QueuedOrder::RepairBridge { .. }, .. }
        ));
    }

    #[test]
    fn double_click_selects_every_on_screen_squad_of_the_same_type() {
        let mut w = world();
        let a = squad_at(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
        let b = squad_at(&mut w, 0, SquadRole::LineInfantry, -30.0, 0.0);
        let far = squad_at(&mut w, 0, SquadRole::LineInfantry, 60.0, 0.0);
        let eng = squad_at(&mut w, 0, SquadRole::Pioneer, -35.0, 0.0);
        let foe = squad_at(&mut w, 1, SquadRole::LineInfantry, -38.0, 0.0);
        assert!(!is_double_click(None, 1.0, a));
        assert!(is_double_click(Some((1.0, a)), 1.3, a));
        assert!(!is_double_click(Some((1.0, a)), 1.6, a), "too slow");
        assert!(!is_double_click(Some((1.0, b)), 1.2, a), "another squad");
        // The "viewport" spans x < 0.
        let picked = same_type_squads_in_view(&w, 0, a, |x, _| x < 0.0);
        assert!(picked.contains(&a) && picked.contains(&b));
        assert!(!picked.contains(&far), "off screen");
        assert!(!picked.contains(&eng), "another type");
        assert!(!picked.contains(&foe), "not ours");
    }
}

#[cfg(test)]
mod m46_input_tests {
    use super::*;

    #[test]
    fn dragged_line_goes_down_far_end_first_and_shift_keeps_order_and_yaw() {
        let segs = [(0.0, 0.0, 0.3), (3.6, 0.0, 0.3), (7.2, 0.0, 0.3)];
        let plain = defense_line_commands(9, FieldDefenseKind::BarbedWire, &segs, false);
        let xs: Vec<f32> = plain
            .iter()
            .map(|c| match c {
                SimCommand::BuildFieldDefense { x, .. } => *x,
                other => panic!("{other:?}"),
            })
            .collect();
        // The last plain order sticks, so the builder ends on the anchor segment.
        assert_eq!(xs, vec![7.2, 3.6, 0.0]);
        let queued = defense_line_commands(9, FieldDefenseKind::BarbedWire, &segs, true);
        for (cmd, seg) in queued.iter().zip(segs) {
            match cmd {
                SimCommand::Queued(inner) => match inner.as_ref() {
                    SimCommand::BuildFieldDefense { x, yaw, .. } => {
                        assert_eq!((*x, *yaw), (seg.0, seg.2), "line order and segment yaw kept");
                    }
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn shift_right_click_anywhere_on_a_capture_circle_queues_a_capture() {
        let squads = [ClickSquad { id: 4, role: SquadRole::LineInfantry, slots_used: 0, slots_max: 2 }];
        let points = [ClickPoint { id: 11, x: 50.0, z: 50.0, owner_team: None, capture_progress: 0.0 }];
        // 10.5 m off the flag: inside the sim's 10 m capture circle plus its rim.
        let (_, _, _, cmds) = world_capture_orders(&squads, &points, 0, 60.5, 50.0).expect("capture");
        let queued = queue_shift_orders(true, cmds);
        assert!(matches!(
            queued.as_slice(),
            [SimCommand::QueueOrder { squad_id: 4, order: poz2_sim::protocol::QueuedOrder::Capture { point_id: 11 } }]
        ));
        assert!(CAPTURE_CLICK_RADIUS_M >= 12.0);
    }

    /// M60b, Case 2 (JD: "wait until cap is done"): a click inside the circle of our own
    /// point that the enemy is draining is a capture (the Shift chain waits for the full
    /// meter); a point we hold at 100% stays a plain move.
    #[test]
    fn m60b_click_on_our_drained_point_recaps_it_and_a_full_one_is_a_move() {
        let squads = [ClickSquad { id: 4, role: SquadRole::LineInfantry, slots_used: 0, slots_max: 2 }];
        let drained = [ClickPoint { id: 11, x: 50.0, z: 50.0, owner_team: Some(0), capture_progress: 0.45 }];
        let (_, _, capture, cmds) = world_capture_orders(&squads, &drained, 0, 54.0, 50.0).expect("recap");
        assert!(capture);
        let queued = queue_shift_orders(true, cmds);
        assert!(matches!(
            queued.as_slice(),
            [SimCommand::QueueOrder { squad_id: 4, order: poz2_sim::protocol::QueuedOrder::Capture { point_id: 11 } }]
        ));
        let full = [ClickPoint { id: 11, x: 50.0, z: 50.0, owner_team: Some(0), capture_progress: 1.0 }];
        let (_, _, capture, cmds) = world_capture_orders(&squads, &full, 0, 54.0, 50.0).expect("move");
        assert!(!capture);
        assert!(matches!(cmds.as_slice(), [SimCommand::Move { squad_id: 4, .. }]));
    }
}

#[cfg(test)]
mod m47d_input_tests {
    use super::*;
    use poz2_sim::Faction;

    fn world() -> poz2_sim::SimWorld {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(Faction::Soviet, Faction::Wehrmacht);
        w.squads.clear();
        w
    }

    fn squad(w: &mut poz2_sim::SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
        let id = w.spawn_squad(pid, role).expect("squad spawns");
        let s = w.squads.get_mut(&id).unwrap();
        s.x = x;
        s.z = z;
        s.target_pos = None;
        s.waypoints.clear();
        id
    }

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    fn own_hq(w: &poz2_sim::SimWorld) -> (BuildingId, f32, f32) {
        let b = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .expect("own HQ");
        (b.id, b.x, b.z)
    }

    // ---- 4. Base building rally points ------------------------------------------------

    #[test]
    fn clicking_a_tall_hq_roof_selects_it_though_the_ground_hit_lies_far_behind() {
        let w = world();
        let (hq, hx, hz) = own_hq(&w);
        let gy = w.height_at(hx, hz);
        // A battlefield camera 40 m back and 30 m up looks at the HQ roof (10 m).
        let origin = Vec3::new(hx, gy + 30.0, hz - 40.0);
        let dir = Vec3::new(hx, gy + 10.0, hz) - origin;
        // Where the old ground test looked: the ray runs on to the ground 20 m behind.
        let t = (origin.y - gy) / -dir.y;
        let ground = origin + dir * t;
        let behind = ((ground.x - hx).powi(2) + (ground.z - hz).powi(2)).sqrt();
        assert!(behind > BUILDING_CLICK_GROUND_RADIUS_M, "ground hit {behind} m away");
        assert_eq!(
            building_click_pick(&w, 0, Some((ground.x, ground.z)), Some((origin, dir))),
            Some(hq),
            "the roof click picks the HQ"
        );
        // Without the ray the old ground test misses it.
        assert_eq!(building_click_pick(&w, 0, Some((ground.x, ground.z)), None), None);
        // The ground near its foot still picks it; the enemy's HQ never.
        assert_eq!(building_click_pick(&w, 0, Some((hx + 3.0, hz)), None), Some(hq));
        assert_eq!(building_click_pick(&w, 1, Some((hx, hz)), Some((origin, dir))), None);
        // A ray that passes well beside it picks nothing.
        let wide = Vec3::new(hx + 40.0, gy, hz) - origin;
        assert_eq!(building_click_pick(&w, 0, None, Some((origin, wide))), None);
    }

    #[test]
    fn a_click_on_a_base_bunker_picks_the_bunker_and_not_the_headquarters_beside_it() {
        for army in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
            let mut w = super::milestone22_lane_a_input_tests::flat_world(army, Faction::UsForces);
            let (hq, hx, hz) = own_hq(&w);
            let mut bunker = w.buildings.iter().find(|b| b.id == hq).unwrap().clone();
            w.buildings.retain(|b| b.id == hq);
            (bunker.id, bunker.kind) = (900, BuildingKind::BaseBunker);
            let gy = w.height_at(hx, hz);
            // Beside the headquarters on every side, seen from every side at two heights.
            for side in 0..8 {
                let a = side as f32 * std::f32::consts::FRAC_PI_4;
                (bunker.x, bunker.z) = (hx + a.sin() * 14.0, hz + a.cos() * 14.0);
                w.buildings.retain(|b| b.id == hq);
                w.buildings.push(bunker.clone());
                for at in [Vec2::ZERO, Vec2::new(2.0, 0.0), Vec2::new(-2.0, 0.0), Vec2::new(0.0, 2.0), Vec2::new(0.0, -2.0)] {
                    let target = Vec3::new(bunker.x + at.x, gy + 1.0, bunker.z + at.y);
                    // From the bunker's own side, so that the headquarters does not hide it.
                    let origin = target + Vec3::new(a.sin() * 26.0, 24.0, a.cos() * 26.0);
                    let dir = target - origin;
                    let g = origin + dir * ((origin.y - gy) / -dir.y);
                    let pick = building_click_pick(&w, 0, Some((g.x, g.z)), Some((origin, dir)));
                    assert_eq!(pick, Some(900), "{army:?}, side {side}, {at}");
                }
            }
            let (origin, down) = (Vec3::new(hx, gy + 40.0, hz), Vec3::NEG_Y);
            assert_eq!(building_click_pick(&w, 0, None, Some((origin, down))), Some(hq), "{army:?}: its own middle");
        }
    }

    /// The OKW's command truck used to take the clicks meant for the truck beside it: its pick
    /// box was a 15 m square, 11 m high, round a truck of 6.5 by 9.2 m.
    #[test]
    fn a_click_between_okw_trucks_picks_the_truck_that_is_there() {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(Faction::Okw, Faction::UsForces);
        let (hq, hx, hz) = own_hq(&w);
        let mut truck = w.buildings.iter().find(|b| b.id == hq).unwrap().clone();
        (truck.id, truck.kind) = (900, BuildingKind::Barracks);
        // Close by, on the side where the command post has its tent, turned a little.
        let hq_pose = crate::building_draw_pose(&w, w.buildings.iter().find(|b| b.id == hq).unwrap());
        (truck.x, truck.z) = crate::building_frame_to_world(hq_pose, Vec2::new(-10.2, 0.0));
        truck.yaw = hq_pose.2 + 0.3;
        w.buildings.push(truck.clone());
        let gy = w.height_at(hx, hz);
        let look = |x: f32, z: f32, y: f32| {
            let origin = Vec3::new(x - 10.0, gy + 34.0, z - 24.0);
            (origin, Vec3::new(x, gy + y, z) - origin)
        };
        let click = |x: f32, z: f32, y: f32| {
            let (origin, dir) = look(x, z, y);
            let t = (origin.y - gy) / -dir.y;
            let g = origin + dir * t;
            building_click_pick(&w, 0, Some((g.x, g.z)), Some((origin, dir)))
        };
        // Everywhere on the Battlegroup truck, its near end included, it is what is picked.
        for at in [Vec2::ZERO, Vec2::new(3.0, 0.0), Vec2::new(2.5, 5.0), Vec2::new(2.5, -4.0)] {
            let (x, z) = crate::building_frame_to_world((truck.x, truck.z, truck.yaw), at);
            assert_eq!(click(x, z, 1.0), Some(900), "{at} on the Battlegroup truck");
            assert_eq!(building_click_pick(&w, 0, Some((x, z)), None), Some(900), "{at}, by the ground");
        }
        // And the command post is still picked on itself, tent and all.
        for at in [Vec2::ZERO, Vec2::new(-3.5, -3.0), Vec2::new(0.5, 3.0)] {
            let (x, z) = crate::building_frame_to_world(hq_pose, at);
            assert_eq!(click(x, z, 1.0), Some(hq), "{at} on the command post");
            assert_eq!(building_click_pick(&w, 0, Some((x, z)), None), Some(hq), "{at}, by the ground");
        }
        // Open ground 7 m off its far wall is nobody's.
        let (x, z) = crate::building_frame_to_world(hq_pose, Vec2::new(8.5, 0.0));
        assert_eq!(building_click_pick(&w, 0, Some((x, z)), None), None);
    }

    /// An OKW truck with its Battlegroup headquarters armed for placement.
    fn sws_placement() -> (SimResource, PlayerControlState, SquadId) {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(Faction::Okw, Faction::UsForces);
        (w.players[0].resources.manpower, w.players[0].resources.fuel) = (2000.0, 500.0);
        let (_, hx, hz) = own_hq(&w);
        let bp = w.stats.roster_blueprint(poz2_sim::roster_unit("sws_halftrack_squad_mp").unwrap());
        let truck = w.spawn_blueprint(0, bp).expect("spawned");
        let sq = w.squads.get_mut(&truck).unwrap();
        (sq.x, sq.z, sq.target_pos) = (hx + 12.0, hz + 6.0, None);
        sq.waypoints.clear();
        let mut ctrl = PlayerControlState { mode: PlacementMode::DeploySws(BuildingKind::Barracks), ..Default::default() };
        ctrl.selected.insert(truck);
        (super::m57_lane_d_enemy_inspect_tests::sim_of(w), ctrl, truck)
    }

    /// A free site near the truck, away from the headquarters.
    fn sws_open_site(w: &poz2_sim::SimWorld) -> (f32, f32) {
        let (_, hx, hz) = own_hq(w);
        (3..12)
            .flat_map(|r| (0..16).map(move |a| (r as f32 * 6.0, a as f32 * std::f32::consts::TAU / 16.0)))
            .map(|(r, a)| (hx + a.cos() * r, hz + a.sin() * r))
            .find(|&(x, z)| w.base_building_placement_ok(0, BuildingKind::Barracks, x, z))
            .expect("open ground in the base")
    }

    /// JD: "OKW truck deploy must ask where and which way". A right-button drag places and
    /// faces the headquarters; the truck drives there, turns and sets up.
    #[test]
    fn an_okw_truck_drives_to_its_picked_site_and_sets_up_facing_the_drag() {
        let (mut sim, mut ctrl, truck) = sws_placement();
        let (x, z) = sws_open_site(&sim.world);
        let start = (sim.world.squads[&truck].x, sim.world.squads[&truck].z);
        let keys = ButtonInput::<KeyCode>::default();
        let mut mouse = ButtonInput::<MouseButton>::default();
        mouse.press(MouseButton::Right);
        handle_structure_placement_drag(&mouse, &keys, Some(Vec3::new(x, 0.0, z)), &mut sim, &mut ctrl);
        mouse.clear();
        // Drag away from the drive there, the worst heading for it.
        let away = Vec2::new(start.0 - x, start.1 - z).normalize_or(Vec2::X) * 6.0;
        let to = Vec3::new(x + away.x, 0.0, z + away.y);
        handle_structure_placement_drag(&mouse, &keys, Some(to), &mut sim, &mut ctrl);
        let want = away.x.atan2(away.y);
        let (px, pz, pyaw) = ctrl.building_drag_preview.expect("a facing preview");
        assert!((px, pz) == (x, z) && (pyaw - want).abs() < 1e-3, "{pyaw} {want}");
        mouse.release(MouseButton::Right);
        handle_structure_placement_drag(&mouse, &keys, Some(to), &mut sim, &mut ctrl);
        assert_eq!(ctrl.mode, PlacementMode::Normal);
        let sent = sim.world.sws_dispatches().iter().find(|d| d.truck == truck).expect("sent on the first order");
        assert_eq!((sent.x, sent.z), (x, z));
        assert!(!sim.world.buildings.iter().any(|b| b.kind == BuildingKind::Barracks && b.owner == 0), "not in place at once");

        for _ in 0..8 * 60 {
            sim.world.step();
            if sim.world.sws_dispatches().is_empty() {
                break;
            }
        }
        let b = sim.world.buildings.iter().find(|b| b.kind == BuildingKind::Barracks && b.owner == 0).expect("set up");
        assert!((b.x - x).hypot(b.z - z) <= 3.0, "({}, {}) for ({x}, {z})", b.x, b.z);
        assert!((b.yaw - want).sin().abs() < 0.08 && (b.yaw - want).cos() > 0.9, "{} for {want}", b.yaw);
        assert!(!sim.world.squads.contains_key(&truck));
    }

    #[test]
    fn a_plain_right_click_or_bad_ground_does_not_send_the_truck() {
        let (mut sim, mut ctrl, truck) = sws_placement();
        let (_, hx, hz) = own_hq(&sim.world);
        let keys = ButtonInput::<KeyCode>::default();
        let click = |button: MouseButton, at: (f32, f32), sim: &mut SimResource, ctrl: &mut PlayerControlState| {
            let mut mouse = ButtonInput::<MouseButton>::default();
            let hit = Some(Vec3::new(at.0, 0.0, at.1));
            mouse.press(button);
            handle_structure_placement_drag(&mouse, &keys, hit, sim, ctrl);
            mouse.clear();
            mouse.release(button);
            handle_structure_placement_drag(&mouse, &keys, hit, sim, ctrl);
        };
        // On top of the headquarters: refused with the reason, and still armed.
        click(MouseButton::Left, (hx, hz), &mut sim, &mut ctrl);
        assert!(sim.world.sws_dispatches().is_empty() && ctrl.refusal_flash.is_some());
        assert_eq!(ctrl.mode, PlacementMode::DeploySws(BuildingKind::Barracks));
        let site = sws_open_site(&sim.world);
        click(MouseButton::Right, site, &mut sim, &mut ctrl);
        assert!(sim.world.sws_dispatches().is_empty());
        assert_eq!(ctrl.mode, PlacementMode::Normal, "a plain right click puts it away");
        ctrl.mode = PlacementMode::DeploySws(BuildingKind::Barracks);
        click(MouseButton::Left, site, &mut sim, &mut ctrl);
        let sent = &sim.world.sws_dispatches()[0];
        assert_eq!((sent.truck, sent.x, sent.z), (truck, site.0, site.1), "a left click sends it");
    }

    #[test]
    fn building_click_then_ground_right_click_sets_the_rally_point_end_to_end() {
        let mut w = world();
        let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let (hq, hx, hz) = own_hq(&w);
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(rifles);
        ctrl.selected_house = Some(4);
        // Left click on the HQ (shift held or not): the squad drops out of the selection.
        let pick = building_click_pick(&w, 0, Some((hx, hz)), None).expect("HQ under the click");
        select_building(&mut ctrl, pick);
        assert_eq!(ctrl.selected_building, Some(hq));
        assert!(ctrl.selected.is_empty() && ctrl.selected_house.is_none());
        // Right click on the ground: the rally order, not a squad move.
        let (rx, rz) = (hx + 25.0, hz - 12.0);
        let cmd = building_rally_command(&w, 0, ctrl.selected_building, !ctrl.selected.is_empty(), rx, rz)
            .expect("rally order");
        assert_eq!(building_rally_target(&cmd), Some((rx, rz)));
        w.apply_commands(0, &[cmd]);
        let b = w.buildings.iter().find(|b| b.id == hq).unwrap();
        assert_eq!(b.rally_point, Some((rx, rz)));
        // A squad still selected would have swallowed it (the old shift-click path).
        assert_eq!(building_rally_command(&w, 0, Some(hq), true, rx, rz), None);
    }

    // ---- 7. Garrisoned gun facing and dropped LMG pickup ------------------------------

    fn house(w: &mut poz2_sim::SimWorld, occupant: Option<SquadId>) {
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: 3,
            x: -60.0,
            z: 60.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            num_slots: 6,
            num_squad_slots: 2,
            half_w: 5.0,
            half_d: 4.0,
            occupants: occupant.into_iter().collect(),
            ..Default::default()
        });
    }

    #[test]
    fn right_click_or_drag_on_its_own_house_faces_a_garrisoned_hmg() {
        let mut w = world();
        let mg = squad(&mut w, 0, SquadRole::MachineGun, -60.0, 60.0);
        house(&mut w, Some(mg));
        w.squads.get_mut(&mg).unwrap().garrisoned_in = Some(3);
        let sel = set(&[mg]);
        // A plain click on the east wall faces east.
        let (hx, hz, yaw, orders) =
            garrison_face_orders(&w, 0, &sel, (-55.5, 60.0), (-55.5, 60.0)).expect("face order");
        assert_eq!((hx, hz), (-60.0, 60.0));
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{yaw}");
        assert_eq!(orders, vec![SimCommand::FaceGarrison { squad_id: mg, yaw }]);
        // A right-drag that starts on the house faces along the drag (north, +Z).
        let (_, _, yaw, _) = garrison_face_orders(&w, 0, &sel, (-60.0, 62.0), (-60.0, 70.0)).unwrap();
        assert!(yaw.abs() < 1e-4, "{yaw}");
        // The sim takes it: the gun keeps its house and its new facing.
        w.apply_commands(0, &[SimCommand::FaceGarrison { squad_id: mg, yaw }]);
        assert_eq!(w.garrison_facing_order(mg), Some(yaw));
        assert_eq!(w.squads[&mg].garrisoned_in, Some(3));
        // A click away from the house is an ordinary order (it walks out).
        assert!(garrison_face_orders(&w, 0, &sel, (0.0, 0.0), (0.0, 0.0)).is_none());
        // Mixed with riflemen, or not garrisoned: no facing order.
        let rifles = squad(&mut w, 0, SquadRole::LineInfantry, -50.0, 50.0);
        assert!(garrison_face_orders(&w, 0, &set(&[mg, rifles]), (-55.5, 60.0), (-55.5, 60.0)).is_none());
        w.squads.get_mut(&mg).unwrap().garrisoned_in = None;
        assert!(garrison_face_orders(&w, 0, &sel, (-55.5, 60.0), (-55.5, 60.0)).is_none());
    }

    #[test]
    fn right_clicking_a_dropped_lmg_picks_it_up_with_the_retail_cursor() {
        let mut w = world();
        let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 10.0, 10.0);
        let mg = squad(&mut w, 0, SquadRole::MachineGun, 14.0, 10.0);
        w.dropped_slot_items.push(poz2_sim::DroppedSlotItem {
            id: 77,
            upgrade: poz2_sim::SquadUpgrade::Mg42Lmg,
            x: 12.0,
            z: 10.0,
            ttl_ticks: 1_000,
        });
        assert!(squad_may_pick_up(&w, 0, rifles, 77));
        assert!(!squad_may_pick_up(&w, 0, mg, 77), "team weapons never pick up slot weapons");
        assert!(!squad_may_pick_up(&w, 1, rifles, 77), "only the owner orders it");
        assert!(!squad_may_pick_up(&w, 0, rifles, 78), "no such item");

        // Hovering it with the riflemen selected: the `modal_pickup_slotitem` cursor.
        let hover = recrew_hover_target(&w, 0, &set(&[rifles]), 12.6, 10.4);
        assert_eq!(hover, Some((12.0, 10.0)));
        assert_eq!(recrew_hover_target(&w, 0, &set(&[mg]), 12.6, 10.4), None);
        let cursor = crate::gui::cursor::CursorContextInput {
            has_selection: true,
            selection_has_infantry: true,
            hover_recrew: hover.is_some(),
            ..Default::default()
        };
        let kind = crate::gui::cursor::select_cursor_kind(&cursor);
        assert_eq!(kind.retail_name(), "modal_pickup_slotitem");

        // The right click: the riflemen pick it up, the HMG walks over.
        let squads: Vec<ClickSquad> = [rifles, mg]
            .iter()
            .map(|id| {
                let s = &w.squads[id];
                ClickSquad { id: s.id, role: s.role, slots_used: s.weapon_slots_used, slots_max: s.weapon_slots_max }
            })
            .collect();
        let items = [ClickItem { id: 77, x: 12.0, z: 10.0 }];
        let (x, z, cmds) = world_slot_pickup_orders(&squads, &items, 12.5, 10.0, |sq, item| {
            squad_may_pick_up(&w, 0, sq.id, item.id)
        })
        .expect("pickup order");
        assert_eq!((x, z), (12.0, 10.0));
        assert!(cmds.contains(&SimCommand::PickupSlotItem { squad_id: rifles, item_id: 77 }));
        assert!(!cmds.iter().any(|c| matches!(c, SimCommand::PickupSlotItem { squad_id, .. } if *squad_id == mg)));
        // Nobody able to carry it: the click stays a move.
        assert!(world_slot_pickup_orders(&squads[1..], &items, 12.5, 10.0, |sq, item| {
            squad_may_pick_up(&w, 0, sq.id, item.id)
        })
        .is_none());
    }
}

#[cfg(test)]
mod m55_lane_b2_input_tests {
    use super::milestone22_lane_a_input_tests::flat_world;
    use super::*;
    use poz2_sim::Faction;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn put(world: &mut poz2_sim::SimWorld, id: SquadId, x: f32, z: f32) {
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        sq.waypoints.clear();
        sq.target_pos = None;
    }

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    fn defense(id: u32, team: u8, kind: FieldDefenseKind, x: f32, z: f32, yaw: f32) -> poz2_sim::FieldDefense {
        poz2_sim::FieldDefense {
            id,
            owner: team,
            team,
            faction: Faction::Wehrmacht,
            kind,
            x,
            z,
            yaw,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: poz2_sim::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        }
    }

    /// A Soviet player 0 whose commander carries the IL-2 strafing run: its slot.
    fn il2_world() -> (poz2_sim::SimWorld, u8) {
        let mut w = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let (row, slot) = poz2_sim::protocol::RETAIL_COMMANDERS
            .iter()
            .find_map(|c| {
                (c.faction == Faction::Soviet)
                    .then(|| {
                        c.doctrine()
                            .iter()
                            .position(|r| poz2_sim::commanders::directional_air_strikes::doctrine_directional_air_strike(r).is_some())
                    })
                    .flatten()
                    .map(|slot| (c, slot as u8))
            })
            .expect("a Soviet commander with a directional air strike");
        w.set_player_retail_commanders(0, [Some(row.server_id), None, None]);
        w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: row.server_id }]);
        w.players[0].command_points = 30;
        (w, slot)
    }

    #[test]
    fn bug096_air_strike_drag_sets_target_then_heading_and_release_fires() {
        let (mut w, slot) = il2_world();
        assert!(w.ability_is_directional_air_strike(0, slot).is_some());
        // A rifle squad at the target keeps it out of the fog.
        let eyes = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, eyes, 0.0, 0.0);
        let mut ctrl = PlayerControlState::default();
        let pending = air_strike_aim_step(&w, 0, &mut ctrl, slot, true, true, false, Some((0.0, 0.0)));
        assert_eq!(pending, AirStrikeAimOutcome::Pending);
        assert_eq!(ctrl.air_strike_drag_start, Some((0.0, 0.0)));
        // Dragging east: the run flies east (heading pi/2 in the `atan2(dx, dz)` convention).
        air_strike_aim_step(&w, 0, &mut ctrl, slot, false, true, false, Some((12.0, 0.0)));
        assert_eq!(ctrl.air_strike_drag_end, Some((12.0, 0.0)));
        match air_strike_aim_step(&w, 0, &mut ctrl, slot, false, false, true, Some((12.0, 0.0))) {
            AirStrikeAimOutcome::Fire(SimCommand::CallOffMapDirectional { slot: s, x, z, heading_rad }) => {
                assert_eq!((s, x, z), (slot, 0.0, 0.0));
                assert!((heading_rad - FRAC_PI_2).abs() < 1e-4, "{heading_rad}");
            }
            other => panic!("expected a directional call, got {other:?}"),
        }
        assert_eq!(ctrl.air_strike_drag_start, None, "the drag is consumed");
        // A plain click flies in from the caster's base, as the sim's default heading.
        air_strike_aim_step(&w, 0, &mut ctrl, slot, true, true, false, Some((0.0, 0.0)));
        match air_strike_aim_step(&w, 0, &mut ctrl, slot, false, false, true, Some((0.5, 0.0))) {
            AirStrikeAimOutcome::Fire(SimCommand::CallOffMapDirectional { heading_rad, .. }) => {
                assert!((heading_rad - default_air_strike_heading(&w, 0, (0.0, 0.0))).abs() < 1e-5);
            }
            other => panic!("{other:?}"),
        }
        // Nothing is sent without a press, and a release alone does nothing.
        let mut idle = PlayerControlState::default();
        assert_eq!(air_strike_aim_step(&w, 0, &mut idle, slot, false, false, true, Some((1.0, 1.0))), AirStrikeAimOutcome::Pending);
    }

    /// A world whose player 0 has a commander with a recon sweep, and its slot.
    fn recon_world() -> (poz2_sim::SimWorld, u8) {
        let (row, slot) = poz2_sim::protocol::RETAIL_COMMANDERS
            .iter()
            .find_map(|c| {
                let slot = c.doctrine().iter().position(|r| poz2_sim::commanders::recon_flights::is_directional_recon_card(r))?;
                Some((c, slot as u8))
            })
            .expect("a commander with a recon sweep");
        let foe = if row.faction == Faction::Soviet { Faction::Wehrmacht } else { Faction::Soviet };
        let mut w = flat_world(row.faction, foe);
        w.set_player_retail_commanders(0, [Some(row.server_id), None, None]);
        w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: row.server_id }]);
        w.players[0].command_points = 30;
        (w, slot)
    }

    /// Issue #87: a recon sweep flies along its arrow, dragged or clicked tail then nose.
    #[test]
    fn a_recon_sweep_is_aimed_by_a_drag_or_by_two_clicks() {
        const DOWN: (bool, bool, bool) = (true, true, false);
        const UP: (bool, bool, bool) = (false, false, true);
        const IDLE: (bool, bool, bool) = (false, false, false);
        let (mut w, slot) = recon_world();
        assert!(w.ability_is_directional_recon(0, slot));
        let eyes = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, eyes, 0.0, 0.0);
        let fired = |o: AirStrikeAimOutcome| match o {
            AirStrikeAimOutcome::Fire(SimCommand::CallOffMapDirectional { slot: s, x, z, heading_rad }) => {
                assert_eq!((s, x, z), (slot, 0.0, 0.0), "over the tail");
                heading_rad
            }
            other => panic!("expected a directional call, got {other:?}"),
        };
        let mut ctrl = PlayerControlState::default();
        let step = |ctrl: &mut PlayerControlState, b, at| recon_aim_step(&w, 0, ctrl, slot, b, Some(at));
        // Dragged east.
        assert_eq!(step(&mut ctrl, DOWN, (0.0, 0.0)), AirStrikeAimOutcome::Pending);
        assert!((fired(step(&mut ctrl, UP, (20.0, 0.0))) - FRAC_PI_2).abs() < 1e-4);
        assert!(ctrl.air_strike_drag_start.is_none() && !ctrl.recon_tail_set, "the arrow is used up");
        // Two clicks: the first sets the tail, the nose follows the cursor to the second.
        step(&mut ctrl, DOWN, (0.0, 0.0));
        assert_eq!(step(&mut ctrl, UP, (0.0, 0.5)), AirStrikeAimOutcome::Pending);
        assert!(ctrl.recon_tail_set);
        step(&mut ctrl, IDLE, (0.0, 12.0));
        assert_eq!((ctrl.air_strike_drag_start, ctrl.air_strike_drag_end), (Some((0.0, 0.0)), Some((0.0, 12.0))));
        step(&mut ctrl, DOWN, (0.0, 30.0));
        assert!(fired(step(&mut ctrl, UP, (0.0, 30.0))).abs() < 1e-4, "due north");
        // Both on one spot: the sim's own bearing.
        for b in [DOWN, UP, DOWN] {
            step(&mut ctrl, b, (0.0, 0.0));
        }
        let own = w.recon_call_path(0, (0.0, 0.0), None).heading;
        assert!((fired(recon_aim_step(&w, 0, &mut ctrl, slot, UP, Some((0.0, 0.0)))) - own).abs() < 1e-4);
        // The previewed lane runs along the arrow, from border to border.
        let lane = crate::recon_lane(&w, 0, (0.0, 0.0), Some((20.0, 0.0)), 50.0);
        let path = w.recon_call_path(0, (0.0, 0.0), Some(FRAC_PI_2));
        let (a, b) = lane.start_end();
        assert!((a.x - path.edge_in.0).abs() < 0.1 && (b.x - path.edge_out.0).abs() < 0.1 && b.x > a.x, "{a} {b}");
    }

    /// And so is a squad's: `end` is the nose.
    #[test]
    fn a_squads_recon_sweep_sends_the_nose_of_its_arrow() {
        let mut w = flat_world(Faction::UsForces, Faction::Wehrmacht);
        let own = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let stem = "major_quick_recon_run";
        let mut ctrl = PlayerControlState { selected: vec![own].into_iter().collect(), ..Default::default() };
        arm_kit_ability(&mut ctrl, own, stem.into(), poz2_sim::AbilityTargetMode::GroundPoint, 0.0, 50.0);
        let click = |ctrl: &mut PlayerControlState, at| {
            kit_aim_step(&w, 0, ctrl, true, true, false, false, Some(at));
            kit_aim_step(&w, 0, ctrl, false, false, true, false, Some(at))
        };
        assert_eq!(click(&mut ctrl, (0.0, 30.0)), KitAimOutcome::Pending, "the tail");
        assert_eq!(
            click(&mut ctrl, (25.0, 30.0)),
            KitAimOutcome::Fire(kit_line_command(own, stem, (0.0, 30.0), (25.0, 30.0)))
        );
        assert!(ctrl.arm_kit_ability.is_none() && !ctrl.recon_tail_set);
    }

    #[test]
    fn bug096_drag_heading_needs_a_real_drag_and_defaults_match_the_sim() {
        assert_eq!(air_strike_drag_heading((0.0, 0.0), None), None);
        assert_eq!(air_strike_drag_heading((0.0, 0.0), Some((1.0, 1.0))), None, "under 2 m: a click");
        let north = air_strike_drag_heading((0.0, 0.0), Some((0.0, 10.0))).unwrap();
        assert!(north.abs() < 1e-6);
        let west = air_strike_drag_heading((5.0, 5.0), Some((-5.0, 5.0))).unwrap();
        assert!((west + FRAC_PI_2).abs() < 1e-5);
        let w = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let t = (hx + 30.0, hz + 40.0);
        let want = 30.0f32.atan2(40.0);
        assert!((default_air_strike_heading(&w, 0, t) - want).abs() < 1e-5);
        assert!((air_strike_heading(&w, 0, t, None) - want).abs() < 1e-5);
        assert!((air_strike_heading(&w, 0, t, Some((t.0, t.1 - 9.0))) - PI).abs() < 1e-5);
        // The drag is cleared with the rest of the placement preview.
        let mut ctrl = PlayerControlState {
            air_strike_drag_start: Some((1.0, 1.0)),
            air_strike_drag_end: Some((2.0, 2.0)),
            ..Default::default()
        };
        clear_placement_preview(&mut ctrl);
        assert_eq!((ctrl.air_strike_drag_start, ctrl.air_strike_drag_end), (None, None));
    }

    #[test]
    fn bug106_attack_move_on_a_sandbag_wall_orders_the_attack_with_the_red_cursor() {
        let mut w = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut w, inf, 0.0, 0.0);
        // A neutral-style sandbag wall 12 m north running east-west (yaw 0 runs along x).
        w.field_defenses.push(defense(901, 1, FieldDefenseKind::Sandbags, 0.0, 12.0, 0.0));
        let half = w.sandbag_half_len(901);
        assert!(half > 1.0);
        let (ax, az) = poz2_sim::defense_axis(0.0);
        // Anywhere along the wall line picks it; a click off the wall does not.
        let along = (ax * half * 0.8, 12.0 + az * half * 0.8);
        assert_eq!(attackable_field_defense_at(&w, 0, along.0, along.1).map(|d| d.0), Some(901));
        assert_eq!(attackable_field_defense_at(&w, 0, 0.0, 12.0 + 6.0), None);
        let (px, pz, cmd) = attack_field_defense_order(&w, 0, &set(&[inf]), 0.3, 12.2).expect("attack order");
        assert_eq!((px, pz), (0.0, 12.0));
        assert_eq!(cmd, SimCommand::AttackFieldDefense { squad_ids: vec![inf], defense_id: 901 });
        assert!(attack_field_defense_hover(&w, 0, &set(&[inf]), 0.3, 12.2));
        // No armed selection, a retreating squad or an enemy's squad: no order, no red cursor.
        assert!(!attack_field_defense_hover(&w, 0, &set(&[]), 0.3, 12.2));
        w.squads.get_mut(&inf).unwrap().retreating = true;
        assert!(attack_field_defense_order(&w, 0, &set(&[inf]), 0.3, 12.2).is_none());
        w.squads.get_mut(&inf).unwrap().retreating = false;
        // A wall in the fog cannot be targeted.
        w.field_defenses.push(defense(902, 1, FieldDefenseKind::Sandbags, 0.0, 110.0, 0.0));
        assert!(!w.is_point_revealed_to_team(0, 0.0, 110.0));
        assert_eq!(attackable_field_defense_at(&w, 0, 0.0, 110.0), None);
        // A plain right click on the wall is a vault or cover move, never an attack.
        if let Some((_, cmds)) = vault_order_for_click(&w, 0, &set(&[inf]), 0.3, 12.2) {
            assert!(cmds.iter().all(|c| !matches!(c, SimCommand::AttackFieldDefense { .. })));
        }
    }

    #[test]
    fn bug108_barrage_and_rifle_grenade_aims_carry_their_dead_zone() {
        let mut w = flat_world(Faction::Soviet, Faction::Wehrmacht);
        let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
        put(&mut w, mortar, -40.0, 0.0);
        let mut ctrl = PlayerControlState { mode: PlacementMode::AttackGround, ..Default::default() };
        ctrl.selected.insert(mortar);
        let bounds = barrage_aim_bounds(&w, 0, &ctrl);
        assert_eq!(bounds.len(), 1);
        let b = bounds[0];
        assert_eq!((b.squad_id, b.from), (mortar, (-40.0, 0.0)));
        assert_eq!(Some((b.min, b.max)), w.unit_barrage_range_bounds(mortar, None));
        assert!(b.min > 0.0 && b.max > b.min);
        assert!(b.inside_min(-40.0 + b.min * 0.5, 0.0));
        assert!(!b.inside_min(-40.0 + b.min + 1.0, 0.0));
        assert!(cursor_inside_min_range(&w, 0, &ctrl, -40.0 + b.min * 0.5, 0.0));
        assert!(!cursor_inside_min_range(&w, 0, &ctrl, -40.0 + b.min + 1.0, 0.0));
        // Not aiming: no rings and nothing refused.
        ctrl.mode = PlacementMode::Normal;
        assert!(barrage_aim_bounds(&w, 0, &ctrl).is_empty());
        assert!(!cursor_inside_min_range(&w, 0, &ctrl, -39.0, 0.0));
        // Creeping barrage: only rocket launchers, and the drag start is what counts.
        let kat = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
        put(&mut w, kat, -60.0, 30.0);
        ctrl.mode = PlacementMode::CreepingBarrage;
        ctrl.selected.insert(kat);
        let bounds = barrage_aim_bounds(&w, 0, &ctrl);
        assert_eq!(bounds.iter().map(|b| b.squad_id).collect::<Vec<_>>(), vec![kat]);
        let kmin = bounds[0].min;
        assert!(kmin > 0.0);
        ctrl.creeping_drag_start = Some((-60.0 + kmin * 0.5, 30.0));
        assert!(cursor_inside_min_range(&w, 0, &ctrl, 100.0, 30.0), "the start sits in the dead zone");
        ctrl.creeping_drag_start = None;

        // Rifle grenades: the Grenadiers' Kar 98k grenade keeps 15 m, out to 30 m.
        let mut wg = flat_world(Faction::Wehrmacht, Faction::Soviet);
        let gren = wg.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut wg, gren, 0.0, 0.0);
        assert_eq!(rifle_grenade_min_range_for(&wg, 0, &wg.squads[&gren]), poz2_sim::RIFLE_GRENADE_MIN_RANGE);
        let mut gctrl = PlayerControlState { mode: PlacementMode::Grenade, ..Default::default() };
        gctrl.selected.insert(gren);
        let gb = barrage_aim_bounds(&wg, 0, &gctrl);
        assert_eq!(gb.len(), 1);
        assert_eq!((gb[0].min, gb[0].max), (poz2_sim::RIFLE_GRENADE_MIN_RANGE, poz2_sim::RIFLE_GRENADE_RANGE));
        assert!(cursor_inside_min_range(&wg, 0, &gctrl, 8.0, 0.0));
        assert!(!cursor_inside_min_range(&wg, 0, &gctrl, 18.0, 0.0));
        // A hand grenade (Soviet conscripts) has no minimum.
        let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert_eq!(rifle_grenade_min_range_for(&w, 0, &w.squads[&con]), 0.0);
    }

    #[test]
    fn bug108_kit_rifle_grenades_refuse_point_blank_like_the_sim() {
        let mut wg = flat_world(Faction::Wehrmacht, Faction::Soviet);
        let gren = wg.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut wg, gren, 0.0, 0.0);
        let stem = wg
            .squad_kit(&wg.squads[&gren])
            .and_then(|k| k.abilities.iter().find(|a| poz2_sim::combat::minimum_range::rifle_grenade_min_range(&a.stem).is_some()))
            .map(|a| a.stem.clone());
        let Some(stem) = stem else {
            // No retail kit offline: the legacy grenade path above covers the dead zone.
            return;
        };
        let min = poz2_sim::combat::minimum_range::rifle_grenade_min_range(&stem).unwrap();
        assert!(kit_aim_inside_min_range(&wg, gren, &stem, (min * 0.5, 0.0)));
        assert!(!kit_aim_inside_min_range(&wg, gren, &stem, (min + 1.0, 0.0)));
    }
}

#[cfg(test)]
mod m56_lane_c_input_tests {
    //! Milestone 56 Lane C: right-click and aim orders from JD's M56 playtest.
    use super::*;
    use poz2_sim::{DroppedSlotItem, Faction, SquadUpgrade};

    fn world(f0: Faction) -> poz2_sim::SimWorld {
        let mut w = super::milestone22_lane_a_input_tests::flat_world(f0, Faction::Wehrmacht);
        w.squads.clear();
        for p in &mut w.players {
            p.resources.munitions = 2000.0;
            p.resources.manpower = 5000.0;
            p.resources.fuel = 2000.0;
            p.popcap_max = 500;
        }
        w
    }

    fn put(w: &mut poz2_sim::SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
        super::m44_lane_b_input_tests::squad_at(w, pid, role, x, z)
    }

    fn damage(w: &mut poz2_sim::SimWorld, id: SquadId) {
        let s = w.squads.get_mut(&id).unwrap();
        let hp = s.hp_per_model * 0.5;
        s.model_hps.fill(hp);
        s.current_model_hp = hp;
    }

    fn set(ids: &[SquadId]) -> HashSet<SquadId> {
        ids.iter().copied().collect()
    }

    /// BUG-109: the spotter's coordinated-fire click fires the 25-pounders anywhere inside
    /// a spotter's marker reach, fog or not, and refuses ground no spotter reaches.
    #[test]
    fn bug109_he_click_needs_a_spotter_in_reach_not_vision() {
        let mut w = world(Faction::British);
        let officer = put(&mut w, 0, SquadRole::LineInfantry, -60.0, 0.0);
        w.squads.get_mut(&officer).unwrap().retail_squad = "air_support_officer_squad_mp".into();
        assert_eq!(british_he_click(&w, 0, -40.0, 0.0), None, "no guns answer yet");
        w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade: poz2_sim::TechUpgrade::BritishPlatoonPost }]);
        for _ in 0..(20 * poz2_sim::SIM_TICK_HZ) {
            w.step();
        }
        assert!(poz2_sim::indirect::base_artillery::british_post_standing(&w, 0, poz2_sim::BaseModuleKind::BritishPlatoonPost));
        let s = &w.squads[&officer];
        let (ox, oz) = (s.x, s.z);
        // 35 m out: inside the officer's 40 m, and nobody has looked there.
        assert_eq!(
            british_he_click(&w, 0, ox + 35.0, oz),
            Some(SimCommand::FireBaseArtillery { mode: poz2_sim::BaseArtilleryMode::HighExplosive, x: ox + 35.0, z: oz })
        );
        assert_eq!(british_he_click(&w, 0, ox + 60.0, oz), None, "beyond every spotter's reach");
        // The kit's "Coordinated Fire" aim (Infantry Section with pyrotechnics, 30 m) takes
        // the same path: it stays armed out of reach and fires the 25-pounders in reach.
        let section = put(&mut w, 0, SquadRole::LineInfantry, ox, oz + 80.0);
        w.squads.get_mut(&section).unwrap().installed_upgrades.push("tommy_pyrotechnics_supplies".into());
        let mut ctrl = PlayerControlState::default();
        ctrl.arm_kit_ability = Some((
            section,
            "qf_25lb_coordinated_fire_order_officer_mp".into(),
            poz2_sim::AbilityTargetMode::GroundPoint,
            30.0,
            0.0,
        ));
        let far = Some((ox + 200.0, oz + 80.0));
        assert_eq!(kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, far), KitAimOutcome::Miss);
        assert!(ctrl.arm_kit_ability.is_some(), "still armed");
        let near = Some((ox + 25.0, oz + 80.0));
        assert_eq!(
            kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, near),
            KitAimOutcome::Fire(SimCommand::FireBaseArtillery {
                mode: poz2_sim::BaseArtilleryMode::HighExplosive,
                x: ox + 25.0,
                z: oz + 80.0
            })
        );
        assert!(ctrl.arm_kit_ability.is_none(), "disarmed after firing");
    }

    /// BUG-119: right-clicking a dropped slot weapon picks it up: the item is the sim's
    /// `dropped_weapon_at` (an expired drop is gone), carriers get `PickupSlotItem` and
    /// the rest walk over; the pickup cursor names the same item.
    #[test]
    fn bug119_right_click_picks_up_the_dropped_slot_weapon() {
        let mut w = world(Faction::UsForces);
        let rifles = put(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let jeep = put(&mut w, 0, SquadRole::ScoutVehicle, 4.0, 0.0);
        w.dropped_slot_items.push(DroppedSlotItem { id: 31, upgrade: SquadUpgrade::Bar, x: 10.0, z: 0.0, ttl_ticks: 200 });
        w.dropped_slot_items.push(DroppedSlotItem { id: 32, upgrade: SquadUpgrade::Bar, x: 9.0, z: 0.0, ttl_ticks: 0 });
        assert_eq!(w.dropped_weapon_at(9.2, 0.0, SLOT_PICKUP_CLICK_RADIUS_M), Some(31), "the expired drop is gone");
        let (ix, iz, cmds) = slot_pickup_click(&w, 0, &[rifles, jeep], 9.2, 0.0).expect("a pickup");
        assert_eq!((ix, iz), (10.0, 0.0));
        assert_eq!(cmds[0], SimCommand::PickupSlotItem { squad_id: rifles, item_id: 31 });
        assert!(matches!(cmds[1], SimCommand::Move { squad_id, .. } if squad_id == jeep), "{cmds:?}");
        assert_eq!(slot_item_hover_target(&w, 0, &set(&[rifles]), 9.2, 0.0), Some((10.0, 0.0)));
        // A vehicle alone cannot carry it: no pickup, no pickup cursor.
        assert!(slot_pickup_click(&w, 0, &[jeep], 9.2, 0.0).is_none());
        assert!(slot_item_hover_target(&w, 0, &set(&[jeep]), 9.2, 0.0).is_none());
        assert!(slot_pickup_click(&w, 0, &[rifles], 30.0, 0.0).is_none(), "nothing there");
        // The sim takes the order: the item is picked up.
        w.apply_commands(0, &cmds[..1]);
        for _ in 0..(10 * poz2_sim::SIM_TICK_HZ) {
            w.step();
        }
        assert!(w.dropped_slot_items.iter().all(|d| d.id != 31), "picked up");
        // Beside a team-weapon drop the nearer target wins.
        assert!(slot_pickup_beats_recrew((0.0, 0.0), (1.0, 0.0), Some((3.0, 0.0))));
        assert!(!slot_pickup_beats_recrew((0.0, 0.0), (3.0, 0.0), Some((1.0, 0.0))));
        assert!(slot_pickup_beats_recrew((0.0, 0.0), (3.0, 0.0), None));
    }

    /// BUG-120: right-click repair. A damaged friendly vehicle with any repairer selected
    /// gets the sim's repair orders and the wrench cursor; non-repairers walk over; a
    /// full-health transport is boarded, not repaired.
    #[test]
    fn bug120_right_click_repairs_damaged_vehicles_and_still_boards_whole_ones() {
        let mut w = world(Faction::Soviet);
        let eng = put(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
        let rifles = put(&mut w, 0, SquadRole::LineInfantry, 3.0, 0.0);
        let ht = put(&mut w, 0, SquadRole::Halftrack, 15.0, 0.0);
        let sel = sorted_selection(&set(&[eng, rifles]));
        // Whole: no repair, no wrench; the click boards.
        assert!(!w.engineer_right_click_repair_target(&sel, ht));
        assert_eq!(repair_vehicle_hover_target(&w, &set(&[eng, rifles]), 15.0, 0.0), None);
        let sim = SimResource {
            world: w.clone(),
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
        };
        let team = w.squads[&eng].team;
        assert!(board_order_for_click(&sel, &board_click_view(&sim), 15.0, 0.0, team).is_some(), "boards");

        damage(&mut w, ht);
        assert!(w.engineer_right_click_repair_target(&sel, ht));
        assert_eq!(repair_vehicle_hover_target(&w, &set(&[eng, rifles]), 15.5, 0.5), Some(ht), "wrench");
        assert_eq!(repair_vehicle_hover_target(&w, &set(&[rifles]), 15.0, 0.0), None, "no repairer");
        let repairs = w.engineer_right_click_repair_commands(&sel, ht);
        assert_eq!(repairs, vec![SimCommand::RepairVehicle { squad_id: eng, target_squad_id: ht }]);
        assert_eq!(right_click_repair_movers(&sel, &repairs, ht), vec![rifles], "the rest walk over");
        let mut with_target = sel.clone();
        with_target.push(ht);
        assert_eq!(right_click_repair_movers(&with_target, &repairs, ht), vec![rifles], "the vehicle stays");
        // An enemy's damaged vehicle is no repair target.
        let enemy = put(&mut w, 1, SquadRole::Halftrack, 40.0, 0.0);
        damage(&mut w, enemy);
        assert_eq!(repair_vehicle_hover_target(&w, &set(&[eng]), 40.0, 0.0), None);
        // The sim repairs on those orders. The enemy halftrack goes first: its MG reaches
        // the hull under repair from 25 m, and whether the hull stood above its starting
        // hitpoints at second 15 hung on where a burst fell (M64c, BUG-220).
        w.squads.remove(&enemy);
        let hp0 = w.squads[&ht].total_hp();
        w.apply_commands(0, &repairs);
        for _ in 0..(15 * poz2_sim::SIM_TICK_HZ) {
            w.step();
        }
        assert!(w.squads[&ht].total_hp() > hp0, "repaired");
    }
}

#[cfg(test)]
mod m57_lane_d_enemy_inspect_tests {
    use super::m44_lane_b_input_tests::{squad_at, world};
    use super::*;

    pub(super) fn sim_of(world: poz2_sim::SimWorld) -> SimResource {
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

    /// A friendly rifle squad in sight of an enemy one 10 m away, and a second enemy far
    /// off in the fog.
    fn field() -> (poz2_sim::SimWorld, SquadId, SquadId, SquadId) {
        let mut w = world();
        w.squads.clear();
        let own = squad_at(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let seen = squad_at(&mut w, 1, SquadRole::LineInfantry, 10.0, 0.0);
        let fogged = squad_at(&mut w, 1, SquadRole::LineInfantry, 0.0, 115.0);
        (w, own, seen, fogged)
    }

    /// A box takes the player's own squads; with none of them in it, the enemy or teammate's
    /// squad in sight nearest its middle opens its card. Fogged enemies are never named.
    #[test]
    fn a_box_without_own_squads_inspects_the_nearest_squad_in_sight() {
        let mut w = crate::m20_replay_tests::flat_world(13);
        w.squads.clear();
        let mut put = |owner: u8, x: f32, z: f32| {
            let id = w.spawn_squad(owner, SquadRole::LineInfantry).expect("a squad");
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (x, z);
            id
        };
        let own = put(0, 0.0, 0.0);
        let near = put(1, 15.0, 0.0);
        let other = put(1, 24.0, 0.0);
        let fogged = put(1, 100.0, 90.0);
        for _ in 0..4 {
            w.step();
        }
        for (id, x, z) in [(own, 0.0, 0.0), (near, 15.0, 0.0), (other, 24.0, 0.0), (fogged, 100.0, 90.0)] {
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (x, z);
        }
        assert!(enemy_squad_inspectable(&w, 0, near) && enemy_squad_inspectable(&w, 0, other));
        assert!(!enemy_squad_inspectable(&w, 0, fogged));
        let sim = crate::m21_render_clarity_tests::sim_with(w, crate::FogPov::Team0Blue);
        // The world seen from straight above, a metre to the pixel.
        let pick = |x0: f32, z0: f32, x1: f32, z1: f32| {
            box_pick(&sim, 0, Rect::new(x0, z0, x1, z1), |at| Some(Vec2::new(at.x, at.z)))
        };
        assert_eq!(pick(-8.0, -9.0, 30.0, 9.0), BoxPick::Own(vec![own]), "own squads first, whoever stands nearer");
        assert_eq!(pick(10.0, -9.0, 32.0, 9.0), BoxPick::Inspect(EnemyInspectTarget::Squad(other)), "nearest the middle");
        assert_eq!(pick(9.0, -9.0, 27.0, 9.0), BoxPick::Inspect(EnemyInspectTarget::Squad(near)));
        assert_eq!(pick(90.0, 80.0, 110.0, 100.0), BoxPick::Nothing, "in the fog");
        assert_eq!(pick(-60.0, 40.0, -30.0, 60.0), BoxPick::Nothing, "an empty box");
    }

    #[test]
    fn bug143_left_click_on_a_visible_enemy_inspects_it_read_only() {
        let (w, own, seen, _) = field();
        assert!(enemy_squad_inspectable(&w, 0, seen));
        let sim = sim_of(w);
        let target = enemy_inspect_pick(&sim, 0, Some((10.0, 0.0)), None);
        assert_eq!(target, Some(EnemyInspectTarget::Squad(seen)));
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(own);
        ctrl.selected_building = Some(7);
        begin_enemy_inspection(&mut ctrl, target.unwrap());
        assert_eq!(ctrl.inspected_enemy, Some(seen));
        assert!(enemy_inspection_active(&ctrl));
        assert!(ctrl.selected.is_empty(), "the friendly selection drops out");
        assert_eq!(ctrl.selected_building, None);
        assert!(!ctrl.selected.contains(&seen), "an enemy never joins the friendly selection");
        // Our own squad is never inspected as an enemy.
        assert_eq!(enemy_inspect_pick(&sim, 0, Some((0.0, 0.0)), None), None);
    }

    #[test]
    fn bug143_left_click_on_a_fogged_enemy_does_nothing() {
        let (w, _, _, fogged) = field();
        assert!(!w.is_squad_visible_to_team(fogged, 0), "under fog of war");
        assert!(!enemy_squad_inspectable(&w, 0, fogged));
        let sim = sim_of(w);
        assert_eq!(enemy_inspect_pick(&sim, 0, Some((0.0, 115.0)), None), None);
    }

    #[test]
    fn a_right_click_finds_no_enemy_in_the_fog() {
        let (mut w, _, seen, fogged) = field();
        let tank = squad_at(&mut w, 1, SquadRole::LightTank, 0.0, 118.0);
        let hull = squad_at(&mut w, 1, SquadRole::LightTank, 30.0, 118.0);
        w.squads.get_mut(&hull).unwrap().abandoned_vehicle = true;
        for id in [fogged, tank, hull] {
            assert!(!w.is_squad_visible_to_team(id, 0), "under fog of war");
        }
        let selected: HashSet<SquadId> = w.squads.values().filter(|s| s.team == 0).map(|s| s.id).collect();
        assert_eq!(enemy_vehicle_at(&w, 0, 0.0, 118.0), None);
        assert!(attack_abandoned_vehicle_order(&w, 0, &selected, 30.0, 118.0).is_none());
        let mut sim = sim_of(w);
        let hit = |sim: &SimResource, x: f32, z: f32| {
            let down = Some((Vec3::new(x, 60.0, z), Vec3::NEG_Y));
            let by_ray = enemy_squad_under_click(sim, 0, None, down).map(|h| h.0);
            assert_eq!(enemy_squad_under_click(sim, 0, Some((x, z)), None).map(|h| h.0), by_ray);
            by_ray
        };
        assert_eq!(hit(&sim, 0.0, 115.0), None, "a squad in the fog");
        assert_eq!(hit(&sim, 0.0, 118.0), None, "a tank in the fog");
        assert_eq!(hit(&sim, 10.0, 0.0), Some(seen), "one in sight is still attacked");

        // Driven into sight, the same tank and hull are targets.
        for (id, x) in [(tank, 6.0), (hull, -8.0)] {
            let s = sim.world.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (x, 8.0);
        }
        assert_eq!(hit(&sim, 6.0, 8.0), Some(tank));
        assert_eq!(enemy_vehicle_at(&sim.world, 0, 6.0, 8.0), Some(tank));
        assert!(attack_abandoned_vehicle_order(&sim.world, 0, &selected, -8.0, 8.0).is_some());
    }

    #[test]
    fn bug143_right_click_while_inspecting_sends_no_orders() {
        let (w, own, seen, _) = field();
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(own);
        assert!(rmb_orders_allowed(&ctrl), "a friendly selection takes orders");
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Squad(seen));
        assert!(!rmb_orders_allowed(&ctrl));
        // Every right-click order path reads the (now empty) friendly selection.
        let mut cmds: Vec<SimCommand> = Vec::new();
        cmds.extend(attack_demo_charge_commands(&w, 0, &ctrl.selected, 10.0, 0.0));
        cmds.extend(building_rally_command(&w, 0, ctrl.selected_building, !ctrl.selected.is_empty(), 10.0, 0.0));
        if let Some((_, _, _, orders)) =
            garrison_face_orders(&w, 0, &ctrl.selected, (10.0, 0.0), (12.0, 0.0))
        {
            cmds.extend(orders);
        }
        assert!(cmds.is_empty(), "{cmds:?}");
    }

    #[test]
    fn bug143_inspection_clears_on_death_fog_or_a_friendly_click() {
        let (mut w, own, seen, _) = field();
        let mut ctrl = PlayerControlState::default();
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Squad(seen));
        prune_enemy_inspection(&w, 0, &mut ctrl);
        assert_eq!(ctrl.inspected_enemy, Some(seen), "still in sight");
        // Slips into the fog.
        let sq = w.squads.get_mut(&seen).unwrap();
        sq.z = 115.0;
        sq.x = 0.0;
        prune_enemy_inspection(&w, 0, &mut ctrl);
        assert_eq!(ctrl.inspected_enemy, None, "lost in the fog");
        // Dies.
        let sq = w.squads.get_mut(&seen).unwrap();
        sq.x = 10.0;
        sq.z = 0.0;
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Squad(seen));
        w.squads.get_mut(&seen).unwrap().models = 0;
        prune_enemy_inspection(&w, 0, &mut ctrl);
        assert!(!enemy_inspection_active(&ctrl), "dead");
        // A friendly click ends it.
        w.squads.get_mut(&seen).unwrap().models = 4;
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Squad(seen));
        ctrl.selected.insert(own);
        prune_enemy_inspection(&w, 0, &mut ctrl);
        assert!(!enemy_inspection_active(&ctrl), "a friendly selection");
        // So does an empty-ground click.
        ctrl.selected.clear();
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Squad(seen));
        clear_enemy_inspection(&mut ctrl);
        assert!(!enemy_inspection_active(&ctrl));
    }

    #[test]
    fn bug143_visible_enemy_buildings_are_inspectable_fogged_ones_are_not() {
        let (mut w, _, _, _) = field();
        let Some(enemy_hq) = w.buildings.iter().find(|b| b.owner == 1 && b.hp > 0.0).map(|b| (b.id, b.x, b.z)) else {
            return;
        };
        let (bid, bx, bz) = enemy_hq;
        assert!(!enemy_building_inspectable(&w, 0, bid), "the enemy base sits in the fog");
        let scout = squad_at(&mut w, 0, SquadRole::LineInfantry, bx - 12.0, bz);
        w.step();
        assert!(enemy_building_inspectable(&w, 0, bid), "a friendly squad in sight");
        // Back in the fog it can still be asked about, as it was last seen.
        let mut left = w.clone();
        let s = left.squads.get_mut(&scout).unwrap();
        (s.x, s.z) = (-bx, -bz);
        left.step();
        assert!(!left.is_point_visible_to_team(0, bx, bz));
        left.buildings.iter_mut().find(|b| b.id == bid).unwrap().hp *= 0.5;
        assert!(enemy_building_inspectable(&left, 0, bid));
        let ctrl = PlayerControlState { inspected_enemy_building: Some(bid), ..default() };
        let card = crate::gui::inspected_enemy_building_card(&left, 0, &ctrl).expect("its card");
        assert!(card.desc.contains("last seen") && card.hp_ratio > 0.99, "{} {}", card.desc, card.hp_ratio);
        let sim = sim_of(w);
        assert_eq!(
            enemy_inspect_pick(&sim, 0, Some((bx, bz)), None),
            Some(EnemyInspectTarget::Building(bid))
        );
        let mut ctrl = PlayerControlState::default();
        begin_enemy_inspection(&mut ctrl, EnemyInspectTarget::Building(bid));
        assert_eq!((ctrl.inspected_enemy, ctrl.inspected_enemy_building), (None, Some(bid)));
        assert!(!rmb_orders_allowed(&ctrl));
    }
}

/// Milestone 58 Wave 2, render follow-up R4 (BUG-148): boarding the retail holds.
#[cfg(test)]
mod m58_followup_input_tests {
    use super::*;
    use poz2_sim::SquadRole;

    fn foot(id: SquadId, models: u32) -> BoardClickSquad {
        BoardClickSquad {
            id,
            team: 0,
            x: 2.0,
            z: 0.0,
            can_board: true,
            role: SquadRole::LineInfantry,
            models,
            team_weapon_free: false,
            transport_capable: false,
            occupant: None,
            extra_riders: 0,
            squad_slots: 0,
            models_aboard: 0,
            hold: None,
            is_m5: false,
        }
    }

    fn crew(id: SquadId, role: SquadRole, models: u32) -> BoardClickSquad {
        BoardClickSquad {
            can_board: false,
            role,
            team_weapon_free: true,
            ..foot(id, models)
        }
    }

    fn transport(id: SquadId, stem: &str) -> BoardClickSquad {
        let hold = poz2_sim::squads::retail_roster_tables::retail_hold(stem).unwrap_or_else(|| panic!("no hold {stem}"));
        BoardClickSquad {
            id,
            x: 0.0,
            can_board: false,
            role: SquadRole::ScoutVehicle,
            models: 2,
            transport_capable: true,
            squad_slots: usize::from(hold.squad_slots),
            hold: Some(hold),
            ..foot(id, 2)
        }
    }

    fn boarders(order: Option<BoardOrder>) -> Vec<SquadId> {
        order
            .map(|o| {
                o.cmds
                    .iter()
                    .filter_map(|c| match c {
                        SimCommand::BoardTransport { squad_id, .. } => Some(*squad_id),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn m58_r4_a_251_seats_two_squads() {
        let view = vec![transport(1, "sdkfz_251_halftrack_squad_mp"), foot(2, 4), foot(3, 4), foot(4, 4)];
        assert_eq!(boarders(board_order_for_click(&[2, 3, 4], &view, 0.0, 0.0, 0)), vec![2, 3]);

        // One squad already aboard: one seat left.
        let mut view = view;
        view[0].occupant = Some(9);
        view[0].models_aboard = 4;
        assert_eq!(boarders(board_order_for_click(&[2, 3], &view, 0.0, 0.0, 0)), vec![2]);

        // Full: the click is no board order.
        view[0].extra_riders = 1;
        assert!(board_order_for_click(&[2], &view, 0.0, 0.0, 0).is_none());
    }

    #[test]
    fn m58_r4_one_seat_holds_and_soldier_slots_cap_the_boarders() {
        let view = vec![transport(1, "universal_carrier_squad_mp"), foot(2, 4), foot(3, 4)];
        assert_eq!(boarders(board_order_for_click(&[2, 3], &view, 0.0, 0.0, 0)), vec![2]);

        // An Opel Blitz with ten soldiers aboard has room for two more men, not a squad of four.
        let mut blitz = transport(1, "opel_blitz_squad_mp");
        blitz.occupant = Some(9);
        blitz.models_aboard = 10;
        let view = vec![blitz, foot(2, 4), foot(3, 2)];
        assert_eq!(boarders(board_order_for_click(&[2, 3], &view, 0.0, 0.0, 0)), vec![3]);
    }

    #[test]
    fn m58_r4_team_weapons_ride_only_in_holds_that_take_them() {
        let mg = crew(2, SquadRole::MachineGun, 3);
        let mortar = crew(3, SquadRole::Mortar, 3);

        let view = vec![transport(1, "sdkfz_251_halftrack_squad_mp"), mg, mortar];
        assert_eq!(boarders(board_order_for_click(&[2, 3], &view, 0.0, 0.0, 0)), vec![2, 3]);

        let view = vec![transport(1, "sdkfz_251_halftrack_squad_mp_2"), crew(2, SquadRole::MachineGun, 3), crew(3, SquadRole::Mortar, 3)];
        assert_eq!(boarders(board_order_for_click(&[2, 3], &view, 0.0, 0.0, 0)), vec![2], "this 251 takes no mortar");

        let view = vec![transport(1, "m3a1_scout_car_squad_mp"), crew(2, SquadRole::MachineGun, 3)];
        assert!(board_order_for_click(&[2], &view, 0.0, 0.0, 0).is_none(), "the M3A1 takes no team weapon");

        // A team weapon on the retreat, or a hold with no row, stays on foot.
        let mut fleeing = crew(2, SquadRole::MachineGun, 3);
        fleeing.team_weapon_free = false;
        let view = vec![transport(1, "sdkfz_251_halftrack_squad_mp"), fleeing];
        assert!(board_order_for_click(&[2], &view, 0.0, 0.0, 0).is_none());
        let mut unlisted = transport(1, "sdkfz_251_halftrack_squad_mp");
        unlisted.hold = None;
        let view = vec![unlisted, crew(2, SquadRole::MachineGun, 3)];
        assert!(board_order_for_click(&[2], &view, 0.0, 0.0, 0).is_none());
        // ... unless it is an M5 half-track.
        let mut m5 = transport(1, "sdkfz_251_halftrack_squad_mp");
        m5.hold = None;
        m5.is_m5 = true;
        let view = vec![m5, crew(2, SquadRole::MachineGun, 3)];
        assert_eq!(boarders(board_order_for_click(&[2], &view, 0.0, 0.0, 0)), vec![2]);
    }

    #[test]
    fn m58_r4_vehicles_without_a_hold_take_nobody() {
        let mut car = transport(1, "sdkfz_251_halftrack_squad_mp");
        car.transport_capable = false;
        let view = vec![car, foot(2, 4)];
        assert!(board_order_for_click(&[2], &view, 0.0, 0.0, 0).is_none());
    }

    #[test]
    fn m58_r4_hover_over_a_transport_with_room_shows_the_load_cursor() {
        let mut world = poz2_sim::SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let m3 = world.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
        let con = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        for (id, x) in [(m3, 0.0), (con, 12.0)] {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = x;
            sq.z = 0.0;
        }
        assert!(world.squads[&m3].is_transport_capable());
        let sel: std::collections::HashSet<SquadId> = [con].into_iter().collect();
        assert!(transport_board_hover(&world, 0, &sel, 0.5, 0.0));
        assert!(!transport_board_hover(&world, 0, &sel, 20.0, 0.0), "too far from the hull");
        assert!(!transport_board_hover(&world, 0, &Default::default(), 0.5, 0.0), "nothing selected");

        let input = crate::gui::cursor::CursorContextInput {
            has_selection: true,
            hover_board_transport: true,
            ..Default::default()
        };
        assert_eq!(crate::gui::cursor::select_cursor_kind(&input), crate::gui::cursor::CursorKind::Garrison);
    }
}

/// Milestone 60 Lane C: off-map orders refused (BUG-166) and capture chaining that takes
/// flag clicks and small mouse wobble (BUG-177).
#[cfg(test)]
mod m60_lane_c_input_tests {
    use super::*;
    use poz2_sim::Faction;

    /// BUG-166: a click past the playable edge orders nothing; one on the map is kept
    /// (pulled the usual margin inside the edge).
    #[test]
    fn bug166_off_map_clicks_order_nothing() {
        let w = super::milestone22_lane_a_input_tests::flat_world(Faction::Soviet, Faction::Wehrmacht);
        let half = w.playable_width * 0.5;
        assert_eq!(order_target_on_map(&w, half + 3.0, 0.0), None);
        assert_eq!(order_target_on_map(&w, 0.0, -(half + 0.5)), None);
        assert_eq!(order_target_on_map(&w, half + 40.0, half + 40.0), None);
        assert_eq!(order_target_on_map(&w, f32::NAN, 0.0), None);
        assert_eq!(order_target_on_map(&w, 10.0, -20.0), Some((10.0, -20.0)));
        let (x, _) = order_target_on_map(&w, half - 0.1, 0.0).expect("on the map");
        assert!(x < half && x > half - MAP_EDGE_ORDER_MARGIN_M - 0.5);
        assert!(inside_playable(&w, x, 0.0));
    }

    /// BUG-177: clicking the flag cloth from a shallow camera hits the point even though
    /// the ground under the cursor lies well past the 12 m capture circle.
    #[test]
    fn bug177_clicking_the_flag_cloth_picks_its_point() {
        let flags = [(7u32, 0.0f32, 0.0f32, 0.0f32), (8, 60.0, 0.0, 0.0)];
        // Camera 40 m back and 20 m up, looking at the cloth 10 m up the pole.
        let origin = Vec3::new(0.0, 20.0, -40.0);
        let dir = (Vec3::new(0.3, 10.0, 0.0) - origin).normalize();
        let t_ground = -origin.y / dir.y;
        let ground = origin + dir * t_ground;
        assert!(Vec2::new(ground.x, ground.z).length() > CAPTURE_CLICK_RADIUS_M, "ground is past the circle");
        assert_eq!(capture_flag_on_ray(&flags, origin, dir), Some(7));
        // A ray that misses every pole picks nothing; an upward ray never does.
        let miss = (Vec3::new(25.0, 0.0, 0.0) - origin).normalize();
        assert_eq!(capture_flag_on_ray(&flags, origin, miss), None);
        assert_eq!(capture_flag_on_ray(&flags, origin, Vec3::Y), None);
        // Two flags on the ray: the nearer one wins.
        let line = [(1u32, 0.0, 0.0, 0.0), (2, 0.0, 0.0, 10.0)];
        let o = Vec3::new(0.0, 30.0, -30.0);
        let d = (Vec3::new(0.0, 5.0, 0.0) - o).normalize();
        assert_eq!(capture_flag_on_ray(&line, o, d), Some(1));
    }

    /// Off the playable map no formation circle, cover dot, facing arrow or aim ring is drawn,
    /// hovering or in the middle of a right-drag; back on the map they return.
    #[test]
    fn previews_vanish_while_the_pointer_is_off_the_map() {
        let w = crate::m20_replay_tests::flat_world(5);
        let half = w.playable_width * 0.5;
        let at = |x: f32| Some(Vec3::new(x, 0.0, 4.0));
        let mut ctrl = PlayerControlState { hover_world: at(half - 6.0), ..Default::default() };
        assert_eq!(aim_ground(&w, &ctrl), at(half - 6.0));
        assert_eq!(move_preview_at(&w, &ctrl), Some((at(half - 6.0).unwrap(), None)));
        ctrl.hover_world = at(half + 1.0);
        assert_eq!((aim_ground(&w, &ctrl), move_preview_at(&w, &ctrl)), (None, None), "hovering past the edge");
        // A facing drag that starts on the map and runs off it.
        let anchor = Vec3::new(half - 10.0, 0.0, 4.0);
        ctrl.rmb_drag = Some((anchor, Vec3::new(half - 3.0, 0.0, 4.0)));
        ctrl.hover_world = at(half - 3.0);
        let (center, yaw) = move_preview_at(&w, &ctrl).expect("the preview");
        assert_eq!(center, anchor);
        assert!((yaw.unwrap() - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        ctrl.hover_world = at(half + 5.0);
        ctrl.pointer_off_map = true;
        assert_eq!(move_preview_at(&w, &ctrl), None, "dragged past the edge");
        // On the sky there is no ground point at all.
        ctrl.hover_world = None;
        assert_eq!((aim_ground(&w, &ctrl), move_preview_at(&w, &ctrl)), (None, None));
    }

    /// BUG-177: a few pixels of wobble on a far-zoomed click stays a click (capture snap
    /// and Shift-queue intact); a real drag still sets facing.
    #[test]
    fn bug177_small_wobble_is_a_click_not_a_drag_facing_order() {
        let a = Some(Vec2::new(400.0, 300.0));
        assert!(!rmb_is_drag(4.0, a, Some(Vec2::new(405.0, 303.0))), "far zoom wobble");
        assert!(rmb_is_drag(4.0, a, Some(Vec2::new(440.0, 300.0))));
        assert!(!rmb_is_drag(1.0, a, Some(Vec2::new(480.0, 300.0))), "too little ground");
        assert!(rmb_is_drag(3.0, None, None), "no pixels recorded: ground test alone");
    }
}

#[cfg(test)]
mod m66_lane_c_input_tests {
    use super::*;

    /// BUG-225: Esc backs out of one targeting layer at a time and keeps the selection; with
    /// nothing armed it has nothing to cancel (the pause menu opens instead).
    #[test]
    fn bug225_escape_backs_out_of_targeting_before_the_menu() {
        let mut ctrl = PlayerControlState::default();
        assert!(!escape_cancels_targeting(&ctrl));
        ctrl.selected.insert(7);
        ctrl.mode = PlacementMode::Smoke;
        ctrl.arm_tripwire_flare = true;
        ctrl.show_tactical_map = true;
        assert!(escape_cancels_targeting(&ctrl));
        cancel_escape_targeting(&mut ctrl);
        assert!(!ctrl.arm_tripwire_flare, "armed ability first");
        assert_eq!(ctrl.mode, PlacementMode::Smoke);
        cancel_escape_targeting(&mut ctrl);
        assert_eq!(ctrl.mode, PlacementMode::Normal, "then the placement ghost");
        assert!(ctrl.show_tactical_map);
        cancel_escape_targeting(&mut ctrl);
        assert!(!ctrl.show_tactical_map, "then the tactical map");
        assert!(!escape_cancels_targeting(&ctrl));
        assert!(ctrl.selected.contains(&7), "Esc never drops the selection");
    }

    /// BUG-225: a paused match drops hand orders while the pause lock is on; a replay and
    /// a running match never do.
    #[test]
    fn bug225_paused_match_drops_hand_orders() {
        assert!(pause_drops_player_orders(true, false));
        assert!(!pause_drops_player_orders(false, false));
        assert!(!pause_drops_player_orders(true, true));
    }

    /// BUG-225: Esc in a match with nothing selected no longer opens the full-screen main
    /// menu (which also left a multiplayer session); the pause menu owns Esc.
    #[test]
    fn bug225_escape_with_nothing_selected_never_opens_the_main_menu() {
        let mut app = App::new();
        let mut world = super::m44_lane_b_input_tests::world();
        world.squads.clear();
        app.insert_resource(Time::<()>::default())
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(ButtonInput::<MouseButton>::default())
            .insert_resource(SimResource {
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
            })
            .insert_resource(PlayerControlState::default())
            .insert_resource(KeybindConfig::default())
            .insert_resource(crate::lobby::LobbyState::new(Vec::new(), "m66.sgb", false))
            .add_message::<GameSfx>()
            .add_systems(Update, handle_player_rts_input);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        assert!(!app.world().resource::<crate::lobby::LobbyState>().open);
    }
}

#[cfg(test)]
mod m68_lane_c_input_tests {
    use super::milestone21_lane_b_input_tests::{flat_world_with_map_props, put, set};
    use super::*;

    /// A retail heavy log trench wall (`vaultable_ext`, 1.96 m deep) along z at `x`:
    /// heavy cover the old light-cover pick never vaulted.
    fn log_wall_world(x: f32) -> poz2_sim::SimWorld {
        let wall = poz2_map::PlacedEntity {
            id: 77,
            ebp_name: "environment/art_ambient/objects/walls/wood/wooden_log_trench_wall_01".into(),
            // Tangent along +z.
            basis_x: [0.0, 0.0, 1.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [-1.0, 0.0, 0.0],
            pos: [x, 0.0, 0.0],
        };
        flat_world_with_map_props(8, vec![0u8; 64], Vec::new(), vec![wall])
    }

    /// BUG-263b: a heavy retail vaultable wall vaults from a click on its base, its top
    /// rail, or the corridor just past it; the far-side corridor is generous, the near
    /// side stays a move into cover.
    #[test]
    fn bug263b_vaultable_map_walls_vault_from_base_rail_and_corridor() {
        let mut world = log_wall_world(10.0);
        assert!(world.nav_grid().foot_walls().iter().any(|w| w.vaultable), "fixture wall");
        let inf = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, inf, 6.0, 0.0);
        let sel = set(&[inf]);
        // On the wall, at either end and in the middle.
        for z in [-2.0, 0.0, 1.9] {
            let (t, cmds) = vault_order_for_click(&world, 0, &sel, 10.0, z).expect("on the wall");
            assert!(t.land_x > 10.0 + 0.98 + 1.0, "lands past the far face: {t:?}");
            assert!(matches!(cmds[0], SimCommand::VaultCover { .. }));
        }
        // The corridor past the far face.
        assert!(vault_order_for_click(&world, 0, &sel, 10.0 + 0.98 + 1.6, 0.5).is_some());
        // Not as far on the squad's own side: that is a move into cover.
        assert!(vault_order_for_click(&world, 0, &sel, 10.0 - 0.98 - 1.6, 0.5).is_none());
        // A ray onto the top rail from a camera behind the squad.
        let dir = Vec3::new(1.0, -0.8, 0.0).normalize();
        let rail = Vec3::new(10.0, VAULT_RAIL_HEIGHT_M, 0.3);
        let ray = (rail - dir * 40.0, dir);
        let ground = rail + dir * (rail.y / -dir.y);
        let (t, _) = vault_order_for_ray_click(&world, 0, &sel, ground.x, ground.z, Some(ray)).expect("rail");
        assert!((t.barrier_x - 10.0).abs() < 0.05, "{t:?}");
    }

    /// BUG-263b: a squad 6-8 m out (past the sim's 6 m hop reach) used to have its click
    /// eaten; it now walks up to the wall and the vault waits in its order queue.
    #[test]
    fn bug263b_a_squad_beyond_the_sim_reach_walks_up_then_vaults() {
        let mut world = log_wall_world(10.0);
        let near = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let far = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        put(&mut world, near, 6.0, 0.0);
        put(&mut world, far, 2.7, 0.5);
        let (t, cmds) = vault_order_for_click(&world, 0, &set(&[near, far]), 10.0, 0.0).expect("vault");
        let (ax, az) = vault_approach_point(&t);
        assert!(ax < 10.0 - 0.98 && (10.0 - ax) < 0.98 + VAULT_APPROACH_M + 0.01, "approach {ax}");
        assert!(az.abs() < 1e-3);
        assert!(cmds.contains(&SimCommand::VaultCover { squad_id: near, x: t.land_x, z: t.land_z }));
        assert!(cmds.contains(&SimCommand::Move { squad_id: far, x: ax, z: az, facing: None }));
        let queued = SimCommand::Queued(Box::new(SimCommand::VaultCover { squad_id: far, x: t.land_x, z: t.land_z }));
        assert!(cmds.contains(&queued));
        // The sim takes it: the near squad hops now; the far one walks, then hops.
        world.apply_commands(0, &cmds);
        for _ in 0..(8 * 12) {
            world.step();
        }
        for id in [near, far] {
            let s = &world.squads[&id];
            assert!(s.x > 10.0 + 0.98, "squad {id} crossed the wall: x {}", s.x);
        }
    }
}

#[cfg(test)]
mod picked_squad_tests {
    use super::*;
    use crate::qol_tests::{input_app, select, squad};

    /// Presses the left button at window point `from` and lets go at `to`.
    fn left(app: &mut App, from: Vec2, to: Vec2) {
        let point = |app: &mut App, at: Vec2| {
            let mut windows = app.world_mut().query_filtered::<&mut Window, With<PrimaryWindow>>();
            windows.single_mut(app.world_mut()).unwrap().set_cursor_position(Some(at));
        };
        point(app, from);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        point(app, to);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
        app.update();
    }

    const MID: Vec2 = Vec2::new(640.0, 360.0);

    /// The squad picked out of a group is not picked out of the next one, though a box on the
    /// battlefield replaces the group within a frame. A box with Shift adds to the group.
    #[test]
    fn a_box_on_the_battlefield_starts_a_group_without_a_picked_squad() {
        for shift in [false, true] {
            let mut w = crate::qol_tests::world();
            let [far, a, b] = [(60.0, 60.0), (-2.0, 0.0), (2.0, 0.0)].map(|(x, z)| squad(&mut w, 0, SquadRole::LineInfantry, x, z));
            let ctrl = PlayerControlState { subselection_focus: Some(b), ..select(&[far, b]) };
            let mut app = input_app(w, ctrl, (0.0, 0.0));
            if shift {
                app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ShiftLeft);
            }
            left(&mut app, MID - Vec2::new(250.0, 150.0), MID + Vec2::new(250.0, 150.0));
            let ctrl = app.world().resource::<PlayerControlState>();
            assert!(ctrl.selected.contains(&a) && ctrl.selected.contains(&b), "{:?}", ctrl.selected);
            assert_eq!(ctrl.selected.contains(&far), shift);
            assert_eq!(ctrl.picked_squad(), shift.then_some(b), "Shift: {shift}");
        }
    }

    /// A click that is an order for the group, on a charge or on the weapon rack, leaves the group
    /// and the squad picked out of it alone.
    #[test]
    fn a_left_click_that_is_an_order_keeps_the_picked_squad() {
        for rack in [false, true] {
            let mut w = crate::gui::bunker_card_tests::world(poz2_sim::Faction::UsForces);
            w.players[0].faction_techs.insert(poz2_sim::FactionTech::UsfWeaponRacks);
            for _ in 0..8 {
                w.step();
            }
            let at = crate::usf_rack::usf_rack(&w, 0).map(|r| (r.x, r.z)).expect("a filled rack");
            let at = if rack { at } else { (at.0 + 30.0, at.1) };
            let [a, b] = [40.0, 45.0].map(|x| squad(&mut w, 0, SquadRole::LineInfantry, at.0 + x, at.1));
            if !rack {
                w.demo_charges.push(poz2_sim::DemoCharge {
                    id: 1,
                    owner: 0,
                    team: w.players[0].team,
                    x: at.0,
                    z: at.1,
                    fuse_secs: 30.0,
                    damage: 300.0,
                    radius: 8.0,
                    planted_by: 1,
                    player_triggered: true,
                    arm_secs: 0.0,
                    detonating: false,
                });
            }
            let ctrl = PlayerControlState { subselection_focus: Some(b), ..select(&[a, b]) };
            let mut app = input_app(w, ctrl, at);
            left(&mut app, MID, MID);
            let world = &app.world().resource::<SimResource>().world;
            let ctrl = app.world().resource::<PlayerControlState>();
            if rack {
                assert!(!ctrl.rack_errands.is_empty(), "the click sent for a weapon");
            } else {
                assert!(world.demo_charges.iter().all(|c| c.detonating), "the click fired the charge");
            }
            assert_eq!((ctrl.selected.len(), ctrl.picked_squad()), (2, Some(b)), "rack: {rack}");
        }
    }
}
