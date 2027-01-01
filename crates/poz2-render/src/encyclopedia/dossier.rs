//! The sheet of a unit, alone or beside another: who it is, what every figure is worth among its
//! kind, how its fire falls off over range, and the calculator that fits it out.

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_sim::SquadRole;
use poz2_sim::duel_sim::goes_indoors;
use poz2_sim::field_manual::takes_cover;

use crate::accessibility::Health;
use crate::gui::VET_STAR_ICON;
use crate::lobby::hints::Hint;
use crate::lobby::widgets::{row, text};
use crate::lobby::{BRASS, GO_EDGE, MUTED, PAPER};
use crate::ui_theme::{DarkGround, Face, Ink, Skin, ThemedButton, sheet};

use super::catalog::{EntryId, UnitEntry};
use super::compare::{StatRow, stat_rows};
use super::loadout::{
    AbilityState, Buff, Cover, Fielded, LoadChange, Loadout, PICKUPS, ability_state, field, moves, takes_over, takes_pickups, vet_steps,
};
use super::page::Page;
use super::pieces::{
    BAR_H, BARRED, LIT, PLAIN, QUIET, bar, clip_words, curve, curve_picture, good, grid, halves, heading, line, line_in, link, list_line, poor,
    population, press_box, price, subheading, tab, worth, wrapping,
};
use super::unit_card::{BANDS, UnitCard, unit_card};
use super::{ARMIES, BookButton, CardButton, DpsBar, PickupLedge, PickupMenu, Side, badge, column, crest, number};

/// One unit of the sheet as it is fitted out.
pub(super) struct Pane<'a> {
    side: Side,
    pub(super) id: EntryId,
    pub(super) unit: &'a UnitEntry,
    pub(super) load: Loadout,
    pub(super) fielded: Fielded,
}

/// On the ADVANCED tab of a unit while something there is set.
#[derive(Component)]
pub(super) struct AdvancedBadge;

/// The word on a unit's sheet for what it is.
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

/// The place of every figure of a unit, in two columns: what it takes to kill it, and what it
/// does to others. What it costs is beside its name. A vehicle, which nobody reinforces, leaves
/// the end of the second one empty.
const FIGURES: [(&str, &[&str]); 2] = [
    ("SURVIVAL", &["SQUAD HP", "HP PER MODEL", "MODELS", "ARMOR FRONT / REAR", "TARGET SIZE", "DAMAGE TAKEN", "SPEED", "SIGHT"]),
    ("FIREPOWER", &["WEAPON RANGE", "DAMAGE A HIT", "ACCURACY %", "COOLDOWN", "RELOAD", "PENETRATION", "REINFORCE", "REINFORCE TIME"]),
];

/// The thin line between what a unit is set to and what that makes of it.
fn ledge(card: &mut ChildSpawnerCommands) {
    let node = Node { width: Val::Percent(100.0), height: Val::Px(1.0), flex_shrink: 0.0, ..default() };
    card.spawn((Skin::Hairline, PickupLedge, node, BackgroundColor(Color::NONE)));
}

impl Page<'_> {
    pub(super) fn pane<'a>(&'a self, side: Side, id: EntryId, unit: &'a UnitEntry, load: Loadout) -> Pane<'a> {
        Pane { side, id, unit, load, fielded: field(self.catalog, unit, &load) }
    }

    pub(super) fn unit(&self, card: &mut ChildSpawnerCommands, pane: &Pane) {
        let words = unit_card(&pane.unit.unit, &pane.fielded, &self.catalog.targets);
        self.banner(card, pane, &words, false);
        ledge(card);
        self.figures(card, pane, &words);
        self.fire(card, &words, pane);
        // What changes the figures stays close to them.
        self.loadout(card, pane, false);
        for note in &pane.fielded.notes {
            text(card, note, 14.0, MUTED, None, Face::Body);
        }
        spawn_penetration(card, &words);
        self.veterancy(card, pane);
        self.abilities(card, pane, false);
        self.builds(card, pane, false);
        let mut entries: Vec<EntryId> = pane.unit.option_ids.iter().flatten().copied().collect();
        entries.dedup();
        self.links(card, "READ MORE ON ITS UPGRADES", &entries);
        self.links(card, "CALLED IN BY", &pane.unit.called_by);
    }

    /// Who it is: portrait, name, stars to click, and the price in the game's own pictures.
    fn banner(&self, p: &mut ChildSpawnerCommands, pane: &Pane, words: &UnitCard, narrow: bool) {
        let small = narrow || self.book.floats;
        p.spawn(Node { align_items: AlignItems::FlexStart, ..row(if small { 14.0 } else { 26.0 }) }).with_children(|r| {
            // The portraits are three wide to four high.
            let wide = if small { 90.0 } else { 150.0 };
            self.framed(r, pane.unit.portrait, wide, wide / 3.0 * 4.0);
            r.spawn(Node { row_gap: Val::Px(if small { 5.0 } else { 8.0 }), ..wrapping() }).with_children(|c| {
                text(c, &words.name, if small { 27.0 } else { 44.0 }, PAPER, None, ());
                c.spawn(row(8.0)).with_children(|r| {
                    if small {
                        self.picture(r, crest(pane.unit.army), 28.0, 28.0);
                    }
                    self.symbol(r, pane.unit.symbol, 24.0);
                    let role = role_name(pane.unit.unit.role);
                    let whose = if narrow { role.into() } else { format!("{} \u{b7} {role}", pane.unit.army.display_name()) };
                    line(r, &whose, 16.0, BRASS, Face::Strong);
                });
                c.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(4.0), ..row(if small { 14.0 } else { 26.0 }) }).with_children(|r| {
                    self.stars(r, pane, if small { 22.0 } else { 28.0 });
                    let size = if small { 18.0 } else { 23.0 };
                    price(r, self.icons, pane.fielded.cost, size, PAPER);
                    population(r, self.icons, pane.fielded.popcap, size);
                });
                if !words.brief.is_empty() {
                    text(c, &words.brief, if small { 14.0 } else { 15.0 }, MUTED, None, Face::Body);
                }
                for executes in &words.executes {
                    text(c, executes, 15.0, GO_EDGE, None, Face::Strong);
                }
            });
            if !small {
                self.picture(r, crest(pane.unit.army), 104.0, 104.0);
            }
        });
        self.standing(p, pane, narrow);
        self.passives(p, pane);
    }

    /// How the unit stands, under two tabs: what it brings along itself, and what it takes from
    /// others or from the ground. The second says how much of it is set while it is not on show.
    fn standing(&self, p: &mut ChildSpawnerCommands, pane: &Pane, narrow: bool) {
        let bp = &pane.unit.unit;
        let advanced = self.book.advanced[pane.side as usize];
        let set = pane.load.advanced();
        p.spawn(row(2.0)).with_children(|r| {
            let kind = |on| CardButton(BookButton::Advanced(pane.side, on));
            tab(r, kind(false), !advanced, "STANDARD", 28.0, 16.0);
            let node = Node { height: Val::Px(28.0), border: UiRect::bottom(Val::Px(2.0)), padding: UiRect::horizontal(Val::Px(8.8)), ..default() };
            press_box(r, kind(true), ThemedButton::Segment, if advanced { LIT } else { PLAIN }, node, |b| {
                line(b, "ADVANCED", 16.0, PAPER, Face::Display);
                if set > 0 {
                    let dot = Node { width: Val::Px(9.0), height: Val::Px(9.0), flex_shrink: 0.0, ..default() };
                    b.spawn((AdvancedBadge, Skin::Bar(Ink::Accent), dot, BackgroundColor(Color::NONE), FocusPolicy::Pass, Pickable::IGNORE));
                    line(b, &format!("{set} ON"), 14.0, GO_EDGE, Face::Strong);
                }
            });
        });
        let tight = narrow || self.book.floats;
        let gap = if tight { 16.0 } else { 34.0 };
        let (models, most) = (pane.fielded.models, pane.fielded.max_models);
        let (covers, picks) = (takes_cover(bp), takes_pickups(pane.unit));
        let anything = if advanced { picks || moves(bp) || goes_indoors(bp) } else { most > 1 || covers };
        if anything {
            p.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(6.0), ..row(gap) }).with_children(|r| match advanced {
                false => {
                    if most > 1 {
                        let ends = (LoadChange::FewerModels, models > 1);
                        self.stepper(r, pane, "MEN", 36.0, format!("{models}/{most}"), ends, (LoadChange::MoreModels, models < most));
                    }
                    if covers {
                        let choices = Cover::ALL.map(|cover| (LoadChange::Cover(cover), cover == pane.load.cover, cover.label()));
                        self.choices(r, pane, "COVER", 50.0, &choices);
                    }
                }
                true => {
                    if picks {
                        self.pickup_button(r, pane, tight);
                    }
                    if moves(bp) {
                        let moving = pane.load.moving;
                        let choices = [(LoadChange::Moving(false), !moving, "HALTED"), (LoadChange::Moving(true), moving, "MOVING")];
                        self.choices(r, pane, "FIRES", 42.0, &choices);
                    }
                    if covers && goes_indoors(bp) {
                        let inside = pane.load.cover == Cover::Building;
                        let to = if inside { Cover::Open } else { Cover::Building };
                        tab(r, self.load(pane, LoadChange::Cover(to)), inside, Cover::Building.label(), 28.0, 16.0);
                    }
                }
            });
        }
        let list = if advanced { &pane.unit.support } else { &pane.unit.buffs };
        // In a low window the list of pickups would lie on half of a row of them.
        let covered = self.book.pickups == Some(pane.side) && picks;
        if list.is_empty() || covered {
            return;
        }
        p.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(4.0), ..row(if tight { 6.0 } else { 10.0 }) }).with_children(|r| {
            for (at, buff) in list.iter().enumerate() {
                let (on, why, change) = if advanced {
                    (pane.load.supported(at), None, LoadChange::Support(at as u8))
                } else {
                    (pane.load.buffed(at), pane.load.buff_barred(pane.unit, at), LoadChange::Buff(at as u8))
                };
                let beside: Vec<String> = match &why {
                    Some(why) => vec![why.clone()],
                    None => buff.told_apart(list).into_iter().chain(buff.lasts()).collect(),
                };
                let beside = clip_words(&beside.join(" \u{b7} "), if tight { 26 } else { 44 });
                self.switch(r, pane, buff, (on, why.is_some()), change, &beside);
            }
        });
    }

    /// `LABEL  ONE | TWO | THREE`, the one that holds lit.
    fn choices(&self, p: &mut ChildSpawnerCommands, pane: &Pane, label: &str, wide: f32, choices: &[(LoadChange, bool, &str)]) {
        p.spawn(Node { width: Val::Auto, ..row(2.0) }).with_children(|r| {
            line_in(r, label, 14.0, MUTED, wide, Face::Strong);
            for (change, on, label) in choices {
                tab(r, self.load(pane, *change), *on, label, 28.0, 16.0);
            }
        });
    }

    /// A buff to switch on: its picture and its name, and how long it lasts or what it waits for.
    /// What it does is said under the pointer, and under the controls while it is on.
    fn switch(&self, p: &mut ChildSpawnerCommands, pane: &Pane, buff: &Buff, (on, barred): (bool, bool), change: LoadChange, beside: &str) {
        let look = match (on, barred) {
            (true, _) => LIT,
            (false, true) => BARRED,
            (false, false) => QUIET,
        };
        let rank = buff.option.vet.max(pane.load.vet);
        let said = [buff.giver(), Some(buff.words(rank))].into_iter().flatten().collect::<Vec<_>>().join(": ");
        let kind = (self.load(pane, change), Hint::new(buff.option.name.clone(), said));
        let node = Node { column_gap: Val::Px(7.0), ..list_line(Val::Auto, 30.0) };
        press_box(p, kind, ThemedButton::Line, look, node, |b| {
            self.icon(b, &buff.option.icon, 24.0);
            line(b, &clip_words(&buff.option.name, 30), 15.0, if barred { MUTED } else { PAPER }, Face::Strong);
            if !beside.is_empty() {
                line(b, beside, 13.0, MUTED, Face::Body);
            }
        });
    }

    fn pickup_button(&self, r: &mut ChildSpawnerCommands, pane: &Pane, tight: bool) {
        let held = pane.load.picked_up();
        let node = Node { height: Val::Px(30.0), padding: UiRect::horizontal(Val::Px(8.0)), border: UiRect::bottom(Val::Px(2.0)), ..default() };
        let look = if held.is_empty() { QUIET } else { LIT };
        press_box(r, CardButton(BookButton::Pickups(Some(pane.side))), ThemedButton::Pick, look, node, |b| {
            line(b, "WEAPON PICKUPS", 16.0, PAPER, Face::Display);
            let said = if held.is_empty() { "none".into() } else { clip_words(&held, if tight { 22 } else { 40 }) };
            line(b, &said, 15.0, if held.is_empty() { MUTED } else { GO_EDGE }, Face::Strong);
        });
    }

    /// What its passives do now, and what they would do.
    fn passives(&self, p: &mut ChildSpawnerCommands, pane: &Pane) {
        for passive in &pane.fielded.passives {
            let color = if passive.on { PAPER } else { MUTED };
            let words = format!("{}: {}", passive.name, passive.words);
            text(p, &words, 15.0, color, None, if passive.on { Face::Strong } else { Face::Body });
        }
    }

    /// Every weapon that lies on a battlefield, to take and to lay down: under the button that
    /// lists them and over the left of the sheet, so that the firepower is seen to change.
    pub(super) fn pickup_menu(&self, p: &mut ChildSpawnerCommands, pane: &Pane, right: bool) {
        let (unit, load) = (pane.unit, &pane.load);
        if !takes_pickups(unit) {
            return;
        }
        // A click beside it is enough to be done.
        let beside = Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
        press_box(p, BookButton::Pickups(None), ThemedButton::Bare, QUIET, beside, |_| ());
        // A little out of the column, whose letters would else show at its edge.
        let edge = Val::Px(self.size(18.0, 8.0));
        let node = Node {
            position_type: PositionType::Absolute,
            top: Val::Px(self.pickup_top),
            left: if right { Val::Auto } else { edge },
            right: if right { edge } else { Val::Auto },
            width: Val::Px(self.size(640.0, 552.0)),
            max_width: Val::Percent(96.0),
            ..column(0.0)
        };
        sheet(p, Skin::Room, node, (DarkGround, PickupMenu, FocusPolicy::Block), |menu| {
            let inside = Node { padding: UiRect::axes(Val::Px(self.size(18.0, 12.0)), Val::Px(12.0)), ..column(6.0) };
            // The page behind it is as dark in two of the themes.
            let edge = Node { width: Val::Percent(100.0), height: Val::Px(2.0), flex_shrink: 0.0, ..default() };
            menu.spawn((Skin::Bar(Ink::Accent), edge, BackgroundColor(Color::NONE)));
            menu.spawn((Skin::Slate, inside, BackgroundColor(Color::NONE))).with_children(|c| {
                let (held, slots) = load.slots(unit);
                c.spawn(row(10.0)).with_children(|r| {
                    line(r, "WEAPON PICKUPS", 21.0, GO_EDGE, Face::Display);
                    line(r, &format!("{held}/{slots} slots"), 16.0, PAPER, Face::Strong);
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    if load.pickups.iter().any(|n| *n > 0) {
                        link(r, BookButton::Load(pane.side, LoadChange::ClearPickups), "CLEAR", 28.0, 16.0);
                    }
                    link(r, BookButton::Pickups(None), "DONE", 28.0, 16.0);
                });
                c.spawn(grid()).with_children(|r| {
                    for (at, pickup) in PICKUPS.iter().enumerate() {
                        let Some((_, icon)) = &self.catalog.pickups[at] else { continue };
                        let n = load.pickups[at];
                        let open = load.pickup_barred(unit, at, self.catalog).is_none();
                        let place = Node { width: Val::Percent(48.5), height: Val::Px(36.0), ..row(6.0) };
                        r.spawn(place).with_children(|r| {
                            self.icon(r, icon, 28.0);
                            line(r, pickup.label, 16.0, if n > 0 || open { PAPER } else { MUTED }, Face::Strong);
                            r.spawn(Node { flex_grow: 1.0, ..default() });
                            let ends = [("-", LoadChange::DropPickup(at as u8), n > 0), ("+", LoadChange::Pickup(at as u8), open)];
                            for (sign, change, able) in ends {
                                if sign == "+" {
                                    let node = Node { width: Val::Px(18.0), justify_content: JustifyContent::Center, flex_shrink: 0.0, ..default() };
                                    r.spawn(node).with_children(|c| line(c, &n.to_string(), 17.0, if n > 0 { GO_EDGE } else { MUTED }, Face::Strong));
                                }
                                step_button(r, BookButton::Load(pane.side, change), sign, able);
                            }
                        });
                    }
                });
                // Why nothing more can be taken; the flamethrower has a reason of its own.
                let why = (0..PICKUPS.len()).filter_map(|at| load.pickup_barred(unit, at, self.catalog));
                let mut why: Vec<&str> = why.collect();
                why.sort_unstable();
                why.dedup();
                let words = if why.is_empty() { "Each takes one slot.".into() } else { format!("Greyed out: {}.", why.join("; ")) };
                text(c, &words, 13.0, MUTED, None, Face::Body);
            });
        });
    }

    /// The game draws them in white, which paper swallows.
    fn symbol(&self, p: &mut ChildSpawnerCommands, name: &str, px: f32) {
        let Some(image) = self.icons.filter(|_| !name.is_empty()).and_then(|bank| bank.get(name)) else { return };
        let node = Node { width: Val::Px(px), height: Val::Px(px), flex_shrink: 0.0, ..default() };
        p.spawn((ImageNode::new(image), Ink::Soft, node, Pickable::IGNORE));
    }

    /// Its veterancy, a star for every rank. A click on the last one it has takes that away.
    fn stars(&self, p: &mut ChildSpawnerCommands, pane: &Pane, px: f32) {
        if pane.unit.max_vet == 0 {
            return;
        }
        p.spawn(Node { flex_shrink: 0.0, align_items: AlignItems::Center, column_gap: Val::Px(1.0), ..default() }).with_children(|r| {
            for rank in 1..=pane.unit.max_vet {
                let on = rank <= pane.load.vet;
                let to = if rank == pane.load.vet { rank - 1 } else { rank };
                let look = if on { LIT } else { QUIET };
                let node = Node { padding: UiRect::all(Val::Px(2.0)), ..default() };
                press_box(r, self.load(pane, LoadChange::Vet(to)), ThemedButton::Link, look, node, |b| {
                    match self.icons.and_then(|bank| bank.get(VET_STAR_ICON)) {
                        Some(image) => {
                            let color = if on { Color::WHITE } else { Color::srgba(0.55, 0.55, 0.55, 0.42) };
                            let node = Node { width: Val::Px(px), height: Val::Px(px), ..default() };
                            b.spawn((ImageNode { image, color, ..default() }, node, Pickable::IGNORE));
                        }
                        None => line(b, &rank.to_string(), px * 0.8, if on { GO_EDGE } else { MUTED }, Face::Display),
                    }
                });
            }
        });
    }

    /// Every figure on a line of its own, behind a bar that says how it stands among its kind.
    fn figures(&self, card: &mut ChildSpawnerCommands, pane: &Pane, words: &UnitCard) {
        card.spawn(halves(self.size(44.0, 24.0))).with_children(|r| {
            for (title, labels) in FIGURES {
                r.spawn(Node { row_gap: Val::Px(self.size(5.0, 3.0)), ..wrapping() }).with_children(|c| {
                    heading(c, title);
                    for label in labels {
                        let Some((label, value)) = words.facts.iter().find(|(l, _)| l == label) else { continue };
                        c.spawn(row(self.size(14.0, 8.0))).with_children(|r| {
                            line_in(r, label, 14.0, MUTED, self.size(150.0, 128.0), Face::Strong);
                            let track = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), max_width: Val::Px(280.0), height: Val::Px(BAR_H), ..default() };
                            match self.catalog.share(label, pane.unit.unit.role, &pane.fielded) {
                                Some(share) => bar(r, share, Ink::Accent, track, ()),
                                None => _ = r.spawn(track),
                            }
                            let said = Node { width: Val::Px(self.size(170.0, 112.0)), flex_shrink: 0.0, ..default() };
                            r.spawn(said).with_children(|c| worth(c, self.icons, value, self.size(18.0, 16.0), PAPER));
                        });
                    }
                });
            }
        });
        text(card, "A full bar is the most any unit of its kind has.", 13.0, MUTED, None, Face::Body);
    }

    /// Damage a second: the curve over the whole range, and the figures of the three bands.
    fn fire(&self, card: &mut ChildSpawnerCommands, unit: &UnitCard, pane: &Pane) {
        heading(card, "DAMAGE A SECOND OVER RANGE");
        if let Some(area) = &unit.area {
            text(card, area, 16.0, PAPER, None, Face::Body);
            return;
        }
        // One scale for both targets, so that they compare.
        let most = unit.dps.iter().flat_map(|g| g.dps).fold(0.0f32, f32::max).max(0.01);
        let top = unit.dps.iter().flat_map(|g| g.curve.iter().copied()).fold(most, f32::max);
        let inks = [Ink::Accent, Ink::Soft];
        card.spawn(halves(self.size(44.0, 24.0))).with_children(|r| {
            r.spawn(Node { row_gap: Val::Px(4.0), ..wrapping() }).with_children(|c| {
                let plot = Node { width: Val::Percent(100.0), height: Val::Px(self.size(176.0, 140.0)), flex_shrink: 0.0, ..default() };
                c.spawn((plot, FocusPolicy::Pass)).with_children(|plot| {
                    for share in [0.0, 50.0, 100.0] {
                        let node = Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            bottom: Val::Percent(share),
                            width: Val::Percent(100.0),
                            height: Val::Px(1.0),
                            ..default()
                        };
                        plot.spawn((if share == 0.0 { Skin::Hairline } else { Skin::Track }, node, BackgroundColor(Color::NONE)));
                    }
                    let Some(images) = &self.images else { return };
                    // The first one last, over the other.
                    for (group, ink) in unit.dps.iter().zip(inks).rev() {
                        let image = images.borrow_mut().add(curve_picture(&group.curve, top));
                        curve(plot, image, ink);
                    }
                });
                c.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(0.0) }).with_children(|r| {
                    for at in [0.0, 0.5, 1.0] {
                        line(r, &format!("{} m", number((unit.reach * at).round())), 13.0, MUTED, Face::Strong);
                    }
                });
            });
            r.spawn(Node { row_gap: Val::Px(4.0), ..wrapping() }).with_children(|c| {
                for (group, ink) in unit.dps.iter().zip(inks) {
                    c.spawn(row(8.0)).with_children(|r| {
                        let dash = Node { width: Val::Px(16.0), height: Val::Px(3.0), flex_shrink: 0.0, ..default() };
                        r.spawn((Skin::Bar(ink), dash, BackgroundColor(Color::NONE)));
                        subheading(r, group.title);
                    });
                    for (band, dps) in group.dps.iter().enumerate() {
                        c.spawn(row(self.size(14.0, 8.0))).with_children(|r| {
                            let label = format!("{} {} m", BANDS[band], number(unit.distances[band]));
                            line_in(r, &label, 15.0, MUTED, 84.0, Face::Strong);
                            let track = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), height: Val::Px(BAR_H + 2.0), ..default() };
                            bar(r, dps / most, ink, track, DpsBar);
                            line_in(r, &format!("{dps:.1}"), 18.0, PAPER, 56.0, Face::Strong);
                        });
                    }
                }
            });
        });
        let from = match pane.load.cover {
            _ if !takes_cover(&pane.unit.unit) => "",
            Cover::Open => " and in the open",
            Cover::Light => " and in light cover",
            Cover::Heavy => " and in heavy cover",
            Cover::Building => " and in a building (where only those at its windows do)",
        };
        let pace = if pane.load.moving { "on the move" } else { "at a halt" };
        text(card, &format!("Everyone who stands fires, {pace}{from}, at targets without cover."), 13.0, MUTED, None, Face::Body);
    }

    // ------------------------------------------------------------------------- comparison

    pub(super) fn comparison(&self, card: &mut ChildSpawnerCommands, held: &Pane, shown: &Pane) {
        let both = |card: &mut ChildSpawnerCommands, draw: &dyn Fn(&mut ChildSpawnerCommands, &Pane)| {
            card.spawn(halves(self.size(36.0, 18.0))).with_children(|r| {
                for pane in [held, shown] {
                    r.spawn(Node { row_gap: Val::Px(8.0), ..wrapping() }).with_children(|c| draw(c, pane));
                }
            });
        };
        both(card, &|c, pane| {
            let words = unit_card(&pane.unit.unit, &pane.fielded, &self.catalog.targets);
            self.banner(c, pane, &words, true);
        });
        if held.id == shown.id && held.load == shown.load {
            text(card, "Pick the other unit from the list or the search, or fit this one out differently.", 16.0, GO_EDGE, None, Face::Strong);
        }
        ledge(card);
        self.duel(card, held, shown);
        ledge(card);
        card.spawn(Node { flex_shrink: 0.0, padding: UiRect::vertical(Val::Px(6.0)), ..column(3.0) }).with_children(|table| {
            for stat in &stat_rows(&held.fielded, &shown.fielded, &self.catalog.targets) {
                self.weigh(table, stat);
            }
        });
        both(card, &|c, pane| {
            self.loadout(c, pane, true);
            for note in &pane.fielded.notes {
                text(c, note, 14.0, MUTED, None, Face::Body);
            }
            self.veterancy(c, pane);
            self.abilities(c, pane, true);
            self.builds(c, pane, true);
        });
    }

    /// A stat of both units: its name in the middle, and a bar out to either side.
    fn weigh(&self, table: &mut ChildSpawnerCommands, stat: &StatRow) {
        let most = stat.raw[0].max(stat.raw[1]).max(f32::EPSILON);
        let look = |side: Side| match stat.better {
            None => (PAPER, Ink::Soft),
            Some(better) if better == side => (good(), Ink::Good),
            Some(_) => (poor(), Ink::Bad),
        };
        let size = self.size(18.0, 16.0);
        table.spawn(row(self.size(12.0, 8.0))).with_children(|r| {
            let half = |r: &mut ChildSpawnerCommands, at: usize, side: Side| {
                let left = side == Side::Pinned;
                let node = Node {
                    flex_direction: if left { FlexDirection::Row } else { FlexDirection::RowReverse },
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    ..row(self.size(12.0, 8.0))
                };
                let (color, ink) = look(side);
                r.spawn(node).with_children(|half| {
                    let said = Node { min_width: Val::Px(self.size(118.0, 84.0)), flex_shrink: 0.0, ..default() };
                    let said = Node { justify_content: if left { JustifyContent::FlexEnd } else { JustifyContent::FlexStart }, ..said };
                    half.spawn(said).with_children(|c| worth(c, self.icons, &stat.values[at], size, color));
                    let track = Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Px(BAR_H),
                        // Both grow out of the middle.
                        justify_content: if left { JustifyContent::FlexEnd } else { JustifyContent::FlexStart },
                        ..default()
                    };
                    bar(half, stat.raw[at] / most, ink, track, ());
                });
            };
            half(r, 0, Side::Pinned);
            let name = Node { width: Val::Px(self.size(210.0, 176.0)), justify_content: JustifyContent::Center, flex_shrink: 0.0, ..default() };
            r.spawn(name).with_children(|c| line(c, stat.label, self.size(14.0, 13.0), MUTED, Face::Strong));
            half(r, 1, Side::Shown);
            line_in(r, &stat.delta, 15.0, look(Side::Shown).0, 58.0, Face::Strong);
        });
    }

    // ---------------------------------------------------------------------------- loadout

    fn load(&self, pane: &Pane, change: LoadChange) -> CardButton {
        CardButton(BookButton::Load(pane.side, change))
    }

    /// `label  [-] 3/4 [+]`, the label in a column `wide`.
    #[allow(clippy::too_many_arguments)]
    fn stepper(&self, p: &mut ChildSpawnerCommands, pane: &Pane, label: &str, wide: f32, value: String, less: (LoadChange, bool), more: (LoadChange, bool)) {
        p.spawn(Node { width: Val::Auto, ..row(8.0) }).with_children(|r| {
            line_in(r, label, 14.0, MUTED, wide, Face::Strong);
            for (sign, (change, open)) in [("-", less), ("+", more)] {
                if sign == "+" {
                    let node = Node { width: Val::Px(46.0), justify_content: JustifyContent::Center, flex_shrink: 0.0, ..default() };
                    r.spawn(node).with_children(|c| line(c, &value, 18.0, PAPER, Face::Strong));
                }
                step_button(r, self.load(pane, change), sign, open);
            }
        });
    }

    /// Something to fit it with: its picture, its name, what it costs or why it is barred, and at
    /// the right that it has it.
    #[allow(clippy::too_many_arguments)]
    fn fitting(
        &self,
        p: &mut ChildSpawnerCommands,
        kind: CardButton,
        mark: &str,
        (icon, px): (&str, f32),
        name: &str,
        barred: bool,
        width: Val,
        under: impl FnOnce(&mut ChildSpawnerCommands),
    ) {
        let look = match (mark.is_empty(), barred) {
            (false, _) => LIT,
            (true, true) => BARRED,
            (true, false) => PLAIN,
        };
        press_box(p, kind, ThemedButton::Line, look, list_line(width, 46.0), |r| {
            self.icon(r, icon, px);
            r.spawn((column(1.0), FocusPolicy::Pass)).with_children(|c| {
                line(c, name, 17.0, if barred { MUTED } else { PAPER }, Face::Strong);
                under(c);
            });
            if !mark.is_empty() {
                r.spawn(Node { flex_grow: 1.0, ..default() });
                line(r, mark, 14.0, GO_EDGE, Face::Display);
            }
        });
    }

    fn loadout(&self, card: &mut ChildSpawnerCommands, pane: &Pane, narrow: bool) {
        let (unit, load) = (pane.unit, &pane.load);
        let merges = load.merges(unit, self.catalog);
        if !merges && !takes_pickups(unit) && unit.options.is_empty() && !unit.unit.role.is_team_weapon() {
            return;
        }
        heading(card, "LOADOUT");
        if merges {
            let ends = (LoadChange::FewerMerged, load.merged > 0);
            let room = u32::from(load.merged) + 1 < pane.fielded.models;
            self.stepper(card, pane, "MERGED CONSCRIPTS", 150.0, load.merged.to_string(), ends, (LoadChange::MoreMerged, room));
        }
        let (held, slots) = load.slots(unit);
        if takes_pickups(unit) {
            card.spawn(row(8.0)).with_children(|r| {
                line_in(r, "WEAPON SLOTS", 14.0, MUTED, 150.0, Face::Strong);
                line(r, &format!("{held}/{slots}"), 18.0, PAPER, Face::Strong);
            });
        }
        let clip = if narrow { 30 } else { 40 };
        if !unit.options.is_empty() {
            subheading(card, "UPGRADES");
            card.spawn(grid()).with_children(|r| {
                for (at, option) in unit.options.iter().enumerate() {
                    let why = load.upgrade_barred(unit, at);
                    let kind = self.load(pane, LoadChange::Upgrade(at as u8));
                    let mark = if load.has(at) { "FITTED" } else { "" };
                    let name = clip_words(&option.name, clip);
                    let width = Val::Percent(if narrow { 100.0 } else { 49.0 });
                    self.fitting(r, kind, mark, (&option.icon, 34.0), &name, why.is_some(), width, |c| {
                        if let Some(why) = &why {
                            line(c, &clip_words(why, clip + 6), 13.0, MUTED, Face::Body);
                            return;
                        }
                        c.spawn(Node { align_items: AlignItems::Center, column_gap: Val::Px(12.0), ..default() }).with_children(|r| {
                            price(r, self.icons, option.cost, 14.0, MUTED);
                            if option.takes > 0 {
                                line(r, &format!("{} slot{}", option.takes, if option.takes == 1 { "" } else { "s" }), 14.0, MUTED, Face::Strong);
                            }
                        });
                    });
                }
            });
        }
        if unit.unit.role.is_team_weapon() {
            self.crew(card, pane, narrow);
        }
    }

    /// Who mans a team weapon: its own crew, or a squad that took it over.
    fn crew(&self, card: &mut ChildSpawnerCommands, pane: &Pane, narrow: bool) {
        let load = &pane.load;
        subheading(card, "CREW");
        card.spawn(grid()).with_children(|r| {
            tab(r, self.load(pane, LoadChange::CrewArmy(None)), load.crew.is_none(), "OWN CREW", 30.0, 16.0);
            for (army, _) in ARMIES {
                tab(r, self.load(pane, LoadChange::CrewArmy(Some(army))), load.crew_army == Some(army), badge(army), 30.0, 16.0);
            }
        });
        let Some(army) = load.crew_army else { return };
        let squads = self.catalog.units.iter().enumerate().filter(|(_, u)| u.army == army && takes_over(&u.unit));
        card.spawn(grid()).with_children(|r| {
            for (at, squad) in squads {
                let look = if load.crew == Some(at as u16) { LIT } else { QUIET };
                let kind = self.load(pane, LoadChange::Crew(at as u16));
                let node = list_line(Val::Percent(if narrow { 100.0 } else { 49.0 }), 32.0);
                press_box(r, kind, ThemedButton::Line, look, node, |b| {
                    self.symbol(b, squad.symbol, 24.0);
                    line(b, &clip_words(&squad.unit.display_name, 30), 16.0, PAPER, Face::Strong);
                    line(b, &format!("{} men", squad.unit.models), 14.0, MUTED, Face::Strong);
                });
            }
        });
    }

    fn veterancy(&self, card: &mut ChildSpawnerCommands, pane: &Pane) {
        heading(card, "VETERANCY");
        if pane.unit.max_vet == 0 {
            text(card, "This unit gains no veterancy.", 15.0, MUTED, None, Face::Body);
        }
        for step in vet_steps(pane.unit, &pane.load) {
            card.spawn(Node { align_items: AlignItems::FlexStart, ..row(10.0) }).with_children(|r| {
                let color = if step.reached { GO_EDGE } else { MUTED };
                line_in(r, &format!("VET {}", step.rank), 17.0, color, 54.0, Face::Display);
                r.spawn(wrapping()).with_children(|c| {
                    let holds: Vec<&str> = step.gains.iter().filter(|g| g.lost.is_none()).map(|g| g.words.as_str()).collect();
                    if !holds.is_empty() {
                        text(c, &holds.join(", "), 15.0, if step.reached { PAPER } else { MUTED }, None, Face::Body);
                    }
                    // What a fitted upgrade takes away, with the reason.
                    for gain in &step.gains {
                        if let Some(why) = &gain.lost {
                            text(c, &format!("{}: {why}", gain.words), 14.0, MUTED, None, Face::Body);
                        }
                    }
                });
                if step.xp > 0.0 {
                    line(r, &format!("{:.0} experience", step.xp), 14.0, MUTED, Face::Strong);
                }
            });
        }
    }

    /// A line that leads to `id`, with a second one under its name.
    fn way(&self, p: &mut ChildSpawnerCommands, id: EntryId, icon: &str, name: &str, lit: bool, width: Val, under: impl FnOnce(&mut ChildSpawnerCommands)) {
        let look = if lit { PLAIN } else { BARRED };
        press_box(p, CardButton(BookButton::Jump(id)), ThemedButton::Entry, look, list_line(width, 46.0), |b| {
            self.icon(b, icon, 34.0);
            b.spawn((column(1.0), FocusPolicy::Pass)).with_children(|c| {
                line(c, &clip_words(name.trim(), self.letters(30.0, 0.0)), 17.0, if lit { PAPER } else { MUTED }, Face::Strong);
                under(c);
            });
        });
    }

    fn abilities(&self, card: &mut ChildSpawnerCommands, pane: &Pane, narrow: bool) {
        let unit = pane.unit;
        if unit.abilities.is_empty() {
            return;
        }
        heading(card, "ABILITIES");
        let width = Val::Percent(if narrow { 100.0 } else { 49.0 });
        card.spawn(grid()).with_children(|r| {
            for (a, id) in unit.abilities.iter().zip(&unit.ability_ids) {
                let Some(id) = *id else { continue };
                let state = ability_state(unit, &pane.load, a);
                self.way(r, id, &a.icon_name, &a.display_name, state == AbilityState::Ready, width, |c| {
                    let why = match state {
                        AbilityState::Ready if a.is_passive => {
                            let does = pane.fielded.passives.iter().find(|p| p.ability == a.stem);
                            does.map_or_else(|| "Passive".into(), |p| {
                                if p.on { p.words.clone() } else { "Passive, not in force".into() }
                            })
                        }
                        AbilityState::Ready => return price(c, self.icons, [a.cost_mp, a.cost_mun, a.cost_fuel], 14.0, MUTED),
                        AbilityState::Vet(rank) => format!("Vet {rank}"),
                        AbilityState::Needs(what) => format!("needs {what}"),
                        AbilityState::Barred(why) => why,
                    };
                    line(c, &clip_words(&why, 48), 13.0, MUTED, Face::Body);
                });
            }
        });
    }

    /// The build menu of a squad, each thing a link to its own page.
    fn builds(&self, card: &mut ChildSpawnerCommands, pane: &Pane, narrow: bool) {
        let unit = pane.unit;
        if unit.builds.is_empty() {
            return;
        }
        heading(card, "CAN BUILD");
        let width = Val::Percent(if narrow { 100.0 } else { 49.0 });
        card.spawn(grid()).with_children(|r| {
            for (build, id) in unit.builds.iter().zip(&unit.build_ids) {
                let Some(id) = *id else { continue };
                let spec = &build.spec;
                self.way(r, id, &spec.icon_name, &spec.display_name, true, width, |c| {
                    c.spawn(Node { align_items: AlignItems::Center, column_gap: Val::Px(12.0), ..default() }).with_children(|r| {
                        price(r, self.icons, [spec.cost_mp, spec.cost_mun, spec.cost_fuel], 14.0, MUTED);
                        if !spec.req_upgrades.is_empty() {
                            line(r, "to be unlocked", 13.0, MUTED, Face::Body);
                        }
                    });
                });
            }
        });
    }
}

/// The end of a stepper: greyed out where there is no further step.
fn step_button(p: &mut ChildSpawnerCommands, kind: impl Bundle, sign: &str, open: bool) {
    let node = Node { width: Val::Px(30.0), height: Val::Px(26.0), justify_content: JustifyContent::Center, ..default() };
    press_box(p, kind, ThemedButton::Chip, if open { PLAIN } else { BARRED }, node, |b| line(b, sign, 18.0, PAPER, Face::Display));
}

/// The chance to go through each class of armor, at each band.
fn spawn_penetration(card: &mut ChildSpawnerCommands, unit: &UnitCard) {
    heading(card, "PENETRATION AGAINST ARMOR");
    let cell = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..row(10.0) };
    card.spawn(row(18.0)).with_children(|r| {
        line_in(r, "FRONT ARMOR", 14.0, MUTED, 176.0, Face::Strong);
        for band in BANDS {
            r.spawn(cell()).with_children(|c| line(c, band, 14.0, MUTED, Face::Strong));
        }
    });
    for class in &unit.pens {
        card.spawn(row(18.0)).with_children(|r| {
            line_in(r, &format!("{} ({})", class.label, number(class.armor)), 16.0, PAPER, 176.0, Face::Strong);
            for chance in class.chance {
                let (color, ink) = match Health::of(chance, 0.66, 0.33) {
                    Health::Good => (good(), Ink::Good),
                    Health::Hurt => (PAPER, Ink::Accent),
                    Health::Critical => (poor(), Ink::Bad),
                };
                r.spawn(cell()).with_children(|c| {
                    let track = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), height: Val::Px(BAR_H), ..default() };
                    bar(c, chance, ink, track, ());
                    line_in(c, &format!("{:.0}%", chance * 100.0), 17.0, color, 48.0, Face::Strong);
                });
            }
        });
    }
    if let Some(worst) = unit.pens.last() {
        let words = format!(
            "Expect {} of 10 far shots to bounce off {}. Armor values are the median of each class in the loaded data.",
            ((1.0 - worst.chance[2]) * 10.0).round(),
            worst.label.to_lowercase()
        );
        text(card, &words, 13.0, MUTED, None, Face::Body);
    }
}
