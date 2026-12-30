use poz2_net::SlotController;
use poz2_sim::{Faction, SimCommand};

use super::super::{TeamOverlayPanel, sync_m41_hud};
use super::*;
use crate::hud_scale::{HudScale, ui_scale_for};
use crate::minimap::MinimapInteractive;
use crate::observer_hud::tests::four_v_four;
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, spawn_screen, ui_app, with};

const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

/// Pick the first commander of `player`'s own three.
fn pick(sim: &mut SimResource, player: u8) -> &'static RetailCommander {
    let seat = &mut sim.world.players[usize::from(player)];
    seat.active_retail_commander = Some(seat.faction.default_retail_commanders()[0]);
    let commander = sim.world.active_retail_commander(player).expect("picked");
    assert_eq!(commander.doctrine().len(), usize::from(ABILITIES));
    commander
}

/// The match HUD of `local` with the Team Status panel pinned open.
fn panel_app(w: f32, h: f32, scale: HudScale, sim: SimResource) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), scale, true)));
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let minimap = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
    let mut ctrl = PlayerControlState::default();
    (ctrl.team_overlay.pinned, ctrl.team_overlay.visible) = (true, true);
    app.insert_resource(sim)
        .insert_resource(ctrl)
        .add_message::<crate::audio::GameSfx>()
        .add_systems(Update, (sync_m41_hud, paint_team_commanders, place_team_column).chain());
    spawn_screen(&mut app, |commands, icons| {
        crate::spawn_hud(commands, icons);
        crate::minimap::spawn_minimap_and_tacmap(commands, &minimap, None, None);
        super::super::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
    });
    app
}

fn part<T: Component>(app: &mut App, is: impl Fn(&T) -> bool) -> Entity {
    with::<T>(app).into_iter().find(|e| is(app.world().get::<T>(*e).unwrap())).expect("a part of the panel")
}

fn rect<T: Component>(app: &mut App, is: impl Fn(&T) -> bool) -> Option<Rect> {
    let part = part(app, is);
    rect_of(app.world(), part)
}

fn point_at(app: &mut App, row: Option<u8>) {
    for well in with::<CommanderWell>(app) {
        let over = app.world().get::<CommanderWell>(well).map(|w| w.0) == row;
        *app.world_mut().get_mut::<Interaction>(well).unwrap() = if over { Interaction::Hovered } else { Interaction::None };
    }
    for _ in 0..3 {
        // Bevy's own focus system would take the pointer off again: only the panel runs.
        app.world_mut().run_schedule(Update);
        app.world_mut().run_schedule(PostUpdate);
    }
}

/// A picked commander has his portrait, any other seat the dark figure with a question mark.
#[test]
fn a_teammate_shows_his_commander_or_a_shade() {
    for local in [0u8, 1] {
        let mut sim = four_v_four();
        sim.local_player_id = local;
        let mate = local + 2;
        pick(&mut sim, mate);
        // The other side's pick must not turn up anywhere.
        pick(&mut sim, 1 - local);
        let rows = team_status_rows(&sim.world, local, |_| Default::default());
        assert_eq!(rows.iter().map(|r| r.player_id % 2).collect::<Vec<_>>(), [local; 4], "teammates only");
        let own = rows.iter().position(|r| r.player_id == local).unwrap() as u8;
        let picked = rows.iter().position(|r| r.player_id == mate).unwrap() as u8;
        let mut app = panel_app(1920.0, 1080.0, HudScale::Auto, sim);
        let art = !app.world().resource::<UiIconBank>().handles.is_empty();
        for (row, commander) in [(own, false), (picked, art)] {
            assert_eq!(rect::<CommanderFace>(&mut app, |f| f.0 == row).is_some(), commander, "row {row}");
            assert_eq!(rect::<CommanderShade>(&mut app, |s| s.0 == row).is_some(), !commander, "row {row}");
        }
    }
}

/// Pointing at the portrait opens the five abilities with their Command Points, beside the
/// panel and on the screen; at a shade nothing opens.
#[test]
fn pointing_at_a_commander_shows_his_five_abilities() {
    let small_and_big = [(SCREENS[0], HudScale::P150), (SCREENS[3], HudScale::P75)];
    for ((w, h), scale) in SCREENS.map(|s| (s, HudScale::Auto)).into_iter().chain(small_and_big) {
        let what = format!("{w}x{h} {scale:?}");
        let mut sim = four_v_four();
        let commander = pick(&mut sim, 6);
        let want = commander_preview_of(Some(&sim.world.stats), commander);
        let mut app = panel_app(w, h, scale, sim);
        let k = app.world().resource::<UiScale>().0;
        assert!(with::<AbilityStrip>(&mut app).into_iter().all(|e| rect_of(app.world(), e).is_none()), "{what}");
        point_at(&mut app, Some(0));
        assert!(rect::<AbilityStrip>(&mut app, |s| s.0 == 0).is_none(), "{what}: no commander, no strip");

        point_at(&mut app, Some(3));
        let strip = rect::<AbilityStrip>(&mut app, |s| s.0 == 3).unwrap_or_else(|| panic!("{what}: the strip"));
        let open = with::<AbilityStrip>(&mut app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
        assert_eq!(open.count(), 1, "{what}");
        let panel = rect::<TeamOverlayPanel>(&mut app, |_| true).unwrap();
        assert!(!overlap(strip, panel), "{what}: {strip:?} on {panel:?}");
        assert!(strip.max.x <= w / k && strip.max.y <= h / k && strip.min.y >= 0.0, "{what}: {strip:?}");
        for slot in 0..ABILITIES {
            let cost = part::<StripText>(&mut app, |t| *t == StripText::Cost { row: 3, slot });
            let ability = &want.abilities[usize::from(slot)];
            assert_eq!(app.world().get::<Text>(cost).unwrap().0, format!("{} CP", ability.cp), "{what}");
            let picture = part::<AbilityPicture>(&mut app, |p| (p.row, p.slot) == (3, slot));
            let at = rect_of(app.world(), picture).expect("a picture");
            assert!(strip.contains(at.min) && strip.contains(at.max), "{what}: {at:?} in {strip:?}");
            if let Some(icon) = app.world().resource::<UiIconBank>().get(&ability.icon) {
                assert_eq!(app.world().get::<ImageNode>(picture).unwrap().image, icon, "{what}: {}", ability.icon);
            }
        }
        let name = part::<StripText>(&mut app, |t| *t == StripText::Commander(3));
        assert_eq!(app.world().get::<Text>(name).unwrap().0, want.name);
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");

        point_at(&mut app, None);
        assert!(rect::<AbilityStrip>(&mut app, |s| s.0 == 3).is_none(), "{what}: gone with the pointer");
    }
}

/// The panel is as big as what it says: no empty right half, no room for seats nobody has, and
/// the longest name with the longest tag stays inside.
#[test]
fn the_panel_hugs_its_content() {
    for (w, h) in SCREENS {
        let what = format!("{w}x{h}");
        let panel_of = |app: &mut App| rect::<TeamOverlayPanel>(app, |_| true).expect("the panel");
        let mut app = panel_app(w, h, HudScale::Auto, four_v_four());
        let four = panel_of(&mut app);
        // It was 430 wide whatever it said.
        assert!(four.width() < 400.0, "{what}: {four:?}");
        let reach = with::<M41HudText>(&mut app)
            .into_iter()
            .filter_map(|e| rect_of(app.world(), e))
            .filter(|r| four.contains(r.center()))
            .map(|r| r.max.x)
            .fold(four.min.x, f32::max);
        assert!(four.max.x - reach < 110.0, "{what}: {} px of nothing", four.max.x - reach);
        for map in with::<MinimapInteractive>(&mut app) {
            if let Some(map) = rect_of(app.world(), map) {
                assert!(!overlap(four, map), "{what}: {four:?} on the minimap {map:?}");
            }
        }

        let world = crate::m20_replay_tests::flat_world(88);
        let mut app = panel_app(w, h, HudScale::Auto, crate::gui::m31_lane_c_hud_tests::sim_resource(world));
        let one = panel_of(&mut app);
        assert!(one.height() < four.height() - 100.0, "{what}: {one:?} against {four:?}");

        let mut sim = four_v_four();
        sim.slot_controllers[2] =
            SlotController::Human { name: "Oberfeldwebel Longname-Player".into(), connected: false };
        sim.world.apply_commands(2, &[SimCommand::SetAiTakeover { enabled: true }]);
        sim.world.step();
        let mut app = panel_app(w, h, HudScale::Auto, sim);
        let frame = panel_of(&mut app);
        let tag = part::<M41HudText>(&mut app, |t| *t == M41HudText::RowTag(1));
        assert_eq!(app.world().get::<Text>(tag).unwrap().0, "(Dropped - AI)");
        assert_eq!(app.world().get::<TextColor>(tag).unwrap().0, crate::player_names::SeatPilot::DroppedAi.color());
        let tag = rect_of(app.world(), tag).expect("the tag");
        assert!(frame.contains(tag.min) && frame.contains(tag.max), "{what}: {tag:?} in {frame:?}");
        assert!(frame.width() < 400.0, "{what}: {frame:?}");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
    }
}

/// With Allied Logistics every teammate has a row of buttons more. The panel still ends above the
/// minimap in both layouts, and its column stays on the screen.
#[test]
fn a_tall_panel_begins_higher_instead_of_covering_the_minimap() {
    use crate::hud_layout::HudLayout;
    for layout in HudLayout::ALL {
        for (w, h) in SCREENS {
            let what = format!("{layout:?} {w}x{h}");
            let mut sim = four_v_four();
            sim.world.rules = poz2_sim::MatchRules::allied_logistics();
            let mut app = panel_app(w, h, HudScale::Auto, sim);
            app.insert_resource(crate::lobby::GameOptions { hud_layout: layout, ..default() })
                .add_systems(Update, (crate::hud_scale::sync_minimap_size, crate::hud_layout::place_compact));
            for _ in 0..5 {
                app.update();
            }
            let panel = rect::<TeamOverlayPanel>(&mut app, |_| true).expect("the panel");
            for map in with::<MinimapInteractive>(&mut app) {
                if let Some(map) = rect_of(app.world(), map) {
                    assert!(!overlap(panel, map), "{what}: {panel:?} on the minimap {map:?}");
                }
            }
            let column = rect::<TeamColumn>(&mut app, |_| true).expect("the column");
            assert!(column.min.y >= COLUMN_HIGHEST - 1.0, "{what}: {column:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
        }
    }
}
