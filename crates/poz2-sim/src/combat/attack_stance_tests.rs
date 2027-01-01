//! Attack stances by class of unit: which class a squad is, whose stance it follows, and that
//! the class stances travel with the match.
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::{
    ArmyStatsDb, AttackStance as S, Faction, PlayerState, SIM_TICK_HZ, SimCommand, SimWorld,
    SquadRole, StanceUnitClass as C,
};

fn world(army: Faction) -> SimWorld {
    range_world(&ArmyStatsDb::defaults(), army, 7)
}

fn set_class(w: &mut SimWorld, class: C, stance: Option<S>) {
    w.apply_commands(0, &[SimCommand::SetClassAttackStance { class, stance }]);
}

#[test]
fn every_role_of_every_army_has_its_class() {
    use SquadRole as R;
    for (army, assault_gun, destroyer) in [
        (Faction::Soviet, C::TankDestroyer, C::TankDestroyer), // SU-76M, SU-85
        (Faction::Wehrmacht, C::TankDestroyer, C::Tank),       // StuG III G, Panther
        (Faction::UsForces, C::TankDestroyer, C::TankDestroyer), // M10, M36
        (Faction::Okw, C::TankDestroyer, C::Tank),             // Jagdpanzer IV, Panther G
        (Faction::British, C::LightVehicle, C::TankDestroyer), // AEC, Firefly
    ] {
        let mut w = world(army);
        for (role, class) in [
            (R::Pioneer, C::Infantry),
            (R::LineInfantry, C::Infantry),
            (R::EliteInfantry, C::Infantry),
            (R::Sniper, C::Infantry),
            (R::MachineGun, C::TeamWeapon),
            (R::AtGun, C::TeamWeapon),
            (R::Mortar, C::TeamWeapon),
            (R::ScoutVehicle, C::LightVehicle),
            (R::Halftrack, C::LightVehicle),
            (R::LightTank, C::Tank),
            (R::AssaultGun, assault_gun),
            (R::TankDestroyer, destroyer),
            (R::RocketArtillery, C::IndirectFire),
        ] {
            let id = w.spawn_squad(0, role).unwrap_or_else(|| panic!("{army:?} {role:?}"));
            let sq = &w.squads[&id];
            // What infantry carries makes two classes of it (`weapon_profile_tests`).
            let close = crate::combat::weapon_profile::fights_close_up(sq);
            let class = if class == C::Infantry && close { C::CloseInfantry } else { class };
            assert_eq!(C::of_squad(sq), class, "{army:?} {role:?} {}", sq.display_name);
            // A squad without a blueprint stem is told by its name.
            let mut unnamed = sq.clone();
            unnamed.retail_squad.clear();
            assert_eq!(C::of_squad(&unnamed), class, "{army:?} {role:?} {} by name", sq.display_name);
        }
    }
    let labels: std::collections::BTreeSet<_> = C::ALL.iter().map(|c| c.label()).collect();
    assert_eq!(labels.len(), C::ALL.len());
}

/// The retail squads whose sim role does not tell their class, and the best known of the rest.
#[test]
fn live_retail_units_have_their_class() {
    let Some(l) = live() else { return };
    let classes: [(C, &[&str]); 7] = [
        (C::Infantry, &["conscript_squad_mp", "sniper_team_mp", "ranger_squad_commander_mp", "panzer_grenadier_squad_mp"]),
        (C::CloseInfantry, &["shock_troops_mp", "assault_pioneer_squad_mp", "commando_squad_mp"]),
        (C::TeamWeapon, &[
            "m1910_maxim_heavy_machine_gun_squad_mp", "hm-120_38_mortar_squad_mp", "pak40_75mm_at_gun_squad_mp",
            "m1_75mm_pack_howitzer_squad_mp", "le_ig_18_inf_support_gun_squad_mp",
            "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", "brit_6_pounder_at_gun_squad_mp",
        ]),
        (C::LightVehicle, &[
            "t-70m_mp", "m3a1_scout_car_squad_mp", "scoutcar_sdkfz222_mp", "scout_car_sdkfz221_mp",
            "m5a1_stuart_squad_mp", "m8_greyhound_squad_mp", "panzer_ii_luchs_squad_mp",
            "armored_car_sdkfz_234_squad_mp", "aec_armoured_car_squad_mp", "universal_carrier_squad_mp",
            "sdkfz_251_halftrack_squad_mp",
        ]),
        (C::Tank, &[
            "t_34_76_squad_mp", "is-2_mp", "kv-2_mp", "kv-8_mp", "panzer_iv_squad_mp", "tiger_squad_mp",
            "panther_squad_mp", "panther_ausf_g_squad_mp", "brummbar_squad_mp", "stug_iii_e_commander_squad_mp",
            "hetzer_squad_mp", "ostwind_squad_mp", "m4a3_sherman_squad_mp", "m4a3_76mm_sherman_bulldozer_squad_mp",
            "churchill_avre_squad_mp", "churchill_crocodile_mp", "cromwell_mk4_75mm_squad_mp",
        ]),
        (C::TankDestroyer, &[
            "su-76m_mp", "su-85_mp", "isu-152_mp", "stug_iii_squad_mp", "elefant_tank_destroyer_squad_mp",
            "jagdpanzer_tank_destroyer_squad_mp", "jagdtiger_td_squad_mp", "m10_tank_destroyer_squad_mp",
            "m36_tank_destroyer_squad_mp", "m10_tank_destroyer_squad_british_mp", "sherman_firefly_squad_mp",
        ]),
        (C::IndirectFire, &[
            "katyusha_bm-13n_squad_mp", "m1937_152mm_ml_20_artillery_mp", "panzerwerfer_squad_mp",
            "howitzer_105mm_le_fh18_artillery_mp", "mortar_250_halftrack_squad_mp",
            "sdkfz_251_wurfrahmen_40_halftrack_squad_mp", "t34_calliope_squad_mp", "m7b1_priest_squad_mp",
            "m21_mortar_halftrack_squad_mp", "m8a1_hmc_squad_mp", "sexton_spg_squad_mp",
            "brit_land_mattress_launcher_squad_mp",
        ]),
    ];
    let mut bad = Vec::new();
    for (class, stems) in classes {
        for stem in stems {
            let mut w = range_world(&l.db, Faction::Soviet, 7);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
            let got = C::of_squad(&w.squads[&id]);
            if got != class {
                bad.push(format!("{stem}: {got:?}, not {class:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_squads_stance_beats_its_class_and_its_class_the_players() {
    let mut w = world(Faction::Soviet);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let own = |w: &mut SimWorld, stance| {
        w.apply_commands(0, &[SimCommand::SetSquadAttackStance { squad_id: con, stance }]);
    };
    w.apply_commands(0, &[SimCommand::SetAttackStance { stance: S::NoFowChase }]);
    assert_eq!(w.effective_attack_stance(con), S::NoFowChase);

    set_class(&mut w, C::Infantry, Some(S::StandGround));
    assert_eq!(w.effective_attack_stance(con), S::StandGround);
    assert_eq!(w.effective_attack_stance(mg), S::NoFowChase, "another class");
    assert_eq!(w.effective_attack_stance(foe), S::Classic, "another player");
    assert_eq!(w.effective_class_attack_stance(0, C::Infantry), S::StandGround);
    assert_eq!(w.effective_class_attack_stance(0, C::Tank), S::NoFowChase);
    assert_eq!(w.effective_class_attack_stance(99, C::Tank), S::Classic, "no such player");
    assert!(!w.squad_has_explicit_stance(con));

    // Classic is a choice like any other, for a squad and for a class.
    own(&mut w, Some(S::Classic));
    assert_eq!(w.effective_attack_stance(con), S::Classic);
    assert!(w.squad_has_explicit_stance(con));
    own(&mut w, None);
    assert_eq!(w.effective_attack_stance(con), S::StandGround, "back to its class");
    assert!(!w.squad_has_explicit_stance(con));
    set_class(&mut w, C::Infantry, Some(S::Classic));
    assert_eq!(w.effective_attack_stance(con), S::Classic);
    set_class(&mut w, C::Infantry, None);
    assert_eq!(w.effective_attack_stance(con), S::NoFowChase, "back to its player's");
    assert!(w.players[0].class_attack_stances.is_empty());
}

/// The class stance is the one an attack order follows.
#[test]
fn a_class_told_to_stand_ground_does_not_walk_to_its_target() {
    let walked = |stance: Option<S>| {
        let mut w = world(Faction::Soviet);
        set_class(&mut w, C::Infantry, stance);
        let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, con, 0.0, 0.0, 0.0);
        let gap = w.squads[&con].vet_weapon_range_far() * 1.3;
        put(&mut w, foe, 0.0, gap, 0.0);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: con, target_id: foe }]);
        for _ in 0..4 * SIM_TICK_HZ {
            w.step();
        }
        w.squads[&con].z
    };
    assert!(walked(None) > 1.0);
    assert!(walked(Some(S::StandGround)).abs() < 0.5);
}

#[test]
fn class_stances_are_hashed_saved_and_replayed() {
    let mut w = world(Faction::Soviet);
    let bare = w.state_hash();
    let mut hashes = std::collections::BTreeSet::from([bare]);
    for class in C::ALL {
        for stance in S::ALL {
            set_class(&mut w, class, Some(stance));
            assert!(hashes.insert(w.state_hash()), "{class:?} {stance:?} hashes like another");
        }
        set_class(&mut w, class, None);
        assert_eq!(w.state_hash(), bare, "nothing left of {class:?}");
    }
    let mut other = w.clone();
    set_class(&mut w, C::Tank, Some(S::StandGround));
    other.apply_commands(1, &[SimCommand::SetClassAttackStance {
        class: C::Tank,
        stance: Some(S::StandGround),
    }]);
    assert_ne!(w.state_hash(), other.state_hash(), "whose stance it is counts");

    // A snapshot carries them and plays on the same.
    set_class(&mut w, C::Infantry, Some(S::SmartCloseIn));
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.players[0].class_attack_stances, w.players[0].class_attack_stances);
    for _ in 0..3 * SIM_TICK_HZ {
        assert_eq!(back.state_hash(), w.state_hash());
        w.step();
        back.step();
    }

    // Commands and players survive the text form of replays and saves; an older player has none.
    for stance in [None, Some(S::NoFowChase)] {
        for class in C::ALL {
            let cmd = SimCommand::SetClassAttackStance { class, stance };
            let text = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<SimCommand>(&text).unwrap(), cmd);
        }
    }
    let mut player = serde_json::to_value(&w.players[0]).unwrap();
    let same: PlayerState = serde_json::from_value(player.clone()).unwrap();
    assert_eq!(same.class_attack_stances, w.players[0].class_attack_stances);
    player.as_object_mut().unwrap().remove("class_attack_stances");
    let old: PlayerState = serde_json::from_value(player).unwrap();
    assert!(old.class_attack_stances.is_empty());
}
