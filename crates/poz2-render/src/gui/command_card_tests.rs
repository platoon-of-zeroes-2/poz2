//! Command card and unit card regressions: the
//! counter-battery tile (R1, BUG-109), the British HQ card (R2, BUG-146), out-of-supply
//! upgrades (R3, BUG-115 / BUG-151), the passenger line (R4, BUG-148), retail training
//! times (R13, BUG-145) and the white-phosphorus weapons-off badge (R12, BUG-070).

use crate::ui_button::Button;
use super::bunker_card_tests::{hud_app, world};
use super::m9_w3_lane_b_hud_tests::world_with_faction;
use super::*;
use poz2_sim::{BaseArtilleryMode, UpgradeLockReason};

fn platoon_post() -> BuildingKind {
    poz2_sim::BaseModuleKind::BritishPlatoonPost.building().expect("the post is a building")
}

// ---------------------------------------------------------------- R1 (BUG-109)

#[test]
fn m58_r1_counter_battery_tile_hides_without_the_commander_passive() {
    let w = world_with_faction(Faction::British);
    let post = platoon_post();
    assert!(!w.base_artillery_unlocked(0, BaseArtilleryMode::CounterBattery));
    assert!(
        !base_artillery_mode_shown(&w, 0, BaseArtilleryMode::CounterBattery, Faction::British, true, post),
        "no retail commander lists the passive: the sim refuses every counter-battery order"
    );
    // The card rule itself still places the tile, so a commander with the passive gets it.
    assert!(base_artillery_tile_shown(Faction::British, true, post));
    // High explosive is not gated on a commander.
    assert!(base_artillery_mode_shown(&w, 0, BaseArtilleryMode::HighExplosive, Faction::British, true, post));
    assert!(!base_artillery_mode_shown(&w, 0, BaseArtilleryMode::HighExplosive, Faction::British, false, post));
}

// ---------------------------------------------------------------- R2 (BUG-146)

#[test]
fn m58_r2_british_hq_card_follows_the_sim_in_retail_order() {
    let hq = card_roster(Faction::British, BuildingKind::Hq);
    let expected: Vec<SquadRole> = BRITISH_HQ_CARD_ROSTER
        .into_iter()
        .filter(|r| poz2_sim::SimWorld::required_building_for_role(Faction::British, *r) == BuildingKind::Hq)
        .collect();
    assert_eq!(hq, expected);
    for role in [SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::ScoutVehicle] {
        assert!(hq.contains(&role), "{role:?} trains at the HQ since M58");
    }
    assert!(!hq.contains(&SquadRole::Sniper), "the Sniper left the HQ card");
    // In the order of their retail cells: Section, Vickers, Carrier.
    let pos = |r| hq.iter().position(|x| *x == r).unwrap();
    assert!(pos(SquadRole::LineInfantry) < pos(SquadRole::MachineGun));
    assert!(pos(SquadRole::MachineGun) < pos(SquadRole::ScoutVehicle));

    // No other British card offers the HQ units.
    for kind in [BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool, BuildingKind::TankDepot] {
        let roster = card_roster(Faction::British, kind);
        for role in &hq {
            assert!(!roster.contains(role), "{role:?} also on the {kind:?} card: {roster:?}");
        }
    }
}

/// The armies that train by role spawn one tile for every role. Their order does not matter any
/// more: each stands on its retail cell (#95), so no army spawns its roster in an order of its
/// own.
#[test]
fn m58_r2_every_role_has_one_production_tile() {
    for faction in Faction::all().into_iter().filter(|f| !uses_retail_roster(*f)) {
        let mut app = hud_app(&world(faction), PlayerControlState::default());
        let mut tiles = app.world_mut().query_filtered::<&GuiAction, With<Button>>();
        for role in PRODUCTION_ROLE_ORDER {
            let n = tiles.iter(app.world()).filter(|a| **a == GuiAction::Produce(role)).count();
            assert_eq!(n, 1, "{faction:?} {role:?}");
        }
    }
}

// ---------------------------------------------------------------- R3 (BUG-115 / BUG-151)

fn upgrade(stem: &str, locked: Option<UpgradeLockReason>) -> poz2_sim::RetailUpgradeView {
    poz2_sim::RetailUpgradeView {
        spec: poz2_sim::RetailSquadUpgradeSpec {
            stem: stem.to_string(),
            display_name: "Camouflage".to_string(),
            ..Default::default()
        },
        installed: false,
        in_progress: false,
        progress: 0.0,
        locked_reason: locked,
    }
}

#[test]
fn m58_r3_out_of_supply_upgrade_says_so() {
    let stem = poz2_sim::squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES[0];
    let mut card = KitCard {
        upgrades: vec![upgrade(stem, Some(UpgradeLockReason::Tech))],
        out_of_supply: vec![stem.to_string()],
        ..Default::default()
    };
    let tile = GuiAction::PurchaseKitUpgrade(0);
    assert_eq!(kit_tile_badge(&card, tile, false), (OUT_OF_SUPPLY_BADGE.to_string(), Some(HUD_CRIMSON)));
    assert_eq!(kit_tile_padlock(&card, tile).as_deref(), Some(OUT_OF_SUPPLY_LINE));
    let ctrl = PlayerControlState::default();
    let (_, body) = kit_tile_tooltip(&world_with_faction(Faction::Soviet).stats, &ctrl, &card, tile).expect("tooltip");
    assert!(body.contains(OUT_OF_SUPPLY_LINE), "{body}");

    // A real tech lock keeps its own words.
    card.out_of_supply.clear();
    assert_eq!(
        kit_tile_padlock(&card, tile).as_deref(),
        Some(kit_upgrade_lock_line(UpgradeLockReason::Tech))
    );
    assert_ne!(kit_tile_badge(&card, tile, false).0, OUT_OF_SUPPLY_BADGE);

    // A resource lock is never a supply lock, listed or not.
    card.upgrades[0].locked_reason = Some(UpgradeLockReason::Resources);
    card.out_of_supply.push(stem.to_string());
    assert!(!card.upgrade_out_of_supply(&card.upgrades[0]));
}

#[test]
fn m58_r3_a_map_without_territory_is_supplied_everywhere() {
    let mut w = world_with_faction(Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("squad spawns");
    let ups = vec![upgrade(poz2_sim::squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES[0], Some(UpgradeLockReason::Tech))];
    assert!(kit_card_out_of_supply(&w, id, &ups).is_empty());
    assert!(kit_card_out_of_supply(&w, 999_999, &ups).is_empty(), "no squad, nothing listed");
}

// ---------------------------------------------------------------- R4 (BUG-148)

#[test]
fn m58_r4_passenger_line_lists_every_rider() {
    assert_eq!(
        transport_passengers_label(&[("Grenadiers", 4, 4), ("MG 42 Team", 3, 3)], 2),
        "Passengers 2/2: Grenadiers (4/4 models), MG 42 Team (3/3 models) - Click Unload to disembark."
    );
    // Never fewer seats than riders.
    assert!(transport_passengers_label(&[("A", 1, 1), ("B", 2, 2)], 1).starts_with("Passengers 2/2:"));
}

// ---------------------------------------------------------------- R13 (BUG-145)

#[test]
fn m58_r13_roster_card_shows_the_retail_training_time() {
    let w = world_with_faction(Faction::UsForces);
    let unit = poz2_sim::roster_unit("m4a3_sherman_squad_mp").expect("roster unit");
    let mut bp = w.roster_production_blueprint(0, unit);
    bp.build_time_secs = 2.0;
    assert_eq!(roster_train_secs(&bp), ROSTER_MIN_TRAIN_SECS, "the sim's floor");
    bp.build_time_secs = 31.0;
    assert_eq!(roster_train_secs(&bp), 31.0, "the blueprint, not the old roster default");
}

// ---------------------------------------------------------------- R12 (BUG-070)

#[test]
fn m58_r12_white_phosphorus_shows_a_weapons_off_badge() {
    let mut w = world_with_faction(Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).expect("tank spawns");
    let plain = SelectedStatusView::of(w.squads.get(&tank));
    assert_eq!(SelectedStatusView::of_in(&w, w.squads.get(&tank)), plain, "no burn, no badge");
    assert_eq!(overhead_status_slot_icon(&w, &w.squads[&tank], 0), None);

    w.m50.wp_guns_off.insert(tank, 1.0);
    assert!(wp_weapons_off(&w, tank));
    let view = SelectedStatusView::of_in(&w, w.squads.get(&tank));
    assert_eq!(view.criticals, vec![WP_WEAPONS_OFF_ALERT.to_string()]);
    assert_eq!(view.critical_line.as_deref(), Some(WP_WEAPONS_OFF_ALERT));
    assert_eq!(view.critical_icons, vec![WP_WEAPONS_OFF_ICON]);
    assert_eq!(overhead_status_slot_icon(&w, &w.squads[&tank], 0), Some(WP_WEAPONS_OFF_ICON));

    // With a real critical the badge comes after it and the line leads with the burn.
    w.squads.get_mut(&tank).unwrap().main_gun_destroyed = true;
    let view = SelectedStatusView::of_in(&w, w.squads.get(&tank));
    assert_eq!(view.critical_icons, vec![CRIT_MAIN_GUN_ICON, WP_WEAPONS_OFF_ICON]);
    let line = view.critical_line.unwrap();
    assert!(line.starts_with(WP_WEAPONS_OFF_ALERT) && line.contains("MAIN GUN DESTROYED"), "{line}");
    assert_eq!(overhead_status_slot_icon(&w, &w.squads[&tank], 1), Some(WP_WEAPONS_OFF_ICON));

    // The burn wears off.
    w.m50.wp_guns_off.clear();
    let view = SelectedStatusView::of_in(&w, w.squads.get(&tank));
    assert_eq!(view.critical_icons, vec![CRIT_MAIN_GUN_ICON]);
}
