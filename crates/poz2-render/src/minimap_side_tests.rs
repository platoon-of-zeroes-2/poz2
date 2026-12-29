//! Blue is the viewer's side on the maps, whichever team he plays on: read off the pixels that
//! the match's own system draws for the bezel and for the tactical map, which the second
//! monitor's window shows too.

use bevy::ecs::system::RunSystemOnce;
use poz2_sim::CapturePoint;

use super::*;

const KINDS: [PointKind; 4] = [PointKind::Victory, PointKind::Fuel, PointKind::Munition, PointKind::Strategic];
/// The two teams by whose they are, as the player of `local_team` sees it: blue, then red.
const OWNERS: [Option<u8>; 3] = [Some(0), Some(1), None];

pub(super) fn point(id: u32, kind: PointKind, (x, z): (f32, f32), owner_team: Option<u8>) -> CapturePoint {
    CapturePoint {
        id,
        kind,
        x,
        z,
        sector_id: 0,
        owner_team,
        capture_progress: if owner_team.is_some() { 1.0 } else { 0.0 },
        capturing_team: None,
        contested: false,
    }
}

/// A drawn map: its texels and how it lies on the ground.
pub(super) struct Drawn {
    pub rgba: Vec<u8>,
    pub layout: MapLayout,
}

impl Drawn {
    /// The colour of the texel at `(x, z)`.
    pub fn at(&self, (x, z): (f32, f32)) -> [u8; 3] {
        let (px, py) = self.layout.world_to_px(x, z);
        self.rgba[(py as usize * self.layout.size + px as usize) * 4..][..3].try_into().unwrap()
    }

    /// How many texels within `reach` metres of `(x, z)` are exactly `rgb`.
    pub fn count(&self, (x, z): (f32, f32), reach: f32, rgb: [u8; 3]) -> usize {
        let (cx, cy) = self.layout.world_to_px(x, z);
        let r = (reach * self.layout.scale).ceil() as i32;
        let near = (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).filter(|(dx, dy)| dx * dx + dy * dy <= r * r);
        near.filter(|(dx, dy)| {
            let (px, py) = ((cx as i32 + dx) as usize, (cy as i32 + dy) as usize);
            self.rgba[(py * self.layout.size + px) * 4..][..3] == rgb
        })
        .count()
    }
}

/// Both maps with nothing but `points` on them.
fn maps(points: &[CapturePoint], local_team: Option<u8>, pov: crate::FogPov) -> [Drawn; 2] {
    let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
    world.squads.clear();
    world.buildings.clear();
    world.points = points.to_vec();
    draw(world, local_team, pov, &[], 0.0)
}

/// Both maps, the bezel's first, as `update_minimap_texture` draws `world` at `secs` for the
/// first player of `local_team`, or for somebody who is no player at all.
pub(super) fn draw(
    world: SimWorld,
    local_team: Option<u8>,
    pov: crate::FogPov,
    selected: &[SquadId],
    secs: f32,
) -> [Drawn; 2] {
    draw_sized(world, local_team, pov, selected, secs, 1.0)
}

/// [`draw`] with the icons of squads at `icon_size`.
pub(super) fn draw_sized(
    world: SimWorld,
    local_team: Option<u8>,
    pov: crate::FogPov,
    selected: &[SquadId],
    secs: f32,
    icon_size: f32,
) -> [Drawn; 2] {
    let map = world.map().clone();
    let local = local_team.map_or(u8::MAX, |team| world.players.iter().find(|p| p.team == team).expect("a player").id);
    let mut images = Assets::<Image>::default();
    let state = init_minimap_state(&map, None, 512, &mut images);
    let sim = SimResource { local_player_id: local, ..crate::m21_render_clarity_tests::sim_with(world, pov) };
    let mut ecs = World::new();
    let mut time = Time::<()>::default();
    time.advance_to(std::time::Duration::from_secs_f32(secs));
    ecs.insert_resource(time);
    ecs.insert_resource(sim);
    let selected = selected.iter().copied().collect();
    ecs.insert_resource(PlayerControlState { show_tactical_map: true, selected, ..default() });
    ecs.insert_resource(state);
    ecs.insert_resource(images);
    ecs.insert_resource(crate::lobby::GameOptions { minimap_icon_size: icon_size, ..default() });
    ecs.run_system_once(update_minimap_texture).unwrap();
    let state = ecs.resource::<MinimapState>();
    // The frames as drawn: the bezel's image has its round mask over it.
    [&state.minimap, &state.tactical].map(|map| Drawn { rgba: map.last_frame.clone(), layout: map.layout })
}

pub(super) fn pov_of(team: u8) -> crate::FogPov {
    if team == 0 { crate::FogPov::Team0Blue } else { crate::FogPov::Team1Red }
}

/// All four kinds of point, held by either side and by nobody: the icon wears blue for the
/// player's own and red for the enemy's on either team. It stands alone: a ring is for a point
/// that is being taken (#138; until then every point had a dashed one).
#[test]
fn a_held_point_is_blue_for_the_side_that_holds_it() {
    let at = |kind: usize, owner: usize| (kind as f32 * 32.0 - 48.0, owner as f32 * 32.0 - 32.0);
    let points: Vec<CapturePoint> = (0..12)
        .map(|i| point(i as u32, KINDS[i / 3], at(i / 3, i % 3), OWNERS[i % 3]))
        .collect();
    for local_team in [0, 1] {
        for (which, drawn) in maps(&points, Some(local_team), pov_of(local_team)).iter().enumerate() {
            for (k, kind) in KINDS.into_iter().enumerate() {
                for (o, owner) in OWNERS.into_iter().enumerate() {
                    let ours = owner.map(|team| team == local_team);
                    let what = format!("map {which}, team {local_team}: {kind:?} of {owner:?}");
                    for look in [Some(true), Some(false), None] {
                        let icon = drawn.count(at(k, o), 8.0, point_rgb(look));
                        assert_eq!(icon > 0, look == ours, "{what}: {icon} texels of the icon for {look:?}");
                    }
                    let terrain = drawn.count(at(k, o), 14.0, drawn.at((-120.0, 0.0)));
                    let icon = std::f32::consts::PI * (9.5 * drawn.layout.icon_scale()).powi(2);
                    let disc = std::f32::consts::PI * (14.0 * drawn.layout.scale).powi(2);
                    assert!(terrain as f32 > disc - icon, "{what}: only {terrain} texels of plain ground");
                }
            }
        }
    }
    let [blue, red] = [true, false].map(|ours| point_rgb(Some(ours)));
    assert!(blue[2] > blue[0] && red[0] > red[2], "{blue:?} {red:?}");
}

/// The arc of a capture: whose hold it is while the point is held, whose work while it is
/// neutral, and yellow while it is fought over, on either team.
#[test]
fn a_capture_is_drawn_from_the_players_side() {
    // Held by, taken by, fought over.
    let cases = [
        (None, Some(0), false),
        (None, Some(1), false),
        (Some(0), Some(1), false),
        (Some(1), Some(0), false),
        (None, Some(0), true),
        (Some(1), Some(0), true),
    ];
    let at = |i: usize| ((i % 3) as f32 * 40.0 - 40.0, (i / 3) as f32 * 40.0 - 20.0);
    let points: Vec<CapturePoint> = cases
        .iter()
        .enumerate()
        .map(|(i, &(owner, taker, contested))| CapturePoint {
            capture_progress: 0.6,
            capturing_team: taker,
            contested,
            ..point(i as u32, KINDS[i % 4], at(i), owner)
        })
        .collect();
    for local_team in [0, 1] {
        // An observer's view: a team would not be told of all six.
        for (which, drawn) in maps(&points, Some(local_team), crate::FogPov::ObserverAll).iter().enumerate() {
            for (i, &(owner, taker, contested)) in cases.iter().enumerate() {
                let what = format!("map {which}, team {local_team}: {:?}", cases[i]);
                let arc = if contested { None } else { owner.or(taker).map(|team| team == local_team) };
                for look in [Some(true), Some(false), None] {
                    let texels = drawn.count(at(i), 14.0, capture_team_rgb(look));
                    assert_eq!(texels > 0, look == arc, "{what}: {texels} texels of the arc for {look:?}");
                }
            }
        }
    }
}

/// A spectator or a replay has no player of its own on the field: the colours stay those of
/// team 0's side, whoever's fog is on.
#[test]
fn a_spectator_keeps_the_first_teams_colours() {
    let points = [point(0, PointKind::Fuel, (-20.0, 0.0), Some(0)), point(1, PointKind::Fuel, (20.0, 0.0), Some(1))];
    for pov in [crate::FogPov::ObserverAll, pov_of(0), pov_of(1)] {
        for drawn in maps(&points, None, pov) {
            assert!(drawn.count((-20.0, 0.0), 8.0, point_rgb(Some(true))) > 0, "{pov:?}");
            assert!(drawn.count((20.0, 0.0), 8.0, point_rgb(Some(false))) > 0, "{pov:?}");
        }
    }
}
