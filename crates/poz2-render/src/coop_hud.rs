//! Co-op Wave Defense on screen: the banner under the Victory Point ticker, and the wave
//! defense and sandbox rows of the lobby's Match Rules panel ([`ExtraRule`]).

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_sim::MatchRules;
use poz2_sim::coop_waves::{CoopDifficulty, CoopStatus, CoopSurvival, VICTORY_WAVE_CHOICES};

use crate::SimResource;
use crate::gui::{AiCopilotBanner, ReplayControlsBar};
use crate::lobby::{GOLD, LobbyRuleRow, LobbyState, M41LobbyButton, NetMode, PAPER};
use crate::observer_hud::{in_match, set_text, spawn_line};
use crate::ui_theme::{DarkGround, HudWindow, Skin};

/// The banner's top edge, under the ticker and its clock.
const BANNER_TOP: f32 = 66.0;
const BANNER_W: f32 = 470.0;
/// Under the pause and surrender banners, over the battlefield's labels.
const BANNER_Z: i32 = 39;

const RED: Color = Color::srgb(0.98, 0.45, 0.36);

// ---- the lobby rows ----------------------------------------------------------------------

/// A Match Rules row this module and the sandbox add to the lobby.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtraRule {
    /// Off, or a wave defense at one of its difficulties.
    CoopWaves,
    /// How many waves win it.
    WavesToWin,
    /// The sandbox tools. Offline matches only.
    Sandbox,
}

impl ExtraRule {
    pub fn label(self) -> &'static str {
        match self {
            Self::CoopWaves => "Co-op Wave Defense",
            Self::WavesToWin => "Waves to Win",
            Self::Sandbox => "Sandbox (offline)",
        }
    }

    /// Whether the lobby offers the row: a networked match has no sandbox.
    pub fn shown(self, net: &NetMode) -> bool {
        self != Self::Sandbox || matches!(net, NetMode::Offline)
    }

    /// Step the rule to its next choice, wrapping. The number of waves means nothing, and
    /// stays, while the wave defense is off.
    pub fn cycle(self, rules: &mut MatchRules) {
        match (self, &mut rules.coop_survival) {
            (Self::Sandbox, _) => rules.sandbox_mode = !rules.sandbox_mode,
            (Self::CoopWaves, coop) => {
                let next = match coop {
                    None => CoopDifficulty::ALL.first(),
                    Some(on) => CoopDifficulty::ALL.iter().skip_while(|d| **d != on.difficulty).nth(1),
                };
                *coop = next.map(|&difficulty| CoopSurvival { difficulty, ..coop.unwrap_or_default() });
            }
            (Self::WavesToWin, Some(on)) => {
                let at = VICTORY_WAVE_CHOICES.iter().position(|n| *n == on.victory_wave);
                on.victory_wave = VICTORY_WAVE_CHOICES[at.map_or(0, |i| (i + 1) % VICTORY_WAVE_CHOICES.len())];
            }
            (Self::WavesToWin, None) => {}
        }
    }

    pub fn value(self, rules: &MatchRules) -> String {
        match (self, rules.coop_survival) {
            (Self::Sandbox, _) => if rules.sandbox_mode { "On" } else { "Off" }.into(),
            (Self::CoopWaves, on) => on.map_or("Off", |on| on.difficulty.label()).into(),
            (Self::WavesToWin, None) => "-".into(),
            (Self::WavesToWin, Some(on)) if on.victory_wave == 0 => "Endless".into(),
            (Self::WavesToWin, Some(on)) => on.victory_wave.to_string(),
        }
    }

    /// Whether the row's button is lit.
    pub fn on(self, rules: &MatchRules) -> bool {
        if self == Self::Sandbox { rules.sandbox_mode } else { rules.coop_survival.is_some() }
    }
}

/// Take the whole row of a rule the lobby does not offer off the sheet, name and all: the lobby
/// itself only hides the row's button.
fn sync_extra_rule_rows(
    lobby: Option<Res<LobbyState>>,
    buttons: Query<(&M41LobbyButton, &ChildOf)>,
    mut rows: Query<&mut Node, With<LobbyRuleRow>>,
) {
    let Some(lobby) = lobby else { return };
    for (button, row) in &buttons {
        let Ok(mut node) = rows.get_mut(row.parent()) else { continue };
        let display = if lobby.m41_button_shown(*button) { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

/// What these rules add to the one-line summary of a match.
pub fn rules_summary(rules: &MatchRules) -> Vec<String> {
    let coop = rules.coop_survival.map(|on| {
        let waves = match on.victory_wave {
            0 => "endless".to_string(),
            n => format!("{n} waves"),
        };
        format!("Co-op Wave Defense ({}, {waves})", on.difficulty.label())
    });
    coop.into_iter().chain(rules.sandbox_mode.then(|| "Sandbox".to_string())).collect()
}

// ---- the banner --------------------------------------------------------------------------

/// `0:42`.
fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// `WAVE 3 / 10 — NEXT WAVE IN 0:42`.
pub fn banner_title(s: &CoopStatus) -> String {
    let next = s.next_wave_secs.map(clock);
    if s.wave == 0 {
        return format!("WAVE DEFENSE — FIRST WAVE IN {}", next.unwrap_or_else(|| clock(0)));
    }
    let wave = match s.victory_wave {
        0 => format!("WAVE {}", s.wave),
        last => format!("WAVE {} / {last}", s.wave),
    };
    match next {
        Some(next) => format!("{wave} — NEXT WAVE IN {next}"),
        None => format!("{wave} — FINAL WAVE"),
    }
}

pub fn banner_enemies(s: &CoopStatus) -> String {
    let left = match s.enemies {
        0 if s.wave == 0 => "Prepare your defenses".to_string(),
        0 => "Wave cleared".to_string(),
        n => format!("Enemies remaining: {n}"),
    };
    format!("{left}   |   {}", s.difficulty.label())
}

/// The warning before an off-map strike.
pub fn banner_strike(s: &CoopStatus) -> Option<String> {
    s.incoming_secs.map(|secs| format!("ENEMY ARTILLERY INCOMING: {}", clock(secs)))
}

#[derive(Component)]
pub struct WaveBanner;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveLine {
    Title,
    Enemies,
    Strike,
}

fn spawn_wave_banner(mut commands: Commands) {
    commands
        .spawn((
            WaveBanner,
            (HudWindow, DarkGround, Skin::Room),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(BANNER_TOP),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-BANNER_W * 0.5)),
                width: Val::Px(BANNER_W),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(1.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            GlobalZIndex(BANNER_Z),
            FocusPolicy::Pass,
        ))
        .with_children(|banner| {
            spawn_line(banner, WaveLine::Title, 19.0, GOLD, None);
            spawn_line(banner, WaveLine::Enemies, 15.0, PAPER, None);
            spawn_line(banner, WaveLine::Strike, 15.0, RED, None);
        });
}

/// What shares the banner's place: the replay bar and the AI copilot's line.
type AboveBanner = (Or<(With<ReplayControlsBar>, With<AiCopilotBanner>)>, Without<WaveBanner>, Without<WaveLine>);

fn paint_wave_banner(
    sim: Res<SimResource>,
    lobby: Option<Res<LobbyState>>,
    above: Query<(&Node, &ComputedNode), AboveBanner>,
    mut banners: Query<&mut Node, (With<WaveBanner>, Without<WaveLine>)>,
    mut lines: Query<(&WaveLine, &mut Node, &mut Text, &mut TextColor)>,
) {
    let playing = in_match(lobby.as_deref()) && sim.world.winner_team.is_none();
    let status = sim.world.coop_status().filter(|_| playing);
    let foot = above.iter().filter(|(node, _)| node.display != Display::None).filter_map(|(node, laid)| match node.top {
        Val::Px(top) => Some(top + laid.size().y * laid.inverse_scale_factor() + 4.0),
        _ => None,
    });
    let top = Val::Px(foot.fold(BANNER_TOP, f32::max));
    for mut node in &mut banners {
        let display = if status.is_some() { Display::Flex } else { Display::None };
        if node.display != display || node.top != top {
            (node.display, node.top) = (display, top);
        }
    }
    let Some(status) = status else { return };
    for (line, mut node, mut text, mut color) in &mut lines {
        let (want, tint) = match line {
            WaveLine::Title => (Some(banner_title(&status)), GOLD),
            WaveLine::Enemies => (Some(banner_enemies(&status)), PAPER),
            WaveLine::Strike => (banner_strike(&status), RED),
        };
        let display = if want.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        set_text(&mut text, &mut color, want.unwrap_or_default(), tint);
    }
}

pub struct CoopHudPlugin;

impl Plugin for CoopHudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_wave_banner).add_systems(
            Update,
            (
                paint_wave_banner.after(crate::drive_session_peer).after(crate::sync_replay_session),
                sync_extra_rule_rows,
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::m31_lane_c_hud_tests::sim_resource;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

    const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

    fn status() -> CoopStatus {
        CoopStatus {
            difficulty: CoopDifficulty::Hard,
            defenders: 0,
            wave: 3,
            victory_wave: 10,
            cleared: 2,
            next_wave_secs: Some(42),
            enemies: 7,
            incoming_secs: None,
        }
    }

    #[test]
    fn the_banner_names_the_wave_the_countdown_and_who_is_left() {
        let s = status();
        assert_eq!(banner_title(&s), "WAVE 3 / 10 — NEXT WAVE IN 0:42");
        assert_eq!(banner_enemies(&s), "Enemies remaining: 7   |   Hard");
        assert_eq!(banner_strike(&s), None);
        let endless = CoopStatus { victory_wave: 0, next_wave_secs: Some(75), ..s };
        assert_eq!(banner_title(&endless), "WAVE 3 — NEXT WAVE IN 1:15");
        let last = CoopStatus { wave: 10, next_wave_secs: None, incoming_secs: Some(5), ..s };
        assert_eq!(banner_title(&last), "WAVE 10 / 10 — FINAL WAVE");
        assert_eq!(banner_strike(&last).as_deref(), Some("ENEMY ARTILLERY INCOMING: 0:05"));
        let start = CoopStatus { wave: 0, enemies: 0, next_wave_secs: Some(20), ..s };
        assert_eq!(banner_title(&start), "WAVE DEFENSE — FIRST WAVE IN 0:20");
        assert!(banner_enemies(&start).starts_with("Prepare"));
    }

    #[test]
    fn the_lobby_rows_step_through_every_choice_and_come_round() {
        let mut rules = MatchRules::default();
        assert!(rules_summary(&rules).is_empty());
        ExtraRule::WavesToWin.cycle(&mut rules);
        assert_eq!(rules, MatchRules::default(), "no waves without the wave defense");
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(ExtraRule::CoopWaves.value(&rules));
            ExtraRule::CoopWaves.cycle(&mut rules);
        }
        assert_eq!(seen, ["Off", "Standard", "Hard", "Brutal"]);
        assert_eq!(rules, MatchRules::default());
        ExtraRule::CoopWaves.cycle(&mut rules);
        let waves: Vec<String> = (0..4)
            .map(|_| {
                ExtraRule::WavesToWin.cycle(&mut rules);
                ExtraRule::WavesToWin.value(&rules)
            })
            .collect();
        assert_eq!(waves, ["20", "Endless", "5", "10"]);
        // The choice of waves outlives a change of difficulty.
        ExtraRule::WavesToWin.cycle(&mut rules);
        ExtraRule::CoopWaves.cycle(&mut rules);
        ExtraRule::Sandbox.cycle(&mut rules);
        assert!(ExtraRule::Sandbox.on(&rules) && ExtraRule::CoopWaves.on(&rules));
        assert_eq!(rules_summary(&rules), ["Co-op Wave Defense (Hard, 20 waves)", "Sandbox"]);
    }

    /// The host of a network match, and a client, see no sandbox and send none.
    #[test]
    fn the_lobby_offers_the_sandbox_offline_only() {
        use crate::lobby::MatchRuleField;
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert!(MatchRuleField::ALL.contains(&MatchRuleField::Extra(ExtraRule::Sandbox)));
        lobby.profiles.match_rules.sandbox_mode = true;
        lobby.profiles.match_rules.coop_survival = Some(CoopSurvival::default());
        assert!(lobby.active_match_rules().sandbox_mode);
        let host = poz2_net::NetHost::bind("127.0.0.1:0", lobby.lobby.clone()).expect("a loopback host");
        lobby.net = NetMode::Host(host);
        let rules = lobby.active_match_rules();
        assert!(!rules.sandbox_mode, "never over a network");
        assert!(!ExtraRule::Sandbox.shown(&lobby.net) && ExtraRule::CoopWaves.shown(&lobby.net));
        assert!(ExtraRule::Sandbox.shown(&NetMode::Offline));
        assert!(rules.coop_survival.is_some(), "friends may defend together");
        assert!(!lobby.match_rules_summary().contains("Sandbox"));
        assert!(lobby.match_rules_summary().contains("Co-op Wave Defense"));
    }

    /// Hosting takes the sandbox row off the panel, its name too, and going back offline brings
    /// it back, and so is the fog. The other rows and the window stay where they are.
    #[test]
    fn a_networked_lobby_has_no_sandbox_row() {
        use crate::ui_chrome_tests::lobby_app;
        let mut app = lobby_app(1920.0, 1080.0);
        app.add_systems(Update, sync_extra_rule_rows);
        app.world_mut().resource_mut::<LobbyState>().rules_open = true;
        let labels = |app: &mut App| -> Vec<(String, Rect)> {
            for _ in 0..3 {
                app.update();
            }
            let mut found = Vec::new();
            for row in with::<LobbyRuleRow>(app) {
                let mut inside = vec![row];
                while let Some(e) = inside.pop() {
                    if let (Some(text), Some(rect)) = (app.world().get::<Text>(e), rect_of(app.world(), e)) {
                        found.push((text.0.clone(), rect));
                    }
                    inside.extend(app.world().get::<Children>(e).into_iter().flat_map(|c| c.iter()));
                }
            }
            found
        };
        let top = |labels: &[(String, Rect)], name: &str| labels.iter().find(|(t, _)| t == name).map(|(_, r)| r.min.y);
        let sheet_h = |app: &mut App| {
            let sheet = with::<crate::lobby::LobbyRulesPanel>(app)[0];
            rect_of(app.world(), sheet).expect("the rules sheet").height()
        };
        let sandbox = ExtraRule::Sandbox.label();
        let offline = labels(&mut app);
        assert!(top(&offline, sandbox).is_some(), "{offline:?}");
        let full = sheet_h(&mut app);

        let seats = app.world().resource::<LobbyState>().lobby.clone();
        let host = poz2_net::NetHost::bind("127.0.0.1:0", seats).expect("a loopback host");
        app.world_mut().resource_mut::<LobbyState>().net = NetMode::Host(host);
        let hosted = labels(&mut app);
        assert_eq!(top(&hosted, sandbox), None, "{hosted:?}");
        for rule in [ExtraRule::CoopWaves, ExtraRule::WavesToWin] {
            assert!(top(&hosted, rule.label()).is_some(), "{rule:?}");
        }
        // Both stand at the end of their column, so that nothing is left under a hole.
        assert_eq!(top(&hosted, "Fog of War (offline)"), None);
        for (name, rect) in &hosted {
            assert!(offline.contains(&(name.clone(), *rect)), "{name} moved");
        }
        assert_eq!(sheet_h(&mut app), full, "the window stays as it is");

        app.world_mut().resource_mut::<LobbyState>().net = NetMode::Offline;
        assert_eq!(labels(&mut app).len(), offline.len());
    }

    /// Under the ticker, inside the window, nothing cut off, and gone outside a wave defense.
    #[test]
    fn the_banner_sits_under_the_ticker_at_every_resolution() {
        for (w, h) in SCREENS {
            let mut app = ui_app(w, h);
            let mut world = crate::m20_replay_tests::flat_world(91);
            world.rules.coop_survival = Some(CoopSurvival::default());
            app.insert_resource(sim_resource(world)).add_systems(Update, paint_wave_banner);
            spawn_screen(&mut app, |commands, icons| {
                crate::spawn_hud(commands, icons);
                commands.queue(|world: &mut World| world.run_system_cached(spawn_wave_banner).unwrap());
            });
            let banner = with::<WaveBanner>(&mut app)[0];
            let rect = rect_of(app.world(), banner).expect("the banner");
            let k = app.world().resource::<UiScale>().0;
            assert!(rect.min.x > 0.0 && rect.max.x < w / k && rect.max.y < h / k * 0.2, "{w}x{h}: {rect:?}");
            assert!((rect.center().x - w / k * 0.5).abs() < 1.0, "{w}x{h}: centred, {rect:?}");
            for clock in with::<crate::HudTopText>(&mut app) {
                let clock = rect_of(app.world(), clock).expect("the match clock");
                assert!(!overlap(rect, clock), "{w}x{h}: {rect:?} over the clock {clock:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");

            // Moves down for the bar of a replay.
            app.world_mut().spawn((
                ReplayControlsBar,
                Node { position_type: PositionType::Absolute, top: Val::Px(66.0), height: Val::Px(80.0), width: Val::Px(9.0), ..default() },
            ));
            for _ in 0..3 {
                app.update();
            }
            assert!(rect_of(app.world(), banner).unwrap().min.y >= 146.0, "{w}x{h}: clear of the replay bar");

            app.world_mut().resource_mut::<SimResource>().world.rules.coop_survival = None;
            app.update();
            app.update();
            assert!(rect_of(app.world(), banner).is_none(), "{w}x{h}: no banner in a plain match");
        }
    }
}
