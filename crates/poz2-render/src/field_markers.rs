//! Small signs that float over the ground for one side only:
//!
//! - a flag over every place the player's squads retreat to instead of the Headquarters (an OKW
//!   Battlegroup Headquarters, a Forward Assembly, a Major), as long as forward retreat is on;
//! - a trap sign over every strategic point the player's side has booby-trapped, and while one
//!   is being laid, how far along it is;
//! - a sign over a tank of the player's side that is ramming.
//!
//! The enemy never gets either.

use bevy::prelude::*;
use poz2_sim::abilities::ability_orders::TrapKind;
use poz2_sim::{PlayerId, SimWorld};

use crate::camera::RtsCamera;
use crate::gui::UiIconBank;
use crate::ice_surface::SurfaceHeight as _;
use crate::ui_chrome::NoChrome;
use crate::{SimPoseInterpolation, SimResource, lobby, pov_team, ram_rush, set_neq, ui_park, ui_scale_factor, viewport_to_ui};

const FLAG_ICON: &str = "Icons_abilities_ability_west_german_retreat_point_unlock";
const TRAP_ICON: &str = "Icons_commander_cmdr_soviet_booby_trap";
const RAM_ICON: &str = "Icons_abilities_ability_soviet_ramming_manuever";
/// Side of a sign (px).
const SIGN_PX: f32 = 26.0;
const CAPTION_W: f32 = 96.0;
const RETREAT_GREEN: Color = Color::srgb(0.36, 0.86, 0.42);
const RAM_RED: Color = Color::srgb(1.0, 0.30, 0.16);
const TRAP_AMBER: Color = Color::srgb(0.98, 0.72, 0.18);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MarkKind {
    /// Squads retreat here.
    ForwardRetreat,
    /// A finished trap.
    Trap(TrapKind),
    /// A trap being laid, 0 to 1.
    LayingTrap(f32),
    /// A tank on its way to ram.
    Ramming,
}

/// A sign over `(x, z)`, `lift` metres up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldMark {
    pub x: f32,
    pub z: f32,
    pub lift: f32,
    pub kind: MarkKind,
}

impl FieldMark {
    fn icon(&self) -> &'static str {
        match self.kind {
            MarkKind::ForwardRetreat => FLAG_ICON,
            MarkKind::Ramming => RAM_ICON,
            _ => TRAP_ICON,
        }
    }

    fn color(&self) -> Color {
        match self.kind {
            MarkKind::ForwardRetreat => RETREAT_GREEN,
            MarkKind::Ramming => RAM_RED,
            _ => TRAP_AMBER,
        }
    }

    fn caption(&self) -> String {
        match self.kind {
            MarkKind::ForwardRetreat => "RETREAT POINT".into(),
            MarkKind::Ramming => "RAMMING!".into(),
            MarkKind::Trap(TrapKind::Booby) => "BOOBY TRAP".into(),
            MarkKind::Trap(TrapKind::Concussive) => "CONCUSSIVE TRAP".into(),
            MarkKind::Trap(TrapKind::Flare) => "FLARE TRAP".into(),
            MarkKind::Trap(TrapKind::ScorchedEarth) => "SCORCHED EARTH".into(),
            MarkKind::LayingTrap(done) => format!("LAYING TRAP {:.0}%", done * 100.0),
        }
    }

    fn progress(&self) -> Option<f32> {
        match self.kind {
            MarkKind::LayingTrap(done) => Some(done),
            _ => None,
        }
    }
}

/// The signs `player` is shown. `team` is the side it looks through (`None`: an observer, who
/// sees everybody's traps).
pub(crate) fn field_marks(world: &SimWorld, player: PlayerId, team: Option<u8>) -> Vec<FieldMark> {
    let mut out = Vec::new();
    if world.forward_retreat_enabled(player) {
        let sign = |lift: f32| move |(x, z): (f32, f32)| FieldMark { x, z, lift, kind: MarkKind::ForwardRetreat };
        out.extend(world.okw_retreat_points(player).into_iter().map(sign(9.0)));
        out.extend(world.forward_assembly_retreat_points(player).into_iter().map(sign(5.0)));
        out.extend(world.officer_retreat_points(player).into_iter().map(sign(4.0)));
    }
    let mut teams: Vec<u8> = world.players.iter().map(|p| p.team).filter(|&t| team.is_none_or(|v| v == t)).collect();
    teams.sort_unstable();
    teams.dedup();
    for team in teams {
        out.extend(world.point_traps_of(team).map(|t| FieldMark { x: t.x, z: t.z, lift: 3.0, kind: MarkKind::Trap(t.kind) }));
    }
    let mut laying: Vec<_> = world
        .squads
        .values()
        .filter(|s| team.is_none_or(|v| v == s.team))
        .filter_map(|s| world.trap_being_laid(s.id))
        .map(|(x, z, done)| FieldMark { x, z, lift: 3.0, kind: MarkKind::LayingTrap(done) })
        .collect();
    laying.sort_by(|a, b| (a.x, a.z).partial_cmp(&(b.x, b.z)).unwrap_or(std::cmp::Ordering::Equal));
    out.extend(laying);
    out
}

/// The signs over the ramming tanks of `team`, each where `interp` draws it.
fn ram_marks(world: &SimWorld, team: Option<u8>, interp: Option<&SimPoseInterpolation>) -> Vec<FieldMark> {
    ram_rush::ramming(world)
        .map(|(id, _)| &world.squads[&id])
        .filter(|sq| team.is_none_or(|t| t == sq.team))
        .map(|sq| {
            let (x, z) = interp.map_or((sq.x, sq.z), |i| {
                let (x, z, ..) = i.squad_pose(sq);
                (x, z)
            });
            FieldMark { x, z, lift: 4.2, kind: MarkKind::Ramming }
        })
        .collect()
}

/// One pooled sign: its place in the list of the frame.
#[derive(Component)]
pub(crate) struct MarkSign(usize);
#[derive(Component)]
pub(crate) struct MarkFill(usize);
#[derive(Component)]
pub(crate) struct MarkCaption(usize);
#[derive(Component)]
pub(crate) struct MarkIcon(usize);

fn spawn_sign(commands: &mut Commands, slot: usize) {
    commands
        .spawn((
            MarkSign(slot),
            ui_park::NeverParkUi,
            Node {
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                width: Val::Px(CAPTION_W),
                row_gap: Val::Px(1.0),
                ..default()
            },
            Visibility::Hidden,
            NoChrome,
            bevy::ui::FocusPolicy::Pass,
            Pickable::IGNORE,
            ZIndex(4),
        ))
        .with_children(|sign| {
            sign.spawn((
                MarkIcon(slot),
                Node {
                    width: Val::Px(SIGN_PX),
                    height: Val::Px(SIGN_PX),
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                ImageNode::default(),
                BackgroundColor(Color::srgba(0.03, 0.03, 0.03, 0.72)),
                BorderColor::all(Color::NONE),
                NoChrome,
                Pickable::IGNORE,
            ));
            sign.spawn((
                Node { width: Val::Px(48.0), height: Val::Px(4.0), ..default() },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.75)),
                NoChrome,
                Pickable::IGNORE,
            ))
            .with_child((
                MarkFill(slot),
                Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                BackgroundColor(TRAP_AMBER),
                NoChrome,
                Pickable::IGNORE,
            ));
            sign.spawn((
                MarkCaption(slot),
                Text::new(""),
                TextFont { font_size: FontSize::Px(12.0), ..default() },
                crate::ui_theme::Face::Strong,
                TextColor(Color::WHITE),
                Pickable::IGNORE,
            ));
        });
}

/// Keeps one sign on the screen for each mark; spare ones are hidden.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_field_markers(
    mut commands: Commands,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    lobby: Option<Res<lobby::LobbyState>>,
    ui_scale: Option<Res<UiScale>>,
    icons: Option<Res<UiIconBank>>,
    cameras: Query<(&Camera, &GlobalTransform), With<RtsCamera>>,
    mut signs: Query<(&MarkSign, &mut Node, &mut Visibility), (Without<MarkFill>, Without<MarkIcon>)>,
    mut faces: Query<(&MarkIcon, &mut ImageNode, &mut BorderColor)>,
    mut fills: Query<(&MarkFill, &mut Node, &ChildOf)>,
    mut tracks: Query<&mut Visibility, Without<MarkSign>>,
    mut captions: Query<(&MarkCaption, &mut Text, &mut TextColor)>,
) {
    let marks = if lobby.as_deref().is_some_and(|l| l.open) {
        Vec::new()
    } else {
        let team = pov_team(sim.fog_pov);
        let mut marks = field_marks(&sim.world, sim.local_player_id, team);
        marks.extend(ram_marks(&sim.world, team, interp.as_deref()));
        marks
    };
    for slot in signs.iter().count()..marks.len() {
        spawn_sign(&mut commands, slot);
    }
    let cam = cameras.single().ok();
    let scale = ui_scale_factor(ui_scale.as_deref());
    for (sign, mut node, mut vis) in &mut signs {
        let at = marks.get(sign.0).and_then(|m| {
            let y = sim.world.surface_at(m.x, m.z) + m.lift;
            let (camera, tf) = cam?;
            camera.world_to_viewport(tf, Vec3::new(m.x, y, m.z)).ok()
        });
        let Some(at) = at else {
            vis.set_if_neq(Visibility::Hidden);
            continue;
        };
        let at = viewport_to_ui(at, scale);
        set_neq!(node.left, Val::Px(at.x - CAPTION_W * 0.5));
        set_neq!(node.top, Val::Px(at.y - SIGN_PX));
        vis.set_if_neq(Visibility::Visible);
    }
    for (face, mut image, mut border) in &mut faces {
        let Some(m) = marks.get(face.0) else { continue };
        if let Some(h) = icons.as_deref().and_then(|i| i.get(m.icon())) {
            set_neq!(image.image, h);
        }
        border.set_if_neq(BorderColor::all(m.color()));
    }
    for (fill, mut node, track) in &mut fills {
        let Some(m) = marks.get(fill.0) else { continue };
        if let Ok(mut vis) = tracks.get_mut(track.parent()) {
            vis.set_if_neq(if m.progress().is_some() { Visibility::Inherited } else { Visibility::Hidden });
        }
        set_neq!(node.width, Val::Percent(m.progress().unwrap_or(0.0) * 100.0));
    }
    for (caption, mut text, mut color) in &mut captions {
        let Some(m) = marks.get(caption.0) else { continue };
        set_neq!(text.0, m.caption());
        set_neq!(color.0, m.color());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::abilities::ability_orders::PointTrap;
    use poz2_sim::{BuildingKind, BuildingTech, Faction};

    #[test]
    fn a_retreat_flag_stands_over_the_battlegroup_while_the_switch_is_on() {
        let mut w = crate::input::milestone22_lane_a_input_tests::flat_world(Faction::Okw, Faction::UsForces);
        assert!(field_marks(&w, 0, Some(0)).is_empty());
        let mut b = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
        (b.id, b.kind, b.x, b.z, b.build_progress) = (900, BuildingKind::Barracks, 14.0, 9.0, 1.0);
        w.buildings.push(b);
        w.players[0].building_techs.insert(BuildingTech::OkwRetreatPoint);
        let marks = field_marks(&w, 0, Some(0));
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].x, marks[0].z, marks[0].kind), (14.0, 9.0, MarkKind::ForwardRetreat));
        assert!(field_marks(&w, 1, Some(1)).is_empty(), "the enemy is not told");
        w.apply_commands(0, &[poz2_sim::SimCommand::SetForwardRetreat { enabled: false }]);
        assert!(field_marks(&w, 0, Some(0)).is_empty(), "switched off, the flag is struck");
    }

    #[test]
    fn a_trap_is_marked_for_the_side_that_laid_it_only() {
        let mut w = crate::m20_replay_tests::flat_world(7);
        let (point, x, z) = (3, 12.0, -8.0);
        w.m72.traps.push(PointTrap { point, owner: 0, team: 0, kind: TrapKind::Booby, x, z });
        assert_eq!(field_marks(&w, 0, Some(0)), vec![FieldMark { x, z, lift: 3.0, kind: MarkKind::Trap(TrapKind::Booby) }]);
        assert!(field_marks(&w, 1, Some(1)).is_empty());
        assert_eq!(field_marks(&w, 0, None).len(), 1, "an observer sees it");
        let id = w.spawn_squad(0, poz2_sim::SquadRole::LightTank).unwrap();
        assert!(ram_marks(&w, Some(0), None).is_empty());
        let ram = poz2_sim::abilities::squad_kit_actions::KitRam { target: 77, secs_left: 8.0, stem: String::new() };
        w.m23.rams.insert(id, ram);
        assert_eq!(ram_marks(&w, Some(0), None).len(), 1);
        assert!(ram_marks(&w, Some(1), None).is_empty(), "its victim is not warned");
        let laying = FieldMark { x, z, lift: 3.0, kind: MarkKind::LayingTrap(0.42) };
        assert_eq!((laying.caption().as_str(), laying.progress()), ("LAYING TRAP 42%", Some(0.42)));
    }
}
