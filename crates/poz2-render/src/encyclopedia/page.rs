//! How the open window is drawn: its header, the list, and the card of the entry shown.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use poz2_sim::SquadRole;

use crate::accessibility::Health;
use crate::gui::{KIT_FALLBACK_ICON, UiIconBank, VET_STAR_ICON};
use crate::lobby::widgets::{button, row, text};
use crate::lobby::{BRASS, BRASS_DIM, FIELD_BG, GO_EDGE, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE};

use super::catalog::{Article, Catalog, CommanderEntry, EntryId, UnitEntry};
use super::compare::stat_rows;
use super::loadout::{AbilityState, Fielded, LoadChange, Loadout, PICKUPS, ability_state, field, takes_over, takes_pickups, vet_steps};
use super::unit_card::{BANDS, UnitCard, cost_line, unit_card};
use super::{
    ARMIES, BookButton, CARD_FOOT, CardButton, Category, DetailCard, DpsBar, Encyclopedia, Look, Nations, RoleFilter, Scope, SearchCaret, SearchField, Side, badge, column, number,
};

/// Text of a choice that cannot be made now.
const DIM: Color = Color::srgb(0.46, 0.45, 0.42);
const BARRED_BG: Color = Color::srgba(0.09, 0.095, 0.105, 0.94);

fn good() -> Color {
    Health::Good.color(Color::srgb(0.52, 0.86, 0.46))
}

fn poor() -> Color {
    Health::Critical.color(Color::srgb(0.96, 0.48, 0.40))
}

/// The word on a unit's card for what it is.
fn role_name(role: SquadRole) -> &'static str {
    match role {
        SquadRole::MachineGun => "Heavy machine gun team",
        SquadRole::AtGun => "Anti-tank gun team",
        SquadRole::Mortar => "Indirect-fire team",
        SquadRole::Sniper => "Sniper",
        SquadRole::Pioneer => "Engineers",
        SquadRole::RocketArtillery => "Mobile artillery",
        role if role.is_vehicle() => "Vehicle",
        _ => "Infantry",
    }
}

/// The page of one moment, and what it is drawn from.
pub(super) struct Page<'a> {
    pub(super) book: &'a Encyclopedia,
    pub(super) catalog: &'a Catalog,
    pub(super) icons: Option<&'a UiIconBank>,
    pub(super) list: &'a [EntryId],
    pub(super) entry: Option<EntryId>,
}

/// One unit of the card as it is fitted out.
struct Pane<'a> {
    side: Side,
    id: EntryId,
    unit: &'a UnitEntry,
    load: Loadout,
    fielded: Fielded,
}

fn heading(p: &mut ChildBuilder, label: &str) {
    text(p, label, 14.0, MILITARY_BRASS, None, ());
}

/// Lines that wrap within the width their row leaves them.
fn wrapping() -> Node {
    Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(2.0) }
}

/// `words` in `most` letters, cut after a whole word where there are more.
fn clip_words(words: &str, most: usize) -> String {
    let Some((end, _)) = words.char_indices().nth(most) else { return words.into() };
    let head = &words[..end];
    // The cut can fall right behind a word. One that is longer than the room is cut itself.
    let whole = if words[end..].starts_with(' ') { Some(end) } else { head.rfind(' ') };
    let head = whole.map_or(head, |at| &head[..at]);
    format!("{}…", head.trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')'))
}

/// Boxes one after another, on as many lines as it takes.
fn tiles() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(6.0),
        row_gap: Val::Px(6.0),
        flex_shrink: 0.0,
        ..default()
    }
}

/// A button whose content `fill` draws, left to right.
fn press_box(p: &mut ChildBuilder, kind: impl Bundle, look: Look, node: Node, fill: impl FnOnce(&mut ChildBuilder)) {
    p.spawn((
        Button,
        kind,
        look,
        Node {
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            flex_shrink: 0.0,
            border: UiRect::all(Val::Px(1.5)),
            padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
            overflow: Overflow::clip(),
            // Whole pixels can leave a caption a hair over the content box.
            overflow_clip_margin: OverflowClipMargin::padding_box(),
            ..node
        },
        BackgroundColor(look.0),
        BorderColor(look.1),
        FocusPolicy::Block,
    ))
    .with_children(fill);
}

/// One line of text that does not wrap.
fn line(p: &mut ChildBuilder, words: &str, size: f32, color: Color) {
    p.spawn((
        Text::new(words),
        TextFont { font_size: size, ..default() },
        TextColor(color),
        TextLayout::new_with_linebreak(LineBreak::NoWrap),
        Node { flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
        PickingBehavior::IGNORE,
    ));
}

const LIT: Look = Look(BRASS_DIM, GO_EDGE);
const PLAIN: Look = Look(ROW_BG, BRASS);
const QUIET: Look = Look(ROW_BG, STEEL_EDGE);
const BARRED: Look = Look(BARRED_BG, STEEL_EDGE);

impl Page<'_> {
    fn choice(&self, p: &mut ChildBuilder, kind: BookButton, label: &str, width: Val, height: f32, size: f32) {
        let look = if self.book.is_on(kind) { LIT } else { PLAIN };
        button(p, (kind, look), label, (), width, height, size, look.0, look.1);
    }

    fn picture(&self, p: &mut ChildBuilder, name: &str, width: f32, height: f32) {
        let Some(image) = self.icons.filter(|_| !name.is_empty()).and_then(|bank| bank.get(name)) else { return };
        p.spawn((
            ImageNode::new(image),
            Node { width: Val::Px(width), height: Val::Px(height), flex_shrink: 0.0, ..default() },
            PickingBehavior::IGNORE,
        ));
    }

    /// The icon of an ability or an upgrade, or the stock one for a picture the game lacks.
    fn icon(&self, p: &mut ChildBuilder, name: &str, size: f32) {
        let known = self.icons.is_some_and(|bank| bank.get(name).is_some());
        self.picture(p, if known { name } else { KIT_FALLBACK_ICON }, size, size);
    }

    fn entry_icon(&self, p: &mut ChildBuilder, id: EntryId, size: f32) {
        match id {
            EntryId::Ability(_) | EntryId::Upgrade(_) | EntryId::Construction(_) => self.icon(p, self.catalog.icon(id), size),
            _ => self.picture(p, self.catalog.icon(id), size, size),
        }
    }

    pub(super) fn spawn(&self, p: &mut ChildBuilder, offset: f32) {
        self.header(p);
        self.categories(p);
        self.nations(p);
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
                self.filters(list);
                self.list(list);
            });
            r.spawn((
                DetailCard,
                ScrollPosition { offset_y: offset, ..default() },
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
            .with_children(|card| {
                self.card(card);
                card.spawn(Node { height: Val::Px(CARD_FOOT), flex_shrink: 0.0, ..default() });
            });
        });
    }

    fn header(&self, p: &mut ChildBuilder) {
        p.spawn(row(10.0)).with_children(|r| {
            text(r, "ENCYCLOPEDIA", 24.0, MILITARY_BRASS, None, ());
            if !self.book.history.is_empty() {
                self.choice(r, BookButton::Back, "BACK", Val::Px(90.0), 34.0, 15.0);
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            let typed = self.book.view.search.as_str();
            // Its colours are `paint_search`'s.
            r.spawn((
                Button,
                BookButton::Search,
                SearchField,
                crate::ui_chrome::NoChrome,
                Node {
                    width: Val::Px(400.0),
                    height: Val::Px(34.0),
                    align_items: AlignItems::Center,
                    // Words longer than the box run out at its left, away from the caret.
                    justify_content: JustifyContent::FlexEnd,
                    padding: UiRect::horizontal(Val::Px(8.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    flex_shrink: 0.0,
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(FIELD_BG),
                BorderColor(STEEL_EDGE),
                BoxShadow {
                    color: Color::NONE,
                    x_offset: Val::Px(0.0),
                    y_offset: Val::Px(0.0),
                    spread_radius: Val::Px(1.0),
                    blur_radius: Val::Px(7.0),
                },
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
                field.spawn((content, PickingBehavior::IGNORE)).with_children(|content| {
                    if !typed.is_empty() {
                        line(content, typed, 14.0, PAPER);
                    }
                    content.spawn((
                        SearchCaret,
                        Node { width: Val::Px(2.0), height: Val::Px(18.0), flex_shrink: 0.0, ..default() },
                        BackgroundColor(Color::NONE),
                        PickingBehavior::IGNORE,
                    ));
                    if typed.is_empty() {
                        line(content, "Search units, commanders, abilities, upgrades, mines...", 13.0, MUTED);
                    }
                });
            });
            self.choice(r, BookButton::ClearSearch, "CLEAR", Val::Px(70.0), 34.0, 13.0);
            self.choice(r, BookButton::Close, "CLOSE", Val::Px(90.0), 34.0, 15.0);
        });
    }

    fn categories(&self, p: &mut ChildBuilder) {
        p.spawn(row(8.0)).with_children(|r| {
            for category in Category::ALL {
                let width = match category {
                    Category::Units => 90.0,
                    Category::Abilities => 178.0,
                    _ => 150.0,
                };
                self.choice(r, BookButton::Category(category), category.label(), Val::Px(width), 32.0, 14.0);
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            let source = if self.catalog.live {
                ("Read from your installed game", MUTED)
            } else {
                ("Game not found: offline estimates", MILITARY_BRASS)
            };
            line(r, source.0, 12.0, source.1);
        });
    }

    fn nations(&self, p: &mut ChildBuilder) {
        p.spawn(row(8.0)).with_children(|r| {
            for (label, nations) in [("ALL", Nations::ALL), ("ALLIES", Nations::allies()), ("AXIS", Nations::axis())] {
                self.choice(r, BookButton::Nations(nations), label, Val::Px(74.0), 32.0, 13.0);
            }
            for (army, label) in ARMIES {
                r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..default() }).with_children(|cell| {
                    self.choice(cell, BookButton::Nation(army), label, Val::Percent(100.0), 32.0, 14.0);
                });
            }
        });
    }

    fn filters(&self, list: &mut ChildBuilder) {
        let view = &self.book.view;
        if view.searches() {
            text(list, "Every army and category is searched.", 12.0, MUTED, None, ());
            return;
        }
        match view.category {
            Category::Units => {
                for pair in RoleFilter::ALL.chunks(2) {
                    list.spawn(row(6.0)).with_children(|r| {
                        for filter in pair {
                            self.choice(r, BookButton::Filter(*filter), filter.label(), Val::Px(157.0), 26.0, 12.0);
                        }
                    });
                }
            }
            Category::Commanders | Category::Constructions => {}
            category => {
                list.spawn(row(6.0)).with_children(|r| {
                    for scope in Scope::ALL {
                        self.choice(r, BookButton::Scope(scope), scope.label(category), Val::Px(102.0), 26.0, 12.0);
                    }
                });
            }
        }
    }

    fn list(&self, list: &mut ChildBuilder) {
        let view = &self.book.view;
        let mixed = view.searches() || view.nations.count() > 1;
        list.spawn(Node { flex_grow: 1.0, ..column(3.0) }).with_children(|rows| {
            for id in self.list.iter().skip(view.scroll).take(self.book.rows()) {
                let look = if Some(*id) == self.entry { LIT } else { QUIET };
                let node = Node { width: Val::Px(320.0), height: Val::Px(26.0), ..default() };
                press_box(rows, BookButton::Entry(*id), look, node, |r| {
                    self.entry_icon(r, *id, 20.0);
                    let room = if view.searches() { 25 } else { 32 };
                    line(r, &clip_words(self.catalog.name(*id), room), 12.5, PAPER);
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    if view.searches() {
                        line(r, id.category().badge(), 10.0, MUTED);
                    }
                    if let Some(army) = self.catalog.army(*id).filter(|_| mixed) {
                        line(r, badge(army), 10.0, MILITARY_BRASS);
                    }
                });
            }
        });
        // As high with the buttons as without them, so that the list stays where it is.
        list.spawn(Node { height: Val::Px(26.0), ..row(8.0) }).with_children(|r| {
            let count = self.list.len();
            let last = (view.scroll + self.book.rows()).min(count);
            let first = if count == 0 { 0 } else { view.scroll + 1 };
            if count > self.book.rows() {
                for (kind, label) in [(BookButton::Up, "UP"), (BookButton::Down, "DOWN")] {
                    self.choice(r, kind, label, Val::Px(70.0), 26.0, 12.0);
                }
            }
            line(r, &format!("{first}-{last} of {count}"), 13.0, MUTED);
        });
    }

    fn card(&self, card: &mut ChildBuilder) {
        let Some(id) = self.entry else {
            text(card, "Nothing here goes by that name.", 16.0, MUTED, None, ());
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

    fn pane<'a>(&'a self, side: Side, id: EntryId, unit: &'a UnitEntry, load: Loadout) -> Pane<'a> {
        Pane { side, id, unit, load, fielded: field(self.catalog, unit, &load) }
    }

    // ------------------------------------------------------------------------------ links

    /// A click that opens `id`'s own entry.
    fn link(&self, p: &mut ChildBuilder, id: EntryId) {
        let node = Node { height: Val::Px(30.0), ..default() };
        press_box(p, CardButton(BookButton::Jump(id)), PLAIN, node, |r| {
            self.entry_icon(r, id, 24.0);
            line(r, &clip_words(self.catalog.name(id), 40), 12.5, PAPER);
            if let Some(army) = self.catalog.army(id) {
                line(r, badge(army), 10.0, MILITARY_BRASS);
            }
        });
    }

    fn links(&self, p: &mut ChildBuilder, title: &str, ids: &[EntryId]) {
        if ids.is_empty() {
            return;
        }
        heading(p, title);
        p.spawn(tiles()).with_children(|r| ids.iter().for_each(|id| self.link(r, *id)));
    }

    // ------------------------------------------------------------------------------ units

    fn unit(&self, card: &mut ChildBuilder, pane: &Pane) {
        let words = unit_card(&pane.unit.unit, &pane.fielded, &self.catalog.targets);
        self.unit_head(card, pane, &words);
        spawn_facts(card, &in_grid(&UNIT_GRID, &words.facts));
        spawn_executes(card, &words);
        self.loadout(card, pane, false);
        card.spawn(Node { align_items: AlignItems::FlexStart, ..row(20.0) }).with_children(|r| {
            r.spawn(wrapping()).with_children(|c| spawn_dps_chart(c, &words));
            r.spawn(wrapping()).with_children(|c| spawn_penetration(c, &words));
        });
        for note in &pane.fielded.notes {
            text(card, note, 12.0, MUTED, None, ());
        }
        self.veterancy(card, pane);
        self.abilities(card, pane);
        self.builds(card, pane);
        let mut entries: Vec<EntryId> = pane.unit.option_ids.iter().flatten().copied().collect();
        entries.dedup();
        self.links(card, "READ MORE ON ITS UPGRADES", &entries);
        self.links(card, "CALLED IN BY", &pane.unit.called_by);
    }

    fn unit_head(&self, p: &mut ChildBuilder, pane: &Pane, words: &UnitCard) {
        p.spawn(Node { align_items: AlignItems::FlexStart, ..row(12.0) }).with_children(|r| {
            // The portraits are three wide to four high.
            self.picture(r, pane.unit.portrait, 78.0, 104.0);
            r.spawn(Node { row_gap: Val::Px(5.0), ..wrapping() }).with_children(|c| {
                text(c, &words.name, 21.0, PAPER, None, ());
                c.spawn(row(8.0)).with_children(|r| {
                    self.picture(r, pane.unit.symbol, 26.0, 26.0);
                    let role = role_name(pane.unit.unit.role);
                    line(r, &format!("{}  |  {role}", pane.unit.army.display_name()), 12.0, BRASS);
                });
                if !words.brief.is_empty() {
                    text(c, &words.brief, 13.0, MUTED, None, ());
                }
                let (kind, label) = match (pane.side, self.book.pinned) {
                    (Side::Shown, None) => (BookButton::Pin, "COMPARE WITH..."),
                    (Side::Shown, Some(_)) => (BookButton::Swap, "SWAP SIDES"),
                    (Side::Pinned, _) => (BookButton::Unpin, "END COMPARISON"),
                };
                button(c, (CardButton(kind), PLAIN), label, (), Val::Px(140.0), 28.0, 12.0, PLAIN.0, PLAIN.1);
            });
        });
    }

    fn comparison(&self, card: &mut ChildBuilder, held: &Pane, shown: &Pane) {
        let halves = |card: &mut ChildBuilder, draw: &dyn Fn(&mut ChildBuilder, &Pane)| {
            card.spawn(Node { align_items: AlignItems::FlexStart, ..row(16.0) }).with_children(|r| {
                for pane in [held, shown] {
                    r.spawn(Node { row_gap: Val::Px(8.0), ..wrapping() }).with_children(|c| draw(c, pane));
                }
            });
        };
        halves(card, &|c, pane| {
            let words = unit_card(&pane.unit.unit, &pane.fielded, &self.catalog.targets);
            self.unit_head(c, pane, &words);
            spawn_executes(c, &words);
        });
        if held.id == shown.id && held.load == shown.load {
            text(card, "Pick the other unit from the list or the search, or fit this one out differently.", 13.0, MILITARY_BRASS, None, ());
        }
        card.spawn(Node { flex_shrink: 0.0, ..column(2.0) }).with_children(|table| {
            for (at, stat) in stat_rows(&held.fielded, &shown.fielded, &self.catalog.targets).iter().enumerate() {
                let fill = if at % 2 == 0 { ROW_BG } else { Color::NONE };
                let node = Node { padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)), ..row(8.0) };
                table.spawn((node, BackgroundColor(fill))).with_children(|r| {
                    let color = |side: Side| match stat.better {
                        None => PAPER,
                        Some(better) if better == side => good(),
                        Some(_) => poor(),
                    };
                    r.spawn(wrapping()).with_children(|c| line(c, &stat.values[0], 14.0, color(Side::Pinned)));
                    line_in(r, stat.label, 11.0, MUTED, 170.0);
                    r.spawn(wrapping()).with_children(|c| line(c, &stat.values[1], 14.0, color(Side::Shown)));
                    line_in(r, &stat.delta, 13.0, color(Side::Shown), 60.0);
                });
            }
        });
        halves(card, &|c, pane| {
            self.loadout(c, pane, true);
            for note in &pane.fielded.notes {
                text(c, note, 12.0, MUTED, None, ());
            }
            self.veterancy(c, pane);
            self.abilities(c, pane);
            self.builds(c, pane);
        });
    }

    // ---------------------------------------------------------------------------- loadout

    fn load(&self, pane: &Pane, change: LoadChange) -> CardButton {
        CardButton(BookButton::Load(pane.side, change))
    }

    /// `label  [-] 3 / 4 [+]`.
    fn stepper(&self, p: &mut ChildBuilder, pane: &Pane, label: &str, value: String, less: (LoadChange, bool), more: (LoadChange, bool)) {
        p.spawn(row(8.0)).with_children(|r| {
            line_in(r, label, 12.0, MUTED, 130.0);
            for (sign, (change, open)) in [("-", less), ("+", more)] {
                if sign == "+" {
                    line_in(r, &value, 14.0, PAPER, 46.0);
                }
                let look = if open { PLAIN } else { BARRED };
                button(r, (self.load(pane, change), look), sign, (), Val::Px(34.0), 26.0, 15.0, look.0, look.1);
            }
        });
    }

    /// A box to tick: its picture, its name, and what it costs or why it is barred.
    #[allow(clippy::too_many_arguments)]
    fn tick(&self, p: &mut ChildBuilder, kind: CardButton, mark: &str, icon: (&str, f32), name: &str, under: &str, barred: bool, width: Val) {
        let look = match (mark.is_empty(), barred) {
            (false, _) => LIT,
            (true, true) => BARRED,
            (true, false) => PLAIN,
        };
        press_box(p, kind, look, Node { width, height: Val::Px(38.0), ..default() }, |r| {
            r.spawn((
                Node {
                    width: Val::Px(16.0),
                    height: Val::Px(16.0),
                    border: UiRect::all(Val::Px(1.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    flex_shrink: 0.0,
                    ..default()
                },
                crate::ui_chrome::NoChrome,
                BackgroundColor(if mark.is_empty() { FIELD_BG } else { GO_EDGE }),
                BorderColor(STEEL_EDGE),
                FocusPolicy::Pass,
            ))
            .with_children(|b| line(b, mark, 12.0, FIELD_BG));
            self.icon(r, icon.0, icon.1);
            r.spawn((column(1.0), FocusPolicy::Pass)).with_children(|c| {
                line(c, name, 12.5, if barred { DIM } else { PAPER });
                line(c, under, 10.5, if barred { DIM } else { BRASS });
            });
        });
    }

    fn loadout(&self, card: &mut ChildBuilder, pane: &Pane, narrow: bool) {
        let (unit, load) = (pane.unit, &pane.load);
        heading(card, "LOADOUT");
        if unit.max_vet > 0 {
            card.spawn(tiles()).with_children(|r| {
                for rank in 0..=unit.max_vet {
                    let on = if rank == 0 { load.vet == 0 } else { rank <= load.vet };
                    let node = Node { height: Val::Px(28.0), ..default() };
                    press_box(r, self.load(pane, LoadChange::Vet(rank)), if on { LIT } else { QUIET }, node, |b| {
                        if rank > 0 {
                            self.picture(b, VET_STAR_ICON, 16.0, 16.0);
                        }
                        line(b, &format!("VET {rank}"), 12.0, if on { PAPER } else { MUTED });
                    });
                }
            });
        }
        let (models, most) = (pane.fielded.models, pane.fielded.max_models);
        if most > 1 {
            let ends = (LoadChange::FewerModels, models > 1);
            self.stepper(card, pane, "SOLDIERS STANDING", format!("{models}/{most}"), ends, (LoadChange::MoreModels, models < most));
        }
        if load.merges(unit, self.catalog) {
            let ends = (LoadChange::FewerMerged, load.merged > 0);
            let room = u32::from(load.merged) + 1 < models;
            self.stepper(card, pane, "MERGED CONSCRIPTS", load.merged.to_string(), ends, (LoadChange::MoreMerged, room));
        }
        let (held, slots) = load.slots(unit);
        if takes_pickups(unit) {
            card.spawn(row(8.0)).with_children(|r| {
                line_in(r, "WEAPON SLOTS", 12.0, MUTED, 130.0);
                line(r, &format!("{held}/{slots}"), 14.0, PAPER);
            });
        }
        let clip = if narrow { 30 } else { 40 };
        let width = if narrow { Val::Percent(100.0) } else { Val::Percent(49.0) };
        if !unit.options.is_empty() {
            text(card, "UPGRADES", 11.0, MUTED, None, ());
            card.spawn(tiles()).with_children(|r| {
                for (at, option) in unit.options.iter().enumerate() {
                    let on = load.has(at);
                    let why = load.upgrade_barred(unit, at);
                    let mut under = cost_line(option.cost[0], option.cost[1], option.cost[2]);
                    if let Some(why) = &why {
                        under = why.clone();
                    } else if option.takes > 0 {
                        under.push_str(&format!("  |  {} slot{}", option.takes, if option.takes == 1 { "" } else { "s" }));
                    }
                    let kind = self.load(pane, LoadChange::Upgrade(at as u8));
                    let mark = if on { "X" } else { "" };
                    let (name, under) = (clip_words(&option.name, clip), clip_words(&under, clip + 6));
                    self.tick(r, kind, mark, (&option.icon, 28.0), &name, &under, why.is_some(), width);
                }
            });
        }
        if takes_pickups(unit) {
            text(card, "PICKED UP (click again for a second one)", 11.0, MUTED, None, ());
            card.spawn(tiles()).with_children(|r| {
                for (at, pickup) in PICKUPS.iter().enumerate() {
                    let Some((_, icon)) = &self.catalog.pickups[at] else { continue };
                    let n = load.pickups[at];
                    let why = load.pickup_barred(unit, at, self.catalog).filter(|_| n == 0);
                    let mark = if n > 0 { n.to_string() } else { String::new() };
                    let under = why.unwrap_or("1 slot");
                    let kind = self.load(pane, LoadChange::Pickup(at as u8));
                    // Two to a row in half a comparison, where a small window has little room for words.
                    let (width, px, clip) = if narrow { (Val::Percent(48.5), 20.0, 17) } else { (Val::Percent(32.0), 28.0, 24) };
                    self.tick(r, kind, &mark, (icon, px), pickup.label, &clip_words(under, clip), why.is_some(), width);
                }
            });
        }
        if unit.unit.role.is_team_weapon() {
            self.crew(card, pane);
        }
    }

    /// Who mans a team weapon: its own crew, or a squad that took it over.
    fn crew(&self, card: &mut ChildBuilder, pane: &Pane) {
        let (unit, load) = (pane.unit, &pane.load);
        text(card, "CREW", 11.0, MUTED, None, ());
        let chip = |r: &mut ChildBuilder, change: LoadChange, label: &str, icon: &str, on: bool| {
            let node = Node { height: Val::Px(28.0), ..default() };
            press_box(r, self.load(pane, change), if on { LIT } else { QUIET }, node, |b| {
                self.picture(b, icon, 20.0, 20.0);
                line(b, label, 12.0, PAPER);
            });
        };
        card.spawn(tiles()).with_children(|r| {
            chip(r, LoadChange::CrewArmy(None), "Own crew", unit.symbol, load.crew.is_none());
            for (army, _) in ARMIES {
                chip(r, LoadChange::CrewArmy(Some(army)), badge(army), "", load.crew_army == Some(army));
            }
        });
        let Some(army) = load.crew_army else { return };
        let squads = self.catalog.units.iter().enumerate().filter(|(_, u)| u.army == army && takes_over(&u.unit));
        card.spawn(tiles()).with_children(|r| {
            for (at, squad) in squads {
                let on = load.crew == Some(at as u16);
                let name = format!("{} ({})", clip_words(&squad.unit.display_name, 30), squad.unit.models);
                chip(r, LoadChange::Crew(at as u16), &name, squad.symbol, on);
            }
        });
    }

    fn veterancy(&self, card: &mut ChildBuilder, pane: &Pane) {
        heading(card, "VETERANCY");
        if pane.unit.max_vet == 0 {
            text(card, "This unit gains no veterancy.", 13.0, MUTED, None, ());
        }
        for step in vet_steps(pane.unit, &pane.load) {
            card.spawn(Node { align_items: AlignItems::FlexStart, ..row(8.0) }).with_children(|r| {
                line_in(r, &format!("VET {}", step.rank), 13.0, if step.reached { GO_EDGE } else { DIM }, 46.0);
                r.spawn(wrapping()).with_children(|c| {
                    let holds: Vec<&str> = step.gains.iter().filter(|g| g.lost.is_none()).map(|g| g.words.as_str()).collect();
                    if !holds.is_empty() {
                        text(c, &holds.join(", "), 13.0, if step.reached { PAPER } else { MUTED }, None, ());
                    }
                    // What a fitted upgrade takes away, greyed out with the reason.
                    for gain in &step.gains {
                        if let Some(why) = &gain.lost {
                            text(c, &format!("{}: {why}", gain.words), 12.0, DIM, None, ());
                        }
                    }
                    if step.xp > 0.0 {
                        text(c, &format!("{:.0} experience", step.xp), 10.5, DIM, None, ());
                    }
                });
            });
        }
    }

    fn abilities(&self, card: &mut ChildBuilder, pane: &Pane) {
        let unit = pane.unit;
        if unit.abilities.is_empty() {
            return;
        }
        heading(card, "ABILITIES");
        card.spawn(tiles()).with_children(|r| {
            for (a, id) in unit.abilities.iter().zip(&unit.ability_ids) {
                let Some(id) = *id else { continue };
                let state = ability_state(unit, &pane.load, a);
                let lit = state == AbilityState::Ready;
                let under = match state {
                    AbilityState::Ready if a.is_passive => "Passive".into(),
                    AbilityState::Ready => cost_line(a.cost_mp, a.cost_mun, a.cost_fuel),
                    AbilityState::Vet(rank) => format!("Vet {rank}"),
                    AbilityState::Needs(what) => format!("needs {what}"),
                    AbilityState::Barred(why) => why,
                };
                let look = if lit { PLAIN } else { BARRED };
                press_box(r, CardButton(BookButton::Jump(id)), look, Node { height: Val::Px(38.0), ..default() }, |b| {
                    self.icon(b, &a.icon_name, 28.0);
                    b.spawn((column(1.0), FocusPolicy::Pass)).with_children(|c| {
                        line(c, &clip_words(a.display_name.trim(), 40), 12.5, if lit { PAPER } else { DIM });
                        line(c, &clip_words(&under, 48), 10.5, if lit { BRASS } else { DIM });
                    });
                });
            }
        });
    }

    /// The build menu of a squad, each thing a link to its own page.
    fn builds(&self, card: &mut ChildBuilder, pane: &Pane) {
        let unit = pane.unit;
        if unit.builds.is_empty() {
            return;
        }
        heading(card, "CAN BUILD");
        card.spawn(tiles()).with_children(|r| {
            for (build, id) in unit.builds.iter().zip(&unit.build_ids) {
                let Some(id) = *id else { continue };
                let spec = &build.spec;
                let mut under = cost_line(spec.cost_mp, spec.cost_mun, spec.cost_fuel);
                if !spec.req_upgrades.is_empty() {
                    under.push_str("  |  to be unlocked");
                }
                press_box(r, CardButton(BookButton::Jump(id)), PLAIN, Node { height: Val::Px(38.0), ..default() }, |b| {
                    self.icon(b, &spec.icon_name, 28.0);
                    b.spawn((column(1.0), FocusPolicy::Pass)).with_children(|c| {
                        line(c, &clip_words(spec.display_name.trim(), 40), 12.5, PAPER);
                        line(c, &under, 10.5, BRASS);
                    });
                });
            }
        });
    }

    // ------------------------------------------------------------- commanders and articles

    fn commander(&self, card: &mut ChildBuilder, entry: &CommanderEntry) {
        let commander = entry.commander;
        card.spawn(row(12.0)).with_children(|r| {
            self.picture(r, commander.portrait_icon, 64.0, 64.0);
            r.spawn(wrapping()).with_children(|c| {
                text(c, commander.name, 22.0, PAPER, None, ());
                text(c, commander.faction.display_name(), 12.0, BRASS, None, ());
            });
        });
        heading(card, "COMMAND POINT LADDER");
        for id in &entry.ladder {
            let Some(ability) = self.catalog.article(*id) else { continue };
            card.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::FlexStart,
                    flex_shrink: 0.0,
                    padding: UiRect::all(Val::Px(8.0)),
                    border: UiRect::left(Val::Px(3.0)),
                    column_gap: Val::Px(12.0),
                    ..default()
                },
                BackgroundColor(ROW_BG),
                BorderColor(BRASS),
                crate::ui_chrome::NoChrome,
            ))
            .with_children(|r| {
                let cp = ability.cp.map_or_else(|| "? CP".into(), |cp| format!("{cp} CP"));
                line_in(r, &cp, 18.0, MILITARY_BRASS, 56.0);
                r.spawn(Node { row_gap: Val::Px(5.0), ..wrapping() }).with_children(|c| {
                    c.spawn(tiles()).with_children(|r| self.link(r, *id));
                    let terms: Vec<String> = ability
                        .facts
                        .iter()
                        .filter(|(label, _)| matches!(*label, "COST" | "COOLDOWN"))
                        .map(|(label, value)| if *label == "COOLDOWN" { format!("every {value}") } else { value.clone() })
                        .collect();
                    if !terms.is_empty() {
                        text(c, &terms.join("  |  "), 12.0, BRASS, None, ());
                    }
                    if !ability.brief.is_empty() {
                        text(c, &ability.brief, 12.0, MUTED, None, ());
                    }
                    let fielded = ability.links.iter().filter(|(title, _)| *title == "UNITS IT FIELDS");
                    for (_, units) in fielded {
                        c.spawn(tiles()).with_children(|r| units.iter().for_each(|unit| self.link(r, *unit)));
                    }
                });
            });
        }
    }

    fn article(&self, card: &mut ChildBuilder, category: Category, article: &Article) {
        let vet = article.facts.iter().find(|(label, _)| *label == VETERANCY).map(|(_, rank)| format!("  |  {rank}"));
        card.spawn(row(12.0)).with_children(|r| {
            self.icon(r, &article.icon, 64.0);
            r.spawn(wrapping()).with_children(|c| {
                text(c, &article.name, 22.0, PAPER, None, ());
                let kind = format!("{}  |  {}{}", article.army.display_name(), article.sort, vet.unwrap_or_default());
                text(c, &kind, 12.0, BRASS, None, ());
            });
        });
        if !article.brief.is_empty() {
            text(card, &article.brief, 13.0, MUTED, None, ());
        }
        spawn_facts(card, &article_tiles(category, &article.facts));
        if !article.lines.is_empty() {
            heading(card, if category == Category::Constructions { "WHAT IT DOES" } else { "WHAT IT CHANGES" });
            for change in &article.lines {
                text(card, change, 13.0, PAPER, None, ());
            }
        }
        for (title, ids) in &article.links {
            self.links(card, title, ids);
        }
    }
}

/// [`line`] in a column `width` wide.
fn line_in(p: &mut ChildBuilder, words: &str, size: f32, color: Color, width: f32) {
    text(p, words, size, color, Some(width), ());
}

type Fact = (&'static str, String);
/// Tiles beside each other on a card.
const TILES: usize = 4;
/// Said beside the kind of an ability and not on a tile: the page of a veteran ability has the
/// same tiles as that of the plain one.
const VETERANCY: &str = "VETERANCY";
/// The place of every figure of a unit. The second row is what it costs, and a vehicle, which
/// nobody reinforces, leaves the end of it empty.
const UNIT_GRID: [&str; 18] = [
    "HP PER MODEL",
    "SQUAD HP",
    "MODELS",
    "ARMOR FRONT / REAR",
    "COST",
    "POPULATION",
    "REINFORCE",
    "REINFORCE TIME",
    "TARGET SIZE",
    "DAMAGE TAKEN",
    "SPEED",
    "SIGHT",
    "WEAPON RANGE",
    "DAMAGE A HIT",
    "ACCURACY %",
    "COOLDOWN",
    "RELOAD",
    "PENETRATION",
];
/// The place of every figure of an ability, so that two pages compare at a glance.
const ABILITY_GRID: [&str; 2 * TILES] =
    ["COST", "COOLDOWN", "RANGE", "BLAST RADIUS", "DAMAGE", "SHELLS", "BLAST PENETRATION", "SCATTER"];

/// The tiles of the page of an ability, an upgrade or a construction in their order.
fn article_tiles(category: Category, facts: &[Fact]) -> Vec<Option<&Fact>> {
    in_grid(if category == Category::Abilities { &ABILITY_GRID } else { &[] }, facts)
}

/// `facts` in the places `grid` gives them, the others behind it. `None` is a figure of the grid
/// that is not among them; a row of nothing else is left out.
fn in_grid<'a>(grid: &[&str], facts: &'a [Fact]) -> Vec<Option<&'a Fact>> {
    let of = |label: &&str| facts.iter().find(|(l, _)| l == label);
    let rows = grid.chunks(TILES).map(|row| row.iter().map(of).collect::<Vec<_>>());
    let mut out: Vec<Option<&Fact>> = rows.filter(|row| row.iter().any(Option::is_some)).flatten().collect();
    out.extend(facts.iter().filter(|(l, _)| !grid.contains(l) && *l != VETERANCY).map(Some));
    out
}

fn spawn_facts(card: &mut ChildBuilder, facts: &[Option<&Fact>]) {
    for facts in facts.chunks(TILES) {
        card.spawn(row(8.0)).with_children(|r| {
            for at in 0..TILES {
                let Some(Some((label, value))) = facts.get(at) else {
                    // Nothing to see, but its width stays taken.
                    r.spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        border: UiRect::left(Val::Px(3.0)),
                        ..column(0.0)
                    });
                    continue;
                };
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
                    text(cell, value, if value.chars().count() > 16 { 13.0 } else { 16.0 }, PAPER, None, ());
                });
            }
        });
    }
}

/// What decides a fight and no damage figure shows: the weapons that finish off a wounded man.
fn spawn_executes(card: &mut ChildBuilder, unit: &UnitCard) {
    if unit.executes.is_empty() {
        return;
    }
    card.spawn((
        Node { padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)), border: UiRect::left(Val::Px(3.0)), flex_shrink: 0.0, ..column(1.0) },
        BackgroundColor(BRASS_DIM),
        BorderColor(GO_EDGE),
        crate::ui_chrome::NoChrome,
    ))
    .with_children(|badge| {
        for line in &unit.executes {
            text(badge, line, 14.0, PAPER, None, ());
        }
    });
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
            c.spawn(row(6.0)).with_children(|r| {
                let label = format!("{} {} m", BANDS[band], number(unit.distances[band]));
                line_in(r, &label, 12.0, PAPER, 74.0);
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
                line_in(r, &format!("{dps:.1}"), 12.0, PAPER, 44.0);
            });
        }
    }
    text(c, "Everyone who stands fires, at a halt, no cover.", 11.0, MUTED, None, ());
}

fn spawn_penetration(c: &mut ChildBuilder, unit: &UnitCard) {
    heading(c, "PENETRATION AGAINST ARMOR");
    let cell = |r: &mut ChildBuilder, words: &str, color| line_in(r, words, 12.0, color, 44.0);
    c.spawn(row(6.0)).with_children(|r| {
        line_in(r, "Front armor", 12.0, MUTED, 134.0);
        for band in BANDS {
            cell(r, band, MUTED);
        }
    });
    for class in &unit.pens {
        c.spawn(row(6.0)).with_children(|r| {
            line_in(r, &format!("{} ({})", class.label, number(class.armor)), 12.0, PAPER, 134.0);
            for chance in class.chance {
                let color = match Health::of(chance, 0.66, 0.33) {
                    Health::Good => good(),
                    Health::Hurt => Health::Hurt.color(Color::srgb(0.96, 0.82, 0.36)),
                    Health::Critical => poor(),
                };
                cell(r, &format!("{:.0}%", chance * 100.0), color);
            }
        });
    }
    if let Some(worst) = unit.pens.last() {
        let words = format!(
            "Expect {} of 10 far shots to bounce off {}.",
            ((1.0 - worst.chance[2]) * 10.0).round(),
            worst.label.to_lowercase()
        );
        text(c, &words, 12.0, PAPER, None, ());
    }
    text(c, "Armor values are the median of each class in the loaded data.", 11.0, MUTED, None, ());
}
