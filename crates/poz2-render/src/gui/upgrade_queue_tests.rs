//! PT-14: the squad card buys, shows and cancels upgrades behind the one being fitted.

use super::super::m9_w3_lane_b_hud_tests::world_with_faction;
use super::*;

const CAMO: SquadUpgrade = SquadUpgrade::AmbushCamo;
const G43S: CommanderSquadUpgrade = CommanderSquadUpgrade::JaegerG43;

fn rich_world(faction: Faction) -> poz2_sim::SimWorld {
    let mut w = world_with_faction(faction);
    w.squads.clear();
    for p in &mut w.players {
        p.resources.manpower = 50_000.0;
        p.resources.munitions = 10_000.0;
        p.resources.fuel = 10_000.0;
        p.popcap_max = 2_000;
        p.command_points = 20;
    }
    w
}

fn spawn(w: &mut poz2_sim::SimWorld, sbps: &str) -> SquadId {
    let unit = poz2_sim::roster_unit(sbps).expect("a roster squad");
    let bp = w.stats.roster_blueprint(unit);
    w.spawn_blueprint(0, bp).expect("it spawns")
}

fn select(ids: &[SquadId]) -> PlayerControlState {
    let mut ctrl = PlayerControlState::default();
    ctrl.selected.extend(ids.iter().copied());
    ctrl
}

/// Panzergrenadiers whose commander sells camouflage and G43s.
fn camo_grenadiers() -> (poz2_sim::SimWorld, SquadId) {
    let mut w = rich_world(Faction::Wehrmacht);
    for row in poz2_sim::RETAIL_DOCTRINE_ABILITIES {
        if row.rgd_path.contains("ambush_camouflage") || row.rgd_path.contains("light_infantry") {
            w.players[0].doctrine_unlocks.insert(row.rgd_path.to_string());
        }
    }
    let id = spawn(&mut w, "panzer_grenadier_squad_mp");
    (w, id)
}

/// The tile that sells the G43s: the squad's own card when it lists them.
fn g43_tile(w: &poz2_sim::SimWorld, ctrl: &PlayerControlState) -> GuiAction {
    KitCard::of(w, 0, ctrl)
        .upgrades
        .iter()
        .position(|u| {
            poz2_sim::commanders::commander_weapon_packages::commander_upgrade_for_kit_stem(&u.spec.stem) == Some(G43S)
        })
        .map_or(GuiAction::UpgradeSquadCommander(G43S), GuiAction::PurchaseKitUpgrade)
}

fn tooltip(w: &poz2_sim::SimWorld, ctrl: &PlayerControlState, tile: GuiAction) -> String {
    build_better_info_tooltip(w, 0, ctrl, tile).expect("a tooltip").1
}

#[test]
fn a_second_upgrade_is_open_while_the_first_is_fitted() {
    let (mut w, id) = camo_grenadiers();
    let ctrl = select(&[id]);
    let camo = GuiAction::SquadUpgrade(CAMO);
    w.apply_commands(0, &[SimCommand::UpgradeSquadCommander { squad_id: id, upgrade: G43S }]);
    assert!(w.is_fitting_upgrade(id));
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, camo), ActionAffordability::Ready);
    assert_eq!(squad_upgrade_targets(&w, 0, &ctrl, CAMO), vec![id]);
    assert!(profile_from_squad_in_world(&w, Faction::Wehrmacht, &w.squads[&id]).special_upgrades[squad_upgrade_index(CAMO)]);

    w.apply_commands(0, &[SimCommand::UpgradeSquad { squad_id: id, upgrade: CAMO }]);
    let place = tile_shows_queue(&w, 0, &ctrl, camo).expect("it waits");
    assert_eq!((place.index, place.turn, place.badge().as_str()), (1, 1, "Queue 1"));
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, camo), ActionAffordability::Ready, "lit, not greyed");
    assert!(squad_upgrade_targets(&w, 0, &ctrl, CAMO).is_empty(), "not sold twice");
    assert!(
        profile_from_squad_in_world(&w, Faction::Wehrmacht, &w.squads[&id]).special_upgrades[squad_upgrade_index(CAMO)],
        "the tile stays on the card"
    );
    let text = tooltip(&w, &ctrl, camo);
    assert!(text.contains("next to be fitted") && text.contains(CANCEL_REFUND_LINE), "{text}");

    let mun = w.players[0].resources.munitions;
    let cancel = right_click_cancel_command(&w, 0, &ctrl, camo).expect("a cancel order");
    assert_eq!(cancel, SimCommand::CancelQueuedSquadUpgrade { squad_id: id, index: 1 });
    w.apply_commands(0, &[cancel]);
    assert_eq!(w.squad_upgrade_queue(id).len(), 1, "the G43s are still being fitted");
    assert!(w.players[0].resources.munitions > mun, "refunded");
    assert_eq!(tile_queue_place(&w, 0, &ctrl, camo), None);
}

#[test]
fn a_commander_upgrade_waits_behind_a_package() {
    let (mut w, id) = camo_grenadiers();
    let ctrl = select(&[id]);
    w.apply_commands(0, &[SimCommand::UpgradeSquad { squad_id: id, upgrade: CAMO }]);
    let tile = g43_tile(&w, &ctrl);
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, tile), ActionAffordability::Ready, "{tile:?}");
    assert_eq!(commander_upgrade_squad(&w, 0, &ctrl, G43S).map(|s| s.id), Some(id));
    w.apply_commands(0, &[SimCommand::UpgradeSquadCommander { squad_id: id, upgrade: G43S }]);
    assert_eq!(g43_tile(&w, &ctrl), tile, "the tile stays");
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, tile), ActionAffordability::Ready);
    assert!(commander_upgrade_squad(&w, 0, &ctrl, G43S).is_none(), "not sold twice");
    if let GuiAction::PurchaseKitUpgrade(i) = tile {
        let card = KitCard::of(&w, 0, &ctrl);
        assert_eq!(kit_tile_badge(&card, tile, false).0, "Queue 1");
        assert_eq!(kit_tile_padlock(&card, tile), None);
        assert_eq!(kit_upgrade_click(&card, i), None);
    }
    assert_eq!(
        right_click_cancel_command(&w, 0, &ctrl, tile),
        Some(SimCommand::CancelQueuedSquadUpgrade { squad_id: id, index: 1 })
    );
    assert_eq!(
        right_click_cancel_command(&w, 0, &ctrl, GuiAction::SquadUpgrade(CAMO)),
        Some(SimCommand::CancelSquadUpgrade { squad_id: id }),
        "the one being fitted"
    );
}

/// Two squads selected: a click goes to the one with nothing to fit, and the tile sells
/// until both have it.
#[test]
fn clicks_spread_over_the_selected_squads() {
    let (mut w, a) = camo_grenadiers();
    let b = spawn(&mut w, "panzer_grenadier_squad_mp");
    let ctrl = select(&[a, b]);
    let camo = GuiAction::SquadUpgrade(CAMO);
    w.apply_commands(0, &[SimCommand::UpgradeSquadCommander { squad_id: a, upgrade: G43S }]);
    assert_eq!(squad_upgrade_targets(&w, 0, &ctrl, CAMO), vec![b]);
    w.apply_commands(0, &[SimCommand::UpgradeSquad { squad_id: b, upgrade: CAMO }]);
    assert_eq!(squad_upgrade_targets(&w, 0, &ctrl, CAMO), vec![a]);
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, camo), ActionAffordability::Ready);
}

/// Every upgrade the card leaves open on a busy squad is one the sim takes into its queue,
/// for every squad of the five armies and whichever upgrade it buys first.
#[test]
fn what_the_card_offers_a_busy_squad_the_sim_queues() {
    let mut queued = 0;
    let table = poz2_sim::offline_squad_kits();
    let mut kits: Vec<_> = table.values().collect();
    kits.sort_by(|a, b| a.sbps.cmp(&b.sbps));
    for kit in kits {
        let faction = match kit.faction.as_str() {
            "soviet" => Faction::Soviet,
            "german" => Faction::Wehrmacht,
            "aef" => Faction::UsForces,
            "west_german" => Faction::Okw,
            "british" => Faction::British,
            _ => continue,
        };
        if poz2_sim::roster_unit(&kit.sbps).is_none() {
            continue;
        }
        let offers = {
            let mut w = rich_world(faction);
            let id = spawn(&mut w, &kit.sbps);
            KitCard::of(&w, 0, &select(&[id])).upgrades.len()
        };
        for first in 0..offers.max(1) {
            let mut w = rich_world(faction);
            let id = spawn(&mut w, &kit.sbps);
            let ctrl = select(&[id]);
            for step in 0..=UPGRADE_QUEUE_MAX + 1 {
                let before = w.squad_upgrade_queue(id).len();
                let card = KitCard::of(&w, 0, &ctrl);
                let next = (if step == 0 { first } else { 0 }..card.upgrades.len())
                    .find_map(|i| kit_upgrade_click(&card, i))
                    .or_else(|| {
                        let up = *package_offers(&w, id).first()?;
                        Some(SimCommand::UpgradeSquad { squad_id: id, upgrade: up })
                    });
                let Some(cmd) = next else { break };
                w.apply_commands(0, std::slice::from_ref(&cmd));
                let after = w.squad_upgrade_queue(id).len();
                if before > 0 {
                    assert_eq!(after, before + 1, "{}: {cmd:?} was refused", kit.sbps);
                    queued += 1;
                } else if after == 0 {
                    break; // Fitted at once, or a walk to the racks.
                }
            }
            assert!(w.squad_upgrade_queue(id).len() <= UPGRADE_QUEUE_MAX + 1);
        }
    }
    assert!(queued >= 3, "{queued}");
}
