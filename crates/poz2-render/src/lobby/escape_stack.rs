//! Escape is one step back, wherever the player is.
//!
//! [`step_back`] reads the key before anything else does. It finds what lies on top
//! ([`EscapeLayer`]), puts away that one thing, and takes the press out of the frame, so no
//! other system answers the same press for the window underneath. With nothing open, Escape goes
//! back to the main menu ([`go_home`]), or asks first where leaving costs something
//! ([`super::leave_prompt`]). In a match without a window over it the key is left alone: there
//! it belongs to the pause menu ([`crate::gui::handle_pause_menu`]).
//!
//! A second click on a line of the main menu's rail is the same step for the window it opened
//! ([`press_rail_again`]).

use bevy::ecs::system::SystemParam;
use bevy::input::InputSystems;
use bevy::ui::{FocusPolicy, UiStack, UiSystems};
use bevy::window::PrimaryWindow;

use super::leave_prompt::{LeaveVia, ask_before_leaving, leave_risk};
use super::online::{M78Button, OnlineState};
use super::profile_setup::ProfileSetup;
use super::*;
use crate::SessionPeerBridge;
use crate::asset_packer_ui::AssetPacker;
use crate::chat_ping::ChatState;
use crate::encyclopedia::{BookButton, Encyclopedia, keys_are_taken};
use crate::gui::{MinimapActionsState, OptionsModalState};
use crate::keybinds::KeybindConfig;
use crate::main_menu::flat::FlatButton;
use crate::main_menu::{MainMenu, MainMenuRoot, MenuButton, MenuCard};
use crate::party_and_ladder::{Sheet, SocialButton};
use crate::player_cards::{PlayerCardRegistry, close_top_card};
use crate::player_loadouts_tab::LoadoutsTab;
use crate::player_profile::ProfileView;

/// Everything Escape can put away, from the bottom of the screen to its top. The last one that
/// is open takes the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum EscapeLayer {
    /// The lobby itself, over the main menu.
    MatchLobby,
    /// The card beside the menu's rail.
    MenuCard,
    MapPicker,
    /// The generals a CPU seat can have.
    GeneralList,
    ProfileSetup,
    Mods,
    Replays,
    MatchBrowser,
    WarRoom,
    /// The maps to veto, over the War Room.
    MapVetoes,
    /// Party, Ladder or Watch.
    SocialSheet,
    /// The friends at the right edge.
    FriendsDrawer,
    /// A field of the War Room, the drawer or a [`Sheet`] being typed in.
    SocialField,
    Loadout,
    Encyclopedia,
    /// The slot menu of a commander or bulletin.
    LoadoutMenu,
    /// A commander or bulletin on the pointer.
    LoadoutDrag,
    /// In a match: the click that places an attack ping.
    AttackPing,
    /// In a match: the Players & Loadouts tab.
    PlayersTab,
    MatchRules,
    ArmyPicker,
    Hotkeys,
    Options,
    AssetPacker,
    DraftBoard,
    /// A player's card, or the longer read behind it.
    PlayerCard,
    ChatLine,
    LeavePrompt,
}

/// The windows that can be open, whichever module they are from.
#[derive(SystemParam)]
pub(crate) struct Windows<'w> {
    lobby: Option<ResMut<'w, LobbyState>>,
    online: Option<ResMut<'w, OnlineState>>,
    menu: Option<ResMut<'w, MainMenu>>,
    card: Option<ResMut<'w, MenuCard>>,
    setup: Option<ResMut<'w, ProfileSetup>>,
    options: Option<ResMut<'w, OptionsModalState>>,
    keybinds: Option<ResMut<'w, KeybindConfig>>,
    book: Option<ResMut<'w, Encyclopedia>>,
    packer: Option<ResMut<'w, AssetPacker>>,
    players: Option<ResMut<'w, PlayerCardRegistry>>,
    profile: Option<ResMut<'w, ProfileView>>,
    chat: Option<ResMut<'w, ChatState>>,
    minimap: Option<ResMut<'w, MinimapActionsState>>,
    players_tab: Option<ResMut<'w, LoadoutsTab>>,
    bridge: Option<Res<'w, SessionPeerBridge>>,
}

/// The lobby's own sheets that are open.
fn lobby_layers(lobby: &LobbyState) -> impl Iterator<Item = EscapeLayer> {
    use EscapeLayer::*;
    [
        (lobby.map_modal_open, MapPicker),
        (lobby.archetype_menu_slot.is_some(), GeneralList),
        (lobby.mods_modal_open, Mods),
        (lobby.replays_modal_open, Replays),
        (lobby.loadout_open, Loadout),
        (lobby.loadout_open && lobby.loadout_context.is_some(), LoadoutMenu),
        (lobby.loadout_open && loadout_drag::drag_open(lobby), LoadoutDrag),
        (lobby.rules_open || lobby.tax_edit.is_some(), MatchRules),
        (lobby.faction_picker_slot.is_some(), ArmyPicker),
        (lobby.ranked.open, DraftBoard),
    ]
    .into_iter()
    .filter_map(|(open, layer)| open.then_some(layer))
}

/// Whether a sheet of the lobby lies over it. The generals of a CPU seat are a list on its card.
pub(crate) fn sheet_open(lobby: &LobbyState) -> bool {
    lobby_layers(lobby).any(|layer| layer != EscapeLayer::GeneralList)
}

/// One step back in a sheet of the lobby: out of the field being typed in, else out of the sheet.
fn step_lobby(lobby: &mut LobbyState, layer: EscapeLayer) {
    use EscapeLayer::*;
    let typing = lobby.text_edit.is_some() && matches!(layer, Loadout | Replays);
    match layer {
        _ if typing => cancel_text_edit(lobby),
        MapPicker => close_map_picker(lobby),
        GeneralList => lobby.archetype_menu_slot = None,
        Mods => lobby.mods_modal_open = false,
        Replays if lobby.takeover.is_some() => lobby.takeover = None,
        Replays => lobby.replays_modal_open = false,
        Loadout => lobby.loadout_open = false,
        LoadoutMenu => lobby.loadout_context = None,
        LoadoutDrag => {
            loadout_drag::cancel_drag(lobby);
        }
        MatchRules if lobby.tax_edit.is_some() => lobby.tax_edit = None,
        MatchRules => lobby.rules_open = false,
        ArmyPicker => lobby.faction_picker_slot = None,
        DraftBoard if lobby.ranked.editing_server_addr => lobby.ranked.editing_server_addr = false,
        DraftBoard => lobby.ranked.open = false,
        _ => {}
    }
}

pub(super) fn cancel_text_edit(lobby: &mut LobbyState) {
    lobby.text_edit = None;
    lobby.text_buffer.clear();
}

/// Escape for the lobby's own sheets alone, as [`step_back`] does it.
#[cfg(test)]
pub(super) fn dismiss_escape(lobby: &mut LobbyState) {
    if let Some(top) = lobby_layers(lobby).max() {
        step_lobby(lobby, top);
    }
}

/// Put every window of the menu away and show the main menu. A room that is hosted or joined and
/// a search go on.
pub(crate) fn go_home(menu: &mut MainMenu, lobby: &mut LobbyState, online: &mut OnlineState) {
    close_windows(lobby, online);
    menu.shown = true;
}

fn close_windows(lobby: &mut LobbyState, online: &mut OnlineState) {
    close_lobby_sheets(lobby);
    online.browser_open = false;
    online.editing_search = false;
    online.automatch_open = false;
    online.veto_modal_open = false;
    online.social.open = None;
    online.social.close_drawer();
    online.social.typing = None;
}

impl Windows<'_> {
    /// Nothing of the menu can be seen: a match is on, or loading.
    fn in_match(&self) -> bool {
        self.lobby.as_deref().is_none_or(|lobby| !lobby.open)
    }

    fn is_loading(&self) -> bool {
        self.lobby.as_deref().is_some_and(|lobby| lobby.loading_visible)
    }

    /// What lies on top, `None` when Escape has nothing to put away.
    pub(crate) fn top(&self) -> Option<EscapeLayer> {
        use EscapeLayer::*;
        let mut open: Vec<EscapeLayer> = Vec::new();
        let mut add = |on: bool, layer| {
            if on {
                open.push(layer);
            }
        };
        add(self.lobby.as_deref().is_some_and(|l| l.leave_prompt.is_some()), LeavePrompt);
        add(self.chat.as_deref().is_some_and(|c| c.typing), ChatLine);
        if !self.is_loading() {
            add(self.players.as_deref().is_some_and(|p| p.inspected_card().is_some()), PlayerCard);
            add(self.packer.as_deref().is_some_and(|p| p.is_open()), AssetPacker);
            let hotkeys = self.keybinds.as_deref().is_some_and(|k| k.modal_open);
            // Options waits under the Hotkeys window that was opened from it.
            add(self.options.as_deref().is_some_and(|o| o.open) && !hotkeys, Options);
            add(hotkeys, Hotkeys);
            if self.in_match() {
                add(self.minimap.as_deref().is_some_and(|m| m.attack_ping_armed), AttackPing);
                add(self.players_tab.as_deref().is_some_and(|t| t.open), PlayersTab);
            } else {
                self.add_menu_layers(&mut open);
            }
        }
        open.into_iter().max()
    }

    fn add_menu_layers(&self, open: &mut Vec<EscapeLayer>) {
        use EscapeLayer::*;
        if let Some(lobby) = self.lobby.as_deref() {
            open.extend(lobby_layers(lobby));
        }
        if let Some(online) = self.online.as_deref() {
            open.extend(online.browser_open.then_some(MatchBrowser));
            open.extend(online.automatch_open.then_some(WarRoom));
            open.extend(online.vetoes_shown().then_some(MapVetoes));
            open.extend(online.social.open.is_some().then_some(SocialSheet));
            open.extend(online.social.drawer_open().then_some(FriendsDrawer));
            open.extend(online.social.typing.is_some().then_some(SocialField));
        }
        // A field under a floating Encyclopedia has the keys, so it goes first.
        let taken = keys_are_taken(self.lobby.as_deref(), self.online.as_deref(), self.chat.as_deref());
        open.extend(self.book.as_deref().is_some_and(|b| b.is_open() && !taken).then_some(Encyclopedia));
        open.extend(self.setup.as_deref().is_some_and(|s| s.open).then_some(ProfileSetup));
        match self.menu.as_deref() {
            Some(menu) if menu.shown => {
                open.extend(self.card.as_deref().is_some_and(|c| *c != crate::main_menu::MenuCard::None).then_some(EscapeLayer::MenuCard));
            }
            Some(_) => open.push(MatchLobby),
            None => {}
        }
    }

    /// One step back in `layer`.
    pub(crate) fn step(&mut self, layer: EscapeLayer) {
        use EscapeLayer::*;
        match layer {
            LeavePrompt => {
                if let Some(lobby) = self.lobby.as_deref_mut() {
                    lobby.leave_prompt = None;
                }
            }
            ChatLine => {
                if let Some(chat) = self.chat.as_deref_mut() {
                    chat.stop_typing();
                }
            }
            PlayerCard => {
                if let Some(players) = self.players.as_deref_mut() {
                    close_top_card(players, self.profile.as_deref_mut());
                }
            }
            AssetPacker => {
                if let Some(packer) = self.packer.as_deref_mut() {
                    packer.step_back();
                }
            }
            Options => self.step_options(),
            Hotkeys => {
                if let Some(keybinds) = self.keybinds.as_deref_mut() {
                    keybinds.step_back();
                }
            }
            Encyclopedia => {
                if let Some(book) = self.book.as_deref_mut() {
                    book.step_back();
                }
            }
            AttackPing => {
                if let Some(minimap) = self.minimap.as_deref_mut() {
                    minimap.attack_ping_armed = false;
                }
            }
            PlayersTab => {
                if let Some(tab) = self.players_tab.as_deref_mut() {
                    tab.open = false;
                }
            }
            ProfileSetup => {
                if let (Some(setup), Some(lobby)) = (self.setup.as_deref_mut(), self.lobby.as_deref_mut()) {
                    setup.step_back(lobby);
                }
            }
            MenuCard => {
                if let Some(card) = self.card.as_deref_mut() {
                    *card = crate::main_menu::MenuCard::None;
                }
            }
            MatchBrowser => self.step_browser(),
            MapVetoes | SocialSheet | FriendsDrawer | SocialField => {
                if let Some(online) = self.online.as_deref_mut() {
                    step_online(online, layer);
                }
            }
            WarRoom => self.home(),
            MatchLobby => self.leave_lobby(),
            _ => {
                if let Some(lobby) = self.lobby.as_deref_mut() {
                    step_lobby(lobby, layer);
                }
            }
        }
    }

    /// Out of the search or an address, else out of the match browser.
    fn step_browser(&mut self) {
        let Some(online) = self.online.as_deref_mut() else { return };
        let mut fields = vec![&mut online.editing_search];
        if let Some(lobby) = self.lobby.as_deref_mut() {
            fields.extend([&mut lobby.editing_join_addr, &mut lobby.ranked.editing_server_addr]);
        }
        // Every one of them lets go, so none may be skipped.
        let left = fields.into_iter().map(std::mem::take).filter(|typing| *typing).count();
        online.browser_open = left > 0;
    }

    /// The player's name and a device code are fields of the lobby's, on the Profile tab.
    fn step_options(&mut self) {
        let Some(options) = self.options.as_deref_mut() else { return };
        match self.lobby.as_deref_mut() {
            Some(lobby) if matches!(lobby.text_edit, Some(TextEditTarget::Player | TextEditTarget::DeviceCode)) => cancel_text_edit(lobby),
            _ => options.step_back(),
        }
    }

    fn home(&mut self) {
        if let (Some(lobby), Some(online)) = (self.lobby.as_deref_mut(), self.online.as_deref_mut()) {
            close_windows(lobby, online);
        }
        if let Some(menu) = self.menu.as_deref_mut() {
            menu.shown = true;
        }
    }

    /// What *Main Menu* does, or *Leave* in a server's room.
    fn leave_lobby(&mut self) {
        let risk = leave_risk(self.lobby.as_deref(), self.online.as_deref(), self.bridge.as_deref());
        match self.lobby.as_deref_mut() {
            Some(lobby) if lobby.session_view.is_some() => {
                ask_before_leaving(lobby, risk, LeaveVia::Room);
            }
            _ => self.home(),
        }
    }

    fn is_asking(&self, layer: EscapeLayer) -> bool {
        match layer {
            EscapeLayer::Options => self.options.as_deref().is_some_and(|options| options.asking),
            EscapeLayer::Hotkeys => self.keybinds.as_deref().is_some_and(|keybinds| keybinds.asking),
            _ => false,
        }
    }

    /// Close the window a line of the rail opened, through whatever it asks first.
    fn close(&mut self, layer: EscapeLayer) {
        // Out of a field, then out of the window. One that asks about its changes waits for the
        // answer.
        for _ in 0..2 {
            if self.top() == Some(layer) && !self.is_asking(layer) {
                self.step(layer);
            }
        }
    }
}

fn step_online(online: &mut OnlineState, layer: EscapeLayer) {
    match layer {
        EscapeLayer::SocialField => online.social.typing = None,
        EscapeLayer::SocialSheet => online.social.open = None,
        EscapeLayer::MapVetoes => online.veto_modal_open = false,
        _ => online.social.close_drawer(),
    }
}

/// One press of Escape puts one thing away. The press is gone afterwards.
pub(crate) fn step_back(mut keys: ResMut<ButtonInput<KeyCode>>, mut windows: Windows) {
    if !keys.just_pressed(KeyCode::Escape) {
        return;
    }
    let top = windows.top();
    if let Some(layer) = top {
        windows.step(layer);
    }
    // In a match the pause menu takes what is left. The menu has nothing behind its last window.
    if top.is_some() || !windows.in_match() {
        keys.clear_just_pressed(KeyCode::Escape);
    }
}

/// The window a line of the menu opens.
fn window_of(
    online: Option<&M78Button>,
    lobby: Option<&LobbyButton>,
    menu: Option<&MenuButton>,
    social: Option<&SocialButton>,
    sheet: Option<Sheet>,
    (book, options, hotkeys): (bool, bool, bool),
) -> Option<EscapeLayer> {
    Some(match (online, lobby, menu, social) {
        (Some(M78Button::OpenAutomatch), ..) => EscapeLayer::WarRoom,
        (Some(M78Button::OpenBrowser), ..) => EscapeLayer::MatchBrowser,
        (_, Some(LobbyButton::OpenReplays), ..) => EscapeLayer::Replays,
        (_, Some(LobbyButton::OpenMods), ..) => EscapeLayer::Mods,
        (_, _, Some(MenuButton::Loadouts), _) => EscapeLayer::Loadout,
        (_, _, _, Some(SocialButton::Open(opens))) if sheet == Some(*opens) => EscapeLayer::SocialSheet,
        _ if book => EscapeLayer::Encyclopedia,
        _ if options => EscapeLayer::Options,
        _ if hotkeys => EscapeLayer::Hotkeys,
        _ => return None,
    })
}

type RailLine = (
    Entity,
    AnyOf<(
        &'static M78Button,
        &'static LobbyButton,
        &'static MenuButton,
        &'static SocialButton,
        &'static BookButton,
        &'static OptionsOpenButton,
        &'static KeybindOpenButton,
    )>,
);
type UiBox = (
    &'static ComputedNode,
    &'static UiGlobalTransform,
    &'static InheritedVisibility,
    Option<&'static FocusPolicy>,
    Option<&'static BackgroundColor>,
);

/// The rail still shows beside a window that dims the whole screen, but the shade takes the
/// clicks. A click there on the line whose window is open closes that window again.
pub(crate) fn press_rail_again(
    mouse: Res<ButtonInput<MouseButton>>,
    screens: Query<&Window, With<PrimaryWindow>>,
    stack: Res<UiStack>,
    boxes: Query<UiBox>,
    lines: Query<RailLine, With<FlatButton>>,
    roots: Query<(), With<MainMenuRoot>>,
    mut windows: Windows,
) {
    if !mouse.just_pressed(MouseButton::Left) || !windows.menu.as_deref().is_some_and(|menu| menu.shown) || windows.in_match() {
        return;
    }
    let Some(top) = windows.top() else { return };
    let Some(screen) = screens.iter().next() else { return };
    let Some(at) = screen.physical_cursor_position() else { return };
    let sheet = windows.online.as_deref().and_then(|online| online.social.open);
    let whole = screen.physical_size().as_vec2() * 0.98;
    let mut shaded = false;
    for entity in stack.uinodes.iter().rev() {
        let Ok((node, place, visible, policy, fill)) = boxes.get(*entity) else { continue };
        let size = node.size();
        let covers = Rect::from_center_size(place.translation, size).contains(at);
        if !visible.get() || size.min_element() <= 0.0 || !covers {
            continue;
        }
        if roots.contains(*entity) {
            return;
        }
        if let Ok((_, (online, lobby, menu, social, book, options, hotkeys))) = lines.get(*entity) {
            let other = (book == Some(&BookButton::Open), options.is_some(), hotkeys.is_some());
            // Without a shade over it the line answers for itself.
            if shaded && window_of(online, lobby, menu, social, sheet, other) == Some(top) {
                windows.close(top);
            }
            return;
        }
        let ink = fill.map_or(0.0, |fill| fill.0.alpha());
        let shade = size.x >= whole.x && size.y >= whole.y && ink < 0.99;
        if shade {
            shaded |= policy == Some(&FocusPolicy::Block);
        } else if ink > 0.0 || policy == Some(&FocusPolicy::Block) {
            return;
        }
    }
}

pub(crate) struct EscapeStackPlugin;

impl Plugin for EscapeStackPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PreUpdate,
            (
                step_back
                    .before(crate::chat_ping::shield_chat_keys)
                    .before(crate::replay_studio::read_studio_keys)
                    .before(crate::sandbox_ui::type_search),
                press_rail_again.after(UiSystems::Focus),
            )
                .chain()
                .after(InputSystems),
        );
    }
}

#[cfg(test)]
#[path = "escape_stack_tests.rs"]
mod tests;
