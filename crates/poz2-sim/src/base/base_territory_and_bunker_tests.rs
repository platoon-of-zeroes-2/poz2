//! Milestone 69 gates: JD's 2026-12-16 playtest (BUG-275..), sim side.
//! Each test names the bug it pins down.
use poz2_map::portable_math::PortableMath;
use crate::*;

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn live_db() -> Option<ArmyStatsDb> {
    live_vfs().map(|vfs| ArmyStatsDb::load_from_vfs(&vfs))
}

/// The live `<prefix>**/<stem>.rgd`.
fn live_rgd(vfs: &poz2_vfs::Vfs, prefix: &str, stem: &str) -> poz2_rgd::RgdFile {
    let tail = format!("/{stem}.rgd");
    let path = vfs
        .find(stem)
        .into_iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.starts_with(prefix) && p.ends_with(&tail))
        .unwrap_or_else(|| panic!("{stem} under {prefix}"));
    poz2_rgd::RgdFile::parse(&vfs.read(&path).unwrap()).unwrap()
}

/// The flat test map on a 2 m nav grid (128 x 128 cells over 256 m).
fn world_with(f0: Faction, f1: Faction, db: ArmyStatsDb, seed: u64) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        db,
        &MatchSetup {
            seed,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

fn blueprint(db: &ArmyStatsDb, sbps: &str) -> Option<UnitBlueprintStats> {
    if sbps == "t-70m_mp" {
        return Some(variant_blueprint(db, UnitVariant::T70));
    }
    db.retail_unit_blueprint(sbps)
        .cloned()
        .or_else(|| roster_unit(sbps).map(|u| db.roster_blueprint(u)))
        .or_else(|| crate::base::british_company_tanks::british_spec_unit(sbps).map(|u| db.roster_blueprint(u)))
}

/// A finished field defense of `owner`, dropped straight onto the map.
pub(crate) fn finished_defense(
    w: &mut SimWorld,
    owner: PlayerId,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
    yaw: f32,
) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let max_hp = kind.max_hp();
    let team = w.players[owner as usize].team;
    let faction = w.players[owner as usize].faction;
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team,
        faction,
        kind,
        x,
        z,
        yaw,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

fn spawn_stem(w: &mut SimWorld, pid: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let bp = blueprint(&w.stats, sbps).unwrap_or_else(|| panic!("{sbps} has a blueprint"));
    let id = w.spawn_blueprint(pid, bp).unwrap();
    put(w, id, x, z);
    id
}

// ---- BUG-279: autocannon lethality ---------------------------------------------------

/// The firing lane's x. The test map's victory point stands at (0, 20), and a squad put on
/// its flag steps 2 m aside, so duels are fought down a clear lane beside it.
const LANE_X: f32 = 20.0;

/// Longest duel [`ttk`] watches.
const TTK_CAP_SECS: u32 = 240;

/// A sandbag wall on the gun's side of a squad `range` m away, over its whole front.
fn sandbag_front(w: &mut SimWorld, range: f32) {
    for x in [LANE_X - 3.0, LANE_X, LANE_X + 3.0] {
        let d = finished_defense(w, 1, FieldDefenseKind::Sandbags, x, range - 1.6, 0.0);
        if let Some(d) = w.field_defenses.iter_mut().find(|f| f.id == d) {
            d.hp = 1.0e6;
            d.max_hp = 1.0e6;
        }
    }
}

/// Where the men stand once they have taken their places, as offsets from the squad's
/// centre: entry `n` for `n` survivors, who close up as the others fall. With it, how far
/// that centre is from a gun at the origin. Men in cover line the wall about 1.2 m apart, so
/// one shell can reach two of them; where the wall's spots leave gaps it reaches one.
fn settled_men(
    db: &ArmyStatsDb,
    victim: &str,
    vf: Faction,
    range: f32,
    green: bool,
) -> (Vec<Vec<(f32, f32)>>, f32) {
    let mut w = world_with(Faction::Wehrmacht, vf, db.clone(), 1);
    w.squads.clear();
    let v = spawn_stem(&mut w, 1, victim, LANE_X, range);
    if green {
        sandbag_front(&mut w, range);
    }
    let full = w.squads[&v].models as usize;
    let mut spots = vec![Vec::new(); full + 1];
    for n in (1..=full).rev() {
        while w.squads[&v].models as usize > n {
            kill_model_at(w.squads.get_mut(&v).unwrap(), 0);
        }
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.squads.get_mut(&v).unwrap().retreating = false;
            w.step();
        }
        spots[n] = w.squads[&v].slot_offsets[..n].to_vec();
    }
    let s = &w.squads[&v];
    (spots, (s.x - LANE_X).phypot(s.z))
}

/// One gun against one squad that holds its fire, `range` m apart.
/// Returns (seconds to first death, half the squad, wipe), capped at [`TTK_CAP_SECS`], and
/// rounds.
#[allow(clippy::too_many_arguments, reason = "flat test helper")]
fn ttk(
    db: &ArmyStatsDb,
    gun: &str,
    gf: Faction,
    victim: &str,
    vf: Faction,
    range: f32,
    green: bool,
    seed: u64,
) -> [f32; 4] {
    let bp = blueprint(db, gun).unwrap_or_else(|| panic!("{gun} has a blueprint"));
    ttk_with(db, &bp, gf, victim, vf, range, green, seed)
}

#[allow(clippy::too_many_arguments, reason = "flat test helper")]
fn ttk_with(
    db: &ArmyStatsDb,
    gun: &UnitBlueprintStats,
    gf: Faction,
    victim: &str,
    vf: Faction,
    range: f32,
    green: bool,
    seed: u64,
) -> [f32; 4] {
    let mut w = world_with(gf, vf, db.clone(), seed);
    w.squads.clear();
    let g = w.spawn_blueprint(0, gun.clone()).unwrap();
    put(&mut w, g, LANE_X, 0.0);
    let v = spawn_stem(&mut w, 1, victim, LANE_X, range);
    if green {
        sandbag_front(&mut w, range);
    }
    let n = w.squads[&v].models;
    w.squads.get_mut(&v).unwrap().hold_fire = true;
    w.squads
        .get_mut(&g)
        .unwrap()
        .model_hps
        .iter_mut()
        .for_each(|h| *h = 1.0e6);
    let mut out = [TTK_CAP_SECS as f32; 4];
    let mut rounds = 0.0;
    for t in 0..(TTK_CAP_SECS * SIM_TICK_HZ) {
        w.step();
        rounds += w.last_shots.iter().filter(|s| s.is_cannon).count() as f32;
        let secs = t as f32 * SIM_DT;
        let left = w.squads.get(&v).map_or(0, |s| s.models);
        if left < n && out[0] >= TTK_CAP_SECS as f32 {
            out[0] = secs;
        }
        if left * 2 <= n && out[1] >= TTK_CAP_SECS as f32 {
            out[1] = secs;
        }
        if left == 0 {
            out[2] = secs;
            break;
        }
        if let Some(s) = w.squads.get_mut(&v) {
            s.retreating = false;
        }
    }
    out[3] = rounds;
    out
}

fn mean_ttk(
    db: &ArmyStatsDb,
    gun: &str,
    gf: Faction,
    victim: &str,
    vf: Faction,
    range: f32,
    green: bool,
) -> [f32; 4] {
    let runs = 12;
    let mut sum = [0.0f32; 4];
    for s in 0..runs {
        let r = ttk(db, gun, gf, victim, vf, range, green, 6900 + s);
        for i in 0..4 {
            sum[i] += r[i] / runs as f32;
        }
    }
    sum
}

const VICTIMS: [(&str, Faction); 3] = [
    ("conscript_squad_mp", Faction::Soviet),
    ("riflemen_squad_mp", Faction::UsForces),
    ("tommy_squad_mp", Faction::British),
];

/// Every autocannon and flak gun the five armies field, as `(squad, army)`.
const AUTOCANNONS: [(&str, Faction); 10] = [
    ("ostwind_squad_mp", Faction::Wehrmacht),
    ("ostwind_squad_westgerman_mp", Faction::Okw),
    ("scoutcar_sdkfz222_mp", Faction::Wehrmacht),
    ("sdkfz_251_17_flak_halftrack_squad_mp", Faction::Okw),
    ("panzer_ii_luchs_squad_mp", Faction::Okw),
    ("centaur_aa_mk2_squad_mp", Faction::British),
    ("t-70m_mp", Faction::Soviet),
    ("m5_halftrack_squad_mp", Faction::Soviet),
    ("m5a1_stuart_squad_mp", Faction::UsForces),
    ("m15a1_aa_halftrack_squad_mp", Faction::UsForces),
];

#[test]
#[ignore = "prints the benchmark table"]
fn autocannon_ttk_table() {
    let Some(db) = live_db() else { return };
    for (gun, gf) in AUTOCANNONS {
        let Some(bp) = blueprint(&db, gun) else {
            eprintln!("-- {gun}: no blueprint");
            continue;
        };
        let w = &bp.weapon;
        eprintln!(
            "== {gun}: {} dmg {} acc {}/{}/{} aoe {} {:?} mag {} rounds {} cycle20 {:.3} reload20 {:.3} scatter {}/{}/{} cannon {} slots {:?}",
            w.weapon_stem,
            w.damage,
            w.acc_near,
            w.acc_mid,
            w.acc_far,
            w.aoe_radius,
            w.aoe,
            w.mag_size,
            w.rounds_per_burst,
            w.effective_shot_cycle_secs(20.0, false, 1.0),
            w.effective_reload_cycle_secs(20.0, 1.0),
            w.scatter_angle_deg,
            w.scatter_distance_ratio,
            w.scatter_distance_max,
            w.is_cannon,
            bp.spawn_weapons
                .iter()
                .map(|s| s.weapon.weapon_stem.clone())
                .collect::<Vec<_>>()
        );
        let axis = matches!(gf, Faction::Wehrmacht | Faction::Okw);
        let victims: &[(&str, Faction)] = if axis {
            &VICTIMS
        } else {
            &[("grenadier_squad_mp", Faction::Wehrmacht)]
        };
        for &(victim, vf) in victims {
            for green in [false, true] {
                for range in [20.0, 35.0] {
                    let r = mean_ttk(&db, gun, gf, victim, vf, range, green);
                    eprintln!(
                        "{gun:38} vs {victim:20} {range:>3} m {} first {:5.1} half {:5.1} wipe {:5.1} rounds {:5.1}",
                        if green { "green" } else { "open " },
                        r[0],
                        r[1],
                        r[2],
                        r[3]
                    );
                }
            }
        }
    }
}

/// The Ostwind's gun as its live file states it, read here field by field.
struct LiveShellGun {
    damage: f32,
    acc: [f32; 3],
    range: f32,
    shot_secs: f32,
    mag: u32,
    reload_secs: f32,
    aoe_dist: [f32; 3],
    aoe_dmg: [f32; 3],
    max_men: usize,
    half_angle: f32,
    depth_max: f32,
    heavy: (f32, f32),
}

impl LiveShellGun {
    fn read(vfs: &poz2_vfs::Vfs, stem: &str) -> Self {
        let rgd = live_rgd(vfs, "attrib/weapon/", stem);
        let f = |p: &[&str]| {
            let path: Vec<&str> = std::iter::once("weapon_bag")
                .chain(p.iter().copied())
                .collect();
            rgd.root
                .get_path(&path)
                .and_then(poz2_rgd::RgdValue::as_f32)
                .unwrap_or_else(|| panic!("{stem} {p:?}"))
        };
        let nmf = |t: &str| [f(&[t, "near"]), f(&[t, "mid"]), f(&[t, "far"])];
        let aoe = |t: &str| {
            [
                f(&["area_effect", t, "near"]),
                f(&["area_effect", t, "mid"]),
                f(&["area_effect", t, "far"]),
            ]
        };
        Self {
            damage: f(&["damage", "max"]),
            acc: nmf("accuracy"),
            range: f(&["range", "max"]),
            shot_secs: f(&["aim", "fire_aim_time", "max"]) + f(&["cooldown", "duration", "max"]),
            mag: f(&["reload", "frequency", "max"]) as u32 + 1,
            reload_secs: f(&["reload", "duration", "max"]),
            aoe_dist: aoe("distance"),
            aoe_dmg: aoe("damage"),
            max_men: rgd
                .root
                .get_path(&["weapon_bag", "area_effect", "damage_max_members_per_squad"])
                .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|i| i as f32)))
                .unwrap() as usize,
            half_angle: f(&["scatter", "angle_scatter"]).to_radians() * 0.5,
            depth_max: f(&["scatter", "distance_scatter_max"]),
            heavy: (
                f(&["cover_table", "tp_heavy", "accuracy_multiplier"]),
                f(&["cover_table", "tp_heavy", "damage_multiplier"]),
            ),
        }
    }

    fn blast(&self, d: f32) -> f32 {
        let ([n, m, r], [dn, dm, df]) = (self.aoe_dist, self.aoe_dmg);
        let mix = |t: f32, a: f32, b: f32| a + (b - a) * t.clamp(0.0, 1.0);
        if d > r {
            0.0
        } else if d <= n {
            dn
        } else if d <= m {
            mix((d - n) / (m - n), dn, dm)
        } else {
            mix((d - m) / (r - m), dm, df)
        }
    }

    /// Mean seconds to wipe a squad of `hp` a man, `dist` m away, whose `n` survivors stand at
    /// `spots[n]` (offsets from the squad centre).
    fn wipe_secs(
        &self,
        spots: &[Vec<(f32, f32)>],
        hp: f32,
        size: f32,
        dist: f32,
        green: bool,
    ) -> f32 {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut roll = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u64 << 24) as f32
        };
        let half = self.range * 0.5;
        let acc = if dist < half {
            self.acc[0] + (self.acc[1] - self.acc[0]) * dist / half
        } else {
            self.acc[1] + (self.acc[2] - self.acc[1]) * (dist - half) / half
        };
        let (cov_acc, cov_dmg) = if green { self.heavy } else { (1.0, 1.0) };
        let runs = 600;
        let mut total = 0.0;
        for _ in 0..runs {
            let mut squad: Vec<((f32, f32), f32)> =
                spots[spots.len() - 1].iter().map(|m| (*m, hp)).collect();
            let (mut t, mut left) = (0.0f32, self.mag);
            loop {
                // The gun stays on the man it is shooting; now and then it picks another.
                let mut aim = (0..squad.len())
                    .min_by(|a, b| squad[*a].1.total_cmp(&squad[*b].1))
                    .unwrap();
                if roll() >= FOCUS_FIRE_HIT_SHARE && squad.len() > 1 {
                    aim = (aim + 1 + (roll() * (squad.len() - 1) as f32) as usize) % squad.len();
                }
                let (ax, az) = squad[aim].0;
                let hit = roll() <= acc * size * cov_acc;
                let (x, z) = if hit {
                    (ax, az)
                } else {
                    let lat = (roll() * 2.0 - 1.0) * self.half_angle.ptan() * dist;
                    (
                        ax + lat,
                        az + (roll() * 2.0 - 1.0) * self.depth_max.min(dist),
                    )
                };
                let mut near: Vec<(usize, f32)> = squad
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (i, ((m.0.0 - x).powi(2) + (m.0.1 - z).powi(2)).sqrt()))
                    .filter(|(_, d)| self.blast(*d) > 0.0)
                    .collect();
                near.sort_by(|a, b| a.1.total_cmp(&b.1));
                near.truncate(self.max_men);
                for (i, d) in near {
                    let share = if hit && i == aim { 1.0 } else { self.blast(d) };
                    squad[i].1 -= self.damage * share * cov_dmg;
                }
                squad.retain(|m| m.1 > 0.0);
                let standing = squad.len();
                for (m, spot) in squad.iter_mut().zip(&spots[standing]) {
                    m.0 = *spot;
                }
                if squad.is_empty() || t > 300.0 {
                    break;
                }
                left -= 1;
                t += self.shot_secs;
                if left == 0 {
                    left = self.mag;
                    t += self.reload_secs;
                }
            }
            total += t;
        }
        total / runs as f32
    }
}

/// BUG-279: the Ostwind's 3.7 cm gun alone wipes Conscripts, Riflemen and Infantry Sections
/// in the time its live weapon file gives, in the open and in green cover, at 20 m and 35 m.
/// The expectation is a separate Monte Carlo written from the raw `.rgd` numbers, with the
/// men standing where the sim stands them.
#[test]
fn ostwind_time_to_kill_matches_its_live_weapon() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let gun = LiveShellGun::read(&vfs, "ostwind_flak_43_37mm_mp");
    assert_eq!((gun.damage, gun.mag, gun.max_men), (40.0, 8, 2));
    let mut bare = blueprint(&db, "ostwind_squad_mp").unwrap();
    assert_eq!(bare.weapon.weapon_stem, "ostwind_flak_43_37mm_mp");
    // Silent, not removed: a tank without secondaries fires a stand-in coaxial gun.
    bare.secondary_weapons
        .iter_mut()
        .for_each(|sw| sw.weapon.damage = 0.0);
    let runs = 16;
    for (victim, vf) in VICTIMS {
        for green in [false, true] {
            let mut at = [0.0f32; 2];
            for (i, range) in [20.0f32, 35.0].into_iter().enumerate() {
                let mut sum = 0.0;
                for s in 0..runs {
                    sum += ttk_with(
                        &db,
                        &bare,
                        Faction::Wehrmacht,
                        victim,
                        vf,
                        range,
                        green,
                        4200 + s,
                    )[2];
                }
                at[i] = sum / runs as f32;
                let vbp = blueprint(&db, victim).unwrap();
                let (spots, dist) = settled_men(&db, victim, vf, range, green);
                let want = gun.wipe_secs(&spots, vbp.hp_per_model, vbp.target_size, dist, green);
                let off = at[i] / want;
                eprintln!(
                    "{victim:20} {range} m green {green}: sim {:.1} s, live file {want:.1} s",
                    at[i]
                );
                assert!(
                    (0.8..1.25).contains(&off),
                    "{victim} {range} m green {green}: sim {:.1} s, live {want:.1} s",
                    at[i]
                );
            }
            assert!(
                // The two differ by a few percent, less than sixteen fights scatter.
                at[1] > at[0] * 0.95,
                "{victim} green {green}: 35 m {:.1} s, 20 m {:.1} s",
                at[1],
                at[0]
            );
        }
    }
}

/// BUG-279: the Ostwind's hull MG34 does the damage its live file gives it, no more: rounds
/// a burst, seconds a burst and accuracy read straight from the `.rgd`.
#[test]
fn ostwind_hull_machine_gun_matches_its_live_weapon() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut mg_only = blueprint(&db, "ostwind_squad_mp").unwrap();
    assert_eq!(mg_only.secondary_weapons.len(), 1);
    let stem = mg_only.secondary_weapons[0].weapon_stem.clone();
    let rgd = live_rgd(&vfs, "attrib/weapon/", &stem);
    let f = |p: &[&str]| {
        let path: Vec<&str> = std::iter::once("weapon_bag")
            .chain(p.iter().copied())
            .collect();
        rgd.root
            .get_path(&path)
            .and_then(poz2_rgd::RgdValue::as_f32)
            .unwrap_or_else(|| panic!("{stem} {p:?}"))
    };
    let mid = |t: &[&str]| (f(&[t, &["min"]].concat()) + f(&[t, &["max"]].concat())) * 0.5;
    // 20 m against the gun's bands: linear between the mid and far (or near and mid) points.
    let band = |t: &[&str]| {
        let at = |b: &str| f(&[t, &[b]].concat());
        let max = f(&["range", "max"]);
        let d = |b: &str, default: f32| {
            Some(f(&["range", "distance", b]))
                .filter(|v| *v >= 0.0)
                .unwrap_or(default)
        };
        let (n, r) = (d("near", 0.0), d("far", max));
        // An unset middle (-1) lies halfway between near and far: 22.5 m for this gun.
        let m = d("mid", (n + r) * 0.5);
        if 20.0 <= m {
            at("near") + (at("mid") - at("near")) * ((20.0 - n) / (m - n)).clamp(0.0, 1.0)
        } else {
            at("mid") + (at("far") - at("mid")) * ((20.0 - m) / (r - m)).clamp(0.0, 1.0)
        }
    };
    let burst = mid(&["burst", "duration"]) * band(&["burst", "duration_multiplier"]);
    let rounds =
        burst * mid(&["burst", "rate_of_fire"]) * band(&["burst", "rate_of_fire_multiplier"]);
    let lead = mid(&["aim", "fire_aim_time"]) * band(&["aim", "aim_time_multiplier"])
        + f(&["fire", "wind_up"])
        + f(&["fire", "wind_down"]);
    let cooldown = mid(&["cooldown", "duration"]) * band(&["cooldown", "duration_multiplier"]);
    let reload = mid(&["reload", "duration"]) * band(&["reload", "duration_multiplier"]);
    let bursts = mid(&["reload", "frequency"]) + 1.0;
    let clip_secs = bursts * (lead + burst) + (bursts - 1.0) * cooldown + reload;
    let vbp = blueprint(&db, "conscript_squad_mp").unwrap();
    let want =
        f(&["damage", "max"]) * band(&["accuracy"]) * vbp.target_size * rounds * bursts / clip_secs;

    mg_only.weapon.damage = 0.0;
    mg_only.weapon.aoe_radius = 0.0;
    // Whole clips only: a run cut mid-clip counts bursts whose cooldown or reload it skips.
    let ticks = (clip_secs * 6.0 * SIM_TICK_HZ as f32).round() as u32;
    let mut sum = 0.0;
    for seed in 0..8 {
        let mut w = world_with(Faction::Wehrmacht, Faction::Soviet, db.clone(), 300 + seed);
        w.squads.clear();
        let g = w.spawn_blueprint(0, mg_only.clone()).unwrap();
        put(&mut w, g, LANE_X, 0.0);
        let v = spawn_stem(&mut w, 1, "conscript_squad_mp", LANE_X, 20.0);
        for _ in 0..ticks {
            let sq = w.squads.get_mut(&v).unwrap();
            sq.hold_fire = true;
            sq.suppression = 0.0;
            (sq.x, sq.z) = (LANE_X, 20.0);
            sq.model_hps.iter_mut().for_each(|h| *h = 1.0e5);
            let before = sq.total_hp();
            w.step();
            sum += before - w.squads[&v].total_hp();
        }
    }
    let got = sum / (8.0 * ticks as f32 * SIM_DT);
    eprintln!("{stem}: sim {got:.2} damage/s, live file {want:.2}");
    assert!(
        (got / want - 1.0).abs() < 0.1,
        "{stem}: sim {got:.2} damage/s, live {want:.2}"
    );
}

/// BUG-279: a tank's hull and coaxial machine guns feel the target's state. Live
/// `ostwind_mg34_hull_mp`-class guns author x0.5 on a suppressed and x0.25 on a pinned
/// squad, and a retreating squad takes x0.4; the old engine shot all of them as if standing.
#[test]
fn hull_machine_guns_respect_pinned_and_retreating_squads() {
    let Some(db) = live_db() else { return };
    let mut mg_only = blueprint(&db, "ostwind_squad_mp").unwrap();
    assert!(
        !mg_only.secondary_weapons.is_empty(),
        "the Ostwind has a hull MG"
    );
    for sw in &mg_only.secondary_weapons {
        assert_eq!(
            (
                sw.weapon.target_suppressed_acc_mult,
                sw.weapon.target_pinned_acc_mult
            ),
            (0.5, 0.25),
            "{}",
            sw.weapon_stem
        );
    }
    mg_only.weapon.damage = 0.0;
    mg_only.weapon.aoe_radius = 0.0;
    let damage = |pin: f32, retreat: bool| {
        let mut sum = 0.0;
        for seed in 0..40 {
            let mut w = world_with(Faction::Wehrmacht, Faction::Soviet, db.clone(), 900 + seed);
            w.squads.clear();
            let g = w.spawn_blueprint(0, mg_only.clone()).unwrap();
            put(&mut w, g, LANE_X, 0.0);
            let v = spawn_stem(&mut w, 1, "conscript_squad_mp", LANE_X, 20.0);
            let hp0 = w.squads[&v].total_hp();
            for _ in 0..(6 * SIM_TICK_HZ) {
                let Some(sq) = w.squads.get_mut(&v) else {
                    break;
                };
                sq.hold_fire = true;
                sq.suppression = pin;
                sq.retreating = retreat;
                // He is judged by his state alone: same spot, same range.
                (sq.x, sq.z, sq.cur_speed) = (LANE_X, 20.0, 0.0);
                w.step();
            }
            sum += hp0 - w.squads.get(&v).map_or(0.0, Squad::total_hp);
        }
        sum / 40.0
    };
    let (standing, pinned, retreating) =
        (damage(0.0, false), damage(1.0, false), damage(0.0, true));
    eprintln!(
        "hull MG, 6 s at 20 m: standing {standing:.1}, pinned {pinned:.1}, retreating {retreating:.1}"
    );
    assert!(standing > 20.0);
    assert!(
        pinned < standing * 0.5,
        "pinned {pinned} vs standing {standing}"
    );
    assert!(
        retreating < standing * 0.65,
        "retreating {retreating} vs standing {standing}"
    );
}

/// BUG-279: a shell that strikes a man deals its own damage once. He used to take the hit
/// and the full splash of the same shell, and its `damage_max_members_per_squad` did not
/// count him.
#[test]
fn a_struck_soldier_takes_a_shell_once() {
    let Some(db) = live_db() else { return };
    let mut w = world_with(Faction::Wehrmacht, Faction::Soviet, db.clone(), 3);
    let v = spawn_stem(&mut w, 1, "conscript_squad_mp", 0.0, 0.0);
    let gun = blueprint(&db, "ostwind_squad_mp").unwrap().weapon;
    let (x, z) = model_world_pos(&w.squads[&v], 2);
    let before = w.squads[&v].model_hps.clone();
    let source = DamageSource::labeled(0, "3.7 cm Flak 43", SquadRole::LightTank, false);
    w.apply_aoe_blast_hit(
        x,
        z,
        gun.aoe_radius,
        gun.damage,
        0.0,
        Some(&source),
        0.0,
        gun.aoe,
        Some((v, gun.damage)),
    );
    let after = &w.squads[&v].model_hps;
    let lost: Vec<f32> = before.iter().zip(after).map(|(a, b)| a - b).collect();
    assert!((lost[2] - 40.0).abs() < 1e-3, "the struck man: {lost:?}");
    assert!(
        lost.iter().filter(|l| **l > 0.0).count() <= 2,
        "two men at most: {lost:?}"
    );
    assert!(
        lost.iter()
            .enumerate()
            .all(|(i, l)| i == 2 || *l <= 32.0 + 1e-3),
        "{lost:?}"
    );
}

/// BUG-279: the guns of the Bofors, the OKW headquarters and the OKW flak emplacement are
/// their live weapon files. They used flat made-up numbers (the Bofors 16 a round at 50 m
/// that never missed).
#[test]
fn live_building_flak_guns_match() {
    let Some(vfs) = live_vfs() else { return };
    for (gun, stem) in [
        (
            crate::combat::structure_guns::bofors_gun(),
            "bofor_emplacement_40mm_autocannon",
        ),
        (
            crate::combat::structure_guns::okw_hq_flak_gun(),
            "base_building_flak_20mm_flak38",
        ),
        (crate::combat::structure_guns::flak_emplacement_gun(), "flak_emplacement_20mm"),
    ] {
        let rgd = live_rgd(&vfs, "attrib/weapon/", stem);
        let f = |p: &[&str]| {
            let path: Vec<&str> = std::iter::once("weapon_bag")
                .chain(p.iter().copied())
                .collect();
            rgd.root
                .get_path(&path)
                .and_then(poz2_rgd::RgdValue::as_f32)
                .unwrap_or_else(|| panic!("{stem} {p:?}"))
        };
        let same = |what: &str, sim: f32, p: &[&str]| {
            assert!(
                (sim - f(p)).abs() < 1e-3,
                "{stem} {what}: sim {sim}, live {}",
                f(p)
            )
        };
        same("damage", gun.damage, &["damage", "max"]);
        same("range", gun.range_far, &["range", "max"]);
        same("near accuracy", gun.acc_near, &["accuracy", "near"]);
        same("mid accuracy", gun.acc_mid, &["accuracy", "mid"]);
        same("far accuracy", gun.acc_far, &["accuracy", "far"]);
        same("near penetration", gun.pen_near, &["penetration", "near"]);
        same("far penetration", gun.pen_far, &["penetration", "far"]);
        same(
            "blast radius",
            gun.aoe_radius,
            &["area_effect", "area_info", "radius"],
        );
        // Every one of them authors a x100 suppression row against infantry.
        assert!(
            (gun.suppression_per_shot - f(&["suppression", "amount"]) * 100.0).abs() < 1e-4,
            "{stem} suppression"
        );
        same(
            "radius beside the target",
            gun.nearby_suppression_radius,
            &["suppression", "nearby_suppression_radius"],
        );
        same(
            "share beside the target",
            gun.nearby_suppression_mult,
            &["suppression", "nearby_suppression_multiplier"],
        );
        same(
            "scatter angle",
            gun.scatter_angle_deg,
            &["scatter", "angle_scatter"],
        );
        same(
            "scatter depth",
            gun.scatter_distance_max,
            &["scatter", "distance_scatter_max"],
        );
        same(
            "heavy cover accuracy",
            gun.cover_table.heavy.accuracy_multiplier,
            &["cover_table", "tp_heavy", "accuracy_multiplier"],
        );
        same(
            "heavy cover damage",
            gun.cover_table.heavy.damage_multiplier,
            &["cover_table", "tp_heavy", "damage_multiplier"],
        );
        same(
            "garrison accuracy",
            gun.cover_table.garrison.accuracy_multiplier,
            &["cover_table", "tp_garrison_cover", "accuracy_multiplier"],
        );
        same(
            "garrison damage",
            gun.cover_table.garrison.damage_multiplier,
            &["cover_table", "tp_garrison_cover", "damage_multiplier"],
        );
        same(
            "pinned accuracy",
            gun.target_pinned_acc_mult,
            &[
                "suppression",
                "target_pinned_multipliers",
                "accuracy_multiplier",
            ],
        );
    }
}

/// BUG-284: the M5 half-track's Quad .50 is the live gun (12 damage, 45 m, 0.00009
/// suppression a round through its x100 infantry row), not made-up numbers.
#[test]
fn quad_fifty_is_the_live_gun() {
    let q = stats::quad_fifty_weapon();
    assert_eq!((q.damage, q.range_far, q.reload_secs), (12.0, 45.0, 4.0));
    assert_eq!((q.acc_near, q.acc_mid, q.acc_far), (0.34, 0.28, 0.125));
    assert!(
        (q.suppression_per_shot - 0.009).abs() < 1e-5,
        "{}",
        q.suppression_per_shot
    );
    let Some(db) = live_db() else { return };
    let mut bp = blueprint(&db, "m5_halftrack_squad_mp").unwrap();
    bp.weapon = q;
    let mut w = world_with(Faction::Soviet, Faction::Wehrmacht, db, 11);
    w.squads.clear();
    let g = w.spawn_blueprint(0, bp).unwrap();
    put(&mut w, g, LANE_X, 0.0);
    let v = spawn_stem(&mut w, 1, "grenadier_squad_mp", LANE_X, 20.0);
    w.squads.get_mut(&v).unwrap().hold_fire = true;
    let hp0 = w.squads[&v].total_hp();
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(
        w.squads.get(&v).map_or(0.0, Squad::total_hp) < hp0 * 0.8,
        "the quad hurts"
    );
}

/// BUG-280: the Sd.Kfz. 222 takes the field with its 2 cm KwK 38 and a coaxial MG34. Live
/// `armored_car_sdkfz_222_mp` applies `sdkfz_222_20mm_gun_mp` to itself on spawn; the sim
/// read only the pintle MG34 its hardpoint lists and the car never had a cannon.
#[test]
fn the_222_fields_its_20mm_autocannon() {
    let Some(db) = live_db() else { return };
    let bp = blueprint(&db, "scoutcar_sdkfz222_mp").unwrap();
    let gun = &bp.weapon;
    assert_eq!(gun.weapon_stem, "sdkfz_222_kwk38_20mm__mp");
    assert_eq!(
        (gun.damage, gun.range_far, gun.pen_near),
        (20.0, 40.0, 40.0)
    );
    assert!(gun.is_cannon && (gun.aoe_radius - 1.0).abs() < 1e-4);
    let coax: Vec<&str> = bp
        .secondary_weapons
        .iter()
        .map(|s| s.weapon_stem.as_str())
        .collect();
    assert_eq!(coax, ["scout_car_mg34_coaxial_generic_mp"]);
    let turret = coh2_state("upgrade_sdkfz_222_20mm", "true");
    assert!(
        bp.retail_visuals.spawn_states.contains(&turret),
        "{:?}",
        bp.retail_visuals.spawn_states
    );
    // The Overwatch Doctrine's Sd.Kfz. 221 shares the hull and stays an MG car.
    let car = blueprint(&db, "scout_car_sdkfz221_mp").unwrap();
    assert!(
        !car.weapon.weapon_stem.contains("20mm"),
        "{}",
        car.weapon.weapon_stem
    );
    assert!(!car.retail_visuals.spawn_states.contains(&turret));
}

/// BUG-280: the OKW Flammpanzerwagen burns. Live `halftrack_sdkfz_251_mp_2` swaps its two
/// MG42s for two flamethrowers on spawn; the sim called in a plain MG half-track.
#[test]
fn the_okw_flame_halftrack_fields_its_flamethrowers() {
    let Some(db) = live_db() else { return };
    let bp = blueprint(&db, "sdkfz_251_halftrack_squad_mp_2").unwrap();
    assert_eq!(bp.weapon.weapon_stem, "halftrack_flammenwerfer_right_mp");
    let others: Vec<&str> = bp
        .secondary_weapons
        .iter()
        .filter(|s| s.is_stock())
        .map(|s| s.weapon_stem.as_str())
        .collect();
    assert_eq!(others, ["halftrack_flammenwerfer_mp"], "no MG42 left");
    let on = coh2_state("flammpanzerwagen_upgrade", "true");
    assert!(
        bp.retail_visuals.spawn_states.contains(&on),
        "{:?}",
        bp.retail_visuals.spawn_states
    );

    let mut w = world_with(Faction::Okw, Faction::Soviet, db, 7);
    w.squads.clear();
    let car = w.spawn_blueprint(0, bp).unwrap();
    put(&mut w, car, 0.0, 0.0);
    let men = spawn_stem(&mut w, 1, "conscript_squad_mp", 0.0, 15.0);
    w.squads.get_mut(&men).unwrap().hold_fire = true;
    let hp0 = w.squads[&men].total_hp();
    assert!(
        squad_fires_flame(&w.squads[&car]),
        "{}",
        w.squads[&car].weapon.name
    );
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
    }
    let hp1 = w.squads.get(&men).map_or(0.0, Squad::total_hp);
    assert!(hp1 < hp0 * 0.8, "10 s of flame at 15 m: {hp0} -> {hp1}");
}

fn coh2_state(machine: &str, state: &str) -> crate::squads::squad_visual_states::AnimatorState {
    crate::squads::squad_visual_states::AnimatorState {
        machine: machine.into(),
        state: state.into(),
    }
}

// ---- BUG-275: base buildings stay in the base sector -----------------------------------

/// Four sectors west to east: player 0's base, its forward ground, the enemy's, his base.
fn split_world(f0: Faction) -> SimWorld {
    let foe = if matches!(f0, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    };
    let mut w = world_with(f0, foe, ArmyStatsDb::defaults(), 6969);
    let left = w.players[0].hq_x < w.players[1].hq_x;
    std::sync::Arc::make_mut(&mut w.map).territory = Some(poz2_map::TerritoryGrid {
        width: 4,
        height: 1,
        sectors: if left {
            vec![1, 3, 4, 2]
        } else {
            vec![2, 4, 3, 1]
        },
    });
    for (pid, sector) in [(0usize, 3u8), (1, 4)] {
        let mut point = w.points[0].clone();
        (point.id, point.kind, point.sector_id) =
            (100 + u32::from(sector), PointKind::Strategic, sector);
        point.owner_team = Some(w.players[pid].team);
        w.points.push(point);
    }
    w
}

/// The middle of player 0's forward sector.
fn forward_x(w: &SimWorld) -> f32 {
    w.playable_width * 0.125 * w.players[0].hq_x.signum()
}

/// Run `secs` of the match.
fn run(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

#[test]
fn base_buildings_are_refused_outside_the_base_sector() {
    for faction in [Faction::Soviet, Faction::Wehrmacht] {
        let mut w = split_world(faction);
        let kind = BuildingKind::Barracks;
        let (fx, fz) = (forward_x(&w), 20.0);
        assert!(
            w.can_place_building(fx, fz, kind),
            "only the territory rule stands in the way"
        );
        let purse = w.players[0].resources.manpower;
        for x in [fx, -fx] {
            assert_eq!(
                w.base_building_territory_block(0, x, fz),
                Some(TerritoryBlock::NotInBase)
            );
            assert!(!w.base_building_placement_ok(0, kind, x, fz));
            w.tickers.clear();
            w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z: fz }]);
            assert!(
                !w.buildings.iter().any(|b| b.owner == 0 && b.kind == kind),
                "{faction:?} at {x}"
            );
            assert!(
                w.tickers
                    .iter()
                    .any(|t| t.text == "Must be built inside base territory")
            );
        }
        assert_eq!(
            w.players[0].resources.manpower, purse,
            "a refused building costs nothing"
        );
        let (x, z) = base::base_territory::base_site(&w, 0, kind);
        w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z }]);
        assert!(
            w.buildings.iter().any(|b| b.owner == 0 && b.kind == kind),
            "{faction:?} in the base"
        );
    }
}

#[test]
fn okw_headquarters_trucks_still_set_up_in_forward_friendly_ground() {
    let w = split_world(Faction::Okw);
    let kind = BuildingKind::Barracks;
    let fx = forward_x(&w);
    assert!(
        w.base_building_placement_ok(0, kind, fx, 20.0),
        "forward, friendly and connected"
    );
    assert_eq!(
        w.base_building_territory_block(0, -fx, 20.0),
        Some(TerritoryBlock::NotFriendly)
    );
}

/// The rule of every production building, read from the live archive.
#[test]
fn live_base_buildings_author_the_territory_rules() {
    let Some(vfs) = live_vfs() else { return };
    const BUILDINGS: [(Faction, &[&str]); 4] = [
        (
            Faction::Soviet,
            &[
                "barracks_mp",
                "weapon_support_center_mp",
                "motorpool_mp",
                "tank_depot_mp",
            ],
        ),
        (
            Faction::Wehrmacht,
            &[
                "hintere_panzerwerk_mp",
                "dolch_aktionen_mp",
                "bereich_festung_mp",
                "schweres_kriegswerk_mp",
            ],
        ),
        (
            Faction::UsForces,
            &[
                "rifle_command_mp",
                "company_weapons_pool_mp",
                "armored_rifle_command_mp",
                "armor_command_mp",
            ],
        ),
        (
            Faction::Okw,
            &[
                "infantry_support_mp",
                "light_armor_support_mp",
                "heavy_armor_support_mp",
            ],
        ),
    ];
    for (faction, stems) in BUILDINGS {
        for stem in stems {
            let rgd = live_rgd(&vfs, "attrib/ebps/", stem);
            let in_base = rgd
                .root
                .get_path(&["construction_ext", "must_be_in_command_territory"])
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| panic!("{stem} authors the rule"));
            assert_eq!(
                in_base,
                base::base_territory::base_building_rule(faction) == base::base_territory::TerritoryRule::OwnBase,
                "{stem}"
            );
        }
    }
}

// ---- BUG-276: Grenadiers build bunkers ----------------------------------------------------

#[test]
fn grenadiers_build_a_working_bunker_at_the_live_price() {
    let mut w = world_with(
        Faction::Wehrmacht,
        Faction::Soviet,
        live_db().unwrap_or_else(ArmyStatsDb::defaults),
        276,
    );
    w.squads.clear();
    let gren = spawn_stem(&mut w, 0, "grenadier_squad_mp", 0.0, -3.0);
    let menu = w.squad_retail_constructions(gren);
    let row = menu
        .iter()
        .find(|v| v.spec.ebp == "bunker_mp")
        .expect("the Grenadiers' [B] menu lists the Bunker");
    assert!(row.unlocked);
    assert_eq!(
        (row.cost_mp, row.cost_mun, row.cost_fuel),
        (150.0, 0.0, 0.0)
    );
    assert_eq!(row.spec.build_secs, 60.0, "one builder's seconds");
    let mp = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: gren,
            ebp: "bunker_mp".into(),
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(mp - w.players[0].resources.manpower, 150.0);
    let d = w.field_defenses.last().expect("placed");
    assert_eq!((d.kind, d.max_hp), (FieldDefenseKind::Bunker, 480.0));
    let id = d.id;
    // Four men: 60 builder-seconds / 3.85.
    run(&mut w, 14.0);
    assert!(
        w.field_defenses
            .iter()
            .any(|d| d.id == id && d.build_progress < 0.999),
        "not yet at 14 s"
    );
    run(&mut w, 4.0);
    assert!(
        w.field_defenses
            .iter()
            .any(|d| d.id == id && d.build_progress >= 0.999),
        "done by 18 s"
    );
    // It is the same bunker the Pioneers raise: all three upgrades, and the MG fires.
    assert_eq!(
        w.bunker_upgrades_offered(id),
        [
            BunkerUpgrade::Mg,
            BunkerUpgrade::Medic,
            BunkerUpgrade::Command
        ]
    );
    w.apply_commands(
        0,
        &[SimCommand::UpgradeBunker {
            defense_id: id,
            upgrade: BunkerUpgrade::Mg,
        }],
    );
    run(&mut w, base::bunker_upgrades::BUNKER_UPGRADE_SECS + 0.5);
    put(&mut w, gren, 0.0, -60.0);
    let cons = spawn_stem(&mut w, 1, "conscript_squad_mp", 0.0, 20.0);
    w.squads.get_mut(&cons).unwrap().hold_fire = true;
    let hp = w.squads[&cons].total_hp();
    run(&mut w, 8.0);
    assert!(
        w.squads.get(&cons).is_none_or(|s| s.total_hp() < hp),
        "the Grenadiers' bunker fights"
    );
}

#[test]
fn a_field_defense_order_gives_grenadiers_the_same_bunker() {
    let mut w = world_with(
        Faction::Wehrmacht,
        Faction::Soviet,
        ArmyStatsDb::defaults(),
        277,
    );
    w.squads.clear();
    let gren = spawn_stem(&mut w, 0, "grenadier_squad_mp", 0.0, -3.0);
    let kind = FieldDefenseKind::Bunker;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: gren,
            kind,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
        }],
    );
    let d = w.field_defenses.last().expect("placed");
    assert_eq!(d.kind, kind);
    assert_eq!(
        w.retail_construction(d.id).map(|p| p.ebp.as_str()),
        Some("bunker_mp")
    );
}

/// BUG-283: Grenadiers lay no sandbags of their own: the live item waits for a fortification
/// commander. Conscripts always may.
#[test]
fn grenadiers_lay_sandbags_only_with_a_fortification_commander() {
    let mut w = world_with(
        Faction::Wehrmacht,
        Faction::Soviet,
        ArmyStatsDb::defaults(),
        283,
    );
    w.squads.clear();
    let kind = FieldDefenseKind::Sandbags;
    let gren = spawn_stem(&mut w, 0, "grenadier_squad_mp", 0.0, -3.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: gren,
            kind,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
        }],
    );
    assert!(
        w.field_defenses.is_empty(),
        "Grenadiers without the commander"
    );
    let cons = spawn_stem(&mut w, 1, "conscript_squad_mp", 40.0, -3.0);
    w.apply_commands(
        1,
        &[SimCommand::BuildFieldDefense {
            squad_id: cons,
            kind,
            x: 40.0,
            z: 0.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), 1, "Conscripts");
}

/// BUG-282: bunkers and emplacements cost their live price, with or without an install.
#[test]
fn emplacements_cost_their_live_price() {
    for db in std::iter::once(ArmyStatsDb::defaults()).chain(live_db()) {
        for (faction, kind, cost) in [
            (
                Faction::Wehrmacht,
                FieldDefenseKind::Bunker,
                (150.0, 0.0, 0.0),
            ),
            (
                Faction::UsForces,
                FieldDefenseKind::Bunker,
                (125.0, 0.0, 0.0),
            ),
            (
                Faction::British,
                FieldDefenseKind::MortarPit,
                (250.0, 0.0, 0.0),
            ),
            (
                Faction::British,
                FieldDefenseKind::SeventeenPounder,
                (400.0, 0.0, 75.0),
            ),
            (
                Faction::British,
                FieldDefenseKind::Bofors,
                (280.0, 0.0, 30.0),
            ),
        ] {
            let w = world_with(faction, faction, db.clone(), 282);
            assert_eq!(
                w.field_defense_terms(0, kind).0,
                cost,
                "{faction:?} {kind:?}"
            );
        }
    }
}

/// BUG-285: engineers whose repair route crosses a barrage walk out of it once, are led
/// back in, walk out again and then wait for it to end, instead of running in and out.
#[test]
fn a_squad_led_back_into_a_barrage_waits_outside_until_it_ends() {
    let mut w = world_with(
        Faction::British,
        Faction::Wehrmacht,
        ArmyStatsDb::defaults(),
        285,
    );
    w.squads.clear();
    let eng = spawn_stem(&mut w, 0, "sapper_squad_mp", 5.0, 0.0);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let mut obs = w.observe(0);
    let strike = crate::ai_observed_dangers::ArtilleryZone {
        x: 0.0,
        z: 0.0,
        radius: 10.0,
        secs_left: 12.0,
                    unmarked: None,
    };
    obs.m66.artillery = vec![strike];
    let at = |obs: &mut PlayerObservation, x: f32| {
        let s = obs.own_squads.iter_mut().find(|s| s.id == eng).unwrap();
        (s.x, s.z) = (x, 0.0);
    };
    let repair = SimCommand::RepairVehicle {
        squad_id: eng,
        target_squad_id: tank,
    };
    let mut st = crate::ai_danger_avoidance::AiM66::default();
    let mut think = |obs: &mut PlayerObservation| {
        obs.tick += 8;
        let mut cmds = vec![repair.clone()];
        crate::ai_danger_avoidance::orders(&mut st, obs, &mut cmds, |_| false);
        cmds.retain(|c| c.squad_id() == Some(eng));
        cmds
    };
    let exit = |cmds: &[SimCommand]| match cmds {
        [SimCommand::Move { x, .. }] => *x,
        other => panic!("walks out: {other:?}"),
    };
    // Caught once: it walks out, and its repair order stands again.
    let x = exit(&think(&mut obs));
    assert!(x > 13.0, "out of the strike: {x}");
    at(&mut obs, x);
    assert_eq!(think(&mut obs), std::slice::from_ref(&repair));
    // The route led it back in: out again, and now it stays out while the strike lasts.
    at(&mut obs, 12.0);
    let x = exit(&think(&mut obs));
    at(&mut obs, x);
    for _ in 0..5 {
        assert!(think(&mut obs).is_empty(), "it waits at its exit");
    }
    // Over: back to the repair.
    obs.m66.artillery.clear();
    obs.tick += 12 * u64::from(SIM_TICK_HZ);
    assert_eq!(think(&mut obs), std::slice::from_ref(&repair));
}

// ---- BUG-277: MG42, Medic Station, Command Post -------------------------------------------

/// A finished Wehrmacht bunker at the map centre facing +z, upgraded to `up` through the
/// command and its 20 s.
fn upgraded_bunker(up: BunkerUpgrade) -> (SimWorld, u32) {
    let mut w = world_with(
        Faction::Wehrmacht,
        Faction::Soviet,
        ArmyStatsDb::defaults(),
        2770,
    );
    w.squads.clear();
    let id = finished_defense(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0, 0.0);
    if up != BunkerUpgrade::None {
        w.apply_commands(
            0,
            &[SimCommand::UpgradeBunker {
                defense_id: id,
                upgrade: up,
            }],
        );
        run(&mut w, base::bunker_upgrades::BUNKER_UPGRADE_SECS + 0.25);
        let st = w.bunker_upgrade_status(id);
        assert!(st.done && st.upgrade == up, "{up:?}");
    }
    (w, id)
}

/// Seconds-long test of both jobs: does the bunker heal, does it reinforce, at `dist` m?
fn heals_and_reinforces(up: BunkerUpgrade, dist: f32) -> (bool, bool) {
    let (mut w, _) = upgraded_bunker(up);
    let sq = spawn_stem(&mut w, 0, "grenadier_squad_mp", dist, 0.0);
    {
        let s = w.squads.get_mut(&sq).unwrap();
        for hp in &mut s.model_hps {
            *hp *= 0.4;
        }
    }
    let hp = w.squads[&sq].total_hp();
    run(&mut w, 12.0);
    let healed = w.squads[&sq].total_hp() > hp + 1.0;
    let s = w.squads.get_mut(&sq).unwrap();
    kill_model_at(s, 0);
    s.models = s.model_hps.len() as u32;
    let men = s.models;
    w.apply_commands(0, &[SimCommand::Reinforce { squad_id: sq }]);
    run(&mut w, 30.0);
    (healed, w.squads[&sq].models > men)
}

#[test]
fn medic_station_heals_and_does_not_reinforce() {
    assert_eq!(
        heals_and_reinforces(BunkerUpgrade::Medic, 12.0),
        (true, false)
    );
}

#[test]
fn command_post_reinforces_and_does_not_heal() {
    assert_eq!(
        heals_and_reinforces(BunkerUpgrade::Command, 12.0),
        (false, true)
    );
    let (w, _) = upgraded_bunker(BunkerUpgrade::Command);
    assert!(w.can_reinforce_at(0, 24.5, 0.0), "25 m");
    assert!(!w.can_reinforce_at(0, 25.5, 0.0));
    assert!(!w.can_reinforce_at(1, 5.0, 0.0), "not for the enemy");
}

#[test]
fn plain_and_mg_bunkers_neither_heal_nor_reinforce() {
    for up in [BunkerUpgrade::None, BunkerUpgrade::Mg] {
        assert_eq!(heals_and_reinforces(up, 12.0), (false, false), "{up:?}");
    }
}

fn upgrade_order(id: u32, up: BunkerUpgrade) -> [SimCommand; 1] {
    [SimCommand::UpgradeBunker {
        defense_id: id,
        upgrade: up,
    }]
}

const BUNKER_UPGRADES: [BunkerUpgrade; 3] = [
    BunkerUpgrade::Mg,
    BunkerUpgrade::Medic,
    BunkerUpgrade::Command,
];

#[test]
fn bunker_upgrades_cost_60_munitions_and_take_20_seconds() {
    for first in BUNKER_UPGRADES {
        let (mut w, id) = upgraded_bunker(BunkerUpgrade::None);
        let mun = w.players[0].resources.munitions;
        w.apply_commands(1, &upgrade_order(id, first));
        assert_eq!(
            w.bunker_upgrade_state(id, first).upgrade,
            BunkerUpgrade::None,
            "not the enemy's"
        );
        w.apply_commands(0, &upgrade_order(id, first));
        assert_eq!(mun - w.players[0].resources.munitions, 60.0);
        run(&mut w, 19.0);
        let st = w.bunker_upgrade_state(id, first);
        assert!(!st.done && st.upgrade == first && st.progress > 0.93, "{st:?}");
        run(&mut w, 1.25);
        let st = w.bunker_upgrade_state(id, first);
        assert!(st.done && st.upgrade == first, "{st:?}");
    }
}

/// Issue #96: the machine gun rules out the other two and either of them rules it out, from
/// the moment one is paid for. A refused order costs nothing.
#[test]
fn issue96_the_mg42_excludes_the_medic_and_command_posts_and_they_exclude_it() {
    use BunkerUpgrade::{Command, Medic, Mg};
    for first in BUNKER_UPGRADES {
        let (mut w, id) = upgraded_bunker(BunkerUpgrade::None);
        w.apply_commands(0, &upgrade_order(id, first));
        for phase in ["under way", "fitted"] {
            for other in BUNKER_UPGRADES {
                let goes = other != first && other != Mg && first != Mg;
                assert_eq!(
                    w.bunker_upgrade_available(0, id, other),
                    goes,
                    "{first:?} {phase}, then {other:?}"
                );
                if !goes {
                    let (mun, hash) = (w.players[0].resources.munitions, w.state_hash());
                    w.apply_commands(0, &upgrade_order(id, other));
                    assert_eq!(w.players[0].resources.munitions, mun);
                    assert_eq!(w.state_hash(), hash, "{first:?} {phase}, then {other:?}");
                }
                // The card names what stands in the way.
                if other != first && !goes {
                    assert_eq!(w.bunker_upgrade_state(id, other).upgrade, first);
                }
            }
            run(&mut w, base::bunker_upgrades::BUNKER_UPGRADE_SECS + 0.25);
        }
    }
    // Waiting its turn counts too.
    let (mut w, id) = upgraded_bunker(BunkerUpgrade::None);
    for up in [Medic, Command] {
        w.apply_commands(0, &upgrade_order(id, up));
    }
    let mun = w.players[0].resources.munitions;
    for up in BUNKER_UPGRADES {
        w.apply_commands(0, &upgrade_order(id, up));
    }
    assert_eq!(w.players[0].resources.munitions, mun);
}

/// Issue #96: a Medic Station and a Command Post share one bunker, in either order, and both
/// work.
#[test]
fn issue96_medic_station_and_command_post_share_a_bunker() {
    use BunkerUpgrade::{Command, Medic, MedicCommand};
    for (first, second) in [(Medic, Command), (Command, Medic)] {
        let (mut w, id) = upgraded_bunker(first);
        let sight = |w: &SimWorld| {
            base::bunker_upgrades::defense_vision_m(
                w.field_defenses.iter().find(|d| d.id == id).unwrap(),
            )
        };
        let one = sight(&w);
        let mun = w.players[0].resources.munitions;
        w.apply_commands(0, &upgrade_order(id, second));
        assert_eq!(mun - w.players[0].resources.munitions, 60.0);
        // The first keeps working while the second is put in.
        assert!(w.bunker_upgrade_state(id, first).done);
        run(&mut w, 20.25);
        let d = w.field_defenses.iter().find(|d| d.id == id).unwrap();
        assert_eq!(d.bunker_upgrade, MedicCommand);
        for up in [first, second] {
            assert!(w.bunker_upgrade_state(id, up).done, "{up:?}");
        }
        assert_eq!(sight(&w), one, "the sight bonus counts once");
        assert!(w.can_reinforce_at(0, 24.5, 0.0) && !w.can_reinforce_at(0, 25.5, 0.0));
        assert_eq!(
            w.attendants_of(AttendantSource::FieldDefense(id)).count(),
            3,
            "its medics"
        );
        let sq = spawn_stem(&mut w, 0, "grenadier_squad_mp", 12.0, 0.0);
        let s = w.squads.get_mut(&sq).unwrap();
        s.model_hps.iter_mut().for_each(|hp| *hp *= 0.4);
        kill_model_at(s, 0);
        s.models = s.model_hps.len() as u32;
        let (men, hp) = (s.models, s.total_hp() / s.models as f32);
        run(&mut w, 12.0);
        let s = &w.squads[&sq];
        assert!(s.total_hp() / s.models as f32 > hp + 1.0, "heals");
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: sq }]);
        run(&mut w, 30.0);
        assert!(w.squads[&sq].models > men, "reinforces");
    }
}

/// Issue #96: ordered together, the second waits for the first; a lost bunker loses both.
#[test]
fn issue96_the_second_bunker_upgrade_waits_for_the_first() {
    use BunkerUpgrade::{Command, Medic, MedicCommand};
    let (mut w, id) = upgraded_bunker(BunkerUpgrade::None);
    let mun = w.players[0].resources.munitions;
    for up in [Medic, Command] {
        w.apply_commands(0, &upgrade_order(id, up));
    }
    assert_eq!(mun - w.players[0].resources.munitions, 120.0);
    let mut lost = w.clone();
    run(&mut w, 20.25);
    assert!(w.bunker_upgrade_state(id, Medic).done);
    let st = w.bunker_upgrade_state(id, Command);
    assert!(!st.done && st.upgrade == Command && st.progress < 0.1, "{st:?}");
    run(&mut w, 20.25);
    let fitted = |w: &SimWorld| w.field_defenses.iter().find(|d| d.id == id).unwrap().bunker_upgrade;
    assert_eq!(fitted(&w), MedicCommand);

    lost.field_defenses.iter_mut().find(|d| d.id == id).unwrap().destroyed = true;
    run(&mut lost, 1.0);
    assert!(lost.m69.bunker_research.is_empty() && lost.m69.bunker_queue.is_empty());
}

/// Issue #96: a Command Post keeps reinforcing when its ground is cut off from the base, or
/// lost outright. Retail asks for supplied ground when the upgrade is bought, never after.
#[test]
fn issue96_a_cut_off_command_post_still_reinforces() {
    let mut w = split_world(Faction::Wehrmacht);
    w.squads.clear();
    w.sector_adj = BTreeMap::from([(1, vec![3]), (3, vec![1, 4]), (4, vec![3, 2]), (2, vec![4])]);
    let hold = |w: &mut SimWorld, sector: u8, team: TeamId| {
        let p = w.points.iter_mut().rev().find(|p| p.sector_id == sector).unwrap();
        p.owner_team = Some(team);
        w.recompute_supply();
    };
    hold(&mut w, 3, 0);
    hold(&mut w, 4, 0);
    let x = -forward_x(&w);
    let id = finished_defense(&mut w, 0, FieldDefenseKind::Bunker, x, 20.0, 0.0);
    w.apply_commands(0, &upgrade_order(id, BunkerUpgrade::Command));
    run(&mut w, 20.25);
    assert!(w.bunker_upgrade_state(id, BunkerUpgrade::Command).done);
    let sq = spawn_stem(&mut w, 0, "grenadier_squad_mp", x + 8.0, 20.0);
    for lost in [3u8, 4] {
        hold(&mut w, lost, 1);
        assert!(!w.is_sector_supplied(0, 4), "cut off");
        assert!(!w.bunker_upgrade_available(0, id, BunkerUpgrade::Medic), "nothing new here");
        assert!(w.can_reinforce_at(0, x + 8.0, 20.0), "sector {lost} lost");
        let s = w.squads.get_mut(&sq).unwrap();
        kill_model_at(s, 0);
        s.models = s.model_hps.len() as u32;
        let men = s.models;
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: sq }]);
        run(&mut w, 15.0);
        assert!(w.squads[&sq].models > men, "sector {lost} lost");
    }
}

/// Issue #96: a Command Post is no forward retreat point, so replacements take their usual
/// time beside it; retail's x1.75 belongs to the retreat points.
#[test]
fn issue96_a_command_post_does_not_slow_reinforcement() {
    let factor = |up| {
        let (mut w, _) = upgraded_bunker(up);
        let sq = spawn_stem(&mut w, 0, "grenadier_squad_mp", 12.0, 0.0);
        w.squad_reinforce_time_factor(&w.squads[&sq])
    };
    assert_eq!(factor(BunkerUpgrade::Command), factor(BunkerUpgrade::None));
    assert_eq!(base::reinforcement_points::FORWARD_RETREAT_REINFORCE_TIME, 1.75);
}

#[test]
fn issue96_the_state_hash_and_a_save_cover_both_bunker_upgrades() {
    let (w, id) = upgraded_bunker(BunkerUpgrade::Medic);
    let mut both = w.clone();
    both.field_defenses.iter_mut().find(|d| d.id == id).unwrap().bunker_upgrade =
        BunkerUpgrade::MedicCommand;
    assert_ne!(w.state_hash(), both.state_hash());
    let mut waits = w.clone();
    waits.m69.bunker_queue.insert(id, BunkerUpgrade::Command);
    assert_ne!(w.state_hash(), waits.state_hash());
    let text = serde_json::to_string(&BunkerUpgrade::MedicCommand).unwrap();
    assert_eq!(
        serde_json::from_str::<BunkerUpgrade>(&text).unwrap(),
        BunkerUpgrade::MedicCommand
    );
    // A save from before there was a queue.
    let old: base::bunker_upgrades::M69State = serde_json::from_str("{}").unwrap();
    assert!(old.bunker_queue.is_empty());
}

/// Issue #96: which bunker upgrade shuts out which, from the installed game's upgrades.
#[test]
fn live_bunker_upgrade_trees_match() {
    let Some(vfs) = live_vfs() else { return };
    /// Every string under `t` in or below an entry named `within`.
    fn names(t: &poz2_rgd::RgdTable, within: u32, inside: bool, out: &mut BTreeSet<String>) {
        for e in &t.entries {
            let inside = inside || e.key_hash == within;
            if let Some(sub) = e.value.as_table() {
                names(sub, within, inside, out);
            } else if let Some(s) = e.value.as_str().filter(|_| inside) {
                out.insert(s.rsplit(['/', '\\']).next().unwrap_or(s).to_ascii_lowercase());
            }
        }
    }
    let stems = [
        (BunkerUpgrade::Mg, "bunker_mg42_addition_mp"),
        (BunkerUpgrade::Medic, "bunker_medic_station_mp"),
        (BunkerUpgrade::Command, "bunker_command_mp"),
    ];
    for (up, stem) in stems {
        let rgd = live_rgd(&vfs, "attrib/upgrade/", stem);
        let mut found = BTreeSet::new();
        names(&rgd.root, poz2_rgd::rgd_key_hash("required_not"), false, &mut found);
        let barred: Vec<BunkerUpgrade> = stems
            .iter()
            .filter(|(_, s)| found.contains(*s) && *s != stem)
            .map(|(u, _)| *u)
            .collect();
        assert_eq!(barred, up.barred_by(), "{stem}: {found:?}");
    }
}

/// Issue #78: how far beside its target each structure's gun suppresses, and what share, from
/// the installed game. The base emplacements borrow the block of a gun with the same one.
#[test]
fn live_structure_guns_nearby_suppression_matches() {
    use base::bunker_upgrades::bunker_gun;
    use combat::structure_guns::{bofors_gun, flak_emplacement_gun, okw_hq_flak_gun};
    let Some(vfs) = live_vfs() else { return };
    for (stem, gun) in [
        ("bofor_emplacement_40mm_autocannon", bofors_gun()),
        ("base_building_flak_20mm_flak38", okw_hq_flak_gun()),
        ("flak_emplacement_20mm", flak_emplacement_gun()),
        ("flak_emplacement_base_20mm", flak_emplacement_gun()),
        ("bunker_mg42_mp", bunker_gun(Faction::Wehrmacht)),
        ("m2hb_50cal_fighting_position_mp", bunker_gun(Faction::UsForces)),
        ("dshk38_bunker_emplacement_mp", bunker_gun(Faction::Soviet)),
        ("aef_base_m2hb_50cal_mp", bunker_gun(Faction::UsForces)),
        ("bunker_vickers_hmg_mp", bunker_gun(Faction::Wehrmacht)),
    ] {
        let rgd = live_rgd(&vfs, "attrib/weapon/", stem);
        let f = |key: &str| {
            rgd.root
                .get_path(&["weapon_bag", "suppression", key])
                .and_then(poz2_rgd::RgdValue::as_f32)
                .unwrap_or_else(|| panic!("{stem} {key}"))
        };
        let got = (gun.nearby_suppression_radius, gun.nearby_suppression_mult);
        let want = (
            f("nearby_suppression_radius"),
            f("nearby_suppression_multiplier"),
        );
        assert!(
            (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4,
            "{stem}: {got:?}, live {want:?}"
        );
        let point_blank = rgd
            .root
            .get_path(&["weapon_bag", "behaviour", "point_blank"])
            .and_then(poz2_rgd::RgdValue::as_bool);
        assert_eq!(Some(gun.point_blank), point_blank, "{stem}");
    }
}

/// Only the Wehrmacht bunker is a Medic Station or Command Post: no other army's structure
/// borrows those upgrades, and a cut-off bunker takes none.
#[test]
fn each_armys_bunker_offers_only_its_own_upgrades() {
    use BunkerUpgrade::{Command, Medic, Mg};
    let of = |ebp| base::bunker_upgrades::bunker_upgrade_choices(Some(ebp), Faction::Wehrmacht);
    assert_eq!(of("bunker_mp"), [Mg, Medic, Command]);
    for mg_only in [
        "fighting_position_mp",
        "fighting_position_riflemen_mp",
        "bunker_westgerman_mp",
    ] {
        assert_eq!(of(mg_only), [Mg], "{mg_only}");
    }
    for none in [
        "dshk_38_commander_machine_gun_nest_mp",
        "concrete_bunker_commander_mp",
        "concrete_repair_bunker_commander_mp",
        "repair_station_mp",
        "soviet_forward_hq_urban_defense_mp",
        "brit_forward_hq_mp",
        "flak_emplacement",
    ] {
        assert!(of(none).is_empty(), "{none}");
    }
    let mut w = split_world(Faction::Wehrmacht);
    let x = -forward_x(&w);
    let id = finished_defense(&mut w, 0, FieldDefenseKind::Bunker, x, 20.0, 0.0);
    assert!(
        !w.bunker_upgrade_available(0, id, Mg),
        "not in enemy ground"
    );
}

/// The MG42 covers 45 m and 45 degrees either side of the bunker's front, no more.
#[test]
fn bunker_mg_fires_on_its_fixed_front_arc() {
    for (deg, dist, want) in [
        (0.0f32, 30.0f32, true),
        (40.0, 30.0, true),
        (-40.0, 30.0, true),
        (50.0, 30.0, false),
        (180.0, 15.0, false),
        (0.0, 43.0, true),
        (0.0, 47.0, false),
    ] {
        let (mut w, _) = upgraded_bunker(BunkerUpgrade::Mg);
        // Someone to see with; he holds his fire.
        let eyes = spawn_stem(&mut w, 0, "grenadier_squad_mp", 2.0, 2.0);
        w.squads.get_mut(&eyes).unwrap().hold_fire = true;
        w.squads.get_mut(&eyes).unwrap().vision_radius = 60.0;
        let a = deg.to_radians();
        let foe = spawn_stem(
            &mut w,
            1,
            "conscript_squad_mp",
            a.psin() * dist,
            a.pcos() * dist,
        );
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        let mut suppressed = 0.0f32;
        for _ in 0..(3 * SIM_TICK_HZ) {
            w.step();
            suppressed = suppressed.max(w.squads.get(&foe).map_or(1.0, |s| s.suppression));
        }
        assert_eq!(
            suppressed > 0.0,
            want,
            "{deg} degrees, {dist} m: {suppressed}"
        );
    }
}

/// Price, time, effects and weapons against the live archive.
#[test]
fn live_bunker_upgrades_match() {
    let Some(vfs) = live_vfs() else { return };
    for up in [
        "bunker_mg42_addition_mp",
        "bunker_medic_station_mp",
        "bunker_command_mp",
        "fighting_position_mg_addition_mp",
    ] {
        let rgd = live_rgd(&vfs, "attrib/upgrade/", up);
        let f = |keys: &[&str]| {
            rgd.root
                .get_path(keys)
                .and_then(|v| v.as_f32())
                .unwrap_or(-1.0)
        };
        assert_eq!(
            f(&["upgrade_bag", "time_cost", "cost", "munition"]),
            base::bunker_upgrades::BUNKER_UPGRADE_COST_MUN,
            "{up}"
        );
        assert_eq!(
            f(&["upgrade_bag", "time_cost", "time_seconds"]),
            base::bunker_upgrades::BUNKER_UPGRADE_SECS,
            "{up}"
        );
    }
    for (stem, faction) in [
        ("bunker_mg42_mp", Faction::Wehrmacht),
        ("m2hb_50cal_fighting_position_mp", Faction::UsForces),
        ("dshk38_bunker_emplacement_mp", Faction::Soviet),
    ] {
        let rgd = live_rgd(&vfs, "attrib/weapon/", stem);
        let f = |keys: &[&str]| {
            let mut all = vec!["weapon_bag"];
            all.extend(keys);
            rgd.root
                .get_path(&all)
                .and_then(|v| v.as_f32())
                .unwrap_or_else(|| panic!("{stem} {keys:?}"))
        };
        let g = base::bunker_upgrades::bunker_gun(faction);
        assert_eq!(f(&["damage", "max"]), g.damage, "{stem}");
        assert_eq!(f(&["range", "max"]), base::bunker_upgrades::BUNKER_MG_RANGE_M, "{stem}");
        assert_eq!(
            (
                f(&["accuracy", "near"]),
                f(&["accuracy", "mid"]),
                f(&["accuracy", "far"])
            ),
            (g.acc_near, g.acc_mid, g.acc_far),
            "{stem}"
        );
        assert_eq!(
            (f(&["penetration", "near"]), f(&["penetration", "far"])),
            (g.pen_near, g.pen_far),
            "{stem}"
        );
        let burst = (f(&["burst", "duration", "min"]) + f(&["burst", "duration", "max"])) * 0.5;
        assert!(
            (burst - g.burst_duration_secs).abs() < 1e-3,
            "{stem} burst {burst}"
        );
        assert_eq!(
            f(&["burst", "rate_of_fire", "max"]),
            g.burst_rate_of_fire,
            "{stem}"
        );
        let cd = (f(&["cooldown", "duration", "min"]) + f(&["cooldown", "duration", "max"])) * 0.5;
        assert!((cd - g.cooldown_secs).abs() < 1e-3, "{stem} cooldown {cd}");
        let arc = f(&["tracking", "normal", "max_right"]).to_radians();
        assert!(
            (arc - base::bunker_upgrades::BUNKER_MG_HALF_ARC).abs() < 1e-5,
            "{stem} arc {arc}"
        );
        assert!(
            (f(&["suppression", "amount"]) * 100.0 - g.suppression_per_shot).abs() < 1e-4,
            "{stem}"
        );
    }
}

// ---- BUG-278: commander units trained at a base building -----------------------------

/// A world whose player 0 locked in a retail commander that carries doctrine row `key`.
fn commander_world(faction: Faction, key: &str, cp: u32) -> SimWorld {
    let db = live_db().unwrap_or_else(ArmyStatsDb::defaults);
    let mut w = world_with(
        faction,
        if faction == Faction::Soviet {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        },
        db,
        5,
    );
    let id = crate::protocol::RETAIL_COMMANDERS
        .iter()
        .find(|c| c.faction == faction && c.doctrine().iter().any(|d| d.key() == key))
        .unwrap_or_else(|| panic!("a {faction:?} commander with {key}"))
        .server_id;
    w.players[0].retail_commanders = [Some(id), None, None];
    w.players[0].command_points = cp;
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: id }]);
    assert_eq!(w.players[0].active_retail_commander, Some(id));
    w
}

fn stand(w: &mut SimWorld, kind: BuildingKind) {
    if w.has_building(0, kind) {
        return;
    }
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let n = w.buildings.len() as f32;
    let mut b = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    b.id = w.next_building_id;
    w.next_building_id += 1;
    b.kind = kind;
    (b.x, b.z) = (hx + 6.0 + n * 9.0, hz + 18.0);
    b.build_progress = 1.0;
    b.production_queue.clear();
    w.buildings.push(b);
    assert!(w.has_building(0, kind));
}

/// Put up everything `row` needs besides its unlock.
fn meet_gates(w: &mut SimWorld, row: &CommanderBuild) {
    use base::commander_roster::CommanderBuildGate as G;
    stand(w, row.unit.building);
    match row.gate {
        G::None => {}
        G::AnyBuilding(kinds) => stand(w, kinds[0]),
        G::UsfSecondPost => {
            w.players[0]
                .building_techs
                .insert(BuildingTech::UsfActivatePlatoon);
            w.players[0]
                .building_techs
                .insert(BuildingTech::UsfActivateCompany);
        }
        G::SwsTruckCalled => {
            w.m69.sws_called.insert(0);
        }
    }
}

fn queued(w: &SimWorld, sbps: &str) -> Vec<(BuildingKind, f32, u32)> {
    w.buildings
        .iter()
        .filter(|b| b.owner == 0)
        .flat_map(|b| b.production_queue.iter().map(move |i| (b.kind, i)))
        .filter(|(_, i)| i.retail_sbps.as_deref() == Some(sbps))
        .map(|(k, i)| (k, i.total_secs, i.popcap))
        .collect()
}

/// The Command Panzer IV: hidden without its commander, trained at the HQ for 360 MP and
/// 100 fuel in 45 s once Tier 3 or Tier 4 stands, one at a time, and never called in.
#[test]
fn command_panzer_iv_trains_at_the_hq_behind_tier_3() {
    const SBPS: &str = "panzer_iv_command_squad_mp";
    let order = SimCommand::ProduceRetail { sbps: SBPS.into() };
    // No commander: not offered, not trained.
    let mut w = world_with(
        Faction::Wehrmacht,
        Faction::Soviet,
        ArmyStatsDb::defaults(),
        5,
    );
    stand(&mut w, BuildingKind::MotorPool);
    assert_eq!(
        w.commander_build_block(0, SBPS),
        Some(CommanderBuildBlock::NotOffered)
    );
    assert!(!w.commander_build_shown(0, SBPS));
    w.apply_commands(0, std::slice::from_ref(&order));
    assert!(queued(&w, SBPS).is_empty());

    for tier in [BuildingKind::MotorPool, BuildingKind::TankDepot] {
        let mut w = commander_world(Faction::Wehrmacht, "armor_commander", 0);
        assert!(
            w.commander_build_shown(0, SBPS),
            "0 CP: on the card from the pick"
        );
        assert!(matches!(
            w.commander_build_block(0, SBPS),
            Some(CommanderBuildBlock::NeedsBuilding(_))
        ));
        w.apply_commands(0, std::slice::from_ref(&order));
        assert!(queued(&w, SBPS).is_empty(), "no Tier 3 or 4 yet");
        // The commander slot fields nothing.
        let slot = w
            .active_retail_commander(0)
            .unwrap()
            .doctrine()
            .iter()
            .position(|d| d.key() == "armor_commander")
            .unwrap();
        let before = w.squads.len();
        w.apply_commands(
            0,
            &[SimCommand::UseRetailCommanderAbility {
                slot: slot as u8,
                x: 0.0,
                z: 0.0,
            }],
        );
        w.apply_commands(
            0,
            &[SimCommand::UseCommanderAbility {
                ability: CommanderAbilityKind::ArmorCommander,
                x: 0.0,
                z: 0.0,
            }],
        );
        assert_eq!(w.squads.len(), before, "not a call-in");

        stand(&mut w, tier);
        let (mp, fuel) = (w.players[0].resources.manpower, w.players[0].resources.fuel);
        w.apply_commands(0, std::slice::from_ref(&order));
        assert_eq!(queued(&w, SBPS), [(BuildingKind::Hq, 45.0, 12)], "{tier:?}");
        assert_eq!(
            (
                mp - w.players[0].resources.manpower,
                fuel - w.players[0].resources.fuel
            ),
            (360.0, 100.0)
        );
        // One on the field or in the queue.
        w.apply_commands(0, std::slice::from_ref(&order));
        assert_eq!(queued(&w, SBPS).len(), 1);
        assert_eq!(
            w.commander_build_block(0, SBPS),
            Some(CommanderBuildBlock::AtCap(1))
        );
        run(&mut w, 44.0);
        assert!(
            !w.squads.values().any(|s| s.retail_squad == SBPS),
            "still building at 44 s"
        );
        run(&mut w, 2.0);
        let tank = w
            .squads
            .values()
            .find(|s| s.retail_squad == SBPS)
            .expect("built after 45 s");
        assert_eq!((tank.owner, tank.popcap), (0, 12));
        let id = tank.id;
        w.apply_commands(0, std::slice::from_ref(&order));
        assert!(
            queued(&w, SBPS).is_empty(),
            "one Command Panzer IV on the field"
        );
        w.squads.remove(&id);
        w.apply_commands(0, std::slice::from_ref(&order));
        assert_eq!(queued(&w, SBPS).len(), 1, "a lost one may be replaced");
    }
}

/// Every commander unit of the five armies trains at its own building at its own price, and
/// its commander slot calls nothing in from the map edge.
#[test]
fn every_commander_base_unit_trains_at_its_building() {
    for row in COMMANDER_BUILDS {
        let u = &row.unit;
        for &key in row.unlocks {
            let mut w = commander_world(u.faction, key, 0);
            let cp = DoctrineAbility::by_key(key).unwrap().cp;
            meet_gates(&mut w, row);
            let order = SimCommand::ProduceRetail {
                sbps: u.sbps.into(),
            };
            if cp > 0 {
                assert_eq!(
                    w.commander_build_block(0, u.sbps),
                    Some(CommanderBuildBlock::CommandPoints(cp)),
                    "{}",
                    u.sbps
                );
                assert!(
                    !w.commander_build_shown(0, u.sbps),
                    "{} hidden below {cp} CP",
                    u.sbps
                );
                w.apply_commands(0, std::slice::from_ref(&order));
                assert!(queued(&w, u.sbps).is_empty(), "{}", u.sbps);
                w.players[0].command_points = cp;
            }
            assert_eq!(w.commander_build_block(0, u.sbps), None, "{}", u.sbps);
            let slot = w
                .active_retail_commander(0)
                .unwrap()
                .doctrine()
                .iter()
                .position(|d| d.key() == key)
                .unwrap();
            let squads = w.squads.len();
            w.apply_commands(
                0,
                &[SimCommand::UseRetailCommanderAbility {
                    slot: slot as u8,
                    x: 0.0,
                    z: 0.0,
                }],
            );
            assert_eq!(w.squads.len(), squads, "{key} calls nothing in");
            let r0 = w.players[0].resources.clone();
            w.apply_commands(0, std::slice::from_ref(&order));
            let secs = u.build_secs.max(4.0);
            assert_eq!(
                queued(&w, u.sbps),
                [(u.building, secs, u.popcap)],
                "{}",
                u.sbps
            );
            let r = w.players[0].resources.clone();
            let paid = (
                r0.manpower - r.manpower,
                r0.munitions - r.munitions,
                r0.fuel - r.fuel,
            );
            assert_eq!(paid, (u.manpower, u.munitions, u.fuel), "{}", u.sbps);
            run(&mut w, secs + 0.5);
            let sq = w
                .squads
                .values()
                .find(|s| s.retail_squad == u.sbps)
                .unwrap_or_else(|| panic!("{} arrives", u.sbps));
            assert_eq!(sq.role, u.role, "{}", u.sbps);
        }
    }
}

/// The 221 waits for the first sWS half-track, as retail's `call_sws_upgrade` has it.
#[test]
fn scout_car_221_waits_for_an_sws_truck() {
    let mut w = commander_world(Faction::Okw, "scout_car_221_dispatch", 0);
    w.squads.retain(|_, s| !s.is_sws_truck());
    w.m69.sws_called.clear();
    assert_eq!(
        w.commander_build_block(0, "scout_car_sdkfz221_mp"),
        Some(CommanderBuildBlock::NeedsSwsTruck)
    );
    w.apply_commands(
        0,
        &[SimCommand::ProduceRetail {
            sbps: "sws_halftrack_squad_mp".into(),
        }],
    );
    run(&mut w, 20.0);
    assert_eq!(w.commander_build_block(0, "scout_car_sdkfz221_mp"), None);
}

/// Real off-map call-ins stay call-ins.
#[test]
fn heavy_tank_dispatches_stay_call_ins() {
    for key in [
        "tiger_tank",
        "elefant_unlock",
        "m26_pershing_dispatch",
        "kv2_unlock",
        "is-2_support",
        "isu152_unlock",
        "command_panther",
        "sturmtiger_dispatch",
        "priest_dispatch",
        "assault_grenadiers",
    ] {
        let row = DoctrineAbility::by_key(key).unwrap_or_else(|| panic!("{key}"));
        assert!(
            matches!(row.effect(), DoctrineEffect::CallIn { .. }),
            "{key}"
        );
        assert!(commander_row_units(row).is_empty(), "{key}");
    }
}

/// The table against the installed game, and the audit behind it: a commander row whose
/// upgrade gates a squad in a base building's spawner is exactly a base-building unlock.
#[test]
fn live_commander_base_units_match() {
    let Some(vfs) = live_vfs() else { return };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let text = |path: &str| poz2_rgd::RgdFile::parse(&vfs.read(path).unwrap()).unwrap();
    // (building stem, its spawner's text) of every multiplayer base building.
    let spawners: Vec<(String, String)> = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .filter(|p| {
            p.starts_with("attrib/ebps/races/")
                && p.contains("/buildings/base_building/")
                && p.ends_with("_mp.rgd")
        })
        .filter_map(|p| {
            let rgd = text(&p);
            let items = rgd.root.get("spawner_ext")?;
            Some((
                crate::doctrine::sbps_stem(&p).to_string(),
                format!("{items:?}"),
            ))
        })
        .collect();
    assert!(spawners.len() >= 20, "{}", spawners.len());
    let lists = |b: &str, sbps: &str| {
        spawners
            .iter()
            .any(|(n, t)| n == b && t.contains(&format!("\"{sbps}\"")))
    };

    let all = COMMANDER_BUILDS
        .iter()
        .map(|b| (&b.unit, b.live_building, b.max_squads))
        .chain(
            COMMANDER_T4_ROSTER
                .iter()
                .map(|u| (u, "tank_depot_mp", None)),
        );
    let mut wrong = Vec::new();
    for (u, building, cap) in all {
        if !lists(building, u.sbps) {
            wrong.push(format!("{} is not on {building}", u.sbps));
        }
        let bp = db
            .doctrine_unit(u.sbps_path)
            .unwrap_or_else(|| panic!("{}", u.sbps));
        let live = (
            bp.cost_mp.round(),
            bp.cost_mun.round(),
            bp.cost_fuel.round(),
            bp.popcap,
            bp.build_time_secs.round(),
        );
        let row = (u.manpower, u.munitions, u.fuel, u.popcap, u.build_secs);
        if live != row {
            wrong.push(format!("{}: live {live:?}, row {row:?}", u.sbps));
        }
        let trained = db.roster_blueprint(u);
        let charged = (
            trained.cost_mp,
            trained.cost_mun,
            trained.cost_fuel,
            trained.popcap,
            trained.build_time_secs,
        );
        if charged != row {
            wrong.push(format!("{}: trains at {charged:?}, row {row:?}", u.sbps));
        }
        let live_cap = text(u.sbps_path)
            .root
            .get_path(&[
                "squad_requirement_ext",
                "requirement_table",
                "required_squad",
                "max_squad_cap",
            ])
            .and_then(|v| v.as_f32())
            .map(|n| n as u32);
        if live_cap != cap && cap.is_some() {
            wrong.push(format!("{}: live cap {live_cap:?}", u.sbps));
        }
    }
    for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
        let gated: Vec<&str> = row
            .squads
            .iter()
            .filter(|path| {
                let stem = crate::doctrine::sbps_stem(path);
                spawners
                    .iter()
                    .any(|(_, t)| t.contains(&format!("\"{stem}\"")))
                    && text(path)
                        .root
                        .get("squad_requirement_ext")
                        .is_some_and(|r| format!("{r:?}").contains(&format!("\"{}\"", row.upgrade)))
            })
            .copied()
            .collect();
        if gated.is_empty() == row.is_base_unit_unlock() {
            wrong.push(format!(
                "{}: base units {gated:?}, sim {:?}",
                row.key(),
                row.effect()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
