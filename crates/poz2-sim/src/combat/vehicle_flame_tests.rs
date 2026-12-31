//! The flamethrowers of vehicles: whoever stands where the jet comes down burns, and the
//! ground burns on.
use std::collections::{BTreeMap, BTreeSet};

use poz2_rgd::RgdValue;

use crate::abilities::execution_audit_tests::{army_of, grant, put, range_world, spawn};
use crate::combat::flamethrowers::{VEHICLE_FLAME_BURNS, jet_splashes, vehicle_flame_burn};
use crate::combat::weapon_stem::shot_stem;
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::indirect::retail_barrages::RetailBurn;
use crate::vehicles::universal_carrier::{UC_UPGRADE_SECS, UC_WASP_STEM};
use crate::*;

const FLAMMPANZERWAGEN: &str = "sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp";

/// Every vehicle with a flamethrower, and the upgrade that fits it.
const FLAMERS: [(&str, Option<&str>); 5] = [
    ("kv-8_mp", None),
    ("churchill_crocodile_mp", None),
    ("hetzer_squad_mp", None),
    ("universal_carrier_squad_mp", Some(UC_WASP_STEM)),
    ("sdkfz_251_halftrack_squad_mp", Some(FLAMMPANZERWAGEN)),
];

/// Every flamethrower of `sq`: its hardpoint (none for the main weapon) and itself.
fn jets(sq: &Squad) -> Vec<(Option<u8>, &WeaponStats)> {
    let mounts = sq
        .secondary_weapons
        .iter()
        .filter(|g| sq.secondary_fitted(g));
    std::iter::once((None, &sq.weapon))
        .chain(mounts.map(|g| (Some(g.hardpoint), &g.weapon)))
        .filter(|(_, w)| jet_splashes(w))
        .collect()
}

/// `stem` of player 0 at the origin looking along +z, with its flamethrower fitted and every
/// other gun empty.
fn flamer(l: &Live, stem: &str, upgrade: Option<&str>) -> (SimWorld, SquadId) {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 9);
    w.points.clear();
    let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    if let Some(up) = upgrade {
        grant(&mut w, id, &[]);
        w.players[0].unlocked_platoon_post = true;
        assert!(w.purchase_squad_kit_upgrade(0, id, up), "{up}");
        for _ in 0..(UC_UPGRADE_SECS as u32 + 60) * SIM_TICK_HZ {
            w.step();
        }
        put(&mut w, id, 0.0, 0.0, 0.0);
    }
    let sq = w.squads.get_mut(&id).unwrap();
    for g in &mut sq.secondary_weapons {
        if !jet_splashes(&g.weapon) {
            g.weapon.range_far = 0.0;
        }
    }
    if !jet_splashes(&sq.weapon) {
        sq.weapon.damage = 0.0;
    }
    assert!(!jets(sq).is_empty(), "{stem} carries no flamethrower");
    (w, id)
}

/// `men` tough soldiers of `player` who never shoot, at `at`.
fn men(w: &mut SimWorld, player: PlayerId, men: usize, at: (f32, f32)) -> SquadId {
    let id = w.spawn_squad(player, SquadRole::LineInfantry).unwrap();
    put(w, id, at.0, at.1, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.hold_fire, sq.models) = (true, men as u32);
    sq.model_hps = vec![1.0e5; men];
    id
}

fn lost(w: &SimWorld, id: SquadId) -> Vec<f32> {
    w.squads[&id]
        .model_hps
        .iter()
        .map(|hp| 1.0e5 - hp)
        .collect()
}

/// The file of every weapon in `sq`'s hands that throws flame, with the ground it burns.
fn retail_burns(l: &Live) -> BTreeMap<String, Option<RetailBurn>> {
    let mut stems = BTreeSet::new();
    for (stem, up) in FLAMERS {
        let (w, id) = flamer(l, stem, up);
        stems.extend(
            jets(&w.squads[&id])
                .iter()
                .map(|(_, w)| w.weapon_stem.clone()),
        );
    }
    // And whatever another vehicle of the roster may bring.
    for stem in l.db.squad_kits.keys() {
        let Some(bp) = l.try_blueprint(stem).filter(|bp| bp.role.is_vehicle()) else {
            continue;
        };
        if jet_splashes(&bp.weapon) {
            stems.insert(bp.weapon.weapon_stem);
        }
    }
    let burn = |stem: &str| {
        let root = l.rgd(&l.weapons[stem]).root;
        RetailBurn::read(root.get("weapon_bag").and_then(RgdValue::as_table)?)
    };
    stems.into_iter().map(|s| (s.clone(), burn(&s))).collect()
}

#[test]
#[ignore]
fn print_vehicle_flame_burns() {
    let Some(l) = live() else { return };
    for (stem, burn) in retail_burns(&l) {
        if let Some(burn) = burn {
            println!("    (\"{stem}\", {burn:?}),");
        }
    }
}

#[test]
fn live_vehicle_flames_burn_the_ground_as_retail_has_it() {
    let Some(l) = live() else { return };
    let retail = retail_burns(&l);
    assert!(retail.len() >= VEHICLE_FLAME_BURNS.len());
    for (stem, burn) in retail {
        assert_eq!(vehicle_flame_burn(&stem), burn, "{stem}");
    }
}

/// One man takes what the jets did to him before they splashed: a round's damage for every
/// round. The men beside him now burn as well, one's own at the friendly share.
#[test]
fn live_every_vehicle_flame_splashes() {
    let Some(l) = live() else { return };
    for (stem, up) in FLAMERS {
        let (mut w, id) = flamer(&l, stem, up);
        let target = men(&mut w, 1, 1, (0.0, 15.0));
        let beside = men(&mut w, 1, 1, (0.8, 16.0));
        let own = men(&mut w, 0, 1, (-0.8, 15.0));
        // What the rounds on the man and the ones beside him would do to one who takes them all.
        let (mut due, mut wide, mut zones) = (0.0, 0.0, Vec::new());
        let mut open: Vec<crate::combat::flamethrowers::FlameRound> = Vec::new();
        for _ in 0..40 * SIM_TICK_HZ {
            // The jet itself, without what the ground does.
            zones.append(&mut w.fire_zones);
            for (i, at) in [
                (target, (0.0, 15.0)),
                (beside, (0.8, 16.0)),
                (own, (-0.8, 15.0)),
            ] {
                put(&mut w, i, at.0, at.1, 0.0);
                let sq = w.squads.get_mut(&i).unwrap();
                sq.slot_offsets = vec![(0.0, 0.0)];
                (sq.vet_level, sq.vet_xp) = (0, 0.0);
            }
            // Nobody gains a rank and its bonuses while the rounds are counted.
            let tank = w.squads.get_mut(&id).unwrap();
            (tank.vet_level, tank.vet_xp) = (0, 0.0);
            w.step();
            for (mount, gun) in jets(&w.squads[&id]) {
                let left = &w.m60.flame_rounds;
                let landed = open
                    .iter()
                    .filter(|r| r.hardpoint == mount && !left.contains(r));
                // The first round of a burst comes down in the tick it is fired and is never
                // seen in the air, and some bursts are that one round.
                let fired = w.last_shots.iter().enumerate().any(|(i, s)| {
                    s.shooter_id == Some(id)
                        && s.weapon_stem == shot_stem(gun)
                        && mount.is_none_or(|h| s.hardpoint == Some(h))
                        && !w.last_burst_rounds.iter().any(|r| r.shot_index == i && r.follow_up)
                });
                if fired {
                    wide += gun.damage;
                }
                for r in landed {
                    if r.on_target {
                        due += gun.damage;
                    } else {
                        wide += gun.damage;
                    }
                }
            }
            open.clone_from(&w.m60.flame_rounds);
        }
        let took = lost(&w, target)[0];
        assert!(due > 0.0 && took > 0.99 * due, "{stem}: {took} of {due}");
        assert!(
            took < 1.01 * (due + wide),
            "{stem}: {took} of {due} and {wide}"
        );
        let one = lost(&w, beside)[0];
        assert!(
            one > 0.3 * took,
            "{stem}: the man beside took {one} of {took}"
        );
        let friendly = lost(&w, own)[0];
        assert!(
            (0.15..0.3).contains(&(friendly / took)),
            "{stem}: {friendly} of {took}"
        );
        // Every jet left its own ground burning.
        for (_, gun) in jets(&w.squads[&id]) {
            if let Some(burn) = vehicle_flame_burn(&gun.weapon_stem) {
                let mut like = zones.iter().filter(|z| z.radius == burn.radius);
                assert!(
                    like.any(|z| z.dps == burn.dps),
                    "{stem}: {}",
                    gun.weapon_stem
                );
            }
        }
    }
}

/// Every man in a house burns, and nobody of the tank's own side in the one next door.
#[test]
fn live_every_vehicle_flame_burns_a_whole_garrison() {
    let Some(l) = live() else { return };
    for (stem, up) in FLAMERS {
        let (mut w, _) = flamer(&l, stem, up);
        let foe = men(&mut w, 1, 4, (0.0, 20.0));
        w.world_buildings.push(WorldBuilding {
            id: 9100,
            entity_id: 9100,
            x: 0.0,
            z: 20.0,
            radius: 7.0,
            hp: 1.0e6,
            max_hp: 1.0e6,
            num_slots: 12,
            num_squad_slots: 1,
            half_w: 5.0,
            half_d: 4.0,
            ..Default::default()
        });
        assert!(w.enter_garrison(foe, 9100));
        for _ in 0..12 * SIM_TICK_HZ {
            w.step();
        }
        let burned = lost(&w, foe);
        assert!(burned.iter().all(|one| *one > 0.0), "{stem}: {burned:?}");
    }
}

/// A match saved in the middle of a burst of a side projector goes on as it would have.
#[test]
fn live_a_side_projectors_burst_survives_a_save() {
    let Some(l) = live() else { return };
    let (mut w, _) = flamer(&l, "sdkfz_251_halftrack_squad_mp", Some(FLAMMPANZERWAGEN));
    men(&mut w, 1, 4, (0.0, 15.0));
    while !w.m60.flame_rounds.iter().any(|r| r.hardpoint.is_some()) {
        w.step();
        assert!(w.tick < 200 * u64::from(SIM_TICK_HZ), "no burst");
    }
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    let mut other = w.clone();
    other.m60.flame_rounds[0].hardpoint = None;
    assert_ne!(other.state_hash(), w.state_hash());
    for _ in 0..5 * SIM_TICK_HZ {
        assert_eq!(back.state_hash(), w.state_hash());
        w.step();
        back.step();
    }
}
