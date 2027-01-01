use super::*;
use crate::units::PreloadedUnitArt;

/// The kinds a match between `armies` has read before anybody is on the field.
fn kinds(armies: &[Faction]) -> Vec<UnitArtKind> {
    PreloadedUnitArt::retail_targets().into_iter().filter(|(kind, path)| may_march(*kind, path, armies)).map(|(kind, _)| kind).collect()
}

/// Wherever retail keeps the model, what is named after an army is there when it plays alone.
#[test]
fn an_army_has_everything_that_is_its_own() {
    let names = [("Soviet", Faction::Soviet), ("German", Faction::Wehrmacht), ("Usf", Faction::UsForces), ("Okw", Faction::Okw), ("British", Faction::British)];
    let all = kinds(&ALL);
    for (name, army) in names {
        let own = kinds(&[army]);
        let missing: Vec<_> = all.iter().filter(|kind| format!("{kind:?}").starts_with(name) && !own.contains(kind)).collect();
        assert!(missing.is_empty(), "{army:?}: {missing:?}");
        // What is named after nobody is anybody's, but for a thing or two and the mines that only
        // Germans lay.
        let few = [UnitArtKind::FightingPosition, UnitArtKind::SupplyTent, UnitArtKind::SchuMine, UnitArtKind::LoneTellerMine, UnitArtKind::RiegelMine];
        let named = |kind: &UnitArtKind| names.iter().any(|(name, _)| format!("{kind:?}").starts_with(name));
        let missing: Vec<_> = all.iter().filter(|kind| !named(kind) && !own.contains(kind)).collect();
        assert!(missing.iter().all(|kind| few.contains(kind)), "{army:?}: {missing:?}");
    }
    assert!(kinds(&[Faction::British]).contains(&UnitArtKind::FightingPosition));
    for army in [Faction::Wehrmacht, Faction::Okw] {
        assert!([UnitArtKind::SchuMine, UnitArtKind::RiegelMine].iter().all(|mine| kinds(&[army]).contains(mine)), "{army:?}");
    }
}

#[test]
fn a_match_reads_its_own_armies_and_what_is_anybodys() {
    let two = kinds(&[Faction::Soviet, Faction::Wehrmacht]);
    for kind in [UnitArtKind::SovietInfantry, UnitArtKind::SovietTank, UnitArtKind::GermanTank] {
        assert!(two.contains(&kind), "{kind:?}");
    }
    for kind in two.iter().filter(|kind| !SHARED.contains(kind) && !LENT.iter().any(|(lent, _)| lent == *kind)) {
        let path = crate::units::retail_rgm_of(*kind).unwrap();
        assert!(!["/armies/aef/", "/armies/british/", "/armies/west_german/"].iter().any(|f| path.contains(f)), "{path}");
    }
    // Whoever plays, everything has its place, and one army alone is a part of it.
    assert_eq!(kinds(&ALL).len(), PreloadedUnitArt::retail_targets().len());
    for army in ALL {
        let one = kinds(&[army]);
        assert!(one.len() * 2 < kinds(&ALL).len(), "{army:?} alone is {} kinds", one.len());
    }
}

/// What an army fields may be another's by model and by name: Lend-Lease, or a captured car.
#[test]
fn an_army_has_all_its_squads_guns_and_buildings() {
    use crate::gui::squad_asset_audit::{RetailMeshClass, retail_mesh_class};
    use poz2_sim::{BuildingKind as B, SquadRole};
    let roles = [
        SquadRole::Pioneer,
        SquadRole::LineInfantry,
        SquadRole::EliteInfantry,
        SquadRole::Sniper,
        SquadRole::MachineGun,
        SquadRole::Mortar,
        SquadRole::AtGun,
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::LightTank,
        SquadRole::AssaultGun,
        SquadRole::TankDestroyer,
        SquadRole::RocketArtillery,
    ];
    let mut missing = std::collections::BTreeSet::new();
    let mut squads = 0;
    for army in ALL {
        let (own, code) = (kinds(&[army]), army.code());
        let mut fields = |kind: UnitArtKind, by: &str| {
            if crate::units::retail_rgm_of(kind).is_some() && !own.contains(&kind) {
                missing.insert(format!("{army:?} {kind:?} ({by})"));
            }
        };
        for squad in poz2_sim::offline_squad_kits().values().filter(|squad| squad.faction == code) {
            squads += 1;
            // The simulation gives a hull the role of a vehicle, and nobody else.
            let class = retail_mesh_class(&squad.sbps);
            let hull = class == Some(RetailMeshClass::Vehicle);
            for role in roles.into_iter().filter(|role| role.is_vehicle() == hull) {
                fields(UnitArtKind::for_retail_squad(code, role, &squad.sbps, ""), &squad.sbps);
                for mortar in [false, true].into_iter().filter(|_| class == Some(RetailMeshClass::TeamWeapon)) {
                    if let Some(gun) = UnitArtKind::crew_weapon_for_retail_squad(code, role, &squad.sbps, mortar) {
                        fields(gun, &squad.sbps);
                    }
                }
            }
        }
        for building in [B::Hq, B::BaseBunker, B::Barracks, B::SupportDepot, B::MotorPool, B::TankDepot] {
            fields(UnitArtKind::for_faction_building(code, building), "building");
        }
        fields(crate::transport_art(army), "its transport");
        fields(crate::units::RetailAircraftArt::for_kind(crate::recon_planes::recon_plane_of(army).kind).art, "its scout");
    }
    assert!(squads > 150, "{squads}");
    assert!(missing.is_empty(), "{missing:#?}");
}

fn orders(sheets: usize) -> Orders {
    Orders { is: vec![Is::Away; sheets], ..default() }
}

/// Whoever reads for a unit nobody has seen yet gives way to every frame. Once it is seen,
/// nobody waits for him.
#[test]
fn a_unit_that_is_seen_is_read_at_once_wherever_its_texture_is() {
    let mut o = orders(4);
    for sheet in 0..3 {
        o.place(sheet, false);
    }
    assert_eq!(o.stroll(), Some(0));
    for sheet in 0..4 {
        // Seen in frame after frame, it is read once.
        o.place(sheet, true);
        o.place(sheet, true);
        o.place(sheet, false);
    }
    assert_eq!((Vec::from(o.now.clone()), o.soon.len()), (vec![0, 1, 2, 3], 0));
    // The slow reader was first after all: the other need not go, or goes in vain.
    assert!(o.arrive(0));
    assert_eq!(o.now, [1, 2, 3]);
    assert!(!o.arrive(0));
    o.place(0, true);
    assert_eq!(o.now.len(), 3, "it is here");
}

#[test]
fn what_an_old_match_was_still_reading_leaves_the_card_too() {
    let mut o = orders(2);
    o.place(0, false);
    o.place(1, false);
    assert_eq!(o.stroll(), Some(0));
    // Back in the menu, while one is being read. It is not taken there.
    assert!(o.clear(|_| false).is_empty());
    assert_eq!(o.is, [Is::Away; 2]);
    // The next match wants the same, and the reader of the last one comes with it.
    o.place(1, false);
    o.place(0, false);
    assert!(o.arrive(0));
    assert_eq!(o.soon, [1], "nobody goes for it again");
    // So it is known to be there, and goes when that match is over.
    assert_eq!(o.clear(|_| false), [0]);
    assert_eq!((o.is.clone(), o.now.len() + o.soon.len()), (vec![Is::Away; 2], 0));
}

#[test]
fn what_the_next_match_wants_too_stays_and_is_read_on() {
    let mut o = orders(3);
    (0..3).for_each(|sheet| o.place(sheet, false));
    assert_eq!((o.stroll(), o.stroll()), (Some(0), Some(1)));
    assert!(o.arrive(0));
    assert!(o.clear(|sheet| sheet < 2).is_empty());
    assert_eq!(o.is, [Is::Here, Is::Strolling, Is::Away]);
    assert!(o.arrive(1));
}
