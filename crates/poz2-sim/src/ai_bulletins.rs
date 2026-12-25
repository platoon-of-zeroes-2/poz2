//! The three intel bulletins an AI brings to a match ([`crate::ai_ladder::Rule::Bulletins`]).
//!
//! A bulletin is worth three to five percent of one unit, so it goes on what the build order
//! ([`crate::ai::ai_elite::Strategy`]) fields most and leans on: the riflemen of the army first,
//! then the gun or the tank the build is named after. Bulletins that only make something
//! cheaper or faster to build are left at home, and so are the small ones where the same unit
//! has a bigger one. An AI that has not made up its mind yet (no match seed, or a level without
//! build orders) brings what every build of its army uses ([`staples`]).

use crate::{Faction, RetailBulletin, protocol::BulletinSupport};

/// What goes with each build order, the most useful first.
#[rustfmt::skip]
static BUILDS: [(&str, [u32; 3]); 20] = [
    // Conscripts +3% accuracy; sniper reloads 5% faster; Maxim +4% rate of fire.
    ("sov-sniper-maxim-t70", [5913, 5906, 5834]),
    // Penals +3% accuracy; T-34/76 reloads 5% faster, +4% penetration.
    ("sov-penal-scoutcar-t34", [5821, 6112, 5778]),
    // Conscripts +3% accuracy; ZiS-3 reloads 4% faster; SU-85 +4% penetration.
    ("sov-conscript-zis-su85", [5913, 5794, 5828]),
    // Conscripts +3% accuracy and 5% faster shots; T-34/76 reloads 5% faster.
    ("sov-guards-shock-katyusha", [5913, 5812, 6112]),
    // Grenadiers +3% accuracy; MG42 +4% rate of fire; Panzer IV reloads 5% faster.
    ("ost-mg42-sniper-222-p4", [5913, 5832, 6112]),
    // Grenadiers +3% accuracy; Pak 40 reloads 4% faster; Panther +3% armor.
    ("ost-grenadier-pak-panther", [5913, 5796, 5775]),
    // "Massacre": the Ostwind's machine guns suppress; it reloads 5% faster;
    // Panzergrenadiers +3% accuracy.
    ("ost-pgren-ostwind-brummbar", [5782, 5815, 5783]),
    // This one screens its bunkers with an Ostwind, too.
    ("ost-bunker-control-heavy", [5782, 5913, 5796]),
    // Volksgrenadiers +3% accuracy; Kubelwagen +4% speed, +5% acceleration; Luchs +5% armor.
    ("okw-volks-kubel-luchs", [259_078, 388_305, 260_789]),
    // Volksgrenadiers +3% accuracy; Raketenwerfer reloads 3% faster; flak half-track +5% armor.
    ("okw-raketen-flak-jagdpanzer", [259_078, 396_530, 260_244]),
    // Volksgrenadiers +3% accuracy; Obersoldaten shoot 5% faster; leIG 18 reloads 4% faster.
    ("okw-obers-stuka-grind", [259_078, 260_218, 387_941]),
    // Volksgrenadiers +3% accuracy, reload 3% faster; Panzer IV +5% armor.
    ("okw-volks-flank-schwerer", [259_078, 259_098, 348_149]),
    // Riflemen +3% accuracy, reload 3% faster; Stuart +5% armor.
    ("usf-rifles-lieutenant-stuart", [259_078, 259_098, 260_238]),
    // Riflemen +3% accuracy; 57 mm gun reloads 3% faster; Jackson reloads 5% faster.
    ("usf-captain-at-scott-jackson", [259_078, 388_389, 261_275]),
    // Riflemen +3% accuracy; Sherman reloads 5% faster, +4% armor.
    ("usf-airborne-sherman-wolfpack", [259_078, 259_274, 259_272]),
    // Riflemen +3% accuracy, reload 3% faster, reload and shoot 2% faster.
    ("usf-triple-rifle-bar-blitz", [259_078, 259_098, 259_099]),
    // Sections +3% accuracy; AEC +5% speed; Cromwell reloads 5% faster.
    ("ukf-carrier-vickers-aec-cromwell", [450_206, 450_265, 450_233]),
    // Sections +3% accuracy; Vickers reloads 10% faster; Firefly +4% penetration.
    ("ukf-sniper-vickers-mortar-firefly", [450_206, 450_224, 450_237]),
    // Sections +3% accuracy; 6-pounder +4% penetration; Churchill +4% penetration.
    ("ukf-section-sapper-6pdr-churchill", [450_206, 450_227, 450_246]),
    // Sections +3% accuracy, reload 3% faster; Firefly +4% penetration.
    ("ukf-pyrotechnics-artillery-heavy", [450_206, 450_205, 450_237]),
];

/// What every build order of `army` can use: its riflemen, and the tank or gun they all have.
fn staples(army: Faction) -> [u32; 3] {
    match army {
        Faction::Soviet => [5913, 5812, 6112],
        Faction::Wehrmacht => [5913, 5811, 5796],
        Faction::Okw => [259_078, 259_098, 387_941],
        Faction::UsForces => [259_078, 259_098, 259_274],
        Faction::British => [450_206, 450_205, 450_233],
    }
}

/// The bulletins `army` brings to play `build` (a [`crate::ai::ai_elite::Strategy::key`]).
pub(crate) fn picks(army: Faction, build: Option<&str>) -> [Option<u32>; 3] {
    let fits = |id: u32| {
        RetailBulletin::by_server_id(id)
            .is_some_and(|b| b.support(army) == BulletinSupport::Supported)
    };
    let of_build = BUILDS.iter().find(|b| Some(b.0) == build).map(|b| b.1);
    of_build
        .unwrap_or_else(|| staples(army))
        .map(|id| fits(id).then_some(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ai_elite::strategies_for;

    const ARMIES: [Faction; 5] = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::Okw,
        Faction::UsForces,
        Faction::British,
    ];

    #[test]
    fn every_build_order_brings_three_different_bulletins_that_work_for_its_army() {
        for army in ARMIES {
            let builds = strategies_for(army).iter().map(|s| Some(s.key));
            for build in builds.chain([None]) {
                let ids: Vec<u32> = picks(army, build).into_iter().flatten().collect();
                assert_eq!(ids.len(), 3, "{army:?} {build:?}: {ids:?}");
                assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2]);
            }
            for s in strategies_for(army) {
                assert!(
                    BUILDS.iter().any(|b| b.0 == s.key),
                    "no picks for {}",
                    s.key
                );
            }
        }
    }

    #[test]
    fn massacre_goes_with_the_ostwind_and_with_nothing_else() {
        const MASSACRE: Option<u32> = Some(5782);
        for army in ARMIES {
            for s in strategies_for(army) {
                let ostwind = s.opening.iter().any(|step| {
                    matches!(step, crate::ai::ai_elite::Step::U(crate::ai::ai_elite::Unit::Retail(u))
                        if *u == "ostwind_squad_mp")
                });
                let brought = picks(army, Some(s.key)).contains(&MASSACRE);
                assert_eq!(brought, ostwind, "{}", s.key);
            }
        }
    }
}
