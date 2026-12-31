//! How the open window is drawn: its header, the roster at the left, and the sheet of the entry
//! shown. What a unit's own sheet says is in [`super::dossier`].

use std::cell::RefCell;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_sim::Faction;

use crate::gui::{KIT_FALLBACK_ICON, UiIconBank};
use crate::lobby::widgets::{row, text};
use crate::lobby::{BRASS, GO_EDGE, MUTED, PAPER};
use crate::ui_button::Interaction;
use crate::ui_theme::{DarkGround, Face, Skin, ThemedButton, sheet};

use super::catalog::{Article, Catalog, CommanderEntry, EntryId};
use super::pieces::{
    LIT, PLAIN, QUIET, clip_words, grid, heading, line, line_in, link, list_line, picture, press_box, price, priced, tab, wrapping,
};
use super::{
    ARMIES, BookButton, CARD_FOOT, CardButton, Category, DetailCard, Encyclopedia, Nations, RoleFilter, Scope, SearchCaret,
    SearchField, Side, badge, column, crest,
};

/// The page of one moment, and what it is drawn from.
pub(super) struct Page<'a> {
    pub(super) book: &'a Encyclopedia,
    pub(super) catalog: &'a Catalog,
    pub(super) icons: Option<&'a UiIconBank>,
    pub(super) list: &'a [EntryId],
    pub(super) entry: Option<EntryId>,
    /// Where the pictures of the curves go.
    pub(super) images: Option<RefCell<&'a mut Assets<Image>>>,
    /// Where the list of pickups begins, px under the top of the sheet.
    pub(super) pickup_top: f32,
}

/// Width of the roster: in the whole window, and in the floating one.
const RAIL_W: [f32; 2] = [372.0, 300.0];
/// The sheet is no wider than a line of it can be read.
const SHEET_W: f32 = 1440.0;
/// How high a line of the list is.
pub(super) const LIST_LINE: f32 = 29.0;

impl Page<'_> {
    /// One of two measures: for the whole window, and for the floating one.
    pub(super) fn size(&self, whole: f32, floating: f32) -> f32 {
        if self.book.floats { floating } else { whole }
    }

    /// The share of its full size a narrow window leaves.
    fn squeeze(&self) -> f32 {
        f32::from(self.book.squeeze.unwrap_or(100)) / 100.0
    }

    /// How many letters of a name there is room for in one of two columns of the sheet, `inside` it
    /// by so many px.
    pub(super) fn letters(&self, floating: f32, inside: f32) -> usize {
        // Beside the list, and in a column beside the picture and the army; a wide letter.
        const REST: f32 = 462.0;
        const BESIDE: f32 = 76.0;
        const LETTER: f32 = 8.6;
        let sheet = super::HEADER_W * self.squeeze() - REST;
        let room = ((sheet - inside) * 0.49 - BESIDE) / LETTER;
        // Beside the teams of a lobby the window is narrower than where it floats in a match.
        let lost = if self.book.aside.is_some() { (super::FLOATING_SIZE.0 - super::ASIDE_W) * 0.49 / LETTER } else { 0.0 };
        self.size(room.min(40.0), floating - lost) as usize
    }

    fn choice(&self, p: &mut ChildSpawnerCommands, kind: BookButton, label: &str, height: f32, size: f32) {
        tab(p, kind, self.book.is_on(kind), label, height, size);
    }

    pub(super) fn picture(&self, p: &mut ChildSpawnerCommands, name: &str, width: f32, height: f32) {
        picture(p, self.icons, name, width, height);
    }

    /// The icon of an ability or an upgrade, or the stock one for a picture the game lacks.
    pub(super) fn icon(&self, p: &mut ChildSpawnerCommands, name: &str, size: f32) {
        let known = self.icons.is_some_and(|bank| bank.get(name).is_some());
        self.picture(p, if known { name } else { KIT_FALLBACK_ICON }, size, size);
    }

    fn entry_icon(&self, p: &mut ChildSpawnerCommands, id: EntryId, size: f32) {
        match id {
            EntryId::Ability(_) | EntryId::Upgrade(_) | EntryId::Construction(_) => self.icon(p, self.catalog.icon(id), size),
            _ => self.picture(p, self.catalog.icon(id), size, size),
        }
    }

    /// A picture in a thin outline.
    pub(super) fn framed(&self, p: &mut ChildSpawnerCommands, name: &str, width: f32, height: f32) {
        if self.icons.is_none_or(|bank| bank.get(name).is_none()) {
            return;
        }
        let node = Node { border: UiRect::all(Val::Px(1.0)), flex_shrink: 0.0, ..default() };
        p.spawn((Skin::Frame, node, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE)))
            .with_children(|frame| self.picture(frame, name, width, height));
    }

    pub(super) fn spawn(&self, p: &mut ChildSpawnerCommands, offset: f32) {
        self.header(p);
        p.spawn(Node {
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(self.size(34.0, 18.0)),
            margin: UiRect::top(Val::Px(self.size(6.0, 2.0))),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|r| {
            let rail = Node { width: Val::Px(self.size(RAIL_W[0], RAIL_W[1])), flex_shrink: 0.0, ..column(self.size(12.0, 8.0)) };
            r.spawn((DarkGround, rail)).with_children(|rail| {
                self.nations(rail);
                self.search(rail);
                self.filters(rail);
                self.list(rail);
            });
            let side = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), max_width: Val::Px(SHEET_W), min_height: Val::Px(0.0), ..column(0.0) };
            r.spawn(side).with_children(|side| {
                self.ways(side);
                let paper = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), ..column(0.0) };
                sheet(side, Skin::Dossier, paper, (), |paper| {
                    self.dossier(paper, offset);
                    self.menu_over(paper);
                });
            });
        });
    }

    /// The weapon pickups of the unit whose button was pressed, on its own side of a comparison.
    fn menu_over(&self, paper: &mut ChildSpawnerCommands) {
        let Some(side) = self.book.pickups else { return };
        let (id, load) = match (side, self.book.pinned) {
            (Side::Pinned, Some((id, load))) => (id, load),
            _ => (self.entry.unwrap_or(EntryId::Unit(u16::MAX)), self.book.view.load),
        };
        if let Some(unit) = self.catalog.unit(id) {
            self.pickup_menu(paper, &self.pane(side, id, unit, load), side == Side::Shown && self.book.pinned.is_some());
        }
    }

    fn dossier(&self, paper: &mut ChildSpawnerCommands, offset: f32) {
        paper
            .spawn((
                DetailCard,
                ScrollPosition(Vec2::new(0.0, offset)),
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    padding: UiRect { bottom: Val::Px(3.0), ..UiRect::axes(Val::Px(self.size(34.0, 20.0)), Val::Px(self.size(26.0, 16.0))) },
                    overflow: Overflow::scroll_y(),
                    ..column(10.0)
                },
            ))
            .with_children(|card| {
                self.card(card);
                card.spawn(Node { height: Val::Px(CARD_FOOT), flex_shrink: 0.0, ..default() });
            });
    }

    fn header(&self, p: &mut ChildSpawnerCommands) {
        // The way out stays in sight in the narrowest window.
        let whole = |px: f32| px * self.squeeze();
        let (height, size) = (self.size(46.0, 34.0), self.size(whole(21.5), 17.0));
        p.spawn((DarkGround, Node { flex_shrink: 0.0, ..row(self.size(8.0, 4.0)) })).with_children(|r| {
            let title = Node { width: Val::Px(self.size(whole(RAIL_W[0] + 26.0), 172.0)), flex_shrink: 0.0, ..default() };
            r.spawn(title).with_children(|t| line(t, "ENCYCLOPEDIA", self.size(whole(38.0), 25.0), PAPER, Face::Display));
            for category in Category::ALL {
                self.choice(r, BookButton::Category(category), category.label(), height, size);
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            if !self.book.history.is_empty() {
                link(r, BookButton::Back, "BACK", height, size - 2.0);
            }
            match self.book.alone {
                Some(mods) => {
                    let caption = if mods == 0 { "MODS".into() } else { format!("MODS ({mods})") };
                    link(r, BookButton::Mods, &caption, height, size - 2.0);
                    link(r, BookButton::Close, "QUIT", height, size - 2.0);
                }
                None => link(r, BookButton::Close, "CLOSE", height, size - 2.0),
            }
        });
    }

    // ----------------------------------------------------------------------------- roster

    /// A shield for every army there is, then whole sides of them.
    fn nations(&self, p: &mut ChildSpawnerCommands) {
        let shield = self.size(50.0, 38.0);
        // As many as there are armies: they wrap.
        p.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(4.0), ..row(4.0) }).with_children(|r| {
            for (army, label) in ARMIES {
                let kind = BookButton::Nation(army);
                let node = Node {
                    padding: UiRect::axes(Val::Px(self.size(9.0, 7.0)), Val::Px(5.0)),
                    border: UiRect::bottom(Val::Px(3.0)),
                    justify_content: JustifyContent::Center,
                    ..default()
                };
                let look = if self.book.is_on(kind) { LIT } else { PLAIN };
                press_box(r, (kind, crate::lobby::hints::Hint::line(label)), ThemedButton::Crest, look, node, |b| {
                    if picture(b, self.icons, crest(army), shield, shield).is_none() {
                        line(b, badge(army), 17.0, PAPER, Face::Display);
                    }
                });
            }
        });
        p.spawn(row(4.0)).with_children(|r| {
            for (label, nations) in [("ALL ARMIES", Nations::ALL), ("ALLIES", Nations::allies()), ("AXIS", Nations::axis())] {
                self.choice(r, BookButton::Nations(nations), label, 28.0, 16.0);
            }
        });
    }

    fn search(&self, p: &mut ChildSpawnerCommands) {
        let typed = self.book.view.search.as_str();
        p.spawn(row(4.0)).with_children(|r| {
            // Its colours are `paint_search`'s, and so it is no `Button`: those are the theme's.
            r.spawn((
                Interaction::default(),
                BookButton::Search,
                SearchField,
                crate::ui_chrome::NoChrome,
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    height: Val::Px(self.size(38.0, 34.0)),
                    align_items: AlignItems::Center,
                    // Words longer than the box run out at its left, away from the caret.
                    justify_content: JustifyContent::FlexEnd,
                    padding: UiRect::horizontal(Val::Px(10.0)),
                    border: UiRect::bottom(Val::Px(2.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(super::FIELD_REST.0),
                BorderColor::all(super::FIELD_REST.1),
                FocusPolicy::Block,
            ))
            .with_children(|field| {
                let content = Node {
                    min_width: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(1.0),
                    ..default()
                };
                field.spawn((content, Pickable::IGNORE)).with_children(|content| {
                    if !typed.is_empty() {
                        line(content, typed, 15.0, PAPER, Face::Body);
                    }
                    content.spawn((
                        SearchCaret,
                        Node { width: Val::Px(2.0), height: Val::Px(20.0), flex_shrink: 0.0, ..default() },
                        BackgroundColor(Color::NONE),
                        Pickable::IGNORE,
                    ));
                    if typed.is_empty() {
                        line(content, SEARCH_PROMPT, 14.0, MUTED, Face::Body);
                    }
                });
            });
            link(r, BookButton::ClearSearch, "CLEAR", self.size(38.0, 34.0), 16.0);
        });
    }

    fn filters(&self, list: &mut ChildSpawnerCommands) {
        let view = &self.book.view;
        if view.searches() {
            text(list, "Every army and category is searched.", 14.0, MUTED, None, ());
            return;
        }
        let strip = Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(2.0), ..row(2.0) };
        match view.category {
            Category::Units => {
                list.spawn(strip).with_children(|r| {
                    for filter in RoleFilter::ALL {
                        self.choice(r, BookButton::Filter(filter), filter.label(), 27.0, self.size(15.0, 14.0));
                    }
                });
            }
            Category::Commanders | Category::Constructions => {}
            category => {
                list.spawn(strip).with_children(|r| {
                    for scope in Scope::ALL {
                        self.choice(r, BookButton::Scope(scope), scope.label(category), 27.0, 15.0);
                    }
                });
            }
        }
    }

    fn list(&self, list: &mut ChildSpawnerCommands) {
        let view = &self.book.view;
        let mixed = view.searches() || view.nations.count() > 1;
        list.spawn(Node { flex_grow: 1.0, ..column(1.0) }).with_children(|rows| {
            for id in self.list.iter().skip(view.scroll).take(self.book.rows()) {
                let look = if Some(*id) == self.entry { LIT } else { QUIET };
                press_box(rows, BookButton::Entry(*id), ThemedButton::Line, look, list_line(Val::Percent(100.0), LIST_LINE - 1.0), |r| {
                    // Not every entry has a picture; the names stand under each other all the same.
                    r.spawn(Node { width: Val::Px(22.0), height: Val::Px(22.0), flex_shrink: 0.0, ..default() }).with_children(|b| self.entry_icon(b, *id, 22.0));
                    let room = self.size(38.0, 28.0) as usize - if view.searches() { 9 } else { 0 } - if mixed { 4 } else { 0 };
                    line(r, &clip_words(self.catalog.name(*id), room), self.size(17.0, 15.5), PAPER, Face::Strong);
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    if view.searches() {
                        line(r, id.category().badge(), 12.0, MUTED, Face::Strong);
                    }
                    if let Some(army) = self.catalog.army(*id).filter(|_| mixed) {
                        line(r, badge(army), 12.0, MUTED, Face::Strong);
                    }
                });
            }
        });
        // As high with the buttons as without them, so that the list stays where it is.
        list.spawn(Node { height: Val::Px(24.0), ..row(4.0) }).with_children(|r| {
            let count = self.list.len();
            let last = (view.scroll + self.book.rows()).min(count);
            let first = if count == 0 { 0 } else { view.scroll + 1 };
            line_in(r, &format!("{first}-{last} of {count}"), 14.0, MUTED, 110.0, Face::Strong);
            if count > self.book.rows() {
                link(r, BookButton::Up, "UP", 24.0, 16.0);
                link(r, BookButton::Down, "DOWN", 24.0, 16.0);
            }
        });
    }

    // ------------------------------------------------------------------------------ sheet

    /// Over the sheet: how a unit is looked at, and where the numbers are from.
    fn ways(&self, p: &mut ChildSpawnerCommands) {
        let (height, size) = (self.size(38.0, 32.0), self.size(20.0, 17.0));
        p.spawn((DarkGround, Node { flex_shrink: 0.0, padding: UiRect::bottom(Val::Px(self.size(10.0, 6.0))), ..row(4.0) })).with_children(|r| {
            let compares = self.book.pinned.is_some();
            if self.entry.is_some_and(|id| self.catalog.unit(id).is_some()) {
                tab(r, BookButton::Unpin, !compares, "DOSSIER", height, size);
                tab(r, BookButton::Pin, compares, "COMPARE", height, size);
                if compares {
                    link(r, BookButton::Swap, "SWAP SIDES", height, size - 2.0);
                }
            } else {
                r.spawn(Node { height: Val::Px(height), ..default() });
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            let (words, color) = if self.catalog.live {
                ("Read from your installed game", MUTED)
            } else {
                ("Game not found: offline estimates", BRASS)
            };
            line(r, words, 13.0, color, Face::Body);
        });
    }

    fn card(&self, card: &mut ChildSpawnerCommands) {
        let Some(id) = self.entry else {
            text(card, "Nothing here goes by that name.", 18.0, MUTED, None, ());
            return;
        };
        if let Some(unit) = self.catalog.unit(id) {
            let shown = self.pane(Side::Shown, id, unit, self.book.view.load);
            let held = self.book.pinned.and_then(|(id, load)| Some(self.pane(Side::Pinned, id, self.catalog.unit(id)?, load)));
            match held {
                Some(held) => self.comparison(card, &held, &shown),
                None => self.unit(card, &shown),
            }
        } else if let Some(commander) = self.catalog.commander(id) {
            self.commander(card, commander);
        } else if let Some(article) = self.catalog.article(id) {
            self.article(card, id.category(), article);
        }
    }

    /// A line that opens `id`'s own entry.
    fn link(&self, p: &mut ChildSpawnerCommands, id: EntryId, width: Val, inside: f32) {
        press_box(p, CardButton(BookButton::Jump(id)), ThemedButton::Entry, PLAIN, list_line(width, 36.0), |r| {
            self.entry_icon(r, id, 28.0);
            line(r, &clip_words(self.catalog.name(id), self.letters(26.0, inside)), 17.0, PAPER, Face::Strong);
            if let Some(army) = self.catalog.army(id) {
                line(r, badge(army), 12.0, MUTED, Face::Strong);
            }
        });
    }

    pub(super) fn links(&self, p: &mut ChildSpawnerCommands, title: &str, ids: &[EntryId]) {
        if ids.is_empty() {
            return;
        }
        heading(p, title);
        p.spawn(grid()).with_children(|r| ids.iter().for_each(|id| self.link(r, *id, Val::Percent(49.0), 0.0)));
    }

    /// The name of what the sheet is about beside its picture, and whose it is.
    fn title(&self, card: &mut ChildSpawnerCommands, picture: impl FnOnce(&mut ChildSpawnerCommands), army: Faction, name: &str, kind: &str, brief: &str) {
        card.spawn(Node { align_items: AlignItems::FlexStart, ..row(20.0) }).with_children(|r| {
            picture(r);
            r.spawn(Node { row_gap: Val::Px(6.0), ..wrapping() }).with_children(|c| {
                text(c, name, self.size(40.0, 28.0), PAPER, None, ());
                text(c, kind, 16.0, BRASS, None, Face::Strong);
                if !brief.is_empty() {
                    text(c, brief, 15.0, MUTED, None, Face::Body);
                }
            });
            let shield = self.size(84.0, 56.0);
            self.picture(r, crest(army), shield, shield);
        });
    }

    fn commander(&self, card: &mut ChildSpawnerCommands, entry: &CommanderEntry) {
        let commander = entry.commander;
        let px = self.size(112.0, 76.0);
        let portrait = |r: &mut ChildSpawnerCommands| self.framed(r, commander.portrait_icon, px, px);
        self.title(card, portrait, commander.faction, commander.name, commander.faction.display_name(), "");
        heading(card, "COMMAND POINT LADDER");
        for id in &entry.ladder {
            let Some(ability) = self.catalog.article(*id) else { continue };
            card.spawn(Node { align_items: AlignItems::FlexStart, padding: UiRect::bottom(Val::Px(10.0)), ..row(14.0) }).with_children(|r| {
                let cp = ability.cp.map_or_else(|| "? CP".into(), |cp| format!("{cp} CP"));
                line_in(r, &cp, 28.0, GO_EDGE, 76.0, Face::Display);
                r.spawn(Node { row_gap: Val::Px(4.0), ..wrapping() }).with_children(|c| {
                    self.link(c, *id, Val::Percent(100.0), 0.0);
                    let fact = |label: &str| ability.facts.iter().find(|(l, _)| *l == label).map(|(_, value)| value.as_str());
                    if fact("COST").is_some() || fact("COOLDOWN").is_some() {
                        c.spawn(Node { padding: UiRect::left(Val::Px(11.0)), ..row(18.0) }).with_children(|r| {
                            if let Some(cost) = fact("COST") {
                                self.value(r, cost, 16.0);
                            }
                            if let Some(wait) = fact("COOLDOWN") {
                                line(r, &format!("every {wait}"), 16.0, PAPER, Face::Strong);
                            }
                        });
                    }
                    if !ability.brief.is_empty() {
                        c.spawn(Node { padding: UiRect::left(Val::Px(11.0)), ..row(0.0) })
                            .with_children(|r| _ = r.spawn(wrapping()).with_children(|c| text(c, &ability.brief, 14.0, MUTED, None, Face::Body)));
                    }
                    let fielded = ability.links.iter().filter(|(title, _)| *title == "UNITS IT FIELDS");
                    for (_, units) in fielded {
                        c.spawn(grid()).with_children(|r| units.iter().for_each(|unit| self.link(r, *unit, Val::Percent(49.0), 90.0)));
                    }
                });
            });
        }
    }

    /// `words`, in the game's pictures when they are a price.
    fn value(&self, p: &mut ChildSpawnerCommands, words: &str, size: f32) {
        match priced(words) {
            Some(cost) => price(p, self.icons, cost, size, PAPER),
            None => _ = p.spawn(wrapping()).with_children(|c| text(c, words, size, PAPER, None, Face::Strong)),
        }
    }

    fn article(&self, card: &mut ChildSpawnerCommands, category: Category, article: &Article) {
        let vet = article.facts.iter().find(|(label, _)| *label == VETERANCY).map(|(_, rank)| format!(" \u{b7} {rank}"));
        let kind = format!("{} \u{b7} {}{}", article.army.display_name(), article.sort, vet.unwrap_or_default());
        let px = self.size(84.0, 64.0);
        self.title(card, |r| self.icon(r, &article.icon, px), article.army, &article.name, &kind, &article.brief);
        let grid: &[&str] = if category == Category::Abilities { &ABILITY_GRID } else { &[] };
        card.spawn(Node { padding: UiRect::top(Val::Px(8.0)), flex_shrink: 0.0, ..column(8.0) }).with_children(|rows| {
            for pair in in_places(grid, &article.facts).chunks(PAIR) {
                rows.spawn(row(28.0)).with_children(|r| {
                    for at in 0..PAIR {
                        r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..row(10.0) }).with_children(|cell| {
                            // Nothing to see, but its width stays taken.
                            let Some(Some((label, value))) = pair.get(at) else { return };
                            line_in(cell, label, 14.0, MUTED, self.size(190.0, 140.0), Face::Strong);
                            self.value(cell, value, 18.0);
                        });
                    }
                });
            }
        });
        if !article.lines.is_empty() {
            heading(card, if category == Category::Constructions { "WHAT IT DOES" } else { "WHAT IT CHANGES" });
            for change in &article.lines {
                text(card, change, 15.0, PAPER, None, Face::Body);
            }
        }
        for (title, ids) in &article.links {
            self.links(card, title, ids);
        }
    }
}

/// In the empty search field.
pub(super) const SEARCH_PROMPT: &str = "Search units, abilities, mines...";

type Fact = (&'static str, String);
/// Figures beside each other on a sheet.
const PAIR: usize = 2;
/// Said beside the kind of an ability and not among its figures: the page of a veteran ability
/// has the same ones as that of the plain one.
const VETERANCY: &str = "VETERANCY";
/// The place of every figure of an ability, so that two pages compare at a glance.
const ABILITY_GRID: [&str; 4 * PAIR] =
    ["COST", "COOLDOWN", "RANGE", "BLAST RADIUS", "DAMAGE", "SHELLS", "BLAST PENETRATION", "SCATTER"];

/// `facts` in the places `grid` gives them, the others behind it. `None` is a figure of the grid
/// that is not among them; a row of nothing else is left out.
fn in_places<'a>(grid: &[&str], facts: &'a [Fact]) -> Vec<Option<&'a Fact>> {
    let of = |label: &&str| facts.iter().find(|(l, _)| l == label);
    let rows = grid.chunks(PAIR).map(|row| row.iter().map(of).collect::<Vec<_>>());
    let mut out: Vec<Option<&Fact>> = rows.filter(|row| row.iter().any(Option::is_some)).flatten().collect();
    out.extend(facts.iter().filter(|(l, _)| !grid.contains(l) && *l != VETERANCY).map(Some));
    out
}
