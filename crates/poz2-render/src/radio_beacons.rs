//! Radio beacons: selecting one, its card, and who sees it.
//!
//! - BUG-259: a friendly radio beacon is click-selectable; its card shows HP, camouflage,
//!   **Scuttle Beacon (5 s)** (`SimCommand::ScuttleBeacon`) and, while the countdown runs,
//!   **Cancel Scuttle** (`SimCommand::CancelScuttleBeacon`) over a live countdown bar
//!   (`SimWorld::beacon_scuttle_remaining`). The Pathfinder beacon tile reads `x/3`, greys
//!   out at the cap (`SimWorld::beacon_limit_reached`) and the sim's refusal
//!   (`M68State::last_beacon_refusal`) flashes the retail "Beacon limit reached (3/3)".
//! - BUG-264: enemies see a beacon only once it is uncovered
//!   (`SimWorld::is_beacon_visible_to_team`); a friendly camouflaged beacon
//!   (`SimWorld::is_beacon_camouflaged`) draws at the retail camo alpha (0.42).

use bevy::prelude::*;
use poz2_sim::abilities::radio_beacons::{
    BEACON_LIMIT_MESSAGE, BEACON_SCUTTLE_SECS, MAX_BEACONS_PER_PLAYER,
};
use poz2_sim::{PlayerId, RadioBeacon, SimCommand, SimWorld};

use crate::SimResource;
use crate::audio::GameSfx;
use crate::ui_button::{Button, Interaction};
use crate::input::PlayerControlState;

/// A left click within this of a beacon's centre (m) selects it.
pub const BEACON_CLICK_RADIUS_M: f32 = 2.5;

// =======================================================================================
// Selection
// =======================================================================================

/// The local player's live beacon nearest `(x, z)` within [`BEACON_CLICK_RADIUS_M`].
pub fn own_beacon_at(world: &SimWorld, pid: PlayerId, x: f32, z: f32) -> Option<&RadioBeacon> {
    let r2 = BEACON_CLICK_RADIUS_M * BEACON_CLICK_RADIUS_M;
    world
        .radio_beacons
        .iter()
        .filter(|b| b.owner == pid && b.hp > 0.0)
        .map(|b| (b, (b.x - x).powi(2) + (b.z - z).powi(2)))
        .filter(|&(_, d2)| d2 <= r2)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
        .map(|(b, _)| b)
}

/// Select beacon `id` alone: every other selection (squads, building, defense, downed
/// weapon, house, enemy inspection) and armed order drops out.
pub fn select_beacon(ctrl: &mut PlayerControlState, id: u32) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
    ctrl.arm_radio_beacon = false;
    ctrl.arm_building_rally = false;
    crate::input::clear_enemy_inspection(ctrl);
    ctrl.selected_beacon = Some(id);
    ctrl.human_playing_team0 = true;
}

/// The selected beacon, when it is the local player's and still stands.
pub fn selected_own_beacon<'a>(
    world: &'a SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
) -> Option<&'a RadioBeacon> {
    let id = ctrl.selected_beacon?;
    world.radio_beacons.iter().find(|b| b.id == id && b.owner == pid && b.hp > 0.0)
}

// =======================================================================================
// The beacon card
// =======================================================================================

/// What the selected beacon's card shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeaconCardView {
    pub id: u32,
    pub hp: f32,
    pub max_hp: f32,
    /// 0 .. 1 while the Pathfinders plant it.
    pub built_progress: f32,
    /// Hidden from enemies now (`SimWorld::is_beacon_camouflaged`).
    pub camouflaged: bool,
    /// Seconds left on a running scuttle countdown.
    pub scuttle_left: Option<f32>,
    /// Beacons the owner holds, of [`MAX_BEACONS_PER_PLAYER`].
    pub count: usize,
}

/// The card of the selected own beacon, if one is selected.
pub fn beacon_card_view(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Option<BeaconCardView> {
    let b = selected_own_beacon(world, pid, ctrl)?;
    Some(BeaconCardView {
        id: b.id,
        hp: b.hp,
        max_hp: b.max_hp,
        built_progress: b.built_progress.clamp(0.0, 1.0),
        camouflaged: world.is_beacon_camouflaged(b.id),
        scuttle_left: world.beacon_scuttle_remaining(b.id),
        count: world.beacon_count(pid),
    })
}

/// The card's title line.
pub fn beacon_card_title(view: &BeaconCardView) -> String {
    format!("Radio Beacon ({}/{})", view.count, MAX_BEACONS_PER_PLAYER)
}

/// The card's status line: HP, camouflage and planting or scuttle state.
pub fn beacon_card_status(view: &BeaconCardView) -> String {
    let camo = if view.camouflaged {
        "Camouflaged: hidden from enemies"
    } else {
        "Revealed: enemies can see it"
    };
    let mut s = format!("HP {:.0}/{:.0} \u{00B7} {camo}", view.hp.max(0.0).ceil(), view.max_hp);
    if view.built_progress < 1.0 {
        s.push_str(&format!(" \u{00B7} Planting {:.0}%", view.built_progress * 100.0));
    }
    if let Some(left) = view.scuttle_left {
        s.push_str(&format!("\nScuttling in {:.1} s", left.max(0.0)));
    }
    s
}

/// Share of the scuttle countdown still to run (1 = just ordered), while one runs.
pub fn beacon_scuttle_bar_fraction(view: &BeaconCardView) -> Option<f32> {
    view.scuttle_left.map(|left| (left / BEACON_SCUTTLE_SECS).clamp(0.0, 1.0))
}

/// A button of the beacon card.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconCardButton {
    /// `SimCommand::ScuttleBeacon`: shown while no countdown runs.
    Scuttle,
    /// `SimCommand::CancelScuttleBeacon`: shown while the countdown runs.
    CancelScuttle,
}

/// The words of a [`BeaconCardButton`], which name its live key.
#[derive(Component, Debug, Clone, Copy)]
pub struct BeaconButtonText(BeaconCardButton);

/// Label of the scuttle button.
pub const SCUTTLE_BEACON_LABEL: &str = "Scuttle Beacon (5 s)";
/// Label of the cancel button.
pub const CANCEL_SCUTTLE_LABEL: &str = "Cancel Scuttle";

/// What `button` reads now; `None` hides it.
pub fn beacon_card_button_label(view: &BeaconCardView, button: BeaconCardButton) -> Option<&'static str> {
    match (button, view.scuttle_left.is_some()) {
        (BeaconCardButton::Scuttle, false) => Some(SCUTTLE_BEACON_LABEL),
        (BeaconCardButton::CancelScuttle, true) => Some(CANCEL_SCUTTLE_LABEL),
        _ => None,
    }
}

/// The order a press of `button` sends for the selected beacon.
pub fn beacon_card_command(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    button: BeaconCardButton,
) -> Option<SimCommand> {
    let view = beacon_card_view(world, pid, ctrl)?;
    beacon_card_button_label(&view, button)?;
    Some(match button {
        BeaconCardButton::Scuttle => SimCommand::ScuttleBeacon { beacon_id: view.id },
        BeaconCardButton::CancelScuttle => SimCommand::CancelScuttleBeacon { beacon_id: view.id },
    })
}

/// `[Delete]` on a selected beacon: start the scuttle, or cancel the running one.
pub fn beacon_delete_key_command(world: &SimWorld, pid: PlayerId, selected_beacon: Option<u32>) -> Option<SimCommand> {
    let ctrl = PlayerControlState { selected_beacon, ..Default::default() };
    beacon_card_command(world, pid, &ctrl, BeaconCardButton::Scuttle)
        .or_else(|| beacon_card_command(world, pid, &ctrl, BeaconCardButton::CancelScuttle))
}

// =======================================================================================
// The Pathfinder beacon tile: x/3 and the cap
// =======================================================================================

/// The beacon tile's count badge (`2/3`) and whether the army is at the cap.
pub fn beacon_tile_count(world: &SimWorld, pid: PlayerId) -> (String, bool) {
    (
        format!("{}/{}", world.beacon_count(pid), MAX_BEACONS_PER_PLAYER),
        world.beacon_limit_reached(pid),
    )
}

/// The tooltip line the beacon tile adds: the count, and at the cap the retail refusal.
pub fn beacon_tile_tooltip_line(world: &SimWorld, pid: PlayerId) -> String {
    let (count, full) = beacon_tile_count(world, pid);
    if full {
        format!("{BEACON_LIMIT_MESSAGE}: select a beacon and scuttle it to free a slot.")
    } else {
        format!("Beacons: {count}.")
    }
}

/// Whether the sim refused a beacon order of `pid` at the cap since `last_seen` (the tick
/// of the last refusal already flashed); updates `last_seen`.
pub fn take_new_beacon_refusal(world: &SimWorld, pid: PlayerId, last_seen: &mut Option<u64>) -> bool {
    match world.m68.last_beacon_refusal {
        Some((p, tick)) if p == pid && *last_seen != Some(tick) => {
            *last_seen = Some(tick);
            true
        }
        _ => false,
    }
}

// =======================================================================================
// BUG-264: who sees a beacon, and how
// =======================================================================================

/// Retail camouflage see-through alpha for a camouflaged friendly sniper, Pathfinder squad
/// or radio beacon (camo mines draw at 0.38).
pub const RETAIL_CAMO_ALPHA: f32 = 0.42;

/// Whether the viewer draws radio beacon `b` see-through: camouflaged (no enemy has it
/// revealed) and drawn at all, i.e. the viewer's own team or an observer. The live draw
/// reads the sim's camouflage API through [`crate::radio_beacons::beacon_render_alpha`].
#[cfg(test)]
pub fn beacon_draws_camouflaged(b: &poz2_sim::RadioBeacon, viewer: Option<u8>) -> bool {
    !b.revealed && viewer.is_none_or(|team| team == b.team)
}

/// How `viewer` draws beacon `b`: `None` hidden (an enemy beacon still camouflaged),
/// `Some(RETAIL_CAMO_ALPHA)` see-through (a friendly camouflaged beacon), `Some(1.0)`
/// solid. An observer (`None`) sees every beacon as its owner would.
pub fn beacon_render_alpha(world: &SimWorld, b: &RadioBeacon, viewer: Option<u8>) -> Option<f32> {
    let team = viewer.unwrap_or(b.team);
    if !world.is_beacon_visible_to_team(b.id, team) {
        return None;
    }
    let friendly = team == b.team;
    Some(if friendly && world.is_beacon_camouflaged(b.id) {
        crate::radio_beacons::RETAIL_CAMO_ALPHA
    } else {
        1.0
    })
}

// =======================================================================================
// The card's Bevy UI
// =======================================================================================

/// Root of the floating beacon card (above the M26 action bar).
#[derive(Component)]
pub struct BeaconCardRoot;

/// A text line of the beacon card.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconCardText {
    Title,
    Status,
}

/// The countdown bar's frame and its fill.
#[derive(Component)]
pub struct BeaconScuttleBarFrame;
#[derive(Component)]
pub struct BeaconScuttleBarFill;

const CARD_BG: Color = Color::srgba(0.10, 0.09, 0.07, 0.94);
const CARD_GOLD: Color = Color::srgb(245.0 / 255.0, 216.0 / 255.0, 10.0 / 255.0);
const CARD_RED: Color = Color::srgb(0.96, 0.24, 0.20);

fn spawn_beacon_card(commands: &mut Commands) {
    commands
        .spawn((
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                bottom: Val::Px(300.0),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-160.0)),
                width: Val::Px(320.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(CARD_GOLD),
            GlobalZIndex(5),
            BeaconCardRoot,
            crate::MapScopedEntity,
        ))
        .with_children(|card| {
            for (tag, size) in [(BeaconCardText::Title, 17.0), (BeaconCardText::Status, 14.0)] {
                card.spawn((
                    Text::new(""),
                    TextFont { font_size: FontSize::Px(size), ..default() },
                    TextColor(CARD_GOLD),
                    Pickable::IGNORE,
                    tag,
                ));
            }
            card.spawn((
                Node {
                    display: Display::None,
                    width: Val::Px(280.0),
                    height: Val::Px(8.0),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.7)),
                BorderColor::all(CARD_GOLD),
                Pickable::IGNORE,
                BeaconScuttleBarFrame,
            ))
            .with_children(|bar| {
                bar.spawn((
                    Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                    BackgroundColor(CARD_RED),
                    Pickable::IGNORE,
                    BeaconScuttleBarFill,
                ));
            });
            for button in [BeaconCardButton::Scuttle, BeaconCardButton::CancelScuttle] {
                card.spawn((
                    Button,
                    Node {
                        display: Display::None,
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    BackgroundColor(CARD_BG),
                    BorderColor::all(CARD_GOLD),
                    button,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new(match button {
                            BeaconCardButton::Scuttle => SCUTTLE_BEACON_LABEL,
                            BeaconCardButton::CancelScuttle => CANCEL_SCUTTLE_LABEL,
                        }),
                        TextFont { font_size: FontSize::Px(14.0), ..default() },
                        TextColor(CARD_GOLD),
                        Pickable::IGNORE,
                        BeaconButtonText(button),
                    ));
                });
            }
        });
}

/// Show and run the selected beacon's card, and flash the sim's cap refusal.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn handle_beacon_card(
    mut commands: Commands,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    mut sfx: MessageWriter<GameSfx>,
    mut last_refusal: Local<Option<u64>>,
    mut roots: Query<&mut Node, (With<BeaconCardRoot>, Without<BeaconCardButton>, Without<BeaconScuttleBarFrame>, Without<BeaconScuttleBarFill>)>,
    mut buttons: Query<(Ref<Interaction>, &BeaconCardButton, &mut Node), (Without<BeaconCardRoot>, Without<BeaconScuttleBarFrame>, Without<BeaconScuttleBarFill>)>,
    mut texts: Query<(&BeaconCardText, &mut Text), Without<BeaconButtonText>>,
    (mut labels, keybinds): (Query<(&BeaconButtonText, &mut Text), Without<BeaconCardText>>, Option<Res<crate::keybinds::KeybindConfig>>),
    mut bars: (
        Query<&mut Node, (With<BeaconScuttleBarFrame>, Without<BeaconCardRoot>, Without<BeaconCardButton>, Without<BeaconScuttleBarFill>)>,
        Query<&mut Node, (With<BeaconScuttleBarFill>, Without<BeaconCardRoot>, Without<BeaconCardButton>, Without<BeaconScuttleBarFrame>)>,
    ),
) {
    let pid = sim.local_player_id;
    if take_new_beacon_refusal(&sim.world, pid, &mut last_refusal) {
        ctrl.refusal_flash = Some((BEACON_LIMIT_MESSAGE, crate::input::TARGET_BLOCK_FLASH_SECS));
    }
    if roots.is_empty() {
        spawn_beacon_card(&mut commands);
        return;
    }
    let view = beacon_card_view(&sim.world, pid, &ctrl);
    let shown = if view.is_some() { Display::Flex } else { Display::None };
    for mut node in &mut roots {
        if node.display != shown {
            node.display = shown;
        }
    }
    let Some(view) = view else {
        return;
    };
    for (tag, mut text) in &mut texts {
        let want = match tag {
            BeaconCardText::Title => beacon_card_title(&view),
            BeaconCardText::Status => beacon_card_status(&view),
        };
        if text.0 != want {
            text.0 = want;
        }
    }
    for (tag, mut text) in &mut labels {
        let Some(words) = beacon_card_button_label(&view, tag.0) else { continue };
        let want = crate::keybinds::KeybindConfig::with_key(words, crate::keybinds::KeyAction::CancelProduction, keybinds.as_deref());
        if text.0 != want {
            text.0 = want;
        }
    }
    let frac = beacon_scuttle_bar_fraction(&view);
    for mut node in &mut bars.0 {
        let d = if frac.is_some() { Display::Flex } else { Display::None };
        if node.display != d {
            node.display = d;
        }
    }
    if let Some(f) = frac {
        for mut node in &mut bars.1 {
            node.width = Val::Percent(f * 100.0);
        }
    }
    let mut hovered = false;
    let mut send = None;
    for (interaction, &button, mut node) in &mut buttons {
        let d = if beacon_card_button_label(&view, button).is_some() { Display::Flex } else { Display::None };
        if node.display != d {
            node.display = d;
        }
        if d == Display::None {
            continue;
        }
        if *interaction != Interaction::None {
            hovered = true;
        }
        // Only a fresh press: the Cancel button takes the Scuttle button's place under a
        // still-held cursor and must not fire on the same click.
        if interaction.is_changed() && *interaction == Interaction::Pressed && send.is_none() {
            send = beacon_card_command(&sim.world, pid, &ctrl, button);
        }
    }
    crate::input::claim_ui_pointer(&mut ctrl, hovered);
    if let Some(cmd) = send {
        sfx.write(GameSfx::UiClick);
        ctrl.human_playing_team0 = true;
        sim.issue_player_commands(&[cmd]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bug264_beacons_camouflage_until_revealed() {
        let mut b = poz2_sim::RadioBeacon {
            id: 1,
            owner: 0,
            team: 0,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            hp: 100.0,
            max_hp: 100.0,
            built_progress: 1.0,
            revealed: false,
            planted_by: 1,
            planted_tick: 0,
        };
        assert!(beacon_draws_camouflaged(&b, Some(0)));
        assert!(beacon_draws_camouflaged(&b, None));
        b.revealed = true;
        assert!(!beacon_draws_camouflaged(&b, Some(0)), "crisp once an enemy is near");
        assert!(!beacon_draws_camouflaged(&b, Some(1)));
        assert!((0.38..=0.45).contains(&RETAIL_CAMO_ALPHA));
        assert!((0.38..=0.45).contains(&crate::units::STEALTH_ALPHA), "snipers and Pathfinders match");
    }
}
