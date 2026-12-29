//! The encyclopedia: every army's units, commanders, abilities, upgrades and constructions,
//! opened from the main menu.
//!
//! Every number is read from the [`ArmyStatsDb`](poz2_sim::stats::ArmyStatsDb) the client plays
//! with, which comes from the player's own `AttribArchive.sga` (and any mounted mod). Nothing is
//! written down here: on a machine without the game the window says that it shows the sim's
//! offline estimates.
//!
//! What is worked out from those numbers: damage a second at the three range bands
//! ([`fielded_dps_against`](poz2_sim::combat::weapon_cycle::fielded_dps_against), the sim's own
//! firing cycle), against infantry and against a typical medium tank, and the chance to
//! penetrate each class of armor. "Typical" is the median of the vehicles in the same data.
//!
//! * [`catalog`]: the entries of the five categories and the links between them.
//! * [`search`]: how a typed name finds an entry. * [`unlocks`]: what an army can ever own.
//! * [`builds`]: what a squad can put up in the field.
//! * [`loadout`]: what a unit is worth with the veterancy, upgrades, picked-up weapons, losses,
//!   crew and merged Conscripts the reader sets.
//! * [`reinforce`]: what a soldier for a depleted squad costs.
//! * [`unit_card`]: the numbers and words of a unit card. * [`compare`]: two units side by side.
//! * [`page`]: how all of it is drawn.
//!
//! Opened from the Automatch War Room or during a search it is a smaller window that leaves the
//! screen behind it lit and in use ([`Encyclopedia::floats`]).

mod builds;
mod catalog;
mod compare;
mod loadout;
mod page;
mod reinforce;
mod search;
#[cfg(test)]
mod tests;
mod unit_card;
mod unlocks;

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use poz2_sim::stats::UnitBlueprintStats;
use poz2_sim::{Faction, SquadRole};

use crate::{SimResource, set_neq};
use crate::chat_ping::ChatState;
use crate::gui::{OptionsModalState, UiIconBank};
use crate::keybinds::KeybindConfig;
use crate::lobby::online::OnlineState;
use crate::lobby::{BRASS, FIELD_BG, GUNMETAL_PANEL, LobbyState, ROW_BG, STEEL_EDGE, button_hover_style, set_display};

use catalog::{Catalog, EntryId};
use loadout::{LoadChange, Loadout};

const ARMIES: [(Faction, &str); 5] = [
    (Faction::Soviet, "SOVIET"),
    (Faction::Wehrmacht, "WEHRMACHT"),
    (Faction::UsForces, "US FORCES"),
    (Faction::Okw, "OBERKOMMANDO"),
    (Faction::British, "BRITISH"),
];
/// Rows of the list on screen at once: in the whole window, and in the floating one.
const LIST_ROWS: usize = 15;
const FLOATING_ROWS: usize = 10;
/// Width and height of the window, whole and floating, px.
const BOOK_SIZE: (f32, f32) = (1264.0, 816.0);
const FLOATING_SIZE: (f32, f32) = (1060.0, 650.0);
/// How far a notch of the wheel moves a card that is longer than its window, px.
const CARD_NOTCH: f32 = 60.0;
/// Empty space under the last line of a card, px: the end of the wheel stops short of the
/// card's own padding, and the last buttons are not to be cut by its edge.
const CARD_FOOT: f32 = 24.0;
const SEARCH_CHARS: usize = 40;
/// Steps the Back button remembers.
const HISTORY: usize = 64;

/// An army's name on a list row.
fn badge(army: Faction) -> &'static str {
    match army {
        Faction::Soviet => "SOV",
        Faction::Wehrmacht => "WEHR",
        Faction::UsForces => "USF",
        Faction::Okw => "OKW",
        Faction::British => "UKF",
    }
}

fn number(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}") }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------------------
// The filters
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum RoleFilter {
    #[default]
    All,
    Infantry,
    TeamWeapons,
    LightArmor,
    Tanks,
    Artillery,
}

impl RoleFilter {
    const ALL: [Self; 6] =
        [Self::All, Self::Infantry, Self::TeamWeapons, Self::LightArmor, Self::Tanks, Self::Artillery];

    fn label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Infantry => "INFANTRY",
            Self::TeamWeapons => "TEAM WEAPONS",
            Self::LightArmor => "LIGHT ARMOR",
            Self::Tanks => "MEDIUM & HEAVY",
            Self::Artillery => "ARTILLERY",
        }
    }

    /// Mortar crews are both team weapons and artillery.
    fn holds(self, unit: &UnitBlueprintStats) -> bool {
        let shells = unit.role == SquadRole::RocketArtillery || unit.weapon.is_mortar;
        match self {
            Self::All => true,
            Self::Infantry => !unit.role.is_vehicle() && !unit.role.is_team_weapon(),
            Self::TeamWeapons => unit.role.is_team_weapon(),
            Self::LightArmor => !shells && ArmorClass::of(unit) == Some(ArmorClass::Light),
            Self::Tanks => !shells && matches!(ArmorClass::of(unit), Some(ArmorClass::Medium | ArmorClass::Heavy)),
            Self::Artillery => shells,
        }
    }
}

/// How thick a vehicle's front is. The limits only sort units into groups; what a group's
/// armor is comes from the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmorClass {
    Light,
    Medium,
    Heavy,
}

impl ArmorClass {
    const ALL: [Self; 3] = [Self::Light, Self::Medium, Self::Heavy];
    const MEDIUM_FROM: f32 = 100.0;
    const HEAVY_FROM: f32 = 250.0;

    fn of(unit: &UnitBlueprintStats) -> Option<Self> {
        unit.role.is_vehicle().then_some(match unit.armor_front {
            a if a < Self::MEDIUM_FROM => Self::Light,
            a if a < Self::HEAVY_FROM => Self::Medium,
            _ => Self::Heavy,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Light => "Light vehicles",
            Self::Medium => "Medium tanks",
            Self::Heavy => "Heavy tanks",
        }
    }
}

/// The five parts of the book.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Category {
    #[default]
    Units,
    Commanders,
    Abilities,
    Upgrades,
    Constructions,
}

impl Category {
    const ALL: [Self; 5] = [Self::Units, Self::Commanders, Self::Abilities, Self::Upgrades, Self::Constructions];

    fn label(self) -> &'static str {
        match self {
            Self::Units => "UNITS",
            Self::Commanders => "COMMANDERS",
            Self::Abilities => "ABILITIES & CALL-INS",
            Self::Upgrades => "UPGRADES & TECH",
            Self::Constructions => "CONSTRUCTIONS",
        }
    }

    /// On the row of a search result.
    fn badge(self) -> &'static str {
        match self {
            Self::Units => "UNIT",
            Self::Commanders => "CMDR",
            Self::Abilities => "ABILITY",
            Self::Upgrades => "UPGRADE",
            Self::Constructions => "BUILD",
        }
    }
}

/// Which abilities or upgrades are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    #[default]
    All,
    /// Those on a squad's command card.
    Squad,
    /// Those of a commander, or researched at a building.
    Army,
}

impl Scope {
    const ALL: [Self; 3] = [Self::All, Self::Squad, Self::Army];

    fn label(self, category: Category) -> &'static str {
        match (self, category) {
            (Self::All, _) => "ALL",
            (Self::Squad, _) => "SQUAD",
            (Self::Army, Category::Upgrades) => "TECH",
            (Self::Army, _) => "COMMANDER",
        }
    }
}

/// The armies that are listed: any number of them, never none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Nations(u8);

impl Nations {
    const ALL: Self = Self(0b1_1111);

    fn bit(army: Faction) -> u8 {
        ARMIES.iter().position(|(a, _)| *a == army).map_or(0, |at| 1 << at)
    }

    fn of(wanted: impl Fn(Faction) -> bool) -> Self {
        Self(ARMIES.iter().filter(|(army, _)| wanted(*army)).map(|(army, _)| Self::bit(*army)).sum())
    }

    fn only(army: Faction) -> Self {
        Self(Self::bit(army))
    }

    fn allies() -> Self {
        Self::of(Faction::is_allies)
    }

    fn axis() -> Self {
        Self::of(|army| !army.is_allies())
    }

    fn has(self, army: Faction) -> bool {
        self.0 & Self::bit(army) != 0
    }

    fn with(self, army: Faction) -> Self {
        Self(self.0 | Self::bit(army))
    }

    fn count(self) -> u32 {
        self.0.count_ones()
    }

    /// Switch one army on or off. With all five listed the first click picks that one out, and
    /// switching the last one off lists all of them again.
    fn toggle(self, army: Faction) -> Self {
        if self == Self::ALL {
            return Self::only(army);
        }
        let left = self.0 ^ Self::bit(army);
        if left == 0 { Self::ALL } else { Self(left) }
    }
}

// ---------------------------------------------------------------------------------------
// The window's state
// ---------------------------------------------------------------------------------------

/// Where the reader is: what the Back button returns to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct View {
    category: Category,
    nations: Nations,
    filter: RoleFilter,
    scope: Scope,
    search: String,
    /// The entry shown; `None` shows the first of the list.
    entry: Option<EntryId>,
    /// How the shown unit is fitted out.
    load: Loadout,
    /// The first row of the list on screen.
    scroll: usize,
}

impl Default for View {
    fn default() -> Self {
        Self {
            category: Category::Units,
            nations: Nations::ALL,
            filter: RoleFilter::All,
            scope: Scope::All,
            search: String::new(),
            entry: None,
            load: Loadout::default(),
            scroll: 0,
        }
    }
}

impl View {
    /// Back to the top of a list that is no longer the same.
    fn relist(&mut self) {
        (self.entry, self.load, self.scroll) = (None, Loadout::default(), 0);
    }

    fn searches(&self) -> bool {
        !self.search.trim().is_empty()
    }
}

/// What the reader is looking at. The page is rebuilt when this changes, but for the caret.
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct Encyclopedia {
    open: bool,
    /// The search field has the caret. What is typed goes there while no other field or window
    /// has the keys ([`KeysElsewhere`]).
    typing: bool,
    /// The small window over a War Room or a search that goes on.
    floats: bool,
    view: View,
    /// The views that were left by a link, the last one last.
    history: Vec<View>,
    /// The unit held on the left while another is looked up, as it was fitted out.
    pinned: Option<(EntryId, Loadout)>,
}

impl Encyclopedia {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Open it, `floating` over what the player is doing.
    pub(crate) fn open(&mut self, floating: bool) {
        (self.open, self.floats, self.typing) = (true, floating, true);
    }

    /// Escape: out of the search field, and out of the window once no field has the caret.
    pub(crate) fn step_back(&mut self) {
        if !std::mem::take(&mut self.typing) {
            self.open = false;
        }
    }

    /// Whether `other` shows the same page.
    fn same_page(&self, other: &Self) -> bool {
        (self.open, self.floats, self.pinned) == (other.open, other.floats, other.pinned)
            && self.view == other.view
            && self.history == other.history
    }

    pub(crate) fn floats(&self) -> bool {
        self.open && self.floats
    }

    fn rows(&self) -> usize {
        if self.floats { FLOATING_ROWS } else { LIST_ROWS }
    }

    /// The entry on the card: the one picked, else the first of the list.
    fn shown(&self, list: &[EntryId]) -> Option<EntryId> {
        self.view.entry.or_else(|| list.first().copied())
    }

    fn scroll_by(&mut self, rows: i32, count: usize) {
        let last = count.saturating_sub(self.rows());
        self.view.scroll = self.view.scroll.saturating_add_signed(rows as isize).min(last);
    }

    /// Follow a link to `id`: its own list, with its row in sight. Back returns.
    fn jump(&mut self, id: EntryId, catalog: &Catalog) {
        let Some(army) = catalog.army(id) else { return };
        if self.history.len() == HISTORY {
            self.history.remove(0);
        }
        let nations = self.view.nations.with(army);
        let to = View { category: id.category(), nations, entry: Some(id), ..View::default() };
        self.history.push(std::mem::replace(&mut self.view, to));
        let list = catalog.list(&self.view);
        let at = list.iter().position(|e| *e == id).unwrap_or(0);
        self.view.scroll = at.saturating_sub(self.rows() / 2).min(list.len().saturating_sub(self.rows()));
    }

    fn press(&mut self, button: BookButton, catalog: &Catalog) {
        // Any other click is one beside the field.
        self.typing = matches!(button, BookButton::Search | BookButton::ClearSearch);
        let view = &mut self.view;
        match button {
            BookButton::Search => {}
            // The menu's line shows beside the floating window: a second click closes it.
            BookButton::Open | BookButton::Close => self.open = false,
            BookButton::Category(category) => {
                (view.category, view.search) = (category, String::new());
                view.relist();
            }
            BookButton::Nation(army) => {
                (view.nations, view.search) = (view.nations.toggle(army), String::new());
                view.relist();
            }
            BookButton::Nations(nations) => {
                (view.nations, view.search) = (nations, String::new());
                view.relist();
            }
            BookButton::Filter(filter) => {
                view.filter = filter;
                view.relist();
            }
            BookButton::Scope(scope) => {
                view.scope = scope;
                view.relist();
            }
            BookButton::Entry(id) => (view.entry, view.load) = (Some(id), Loadout::default()),
            BookButton::Jump(id) => self.jump(id, catalog),
            BookButton::Back => {
                if let Some(last) = self.history.pop() {
                    self.view = last;
                }
            }
            BookButton::ClearSearch => {
                view.search.clear();
                view.relist();
            }
            BookButton::Up | BookButton::Down => {
                let rows = self.rows() as i32;
                self.scroll_by(if button == BookButton::Up { -rows } else { rows }, catalog.list(&self.view).len());
            }
            BookButton::Pin => {
                let shown = self.shown(&catalog.list(&self.view));
                self.pinned = shown.filter(|id| catalog.unit(*id).is_some()).map(|id| (id, self.view.load));
            }
            BookButton::Unpin => self.pinned = None,
            BookButton::Swap => {
                let shown = self.shown(&catalog.list(&self.view)).filter(|id| catalog.unit(*id).is_some());
                if let (Some(id), Some(held)) = (shown, self.pinned) {
                    self.pinned = Some((id, self.view.load));
                    (self.view.entry, self.view.load) = (Some(held.0), held.1);
                }
            }
            BookButton::Load(Side::Pinned, change) => {
                if let Some((id, load)) = &mut self.pinned
                    && let Some(unit) = catalog.unit(*id)
                {
                    load.change(change, unit, catalog);
                }
            }
            BookButton::Load(Side::Shown, change) => {
                let shown = self.shown(&catalog.list(&self.view));
                if let Some(unit) = shown.and_then(|id| catalog.unit(id)) {
                    self.view.entry = shown;
                    self.view.load.change(change, unit, catalog);
                }
            }
        }
    }

    pub(crate) fn type_key(&mut self, key: &Key) {
        let search = &mut self.view.search;
        match key {
            Key::Character(typed) => {
                let room = SEARCH_CHARS.saturating_sub(search.chars().count());
                search.extend(typed.chars().filter(|c| !c.is_control()).take(room));
            }
            Key::Space if !search.is_empty() && search.chars().count() < SEARCH_CHARS => search.push(' '),
            Key::Backspace if !search.is_empty() => {
                search.pop();
            }
            _ => return,
        }
        self.view.relist();
    }

    /// Whether `button` is a choice in force. A search looks past every filter.
    fn is_on(&self, button: BookButton) -> bool {
        let view = &self.view;
        let listed = !view.searches();
        match button {
            BookButton::Category(category) => listed && category == view.category,
            BookButton::Nation(army) => listed && view.nations.has(army),
            BookButton::Nations(nations) => listed && nations == view.nations,
            BookButton::Filter(filter) => filter == view.filter,
            BookButton::Scope(scope) => scope == view.scope,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------

/// Which of two units a click on the calculator is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    /// The one held on the left.
    Pinned,
    /// The one picked in the list.
    Shown,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookButton {
    /// On the main menu.
    Open,
    Close,
    Category(Category),
    Nation(Faction),
    Nations(Nations),
    Filter(RoleFilter),
    Scope(Scope),
    /// A row of the list.
    Entry(EntryId),
    /// A link on a card.
    Jump(EntryId),
    Back,
    /// The search field.
    Search,
    ClearSearch,
    Up,
    Down,
    /// Hold the shown unit for a comparison.
    Pin,
    Unpin,
    Swap,
    Load(Side, LoadChange),
}

/// A button on the card, which scrolls: unlike the others it can lie below the window's edge,
/// clipped away and out of the pointer's reach.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct CardButton(BookButton);

/// A button's own fill and edge, under the look of the pointer over it.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct Look(Color, Color);

/// The entries of the open window. Read anew when it opens: a mod may have changed the numbers.
#[derive(Resource, Default)]
struct Shelf(Option<Catalog>);

/// The box of the search field.
#[derive(Component)]
struct SearchField;

/// The bar where the next letter goes.
#[derive(Component)]
struct SearchCaret;

/// The field while it has the caret: its edge, its fill and the glow round it.
const TYPING_EDGE: Color = Color::srgb(1.0, 0.76, 0.24);
const TYPING_BG: Color = Color::srgb(0.17, 0.13, 0.055);
const TYPING_GLOW: Color = Color::srgba(1.0, 0.70, 0.18, 0.45);

#[derive(Component)]
struct BookScreen;

/// The window's riveted-steel frame.
#[derive(Component)]
struct BookBody;

/// The dark sheet inside the frame that holds the page. The steel plate has a bright
/// centre seam, which must not run behind text.
#[derive(Component)]
struct BookSlate;

/// The card on the right: one unit, or one commander.
#[derive(Component)]
struct DetailCard;

/// Over the screen behind the whole window.
const SHADE: Color = Color::srgba(0.02, 0.02, 0.025, 0.90);

/// Width of the steel frame that shows round [`BookSlate`], px.
const BOOK_FRAME_PX: f32 = 12.0;

/// A bar of the damage chart.
#[derive(Component)]
struct DpsBar;

pub(crate) struct EncyclopediaPlugin;

impl Plugin for EncyclopediaPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Encyclopedia>()
            .init_resource::<Shelf>()
            .add_systems(Startup, spawn_book)
            .add_systems(
                Update,
                (press_book_buttons, type_search, stock_shelf, show_book, paint_search)
                    .chain()
                    .before(crate::lobby::online::poll_online),
            );
    }
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), min_width: Val::Px(0.0), ..default() }
}

fn spawn_book(mut commands: Commands) {
    commands
        .spawn((
            BookScreen,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(SHADE),
            FocusPolicy::Block,
            GlobalZIndex(210),
        ))
        .with_children(|screen| {
            screen
                .spawn((
                    BookBody,
                    FocusPolicy::Block,
                    Node {
                        width: Val::Px(BOOK_SIZE.0),
                        max_width: Val::Percent(98.5),
                        height: Val::Px(BOOK_SIZE.1),
                        max_height: Val::Percent(98.5),
                        padding: UiRect::all(Val::Px(BOOK_FRAME_PX)),
                        border: UiRect::all(Val::Px(2.0)),
                        overflow: Overflow::clip(),
                        ..column(0.0)
                    },
                    crate::ui_chrome::Chrome::Plate(crate::ui_chrome::Plate::Window),
                    BackgroundColor(GUNMETAL_PANEL),
                    BorderColor(STEEL_EDGE),
                ))
                .with_children(|frame| {
                    frame.spawn((
                        BookSlate,
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_height: Val::Px(0.0),
                            padding: UiRect::all(Val::Px(10.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            overflow: Overflow::clip(),
                            ..column(10.0)
                        },
                        crate::ui_chrome::NoChrome,
                        BackgroundColor(crate::gui::OPTIONS_SLATE),
                        BorderColor(Color::srgba(0.01, 0.012, 0.016, 0.95)),
                        BoxShadow {
                            color: Color::srgba(0.0, 0.0, 0.0, 0.75),
                            x_offset: Val::Px(0.0),
                            y_offset: Val::Px(0.0),
                            spread_radius: Val::Px(-2.0),
                            blur_radius: Val::Px(6.0),
                        },
                    ));
                });
        });
}

/// Whether the pointer is on the part of a node that is on screen, whatever lies on top of it:
/// only the topmost button knows of the pointer by its `Interaction`. All in physical pixels, as
/// the layout has them, so that neither the scale of the interface nor of the screen counts.
fn pointer_on(pointer: Vec2, node: &ComputedNode, at: &GlobalTransform, clip: Option<&CalculatedClip>) -> bool {
    let rect = Rect::from_center_size(at.translation().truncate(), node.size());
    !node.is_empty() && clip.map_or(rect, |clip| rect.intersect(clip.clip)).contains(pointer)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn press_book_buttons(
    pressed: Query<(&Interaction, AnyOf<(&BookButton, &CardButton)>), Changed<Interaction>>,
    mut wheel: EventReader<MouseWheel>,
    lobby: Option<Res<LobbyState>>,
    online: Option<Res<OnlineState>>,
    shelf: Res<Shelf>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    mut cards: Query<(&ComputedNode, &GlobalTransform, Option<&CalculatedClip>, &mut ScrollPosition), With<DetailCard>>,
    mut book: ResMut<Encyclopedia>,
) {
    let turned: f32 = wheel.read().map(|e| e.y).sum();
    let on_menu = lobby.is_none_or(|l| l.open && !l.loading_visible);
    let clicked = pressed.iter().find(|(i, _)| **i == Interaction::Pressed);
    let clicked = clicked.and_then(|(_, (button, on_card))| button.copied().or(on_card.map(|b| b.0)));
    if !book.open {
        if on_menu && clicked == Some(BookButton::Open) {
            book.open(online.is_some_and(|online| online.automatch_open || online.searching()));
        }
        return;
    }
    // A match that starts by itself (an invitation, the queue) is not kept waiting behind it.
    if !on_menu {
        book.open = false;
        return;
    }
    let Some(catalog) = &shelf.0 else { return };
    if let Some(button) = clicked {
        book.press(button, catalog);
    } else if book.typing && mouse.is_some_and(|mouse| mouse.just_pressed(MouseButton::Left)) {
        book.typing = false;
    }
    if turned == 0.0 {
        return;
    }
    let pointer = windows.get_single().ok().and_then(Window::physical_cursor_position);
    let over = pointer.and_then(|at| cards.iter_mut().find(|(node, place, clip, _)| pointer_on(at, node, place, *clip)));
    if let Some((_, _, _, mut card)) = over {
        // The layout stops it at the last line.
        card.offset_y = (card.offset_y - turned.signum() * CARD_NOTCH).max(0.0);
    } else {
        let count = catalog.list(&book.view).len();
        book.scroll_by(-(turned.signum() as i32) * 3, count);
    }
}

/// Whether a text field beside the floating window has the keys.
pub(crate) fn keys_are_taken(lobby: Option<&LobbyState>, online: Option<&OnlineState>, chat: Option<&ChatState>) -> bool {
    lobby.is_some_and(LobbyState::text_field_focused)
        || online.is_some_and(|online| online.social.typing.is_some() || (online.browser_open && online.editing_search))
        || chat.is_some_and(|chat| chat.typing)
}

/// What can have the keyboard while the window is open.
#[derive(SystemParam)]
struct KeysElsewhere<'w> {
    lobby: Option<Res<'w, LobbyState>>,
    online: Option<Res<'w, OnlineState>>,
    chat: Option<Res<'w, ChatState>>,
    options: Option<Res<'w, OptionsModalState>>,
    keybinds: Option<Res<'w, KeybindConfig>>,
}

impl KeysElsewhere<'_> {
    /// Whether the next letter goes into the search field. The one answer to both what the
    /// keyboard does and how the field looks.
    fn left_to(&self, book: &Encyclopedia) -> bool {
        // Options and Hotkeys lie over it.
        let taken = keys_are_taken(self.lobby.as_deref(), self.online.as_deref(), self.chat.as_deref())
            || self.options.as_ref().is_some_and(|options| options.open)
            || self.keybinds.as_ref().is_some_and(|keybinds| keybinds.modal_open);
        book.open && book.typing && !taken
    }
}

fn type_search(
    mut typed: EventReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    elsewhere: KeysElsewhere,
    mut book: ResMut<Encyclopedia>,
) {
    let shortcut = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft]);
    let ours = elsewhere.left_to(&book);
    for event in typed.read() {
        if ours && event.state.is_pressed() && !shortcut {
            book.type_key(&event.logical_key);
        }
    }
}

/// The look of the search field: lit, with a blinking caret, exactly while it has the keyboard.
#[allow(clippy::type_complexity)]
fn paint_search(
    time: Res<Time>,
    elsewhere: KeysElsewhere,
    book: Res<Encyclopedia>,
    mut fields: Query<(&Interaction, &mut BackgroundColor, &mut BorderColor, &mut BoxShadow), (With<SearchField>, Without<SearchCaret>)>,
    mut carets: Query<&mut BackgroundColor, With<SearchCaret>>,
    // What was typed last, and since when.
    mut since: Local<(String, bool, f32)>,
) {
    let ours = elsewhere.left_to(&book);
    if since.1 != ours || since.0 != book.view.search {
        *since = (book.view.search.clone(), ours, time.elapsed_secs());
    }
    for (interaction, mut bg, mut edge, mut glow) in &mut fields {
        let (fill, border, light) = match interaction {
            _ if ours => (TYPING_BG, TYPING_EDGE, TYPING_GLOW),
            Interaction::None => (FIELD_BG, STEEL_EDGE, Color::NONE),
            _ => (FIELD_BG, BRASS, Color::NONE),
        };
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
        set_neq!(glow.color, light);
    }
    // It stands still under the letter just typed, and goes on blinking when the hand rests.
    let lit = ours && (time.elapsed_secs() - since.2).rem_euclid(1.0) < 0.6;
    for mut caret in &mut carets {
        caret.set_if_neq(BackgroundColor(if lit { TYPING_EDGE } else { Color::NONE }));
    }
}

/// Read the entries when the window opens and let go of them when it closes.
fn stock_shelf(book: Res<Encyclopedia>, sim: Option<Res<SimResource>>, mut shelf: ResMut<Shelf>) {
    if !book.open && shelf.0.is_some() {
        shelf.0 = None;
    } else if book.open && shelf.0.is_none() {
        shelf.0 = sim.map(|sim| Catalog::of(&sim.world.stats));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn show_book(
    mut commands: Commands,
    book: Res<Encyclopedia>,
    shelf: Res<Shelf>,
    icons: Option<Res<UiIconBank>>,
    mut screens: Query<(&mut Node, &mut BackgroundColor, &mut FocusPolicy), (With<BookScreen>, Without<BookButton>)>,
    mut bodies: Query<&mut Node, (With<BookBody>, Without<BookScreen>)>,
    slates: Query<Entity, With<BookSlate>>,
    cards: Query<&ScrollPosition, With<DetailCard>>,
    mut buttons: Query<(Option<&Look>, &Interaction, &mut BackgroundColor, &mut BorderColor), (Or<(With<BookButton>, With<CardButton>)>, Without<BookScreen>, Without<SearchField>)>,
    mut shown: Local<Option<Encyclopedia>>,
) {
    for (mut node, mut shade, mut focus) in &mut screens {
        set_display(&mut node, book.open);
        // What lies behind the floating window stays lit and can be clicked.
        shade.set_if_neq(BackgroundColor(if book.floats { Color::NONE } else { SHADE }));
        focus.set_if_neq(if book.floats { FocusPolicy::Pass } else { FocusPolicy::Block });
    }
    let (width, height) = if book.floats { FLOATING_SIZE } else { BOOK_SIZE };
    for mut node in &mut bodies {
        if (node.width, node.height) != (Val::Px(width), Val::Px(height)) {
            (node.width, node.height) = (Val::Px(width), Val::Px(height));
        }
    }
    for (look, interaction, mut bg, mut edge) in &mut buttons {
        let Look(fill, border) = look.copied().unwrap_or(Look(ROW_BG, BRASS));
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
    let Some(catalog) = shelf.0.as_ref().filter(|_| book.open) else {
        *shown = None;
        return;
    };
    if shown.as_ref().is_some_and(|last| last.same_page(&book)) {
        return;
    }
    let Ok(slate) = slates.get_single() else { return };
    // A click on the calculator leaves the card where it was scrolled to.
    let list = catalog.list(&book.view);
    let entry = book.shown(&list);
    let same = shown.as_ref().is_some_and(|last| {
        last.view.search == book.view.search
            && last.shown(&catalog.list(&last.view)) == entry
            && last.pinned.map(|p| p.0) == book.pinned.map(|p| p.0)
    });
    let offset = cards.iter().next().map_or(0.0, |s| s.offset_y);
    let page = page::Page { book: &book, catalog, icons: icons.as_deref(), list: &list, entry };
    commands
        .entity(slate)
        .despawn_descendants()
        .with_children(|p| page.spawn(p, if same { offset } else { 0.0 }));
    *shown = Some(book.clone());
}
