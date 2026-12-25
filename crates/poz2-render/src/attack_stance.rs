//! Attack stances (BUG-414). A stance chip above the command card shows the selected squads'
//! `SimWorld::effective_attack_stance` and cycles it (`SimCommand::SetSquadAttackStance`); a
//! right click hands the selection back to the player's default. Options → Default Attack
//! Stance sets that default (`SimCommand::SetAttackStance`), sent like Auto-Vault.

use std::collections::HashSet;

use bevy::prelude::*;
use poz2_sim::combat::attack_stance::AttackStance;
use poz2_sim::{PlayerId, SimCommand, SimWorld, SquadId};

use crate::SimResource;
use crate::input::PlayerControlState;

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
    crate::command_tooltip::command_tooltip_bottom_px() + 4.0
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, SquadRole};

    pub(crate) fn world() -> SimWorld {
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
}
