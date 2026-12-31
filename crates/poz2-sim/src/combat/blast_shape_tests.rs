//! Layer 3 blasts: what shells, grenades, charges and rockets of every army do to a squad that
//! stands close together and to one that is spread out, what they do to their own side, and
//! what a round that bounces does. Expectations come from the weapon files alone
//! ([`FileBlast`]), read apart from the loader.
use crate::abilities::execution_audit_tests::{army_of, put, range_world};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::stats::{decode_retail_weapon, WeaponStats};
use crate::*;
use poz2_map::portable_math::PortableMath;
use poz2_rgd::RgdValue;

/// Mortars, howitzers, tank and AT guns, grenades, charges, rockets and flak of all five armies.
const BLASTS: [&str; 30] = [
    "m1_81mm_mortar_team_mp",
    "grw34_81mm_mortar_mp",
    "pm41_82mm_mortar_mp",
    "hm_38_120mm_mortar_mp",
    "pack_howitzer_75mm_barrage_mp",
    "le_ig_18_howitzer_75mm_mp",
    "152mm_m-30_mp",
    "howitzer_105mm_gun_mp",
    "m7b1_priest_m2a1_105mm_mp",
    "sexton_spg_25_pounder_mp",
    "sherman_m3_75mm_mp",
    "sherman_m3_75mm_he_shell_mp",
    "tiger_kwk36_88mm_mp",
    "brummbar_150mm_mp",
    "isu152_ml-20s_152mm_howitzer_gun_mp",
    "churchill_mk7_75mm_mp",
    "luchs_kwk38_20mm_mp",
    "ostwind_flak_43_37mm_mp",
    "m1_57mm_at_gun__mp",
    "zis3_76mm_m1942__at_gun_mp",
    "m9_bazooka_mp",
    "mk2_mp",
    "stielgranate_grenade_mp",
    "rg_42_mp",
    "grenadier_kar_98k_rifle_grenade_mp",
    "penal_troop_satchel_charge_mp",
    "panzer_grenadier_bundled_stielgranate_mp",
    "katyusha_bm_13_16_rocket_mp",
    "panzerwerfer_rockets_mp",
    "t34_calliope_rocket_mp",
];

/// A blast straight from its file.
struct FileBlast {
    damage: f32,
    radius: f32,
    at: [f32; 3],
    foe: [f32; 3],
    own: [f32; 3],
    members: i32,
}

impl FileBlast {
    fn read(l: &Live, stem: &str) -> Self {
        let path = l.weapons.get(stem).unwrap_or_else(|| panic!("{stem}: no weapon file"));
        let root = l.rgd(path).root;
        let num = |keys: &[&str]| {
            let mut at = vec!["weapon_bag"];
            at.extend_from_slice(keys);
            root.get_path(&at).and_then(RgdValue::as_f32).unwrap_or_else(|| panic!("{stem}: {keys:?}"))
        };
        let bands = |key: &str| ["near", "mid", "far"].map(|b| num(&["area_effect", key, b]));
        let friendly = root.get_path(&["weapon_bag", "area_effect", "has_friendly_fire"]).and_then(RgdValue::as_bool);
        Self {
            damage: (num(&["damage", "min"]) + num(&["damage", "max"])) * 0.5,
            radius: num(&["area_effect", "area_info", "radius"]),
            at: bands("distance"),
            foe: bands("damage"),
            own: if friendly == Some(false) { [0.0; 3] } else { bands("damage_friendly") },
            // Some files leave the cap out: no cap.
            members: root
                .get_path(&["weapon_bag", "area_effect", "damage_max_members_per_squad"])
                .and_then(RgdValue::as_i32)
                .unwrap_or(-1),
        }
    }

    /// Damage to a man `d` metres off: flat inside `near`, straight lines between the bands,
    /// `far` from there to the edge.
    fn on(&self, d: f32, own: bool) -> f32 {
        let v = if own { self.own } else { self.foe };
        let line = |a: usize| v[a] + (v[a + 1] - v[a]) * (d - self.at[a]) / (self.at[a + 1] - self.at[a]).max(1e-4);
        self.damage
            * match d {
                d if d > self.radius => 0.0,
                d if d <= self.at[0] => v[0],
                d if d <= self.at[1] => line(0),
                d if d <= self.at[2] => line(1),
                _ => v[2],
            }
    }

    /// Health a squad with men of `hp` at `men` loses to a burst at `at`.
    fn on_squad(&self, men: &[(f32, f32)], hp: f32, at: (f32, f32), own: bool) -> f32 {
        let mut off: Vec<f32> = men.iter().map(|m| (m.0 - at.0).phypot(m.1 - at.1)).collect();
        off.sort_by(f32::total_cmp);
        let most = if self.members < 0 { off.len() } else { self.members as usize };
        off.iter().take(most).map(|d| self.on(*d, own).min(hp)).sum()
    }
}

/// Five men in a ring `r` metres across the middle.
fn ring(r: f32) -> Vec<(f32, f32)> {
    (0..5)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 5.0 + 0.2;
            (r * a.psin(), r * a.pcos())
        })
        .collect()
}

const HP: f32 = 80.0;

/// A squad of five of `owner` with its men at `men`, in the open.
fn five(w: &mut SimWorld, owner: PlayerId, men: &[(f32, f32)]) -> SquadId {
    let id = w.spawn_squad(owner, SquadRole::LineInfantry).unwrap();
    put(w, id, 0.0, 0.0, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.model_hps = vec![HP; men.len()];
    sq.slot_offsets = men.to_vec();
    (sq.models, sq.max_models, sq.hp_per_model) = (men.len() as u32, men.len() as u32, HP);
    (sq.cover, sq.negative_cover, sq.hold_fire) = (CoverLevel::Open, false, true);
    id
}

/// Health one burst of `gun`, fired by player 0, takes off the squad.
fn burst(w: &mut SimWorld, gun: &WeaponStats, id: SquadId, at: (f32, f32), men: &[(f32, f32)]) -> f32 {
    let sq = w.squads.get_mut(&id).unwrap();
    sq.model_hps = vec![HP; men.len()];
    sq.slot_offsets = men.to_vec();
    sq.models = men.len() as u32;
    // Fifty bursts would earn it a rank, and with it the rank's tougher skin.
    (sq.vet_level, sq.vet_xp) = (0, 0.0);
    let source = DamageSource {
        player: 0,
        name: gun.name.clone(),
        role: SquadRole::LineInfantry,
        is_mortar: false,
        squad_id: None,
    };
    w.arm_gun_blast(gun);
    w.apply_aoe_blast_hit(at.0, at.1, gun.aoe_radius, gun.damage, 0.0, Some(&source), 0.0, gun.aoe, None);
    w.disarm_gun_blast();
    let left = w.squads.get(&id).map_or(0.0, |s| s.model_hps.iter().sum());
    HP * men.len() as f32 - left
}

/// Every blast does to clumped men, to spread men and to its own side what its file says, at
/// 49 impact points over and around the squad; clumped men lose at least as much to it.
#[test]
fn live_blasts_hurt_clumped_and_spread_squads_as_their_files_say() {
    let Some(l) = live() else { return };
    let (clump, spread) = (ring(0.6), ring(2.9));
    let mut bad = Vec::new();
    for stem in BLASTS {
        let file = FileBlast::read(&l, stem);
        let gun = decode_retail_weapon(&l.vfs, stem).unwrap_or_else(|| panic!("{stem}"));
        let mut row = String::new();
        let mut means = Vec::new();
        for (what, men, own) in [("clumped", &clump, false), ("spread", &spread, false), ("own side", &spread, true)] {
            let mut w = range_world(&l.db, Faction::Soviet, 11);
            let id = five(&mut w, if own { 0 } else { 1 }, men);
            let (mut got, mut want, mut worst) = (0.0f32, 0.0f32, 0.0f32);
            for i in 0..49 {
                let at = ((i % 7) as f32 - 3.0, (i / 7) as f32 - 3.0);
                if !w.squads.contains_key(&id) {
                    w = range_world(&l.db, Faction::Soviet, 11);
                    assert_eq!(five(&mut w, if own { 0 } else { 1 }, men), id);
                }
                let (g, f) = (burst(&mut w, &gun, id, at, men), file.on_squad(men, HP, at, own));
                worst = worst.max((g - f).abs());
                got += g / 49.0;
                want += f / 49.0;
            }
            row += &format!(" | {what} {got:.1} (file {want:.1})");
            if worst > 0.5 {
                bad.push(format!("{stem} {what}: {got:.2}, file {want:.2}, worst burst {worst:.2} off"));
            }
            means.push(got);
        }
        println!("{stem}{row}");
        if file.members < 0 && file.radius >= 2.0 {
            // Bursts on the middle are where standing together costs most.
            let on_top = |men: &[(f32, f32)]| file.on_squad(men, HP, (0.0, 0.0), false);
            assert!(on_top(&clump) >= on_top(&spread), "{stem}");
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Every weapon a commander's planes drop or fire has its file's own-side bands at hand: a
/// bomb's falls to next to nothing at the edge, where the enemy still takes a third.
#[test]
fn live_every_air_plan_knows_what_it_does_to_its_own_side() {
    let Some(l) = live() else { return };
    let mut falls = 0;
    for gun in crate::commanders::commander_cards::AIR_PLANS.iter().flat_map(|p| p.sorties).map(|s| s.gun) {
        let bands = &l.db.thrown_weapons.get(gun.weapon).unwrap_or_else(|| panic!("{}: not read", gun.weapon)).friendly;
        assert_eq!(*bands, FileBlast::read(&l, gun.weapon).own, "{}", gun.weapon);
        falls += u32::from(bands[2] < bands[0]);
    }
    assert!(falls > 0, "no bomb falls off");
    let assault = crate::combat::friendly_fire::ASSAULT_SATCHEL.1;
    assert_eq!(l.db.thrown_weapons[assault].friendly, FileBlast::read(&l, assault).own);
}

/// Attack Ground into the fog: a tank's and an AT gun's shells come down round the point, no
/// farther off than the scatter of their files allows. At ground they see they stay on it.
#[test]
fn live_shells_fired_into_the_fog_scatter() {
    let Some(l) = live() else { return };
    for (army, stem) in [(Faction::UsForces, "m4a3_sherman_squad_mp"), (Faction::UsForces, "m1_57mm_at_gun_squad_mp")] {
        for seen in [true, false] {
            let mut w = range_world(&l.db, army, 11);
            w.points.clear();
            let id = crate::abilities::execution_audit_tests::spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
            let at = (0.0, 40.0);
            if seen {
                let spotter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
                put(&mut w, spotter, 6.0, 34.0, 0.0);
            }
            for _ in 0..4 * SIM_TICK_HZ {
                w.step();
            }
            assert_eq!(w.is_point_visible_to_team(0, at.0, at.1), seen, "{stem}");
            w.apply_commands(0, &[SimCommand::AttackGround { squad_id: id, x: at.0, z: at.1 }]);
            let mut off = Vec::new();
            for _ in 0..60 * SIM_TICK_HZ {
                w.step();
                let hits = w.last_shots.iter().filter(|s| s.shooter_id == Some(id) && s.is_cannon);
                off.extend(hits.map(|s| (s.to.0 - at.0).phypot(s.to.1 - at.1)));
            }
            assert!(off.len() >= 5, "{stem}: {} shells", off.len());
            let far = off.iter().copied().fold(0.0, f32::max);
            println!("{stem} seen {seen}: {} shells, up to {far:.1} m off", off.len());
            if seen {
                assert!(far < 0.1, "{stem}: {far}");
            } else {
                let mut gun = w.squads[&id].weapon.clone();
                gun.aim_into_fog();
                let most = [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)]
                    .map(|(u, v)| gun.scatter_point(0.0, 0.0, at.0, at.1, u, v).unwrap())
                    .map(|p| (p.0 - at.0).phypot(p.1 - at.1))
                    .into_iter()
                    .fold(0.0, f32::max);
                assert!(far > 0.5 && far <= most + 0.1, "{stem}: {far} of {most}");
            }
        }
    }
}

/// A round the plate stops does its `deflection_damage_multiplier`: a Panzerschreck, a bazooka
/// and a Brummbär's shell some, an AT gun's nothing.
#[test]
fn live_a_bounced_round_still_chips() {
    let Some(l) = live() else { return };
    let (mut some, mut none) = (0, 0);
    for stem in [
        "panzerschreck_atw_mp",
        "m9_bazooka_mp",
        "brummbar_150mm_mp",
        "sherman_m3_105mm_he_shell_mp",
        "75mm_pak_40_mp",
        "m1_57mm_at_gun__mp",
    ] {
        let root = l.rgd(l.weapons.get(stem).unwrap_or_else(|| panic!("{stem}"))).root;
        let field = |k: &str| root.get_path(&["weapon_bag", "deflection", k]);
        let on = field("has_deflection_damage").and_then(RgdValue::as_bool).expect("has_deflection_damage");
        let share = field("deflection_damage_multiplier").and_then(RgdValue::as_f32).expect("multiplier");
        let want = if on { share } else { 0.0 };
        let gun = decode_retail_weapon(&l.vfs, stem).unwrap();
        assert_eq!(gun.deflection_damage_multiplier, want, "{stem}");
        assert_eq!(deflection_chip_damage(gun.damage, gun.deflection_damage_multiplier), gun.damage * want);
        if want > 0.0 { some += 1 } else { none += 1 }
    }
    assert!(some >= 4 && none >= 1, "{some} chip, {none} do not");
}

/// A gun that shoots at ground its side cannot see scatters by its fog multipliers, and a miss
/// goes long more often than short by its `distance_scatter_offset`.
#[test]
fn live_direct_fire_scatters_as_the_files_say() {
    let Some(l) = live() else { return };
    for stem in ["m1_57mm_at_gun__mp", "sherman_m3_75mm_mp", "isu152_ml-20s_152mm_howitzer_gun_mp", "tiger_kwk36_88mm_mp"] {
        let root = l.rgd(&l.weapons[stem]).root;
        let num = |k: &str| root.get_path(&["weapon_bag", "scatter", k]).and_then(RgdValue::as_f32).unwrap();
        let mut gun = decode_retail_weapon(&l.vfs, stem).unwrap();
        for seen in [true, false] {
            let (angle, depth) = if seen {
                (1.0, 1.0)
            } else {
                gun.aim_into_fog();
                (num("fow_angle_multiplier"), num("fow_distance_multiplier"))
            };
            let side = 40.0 * ((num("angle_scatter") * angle).to_radians() * 0.5).ptan();
            let long = (40.0 * num("distance_scatter_ratio")).min(num("distance_scatter_max")) * depth;
            let short = long * (1.0 - num("distance_scatter_offset"));
            let at = |u: f32, v: f32| gun.scatter_point(0.0, 0.0, 0.0, 40.0, u, v).unwrap();
            assert!((at(1.0, 0.5).0.abs() - side).abs() < 0.05, "{stem}: {} m aside, file {side}", at(1.0, 0.5).0);
            assert!((at(0.5, 1.0).1 - 40.0 - long).abs() < 0.05, "{stem}: long {}, file {long}", at(0.5, 1.0).1 - 40.0);
            assert!((40.0 - at(0.5, 0.0).1 - short).abs() < 0.05, "{stem}: short {}, file {short}", 40.0 - at(0.5, 0.0).1);
        }
    }
}

/// Attack Ground is for the guns whose file has an `attack_ground_type`: every vehicle and crewed
/// gun of the five armies, and a Katyusha told to shell the ground keeps its rockets for its
/// barrage.
#[test]
fn live_only_guns_whose_file_allows_it_shell_the_ground() {
    use crate::combat::attack_ground::squad_can_attack_ground;
    let Some(l) = live() else { return };
    let (mut yes, mut no, mut wrong) = (0, 0, Vec::new());
    let mut stems: Vec<_> = l.db.squad_kits.keys().cloned().collect();
    stems.sort();
    for stem in &stems {
        let Some(bp) = l.try_blueprint(stem).filter(|b| b.role.is_vehicle() || b.role.is_team_weapon()) else {
            continue;
        };
        let Some(path) = l.weapons.get(&bp.weapon.weapon_stem) else { continue };
        let kind = l.rgd(path).root.get_path(&["weapon_bag", "behaviour", "attack_ground_type"]).cloned();
        let kind = kind.and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|f| f as i32))).expect("attack_ground_type");
        let mut w = range_world(&l.db, army_of(&l.db, stem), 5);
        let Some(id) = w.spawn_blueprint(0, bp) else { continue };
        let can = squad_can_attack_ground(&w.squads[&id]);
        if can != (kind != 0) {
            wrong.push(format!("{stem} ({}): file {kind}, here {can}", w.squads[&id].weapon.weapon_stem));
        }
        if can { yes += 1 } else { no += 1 }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(yes >= 50 && no >= 20, "{yes} may, {no} may not");

    for stem in ["katyusha_bm-13n_squad_mp", "t34_calliope_squad_mp", "sdkfz_251_wurfrahmen_40_halftrack_squad_mp"] {
        let mut w = range_world(&l.db, army_of(&l.db, stem), 5);
        let id = w.spawn_blueprint(0, l.try_blueprint(stem).unwrap()).unwrap();
        put(&mut w, id, 0.0, 0.0, 0.0);
        w.apply_commands(0, &[SimCommand::AttackGround { squad_id: id, x: 0.0, z: 60.0 }]);
        assert!(!matches!(w.squads[&id].order, OrderKind::AttackGround { .. }), "{stem} refuses");
        for _ in 0..15 * SIM_TICK_HZ {
            w.step();
            assert!(w.explosions.is_empty(), "{stem} fires no lone rocket");
        }
    }
}
