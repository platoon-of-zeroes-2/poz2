//! Company of Heroes 2 hotkeys and the in-match / lobby remapper.
//!
//! Defaults match the retail bindings. A chord stores the physical [`KeyCode`]
//! name (`"KeyA"`, `"Digit1"`, `"Numpad0"`) so `keybinds.json` stays readable and
//! does not depend on Bevy's `KeyCode` serde. A chord matches only when Ctrl,
//! Shift, and Alt agree exactly, so `Ctrl+A` does not fire bare `A`.
//!
//! Insert [`KeybindConfig`] (usually [`KeybindConfig::load_or_default`]) before
//! [`spawn_keybind_modal`]. Run [`handle_keybind_modal`] after the HUD assigns
//! [`PlayerControlState::ui_pointer_busy`] and before
//! [`crate::input::handle_player_rts_input`]. An open overlay forces
//! `ui_pointer_busy` so the same click is not also a battlefield order.
//!
//! Backspace and the bare control-group keys use a 0.4s double-tap. One Backspace
//! resets tilt; the second resets rotation. One digit selects the group; the
//! second locks and centers the camera. `Ctrl` plus the group key assigns it.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use serde::{Deserialize, Serialize};

use crate::input::PlayerControlState;
use crate::lobby::online::BAD;
use crate::lobby::war_room::segment;
use crate::lobby::widgets::{button, set_color, text};
use crate::lobby::{BRASS, BRASS_DIM, FIELD_BG, GO, GO_EDGE, GOLD, MUTED, PAPER, ROW_BG, ROW_ON, STEEL_EDGE};
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{Face, Skin, ThemeRoot, ThemedButton, hairline, sheet};
use crate::unsaved_prompt::{UnsavedChoice, UnsavedIn, UnsavedPrompt, UnsavedPromptRoot, spawn_unsaved_prompt};

/// Second tap within this window counts as a double-tap.
pub const DOUBLE_TAP_SECS: f64 = 0.4;

/// One mappable order. Declaration order is the JSON object order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeyAction {
    AttackMove,
    AttackGround,
    Stop,
    Retreat,
    Reinforce,
    ReverseDrive,
    PrimaryBuildMenu,
    SecondaryBuildMenu,
    SelectHq,
    SelectTier1,
    SelectTier2,
    SelectTier3,
    SelectTier4,
    PingCapture,
    PingAttack,
    PingDefend,
    ToggleTacticalMap,
    NextIdleVehicle,
    NextIdleInfantry,
    AllVehicles,
    AllInfantry,
    CycleSubSelection,
    ClearSelection,
    ResetCameraTilt,
    /// Hold to turn the camera counter-clockwise (retail `Q`).
    CameraRotateLeft,
    /// Hold to turn the camera clockwise (retail `E`).
    CameraRotateRight,
    /// Hold to pan the camera forward (Arrow Up, or `W` in the WASD Camera preset).
    CameraPanUp,
    /// Hold to pan the camera back (Arrow Down, or `S`).
    CameraPanDown,
    /// Hold to pan the camera left (Arrow Left, or `A`).
    CameraPanLeft,
    /// Hold to pan the camera right (Arrow Right, or `D`).
    CameraPanRight,
    /// Grenade / Molotov / Satchel of the selected infantry (retail `Z`).
    ThrowGrenade,
    /// Anti-tank grenade (retail `X`).
    ThrowAtGrenade,
    /// Conscript Oorah sprint (retail `C`).
    Oorah,
    /// Unload infantry riding in the selected transport (retail `D`).
    UnloadTransport,
    /// Command grid slots, row-major: `Q W E R` / `A S D F` / `Z X C V` by default.
    GridSlot1,
    GridSlot2,
    GridSlot3,
    GridSlot4,
    GridSlot5,
    GridSlot6,
    GridSlot7,
    GridSlot8,
    GridSlot9,
    GridSlot10,
    GridSlot11,
    GridSlot12,
    TeamChat,
    AllChat,
    ControlGroup0,
    ControlGroup1,
    ControlGroup2,
    ControlGroup3,
    ControlGroup4,
    ControlGroup5,
    ControlGroup6,
    ControlGroup7,
    ControlGroup8,
    ControlGroup9,
    PauseGame,
    ToggleMenu,
    /// Milestone 39: hand the army to the AI Copilot or take it back (default `F11`;
    /// `F1`-`F5` select bases, `F6`-`F8` are debug views, `F9` the second-monitor
    /// tactical map and `F10` the menu).
    ToggleAiTakeover,
    /// Second chord of [`Self::ToggleTacticalMap`], retail's Numpad 0 by default. Bound to `Tab` it takes
    /// the key from Cycle Sub-Selection, and with it the Team Status overlay's hold.
    ToggleTacticalMapAlt,
    /// Next idle engineer or pioneer squad, beside the other two idle keys.
    NextIdleBuilder,
    /// Jump to a saved camera spot; the same key with Ctrl saves it, like a control group.
    CameraSpot1,
    CameraSpot2,
    CameraSpot3,
    CameraSpot4,
    /// Orders that stand on the card only for squads that can do them ([`KeyAction::on_its_tile`]).
    Repair,
    HoldFire,
    Salvage,
    /// The next attack stance of the selected squads, as a click on the chip beside their name.
    CycleStance,
    /// The last unit in the queue of the selected building, or the structure itself while it is
    /// going up; a selected wall or beacon is taken down.
    CancelProduction,
    /// The camera goes to what the announcer spoke of last.
    JumpToEvent,
    CommanderAbility1,
    CommanderAbility2,
    CommanderAbility3,
    CommanderAbility4,
    CommanderAbility5,
}

/// The five tiles of the commander's bar, in order.
pub const COMMANDER_ABILITIES: [KeyAction; 5] = [
    KeyAction::CommanderAbility1,
    KeyAction::CommanderAbility2,
    KeyAction::CommanderAbility3,
    KeyAction::CommanderAbility4,
    KeyAction::CommanderAbility5,
];

/// The saved camera spots, in slot order.
pub const CAMERA_SPOTS: [KeyAction; 4] =
    [KeyAction::CameraSpot1, KeyAction::CameraSpot2, KeyAction::CameraSpot3, KeyAction::CameraSpot4];

/// Camera pan, rotate and reset. A camera-pan chord never fires any other action.
pub const CAMERA_CONTROLS: &[KeyAction] = &[
    KeyAction::CameraPanUp,
    KeyAction::CameraPanDown,
    KeyAction::CameraPanLeft,
    KeyAction::CameraPanRight,
    KeyAction::CameraRotateLeft,
    KeyAction::CameraRotateRight,
    KeyAction::ResetCameraTilt,
    KeyAction::CameraSpot1,
    KeyAction::CameraSpot2,
    KeyAction::CameraSpot3,
    KeyAction::CameraSpot4,
];

/// Orders `input.rs` sends to the selected squads.
pub const UNIT_ORDERS: &[KeyAction] = &[
    KeyAction::AttackMove,
    KeyAction::AttackGround,
    KeyAction::Stop,
    KeyAction::Retreat,
    KeyAction::Reinforce,
    KeyAction::ReverseDrive,
    KeyAction::PrimaryBuildMenu,
    KeyAction::SecondaryBuildMenu,
    KeyAction::ThrowGrenade,
    KeyAction::ThrowAtGrenade,
    KeyAction::Oorah,
    KeyAction::UnloadTransport,
    KeyAction::Repair,
    KeyAction::HoldFire,
    KeyAction::Salvage,
    KeyAction::CycleStance,
    KeyAction::CancelProduction,
];

/// The twelve command-card positions, row-major.
pub const COMMAND_GRID: &[KeyAction] = &[
    KeyAction::GridSlot1,
    KeyAction::GridSlot2,
    KeyAction::GridSlot3,
    KeyAction::GridSlot4,
    KeyAction::GridSlot5,
    KeyAction::GridSlot6,
    KeyAction::GridSlot7,
    KeyAction::GridSlot8,
    KeyAction::GridSlot9,
    KeyAction::GridSlot10,
    KeyAction::GridSlot11,
    KeyAction::GridSlot12,
];

/// Retail letter printed on each command-card position (`gui.rs` tiles carry these).
pub const GRID_RETAIL_LETTERS: [&str; 12] = ["Q", "W", "E", "R", "A", "S", "D", "F", "Z", "X", "C", "V"];

const SELECTION_AND_VIEWS: &[KeyAction] = &[
    KeyAction::SelectHq,
    KeyAction::SelectTier1,
    KeyAction::SelectTier2,
    KeyAction::SelectTier3,
    KeyAction::SelectTier4,
    KeyAction::NextIdleVehicle,
    KeyAction::NextIdleInfantry,
    KeyAction::NextIdleBuilder,
    KeyAction::AllVehicles,
    KeyAction::AllInfantry,
    KeyAction::CycleSubSelection,
    KeyAction::ClearSelection,
    KeyAction::JumpToEvent,
    KeyAction::ToggleTacticalMap,
    KeyAction::ToggleTacticalMapAlt,
];

const CONTROL_GROUPS: &[KeyAction] = &[
    KeyAction::ControlGroup1,
    KeyAction::ControlGroup2,
    KeyAction::ControlGroup3,
    KeyAction::ControlGroup4,
    KeyAction::ControlGroup5,
    KeyAction::ControlGroup6,
    KeyAction::ControlGroup7,
    KeyAction::ControlGroup8,
    KeyAction::ControlGroup9,
    KeyAction::ControlGroup0,
];

const PINGS_CHAT_AND_SYSTEM: &[KeyAction] = &[
    KeyAction::PingCapture,
    KeyAction::PingAttack,
    KeyAction::PingDefend,
    KeyAction::TeamChat,
    KeyAction::AllChat,
    KeyAction::PauseGame,
    KeyAction::ToggleMenu,
    KeyAction::ToggleAiTakeover,
];

/// Categories of the scrollable hotkey list, in display order.
pub const UI_SECTIONS: &[(&str, &[KeyAction])] = &[
    ("CAMERA CONTROLS", CAMERA_CONTROLS),
    ("UNIT ORDERS", UNIT_ORDERS),
    ("COMMAND GRID", COMMAND_GRID),
    ("SELECTION & VIEWS", SELECTION_AND_VIEWS),
    ("CONTROL GROUPS", CONTROL_GROUPS),
    ("COMMANDER ABILITIES", &COMMANDER_ABILITIES),
    ("PINGS, CHAT & SYSTEM", PINGS_CHAT_AND_SYSTEM),
];

/// What the mouse and the held keys do, under the section it belongs to: they go with whatever
/// key the player binds, so there is nothing to click on these lines.
const SECTION_NOTES: &[(&str, &[(&str, &str)])] = &[
    ("UNIT ORDERS", &[("Garrison, vault, capture, tow", "Right click")]),
    ("SELECTION & VIEWS", &[
        ("Cycle backwards", "Shift or Ctrl + the key"),
        ("Add or leave out a squad", "Shift + its card"), // data-driven-ok: POZ2's own words
        ("Every squad of a kind", "Double click"), // data-driven-ok: POZ2's own words
    ]),
    ("CONTROL GROUPS", &[
        ("Make it the selection", "Ctrl + number"),
        ("Add the selection", "Shift + number"),
        ("Move the selection here", "Alt + number"),
        ("Centre the camera on it", "Number twice"),
    ]),
];

fn notes_of(section: &str) -> &'static [(&'static str, &'static str)] {
    SECTION_NOTES.iter().find(|(title, _)| *title == section).map_or(&[], |(_, notes)| notes)
}

impl KeyAction {
    pub const ALL: [KeyAction; 78] = [
        KeyAction::AttackMove,
        KeyAction::AttackGround,
        KeyAction::Stop,
        KeyAction::Retreat,
        KeyAction::Reinforce,
        KeyAction::ReverseDrive,
        KeyAction::PrimaryBuildMenu,
        KeyAction::SecondaryBuildMenu,
        KeyAction::SelectHq,
        KeyAction::SelectTier1,
        KeyAction::SelectTier2,
        KeyAction::SelectTier3,
        KeyAction::SelectTier4,
        KeyAction::PingCapture,
        KeyAction::PingAttack,
        KeyAction::PingDefend,
        KeyAction::ToggleTacticalMap,
        KeyAction::NextIdleVehicle,
        KeyAction::NextIdleInfantry,
        KeyAction::AllVehicles,
        KeyAction::AllInfantry,
        KeyAction::CycleSubSelection,
        KeyAction::ClearSelection,
        KeyAction::ResetCameraTilt,
        KeyAction::CameraRotateLeft,
        KeyAction::CameraRotateRight,
        KeyAction::CameraPanUp,
        KeyAction::CameraPanDown,
        KeyAction::CameraPanLeft,
        KeyAction::CameraPanRight,
        KeyAction::ThrowGrenade,
        KeyAction::ThrowAtGrenade,
        KeyAction::Oorah,
        KeyAction::UnloadTransport,
        KeyAction::GridSlot1,
        KeyAction::GridSlot2,
        KeyAction::GridSlot3,
        KeyAction::GridSlot4,
        KeyAction::GridSlot5,
        KeyAction::GridSlot6,
        KeyAction::GridSlot7,
        KeyAction::GridSlot8,
        KeyAction::GridSlot9,
        KeyAction::GridSlot10,
        KeyAction::GridSlot11,
        KeyAction::GridSlot12,
        KeyAction::TeamChat,
        KeyAction::AllChat,
        KeyAction::ControlGroup0,
        KeyAction::ControlGroup1,
        KeyAction::ControlGroup2,
        KeyAction::ControlGroup3,
        KeyAction::ControlGroup4,
        KeyAction::ControlGroup5,
        KeyAction::ControlGroup6,
        KeyAction::ControlGroup7,
        KeyAction::ControlGroup8,
        KeyAction::ControlGroup9,
        KeyAction::PauseGame,
        KeyAction::ToggleMenu,
        KeyAction::ToggleAiTakeover,
        KeyAction::ToggleTacticalMapAlt,
        KeyAction::NextIdleBuilder,
        KeyAction::CameraSpot1,
        KeyAction::CameraSpot2,
        KeyAction::CameraSpot3,
        KeyAction::CameraSpot4,
        KeyAction::Repair,
        KeyAction::HoldFire,
        KeyAction::Salvage,
        KeyAction::CycleStance,
        KeyAction::CancelProduction,
        KeyAction::JumpToEvent,
        KeyAction::CommanderAbility1,
        KeyAction::CommanderAbility2,
        KeyAction::CommanderAbility3,
        KeyAction::CommanderAbility4,
        KeyAction::CommanderAbility5,
    ];

    /// Control group `0` through `9`. Any other index is `None`.
    pub fn control_group(index: u8) -> Option<KeyAction> {
        Some(match index {
            0 => KeyAction::ControlGroup0,
            1 => KeyAction::ControlGroup1,
            2 => KeyAction::ControlGroup2,
            3 => KeyAction::ControlGroup3,
            4 => KeyAction::ControlGroup4,
            5 => KeyAction::ControlGroup5,
            6 => KeyAction::ControlGroup6,
            7 => KeyAction::ControlGroup7,
            8 => KeyAction::ControlGroup8,
            9 => KeyAction::ControlGroup9,
            _ => return None,
        })
    }

    /// Short label drawn in the remapper and in the status line.
    pub fn title(self) -> &'static str {
        match self {
            KeyAction::AttackMove => "Attack Move",
            KeyAction::AttackGround => "Attack Ground",
            KeyAction::Stop => "Stop",
            KeyAction::Retreat => "Retreat",
            KeyAction::Reinforce => "Reinforce",
            KeyAction::ReverseDrive => "Reverse Move",
            KeyAction::PrimaryBuildMenu => "Build Menu",
            KeyAction::SecondaryBuildMenu => "Secondary Build",
            KeyAction::SelectHq => "Select HQ",
            KeyAction::SelectTier1 => "Select Tier 1",
            KeyAction::SelectTier2 => "Select Tier 2",
            KeyAction::SelectTier3 => "Select Tier 3",
            KeyAction::SelectTier4 => "Select Tier 4",
            KeyAction::PingCapture => "Ping Capture",
            KeyAction::PingAttack => "Ping Attack",
            KeyAction::PingDefend => "Ping Defend",
            KeyAction::ToggleTacticalMap => "Tactical Map",
            KeyAction::NextIdleVehicle => "Next Idle Vehicle",
            KeyAction::NextIdleInfantry => "Next Idle Infantry",
            KeyAction::AllVehicles => "All Vehicles",
            KeyAction::AllInfantry => "All Infantry",
            KeyAction::CycleSubSelection => "Cycle Sub-Selection",
            KeyAction::ClearSelection => "Clear Selection",
            KeyAction::ResetCameraTilt => "Reset Camera",
            KeyAction::CameraRotateLeft => "Rotate Camera Left",
            KeyAction::CameraRotateRight => "Rotate Camera Right",
            KeyAction::CameraPanUp => "Camera Pan Up",
            KeyAction::CameraPanDown => "Camera Pan Down",
            KeyAction::CameraPanLeft => "Camera Pan Left",
            KeyAction::CameraPanRight => "Camera Pan Right",
            KeyAction::ThrowGrenade => "Grenade",
            KeyAction::ThrowAtGrenade => "AT Grenade",
            KeyAction::Oorah => "Oorah / Sprint",
            KeyAction::UnloadTransport => "Unload Transport",
            KeyAction::GridSlot1 => "Grid Row 1, Slot 1",
            KeyAction::GridSlot2 => "Grid Row 1, Slot 2",
            KeyAction::GridSlot3 => "Grid Row 1, Slot 3",
            KeyAction::GridSlot4 => "Grid Row 1, Slot 4",
            KeyAction::GridSlot5 => "Grid Row 2, Slot 1",
            KeyAction::GridSlot6 => "Grid Row 2, Slot 2",
            KeyAction::GridSlot7 => "Grid Row 2, Slot 3",
            KeyAction::GridSlot8 => "Grid Row 2, Slot 4",
            KeyAction::GridSlot9 => "Grid Row 3, Slot 1",
            KeyAction::GridSlot10 => "Grid Row 3, Slot 2",
            KeyAction::GridSlot11 => "Grid Row 3, Slot 3",
            KeyAction::GridSlot12 => "Grid Row 3, Slot 4",
            KeyAction::TeamChat => "Team Chat",
            KeyAction::AllChat => "All Chat",
            KeyAction::ControlGroup0 => "Control Group 0",
            KeyAction::ControlGroup1 => "Control Group 1",
            KeyAction::ControlGroup2 => "Control Group 2",
            KeyAction::ControlGroup3 => "Control Group 3",
            KeyAction::ControlGroup4 => "Control Group 4",
            KeyAction::ControlGroup5 => "Control Group 5",
            KeyAction::ControlGroup6 => "Control Group 6",
            KeyAction::ControlGroup7 => "Control Group 7",
            KeyAction::ControlGroup8 => "Control Group 8",
            KeyAction::ControlGroup9 => "Control Group 9",
            KeyAction::PauseGame => "Pause",
            KeyAction::ToggleMenu => "Menu",
            KeyAction::ToggleAiTakeover => "AI Copilot Takeover",
            KeyAction::ToggleTacticalMapAlt => "Tactical Map (2nd key)",
            KeyAction::NextIdleBuilder => "Next Idle Builder",
            KeyAction::CameraSpot1 => "Camera Spot 1 (Ctrl saves)",
            KeyAction::CameraSpot2 => "Camera Spot 2 (Ctrl saves)",
            KeyAction::CameraSpot3 => "Camera Spot 3 (Ctrl saves)",
            KeyAction::CameraSpot4 => "Camera Spot 4 (Ctrl saves)",
            KeyAction::Repair => "Repair",
            KeyAction::HoldFire => "Hold Fire",
            KeyAction::Salvage => "Salvage",
            KeyAction::CycleStance => "Next Attack Stance",
            KeyAction::CancelProduction => "Cancel Build / Scuttle",
            KeyAction::JumpToEvent => "Jump to Last Event",
            KeyAction::CommanderAbility1 => "Commander Ability 1",
            KeyAction::CommanderAbility2 => "Commander Ability 2",
            KeyAction::CommanderAbility3 => "Commander Ability 3",
            KeyAction::CommanderAbility4 => "Commander Ability 4",
            KeyAction::CommanderAbility5 => "Commander Ability 5",
        }
    }

    fn default_chord(self) -> KeyChord {
        let (key, ctrl, shift, alt) = match self {
            KeyAction::AttackMove => ("KeyA", false, false, false),
            KeyAction::AttackGround => ("KeyG", false, false, false),
            KeyAction::Stop => ("KeyS", false, false, false),
            KeyAction::Retreat => ("KeyT", false, false, false),
            KeyAction::Reinforce => ("KeyR", false, false, false),
            KeyAction::ReverseDrive => ("KeyU", false, false, false),
            KeyAction::PrimaryBuildMenu => ("KeyV", false, false, false),
            KeyAction::SecondaryBuildMenu => ("KeyB", false, false, false),
            KeyAction::SelectHq => ("F1", false, false, false),
            KeyAction::SelectTier1 => ("F2", false, false, false),
            KeyAction::SelectTier2 => ("F3", false, false, false),
            KeyAction::SelectTier3 => ("F4", false, false, false),
            KeyAction::SelectTier4 => ("F5", false, false, false),
            KeyAction::PingCapture => ("KeyC", true, false, false),
            KeyAction::PingAttack => ("KeyA", true, false, false),
            KeyAction::PingDefend => ("KeyD", true, false, false),
            // Beside the 1 key, under the hand that is on the grid. Retail's own Numpad 0 is
            // the second key: many keyboards have none.
            KeyAction::ToggleTacticalMap => ("Backquote", false, false, false),
            KeyAction::NextIdleVehicle => ("Slash", false, false, true),
            KeyAction::NextIdleInfantry => ("Period", false, false, true),
            KeyAction::AllVehicles => ("Slash", true, false, false),
            KeyAction::AllInfantry => ("Period", true, false, false),
            KeyAction::CycleSubSelection => ("Tab", false, false, false),
            KeyAction::ClearSelection => ("Escape", false, false, false),
            KeyAction::ResetCameraTilt => ("Backspace", false, false, false),
            KeyAction::CameraRotateLeft => ("KeyQ", false, false, false),
            KeyAction::CameraRotateRight => ("KeyE", false, false, false),
            KeyAction::CameraPanUp => ("ArrowUp", false, false, false),
            KeyAction::CameraPanDown => ("ArrowDown", false, false, false),
            KeyAction::CameraPanLeft => ("ArrowLeft", false, false, false),
            KeyAction::CameraPanRight => ("ArrowRight", false, false, false),
            KeyAction::ThrowGrenade => ("KeyZ", false, false, false),
            KeyAction::ThrowAtGrenade => ("KeyX", false, false, false),
            KeyAction::Oorah => ("KeyC", false, false, false),
            KeyAction::UnloadTransport => ("KeyD", false, false, false),
            KeyAction::GridSlot1 => ("KeyQ", false, false, false),
            KeyAction::GridSlot2 => ("KeyW", false, false, false),
            KeyAction::GridSlot3 => ("KeyE", false, false, false),
            KeyAction::GridSlot4 => ("KeyR", false, false, false),
            KeyAction::GridSlot5 => ("KeyA", false, false, false),
            KeyAction::GridSlot6 => ("KeyS", false, false, false),
            KeyAction::GridSlot7 => ("KeyD", false, false, false),
            KeyAction::GridSlot8 => ("KeyF", false, false, false),
            KeyAction::GridSlot9 => ("KeyZ", false, false, false),
            KeyAction::GridSlot10 => ("KeyX", false, false, false),
            KeyAction::GridSlot11 => ("KeyC", false, false, false),
            KeyAction::GridSlot12 => ("KeyV", false, false, false),
            KeyAction::TeamChat => ("Enter", false, false, false),
            KeyAction::AllChat => ("Enter", false, true, false),
            KeyAction::ControlGroup0 => ("Digit0", false, false, false),
            KeyAction::ControlGroup1 => ("Digit1", false, false, false),
            KeyAction::ControlGroup2 => ("Digit2", false, false, false),
            KeyAction::ControlGroup3 => ("Digit3", false, false, false),
            KeyAction::ControlGroup4 => ("Digit4", false, false, false),
            KeyAction::ControlGroup5 => ("Digit5", false, false, false),
            KeyAction::ControlGroup6 => ("Digit6", false, false, false),
            KeyAction::ControlGroup7 => ("Digit7", false, false, false),
            KeyAction::ControlGroup8 => ("Digit8", false, false, false),
            KeyAction::ControlGroup9 => ("Digit9", false, false, false),
            KeyAction::PauseGame => ("Pause", false, false, false),
            KeyAction::ToggleMenu => ("F10", false, false, false),
            KeyAction::ToggleAiTakeover => ("F11", false, false, false),
            KeyAction::ToggleTacticalMapAlt => ("Numpad0", false, false, false),
            KeyAction::NextIdleBuilder => ("Comma", false, false, true),
            // Not Ctrl+F5..F8: F6-F8 are debug views read as raw keys, whatever is held.
            KeyAction::CameraSpot1 => ("Numpad1", false, false, false),
            KeyAction::CameraSpot2 => ("Numpad2", false, false, false),
            KeyAction::CameraSpot3 => ("Numpad3", false, false, false),
            KeyAction::CameraSpot4 => ("Numpad4", false, false, false),
            // Retail's letters (`repair` of `keydefaults.lua`, the vehicles' `hold_fire` abilities,
            // the Sturmpioneers' salvage: the others' `C` is Oorah's).
            KeyAction::Repair => ("KeyE", false, false, false),
            KeyAction::HoldFire => ("KeyH", false, false, false),
            KeyAction::Salvage => ("KeyO", false, false, false),
            KeyAction::CycleStance => ("KeyK", false, false, false),
            KeyAction::CancelProduction => ("Delete", false, false, false),
            KeyAction::JumpToEvent => ("Space", false, false, false),
            // Retail has none for them. Beside the keys of the buildings, five to five.
            KeyAction::CommanderAbility1 => ("F1", false, true, false),
            KeyAction::CommanderAbility2 => ("F2", false, true, false),
            KeyAction::CommanderAbility3 => ("F3", false, true, false),
            KeyAction::CommanderAbility4 => ("F4", false, true, false),
            KeyAction::CommanderAbility5 => ("F5", false, true, false),
        };
        KeyChord {
            key: key.to_string(),
            ctrl,
            shift,
            alt,
        }
    }
}

const CAMERA_PAN: &[KeyAction] = &[
    KeyAction::CameraPanUp,
    KeyAction::CameraPanDown,
    KeyAction::CameraPanLeft,
    KeyAction::CameraPanRight,
];

impl KeyAction {
    pub fn is_camera_pan(self) -> bool {
        CAMERA_PAN.contains(&self)
    }

    pub fn is_grid_slot(self) -> bool {
        COMMAND_GRID.contains(&self)
    }

    /// Its tile answers to the order's own key in every layout, not to the key of its place on
    /// the grid. Reverse Move stands where Attack Ground does, and that place's key turns the
    /// camera; retail's own key for it is `reverseMove` of `data/game/keydefaults.lua` (#145).
    pub fn keeps_own_key(self) -> bool {
        self == KeyAction::ReverseDrive
    }

    /// Given by its tile and nothing else, wherever on the card that is: the squad decides whether
    /// there is one. It has a letter in Classic; the grid's keys press it in the other layouts,
    /// until the player gives it a key, which its tile then shows.
    pub fn on_its_tile(self) -> bool {
        matches!(self, KeyAction::Repair | KeyAction::HoldFire | KeyAction::Salvage)
    }

    fn is_camera_rotate(self) -> bool {
        matches!(self, KeyAction::CameraRotateLeft | KeyAction::CameraRotateRight)
    }

    /// The command-card position this order always has on a squad's card, for the orders
    /// that have one ([`poz2_sim::abilities::command_card`]'s top row).
    pub fn home_slot(self) -> Option<usize> {
        use poz2_sim::abilities::command_card as card;
        match self {
            KeyAction::AttackMove => Some(card::SLOT_ATTACK_MOVE),
            KeyAction::Stop => Some(card::SLOT_STOP),
            KeyAction::AttackGround | KeyAction::ReverseDrive => Some(card::SLOT_GROUND_OR_REVERSE),
            KeyAction::Retreat => Some(card::SLOT_RETREAT),
            _ => None,
        }
    }
}

/// Whether `a` and `b` may not share one chord.
///
/// A grid key presses the tile at its place on the command card, so nothing else may answer
/// to it. The one exception is turning the camera: a held key turns it, a tap presses the
/// tile (`camera_rotate_delta`), as in retail.
///
/// Reverse Move is the one order whose tile goes by the order's own key ([`KeyAction::keeps_own_key`]),
/// so it may have a key that presses other tiles on other cards: the open card decides
/// (`tile_keys::sync_tile_keys`).
pub fn actions_conflict(a: KeyAction, b: KeyAction) -> bool {
    let on_a_tile = |k: KeyAction| k.is_grid_slot() || k.keeps_own_key() || k.on_its_tile();
    let tap_or_hold = (on_a_tile(a) && b.is_camera_rotate()) || (on_a_tile(b) && a.is_camera_rotate());
    let card_decides = (a.is_grid_slot() && b.keeps_own_key()) || (b.is_grid_slot() && a.keeps_own_key());
    a != b && !tap_or_hold && !card_decides
}

/// Every pair of actions in `bindings` that [`actions_conflict`] and share a bound chord.
#[cfg(test)]
pub fn binding_conflicts(bindings: &BTreeMap<KeyAction, KeyChord>) -> Vec<(KeyAction, KeyAction)> {
    let mut out = Vec::new();
    for (i, a) in KeyAction::ALL.iter().enumerate() {
        for b in &KeyAction::ALL[i + 1..] {
            let (Some(ca), Some(cb)) = (bindings.get(a), bindings.get(b)) else {
                continue;
            };
            if ca.is_bound() && ca.same_chord(cb) && actions_conflict(*a, *b) {
                out.push((*a, *b));
            }
        }
    }
    out
}

impl fmt::Display for KeyAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.title())
    }
}

/// Physical key plus the three modifiers that must match exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyChord {
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Stored key name of an action with no chord.
pub const UNBOUND_KEY: &str = "None";

impl KeyChord {
    /// A chord that never fires and reads `Unbound`.
    pub fn unbound() -> Self {
        KeyChord {
            key: UNBOUND_KEY.to_string(),
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    pub fn is_bound(&self) -> bool {
        key_to_code(&self.key).is_some()
    }

    /// Same physical key and the same three modifiers.
    pub fn same_chord(&self, other: &KeyChord) -> bool {
        self.key == other.key
            && self.ctrl == other.ctrl
            && self.shift == other.shift
            && self.alt == other.alt
    }

    /// `true` when `key` was just pressed and every modifier matches this chord.
    ///
    /// A held modifier that the chord does not ask for blocks the match. `Ctrl+A`
    /// therefore does not fire a bare `A` chord, and `Shift+Enter` does not fire
    /// a bare `Enter` chord.
    pub fn just_pressed(&self, keys: &ButtonInput<KeyCode>) -> bool {
        let Some(code) = key_to_code(&self.key) else {
            return false;
        };
        keys.just_pressed(code)
            && ctrl_held(keys) == self.ctrl
            && shift_held(keys) == self.shift
            && alt_held(keys) == self.alt
    }

    /// Player-facing chord, such as `Ctrl+A`, `Alt+.`, `Shift+Enter`, `Numpad 0`.
    pub fn label(&self) -> String {
        if !self.is_bound() {
            return "Unbound".to_string();
        }
        let key = pretty_key(&self.key);
        match (self.ctrl, self.shift, self.alt) {
            (false, false, false) => key,
            (true, false, false) => format!("Ctrl+{key}"),
            (false, true, false) => format!("Shift+{key}"),
            (false, false, true) => format!("Alt+{key}"),
            (true, true, false) => format!("Ctrl+Shift+{key}"),
            (true, false, true) => format!("Ctrl+Alt+{key}"),
            (false, true, true) => format!("Shift+Alt+{key}"),
            (true, true, true) => format!("Ctrl+Shift+Alt+{key}"),
        }
    }
}

/// Retail Company of Heroes 2 bindings, one chord per [`KeyAction`] (the
/// [`HotkeyPreset::GridDefault`] layout).
pub fn default_bindings() -> BTreeMap<KeyAction, KeyChord> {
    preset_bindings(HotkeyPreset::GridDefault)
}

/// One-click hotkey layouts offered at the top of the Hotkeys modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum HotkeyPreset {
    /// Arrow keys pan, `Q` / `E` rotate, retail `QWER / ASDF / ZXCV` command grid.
    #[default]
    GridDefault,
    /// `W` / `A` / `S` / `D` pan the camera; the command grid slides clear of those keys.
    WasdCamera,
    /// Arrow keys pan, retail mnemonic unit hotkeys, no grid-position keys.
    Classic,
}

impl HotkeyPreset {
    pub const ALL: [HotkeyPreset; 3] = [
        HotkeyPreset::GridDefault,
        HotkeyPreset::WasdCamera,
        HotkeyPreset::Classic,
    ];

    pub fn title(self) -> &'static str {
        match self {
            HotkeyPreset::GridDefault => "Grid Default",
            HotkeyPreset::WasdCamera => "WASD Camera",
            HotkeyPreset::Classic => "Classic",
        }
    }
}

fn bare(key: &str) -> KeyChord {
    KeyChord {
        key: key.to_string(),
        ctrl: false,
        shift: false,
        alt: false,
    }
}

/// Every action's chord in `preset`. An order whose letter is also a grid key — or whose
/// fixed command-card tile already has a grid key (like Retreat `R` and Attack Ground `E`
/// in retail Grid Keys) — has no separate Classic key of its own there. Not so an order that
/// [`KeyAction::keeps_own_key`].
pub fn preset_bindings(preset: HotkeyPreset) -> BTreeMap<KeyAction, KeyChord> {
    let mut map = letter_layout(preset);
    let grid: Vec<KeyChord> = COMMAND_GRID.iter().filter_map(|slot| map.get(slot).cloned()).collect();
    for order in UNIT_ORDERS.iter().filter(|order| !order.keeps_own_key()) {
        let on_bound_grid_home = order
            .home_slot()
            .is_some_and(|slot| map.get(&COMMAND_GRID[slot]).is_some_and(KeyChord::is_bound));
        if let Some(chord) = map
            .get_mut(order)
            .filter(|c| c.is_bound() && (on_bound_grid_home || grid.iter().any(|g| g.same_chord(c))))
        {
            *chord = KeyChord::unbound();
        }
    }
    map
}

/// `preset` with every order on its own letter, grid key or not. The presets were saved like
/// this up to 0.96.1, so it is also what tells a default in an old file from a choice.
fn letter_layout(preset: HotkeyPreset) -> BTreeMap<KeyAction, KeyChord> {
    let mut map: BTreeMap<KeyAction, KeyChord> = KeyAction::ALL
        .into_iter()
        .map(|action| (action, action.default_chord()))
        .collect();
    if preset != HotkeyPreset::Classic {
        for order in UNIT_ORDERS.iter().filter(|order| order.on_its_tile()) {
            map.insert(*order, KeyChord::unbound());
        }
    }
    match preset {
        HotkeyPreset::GridDefault => {}
        HotkeyPreset::Classic => {
            // Classic CoH2: each ability keeps its own mnemonic letter, so no grid keys.
            for action in COMMAND_GRID {
                map.insert(*action, KeyChord::unbound());
            }
        }
        HotkeyPreset::WasdCamera => {
            let overrides: [(KeyAction, &str); 28] = [
                (KeyAction::CameraPanUp, "KeyW"),
                (KeyAction::CameraPanLeft, "KeyA"),
                (KeyAction::CameraPanDown, "KeyS"),
                (KeyAction::CameraPanRight, "KeyD"),
                (KeyAction::CameraRotateLeft, "KeyQ"),
                (KeyAction::CameraRotateRight, "KeyE"),
                (KeyAction::AttackMove, "KeyF"),
                (KeyAction::AttackGround, "KeyG"),
                (KeyAction::Stop, "KeyX"),
                (KeyAction::Retreat, "KeyT"),
                (KeyAction::Reinforce, "KeyR"),
                (KeyAction::ReverseDrive, "KeyU"),
                (KeyAction::PrimaryBuildMenu, "KeyV"),
                (KeyAction::SecondaryBuildMenu, "KeyB"),
                (KeyAction::ThrowGrenade, "KeyZ"),
                (KeyAction::ThrowAtGrenade, "KeyC"),
                (KeyAction::Oorah, "KeyY"),
                (KeyAction::UnloadTransport, "KeyH"),
                // The grid slides right and down, clear of W / A / S / D and Q / E.
                (KeyAction::GridSlot1, "KeyR"),
                (KeyAction::GridSlot2, "KeyT"),
                (KeyAction::GridSlot3, "KeyY"),
                (KeyAction::GridSlot4, "KeyU"),
                (KeyAction::GridSlot5, "KeyF"),
                (KeyAction::GridSlot6, "KeyG"),
                (KeyAction::GridSlot7, "KeyH"),
                (KeyAction::GridSlot8, "KeyJ"),
                (KeyAction::GridSlot9, "KeyZ"),
                (KeyAction::GridSlot10, "KeyX"),
            ];
            for (action, key) in overrides {
                map.insert(action, bare(key));
            }
            map.insert(KeyAction::GridSlot11, bare("KeyC"));
            map.insert(KeyAction::GridSlot12, bare("KeyV"));
        }
    }
    map
}

/// `loaded` with the actions it does not mention on their `preset` chords, and no chord left
/// that does two things. The list names the actions that lost their key to that.
fn merge_with_defaults(
    mut loaded: BTreeMap<KeyAction, KeyChord>,
    preset: HotkeyPreset,
) -> (BTreeMap<KeyAction, KeyChord>, Vec<KeyAction>) {
    for (action, chord) in letter_layout(preset) {
        // An action newer than the file does not take a key the player gave to another. Between
        // a grid key and another action, `give_shared_chords_to_one` decides.
        let taken = !action.is_grid_slot()
            && loaded
                .iter()
                .any(|(other, c)| !other.is_grid_slot() && actions_conflict(action, *other) && c.same_chord(&chord));
        loaded.entry(action).or_insert(if taken { KeyChord::unbound() } else { chord });
    }
    reach_the_tactical_map(&mut loaded);
    give_back_own_keys(&mut loaded, preset);
    unbind_grid_home_letters(&mut loaded, preset);
    let lost = give_shared_chords_to_one(&mut loaded, preset);
    (loaded, lost)
}

/// Drop leftover Classic letters (e.g. `T` for Retreat, `G` for Attack Ground) when loading
/// a grid preset whose home tile is already bound, unless the player picked a custom key.
fn unbind_grid_home_letters(loaded: &mut BTreeMap<KeyAction, KeyChord>, preset: HotkeyPreset) {
    let legacy = letter_layout(preset);
    for order in UNIT_ORDERS.iter().filter(|order| !order.keeps_own_key()) {
        let on_bound_grid_home = order
            .home_slot()
            .is_some_and(|slot| loaded.get(&COMMAND_GRID[slot]).is_some_and(KeyChord::is_bound));
        if on_bound_grid_home && loaded.get(order) == legacy.get(order) {
            loaded.insert(*order, KeyChord::unbound());
        }
    }
}

/// Up to 0.96.1 a grid key could also be another action's key. One of the two gives way: the
/// one still on its preset key when the player chose the other, else the order, since the
/// press went to the tile. Returns the actions that lost a key they keep in `preset` or that
/// the player had chosen.
fn give_shared_chords_to_one(loaded: &mut BTreeMap<KeyAction, KeyChord>, preset: HotkeyPreset) -> Vec<KeyAction> {
    let (was, is) = (letter_layout(preset), preset_bindings(preset));
    let mut lost = Vec::new();
    for slot in COMMAND_GRID {
        for other in KeyAction::ALL {
            let Some(chord) = loaded.get(slot).filter(|c| c.is_bound()).cloned() else {
                break;
            };
            if !actions_conflict(*slot, other) || !loaded.get(&other).is_some_and(|c| c.same_chord(&chord)) {
                continue;
            }
            let chosen = |action: &KeyAction| was.get(action) != Some(&chord);
            let loser = if chosen(&other) && !chosen(slot) { *slot } else { other };
            if chosen(&loser) || is.get(&loser) == Some(&chord) {
                lost.push(loser);
            }
            loaded.insert(loser, KeyChord::unbound());
        }
    }
    lost
}

/// The first 0.96.2 builds left Reverse Move without a key in the layouts whose grid uses its
/// letter. It gets the key back unless something else has it now.
fn give_back_own_keys(loaded: &mut BTreeMap<KeyAction, KeyChord>, preset: HotkeyPreset) {
    let layout = letter_layout(preset);
    for order in UNIT_ORDERS.iter().filter(|order| order.keeps_own_key()) {
        let Some(chord) = layout.get(order) else { continue };
        let taken = loaded.iter().any(|(other, c)| actions_conflict(*order, *other) && c.same_chord(chord));
        if !taken && loaded.get(order).is_none_or(|c| !c.is_bound()) {
            loaded.insert(*order, chord.clone());
        }
    }
}

/// A file from when the tactical map had only Numpad 0 gets the key beside the 1 as well,
/// unless the player has put something else there.
fn reach_the_tactical_map(loaded: &mut BTreeMap<KeyAction, KeyChord>) {
    let (main, second) = (KeyAction::ToggleTacticalMap, KeyAction::ToggleTacticalMapAlt);
    let (new, old) = (main.default_chord(), second.default_chord());
    let only_the_old_key = loaded.get(&main) == Some(&old)
        && loaded.get(&second).is_none_or(|c| *c == KeyChord::unbound() || *c == old);
    if only_the_old_key && !loaded.values().any(|c| *c == new) {
        loaded.insert(main, new);
        loaded.insert(second, old);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeybindFile {
    /// The preset the bindings started from. Missing in files written before presets.
    #[serde(default)]
    preset: HotkeyPreset,
    bindings: BTreeMap<KeyAction, KeyChord>,
}

/// A keybind file as the client uses it.
struct LoadedKeybinds {
    preset: HotkeyPreset,
    bindings: BTreeMap<KeyAction, KeyChord>,
    /// Actions whose key now belongs to another ([`give_shared_chords_to_one`]).
    lost: Vec<KeyAction>,
}

fn keybind_file_from_json(text: &str) -> Result<LoadedKeybinds, serde_json::Error> {
    let KeybindFile { preset, bindings } = serde_json::from_str(text)?;
    let (bindings, lost) = merge_with_defaults(bindings, preset);
    Ok(LoadedKeybinds { preset, bindings, lost })
}

#[cfg(test)]
fn bindings_from_json(text: &str) -> Result<BTreeMap<KeyAction, KeyChord>, serde_json::Error> {
    keybind_file_from_json(text).map(|file| file.bindings)
}

/// Environment override for the keybind file (tests and portable installs).
pub const KEYBINDS_PATH_ENV: &str = "POZ2_KEYBINDS_PATH";

/// `override_path`, else `keybinds.json` in the POZ2 data folder
/// ([`poz2_vfs::poz2_data_dir`]: `~/.local/share/poz2` on Linux,
/// `%APPDATA%\poz2` on Windows).
pub fn resolve_keybind_path(
    override_path: Option<std::ffi::OsString>,
    data_dir: Option<PathBuf>,
) -> std::io::Result<PathBuf> {
    if let Some(path) = override_path.filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let dir = data_dir.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no POZ2 data folder (HOME / APPDATA unset)")
    })?;
    Ok(dir.join("keybinds.json"))
}

fn keybind_path() -> std::io::Result<PathBuf> {
    resolve_keybind_path(std::env::var_os(KEYBINDS_PATH_ENV), poz2_vfs::poz2_data_dir())
}

/// Where keybinds lived before presets (`~/.config/opencoh2/keybinds.json`), read once
/// when the new file does not exist yet.
fn legacy_keybind_path() -> Option<PathBuf> {
    if std::env::var_os(KEYBINDS_PATH_ENV).is_some_and(|p| !p.is_empty()) {
        return None;
    }
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("opencoh2")
            .join("keybinds.json"),
    )
}

/// Saved chords plus the remapper and double-tap clocks.
///
/// `last_backspace_time` is [`f64::NEG_INFINITY`] until Backspace is pressed, so
/// the first tap is never a double-tap. `last_group_press` is the last bare
/// group index and the time it was pressed.
#[derive(Resource, Debug, Clone)]
pub struct KeybindConfig {
    pub bindings: BTreeMap<KeyAction, KeyChord>,
    /// Layout the bindings started from; the modal highlights it.
    pub preset: HotkeyPreset,
    pub modal_open: bool,
    pub listening_for: Option<KeyAction>,
    pub status_msg: String,
    pub last_backspace_time: f64,
    pub last_group_press: Option<(u8, f64)>,
    /// File [`Self::save`] writes. `None` means [`resolve_keybind_path`]'s answer
    /// (in unit tests, `None` writes nothing so no test touches the real file).
    pub save_path: Option<PathBuf>,
    /// The layout as it was when the window opened, which the file still has. Runtime-only.
    pub(crate) before: Option<(HotkeyPreset, BTreeMap<KeyAction, KeyChord>)>,
    /// The window asks what to do with unsaved changes ([`crate::unsaved_prompt`]).
    pub(crate) asking: bool,
    /// The actions whose key the last one bound took: their lines are marked in the window.
    pub(crate) displaced: Vec<KeyAction>,
}

/// The name the Milestone 21 brief uses for the hotkey resource.
#[allow(dead_code)]
pub type KeyBindings = KeybindConfig;

impl Default for KeybindConfig {
    fn default() -> Self {
        Self {
            bindings: default_bindings(),
            preset: HotkeyPreset::GridDefault,
            modal_open: false,
            listening_for: None,
            status_msg: String::new(),
            last_backspace_time: f64::NEG_INFINITY,
            last_group_press: None,
            save_path: None,
            before: None,
            asking: false,
            displaced: Vec::new(),
        }
    }
}

impl KeybindConfig {
    /// Read the keybind file (see [`resolve_keybind_path`]), filling any action the
    /// file does not mention from its preset. A missing file is the Grid Default
    /// layout. A file that cannot be parsed keeps the default layout and explains
    /// why in [`Self::status_msg`].
    pub fn load_or_default() -> Self {
        let Ok(path) = keybind_path() else {
            return Self {
                status_msg: "HOME is not set. Using default hotkeys.".to_string(),
                ..Self::default()
            };
        };
        let mut cfg = Self::load_from(&path);
        // Milestone 76: the pre-rebrand data folder's copy, then the pre-preset one.
        let legacy = Some(crate::lobby::read_with_legacy_fallback(&path, "keybinds.json"))
            .filter(|p| p != &path && p.exists())
            .or_else(|| legacy_keybind_path().filter(|p| p.exists()));
        if !path.exists()
            && let Some(legacy) = legacy {
                cfg = Self::load_from(&legacy);
                // Old file is read once; changes go to the new location.
                cfg.save_path = Some(path);
            }
        cfg
    }

    /// Read one keybind file. A missing file is the Grid Default layout.
    pub fn load_from(path: &std::path::Path) -> Self {
        let mut cfg = Self {
            save_path: Some(path.to_path_buf()),
            ..Self::default()
        };
        match std::fs::read_to_string(path) {
            Ok(text) => match keybind_file_from_json(&text) {
                Ok(LoadedKeybinds { preset, bindings, lost }) => {
                    cfg.preset = preset;
                    cfg.bindings = bindings;
                    if !lost.is_empty() {
                        let names: Vec<&str> = lost.iter().map(|a| a.title()).collect();
                        cfg.status_msg = format!("One key did two things. Now without a key: {}.", names.join(", "));
                    }
                }
                Err(err) => {
                    cfg.status_msg = format!("Could not read keybinds ({err}). Using defaults.");
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                cfg.status_msg = format!("Could not read keybinds ({err}). Using defaults.");
            }
        }
        cfg
    }

    /// Create parent directories and write pretty JSON to the keybind file.
    pub fn save(&self) -> std::io::Result<()> {
        match &self.save_path {
            Some(path) => self.save_to(path),
            None if cfg!(test) => Ok(()),
            None => self.save_to(&keybind_path()?),
        }
    }

    /// Write this preset and every chord to `path`.
    pub fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&KeybindFile {
            preset: self.preset,
            bindings: self.bindings.clone(),
        })
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        std::fs::write(path, json)
    }

    /// Switch every chord to `preset` without touching the disk.
    pub fn set_preset(&mut self, preset: HotkeyPreset) {
        self.preset = preset;
        self.bindings = preset_bindings(preset);
        self.listening_for = None;
        self.displaced.clear();
    }

    /// Switch to `preset`. The window writes the file when the player saves.
    pub fn apply_preset(&mut self, preset: HotkeyPreset) {
        self.set_preset(preset);
        self.status_msg = format!("{} preset applied.", preset.title());
    }

    /// A hotkey was changed in the open window and is not saved.
    pub(crate) fn is_edited(&self) -> bool {
        self.before.as_ref().is_some_and(|(preset, bindings)| *preset != self.preset || *bindings != self.bindings)
    }

    /// One press of Escape: out of the capture of a key, out of the question about unsaved
    /// changes, or out of the window, which asks that question when there are any.
    pub(crate) fn step_back(&mut self) {
        if self.listening_for.take().is_some() {
            self.status_msg = "Remap cancelled.".to_string();
        } else if self.asking {
            self.asking = false;
        } else {
            self.ask_or_close();
        }
    }

    /// Close the window, or ask about unsaved changes.
    fn ask_or_close(&mut self) {
        self.listening_for = None;
        self.asking = self.is_edited();
        self.modal_open = self.asking;
    }

    /// Write the file. `false`, with the reason in [`Self::status_msg`], when it cannot be: the
    /// changes are in use and still count as unsaved.
    pub(crate) fn keep_edits(&mut self) -> bool {
        self.asking = false;
        if let Err(err) = self.save() {
            self.status_msg = format!("Save failed: {err}");
            return false;
        }
        self.before = None;
        self.status_msg = "Keybinds saved.".to_string();
        true
    }

    /// The layout the window opened on is back.
    fn drop_edits(&mut self) {
        if let Some((preset, bindings)) = self.before.take() {
            (self.preset, self.bindings) = (preset, bindings);
        }
        self.asking = false;
        self.status_msg = "Changes discarded.".to_string();
    }

    /// `true` while every chord still matches [`Self::preset`].
    #[cfg(test)]
    pub fn matches_preset(&self) -> bool {
        self.bindings == preset_bindings(self.preset)
    }

    /// Put every action back on the Grid Default chord.
    pub fn reset_defaults(&mut self) {
        self.set_preset(HotkeyPreset::GridDefault);
        self.status_msg = "Restored Company of Heroes 2 defaults.".to_string();
    }

    /// Bind `action` to `chord`. Another action that would fire on the same chord
    /// takes `action`'s old chord (a swap); when that old chord would clash too, the
    /// other action is left unbound. Returns the actions that moved: two, when the key was
    /// a grid key that also turned the camera.
    pub fn rebind(&mut self, action: KeyAction, chord: KeyChord) -> Vec<(KeyAction, KeyChord)> {
        let users = |bindings: &BTreeMap<KeyAction, KeyChord>, of: KeyAction, chord: &KeyChord| -> Vec<KeyAction> {
            let clash = |other: &KeyAction| {
                actions_conflict(of, *other) && bindings.get(other).is_some_and(|c| c.is_bound() && c.same_chord(chord))
            };
            KeyAction::ALL.into_iter().filter(clash).collect()
        };
        let old = self.bindings.get(&action).cloned().unwrap_or_else(KeyChord::unbound);
        let clashes = users(&self.bindings, action, &chord);
        self.bindings.insert(action, chord);
        clashes
            .into_iter()
            .map(|other| {
                let free = old.is_bound() && users(&self.bindings, other, &old).is_empty();
                let moved = if free { old.clone() } else { KeyChord::unbound() };
                self.bindings.insert(other, moved.clone());
                (other, moved)
            })
            .collect()
    }

    /// Chord bound to a camera-pan action that equals `chord`.
    fn camera_pan_owns(&self, chord: &KeyChord) -> bool {
        CAMERA_PAN.iter().any(|pan| {
            self.bindings
                .get(pan)
                .is_some_and(|c| c.is_bound() && c.same_chord(chord))
        })
    }

    /// `true` when a bare press of `code` belongs to a camera-pan action, so code
    /// that reads raw keys (`Space`, `P`) can step aside.
    #[cfg(test)]
    pub fn key_is_camera_pan(&self, code: KeyCode) -> bool {
        CAMERA_PAN.iter().any(|pan| {
            self.bindings
                .get(pan)
                .is_some_and(|c| key_to_code(&c.key) == Some(code) && !c.ctrl && !c.alt)
        })
    }

    /// `true` when the player's layout gives a bare press of `code` to some action, so code that
    /// reads the raw key (`P`, `N`) leaves it alone.
    pub fn key_is_taken(&self, code: KeyCode) -> bool {
        let bare = |c: &KeyChord| !c.ctrl && !c.shift && !c.alt;
        self.bindings.values().any(|c| bare(c) && key_to_code(&c.key) == Some(code))
    }

    /// `true` while any camera-pan key of `action` is held (`CameraPan*` only).
    pub fn pan_held(&self, action: KeyAction, keys: &ButtonInput<KeyCode>) -> bool {
        action.is_camera_pan() && self.held(action, keys)
    }

    /// The chord that fires `action`, if it has one that does not pan the camera instead.
    pub fn live_chord(&self, action: KeyAction) -> Option<&KeyChord> {
        self.bindings.get(&action).filter(|c| c.is_bound() && (action.is_camera_pan() || !self.camera_pan_owns(c)))
    }

    /// The one answer to "which key presses this tile": the letter drawn on it, the key in its
    /// tooltip and the press itself all come from here (#126). The key of the grid position the
    /// tile sits on, else, in a layout without that grid key (Classic), the own key of the
    /// order the tile gives.
    pub fn tile_chord(&self, slot: Option<usize>, order: Option<KeyAction>) -> Option<&KeyChord> {
        slot.and_then(|slot| self.live_chord(*COMMAND_GRID.get(slot)?)).or_else(|| self.live_chord(order?))
    }

    /// The key that gives order `action` whatever the card shows: its own, else that of the
    /// command-card position it always has. `None` for an order whose tile moves about.
    pub fn order_chord(&self, action: KeyAction) -> Option<&KeyChord> {
        self.live_chord(action).or_else(|| self.tile_chord(Some(action.home_slot()?), None))
    }

    /// The key of `action` in a row of the Hotkeys window. An order without a key of its own
    /// still answers to its command-card tile, so the row says that instead of `Unbound`.
    pub fn row_label(&self, action: KeyAction) -> String {
        if self.live_chord(action).is_some() || !UNIT_ORDERS.contains(&action) {
            return self.label(action);
        }
        match self.order_chord(action) {
            Some(chord) => format!("{} (tile)", chord.label()),
            None if COMMAND_GRID.iter().any(|slot| self.live_chord(*slot).is_some()) => "On its tile".to_string(),
            None => self.label(action),
        }
    }

    /// Hotkey-list rows in display order: `(section, action, action title, key label)`.
    #[cfg(test)]
    pub fn hotkey_list_rows(&self) -> Vec<(&'static str, KeyAction, &'static str, String)> {
        UI_SECTIONS
            .iter()
            .flat_map(|(section, actions)| {
                actions
                    .iter()
                    .map(move |action| (*section, *action, action.title(), self.row_label(*action)))
            })
            .collect()
    }

    /// `true` on the frame `action`'s chord goes down. A chord that is also a
    /// camera-pan key only ever pans, so no unit order double-fires with the camera.
    pub fn just_pressed(&self, action: KeyAction, keys: &ButtonInput<KeyCode>) -> bool {
        self.live_chord(action).is_some_and(|chord| {
            // Shared with a place on the card, the key is that of whichever tile shows it.
            let on_the_card = action.keeps_own_key()
                && COMMAND_GRID.iter().any(|slot| self.live_chord(*slot).is_some_and(|key| key.same_chord(chord)));
            !on_the_card && chord.just_pressed(keys)
        })
    }

    /// The Cycle Sub-Selection key was pressed with Shift, or with Ctrl as in retail
    /// (`subselect_previous`), which steps through the group the other way round. Not when the
    /// player gave that chord to something else.
    pub fn cycles_focus_back(&self, keys: &ButtonInput<KeyCode>) -> bool {
        self.pressed_with(KeyAction::CycleSubSelection, Held::Shift, keys)
            || self.pressed_with(KeyAction::CycleSubSelection, Held::Ctrl, keys)
    }

    /// The key of `action` was just pressed with one more modifier than it is bound with. Not when
    /// the player gave that chord to something else.
    fn pressed_with(&self, action: KeyAction, held: Held, keys: &ButtonInput<KeyCode>) -> bool {
        let Some(chord) = self.live_chord(action) else { return false };
        let mut more = chord.clone();
        let modifier = match held {
            Held::Ctrl => &mut more.ctrl,
            Held::Shift => &mut more.shift,
            Held::Alt => &mut more.alt,
        };
        !std::mem::replace(modifier, true)
            && more.just_pressed(keys)
            && !self.bindings.values().any(|taken| taken.is_bound() && taken.same_chord(&more))
    }

    /// `true` while the key bound to `action` is held down.
    ///
    /// Ctrl and Shift must match the chord, so `Shift+Q` (or `Ctrl+E`) never turns
    /// the camera. Alt is ignored unless the chord asks for it: holding Alt is how the
    /// camera forces a turn while units are selected.
    pub fn held(&self, action: KeyAction, keys: &ButtonInput<KeyCode>) -> bool {
        let Some(chord) = self.bindings.get(&action) else {
            return false;
        };
        let Some(code) = key_to_code(&chord.key) else {
            return false;
        };
        keys.pressed(code)
            && ctrl_held(keys) == chord.ctrl
            && shift_held(keys) == chord.shift
            && (!chord.alt || alt_held(keys))
    }

    /// Current binding as the player should read it, or `Unbound`.
    pub fn label(&self, action: KeyAction) -> String {
        self.bindings
            .get(&action)
            .map(KeyChord::label)
            .unwrap_or_else(|| "Unbound".to_string())
    }

    /// `words` with the live key of `action` behind them, or alone when it has none.
    pub fn with_key(words: &str, action: KeyAction, keybinds: Option<&Self>) -> String {
        match keybinds.map_or(Some(action.default_chord()), |kb| kb.live_chord(action).cloned()) {
            Some(chord) => format!("{words} [{}]", chord.label().replace("Delete", "Del")),
            None => words.to_string(),
        }
    }

    /// `(group, ctrl_held)` when a control-group key was just pressed.
    ///
    /// The stored chord is the select binding (bare `1` through `0` by default).
    /// The same key with Ctrl held assigns the group. Shift and Alt still have
    /// to match the stored chord, so `Alt+.` stays Next Idle Infantry and
    /// `Ctrl+A` stays Ping Attack. When two groups fire in one frame, the lower
    /// index wins.
    pub fn control_group_just_pressed(&self, keys: &ButtonInput<KeyCode>) -> Option<(u8, bool)> {
        (0..10u8).find_map(|group| {
            let assign = self.pressed_or_assigned(KeyAction::control_group(group)?, keys)?;
            Some((group, assign))
        })
    }

    /// The group whose key was just pressed with Shift, which adds the selection to it. Not when
    /// the player gave that chord to something else.
    pub fn control_group_added_to(&self, keys: &ButtonInput<KeyCode>) -> Option<u8> {
        self.control_group_pressed_with(Held::Shift, keys)
    }

    /// The same with Alt, which moves the selection to the group, out of every other.
    pub fn control_group_moved_to(&self, keys: &ButtonInput<KeyCode>) -> Option<u8> {
        self.control_group_pressed_with(Held::Alt, keys)
    }

    fn control_group_pressed_with(&self, held: Held, keys: &ButtonInput<KeyCode>) -> Option<u8> {
        (0..10u8).find(|group| KeyAction::control_group(*group).is_some_and(|action| self.pressed_with(action, held, keys)))
    }

    /// `(slot, save)` when a camera spot key ([`CAMERA_SPOTS`]) was just pressed: bare jumps
    /// to the spot, with Ctrl it saves the current view there.
    pub fn camera_spot_just_pressed(&self, keys: &ButtonInput<KeyCode>) -> Option<(usize, bool)> {
        CAMERA_SPOTS
            .iter()
            .enumerate()
            .find_map(|(slot, action)| Some((slot, self.pressed_or_assigned(*action, keys)?)))
    }

    /// A key that recalls when pressed as bound and assigns when Ctrl is added: `Some(ctrl)`
    /// on the frame either goes down. Shift and Alt must match the stored chord.
    fn pressed_or_assigned(&self, action: KeyAction, keys: &ButtonInput<KeyCode>) -> Option<bool> {
        let chord = self.bindings.get(&action)?;
        let code = key_to_code(&chord.key)?;
        let ctrl = ctrl_held(keys);
        let fires = keys.just_pressed(code)
            && shift_held(keys) == chord.shift
            && alt_held(keys) == chord.alt
            && (ctrl == chord.ctrl || ctrl);
        fires.then_some(ctrl)
    }

    /// `true` when this Backspace is the second tap inside [`DOUBLE_TAP_SECS`].
    ///
    /// The caller resets tilt on `false` and resets rotation on `true`. A double
    /// tap clears the clock so a third tap starts a new pair.
    pub fn backspace_is_double_tap(&mut self, now_secs: f64) -> bool {
        let double = self.last_backspace_time.is_finite()
            && now_secs >= self.last_backspace_time
            && (now_secs - self.last_backspace_time) <= DOUBLE_TAP_SECS;
        self.last_backspace_time = if double { f64::NEG_INFINITY } else { now_secs };
        double
    }

    /// `true` when this bare press is the second tap of `group` inside [`DOUBLE_TAP_SECS`].
    ///
    /// The caller selects on `false` and locks / centers the camera on `true`.
    /// A different group replaces the clock. A double tap clears it.
    pub fn control_group_is_double_tap(&mut self, group: u8, now_secs: f64) -> bool {
        let double = matches!(
            self.last_group_press,
            Some((prev, at))
                if prev == group && now_secs >= at && (now_secs - at) <= DOUBLE_TAP_SECS
        );
        self.last_group_press = if double {
            None
        } else {
            Some((group, now_secs))
        };
        double
    }

    /// The next press of a number is a first tap, as after a pause.
    #[cfg(test)]
    pub fn forget_taps(&mut self) {
        self.last_group_press = None;
    }

    /// Shift, Ctrl, Alt, Super, and Meta. These never become the bound key.
    pub fn is_modifier_only(code: KeyCode) -> bool {
        matches!(
            code,
            KeyCode::ShiftLeft
                | KeyCode::ShiftRight
                | KeyCode::ControlLeft
                | KeyCode::ControlRight
                | KeyCode::AltLeft
                | KeyCode::AltRight
                | KeyCode::SuperLeft
                | KeyCode::SuperRight
                | KeyCode::Meta
        )
    }
}

/// A key held down beside the one that is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Ctrl,
    Shift,
    Alt,
}

fn ctrl_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight)
}

fn shift_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight)
}

fn alt_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight)
}

fn pretty_key(name: &str) -> String {
    match name {
        "Slash" => "/".to_string(),
        "Period" => ".".to_string(),
        "Comma" => ",".to_string(),
        "Minus" => "-".to_string(),
        "Equal" => "=".to_string(),
        "Quote" => "'".to_string(),
        "Semicolon" => ";".to_string(),
        "Backslash" => "\\".to_string(),
        "BracketLeft" => "[".to_string(),
        "BracketRight" => "]".to_string(),
        "Backquote" => "`".to_string(),
        "NumpadAdd" => "Numpad +".to_string(),
        "NumpadSubtract" => "Numpad -".to_string(),
        "NumpadMultiply" => "Numpad *".to_string(),
        "NumpadDivide" => "Numpad /".to_string(),
        "NumpadDecimal" => "Numpad .".to_string(),
        "NumpadEnter" => "Numpad Enter".to_string(),
        "NumpadComma" => "Numpad ,".to_string(),
        "ArrowUp" => "Up Arrow".to_string(),
        "ArrowDown" => "Down Arrow".to_string(),
        "ArrowLeft" => "Left Arrow".to_string(),
        "ArrowRight" => "Right Arrow".to_string(),
        other => {
            if let Some(digit) = other.strip_prefix("Numpad")
                && digit.len() == 1 && digit.chars().all(|ch| ch.is_ascii_digit()) {
                    return format!("Numpad {digit}");
                }
            if let Some(letter) = other.strip_prefix("Key")
                && letter.len() == 1 {
                    return letter.to_string();
                }
            if let Some(digit) = other.strip_prefix("Digit")
                && digit.len() == 1 && digit.chars().all(|ch| ch.is_ascii_digit()) {
                    return digit.to_string();
                }
            other.to_string()
        }
    }
}

fn capture_key(keys: &ButtonInput<KeyCode>) -> Option<KeyCode> {
    let mut found = None;
    for code in keys.get_just_pressed().copied() {
        if KeybindConfig::is_modifier_only(code) {
            continue;
        }
        if code == KeyCode::Escape {
            return Some(KeyCode::Escape);
        }
        found.get_or_insert(code);
    }
    found
}

/// Full-screen hotkey overlay. Hidden until [`KeybindConfig::modal_open`] is set.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindModalRoot;

/// Click target that toggles the overlay. Spawned here, and safe to spawn again
/// from the HUD or the lobby.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindOpenButton;

/// One line of the hotkey list, clickable all along: what it does, and its key.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindRowButton(pub KeyAction);

/// The cap at the end of a line that the key is written on: lit while it waits for one.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindKeyCap(pub KeyAction);

/// Text that shows the current chord, or `Press a key...` while capturing.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindRowLabel(pub KeyAction);

/// `Reset Defaults`, `Cancel` and `Save & Close`.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindFooterBtn(pub KeybindFooterAction);

/// One preset button of the bar at the top of the modal.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindPresetBtn(pub HotkeyPreset);

/// The mouse-wheel scrollable list of every rebindable action.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindListScroll;

/// How much of the list is in view, and where: a thin line beside it, when there is more.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindScrollThumb;

/// The line under the list.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindStatusText;

/// Words of the list about the mouse and the held keys.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeybindNote;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeybindFooterAction {
    ResetDefaults,
    /// Close without saving; unsaved changes are asked about.
    Cancel,
    SaveAndClose,
}

/// Height of one hotkey-list row in logical pixels.
pub const KEYBIND_ROW_HEIGHT: f32 = 28.0;
/// Height of a section's heading with the air over it.
const SECTION_HEIGHT: f32 = 36.0;
/// The sections of [`UI_SECTIONS`] in each column, so that the columns end near each other and a
/// 1080p window shows every key without scrolling.
const SECTION_COLUMNS: [&[usize]; 4] = [&[0, 4], &[1, 5], &[3], &[2, 6]];
/// Least room at each side of the window: at the left is the button that opened it.
const HOTKEYS_BESIDE: f32 = 100.0;
/// Height of a line of [`SECTION_NOTES`].
const NOTE_HEIGHT: f32 = 23.0;
/// Pixels one mouse-wheel line scrolls the hotkey list.
pub const KEYBIND_WHEEL_LINE_PX: f32 = 3.0 * KEYBIND_ROW_HEIGHT;

/// New scroll offset of the hotkey list after a wheel turn of `dy` lines (positive
/// scrolls up), clamped to `0..=content_height - viewport_height`.
pub fn keybind_list_scroll(offset: f32, dy_lines: f32, content_height: f32, viewport_height: f32) -> f32 {
    let max = (content_height - viewport_height).max(0.0);
    (offset - dy_lines * KEYBIND_WHEEL_LINE_PX).clamp(0.0, max)
}

/// Text the capture prompt and status line show while `action` waits for a key.
pub fn capture_prompt(action: KeyAction) -> String {
    format!("{action}: Press a key... (Esc cancels)")
}

/// Build the keybind remapper overlay.
///
/// The overlay starts hidden when `cfg.modal_open` is false. Opened by any UI
/// button marked with [`KeybindOpenButton`] (such as the Lobby's `Hotkeys`
/// button). Call once, after [`KeybindConfig`] has been inserted.
pub fn spawn_keybind_modal(commands: &mut Commands, cfg: &KeybindConfig) {
    let display = if cfg.modal_open {
        Display::Flex
    } else {
        Display::None
    };
    commands
        .spawn((
            KeybindModalRoot,
            ThemeRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                // Clear of HOTKEYS in the menu's rail, which also closes it.
                padding: UiRect::horizontal(Val::Px(HOTKEYS_BESIDE)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.022, 0.025, 0.70)),
            FocusPolicy::Block,
            ZIndex(220),
            GlobalZIndex(220),
        ))
        .with_children(|scrim| {
            let node = Node {
                width: Val::Px(1560.0),
                min_width: Val::Px(0.0),
                height: Val::Percent(88.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(28.0), Val::Px(18.0)),
                row_gap: Val::Px(10.0),
                ..default()
            };
            sheet(scrim, Skin::Window, node, (), |window| {
                spawn_head(window);
                hairline(window);
                spawn_list(window, cfg);
                hairline(window);
                spawn_foot(window, cfg);
            });
            spawn_unsaved_prompt(scrim, UnsavedIn::Hotkeys);
        });
}

fn line(gap: f32) -> Node {
    Node { width: Val::Percent(100.0), align_items: AlignItems::Center, column_gap: Val::Px(gap), flex_shrink: 0.0, ..default() }
}

/// The title, the presets beside each other, and how to read the list.
fn spawn_head(window: &mut ChildSpawnerCommands<'_>) {
    window.spawn(line(4.0)).with_children(|head| {
        text(head, "HOTKEYS", 30.0, PAPER, None, ());
        head.spawn(Node { width: Val::Px(18.0), ..default() });
        for preset in HotkeyPreset::ALL {
            segment(head, KeybindPresetBtn(preset), &preset.title().to_uppercase(), Val::Px(148.0), 42.0, 21.0);
        }
        head.spawn(Node { flex_grow: 1.0, ..default() });
        let notes = Node { flex_direction: FlexDirection::Column, align_items: AlignItems::FlexEnd, ..default() };
        head.spawn(notes).with_children(|notes| {
            text(notes, "Click a line, then press its new key.", 13.0, MUTED, None, ());
            notes.spawn(Node { column_gap: Val::Px(4.0), ..default() }).with_children(|legend| {
                text(legend, "In brass:", 13.0, GOLD, None, Face::Strong);
                text(legend, "not the preset's key.", 13.0, MUTED, None, ());
                text(legend, "In red:", 13.0, BAD, None, Face::Strong);
                text(legend, "left without one.", 13.0, MUTED, None, ());
            });
        });
    });
}

fn spawn_list(window: &mut ChildSpawnerCommands<'_>, cfg: &KeybindConfig) {
    let area = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), ..default() };
    window.spawn(area).with_children(|area| {
        let node = Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            align_items: AlignItems::FlexStart,
            column_gap: Val::Px(26.0),
            overflow: Overflow::scroll_y(),
            ..default()
        };
        area.spawn((KeybindListScroll, node, ScrollPosition::default())).with_children(|list| {
            for sections in SECTION_COLUMNS {
                let column = Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.0,
                    ..default()
                };
                list.spawn(column).with_children(|column| {
                    for (title, actions) in sections.iter().map(|section| UI_SECTIONS[*section]) {
                        spawn_section_header(column, title);
                        for action in actions {
                            spawn_binding_row(column, *action, cfg);
                        }
                        for (what, how) in notes_of(title) {
                            spawn_note(column, what, how);
                        }
                    }
                });
            }
        });
        let node = Node { position_type: PositionType::Absolute, right: Val::Px(-14.0), width: Val::Px(3.0), display: Display::None, ..default() };
        area.spawn((KeybindScrollThumb, Skin::Hairline, node, BackgroundColor(Color::NONE), Pickable::IGNORE));
    });
}

/// What undoes everything, what the last key did, and the two ways out.
fn spawn_foot(window: &mut ChildSpawnerCommands<'_>, cfg: &KeybindConfig) {
    window.spawn(Node { height: Val::Px(44.0), ..line(12.0) }).with_children(|foot| {
        let quiet = |action| (KeybindFooterBtn(action), ThemedButton::Tool);
        button(foot, quiet(KeybindFooterAction::ResetDefaults), "RESET DEFAULTS", (), Val::Px(146.0), 36.0, 17.0, ROW_BG, STEEL_EDGE);
        let room = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() };
        foot.spawn(room).with_children(|room| text(room, &cfg.status_msg, 14.0, MUTED, None, KeybindStatusText));
        button(foot, quiet(KeybindFooterAction::Cancel), "CANCEL", (), Val::Px(100.0), 36.0, 17.0, ROW_BG, STEEL_EDGE);
        let save = (KeybindFooterBtn(KeybindFooterAction::SaveAndClose), ThemedButton::Cta);
        button(foot, save, "SAVE & CLOSE", (), Val::Px(200.0), 44.0, 22.0, GO, GO_EDGE);
    });
}

fn spawn_section_header(column: &mut ChildSpawnerCommands<'_>, title: &str) {
    let node = Node {
        height: Val::Px(SECTION_HEIGHT),
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::FlexEnd,
        padding: UiRect::bottom(Val::Px(4.0)),
        row_gap: Val::Px(3.0),
        flex_shrink: 0.0,
        ..default()
    };
    column.spawn(node).with_children(|heading| {
        text(heading, title, 15.0, BRASS, None, Face::Display);
        hairline(heading);
    });
}

/// A line of [`SECTION_NOTES`]: quieter than a key that can be changed, and without its cap.
fn spawn_note(column: &mut ChildSpawnerCommands<'_>, what: &str, how: &str) {
    column.spawn(Node { height: Val::Px(NOTE_HEIGHT), justify_content: JustifyContent::SpaceBetween, ..line(8.0) }).with_children(|row| {
        for (words, face) in [(what, Face::Body), (how, Face::Strong)] {
            text(row, words, 13.0, MUTED, None, (KeybindNote, face));
        }
    });
}

const PRESS_A_KEY: &str = "Press a key...";

/// What the key of `action` is written in: brass where it is not the one of the preset, red where
/// that leaves the action without one.
fn key_ink(cfg: &KeybindConfig, preset: &BTreeMap<KeyAction, KeyChord>, action: KeyAction) -> Color {
    let bound = cfg.bindings.get(&action).is_some_and(KeyChord::is_bound);
    match (cfg.listening_for == Some(action), cfg.bindings.get(&action) == preset.get(&action)) {
        (true, _) => PAPER,
        (false, false) => if bound { GOLD } else { BAD },
        (false, true) => if bound { PAPER } else { MUTED },
    }
}

fn key_text(cfg: &KeybindConfig, action: KeyAction) -> String {
    if cfg.listening_for == Some(action) { PRESS_A_KEY.into() } else { cfg.row_label(action) }
}

fn spawn_binding_row(column: &mut ChildSpawnerCommands<'_>, action: KeyAction, cfg: &KeybindConfig) {
    let node = Node { height: Val::Px(KEYBIND_ROW_HEIGHT), ..line(5.0) };
    let look = (ThemedButton::Link, BackgroundColor(ROW_BG), BorderColor::all(Color::NONE), FocusPolicy::Block);
    column.spawn((Button, KeybindRowButton(action), node, look)).with_children(|row| {
        row.spawn((
            Text::new(action.title()),
            TextFont { font_size: FontSize::Px(15.0), ..default() },
            TextLayout::linebreak(bevy::text::LineBreak::NoWrap),
            TextColor(PAPER),
            Face::Body,
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
        row.spawn((Node { flex_grow: 1.0, ..default() }, FocusPolicy::Pass, Pickable::IGNORE));
        let cap = Node {
            min_width: Val::Px(104.0),
            height: Val::Px(KEYBIND_ROW_HEIGHT - 5.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            flex_shrink: 0.0,
            ..default()
        };
        // Painted as a small field, but the whole line is what the pointer finds.
        let look = (ThemedButton::Chip, Interaction::None, BackgroundColor(FIELD_BG), BorderColor::all(STEEL_EDGE));
        row.spawn((KeybindKeyCap(action), cap, look, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|cap| {
            cap.spawn((
                KeybindRowLabel(action),
                Text::new(key_text(cfg, action)),
                TextFont { font_size: FontSize::Px(14.0), ..default() },
                TextLayout::linebreak(bevy::text::LineBreak::NoWrap),
                TextColor(PAPER),
                Face::Strong,
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
        });
    });
}

/// Apply one captured key to `cfg`: Escape cancels, anything else binds `action`
/// (swapping any clash). Returns `true` when capture ended.
pub fn apply_captured_key(
    cfg: &mut KeybindConfig,
    action: KeyAction,
    code: KeyCode,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> bool {
    if code == KeyCode::Escape {
        cfg.listening_for = None;
        cfg.status_msg = "Remap cancelled.".to_string();
        return true;
    }
    let Some(name) = code_to_key(code) else {
        return false;
    };
    let moved = cfg.rebind(
        action,
        KeyChord {
            key: name.to_string(),
            ctrl,
            shift,
            alt,
        },
    );
    cfg.listening_for = None;
    cfg.displaced = moved.iter().map(|(other, _)| *other).collect();
    let shown = cfg.label(action);
    cfg.status_msg = format!("Bound {action} -> {shown}");
    if !moved.is_empty() {
        let moved: Vec<String> = moved.iter().map(|(other, chord)| format!("{other} -> {}", chord.label())).collect();
        cfg.status_msg.push_str(&format!(" ({})", moved.join(", ")));
    }
    true
}

/// For the capture of the window: a few keys that are not the preset's, one action left without
/// a key, and one that waits for its new one.
pub(crate) fn stage_hotkeys_demo(cfg: &mut KeybindConfig) {
    cfg.set_preset(HotkeyPreset::GridDefault);
    cfg.rebind(KeyAction::PauseGame, bare("KeyJ"));
    cfg.rebind(KeyAction::TeamChat, KeyChord::unbound());
    let taken = cfg.bindings[&KeyAction::SelectTier2].clone();
    cfg.displaced = cfg.rebind(KeyAction::SelectTier1, taken).into_iter().map(|(other, _)| other).collect();
    cfg.listening_for = Some(KeyAction::NextIdleVehicle);
    cfg.status_msg = capture_prompt(KeyAction::NextIdleVehicle);
    cfg.modal_open = true;
}

/// Queries the hotkey modal writes each frame, bundled to stay under Bevy's
/// 16-parameter limit. The `Without` filters keep every `Text` / `BackgroundColor`
/// borrow disjoint.
#[allow(clippy::type_complexity)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct KeybindModalUi<'w, 's> {
    root_q: Query<'w, 's, &'static mut Node, (With<KeybindModalRoot>, Without<UnsavedPromptRoot>)>,
    open_q: Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<KeybindOpenButton>)>,
    row_click_q:
        Query<'w, 's, (&'static KeybindRowButton, &'static Interaction), Changed<Interaction>>,
    footer_click_q:
        Query<'w, 's, (&'static KeybindFooterBtn, &'static Interaction), Changed<Interaction>>,
    preset_click_q:
        Query<'w, 's, (&'static KeybindPresetBtn, &'static Interaction), Changed<Interaction>>,
    bind_text_q: Query<
        'w,
        's,
        (
            &'static KeybindRowLabel,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<KeybindStatusText>,
    >,
    row_style_q: Query<
        'w,
        's,
        (&'static KeybindRowButton, &'static Interaction, &'static mut BackgroundColor),
        (Without<KeybindPresetBtn>, Without<UnsavedIn>, Without<KeybindKeyCap>),
    >,
    cap_style_q: Query<
        'w,
        's,
        (&'static KeybindKeyCap, &'static ChildOf, &'static mut BackgroundColor, &'static mut BorderColor),
        (Without<KeybindPresetBtn>, Without<UnsavedIn>, Without<KeybindRowButton>),
    >,
    preset_style_q: Query<
        'w,
        's,
        (&'static KeybindPresetBtn, &'static mut BackgroundColor, &'static mut BorderColor),
        (Without<KeybindRowButton>, Without<UnsavedIn>, Without<KeybindKeyCap>),
    >,
    status_q: Query<
        'w,
        's,
        (&'static mut Text, &'static mut TextColor),
        (
            With<KeybindStatusText>,
            Without<KeybindRowLabel>,
        ),
    >,
    scroll_q: Query<'w, 's, (&'static mut ScrollPosition, &'static ComputedNode), With<KeybindListScroll>>,
    thumb_q: Query<
        'w,
        's,
        &'static mut Node,
        (With<KeybindScrollThumb>, Without<KeybindModalRoot>, Without<UnsavedPromptRoot>),
    >,
    wheel: MessageReader<'w, 's, bevy::input::mouse::MouseWheel>,
    prompt: UnsavedPrompt<'w, 's>,
    lobby: Option<Res<'w, crate::lobby::LobbyState>>,
}

/// Clicks, capture, Escape, scrolling and the overlay's labels.
///
/// While `modal_open` is set, `ctrl.ui_pointer_busy` is forced on. Clicking a
/// row arms capture. The next non-modifier key stores that chord (swapping any
/// clash). A preset button switches every chord at once. Every change is in use at once,
/// and is written when the player saves; Escape is [`KeybindConfig::step_back`]. When
/// something else closes the overlay, or a match begins under it, the changes are kept and
/// saved.
pub fn handle_keybind_modal(
    keys: Res<ButtonInput<KeyCode>>,
    mut cfg: ResMut<KeybindConfig>,
    mut ctrl: ResMut<PlayerControlState>,
    mut ui: KeybindModalUi,
    mut was_in_menu: Local<bool>,
) {
    let in_menu = ui.lobby.as_ref().is_some_and(|lobby| lobby.open);
    if std::mem::replace(&mut *was_in_menu, in_menu) && !in_menu && cfg.before.is_some() {
        cfg.modal_open = false;
        cfg.listening_for = None;
    }
    if ui
        .open_q
        .iter()
        .any(|interaction| *interaction == Interaction::Pressed)
    {
        if cfg.modal_open {
            cfg.ask_or_close();
        } else {
            cfg.modal_open = true;
            cfg.listening_for = None;
        }
    }

    if cfg.modal_open && cfg.before.is_none() {
        cfg.before = Some((cfg.preset, cfg.bindings.clone()));
    }
    if cfg.modal_open && cfg.asking {
        match ui.prompt.answer(UnsavedIn::Hotkeys) {
            // A failure keeps the window open, to be read.
            Some(UnsavedChoice::Save) => cfg.modal_open = !cfg.keep_edits(),
            Some(UnsavedChoice::Discard) => {
                cfg.drop_edits();
                cfg.modal_open = false;
            }
            Some(UnsavedChoice::KeepEditing) => cfg.asking = false,
            None => {}
        }
        ui.wheel.clear();
    } else if cfg.modal_open {
        for (button, interaction) in &ui.row_click_q {
            if *interaction == Interaction::Pressed {
                cfg.listening_for = Some(button.0);
                cfg.displaced.clear();
                cfg.status_msg = capture_prompt(button.0);
            }
        }
        for (button, interaction) in &ui.preset_click_q {
            if *interaction == Interaction::Pressed {
                cfg.apply_preset(button.0);
            }
        }
        for (button, interaction) in &ui.footer_click_q {
            if *interaction != Interaction::Pressed {
                continue;
            }
            match button.0 {
                KeybindFooterAction::ResetDefaults => cfg.reset_defaults(),
                KeybindFooterAction::Cancel => cfg.ask_or_close(),
                KeybindFooterAction::SaveAndClose => {
                    cfg.listening_for = None;
                    cfg.modal_open = !cfg.keep_edits();
                }
            }
        }

        if let Some(action) = cfg.listening_for
            && let Some(code) = capture_key(&keys)
        {
            apply_captured_key(
                &mut cfg,
                action,
                code,
                ctrl_held(&keys),
                shift_held(&keys),
                alt_held(&keys),
            );
        }

        // Mouse wheel scrolls the list.
        let mut lines = 0.0;
        for ev in ui.wheel.read() {
            lines += match ev.unit {
                bevy::input::mouse::MouseScrollUnit::Line => ev.y,
                bevy::input::mouse::MouseScrollUnit::Pixel => ev.y / KEYBIND_WHEEL_LINE_PX,
            };
        }
        for (mut scroll, node) in &mut ui.scroll_q {
            let scale = node.inverse_scale_factor();
            let (viewport, content) = (node.size().y * scale, node.content_size().y * scale);
            if lines != 0.0 {
                scroll.y = keybind_list_scroll(scroll.y, lines, content, viewport);
            }
            for mut thumb in &mut ui.thumb_q {
                let more = viewport > 0.0 && content > viewport + 1.0;
                crate::lobby::set_display(&mut thumb, more);
                let part = |px: f32| Val::Percent(px / content.max(1.0) * 100.0);
                let (top, height) = (part(scroll.y), part(viewport));
                if more && (thumb.top, thumb.height) != (top, height) {
                    (thumb.top, thumb.height) = (top, height);
                }
            }
        }
    } else {
        ui.wheel.clear();
    }
    if !cfg.modal_open && cfg.before.is_some() {
        if cfg.is_edited() {
            cfg.keep_edits();
        }
        cfg.before = None;
        cfg.asking = false;
    }
    let asking = cfg.modal_open && cfg.asking;
    ui.prompt.show(UnsavedIn::Hotkeys, asking);

    if let Ok(mut root) = ui.root_q.single_mut() {
        root.display = if cfg.modal_open {
            Display::Flex
        } else {
            Display::None
        };
    }

    if !cfg.modal_open {
        return;
    }
    ctrl.ui_pointer_busy = true;
    let preset = preset_bindings(cfg.preset);
    for (label, mut text, mut color) in &mut ui.bind_text_q {
        let value = key_text(&cfg, label.0);
        if text.0 != value {
            text.0 = value;
        }
        set_color(&mut color, key_ink(&cfg, &preset, label.0));
    }
    for (button, _, mut background) in &mut ui.row_style_q {
        background.0 = if cfg.listening_for == Some(button.0) { ROW_ON } else { ROW_BG };
    }
    for (KeybindKeyCap(action), row, mut background, mut border) in &mut ui.cap_style_q {
        let over = ui.row_style_q.get(row.parent()).is_ok_and(|(_, pointer, _)| *pointer != Interaction::None);
        let marked = over || cfg.displaced.contains(action);
        background.0 = if cfg.listening_for == Some(*action) { BRASS_DIM } else { FIELD_BG };
        *border = BorderColor::all(if marked { BRASS } else { STEEL_EDGE });
    }
    for (button, mut background, mut border) in &mut ui.preset_style_q {
        let (bg, edge) = if cfg.preset == button.0 { (ROW_ON, BRASS) } else { (ROW_BG, STEEL_EDGE) };
        background.0 = bg;
        *border = BorderColor::all(edge);
    }
    let failed = cfg.status_msg.contains("failed") || cfg.status_msg.contains("Could not");
    for (mut text, mut color) in &mut ui.status_q {
        if text.0 != cfg.status_msg {
            text.0 = cfg.status_msg.clone();
        }
        let ink = if failed { BAD } else if cfg.displaced.is_empty() { MUTED } else { GOLD };
        set_color(&mut color, ink);
    }
}

macro_rules! key_codes {
    ($($name:ident),* $(,)?) => {
        /// `KeyCode` for a stored name such as `"KeyA"` or `"Numpad0"`.
        pub fn key_to_code(name: &str) -> Option<KeyCode> {
            match name {
                $(stringify!($name) => Some(KeyCode::$name),)*
                _ => None,
            }
        }

        /// Stable name for `code`, or `None` for an unidentified native code.
        pub fn code_to_key(code: KeyCode) -> Option<&'static str> {
            match code {
                $(KeyCode::$name => Some(stringify!($name)),)*
                KeyCode::Unidentified(_) => None,
            }
        }

        #[cfg(test)]
        const ALL_NAMED_KEY_CODES: &[KeyCode] = &[$(KeyCode::$name),*];
    };
}

key_codes! {
    Backquote, Backslash, BracketLeft, BracketRight, Comma,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    Equal, IntlBackslash, IntlRo, IntlYen,
    KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM,
    KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    Minus, Period, Quote, Semicolon, Slash,
    AltLeft, AltRight, Backspace, CapsLock, ContextMenu,
    ControlLeft, ControlRight, Enter, SuperLeft, SuperRight, ShiftLeft, ShiftRight,
    Space, Tab, Convert, KanaMode, Lang1, Lang2, Lang3, Lang4, Lang5, NonConvert,
    Delete, End, Help, Home, Insert, PageDown, PageUp,
    ArrowDown, ArrowLeft, ArrowRight, ArrowUp, NumLock,
    Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
    NumpadAdd, NumpadBackspace, NumpadClear, NumpadClearEntry, NumpadComma, NumpadDecimal,
    NumpadDivide, NumpadEnter, NumpadEqual, NumpadHash,
    NumpadMemoryAdd, NumpadMemoryClear, NumpadMemoryRecall, NumpadMemoryStore, NumpadMemorySubtract,
    NumpadMultiply, NumpadParenLeft, NumpadParenRight, NumpadStar, NumpadSubtract,
    Escape, Fn, FnLock, PrintScreen, ScrollLock, Pause,
    BrowserBack, BrowserFavorites, BrowserForward, BrowserHome, BrowserRefresh, BrowserSearch,
    BrowserStop, Eject, LaunchApp1, LaunchApp2, LaunchMail,
    MediaPlayPause, MediaSelect, MediaStop, MediaTrackNext, MediaTrackPrevious,
    Power, Sleep, AudioVolumeDown, AudioVolumeMute, AudioVolumeUp, WakeUp,
    Meta, Hyper, Turbo, Abort, Resume, Suspend,
    Again, Copy, Cut, Find, Open, Paste, Props, Select, Undo, Hiragana, Katakana,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20,
    F21, F22, F23, F24, F25, F26, F27, F28, F29, F30, F31, F32, F33, F34, F35
}

#[cfg(test)]
mod tests {
    use bevy::input::keyboard::NativeKeyCode;

    use super::*;

    fn keys_down(codes: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut keys = ButtonInput::default();
        for code in codes {
            keys.press(*code);
        }
        keys
    }

    fn chord(bindings: &BTreeMap<KeyAction, KeyChord>, action: KeyAction) -> &KeyChord {
        bindings
            .get(&action)
            .unwrap_or_else(|| panic!("missing {action}"))
    }

    #[test]
    fn retail_bindings_cover_every_action_and_round_trip() {
        let bindings = default_bindings();
        assert_eq!(bindings.len(), KeyAction::ALL.len());
        let expected = [
            (KeyAction::AttackMove, "None", false, false, false),
            (KeyAction::AttackGround, "None", false, false, false),
            (KeyAction::Stop, "None", false, false, false),
            (KeyAction::Retreat, "None", false, false, false),
            (KeyAction::Reinforce, "None", false, false, false),
            (KeyAction::ReverseDrive, "KeyU", false, false, false),
            (KeyAction::PrimaryBuildMenu, "None", false, false, false),
            (KeyAction::SecondaryBuildMenu, "KeyB", false, false, false),
            (KeyAction::SelectHq, "F1", false, false, false),
            (KeyAction::SelectTier1, "F2", false, false, false),
            (KeyAction::SelectTier2, "F3", false, false, false),
            (KeyAction::SelectTier3, "F4", false, false, false),
            (KeyAction::SelectTier4, "F5", false, false, false),
            (KeyAction::PingCapture, "KeyC", true, false, false),
            (KeyAction::PingAttack, "KeyA", true, false, false),
            (KeyAction::PingDefend, "KeyD", true, false, false),
            (KeyAction::ToggleTacticalMap, "Backquote", false, false, false),
            (KeyAction::NextIdleVehicle, "Slash", false, false, true),
            (KeyAction::NextIdleInfantry, "Period", false, false, true),
            (KeyAction::AllVehicles, "Slash", true, false, false),
            (KeyAction::AllInfantry, "Period", true, false, false),
            (KeyAction::CycleSubSelection, "Tab", false, false, false),
            (KeyAction::ClearSelection, "Escape", false, false, false),
            (KeyAction::ResetCameraTilt, "Backspace", false, false, false),
            (KeyAction::CameraRotateLeft, "KeyQ", false, false, false),
            (KeyAction::CameraRotateRight, "KeyE", false, false, false),
            (KeyAction::TeamChat, "Enter", false, false, false),
            (KeyAction::AllChat, "Enter", false, true, false),
            (KeyAction::ControlGroup0, "Digit0", false, false, false),
            (KeyAction::ControlGroup1, "Digit1", false, false, false),
            (KeyAction::ControlGroup2, "Digit2", false, false, false),
            (KeyAction::ControlGroup3, "Digit3", false, false, false),
            (KeyAction::ControlGroup4, "Digit4", false, false, false),
            (KeyAction::ControlGroup5, "Digit5", false, false, false),
            (KeyAction::ControlGroup6, "Digit6", false, false, false),
            (KeyAction::ControlGroup7, "Digit7", false, false, false),
            (KeyAction::ControlGroup8, "Digit8", false, false, false),
            (KeyAction::ControlGroup9, "Digit9", false, false, false),
            (KeyAction::PauseGame, "Pause", false, false, false),
            (KeyAction::ToggleMenu, "F10", false, false, false),
            (KeyAction::ToggleAiTakeover, "F11", false, false, false),
            (KeyAction::ToggleTacticalMapAlt, "Numpad0", false, false, false),
            (KeyAction::NextIdleBuilder, "Comma", false, false, true),
            (KeyAction::CameraSpot1, "Numpad1", false, false, false),
            (KeyAction::CameraSpot2, "Numpad2", false, false, false),
            (KeyAction::CameraSpot3, "Numpad3", false, false, false),
            (KeyAction::CameraSpot4, "Numpad4", false, false, false),
            (KeyAction::CameraPanUp, "ArrowUp", false, false, false),
            (KeyAction::CameraPanDown, "ArrowDown", false, false, false),
            (KeyAction::CameraPanLeft, "ArrowLeft", false, false, false),
            (KeyAction::CameraPanRight, "ArrowRight", false, false, false),
            (KeyAction::ThrowGrenade, "None", false, false, false),
            (KeyAction::ThrowAtGrenade, "None", false, false, false),
            (KeyAction::Oorah, "None", false, false, false),
            (KeyAction::UnloadTransport, "None", false, false, false),
            (KeyAction::GridSlot1, "KeyQ", false, false, false),
            (KeyAction::GridSlot2, "KeyW", false, false, false),
            (KeyAction::GridSlot3, "KeyE", false, false, false),
            (KeyAction::GridSlot4, "KeyR", false, false, false),
            (KeyAction::GridSlot5, "KeyA", false, false, false),
            (KeyAction::GridSlot6, "KeyS", false, false, false),
            (KeyAction::GridSlot7, "KeyD", false, false, false),
            (KeyAction::GridSlot8, "KeyF", false, false, false),
            (KeyAction::GridSlot9, "KeyZ", false, false, false),
            (KeyAction::GridSlot10, "KeyX", false, false, false),
            (KeyAction::GridSlot11, "KeyC", false, false, false),
            (KeyAction::GridSlot12, "KeyV", false, false, false),
            (KeyAction::Repair, "None", false, false, false),
            (KeyAction::HoldFire, "None", false, false, false),
            (KeyAction::Salvage, "None", false, false, false),
            (KeyAction::CycleStance, "KeyK", false, false, false),
            (KeyAction::CancelProduction, "Delete", false, false, false),
            (KeyAction::JumpToEvent, "Space", false, false, false),
            (KeyAction::CommanderAbility1, "F1", false, true, false),
            (KeyAction::CommanderAbility2, "F2", false, true, false),
            (KeyAction::CommanderAbility3, "F3", false, true, false),
            (KeyAction::CommanderAbility4, "F4", false, true, false),
            (KeyAction::CommanderAbility5, "F5", false, true, false),
        ];
        assert_eq!(expected.len(), KeyAction::ALL.len());
        for (action, key, ctrl, shift, alt) in expected {
            let found = chord(&bindings, action);
            assert_eq!(found.key, key, "{action}");
            assert_eq!(
                (found.ctrl, found.shift, found.alt),
                (ctrl, shift, alt),
                "{action}"
            );
            if key == UNBOUND_KEY {
                assert!(!found.is_bound(), "{action}");
                continue;
            }
            let code = key_to_code(&found.key).unwrap_or_else(|| panic!("no code for {action}"));
            assert_eq!(code_to_key(code), Some(found.key.as_str()));
            assert_eq!(key_to_code(code_to_key(code).unwrap()), Some(code));
        }
    }

    #[test]
    fn camera_spots_jump_bare_save_with_ctrl_and_stay_clear_of_every_other_key() {
        for preset in HotkeyPreset::ALL {
            let mut cfg = KeybindConfig::default();
            cfg.set_preset(preset);
            assert!(binding_conflicts(&cfg.bindings).is_empty(), "{preset:?}");
            for (slot, code) in
                [KeyCode::Numpad1, KeyCode::Numpad2, KeyCode::Numpad3, KeyCode::Numpad4].into_iter().enumerate()
            {
                let save = keys_down(&[KeyCode::ControlLeft, code]);
                assert_eq!(cfg.camera_spot_just_pressed(&keys_down(&[code])), Some((slot, false)));
                assert_eq!(cfg.camera_spot_just_pressed(&save), Some((slot, true)));
                assert_eq!(cfg.camera_spot_just_pressed(&keys_down(&[KeyCode::AltLeft, code])), None);
                // Neither press is a control group or fires another action.
                assert_eq!(cfg.control_group_just_pressed(&save), None);
                assert!(!KeyAction::ALL.into_iter().any(|a| cfg.just_pressed(a, &save)));
            }
            // The debug views and the menu keys are nobody's camera spot.
            for code in [KeyCode::F6, KeyCode::F7, KeyCode::F8, KeyCode::F9, KeyCode::F10, KeyCode::F11] {
                assert_eq!(cfg.camera_spot_just_pressed(&keys_down(&[KeyCode::ControlLeft, code])), None);
            }
        }
    }

    #[test]
    fn tab_can_be_given_to_the_tactical_map() {
        let mut cfg = KeybindConfig::default();
        let tab = keys_down(&[KeyCode::Tab]);
        assert!(!cfg.just_pressed(KeyAction::ToggleTacticalMapAlt, &tab));
        let moved = cfg.rebind(KeyAction::ToggleTacticalMapAlt, bare("Tab"));
        assert_eq!(moved, vec![(KeyAction::CycleSubSelection, bare("Numpad0"))], "the two trade keys");
        assert!(cfg.just_pressed(KeyAction::ToggleTacticalMapAlt, &tab));
        assert!(!cfg.held(KeyAction::CycleSubSelection, &tab), "the Team Status overlay lets go of Tab");
        assert!(cfg.just_pressed(KeyAction::ToggleTacticalMap, &keys_down(&[KeyCode::Backquote])));
    }

    #[test]
    fn every_named_keycode_round_trips() {
        assert!(key_to_code("").is_none());
        assert!(key_to_code("NotAKey").is_none());
        assert!(code_to_key(KeyCode::Unidentified(NativeKeyCode::Unidentified)).is_none());
        for code in ALL_NAMED_KEY_CODES {
            let name = code_to_key(*code).unwrap_or_else(|| panic!("unnamed {code:?}"));
            assert_eq!(key_to_code(name), Some(*code));
        }
    }

    #[test]
    fn modifier_chords_do_not_fire_the_bare_key() {
        // Classic: the layout where Attack Move has a letter of its own.
        let mut cfg = KeybindConfig::default();
        cfg.set_preset(HotkeyPreset::Classic);

        let bare_a = keys_down(&[KeyCode::KeyA]);
        assert!(cfg.just_pressed(KeyAction::AttackMove, &bare_a));
        assert!(!cfg.just_pressed(KeyAction::PingAttack, &bare_a));

        let ctrl_a = keys_down(&[KeyCode::ControlLeft, KeyCode::KeyA]);
        assert!(
            !cfg.just_pressed(KeyAction::AttackMove, &ctrl_a),
            "Ctrl+A must not attack-move"
        );
        assert!(cfg.just_pressed(KeyAction::PingAttack, &ctrl_a));

        let ctrl_alt_a = keys_down(&[KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::KeyA]);
        assert!(!cfg.just_pressed(KeyAction::AttackMove, &ctrl_alt_a));
        assert!(!cfg.just_pressed(KeyAction::PingAttack, &ctrl_alt_a));

        let bare_c = KeyChord {
            key: "KeyC".to_string(),
            ctrl: false,
            shift: false,
            alt: false,
        };
        let ctrl_c = keys_down(&[KeyCode::ControlLeft, KeyCode::KeyC]);
        assert!(!bare_c.just_pressed(&ctrl_c), "Ctrl+C must not fire bare C");
        assert!(cfg.just_pressed(KeyAction::PingCapture, &ctrl_c));
        assert!(!cfg.just_pressed(KeyAction::PingCapture, &bare_a));

        let enter = keys_down(&[KeyCode::Enter]);
        assert!(cfg.just_pressed(KeyAction::TeamChat, &enter));
        assert!(!cfg.just_pressed(KeyAction::AllChat, &enter));

        let shift_enter = keys_down(&[KeyCode::ShiftRight, KeyCode::Enter]);
        assert!(
            !cfg.just_pressed(KeyAction::TeamChat, &shift_enter),
            "Shift+Enter must not open team chat"
        );
        assert!(cfg.just_pressed(KeyAction::AllChat, &shift_enter));

        let alt_period = keys_down(&[KeyCode::AltLeft, KeyCode::Period]);
        assert!(cfg.just_pressed(KeyAction::NextIdleInfantry, &alt_period));
        assert!(!cfg.just_pressed(KeyAction::AllInfantry, &alt_period));

        let ctrl_period = keys_down(&[KeyCode::ControlLeft, KeyCode::Period]);
        assert!(!cfg.just_pressed(KeyAction::NextIdleInfantry, &ctrl_period));
        assert!(cfg.just_pressed(KeyAction::AllInfantry, &ctrl_period));

        let alt_slash = keys_down(&[KeyCode::AltRight, KeyCode::Slash]);
        assert!(cfg.just_pressed(KeyAction::NextIdleVehicle, &alt_slash));
        assert!(!cfg.just_pressed(KeyAction::AllVehicles, &alt_slash));

        let ctrl_slash = keys_down(&[KeyCode::ControlRight, KeyCode::Slash]);
        assert!(!cfg.just_pressed(KeyAction::NextIdleVehicle, &ctrl_slash));
        assert!(cfg.just_pressed(KeyAction::AllVehicles, &ctrl_slash));
    }

    #[test]
    fn each_default_requires_its_own_modifiers() {
        let cfg = KeybindConfig::default();
        for action in KeyAction::ALL {
            let chord = chord(&cfg.bindings, action);
            // An order whose letter is a grid key is given from its tile.
            let Some(code) = key_to_code(&chord.key) else {
                assert!(UNIT_ORDERS.contains(&action), "{action} has no key");
                continue;
            };
            let mut held = vec![code];
            if chord.ctrl {
                held.push(KeyCode::ControlLeft);
            }
            if chord.shift {
                held.push(KeyCode::ShiftLeft);
            }
            if chord.alt {
                held.push(KeyCode::AltRight);
            }
            assert!(
                cfg.just_pressed(action, &keys_down(&held)),
                "{action} with its own chord"
            );
            if !chord.ctrl {
                held.push(KeyCode::ControlLeft);
                assert!(
                    !cfg.just_pressed(action, &keys_down(&held)),
                    "extra Ctrl leaked into {action}"
                );
            }
        }
    }

    #[test]
    fn labels_match_the_retail_words() {
        let cfg = KeybindConfig::default();
        assert_eq!(cfg.label(KeyAction::Retreat), "Unbound");
        assert_eq!(cfg.row_label(KeyAction::Retreat), "R (tile)");
        assert_eq!(cfg.label(KeyAction::PingAttack), "Ctrl+A");
        assert_eq!(cfg.label(KeyAction::PingCapture), "Ctrl+C");
        assert_eq!(cfg.label(KeyAction::NextIdleInfantry), "Alt+.");
        assert_eq!(cfg.label(KeyAction::NextIdleVehicle), "Alt+/");
        assert_eq!(cfg.label(KeyAction::AllInfantry), "Ctrl+.");
        assert_eq!(cfg.label(KeyAction::AllVehicles), "Ctrl+/");
        assert_eq!(cfg.label(KeyAction::AllChat), "Shift+Enter");
        assert_eq!(cfg.label(KeyAction::TeamChat), "Enter");
        assert_eq!(cfg.label(KeyAction::ToggleTacticalMap), "`");
        assert_eq!(cfg.label(KeyAction::ToggleTacticalMapAlt), "Numpad 0");
        assert_eq!(cfg.label(KeyAction::PauseGame), "Pause");
        assert_eq!(cfg.label(KeyAction::SelectHq), "F1");
        assert_eq!(cfg.label(KeyAction::ToggleMenu), "F10");
        assert_eq!(cfg.label(KeyAction::ControlGroup0), "0");
        assert_eq!(cfg.label(KeyAction::ControlGroup9), "9");
        assert_eq!(cfg.label(KeyAction::ClearSelection), "Escape");
        assert_eq!(cfg.label(KeyAction::ResetCameraTilt), "Backspace");
        assert_eq!(cfg.label(KeyAction::CycleSubSelection), "Tab");
    }

    #[test]
    fn control_group_selects_on_the_bare_key_and_assigns_with_ctrl() {
        let cfg = KeybindConfig::default();
        assert_eq!(
            cfg.control_group_just_pressed(&keys_down(&[KeyCode::Digit4])),
            Some((4, false))
        );
        assert_eq!(
            cfg.control_group_just_pressed(&keys_down(&[KeyCode::ControlRight, KeyCode::Digit0])),
            Some((0, true))
        );
        assert_eq!(
            cfg.control_group_just_pressed(&keys_down(&[KeyCode::ShiftLeft, KeyCode::Digit1])),
            None
        );
        assert_eq!(
            cfg.control_group_just_pressed(&keys_down(&[KeyCode::ControlLeft, KeyCode::KeyA])),
            None
        );
        assert!(KeybindConfig::is_modifier_only(KeyCode::ControlLeft));
        assert!(KeybindConfig::is_modifier_only(KeyCode::AltRight));
        assert!(!KeybindConfig::is_modifier_only(KeyCode::KeyA));
        assert!(!KeybindConfig::is_modifier_only(KeyCode::Escape));
    }

    #[test]
    fn double_tap_window_is_four_tenths_of_a_second() {
        let mut cfg = KeybindConfig::default();
        assert!(!cfg.backspace_is_double_tap(1.0));
        assert!(cfg.backspace_is_double_tap(1.4));
        assert!(!cfg.backspace_is_double_tap(1.4));
        assert!(!cfg.backspace_is_double_tap(2.0));
        assert!(!cfg.backspace_is_double_tap(2.4001));
        assert!(cfg.backspace_is_double_tap(2.8));

        assert!(!cfg.control_group_is_double_tap(1, 3.0));
        assert!(!cfg.control_group_is_double_tap(2, 3.2));
        assert!(cfg.control_group_is_double_tap(2, 3.6));
        assert!(!cfg.control_group_is_double_tap(2, 3.7));
        assert_eq!(KeyAction::control_group(4), Some(KeyAction::ControlGroup4));
        assert_eq!(KeyAction::control_group(10), None);
    }

    #[test]
    fn json_round_trips_and_merge_fills_missing_actions() {
        let cfg = KeybindConfig::default();
        let json = serde_json::to_string_pretty(&KeybindFile {
            preset: cfg.preset,
            bindings: cfg.bindings.clone(),
        })
        .unwrap();
        let restored = bindings_from_json(&json).unwrap();
        assert_eq!(restored, cfg.bindings);
        assert!(json.contains("\"AttackMove\""));
        assert!(json.contains("\"key\": \"KeyA\""));
        assert!(json.contains("\"Numpad0\""));

        let partial = r#"{
            "bindings": {
                "AttackMove": {"key": "KeyQ", "ctrl": false, "shift": true, "alt": false}
            }
        }"#;
        let merged = bindings_from_json(partial).unwrap();
        assert_eq!(merged.len(), KeyAction::ALL.len());
        assert_eq!(chord(&merged, KeyAction::AttackMove).key, "KeyQ");
        assert!(chord(&merged, KeyAction::AttackMove).shift);
        assert!(!chord(&merged, KeyAction::Retreat).is_bound(), "R presses the Retreat tile in Grid Default");
        assert!(!chord(&merged, KeyAction::Stop).is_bound(), "S presses the tile of its grid position");
        assert_eq!(chord(&merged, KeyAction::PauseGame).key, "Pause");
        assert_eq!(chord(&merged, KeyAction::ToggleTacticalMap).key, "Backquote");
        // A file from before the second key: Numpad 0 stays, and the new key joins it.
        let numpad = r#""ToggleTacticalMap": {"key": "Numpad0", "ctrl": false, "shift": false, "alt": false}"#;
        let old = bindings_from_json(&format!(r#"{{"bindings": {{{numpad}}}}}"#)).unwrap();
        assert_eq!(chord(&old, KeyAction::ToggleTacticalMap).key, "Backquote");
        assert_eq!(chord(&old, KeyAction::ToggleTacticalMapAlt).key, "Numpad0");
        // Not over a choice of the player's own.
        let taken = format!(
            r#"{{"bindings": {{{numpad}, "SelectHq": {{"key": "Backquote", "ctrl": false, "shift": false, "alt": false}}}}}}"#
        );
        let taken = bindings_from_json(&taken).unwrap();
        assert_eq!(chord(&taken, KeyAction::ToggleTacticalMap).key, "Numpad0");
        assert_eq!(chord(&taken, KeyAction::SelectHq).key, "Backquote");

        assert!(bindings_from_json("{").is_err());
        assert!(bindings_from_json(
            r#"{"bindings":{"NotAnAction":{"key":"KeyA","ctrl":false,"shift":false,"alt":false}}}"#
        )
        .is_err());
    }

    #[test]
    fn sections_list_each_action_once() {
        let mut seen = Vec::new();
        for (_, actions) in UI_SECTIONS {
            seen.extend_from_slice(actions);
        }
        seen.sort();
        let mut all = KeyAction::ALL.to_vec();
        all.sort();
        assert_eq!(seen, all);
    }

    #[test]
    fn q_and_e_rotate_the_camera_while_held() {
        let cfg = KeybindConfig::default();
        assert_eq!(
            chord(&cfg.bindings, KeyAction::CameraRotateLeft).key,
            "KeyQ"
        );
        assert_eq!(
            chord(&cfg.bindings, KeyAction::CameraRotateRight).key,
            "KeyE"
        );
        assert_eq!(cfg.label(KeyAction::CameraRotateLeft), "Q");
        assert_eq!(cfg.label(KeyAction::CameraRotateRight), "E");

        let q = keys_down(&[KeyCode::KeyQ]);
        assert!(cfg.held(KeyAction::CameraRotateLeft, &q));
        assert!(!cfg.held(KeyAction::CameraRotateRight, &q));
        let e = keys_down(&[KeyCode::KeyE]);
        assert!(cfg.held(KeyAction::CameraRotateRight, &e));
        assert!(!cfg.held(KeyAction::CameraRotateLeft, &e));

        // Alt forces a turn, so it never blocks one.
        let alt_q = keys_down(&[KeyCode::AltLeft, KeyCode::KeyQ]);
        assert!(cfg.held(KeyAction::CameraRotateLeft, &alt_q));
        // Ctrl / Shift chords stay with their own orders.
        let shift_q = keys_down(&[KeyCode::ShiftLeft, KeyCode::KeyQ]);
        assert!(!cfg.held(KeyAction::CameraRotateLeft, &shift_q));
        let ctrl_e = keys_down(&[KeyCode::ControlLeft, KeyCode::KeyE]);
        assert!(!cfg.held(KeyAction::CameraRotateRight, &ctrl_e));

        // Still held on the frames after the press, unlike `just_pressed`.
        let mut held = keys_down(&[KeyCode::KeyQ]);
        held.clear();
        assert!(held.pressed(KeyCode::KeyQ));
        assert!(!cfg.just_pressed(KeyAction::CameraRotateLeft, &held));
        assert!(cfg.held(KeyAction::CameraRotateLeft, &held));

        // A remap follows the player's chord.
        let mut remapped = KeybindConfig::default();
        remapped.bindings.insert(
            KeyAction::CameraRotateLeft,
            KeyChord {
                key: "KeyZ".to_string(),
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        assert!(!remapped.held(KeyAction::CameraRotateLeft, &q));
        assert!(remapped.held(KeyAction::CameraRotateLeft, &keys_down(&[KeyCode::KeyZ])));
        assert!(KeyAction::ALL.contains(&KeyAction::CameraRotateLeft));
        assert!(KeyAction::ALL.contains(&KeyAction::CameraRotateRight));
    }

    #[test]
    fn unknown_key_name_never_matches() {
        let chord = KeyChord {
            key: "NotAKey".to_string(),
            ctrl: false,
            shift: false,
            alt: false,
        };
        assert!(!chord.just_pressed(&keys_down(&[KeyCode::KeyA])));
        let mut cfg = KeybindConfig::default();
        cfg.bindings.remove(&KeyAction::Stop);
        assert_eq!(cfg.label(KeyAction::Stop), "Unbound");
        assert!(!cfg.just_pressed(KeyAction::Stop, &keys_down(&[KeyCode::KeyS])));
    }

    fn bare_chord(key: &str) -> KeyChord {
        KeyChord {
            key: key.to_string(),
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "poz2-keybinds-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Bevy only reports overlapping queries when a system initializes.
    #[test]
    fn keybind_modal_system_has_no_conflicting_queries() {
        let mut world = World::new();
        let mut sys = IntoSystem::into_system(handle_keybind_modal);
        sys.initialize(&mut world);
    }

    #[test]
    fn no_preset_has_a_conflict() {
        for preset in HotkeyPreset::ALL {
            let bindings = preset_bindings(preset);
            assert_eq!(bindings.len(), KeyAction::ALL.len(), "{preset:?}");
            assert_eq!(binding_conflicts(&bindings), Vec::new(), "{preset:?}");
        }
    }

    #[test]
    fn wasd_camera_moves_every_order_off_w_a_s_d() {
        let bindings = preset_bindings(HotkeyPreset::WasdCamera);
        for (pan, key) in [
            (KeyAction::CameraPanUp, "KeyW"),
            (KeyAction::CameraPanLeft, "KeyA"),
            (KeyAction::CameraPanDown, "KeyS"),
            (KeyAction::CameraPanRight, "KeyD"),
        ] {
            assert_eq!(chord(&bindings, pan).key, key);
        }
        assert_eq!(chord(&bindings, KeyAction::CameraRotateLeft).key, "KeyQ");
        assert_eq!(chord(&bindings, KeyAction::CameraRotateRight).key, "KeyE");
        for action in KeyAction::ALL {
            if action.is_camera_pan() {
                continue;
            }
            let c = chord(&bindings, action);
            let bare = !c.ctrl && !c.shift && !c.alt;
            assert!(
                !(bare && ["KeyW", "KeyA", "KeyS", "KeyD"].contains(&c.key.as_str())),
                "{action} still sits on bare {}",
                c.key
            );
        }
        // Grid and orders never share Q / E with the rotate keys either.
        for slot in COMMAND_GRID {
            let key = chord(&bindings, *slot).key.as_str();
            assert!(!["KeyQ", "KeyE"].contains(&key), "{slot} on {key}");
        }

        let cfg = KeybindConfig {
            bindings,
            preset: HotkeyPreset::WasdCamera,
            ..KeybindConfig::default()
        };
        let w = keys_down(&[KeyCode::KeyW]);
        assert!(cfg.pan_held(KeyAction::CameraPanUp, &w));
        assert!(!cfg.pan_held(KeyAction::AttackMove, &w));
        for slot in 0..COMMAND_GRID.len() {
            assert!(!cfg.tile_chord(slot.into(), None).is_some_and(|c| c.just_pressed(&w)), "slot {slot}");
        }
        assert!(cfg.key_is_camera_pan(KeyCode::KeyA));
        for order in UNIT_ORDERS {
            assert!(!cfg.just_pressed(*order, &w) && !cfg.just_pressed(*order, &keys_down(&[KeyCode::KeyA])));
        }
        assert_eq!(tile_key(&cfg, 0, KeyAction::AttackMove), "R");
        assert_eq!(tile_key(&cfg, 4, KeyAction::Reinforce), "F");
    }

    /// The key of the tile at grid position `slot` that gives `order`.
    fn tile_key(cfg: &KeybindConfig, slot: usize, order: KeyAction) -> String {
        cfg.tile_chord(Some(slot), Some(order)).map(KeyChord::label).unwrap_or_default()
    }

    /// #126: a tile answers to the key of its grid position; in Classic, which has no grid
    /// keys, to the letter of its order; and a tile without either shows no key at all.
    #[test]
    fn a_tile_takes_the_key_of_its_place_else_of_its_order() {
        let mut cfg = KeybindConfig::default();
        assert_eq!(tile_key(&cfg, 3, KeyAction::Retreat), "R");
        assert_eq!(tile_key(&cfg, 0, KeyAction::AttackMove), "Q");
        assert_eq!(tile_key(&cfg, 1, KeyAction::Stop), "W");
        cfg.set_preset(HotkeyPreset::Classic);
        assert_eq!(tile_key(&cfg, 3, KeyAction::Retreat), "T");
        assert_eq!(tile_key(&cfg, 0, KeyAction::AttackMove), "A");
        assert_eq!(cfg.tile_chord(Some(3), None), None, "no lying letter");
        // A camera-pan key never presses a tile.
        cfg.bindings.insert(KeyAction::GridSlot1, bare_chord("ArrowUp"));
        assert_eq!(cfg.tile_chord(Some(0), None), None);
    }

    /// The orders with a fixed place on the squad card sit where the simulation's card has them.
    #[test]
    fn home_slots_are_the_simulations_top_row() {
        let slots = UNIT_ORDERS.iter().filter_map(|o| Some((o.home_slot()?, *o)));
        let mut slots: Vec<usize> = slots.map(|(slot, _)| slot).collect();
        slots.sort_unstable();
        assert_eq!(slots, [0, 1, 2, 2, 3]);
        let mut cfg = KeybindConfig::default();
        assert_eq!(cfg.order_chord(KeyAction::Retreat).map(KeyChord::label).as_deref(), Some("R"));
        assert_eq!(cfg.order_chord(KeyAction::Stop).map(KeyChord::label).as_deref(), Some("W"));
        assert_eq!(cfg.order_chord(KeyAction::Reinforce), None, "its tile moves about");
        assert_eq!(cfg.row_label(KeyAction::Stop), "W (tile)");
        assert_eq!(cfg.row_label(KeyAction::Reinforce), "On its tile");
        assert_eq!(cfg.row_label(KeyAction::Retreat), "R (tile)");
        cfg.set_preset(HotkeyPreset::Classic);
        assert_eq!(cfg.row_label(KeyAction::Retreat), "T");
        assert_eq!(cfg.row_label(KeyAction::Reinforce), "R");
        assert_eq!(cfg.row_label(KeyAction::GridSlot1), "Unbound");
    }

    /// #126: in every preset, no chord answers to two actions that can be live together. The
    /// only shared keys are the ones that turn the camera while held and press a tile when
    /// tapped.
    #[test]
    fn no_chord_does_two_things_in_any_preset() {
        for preset in HotkeyPreset::ALL {
            let bindings = preset_bindings(preset);
            for (i, a) in KeyAction::ALL.iter().enumerate() {
                for b in &KeyAction::ALL[i + 1..] {
                    let (ca, cb) = (chord(&bindings, *a), chord(&bindings, *b));
                    if ca.is_bound() && ca.same_chord(cb) {
                        let camera = [a, b].iter().any(|x| x.is_camera_rotate());
                        let tile = [a, b].iter().any(|x| x.is_grid_slot() || x.on_its_tile());
                        // The open card gives that key to one tile (`card_key_tests`).
                        let own = [a, b].iter().any(|x| x.keeps_own_key());
                        assert!((camera || own) && tile, "{preset:?}: {} is both {a} and {b}", ca.label());
                    }
                }
            }
        }
    }

    /// #145: Reverse Move is on `U` in every layout, whatever key its place on the grid has.
    #[test]
    fn reverse_move_is_on_u_in_every_preset() {
        for preset in HotkeyPreset::ALL {
            let cfg = KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() };
            assert_eq!(cfg.order_chord(KeyAction::ReverseDrive), Some(&bare_chord("KeyU")), "{preset:?}");
            assert_eq!(cfg.row_label(KeyAction::ReverseDrive), "U", "{preset:?}");
            let pans: Vec<_> = CAMERA_PAN.iter().map(|pan| chord(&cfg.bindings, *pan).key.clone()).collect();
            assert!(!pans.contains(&"KeyU".to_string()), "{preset:?}");
        }
    }

    /// The letters retail itself has for the orders of its card (`data/game/keydefaults.lua`,
    /// `hud_dynamic_classic`) and for the places of the grid (`hud_dynamic_modern`).
    #[test]
    fn live_the_orders_have_retails_own_letters() {
        let Some(vfs) = crate::garrison_render_tests::live_vfs() else {
            eprintln!("skipped: the game is not installed");
            return;
        };
        let bytes = vfs.read("data/game/keydefaults.lua").expect("retail's key defaults");
        let text = String::from_utf8_lossy(&bytes);
        let key = |table: &str, name: &str| -> String {
            let body = text.split_once(&format!("\n\t{table} ")).or_else(|| text.split_once(&format!("\n\t{table}\r"))).unwrap().1;
            let line = body.lines().find(|l| l.trim_start().split(['=', '\t', ' ']).next() == Some(name)).unwrap();
            line.split('"').nth(1).unwrap().to_string()
        };
        let classic = preset_bindings(HotkeyPreset::Classic);
        for (order, name) in [
            (KeyAction::AttackMove, "attackMove"),
            (KeyAction::AttackGround, "attackGround"),
            (KeyAction::Stop, "stop"),
            (KeyAction::Retreat, "retreat"),
            (KeyAction::Reinforce, "reinforce"),
            (KeyAction::ReverseDrive, "reverseMove"),
            (KeyAction::PrimaryBuildMenu, "buildadv"),
            (KeyAction::SecondaryBuildMenu, "build"),
            (KeyAction::UnloadTransport, "unload"),
            (KeyAction::Repair, "repair"),
        ] {
            assert_eq!(chord(&classic, order).label(), key("hud_dynamic_classic", name), "{order}");
        }
        for (action, name) in [
            (KeyAction::CycleSubSelection, "subselect_next"),
            (KeyAction::JumpToEvent, "focus_event_cue"),
        ] {
            assert_eq!(chord(&classic, action).label(), key("hud_static", name), "{action}");
        }
        assert_eq!(key("hud_static", "subselect_previous"), "Control+Tab");
        for number in 0..10u8 {
            let label = chord(&classic, KeyAction::control_group(number).unwrap()).label();
            assert_eq!(key("hud_static", &format!("hkgroup_select{number}")), label);
            assert_eq!(key("hud_static", &format!("hkgroup_set{number}")), format!("Control+{label}"));
        }
        for (slot, letter) in GRID_RETAIL_LETTERS.iter().enumerate() {
            assert_eq!(*letter, key("hud_dynamic_modern", &format!("command_card_{slot:02}")), "position {slot}");
        }
    }

    /// #145: a saved layout nobody changed ends up with Reverse Move on `U`, also one the first
    /// 0.96.2 builds had left without; a key the player chose stays, `E` as well.
    #[test]
    fn a_saved_layout_reverses_on_u_unless_the_player_chose_a_key() {
        let reverse = |text: &str| keybind_file_from_json(text).unwrap();
        for preset in HotkeyPreset::ALL {
            for untouched in [vec![], vec![(KeyAction::ReverseDrive, KeyChord::unbound())]] {
                let file = reverse(&old_file(preset, &untouched));
                assert_eq!(file.bindings, preset_bindings(preset), "{preset:?} {untouched:?}");
            }
            for key in ["KeyE", "KeyK"] {
                let file = reverse(&old_file(preset, &[(KeyAction::ReverseDrive, bare_chord(key))]));
                assert_eq!(chord(&file.bindings, KeyAction::ReverseDrive).key, key, "{preset:?}");
                let slot = chord(&file.bindings, KeyAction::GridSlot3);
                assert_eq!(slot, chord(&preset_bindings(preset), KeyAction::GridSlot3), "{preset:?}: other cards keep theirs");
                assert_eq!(file.lost, vec![], "{preset:?}");
            }
        }
        // `U` went to something else: it is not taken back.
        let stop = [(KeyAction::Stop, bare_chord("KeyU")), (KeyAction::ReverseDrive, KeyChord::unbound())];
        let file = reverse(&old_file(HotkeyPreset::Classic, &stop));
        assert!(!chord(&file.bindings, KeyAction::ReverseDrive).is_bound());
    }

    /// `preset` as 0.96.1 wrote it to disk, with `changes` the player made.
    fn old_file(preset: HotkeyPreset, changes: &[(KeyAction, KeyChord)]) -> String {
        let mut bindings = letter_layout(preset);
        bindings.extend(changes.iter().cloned());
        serde_json::to_string(&KeybindFile { preset, bindings }).unwrap()
    }

    #[test]
    fn a_file_of_an_older_version_moves_to_the_new_presets_and_keeps_what_the_player_chose() {
        for preset in HotkeyPreset::ALL {
            let file = keybind_file_from_json(&old_file(preset, &[])).unwrap();
            assert_eq!(file.bindings, preset_bindings(preset), "{preset:?}: nothing was changed by hand");
            assert_eq!(file.lost, vec![], "{preset:?}");
        }
        // Chosen keys stay: Stop on J, and Attack Move on F, which takes F from the grid.
        let chosen = [(KeyAction::Stop, bare_chord("KeyJ")), (KeyAction::AttackMove, bare_chord("KeyF"))];
        let file = keybind_file_from_json(&old_file(HotkeyPreset::GridDefault, &chosen)).unwrap();
        assert_eq!(chord(&file.bindings, KeyAction::Stop).key, "KeyJ");
        assert_eq!(chord(&file.bindings, KeyAction::AttackMove).key, "KeyF");
        assert_eq!(file.lost, vec![KeyAction::GridSlot8]);
        assert!(binding_conflicts(&file.bindings).is_empty());
        // Both chosen: the press went to the tile, so the tile keeps the key.
        let both = [(KeyAction::Stop, bare_chord("KeyJ")), (KeyAction::GridSlot2, bare_chord("KeyJ"))];
        let file = keybind_file_from_json(&old_file(HotkeyPreset::GridDefault, &both)).unwrap();
        assert_eq!(chord(&file.bindings, KeyAction::GridSlot2).key, "KeyJ");
        assert_eq!(file.lost, vec![KeyAction::Stop]);
        // A second load changes nothing more.
        let again = serde_json::to_string(&KeybindFile { preset: file.preset, bindings: file.bindings.clone() });
        let again = keybind_file_from_json(&again.unwrap()).unwrap();
        assert_eq!((again.bindings, again.lost), (file.bindings, vec![]));
        // A key the player gave away is not taken back by an action the file does not know.
        let text = r#"{"bindings":{"SelectHq":{"key":"Numpad1","ctrl":false,"shift":false,"alt":false}}}"#;
        let bindings = bindings_from_json(text).unwrap();
        assert_eq!(chord(&bindings, KeyAction::SelectHq).key, "Numpad1");
        assert!(!chord(&bindings, KeyAction::CameraSpot1).is_bound());
    }

    #[test]
    fn presets_switch_in_one_step_and_report_a_custom_layout() {
        let mut cfg = KeybindConfig::default();
        assert!(cfg.matches_preset());
        cfg.apply_preset(HotkeyPreset::WasdCamera);
        assert_eq!(cfg.preset, HotkeyPreset::WasdCamera);
        assert!(cfg.matches_preset());
        assert!(cfg.status_msg.contains("WASD"), "{}", cfg.status_msg);
        cfg.rebind(KeyAction::Retreat, bare_chord("KeyK"));
        assert!(!cfg.matches_preset());
        cfg.reset_defaults();
        assert_eq!(cfg.preset, HotkeyPreset::GridDefault);
        assert_eq!(cfg.bindings, default_bindings());
        assert_eq!(HotkeyPreset::default(), HotkeyPreset::GridDefault);
        let titles: Vec<&str> = HotkeyPreset::ALL.iter().map(|p| p.title()).collect();
        assert_eq!(titles.len(), 3);
        assert!(titles.iter().all(|t| !t.is_empty()));
    }

    #[test]
    fn rebinding_swaps_a_clash_or_clears_it() {
        let mut cfg = KeybindConfig::default();
        cfg.set_preset(HotkeyPreset::Classic);
        // Stop (S) onto Retreat's T: Retreat takes S.
        let moved = cfg.rebind(KeyAction::Stop, bare_chord("KeyT"));
        assert_eq!(moved, vec![(KeyAction::Retreat, bare_chord("KeyS"))]);
        assert_eq!(chord(&cfg.bindings, KeyAction::Stop).key, "KeyT");
        assert_eq!(chord(&cfg.bindings, KeyAction::Retreat).key, "KeyS");
        assert!(binding_conflicts(&cfg.bindings).is_empty());

        // A grid key is a tile's key, so an order gives it up.
        let moved = cfg.rebind(KeyAction::GridSlot1, bare_chord("KeyG"));
        assert_eq!(moved, vec![(KeyAction::AttackGround, KeyChord::unbound())]);
        assert!(binding_conflicts(&cfg.bindings).is_empty());

        // A camera pan conflicts with everything: the order it lands on moves.
        let moved = cfg.rebind(KeyAction::CameraPanUp, bare_chord("KeyU"));
        assert_eq!(moved.iter().map(|m| m.0).collect::<Vec<_>>(), [KeyAction::ReverseDrive]);
        assert_eq!(chord(&cfg.bindings, KeyAction::ReverseDrive).key, "ArrowUp");
        assert!(binding_conflicts(&cfg.bindings).is_empty());

        // An unbound old chord leaves the clashing action unbound.
        cfg.bindings.insert(KeyAction::Oorah, KeyChord::unbound());
        let moved = cfg.rebind(KeyAction::Oorah, bare_chord("KeyB"));
        assert_eq!(moved, vec![(KeyAction::SecondaryBuildMenu, KeyChord::unbound())]);
        assert_eq!(cfg.label(KeyAction::SecondaryBuildMenu), "Unbound");
        assert!(binding_conflicts(&cfg.bindings).is_empty());

        // Q is a grid key that also turns the camera: both make room.
        let mut cfg = KeybindConfig::default();
        let moved = cfg.rebind(KeyAction::Retreat, bare_chord("KeyQ"));
        assert_eq!(moved.iter().map(|m| m.0).collect::<Vec<_>>(), [KeyAction::CameraRotateLeft, KeyAction::GridSlot1]);
        assert!(binding_conflicts(&cfg.bindings).is_empty());
    }

    #[test]
    fn captured_key_binds_escape_cancels_and_neither_saves() {
        let dir = scratch_dir("capture");
        let path = dir.join("keybinds.json");
        let mut cfg = KeybindConfig::load_from(&path);
        assert_eq!(cfg.save_path.as_deref(), Some(path.as_path()));
        cfg.listening_for = Some(KeyAction::AttackMove);
        assert_eq!(
            capture_prompt(KeyAction::AttackMove),
            format!("{}: Press a key... (Esc cancels)", KeyAction::AttackMove)
        );

        assert!(apply_captured_key(&mut cfg, KeyAction::AttackMove, KeyCode::Escape, false, false, false));
        assert_eq!(cfg.listening_for, None);
        assert_eq!(cfg.bindings, default_bindings());
        assert!(!path.exists(), "a cancel writes nothing");

        cfg.listening_for = Some(KeyAction::AttackMove);
        assert!(apply_captured_key(&mut cfg, KeyAction::AttackMove, KeyCode::KeyK, false, true, false));
        assert_eq!(cfg.listening_for, None);
        assert_eq!(cfg.label(KeyAction::AttackMove), "Shift+K");
        assert!(!path.exists(), "the window writes the file, when the player saves");
        cfg.save().unwrap();
        let reloaded = KeybindConfig::load_from(&path);
        assert_eq!(reloaded.bindings, cfg.bindings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_and_custom_bindings_survive_a_save_and_load() {
        let dir = scratch_dir("roundtrip");
        let path = dir.join("nested").join("keybinds.json");
        let missing = KeybindConfig::load_from(&path);
        assert_eq!(missing.preset, HotkeyPreset::GridDefault);
        assert_eq!(missing.bindings, default_bindings());
        assert!(missing.status_msg.is_empty());

        let mut cfg = KeybindConfig::default();
        cfg.set_preset(HotkeyPreset::WasdCamera);
        cfg.rebind(KeyAction::Retreat, bare_chord("KeyK"));
        cfg.save_to(&path).unwrap();
        let loaded = KeybindConfig::load_from(&path);
        assert_eq!(loaded.preset, HotkeyPreset::WasdCamera);
        assert_eq!(loaded.bindings, cfg.bindings);
        assert_eq!(chord(&loaded.bindings, KeyAction::Retreat).key, "KeyK");

        // A file from before presets has no "preset" key: Grid Default fills the gaps.
        std::fs::write(
            &path,
            r#"{"bindings":{"Stop":{"key":"KeyJ","ctrl":false,"shift":false,"alt":false}}}"#,
        )
        .unwrap();
        let old = KeybindConfig::load_from(&path);
        assert_eq!(old.preset, HotkeyPreset::GridDefault);
        assert_eq!(chord(&old.bindings, KeyAction::Stop).key, "KeyJ");
        assert_eq!(chord(&old.bindings, KeyAction::CameraPanUp).key, "ArrowUp");

        // A broken file keeps defaults and says why.
        std::fs::write(&path, "{").unwrap();
        let broken = KeybindConfig::load_from(&path);
        assert_eq!(broken.bindings, default_bindings());
        assert!(broken.status_msg.contains("Could not read keybinds"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keybind_file_lives_in_the_data_dir_unless_overridden() {
        use std::ffi::OsString;
        let data = Some(PathBuf::from("/users/player/.local/share/poz2"));
        assert_eq!(
            resolve_keybind_path(None, data.clone()).unwrap(),
            PathBuf::from("/users/player/.local/share/poz2/keybinds.json")
        );
        assert_eq!(
            resolve_keybind_path(Some(OsString::from("/tmp/k.json")), data.clone()).unwrap(),
            PathBuf::from("/tmp/k.json")
        );
        assert_eq!(
            resolve_keybind_path(Some(OsString::new()), data).unwrap(),
            PathBuf::from("/users/player/.local/share/poz2/keybinds.json"),
            "an empty override counts as unset"
        );
        assert!(resolve_keybind_path(None, None).is_err());
        assert_eq!(KEYBINDS_PATH_ENV, "POZ2_KEYBINDS_PATH");
    }

    /// Issue #172: in every layout each order and view can be given by hand: with a key of its
    /// own, or with the key of the tile it stands on.
    #[test]
    fn every_control_has_a_key_in_every_preset() {
        for preset in HotkeyPreset::ALL {
            let cfg = KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() };
            for action in KeyAction::ALL {
                let grid = COMMAND_GRID.contains(&action);
                let keyed = cfg.live_chord(action).is_some();
                let on_tile = UNIT_ORDERS.contains(&action) && cfg.row_label(action) != "Unbound";
                assert!(keyed || on_tile || (grid && preset == HotkeyPreset::Classic), "{preset:?}: {action}");
            }
        }
    }

    /// The orders that only some squads have: a letter in Classic, their tile elsewhere, and in
    /// every layout the key the player gives them, also after a restart.
    #[test]
    fn repair_hold_fire_and_salvage_have_a_letter_in_classic() {
        let classic = preset_bindings(HotkeyPreset::Classic);
        for (order, letter) in [(KeyAction::Repair, "E"), (KeyAction::HoldFire, "H"), (KeyAction::Salvage, "O")] {
            assert_eq!(chord(&classic, order).label(), letter);
            for preset in [HotkeyPreset::GridDefault, HotkeyPreset::WasdCamera] {
                let mut cfg = KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() };
                assert_eq!(cfg.row_label(order), "On its tile", "{preset:?}");
                assert_eq!(cfg.rebind(order, bare_chord("KeyI")), Vec::new());
                assert_eq!(cfg.row_label(order), "I");
                let saved = serde_json::to_string(&KeybindFile { preset, bindings: cfg.bindings.clone() }).unwrap();
                assert_eq!(bindings_from_json(&saved).unwrap(), cfg.bindings, "{preset:?}");
            }
        }
        // A tap repairs, holding the key turns the camera: only the tile knows of the tap.
        assert!(!actions_conflict(KeyAction::Repair, KeyAction::CameraRotateRight));
        assert!(actions_conflict(KeyAction::Repair, KeyAction::Stop));
    }

    /// Shift, Alt and Ctrl with a group's key, and Shift or Ctrl with Tab; none of them is anything
    /// else as well, and a chord the player used for something is that alone.
    #[test]
    fn held_keys_change_what_a_group_key_does() {
        for preset in HotkeyPreset::ALL {
            let mut cfg = KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() };
            for (number, code) in [(1, KeyCode::Digit1), (9, KeyCode::Digit9), (0, KeyCode::Digit0)] {
                let shift = keys_down(&[KeyCode::ShiftLeft, code]);
                let alt = keys_down(&[KeyCode::AltRight, code]);
                let both = keys_down(&[KeyCode::AltLeft, KeyCode::ShiftLeft, code]);
                assert_eq!((cfg.control_group_added_to(&shift), cfg.control_group_moved_to(&shift)), (Some(number), None));
                assert_eq!((cfg.control_group_added_to(&alt), cfg.control_group_moved_to(&alt)), (None, Some(number)));
                assert_eq!((cfg.control_group_added_to(&both), cfg.control_group_moved_to(&both)), (None, None));
                for keys in [&shift, &alt] {
                    assert_eq!(cfg.control_group_just_pressed(keys), None, "{preset:?}");
                    assert!(!KeyAction::ALL.into_iter().any(|a| cfg.just_pressed(a, keys)), "{preset:?}");
                }
            }
            assert!(cfg.cycles_focus_back(&keys_down(&[KeyCode::ShiftLeft, KeyCode::Tab])));
            assert!(cfg.cycles_focus_back(&keys_down(&[KeyCode::ControlLeft, KeyCode::Tab])), "retail's");
            assert!(!cfg.cycles_focus_back(&keys_down(&[KeyCode::Tab])));
            cfg.rebind(KeyAction::PauseGame, KeyChord { alt: true, ..bare_chord("Digit1") });
            assert_eq!(cfg.control_group_moved_to(&keys_down(&[KeyCode::AltLeft, KeyCode::Digit1])), None);
        }
    }

    /// `P` and `N` are read as raw keys: not once the player has given them away.
    #[test]
    fn a_raw_key_gives_way_to_the_players_choice() {
        let mut cfg = KeybindConfig::default();
        assert!(!cfg.key_is_taken(KeyCode::KeyP) && cfg.key_is_taken(KeyCode::KeyK));
        cfg.rebind(KeyAction::Repair, bare_chord("KeyP"));
        assert!(cfg.key_is_taken(KeyCode::KeyP));
        cfg.rebind(KeyAction::Repair, KeyChord { ctrl: true, ..bare_chord("KeyP") });
        assert!(!cfg.key_is_taken(KeyCode::KeyP), "Ctrl+P is another chord");
    }

    /// The buttons that cancel and scuttle name the key that does it, whatever it is.
    #[test]
    fn a_button_names_the_live_key() {
        let named = |cfg: Option<&KeybindConfig>| KeybindConfig::with_key("Scuttle", KeyAction::CancelProduction, cfg);
        let mut cfg = KeybindConfig::default();
        assert_eq!((named(None), named(Some(&cfg))), ("Scuttle [Del]".into(), "Scuttle [Del]".into()));
        cfg.rebind(KeyAction::CancelProduction, KeyChord { ctrl: true, ..bare_chord("KeyX") });
        assert_eq!(named(Some(&cfg)), "Scuttle [Ctrl+X]");
        cfg.rebind(KeyAction::CancelProduction, KeyChord::unbound());
        assert_eq!(named(Some(&cfg)), "Scuttle");
    }

    /// The lines without a key to change stand under a section there is, in the window's words.
    #[test]
    fn the_notes_belong_to_their_sections() {
        for (section, notes) in SECTION_NOTES {
            assert!(UI_SECTIONS.iter().any(|(title, _)| title == section), "{section}");
            assert!(!notes.is_empty());
        }
        let groups: Vec<&str> = notes_of("CONTROL GROUPS").iter().map(|(_, how)| *how).collect();
        assert_eq!(groups, ["Ctrl + number", "Shift + number", "Alt + number", "Number twice"]);
        let mut shown: Vec<usize> = SECTION_COLUMNS.iter().copied().flatten().copied().collect();
        shown.sort_unstable();
        assert_eq!(shown, (0..UI_SECTIONS.len()).collect::<Vec<_>>(), "every section is in one column");
    }

    #[test]
    fn hotkey_list_is_categorised_and_scrolls_within_bounds() {
        let cfg = KeybindConfig::default();
        let rows = cfg.hotkey_list_rows();
        assert_eq!(rows.len(), KeyAction::ALL.len());
        let mut sections: Vec<&str> = rows.iter().map(|r| r.0).collect();
        sections.dedup();
        assert_eq!(
            sections,
            [
                "CAMERA CONTROLS",
                "UNIT ORDERS",
                "COMMAND GRID",
                "SELECTION & VIEWS",
                "CONTROL GROUPS",
                "COMMANDER ABILITIES",
                "PINGS, CHAT & SYSTEM"
            ]
        );
        let up = rows
            .iter()
            .find(|r| r.1 == KeyAction::CameraPanUp)
            .unwrap();
        assert_eq!(up.0, "CAMERA CONTROLS");
        assert_eq!(up.3, "Up Arrow");
        assert!(rows.iter().all(|r| !r.2.is_empty()));

        // Mouse-wheel scrolling: down grows the offset, clamped to the content.
        let content = rows.len() as f32 * KEYBIND_ROW_HEIGHT;
        let viewport = 300.0;
        assert_eq!(keybind_list_scroll(0.0, 1.0, content, viewport), 0.0);
        let down = keybind_list_scroll(0.0, -1.0, content, viewport);
        assert!((down - KEYBIND_WHEEL_LINE_PX).abs() < 1e-3);
        assert_eq!(
            keybind_list_scroll(0.0, -1.0e6, content, viewport),
            content - viewport
        );
        assert_eq!(keybind_list_scroll(50.0, -3.0, 100.0, 400.0), 0.0, "short list never scrolls");
    }
}

#[cfg(test)]
mod m39_lane_b1_keybind_tests {
    use super::*;

    fn keys_down(codes: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut keys = ButtonInput::<KeyCode>::default();
        for code in codes {
            keys.press(*code);
        }
        keys
    }

    #[test]
    fn ai_copilot_toggle_defaults_to_f11_clear_of_every_other_f_key() {
        let bindings = default_bindings();
        let ai = &bindings[&KeyAction::ToggleAiTakeover];
        assert_eq!((ai.key.as_str(), ai.ctrl, ai.shift, ai.alt), ("F11", false, false, false));
        assert_eq!(KeyAction::ToggleAiTakeover.title(), "AI Copilot Takeover");
        // F1-F5 bases, F10 menu: none of them may share F11.
        for (action, chord) in &bindings {
            if *action != KeyAction::ToggleAiTakeover {
                assert!(!chord.same_chord(ai), "{action:?} collides with the AI toggle");
            }
        }
        // F6-F8 (debug views) and F9 (second-monitor tactical map) are raw keys elsewhere.
        assert!(!["F6", "F7", "F8", "F9"].contains(&ai.key.as_str()));
        for preset in HotkeyPreset::ALL {
            assert_eq!(preset_bindings(preset)[&KeyAction::ToggleAiTakeover].key, "F11", "{preset:?}");
        }
        assert!(KeyAction::ALL.contains(&KeyAction::ToggleAiTakeover));
        assert!(PINGS_CHAT_AND_SYSTEM.contains(&KeyAction::ToggleAiTakeover), "listed in the remapper");
        let cfg = KeybindConfig::default();
        assert!(cfg.just_pressed(KeyAction::ToggleAiTakeover, &keys_down(&[KeyCode::F11])));
        assert!(!cfg.just_pressed(KeyAction::ToggleAiTakeover, &keys_down(&[KeyCode::F9])));
    }

    #[test]
    fn ai_copilot_toggle_survives_an_old_keybinds_file_and_can_be_remapped() {
        // A file written before Milestone 39 has no entry: the default fills in.
        let text = r#"{"bindings": {"AttackMove": {"key": "KeyA", "ctrl": false, "shift": false, "alt": false}}}"#;
        let bindings = bindings_from_json(text).expect("old file parses");
        assert_eq!(bindings[&KeyAction::ToggleAiTakeover].key, "F11");
        let mut cfg = KeybindConfig::default();
        cfg.bindings.insert(
            KeyAction::ToggleAiTakeover,
            KeyChord { key: "KeyA".into(), ctrl: true, shift: true, alt: false },
        );
        let mut keys = keys_down(&[KeyCode::ControlLeft, KeyCode::ShiftLeft]);
        keys.press(KeyCode::KeyA);
        assert!(cfg.just_pressed(KeyAction::ToggleAiTakeover, &keys));
        assert!(!cfg.just_pressed(KeyAction::PingAttack, &keys), "Ctrl+A ping needs no Shift");
    }

    /// #126: a grid key never gives an order by itself, whatever is on the card: only the tile
    /// it presses does. Orders off the grid keep their key, and so do all of Classic's.
    #[test]
    fn grid_keys_give_no_order_of_their_own() {
        for preset in [HotkeyPreset::GridDefault, HotkeyPreset::WasdCamera] {
            let mut cfg = KeybindConfig::default();
            cfg.set_preset(preset);
            for slot in COMMAND_GRID {
                let keys = keys_down(&[key_to_code(&cfg.bindings[slot].key).unwrap()]);
                assert_eq!(UNIT_ORDERS.iter().find(|o| cfg.just_pressed(**o, &keys)), None, "{preset:?} {slot}");
            }
        }
        let cfg = KeybindConfig::default();
        assert!(!cfg.just_pressed(KeyAction::Retreat, &keys_down(&[KeyCode::KeyT])));
        assert!(!cfg.just_pressed(KeyAction::AttackGround, &keys_down(&[KeyCode::KeyG])));
        assert!(cfg.just_pressed(KeyAction::ToggleAiTakeover, &keys_down(&[KeyCode::F11])));
        let mut classic = KeybindConfig::default();
        classic.set_preset(HotkeyPreset::Classic);
        for order in UNIT_ORDERS {
            let keys = keys_down(&[key_to_code(&classic.bindings[order].key).unwrap()]);
            assert!(classic.just_pressed(*order, &keys), "{order}");
        }
    }
}
