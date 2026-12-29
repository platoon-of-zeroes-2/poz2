//! Commandos stepping out of a building (BUG-406): those still inside
//! (`SimWorld::m75_soldiers_inside`) stay hidden, and each one that steps out walks from the
//! door instead of appearing in formation.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use poz2_sim::{SimWorld, SquadId};

/// Walk start points for commandos stepping out of a building one at a time: each soldier
/// still inside (`SimWorld::m75_soldiers_inside`) holds a slot past the squad's `models`
/// and stays hidden there; when the sim lets him out his slot becomes live and he starts at
/// the door. `doors` remembers each exit's door (where the squad stood when first seen with
/// soldiers inside) and forgets it once all are out. Returns `((squad, slot), door)`.
pub(crate) fn building_exit_seeds(
    world: &SimWorld,
    doors: &mut HashMap<SquadId, Vec2>,
) -> Vec<((SquadId, usize), Vec2)> {
    let mut out = Vec::new();
    let mut live = HashSet::new();
    for sq in world.squads.values() {
        let inside = world.m75_soldiers_inside(sq.id);
        if inside == 0 || sq.models == 0 {
            continue;
        }
        live.insert(sq.id);
        let door = *doors.entry(sq.id).or_insert_with(|| Vec2::new(sq.x, sq.z));
        let first = sq.models as usize;
        for slot in first..first + inside as usize {
            out.push(((sq.id, slot), door));
        }
    }
    // The last one out keeps the start point already handed out; the door is done.
    doors.retain(|id, _| live.contains(id));
    out.sort_unstable_by_key(|((id, slot), _)| (*id, *slot));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attack_stance::tests::world;
    use poz2_sim::SimCommand;

    /// BUG-406: commandos still inside a building hold hidden slots past `models`; each one
    /// the sim lets out starts at the door, and the door is forgotten once all are out.
    #[test]
    fn m75b_commandos_step_out_of_the_door_one_at_a_time() {
        use poz2_sim::{CommanderAbilityKind, RETAIL_COMMANDERS, WORLD_BUILDING_HP, WorldBuilding};
        let mut w = world();
        let (bx, bz, br) = (-30.0, 40.0, 5.0);
        w.world_buildings.push(WorldBuilding {
            id: 7001,
            entity_id: 7001,
            x: bx,
            z: bz,
            radius: br,
            hp: WORLD_BUILDING_HP,
            max_hp: WORLD_BUILDING_HP,
            occupants: Vec::new(),
            destroyed: false,
            num_slots: 6,
            num_squad_slots: 1,
            percent_unload_on_death: 0.0,
            ..Default::default()
        });
        for p in &mut w.players {
            p.resources.manpower = 5000.0;
            p.resources.munitions = 2000.0;
            p.resources.fuel = 2000.0;
            p.popcap_max = 500;
        }
        let commander = RETAIL_COMMANDERS.iter().find(|c| c.name == "Commando Regiment").unwrap();
        w.set_player_retail_commanders(0, [Some(commander.server_id), None, None]);
        w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: commander.server_id }]);
        let slot = commander
            .abilities
            .iter()
            .position(|a| a.sim_kind == Some(CommanderAbilityKind::CallInCommandos))
            .unwrap() as u8;
        let before: HashSet<SquadId> = w.squads.keys().copied().collect();
        // Fire the call-in directly (a fresh match has no command points yet).
        w.execute_doctrine(0, commander.doctrine()[slot as usize], bx, bz + 10.0);
        let cid = *w.squads.keys().find(|id| !before.contains(id)).expect("the commandos");
        assert_eq!(w.m75_soldiers_inside(cid), 2);
        let mut doors = HashMap::new();
        let seeds = building_exit_seeds(&w, &mut doors);
        let door = Vec2::new(w.squads[&cid].x, w.squads[&cid].z);
        assert_eq!(seeds, vec![((cid, 1), door), ((cid, 2), door)], "two hidden slots wait at the door");
        // The squad walks off; the door stays where they came out.
        w.squads.get_mut(&cid).unwrap().x += 6.0;
        let mut out = 1;
        for _ in 0..(2 * poz2_sim::SIM_TICK_HZ) {
            w.step();
            let seeds = building_exit_seeds(&w, &mut doors);
            let models = w.squads[&cid].models;
            assert!(models >= out, "never fewer out");
            out = models;
            assert!(seeds.iter().all(|((id, slot), at)| *id == cid && *slot >= models as usize && *at == door));
        }
        assert_eq!(w.squads[&cid].models, 3);
        assert!(building_exit_seeds(&w, &mut doors).is_empty());
        assert!(doors.is_empty(), "the door is forgotten once all are out");
    }
}
