use super::*;
use crate::party_and_ladder::tests::SIZES;
use crate::ui_chrome_tests::{cut_texts, lobby_app, overlap, plate_of, rect_of, with};

fn picker(w: f32, h: f32, army: Faction, tab: u8) -> App {
    let mut app = lobby_app(w, h);
    app.add_systems(Update, dress_loadout_cards.after(handle_lobby_ui_and_network));
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.lobby.slots[0].faction_code = army.code().to_string();
        reconcile_loadout(&mut state);
        state.open = true;
        state.loadout_open = true;
        state.loadout_tab = tab;
        state.loadout_focus = tab * 3;
    }
    for _ in 0..6 {
        app.update();
    }
    app
}

/// The cards on show, by their picker index.
fn cards(app: &mut App) -> Vec<(u8, Entity)> {
    with::<LobbyButton>(app)
        .into_iter()
        .filter_map(|e| match app.world().get::<LobbyButton>(e) {
            Some(LobbyButton::LoadoutCard(i)) if rect_of(app.world(), e).is_some() => Some((*i, e)),
            _ => None,
        })
        .collect()
}

fn text_of(app: &mut App, role: LobbyTextRole) -> (Entity, String) {
    let e = with::<LobbyTextRole>(app)
        .into_iter()
        .find(|e| *app.world().get::<LobbyTextRole>(*e).unwrap() == role)
        .unwrap();
    (e, app.world().get::<Text>(e).unwrap().0.clone())
}

/// Every name, badge and description stands inside its card in full, at every window size.
#[test]
fn a_card_holds_its_whole_description() {
    for (w, h) in SIZES {
        for (army, tab) in [(Faction::Wehrmacht, 0), (Faction::Wehrmacht, 1), (Faction::Soviet, 1), (Faction::British, 1)] {
            let mut app = picker(w, h, army, tab);
            let what = format!("{w}x{h} {army:?} tab {tab}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            let cards = cards(&mut app);
            assert!(cards.len() >= 3, "{what}: {} cards", cards.len());
            for (n, (index, card)) in cards.iter().enumerate() {
                let rect = rect_of(app.world(), *card).unwrap();
                let mut lines = Vec::new();
                for role in [
                    LobbyTextRole::LoadoutCardTitle(*index),
                    LobbyTextRole::LoadoutMark(*index),
                    LobbyTextRole::LoadoutCardSummary(*index),
                ] {
                    let (e, line) = text_of(&mut app, role);
                    assert!(!line.is_empty() && !line.contains('\u{2026}'), "{what}: {line:?}");
                    let r = rect_of(app.world(), e).unwrap();
                    let laid = app.world().get::<bevy::text::TextLayoutInfo>(e).unwrap().size;
                    assert!(laid.y <= r.height() + 1.5, "{what}: {line:?} is {laid:?} in {r:?}");
                    assert!(rect.contains(r.min) && rect.contains(r.max), "{what}: {line:?} outside its card");
                    for (other, seen) in &lines {
                        assert!(!overlap(r, *other), "{what}: {line:?} over {seen:?}");
                    }
                    lines.push((r, line));
                }
                for (_, other) in &cards[n + 1..] {
                    assert!(!overlap(rect, rect_of(app.world(), *other).unwrap()), "{what}: cards overlap");
                }
                if let Some(LoadoutEntry::RetailBulletin(row, _)) =
                    card_entry(app.world().resource::<LobbyState>(), *index)
                {
                    assert!(lines[2].1.starts_with(&roster_text(row.effect)), "{what}: {:?}", lines[2].1);
                }
            }
        }
    }
}

/// Cards wear the dossier of their side, gold-rimmed when equipped, never the woven retail tile.
#[test]
fn cards_are_dossiers_in_the_colour_of_their_army() {
    for (army, plain, equipped) in [
        (Faction::British, Plate::DossierAllies, Plate::DossierAlliesOn),
        (Faction::Okw, Plate::DossierAxis, Plate::DossierAxisOn),
    ] {
        for tab in 0..2 {
            let mut app = picker(1920.0, 1080.0, army, tab);
            let mut on = 0;
            for (index, card) in cards(&mut app) {
                let state = app.world().resource::<LobbyState>();
                let slot = card_slot_number(state, index);
                let locked = card_entry(state, index).is_some_and(|e| !e.is_playable());
                let badge = text_of(&mut app, LobbyTextRole::LoadoutMark(index)).1;
                match slot {
                    Some(n) => {
                        on += 1;
                        assert_eq!(badge, format!("Equipped - Slot {n}"));
                        assert_eq!(plate_of(&app, card), Some(equipped), "{army:?} card {index}");
                    }
                    None => {
                        assert_eq!(plate_of(&app, card), Some(plain), "{army:?} card {index}");
                        assert!(locked || ["Supported", "No effect here"].contains(&badge.as_str()), "{badge}");
                    }
                }
            }
            assert_eq!(on, 3, "{army:?} tab {tab}");
            // The tiles on the seat follow the army as well.
            for e in with::<LobbyButton>(&mut app) {
                if let Some(LobbyButton::LoadoutChip { slot: 0, .. }) = app.world().get::<LobbyButton>(e) {
                    assert_eq!(app.world().get::<Chrome>(e), Some(&Chrome::Slot(Side::of(army.code()))));
                }
            }
        }
    }
}
