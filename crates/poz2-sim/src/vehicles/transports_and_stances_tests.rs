//! Milestone 75 lane A: JD's playtest fixes in the sim (BUG-402 to BUG-414). The live tests
//! return early when the install is not mounted.
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::abilities::execution_audit_tests::{army_of, put, range_world, spawn};
use crate::*;

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).ceil() as u32 {
        w.step();
    }
}

// ---- BUG-405: Bolster Squads ----------------------------------------------------------------

/// An Infantry Section or Royal Engineers squad trained after Bolster Squads walks out five
/// strong from the HQ queue; one already fielded gains the free slot; a commander's Tank
/// Hunter section, which retail `tommy_increased_squad_size_mp` does not name, does not.
#[test]
fn live_m75_sections_trained_after_bolster_spawn_five_men() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 75);
    let early = spawn(&mut w, &l, 0, "tommy_squad_mp", 30.0, 0.0, 0.0).unwrap();
    let base = w.squads[&early].max_models;
    assert_eq!(base, 4, "a stock section is four");
    w.players[0].unlocked_platoon_post = true;
    w.apply_commands(
        0,
        &[SimCommand::ResearchBuildingTech {
            tech: BuildingTech::BritishBolsterSquads,
        }],
    );
    steps(&mut w, 31.0);
    assert!(w.has_building_tech(0, BuildingTech::BritishBolsterSquads));
    assert_eq!(w.squads[&early].max_models, 5, "fielded section gains a slot");
    assert_eq!(w.squads[&early].models, 4, "and reinforces into it");
    let before: BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(
        0,
        &[
            SimCommand::Produce {
                role: SquadRole::LineInfantry,
            },
            SimCommand::Produce {
                role: SquadRole::Pioneer,
            },
        ],
    );
    steps(&mut w, 90.0);
    let new: Vec<&Squad> = w
        .squads
        .values()
        .filter(|s| !before.contains(&s.id) && s.owner == 0)
        .collect();
    assert_eq!(new.len(), 2, "a section and a sapper squad");
    for s in new {
        assert!(base_tech::BOLSTER_SQUADS.contains(&s.retail_squad.as_str()), "{}", s.retail_squad);
        assert_eq!((s.models, s.max_models), (5, 5), "{}", s.retail_squad);
        assert_eq!(s.model_hps.len(), 5, "{}", s.retail_squad);
        assert_eq!(s.slot_offsets.len(), 5, "{}", s.retail_squad);
    }
    if let Some(hunter) = spawn(&mut w, &l, 0, "tommy_squad_tank_hunter_mp", -30.0, 0.0, 0.0) {
        let bp = l.blueprint("tommy_squad_tank_hunter_mp");
        assert_eq!(w.squads[&hunter].max_models, bp.models, "not a Bolster squad");
    }
}

/// `(percent_unload_on_death, enable_trigger_attack_in_hold, unload_seconds)` of the
/// first loadout entity of `stem` that has a `hold_ext`.
fn live_hold(l: &crate::combat::veterancy_and_ballistics_tests::Live, stem: &str) -> Option<(f32, bool, f32)> {
    let sbps = l.rgd(l.sbps.get(stem)?);
    let list = sbps.root.get_path(&["squad_loadout_ext", "unit_list"])?.as_table()?.clone();
    for e in &list.entries {
        let Some(t) = e.value.as_table() else { continue };
        let Some(ety) = t.get("type").and_then(RgdValue::as_str) else { continue };
        let Some(ep) = l.ebps.get(&ety.to_ascii_lowercase()) else { continue };
        let body = l.rgd(ep).root;
        let Some(h) = body.get_path(&["hold_ext"]) else { continue };
        let pct = h.as_table()?.get("percent_unload_on_death").and_then(RgdValue::as_f32)?;
        let fire = h
            .as_table()?
            .get("enable_trigger_attack_in_hold")
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        let unload = h.as_table()?.get("unload_seconds").and_then(RgdValue::as_f32).unwrap_or(0.0);
        return Some((pct, fire, unload));
    }
    None
}

/// BUG-410: every kit ability carries its file's `ability_bag/shared_timer` and
/// `shared_timer_player_wide`.
#[test]
fn live_kit_abilities_carry_their_files_shared_timer() {
    let Some(l) = live() else { return };
    let mut files: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !p.starts_with("attrib/abilities/") || !p.ends_with(".rgd") {
            continue;
        }
        let stem = p.rsplit('/').next().unwrap().trim_end_matches(".rgd").to_string();
        let Ok(bytes) = l.vfs.read(p) else { continue };
        let Ok(r) = RgdFile::parse(&bytes) else { continue };
        let of = |k: &str| r.root.get_path(&["ability_bag", k]);
        let timer = of("shared_timer").and_then(RgdValue::as_str).unwrap_or_default();
        let wide = of("shared_timer_player_wide").and_then(RgdValue::as_bool).unwrap_or(false);
        files.insert(stem, (timer.to_string(), wide));
    }
    let mut sharing = 0;
    for (squad, kit) in l.db.squad_kits.iter() {
        for a in &kit.abilities {
            let Some((timer, wide)) = files.get(&a.stem) else { continue };
            assert_eq!((&a.shared_timer, a.shared_timer_player_wide), (timer, *wide), "{squad}: {}", a.stem);
            sharing += usize::from(!timer.is_empty());
        }
    }
    assert!(sharing > 80, "{sharing}");
}

/// Paying for one ability of a shared timer starts the others, and only those: in every army,
/// for every squad with two or more abilities on one timer.
#[test]
fn live_abilities_of_one_timer_recharge_together() {
    let Some(l) = live() else { return };
    let mut checked = 0;
    for (squad, kit) in l.db.squad_kits.iter() {
        let pair = kit.abilities.iter().find(|a| {
            !a.shared_timer.is_empty()
                && !a.shared_timer_player_wide
                && a.recharge_secs > 0.0
                && crate::abilities::squad_kit_actions::toggled_recharge(&a.stem).is_none()
                && kit.abilities.iter().any(|b| b.stem != a.stem && b.shared_timer == a.shared_timer)
        });
        let Some(used) = pair else { continue };
        let army = army_of(&l.db, squad);
        let mut w = range_world(&l.db, army, 7);
        let Some(id) = spawn(&mut w, &l, 0, squad, 0.0, 0.0, 0.0) else { continue };
        assert!(w.pay_kit_ability(id, used), "{squad}: {}", used.stem);
        let cds = &w.m23.squads[&id].ability_cooldowns;
        for a in &kit.abilities {
            let cd = cds.get(&a.stem).copied().unwrap_or(0.0);
            if a.shared_timer == used.shared_timer {
                assert!(cd >= used.recharge_secs, "{squad}: {} at {cd} after {}", a.stem, used.stem);
            } else {
                assert!(cd == 0.0 || w.is_snare_ability(&w.squads[&id], a), "{squad}: {} at {cd} after {}", a.stem, used.stem);
            }
        }
        checked += 1;
    }
    assert!(checked >= 30, "{checked}");
}

/// The plain grenade order puts the grenade it threw and the smoke of its timer on recharge,
/// not a grenade only a commander brings that comes first in the kit.
#[test]
fn live_the_grenade_button_runs_the_timer_of_what_it_threw() {
    let Some(l) = live() else { return };
    for (squad, thrown, smoke) in [
        ("panzer_grenadier_squad_mp", "panzer_grenadier_bundled_grenade_mp", "model_24_smoke_grenade_panzergrenadiers_mp"),
        ("jaeger_officer_squad_mp", "grenadier_rifle_grenade_ability_mp", "model_24_smoke_grenade_command_squad_mp"),
    ] {
        let mut w = range_world(&l.db, Faction::Wehrmacht, 7);
        let id = spawn(&mut w, &l, 0, squad, 0.0, 0.0, 0.0).expect(squad);
        crate::abilities::execution_audit_tests::grant(&mut w, id, &["player:battle_phase_2_mp".to_string()]);
        w.apply_commands(0, &[SimCommand::ThrowGrenade { squad_id: id, x: 0.0, z: 16.0 }]);
        assert!(w.squads[&id].grenade_cd_secs > 0.0, "{squad} threw nothing");
        let cds = &w.m23.squads[&id].ability_cooldowns;
        for stem in [thrown, smoke] {
            assert!(cds.get(stem).is_some_and(|c| *c > 0.0), "{squad}: {stem} ready, {cds:?}");
        }
        assert!(!cds.contains_key("blinding_grenade"), "{squad}: {cds:?}");
        assert!(w.squads[&id].smoke_cd_secs > 0.0, "{squad}");
    }
}

/// A player-wide timer holds back the abilities of other squads that are player-wide too, not
/// the ones that only reuse its name: the Valentine's battery call and a Sexton's own barrages.
#[test]
fn live_a_player_wide_timer_leaves_its_namesakes_alone() {
    let Some(l) = live() else { return };
    let find = |pred: &dyn Fn(&crate::squad_kits::RetailAbilitySpec) -> bool| {
        l.db.squad_kits.iter().find_map(|(s, k)| k.abilities.iter().find(|a| pred(a)).map(|a| (s.clone(), a.clone())))
    };
    let (caller, call) = find(&|a| a.stem == "valentine_artillery_sexton_victor_target_concentration_barrage_mp").unwrap();
    let (gun, own) = find(&|a| a.shared_timer == call.shared_timer && !a.shared_timer_player_wide).unwrap();
    assert!(call.shared_timer_player_wide);
    let mut w = range_world(&l.db, Faction::British, 7);
    let ids = [&caller, &caller, &gun].map(|s| spawn(&mut w, &l, 0, s, 0.0, 0.0, 0.0).unwrap());
    assert!(w.pay_kit_ability(ids[0], &call));
    let cd = |id: SquadId, stem: &str| w.m23.squads.get(&id).and_then(|s| s.ability_cooldowns.get(stem)).copied().unwrap_or(0.0);
    assert!(cd(ids[1], &call.stem) > 0.0, "the other {caller} has to wait");
    assert_eq!(cd(ids[2], &own.stem), 0.0, "{gun}: {}", own.stem);
    assert_eq!(w.squads[&ids[2]].barrage_cd_secs, 0.0, "{gun}");
}

/// A barrage puts the other barrages of its timer, and the plain barrage order, on recharge.
#[test]
fn live_a_barrage_holds_back_the_others_of_its_timer() {
    let Some(l) = live() else { return };
    for (squad, first, other) in [
        ("hm-120_38_mortar_squad_mp", "sync_mortar_barrage_120mm_mp", "mortar_delayed_barrage_120mm_vet_mp"),
        ("m1_75mm_pack_howitzer_squad_mp", "pack_howitzer_75mm_barrage_ability_heat_mp", "pack_howitzer_75mm_barrage_ability_mp"),
    ] {
        let mut w = range_world(&l.db, army_of(&l.db, squad), 7);
        let id = spawn(&mut w, &l, 0, squad, 0.0, 0.0, 0.0).unwrap();
        w.squads.get_mut(&id).unwrap().vet_level = 5;
        w.squads.get_mut(&id).unwrap().vet_xp = 1.0e6;
        steps(&mut w, 4.0);
        w.activate_squad_ability(0, id, first, (0.0, 60.0), None, None);
        steps(&mut w, 12.0);
        let cds = &w.m23.squads[&id].ability_cooldowns;
        assert!(cds.get(first).is_some_and(|c| *c > 0.0), "{squad} never fired: {cds:?}");
        assert!(cds.get(other).is_some_and(|c| *c > 0.0), "{squad}: {other} ready, {cds:?}");
        assert!(w.squads[&id].barrage_cd_secs > 0.0, "{squad}");
    }
}

/// BUG-410: a Commando squad's cover smoke is wound up and thrown (no instant cloud), from
/// the soldier nearest the target, and puts its Gammon bomb on the shared recharge.
#[test]
fn live_m75_smoke_is_thrown_after_a_wind_up_on_the_shared_timer() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 7);
    let c = spawn(&mut w, &l, 0, "commando_squad_mp", 0.0, 0.0, 0.0).unwrap();
    steps(&mut w, 1.0);
    w.apply_commands(0, &[SimCommand::ThrowSmoke { squad_id: c, x: 0.0, z: 15.0 }]);
    let throws = w.m75_smoke_throws();
    assert_eq!(throws.len(), 1, "a canister in hand");
    let near = crate::abilities::grenade_aim::throw_origin(&w.squads[&c], 0.0, 15.0);
    assert_eq!(throws[0].from, near);
    assert!(w.smoke_clouds.is_empty(), "no instant smoke");
    steps(&mut w, crate::abilities::smoke_throws::SMOKE_THROW_WINDUP_SECS * 0.8);
    assert!(w.smoke_clouds.is_empty(), "still winding up");
    steps(&mut w, crate::abilities::smoke_throws::SMOKE_THROW_WINDUP_SECS + crate::abilities::smoke_throws::SMOKE_THROW_FLIGHT_SECS);
    assert!(
        w.smoke_clouds
            .iter()
            .any(|s| crate::dist_sq(s.x, s.z, 0.0, 15.0) < 0.01),
        "smoke on the target"
    );
    let cd = w
        .m23
        .squads
        .get(&c)
        .and_then(|s| s.ability_cooldowns.get("tommy_gammon_bomb_medium_mp"))
        .copied()
        .unwrap_or(0.0);
    assert!(cd > 10.0, "the Gammon bomb shares the smoke's recharge ({cd})");
    assert!(w.squads[&c].grenade_cd_secs > 10.0);
}

/// BUG-410: grenades leave the hand of the soldier nearest the target, and suppressed
/// infantry reach 67% as far.
#[test]
fn live_m75_throws_start_at_the_nearest_soldier_and_shrink_when_suppressed() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 7);
    let t = spawn(&mut w, &l, 0, "tommy_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let sq = w.squads.get_mut(&t).unwrap();
    for (i, o) in sq.slot_offsets.iter_mut().enumerate() {
        *o = (i as f32 * 2.0 - 4.0, 0.0);
    }
    let sq = &w.squads[&t];
    let far_right = crate::abilities::grenade_aim::throw_origin(sq, 40.0, 0.0);
    assert!(far_right.0 > 1.0, "{far_right:?}");
    let far_left = crate::abilities::grenade_aim::throw_origin(sq, -40.0, 0.0);
    assert!(far_left.0 < -3.0, "{far_left:?}");

    let spec = crate::squad_kits::offline_ability_static("tommy_gammon_bomb_heavy_mp")
        .expect("gammon")
        .clone();
    let calm = w.effective_ability(&w.squads[&t], &spec).range_max;
    w.squads.get_mut(&t).unwrap().suppression_status = SuppressionStatus::Suppressed;
    assert_eq!(crate::abilities::grenade_aim::suppressed_range_mult(&w.squads[&t]), 0.67);
    let shaken = w.effective_ability(&w.squads[&t], &spec).range_max;
    assert!((shaken - calm * 0.67).abs() < 0.01, "{calm} -> {shaken}");
}

#[test]
fn live_m75_centaur_twin_polsten_fires_at_the_retail_rate() {
    let Some(l) = live() else { return };
    for dist in [10.0f32, 30.0] {
        let mut w = range_world(&l.db, Faction::British, 7);
        let a = spawn(&mut w, &l, 0, "centaur_aa_mk2_squad_mp", 0.0, 0.0, 0.0).unwrap();
        let b = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, dist, std::f32::consts::PI)
            .unwrap();
        let wpn = &w.squads[&a].weapon;
        assert_eq!(wpn.weapon_stem, "centaur_aa_mk2_twin_polsten_20mm_mp");
        assert!((wpn.burst_duration_secs - 1.0).abs() < 1e-3 && wpn.rounds_per_burst >= 8);
        let mut rounds = 0usize;
        let secs = 60;
        for _ in 0..secs * SIM_TICK_HZ {
            put(&mut w, b, 0.0, dist, std::f32::consts::PI);
            let t = w.squads.get_mut(&b).unwrap();
            (t.hold_fire, t.hp_per_model, t.current_model_hp) = (true, 1e7, 1e7);
            t.model_hps.fill(1e7);
            t.suppression = 0.0;
            w.step();
            rounds += w.last_shots.iter().filter(|s| s.team == 0).count();
        }
        let rate = rounds as f32 / secs as f32;
        // Retail: 8 rounds a 1 s burst, 2.0-2.375 s cooldown, a 4-5 s reload every
        // 6 bursts: about 2 to 3 rounds a second. One event a burst gave 0.3/s.
        assert!((1.6..=3.6).contains(&rate), "{dist} m: {rate:.2} rounds/s");
    }
}

#[test]
fn live_m75_at_guns_ordered_onto_infantry_switch_to_a_tank_in_reach() {
    let Some(l) = live() else { return };
    for (gun, army) in [
        ("pak40_75mm_at_gun_squad_mp", Faction::Wehrmacht),
        ("m1942_zis-3_76mm_at_gun_squad_mp", Faction::Soviet),
        ("brit_6_pounder_at_gun_squad_mp", Faction::British),
    ] {
        let mut w = range_world(&l.db, army, 7);
        let a = spawn(&mut w, &l, 0, gun, 0.0, 0.0, 0.0).expect(gun);
        let (inf, veh) = match w.players[1].faction {
            Faction::Soviet => ("conscript_squad_mp", "t_34_76_squad_mp"),
            Faction::UsForces => ("riflemen_squad_mp", "m4a3_sherman_squad_mp"),
            _ => ("grenadier_squad_mp", "panzer_iv_squad_mp"),
        };
        let i = spawn(&mut w, &l, 1, inf, 3.0, 18.0, std::f32::consts::PI).expect(inf);
        let v = spawn(&mut w, &l, 1, veh, -6.0, 31.0, std::f32::consts::PI).expect(veh);
        assert!(w.squads[&a].prioritize_vehicles, "{gun} starts on Prioritize Vehicles");
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: a, target_id: i }]);
        let mut at = (0, 0);
        for _ in 0..20 * SIM_TICK_HZ {
            for id in [i, v] {
                if let Some(t) = w.squads.get_mut(&id) {
                    t.hold_fire = true;
                    t.model_hps.fill(1e6);
                    t.hp_per_model = 1e6;
                }
            }
            w.step();
            for s in w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon) {
                if s.to.1 > 25.0 { at.1 += 1 } else { at.0 += 1 }
            }
        }
        assert!(at.1 >= 3, "{gun}: {} cannon rounds at the tank", at.1);
        assert_eq!(at.0, 0, "{gun}: the tank in reach beats the ordered infantry");

        // With Prioritize Vehicles off the order is obeyed.
        w.squads.get_mut(&a).unwrap().prioritize_vehicles = false;
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: a, target_id: i }]);
        let mut at = (0, 0);
        for _ in 0..15 * SIM_TICK_HZ {
            w.step();
            for s in w.last_shots.iter().filter(|s| s.team == 0 && s.is_cannon) {
                if s.to.1 > 25.0 { at.1 += 1 } else { at.0 += 1 }
            }
        }
        assert!(at.0 >= 2 && at.1 == 0, "{gun}: free-fire click is obeyed {at:?}");
    }
}

/// BUG-403: the retail holds' rules the sim follows: nobody fires from inside, half the
/// riders (the glider: none) climb out of a wreck, and unloading takes 0.125 s.
#[test]
fn live_m75_transport_holds_carry_the_retail_rider_rules() {
    let Some(l) = live() else { return };
    let mut seen = 0;
    for h in crate::squads::retail_roster_tables::RETAIL_HOLDS {
        let Some((pct, fire, unload)) = live_hold(&l, h.squad) else {
            continue;
        };
        seen += 1;
        assert!(!fire, "{}: enable_trigger_attack_in_hold", h.squad);
        let glider = h.squad == crate::vehicles::transports::GLIDER_SQUAD;
        let want = if glider { 0.0 } else { crate::vehicles::transports::TRANSPORT_UNLOAD_ON_DEATH };
        assert!((pct - want).abs() < 1e-4, "{}: percent_unload_on_death {pct}", h.squad);
        assert_eq!(
            crate::vehicles::transports::riders_surviving_death(h.squad, 4),
            (4.0 * pct).ceil() as u32
        );
        let want = if glider { 0.5 } else { crate::vehicles::transports::HOLD_UNLOAD_SECS };
        assert!((unload - want).abs() < 1e-4, "{}: unload_seconds {unload}", h.squad);
    }
    assert!(seen >= 10, "{seen} holds read");
}

/// BUG-403: a section riding a Universal Carrier does not shoot, and when the carrier dies
/// half of it (rounded up) climbs out of the wreck.
#[test]
fn live_m75_riders_hold_fire_and_half_survive_the_wreck() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 7);
    let uc = spawn(&mut w, &l, 0, "universal_carrier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let tommies = spawn(&mut w, &l, 0, "tommy_squad_mp", 2.0, 0.0, 0.0).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::BoardTransport {
            squad_id: tommies,
            transport_id: uc,
        }],
    );
    steps(&mut w, 4.0);
    assert_eq!(w.squads[&tommies].boarded_in, Some(uc), "section aboard");
    assert!(!crate::vehicles::transports::riders_fire_from_hold(&w.squads[&uc]));
    // Keep the carrier's own Bren quiet; the section must not shoot either.
    w.squads.get_mut(&uc).unwrap().hold_fire = true;
    let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 15.0, std::f32::consts::PI).unwrap();
    let mut rider_shots = 0;
    for _ in 0..8 * SIM_TICK_HZ {
        put(&mut w, uc, 0.0, 0.0, 0.0);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        w.step();
        rider_shots += w
            .last_shots
            .iter()
            .filter(|s| s.team == 0 && s.from.0.abs() < 4.0 && !s.is_cannon)
            .count();
    }
    assert_eq!(rider_shots, 0, "riders fired from the hold");

    let models = w.squads[&tommies].models;
    w.cleanup_dead_squads(vec![uc]);
    let sq = &w.squads[&tommies];
    assert!(sq.boarded_in.is_none());
    assert_eq!(sq.models, models.div_ceil(2), "{models} riders, half climb out");
}

/// BUG-404: the Universal Carrier's Vickers K (retail `tracking/normal` -45..45 off the
/// hull, hardpoint 2) fires only at what is in front of the carrier.
#[test]
fn live_m75_carrier_vickers_k_fires_only_inside_its_hull_arc() {
    let Some(l) = live() else { return };
    let vk = l.rgd("attrib/weapon/british/small_arms/machine_gun/light_machine_gun/vickers_k_universal_carrier.rgd");
    let track = |k: &str| {
        vk.root
            .get_path(&["weapon_bag", "tracking", "normal", k])
            .and_then(RgdValue::as_f32)
    };
    assert_eq!(track("max_left"), Some(-crate::vehicles::universal_carrier::UC_VICKERS_K_HALF_ARC_DEG));
    assert_eq!(track("max_right"), Some(crate::vehicles::universal_carrier::UC_VICKERS_K_HALF_ARC_DEG));

    // `(x, z)` of the foe relative to a carrier facing +z, and whether the Vickers fires.
    for (fx, fz, fires) in [(0.0, -18.0, false), (17.0, 3.0, false), (4.0, 18.0, true)] {
        let mut w = range_world(&l.db, Faction::British, 7);
        let uc = spawn(&mut w, &l, 0, "universal_carrier_squad_mp", 0.0, 0.0, 0.0).unwrap();
        crate::vehicles::universal_carrier::apply_uc_package(w.squads.get_mut(&uc).unwrap(), crate::vehicles::universal_carrier::UC_VICKERS_STEM);
        let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", fx, fz, 0.0).unwrap();
        let mut vickers = 0;
        for _ in 0..10 * SIM_TICK_HZ {
            put(&mut w, uc, 0.0, 0.0, 0.0);
            let t = w.squads.get_mut(&foe).unwrap();
            (t.hold_fire, t.hp_per_model, t.current_model_hp) = (true, 1e7, 1e7);
            t.model_hps.fill(1e7);
            w.step();
            vickers += w
                .last_shots
                .iter()
                .filter(|s| s.team == 0 && s.weapon_stem == crate::vehicles::universal_carrier::UC_VICKERS_K_WEAPON)
                .count();
        }
        assert_eq!(vickers > 0, fires, "foe at ({fx}, {fz}): {vickers} Vickers rounds");
    }
}

/// BUG-407: every retail crew-served squad (an `sbps` with `squad_team_weapon_ext`)
/// fields no weapon pickup slots and picks nothing up,
/// whatever role the sim gives it.
#[test]
fn live_m75_team_weapon_crews_have_no_pickup_slots() {
    let Some(l) = live() else { return };
    let mut stems: Vec<(String, String)> = l
        .sbps
        .iter()
        .filter(|(s, _)| s.ends_with("_mp"))
        .map(|(s, p)| (s.clone(), p.clone()))
        .collect();
    stems.sort();
    let (mut crews, mut checked) = (0, 0);
    let mut bad = Vec::new();
    for (stem, path) in &stems {
        let doc = l.rgd(path);
        if doc.root.get_path(&["squad_team_weapon_ext"]).is_none() {
            continue;
        }
        crews += 1;
        let mut w = range_world(&l.db, Faction::Wehrmacht, 7);
        let Some(id) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0) else {
            continue;
        };
        checked += 1;
        let sq = &w.squads[&id];
        if sq.weapon_slots_max != 0
            || crate::combat::weapon_pickups::can_pick_up_slot_item(sq, SquadUpgrade::Bren)
            || crate::combat::weapon_pickups::can_pick_up_slot_item(sq, SquadUpgrade::Panzerschreck)
        {
            bad.push(format!("{stem} ({:?}, slots {})", sq.role, sq.weapon_slots_max));
        }
    }
    assert!(crews >= 30 && checked >= 15, "{crews} crews, {checked} spawned");
    assert!(bad.is_empty(), "crews with pickup slots: {bad:?}");
}

/// BUG-414: an attack order on a squad already in range is fired from where the squad
/// stands (Classic, the default); Smart close-in walks in, Stand ground never moves.
#[test]
fn live_m75_attack_orders_follow_the_attack_stance() {
    use crate::combat::attack_stance::AttackStance as S;
    let Some(l) = live() else { return };
    let run = |stance: Option<S>, player: S, gap: f32| {
        let mut w = range_world(&l.db, Faction::Soviet, 7);
        let a = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
        let t = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, gap, std::f32::consts::PI).unwrap();
        let range = w.squads[&a].vet_weapon_range_far();
        w.apply_commands(0, &[SimCommand::SetAttackStance { stance: player }]);
        w.apply_commands(0, &[SimCommand::SetSquadAttackStance { squad_id: a, stance }]);
        assert_eq!(w.effective_attack_stance(a), stance.unwrap_or(player));
        w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: a, target_id: t }]);
        for _ in 0..10 * SIM_TICK_HZ {
            put(&mut w, t, 0.0, gap, std::f32::consts::PI);
            let s = w.squads.get_mut(&t).unwrap();
            (s.hold_fire, s.hp_per_model) = (true, 1e7);
            s.model_hps.fill(1e7);
            w.step();
        }
        let s = &w.squads[&a];
        (range, s.z)
    };
    // In range: Classic holds where it stands.
    let (range, _) = run(None, S::Classic, 20.0);
    let gap = range * 0.95;
    let (_, z) = run(None, S::Classic, gap);
    assert!(z.abs() < 0.5, "Classic walked {z:.1} m towards a target in range");
    // The squad's own stance beats its player's.
    let (_, z) = run(Some(S::Classic), S::SmartCloseIn, gap);
    assert!(z.abs() < 0.5, "squad Classic walked {z:.1} m");
    // Smart close-in closes to 90% of range.
    let (_, z) = run(None, S::SmartCloseIn, gap);
    assert!(z > 1.0, "Smart close-in stayed put ({z:.1} m)");
    // Out of range: Classic walks just inside range and stops; Stand ground stays.
    let far = range * 1.4;
    let (_, z) = run(None, S::Classic, far);
    let left = far - z;
    assert!(left <= range && left >= range * 0.85, "Classic stopped {left:.1} m off");
    let (_, z) = run(Some(S::StandGround), S::Classic, far);
    assert!(z.abs() < 0.5, "Stand ground walked {z:.1} m");
}

/// BUG-414: how each stance plays an attack order's gap; no-fog-chase holds on a hidden
/// target, Stand ground always holds.
#[test]
fn m75_stance_gap_rules() {
    use crate::combat::attack_stance::{stance_gap, AttackStance as S};
    let hidden = (40.0, 2.0, 1.0, 2.0, false);
    assert_eq!(stance_gap(S::Classic, hidden).1, 2.0, "Classic chases into the fog");
    assert_eq!(stance_gap(S::NoFowChase, hidden).1, f32::INFINITY);
    assert_eq!(stance_gap(S::NoFowChase, (40.0, 30.0, 0.0, 0.0, true)).1, 30.0);
    assert_eq!(stance_gap(S::StandGround, (40.0, 30.0, 0.0, 0.0, true)).1, f32::INFINITY);
    assert_eq!(S::default(), S::Classic);
    let rules = crate::MatchRules::default();
    assert!(!rules.allow_orders_while_paused);
    let parsed: crate::MatchRules = serde_json::from_str("{}").unwrap();
    assert!(!parsed.allow_orders_while_paused);
}

/// BUG-408: Conscripts recrewing a German MG42 crew it as a Maxim crew: the capturer's crew
/// stem and army, its soldiers' health, its reinforcement price.
#[test]
fn live_m75_a_captured_mg42_is_crewed_by_the_capturer() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 7);
    let con = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    w.dropped_weapons.push(DroppedWeapon {
        id: 555,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x: 3.0,
        z: 0.0,
        hp: 120.0,
        max_hp: 120.0,
        yaw: 0.0,
        display_name: "MG42".into(),
        weapon: None,
        retail_squad: "mg42_heavy_machine_gun_squad_mp".into(),
    });
    w.apply_commands(0, &[SimCommand::RecrewWeapon { squad_id: con, drop_id: 555 }]);
    steps(&mut w, 8.0);
    assert!(w.dropped_weapons.is_empty(), "recrewed");
    let gun = w
        .squads
        .values()
        .find(|s| s.owner == 0 && s.role == SquadRole::MachineGun)
        .expect("crew");
    let crew = w.stats.get_for_faction(Faction::Soviet, SquadRole::MachineGun).clone();
    assert_eq!(gun.origin_faction, Faction::Wehrmacht, "still an MG42");
    assert_eq!(gun.crew_faction, Some(Faction::Soviet));
    assert!(!crew.retail_squad.is_empty());
    assert_eq!(gun.captured_crew_stem.as_deref(), Some(crew.retail_squad.as_str()));
    assert_eq!(gun.crew_stem(), crew.retail_squad);
    assert_eq!(gun.hp_per_model, crew.hp_per_model);
    let (cost, _) = w.reinforce_cost_and_time(Faction::Soviet, gun.id);
    let want = w
        .stats
        .retail_unit_blueprint(&crew.retail_squad)
        .map_or(crew.reinforce_cost_mp, |b| b.reinforce_cost_mp);
    assert!((cost - want).abs() < 0.01, "reinforce {cost} vs the Maxim crew's {want}");

    // An army's own gun is crewed by its own men.
    let mut w = range_world(&l.db, Faction::Wehrmacht, 7);
    let gren = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, 0.0, 0.0).unwrap();
    w.dropped_weapons.push(DroppedWeapon {
        id: 556,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x: 3.0,
        z: 0.0,
        hp: 120.0,
        max_hp: 120.0,
        yaw: 0.0,
        display_name: "MG42".into(),
        weapon: None,
        retail_squad: "mg42_heavy_machine_gun_squad_mp".into(),
    });
    w.apply_commands(0, &[SimCommand::RecrewWeapon { squad_id: gren, drop_id: 556 }]);
    steps(&mut w, 8.0);
    let gun = w.squads.values().find(|s| s.owner == 0 && s.role == SquadRole::MachineGun).unwrap();
    assert_eq!((gun.crew_faction, gun.captured_crew_stem.as_ref()), (None, None));
}

/// BUG-409: the OKW Raketenwerfer garrisons a house; every other AT gun stays out.
#[test]
fn live_m75_only_the_raketenwerfer_garrisons() {
    let Some(l) = live() else { return };
    for (stem, army, enters) in [
        ("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", Faction::Okw, true),
        ("pak40_75mm_at_gun_squad_mp", Faction::Wehrmacht, false),
        ("m1_57mm_at_gun_squad_mp", Faction::UsForces, false),
        ("brit_6_pounder_at_gun_squad_mp", Faction::British, false),
    ] {
        let mut w = range_world(&l.db, army, 7);
        let Some(gun) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0) else {
            panic!("{stem}");
        };
        assert_eq!(w.squads[&gun].role, SquadRole::AtGun, "{stem}");
        w.world_buildings.push(WorldBuilding {
            id: 7001,
            entity_id: 7001,
            x: 0.0,
            z: 10.0,
            radius: 5.0,
            hp: WORLD_BUILDING_HP,
            max_hp: WORLD_BUILDING_MAX_HP,
            destroyed: false,
            num_slots: 6,
            num_squad_slots: 4,
            percent_unload_on_death: 0.0,
            ..Default::default()
        });
        w.apply_commands(0, &[SimCommand::Garrison { squad_id: gun, building_id: 7001 }]);
        steps(&mut w, 20.0);
        assert_eq!(
            w.squads[&gun].garrisoned_in.is_some(),
            enters,
            "{stem} garrisoned: {:?}",
            w.squads[&gun].garrisoned_in
        );
    }
}

/// BUG-411: a squad walks into a finished slit trench, sits in it with all-round cover,
/// fires from it, climbs out on Ungarrison, and survives the trench's destruction.
#[test]
fn live_m75_slit_trenches_take_a_squad() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Wehrmacht, 7);
    let gren = spawn(&mut w, &l, 0, "grenadier_squad_mp", 0.0, -8.0, 0.0).unwrap();
    let did = 9100;
    w.field_defenses.push(FieldDefense {
        id: did,
        owner: 0,
        team: 0,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::SlitTrench,
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        hp: 600.0,
        max_hp: 600.0,
        build_progress: 1.0,
        build_time_secs: 5.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    assert!(w.is_garrisonable_position(did));
    w.apply_commands(0, &[SimCommand::GarrisonFightingPosition { squad_id: gren, defense_id: did }]);
    steps(&mut w, 8.0);
    assert!(w.in_fighting_position(gren), "seated in the trench");
    // All-round heavy cover against fire from behind and from the side.
    for (x, z) in [(0.0, 30.0), (0.0, -30.0), (30.0, 0.0)] {
        assert_eq!(w.effective_cover_against(&w.squads[&gren], x, z).0, CoverLevel::Heavy);
    }
    // It shoots out of the trench at a foe behind it.
    let foe = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, -25.0, 0.0).unwrap();
    let mut shots = 0;
    for _ in 0..8 * SIM_TICK_HZ {
        let f = w.squads.get_mut(&foe).unwrap();
        (f.hold_fire, f.hp_per_model) = (true, 1e7);
        f.model_hps.fill(1e7);
        put(&mut w, foe, 0.0, -25.0, 0.0);
        w.step();
        shots += w.last_shots.iter().filter(|s| s.team == 0).count();
    }
    assert!(shots > 0, "no fire from the trench");
    assert!(w.in_fighting_position(gren), "still seated");
    // Ungarrison climbs out.
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: gren }]);
    steps(&mut w, 3.0);
    assert!(w.fighting_position_of(gren).is_none() && !w.in_fighting_position(gren));
    // Back in, then the trench is destroyed: the squad lives (`percent_unload_on_death` 1).
    w.apply_commands(0, &[SimCommand::GarrisonFightingPosition { squad_id: gren, defense_id: did }]);
    steps(&mut w, 6.0);
    assert!(w.in_fighting_position(gren));
    let models = w.squads[&gren].models;
    if let Some(d) = w.field_defenses.iter_mut().find(|d| d.id == did) {
        d.hp = 0.0;
        d.destroyed = true;
    }
    steps(&mut w, 1.0);
    assert!(w.fighting_position_of(gren).is_none());
    assert_eq!(w.squads[&gren].models, models);
}
