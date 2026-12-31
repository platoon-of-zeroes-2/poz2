//! The "AI Coach" tab of Match Stats: three to six turning points of the match, each with the
//! time, what happened and what to do about it.
//!
//! The lines come from [`poz2_sim::SimWorld::coach_highlights`], which reads the recorded
//! match and changes nothing. This module only draws them: [`spawn_coach_page`] lays the
//! rows out once, [`fill_coach_page`] fills them while the tab is on show.

use bevy::ecs::system::EntityCommands;
use bevy::prelude::*;
use poz2_sim::match_play::match_analytics::{COACH_MAX_LINES, CoachHighlight, CoachTopic};

use crate::SimResource;
use crate::ui_theme::hairline;
use crate::postgame::{
    COACH_TAB, CRIMSON_INK, GRADE_GOOD, INK, LABEL_INK, PostgameState, handle_postgame_ui,
};

/// Room for `11:00-13:30`.
const WHEN_W: f32 = 104.0;
const TAG_W: f32 = 84.0;

/// One highlight's row; hidden when the match had fewer.
#[derive(Component, Clone, Copy)]
pub(crate) struct CoachRow(usize);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoachPart {
    When,
    Tag,
    Fact,
    Advice,
}

#[derive(Component, Clone, Copy)]
pub(crate) struct CoachText {
    row: usize,
    part: CoachPart,
}

pub struct AiCoachPlugin;

impl Plugin for AiCoachPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, fill_coach_page.after(handle_postgame_ui));
    }
}

/// The word and ink that say whether a line is praise or a lesson, so that colour is never
/// the only sign.
fn tag(line: &CoachHighlight) -> (&'static str, Color) {
    match (line.praise, line.topic) {
        (true, CoachTopic::Mvp) => ("MVP", GRADE_GOOD),
        (true, _) => ("STRENGTH", GRADE_GOOD),
        (false, _) => ("IMPROVE", CRIMSON_INK),
    }
}

/// `watch for red smoke` as a sentence of its own.
fn sentence(advice: &str) -> String {
    let mut chars = advice.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn text_of(line: &CoachHighlight, part: CoachPart) -> (String, Color) {
    match part {
        CoachPart::When => (line.when(), LABEL_INK),
        CoachPart::Tag => {
            let (word, ink) = tag(line);
            (word.to_string(), ink)
        }
        CoachPart::Fact => (line.fact.clone(), INK),
        CoachPart::Advice => (sentence(&line.advice), LABEL_INK),
    }
}

fn spawn_label<'a>(
    parent: &'a mut ChildSpawnerCommands<'_>,
    text: &str,
    size: f32,
    ink: Color,
    node: Node,
) -> EntityCommands<'a> {
    let font = TextFont { font_size: FontSize::Px(size), ..default() };
    parent.spawn((Text::new(text), font, TextColor(ink), node, Pickable::IGNORE))
}

/// The page inside the tab's panel.
pub(crate) fn spawn_coach_page(panel: &mut ChildSpawnerCommands<'_>) {
    spawn_label(panel, "Turning Points", 22.0, INK, Node { flex_shrink: 0.0, ..default() });
    let margin = UiRect::bottom(Val::Px(10.0));
    let under = Node { flex_shrink: 0.0, margin, ..default() };
    spawn_label(panel, "What decided this match for you, read from its recorded events.", 15.0, LABEL_INK, under);
    for row in 0..COACH_MAX_LINES {
        panel
            .spawn((
                CoachRow(row),
                Node {
                    width: Val::Percent(100.0),
                    display: Display::None,
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    padding: UiRect::bottom(Val::Px(8.0)),
                    ..default()
                },
            ))
            .with_children(|entry| {
                hairline(entry);
                entry.spawn(Node { column_gap: Val::Px(12.0), ..default() }).with_children(|line| {
                let put = |parent: &mut ChildSpawnerCommands<'_>, part, size, ink, width: Option<f32>| {
                    let node = match width {
                        Some(w) => Node { width: Val::Px(w), flex_shrink: 0.0, ..default() },
                        None => Node { max_width: Val::Percent(100.0), ..default() },
                    };
                    spawn_label(parent, "", size, ink, node).insert(CoachText { row, part });
                };
                put(line, CoachPart::When, 16.0, LABEL_INK, Some(WHEN_W));
                put(line, CoachPart::Tag, 16.0, INK, Some(TAG_W));
                line.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    row_gap: Val::Px(2.0),
                    ..default()
                })
                .with_children(|words| {
                    put(words, CoachPart::Fact, 17.0, INK, None);
                    put(words, CoachPart::Advice, 15.0, LABEL_INK, None);
                });
                });
            });
    }
}

/// Fill the rows while the tab is on show.
pub(crate) fn fill_coach_page(
    state: Res<PostgameState>,
    sim: Res<SimResource>,
    mut rows: Query<(&CoachRow, &mut Node)>,
    mut texts: Query<(&CoachText, &mut Text, &mut TextColor)>,
) {
    if !state.stats_open || state.active_tab != COACH_TAB {
        return;
    }
    let lines = sim.world.coach_highlights(sim.local_player_id);
    for (row, mut node) in &mut rows {
        let display = if row.0 < lines.len() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    for (cell, mut text, mut color) in &mut texts {
        let (value, ink) =
            lines.get(cell.row).map_or((String::new(), INK), |line| text_of(line, cell.part));
        if text.0 != value {
            text.0 = value;
        }
        if color.0 != ink {
            color.0 = ink;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::UiIconBank;
    use crate::input::PlayerControlState;
    use crate::postgame::{PgSheet, seat_name, spawn_postgame_ui};
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, ui_app, with};
    use poz2_net::SlotController;
    use poz2_sim::ai_personas::by_id;
    use poz2_sim::{Faction, MatchSetup, PointKind, SimWorld, SquadRole, TacticalAiController};

    /// Four minutes of a 1v1 with a bit of everything in it: a fight, a victory point the
    /// enemy holds, money lying about and a tank nobody can answer.
    fn lost_match() -> SimResource {
        let mut map = crate::m20_replay_tests::flat_world(90).map().clone();
        map.info.points.push(poz2_map::MapPoint {
            x: 0.0,
            y: 60.0,
            owner_id: -1,
            ebp_name: "victory_point".into(),
        });
        let players = vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)];
        let setup = MatchSetup { seed: 90, players };
        let mut w = SimWorld::from_map_with_setup(map, Default::default(), &setup);
        for (pid, role) in
            [(0, SquadRole::LineInfantry), (1, SquadRole::MachineGun), (1, SquadRole::LightTank)]
        {
            let id = w.spawn_squad(pid, role).expect("a squad");
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (f32::from(pid) * 14.0 - 7.0, id as f32);
            sq.target_pos = None;
        }
        for _ in 0..8 * 240 {
            for pt in w.points.iter_mut().filter(|p| p.kind == PointKind::Victory) {
                pt.owner_team = Some(1);
            }
            w.players[0].resources.manpower = 900.0;
            w.step();
        }
        w.winner_team = Some(1);
        let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(w);
        sim.slot_controllers = vec![
            SlotController::Human { name: "Anna".into(), connected: true },
            SlotController::TacticalAi,
        ];
        sim
    }

    fn coach_app(w: f32, h: f32, sim: SimResource) -> App {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>();
        app.insert_resource(PostgameState { stats_open: true, active_tab: COACH_TAB, ..default() });
        app.insert_resource(sim);
        app.add_systems(Update, handle_postgame_ui).add_plugins(AiCoachPlugin);
        let bank = app.world_mut().remove_resource::<UiIconBank>().expect("icon bank");
        app.world_mut().resource_scope(|world, mut images: Mut<Assets<Image>>| {
            world.resource_scope(|world, mut state: Mut<PostgameState>| {
                spawn_postgame_ui(&mut world.commands(), &mut images, &mut state, &bank);
            });
        });
        app.world_mut().flush();
        app.insert_resource(bank);
        for _ in 0..5 {
            app.update();
        }
        app
    }

    /// The lines of the sim, whole, on the paper and clear of each other at every size.
    #[test]
    fn the_coach_tab_shows_every_highlight_on_the_paper_at_every_resolution() {
        let want = lost_match().world.coach_highlights(0);
        assert!(want.len() >= 4, "{}", want.len());
        for topic in [CoachTopic::VictoryPoints, CoachTopic::Floating, CoachTopic::AntiTank] {
            assert!(want.iter().any(|h| h.topic == topic), "{topic:?}");
        }
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut app = coach_app(w, h, lost_match());
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            let sheet = with::<PgSheet>(&mut app)[0];
            let sheet = rect_of(app.world(), sheet).expect("the sheet");
            let cells: Vec<(Entity, CoachText, String)> = app
                .world_mut()
                .query::<(Entity, &CoachText, &Text)>()
                .iter(app.world())
                .map(|(e, c, t)| (e, *c, t.0.clone()))
                .collect();
            let shown: Vec<(CoachText, String, Rect)> = cells
                .into_iter()
                .filter_map(|(e, c, t)| Some((c, t, rect_of(app.world(), e)?)))
                .collect();
            assert_eq!(shown.len(), want.len() * 4, "{w}x{h}: spare rows are hidden");
            for (cell, text, rect) in &shown {
                assert_eq!(*text, text_of(&want[cell.row], cell.part).0, "{w}x{h}");
                assert!(
                    rect.min.x >= sheet.min.x + 30.0
                        && rect.max.x <= sheet.max.x - 30.0
                        && rect.max.y <= sheet.max.y - 16.0,
                    "{w}x{h}: {text:?} {rect:?} off the paper {sheet:?}"
                );
            }
            for (i, (_, a, ra)) in shown.iter().enumerate() {
                for (_, b, rb) in &shown[i + 1..] {
                    assert!(!overlap(*ra, *rb), "{w}x{h}: {a:?} over {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_line_says_in_words_whether_it_is_praise() {
        for line in lost_match().world.coach_highlights(0) {
            let (word, _) = tag(&line);
            assert_eq!(word == "IMPROVE", !line.praise, "{}", line.line());
            assert!(text_of(&line, CoachPart::Advice).0.starts_with(char::is_uppercase));
        }
    }

    /// The scorecard, the in-game strips and the saved replay all call a general by name.
    #[test]
    fn a_general_goes_by_name_on_the_scorecard_and_in_the_replay() {
        let mut sim = lost_match();
        let plain = |p| TacticalAiController::new_with_level(p, 10);
        sim.ais = vec![plain(0), plain(1)];
        // Numbered as in the player list, so three of them are told apart.
        assert_eq!(seat_name(&sim, 1, Faction::Wehrmacht), "CPU 2");
        let rommel = by_id("general:german:rommel").unwrap();
        sim.ais[1] = plain(1).with_persona(rommel, 90, 1);
        assert_eq!(seat_name(&sim, 1, Faction::Wehrmacht), "Rommel");
        assert_eq!(seat_name(&sim, 0, Faction::Soviet), "Anna");
        let mut names = vec!["Anna".to_string(), "CPU".to_string()];
        crate::postgame::name_generals(&mut names, &sim.ais);
        assert_eq!(names, ["Anna", "Rommel"]);
    }
}
