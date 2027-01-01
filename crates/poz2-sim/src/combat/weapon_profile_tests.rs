//! Issue #73: which squads are close-quarters infantry by the weapons in their hands, and when
//! they take up that stance.
use super::weapon_profile::*;
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::{
    ArmyStatsDb, AttackStance as S, Faction, SIM_TICK_HZ, SimCommand, SimWorld, SlotWeapon, SquadId, SquadRole,
    StanceUnitClass as C, WeaponStats,
};

/// An automatic weapon that keeps `far` of its accuracy from its middle band on.
fn automatic(like: &WeaponStats, far: f32) -> WeaponStats {
    WeaponStats { rounds_per_burst: 8, acc_near: 0.5, acc_mid: 0.5 * far, acc_far: 0.5 * far, ..like.clone() }
}

fn slot(weapon: WeaponStats, carriers: u32) -> SlotWeapon {
    SlotWeapon {
        upgrade: None,
        commander_upgrade: None,
        mag_remaining: weapon.mag_size.max(1),
        weapon,
        carriers,
        cooldown_secs: 0.0,
        fixed: false,
        item_slots: 0,
    }
}

fn riflemen() -> (SimWorld, SquadId) {
    let mut w = range_world(&ArmyStatsDb::defaults(), Faction::UsForces, 7);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    (w, id)
}

/// Made-up weapons, as a balance pack has them: what they do decides, whatever they are called.
#[test]
fn what_the_weapons_do_decides_not_their_names() {
    let (w, id) = riflemen();
    let stock = w.squads[&id].clone();
    assert!(!fights_close_up(&stock), "{}", stock.weapon.name);
    let with = |weapon: WeaponStats, carriers| {
        let mut sq = stock.clone();
        sq.slot_weapons = vec![slot(weapon, carriers)];
        sq
    };
    let men = stock.max_models;
    let (fades, steady) = (automatic(&stock.weapon, 0.1), automatic(&stock.weapon, 0.9));
    assert!(fights_close_up(&with(fades.clone(), men)) && !fights_close_up(&with(steady, men)));
    // The squad's own gun counts like one from a slot.
    let mut own = stock.clone();
    own.weapon = fades.clone();
    assert!(fights_close_up(&own));
    // One that does not reach men at range at all has to be walked up to them, by whoever has it.
    let short = WeaponStats { range_far: 20.0, ..stock.weapon.clone() };
    assert!(fights_close_up(&with(short, 1)));
    // A launcher that cannot hurt men says nothing.
    let launcher = WeaponStats { range_far: 20.0, damage: 0.0, ..stock.weapon.clone() };
    assert!(!fights_close_up(&with(launcher, 1)));
    // Losses do not turn riflemen with one submachine gun into something else.
    let weak = WeaponStats { damage: stock.weapon.damage * 0.1, ..fades };
    let mut thinned = with(weak, 1);
    let before = fights_close_up(&thinned);
    thinned.models = 1;
    assert_eq!((before, fights_close_up(&thinned)), (false, false));
}

#[test]
fn a_squad_takes_up_the_close_quarters_stance_with_its_weapons() {
    let (mut w, id) = riflemen();
    let set = |w: &mut SimWorld, class, stance| {
        w.apply_commands(0, &[SimCommand::SetClassAttackStance { class, stance }]);
    };
    let own = |w: &mut SimWorld, stance| {
        w.apply_commands(0, &[SimCommand::SetSquadAttackStance { squad_id: id, stance }]);
    };
    let arm = |w: &mut SimWorld, armed: bool| {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.slot_weapons = if armed { vec![slot(automatic(&sq.weapon, 0.1), sq.max_models)] } else { Vec::new() };
    };
    set(&mut w, C::Infantry, Some(S::NoFowChase));
    arm(&mut w, true);
    assert_eq!(C::of_squad(&w.squads[&id]), C::CloseInfantry);
    assert_eq!(w.effective_attack_stance(id), S::NoFowChase, "without a stance of its own: the infantry's");
    set(&mut w, C::CloseInfantry, Some(S::SmartCloseIn));
    assert_eq!(w.effective_attack_stance(id), S::SmartCloseIn);
    arm(&mut w, false);
    assert_eq!(w.effective_attack_stance(id), S::NoFowChase, "and back with the weapons gone");
    assert!(!w.squads[&id].stance_manually_overridden());

    // What the player gave the squad by hand stays, whatever it is armed with.
    own(&mut w, Some(S::StandGround));
    assert!(w.squads[&id].stance_manually_overridden());
    for armed in [true, false, true] {
        arm(&mut w, armed);
        assert_eq!(w.effective_attack_stance(id), S::StandGround);
    }
    own(&mut w, None);
    assert!(!w.squads[&id].stance_manually_overridden());
    assert_eq!(w.effective_attack_stance(id), S::SmartCloseIn, "handed back to the defaults");
}

fn army_of(l: &Live, stem: &str) -> Faction {
    let folder = l.sbps.get(stem).unwrap_or_else(|| panic!("no {stem}")).split('/').nth(3);
    match folder {
        Some("soviet") => Faction::Soviet,
        Some("german") => Faction::Wehrmacht,
        Some("aef") => Faction::UsForces,
        Some("west_german") => Faction::Okw,
        _ => Faction::British,
    }
}

fn fit(w: &mut SimWorld, id: SquadId, up: &str) {
    let spec = w.squad_kit(&w.squads[&id]).and_then(|k| k.upgrade(up)).cloned();
    w.install_kit_upgrade(id, &spec.unwrap_or_else(|| panic!("no such upgrade: {up}")));
}

/// Retail squads, as they are fielded and with the upgrades that change what they are.
#[test]
fn live_retail_squads_are_classed_by_what_they_carry() {
    let Some(l) = live() else { return };
    const CLOSE: &[(&str, &str)] = &[
        ("shock_troops_mp", ""),
        ("assault_grenadier_squad_mp", ""),
        ("assault_pioneer_squad_mp", ""),
        ("pioneer_squad_mp", ""),
        ("sapper_squad_mp", ""),
        ("assault_engineer_squad_mp", ""),
        ("commando_squad_mp", ""),
        ("tommy_squad_assault_mp", ""),
        ("partisans_smg_mp", ""),
        ("urban_assault_panzer_grenadier_squad_mp", ""),
        ("stormtrooper_squad_mp", "stormtrooper_mp40_package_mp"),
        ("conscript_squad_mp", "conscript_assault_package_ingame"),
        ("guards_airbourne_mp", "ppsh-41_sub_airbourne_upgrade_mp"),
        ("volksgrenadier_squad_mp", "volks_cqc_upgrade"),
        ("paratrooper_squad_mp", "paratrooper_thompson_sub_machine_gun_upgrade_mp"),
        ("ranger_squad_commander_mp", "ranger_thompson_sub_machine_gun_upgrade_mp"),
        ("guards_troops_assault_mp", "guards_thompson_sub_machine_gun_upgrade_mp"),
        ("combat_engineer_squad_mp", "engineer_flamethrower_mp"),
        ("pioneer_squad_mp", "pioneer_flamethrower_mp"),
        ("sapper_squad_recovery_mp", "sapper_flamethrower"),
        ("rear_echelon_squad_mp", "riflemen_flamethrower"),
    ];
    const STANDARD: &[(&str, &str)] = &[
        ("conscript_squad_mp", ""),
        ("grenadier_squad_mp", ""),
        ("riflemen_squad_mp", ""),
        ("tommy_squad_mp", ""),
        ("volksgrenadier_squad_mp", ""),
        ("ostruppen_squad_mp", ""),
        ("combat_engineer_squad_mp", ""),
        ("rear_echelon_squad_mp", ""),
        ("penal_battalion_mp", ""),
        ("guards_troops_mp", ""),
        ("paratrooper_squad_mp", ""),
        ("ranger_squad_commander_mp", ""),
        ("stormtrooper_squad_mp", ""),
        ("obersoldaten_squad_mp", ""),
        ("fallschirmjager_squad_mp", ""),
        ("captain_squad_mp", ""),
        ("sniper_team_mp", ""),
        ("grenadier_squad_mp", "grenadier_mg42_lmg_mp"),
        ("grenadier_squad_mp", "grenadier_veteran_squad_leader_mp"),
        // Assault rifles that still do their work at medium range.
        ("panzer_grenadier_squad_mp", ""),
        ("volksgrenadier_squad_mp", "volks_stg44_upgrade"),
        ("obersoldaten_squad_mp", "waffen_infrared_stg44"),
        ("panzer_grenadier_squad_mp", "light_infantry_panzergren_package"),
        ("conscript_squad_mp", "conscript_ptrs_package"),
        ("obersoldaten_squad_mp", "waffen_mg34_lmg_mp"),
        ("paratrooper_squad_mp", "paratrooper_m1919a6_lmg_mp"),
        ("tommy_squad_raid_mp", "vickers_k_lmg_mp"),
    ];
    let mut bad = Vec::new();
    for (want, list) in [(C::CloseInfantry, CLOSE), (C::Infantry, STANDARD)] {
        for &(stem, up) in list {
            let mut w = range_world(&l.db, army_of(&l, stem), 7);
            let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
            if !up.is_empty() {
                fit(&mut w, id, up);
            }
            let sq = &w.squads[&id];
            let (near, far) = (squad_dps_on_foot(sq, PROFILE_CLOSE_M), squad_dps_on_foot(sq, PROFILE_FAR_M));
            let (got, goes_to) = (C::of_squad(sq), smart_standoff(sq));
            println!("{stem:42} {up:50} {got:?} {near:5.1} {far:5.1} {:.2} {goes_to:?}", far / near);
            // One StG 44 left among G43s still has a squad on Smart close-in walk up (BUG-170).
            if got != want || goes_to.is_none() && want == C::CloseInfantry {
                bad.push(format!("{stem} {up}: {got:?}, stands off {goes_to:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Combat Engineers buy their flamethrower in a match: until it is there they are riflemen, from
/// then on they close in, unless they were told something else by hand. Two peers and a saved
/// match agree on all of it.
#[test]
fn live_an_upgrade_changes_the_stance_once_it_is_finished() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 7);
    let ids = [0.0, 20.0].map(|x| spawn(&mut w, &l, 0, "combat_engineer_squad_mp", x, 0.0, 0.0).unwrap());
    let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 30.0, std::f32::consts::PI).unwrap();
    let mut twin = w.clone();
    let [plain, told] = ids;
    let orders = [
        SimCommand::SetClassAttackStance { class: C::CloseInfantry, stance: Some(S::SmartCloseIn) },
        SimCommand::SetSquadAttackStance { squad_id: told, stance: Some(S::StandGround) },
        SimCommand::PurchaseSquadKitUpgrade { squad_id: plain, upgrade_stem: "engineer_flamethrower_mp".into() },
        SimCommand::PurchaseSquadKitUpgrade { squad_id: told, upgrade_stem: "engineer_flamethrower_mp".into() },
    ];
    for w in [&mut w, &mut twin] {
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        w.apply_commands(0, &orders);
    }
    let armed = |w: &SimWorld, id| !w.squads[&id].slot_weapons.is_empty();
    assert_eq!(w.effective_attack_stance(plain), S::Classic, "still paying for it");
    let mut waited = 0;
    while !armed(&w, plain) || !armed(&w, told) {
        assert_eq!(armed(&w, plain), w.effective_attack_stance(plain) == S::SmartCloseIn);
        for w in [&mut w, &mut twin] {
            w.step();
        }
        assert_eq!(w.state_hash(), twin.state_hash());
        waited += 1;
        assert!(waited < 120 * SIM_TICK_HZ, "no flamethrower after two minutes");
        if waited == 8 {
            twin = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
        }
    }
    assert!(waited > 8, "it takes a while");
    assert_eq!(w.effective_attack_stance(plain), S::SmartCloseIn);
    assert_eq!(w.effective_attack_stance(told), S::StandGround, "the player's word stands");

    // The stance is one an attack order follows.
    put(&mut w, plain, 0.0, 0.0, 0.0);
    put(&mut w, foe, 0.0, 30.0, std::f32::consts::PI);
    w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: plain, target_id: foe }]);
    let gap = |w: &SimWorld| crate::dist_sq(w.squads[&plain].x, w.squads[&plain].z, w.squads[&foe].x, w.squads[&foe].z).sqrt();
    let from = gap(&w);
    for _ in 0..12 * SIM_TICK_HZ {
        w.step();
    }
    assert!(gap(&w) < from - 8.0, "from {from} m to {}", gap(&w));
}

/// Two StG 44 among five men make no close-quarters squad of them: they shoot from where they
/// stand, and take up no other stance than they had with their rifles.
#[test]
fn live_volksgrenadiers_keep_their_distance_with_their_assault_rifles() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Okw, 7);
    let id = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let close_in = SimCommand::SetClassAttackStance { class: C::CloseInfantry, stance: Some(S::SmartCloseIn) };
    w.apply_commands(0, &[close_in]);
    for up in ["", "volks_stg44_upgrade"] {
        if !up.is_empty() {
            fit(&mut w, id, up);
            assert!(!w.squads[&id].slot_weapons.is_empty());
        }
        assert_eq!((smart_standoff(&w.squads[&id]), w.effective_attack_stance(id)), (None, S::Classic), "{up}");
    }
}

/// Four men with an StG 44 each on either side of the line, and both well clear of it: a small
/// change to either weapon moves neither over.
#[test]
fn live_the_line_runs_between_the_assault_rifles() {
    let Some(l) = live() else { return };
    let keeps = |stem: &str| {
        let mut w = range_world(&l.db, army_of(&l, stem), 7);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let sq = &w.squads[&id];
        assert!(sq.slot_weapons.is_empty() && sq.weapon.rounds_per_burst > 1, "{stem}: {}", sq.weapon.name);
        squad_dps_on_foot(sq, PROFILE_FAR_M) / squad_dps_on_foot(sq, PROFILE_CLOSE_M)
    };
    let (sturm, grenadiers) = (keeps("assault_pioneer_squad_mp"), keeps("panzer_grenadier_squad_mp"));
    assert!(sturm < 0.75 * CLOSE_GUN_KEEPS && grenadiers > 1.25 * CLOSE_GUN_KEEPS, "{sturm} {grenadiers}");
}
