use std::sync::Arc;

use super::*;
use crate::lobby::friends_ui::{DrawerTab, FriendsPlugin};
use crate::lobby::online::OnlineState;
use crate::party_and_ladder::PartyAndLadderPlugin;
use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
use crate::ui_chrome_tests::{rect_of, ui_app, with};

const LONG: &str = "Oberstleutnant Wolfgang Longname";

fn drawer(w: f32, h: f32, name: &str, key: bool) -> App {
    let mut app = ui_app(w, h);
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.player_name = name.into();
    lobby.identity = key.then(|| Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
    let mut online = OnlineState::default();
    online.social.open_drawer(DrawerTab::Friends);
    app.insert_resource(lobby).insert_resource(online);
    app.add_plugins((PartyAndLadderPlugin, FriendsPlugin { live: false }));
    app.add_systems(Update, crate::lobby::fit_lobby_button_labels);
    settle(&mut app);
    app
}

/// What the line says, if it is on screen.
fn line(app: &mut App) -> Option<(String, String, String)> {
    let [name, tag, copy] = [OwnTagText::Name, OwnTagText::Tag, OwnTagText::Copy].map(|part| {
        let text = with::<OwnTagText>(app).into_iter().find(|e| app.world().get(*e) == Some(&part))?;
        rect_of(app.world(), text)?;
        Some(app.world().get::<Text>(text)?.0.clone())
    });
    Some((name?, tag?, copy?))
}

#[test]
fn the_drawer_says_by_which_name_friends_can_add_the_player() {
    for (w, h) in SIZES {
        for name in ["Anna", LONG] {
            let mut app = drawer(w, h, name, true);
            let key = app.world().resource::<LobbyState>().pubkey_hex().unwrap();
            let (shown, tag, copy) = line(&mut app).expect("the line");
            assert_eq!(tag, format!("#{}", poz2_net::discriminator_from_pubkey(&key).unwrap()));
            assert!(name.starts_with(shown.trim_end_matches('\u{2026}')) && copy == "COPY", "{shown} {copy}");
            check_layout(&mut app, &format!("{w}x{h} {name}"));
            let texts = app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect::<Vec<_>>();
            assert!(texts.iter().all(|t| !t.contains(&key[..12])), "the key itself is nobody's business");
        }
    }
}

#[test]
fn without_a_key_or_a_name_there_is_no_tag() {
    assert_eq!(line(&mut drawer(1280.0, 720.0, "Anna", false)), None);
    let unnamed = LobbyState::new(Vec::new(), "maps/test.sgb", true).player_name;
    assert_eq!(line(&mut drawer(1280.0, 720.0, &unnamed, true)), None);
}

/// The button tells what became of the click, and is itself again a moment later. Tests have no
/// clipboard.
#[test]
fn the_button_answers_a_click() {
    let mut app = drawer(1280.0, 720.0, "Anna", true);
    let button = with::<CopyOwnTag>(&mut app)[0];
    app.world_mut().entity_mut(button).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    assert_eq!(line(&mut app).unwrap().2, "FAILED");
}

/// A name that reads like a tagged one is still followed by the tag that counts.
#[test]
fn a_name_with_digits_behind_a_hash_keeps_them() {
    let mut app = drawer(1280.0, 720.0, "C#1999", true);
    let (name, tag, _) = line(&mut app).unwrap();
    assert!((name == "C#1999" && tag.len() == 5) || tag == "#1999", "{name}{tag}");
}
