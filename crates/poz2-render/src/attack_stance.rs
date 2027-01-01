//! Attack stances (BUG-414). A stance chip beside the selected unit's name shows the selected
//! squads' `SimWorld::effective_attack_stance` and cycles it
//! (`SimCommand::SetSquadAttackStance`); a right click hands the selection back to the
//! player's defaults. Options sets those for each kind of unit
//! (`SimCommand::SetClassAttackStance`), sent like Auto-Vault; a kind without one is Classic.
//! What the four stances do ([`STANCE_GUIDE`]) stands under those rows and in the chip's
//! tooltip.

use std::collections::{BTreeMap, HashSet};

use bevy::prelude::*;
use poz2_sim::{AttackStance, PlayerId, SimCommand, SimWorld, SquadId, StanceUnitClass};

use crate::SimResource;
use crate::ui_button::{Button, Interaction};
use crate::input::PlayerControlState;

/// What each stance does, in a sentence a new player understands.
pub const STANCE_GUIDE: [(AttackStance, &str); 4] = [
    (
        AttackStance::Classic,
        "Retail CoH2: fires in range, moves up if out of range, chases retreating targets.",
    ),
    (AttackStance::SmartCloseIn, "Advances to the weapon's best mid-range, then holds and fires."),
    (AttackStance::NoFowChase, "Like Classic, but stops instead of chasing enemies into fog of war."),
    (AttackStance::StandGround, "Never moves for attack orders: fires only when already in range."),
];

/// Who the "SMG / CQC Infantry" preset is for ([`poz2_sim::StanceUnitClass::CloseInfantry`]).
pub(crate) const CLOSE_INFANTRY_GUIDE: (&str, &str) =
    ("SMG / CQC", "Squads whose weapons hit hardest up close, upgrades included.");

/// The guide, a line for each stance.
pub(crate) fn spawn_stance_guide(p: &mut ChildSpawnerCommands<'_>) {
    for (stance, what) in STANCE_GUIDE {
        let font = TextFont { font_size: FontSize::Px(14.0), ..default() };
        p.spawn((
            Text::new(format!("{}: ", stance.label())),
            font.clone(),
            TextColor(Color::srgb(0.95, 0.86, 0.55)),
            Pickable::IGNORE,
        ))
        .with_child((TextSpan::new(what), font, TextColor(Color::srgb(0.84, 0.85, 0.84))));
    }
}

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

/// The chip's caption for `squads`: `STANCE: Classic` for a stance of their own,
/// `(class)` after one from the player's default for that kind of unit and `(default)`
/// after the one for every unit; `STANCE: Mixed` when they differ; `None` hides the chip.
pub fn stance_chip_text(world: &SimWorld, squads: &[SquadId]) -> Option<String> {
    let first = *squads.first()?;
    let stance = world.effective_attack_stance(first);
    if squads.iter().any(|id| world.effective_attack_stance(*id) != stance) {
        return Some("STANCE: Mixed".to_string());
    }
    let any = |test: &dyn Fn(&poz2_sim::Squad) -> bool| squads.iter().filter_map(|id| world.squads.get(id)).any(test);
    let of_class = |s: &poz2_sim::Squad| {
        let player = world.players.get(usize::from(s.owner));
        player.is_some_and(|p| p.class_attack_stances.contains_key(&StanceUnitClass::of_squad(s)))
    };
    let from = if any(&|s| s.attack_stance.is_some()) {
        ""
    } else if any(&of_class) {
        " (class)"
    } else {
        " (default)"
    };
    Some(format!("STANCE: {}{from}", stance.label()))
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

/// A right click on the chip: squads with their own stance follow their kind's, or the
/// player's, again.
pub fn stance_reset_commands(world: &SimWorld, squads: &[SquadId]) -> Vec<SimCommand> {
    squads
        .iter()
        .filter(|id| world.squads.get(id).is_some_and(|s| s.attack_stance.is_some()))
        .map(|&squad_id| SimCommand::SetSquadAttackStance { squad_id, stance: None })
        .collect()
}

/// Ticks (8 Hz) before an unanswered `SetAttackStance` is sent again.
pub const ATTACK_STANCE_RESEND_TICKS: u64 = 24;

/// The `SimCommand::SetAttackStance` the local seat needs so the sim follows `want`, or `None` when it already does (Classic, the default, sends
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

/// The per-class defaults of Options, as last sent and when.
pub type SentClassStances = Option<(BTreeMap<StanceUnitClass, AttackStance>, u64)>;

/// The `SimCommand::SetClassAttackStance`s the local seat needs so the sim's per-class
/// defaults match Options; one Options leaves on Classic is cleared. They are
/// repeated as [`attack_stance_sync_command`] is.
pub fn class_stance_sync_commands(
    world: &SimWorld,
    pid: PlayerId,
    want: &BTreeMap<StanceUnitClass, AttackStance>,
    last_sent: &SentClassStances,
) -> Vec<SimCommand> {
    let Some(player) = world.players.get(usize::from(pid)) else { return Vec::new() };
    let on_the_way = |(sent, at): &(BTreeMap<_, _>, u64)| {
        sent == want && (*at..*at + ATTACK_STANCE_RESEND_TICKS).contains(&world.tick)
    };
    if last_sent.as_ref().is_some_and(on_the_way) {
        return Vec::new();
    }
    StanceUnitClass::ALL
        .into_iter()
        .filter(|class| player.class_attack_stances.get(class) != want.get(class))
        .map(|class| SimCommand::SetClassAttackStance { class, stance: want.get(&class).copied() })
        .collect()
}

/// Keep the sim's player stances in step with Options: the default one and the classes'.
pub(crate) fn sync_attack_stance_option(
    options: Option<Res<crate::lobby::GameOptions>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    mut sim: ResMut<SimResource>,
    mut last_sent: Local<Option<(AttackStance, u64)>>,
    mut last_classes: Local<SentClassStances>,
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
    let want = options.as_deref().map_or_else(BTreeMap::new, crate::lobby::GameOptions::stance_defaults);
    let cmds = class_stance_sync_commands(&sim.world, pid, &want, &last_classes);
    if !cmds.is_empty() {
        *last_classes = Some((want, sim.world.tick));
        sim.issue_local_commands(&cmds);
    }
}

/// The stance chip (a button on the selected unit's card, beside its name).
#[derive(Component)]
pub struct AttackStanceChip;

/// The chip's caption.
#[derive(Component)]
pub struct AttackStanceChipText;

/// The guide over the chip while the pointer is on it.
#[derive(Component)]
pub(crate) struct StanceTooltip;

/// Width (px) of the tooltip.
const STANCE_TOOLTIP_W: f32 = 420.0;

/// The [`STANCE_GUIDE`] over the hovered chip, clear of the window's edges.
pub(crate) fn show_stance_tooltip(
    mut commands: Commands,
    scale: Res<UiScale>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    chips: Query<(&Interaction, &Node, &ComputedNode, &UiGlobalTransform), With<AttackStanceChip>>,
    shown: Query<Entity, With<StanceTooltip>>,
) {
    let hovered = chips.iter().find(|(i, node, ..)| **i != Interaction::None && node.display != Display::None);
    let Some(((_, _, chip, at), window)) = hovered.zip(windows.single().ok()) else {
        shown.iter().for_each(|e| commands.entity(e).despawn());
        return;
    };
    if !shown.is_empty() {
        return;
    }
    let screen = window.size() / scale.0;
    let rect = Rect::from_center_size(at.translation, chip.size());
    let rect = Rect { min: rect.min * chip.inverse_scale_factor(), max: rect.max * chip.inverse_scale_factor() };
    commands
        .spawn((
            StanceTooltip,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(rect.min.x.min(screen.x - STANCE_TOOLTIP_W - 6.0).max(6.0)),
                bottom: Val::Px((screen.y - rect.min.y + 6.0).max(6.0)),
                width: Val::Px(STANCE_TOOLTIP_W),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.06, 0.07, 0.97)),
            BorderColor::all(Color::srgba(0.78, 0.66, 0.36, 0.9)),
            GlobalZIndex(crate::command_tooltip::COMMAND_TOOLTIP_Z),
            Pickable::IGNORE,
        ))
        .with_children(|p| {
            spawn_stance_guide(p);
            p.spawn((
                Text::new("Click: next stance. Right-click: back to the default in Options."),
                TextFont { font_size: FontSize::Px(13.0), ..default() },
                TextColor(Color::srgb(0.74, 0.76, 0.76)),
                Pickable::IGNORE,
            ));
        });
}

/// Chip colours: idle, hovered.
const STANCE_CHIP_BG: Color = Color::srgba(0.10, 0.12, 0.14, 0.92);
const STANCE_CHIP_HOVER_BG: Color = Color::srgba(0.20, 0.23, 0.26, 0.96);

/// Spawn the (hidden) stance chip at the end of the selected unit's header line. It never
/// makes that line higher.
pub(crate) fn spawn_attack_stance_chip(header: &mut ChildSpawnerCommands) {
    header
        .spawn((
            Button,
            AttackStanceChip,
            Node {
                padding: UiRect::axes(Val::Px(6.0), Val::Px(0.0)),
                border: UiRect::all(Val::Px(1.0)),
                flex_shrink: 0.0,
                display: Display::None,
                ..default()
            },
            BackgroundColor(STANCE_CHIP_BG),
            BorderColor::all(Color::srgba(0.78, 0.66, 0.36, 0.9)),
        ))
        .with_child((
            Text::new(""),
            TextFont { font_size: FontSize::Px(13.0), ..default() },
            TextLayout::no_wrap(),
            TextColor(Color::srgb(0.95, 0.86, 0.55)),
            AttackStanceChipText,
            Pickable::IGNORE,
        ));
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
    mut sfx: MessageWriter<crate::audio::GameSfx>,
    mut chip_q: Query<(&Interaction, &mut Node, &mut BackgroundColor), With<AttackStanceChip>>,
    pressed_q: Query<&Interaction, (With<AttackStanceChip>, Changed<Interaction>)>,
    mut text_q: Query<&mut Text, With<AttackStanceChipText>>,
) {
    let in_match = !lobby.as_deref().is_some_and(|l| l.open) && !crate::replay_playback_active();
    let frozen = pause.as_deref().is_some_and(|p| p.open || p.input_frozen);
    let pid = sim.local_player_id;
    let squads = if in_match { stance_selection(&sim.world, pid, &ctrl.selected) } else { Vec::new() };
    let caption = stance_chip_text(&sim.world, &squads);
    let Ok((interaction, mut node, mut bg)) = chip_q.single_mut() else {
        return;
    };
    let display = if caption.is_some() && !frozen { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
    if let (Some(caption), Ok(mut text)) = (caption.as_deref(), text_q.single_mut())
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
        sfx.write(crate::audio::GameSfx::UiClick);
        sim.issue_player_commands(&cmds);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::ui_button::Interaction;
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
    }

    /// The tooltip over the chip explains all four stances and stays in the window.
    #[test]
    fn the_chip_explains_the_stances_on_hover() {
        use crate::ui_chrome_tests::{rect_of, spawn_screen, ui_app, with};
        assert_eq!(STANCE_GUIDE.map(|(stance, _)| stance), AttackStance::ALL);
        for (w, h) in [(1280.0, 720.0), (3840.0, 2160.0)] {
            let mut app = ui_app(w, h);
            app.add_systems(Update, show_stance_tooltip);
            spawn_screen(&mut app, |commands, _| {
                let corner = Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(4.0),
                    bottom: Val::Px(200.0),
                    ..default()
                };
                commands.spawn(corner).with_children(spawn_attack_stance_chip);
            });
            let chip = with::<AttackStanceChip>(&mut app)[0];
            app.world_mut().get_mut::<Node>(chip).unwrap().display = Display::Flex;
            (0..3).for_each(|_| app.update());
            assert!(with::<StanceTooltip>(&mut app).is_empty());
            app.world_mut().entity_mut(chip).insert(Interaction::Hovered);
            app.world_mut().run_schedule(Update);
            let tip = with::<StanceTooltip>(&mut app)[0];
            // Laid out, without the focus pass that finds no cursor on the chip.
            (0..2).for_each(|_| app.world_mut().run_schedule(PostUpdate));
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let (tip, chip) = (rect_of(app.world(), tip).unwrap(), rect_of(app.world(), chip).unwrap());
            assert!(Rect::new(0.0, 0.0, w * k, h * k).contains(tip.min) && tip.max.x <= w * k, "{w}x{h}: {tip:?}");
            assert!(tip.max.y <= chip.min.y, "{w}x{h}: {tip:?} over {chip:?}");
        }
    }

    /// A squad follows its own stance, else its kind's default, else the player's, and the
    /// chip says which; a right click goes back to the kind's.
    #[test]
    fn the_chip_names_where_the_stance_comes_from() {
        let mut w = world();
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let tank = w.spawn_squad(0, SquadRole::LightTank).expect("a tank");
        let class = StanceUnitClass::of_squad(&w.squads[&id]);
        assert_eq!(class, StanceUnitClass::Infantry);
        w.apply_commands(0, &[SimCommand::SetClassAttackStance { class, stance: Some(AttackStance::StandGround) }]);
        assert_eq!(stance_chip_text(&w, &[id]).as_deref(), Some("STANCE: Stand ground (class)"));
        assert_eq!(stance_chip_text(&w, &[tank]).as_deref(), Some("STANCE: Classic (default)"));
        w.apply_commands(0, &stance_cycle_commands(&w, &[id]));
        assert_eq!(stance_chip_text(&w, &[id]).as_deref(), Some("STANCE: Classic"));
        w.apply_commands(0, &stance_reset_commands(&w, &[id]));
        assert_eq!(stance_chip_text(&w, &[id]).as_deref(), Some("STANCE: Stand ground (class)"));
    }

    /// Options: each kind of unit steps through the four stances, and what is chosen reaches
    /// the sim once.
    #[test]
    fn class_defaults_from_options_reach_the_sim_once_and_clear_again() {
        use crate::lobby::{GameOptions, OptionsRow};
        let row = OptionsRow::ClassAttackStance(StanceUnitClass::Tank);
        assert!(StanceUnitClass::ALL.iter().all(|c| OptionsRow::ALL.contains(&OptionsRow::ClassAttackStance(*c))));
        let mut o = GameOptions::default();
        assert_eq!(o.value_text(row), "Classic");
        o.nudge(row, -1);
        assert!(o.class_attack_stances.is_empty(), "the arrows do not wrap");
        o.nudge(row, 1);
        assert_eq!(o.value_text(row), "Smart close-in");
        assert_eq!(o.attack_stance, AttackStance::Classic);

        let mut w = world();
        let want = o.class_attack_stances.clone();
        let cmds = class_stance_sync_commands(&w, 0, &want, &None);
        let tank = |stance| SimCommand::SetClassAttackStance { class: StanceUnitClass::Tank, stance };
        assert_eq!(cmds, [tank(Some(AttackStance::SmartCloseIn))]);
        assert!(class_stance_sync_commands(&w, 0, &want, &Some((want.clone(), w.tick))).is_empty(), "not twice");
        w.apply_commands(0, &cmds);
        assert_eq!(w.players[0].class_attack_stances, want);
        assert!(class_stance_sync_commands(&w, 0, &want, &None).is_empty());
        assert!(class_stance_sync_commands(&w, 9, &want, &None).is_empty(), "no such seat");
        // Back to Classic, even right after the first was sent.
        o.nudge(row, -9);
        assert_eq!(o.value_text(row), "Classic");
        let sent = Some((want, w.tick));
        assert_eq!(class_stance_sync_commands(&w, 0, &o.class_attack_stances, &sent), [tank(None)]);
        // A click cycles all four.
        for _ in 0..4 {
            o.toggle(row);
        }
        assert_eq!(o, GameOptions::default());
    }

    /// The defaults go out in a match, not in the lobby.
    #[test]
    fn a_match_start_sends_the_class_defaults() {
        let mut app = App::new();
        let mut options = crate::lobby::GameOptions::default();
        options.class_attack_stances.insert(StanceUnitClass::Infantry, AttackStance::NoFowChase);
        let mut lobby = crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = true;
        app.insert_resource(options.clone())
            .insert_resource(lobby)
            .insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world()))
            .add_systems(Update, sync_attack_stance_option);
        let sent = |app: &App| app.world().resource::<SimResource>().world.players[0].class_attack_stances.clone();
        app.update();
        assert!(sent(&app).is_empty());
        app.world_mut().resource_mut::<crate::lobby::LobbyState>().open = false;
        app.update();
        assert_eq!(sent(&app), options.stance_defaults());
        assert_eq!(sent(&app).get(&StanceUnitClass::CloseInfantry), Some(&AttackStance::SmartCloseIn));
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
