//! The encyclopedia: every army's units and commanders, opened from the main menu.
//!
//! Every number is read from the [`ArmyStatsDb`] the client plays with, which comes from the
//! player's own `AttribArchive.sga` (and any mounted mod). Nothing is written down here: on a
//! machine without the game the window says that it shows the sim's offline estimates.
//!
//! What is worked out from those numbers: damage a second at the three range bands
//! ([`fielded_dps_against`], the sim's own firing cycle), against infantry and against a
//! typical medium tank, and the chance to penetrate each class of armor. "Typical" is the
//! median of the vehicles in the same data.
//!
//! Opened from the Automatch War Room or during a search it is a smaller window that leaves the
//! screen behind it lit and in use ([`Encyclopedia::floats`]).

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_sim::base::british_company_tanks::BRITISH_SPEC_ROSTER;
use poz2_sim::combat::weapon_cycle::{fielded_band_distance, fielded_dps_against};
use poz2_sim::penetration_ratio;
use poz2_sim::stats::{ArmyStatsDb, UnitBlueprintStats, VetRankModifiers, WeaponStats};
use poz2_sim::{Faction, RetailCommander, SquadRole, UnitVariant, retail_roster};

use crate::SimResource;
use crate::accessibility::Health;
use crate::gui::UiIconBank;
use crate::lobby::online::OnlineState;
use crate::lobby::widgets::{button, row, text};
use crate::lobby::{
    BRASS, BRASS_DIM, FIELD_BG, GO_EDGE, GUNMETAL_PANEL, LobbyState, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG,
    STEEL_EDGE, button_hover_style, set_display,
};
use crate::postgame::clip_chars;

pub(crate) const ARMIES: [(Faction, &str); 5] = [
    (Faction::Soviet, "SOVIET"),
    (Faction::Wehrmacht, "WEHRMACHT"),
    (Faction::UsForces, "US FORCES"),
    (Faction::Okw, "OBERKOMMANDO"),
    (Faction::British, "BRITISH"),
];
const BANDS: [&str; 3] = ["Near", "Mid", "Far"];
/// Rows of the list on screen at once: in the whole window, and in the floating one.
const LIST_ROWS: usize = 15;
const FLOATING_ROWS: usize = 10;
/// Width and height of the window, whole and floating, px.
const BOOK_SIZE: (f32, f32) = (1264.0, 816.0);
const FLOATING_SIZE: (f32, f32) = (1060.0, 650.0);
/// How far a notch of the wheel moves a card that is longer than its window, px.
const CARD_NOTCH: f32 = 60.0;
const SEARCH_CHARS: usize = 24;

// ---------------------------------------------------------------------------------------
// Reading the data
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

/// Every unit `army` can field, by name: what its buildings train and what its commanders
/// call in.
pub(crate) fn army_units(stats: &ArmyStatsDb, army: Faction) -> Vec<UnitBlueprintStats> {
    let core = [
        SquadRole::Pioneer,
        SquadRole::LineInfantry,
        SquadRole::MachineGun,
        SquadRole::AtGun,
        SquadRole::LightTank,
    ];
    let mut units: Vec<UnitBlueprintStats> = core.map(|role| stats.get_for_faction(army, role).clone()).into();
    let mut extended: Vec<_> = stats.extended_roster.iter().filter(|((f, _), _)| *f == army).collect();
    extended.sort_by_key(|((_, role), _)| *role as u8);
    units.extend(extended.into_iter().map(|(_, unit)| unit.clone()));
    units.extend(retail_roster(army).map(|unit| stats.roster_blueprint(unit)));
    if army == Faction::British {
        units.extend(BRITISH_SPEC_ROSTER.iter().map(|unit| stats.roster_blueprint(unit)));
    }
    if UnitVariant::T70.faction() == army {
        units.push(poz2_sim::variant_blueprint(stats, UnitVariant::T70));
    }
    // `attrib/sbps/races/<army>/...`
    let race = |path: &str| path.split('/').nth(3).and_then(Faction::from_code);
    let mut called: Vec<_> = stats.doctrine_units.iter().filter(|(path, _)| race(path) == Some(army)).collect();
    called.sort_by_key(|(path, _)| path.as_str());
    units.extend(called.into_iter().map(|(_, unit)| unit.clone()));

    let mut seen = std::collections::HashSet::new();
    units.retain(|u| {
        u.models > 0
            && u.hp_per_model > 0.0
            && !u.display_name.trim().is_empty()
            // Two blueprints of one name differ in ways only their files know.
            && seen.insert(u.display_name.trim().to_lowercase())
    });
    units.sort_by_key(|u| u.display_name.to_lowercase());
    units
}

fn matches_search(name: &str, search: &str) -> bool {
    let name = name.to_lowercase();
    search.to_lowercase().split_whitespace().all(|word| name.contains(word))
}

fn median(mut values: Vec<f32>) -> Option<f32> {
    values.retain(|v| v.is_finite());
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

/// What the weapons are measured against: the medians of the loaded data.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Targets {
    /// `(class, front armor)`.
    armor: Vec<(ArmorClass, f32)>,
    /// `(size, front armor)` of a medium tank.
    tank: Option<(f32, f32)>,
}

impl Targets {
    pub(crate) fn of(stats: &ArmyStatsDb) -> Self {
        let units: Vec<_> = ARMIES.iter().flat_map(|(army, _)| army_units(stats, *army)).collect();
        let of = |class: ArmorClass, value: fn(&UnitBlueprintStats) -> f32| {
            median(units.iter().filter(|u| ArmorClass::of(u) == Some(class)).map(value).collect())
        };
        let armor = ArmorClass::ALL.into_iter().filter_map(|c| Some((c, of(c, |u| u.armor_front)?))).collect();
        let tank = of(ArmorClass::Medium, |u| u.target_size).zip(of(ArmorClass::Medium, |u| u.armor_front));
        Self { armor, tank }
    }
}

/// A squad's weapons: how many of each, all of them firing.
fn arms(unit: &UnitBlueprintStats) -> Vec<(u32, &WeaponStats)> {
    let carried: u32 = unit.spawn_weapons.iter().map(|w| w.carriers).sum();
    let foot = !unit.role.is_vehicle() && !unit.role.is_team_weapon();
    let main = if foot { unit.models.saturating_sub(carried) } else { 1 };
    let mut arms = vec![(main, &unit.weapon)];
    arms.extend(unit.spawn_weapons.iter().map(|w| (w.carriers, &w.weapon)));
    // One that has to be bought is not part of the unit as it arrives.
    arms.extend(unit.secondary_weapons.iter().filter(|w| w.required_upgrade.is_none()).map(|w| (1, &w.weapon)));
    arms.retain(|(count, w)| *count > 0 && w.damage > 0.0);
    arms
}

/// The unit the bars are for: what it does to `(size, armor)` at each band of its main weapon.
fn dps_bands(unit: &UnitBlueprintStats, (size, armor): (f32, f32)) -> [f32; 3] {
    let arms = arms(unit);
    std::array::from_fn(|band| {
        let dist = fielded_band_distance(&unit.weapon, band);
        arms.iter().map(|(count, w)| *count as f32 * fielded_dps_against(w, dist, size, armor)).sum()
    })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DpsGroup {
    title: &'static str,
    /// Near, mid, far.
    dps: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PenRow {
    label: &'static str,
    armor: f32,
    /// Near, mid, far.
    chance: [f32; 3],
}

/// Everything the window says about a unit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnitCard {
    name: String,
    brief: String,
    facts: Vec<(&'static str, String)>,
    distances: [f32; 3],
    dps: Vec<DpsGroup>,
    /// Said in place of the bars by a weapon that has no aimed fire.
    area: Option<String>,
    pens: Vec<PenRow>,
    penetration: [f32; 3],
    vet: Vec<(u8, String)>,
}

fn number(v: f32) -> String {
    if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}") }
}

fn cost_line(mp: f32, mun: f32, fuel: f32) -> String {
    let parts: Vec<String> = [(mp, "MP"), (mun, "MU"), (fuel, "FU")]
        .into_iter()
        .filter(|(v, _)| *v > 0.0)
        .map(|(v, unit)| format!("{v:.0} {unit}"))
        .collect();
    if parts.is_empty() { "Free".into() } else { parts.join(" ") }
}

/// What rank `rank` adds, in words.
fn vet_line(rank: &VetRankModifiers) -> String {
    let mut parts = Vec::new();
    let mut mult = |v: f32, what: &str| {
        if (v - 1.0).abs() > 0.005 {
            parts.push(format!("{:+.0}% {what}", (v - 1.0) * 100.0));
        }
    };
    mult(rank.accuracy_mult, "accuracy");
    mult(rank.received_accuracy_mult, "hits taken");
    mult(rank.received_damage_mult, "damage taken");
    mult(rank.cooldown_mult, "cooldown");
    mult(rank.reload_mult, "reload");
    mult(rank.armor_mult, "armor");
    mult(rank.speed_mult, "speed");
    mult(rank.penetration_mult, "penetration");
    mult(rank.sight_mult, "sight");
    mult(rank.suppression_mult, "suppression");
    if rank.bonus_hp.abs() > 0.01 {
        parts.push(format!("{:+.0} HP", rank.bonus_hp));
    }
    if rank.armor_add.abs() > 0.01 {
        parts.push(format!("{:+.0} armor", rank.armor_add));
    }
    parts.extend(rank.extra_tooltip_parts());
    parts.dedup();
    if parts.is_empty() {
        let label = rank.label.trim();
        return if label.is_empty() { "New ability, no change in numbers".into() } else { label.into() };
    }
    parts.join(", ")
}

pub(crate) fn unit_card(unit: &UnitBlueprintStats, targets: &Targets) -> UnitCard {
    let w = &unit.weapon;
    let distances = std::array::from_fn(|band| fielded_band_distance(w, band));
    let mut dps = vec![DpsGroup { title: "AGAINST INFANTRY", dps: dps_bands(unit, (1.0, 1.0)) }];
    if let Some(tank) = targets.tank {
        dps.push(DpsGroup { title: "AGAINST A MEDIUM TANK", dps: dps_bands(unit, tank) });
    }
    let aimed = dps.iter().any(|group| group.dps.iter().any(|d| *d >= 0.05));
    let area = (!aimed).then(|| {
        if w.damage > 0.0 && w.aoe_radius > 0.0 {
            format!("Fires at an area: {} damage within {} m of each shell.", number(w.damage), number(w.aoe_radius))
        } else {
            "No aimed fire of its own.".into()
        }
    });
    let penetration = distances.map(|dist| w.interp_penetration(dist));
    let pens = targets
        .armor
        .iter()
        .map(|(class, armor)| PenRow {
            label: class.label(),
            armor: *armor,
            chance: penetration.map(|pen| penetration_ratio(pen, *armor)),
        })
        .collect();
    let armor = if (unit.armor_front - unit.armor_rear).abs() < 0.05 {
        number(unit.armor_front)
    } else {
        format!("{} / {}", number(unit.armor_front), number(unit.armor_rear))
    };
    let facts = vec![
        ("HP PER MODEL", number(unit.hp_per_model)),
        ("SQUAD HP", number(unit.hp_per_model * unit.models as f32)),
        ("MODELS", unit.models.to_string()),
        ("COST", cost_line(unit.cost_mp, unit.cost_mun, unit.cost_fuel)),
        ("POPULATION", unit.popcap.to_string()),
        ("ARMOR FRONT / REAR", armor),
        ("TARGET SIZE", number(unit.target_size)),
        ("SPEED", format!("{} m/s", number(unit.speed))),
        ("SIGHT", format!("{} m", number(unit.vision_radius))),
        ("WEAPON RANGE", format!("{} m", number(w.range_far))),
        ("DAMAGE A HIT", number(w.damage)),
        ("PENETRATION", penetration.map(number).join(" / ")),
    ];
    let vet = unit.vet_ranks.iter().filter(|r| (1..=5).contains(&r.rank)).map(|r| (r.rank, vet_line(r))).collect();
    let brief = [&unit.brief_text, &unit.help_text].into_iter().find(|t| !t.trim().is_empty());
    UnitCard {
        name: unit.display_name.clone(),
        brief: brief.map(|t| one_line(t)).unwrap_or_default(),
        facts,
        distances,
        dps,
        area,
        pens,
        penetration,
        vet,
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One step of a commander's ladder.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AbilityCard {
    /// `None` when the data does not say.
    cp: Option<u32>,
    name: String,
    terms: String,
    description: String,
    icon: String,
}

/// The five abilities of `commander`, the first to unlock on top.
pub(crate) fn ability_ladder(stats: &ArmyStatsDb, commander: &RetailCommander) -> Vec<AbilityCard> {
    let mut ladder: Vec<AbilityCard> = commander
        .abilities
        .iter()
        .map(|slot| {
            let Some(spec) = stats.doctrine_ability(slot.rgd_path) else {
                return AbilityCard {
                    cp: None,
                    name: slot.name.into(),
                    terms: String::new(),
                    description: "Its numbers and description are read from an installed game.".into(),
                    icon: String::new(),
                };
            };
            let mut terms = if spec.is_passive {
                "Passive".to_string()
            } else {
                cost_line(spec.cost_mp, spec.cost_mun, spec.cost_fuel)
            };
            if spec.recharge_secs > 0.0 && !spec.is_passive {
                terms.push_str(&format!("  |  every {:.0} s", spec.recharge_secs));
            }
            let named = !spec.display_name.trim().is_empty();
            AbilityCard {
                cp: Some(spec.cp_required),
                name: if named { spec.display_name.clone() } else { slot.name.into() },
                terms,
                description: one_line(&spec.description),
                icon: spec.icon_name.clone(),
            }
        })
        .collect();
    ladder.sort_by_key(|a| a.cp.unwrap_or(u32::MAX));
    ladder
}

// ---------------------------------------------------------------------------------------
// The window's state
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Units,
    Commanders,
}

/// What the reader is looking at. The page is rebuilt when this changes.
#[derive(Resource, Debug, Clone, PartialEq)]
pub(crate) struct Encyclopedia {
    open: bool,
    tab: Tab,
    army: Faction,
    filter: RoleFilter,
    search: String,
    /// The entry shown, by its place in the filtered list.
    selected: usize,
    /// The first row of the list on screen.
    scroll: usize,
    /// The small window over a War Room or a search that goes on.
    floats: bool,
}

impl Default for Encyclopedia {
    fn default() -> Self {
        Self {
            open: false,
            tab: Tab::Units,
            army: Faction::Soviet,
            filter: RoleFilter::All,
            search: String::new(),
            selected: 0,
            scroll: 0,
            floats: false,
        }
    }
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
        (self.open, self.floats) = (true, floating);
    }

    #[cfg(test)]
    pub(crate) fn floats(&self) -> bool {
        self.open && self.floats
    }

    fn rows(&self) -> usize {
        if self.floats { FLOATING_ROWS } else { LIST_ROWS }
    }

    /// Back to the top of a list that is no longer the same.
    fn relist(&mut self) {
        (self.selected, self.scroll) = (0, 0);
    }

    fn units(&self, stats: &ArmyStatsDb) -> Vec<UnitBlueprintStats> {
        let mut units = army_units(stats, self.army);
        units.retain(|u| self.filter.holds(u) && matches_search(&u.display_name, &self.search));
        units
    }

    fn commanders(&self) -> Vec<&'static RetailCommander> {
        let mut commanders = self.army.commander_roster();
        commanders.retain(|c| matches_search(c.name, &self.search));
        commanders
    }

    fn count(&self, stats: &ArmyStatsDb) -> usize {
        match self.tab {
            Tab::Units => self.units(stats).len(),
            Tab::Commanders => self.commanders().len(),
        }
    }

    fn scroll_by(&mut self, rows: i32, count: usize) {
        self.scroll = self.scroll.saturating_add_signed(rows as isize).min(count.saturating_sub(self.rows()));
    }

    fn press(&mut self, button: BookButton, count: usize) {
        match button {
            BookButton::Open => self.open = true,
            BookButton::Close => self.open = false,
            BookButton::Tab(tab) => {
                self.tab = tab;
                self.search.clear();
                self.relist();
            }
            BookButton::Army(army) => {
                self.army = army;
                self.relist();
            }
            BookButton::Filter(filter) => {
                self.filter = filter;
                self.relist();
            }
            BookButton::Entry(at) => self.selected = at,
            BookButton::ClearSearch => {
                self.search.clear();
                self.relist();
            }
            BookButton::Up => self.scroll_by(-(self.rows() as i32), count),
            BookButton::Down => self.scroll_by(self.rows() as i32, count),
        }
    }

    fn type_key(&mut self, key: &Key) {
        match key {
            Key::Character(typed) => {
                let room = SEARCH_CHARS.saturating_sub(self.search.chars().count());
                self.search.extend(typed.chars().filter(|c| !c.is_control()).take(room));
            }
            Key::Space if !self.search.is_empty() => self.search.push(' '),
            Key::Backspace => {
                self.search.pop();
            }
            _ => return,
        }
        self.relist();
    }

    /// Whether `button` is the choice in force.
    fn is_on(&self, button: BookButton) -> bool {
        match button {
            BookButton::Tab(tab) => tab == self.tab,
            BookButton::Army(army) => army == self.army,
            BookButton::Filter(filter) => filter == self.filter,
            BookButton::Entry(at) => at == self.selected,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BookButton {
    /// On the main menu.
    Open,
    Close,
    Tab(Tab),
    Army(Faction),
    Filter(RoleFilter),
    Entry(usize),
    ClearSearch,
    Up,
    Down,
}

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
            .add_systems(Startup, spawn_book)
            .add_systems(
                Update,
                (close_book_on_escape, press_book_buttons, type_search, show_book)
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

/// Escape closes the book and not the War Room under it. A player's card over both goes first.
fn close_book_on_escape(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    cards: Option<Res<crate::player_cards::PlayerCardRegistry>>,
    mut book: ResMut<Encyclopedia>,
) {
    let covered = cards.is_some_and(|cards| cards.inspected_player.is_some());
    if book.open && !covered && keys.just_pressed(KeyCode::Escape) {
        book.open = false;
        keys.clear_just_pressed(KeyCode::Escape);
    }
}

#[allow(clippy::too_many_arguments)]
fn press_book_buttons(
    pressed: Query<(&Interaction, &BookButton), Changed<Interaction>>,
    mut wheel: EventReader<MouseWheel>,
    lobby: Option<Res<LobbyState>>,
    online: Option<Res<OnlineState>>,
    sim: Option<Res<SimResource>>,
    mut cards: Query<(&Interaction, &mut ScrollPosition), With<DetailCard>>,
    mut book: ResMut<Encyclopedia>,
) {
    let turned: f32 = wheel.read().map(|e| e.y).sum();
    let on_menu = lobby.is_none_or(|l| l.open && !l.loading_visible);
    let Some(sim) = sim else { return };
    let clicked = pressed.iter().find(|(i, _)| **i == Interaction::Pressed).map(|(_, b)| *b);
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
    if clicked.is_none() && turned == 0.0 {
        return;
    }
    let count = book.count(&sim.world.stats);
    if let Some(button) = clicked {
        book.press(button, count);
    }
    if let Some((_, mut card)) = cards.iter_mut().find(|(over, _)| turned != 0.0 && **over != Interaction::None) {
        // The layout stops it at the last line.
        card.offset_y = (card.offset_y - turned.signum() * CARD_NOTCH).max(0.0);
    } else if turned != 0.0 {
        book.scroll_by(-(turned.signum() as i32) * 3, count);
    }
}

fn type_search(
    mut typed: EventReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    online: Option<Res<OnlineState>>,
    mut book: ResMut<Encyclopedia>,
) {
    let shortcut = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft]);
    // A field of the War Room under the floating window has the keys.
    let taken = online.is_some_and(|online| online.social.typing.is_some());
    for event in typed.read() {
        if book.open && !taken && event.state.is_pressed() && !shortcut {
            book.type_key(&event.logical_key);
        }
    }
}

fn button_colors(book: &Encyclopedia, button: BookButton) -> (Color, Color) {
    if book.is_on(button) { (BRASS_DIM, GO_EDGE) } else { (ROW_BG, BRASS) }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn show_book(
    mut commands: Commands,
    book: Res<Encyclopedia>,
    sim: Option<Res<SimResource>>,
    icons: Option<Res<UiIconBank>>,
    mut screens: Query<(&mut Node, &mut BackgroundColor, &mut FocusPolicy), (With<BookScreen>, Without<BookButton>)>,
    mut bodies: Query<&mut Node, (With<BookBody>, Without<BookScreen>)>,
    slates: Query<Entity, With<BookSlate>>,
    mut buttons: Query<(&BookButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut shown: Local<Option<Encyclopedia>>,
    mut targets: Local<Option<Targets>>,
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
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let (fill, border) = button_colors(&book, *kind);
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
    let Some(sim) = sim else { return };
    if !book.open {
        // Read anew when it opens: a mod may have changed the numbers.
        (*shown, *targets) = (None, None);
        return;
    }
    if shown.as_ref() == Some(&*book) {
        return;
    }
    let Ok(slate) = slates.get_single() else { return };
    let stats = &sim.world.stats;
    let targets = targets.get_or_insert_with(|| Targets::of(stats));
    commands.entity(slate).despawn_descendants().with_children(|p| spawn_page(p, &book, stats, targets, icons.as_deref()));
    *shown = Some(book.clone());
}

fn spawn_page(p: &mut ChildBuilder, book: &Encyclopedia, stats: &ArmyStatsDb, targets: &Targets, icons: Option<&UiIconBank>) {
    let choice = |r: &mut ChildBuilder, kind: BookButton, label: &str, width: Val, height: f32, size: f32| {
        let (fill, edge) = button_colors(book, kind);
        button(r, kind, label, (), width, height, size, fill, edge);
    };
    p.spawn(Node { align_items: AlignItems::Center, flex_shrink: 0.0, ..row(10.0) }).with_children(|r| {
        text(r, "ENCYCLOPEDIA", 24.0, MILITARY_BRASS, None, ());
        choice(r, BookButton::Tab(Tab::Units), "UNITS", Val::Px(130.0), 36.0, 16.0);
        choice(r, BookButton::Tab(Tab::Commanders), "COMMANDERS", Val::Px(150.0), 36.0, 16.0);
        r.spawn(Node { flex_grow: 1.0, ..default() });
        let source = if stats.rgds_loaded == 0 {
            ("Company of Heroes 2 not found: offline estimates", MILITARY_BRASS)
        } else {
            ("Read from your installed game", MUTED)
        };
        text(r, source.0, 13.0, source.1, None, ());
        choice(r, BookButton::Close, "CLOSE", Val::Px(110.0), 36.0, 15.0);
    });
    p.spawn(Node { flex_shrink: 0.0, ..row(8.0) }).with_children(|r| {
        for (army, label) in ARMIES {
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..default() }).with_children(|cell| {
                choice(cell, BookButton::Army(army), label, Val::Percent(100.0), 36.0, 15.0);
            });
        }
    });
    let units = if book.tab == Tab::Units { book.units(stats) } else { Vec::new() };
    let commanders = if book.tab == Tab::Commanders { book.commanders() } else { Vec::new() };
    let names: Vec<&str> = match book.tab {
        Tab::Units => units.iter().map(|u| u.display_name.as_str()).collect(),
        Tab::Commanders => commanders.iter().map(|c| c.name).collect(),
    };
    p.spawn(Node {
        flex_direction: FlexDirection::Row,
        column_gap: Val::Px(12.0),
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        ..default()
    })
    .with_children(|r| {
        r.spawn(Node { width: Val::Px(320.0), flex_shrink: 0.0, ..column(6.0) }).with_children(|list| {
            if book.tab == Tab::Units {
                for pair in RoleFilter::ALL.chunks(2) {
                    list.spawn(Node { flex_shrink: 0.0, ..row(6.0) }).with_children(|line| {
                        for filter in pair {
                            let kind = BookButton::Filter(*filter);
                            choice(line, kind, filter.label(), Val::Px(157.0), 26.0, 12.0);
                        }
                    });
                }
            }
            spawn_search(list, book);
            spawn_list(list, book, &names);
        });
        r.spawn((
            DetailCard,
            Interaction::default(),
            ScrollPosition::default(),
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                padding: UiRect::all(Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.5)),
                overflow: Overflow::scroll_y(),
                ..column(10.0)
            },
            crate::ui_chrome::NoChrome,
            BackgroundColor(PANEL_BG),
            BorderColor(STEEL_EDGE),
        ))
        .with_children(|card| match (units.get(book.selected), commanders.get(book.selected)) {
            (Some(unit), _) => spawn_unit_card(card, &unit_card(unit, targets)),
            (_, Some(commander)) => spawn_commander_card(card, stats, commander, icons),
            _ => text(card, "Nothing here goes by that name.", 16.0, MUTED, None, ()),
        });
    });
}

fn spawn_search(list: &mut ChildBuilder, book: &Encyclopedia) {
    list.spawn(Node { flex_shrink: 0.0, ..row(6.0) }).with_children(|r| {
        r.spawn((
            Node {
                width: Val::Px(250.0),
                height: Val::Px(28.0),
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(FIELD_BG),
            BorderColor(STEEL_EDGE),
        ))
        .with_children(|field| {
            if book.search.is_empty() {
                text(field, "Type a name to search", 13.0, MUTED, None, ());
            } else {
                text(field, &format!("{}_", book.search), 13.0, PAPER, None, ());
            }
        });
        let (fill, edge) = button_colors(book, BookButton::ClearSearch);
        button(r, BookButton::ClearSearch, "CLEAR", (), Val::Px(64.0), 28.0, 12.0, fill, edge);
    });
}

fn spawn_list(list: &mut ChildBuilder, book: &Encyclopedia, names: &[&str]) {
    list.spawn(Node { flex_grow: 1.0, ..column(3.0) }).with_children(|rows| {
        for (at, name) in names.iter().enumerate().skip(book.scroll).take(book.rows()) {
            let kind = BookButton::Entry(at);
            let (fill, edge) = button_colors(book, kind);
            button(rows, kind, &clip_chars(name, 40), (), Val::Px(320.0), 26.0, 13.0, fill, edge);
        }
    });
    list.spawn(Node { align_items: AlignItems::Center, flex_shrink: 0.0, ..row(8.0) }).with_children(|r| {
        let last = (book.scroll + book.rows()).min(names.len());
        let first = if names.is_empty() { 0 } else { book.scroll + 1 };
        for (kind, label) in [(BookButton::Up, "UP"), (BookButton::Down, "DOWN")] {
            let (fill, edge) = button_colors(book, kind);
            button(r, kind, label, (), Val::Px(70.0), 26.0, 12.0, fill, edge);
        }
        text(r, &format!("{first}-{last} of {}", names.len()), 13.0, MUTED, None, ());
    });
}

fn heading(p: &mut ChildBuilder, label: &str) {
    text(p, label, 14.0, MILITARY_BRASS, None, ());
}

fn spawn_unit_card(card: &mut ChildBuilder, unit: &UnitCard) {
    text(card, &unit.name, 22.0, PAPER, None, ());
    if !unit.brief.is_empty() {
        text(card, &clip_chars(&unit.brief, 190), 13.0, MUTED, None, ());
    }
    for facts in unit.facts.chunks(4) {
        card.spawn(Node { flex_shrink: 0.0, ..row(8.0) }).with_children(|r| {
            for (label, value) in facts {
                r.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                        border: UiRect::left(Val::Px(3.0)),
                        ..column(1.0)
                    },
                    BackgroundColor(ROW_BG),
                    BorderColor(BRASS),
                    crate::ui_chrome::NoChrome,
                ))
                .with_children(|cell| {
                    text(cell, label, 11.0, MUTED, None, ());
                    text(cell, value, 16.0, PAPER, None, ());
                });
            }
        });
    }
    card.spawn(Node { align_items: AlignItems::FlexStart, flex_shrink: 0.0, ..row(20.0) }).with_children(|r| {
        let half = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(4.0) };
        r.spawn(half()).with_children(|c| spawn_dps_chart(c, unit));
        r.spawn(half()).with_children(|c| spawn_penetration(c, unit));
    });
    heading(card, "VETERANCY");
    if unit.vet.is_empty() {
        text(card, "This unit gains no veterancy.", 13.0, MUTED, None, ());
    }
    for (rank, line) in &unit.vet {
        card.spawn(Node { align_items: AlignItems::FlexStart, flex_shrink: 0.0, ..row(8.0) }).with_children(|r| {
            text(r, &format!("VET {rank}"), 13.0, BRASS, Some(46.0), ());
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(0.0) })
                .with_children(|c| text(c, line, 13.0, PAPER, None, ()));
        });
    }
}

/// Longest bar, px.
const BAR_W: f32 = 200.0;

fn spawn_dps_chart(c: &mut ChildBuilder, unit: &UnitCard) {
    heading(c, "DAMAGE A SECOND OVER RANGE");
    if let Some(area) = &unit.area {
        text(c, area, 13.0, PAPER, None, ());
        return;
    }
    // One scale for both targets, so that the bars compare.
    let most = unit.dps.iter().flat_map(|g| g.dps).fold(0.0f32, f32::max).max(0.01);
    for group in &unit.dps {
        text(c, group.title, 11.0, MUTED, None, ());
        for (band, dps) in group.dps.iter().enumerate() {
            c.spawn(Node { align_items: AlignItems::Center, flex_shrink: 0.0, ..row(6.0) }).with_children(|r| {
                let label = format!("{} {} m", BANDS[band], number(unit.distances[band]));
                text(r, &label, 12.0, PAPER, Some(74.0), ());
                r.spawn((
                    Node { width: Val::Px(BAR_W), height: Val::Px(12.0), flex_shrink: 1.0, ..default() },
                    BackgroundColor(FIELD_BG),
                ))
                .with_children(|track| {
                    let share = (dps / most).clamp(0.0, 1.0);
                    track.spawn((
                        DpsBar,
                        Node { width: Val::Percent(share * 100.0), height: Val::Percent(100.0), ..default() },
                        BackgroundColor(MILITARY_BRASS),
                    ));
                });
                text(r, &format!("{dps:.1}"), 12.0, PAPER, Some(44.0), ());
            });
        }
    }
    text(c, "Whole squad as it arrives, standing still, no cover.", 11.0, MUTED, None, ());
}

fn spawn_penetration(c: &mut ChildBuilder, unit: &UnitCard) {
    heading(c, "PENETRATION AGAINST ARMOR");
    let cell = |r: &mut ChildBuilder, line: &str, color| text(r, line, 12.0, color, Some(62.0), ());
    c.spawn(Node { flex_shrink: 0.0, ..row(6.0) }).with_children(|r| {
        text(r, "Front armor", 12.0, MUTED, Some(150.0), ());
        for band in BANDS {
            cell(r, band, MUTED);
        }
    });
    for row_ in &unit.pens {
        c.spawn(Node { flex_shrink: 0.0, ..row(6.0) }).with_children(|r| {
            text(r, &format!("{} ({})", row_.label, number(row_.armor)), 12.0, PAPER, Some(150.0), ());
            for chance in row_.chance {
                let retail = match Health::of(chance, 0.66, 0.33) {
                    Health::Good => Color::srgb(0.52, 0.86, 0.46),
                    Health::Hurt => Color::srgb(0.96, 0.82, 0.36),
                    Health::Critical => Color::srgb(0.96, 0.48, 0.40),
                };
                cell(r, &format!("{:.0}%", chance * 100.0), Health::of(chance, 0.66, 0.33).color(retail));
            }
        });
    }
    if let Some(worst) = unit.pens.last() {
        let line = format!(
            "Expect {} of 10 far shots to bounce off {}.",
            ((1.0 - worst.chance[2]) * 10.0).round(),
            worst.label.to_lowercase()
        );
        text(c, &line, 12.0, PAPER, None, ());
    }
    text(c, "Armor values are the median of each class in the loaded data.", 11.0, MUTED, None, ());
}

fn spawn_commander_card(card: &mut ChildBuilder, stats: &ArmyStatsDb, commander: &RetailCommander, icons: Option<&UiIconBank>) {
    let picture = |p: &mut ChildBuilder, name: &str, size: f32| {
        if let Some(image) = icons.filter(|_| !name.is_empty()).and_then(|bank| bank.get(name)) {
            p.spawn((
                ImageNode::new(image),
                Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, ..default() },
                PickingBehavior::IGNORE,
            ));
        }
    };
    card.spawn(Node { align_items: AlignItems::Center, flex_shrink: 0.0, ..row(12.0) }).with_children(|r| {
        picture(r, commander.portrait_icon, 64.0);
        text(r, commander.name, 22.0, PAPER, None, ());
    });
    heading(card, "COMMAND POINT LADDER");
    for ability in ability_ladder(stats, commander) {
        card.spawn((
            Node {
                align_items: AlignItems::FlexStart,
                flex_shrink: 0.0,
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::left(Val::Px(3.0)),
                ..row(12.0)
            },
            BackgroundColor(ROW_BG),
            BorderColor(BRASS),
            crate::ui_chrome::NoChrome,
        ))
        .with_children(|r| {
            let cp = ability.cp.map_or_else(|| "? CP".into(), |cp| format!("{cp} CP"));
            text(r, &cp, 18.0, MILITARY_BRASS, Some(56.0), ());
            picture(r, &ability.icon, 44.0);
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(3.0) }).with_children(|c| {
                text(c, &ability.name, 16.0, PAPER, None, ());
                if !ability.terms.is_empty() {
                    text(c, &ability.terms, 12.0, BRASS, None, ());
                }
                text(c, &clip_chars(&ability.description, 260), 12.0, MUTED, None, ());
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use poz2_sim::combat::weapon_cycle::fielded_cyclic_dps;

    use super::*;
    use crate::ui_chrome::{NoChrome, Plate};
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, plate_of, rect_of, ui_app, with};

    /// The numbers of the player's install, or `None` on a machine without the game.
    fn live() -> Option<&'static ArmyStatsDb> {
        static LIVE: LazyLock<Option<ArmyStatsDb>> = LazyLock::new(|| {
            let db = ArmyStatsDb::load_from_vfs(&crate::british_model_tests::live_vfs()?);
            (db.rgds_loaded > 0).then_some(db)
        });
        LIVE.as_ref()
    }

    /// The offline estimates, and the install's data when there is one.
    fn databases() -> Vec<ArmyStatsDb> {
        [ArmyStatsDb::defaults()].into_iter().chain(live().cloned()).collect()
    }

    /// A made-up gun with numbers that are easy to follow.
    fn gun(stats: &ArmyStatsDb) -> WeaponStats {
        let mut w = stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).weapon.clone();
        (w.damage, w.is_mortar, w.deflection_damage_multiplier) = (10.0, false, 0.0);
        w
    }

    #[test]
    fn every_army_lists_its_units_with_and_without_the_game() {
        for stats in databases() {
            for (army, label) in ARMIES {
                let units = army_units(&stats, army);
                assert!(units.len() >= 10, "{label}: {}", units.len());
                let names: std::collections::HashSet<_> = units.iter().map(|u| u.display_name.to_lowercase()).collect();
                assert_eq!(names.len(), units.len(), "{label}: a name twice");
                for filter in RoleFilter::ALL {
                    assert!(units.iter().any(|u| filter.holds(u)), "{label}: no {}", filter.label());
                }
                for unit in &units {
                    let kinds = RoleFilter::ALL[1..].iter().filter(|f| f.holds(unit)).count();
                    assert!(kinds >= 1, "{label}: {} is under no filter", unit.display_name);
                }
            }
        }
    }

    /// The card repeats the loaded blueprint, whatever it says.
    #[test]
    fn a_card_reads_the_loaded_numbers() {
        for stats in databases() {
            let targets = Targets::of(&stats);
            for (army, _) in ARMIES {
                for unit in army_units(&stats, army) {
                    let card = unit_card(&unit, &targets);
                    let fact = |label: &str| card.facts.iter().find(|(l, _)| *l == label).unwrap().1.clone();
                    assert_eq!(fact("HP PER MODEL"), number(unit.hp_per_model));
                    assert_eq!(fact("SQUAD HP"), number(unit.hp_per_model * unit.models as f32));
                    assert_eq!(fact("MODELS"), unit.models.to_string());
                    assert_eq!(fact("POPULATION"), unit.popcap.to_string());
                    assert!(fact("ARMOR FRONT / REAR").starts_with(&number(unit.armor_front)));
                    assert!(fact("WEAPON RANGE").starts_with(&number(unit.weapon.range_far)));
                    assert!(card.dps.iter().flat_map(|g| g.dps).all(|d| d.is_finite() && d >= 0.0), "{}", card.name);
                    assert!(card.pens.iter().flat_map(|p| p.chance).all(|c| (0.0..=1.0).contains(&c)), "{}", card.name);
                    assert!(card.vet.iter().all(|(rank, line)| (1..=5).contains(rank) && !line.is_empty()));
                }
            }
        }
    }

    /// Change the database (a mod, a patch) and the window says something else.
    #[test]
    fn nothing_is_written_down_in_the_window() {
        let mut stats = ArmyStatsDb::defaults();
        let before = army_units(&stats, Faction::Soviet);
        for unit in stats.extended_roster.values_mut() {
            unit.hp_per_model = 1234.0;
        }
        let after = army_units(&stats, Faction::Soviet);
        assert!(before.iter().all(|u| u.hp_per_model != 1234.0));
        let targets = Targets::of(&stats);
        assert!(after.iter().any(|u| unit_card(u, &targets).facts[0].1 == "1234"));
    }

    #[test]
    fn the_install_supplies_descriptions_veterancy_and_call_ins() {
        let Some(stats) = live() else { return };
        let targets = Targets::of(stats);
        assert_eq!(targets.armor.len(), 3);
        assert!(targets.armor.windows(2).all(|w| w[0].1 < w[1].1), "each class is thicker: {:?}", targets.armor);
        for (army, label) in ARMIES {
            let cards: Vec<_> = army_units(stats, army).iter().map(|u| unit_card(u, &targets)).collect();
            assert!(cards.iter().filter(|c| c.vet.len() >= 3).count() * 2 > cards.len(), "{label}: veterancy");
            assert!(cards.iter().filter(|c| !c.brief.is_empty()).count() * 2 > cards.len(), "{label}: descriptions");
            let known = |c: &&&RetailCommander| ability_ladder(stats, c).iter().all(|a| a.cp.is_some());
            let commanders = army.commander_roster();
            let full = commanders.iter().filter(known).count();
            assert!(full * 10 >= commanders.len() * 9, "{label}: {full} of {} ladders", commanders.len());
        }
        assert!(ArmyStatsDb::defaults().rgds_loaded == 0 && stats.rgds_loaded > 0);
    }

    #[test]
    fn damage_follows_hits_and_penetration() {
        let stats = ArmyStatsDb::defaults();
        let mut w = gun(&stats);
        let near = fielded_band_distance(&w, 0);
        let bare = fielded_dps_against(&w, near, 1.0, 0.0);
        assert!((bare - fielded_cyclic_dps(&w, near)).abs() < 1e-3, "the sim's own figure");

        let pen = w.interp_penetration(near);
        assert!((fielded_dps_against(&w, near, 1.0, pen * 4.0) - bare * 0.25).abs() < 1e-3, "three of four bounce");
        w.deflection_damage_multiplier = 0.5;
        assert!((fielded_dps_against(&w, near, 1.0, pen * 4.0) - bare * 0.625).abs() < 1e-3, "and do half their damage");

        let accuracy = w.interp_accuracy(near);
        assert!((fielded_dps_against(&w, near, 0.5, 0.0) - bare * 0.5).abs() < 1e-3);
        let sure = fielded_dps_against(&w, near, 1000.0, 0.0);
        assert!((sure - bare / accuracy.min(1.0)).abs() < 1e-2, "no more than every shot hits");
        assert_eq!(fielded_dps_against(&w, w.range_far + 1.0, 1.0, 0.0), 0.0, "out of range");
        // PT-28: the Shock Troops' PPSh-41 promised 0.7 a second against a Panzer IV.
        let mut ppsh = gun(&stats);
        (ppsh.pen_near, ppsh.pen_mid, ppsh.pen_far) = (1.0, 1.0, 1.0);
        assert_eq!(fielded_dps_against(&ppsh, near, 1.0, 180.0), 0.0);
        w.is_mortar = true;
        assert_eq!(fielded_dps_against(&w, near, 1.0, 0.0), 0.0, "aims at ground");
    }

    #[test]
    fn penetration_is_a_chance() {
        assert_eq!(penetration_ratio(50.0, 200.0), 0.25);
        assert_eq!(penetration_ratio(300.0, 200.0), 1.0);
        assert_eq!(penetration_ratio(0.0, 0.0), 1.0);
        // PT-28: a pistol round (penetration 1) has no share at all of a medium tank's plate.
        assert_eq!(penetration_ratio(1.0, 180.0), 0.0);
        assert_eq!(median(vec![9.0, 1.0, f32::NAN, 5.0]), Some(5.0));
        assert_eq!(median(Vec::new()), None);
    }

    #[test]
    fn veterancy_is_told_in_words() {
        let stats = ArmyStatsDb::defaults();
        let unit = stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry);
        let mut rank = unit.vet_ranks.first().cloned().unwrap_or_default();
        (rank.accuracy_mult, rank.received_accuracy_mult, rank.bonus_hp) = (1.4, 0.75, 80.0);
        let line = vet_line(&rank);
        for part in ["+40% accuracy", "-25% hits taken", "+80 HP"] {
            assert!(line.contains(part), "{line}");
        }
    }

    #[test]
    fn ladders_climb() {
        for stats in databases() {
            for (army, label) in ARMIES {
                let commanders = army.commander_roster();
                assert!(!commanders.is_empty(), "{label}");
                for commander in commanders {
                    let ladder = ability_ladder(&stats, commander);
                    assert_eq!(ladder.len(), commander.abilities.len(), "{}", commander.name);
                    let steps: Vec<u32> = ladder.iter().map(|a| a.cp.unwrap_or(u32::MAX)).collect();
                    assert!(steps.is_sorted(), "{}: {steps:?}", commander.name);
                    assert!(ladder.iter().all(|a| !a.name.trim().is_empty() && !a.description.contains('\n')));
                }
            }
        }
    }

    #[test]
    fn the_search_finds_words_in_any_order_and_case() {
        assert!(matches_search("Panzer IV Command Tank", "tank pan"));
        assert!(matches_search("Conscripts", ""));
        assert!(!matches_search("Conscripts", "guards"));
        let stats = ArmyStatsDb::defaults();
        let mut book = Encyclopedia::default();
        let name = book.units(&stats)[3].display_name.clone();
        (book.selected, book.scroll) = (7, 2);
        for c in name.chars() {
            book.type_key(&if c == ' ' { Key::Space } else { Key::Character(c.to_string().into()) });
        }
        if name.chars().count() <= SEARCH_CHARS {
            assert_eq!(book.search, name);
        }
        assert_eq!((book.selected, book.scroll), (0, 0), "a new list starts at its top");
        assert!(book.units(&stats).iter().any(|u| u.display_name == name));
        book.type_key(&Key::Backspace);
        assert!(book.search.chars().count() < name.chars().count());
        for _ in 0..100 {
            book.type_key(&Key::Character("m".into()));
        }
        assert_eq!(book.search.chars().count(), SEARCH_CHARS);
        assert_eq!(book.count(&stats), 0);
        book.press(BookButton::ClearSearch, 0);
        assert!(book.count(&stats) > 0);
    }

    #[test]
    fn the_list_scrolls_no_further_than_its_end() {
        let mut book = Encyclopedia::default();
        book.press(BookButton::Down, LIST_ROWS + 4);
        assert_eq!(book.scroll, 4);
        book.press(BookButton::Up, LIST_ROWS + 4);
        assert_eq!(book.scroll, 0);
        book.press(BookButton::Down, 3);
        assert_eq!(book.scroll, 0);
    }

    // ---------------------------------------------------------------------- the window

    fn book_app(w: f32, h: f32, stats: ArmyStatsDb) -> App {
        let mut app = ui_app(w, h);
        let mut world = poz2_sim::SimWorld::from_map_with_stats(crate::fog::tests::flat_map(), stats, 1);
        world.squads.clear();
        app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world))
            .insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .add_plugins(EncyclopediaPlugin);
        settle(&mut app);
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..5 {
            app.update();
        }
    }

    fn turn_to(app: &mut App, change: impl FnOnce(&mut Encyclopedia)) {
        change(&mut app.world_mut().resource_mut::<Encyclopedia>());
        settle(app);
    }

    fn on_screen(app: &mut App) -> bool {
        let body = with::<BookBody>(app)[0];
        rect_of(app.world(), body).is_some()
    }

    fn click(app: &mut App, want: BookButton) {
        let found = with::<BookButton>(app).into_iter().find(|e| app.world().get::<BookButton>(*e) == Some(&want)).unwrap();
        assert!(rect_of(app.world(), found).is_some(), "{want:?} is on screen");
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        if let Ok(mut button) = app.world_mut().get_entity_mut(found) {
            button.insert(Interaction::None);
        }
        settle(app);
    }

    fn lines(app: &mut App) -> Vec<String> {
        let texts = with::<Text>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some()).collect::<Vec<_>>();
        texts.into_iter().map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect()
    }

    /// Everything stays inside the window, no caption is cut and no button lies on another.
    fn check_page(app: &mut App, w: f32, h: f32, what: &str) {
        let k = app.world().resource::<UiScale>().0;
        let body = with::<BookBody>(app)[0];
        let page = rect_of(app.world(), body).expect("the window shows");
        assert!(page.min.x >= 0.0 && page.min.y >= 0.0 && page.max.x <= w / k && page.max.y <= h / k, "{what}: {page:?}");
        let mut boxes: Vec<Rect> = Vec::new();
        for e in with::<Button>(app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            assert!(page.contains(rect.min) && page.contains(rect.max), "{what}: {rect:?} leaves {page:?}");
            assert!(boxes.iter().all(|b| !overlap(*b, rect)), "{what}: {rect:?} on another button");
            boxes.push(rect);
        }
        for e in with::<Text>(app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            let line = &app.world().get::<Text>(e).unwrap().0;
            assert!(page.contains(rect.min) && page.contains(rect.max), "{what}: {line:?} {rect:?} leaves {page:?}");
        }
        assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
        assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
    }

    #[test]
    fn the_longest_pages_fit_every_window() {
        for stats in databases() {
            let targets = Targets::of(&stats);
            // Per army the fullest card: what veterancy and the description take up.
            let longest = |army: Faction| {
                let weigh = |u: &UnitBlueprintStats| {
                    let card = unit_card(u, &targets);
                    card.brief.chars().count().min(190) + card.vet.iter().map(|v| 60 + v.1.chars().count()).sum::<usize>()
                };
                let units = army_units(&stats, army);
                (0..units.len()).max_by_key(|&i| weigh(&units[i])).unwrap()
            };
            let wordy = |army: Faction| {
                let commanders = army.commander_roster();
                let weigh = |c: &RetailCommander| {
                    ability_ladder(&stats, c).iter().map(|a| a.description.chars().count().min(260)).sum::<usize>()
                };
                (0..commanders.len()).max_by_key(|&i| weigh(commanders[i])).unwrap()
            };
            for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
                let mut app = book_app(w, h, stats.clone());
                assert!(!on_screen(&mut app));
                for (army, label) in ARMIES {
                    for (tab, at) in [(Tab::Units, longest(army)), (Tab::Commanders, wordy(army))] {
                        turn_to(&mut app, |b| {
                            (b.open, b.tab, b.army, b.selected) = (true, tab, army, at);
                        });
                        check_page(&mut app, w, h, &format!("{w}x{h} {label} {tab:?} {at} live: {}", stats.rgds_loaded > 0));
                    }
                }
            }
        }
    }

    /// Over a War Room or a search it is a smaller window, everything in it in its place, and a
    /// card too long for it can be read by turning the wheel over it. The screen behind stays
    /// lit, and Escape closes the book alone.
    #[test]
    fn it_floats_over_a_search() {
        let stats = ArmyStatsDb::defaults();
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut app = book_app(w, h, stats.clone());
            let mut online = OnlineState::default();
            online.automatch_open = true;
            app.insert_resource(online);
            app.world_mut().spawn((Button, BookButton::Open, Node { width: Val::Px(9.0), height: Val::Px(9.0), ..default() }));
            settle(&mut app);
            click(&mut app, BookButton::Open);
            assert!(app.world().resource::<Encyclopedia>().floats());
            let body = with::<BookBody>(&mut app)[0];
            let body = rect_of(app.world(), body).unwrap();
            let k = app.world().resource::<UiScale>().0;
            assert!(body.width() * body.height() < 0.62 * (w / k) * (h / k), "{w}x{h}: {body:?} leaves the War Room in view");
            let screen = with::<BookScreen>(&mut app)[0];
            assert_eq!(app.world().get::<BackgroundColor>(screen).unwrap().0, Color::NONE);
            assert_eq!(app.world().get::<FocusPolicy>(screen), Some(&FocusPolicy::Pass));
            for tab in [Tab::Units, Tab::Commanders] {
                turn_to(&mut app, |b| (b.tab, b.selected) = (tab, 0));
                let (page, card) = (with::<BookSlate>(&mut app)[0], with::<DetailCard>(&mut app)[0]);
                let (page, card) = (rect_of(app.world(), page).unwrap(), rect_of(app.world(), card).unwrap());
                assert!(page.contains(card.min) && page.contains(card.max), "{w}x{h}: {card:?}");
                for e in with::<Button>(&mut app) {
                    let Some(rect) = rect_of(app.world(), e).filter(|r| r.width() > 10.0) else { continue };
                    assert!(page.contains(rect.min) && page.contains(rect.max), "{w}x{h} {tab:?}: {rect:?} in {page:?}");
                }
            }
            let card = with::<DetailCard>(&mut app)[0];
            app.world_mut().entity_mut(card).insert(Interaction::Hovered);
            app.world_mut().send_event(MouseWheel {
                unit: bevy::input::mouse::MouseScrollUnit::Line,
                x: 0.0,
                y: -1.0,
                window: Entity::PLACEHOLDER,
            });
            app.world_mut().run_schedule(Update);
            assert_eq!(app.world().resource::<Encyclopedia>().scroll, 0, "the list stays");
            assert_eq!(app.world().get::<ScrollPosition>(card).unwrap().offset_y, CARD_NOTCH);
            crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
            assert!(!on_screen(&mut app) && app.world().resource::<OnlineState>().automatch_open);
            // From the bare menu it is the whole window.
            app.insert_resource(OnlineState::default());
            click(&mut app, BookButton::Open);
            assert!(on_screen(&mut app) && !app.world().resource::<Encyclopedia>().floats());
        }
    }

    /// The steel plates have a bright centre seam: stretched behind the unit card it was a
    /// white stripe down the text. The riveted frame stays, round a plain dark slate.
    #[test]
    fn no_steel_plate_lies_behind_the_page() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let mut app = book_app(w, h, ArmyStatsDb::defaults());
            for tab in [Tab::Units, Tab::Commanders] {
                turn_to(&mut app, |b| (b.open, b.tab, b.selected) = (true, tab, 0));
                let (body, slate, card) =
                    (with::<BookBody>(&mut app)[0], with::<BookSlate>(&mut app)[0], with::<DetailCard>(&mut app)[0]);
                assert_eq!(plate_of(&app, body), Some(Plate::Window), "the riveted frame");
                let rect = |app: &App, e| rect_of(app.world(), e).expect("on screen");
                let (frame, sheet) = (rect(&app, body), rect(&app, slate));
                for gap in [sheet.min - frame.min, frame.max - sheet.max] {
                    assert!(gap.min_element() >= BOOK_FRAME_PX, "{w}x{h}: the frame shows on every side: {gap}");
                }
                for (what, e) in [("the slate", slate), ("the card", card)] {
                    let world = app.world();
                    assert!(world.get::<NoChrome>(e).is_some() && world.get::<ImageNode>(e).is_none(), "{what}");
                    let fill = world.get::<BackgroundColor>(e).unwrap().0.to_srgba();
                    assert!(fill.red.max(fill.green).max(fill.blue) < 0.2, "{what} is dark: {fill:?}");
                }
                let fill = app.world().get::<BackgroundColor>(slate).unwrap().0;
                assert!(fill.alpha() > 0.95, "the slate hides the seam");
                // Whatever text there is, no large plate lies between it and the slate.
                for text in with::<Text>(&mut app) {
                    let mut up = app.world().get::<Parent>(text).map(|p| p.get());
                    while let Some(e) = up.filter(|e| *e != body) {
                        assert!(!matches!(plate_of(&app, e), Some(Plate::Window | Plate::Panel)), "{w}x{h} {tab:?}");
                        up = app.world().get::<Parent>(e).map(|p| p.get());
                    }
                }
            }
        }
    }

    #[test]
    fn it_is_browsed_with_clicks() {
        let stats = ArmyStatsDb::defaults();
        let mut app = book_app(1920.0, 1080.0, stats.clone());
        turn_to(&mut app, |b| b.open = true);
        assert!(lines(&mut app).iter().any(|l| l.contains("offline estimates")), "it says where the numbers are from");

        click(&mut app, BookButton::Army(Faction::Okw));
        click(&mut app, BookButton::Filter(RoleFilter::Tanks));
        let book = app.world().resource::<Encyclopedia>().clone();
        let tanks = book.units(&stats);
        assert!(!tanks.is_empty() && tanks.iter().all(|u| u.role.is_vehicle()));
        click(&mut app, BookButton::Entry(tanks.len().min(LIST_ROWS) - 1));
        let name = &tanks[tanks.len().min(LIST_ROWS) - 1].display_name;
        assert_eq!(lines(&mut app).iter().filter(|l| *l == name).count(), 2, "in the list and on the card");

        click(&mut app, BookButton::Tab(Tab::Commanders));
        let first = Faction::Okw.commander_roster()[0];
        let shown = lines(&mut app);
        assert!(shown.iter().any(|l| l == "COMMAND POINT LADDER") && shown.iter().any(|l| l == first.name));
        click(&mut app, BookButton::Close);
        assert!(!on_screen(&mut app));
    }

    /// The longest bar is the most damage, and the others are to its scale.
    #[test]
    fn the_bars_are_to_scale() {
        let stats = ArmyStatsDb::defaults();
        let mut app = book_app(1920.0, 1080.0, stats.clone());
        let units = army_units(&stats, Faction::Soviet);
        let targets = Targets::of(&stats);
        let at = units.iter().position(|u| unit_card(u, &targets).area.is_none()).unwrap();
        turn_to(&mut app, |b| (b.open, b.selected) = (true, at));
        let dps: Vec<f32> = unit_card(&units[at], &targets).dps.iter().flat_map(|g| g.dps).collect();
        let most = dps.iter().copied().fold(0.0, f32::max);
        let mut bars = app.world_mut().query_filtered::<&Node, With<DpsBar>>();
        let widths: Vec<Val> = bars.iter(app.world()).map(|n| n.width).collect();
        assert_eq!(widths.len(), dps.len());
        for want in dps {
            let near = |v: &Val| matches!(v, Val::Percent(p) if (p - want / most * 100.0).abs() < 0.01);
            assert!(widths.iter().any(near), "{want} of {most}: {widths:?}");
        }
    }

    #[test]
    fn it_opens_from_the_menu_only_and_makes_way_for_a_match() {
        let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
        // The menu's own button, without the rest of the menu.
        app.world_mut().spawn((Button, BookButton::Open, Node { width: Val::Px(9.0), height: Val::Px(9.0), ..default() }));
        settle(&mut app);
        click(&mut app, BookButton::Open);
        assert!(on_screen(&mut app));
        app.world_mut().resource_mut::<LobbyState>().open = false;
        settle(&mut app);
        assert!(!on_screen(&mut app), "a match has started");
        click(&mut app, BookButton::Open);
        assert!(!on_screen(&mut app));

        app.world_mut().resource_mut::<LobbyState>().open = true;
        settle(&mut app);
        click(&mut app, BookButton::Open);
        assert!(on_screen(&mut app));
        crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
        assert!(!on_screen(&mut app));
    }

    #[test]
    fn typing_searches_only_while_it_is_open() {
        let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
        crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
        assert_eq!(app.world().resource::<Encyclopedia>().search, "");
        turn_to(&mut app, |b| b.open = true);
        crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
        assert_eq!(app.world().resource::<Encyclopedia>().search, "x");
    }
}
