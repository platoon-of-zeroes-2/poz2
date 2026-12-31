//! Layer 3 machine gun duels: how long each army's heavy machine gun takes to turn a squad
//! yellow and red in open ground, green and yellow cover, and how long the squad takes to get
//! over it. What to expect is worked out from the gun's and the squad's own files
//! ([`by_the_files`]), so no number here is a balance choice.
use super::suppression_and_grenade_tests::{fill_cover, squad, target, world_with};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::stats::WeaponStats;
use crate::*;

const GAP: f32 = 25.0;
const SECS: f32 = 40.0;

/// The heavy machine guns, and a line squad to shoot at.
const GUNS: [(&str, Faction, Faction); 5] = [
    ("MG42", Faction::Wehrmacht, Faction::Soviet),
    ("Maxim", Faction::Soviet, Faction::Wehrmacht),
    ("Vickers", Faction::British, Faction::Wehrmacht),
    ("M2HB .50 cal", Faction::UsForces, Faction::Okw),
    ("MG34", Faction::Okw, Faction::UsForces),
];

const COVERS: [CoverLevel; 3] = [CoverLevel::Open, CoverLevel::Light, CoverLevel::Heavy];

/// Seconds from the gun's first round to the squad's first yellow and first red.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Turns {
    yellow: Option<f32>,
    red: Option<f32>,
}

impl Turns {
    fn note(&mut self, status: SuppressionStatus, t: f32) {
        if status != SuppressionStatus::Normal {
            self.yellow.get_or_insert(t);
        }
        if status == SuppressionStatus::Pinned {
            self.red.get_or_insert(t);
        }
    }
}

/// The duel from the files alone: every round of every burst lays `suppression/amount` through
/// the squad's `cover_table` row and the gun's share for a squad already yellow or red, evenly
/// over the burst; between rounds the squad recovers at its `recover_rate` for its cover.
fn by_the_files(gun: &WeaponStats, foe: &Squad, cover: CoverLevel, dist: f32) -> Turns {
    let row = match cover {
        CoverLevel::Open => 1.0,
        CoverLevel::Light => gun.cover_table.light.suppression_multiplier,
        CoverLevel::Heavy => gun.cover_table.heavy.suppression_multiplier,
    };
    let place = crate::combat::suppression_profile::RecoveryPlace::Ground { cover, negative: false };
    let profile = &foe.suppression_profile;
    let recover = profile.recover_per_sec * profile.cover.at(place);
    let rounds = gun.rounds_in_burst(dist, false).max(1);
    let gap = gun.burst_secs(dist, false) / rounds as f32;
    let (mut level, mut status, mut out) = (0.0f32, SuppressionStatus::Normal, Turns::default());
    let (mut burst_at, mut last, mut clip) = (0.0f32, 0.0f32, gun.mag_size.max(1));
    while burst_at < SECS {
        for i in 0..rounds {
            let t = burst_at + i as f32 * gap;
            level = (level - recover * (t - last)).max(0.0);
            last = t;
            let share = match status {
                SuppressionStatus::Normal => 1.0,
                SuppressionStatus::Suppressed => gun.target_suppressed_supp_mult,
                SuppressionStatus::Pinned => gun.target_pinned_supp_mult,
            };
            level = (level + gun.suppression_per_shot * row * share).min(1.0);
            status = advance_suppression_status(status, level, profile.thresholds);
            out.note(status, t);
        }
        clip -= 1;
        burst_at += if clip == 0 {
            clip = gun.mag_size.max(1);
            gun.effective_reload_cycle_secs(dist, 1.0)
        } else {
            gun.effective_shot_cycle_secs(dist, false, 1.0)
        };
    }
    out
}

/// The same duel in the running sim, against a squad that stands still and cannot die.
fn in_the_sim(db: &ArmyStatsDb, mg: Faction, foe: Faction, cover: CoverLevel) -> (Turns, Turns) {
    let mut w = world_with(db.clone(), mg, foe);
    fill_cover(&mut w, cover);
    let gun = squad(&mut w, 0, SquadRole::MachineGun, 0.0, -60.0);
    w.squads.get_mut(&gun).unwrap().setup_progress = 1.0;
    let men = target(&mut w, 1, SquadRole::LineInfantry, 0.0, -60.0 + GAP);
    let want = by_the_files(&w.squads[&gun].weapon, &w.squads[&men], cover, GAP);
    let (mut first, mut out) = (None, Turns::default());
    for tick in 0..(SECS * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let now = tick as f32 * SIM_DT;
        if first.is_none() && w.last_shots.iter().any(|s| s.team == w.squads[&gun].team) {
            first = Some(now);
        }
        if let Some(first) = first {
            out.note(w.squads[&men].suppression_status, now - first);
        }
    }
    assert!(first.is_some(), "never fired");
    (out, want)
}

fn agree(sim: Option<f32>, file: Option<f32>) -> bool {
    match (sim, file) {
        (Some(s), Some(f)) => (s - f).abs() <= 0.5 + 0.1 * f,
        (None, None) => true,
        // A squad on the edge of a threshold at the end of the watch.
        (Some(t), None) | (None, Some(t)) => t > SECS * 0.85,
    }
}

/// MG42, Maxim, Vickers, .50 cal and MG34 against a line squad in the open, in yellow cover and
/// in green: it turns yellow and red when the files say.
#[test]
fn live_hmgs_suppress_and_pin_on_the_files_clock() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for (name, mg, foe) in GUNS {
        for cover in COVERS {
            let (sim, file) = in_the_sim(&l.db, mg, foe, cover);
            println!("{name} {cover:?}: sim {sim:?} | files {file:?}");
            if !agree(sim.yellow, file.yellow) || !agree(sim.red, file.red) {
                bad.push(format!("{name} {cover:?}: sim {sim:?}, files {file:?}"));
            }
            if cover == CoverLevel::Open {
                assert!(file.yellow.is_some() && file.red.is_some(), "{name}: pins in the open");
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A pinned squad gets over it when the files say: at its `recover_rate` until it has been out
/// of combat for `noncombat_delay`, then `noncombat_recover_multiplier` times as fast, through
/// its cover's `recover_multiplier` all the while.
#[test]
fn live_a_pinned_squad_recovers_on_the_files_clock() {
    let Some(l) = live() else { return };
    for (name, mg, foe) in GUNS {
        for cover in COVERS {
            let mut w = world_with(l.db.clone(), mg, foe);
            fill_cover(&mut w, cover);
            let men = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
            let tick = w.tick;
            let level = {
                let sq = w.squads.get_mut(&men).unwrap();
                sq.suppression = sq.suppression_profile.thresholds.pin_activate;
                sq.suppression_status = SuppressionStatus::Pinned;
                sq.last_suppression_hit_tick = Some(tick);
                sq.suppression
            };
            let p = w.squads[&men].suppression_profile;
            let place = crate::combat::suppression_profile::RecoveryPlace::Ground { cover, negative: false };
            let slow = p.recover_per_sec * p.cover.at(place);
            // When the level is down to `to`.
            let when = |to: f32| {
                let left = level - slow * p.noncombat_delay_secs;
                if left <= to {
                    (level - to) / slow
                } else {
                    p.noncombat_delay_secs + (left - to) / (slow * p.noncombat_recover)
                }
            };
            let (mut unpinned, mut normal) = (None, None);
            for t in 1..=(20 * SIM_TICK_HZ) {
                w.step();
                let sq = &w.squads[&men];
                let now = t as f32 * SIM_DT;
                if sq.suppression_status != SuppressionStatus::Pinned {
                    unpinned.get_or_insert(now);
                }
                if sq.suppression_status == SuppressionStatus::Normal {
                    normal.get_or_insert(now);
                }
            }
            let (unpinned, normal) = (unpinned.expect("unpinned"), normal.expect("normal"));
            let (up, no) = (when(p.thresholds.pin_recover), when(p.thresholds.suppressed_recover));
            println!("{name}'s target {cover:?}: unpinned {unpinned:.2} ({up:.2}), normal {normal:.2} ({no:.2})");
            assert!((unpinned - up).abs() < 0.4, "{name} {cover:?}: unpinned {unpinned}, files {up}");
            assert!((normal - no).abs() < 0.4, "{name} {cover:?}: normal {normal}, files {no}");
        }
    }
}

/// Infantry walking at a machine gun: in the open the gun stops them short of it; the better
/// their cover, the closer they get, and once the gun falls silent they are up again.
#[test]
fn live_hmgs_stop_infantry_that_walks_at_them() {
    let Some(l) = live() else { return };
    for (name, mg, foe) in GUNS {
        let walk = |cover: CoverLevel| {
            let mut w = world_with(l.db.clone(), mg, foe);
            fill_cover(&mut w, cover);
            let gun = squad(&mut w, 0, SquadRole::MachineGun, 0.0, -60.0);
            w.squads.get_mut(&gun).unwrap().setup_progress = 1.0;
            let men = target(&mut w, 1, SquadRole::LineInfantry, 0.0, -22.0);
            w.squads.get_mut(&men).unwrap().facing_yaw = std::f32::consts::PI;
            w.apply_commands(1, &[SimCommand::Move { squad_id: men, x: 0.0, z: -58.0, facing: None }]);
            let (mut turns, mut closest) = (Turns::default(), f32::MAX);
            for t in 0..12 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&men];
                turns.note(sq.suppression_status, t as f32 * SIM_DT);
                closest = closest.min(((sq.x).powi(2) + (sq.z + 60.0).powi(2)).sqrt());
            }
            // The gun falls silent.
            w.squads.get_mut(&gun).unwrap().hold_fire = true;
            let mut clear = None;
            for t in 0..20 * SIM_TICK_HZ {
                w.step();
                if w.squads[&men].suppression_status == SuppressionStatus::Normal {
                    clear = Some(t as f32 * SIM_DT);
                    break;
                }
            }
            println!("{name} {cover:?}: {turns:?}, got to {closest:.1} m, clear {clear:?} s after the last burst");
            assert!(clear.is_some_and(|c| c < 14.0), "{name} {cover:?}: still down ({clear:?})");
            (turns, closest)
        };
        let [open, light, heavy] = COVERS.map(walk);
        // The Maxim's long reload lets a walking squad crawl on yellow; it still never arrives.
        assert!(open.0.yellow.is_some() && open.1 > 8.0, "{name}: walked up to the gun in the open: {open:?}");
        assert!(heavy.0.red.is_none(), "{name}: pinned in green cover: {heavy:?}");
        assert!(open.1 >= light.1 && light.1 >= heavy.1 - 0.5, "{name}: {open:?} {light:?} {heavy:?}");
    }
}

/// Pinned soldiers do not fire and take no point; a pinned machine gun keeps firing where its
/// squad's actions spare the gun.
#[test]
fn live_pinned_men_neither_fire_nor_capture() {
    let Some(l) = live() else { return };
    for (army, foe) in [(Faction::Soviet, Faction::Wehrmacht), (Faction::Wehrmacht, Faction::Soviet)] {
        for (state, level) in [(SuppressionStatus::Suppressed, 0.4), (SuppressionStatus::Pinned, 0.9)] {
            let mut w = world_with(l.db.clone(), army, foe);
            let men = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
            let _foe = target(&mut w, 1, SquadRole::LineInfantry, 0.0, 15.0);
            let mut shots = 0;
            for _ in 0..12 * SIM_TICK_HZ {
                let tick = w.tick;
                let sq = w.squads.get_mut(&men).unwrap();
                (sq.suppression, sq.suppression_status) = (level, state);
                sq.last_suppression_hit_tick = Some(tick);
                w.step();
                shots += w.last_shots.iter().filter(|s| s.shooter_id == Some(men)).count();
            }
            let pinned = state == SuppressionStatus::Pinned;
            assert_eq!(shots == 0, pinned, "{army:?} {state:?}: {shots} shots");
            assert_eq!(w.squads[&men].suppression_effects().no_capture, pinned, "{army:?} {state:?}");
        }
    }
}

/// Every fielded squad on foot recovers, turns yellow and turns red by its own file.
#[test]
fn live_every_squad_reads_its_own_suppression_block() {
    use poz2_rgd::RgdValue;
    let Some(l) = live() else { return };
    let mut read = 0;
    for unit in crate::protocol::RETAIL_UNIT_IDENTITIES {
        let (Some(path), Some(bp)) = (l.sbps.get(unit.sbps), l.try_blueprint(unit.sbps)) else { continue };
        if bp.role.is_vehicle() {
            continue;
        }
        let root = l.rgd(path).root;
        let num = |keys: &[&str]| {
            let mut at = vec!["squad_combat_behaviour_ext", "suppression"];
            at.extend_from_slice(keys);
            root.get_path(&at).and_then(RgdValue::as_f32)
        };
        let Some(rate) = num(&["recover_rate"]) else { continue };
        let p = bp.suppression.unwrap_or_else(|| panic!("{}: no profile", unit.sbps));
        assert_eq!(p.recover_per_sec, rate, "{}", unit.sbps);
        for (got, keys) in [
            (p.noncombat_delay_secs, &["noncombat_delay"][..]),
            (p.noncombat_recover, &["noncombat_recover_multiplier"]),
            (p.thresholds.pin_activate, &["pin_down_activate_threshold"]),
            (p.thresholds.pin_recover, &["pin_down_recover_threshold"]),
            (p.thresholds.suppressed_activate, &["suppressed_activate_threshold"]),
            (p.thresholds.suppressed_recover, &["suppressed_recover_threshold"]),
            (p.cover.open, &["cover_info", "tp_defcover", "recover_multiplier"]),
            (p.cover.light, &["cover_info", "tp_light", "recover_multiplier"]),
            (p.cover.heavy, &["cover_info", "tp_heavy", "recover_multiplier"]),
            (p.cover.negative, &["cover_info", "tp_negative", "recover_multiplier"]),
            (p.cover.garrison, &["cover_info", "tp_garrison_cover", "recover_multiplier"]),
        ] {
            assert_eq!(Some(got), num(keys), "{} {keys:?}", unit.sbps);
        }
        read += 1;
    }
    assert!(read > 60, "{read} squads");
}

/// What being yellow does to a weapon it does to every shot: the shells of a mortar, and rounds
/// at a building. Both used to go on at full speed. The files' multipliers say how much slower.
#[test]
fn live_a_yellow_mortar_and_men_at_a_building_fire_slower() {
    let Some(l) = live() else { return };
    let held = |w: &mut SimWorld, id: SquadId, yellow: bool| {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.suppression = if yellow { sq.suppression_profile.thresholds.suppressed_activate + 0.05 } else { 0.0 };
        sq.suppression_status = if yellow { SuppressionStatus::Suppressed } else { SuppressionStatus::Normal };
    };
    // The HM-120's crew, of which nothing exempts the gun.
    let mut cycle = [0.0f32; 2];
    for (i, yellow) in [false, true].into_iter().enumerate() {
        let mut w = world_with(l.db.clone(), Faction::Soviet, Faction::Wehrmacht);
        let bp = l.blueprint("hm-120_38_mortar_squad_mp");
        let tube = w.spawn_blueprint(0, bp).unwrap();
        held(&mut w, tube, yellow);
        let gun = w.squads[&tube].clone();
        w.lob_shell_at(&gun, tube, gun.x, gun.z + 50.0);
        cycle[i] = w.squads[&tube].shot_cooldown;
        let state = gun.state_fire();
        let want = gun.weapon.mortar_shot_cycle_secs(50.0, state.cooldown, state.reload).max(2.5);
        assert!((cycle[i] - want).abs() < 0.01, "{} s, file {want}", cycle[i]);
        assert_eq!(state.cooldown > 1.0, yellow);
    }
    assert!(cycle[1] > cycle[0] * 1.5, "{cycle:?}");

    let mut shots = [0usize; 2];
    for (i, yellow) in [false, true].into_iter().enumerate() {
        let mut w = world_with(l.db.clone(), Faction::Soviet, Faction::Wehrmacht);
        let hq = w.buildings.iter().find(|b| b.owner == 1).map(|b| (b.id, b.x, b.z)).unwrap();
        w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
        let men = squad(&mut w, 0, SquadRole::LineInfantry, hq.1, hq.2 - 18.0);
        w.apply_commands(0, &[SimCommand::AttackBuilding { squad_id: men, building_id: hq.0 }]);
        for _ in 0..30 * SIM_TICK_HZ {
            held(&mut w, men, yellow);
            w.step();
            shots[i] += w.last_shots.iter().filter(|s| s.shooter_id == Some(men)).count();
        }
    }
    // A rifle's cycle is its cooldown, which the state stretches, and its aim, which it does not.
    let gun = l.db.get_for_faction(Faction::Soviet, SquadRole::LineInfantry);
    let slow = gun.suppression.expect("read from the files").suppressed.gun;
    let calm = gun.weapon.effective_shot_cycle_secs(18.0, false, 1.0);
    let want = gun.weapon.effective_shot_cycle_secs(18.0, false, slow.cooldown) / calm;
    println!("at a building {shots:?} shots normal and yellow, cycle x{want}");
    assert!(want > 1.3 && shots[1] > 0, "x{want}, {shots:?}");
    assert!((shots[0] as f32 - shots[1] as f32 * want).abs() <= 2.5, "x{want}, {shots:?}");
}
