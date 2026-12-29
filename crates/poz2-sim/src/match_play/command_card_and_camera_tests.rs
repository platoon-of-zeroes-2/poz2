//! Milestone 39 lane A: enemy demolition charges (sight, targeting, shooting them off),
//! mines hidden without a sweeper, the 163-squad fixed 4×3 command card, the retail camera,
//! shorter walk-ons on four retail maps, and the AI takeover switch.
//!
//! Live tests skip when no CoH2 install is found.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::abilities::command_card::{
    retail_ui_pos_slot, COMMAND_CARD_HOTKEYS, CommandCardAction, CommandCardActionKind,
};
use crate::abilities::hidden_explosives::{
    retail_demo_charge_profile, RETAIL_DEMO_CHARGE_DETECTION_RADIUS_M,
};
use crate::match_play::ai_takeover::{AI_TAKEOVER_AFK_DEFAULT_SECS, AI_TAKEOVER_AFK_SHORT_SECS};
use crate::match_play::retail_camera::{
    camera_distance_for_fov, EXTENDED_CAMERA_DIST_MAX_M, RETAIL_CAMERA_DIST_MAX_M,
    RETAIL_CAMERA_FOV_DEG, RetailCameraConfig,
};
use crate::movement::battlefield_arrivals::walk_on_outside_m;
use poz2_rgd::RgdValue;
use std::collections::BTreeMap;

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    duel_db(ArmyStatsDb::defaults(), f0, f1)
}

fn duel_db(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 39,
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

/// A squad with no file of its own costs what the army's squad in its role does; one with no
/// price in its file either, half its share of the squad's, between two bounds.
#[test]
fn reinforce_terms_fall_back_to_the_role() {
    let mut db = ArmyStatsDb::defaults();
    let mut price = |cost: f32, squad: f32, models: u32| {
        let bp = &mut db.soviet_conscript;
        (bp.reinforce_cost_mp, bp.cost_mp, bp.models) = (cost, squad, models);
        let terms = db.reinforce_terms(Faction::Soviet, "no_such_squad_mp", SquadRole::LineInfantry);
        assert!(!terms.own);
        assert_eq!(terms.drilled(0.5), terms, "veterancy cuts a squad's own price only");
        terms.manpower
    };
    assert_eq!(price(26.0, 240.0, 6), 26.0);
    assert_eq!(price(0.0, 240.0, 6), 20.0);
    assert_eq!(price(0.0, 600.0, 4), 42.0);
    assert_eq!(price(0.0, 20.0, 4), 18.0);
    assert_eq!(price(0.0, 300.0, 1), 30.0);
    // The squad's own file wins once it is read.
    let stem = db.german_grenadier.retail_squad.clone();
    db.live_squads.insert(stem.clone());
    let own = db.reinforce_terms(Faction::Soviet, &stem, SquadRole::LineInfantry);
    assert!(own.own);
    assert_eq!(own.manpower, db.german_grenadier.reinforce_cost_mp);
    assert_eq!(own.drilled(0.5).manpower, own.manpower * 0.5);
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// A planted, armed, player-triggered charge of `owner` at `(x, z)` from `ability`.
fn plant(w: &mut SimWorld, owner: PlayerId, x: f32, z: f32, ability: &str) -> u32 {
    let id = w.next_fx_id;
    w.next_fx_id += 1;
    let team = w.players[owner as usize].team;
    w.demo_charges.push(DemoCharge {
        id,
        owner,
        team,
        x,
        z,
        fuse_secs: 30.0,
        damage: DEMO_CHARGE_DAMAGE,
        radius: DEMO_CHARGE_RADIUS_M,
        planted_by: 0,
        player_triggered: true,
        arm_secs: 0.0,
        detonating: false,
    });
    w.m39_note_demo_charge(id, ability);
    id
}

fn lay_mine(w: &mut SimWorld, owner: PlayerId, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let (team, faction) = (
        w.players[owner as usize].team,
        w.players[owner as usize].faction,
    );
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team,
        faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: kind.build_secs(),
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

fn charge(w: &SimWorld, id: u32) -> Option<&DemoCharge> {
    w.demo_charges.iter().find(|c| c.id == id)
}

// ---------------------------------------------------------------------------------------
// 1. Enemy demolition charges
// ---------------------------------------------------------------------------------------

#[test]
fn enemy_charges_show_in_sight_only_and_never_under_fog() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    // Far from both HQs (±80, 0): only squads can see it.
    let id = plant(&mut w, 0, 0.0, -70.0, "engineer_demo_mp");
    let c = charge(&w, id).unwrap().clone();
    assert!(
        w.is_demo_charge_visible_to_team(0, &c),
        "its own team always sees it"
    );
    assert!(
        !w.is_demo_charge_visible_to_team(1, &c),
        "under fog of war it is hidden"
    );
    // An enemy squad in sight sees it: no mine sweeper needed.
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -50.0);
    assert!(!w.squads[&gren].has_minesweeper);
    assert!(w.is_demo_charge_visible_to_team(1, &c), "in sight it shows");
    // Out of sight again: hidden again.
    put(&mut w, gren, 0.0, 60.0);
    assert!(!w.is_demo_charge_visible_to_team(1, &c));
    // A charge still being planted shows the same way.
    let planting = DemoCharge {
        arm_secs: 3.0,
        ..c.clone()
    };
    put(&mut w, gren, 0.0, -50.0);
    assert!(w.is_demo_charge_visible_to_team(1, &planting));
}

#[test]
fn mines_stay_hidden_from_enemies_without_a_sweeper_even_in_plain_sight() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -50.0);
    for kind in [
        FieldDefenseKind::LandMine,
        FieldDefenseKind::TellerMine,
        FieldDefenseKind::SMineField,
    ] {
        let id = lay_mine(&mut w, 0, kind, 0.0, -46.0);
        let d = w
            .field_defenses
            .iter()
            .find(|d| d.id == id)
            .unwrap()
            .clone();
        assert!(
            w.is_point_visible_to_team(1, d.x, d.z),
            "the spot is in plain sight"
        );
        assert!(
            !w.is_field_defense_visible_to_team(1, &d),
            "{kind:?}: sight alone shows no mine"
        );
        assert!(
            w.is_field_defense_visible_to_team(0, &d),
            "{kind:?}: its owner sees it"
        );
        w.squads.get_mut(&gren).unwrap().has_minesweeper = true;
        assert!(
            w.is_field_defense_visible_to_team(1, &d),
            "{kind:?}: a sweeper 4 m away finds it"
        );
        put(&mut w, gren, 0.0, -46.0 - MINE_SWEEP_RADIUS - 3.0);
        assert!(
            !w.is_field_defense_visible_to_team(1, &d),
            "{kind:?}: beyond sweep range it hides"
        );
        w.squads.get_mut(&gren).unwrap().has_minesweeper = false;
        put(&mut w, gren, 0.0, -50.0);
    }
    // Sandbags follow plain sight.
    let bags = lay_mine(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, -46.0);
    let d = w
        .field_defenses
        .iter()
        .find(|d| d.id == bags)
        .unwrap()
        .clone();
    assert!(w.is_field_defense_visible_to_team(1, &d));
}

#[test]
fn retail_charge_profiles_follow_the_planting_ability() {
    let eng = retail_demo_charge_profile("engineer_demo_mp");
    assert_eq!(
        (eng.ebps, eng.hp, eng.armor, eng.targetable),
        ("demo_charge_mp", 40.0, 4.0, true)
    );
    let rng = retail_demo_charge_profile("ranger_limited_demo_mp");
    assert_eq!(
        (rng.ebps, rng.armor, rng.targetable),
        ("demo_charge_usf_rangers", 35.0, false)
    );
    let avre = retail_demo_charge_profile("avre_crew_demolition_charge_mp");
    assert_eq!(
        (avre.ebps, avre.armor, avre.targetable),
        ("avre_crew_demo_charge", 1.0, true)
    );
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let id = plant(&mut w, 0, 0.0, -70.0, "engineer_demo_mp");
    assert_eq!(w.demo_charge_hp(id), Some((40.0, 40.0)));
    assert_eq!(w.demo_charge_hp(9999), None);
}

#[test]
fn a_squad_ordered_onto_an_enemy_charge_walks_up_shoots_and_sets_it_off() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let id = plant(&mut w, 0, 0.0, -70.0, "engineer_demo_mp");
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -20.0);
    let range = w.squads[&gren].weapon.range_far;
    assert!(50.0 > range, "starts out of range ({range} m)");
    // In sight (sight radius ~35 m around (0,-20) does not reach -70): refused under fog.
    assert!(!w.is_demo_charge_visible_to_team(1, charge(&w, id).unwrap()));
    w.apply_commands(
        1,
        &[SimCommand::AttackDemoCharge {
            squad_id: gren,
            charge_id: id,
        }],
    );
    assert_eq!(
        w.squads[&gren].order,
        OrderKind::None,
        "refused under fog of war"
    );
    // Walk it closer so it sees the charge, then order the attack.
    put(&mut w, gren, 0.0, -40.0);
    assert!(w.is_demo_charge_visible_to_team(1, charge(&w, id).unwrap()));
    w.apply_commands(
        1,
        &[SimCommand::AttackDemoCharge {
            squad_id: gren,
            charge_id: id,
        }],
    );
    assert_eq!(w.squads[&gren].order, OrderKind::AttackDemoCharge(id));
    let mut went_off = None;
    for t in 0..(40 * SIM_TICK_HZ) {
        w.step();
        if charge(&w, id).is_none() {
            went_off = Some(t);
            break;
        }
    }
    assert!(
        went_off.is_some(),
        "rifle fire set the charge off within 40 s"
    );
    let gs = &w.squads.get(&gren);
    if let Some(g) = gs {
        assert_ne!(
            g.order,
            OrderKind::AttackDemoCharge(id),
            "the order ended with the charge"
        );
        assert!(dist_sq(g.x, g.z, 0.0, -70.0).sqrt() <= g.weapon.range_far.clamp(6.0, 45.0) + 1.0);
    }
}

#[test]
fn a_tank_shell_sets_a_charge_off_at_once() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let id = plant(&mut w, 0, 0.0, -70.0, "engineer_demo_mp");
    let p4 = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, p4, 0.0, -50.0);
    w.squads.get_mut(&p4).unwrap().weapon.acc_near = 1.0;
    w.squads.get_mut(&p4).unwrap().weapon.acc_mid = 1.0;
    w.squads.get_mut(&p4).unwrap().weapon.acc_far = 1.0;
    w.apply_commands(
        1,
        &[SimCommand::AttackDemoCharge {
            squad_id: p4,
            charge_id: id,
        }],
    );
    assert_eq!(w.squads[&p4].order, OrderKind::AttackDemoCharge(id));
    w.step();
    assert!(
        charge(&w, id).is_none_or(|c| c.detonating),
        "one penetrating hit sets it off"
    );
    steps(&mut w, 0.5);
    assert!(charge(&w, id).is_none(), "and it blew up");
}

#[test]
fn ranger_charges_and_own_charges_cannot_be_targeted() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    let ranger = plant(&mut w, 0, 0.0, -70.0, "ranger_limited_demo_mp");
    let own = plant(&mut w, 1, 4.0, -70.0, "engineer_demo_mp");
    let gren = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -45.0);
    for cid in [ranger, own] {
        w.apply_commands(
            1,
            &[SimCommand::AttackDemoCharge {
                squad_id: gren,
                charge_id: cid,
            }],
        );
        assert_eq!(
            w.squads[&gren].order,
            OrderKind::None,
            "charge {cid} refused"
        );
    }
}

#[test]
fn attack_ground_on_a_visible_enemy_charge_shoots_the_charge() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let id = plant(&mut w, 0, 0.0, -70.0, "engineer_demo_mp");
    let p4 = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, p4, 0.0, -45.0);
    w.apply_commands(
        1,
        &[SimCommand::AttackGround {
            squad_id: p4,
            x: 1.0,
            z: -71.0,
        }],
    );
    assert_eq!(w.squads[&p4].order, OrderKind::AttackDemoCharge(id));
    // Further off it stays an Attack Ground.
    w.apply_commands(
        1,
        &[SimCommand::AttackGround {
            squad_id: p4,
            x: 10.0,
            z: -60.0,
        }],
    );
    assert!(matches!(
        w.squads[&p4].order,
        OrderKind::AttackGround { .. }
    ));
}

#[test]
fn charge_damage_is_part_of_the_state_hash() {
    let mut a = duel(Faction::Soviet, Faction::Wehrmacht);
    let id = plant(&mut a, 0, 0.0, -70.0, "engineer_demo_mp");
    let b = a.clone();
    assert_eq!(a.state_hash(), b.state_hash());
    a.m39.demo_charge_damage.insert(id, 5.0);
    assert_ne!(a.state_hash(), b.state_hash());
}

/// Live: every retail demolition-charge entity the charge abilities spawn has the health,
/// armour and targeting [`retail_demo_charge_profile`] gives it.
#[test]
fn live_demo_charge_entities_match_the_retail_health_blocks() {
    let Some(l) = live() else { return };
    for ability in [
        "engineer_demo_mp",
        "combat_engineer_timed_demo_mp",
        "commando_demo_mp",
        "ranger_limited_demo_mp",
        "avre_crew_demolition_charge_mp",
    ] {
        let prof = retail_demo_charge_profile(ability);
        let path = l
            .vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.starts_with("attrib/ebps/") && p.ends_with(&format!("/{}.rgd", prof.ebps)))
            .unwrap_or_else(|| panic!("{} in the archive", prof.ebps));
        let r = l.rgd(&path);
        let f = |k: &[&str]| r.root.get_path(k).and_then(RgdValue::as_f32).unwrap();
        assert_eq!(f(&["health_ext", "hitpoints"]), prof.hp, "{ability}");
        assert_eq!(f(&["health_ext", "armor"]), prof.armor, "{ability}");
        let targeting = r
            .root
            .get_path(&["type_ext", "weapon_targeting"])
            .and_then(RgdValue::as_str)
            .unwrap();
        assert_eq!(
            targeting != "no_targeting",
            prof.targetable,
            "{ability}: {targeting}"
        );
        // The ability spawns that entity.
        let ab = l
            .vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.ends_with(&format!("/{ability}.rgd")))
            .unwrap();
        let text = format!("{:?}", l.rgd(&ab).root);
        assert!(text.contains(prof.ebps), "{ability} spawns {}", prof.ebps);
    }
    // `demo_charge_mp`: a 100-weight detonate critical for every weapon class but flame.
    let r = l.rgd("attrib/ebps/props/demo_charge_mp.rgd");
    let text = format!(
        "{:?}",
        r.root.get_path(&["health_ext", "criticals"]).unwrap()
    );
    assert!(text.contains("detonate_demolition_charge"));
    let det = r
        .root
        .get_path(&["camouflage_ext", "detection_radius"])
        .and_then(RgdValue::as_f32);
    assert_eq!(det, Some(RETAIL_DEMO_CHARGE_DETECTION_RADIUS_M));
}

// ---------------------------------------------------------------------------------------
// 2. The fixed 4×3 command card
// ---------------------------------------------------------------------------------------

fn kind_at(card: &[Option<CommandCardAction>; 12], slot: usize) -> Option<&CommandCardActionKind> {
    card[slot].as_ref().map(|a| &a.kind)
}

#[test]
fn retail_ui_positions_map_onto_the_two_ability_rows() {
    assert_eq!(retail_ui_pos_slot(21), Some(4));
    assert_eq!(retail_ui_pos_slot(24), Some(7));
    assert_eq!(retail_ui_pos_slot(31), Some(8));
    assert_eq!(retail_ui_pos_slot(34), Some(11));
    assert_eq!(retail_ui_pos_slot(11), None, "row 1 holds the core orders");
    assert_eq!(retail_ui_pos_slot(25), None);
    assert_eq!(retail_ui_pos_slot(u32::MAX), None);
    assert_eq!(COMMAND_CARD_HOTKEYS[0..4], ["Q", "W", "E", "R"]);
}

#[test]
fn offline_cards_keep_every_core_button_in_its_slot() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let t34 = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let zis = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    for id in [con, t34, zis, eng] {
        let x = -60.0 + id as f32;
        put(&mut w, id, x, 0.0);
        w.m21.walk_ons.remove(&id);
    }
    let card = w.audit_command_card_slots(con);
    assert_eq!(kind_at(&card, 0), Some(&CommandCardActionKind::AttackMove));
    assert_eq!(kind_at(&card, 1), Some(&CommandCardActionKind::Stop));
    assert_eq!(kind_at(&card, 3), Some(&CommandCardActionKind::Retreat));
    let reinforce = card
        .iter()
        .flatten()
        .find(|a| a.kind == CommandCardActionKind::Reinforce)
        .expect("Conscripts reinforce");
    assert!(!reinforce.enabled);
    assert_eq!(reinforce.disabled_reason, Some("Squad at full strength"));
    assert!(
        card.iter()
            .flatten()
            .any(|a| a.kind == CommandCardActionKind::BuildMenu),
        "Conscripts build"
    );
    assert_eq!(w.command_card_layout(con).1, 0, "nothing overflows");
    // Merge is the retail kit's own button (`merge_ability_mp`, ui_position 23 = D).
    assert!(
        matches!(kind_at(&card, 6), Some(CommandCardActionKind::Ability { stem, .. }) if stem == "merge_ability_mp")
    );
    assert!(
        !card
            .iter()
            .flatten()
            .any(|a| a.kind == CommandCardActionKind::Merge),
        "no second Merge"
    );
    // Commander-only buttons stay off the card (retail `usage_and_display`): the repair kit.
    assert!(!card.iter().flatten().any(|a| matches!(&a.kind, CommandCardActionKind::Ability { stem, .. } if stem.contains("repair"))));
    // Passive abilities are never buttons.
    assert!(!card.iter().flatten().any(|a| matches!(&a.kind, CommandCardActionKind::Ability { stem, .. } if stem.contains("stationary_camouflage"))));
    // A vehicle: Reverse in E, no Retreat (retail withdraw_only), no Reinforce.
    let card = w.audit_command_card_slots(t34);
    assert_eq!(kind_at(&card, 2), Some(&CommandCardActionKind::ReverseMove));
    assert_eq!(kind_at(&card, 3), None);
    assert!(
        !card
            .iter()
            .flatten()
            .any(|a| a.kind == CommandCardActionKind::Reinforce)
    );
    assert!(
        card.iter()
            .flatten()
            .any(|a| a.kind == CommandCardActionKind::AttackGround),
        "tank cannon"
    );
    // A wheeled AT gun: Attack Ground in E, no Retreat.
    let card = w.audit_command_card_slots(zis);
    assert_eq!(
        kind_at(&card, 2),
        Some(&CommandCardActionKind::AttackGround)
    );
    assert_eq!(kind_at(&card, 3), None);
    // Engineers: build menu; slots never collide.
    let card = w.audit_command_card_slots(eng);
    assert!(
        card.iter()
            .flatten()
            .any(|a| a.kind == CommandCardActionKind::BuildMenu)
    );
    for (i, a) in card.iter().enumerate() {
        if let Some(a) = a {
            assert_eq!(a.slot, i);
        }
    }
    // Lose a soldier near the HQ: Reinforce lights up.
    put(&mut w, con, -75.0, 5.0);
    let sq = w.squads.get_mut(&con).unwrap();
    sq.models -= 1;
    sq.model_hps.pop();
    let card = w.audit_command_card_slots(con);
    let r = card
        .iter()
        .flatten()
        .find(|a| a.kind == CommandCardActionKind::Reinforce)
        .unwrap();
    assert!(r.enabled, "{:?}", r.disabled_reason);
    let slot = r.slot;
    // Retreating greys it out without moving it.
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: con }]);
    let card = w.audit_command_card_slots(con);
    let r2 = card[slot].as_ref().unwrap();
    assert_eq!(r2.kind, CommandCardActionKind::Reinforce);
    assert_eq!(r2.disabled_reason, Some("Retreating"));
    assert_eq!(
        card[3].as_ref().unwrap().disabled_reason,
        Some("Already retreating")
    );
}

fn kit_faction(kit: &RetailSquadKit) -> Faction {
    match kit.faction.as_str() {
        "soviet" => Faction::Soviet,
        "german" => Faction::Wehrmacht,
        "aef" => Faction::UsForces,
        "west_german" => Faction::Okw,
        _ => Faction::British,
    }
}

/// Live: all 167 playable squads get a fixed 12-slot card with no overflow, the core row
/// follows the retail rules, and every usable retail ability sits at its own
/// `ui_position` (or, when two share one, in a free ability slot).
#[test]
fn live_all_163_squads_fit_the_fixed_4x3_card() {
    let Some(l) = live() else { return };
    let stems: Vec<String> = {
        let mut v: Vec<String> = l.db.squad_kits.keys().cloned().collect();
        v.sort();
        v
    };
    assert_eq!(stems.len(), 170);
    let mut audited = 0;
    let mut census: BTreeMap<String, usize> = BTreeMap::new();
    let mut moved = Vec::new();
    let mut overflows = Vec::new();
    for stem in &stems {
        let kit = l.db.squad_kits[stem].clone();
        let f = kit_faction(&kit);
        let foe = if f == Faction::Soviet {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let mut w = duel_db(l.db.clone(), f, foe);
        let Some(bp) = l.try_blueprint(stem) else {
            continue;
        };
        let Some(id) = w.spawn_blueprint(0, bp) else {
            continue;
        };
        {
            let sq = w.squads.get_mut(&id).unwrap();
            if sq.retail_squad.is_empty() {
                sq.retail_squad = stem.clone();
            }
        }
        put(&mut w, id, -60.0, 10.0);
        w.m21.walk_ons.remove(&id);
        let sq = w.squads[&id].clone();
        let (card, overflow) = w.command_card_layout(id);
        if overflow > 0 {
            let names: Vec<String> = card
                .iter()
                .flatten()
                .map(|a| match &a.kind {
                    CommandCardActionKind::Ability {
                        stem, ui_pos_raw, ..
                    } => format!(
                        "{}:{stem}@{ui_pos_raw}{}",
                        a.slot,
                        if a.enabled { "" } else { "(x)" }
                    ),
                    k => format!("{}:{k:?}", a.slot),
                })
                .collect();
            overflows.push(format!("{stem} +{overflow}: {names:?}"));
        }
        for (i, a) in card.iter().enumerate() {
            if let Some(a) = a {
                assert_eq!(a.slot, i, "{stem}");
                assert_eq!(a.enabled, a.disabled_reason.is_none(), "{stem}");
                let key = match &a.kind {
                    CommandCardActionKind::Ability { archetype, .. } => {
                        format!("Ability::{archetype:?}")
                    }
                    k => format!("{k:?}"),
                };
                *census.entry(key).or_default() += 1;
            }
        }
        // Core row.
        assert_eq!(
            kind_at(&card, 1),
            Some(&CommandCardActionKind::Stop),
            "{stem}"
        );
        if sq.role.is_vehicle() {
            assert_eq!(
                kind_at(&card, 2),
                Some(&CommandCardActionKind::ReverseMove),
                "{stem}"
            );
            assert_eq!(
                kind_at(&card, 3),
                None,
                "{stem}: vehicles have no Retreat (withdraw_only)"
            );
            assert!(
                !card
                    .iter()
                    .flatten()
                    .any(|a| a.kind == CommandCardActionKind::Reinforce),
                "{stem}"
            );
        } else {
            assert_eq!(
                kind_at(&card, 3).is_some(),
                squad_can_manually_retreat(&sq),
                "{stem}: retreat"
            );
            assert!(
                card.iter()
                    .flatten()
                    .any(|a| a.kind == CommandCardActionKind::Reinforce),
                "{stem}: reinforce"
            );
        }
        // Retail withdraw_only from the archive matches the Retreat slot.
        let sbps = l.rgd(&l.sbps[stem]);
        if let Some(wo) = sbps
            .root
            .get_path(&["squad_retreat_ext", "withdraw_only"])
            .and_then(RgdValue::as_bool)
        {
            assert_eq!(
                kind_at(&card, 3).is_none(),
                wo,
                "{stem}: withdraw_only {wo}"
            );
        }
        // Every kit button at its own retail position unless a rival took it.
        let views = w.squad_retail_abilities(id);
        for v in &views {
            let want = retail_ui_pos_slot(v.spec.ui_pos_raw);
            let at = card.iter().flatten().find(|a| {
                matches!(&a.kind, CommandCardActionKind::Ability { stem: s, .. } if *s == v.spec.stem)
            });
            match (want, at) {
                (Some(slot), Some(a)) if a.slot != slot => {
                    moved.push(format!("{stem}:{}→{}", v.spec.stem, a.slot))
                }
                (Some(_), None) if !w.ability_displayed(&sq, &v.spec) => {
                    *census
                        .entry("hidden (usage_and_display)".into())
                        .or_default() += 1;
                }
                (Some(_), None) if w.ability_waits_for_own_upgrade(&sq, &kit, &v.spec) => {
                    *census
                        .entry("hidden (waits for the squad's own upgrade)".into())
                        .or_default() += 1;
                }
                (Some(_), None) => {
                    // Hidden only as a gated alternative of the button that holds its slot.
                    let holder = card[want.unwrap()].as_ref().expect("a rival holds it");
                    assert!(
                        matches!(holder.kind, CommandCardActionKind::Ability { .. }),
                        "{stem}: {} hidden behind {:?}",
                        v.spec.stem,
                        holder.kind
                    );
                }
                _ => {}
            }
        }
        audited += 1;
    }
    eprintln!("M39 command card: {audited} squads audited, census {census:?}");
    for o in &overflows {
        eprintln!("M39 overflow: {o}");
    }
    assert!(overflows.is_empty(), "{} squads overflow", overflows.len());
    eprintln!(
        "M39 command card: {} buttons moved off a shared retail position: {moved:?}",
        moved.len()
    );
    assert_eq!(audited, 170, "every playable squad fielded");
}

// ---------------------------------------------------------------------------------------
// 3. Retail camera
// ---------------------------------------------------------------------------------------

#[test]
fn camera_lua_parses_and_converts_between_lenses() {
    let text = "DistMin=1\nDistMax=38 --40\nDistMinGround=2.0\nFieldOfView=59.000 --60\nDefaultHeight = 38 --40\nDefaultDeclination = 40 --43\nDefaultAngle = -45\nDeclAbove=80.000000\nDeclBelow=1.000000\n";
    assert_eq!(
        RetailCameraConfig::parse_lua(text),
        Some(RetailCameraConfig::RETAIL)
    );
    assert_eq!(RetailCameraConfig::parse_lua("DistMax=38"), None);
    // 38 m at the retail 59° lens frames what about 52 m does at Bevy's 45° default.
    let at45 = camera_distance_for_fov(RETAIL_CAMERA_DIST_MAX_M, 45.0);
    assert!((at45 - 51.9).abs() < 0.2, "{at45}");
    // The extended ceiling matches the old 92 m at 45°.
    let ext45 = camera_distance_for_fov(EXTENDED_CAMERA_DIST_MAX_M, 45.0);
    assert!((ext45 - 92.0).abs() < 1.5, "{ext45}");
    const { assert!(EXTENDED_CAMERA_DIST_MAX_M > RETAIL_CAMERA_DIST_MAX_M) };
    assert_eq!(camera_distance_for_fov(30.0, RETAIL_CAMERA_FOV_DEG), 30.0);
}

/// Live: the constants are `data/camera.lua` of the installed game.
#[test]
fn live_camera_constants_match_the_archive() {
    let Some(l) = live() else { return };
    let got = RetailCameraConfig::load_from_vfs(&l.vfs).expect("data/camera.lua");
    assert_eq!(got, RetailCameraConfig::RETAIL);
    let src = match &l.vfs.get("data/camera.lua").unwrap().source {
        poz2_vfs::VfsSource::ArchiveEntry { archive, .. } => archive.name.clone(),
        poz2_vfs::VfsSource::LooseFile(p) => p.display().to_string(),
    };
    eprintln!("M39 camera: data/camera.lua from {src}: {got:?}");
    // No camera blueprint lives under attrib/.
    assert!(
        !l.vfs
            .iter()
            .any(|e| e.vfs_path.starts_with("attrib/camera/"))
    );
}

// ---------------------------------------------------------------------------------------
// 4. Off-map walk-ons
// ---------------------------------------------------------------------------------------

/// Seconds for a walk-on to cross the playable edge and to reach `dest` (6 m), and how far
/// out it started.
fn walk_on_times(
    w: &mut SimWorld,
    id: SquadId,
    vehicle: bool,
    dest: (f32, f32),
) -> (f32, f32, f32) {
    if vehicle {
        w.route_offmap_vehicle_arrival(id, 0, dest.0, dest.1);
    } else {
        w.route_offmap_infantry_arrival(id, 0, dest.0, dest.1);
    }
    let bounds = w.playable_bounds();
    let sq = &w.squads[&id];
    let outside = bounds.edges_from(sq.x, sq.z).iter().fold(f32::MIN, |o, e| o.max(-e.0));
    let (mut cross, mut arrive) = (f32::NAN, f32::NAN);
    for t in 1..=(90 * SIM_TICK_HZ) {
        w.step();
        let Some(sq) = w.squads.get(&id) else { break };
        let secs = t as f32 * SIM_DT;
        if cross.is_nan() && bounds.contains(sq.x, sq.z) {
            cross = secs;
        }
        if dist_sq(sq.x, sq.z, dest.0, dest.1) <= 6.0 * 6.0 {
            arrive = secs;
            break;
        }
    }
    (outside, cross, arrive)
}

#[test]
fn walk_ons_start_just_outside_and_cross_in_within_about_3_s() {
    assert_eq!(walk_on_outside_m(3.0), 9.0);
    assert_eq!(walk_on_outside_m(1.0), 6.0);
    assert_eq!(walk_on_outside_m(7.0), 10.0);
    for (role, vehicle) in [
        (SquadRole::LineInfantry, false),
        (SquadRole::LightTank, true),
    ] {
        let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
        let id = w.spawn_squad(0, role).unwrap();
        let (outside, cross, _) = walk_on_times(&mut w, id, vehicle, (-60.0, 0.0));
        assert!(outside > 0.0, "{role:?} never pops in inside the map");
        assert!(
            outside <= crate::movement::battlefield_arrivals::WALK_ON_MAX_OUTSIDE_M + 0.5,
            "{role:?}: {outside} m out"
        );
        assert!(cross <= 3.6, "{role:?}: crossed in after {cross} s");
    }
}

/// Live: walk-on times on Langres, Minsk Pocket, Red Ball Express and City 17, before (the
/// old `speed * 4.5`, up to 16 m) and after (`speed * 3`, up to 10 m).
#[test]
fn live_walk_on_times_on_four_retail_maps() {
    let Some(l) = live() else { return };
    let maps = [
        "(2-4)_langres/langres",
        "2p_minsk_pocket_frontline",
        "8p_redball_express/8p_redball_express",
        "8p_coh2_city_17_spring_frontline",
    ];
    let mut rows = Vec::new();
    for query in maps {
        let Ok(map) = ScenarioMap::load_from_vfs(&l.vfs, query) else {
            panic!("{query} loads");
        };
        for (stem, vehicle) in [
            ("conscript_squad_mp", false),
            ("t_34_76_squad_mp", true),
            ("panzer_iv_squad_mp", true),
        ] {
            let mut w = SimWorld::from_map_with_setup(
                map.clone(),
                l.db.clone(),
                &MatchSetup {
                    seed: 39,
                    players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
                },
            );
            let Some(bp) = l.try_blueprint(stem) else {
                continue;
            };
            let Some(id) = w.spawn_blueprint(0, bp) else {
                continue;
            };
            let speed = w.squads[&id].speed;
            let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
            let (ex, ez) = w.offmap_entry_point(0);
            let rally = w.default_call_in_rally(0, vehicle);
            // Milestone 40: a retail `map_entry_point` inside the border (City 17, eastern
            // Langres) is where retail units appear, so those walk on from just behind it.
            let authored = w.is_authored_entry_point(ex, ez);
            let (outside, cross, arrive) = walk_on_times(&mut w, id, vehicle, rally);
            let before_out = (speed * 4.5).clamp(6.0, 16.0);
            assert!(
                outside > 0.0 || authored,
                "{query} {stem}: spawned inside the playable map"
            );
            assert!(cross <= 4.0, "{query} {stem}: {cross} s to cross in");
            rows.push(format!(
                "{query} {stem} speed {speed:.1}: HQ ({hx:.0},{hz:.0}) {:.0} m from its nearest edge; entry→HQ {:.0} m; out {outside:.1} m (was {before_out:.1}); edge in {cross:.1} s (was ~{:.1} s); at rally {arrive:.1} s ({:.0} m from entry)",
                w.playable_bounds().edges_from(hx, hz).iter().fold(f32::MAX, |d, e| d.min(e.0)),
                dist_sq(ex, ez, hx, hz).sqrt(),
                before_out / speed.max(2.0),
                dist_sq(ex, ez, rally.0, rally.1).sqrt(),
            ));
        }
    }
    for r in &rows {
        eprintln!("M39 walk-on: {r}");
    }
    assert!(rows.len() >= 8, "{rows:?}");
}

// ---------------------------------------------------------------------------------------
// 5. AI takeover
// ---------------------------------------------------------------------------------------

#[test]
fn ai_takeover_toggles_per_player_and_is_part_of_the_lockstep_state() {
    let mut a = duel(Faction::Soviet, Faction::Wehrmacht);
    let b = a.clone();
    assert!(!a.is_ai_takeover(0));
    a.apply_commands(0, &[SimCommand::SetAiTakeover { enabled: true }]);
    assert!(a.players[0].ai_takeover && !a.players[1].ai_takeover);
    assert_eq!(a.ai_takeover_players(), vec![0]);
    assert_ne!(
        a.state_hash(),
        b.state_hash(),
        "a toggle changes the lockstep hash"
    );
    a.apply_commands(0, &[SimCommand::SetAiTakeover { enabled: false }]);
    assert!(!a.is_ai_takeover(0));
    assert_eq!(a.state_hash(), b.state_hash());
    // Same commands, same state on two peers.
    let mut p = duel(Faction::Soviet, Faction::Wehrmacht);
    let mut q = duel(Faction::Soviet, Faction::Wehrmacht);
    for w in [&mut p, &mut q] {
        w.apply_commands(1, &[SimCommand::SetAiTakeover { enabled: true }]);
        steps(w, 2.0);
    }
    assert_eq!(p.state_hash(), q.state_hash());
    assert!(p.is_ai_takeover(1));
}

#[test]
fn ai_takeover_serializes_and_old_saves_default_to_off() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.set_ai_takeover(1, true);
    let json = serde_json::to_string(&w.players[1]).unwrap();
    let back: PlayerState = serde_json::from_str(&json).unwrap();
    assert!(back.ai_takeover);
    let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
    v.as_object_mut().unwrap().remove("ai_takeover");
    let old: PlayerState = serde_json::from_value(v).unwrap();
    assert!(!old.ai_takeover);
    let cmd = SimCommand::SetAiTakeover { enabled: true };
    let rt: SimCommand = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
    assert_eq!(rt, cmd);
    assert!(!cmd.is_manual_gameplay());
    assert!(SimCommand::Stop { squad_id: 1 }.is_manual_gameplay());
    assert_eq!(cmd.squad_id(), None);
    assert_eq!(
        (AI_TAKEOVER_AFK_DEFAULT_SECS, AI_TAKEOVER_AFK_SHORT_SECS),
        (60.0, 30.0)
    );
}
