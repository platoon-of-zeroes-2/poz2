//! The US Forces weapon rack beside the headquarters: which weapons it holds, the badges with
//! their prices over it (the British racks have the same, [`spawn_rack_sign`]), and what a click on it with squads selected orders. The sim hands the
//! weapons out ([`SimCommand::UpgradeSquad`], [`SimCommand::UpgradeSquadCommander`]) to a squad
//! near the rack; a squad farther off walks there first ([`RackErrand`]).

use std::collections::{HashMap, HashSet};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::{
    CommanderSquadUpgrade, DoctrineUnlock, Faction, PlayerId, SimCommand, SimWorld, Squad, SquadId, SquadRole, SquadUpgrade,
};

use crate::gui::{HUD_CRIMSON, UiIconBank};
use crate::input::PlayerControlState;
use crate::{RtsCamera, SimResource, lobby};

/// A weapon on the rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RackGun {
    Bar,
    Bazooka,
    /// The M1919A6 of the commander's "M1919A6 Light Machine Gun".
    M1919,
}

impl RackGun {
    pub(crate) fn munitions(self) -> f32 {
        match self {
            Self::Bar => SquadUpgrade::Bar.cost().1,
            Self::Bazooka => SquadUpgrade::Bazooka.cost().1,
            Self::M1919 => CommanderSquadUpgrade::RiflemenM1919.cost().1,
        }
    }

    /// The white silhouette on its badge.
    fn silhouette(self) -> &'static str {
        match self {
            Self::Bar => "Icons_weapons_weapon_m1918a2_browning",
            Self::Bazooka => "Icons_weapons_weapon_m9_bazooka",
            Self::M1919 => "Icons_weapons_weapon_m1919a6",
        }
    }

    fn order(self, squad_id: SquadId) -> SimCommand {
        match self {
            Self::Bar => SimCommand::UpgradeSquad { squad_id, upgrade: SquadUpgrade::Bar },
            Self::Bazooka => SimCommand::UpgradeSquad { squad_id, upgrade: SquadUpgrade::Bazooka },
            Self::M1919 => SimCommand::UpgradeSquadCommander { squad_id, upgrade: CommanderSquadUpgrade::RiflemenM1919 },
        }
    }
}

/// A player's rack with something on it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsfRack {
    pub x: f32,
    pub z: f32,
    pub guns: Vec<RackGun>,
}

/// The rack of `pid` once it has weapons to hand out: the BAR and the Bazooka with Weapon
/// Racks, the M1919A6 with the commander that carries it.
pub(crate) fn usf_rack(world: &SimWorld, pid: PlayerId) -> Option<UsfRack> {
    let player = world.players.get(pid as usize).filter(|p| p.faction == Faction::UsForces)?;
    let rack = world.usf_weapon_rack(player.id)?;
    let mut guns = Vec::new();
    if rack.built {
        guns.extend([RackGun::Bar, RackGun::Bazooka]);
    }
    if world.has_doctrine_unlock(pid, DoctrineUnlock::RiflemenM1919) {
        guns.push(RackGun::M1919);
    }
    (!guns.is_empty()).then_some(UsfRack { x: rack.x, z: rack.z, guns })
}

/// Whether `sq` may be sent to the rack for `gun`, by the sim's own rule for who carries it.
fn takes(world: &SimWorld, pid: PlayerId, sq: &Squad, gun: RackGun) -> bool {
    let carries = match gun {
        RackGun::Bar => sq.role == SquadRole::LineInfantry || poz2_sim::is_usf_officer(&sq.retail_squad),
        RackGun::Bazooka => {
            sq.role == SquadRole::LineInfantry
                || poz2_sim::is_usf_officer(&sq.retail_squad)
                || sq.role == SquadRole::Pioneer && !sq.has_flamethrower
        }
        RackGun::M1919 => {
            sq.role == SquadRole::LineInfantry && !sq.commander_upgrades.contains(&CommanderSquadUpgrade::RiflemenM1919)
        }
    };
    carries
        && sq.owner == pid
        && sq.models > 0
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && crate::gui::upgrade_queue::takes_another_weapon(world, sq.id)
        && crate::input::squad_selectable(world, sq)
}

/// The weapon a click means and the selected squads that go for it. `asked` is the badge
/// clicked; a click on the rack itself means the first weapon on it that a selected squad can
/// carry.
pub(crate) fn takers(
    world: &SimWorld,
    pid: PlayerId,
    selected: &HashSet<SquadId>,
    asked: Option<RackGun>,
) -> Option<(RackGun, Vec<SquadId>)> {
    let rack = usf_rack(world, pid)?;
    rack.guns.iter().copied().filter(|g| asked.is_none_or(|a| a == *g)).find_map(|gun| {
        let mut ids: Vec<SquadId> = selected
            .iter()
            .filter_map(|id| world.squads.get(id))
            .filter(|sq| takes(world, pid, sq, gun))
            .map(|sq| sq.id)
            .collect();
        ids.sort_unstable();
        (!ids.is_empty()).then_some((gun, ids))
    })
}

/// A squad this close (m) to the rack takes its weapon where it stands.
const AT_THE_RACK_M: f32 = 7.0;
/// Where a squad stops (m from the middle of the rack).
const APPROACH_M: f32 = 5.0;
/// How long (s) a squad may take to set off before its errand is forgotten.
const SET_OFF_SECS: f32 = 3.0;

/// A squad on its way to the rack for a weapon. The sim refuses the order for a BAR or a
/// Bazooka given away from the rack, a queued one too, so it goes out on arrival.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RackErrand {
    gun: RackGun,
    spot: Vec2,
    /// Seen walking to the rack: walking anywhere else, or nowhere, now ends the errand.
    set_off: bool,
    waited: f32,
}

pub(crate) type RackErrands = HashMap<SquadId, RackErrand>;

/// The orders that send each of `squads` for `gun`. One the player cannot pay for goes out as
/// it is, for the sim to refuse with its "not enough munitions" call.
pub(crate) fn pickup_commands(
    world: &SimWorld,
    pid: PlayerId,
    gun: RackGun,
    squads: &[SquadId],
    errands: &mut RackErrands,
) -> Vec<SimCommand> {
    let Some(rack) = usf_rack(world, pid) else {
        return Vec::new();
    };
    let paid = world.players.get(pid as usize).is_some_and(|p| p.resources.munitions >= gun.munitions());
    let mut out = Vec::new();
    for id in squads {
        let Some(sq) = world.squads.get(id) else {
            continue;
        };
        errands.remove(id);
        let way = Vec2::new(sq.x - rack.x, sq.z - rack.z);
        if !paid || way.length() <= AT_THE_RACK_M {
            out.push(gun.order(*id));
            continue;
        }
        let spot = Vec2::new(rack.x, rack.z) + way.normalize() * APPROACH_M;
        out.push(SimCommand::Move { squad_id: *id, x: spot.x, z: spot.y, facing: None });
        errands.insert(*id, RackErrand { gun, spot, set_off: false, waited: 0.0 });
    }
    out
}

/// The orders of the squads that have reached the rack. An errand ends there, or when its squad
/// is given something else to do.
fn step_errands(world: &SimWorld, pid: PlayerId, errands: &mut RackErrands, dt: f32) -> Vec<SimCommand> {
    let rack = usf_rack(world, pid);
    let mut out = Vec::new();
    errands.retain(|id, errand| {
        let (Some(rack), Some(sq)) = (&rack, world.squads.get(id)) else {
            return false;
        };
        if !takes(world, pid, sq, errand.gun) {
            return false;
        }
        let bound = sq.waypoints.last().copied().or(sq.target_pos);
        let on_the_way = bound.is_some_and(|(x, z)| Vec2::new(x, z).distance(errand.spot) <= APPROACH_M);
        if errand.set_off && bound.is_some() && !on_the_way {
            return false;
        }
        if Vec2::new(sq.x - rack.x, sq.z - rack.z).length() <= AT_THE_RACK_M {
            out.push(errand.gun.order(*id));
            return false;
        }
        errand.set_off |= on_the_way;
        errand.waited += dt;
        on_the_way || !errand.set_off && errand.waited < SET_OFF_SECS
    });
    out
}

pub(crate) fn run_rack_errands(time: Res<Time>, mut sim: ResMut<SimResource>, mut ctrl: ResMut<PlayerControlState>) {
    if ctrl.rack_errands.is_empty() || sim.paused {
        return;
    }
    let pid = sim.local_player_id;
    let orders = step_errands(&sim.world, pid, &mut ctrl.rack_errands, time.delta_secs());
    if !orders.is_empty() {
        sim.issue_player_commands(&orders);
    }
}

/// How close (m) a click on the ground must land to the middle of the rack to mean it.
const CLICK_M: f32 = 4.0;
/// How close (m) the cursor's ray must pass to the rack's body.
const RAY_M: f32 = 2.2;

/// Whether a click at `ground`, or along `ray`, is on the rack of `pid`.
pub(crate) fn rack_under(world: &SimWorld, pid: PlayerId, ground: Option<(f32, f32)>, ray: Option<(Vec3, Vec3)>) -> bool {
    let Some(rack) = usf_rack(world, pid) else {
        return false;
    };
    let on_ground = ground.is_some_and(|(x, z)| Vec2::new(x - rack.x, z - rack.z).length() <= CLICK_M);
    let on_body = ray.is_some_and(|(origin, dir)| {
        let dir = dir.normalize_or_zero();
        let body = Vec3::new(rack.x, world.surface_at(rack.x, rack.z) + 1.1, rack.z);
        let along = (body - origin).dot(dir).max(0.0);
        (origin + dir * along).distance(body) <= RAY_M
    });
    on_ground || on_body
}

/// Whether a right click where the pointer is would send one of `selected` for a weapon, off a
/// US Forces rack or its badge, or off a British rack: the pointer is then the pick-up hand.
pub(crate) fn pickup_hover(
    world: &SimWorld,
    pid: PlayerId,
    selected: &HashSet<SquadId>,
    ground: Option<(f32, f32)>,
    ray: Option<(Vec3, Vec3)>,
    badge: Option<RackGun>,
) -> bool {
    if badge.is_some() || rack_under(world, pid, ground, ray) {
        return takers(world, pid, selected, badge).is_some();
    }
    let (x, z) = ground.unwrap_or((f32::INFINITY, f32::INFINITY));
    crate::input::rack_pickup_click_ray(world, pid, selected, x, z, ray).is_some()
}

// ---------------------------------------------------------------------------------------
// The badges
// ---------------------------------------------------------------------------------------

/// Height (m) above the ground of the lowest badge.
const BADGE_LIFT_M: f32 = 2.9;
pub(crate) const BADGE_W: f32 = 104.0;
pub(crate) const BADGE_H: f32 = 22.0;
const BADGE_GAP: f32 = 2.0;
const MUNITIONS_GOLD: Color = Color::srgb(0.95, 0.78, 0.30);

/// The column of badges over the local player's rack.
#[derive(Component)]
pub(crate) struct RackBadges {
    guns: Vec<RackGun>,
}

/// The price (munitions) on a badge; red while the player is short of it.
#[derive(Component)]
pub(crate) struct RackPrice(f32);

/// The retail munitions symbol of the resource bar.
const MUNITIONS_ICON: &str = "ResourceDisplay_Resource_Munitions_56x56";

/// What stands on a badge over a weapon rack: the weapon's white silhouette, its price and the
/// munitions symbol. An install without the pictures reads the weapon's short name instead.
pub(crate) fn spawn_rack_sign(badge: &mut ChildSpawnerCommands, icons: Option<&UiIconBank>, silhouette: &str, munitions: f32) {
    let quiet = || (bevy::ui::FocusPolicy::Pass, Pickable::IGNORE);
    let text = |s: String, size: f32, color| (Text::new(s), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(color));
    let picture = |w: f32, h: f32| Node { width: Val::Px(w), height: Val::Px(h), flex_shrink: 0.0, ..default() };
    match icons.and_then(|bank| crate::banner_weapon_icon(bank, silhouette)) {
        // The silhouettes are 48 x 16 pictures: drawn one to one they stay sharp.
        Some(icon) => badge.spawn((ImageNode::new(icon), picture(48.0, 16.0), quiet())),
        None => {
            let tag = crate::weapon_silhouettes::silhouette_short_tag(silhouette);
            badge.spawn((text(tag, 13.0, Color::WHITE), crate::ui_theme::Face::Strong, quiet()))
        }
    };
    let right = Node { margin: UiRect::left(Val::Auto), ..default() };
    badge.spawn((RackPrice(munitions), text(format!("{munitions:.0}"), 14.0, MUNITIONS_GOLD), crate::ui_theme::Face::Strong, right, quiet()));
    if let Some(icon) = icons.and_then(|bank| bank.get(MUNITIONS_ICON)) {
        badge.spawn((ImageNode::new(icon), picture(18.0, 18.0), quiet()));
    }
}

/// The node of a badge, and what it is drawn on.
pub(crate) fn rack_badge_box() -> impl Bundle {
    (
        Node {
            width: Val::Px(BADGE_W),
            height: Val::Px(BADGE_H),
            flex_shrink: 0.0,
            padding: UiRect::horizontal(Val::Px(4.0)),
            border: UiRect::all(Val::Px(1.0)),
            column_gap: Val::Px(4.0),
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.06, 0.07, 0.09, 0.84)),
        BorderColor::all(MUNITIONS_GOLD.with_alpha(0.55)),
        bevy::ui::FocusPolicy::Pass,
        Pickable::IGNORE,
    )
}

/// Where the badges are drawn, in window pixels, for the clicks on them.
#[derive(Resource, Default)]
pub(crate) struct RackBadgeRects(Vec<(RackGun, Rect)>);

impl RackBadgeRects {
    pub(crate) fn at(&self, cursor: Option<Vec2>) -> Option<RackGun> {
        let cursor = cursor?;
        self.0.iter().find(|(_, r)| r.contains(cursor)).map(|(g, _)| *g)
    }
}

/// The badges' places when the lowest one's foot is centred on `foot` (UI pixels).
fn badge_rects(guns: &[RackGun], foot: Vec2) -> Vec<(RackGun, Rect)> {
    let top = foot.y - guns.len() as f32 * (BADGE_H + BADGE_GAP);
    let place = |i: usize| {
        let min = Vec2::new(foot.x - BADGE_W / 2.0, top + i as f32 * (BADGE_H + BADGE_GAP));
        Rect::from_corners(min, min + Vec2::new(BADGE_W, BADGE_H))
    };
    guns.iter().enumerate().map(|(i, g)| (*g, place(i))).collect()
}

/// Keep a badge with weapon and price over the rack for every weapon it hands out.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_usf_rack_badges(
    mut commands: Commands,
    sim: Res<SimResource>,
    lobby: Option<Res<lobby::LobbyState>>,
    ui_scale: Option<Res<UiScale>>,
    icons: Option<Res<UiIconBank>>,
    cameras: Query<(&Camera, &GlobalTransform), With<RtsCamera>>,
    mut rects: ResMut<RackBadgeRects>,
    mut columns: Query<(Entity, &RackBadges, &mut Node, &mut Visibility)>,
    mut prices: Query<(&RackPrice, &mut TextColor)>,
) {
    rects.0.clear();
    let in_menu = lobby.as_deref().is_some_and(|l| l.open);
    let rack = (!in_menu).then(|| usf_rack(&sim.world, sim.local_player_id)).flatten();
    let scale = crate::ui_scale_factor(ui_scale.as_deref());
    let mut drawn = false;
    for (entity, column, mut node, mut vis) in &mut columns {
        let Some(rack) = rack.as_ref().filter(|r| r.guns == column.guns && !drawn) else {
            commands.entity(entity).despawn();
            continue;
        };
        drawn = true;
        let head = Vec3::new(rack.x, sim.world.surface_at(rack.x, rack.z) + BADGE_LIFT_M, rack.z);
        let foot = cameras.single().ok().and_then(|(camera, tf)| camera.world_to_viewport(tf, head).ok());
        let Some(foot) = foot else {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        };
        let places = badge_rects(&rack.guns, crate::viewport_to_ui(foot, scale));
        let (left, top) = (Val::Px(places[0].1.min.x), Val::Px(places[0].1.min.y));
        if (node.left, node.top) != (left, top) {
            (node.left, node.top) = (left, top);
        }
        vis.set_if_neq(Visibility::Visible);
        rects.0 = places
            .into_iter()
            .map(|(gun, r)| (gun, Rect::from_corners(r.min * scale, r.max * scale)))
            .collect();
    }
    let munitions = sim.world.players.get(sim.local_player_id as usize).map_or(0.0, |p| p.resources.munitions);
    for (price, mut color) in &mut prices {
        let want = if munitions >= price.0 { MUNITIONS_GOLD } else { HUD_CRIMSON };
        if color.0 != want {
            color.0 = want;
        }
    }
    if let Some(rack) = rack.filter(|_| !drawn) {
        spawn_badges(&mut commands, icons.as_deref(), rack.guns);
    }
}

fn spawn_badges(commands: &mut Commands, icons: Option<&UiIconBank>, guns: Vec<RackGun>) {
    let quiet = || (bevy::ui::FocusPolicy::Pass, Pickable::IGNORE);
    let column = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(-400.0),
        top: Val::Px(-400.0),
        width: Val::Px(BADGE_W),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(BADGE_GAP),
        ..default()
    };
    let mut root = commands.spawn((
        RackBadges { guns: guns.clone() },
        crate::ui_park::NeverParkUi,
        column,
        Visibility::Hidden,
        ZIndex(4),
        quiet(),
    ));
    root.with_children(|column| {
        for gun in guns {
            column.spawn(rack_badge_box()).with_children(|badge| spawn_rack_sign(badge, icons, gun.silhouette(), gun.munitions()));
        }
    });
}

#[cfg(test)]
#[path = "usf_rack_tests.rs"]
mod tests;
