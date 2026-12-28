//! Kit buttons whose retail data reads as something else: what they aim at.
//!
//! **"Prioritize Vehicles" of the OKW casemate tank destroyers.**
//! Retail writes the choice two ways round. Tanks carry `*_vehicle_hold_fire_mp`, a button
//! called Prioritize Vehicles; tank destroyers and anti-tank guns, which start out that way,
//! carry `vehicle_free_fire_mp`, a button called Free Fire. `okw_vehicle_hold_fire_mp` names
//! the guns of the Jagdpanzer IV and the Jagdtiger as well, and both of them get that button
//! here, lit while it is on (the Jagdtiger starts so, the Jagdpanzer IV fires at anything until
//! told), so the card says which targets the gun is saving its shells for.
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailSquadKit};

const FREE_FIRE: &str = "vehicle_free_fire_mp";
pub const OKW_PRIORITIZE_VEHICLES: &str = "okw_vehicle_hold_fire_mp";
/// The squads whose Free Fire button is worded as Prioritize Vehicles.
pub const REWORDED: [&str; 2] = ["jagdpanzer_tank_destroyer_squad_mp", "jagdtiger_td_squad_mp"];

/// Hold Fire of the vehicles made to fight infantry (Brummbär, command StuG, bulldozer
/// Sherman): `auto_target_enable_weapon_modifier` -1 on the gun, so it shoots only what it is
/// told to. Its name reads like the Prioritize Vehicles family, which had it hold fire on
/// infantry alone.
pub(crate) const HEAVY_HOLD_FIRE: &str = "heavy_ai_vehicle_hold_fire_mp";

/// Direct Fire of the leFH 18: one flat shell at 50 m for a rank 5 crew. The archive files it on
/// both guns; the project leaves it off, so the howitzer has its barrage and its Airburst
/// Barrage. (The B-4 keeps its own `b4_203mm_direct_fire_mp`.)
pub const LEFH_DIRECT_FIRE: &str = "howitzer_105mm_barrage_ability_direct_fire_mp";

/// The stem the card of squad `sbps` shows for its retail ability `stem`.
pub fn worded_for<'a>(sbps: &str, stem: &'a str) -> &'a str {
    if stem == FREE_FIRE && REWORDED.contains(&sbps) { OKW_PRIORITIZE_VEHICLES } else { stem }
}

pub(crate) fn correct_target_toggles(kit: &mut RetailSquadKit) {
    kit.abilities.retain(|a| a.stem != LEFH_DIRECT_FIRE);
    // Salvage takes a `salvageable_object`, a thing lying on the ground. Filed with the
    // repairs, it asked for a friendly unit and could not be aimed at a wreck.
    for a in kit.abilities.iter_mut().filter(|a| a.stem.contains("salvage")) {
        a.target_mode = AbilityTargetMode::GroundPoint;
    }
    for a in kit.abilities.iter_mut().filter(|a| a.stem == HEAVY_HOLD_FIRE) {
        a.archetype = AbilityArchetype::HoldFire;
    }
    if !REWORDED.contains(&kit.sbps.as_str()) {
        return;
    }
    for a in kit.abilities.iter_mut().filter(|a| a.stem == FREE_FIRE) {
        a.stem = OKW_PRIORITIZE_VEHICLES.into();
        a.display_name = "Prioritize Vehicles".into();
        a.icon_name = "Icons_abilities_ability_aef_priority_targeting_on".into();
    }
}
