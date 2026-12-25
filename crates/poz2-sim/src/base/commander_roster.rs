//! Milestone 69, BUG-278: units a commander unlocks at a base building.
//!
//! Retail has two kinds of commander unit. An off-map call-in is an ability that spawns its
//! squad (`reinforcements_action`: Tiger, Elefant, Pershing, KV-2, assault grenadiers...). The
//! units here are the other kind: the commander ability only grants an upgrade, and a base
//! building's `spawner_ext/spawn_items` lists the squad behind that upgrade
//! (`squad_requirement_ext`). They are trained from the building's card, at the squad's own
//! price, build time and population. The sim fielded all of them from the map edge.
//!
//! The three Soviet heavies (T-34/85, KV-1, KV-8) were already trained at the Tank Depot
//! through [`crate::squads::soviet_army_rules::COMMANDER_T4_ROSTER`]; [`commander_build`] covers them too.

use crate::doctrine::DoctrineAbility;
use crate::{BuildingKind, Faction, PlayerId, RetailRosterUnit, SimWorld, SquadRole};

/// What a commander unit needs besides its unlock and its building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommanderBuildGate {
    None,
    /// Any one of these stands (`required_any_in_list` of `required_structure`).
    AnyBuilding(&'static [BuildingKind]),
    /// Two command posts, or one with its mechanized unlock: the rule the Major uses.
    UsfSecondPost,
    /// `call_sws_upgrade`, which every sWS half-track grants its player on arrival.
    SwsTruckCalled,
}

/// One commander unit trained at a base building.
#[derive(Debug, Clone, Copy)]
pub struct CommanderBuild {
    pub unit: RetailRosterUnit,
    /// Keys ([`DoctrineAbility::key`]) of the commander abilities that unlock it.
    pub unlocks: &'static [&'static str],
    pub gate: CommanderBuildGate,
    /// `required_squad/max_squad_cap`: how many the player may field or queue at once.
    pub max_squads: Option<u32>,
    /// Retail blueprint of the building whose spawner lists the squad.
    pub live_building: &'static str,
    /// Position among the commander units of the same building's card.
    pub card_slot: usize,
}

#[allow(clippy::too_many_arguments, reason = "one table row, in column order")]
const fn unit(
    faction: Faction,
    sbps: &'static str,
    sbps_path: &'static str,
    name: &'static str,
    role: SquadRole,
    building: BuildingKind,
    (manpower, munitions, fuel): (f32, f32, f32),
    popcap: u32,
    build_secs: f32,
    models: u32,
) -> RetailRosterUnit {
    RetailRosterUnit {
        faction,
        sbps,
        sbps_path,
        name,
        role,
        building,
        requires: None,
        manpower,
        munitions,
        fuel,
        popcap,
        build_secs,
        models,
    }
}

const fn build(
    unit: RetailRosterUnit,
    unlocks: &'static [&'static str],
    live_building: &'static str,
    card_slot: usize,
) -> CommanderBuild {
    CommanderBuild {
        unit,
        unlocks,
        gate: CommanderBuildGate::None,
        max_squads: None,
        live_building,
        card_slot,
    }
}

/// Wehrmacht armor from the HQ: `hintere_panzerwerk_mp` (Tier 3) or `schweres_kriegswerk_mp`
/// (Tier 4) stands.
const OST_TIER_3_OR_4: CommanderBuildGate =
    CommanderBuildGate::AnyBuilding(&[BuildingKind::MotorPool, BuildingKind::TankDepot]);

use BuildingKind as B;
use Faction as F;
use SquadRole as R;

/// Every multiplayer commander unit trained at a base building, live `4.0.24336.0` values.
#[rustfmt::skip]
pub static COMMANDER_BUILDS: &[CommanderBuild] = &[
    // Wehrmacht
    CommanderBuild {
        gate: OST_TIER_3_OR_4,
        max_squads: Some(1),
        ..build(
            unit(F::Wehrmacht, "panzer_iv_command_squad_mp", "attrib/sbps/races/german/vehicles/panzer_iv_squad/panzer_iv_command_squad_mp.rgd",
                "Panzer IV Command Tank", R::LightTank, B::Hq, (360.0, 0.0, 100.0), 12, 45.0, 1),
            &["armor_commander"], "german_hq_mp", 0)
    },
    CommanderBuild {
        gate: OST_TIER_3_OR_4,
        ..build(
            unit(F::Wehrmacht, "panzer_iv_ausf_j_ostheer_mp", "attrib/sbps/races/german/vehicles/panzer_iv_squad/panzer_iv_ausf_j_ostheer_mp.rgd",
                "Panzer IV Ausf. J Medium Tank", R::LightTank, B::Hq, (380.0, 0.0, 140.0), 14, 55.0, 1),
            &["panzer_iv_j"], "german_hq_mp", 0)
    },
    build(
        unit(F::Wehrmacht, "puma_east_german_mp", "attrib/sbps/races/german/vehicles/puma/puma_east_german_mp.rgd",
            "Sdkfz 234 'Puma' Armored Car", R::ScoutVehicle, B::Hq, (270.0, 0.0, 70.0), 7, 30.0, 1),
        &["puma_dispatch"], "german_hq_mp", 1),
    build(
        unit(F::Wehrmacht, "ostruppen_squad_mp", "attrib/sbps/races/german/soldiers/ostruppen_squad/ostruppen_squad_mp.rgd",
            "Osttruppen Squad", R::EliteInfantry, B::Barracks, (200.0, 0.0, 0.0), 6, 21.0, 6),
        &["ostruppen"], "bereich_festung_mp", 0),
    // Soviet (the T-34/85, KV-1 and KV-8 are `COMMANDER_T4_ROSTER`)
    build(
        unit(F::Soviet, "soviet_76mm_sherman_mp", "attrib/sbps/races/soviet/vehicles/sherman/soviet_76mm_sherman_mp.rgd",
            "M4C Sherman", R::LightTank, B::TankDepot, (380.0, 0.0, 125.0), 12, 50.0, 1),
        &["sherman_soviet_dispatch"], "tank_depot_mp", 0),
    // US Forces
    build(
        unit(F::UsForces, "m10_tank_destroyer_squad_mp", "attrib/sbps/races/aef/vehicles/m10_tank_destroyer_squad/m10_tank_destroyer_squad_mp.rgd",
            "M10 'Wolverine' Tank Destroyer", R::TankDestroyer, B::MotorPool, (300.0, 0.0, 80.0), 10, 45.0, 1),
        &["m10_deploy_clone"], "armor_command_mp", 0),
    build(
        unit(F::UsForces, "m4a3_76mm_sherman_bulldozer_squad_mp", "attrib/sbps/races/aef/vehicles/m4a3_sherman_squad/m4a3_76mm_sherman_bulldozer_squad_mp.rgd",
            "105mm Bulldozer Sherman", R::LightTank, B::MotorPool, (380.0, 0.0, 140.0), 14, 90.0, 1),
        &["sherman_bulldozer_dispatch"], "armor_command_mp", 1),
    build(
        unit(F::UsForces, "m4a3e8_sherman_easy_8_squad_mp", "attrib/sbps/races/aef/vehicles/m4a3_sherman_squad/m4a3e8_sherman_easy_8_squad_mp.rgd",
            "M4A3E8 Sherman 'Easy Eight'", R::LightTank, B::MotorPool, (380.0, 0.0, 140.0), 14, 50.0, 1),
        &["sherman_easy8_dispatch"], "armor_command_mp", 0),
    build(
        unit(F::UsForces, "m4a3_76mm_sherman_squad_commander_mp", "attrib/sbps/races/aef/vehicles/m4a3_sherman_squad/m4a3_76mm_sherman_squad_commander_mp.rgd",
            "M4A3(76) Sherman Medium Tank", R::LightTank, B::MotorPool, (380.0, 0.0, 125.0), 12, 50.0, 1),
        &["sherman_modification"], "armor_command_mp", 0),
    build(
        unit(F::UsForces, "dodge_wc51_50cal_squad_mp", "attrib/sbps/races/aef/vehicles/dodge_wc51_squad/dodge_wc51_50cal_squad_mp.rgd",
            "WC51 Military Truck", R::Halftrack, B::Hq, (200.0, 0.0, 0.0), 3, 22.0, 1),
        &["mechanized_assault_group"], "rifle_command_mp", 0),
    CommanderBuild {
        gate: CommanderBuildGate::UsfSecondPost,
        ..build(
            unit(F::UsForces, "m3_halftrack_assault_mp", "attrib/sbps/races/aef/vehicles/m3_halftrack_squad/m3_halftrack_assault_mp.rgd",
                "M3 Half-track", R::Halftrack, B::Hq, (200.0, 0.0, 30.0), 5, 35.0, 1),
            &["mechanized_assault_group", "m3_halftrack_mp"], "rifle_command_mp", 1)
    },
    // British
    build(
        unit(F::British, "m10_tank_destroyer_squad_british_mp", "attrib/sbps/races/british/vehicles/m10_tank_destroyer_squad/m10_tank_destroyer_squad_british_mp.rgd",
            "M10 'Achilles' Tank Destroyer", R::TankDestroyer, B::MotorPool, (300.0, 0.0, 80.0), 10, 45.0, 1),
        &["m10_achillies_deploy"], "british_building_2_mp", 0),
    CommanderBuild {
        max_squads: Some(1),
        ..build(
            unit(F::British, "valentine_observation_mp", "attrib/sbps/races/british/vehicles/valentine/valentine_observation_mp.rgd",
                "Command Valentine Mk. XI Tank", R::LightTank, B::Hq, (300.0, 0.0, 80.0), 7, 50.0, 1),
            &["observation_valentine"], "british_hq_truck_mp", 0)
    },
    // Oberkommando West (`infantry_support_mp` is the Schwerer Panzer Headquarters)
    build(
        unit(F::Okw, "hetzer_squad_mp", "attrib/sbps/races/west_german/vehicles/hetzer_squad/hetzer_squad_mp.rgd",
            "Flammpanzer 38 'Hetzer'", R::TankDestroyer, B::MotorPool, (300.0, 0.0, 90.0), 10, 60.0, 1),
        &["flammpanzer_38t_hetzer"], "infantry_support_mp", 0),
    build(
        unit(F::Okw, "ostwind_squad_westgerman_mp", "attrib/sbps/races/west_german/vehicles/ostwind_squad/ostwind_squad_westgerman_mp.rgd",
            "Flakpanzer IV Ostwind", R::LightTank, B::MotorPool, (300.0, 0.0, 100.0), 10, 45.0, 1),
        &["ostwind_dispatch"], "infantry_support_mp", 0),
    build(
        unit(F::Okw, "panzerfusilier_squad_mp", "attrib/sbps/races/west_german/soldiers/panzerfusilier_squad/panzerfusilier_squad_mp.rgd",
            "Panzerfüsilier", R::EliteInfantry, B::Hq, (270.0, 0.0, 0.0), 7, 24.0, 5),
        &["panzerfusiler_dispatch"], "west_german_hq_mp", 0),
    CommanderBuild {
        gate: CommanderBuildGate::SwsTruckCalled,
        ..build(
            unit(F::Okw, "scout_car_sdkfz221_mp", "attrib/sbps/races/west_german/vehicles/scout_car_sdkfz221/scout_car_sdkfz221_mp.rgd",
                "Sd.Kfz. 221 Scout Car", R::LightTank, B::Hq, (220.0, 0.0, 15.0), 4, 40.0, 1),
            &["scout_car_221_dispatch"], "west_german_hq_mp", 0)
    },
    // Retail also lists the Goliath on the three truck headquarters: see
    // [`RetailRosterUnit::trains_at`] (M72).
    build(
        unit(F::Okw, "goliath_mp", "attrib/sbps/races/west_german/vehicles/goliath/goliath_mp.rgd",
            "Goliath", R::LightTank, B::Hq, (0.0, 100.0, 0.0), 0, 20.0, 1),
        &["early_warning_systems"], "west_german_hq_mp", 0),
];

/// The [`COMMANDER_BUILDS`] row of `sbps`.
pub fn commander_build(sbps: &str) -> Option<&'static CommanderBuild> {
    COMMANDER_BUILDS.iter().find(|b| b.unit.sbps == sbps)
}

/// The units `row` unlocks at a base building, in card order: empty for a call-in, a strike
/// or any other doctrine ability.
pub fn commander_row_units(row: &DoctrineAbility) -> Vec<&'static RetailRosterUnit> {
    let t4 = crate::squads::soviet_army_rules::COMMANDER_T4_ROSTER
        .iter()
        .filter(|u| crate::squads::soviet_army_rules::commander_t4_unlock(u.sbps) == Some(row.key()));
    let built = COMMANDER_BUILDS
        .iter()
        .filter(|b| b.unlocks.contains(&row.key()))
        .map(|b| &b.unit);
    t4.chain(built).collect()
}

/// Whether the commander ability `key` only unlocks a base-building unit.
pub fn is_base_unit_unlock(key: &str) -> bool {
    COMMANDER_BUILDS.iter().any(|b| b.unlocks.contains(&key))
        || crate::squads::soviet_army_rules::COMMANDER_T4_ROSTER
            .iter()
            .any(|u| crate::squads::soviet_army_rules::commander_t4_unlock(u.sbps) == Some(key))
}

/// Why a commander unit cannot be trained yet, beyond its price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommanderBuildBlock {
    /// No locked-in commander carries the unlock.
    NotOffered,
    /// The commander carries it; this many command points earn it.
    CommandPoints(u32),
    /// None of the buildings its retail requirement lists stands.
    NeedsBuilding(&'static [BuildingKind]),
    /// Two US command posts, or one with its mechanized unlock.
    NeedsSecondPost,
    /// No sWS half-track has been called yet.
    NeedsSwsTruck,
    /// The player already fields or queues the most allowed.
    AtCap(u32),
}

impl SimWorld {
    /// Why `player_id` may not train commander unit `sbps` now, its own building aside;
    /// `None` when it may, or when `sbps` is not a commander unit.
    pub fn commander_build_block(
        &self,
        player_id: PlayerId,
        sbps: &str,
    ) -> Option<CommanderBuildBlock> {
        use CommanderBuildBlock as Block;
        let (unlocks, row) = match (crate::squads::soviet_army_rules::commander_t4_unlock(sbps), commander_build(sbps)) {
            (Some(key), _) => (vec![key], None),
            (None, Some(b)) => (b.unlocks.to_vec(), Some(b)),
            (None, None) => return None,
        };
        let faction = crate::roster_unit(sbps)?.faction;
        let Some(p) = self
            .players
            .get(player_id as usize)
            .filter(|p| p.faction == faction)
        else {
            return Some(Block::NotOffered);
        };
        let Some(commander) = self.active_retail_commander(player_id) else {
            return Some(Block::NotOffered);
        };
        let needs = commander
            .doctrine()
            .into_iter()
            .filter(|d| unlocks.contains(&d.key()))
            .map(|d| match p.doctrine_unlocks.contains(d.rgd_path) {
                true => 0,
                false => self
                    .doctrine_terms(player_id, d)
                    .map_or(d.cp, |t| t.cp_required),
            })
            .min();
        match needs {
            None => return Some(Block::NotOffered),
            Some(cp) if p.command_points < cp => return Some(Block::CommandPoints(cp)),
            Some(_) => {}
        }
        let row = row?;
        match row.gate {
            CommanderBuildGate::AnyBuilding(kinds)
                if !kinds.iter().any(|&k| self.has_building(player_id, k)) =>
            {
                return Some(Block::NeedsBuilding(kinds));
            }
            CommanderBuildGate::UsfSecondPost
                if !crate::base::usf_base::usf_major_requirement_met(|t| {
                    self.has_building_tech(player_id, t)
                }) =>
            {
                return Some(Block::NeedsSecondPost);
            }
            CommanderBuildGate::SwsTruckCalled if !self.sws_truck_called(player_id) => {
                return Some(Block::NeedsSwsTruck);
            }
            _ => {}
        }
        row.max_squads
            .filter(|&n| self.fielded_or_queued(player_id, sbps) >= n)
            .map(Block::AtCap)
    }

    /// Whether the card of its building shows commander unit `sbps` to `player_id`: the
    /// unlock is earned. A further requirement or the squad cap greys the tile out. Every
    /// unit that is not a commander's passes.
    pub fn commander_build_shown(&self, player_id: PlayerId, sbps: &str) -> bool {
        !matches!(
            self.commander_build_block(player_id, sbps),
            Some(CommanderBuildBlock::NotOffered | CommanderBuildBlock::CommandPoints(_))
        )
    }

    /// Whether legacy ability `ability` stands for a slot of the locked-in retail commander
    /// that only unlocks a base-building unit.
    pub(crate) fn legacy_ability_unlocks_base_unit(
        &self,
        player_id: PlayerId,
        ability: crate::CommanderAbilityKind,
    ) -> bool {
        self.active_retail_commander(player_id).is_some_and(|c| {
            c.abilities.iter().any(|slot| {
                slot.sim_kind == Some(ability)
                    && DoctrineAbility::by_path(slot.rgd_path)
                        .is_some_and(|d| d.is_base_unit_unlock())
            })
        })
    }

    /// Live and queued squads of blueprint `sbps` that `player_id` owns.
    fn fielded_or_queued(&self, player_id: PlayerId, sbps: &str) -> u32 {
        let alive = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && s.retail_squad == sbps)
            .count();
        let queued = self
            .buildings
            .iter()
            .filter(|b| b.owner == player_id && b.hp > 0.0)
            .flat_map(|b| b.production_queue.iter())
            .filter(|item| item.retail_sbps.as_deref() == Some(sbps))
            .count();
        (alive + queued) as u32
    }

    /// Whether `player_id` ever received an sWS half-track (retail `call_sws_upgrade`).
    pub fn sws_truck_called(&self, player_id: PlayerId) -> bool {
        self.m69.sws_called.contains(&player_id)
            || self
                .squads
                .values()
                .any(|s| s.owner == player_id && s.is_sws_truck())
    }
}
