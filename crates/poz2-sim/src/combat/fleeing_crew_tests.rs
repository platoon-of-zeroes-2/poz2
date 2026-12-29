//! Crew losses at a team weapon: who keeps the gun, who runs, and what becomes of him.

use super::fleeing_crew::*;
use crate::*;

/// Every team weapon a player can field, and the men retail `role_list` cannot do without.
const CREWS: &[(Faction, &str, u32)] = &[
    (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp", 1),
    (Faction::Okw, "mg34_heavy_machine_gun_squad_mp", 1),
    (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp", 1),
    (Faction::Soviet, "dshk_38_hmg_squad_mp", 1),
    (Faction::UsForces, "m2hb_50cal_hmg_squad_mp", 1),
    (Faction::British, "british_machine_gun_squad_mp", 1),
    (Faction::Soviet, "hm-120_38_mortar_squad_mp", 1),
    (Faction::Soviet, "m1942_zis-3_76mm_at_gun_squad_mp", 2),
    (Faction::Soviet, "m1937_53-k_45mm_at_gun_squad_mp", 2),
    (Faction::Wehrmacht, "pak40_75mm_at_gun_squad_mp", 2),
    (Faction::Wehrmacht, "pak43_88mm_at_gun_squad_mp", 2),
    (Faction::Okw, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", 2),
    (Faction::UsForces, "m1_57mm_at_gun_squad_mp", 2),
    (Faction::British, "brit_6_pounder_at_gun_squad_mp", 2),
    (Faction::Soviet, "pm-82_41_mortar_squad_mp", 2),
    (Faction::Wehrmacht, "mortar_team_81mm_mp", 2),
    (Faction::UsForces, "m1_81mm_mortar_squad_mp", 2),
    (Faction::UsForces, "m2_60mm_mortar_squad_mp", 2),
    (Faction::Okw, "le_ig_18_inf_support_gun_squad_mp", 2),
    (Faction::British, "brit_land_mattress_launcher_squad_mp", 2),
    (Faction::British, "brit_25_pounder_howitzer_squad_temp_mp", 2),
    (Faction::Wehrmacht, "howitzer_105mm_le_fh18_artillery_mp", 2),
    (Faction::Soviet, "m1937_152mm_ml_20_artillery_mp", 2),
    (Faction::UsForces, "m1_75mm_pack_howitzer_squad_mp", 3),
    (Faction::Soviet, "m1931_203mm_b-4_howitzer_artillery_mp", 3),
    (Faction::Soviet, "m1931_203mm_b-4_howitzer_artillery_commander_mp", 3),
];

/// `role_list` decides, whatever role the sim files the gun under.
#[test]
fn every_gun_needs_its_retail_crew() {
    for &(_, stem, men) in CREWS {
        let hmg = stem.contains("machine_gun") || stem.contains("hmg");
        let role = if hmg { SquadRole::MachineGun } else { SquadRole::Mortar };
        assert_eq!(required_crew_of(stem, role, !hmg), men, "{stem}");
    }
}

/// The table is the archive's: the `required true` seats of each squad's gun.
#[test]
fn live_required_crew_matches_the_role_lists() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    // The gun is one of the squad's loadout entities: the one with a `team_weapon_ext`.
    fn required(t: &poz2_rgd::RgdTable) -> u32 {
        t.entries
            .iter()
            .filter_map(|e| e.value.as_table())
            .filter(|r| r.get("required").and_then(|v| v.as_bool()) == Some(true))
            .count() as u32
    }
    let mut checked = 0;
    let mut bad = Vec::new();
    for &(_, stem, men) in CREWS {
        let Some(path) = l.sbps.get(stem) else {
            bad.push(format!("{stem}: no sbps"));
            continue;
        };
        let bytes = l.vfs.read(path).unwrap();
        // Every entity the squad file names.
        let gun = l.ebps.iter().find_map(|(ebp, p)| {
            let named = bytes.windows(ebp.len()).any(|w| w == ebp.as_bytes());
            if !named || !ebp.ends_with("_mp") {
                return None;
            }
            let rgd = l.rgd(p);
            let roles = rgd.root.get_path(&["team_weapon_ext", "role_list"])?.as_table()?;
            let n = required(roles);
            (n > 0).then_some(n)
        });
        checked += 1;
        if gun != Some(men) {
            bad.push(format!("{stem}: table {men}, archive {gun:?}"));
        }
    }
    assert!(bad.is_empty(), "{checked} checked: {bad:#?}");
}

fn field() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 32,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.continue_after_victory = true;
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w.squads.clear();
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    w
}

/// A set-up crew of `stem` with `men` of its soldiers left.
fn crew(w: &mut SimWorld, owner: PlayerId, stem: &str, men: u32, x: f32, z: f32) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .cloned()
        .or_else(|| roster_unit(stem).map(|u| w.stats.roster_blueprint(u)))
        .unwrap_or_else(|| panic!("{stem}"));
    let id = w.spawn_blueprint(owner, bp).expect(stem);
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = stem.to_string();
    sq.setup_progress = 1.0;
    sq.models = men;
    sq.model_hps.truncate(men as usize);
    id
}

fn keeps_its_gun(stem: &str, men: u32) -> bool {
    let mut w = field();
    let id = crew(&mut w, 0, stem, men, 0.0, 0.0);
    w.step();
    let kept = w.squads.contains_key(&id);
    assert_eq!(w.dropped_weapons.len(), usize::from(!kept), "{stem}");
    assert_eq!(w.fleeing_crew.len(), if kept { 0 } else { men as usize }, "{stem}");
    kept
}

#[test]
fn one_man_keeps_a_machine_gun_and_the_120mm_mortar() {
    for stem in [
        "m1910_maxim_heavy_machine_gun_squad_mp",
        "mg42_heavy_machine_gun_squad_mp",
        "mg34_heavy_machine_gun_squad_mp",
        "m2hb_50cal_hmg_squad_mp",
        "british_machine_gun_squad_mp",
        "hm-120_38_mortar_squad_mp",
    ] {
        assert!(keeps_its_gun(stem, 1), "{stem}");
    }
}

#[test]
fn one_man_leaves_an_at_gun_and_a_light_mortar() {
    for stem in [
        "m1942_zis-3_76mm_at_gun_squad_mp",
        "pak40_75mm_at_gun_squad_mp",
        "pm-82_41_mortar_squad_mp",
        "mortar_team_81mm_mp",
        "le_ig_18_inf_support_gun_squad_mp",
    ] {
        assert!(keeps_its_gun(stem, 2), "{stem} with two");
        assert!(!keeps_its_gun(stem, 1), "{stem} alone");
    }
}

#[test]
fn two_men_leave_a_pack_howitzer_and_a_b4() {
    for stem in [
        "m1_75mm_pack_howitzer_squad_mp",
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
    ] {
        assert!(keeps_its_gun(stem, 3), "{stem} with three");
        assert!(!keeps_its_gun(stem, 2), "{stem} with two");
    }
}

/// A one-man Maxim goes on shooting.
#[test]
fn the_last_gunner_still_fires() {
    let mut w = field();
    let mg = crew(&mut w, 0, "m1910_maxim_heavy_machine_gun_squad_mp", 1, 0.0, 0.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, foe, 0.0, 15.0);
    let sq = w.squads.get_mut(&foe).unwrap();
    sq.hold_fire = true;
    sq.hp_per_model = 4000.0;
    sq.model_hps.iter_mut().for_each(|h| *h = 4000.0);
    let hp0: f32 = w.squads[&foe].model_hps.iter().sum();
    for _ in 0..10 * SIM_TICK_HZ {
        w.step();
    }
    assert!(w.squads.contains_key(&mg));
    assert!(w.squads[&foe].model_hps.iter().sum::<f32>() < hp0, "the gunner fires");
}

/// He makes for the side of the map he is nearest to, not for his own base.
#[test]
fn a_crewman_runs_for_the_nearest_border() {
    let probe = field();
    let (hw, hh) = probe.playable_half_extents();
    for (x, z, side) in [
        (hw - 20.0, 0.0, (hw, f32::NAN)),
        (-hw + 20.0, 0.0, (-hw, f32::NAN)),
        (0.0, hh - 20.0, (f32::NAN, hh)),
        (0.0, -hh + 20.0, (f32::NAN, -hh)),
    ] {
        let mut w = field();
        crew(&mut w, 0, "pm-82_41_mortar_squad_mp", 1, x, z);
        w.step();
        let c = w.fleeing_crew[0].clone();
        if side.0.is_finite() {
            assert_eq!(c.exit_x, side.0, "from ({x}, {z})");
        } else {
            assert_eq!(c.exit_z, side.1, "from ({x}, {z})");
        }
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
            assert!(w.last_fleeing_crew_deaths.is_empty());
        }
        assert!(w.fleeing_crew.is_empty(), "20 m in 12 s: off the map");
        assert!(w.fleeing_crew_vitals.is_empty());
    }
}

/// Riflemen shoot him down, and the kill and its experience are theirs.
#[test]
fn the_enemy_shoots_a_fleeing_crewman() {
    let mut w = field();
    crew(&mut w, 0, "pm-82_41_mortar_squad_mp", 1, 0.0, 0.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, foe, 0.0, 10.0);
    // Down to his last ten hit points, so he does not outrun them.
    w.squads.values_mut().find(|s| s.owner == 0).unwrap().model_hps[0] = 10.0;
    let xp0 = w.squads[&foe].vet_xp;
    let killed0 = w.match_stats.players[1].units_killed;
    let mut died = false;
    w.step();
    assert_eq!(w.fleeing_crew.len() + w.last_fleeing_crew_deaths.len(), 1);
    let id = w.fleeing_crew.first().map(|c| c.id).expect("runs for it");
    assert!(w.fleeing_crewman_hp(id) <= 10.0);
    for _ in 0..8 * SIM_TICK_HZ {
        w.step();
        died |= !w.last_fleeing_crew_deaths.is_empty();
    }
    assert!(died, "shot down, not away");
    assert!(w.fleeing_crew.is_empty() && w.fleeing_crew_vitals.is_empty());
    assert_eq!(w.fleeing_crewman_hp(id), 0.0);
    assert_eq!(w.match_stats.players[1].units_killed, killed0 + 1);
    assert!(w.squads[&foe].vet_xp > xp0);
    assert_eq!(w.squads[&foe].infantry_kills, 1);
}

/// His own side never fires on him, and a shell among fleeing men hurts them too.
#[test]
fn friends_spare_him_and_shells_do_not() {
    let mut w = field();
    crew(&mut w, 0, "pm-82_41_mortar_squad_mp", 1, 0.0, 0.0);
    let friend = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    gameplay_tests::place(&mut w, friend, 0.0, 6.0);
    for _ in 0..3 * SIM_TICK_HZ {
        w.step();
    }
    let c = w.fleeing_crew[0].clone();
    let hp = w.fleeing_crewman_hp(c.id);
    assert_eq!(hp, w.squads[&friend].hp_per_model.min(hp), "untouched");
    let profile = stats::AoeProfile::default();
    w.blast_fleeing_crew((c.x, c.z), 5.0, 500.0, &profile, Some(0), None);
    assert_eq!(w.fleeing_crewman_hp(c.id), hp, "his own side's shell");
    w.blast_fleeing_crew((c.x, c.z), 5.0, 500.0, &profile, Some(1), None);
    assert!(w.fleeing_crew.is_empty(), "the enemy's");
}

/// His team sees a few metres round him while he runs, and nothing once he is gone.
#[test]
fn a_fleeing_crewman_sees_a_little_way() {
    let mut w = field();
    crew(&mut w, 0, "pm-82_41_mortar_squad_mp", 1, 0.0, 0.0);
    w.step();
    // The gun crew's own last look round fades first.
    w.fow_lingers.clear();
    let c = w.fleeing_crew[0].clone();
    let near = (c.x + FLEEING_CREW_SIGHT_M - 1.0, c.z);
    let far = (c.x + FLEEING_CREW_SIGHT_M + 2.0, c.z);
    assert!((6.0..=8.0).contains(&FLEEING_CREW_SIGHT_M));
    assert!(w.is_point_visible_to_team(0, near.0, near.1));
    assert!(!w.is_point_visible_to_team(0, far.0, far.1));
    assert!(!w.is_point_visible_to_team(1, near.0, near.1));
    assert!(w.team_sight_circles(0).iter().any(|s| (s.x, s.z) == (c.x, c.z)));
    w.hurt_fleeing_crewman(c.id, 1000.0, None);
    assert!(!w.is_point_visible_to_team(0, near.0, near.1));
}

/// The Land Mattress is a rocket launcher to the sim and a crewed gun to its crew: with the
/// live crew of four it is left at one man, and lies there to be crewed again.
#[test]
fn a_land_mattress_is_left_like_any_gun() {
    let stem = "brit_land_mattress_launcher_squad_mp";
    for (men, kept) in [(2, true), (1, false)] {
        let mut w = field();
        let mut bp = w.stats.retail_unit_blueprint(stem).unwrap().clone();
        bp.models = 4;
        let id = w.spawn_blueprint(0, bp).unwrap();
        gameplay_tests::place(&mut w, id, 0.0, 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = stem.into();
        sq.models = men;
        sq.model_hps.truncate(men as usize);
        w.step();
        assert_eq!(w.squads.contains_key(&id), kept, "{men} men");
        assert_eq!(w.dropped_weapons.iter().any(|d| d.retail_squad == stem), !kept);
        assert!(w.wrecks.is_empty(), "no wreck");
    }
}

/// Two men cannot serve a pack howitzer, so they do not sit down at one.
#[test]
fn too_few_men_do_not_recrew_a_gun() {
    for (men, crewed) in [(2, false), (3, true)] {
        let mut w = field();
        crew(&mut w, 1, "m1_75mm_pack_howitzer_squad_mp", 2, 3.0, 0.0);
        w.step();
        let drop_id = w.dropped_weapons[0].id;
        let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, con, 0.0, 0.0);
        let sq = w.squads.get_mut(&con).unwrap();
        sq.models = men;
        sq.model_hps.truncate(men as usize);
        w.apply_commands(0, &[SimCommand::RecrewWeapon { squad_id: con, drop_id }]);
        for _ in 0..4 * SIM_TICK_HZ {
            w.step();
        }
        assert_eq!(w.dropped_weapons.is_empty(), crewed, "{men} men");
    }
}

/// Issue #13: the HM-38 lays, lobs and scatters like every mortar when told to shell a spot,
/// from its button to the crater, and refuses one inside its 25 m minimum.
#[test]
fn the_120mm_mortar_shells_the_ground_it_is_told_to() {
    let stem = "hm-120_38_mortar_squad_mp";
    let mut w = field();
    let m = crew(&mut w, 0, stem, 5, 0.0, 0.0);
    assert_eq!(w.squads[&m].role, SquadRole::Mortar);
    assert!(squad_can_attack_ground(&w.squads[&m]));
    let order = |x: f32, z: f32| SimCommand::AttackGround { squad_id: m, x, z };
    w.apply_commands(0, &[order(0.0, 50.0)]);
    let mut bursts = Vec::new();
    let mut seen = 0;
    for _ in 0..60 * SIM_TICK_HZ {
        w.step();
        let new: Vec<_> = w.grenades.iter().filter(|g| g.source_mortar && g.id >= seen).collect();
        bursts.extend(new.iter().map(|g| (g.target_x, g.target_z)));
        seen = new.iter().map(|g| g.id + 1).max().unwrap_or(seen);
    }
    assert!(matches!(w.squads[&m].order, OrderKind::AttackGround { .. }), "it keeps at it");
    assert!((3..=8).contains(&bursts.len()), "one shell every 8 to 13 s: {bursts:?}");
    assert!(
        bursts.iter().all(|b| dist_sq(b.0, b.1, 0.0, 50.0) < 15.0 * 15.0),
        "near the spot: {bursts:?}"
    );
    assert!(bursts.windows(2).any(|b| b[0] != b[1]), "scattered: {bursts:?}");

    // Inside the minimum range: no order and no shell.
    let mut w = field();
    let m = crew(&mut w, 0, stem, 5, 0.0, 0.0);
    w.apply_commands(0, &[SimCommand::AttackGround { squad_id: m, x: 0.0, z: 15.0 }]);
    for _ in 0..15 * SIM_TICK_HZ {
        w.step();
        assert!(w.grenades.is_empty());
    }
    assert!(!matches!(w.squads[&m].order, OrderKind::AttackGround { .. }));

    // A machine gun still may not.
    let mg = crew(&mut w, 0, "m1910_maxim_heavy_machine_gun_squad_mp", 6, 20.0, 0.0);
    assert!(!squad_can_attack_ground(&w.squads[&mg]));
}
