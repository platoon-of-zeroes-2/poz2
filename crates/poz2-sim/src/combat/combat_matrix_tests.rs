//! Milestone 72: the combat modifier matrix, in a live [`SimWorld`]. Weapon classes against
//! target states: green, yellow, red and no cover, a house, suppressed, pinned, pinned too
//! long and retreating men, a moving shooter, a suppressed shooter, rear armor, blasts on
//! armor, and veterancy ranks 1 to 3. Each cell is the damage the running sim deals against
//! what the gun's own retail row says it should.
use crate::commanders::commander_cards_tests::each;
use crate::abilities::execution_audit_tests::{army_of, range_world, spawn};
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::stats::WeaponStats;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Green,
    Yellow,
    Red,
    House,
    Suppressed,
    Pinned,
    PinnedLong,
    Retreating,
    Moving,
    ShakenShooter,
}

const STATES: [State; 11] = [
    State::Open,
    State::Green,
    State::Yellow,
    State::Red,
    State::House,
    State::Suppressed,
    State::Pinned,
    State::PinnedLong,
    State::Retreating,
    State::Moving,
    State::ShakenShooter,
];

/// Health no test gun gets through.
const ENDLESS_HP: f32 = 1.0e6;
const HOUSE: u32 = 9100;

fn hp(s: &Squad) -> f32 {
    s.model_hps.iter().sum()
}

/// `secs` of fire by `stem` (its secondaries alone when `mounts`) on an immortal `foe` held in
/// `state`, `dist` metres off: the damage dealt.
#[allow(clippy::too_many_arguments)]
fn fire(
    l: &Live,
    stem: &str,
    foe: &str,
    state: State,
    dist: f32,
    secs: f32,
    mounts: bool,
    rank: u8,
) -> f32 {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 7200 + u64::from(rank));
    let cell = match state {
        State::Green => 2,
        State::Yellow => 1,
        State::Red => poz2_map::COVER_CELL_NEGATIVE,
        _ => 0,
    };
    std::sync::Arc::make_mut(&mut w.map).cover.cells.fill(cell);
    let a = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
    let b = spawn(&mut w, l, 1, foe, 0.0, dist, std::f32::consts::PI)
        .unwrap_or_else(|| panic!("{foe}"));
    if state == State::House {
        w.world_buildings.push(WorldBuilding {
            id: HOUSE,
            entity_id: HOUSE,
            x: 0.0,
            z: dist,
            radius: 5.0,
            hp: ENDLESS_HP,
            max_hp: ENDLESS_HP,
            num_slots: 12,
            num_squad_slots: 1,
            half_w: 4.0,
            half_d: 3.0,
            ..Default::default()
        });
        assert!(w.enter_garrison(b, HOUSE), "{foe} boards");
    }
    w.squads.get_mut(&a).unwrap().vet_level = rank;
    let full = ENDLESS_HP * w.squads[&b].models as f32;
    let mut damage = 0.0;
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        {
            let t = w.squads.get_mut(&b).unwrap();
            if state == State::Retreating {
                (t.x, t.z) = (0.0, dist);
            }
            t.hold_fire = true;
            t.hp_per_model = ENDLESS_HP;
            t.model_hps.fill(ENDLESS_HP);
            t.current_model_hp = ENDLESS_HP;
            (t.suppression, t.suppression_status) = match state {
                State::Suppressed => (0.4, SuppressionStatus::Suppressed),
                State::Pinned | State::PinnedLong => (0.9, SuppressionStatus::Pinned),
                _ => (0.0, SuppressionStatus::Normal),
            };
            t.pinned_secs = if state == State::PinnedLong {
                60.0
            } else {
                0.0
            };
            t.retreating = state == State::Retreating;
            t.waypoints.clear();
            t.target_pos = None;
            t.cur_speed = 0.0;
        }
        {
            let s = w.squads.get_mut(&a).unwrap();
            (s.x, s.z) = (0.0, 0.0);
            (s.suppression, s.suppression_status) = if state == State::ShakenShooter {
                (0.4, SuppressionStatus::Suppressed)
            } else {
                (0.0, SuppressionStatus::Normal)
            };
            if state == State::Moving {
                // Straight at the enemy, so that every mount bears.
                s.target_pos = Some((0.0, 90.0));
                s.waypoints = vec![(0.0, 90.0)];
            }
            if mounts {
                s.shot_cooldown = 900.0;
            } else {
                s.coax_mg_cd = crate::vehicles::vehicle_secondary_weapons::SECONDARY_SILENCED_SECS * 2.0;
            }
        }
        w.step();
        let t = &w.squads[&b];
        damage += full - hp(t);
    }
    damage
}

/// Damage a second `guns` copies of `w` should deal a man of `size` in `state`, from the
/// weapon's rows alone.
fn expected(w: &WeaponStats, guns: f32, size: f32, state: State, dist: f32) -> f32 {
    let moving = state == State::Moving;
    let row = match state {
        State::Green => w.cover_table.heavy,
        State::Yellow => w.cover_table.light,
        State::Red => w.cover_table.negative,
        State::House => w.cover_table.garrison,
        _ => crate::stats::CoverMods::new(1.0, 1.0, 1.0),
    };
    let (acc, dmg) = match state {
        State::Suppressed => (w.target_suppressed_acc_mult, w.target_suppressed_dmg_mult),
        State::Pinned => (w.target_pinned_acc_mult, w.target_pinned_dmg_mult),
        State::PinnedLong => (w.target_pinned_acc_mult * 4.0, w.target_pinned_dmg_mult),
        State::Retreating => (0.4, 1.0),
        State::Moving => (w.moving_acc_mult, 1.0),
        State::ShakenShooter => (SUPPRESSED_ACCURACY_MULT, 1.0),
        _ => (1.0, 1.0),
    };
    let hit =
        (w.interp_accuracy(dist) * w.infantry_acc_mult * size * row.accuracy_multiplier * acc)
            .min(1.0);
    let per_round = hit * w.damage * w.infantry_dmg_mult * row.damage_multiplier * dmg;
    let mag = w.mag_size.max(1) as f32;
    // Retail slows a shaken man's cooldown and reload, not his aim or his burst.
    let slow = if state == State::ShakenShooter { SUPPRESSED_COOLDOWN_MULT } else { 1.0 };
    let clip = (mag - 1.0) * w.effective_shot_cycle_secs(dist, moving, slow)
        + w.effective_reload_cycle_secs(dist, slow);
    guns * per_round * w.burst_rounds_exact(dist, moving) * mag / clip
}

/// Every class of direct-fire gun, against men in every state: the running sim deals what the
/// gun's `cover_table`, `moving`, `target_suppressed_multipliers` and
/// `target_pinned_multipliers` rows say, within a sampling margin.
#[test]
fn live_m72_matrix_small_arms_by_target_state() {
    let Some(l) = live() else { return };
    // (class, squad, guns that fire, fires its mounts only, range)
    let classes = [
        ("rifle", "conscript_squad_mp", false, 15.0),
        ("rifle", "volksgrenadier_squad_mp", false, 15.0),
        // Past the 10 m within which no cover counts.
        ("submachine gun", "shock_troops_mp", false, 12.0),
        (
            "heavy machine gun",
            "mg42_heavy_machine_gun_squad_mp",
            false,
            25.0,
        ),
        (
            "heavy machine gun",
            "m1910_maxim_heavy_machine_gun_squad_mp",
            false,
            25.0,
        ),
        ("car machine gun", "m3a1_scout_car_squad_mp", false, 20.0),
        // The KV-8's flame burns everyone near and the ground under them: `kv8_weapons_tests`.
        ("tank machine guns", "panzer_iv_squad_mp", true, 20.0),
        ("tank machine guns", "t_34_76_squad_mp", true, 20.0),
    ];
    let rows = each(&classes, |&(class, stem, mounts, dist)| {
        let mut bad = Vec::new();
        let foe = if matches!(army_of(&l.db, stem), Faction::Wehrmacht | Faction::Okw) {
            "conscript_squad_mp"
        } else {
            "grenadier_squad_mp"
        };
        let bp =
            l.db.retail_unit_blueprint(stem)
                .unwrap_or_else(|| panic!("{stem}"));
        let size = l.db.retail_unit_blueprint(foe).unwrap().target_size;
        let men = if bp.role.is_vehicle() || bp.role == SquadRole::MachineGun {
            1.0
        } else {
            bp.models as f32
        };
        let guns: Vec<(WeaponStats, f32)> = if mounts {
            let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            let s = &w.squads[&id];
            s.secondary_weapons
                .iter()
                .filter(|m| s.secondary_fitted(m))
                .map(|m| (m.weapon.clone(), 1.0))
                .collect()
        } else {
            vec![(bp.weapon.clone(), men)]
        };
        let want = |state| {
            guns.iter()
                .map(|(w, n)| expected(w, *n, size, state, dist))
                .sum::<f32>()
        };
        let mut row = format!("{class:18} {stem:42}");
        let secs = 160.0;
        let open = fire(&l, stem, foe, State::Open, dist, secs, mounts, 0);
        for state in STATES {
            // A crew that must set up does not fire on the move, and vehicles are not shaken.
            if state == State::Moving && bp.role == SquadRole::MachineGun
                || state == State::ShakenShooter
                    && (bp.role.is_vehicle() || bp.role == SquadRole::MachineGun)
            {
                continue;
            }
            // A shaken squad fires a sixteenth as well: give it time.
            let longer = if state == State::ShakenShooter {
                8.0
            } else {
                1.0
            };
            let got = fire(&l, stem, foe, state, dist, secs * longer, mounts, 0) / longer;
            let (sim, file) = (got / open.max(1.0), want(state) / want(State::Open));
            row += &format!(" | {state:?} {sim:.2}/{file:.2}");
            if (sim - file).abs() > 0.04 + 0.16 * file {
                bad.push(format!("{class} {stem} {state:?}: deals {sim:.2} of its open-ground damage, the file says {file:.2}"));
            }
        }
        println!(
            "{row}  ({:.1} dps open, file {:.1})",
            open / secs,
            want(State::Open)
        );
        bad
    });
    let bad: Vec<String> = rows.into_iter().flatten().collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// One blast of `stem`'s own gun `at` metres in front of (or behind) a hull, `n` times:
/// the share of them that got through, and the mean damage.
fn blasts(l: &Live, stem: &str, foe: &str, behind: bool, n: u32) -> (f32, f32, f32) {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 7300);
    let a = spawn(&mut w, l, 0, stem, 0.0, -70.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
    let b = spawn(&mut w, l, 1, foe, 0.0, 20.0, std::f32::consts::PI)
        .unwrap_or_else(|| panic!("{foe}"));
    let gun = w.squads[&a].weapon.clone();
    let z = if behind { 20.5 } else { 19.5 };
    let (mut through, mut total) = (0, 0.0);
    for i in 0..n {
        {
            let t = w.squads.get_mut(&b).unwrap();
            t.hp_per_model = ENDLESS_HP;
            t.model_hps.fill(ENDLESS_HP);
            t.current_model_hp = ENDLESS_HP;
        }
        // A step keeps the rolls apart.
        w.tick += 1;
        let source = DamageSource::from_squad(&w.squads[&a]);
        let id = 90_000 + i;
        let armor = w.m72_shell_armor(id, &source, gun.damage.round(), true);
        w.m72.blast_armor = Some(armor);
        w.apply_aoe_blast_with(
            0.0,
            z,
            gun.aoe_radius,
            gun.damage,
            0.0,
            Some(&source),
            0.0,
            gun.aoe,
        );
        let lost = ENDLESS_HP - hp(&w.squads[&b]);
        total += lost;
        through += u32::from(lost > gun.damage * gun.aoe.falloff(0.5, gun.aoe_radius) * 0.9);
    }
    let t = &w.squads[&b];
    let plate = t
        .vet_mods()
        .armor(if behind { t.armor_rear } else { t.armor_front });
    let file = (gun.structure.aoe_penetration[0] / plate).min(1.0);
    (
        through as f32 / n as f32,
        total / n as f32,
        if file < PENETRATION_MIN_RATIO {
            0.0
        } else {
            file
        },
    )
}

/// BUG-377: a shell's blast gets through armor as often as its `aoe_penetration` beats the
/// plate it meets: always for a 105 mm howitzer, one time in five for a mortar bomb.
#[test]
fn live_m72_matrix_blasts_meet_armor_by_their_penetration() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for (stem, foe) in [
        ("mortar_team_81mm_mp", "t_34_76_squad_mp"),
        ("mortar_team_81mm_mp", "m3a1_scout_car_squad_mp"),
        ("pm-82_41_mortar_squad_mp", "panzer_iv_squad_mp"),
        ("pm-82_41_mortar_squad_mp", "tiger_squad_mp"),
        ("howitzer_105mm_le_fh18_artillery_mp", "t_34_76_squad_mp"),
        ("m1937_152mm_ml_20_artillery_mp", "panzer_iv_squad_mp"),
        ("katyusha_bm-13n_squad_mp", "panzer_iv_squad_mp"),
        ("panzerwerfer_squad_mp", "m4a3_sherman_squad_mp"),
        ("m7b1_priest_squad_mp", "panther_squad_mp"),
    ] {
        for behind in [false, true] {
            let (sim, mean, file) = blasts(&l, stem, foe, behind, 400);
            println!(
                "{stem:45} on {foe:28} rear {behind:5}: through {sim:.2}, armor says {file:.2}, mean {mean:.0}"
            );
            if (sim - file).abs() > 0.07 {
                bad.push(format!("{stem} on {foe}, rear {behind}: {sim:.2} of its blasts get through, not {file:.2}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Tank and anti-tank guns against the front and the rear plate: rounds penetrate as often as
/// the gun's penetration at that range over that plate.
#[test]
fn live_m72_matrix_guns_meet_front_and_rear_plates() {
    let Some(l) = live() else { return };
    let cells = [
        ("t_34_76_squad_mp", "panzer_iv_squad_mp"),
        ("t_34_76_squad_mp", "tiger_squad_mp"),
        ("m4a3_sherman_squad_mp", "panther_squad_mp"),
        ("panzer_iv_squad_mp", "is-2_mp"),
        ("panther_squad_mp", "t_34_76_squad_mp"),
        ("m1942_zis-3_76mm_at_gun_squad_mp", "tiger_squad_mp"),
        ("pak40_75mm_at_gun_squad_mp", "kv-1_commander_mp"),
        ("brit_6_pounder_at_gun_squad_mp", "panther_squad_mp"),
        ("cromwell_mk4_75mm_squad_mp", "panther_squad_mp"),
    ];
    let bad: Vec<String> = each(&cells, |&(stem, foe)| {
        let mut bad = Vec::new();
        for behind in [false, true] {
            let dist = 25.0;
            let mut w = range_world(&l.db, army_of(&l.db, stem), 7400);
            let Some(a) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0) else {
                bad.push(format!("{stem} is not fielded"));
                continue;
            };
            let Some(b) = spawn(&mut w, &l, 1, foe, 0.0, dist, 0.0) else {
                bad.push(format!("{foe} is not fielded"));
                continue;
            };
            let yaw = if behind { 0.0 } else { std::f32::consts::PI };
            let (mut hits, mut pens) = (0u32, 0u32);
            for _ in 0..(1200 * SIM_TICK_HZ) {
                {
                    let t = w.squads.get_mut(&b).unwrap();
                    (t.facing_yaw, t.hold_fire, t.hp_per_model) = (yaw, true, ENDLESS_HP);
                    t.model_hps.fill(ENDLESS_HP);
                    t.current_model_hp = ENDLESS_HP;
                    let s = w.squads.get_mut(&a).unwrap();
                    s.coax_mg_cd = crate::vehicles::vehicle_secondary_weapons::SECONDARY_SILENCED_SECS * 2.0;
                    s.shot_cooldown = s.shot_cooldown.min(0.5);
                }
                w.step();
                for s in w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon && s.hit) {
                    hits += 1;
                    pens += u32::from(s.penetrated);
                }
                if hits >= 600 {
                    break;
                }
            }
            let t = &w.squads[&b];
            let plate = t.vet_mods().armor(if behind { t.armor_rear } else { t.armor_front });
            let file = (w.squads[&a].weapon.interp_penetration(dist) / plate).min(1.0);
            let sim = pens as f32 / hits.max(1) as f32;
            println!("{stem:36} on {foe:22} rear {behind:5}: {pens}/{hits} = {sim:.2}, file {file:.2} (plate {plate:.0})");
            if hits < 200 || (sim - file).abs() > 0.08 {
                bad.push(format!("{stem} on {foe}, rear {behind}: {pens} of {hits} rounds penetrate, the file says {file:.2}"));
            }
        }
        bad
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The state a squad is in through a minute of fire by `stem` in `cell` cover, then through a
/// quiet minute: `(seconds to yellow, seconds to red, seconds to recover, red share of the
/// last half minute under fire)`.
fn shaken(
    l: &Live,
    stem: &str,
    cell: u8,
    dist: f32,
) -> (Option<f32>, Option<f32>, Option<f32>, f32) {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 7500);
    w.map_mut().cover.cells.fill(cell);
    let foe = if matches!(army_of(&l.db, stem), Faction::Wehrmacht | Faction::Okw) {
        "conscript_squad_mp"
    } else {
        "grenadier_squad_mp"
    };
    let a = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
    let b = spawn(&mut w, l, 1, foe, 0.0, dist, std::f32::consts::PI).unwrap();
    let (mut first, mut yellow, mut red, mut calm, mut red_ticks) = (None, None, None, None, 0);
    for t in 0..60 * SIM_TICK_HZ {
        let s = w.squads.get_mut(&b).unwrap();
        s.hold_fire = true;
        s.model_hps.fill(ENDLESS_HP);
        w.step();
        if first.is_none() && w.last_shots.iter().any(|s| s.team == 0) {
            first = Some(t);
        }
        let secs = |t: u32| (t - first.unwrap_or(t)) as f32 * SIM_DT;
        let state = w.squads[&b].suppression_status;
        if state != SuppressionStatus::Normal {
            yellow = yellow.or(Some(secs(t)));
        }
        if state == SuppressionStatus::Pinned {
            red = red.or(Some(secs(t)));
            red_ticks += u32::from(t >= 30 * SIM_TICK_HZ);
        }
    }
    w.squads.remove(&a);
    for t in 0..60 * SIM_TICK_HZ {
        w.step();
        if w.squads[&b].suppression_status == SuppressionStatus::Normal {
            calm = Some(t as f32 * SIM_DT);
            break;
        }
    }
    (
        yellow,
        red,
        calm,
        red_ticks as f32 / (30 * SIM_TICK_HZ) as f32,
    )
}

/// Every army's heavy machine gun turns a squad in the open yellow, then red, and more slowly
/// behind green cover; out of the fight the squad is itself again some seconds after the
/// retail `noncombat_delay` (7 s). The M15A1's .50 cal mounts follow the same rule (BUG-378): a
/// yellow squad takes half of each further round, a red one a tenth.
#[test]
fn live_m72_matrix_suppression_builds_and_fades() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for (stem, hmg) in [
        ("mg42_heavy_machine_gun_squad_mp", true),
        ("mg34_heavy_machine_gun_squad_mp", true),
        ("m1910_maxim_heavy_machine_gun_squad_mp", true),
        ("dshk_38_hmg_squad_mp", true),
        ("m2hb_50cal_hmg_squad_mp", true),
        ("british_machine_gun_squad_mp", true),
        ("m15a1_aa_halftrack_squad_mp", false),
    ] {
        if l.db.retail_unit_blueprint(stem).is_none() {
            bad.push(format!("{stem} is not fielded"));
            continue;
        }
        let dist = if hmg { 28.0 } else { 22.0 };
        let open = shaken(&l, stem, 0, dist);
        let green = shaken(&l, stem, 2, dist);
        println!("{stem:42} open {open:?}\n{:42} green {green:?}", "");
        if hmg {
            let (Some(yellow), Some(red), Some(calm)) = (open.0, open.1, open.2) else {
                bad.push(format!("{stem}: {open:?} in the open"));
                continue;
            };
            if !(yellow < red && (4.0..25.0).contains(&calm)) {
                bad.push(format!(
                    "{stem}: yellow at {yellow}, red at {red}, calm after {calm}"
                ));
            }
            if green.1.is_some_and(|g| g < red) {
                bad.push(format!(
                    "{stem}: pins men in green cover sooner ({green:?}) than in the open ({open:?})"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Ranks 1 to 3 of line squads, guns and tanks make them deal what the ranks' own modifiers
/// say: accuracy, cooldown, reload, burst and damage.
#[test]
fn live_m72_matrix_veterancy_scales_fire() {
    let Some(l) = live() else { return };
    let cells = [
        ("conscript_squad_mp", "grenadier_squad_mp", 15.0),
        ("grenadier_squad_mp", "conscript_squad_mp", 20.0),
        ("riflemen_squad_mp", "grenadier_squad_mp", 15.0),
        ("volksgrenadier_squad_mp", "riflemen_squad_mp", 15.0),
        ("shock_troops_mp", "grenadier_squad_mp", 8.0),
        ("panzer_grenadier_squad_mp", "conscript_squad_mp", 10.0),
        (
            "mg42_heavy_machine_gun_squad_mp",
            "conscript_squad_mp",
            25.0,
        ),
    ];
    let bad: Vec<String> = each(&cells, |&(stem, foe, dist)| {
        let mut bad = Vec::new();
        let base = fire(&l, stem, foe, State::Open, dist, 160.0, false, 0);
        for rank in 1..=3u8 {
            let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
            let a = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
            w.squads.get_mut(&a).unwrap().vet_level = rank;
            let s = &w.squads[&a];
            let (v, g) = (s.vet_mods(), &s.weapon);
            let size = l.db.retail_unit_blueprint(foe).unwrap().target_size;
            let per = |cd: f32, rl: f32, acc: f32, dmg: f32| {
                let mag = g.mag_size.max(1) as f32;
                let clip = (mag - 1.0) * g.effective_shot_cycle_secs(dist, false, cd) + g.effective_reload_cycle_secs(dist, rl);
                (g.interp_accuracy(dist) * g.infantry_acc_mult * size * acc).min(1.0) * dmg * mag / clip
            };
            let file = per(v.cooldown_mult, v.reload_mult, v.accuracy_mult, v.damage_mult) / per(1.0, 1.0, 1.0, 1.0);
            let got = fire(&l, stem, foe, State::Open, dist, 160.0, false, rank);
            let sim = got / base.max(1.0);
            println!("{stem:36} rank {rank}: {sim:.2}, its ranks say {file:.2}");
            if (sim / file - 1.0).abs() > 0.16 {
                bad.push(format!("{stem} rank {rank} deals {sim:.2} of its rank 0 damage, its ranks say {file:.2}"));
            }
        }
        bad
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// What one grenade, one Molotov and one satchel do to six men in the open, behind green cover
/// and in a house (`tp_heavy` and `tp_garrison_cover` damage 0.5 and 1.0 for a frag, 1.0 and
/// 1.25 for fire).
#[test]
fn live_m72_matrix_grenades_reach_a_house() {
    let Some(l) = live() else { return };
    let burst = |payload: GrenadePayload, state: State| {
        let mut w = range_world(&l.db, Faction::Soviet, 7600);
        w.map_mut()
            .cover
            .cells
            .fill(if state == State::Green { 2 } else { 0 });
        let a = spawn(&mut w, &l, 0, "shock_troops_mp", 0.0, -60.0, 0.0).unwrap();
        let b = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 20.0, 0.0).unwrap();
        if state == State::House {
            w.world_buildings.push(WorldBuilding {
                id: HOUSE,
                entity_id: HOUSE,
                x: 0.0,
                z: 20.0,
                radius: 5.0,
                hp: ENDLESS_HP,
                max_hp: ENDLESS_HP,
                num_slots: 12,
                num_squad_slots: 1,
                half_w: 4.0,
                half_d: 3.0,
                ..Default::default()
            });
            assert!(w.enter_garrison(b, HOUSE));
        }
        w.step();
        let s = w.squads.get_mut(&b).unwrap();
        s.hold_fire = true;
        s.hp_per_model = ENDLESS_HP;
        s.model_hps.fill(ENDLESS_HP);
        // Men at the same distances in every state.
        for (i, o) in s.slot_offsets.iter_mut().enumerate() {
            *o = (i as f32 * 0.4, 0.0);
        }
        let before = hp(s);
        let (x, z) = (s.x, s.z);
        let src = w.squads[&a].clone();
        w.grenades.push(ActiveGrenade {
            id: 91_000,
            owner_team: 0,
            start_x: 0.0,
            start_z: 0.0,
            target_x: x,
            target_z: z,
            fuse_total: 0.1,
            fuse_remaining: 0.1,
            payload,
            source_player: 0,
            source_name: "frag grenade".into(),
            source_role: src.role,
            source_mortar: false,
            source_squad: None,
        });
        w.step_smoke_and_grenades();
        for _ in 0..2 * SIM_TICK_HZ {
            w.step_fire_zones();
        }
        before - hp(&w.squads[&b])
    };
    let mut bad = Vec::new();
    for (payload, green, house) in [
        (GrenadePayload::Blast, 0.5, 1.0),
        (GrenadePayload::BundleGrenade, 0.5, 1.0),
        (GrenadePayload::RifleGrenade, 0.5, 1.0),
        (GrenadePayload::SatchelCharge, 0.5, 1.0),
        (GrenadePayload::Molotov, 1.0, 1.25),
        (GrenadePayload::IncendiaryGrenade, 1.0, 1.25),
    ] {
        let open = burst(payload, State::Open);
        let (g, h) = (
            burst(payload, State::Green) / open,
            burst(payload, State::House) / open,
        );
        println!(
            "{payload:?}: open {open:.0}, green x{g:.2} (file {green}), house x{h:.2} (file {house})"
        );
        if (g - green).abs() > 0.06 || h < house - 0.06 {
            bad.push(format!(
                "{payload:?}: green x{g:.2} not {green}, house x{h:.2} not {house}"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ---- what earlier fixes of the milestone left standing --------------------------------------

/// BUG-346: the 45 mm M-42 is a crewed gun, not a light tank, whatever folder it lies in.
#[test]
fn live_m72_the_45mm_is_a_crewed_gun() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 7700);
    let id = spawn(
        &mut w,
        &l,
        0,
        "m1937_53-k_45mm_at_gun_squad_mp",
        0.0,
        0.0,
        0.0,
    )
    .expect("fielded");
    let s = &w.squads[&id];
    assert_eq!(s.role, SquadRole::AtGun);
    assert!(
        !s.role.is_vehicle() && s.models > 1 && s.armor_front <= 10.0,
        "{} men, armor {}",
        s.models,
        s.armor_front
    );
}

/// BUG-348 and BUG-349: the KV-8 fires its two live guns, and a hull mounts only what its
/// archive blueprint lists. The Goliath, the glider and the 221 fired twin tank machine guns
/// they do not have.
#[test]
fn live_m72_hulls_mount_what_the_archive_lists() {
    let Some(l) = live() else { return };
    for (stem, foe_at) in [("goliath_mp", 12.0), ("glider_commandos_only_mp", 12.0)] {
        let mut w = range_world(&l.db, army_of(&l.db, stem), 7701);
        let a = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
        let foe = if army_of(&l.db, stem) == Faction::Okw {
            "conscript_squad_mp"
        } else {
            "grenadier_squad_mp"
        };
        let b = spawn(&mut w, &l, 1, foe, 0.0, foe_at, 0.0).unwrap();
        w.squads.get_mut(&b).unwrap().hold_fire = true;
        let before = hp(&w.squads[&b]);
        for _ in 0..10 * SIM_TICK_HZ {
            w.step();
            assert!(
                !w.last_shots.iter().any(|s| s.team == 0),
                "{stem} fires a gun it does not have"
            );
        }
        assert_eq!(hp(&w.squads[&b]), before, "{stem}");
        assert!(w.squads.contains_key(&a));
    }
    let kv8 = l.db.retail_unit_blueprint("kv-8_mp").expect("fielded");
    assert!(
        kv8.weapon.weapon_stem.contains("flame"),
        "{}",
        kv8.weapon.weapon_stem
    );
    for g in std::iter::once(&kv8.weapon).chain(kv8.secondary_weapons.iter().map(|s| &s.weapon)) {
        assert!(
            l.weapons.contains_key(&g.weapon_stem),
            "{} is no archive gun",
            g.weapon_stem
        );
    }
}

/// BUG-347: a mounted gun meets the rear plate from behind, as the main gun does.
#[test]
fn live_m72_mounted_guns_meet_the_rear_plate() {
    let Some(l) = live() else { return };
    // The Crocodile's 75 mm is its secondary.
    let through = |behind: bool| {
        let mut w = range_world(&l.db, Faction::British, 7702);
        let a = spawn(&mut w, &l, 0, "churchill_crocodile_mp", 0.0, 0.0, 0.0).expect("fielded");
        let b = spawn(&mut w, &l, 1, "tiger_squad_mp", 0.0, 25.0, 0.0).expect("fielded");
        let (mut hits, mut pens) = (0u32, 0u32);
        for _ in 0..600 * SIM_TICK_HZ {
            let t = w.squads.get_mut(&b).unwrap();
            t.facing_yaw = if behind { 0.0 } else { std::f32::consts::PI };
            (t.hold_fire, t.hp_per_model, t.current_model_hp) = (true, ENDLESS_HP, ENDLESS_HP);
            t.model_hps.fill(ENDLESS_HP);
            for m in &mut w.squads.get_mut(&a).unwrap().secondary_weapons {
                m.cooldown_secs = m.cooldown_secs.min(0.5);
            }
            w.step();
            for s in w
                .last_shots
                .iter()
                .filter(|s| s.team == 0 && s.is_cannon && s.hit)
            {
                hits += 1;
                pens += u32::from(s.penetrated);
            }
        }
        assert!(hits > 100, "{hits} hits");
        pens as f32 / hits as f32
    };
    let (front, rear) = (through(false), through(true));
    println!("front {front:.2}, rear {rear:.2}");
    assert!(rear > front + 0.15, "front {front:.2}, rear {rear:.2}");
}

/// BUG-345: Assault Pioneers whose Panzerschreck carrier fell may buy it back.
/// BUG-373: they may take a put-away minesweeper out again.
#[test]
fn live_m72_assault_pioneers_get_their_kit_back() {
    let Some(l) = live() else { return };
    let stem = "assault_pioneer_squad_mp";
    let ready = |upgrade: &str| {
        let mut w = range_world(&l.db, Faction::Okw, 7703);
        let a = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect("fielded");
        w.points.iter_mut().for_each(|p| p.owner_team = Some(0));
        w.squads.get_mut(&a).unwrap().last_combat_tick = None;
        assert!(
            w.purchase_squad_kit_upgrade(0, a, upgrade),
            "{upgrade} is on sale"
        );
        for _ in 0..35 * SIM_TICK_HZ {
            w.step();
        }
        (w, a)
    };
    let (mut w, a) = ready("assault_pioneer_combat_upgrade");
    assert!(
        w.squads[&a]
            .slot_weapons
            .iter()
            .any(|s| s.weapon.weapon_stem.contains("panzerschreck"))
    );
    let rebuy = "assault_pioneer_panzerschreck_upgrade_rebuy";
    assert!(
        !w.purchase_squad_kit_upgrade(0, a, rebuy),
        "the squad still carries its own"
    );
    w.squads.get_mut(&a).unwrap().slot_weapons.clear();
    assert!(
        w.purchase_squad_kit_upgrade(0, a, rebuy),
        "the carrier fell"
    );

    let (mut w, a) = ready("assault_pioneer_repair_upgrade");
    let press = |w: &mut SimWorld, stem: &str| {
        assert!(
            w.activate_squad_ability(0, a, stem, (0.0, 0.0), None, None),
            "{stem}"
        );
        for _ in 0..3 * SIM_TICK_HZ {
            w.step();
        }
    };
    assert!(w.squads[&a].has_minesweeper);
    press(&mut w, "minesweeper_put_away_mp");
    assert!(!w.squads[&a].has_minesweeper, "put away");
    press(&mut w, "minesweeper_deploy_mp");
    assert!(w.squads[&a].has_minesweeper, "out again");
}
