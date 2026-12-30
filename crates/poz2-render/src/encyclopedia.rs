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
//! * [`page`]: how the window is drawn. * [`dossier`]: the sheet of a unit, and of two.
//! * [`pieces`]: the rows, bars, prices and curves they are made of.
//!
//! Opened from the Automatch War Room or during a search it is a smaller window that leaves the
//! screen behind it lit and in use ([`Encyclopedia::floats`]). Over a match lobby it stands at the
//! right, beside the teams, so that a player who reads sees who joins and when it starts.

mod builds;
mod catalog;
mod compare;
mod dossier;
mod loadout;
mod page;
mod pieces;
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
use bevy::ui::widget::NodeImageMode;
use bevy::window::PrimaryWindow;
use poz2_sim::stats::UnitBlueprintStats;
use poz2_sim::{Faction, SquadRole};

use crate::SimResource;
use crate::chat_ping::ChatState;
use crate::gui::{OptionsModalState, UiIconBank};
use crate::keybinds::KeybindConfig;
use crate::lobby::online::OnlineState;
use crate::lobby::{BRASS, LobbyBackdrop, LobbyState, STEEL_BG, button_hover_style, set_display};
use crate::main_menu::MainMenu;
use crate::ui_button::Interaction;
use crate::ui_theme::{DarkGround, Skin, ThemeRoot, Veil};

use catalog::{Catalog, EntryId};
use loadout::{LoadChange, Loadout};

const ARMIES: [(Faction, &str); 5] = [
    (Faction::Soviet, "SOVIET"),
    (Faction::Wehrmacht, "WEHRMACHT"),
    (Faction::UsForces, "US FORCES"),
    (Faction::Okw, "OBERKOMMANDO"),
    (Faction::British, "BRITISH"),
];
/// Rows of the list on screen at once: the most and the fewest in the whole window, which has as
/// many as its height holds, and those of the floating one.
const LIST_ROWS: usize = 26;
/// How wide everything in the header of the whole window is at its full size, and what lies beside
/// it, px.
const HEADER_W: f32 = 1400.0;
const HEADER_REST: f32 = 80.0;
const FEWEST_ROWS: usize = 6;
const FLOATING_ROWS: usize = 10;
/// What the whole window's height has to hold besides those rows, px.
const ROSTER_REST: f32 = 412.0;
/// Width and height of the floating window, px.
const FLOATING_SIZE: (f32, f32) = (1060.0, 650.0);
/// Its width beside the teams of a match lobby, px, and the room it leaves there: the row of who may
/// join over it, Start under it, and the edge of the screen at the right.
const ASIDE_W: f32 = 940.0;
const ASIDE_ROOM: UiRect = UiRect { left: Val::Px(0.0), right: Val::Px(ASIDE_EDGE), top: Val::Px(ASIDE_TOP), bottom: Val::Px(ASIDE_FOOT) };
const ASIDE_EDGE: f32 = 24.0;
const ASIDE_TOP: f32 = 78.0;
const ASIDE_FOOT: f32 = 132.0;
/// What the floating window's height holds besides the rows of the list, px.
const FLOATING_REST: f32 = FLOATING_SIZE.1 - FLOATING_ROWS as f32 * page::LIST_LINE;
/// Room between the page and the edge of the window, whole and floating, px.
const PAGE_EDGE: [(f32, f32); 2] = [(40.0, 26.0), (18.0, 14.0)];
/// How far the dark reaches in from the left and the top.
const BOOK_VEILS: (f32, f32) = (1500.0, 520.0);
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

/// An army's shield in the game's own art.
fn crest(army: Faction) -> &'static str {
    match army {
        Faction::Soviet => "Icons_factions_faction_soviet_128",
        Faction::Wehrmacht => "Icons_factions_faction_german_128",
        Faction::UsForces => "Icons_factions_faction_aef_128",
        Faction::Okw => "Icons_factions_faction_west_german_128",
        Faction::British => "Icons_factions_faction_british_128",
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
    /// How high the floating window is beside the teams of a match lobby, px; `None` elsewhere.
    aside: Option<u16>,
    view: View,
    /// The views that were left by a link, the last one last.
    history: Vec<View>,
    /// The unit held on the left while another is looked up, as it was fitted out.
    pinned: Option<(EntryId, Loadout)>,
    /// How many rows of the list the window has room for, once it has been measured.
    room: Option<usize>,
    /// The size of the header's letters in a window too narrow for them, in percent.
    squeeze: Option<u8>,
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

    /// A page for the tour: the first unit of `army` in `role` with its stars, beside another one
    /// if there is one `against` it.
    pub(crate) fn stage(&mut self, shelf: &Shelf, (army, role, stars): (Faction, SquadRole, u8), against: Option<(Faction, SquadRole)>) {
        let Some(catalog) = &shelf.0 else { return };
        let find = |army, role| {
            let at = catalog.units.iter().position(|entry| entry.army == army && entry.unit.role == role)?;
            Some(EntryId::Unit(at as u16))
        };
        self.typing = false;
        self.pinned = against.and_then(|(army, role)| find(army, role)).map(|id| (id, Loadout::default()));
        self.view = View { nations: Nations::only(army), ..View::default() };
        let Some(id) = find(army, role) else { return };
        self.press(BookButton::Entry(id), catalog);
        self.press(BookButton::Load(Side::Shown, LoadChange::Vet(stars)), catalog);
    }

    /// Escape: out of the search field, and out of the window once no field has the caret.
    pub(crate) fn step_back(&mut self) {
        if !std::mem::take(&mut self.typing) {
            self.open = false;
        }
    }

    /// Whether `other` shows the same page.
    fn same_page(&self, other: &Self) -> bool {
        (self.open, self.floats, self.aside, self.pinned, self.room, self.squeeze)
            == (other.open, other.floats, other.aside, other.pinned, other.room, other.squeeze)
            && self.view == other.view
            && self.history == other.history
    }

    pub(crate) fn floats(&self) -> bool {
        self.open && self.floats
    }

    fn rows(&self) -> usize {
        match self.aside {
            Some(height) if self.floats => (((f32::from(height) - FLOATING_REST) / page::LIST_LINE).max(0.0) as usize).clamp(FEWEST_ROWS, LIST_ROWS),
            _ if self.floats => FLOATING_ROWS,
            _ => self.room.unwrap_or(LIST_ROWS),
        }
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
            // Its tab is lit already.
            BookButton::Pin if self.pinned.is_some() => {}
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
    /// On the main menu and under a match lobby.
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
pub(crate) struct Shelf(Option<Catalog>);

/// The box of the search field.
#[derive(Component)]
struct SearchField;

/// The bar where the next letter goes.
#[derive(Component)]
struct SearchCaret;

/// The field while it has the caret: its edge and its fill.
const TYPING_EDGE: Color = Color::srgb(1.0, 0.76, 0.24);
const TYPING_BG: Color = Color::srgb(0.17, 0.13, 0.055);
/// The field without it, fill and edge: the roster is dark in every theme.
const FIELD_REST: (Color, Color) = (Color::srgba(0.93, 0.90, 0.82, 0.07), Color::srgba(0.93, 0.90, 0.82, 0.30));

#[derive(Component)]
struct BookScreen;

/// The wallpaper behind the whole window. The floating one lies over a screen instead.
#[derive(Component)]
struct BookRoom;

/// All of the window, or the smaller one that floats.
#[derive(Component)]
struct BookBody;

/// What the page is spawned into. In the riveted theme it is a plain dark sheet: the steel plate
/// under it has a bright centre seam, which must not run behind text.
#[derive(Component)]
struct BookSlate;

/// The sheet on the right: one unit, or one commander.
#[derive(Component)]
struct DetailCard;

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

/// All of the parent, under whatever comes after it.
fn whole() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    }
}

fn spawn_book(mut commands: Commands) {
    commands
        .spawn((
            BookScreen,
            ThemeRoot,
            Node { display: Display::None, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..whole() },
            BackgroundColor(Color::NONE),
            FocusPolicy::Block,
            GlobalZIndex(210),
        ))
        .with_children(|screen| {
            // Dark until a wallpaper is there. The menu behind has one too, and its lines on it.
            screen.spawn((BookRoom, DarkGround, whole(), BackgroundColor(STEEL_BG), Pickable::IGNORE)).with_children(|room| {
                let wall = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
                room.spawn((LobbyBackdrop, wall, whole(), FocusPolicy::Pass, Pickable::IGNORE));
                room.spawn((Skin::Scrim, whole(), BackgroundColor(Color::NONE), FocusPolicy::Pass, Pickable::IGNORE));
                Veil::Left.spawn(room, Val::Px(BOOK_VEILS.0));
                Veil::Top.spawn(room, Val::Px(BOOK_VEILS.1));
            });
            screen
                .spawn((
                    BookBody,
                    Skin::Rail,
                    FocusPolicy::Block,
                    Node { overflow: Overflow::clip(), ..column(0.0) },
                    BackgroundColor(Color::NONE),
                    BorderColor::all(Color::NONE),
                ))
                .with_children(|body| {
                    let node = Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        overflow: Overflow::clip(),
                        ..column(0.0)
                    };
                    body.spawn((BookSlate, Skin::Slate, node, BackgroundColor(Color::NONE)));
                });
        });
}

/// Whether the pointer is on the part of a node that is on screen, whatever lies on top of it:
/// only the topmost button knows of the pointer by its `Interaction`. All in physical pixels, as
/// the layout has them, so that neither the scale of the interface nor of the screen counts.
fn pointer_on(pointer: Vec2, node: &ComputedNode, at: &UiGlobalTransform, clip: Option<&CalculatedClip>) -> bool {
    let rect = Rect::from_center_size(at.translation, node.size());
    !node.is_empty() && clip.map_or(rect, |clip| rect.intersect(crate::engine_helpers::clip_box(clip))).contains(pointer)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn press_book_buttons(
    pressed: Query<(&Interaction, AnyOf<(&BookButton, &CardButton)>), Changed<Interaction>>,
    mut wheel: MessageReader<MouseWheel>,
    lobby: Option<Res<LobbyState>>,
    online: Option<Res<OnlineState>>,
    menu: Option<Res<MainMenu>>,
    shelf: Res<Shelf>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    mut cards: Query<(&ComputedNode, &UiGlobalTransform, Option<&CalculatedClip>, &mut ScrollPosition), With<DetailCard>>,
    mut book: ResMut<Encyclopedia>,
) {
    let turned: f32 = wheel.read().map(|e| e.y).sum();
    let on_menu = lobby.as_ref().is_none_or(|l| l.open && !l.loading_visible);
    let sheet = lobby.is_some_and(|lobby| crate::lobby::escape_stack::sheet_open(&lobby));
    let clicked = pressed.iter().find(|(i, _)| **i == Interaction::Pressed);
    let clicked = clicked.and_then(|(_, (button, on_card))| button.copied().or(on_card.map(|b| b.0)));
    if !book.open {
        if on_menu && clicked == Some(BookButton::Open) {
            book.open(in_match_lobby(menu.as_deref()) || online.is_some_and(|online| online.automatch_open || online.searching()));
        }
        return;
    }
    // A match that starts by itself (an invitation, the queue) is not kept waiting behind it, and
    // the maps to veto or a sheet of the lobby, opened beside it, lie over it.
    if !on_menu || book.floats && sheet || online.is_some_and(|online| online.vetoes_shown()) {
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
    let pointer = windows.single().ok().and_then(Window::physical_cursor_position);
    let over = pointer.and_then(|at| cards.iter_mut().find(|(node, place, clip, _)| pointer_on(at, node, place, *clip)));
    if let Some((_, _, _, mut card)) = over {
        // The layout stops it at the last line.
        card.y = (card.y - turned.signum() * CARD_NOTCH).max(0.0);
    } else {
        let count = catalog.list(&book.view).len();
        book.scroll_by(-(turned.signum() as i32) * 3, count);
    }
}

/// Whether a match lobby is on screen and not the menu.
fn in_match_lobby(menu: Option<&MainMenu>) -> bool {
    menu.is_some_and(|menu| !menu.shown)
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
    mut typed: MessageReader<KeyboardInput>,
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
    mut fields: Query<(&Interaction, &mut BackgroundColor, &mut BorderColor), (With<SearchField>, Without<SearchCaret>)>,
    mut carets: Query<&mut BackgroundColor, With<SearchCaret>>,
    // What was typed last, and since when.
    mut since: Local<(String, bool, f32)>,
) {
    let ours = elsewhere.left_to(&book);
    if since.1 != ours || since.0 != book.view.search {
        *since = (book.view.search.clone(), ours, time.elapsed_secs());
    }
    for (interaction, mut bg, mut edge) in &mut fields {
        let (fill, border) = match interaction {
            _ if ours => (TYPING_BG, TYPING_EDGE),
            Interaction::None => FIELD_REST,
            _ => (FIELD_REST.0, BRASS),
        };
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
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
    mut book: ResMut<Encyclopedia>,
    shelf: Res<Shelf>,
    icons: Option<Res<UiIconBank>>,
    mut images: Option<ResMut<Assets<Image>>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    (menu, online): (Option<Res<MainMenu>>, Option<Res<OnlineState>>),
    mut screens: Query<(&mut Node, &mut FocusPolicy), With<BookScreen>>,
    mut rooms: Query<&mut Node, (With<BookRoom>, Without<BookScreen>)>,
    mut bodies: Query<(&mut Node, &mut Skin), (With<BookBody>, Without<BookScreen>, Without<BookRoom>)>,
    slates: Query<Entity, With<BookSlate>>,
    cards: Query<&ScrollPosition, With<DetailCard>>,
    mut buttons: Query<(Option<&Look>, &Interaction, &mut BackgroundColor, &mut BorderColor), (Or<(With<BookButton>, With<CardButton>)>, Without<SearchField>)>,
    mut shown: Local<Option<Encyclopedia>>,
) {
    if let Ok(window) = windows.single() {
        let height = window.height() / scale.as_ref().map_or(1.0, |scale| scale.0).max(0.01);
        let rows = ((height - ROSTER_REST) / page::LIST_LINE).max(0.0) as usize;
        let room = Some(rows.clamp(FEWEST_ROWS, LIST_ROWS));
        if book.room != room {
            book.room = room;
        }
        let width = window.width() / scale.as_ref().map_or(1.0, |scale| scale.0).max(0.01);
        let squeeze = ((width - HEADER_REST) / HEADER_W * 100.0).clamp(50.0, 100.0) as u8;
        let squeeze = Some(squeeze);
        if book.squeeze != squeeze {
            book.squeeze = squeeze;
        }
        let beside_teams = in_match_lobby(menu.as_deref()) && !online.is_some_and(|online| online.automatch_open);
        let aside = beside_teams.then(|| (height - ASIDE_TOP - ASIDE_FOOT).max(0.0) as u16);
        if book.aside != aside {
            book.aside = aside;
        }
    }
    // More rows than before may show all there is, and take the way back up away.
    if let Some(catalog) = shelf.0.as_ref().filter(|_| book.open && book.view.scroll > 0) {
        let last = catalog.list(&book.view).len().saturating_sub(book.rows());
        if book.view.scroll > last {
            book.view.scroll = last;
        }
    }
    let book = &*book;
    let aside = book.aside.filter(|_| book.floats);
    for (mut node, mut focus) in &mut screens {
        set_display(&mut node, book.open);
        // What lies behind the floating window stays lit and can be clicked.
        focus.set_if_neq(if book.floats { FocusPolicy::Pass } else { FocusPolicy::Block });
        let (across, down, room) = match aside {
            Some(_) => (JustifyContent::FlexEnd, AlignItems::FlexStart, ASIDE_ROOM),
            None => (JustifyContent::Center, AlignItems::Center, UiRect::ZERO),
        };
        if (node.justify_content, node.align_items, node.padding) != (across, down, room) {
            (node.justify_content, node.align_items, node.padding) = (across, down, room);
        }
    }
    for mut node in &mut rooms {
        set_display(&mut node, !book.floats);
    }
    let (width, height) = match aside {
        Some(height) => (Val::Px(ASIDE_W), Val::Px(f32::from(height))),
        None if book.floats => (Val::Px(FLOATING_SIZE.0), Val::Px(FLOATING_SIZE.1)),
        None => (Val::Percent(100.0), Val::Percent(100.0)),
    };
    let edge = PAGE_EDGE[usize::from(book.floats)];
    for (mut node, mut skin) in &mut bodies {
        if (node.width, node.height) != (width, height) {
            (node.width, node.height) = (width, height);
            (node.max_width, node.max_height) = (Val::Percent(if book.floats { 98.5 } else { 100.0 }), Val::Percent(if book.floats { 98.5 } else { 100.0 }));
            node.padding = UiRect::axes(Val::Px(edge.0), Val::Px(edge.1));
        }
        skin.set_if_neq(if book.floats { Skin::Room } else { Skin::Rail });
    }
    for (look, interaction, mut bg, mut edge) in &mut buttons {
        let Look(fill, border) = look.copied().unwrap_or(pieces::PLAIN);
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    let Some(catalog) = shelf.0.as_ref().filter(|_| book.open) else {
        *shown = None;
        return;
    };
    if shown.as_ref().is_some_and(|last| last.same_page(book)) {
        return;
    }
    let Ok(slate) = slates.single() else { return };
    // A click on the calculator leaves the card where it was scrolled to.
    let list = catalog.list(&book.view);
    let entry = book.shown(&list);
    let same = shown.as_ref().is_some_and(|last| {
        last.view.search == book.view.search
            && last.shown(&catalog.list(&last.view)) == entry
            && last.pinned.map(|p| p.0) == book.pinned.map(|p| p.0)
    });
    let offset = cards.iter().next().map_or(0.0, |s| s.y);
    let images = images.as_deref_mut().map(std::cell::RefCell::new);
    let page = page::Page { book, catalog, icons: icons.as_deref(), list: &list, entry, images };
    commands
        .entity(slate)
        .despawn_children()
        .with_children(|p| page.spawn(p, if same { offset } else { 0.0 }));
    *shown = Some(book.clone());
}
