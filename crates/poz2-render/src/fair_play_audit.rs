//! The fair-play audit of the replay studio: *Fair-Play Audit* plays the whole recording once
//! more ([`poz2_replay::fair_play`]) and a badge says what came out.
//!
//! That takes from seconds to a minute, so it runs on a thread of its own and the screen only
//! looks each frame whether it is done. An audit nobody waits for any more (the studio closed,
//! another replay loaded) can not be stopped half way, but its answer goes nowhere.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use bevy::prelude::Color;
use poz2_replay::fair_play::{FairPlayReport, FairPlayVerdict, audit_replay_from};
use poz2_replay::oc2rec::{OC2REC_VERSION, Oc2Replay, ReplaySetup};
use poz2_sim::{MatchSetup, SimWorld};

use crate::lobby::ReplayPlaybackState;
use crate::postgame::{clip_chars, mmss_from_tick};

const BADGE_WAITING: Color = Color::srgb(0.24, 0.27, 0.30);
const BADGE_CLEAN: Color = Color::srgb(0.10, 0.42, 0.17);
const BADGE_ADVISORY: Color = Color::srgb(0.60, 0.38, 0.03);
const BADGE_SUSPICIOUS: Color = Color::srgb(0.66, 0.10, 0.09);

/// One audit at a time. The next one waits for one that was given up, instead of taking another
/// core and another copy of the match from the game.
static LANE: Mutex<()> = Mutex::new(());

/// An audit on its thread. Dropping it gives the audit up.
pub(crate) struct AuditJob {
    thread: Option<JoinHandle<Option<FairPlayReport>>>,
    given_up: Arc<AtomicBool>,
}

impl AuditJob {
    fn start(work: impl FnOnce() -> FairPlayReport + Send + 'static) -> std::io::Result<Self> {
        let given_up = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&given_up);
        let thread = std::thread::Builder::new().name("fair-play-audit".into()).spawn(move || {
            let _turn = LANE.lock().unwrap_or_else(PoisonError::into_inner);
            (!stop.load(Ordering::Relaxed)).then(work)
        })?;
        Ok(Self { thread: Some(thread), given_up })
    }

    /// The answer, once it is there. Never waits.
    fn take_answer(&mut self) -> Option<Result<FairPlayReport, String>> {
        let thread = self.thread.take_if(|t| t.is_finished())?;
        Some(match thread.join() {
            Ok(Some(report)) => Ok(report),
            Ok(None) => Err("it was given up".into()),
            Err(_) => Err("the replay could not be played to its end".into()),
        })
    }
}

impl Drop for AuditJob {
    fn drop(&mut self) {
        self.given_up.store(true, Ordering::Relaxed);
    }
}

/// Where the audit of the replay on screen stands.
#[derive(Default)]
pub(crate) enum FairPlayAudit {
    #[default]
    Idle,
    /// The button was pressed; [`Self::begin`] follows when the match's first world is there.
    Asked,
    Running(AuditJob),
    Done(Box<FairPlayReport>),
    Failed(String),
}

impl FairPlayAudit {
    /// The button. An answer stays: the same replay would give it again. A failure may be
    /// tried again.
    pub(crate) fn ask(&mut self) {
        if matches!(self, Self::Idle | Self::Failed(_)) {
            *self = Self::Asked;
        }
    }

    pub(crate) fn is_asked(&self) -> bool {
        matches!(self, Self::Asked)
    }

    pub(crate) fn in_progress(&self) -> bool {
        matches!(self, Self::Asked | Self::Running(_))
    }

    /// Audit `replay`, a match that starts as `start`.
    pub(crate) fn begin(&mut self, replay: &ReplayPlaybackState, start: SimWorld) {
        let recording = recording_of(replay, &start);
        let doubts = doubts_about(&replay.build, replay.damaged, &poz2_version::wire_version());
        self.run(move || {
            let mut report = audit_replay_from(&recording, start);
            for why in doubts {
                report.distrust_playback(why);
            }
            report
        });
    }

    fn run(&mut self, work: impl FnOnce() -> FairPlayReport + Send + 'static) {
        *self = match AuditJob::start(work) {
            Ok(job) => Self::Running(job),
            Err(err) => Self::Failed(err.to_string()),
        };
    }

    /// Look whether the thread is done. `true` when it just was.
    pub(crate) fn poll(&mut self) -> bool {
        let Self::Running(job) = self else { return false };
        let Some(answer) = job.take_answer() else { return false };
        *self = match answer {
            Ok(report) => Self::Done(Box::new(report)),
            Err(why) => Self::Failed(why),
        };
        true
    }

    /// Nobody waits for the answer any more. One that is there already stays.
    pub(crate) fn cancel(&mut self) {
        if self.in_progress() {
            *self = Self::Idle;
        }
    }

    /// Another recording: nothing of this one counts for it.
    pub(crate) fn forget(&mut self) {
        *self = Self::Idle;
    }

    /// The badge beside the title: its text and its colour. None before the button is pressed.
    pub(crate) fn badge(&self) -> Option<(String, Color)> {
        Some(match self {
            Self::Idle => return None,
            Self::Asked | Self::Running(_) => ("Auditing...".into(), BADGE_WAITING),
            Self::Done(report) => (badge_text(report), verdict_color(report.verdict())),
            Self::Failed(_) => ("Audit failed".into(), BADGE_WAITING),
        })
    }

    /// The line under the panel while the pointer is on the badge or the button.
    pub(crate) fn detail(&self) -> Option<String> {
        match self {
            Self::Idle => None,
            Self::Asked | Self::Running(_) => Some("The whole match is played again in the background. Go on watching.".into()),
            Self::Done(report) => Some(detail_text(report)),
            Self::Failed(why) => Some(format!("The audit failed: {}", clip_chars(why, 70))),
        }
    }
}

/// The recording as the auditor reads it.
fn recording_of(replay: &ReplayPlaybackState, start: &SimWorld) -> Oc2Replay {
    let played = || MatchSetup { seed: start.seed, players: start.players.iter().map(|p| (p.team, p.faction)).collect() };
    Oc2Replay {
        version: OC2REC_VERSION,
        name: replay.replay_name.clone(),
        is_autosave: false,
        timestamp_unix: 0,
        map_path: replay.map_path.clone(),
        map_name: replay.map_name.clone(),
        setup: ReplaySetup::from(&replay.setup.clone().unwrap_or_else(played)),
        local_player_id: replay.local_player_id,
        total_ticks: replay.total_ticks,
        build: replay.build.clone(),
        player_names: replay.player_names.clone(),
        winner: replay.winner,
        // They are in the first world already.
        player_loadouts: Vec::new(),
        rules: replay.rules.clone(),
        computer_players: replay.computer_players.clone(),
        commands: replay.commands.clone(),
    }
}

/// Why a playback by the build `here` may not be the match that was played.
fn doubts_about(build: &str, damaged: bool, here: &str) -> Vec<String> {
    let mut doubts = Vec::new();
    if build.is_empty() {
        doubts.push("no build recorded".to_string());
    } else if !poz2_version::builds_match(build, here) {
        doubts.push(format!("recorded by {}", clip_chars(&poz2_version::display_wire(build), 24)));
    }
    if damaged {
        doubts.push("the file is damaged".into());
    }
    doubts
}

pub(crate) fn verdict_color(verdict: FairPlayVerdict) -> Color {
    match verdict {
        FairPlayVerdict::Clean => BADGE_CLEAN,
        FairPlayVerdict::Advisory => BADGE_ADVISORY,
        FairPlayVerdict::Suspicious => BADGE_SUSPICIOUS,
    }
}

fn count(n: u32, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// `Suspicious: 3 findings`.
fn badge_text(report: &FairPlayReport) -> String {
    format!("{}: {}", report.verdict().label(), count(report.summary.findings, "finding", "findings"))
}

/// Who it is about and where to look first, in one line.
fn detail_text(report: &FairPlayReport) -> String {
    let worst = report.players.iter().filter(|p| p.verdict > FairPlayVerdict::Clean).max_by_key(|p| (p.verdict, p.direct_fog_orders, p.blind_hits));
    let mut line = match worst {
        None if report.summary.findings == 0 => "No order went where its player could not see".to_string(),
        None => "The blind hits are no more than luck explains".to_string(),
        Some(player) => {
            let mut what = Vec::new();
            if player.direct_fog_orders > 0 {
                what.push(count(player.direct_fog_orders, "order", "orders") + " on unseen enemies");
            }
            if player.blind_hits > 0 {
                what.push(count(player.blind_hits, "blind hit", "blind hits"));
            }
            let first = report.findings_of(player.player_id).next();
            let first = first.map(|f| format!(", first at {}", mmss_from_tick(f.tick))).unwrap_or_default();
            let others = report.summary.advisory + report.summary.suspicious - 1;
            let others = if others > 0 { format!(" (+{})", count(others, "player", "players")) } else { String::new() };
            format!("{}: {}{first}{others}", crate::player_names::clip_name(&player.name, 16), what.join(", "))
        }
    };
    if let Some(why) = report.warnings.first() {
        line.push_str(&format!(". Unsure: {}", clip_chars(why, 34)));
    }
    line
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use poz2_replay::fair_play::{FairPlayFinding, FairPlayKind, FairPlaySummary, PlayerFairPlay};
    use poz2_sim::Faction;

    use super::*;

    /// A report on Ann, who got `verdict` for `direct` orders into the fog and `hits` blind hits,
    /// and on Bob, who is clean.
    pub(crate) fn report(verdict: FairPlayVerdict, direct: u32, hits: u32) -> FairPlayReport {
        let player = |player_id: u8, name: &str, verdict, direct_fog_orders, blind_hits| PlayerFairPlay {
            player_id,
            name: name.into(),
            team: player_id,
            faction: Faction::Soviet,
            computer: false,
            verdict,
            direct_fog_orders,
            blind_shots: blind_hits,
            blind_hits,
            blind_luck: 0.001,
        };
        let finding = |i: u32| FairPlayFinding {
            tick: 1_000 + u64::from(i) * 8,
            time_secs: 125.0 + f64::from(i),
            player_id: 0,
            kind: if i < direct { FairPlayKind::FogAttack } else { FairPlayKind::BlindBarrage },
            detail: "ordered against Grenadiers".into(),
        };
        let of = |v| u32::from(verdict == v) + u32::from(v == FairPlayVerdict::Clean);
        FairPlayReport {
            map_name: "Langres".into(),
            build: String::new(),
            total_ticks: 4_800,
            duration_secs: 600.0,
            summary: FairPlaySummary {
                clean: of(FairPlayVerdict::Clean),
                advisory: of(FairPlayVerdict::Advisory),
                suspicious: of(FairPlayVerdict::Suspicious),
                findings: direct + hits,
            },
            players: vec![player(0, "Ann", verdict, direct, hits), player(1, "Bob", FairPlayVerdict::Clean, 0, 0)],
            findings: (0..direct + hits).map(finding).collect(),
            warnings: Vec::new(),
        }
    }

    /// Look as the game does each frame, until the thread has answered.
    fn settle(audit: &mut FairPlayAudit) {
        for _ in 0..4_000 {
            if audit.poll() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the audit never ended");
    }

    #[test]
    fn it_goes_from_the_button_to_the_verdict() {
        let mut audit = FairPlayAudit::default();
        assert!(audit.badge().is_none() && audit.detail().is_none(), "nothing before the button");
        audit.ask();
        assert!(audit.is_asked() && audit.in_progress());
        assert_eq!(audit.badge().unwrap().0, "Auditing...");

        let (go, wait) = mpsc::channel::<()>();
        audit.run(move || {
            wait.recv().unwrap();
            report(FairPlayVerdict::Suspicious, 3, 0)
        });
        for _ in 0..3 {
            assert!(!audit.poll(), "a look never waits for the thread");
        }
        audit.ask();
        assert!(!audit.is_asked(), "a second press starts no second audit");
        assert_eq!(audit.badge().unwrap(), ("Auditing...".to_string(), BADGE_WAITING));
        go.send(()).unwrap();
        settle(&mut audit);
        assert_eq!(audit.badge().unwrap(), ("Suspicious: 3 findings".to_string(), BADGE_SUSPICIOUS));
        assert!(!audit.poll() && !audit.in_progress());
        audit.ask();
        assert!(matches!(audit, FairPlayAudit::Done(_)), "the answer would be the same");
        audit.cancel();
        assert!(matches!(audit, FairPlayAudit::Done(_)), "closing the studio keeps an answer");
        audit.forget();
        assert!(audit.badge().is_none(), "another replay does not");
    }

    /// The thread of a studio that was closed, or that shows another replay, answers nobody.
    #[test]
    fn a_stale_answer_goes_nowhere() {
        for close in [FairPlayAudit::cancel, FairPlayAudit::forget] {
            let mut audit = FairPlayAudit::default();
            let (go, wait) = mpsc::channel::<()>();
            let (done, finished) = mpsc::channel::<()>();
            audit.run(move || {
                done.send(()).unwrap();
                wait.recv().unwrap();
                done.send(()).unwrap();
                report(FairPlayVerdict::Suspicious, 5, 0)
            });
            // It is at work; the next one waits behind it.
            finished.recv_timeout(Duration::from_secs(20)).unwrap();
            close(&mut audit);
            assert!(audit.badge().is_none());
            audit.run(|| report(FairPlayVerdict::Clean, 0, 0));
            go.send(()).unwrap();
            finished.recv_timeout(Duration::from_secs(20)).unwrap();
            settle(&mut audit);
            assert_eq!(audit.badge().unwrap().0, "Clean: 0 findings", "the second replay's own");
        }

        // One that is given up before its turn never begins.
        let lane = LANE.lock().unwrap_or_else(PoisonError::into_inner);
        let (began, begins) = mpsc::channel::<()>();
        let mut audit = FairPlayAudit::default();
        audit.run(move || {
            began.send(()).unwrap();
            report(FairPlayVerdict::Clean, 0, 0)
        });
        audit.cancel();
        drop(lane);
        assert_eq!(begins.recv_timeout(Duration::from_secs(20)), Err(mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn a_crash_of_the_audit_is_a_failure_and_may_be_tried_again() {
        let mut audit = FairPlayAudit::default();
        audit.run(|| panic!("a broken recording (this test means it)"));
        settle(&mut audit);
        assert_eq!(audit.badge().unwrap(), ("Audit failed".to_string(), BADGE_WAITING));
        assert!(audit.detail().unwrap().starts_with("The audit failed: "));
        audit.ask();
        assert!(audit.is_asked());
        audit.run(|| report(FairPlayVerdict::Clean, 0, 0));
        settle(&mut audit);
        assert_eq!(audit.badge().unwrap().0, "Clean: 0 findings");
    }

    #[test]
    fn a_verdict_has_a_colour_a_count_and_a_reason() {
        let shown = |report: FairPlayReport| {
            let audit = FairPlayAudit::Done(Box::new(report));
            let (text, color) = audit.badge().unwrap();
            (text, color, audit.detail().unwrap())
        };
        use FairPlayVerdict::*;
        assert_eq!(
            shown(report(Clean, 0, 0)),
            ("Clean: 0 findings".into(), BADGE_CLEAN, "No order went where its player could not see".into())
        );
        assert_eq!(
            shown(report(Clean, 0, 2)),
            ("Clean: 2 findings".into(), BADGE_CLEAN, "The blind hits are no more than luck explains".into())
        );
        assert_eq!(
            shown(report(Advisory, 1, 0)),
            ("Advisory: 1 finding".into(), BADGE_ADVISORY, "Ann: 1 order on unseen enemies, first at 02:05".into())
        );
        assert_eq!(
            shown(report(Suspicious, 3, 5)),
            ("Suspicious: 8 findings".into(), BADGE_SUSPICIOUS, "Ann: 3 orders on unseen enemies, 5 blind hits, first at 02:05".into())
        );
        let mut two = report(Suspicious, 3, 0);
        two.players[1].verdict = Advisory;
        two.summary = FairPlaySummary { clean: 0, advisory: 1, suspicious: 1, findings: 4 };
        assert!(shown(two).2.ends_with("first at 02:05 (+1 player)"));
        // Doubts about the playback are said, and accuse nobody of more than an advisory.
        let mut other_build = report(Suspicious, 3, 0);
        other_build.distrust_playback(doubts_about("", false, "v1").remove(0));
        let (text, color, detail) = shown(other_build);
        assert_eq!((text.as_str(), color), ("Advisory: 3 findings", BADGE_ADVISORY));
        assert!(detail.ends_with(". Unsure: no build recorded"), "{detail}");
    }

    #[test]
    fn a_replay_of_another_build_or_with_a_lost_end_is_doubted() {
        let here = poz2_version::wire_version();
        assert!(doubts_about(&here, false, &here).is_empty());
        assert_eq!(doubts_about("", false, &here), ["no build recorded"]);
        assert_eq!(doubts_about(&here, true, &here), ["the file is damaged"]);
        let other = doubts_about("0.1.0-abc1234", true, &here);
        assert!(other.len() == 2 && other[0].starts_with("recorded by "), "{other:?}");
    }

    /// A real recording, with an order on a squad its player never saw.
    #[test]
    fn a_recorded_match_is_audited_from_its_first_world() {
        use poz2_sim::{SimCommand, SquadRole};
        let mut start = crate::m20_replay_tests::flat_world(95);
        let hidden = start.spawn_squad(1, SquadRole::MachineGun).unwrap();
        {
            let squad = start.squads.get_mut(&hidden).unwrap();
            (squad.x, squad.z) = (60.0, 60.0);
        }
        assert!(!start.is_squad_visible_to_team(hidden, 0));
        let mut replay = ReplayPlaybackState {
            active: true,
            total_ticks: 60,
            build: poz2_version::wire_version(),
            player_names: vec!["Ann".into()],
            commands: vec![(40, 0, SimCommand::AttackSquad { squad_id: 999_999, target_id: hidden })],
            ..Default::default()
        };
        let audited = |replay: &ReplayPlaybackState| {
            let mut audit = FairPlayAudit::Asked;
            audit.begin(replay, start.clone());
            settle(&mut audit);
            let FairPlayAudit::Done(report) = audit else { panic!("no answer") };
            report
        };
        let found = audited(&replay);
        assert_eq!((found.verdict(), found.summary.findings, found.total_ticks), (FairPlayVerdict::Advisory, 1, 60));
        assert_eq!((found.players[0].name.as_str(), found.players[1].name.as_str()), ("Ann", "Player 2"));
        assert!(found.warnings.is_empty());
        replay.build.clear();
        assert_eq!(audited(&replay).warnings, ["no build recorded"]);
    }
}
