//! Milestone 75b integration: the client side of Lane A's M75 sim hooks.
//!
//! * **Attack stances (BUG-414).** A stance chip above the command card shows the selected
//!   squads' `SimWorld::effective_attack_stance` and cycles it (`SimCommand::SetSquadAttackStance`);
//!   a right click hands the selection back to the player's default. Options → Default Attack
//!   Stance sets that default (`SimCommand::SetAttackStance`), sent like Auto-Vault.
//! * **Building exits (BUG-406).** Commandos still inside a building
//!   (`SimWorld::m75_soldiers_inside`) stay hidden, and each one that steps out walks from the
//!   door instead of appearing in formation.
//! * **Smoke canisters (BUG-410).** `SimWorld::m75_smoke_throws` fly from the thrower's hand to
//!   the target after the wind-up, led by the same sub-tick render lead as other ordnance.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use poz2_sim::m75::{AttackStance, SMOKE_THROW_FLIGHT_SECS, SmokeThrow};
use poz2_sim::{Faction, PlayerId, SimCommand, SimWorld, SquadId};

use crate::input::PlayerControlState;
use crate::m75_ordnance::{ORDNANCE_DRAWN_SCALE, OrdnanceArt, OrdnanceModel};
use crate::{MapScopedEntity, SimPoseInterpolation, SimResource};

// ---------------------------------------------------------------------------------------
// Attack stances
// ---------------------------------------------------------------------------------------

/// The stance after `stance` in [`AttackStance::ALL`] (wrapping).
pub fn next_attack_stance(stance: AttackStance) -> AttackStance {
    crate::lobby::step_attack_stance(stance, 1, true)
}

/// The local player's live, owned, selected squads that take an attack order (not
/// retreating), sorted.
pub fn stance_selection(world: &SimWorld, pid: PlayerId, selected: &HashSet<SquadId>) -> Vec<SquadId> {
    let mut ids: Vec<SquadId> = selected
        .iter()
        .copied()
        .filter(|id| world.squads.get(id).is_some_and(|s| s.owner == pid && s.models > 0 && !s.retreating))
        .collect();
    ids.sort_unstable();
    ids
}

/// The chip's caption for `squads`: `STANCE: Classic` (a squad on the player's default
/// reads `(default)`), `STANCE: Mixed` when they differ; `None` hides the chip.
pub fn stance_chip_text(world: &SimWorld, squads: &[SquadId]) -> Option<String> {
    let first = *squads.first()?;
    let stance = world.effective_attack_stance(first);
    if squads.iter().any(|id| world.effective_attack_stance(*id) != stance) {
        return Some("STANCE: Mixed".to_string());
    }
    let own = squads
        .iter()
        .any(|id| world.squads.get(id).is_some_and(|s| s.attack_stance.is_some()));
    Some(if own {
        format!("STANCE: {}", stance.label())
    } else {
        format!("STANCE: {} (default)", stance.label())
    })
}

/// A left click on the chip: every squad of `squads` takes the stance after the first
/// squad's (`SimCommand::SetSquadAttackStance`).
pub fn stance_cycle_commands(world: &SimWorld, squads: &[SquadId]) -> Vec<SimCommand> {
    let Some(first) = squads.first() else {
        return Vec::new();
    };
    let next = next_attack_stance(world.effective_attack_stance(*first));
    squads
        .iter()
        .map(|&squad_id| SimCommand::SetSquadAttackStance { squad_id, stance: Some(next) })
        .collect()
}

/// A right click on the chip: squads with their own stance follow the player's again.
pub fn stance_reset_commands(world: &SimWorld, squads: &[SquadId]) -> Vec<SimCommand> {
    squads
        .iter()
        .filter(|id| world.squads.get(id).is_some_and(|s| s.attack_stance.is_some()))
        .map(|&squad_id| SimCommand::SetSquadAttackStance { squad_id, stance: None })
        .collect()
}

/// Ticks (8 Hz) before an unanswered `SetAttackStance` is sent again.
pub const ATTACK_STANCE_RESEND_TICKS: u64 = 24;

/// The `SimCommand::SetAttackStance` the local seat needs so the sim matches Options →
/// Default Attack Stance, or `None` when it already does (Classic, the default, sends
/// nothing). `last_sent` is the last `(stance, tick)` sent; it is not repeated until
/// [`ATTACK_STANCE_RESEND_TICKS`] pass, and a new match (the tick ran backwards) forgets it.
pub fn attack_stance_sync_command(
    world: &SimWorld,
    pid: PlayerId,
    want: AttackStance,
    last_sent: Option<(AttackStance, u64)>,
) -> Option<SimCommand> {
    let player = world.players.get(pid as usize)?;
    if player.attack_stance == want {
        return None;
    }
    if let Some((sent, at)) = last_sent
        && sent == want
        && world.tick >= at
        && world.tick < at + ATTACK_STANCE_RESEND_TICKS
    {
        return None;
    }
    Some(SimCommand::SetAttackStance { stance: want })
}

/// Keep the sim's player stance in step with Options → Default Attack Stance.
pub(crate) fn sync_attack_stance_option(
    options: Option<Res<crate::lobby::GameOptions>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut sim: ResMut<SimResource>,
    mut last_sent: Local<Option<(AttackStance, u64)>>,
) {
    if lobby.as_deref().is_some_and(|l| l.open) || crate::replay_playback_active() {
        return;
    }
    let want = options.as_deref().map_or(AttackStance::Classic, |o| o.attack_stance);
    let pid = sim.local_player_id;
    if let Some(cmd) = attack_stance_sync_command(&sim.world, pid, want, *last_sent) {
        *last_sent = Some((want, sim.world.tick));
        sim.issue_local_commands(&[cmd]);
    }
}

/// The stance chip (a button above the command card).
#[derive(Component)]
pub struct AttackStanceChip;

/// The chip's caption.
#[derive(Component)]
pub struct AttackStanceChipText;

/// Chip colours: idle, hovered.
const STANCE_CHIP_BG: Color = Color::srgba(0.10, 0.12, 0.14, 0.92);
const STANCE_CHIP_HOVER_BG: Color = Color::srgba(0.20, 0.23, 0.26, 0.96);
/// The chip's bottom edge: above the command card's tier tab strip.
pub fn stance_chip_bottom_px() -> f32 {
    crate::m68_lane_c::command_tooltip_bottom_px() + 4.0
}

/// Spawn the (hidden) stance chip once.
pub(crate) fn spawn_attack_stance_chip(mut commands: Commands) {
    commands
        .spawn((
            Button,
            AttackStanceChip,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(6.0),
                bottom: Val::Px(stance_chip_bottom_px()),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(STANCE_CHIP_BG),
            BorderColor(Color::srgba(0.78, 0.66, 0.36, 0.9)),
            ZIndex(30),
        ))
        .with_children(|chip| {
            chip.spawn((
                Text::new(""),
                TextFont { font_size: 13.0, ..default() },
                TextColor(Color::srgb(0.95, 0.86, 0.55)),
                AttackStanceChipText,
                PickingBehavior::IGNORE,
            ));
        });
}

/// Show the selection's stance on the chip and cycle it on click. Runs after the command
/// card resets `ui_pointer_busy` and before world input reads it.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn handle_attack_stance_chip(
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    pause: Option<Res<crate::gui::PauseMenuState>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut sfx: EventWriter<crate::audio::GameSfx>,
    mut chip_q: Query<(&Interaction, &mut Node, &mut BackgroundColor), With<AttackStanceChip>>,
    pressed_q: Query<&Interaction, (With<AttackStanceChip>, Changed<Interaction>)>,
    mut text_q: Query<&mut Text, With<AttackStanceChipText>>,
) {
    let in_match = !lobby.as_deref().is_some_and(|l| l.open) && !crate::replay_playback_active();
    let frozen = pause.as_deref().is_some_and(|p| p.open || p.input_frozen);
    let pid = sim.local_player_id;
    let squads = if in_match { stance_selection(&sim.world, pid, &ctrl.selected) } else { Vec::new() };
    let caption = stance_chip_text(&sim.world, &squads);
    let Ok((interaction, mut node, mut bg)) = chip_q.get_single_mut() else {
        return;
    };
    let display = if caption.is_some() && !frozen { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
    if let (Some(caption), Ok(mut text)) = (caption.as_deref(), text_q.get_single_mut())
        && text.0 != caption
    {
        text.0 = caption.to_string();
    }
    if display == Display::None {
        return;
    }
    let hovered = *interaction != Interaction::None;
    let want_bg = if hovered { STANCE_CHIP_HOVER_BG } else { STANCE_CHIP_BG };
    if bg.0 != want_bg {
        bg.0 = want_bg;
    }
    crate::input::claim_ui_pointer(&mut ctrl, hovered);
    let left = pressed_q.iter().any(|i| *i == Interaction::Pressed);
    let right = hovered && mouse.just_pressed(MouseButton::Right);
    let cmds = if left {
        stance_cycle_commands(&sim.world, &squads)
    } else if right {
        stance_reset_commands(&sim.world, &squads)
    } else {
        Vec::new()
    };
    if !cmds.is_empty() {
        sfx.send(crate::audio::GameSfx::UiClick);
        sim.issue_player_commands(&cmds);
    }
}

// ---------------------------------------------------------------------------------------
// Building exits
// ---------------------------------------------------------------------------------------

/// Walk start points for commandos stepping out of a building one at a time: each soldier
/// still inside (`SimWorld::m75_soldiers_inside`) holds a slot past the squad's `models`
/// and stays hidden there; when the sim lets him out his slot becomes live and he starts at
/// the door. `doors` remembers each exit's door (where the squad stood when first seen with
/// soldiers inside) and forgets it once all are out. Returns `((squad, slot), door)`.
pub(crate) fn building_exit_seeds(
    world: &SimWorld,
    doors: &mut HashMap<SquadId, Vec2>,
) -> Vec<((SquadId, usize), Vec2)> {
    let mut out = Vec::new();
    let mut live = HashSet::new();
    for sq in world.squads.values() {
        let inside = world.m75_soldiers_inside(sq.id);
        if inside == 0 || sq.models == 0 {
            continue;
        }
        live.insert(sq.id);
        let door = *doors.entry(sq.id).or_insert_with(|| Vec2::new(sq.x, sq.z));
        let first = sq.models as usize;
        for slot in first..first + inside as usize {
            out.push(((sq.id, slot), door));
        }
    }
    // The last one out keeps the start point already handed out; the door is done.
    doors.retain(|id, _| live.contains(id));
    out.sort_unstable_by_key(|((id, slot), _)| (*id, *slot));
    out
}

// ---------------------------------------------------------------------------------------
// Smoke canisters
// ---------------------------------------------------------------------------------------

/// Hand height (m) a canister leaves from.
pub const SMOKE_THROW_HAND_M: f32 = 1.4;

/// Where a smoke canister is drawn `lead` seconds after the last tick: `(x, z, lift above
/// the ground, flight progress 0..1)`, or `None` while it is still wound up in the hand.
/// The lead burns the wind-up first, then the flight, as the sim will next tick.
pub fn smoke_throw_pose(t: &SmokeThrow, lead: f32) -> Option<(f32, f32, f32, f32)> {
    let lead = lead.max(0.0);
    let windup_left = t.windup_secs - lead;
    if windup_left > 1.0e-4 {
        return None;
    }
    let flight_left = (t.flight_secs + windup_left.min(0.0)).max(0.0);
    let total = SMOKE_THROW_FLIGHT_SECS.max(t.flight_secs).max(1.0e-3);
    let p = (1.0 - flight_left / total).clamp(0.0, 1.0);
    let (fx, fz) = t.from;
    let (tx, tz) = t.target;
    let dist = ((tx - fx).powi(2) + (tz - fz).powi(2)).sqrt();
    let apex = (dist * 0.22).clamp(1.2, 5.0);
    let lift = SMOKE_THROW_HAND_M * (1.0 - p) + 4.0 * apex * p * (1.0 - p);
    Some((fx + (tx - fx) * p, fz + (tz - fz) * p, lift, p))
}

/// The retail grenade body a smoke canister flies as, by the thrower's army.
pub fn smoke_canister_model(faction: Option<Faction>) -> OrdnanceModel {
    match faction {
        Some(Faction::Soviet) => OrdnanceModel::Rg42,
        Some(Faction::Wehrmacht | Faction::Okw) => OrdnanceModel::Stielgranate,
        Some(Faction::UsForces | Faction::British) | None => OrdnanceModel::Mk2,
    }
}

/// One drawn smoke canister: `(thrower, target x bits, target z bits)`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SmokeThrowVisual(pub SquadId, pub u32, pub u32);

impl SmokeThrowVisual {
    fn of(t: &SmokeThrow) -> Self {
        Self(t.squad_id, t.target.0.to_bits(), t.target.1.to_bits())
    }
}

/// Fallback body when the install has no retail grenade: a small grey canister.
#[derive(Default)]
pub(crate) struct SmokeCanisterFallback(Option<(Handle<Mesh>, Handle<StandardMaterial>)>);

/// Fly every smoke canister the sim has in the air; despawn the ones that landed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_smoke_throw_visuals(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    ordnance: Option<Res<OrdnanceArt>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut fallback: Local<SmokeCanisterFallback>,
    mut drawn: Query<(Entity, &SmokeThrowVisual, &mut Transform, &mut Visibility)>,
) {
    let lead = interp.as_deref().map_or(0.0, |i| i.ordnance_lead);
    let world = &sim.world;
    let viewer = crate::pov_team(sim.fog_pov);
    let spin = time.elapsed_secs() * 9.0;
    let poses: HashMap<SmokeThrowVisual, (&SmokeThrow, Option<(f32, f32, f32, f32)>)> = world
        .m75_smoke_throws()
        .iter()
        .map(|t| (SmokeThrowVisual::of(t), (t, smoke_throw_pose(t, lead))))
        .collect();
    let team_of = |t: &SmokeThrow| world.squads.get(&t.squad_id).map_or(u8::MAX, |s| s.team);
    let place = |t: &SmokeThrow, pose: Option<(f32, f32, f32, f32)>, tf: &mut Transform| -> bool {
        let Some((x, z, lift, p)) = pose else {
            return false;
        };
        let y = world.height_at(x, z) + lift;
        tf.translation = Vec3::new(x, y, z);
        let dir = Vec3::new(t.target.0 - t.from.0, 0.0, t.target.1 - t.from.1).normalize_or(Vec3::Z);
        tf.rotation = Quat::from_rotation_arc(Vec3::NEG_Z, dir) * Quat::from_rotation_x(spin + p * 6.0);
        crate::projectile_seen(world, viewer, team_of(t), x, z)
    };
    let mut seen = HashSet::new();
    for (ent, key, mut tf, mut vis) in &mut drawn {
        let Some((t, pose)) = poses.get(key) else {
            commands.entity(ent).despawn_recursive();
            continue;
        };
        seen.insert(*key);
        let shown = place(t, *pose, &mut tf);
        vis.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (key, (t, pose)) in &poses {
        if seen.contains(key) {
            continue;
        }
        let faction = world
            .squads
            .get(&t.squad_id)
            .and_then(|s| world.players.get(s.owner as usize))
            .map(|p| p.faction);
        let part = ordnance.as_deref().and_then(|o| o.part(smoke_canister_model(faction)));
        let (mesh, material) = match part {
            Some(part) => (part.mesh.clone(), part.material.clone()),
            None => fallback
                .0
                .get_or_insert_with(|| {
                    (
                        meshes.add(Capsule3d::new(0.045, 0.12)),
                        materials.add(StandardMaterial {
                            base_color: Color::srgb(0.42, 0.44, 0.40),
                            perceptual_roughness: 0.7,
                            ..default()
                        }),
                    )
                })
                .clone(),
        };
        let mut tf = Transform::IDENTITY;
        let shown = place(t, *pose, &mut tf);
        if part.is_none() {
            tf.scale = Vec3::splat(ORDNANCE_DRAWN_SCALE);
        }
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            tf,
            if shown { Visibility::Inherited } else { Visibility::Hidden },
            *key,
            MapScopedEntity,
            bevy::pbr::NotShadowCaster,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::{ArmyStatsDb, MatchSetup, SquadRole};

    fn world() -> SimWorld {
        let setup = MatchSetup { seed: 7575, players: vec![(0, Faction::British), (1, Faction::Wehrmacht)] };
        SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup)
    }

    /// BUG-414: the chip shows the effective stance, cycles all four, and a right click
    /// hands the squad back to the player's default; Options steps the default.
    #[test]
    fn m75b_stance_chip_cycles_and_resets_the_selection() {
        let mut w = world();
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let sel = stance_selection(&w, 0, &HashSet::from([id]));
        assert_eq!(sel, vec![id]);
        assert_eq!(stance_chip_text(&w, &sel).as_deref(), Some("STANCE: Classic (default)"));
        let mut seen = Vec::new();
        for _ in 0..AttackStance::ALL.len() {
            let cmds = stance_cycle_commands(&w, &sel);
            assert_eq!(cmds.len(), 1);
            w.apply_commands(0, &cmds);
            seen.push(w.effective_attack_stance(id));
        }
        assert_eq!(
            seen,
            [AttackStance::SmartCloseIn, AttackStance::NoFowChase, AttackStance::StandGround, AttackStance::Classic]
        );
        assert_eq!(stance_chip_text(&w, &sel).as_deref(), Some("STANCE: Classic"), "its own stance now");
        w.apply_commands(0, &stance_reset_commands(&w, &sel));
        assert!(w.squads[&id].attack_stance.is_none());
        assert!(stance_reset_commands(&w, &sel).is_empty());
        // A mixed selection reads Mixed; enemies and the dead are never in it.
        let other = w.spawn_squad(0, SquadRole::LineInfantry).expect("another");
        w.apply_commands(
            0,
            &[SimCommand::SetSquadAttackStance { squad_id: other, stance: Some(AttackStance::StandGround) }],
        );
        let both = stance_selection(&w, 0, &HashSet::from([id, other]));
        assert_eq!(stance_chip_text(&w, &both).as_deref(), Some("STANCE: Mixed"));
        let enemy = w.spawn_squad(1, SquadRole::LineInfantry).expect("enemy");
        assert!(stance_selection(&w, 0, &HashSet::from([enemy])).is_empty());
        assert!(stance_chip_text(&w, &[]).is_none());

        // Options: the default steps without wrapping on the arrows, wraps on a click.
        let mut o = crate::lobby::GameOptions::default();
        let row = crate::lobby::OptionsRow::DefaultAttackStance;
        assert!(crate::lobby::OptionsRow::ALL.contains(&row));
        assert_eq!(o.value_text(row), "Classic");
        o.nudge(row, -1);
        assert_eq!(o.attack_stance, AttackStance::Classic);
        o.nudge(row, 9);
        assert_eq!(o.attack_stance, AttackStance::StandGround);
        o.toggle(row);
        assert_eq!(o.attack_stance, AttackStance::Classic);
    }

    /// BUG-414: the default stance is sent once when Options and the sim differ.
    #[test]
    fn m75b_default_stance_is_sent_once_when_options_and_sim_differ() {
        let mut w = world();
        assert_eq!(attack_stance_sync_command(&w, 0, AttackStance::Classic, None), None);
        let want = AttackStance::StandGround;
        let cmd = attack_stance_sync_command(&w, 0, want, None);
        assert_eq!(cmd, Some(SimCommand::SetAttackStance { stance: want }));
        assert_eq!(attack_stance_sync_command(&w, 0, want, Some((want, w.tick))), None, "not twice");
        w.apply_commands(0, &[cmd.unwrap()]);
        assert_eq!(w.players[0].attack_stance, want);
        assert_eq!(attack_stance_sync_command(&w, 0, want, None), None);
        assert!(attack_stance_sync_command(&w, 9, want, None).is_none(), "no such seat");
    }

    /// BUG-410: a canister stays in the hand through its wind-up, then flies from the hand
    /// to the target, led by the render time since the last tick.
    #[test]
    fn m75b_smoke_canister_flies_from_the_hand_to_the_target() {
        let t = SmokeThrow {
            squad_id: 1,
            from: (0.0, 0.0),
            target: (20.0, 0.0),
            windup_secs: 0.5,
            flight_secs: SMOKE_THROW_FLIGHT_SECS,
            radius: 6.0,
            duration_secs: 20.0,
        };
        assert!(smoke_throw_pose(&t, 0.0).is_none(), "in the hand");
        assert!(smoke_throw_pose(&t, 0.4).is_none());
        let (x, _, lift, p) = smoke_throw_pose(&t, 0.5).expect("just thrown");
        assert!(x.abs() < 1e-3 && (lift - SMOKE_THROW_HAND_M).abs() < 1e-3 && p.abs() < 1e-3);
        let mut flying = t;
        flying.windup_secs = 0.0;
        let mut last = -1.0;
        for step in 0..=6 {
            flying.flight_secs = SMOKE_THROW_FLIGHT_SECS - step as f32 * 0.125;
            let (x, z, lift, p) = smoke_throw_pose(&flying, 0.0).expect("in flight");
            assert!(x > last && z.abs() < 1e-4, "{step}: moves on toward the target");
            assert!(lift >= 0.0);
            last = x;
            if step == 3 {
                assert!(lift > SMOKE_THROW_HAND_M, "arcs above the hand mid-flight: {lift}");
                assert!((p - 0.5).abs() < 1e-3);
            }
        }
        // The sub-tick lead moves it on smoothly between two ticks.
        flying.flight_secs = 0.5;
        let (a, ..) = smoke_throw_pose(&flying, 0.0).unwrap();
        let (b, ..) = smoke_throw_pose(&flying, 0.06).unwrap();
        let (c, ..) = smoke_throw_pose(&SmokeThrow { flight_secs: 0.375, ..flying }, 0.0).unwrap();
        assert!(a < b && b < c, "{a} < {b} < {c}");
        assert_eq!(smoke_canister_model(Some(Faction::Wehrmacht)), OrdnanceModel::Stielgranate);
        assert_eq!(smoke_canister_model(Some(Faction::British)), OrdnanceModel::Mk2);
    }

    fn slit_trench(w: &mut SimWorld, id: u32, team: u8, build_progress: f32) {
        use poz2_sim::{BunkerUpgrade, FieldDefense, FieldDefenseKind};
        w.field_defenses.push(FieldDefense {
            id,
            owner: team,
            team,
            faction: Faction::British,
            kind: FieldDefenseKind::SlitTrench,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            hp: 600.0,
            max_hp: 600.0,
            build_progress,
            build_time_secs: 5.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
    }

    /// BUG-411: a right click on a finished friendly slit trench seats one selected
    /// infantry or machine-gun squad (`GarrisonFightingPosition`) and shows the load cursor;
    /// an unfinished or enemy trench, a vehicle or a mortar does not.
    #[test]
    fn m75b_right_click_on_a_slit_trench_seats_a_squad() {
        use crate::input::{fighting_position_at, fighting_position_click};
        let mut w = world();
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let mg = w.spawn_squad(0, SquadRole::MachineGun).expect("a Vickers");
        let mortar = w.spawn_squad(0, SquadRole::Mortar).expect("a mortar");
        for id in [inf, mg, mortar] {
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (0.0, -10.0);
        }
        slit_trench(&mut w, 9101, 0, 0.5);
        assert!(fighting_position_click(&w, 0, &[inf], 0.0, 0.0).is_none(), "still being dug");
        w.field_defenses[0].build_progress = 1.0;
        assert!(w.is_garrisonable_position(9101));
        // Anywhere along the dug trench, not only its middle; not far off it.
        for (x, z) in [(0.0, 0.0), (3.5, 0.5), (-3.5, -0.5)] {
            let along = fighting_position_click(&w, 0, &[inf], x, z);
            assert!(along.is_some(), "a click at ({x}, {z}) on the trench");
        }
        assert!(fighting_position_click(&w, 0, &[inf], 0.0, 9.0).is_none());
        let (_, _, cmd) = fighting_position_click(&w, 0, &[mortar, inf], 0.0, 0.0).unwrap();
        assert_eq!(cmd, SimCommand::GarrisonFightingPosition { squad_id: inf, defense_id: 9101 });
        let (_, _, cmd) = fighting_position_click(&w, 0, &[mg], 0.0, 0.0).unwrap();
        assert_eq!(cmd, SimCommand::GarrisonFightingPosition { squad_id: mg, defense_id: 9101 }, "the MG too");
        assert!(fighting_position_click(&w, 0, &[mortar], 0.0, 0.0).is_none(), "no mortar");
        assert!(fighting_position_at(&w, 0, &HashSet::from([mortar]), 0.0, 0.0).is_none(), "no load cursor");
        assert!(fighting_position_at(&w, 1, &HashSet::new(), 0.0, 0.0).is_none(), "not the enemy's");
        // The sim takes the order and seats the squad; then the trench is full to others.
        w.apply_commands(0, &[cmd]);
        for _ in 0..(10 * poz2_sim::SIM_TICK_HZ) {
            w.step();
        }
        assert!(w.in_fighting_position(mg), "seated");
        assert!(fighting_position_at(&w, 0, &HashSet::from([inf]), 0.0, 0.0).is_none(), "full");
        let held = fighting_position_click(&w, 0, &[inf, mg], 0.0, 0.0).unwrap();
        assert_eq!(held.2.squad_id(), Some(mg), "the squad already in it keeps it");
    }

    /// BUG-406: commandos still inside a building hold hidden slots past `models`; each one
    /// the sim lets out starts at the door, and the door is forgotten once all are out.
    #[test]
    fn m75b_commandos_step_out_of_the_door_one_at_a_time() {
        use poz2_sim::{CommanderAbilityKind, RETAIL_COMMANDERS, WORLD_BUILDING_HP, WorldBuilding};
        let mut w = world();
        let (bx, bz, br) = (-30.0, 40.0, 5.0);
        w.world_buildings.push(WorldBuilding {
            id: 7001,
            entity_id: 7001,
            x: bx,
            z: bz,
            radius: br,
            hp: WORLD_BUILDING_HP,
            max_hp: WORLD_BUILDING_HP,
            occupant: None,
            destroyed: false,
            num_slots: 6,
            num_squad_slots: 1,
            percent_unload_on_death: 0.0,
            ..Default::default()
        });
        for p in &mut w.players {
            p.resources.manpower = 5000.0;
            p.resources.munitions = 2000.0;
            p.resources.fuel = 2000.0;
            p.popcap_max = 500;
        }
        let commander = RETAIL_COMMANDERS.iter().find(|c| c.name == "Commando Regiment").unwrap();
        w.set_player_retail_commanders(0, [Some(commander.server_id), None, None]);
        w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: commander.server_id }]);
        let slot = commander
            .abilities
            .iter()
            .position(|a| a.sim_kind == Some(CommanderAbilityKind::CallInCommandos))
            .unwrap() as u8;
        let before: HashSet<SquadId> = w.squads.keys().copied().collect();
        // Fire the call-in directly (a fresh match has no command points yet).
        w.execute_doctrine(0, commander.doctrine()[slot as usize], bx, bz + 10.0);
        let cid = *w.squads.keys().find(|id| !before.contains(id)).expect("the commandos");
        assert_eq!(w.m75_soldiers_inside(cid), 2);
        let mut doors = HashMap::new();
        let seeds = building_exit_seeds(&w, &mut doors);
        let door = Vec2::new(w.squads[&cid].x, w.squads[&cid].z);
        assert_eq!(seeds, vec![((cid, 1), door), ((cid, 2), door)], "two hidden slots wait at the door");
        // The squad walks off; the door stays where they came out.
        w.squads.get_mut(&cid).unwrap().x += 6.0;
        let mut out = 1;
        for _ in 0..(2 * poz2_sim::SIM_TICK_HZ) {
            w.step();
            let seeds = building_exit_seeds(&w, &mut doors);
            let models = w.squads[&cid].models;
            assert!(models >= out, "never fewer out");
            out = models;
            assert!(seeds.iter().all(|((id, slot), at)| *id == cid && *slot >= models as usize && *at == door));
        }
        assert_eq!(w.squads[&cid].models, 3);
        assert!(building_exit_seeds(&w, &mut doors).is_empty());
        assert!(doors.is_empty(), "the door is forgotten once all are out");
    }
}
