use super::*;
use crate::lobby::loadout_drag::tests::{WINDOWS, place, point, settle, state};
use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, with};

fn picker(w: f32, h: f32, army: Faction, tab: u8) -> App {
    crate::lobby::loadout_drag::tests::picker(w, h, army, tab)
}

/// The words of `role` in the dossier, while they are on screen.
pub(crate) fn said(app: &mut App, role: CommanderPreviewText) -> Option<String> {
    let mut found = app.world_mut().query::<(Entity, &CommanderCardHost, &CommanderPreviewText)>();
    let e = found.iter(app.world()).find(|(_, host, is)| **host == CommanderCardHost::Dossier && **is == role).map(|(e, ..)| e).unwrap();
    rect_of(app.world(), e)?;
    Some(app.world().get::<Text>(e).unwrap().0.clone())
}

fn effect(app: &mut App) -> Option<String> {
    let e = with::<DossierEffect>(app)[0];
    rect_of(app.world(), e)?;
    Some(app.world().get::<Text>(e).unwrap().0.clone())
}

/// Opened, it shows what is in the slot the next card goes into; then whatever the pointer rested
/// on last, until another list is opened.
#[test]
fn it_shows_what_the_pointer_rested_on_last() {
    let mut app = picker(1920.0, 1080.0, Faction::Soviet, 0);
    let first = loadout_slots::slot_entry(state(&app), 0).map(loadout_slots::entry_name).unwrap();
    assert_eq!(said(&mut app, CommanderPreviewText::Title), Some(first.clone()));
    let other = (0..COMMANDER_SLOTS as u8).find(|i| card_entry(state(&app), *i).is_some() && !card_equipped(state(&app), *i)).unwrap();
    let Some(LoadoutEntry::Commander(row)) = card_entry(state(&app), other) else { panic!("a commander") };
    let card = place(&mut app, LobbyButton::LoadoutCard(other));
    for at in [card.center(), Vec2::new(4.0, 4.0)] {
        point(&mut app, at);
        settle(&mut app);
        assert_eq!(said(&mut app, CommanderPreviewText::Title), Some(roster_text(row.name)), "at {at:?}");
        assert!(said(&mut app, CommanderPreviewText::Subtitle).unwrap().ends_with("Click to equip"));
    }
    app.world_mut().resource_mut::<LobbyState>().loadout_focus = 3;
    set_loadout_tab(&mut app.world_mut().resource_mut::<LobbyState>(), 1);
    settle(&mut app);
    let bulletin = loadout_slots::slot_entry(state(&app), 3).unwrap();
    assert_eq!(said(&mut app, CommanderPreviewText::Title), Some(loadout_slots::entry_name(bulletin)));
    assert_eq!(effect(&mut app), Some(entry_summary(bulletin)));
    assert_eq!(said(&mut app, CommanderPreviewText::Name(0)), None, "a bulletin has no abilities");
}

/// Every commander's five abilities with their points, and every word of a bulletin, stand on the
/// sheet in full, clear of each other.
#[test]
fn it_holds_every_commander_and_bulletin_in_full() {
    for (w, h) in WINDOWS {
        for tab in 0..2u8 {
            let mut app = picker(w, h, Faction::Soviet, tab);
            let sheet = with::<LoadoutDossier>(&mut app)[0];
            let sheet = rect_of(app.world(), sheet).unwrap();
            let ids: Vec<(u32, LoadoutEntry)> = (0..=u8::MAX)
                .filter_map(|i| card_entry(state(&app), i))
                .filter(|entry| entry.is_playable())
                .map(|entry| match entry {
                    LoadoutEntry::Commander(row) => (row.server_id, entry),
                    LoadoutEntry::RetailBulletin(row, _) => (row.server_id, entry),
                })
                .collect();
            for (id, entry) in ids {
                {
                    let mut state = app.world_mut().resource_mut::<LobbyState>();
                    state.loadout_focus = tab * 3;
                    match entry {
                        LoadoutEntry::Commander(_) => state.local_retail_commanders[0] = id,
                        LoadoutEntry::RetailBulletin(..) => state.local_retail_bulletins[0] = Some(id),
                    }
                }
                (0..3).for_each(|_| app.update());
                let what = format!("{w}x{h} {}", loadout_slots::entry_name(entry));
                assert_eq!(said(&mut app, CommanderPreviewText::Title), Some(loadout_slots::entry_name(entry)), "{what}");
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
                if tab == 1 {
                    assert_eq!(effect(&mut app), Some(entry_summary(entry)), "{what}");
                    continue;
                }
                for i in 0..5 {
                    assert!(said(&mut app, CommanderPreviewText::Name(i)).is_some_and(|name| !name.is_empty()), "{what}: ability {i}");
                    assert!(said(&mut app, CommanderPreviewText::Cp(i)).is_some_and(|cp| cp.ends_with(" CP")), "{what}: ability {i}");
                }
            }
            let mut words = app.world_mut().query::<(Entity, &CommanderCardHost, &CommanderPreviewText)>();
            let words: Vec<Entity> = words.iter(app.world()).filter(|(_, host, _)| **host == CommanderCardHost::Dossier).map(|(e, ..)| e).collect();
            let boxes: Vec<Rect> = words.into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            for (i, part) in boxes.iter().enumerate() {
                assert!(sheet.contains(part.min) && sheet.contains(part.max), "{w}x{h}: {part:?} leaves {sheet:?}");
                assert!(boxes[i + 1..].iter().all(|other| !overlap(*part, *other)), "{w}x{h}: {part:?}");
            }
        }
    }
}
