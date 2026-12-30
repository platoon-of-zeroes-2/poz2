use bevy::input::ButtonState;
use bevy::input::mouse::MouseButtonInput;
use bevy::ui::UiSystems;

use super::*;
use crate::lobby::escape_stack::dismiss_escape;
use crate::lobby::loadout_slots::SlotBar;
use crate::ui_chrome_tests::{lobby_app, rect_of, with};

/// The game's three common windows.
pub(crate) const WINDOWS: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)];

/// The lobby with the picker open for `army`, played with a real pointer: Bevy's own focus pass
/// gives the buttons their hover and their press.
pub(crate) fn picker(w: f32, h: f32, army: Faction, tab: u8) -> App {
    let mut app = lobby_app(w, h);
    app.add_plugins(LoadoutPickerPlugin)
        .add_systems(Update, loadout_cards::dress_loadout_cards.after(handle_lobby_ui_and_network))
        .add_systems(PreUpdate, see_everything.before(UiSystems::Focus))
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(16)));
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.lobby.slots[0].faction_code = army.code().to_string();
        reconcile_loadout(&mut state);
        state.open = true;
        open_loadout(&mut state, tab * 3);
    }
    settle(&mut app);
    app
}

/// The windowless app has no renderer to say what is seen, and Bevy's focus pass asks.
fn see_everything(mut nodes: Query<&mut InheritedVisibility, With<Node>>) {
    nodes.iter_mut().for_each(|mut seen| *seen = InheritedVisibility::VISIBLE);
}

pub(crate) fn settle(app: &mut App) {
    (0..6).for_each(|_| app.update());
}

pub(crate) fn state(app: &App) -> &LobbyState {
    app.world().resource::<LobbyState>()
}

/// Where a button of the lobby is on screen.
pub(crate) fn place(app: &mut App, button: LobbyButton) -> Rect {
    let found = with::<LobbyButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&button));
    rect_of(app.world(), found.expect("the button")).unwrap_or_else(|| panic!("{button:?} is not on screen"))
}

/// Move the pointer to `at`, in UI pixels.
pub(crate) fn point(app: &mut App, at: Vec2) {
    let at = at * app.world().resource::<UiScale>().0;
    let window = with::<PrimaryWindow>(app)[0];
    app.world_mut().get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(at.as_dvec2()));
    app.update();
}

pub(crate) fn mouse(app: &mut App, button: MouseButton, state: ButtonState) {
    let window = with::<PrimaryWindow>(app)[0];
    app.world_mut().write_message(MouseButtonInput { button, state, window });
    app.update();
}

pub(crate) fn click_at(app: &mut App, at: Vec2, button: MouseButton) {
    point(app, at);
    mouse(app, button, ButtonState::Pressed);
    mouse(app, button, ButtonState::Released);
    app.update();
}

fn click_on(app: &mut App, button: LobbyButton) {
    let at = place(app, button).center();
    click_at(app, at, MouseButton::Left);
}

/// Take what is at `button` and carry it to `to`, without letting go.
fn carry(app: &mut App, button: LobbyButton, to: Vec2) {
    let from = place(app, button).center();
    point(app, from);
    mouse(app, MouseButton::Left, ButtonState::Pressed);
    point(app, from + Vec2::new(START_PX * 2.0, 0.0));
    point(app, to);
    app.update();
}

fn drag(app: &mut App, button: LobbyButton, to: Vec2) {
    carry(app, button, to);
    assert!(drag_open(state(app)), "{button:?} is not carried");
    mouse(app, MouseButton::Left, ButtonState::Released);
    assert!(!drag_open(state(app)));
    app.update();
}

fn slot(which: u8) -> LobbyButton {
    LobbyButton::EquippedSlot(which)
}

/// The first cards of the open tab that are not equipped.
fn spare_cards(app: &mut App, count: usize) -> Vec<(u8, u32)> {
    let state = state(app);
    let spare = (0..=u8::MAX).filter(|i| card_entry(state, *i).is_some() && card_slot_number(state, *i).is_none());
    let id = |i| match card_entry(state, i) {
        Some(LoadoutEntry::Commander(row)) => row.server_id,
        Some(LoadoutEntry::RetailBulletin(row, _)) => row.server_id,
        None => unreachable!(),
    };
    spare.map(|i| (i, id(i))).take(count).collect()
}

/// What the three slots of the open tab hold; `0` is an empty one.
fn held_ids(app: &App) -> [u32; 3] {
    let state = state(app);
    if state.loadout_tab == 0 { state.local_retail_commanders } else { state.local_retail_bulletins.map(|id| id.unwrap_or(0)) }
}

/// Slots lit as places to let go.
fn lit(app: &mut App) -> Vec<u8> {
    let mut lit: Vec<u8> = with::<DropMark>(app)
        .into_iter()
        .filter(|e| rect_of(app.world(), *e).is_some())
        .map(|e| app.world().get::<DropMark>(e).unwrap().0)
        .collect();
    lit.sort_unstable();
    lit
}

fn ghost(app: &mut App) -> Option<Rect> {
    let ghost = with::<DragGhost>(app)[0];
    rect_of(app.world(), ghost)
}

/// Somewhere on the window that is no slot.
fn over_the_cards(app: &mut App) -> Vec2 {
    let list = with::<LoadoutPickerScroll>(app)[0];
    rect_of(app.world(), list).unwrap().center()
}

/// A card goes from the list into any slot of its kind, at every window size. While it is
/// carried its picture is under the pointer and those three slots are lit, and no others.
#[test]
fn a_card_is_dragged_into_any_slot_of_its_kind() {
    for (w, h) in WINDOWS {
        for tab in 0..2u8 {
            let mut app = picker(w, h, Faction::Wehrmacht, tab);
            let own: Vec<u8> = (tab * 3..tab * 3 + 3).collect();
            for which in own.clone() {
                let what = format!("{w}x{h} slot {which}");
                let before = held_ids(&app);
                let (card, id) = spare_cards(&mut app, 1)[0];
                let to = place(&mut app, slot(which)).center();
                carry(&mut app, LobbyButton::LoadoutCard(card), to);
                assert_eq!(lit(&mut app), own, "{what}");
                let picture = ghost(&mut app).expect("the picture");
                assert!((picture.center() - to).length() < 2.0, "{what}: {picture:?} for {to:?}");
                assert_eq!(ghost_symbol(state(&app)), card_entry(state(&app), card).map(entry_symbol));
                assert_eq!(held_ids(&app), before, "{what}: nothing is equipped before it is let go");
                mouse(&mut app, MouseButton::Left, ButtonState::Released);
                app.update();
                let mut want = before;
                want[usize::from(which % 3)] = id;
                assert_eq!(held_ids(&app), want, "{what}");
                assert_eq!((lit(&mut app), ghost(&mut app)), (Vec::new(), None), "{what}");
                assert!(state(&app).loadout_picker.note.ends_with(&format!("equipped in Slot {}.", which % 3 + 1)));
            }
            // It is the profile that keeps it.
            let saved = *state(&app).profiles.loadout(Faction::Wehrmacht).unwrap();
            assert_eq!((saved.commanders, saved.bulletins), (state(&app).local_retail_commanders, state(&app).local_retail_bulletins));
        }
    }
}

/// Slot to slot trades the two, and so does a card that is already in another slot: nothing is
/// ever equipped twice.
#[test]
fn slots_swap_and_nothing_is_equipped_twice() {
    for tab in 0..2u8 {
        let mut app = picker(1920.0, 1080.0, Faction::Soviet, tab);
        let first = tab * 3;
        // The first cards of the list: they stay in view.
        for (which, (card, _)) in (first..).zip(spare_cards(&mut app, 3)) {
            let to = place(&mut app, slot(which)).center();
            drag(&mut app, LobbyButton::LoadoutCard(card), to);
        }
        let [a, b, c] = held_ids(&app);
        let to = place(&mut app, slot(first + 2)).center();
        carry(&mut app, slot(first), to);
        assert_eq!(lit(&mut app), vec![first + 1, first + 2], "not the one it came from");
        mouse(&mut app, MouseButton::Left, ButtonState::Released);
        assert_eq!(held_ids(&app), [c, b, a]);
        // The card of what is in slot 1 now, dropped on slot 2.
        let card = (0..=u8::MAX).find(|i| card_slot_number(state(&app), *i) == Some(1)).unwrap();
        let to = place(&mut app, slot(first + 1)).center();
        drag(&mut app, LobbyButton::LoadoutCard(card), to);
        assert_eq!(held_ids(&app), [b, c, a]);
        // On the slot it is in: nothing happens.
        let to = place(&mut app, slot(first + 1)).center() + Vec2::new(20.0, 5.0);
        drag(&mut app, slot(first + 1), to);
        assert_eq!(held_ids(&app), [b, c, a]);
    }
}

/// An empty bulletin slot takes what another slot had, and has nothing to carry itself.
#[test]
fn an_empty_slot_takes_part_in_a_swap() {
    let mut app = picker(1920.0, 1080.0, Faction::Okw, 1);
    let [a, b, c] = held_ids(&app);
    let at = place(&mut app, slot(4)).center();
    click_at(&mut app, at, MouseButton::Right);
    assert_eq!(held_ids(&app), [a, 0, c]);
    let to = place(&mut app, slot(3)).center();
    carry(&mut app, slot(4), to);
    assert!(!drag_open(state(&app)) && lit(&mut app).is_empty(), "nothing to carry");
    mouse(&mut app, MouseButton::Left, ButtonState::Released);
    drag(&mut app, slot(3), at);
    assert_eq!(held_ids(&app), [0, a, c]);
    assert_ne!(b, 0);
}

/// Off the slots, or with the right button, a bulletin slot is emptied. A commander slot gets the
/// army's own commander back, because three are always played.
#[test]
fn off_the_slots_or_a_right_click_clears_a_slot() {
    let mut app = picker(1920.0, 1080.0, Faction::British, 1);
    let [_, b, c] = held_ids(&app);
    let away = over_the_cards(&mut app);
    drag(&mut app, slot(3), away);
    assert_eq!(held_ids(&app), [0, b, c]);
    let at = place(&mut app, slot(5)).center();
    click_at(&mut app, at, MouseButton::Right);
    assert_eq!(held_ids(&app), [0, b, 0]);
    // With the commanders listed, the slot their next card goes into stays the chosen one.
    click_on(&mut app, slot(1));
    let at = place(&mut app, slot(4)).center();
    click_at(&mut app, at, MouseButton::Right);
    assert_eq!((state(&app).local_retail_bulletins[1], state(&app).loadout_focus), (None, 1));
    assert!(state(&app).loadout_context.is_none(), "a slot has no menu");

    let mut app = picker(1920.0, 1080.0, Faction::British, 0);
    let own = Faction::British.default_retail_commanders();
    let (card, id) = spare_cards(&mut app, 1)[0];
    for by_drag in [true, false] {
        let at = place(&mut app, slot(1)).center();
        drag(&mut app, LobbyButton::LoadoutCard(card), at);
        assert_eq!(held_ids(&app), [own[0], id, own[2]]);
        // The second time the army's own is there already, so it stays and says so.
        for _ in 0..2 {
            if by_drag {
                let away = over_the_cards(&mut app);
                drag(&mut app, slot(1), away);
            } else {
                click_at(&mut app, at, MouseButton::Right);
            }
            assert_eq!(held_ids(&app), own);
        }
        assert!(state(&app).status_text.contains("a match needs three commanders"), "{}", state(&app).status_text);
    }
    // Its own commander sits in another slot: any of the army's three that is free will do.
    let at = [0, 2].map(|which| place(&mut app, slot(which)).center());
    drag(&mut app, slot(1), at[0]);
    drag(&mut app, LobbyButton::LoadoutCard(card), at[1]);
    assert_eq!(held_ids(&app), [own[1], own[0], id]);
    click_at(&mut app, at[1], MouseButton::Right);
    assert_eq!(held_ids(&app), [own[1], own[0], own[2]]);
}

/// Let go on a slot of the other kind, or in the gap between two slots, everything stays.
#[test]
fn a_near_miss_changes_nothing() {
    let mut app = picker(1920.0, 1080.0, Faction::Wehrmacht, 0);
    let before = (state(&app).local_retail_commanders, state(&app).local_retail_bulletins);
    let bar = with::<SlotBar>(&mut app)[0];
    let bar = rect_of(app.world(), bar).unwrap();
    let (one, two) = (place(&mut app, slot(0)), place(&mut app, slot(1)));
    let gap = Vec2::new((one.max.x + two.min.x) * 0.5, one.center().y);
    let other = place(&mut app, slot(4)).center();
    assert!(bar.contains(gap) && !one.contains(gap) && !two.contains(gap));
    let (card, _) = spare_cards(&mut app, 1)[0];
    for to in [gap, other] {
        for from in [slot(0), LobbyButton::LoadoutCard(card)] {
            drag(&mut app, from, to);
            assert_eq!((state(&app).local_retail_commanders, state(&app).local_retail_bulletins), before, "{from:?} to {to:?}");
        }
        drag(&mut app, slot(3), gap);
        assert_eq!((state(&app).local_retail_commanders, state(&app).local_retail_bulletins), before);
    }
    let away = over_the_cards(&mut app);
    drag(&mut app, LobbyButton::LoadoutCard(card), away);
    assert_eq!(state(&app).local_retail_commanders, before.0, "a card let go over the list");
}

/// A click is a click with a hand that is not quite still, happens once however long it is held,
/// and fills the slot that was clicked before it.
#[test]
fn clicks_still_equip() {
    let mut app = picker(1920.0, 1080.0, Faction::Wehrmacht, 0);
    let before = held_ids(&app);
    let (card, id) = spare_cards(&mut app, 1)[0];
    click_on(&mut app, slot(2));
    assert_eq!(state(&app).loadout_focus, 2);
    let at = place(&mut app, LobbyButton::LoadoutCard(card)).center();
    point(&mut app, at);
    mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
    point(&mut app, at + Vec2::new(START_PX * 0.5, 0.0));
    (0..20).for_each(|_| app.update());
    assert!(!drag_open(state(&app)));
    assert_eq!(held_ids(&app), before, "still held down");
    mouse(&mut app, MouseButton::Left, ButtonState::Released);
    (0..20).for_each(|_| app.update());
    assert_eq!(held_ids(&app), [before[0], before[1], id]);

    // A bulletin goes into the slot that was clicked, though an earlier one is empty too.
    click_on(&mut app, slot(3));
    assert_eq!(state(&app).loadout_tab, 1, "the slot turns the list to its kind");
    settle(&mut app);
    for which in 3..6 {
        let at = place(&mut app, slot(which)).center();
        click_at(&mut app, at, MouseButton::Right);
    }
    assert_eq!(held_ids(&app), [0; 3]);
    let spare = spare_cards(&mut app, 2);
    click_on(&mut app, slot(4));
    click_on(&mut app, LobbyButton::LoadoutCard(spare[0].0));
    assert_eq!(held_ids(&app), [0, spare[0].1, 0]);
    // Without a slot clicked for it, the first empty one.
    click_on(&mut app, LobbyButton::LoadoutCard(spare[1].0));
    assert_eq!(held_ids(&app), [spare[1].1, spare[0].1, 0]);

    // A bulletin dragged into another slot than the one clicked is not written over by the next.
    for which in 3..6 {
        let at = place(&mut app, slot(which)).center();
        click_at(&mut app, at, MouseButton::Right);
    }
    let spare = spare_cards(&mut app, 2);
    click_on(&mut app, slot(3));
    let to = place(&mut app, slot(4)).center();
    drag(&mut app, LobbyButton::LoadoutCard(spare[0].0), to);
    click_on(&mut app, LobbyButton::LoadoutCard(spare[1].0));
    assert_eq!(held_ids(&app), [spare[1].1, spare[0].1, 0]);
}

/// A double click ends with the card equipped, whatever it was before, and each one fills the
/// next slot. Two clicks far apart in time take it on and off.
#[test]
fn a_double_click_fills_the_next_slot() {
    for tab in 0..2u8 {
        let mut app = picker(1920.0, 1080.0, Faction::UsForces, tab);
        for which in tab * 3..tab * 3 + 3 {
            let at = place(&mut app, slot(which)).center();
            click_at(&mut app, at, MouseButton::Right);
        }
        click_on(&mut app, slot(tab * 3));
        let spare = spare_cards(&mut app, 3);
        for (card, _) in &spare {
            click_on(&mut app, LobbyButton::LoadoutCard(*card));
            click_on(&mut app, LobbyButton::LoadoutCard(*card));
        }
        let want = [spare[0].1, spare[1].1, spare[2].1];
        assert_eq!(held_ids(&app), want, "tab {tab}");
        // On one that is equipped.
        click_on(&mut app, LobbyButton::LoadoutCard(spare[1].0));
        assert!(!held_ids(&app).contains(&want[1]), "the first click takes it off");
        click_on(&mut app, LobbyButton::LoadoutCard(spare[1].0));
        assert_eq!(held_ids(&app), want, "tab {tab}: and the second puts it back");
        // Slowly.
        click_on(&mut app, LobbyButton::LoadoutCard(spare[2].0));
        let long_ago = Instant::now().checked_sub(std::time::Duration::from_secs(5)).unwrap();
        app.world_mut().resource_mut::<LobbyState>().loadout_picker.last_click.as_mut().unwrap().at = long_ago;
        click_on(&mut app, LobbyButton::LoadoutCard(spare[2].0));
        assert_eq!(held_ids(&app), want, "tab {tab}: on again");
        assert!(state(&app).loadout_picker.last_click.is_some(), "as a first click");
    }
}

/// Whatever ends a drag early ends it without a trace: letting the button go afterwards over a
/// slot equips nothing, and the next drag works.
#[test]
fn a_drag_is_cancelled_cleanly() {
    type End = (&'static str, fn(&mut App));
    let ends: [End; 7] = [
        ("Escape", |app| dismiss_escape(&mut app.world_mut().resource_mut::<LobbyState>())),
        ("the window closed", |app| apply_button(&mut app.world_mut().resource_mut::<LobbyState>(), LobbyButton::CloseLoadout)),
        ("another tab", |app| apply_button(&mut app.world_mut().resource_mut::<LobbyState>(), LobbyButton::LoadoutTab(1))),
        ("another army", |app| {
            app.world_mut().resource_mut::<LobbyState>().lobby.slots[0].faction_code = Faction::Okw.code().to_string();
        }),
        ("focus lost", |app| {
            let window = with::<PrimaryWindow>(app)[0];
            app.world_mut().get_mut::<Window>(window).unwrap().focused = false;
        }),
        ("the loading screen", |app| app.world_mut().resource_mut::<LobbyState>().loading_visible = true),
        ("the right button", |app| mouse(app, MouseButton::Right, ButtonState::Pressed)),
    ];
    for (what, end) in ends {
        let mut app = picker(1920.0, 1080.0, Faction::Wehrmacht, 0);
        let to = place(&mut app, slot(1)).center();
        let (card, id) = spare_cards(&mut app, 1)[0];
        carry(&mut app, LobbyButton::LoadoutCard(card), to);
        assert!(drag_open(state(&app)) && ghost(&mut app).is_some());
        end(&mut app);
        app.update();
        assert!(!drag_open(state(&app)), "{what}");
        assert_eq!((ghost(&mut app), lit(&mut app)), (None, Vec::new()), "{what}");
        let (commanders, bulletins) = (state(&app).local_retail_commanders, state(&app).local_retail_bulletins);
        assert!(!commanders.contains(&id), "{what}");
        mouse(&mut app, MouseButton::Left, ButtonState::Released);
        app.update();
        assert_eq!((state(&app).local_retail_commanders, state(&app).local_retail_bulletins), (commanders, bulletins), "{what}");
        assert!(state(&app).loadout_context.is_none(), "{what}: no slot menu either");

        // Back to where a drag can start, it does.
        mouse(&mut app, MouseButton::Right, ButtonState::Released);
        let window = with::<PrimaryWindow>(&mut app)[0];
        app.world_mut().get_mut::<Window>(window).unwrap().focused = true;
        {
            let mut state = app.world_mut().resource_mut::<LobbyState>();
            state.loading_visible = false;
            open_loadout(&mut state, 0);
        }
        settle(&mut app);
        let (card, id) = spare_cards(&mut app, 1)[0];
        drag(&mut app, LobbyButton::LoadoutCard(card), to);
        assert_eq!(state(&app).local_retail_commanders[1], id, "{what}");
    }
}

/// Escape puts back what is carried, and only the next press closes the window.
#[test]
fn escape_puts_the_item_back_before_it_closes_the_window() {
    let mut app = picker(1920.0, 1080.0, Faction::Soviet, 0);
    let to = place(&mut app, slot(1)).center();
    carry(&mut app, slot(0), to);
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    assert!(cancel_drag(&mut lobby) && lobby.loadout_open);
    assert!(!cancel_drag(&mut lobby), "nothing left to put back");
    mouse(&mut app, MouseButton::Left, ButtonState::Released);
    // A press that has not moved is no layer of its own.
    point(&mut app, to);
    mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    assert!(!drag_open(&lobby) && !cancel_drag(&mut lobby));
    dismiss_escape(&mut lobby);
    assert!(!lobby.loadout_open);
}

/// The right button on a card still opens its menu of slots, and a pick there is said in the
/// window.
#[test]
fn a_right_click_on_a_card_opens_its_slot_menu() {
    let mut app = picker(1920.0, 1080.0, Faction::Soviet, 0);
    let (card, id) = spare_cards(&mut app, 1)[0];
    let at = place(&mut app, LobbyButton::LoadoutCard(card)).center();
    click_at(&mut app, at, MouseButton::Right);
    assert_eq!(state(&app).loadout_context, Some(card));
    click_on(&mut app, LobbyButton::LoadoutContextSlot(2));
    assert_eq!(state(&app).local_retail_commanders[2], id);
    assert!(state(&app).loadout_context.is_none() && state(&app).loadout_picker.note.ends_with("equipped in Slot 3."));
    // Beside the menu it closes, and what lies under it is not touched.
    click_at(&mut app, at, MouseButton::Right);
    let before = held_ids(&app);
    let on_a_slot = place(&mut app, slot(1)).center();
    click_at(&mut app, on_a_slot, MouseButton::Right);
    assert!(state(&app).loadout_context.is_none());
    assert_eq!(held_ids(&app), before);
}
