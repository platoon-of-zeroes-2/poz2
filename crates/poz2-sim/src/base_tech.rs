//! Base-building research of all five armies ([`BuildingTech`]) and the commander-granted
//! squad upgrades and mechanics ([`CommanderSquadUpgrade`], [`DoctrineUnlock`]).
//!
//! Every number and rule here is read from the installed game's `AttribArchive.sga`
//! (patch 4.0.24336.0): building `upgrade_ext` lists, upgrade `time_cost`, `requirements` and
//! `actions`. The test module `milestone16_upgrades_and_commanders_tests` in `lib.rs` checks
//! them against the mounted archive when one is installed.

use crate::doctrine::DoctrineUnlock;
use crate::protocol::{
    BuildingKind, BuildingTech, CommanderSquadUpgrade, Faction, FieldDefenseKind, SimCommand,
    SquadRole, SquadUpgrade, roster_unit_building_tech,
};
use crate::{
    PlayerId, SIM_DT, SMOKE_ZONE_RADIUS, SMOKE_ZONE_SECS, SimWorld, SmokeCloud, Squad,
    SquadGrenade, SquadId, TickerKind, dist_sq, squad_grenade,
};

/// OKW Battlegroup HQ Field Medics and Mechanized Regiment HQ Repair Pioneers reach (m).
pub const OKW_BATTLEGROUP_AURA_RADIUS_M: f32 = 22.0;
/// Hit points per second each of the two walking Repair Pioneers mends
/// ([`crate::PIONEER_REPAIR_HP_PER_SEC`]); the pioneers themselves live in `attendants.rs`.
pub const OKW_REPAIR_PIONEERS_HP_PER_SEC: f32 = crate::PIONEER_REPAIR_HP_PER_SEC;
/// Anvil Heavy Engineers `construction_rate` multiplier (repairs too).
pub const HEAVY_ENGINEER_REPAIR_MULT: f32 = 2.0;
/// Anvil Heavy Engineers `armor_modifier` `addition` on the squad (Milestone 64).
pub const HEAVY_ENGINEER_ARMOR_ADD: f32 = crate::commanders::commander_weapon_packages::HEAVY_ENGINEER_ARMOR_ADD;
/// British Improved Fortification `health_maximum_modifier`.
pub const IMPROVED_FORTIFICATION_HP_MULT: f32 = 1.2;
/// British Improved Fortification price (`improved_fortifcation_squad`): 100 MP / 10 F.
pub const IMPROVED_FORTIFICATION_COST: (f32, f32, f32) = (100.0, 0.0, 10.0);
/// Panzer Tactician smoke discharger recharge (s).
pub const VEHICLE_SMOKE_RECHARGE_SECS: f32 = 60.0;
/// Spotting Scope `sight_radius_modifier` while the vehicle stands still.
pub const SPOTTING_SCOPE_SIGHT_MULT: f32 = 2.0;
/// Panzer Commander sight multiplier.
pub const PANZER_COMMANDER_SIGHT_MULT: f32 = 1.15;
/// Mobilize Reserves Penal Battalion `received_experience_squad_modifier`.
pub const PENAL_MOBILIZE_XP_MULT: f32 = 1.2;
/// Reach of the HQ weapon rack that hands out the commander M1919A6 (m).
pub const COMMANDER_WEAPON_RACK_RADIUS_M: f32 = 28.0;

/// Retail Conscript squad (not Guards, Shock Troops or Penal Battalion).
pub(crate) fn is_conscript(sq: &Squad) -> bool {
    if !sq.retail_squad.is_empty() {
        return sq.retail_squad.starts_with("conscript");
    }
    let name = sq.display_name.to_ascii_lowercase();
    sq.role == SquadRole::LineInfantry && !name.contains("shock") && !name.contains("guard")
}

fn is_penal(sq: &Squad) -> bool {
    sq.retail_squad.starts_with("penal_battalion")
}

/// The squads retail `tommy_increased_squad_size_mp` grows by one
/// (`squad_size_change_modifier`, `apply_to_squad_type`, +1).
pub const BOLSTER_SQUADS: [&str; 5] = [
    "tommy_squad_mp",
    "sapper_squad_mp",
    "tommy_squad_flame_mp",
    "sapper_squad_demolition_mp",
    "tommy_squad_recon_mp",
];

/// British Infantry Section or Royal Engineers, the squads Bolster Squads grows (BUG-405:
/// only the five the retail upgrade names; a commander's Tank Hunter or Raid Section keeps
/// its own size).
pub(crate) fn is_bolster_squad(sq: &Squad) -> bool {
    if !sq.retail_squad.is_empty() {
        return BOLSTER_SQUADS.contains(&sq.retail_squad.as_str());
    }
    sq.origin_faction == Faction::British
        && matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer)
}

/// OKW Panzer IV, Panther or King Tiger (the vehicles a Panzer Commander fits).
fn is_okw_panzer(sq: &Squad) -> bool {
    let n = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    sq.role.is_vehicle()
        && [
            "panzer_iv",
            "panzer iv",
            "panther",
            "king_tiger",
            "king tiger",
        ]
        .iter()
        .any(|k| n.contains(k))
}

pub(crate) fn doctrine_key(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".rgd").unwrap_or(file)
}

/// Put a fitted commander upgrade's weapon and body changes on the squad; the ticker text.
fn apply_commander_upgrade(sq: &mut Squad, upgrade: CommanderSquadUpgrade) -> &'static str {
    let w = &mut sq.weapon;
    match upgrade {
        CommanderSquadUpgrade::ConscriptPpsh => {
            // Four PPSh-41s: deadly up close, weaker at range, fires on the move.
            w.name = "Mosin-Nagant + PPSh-41 SMGs".to_string();
            w.acc_near *= 1.6;
            w.acc_mid *= 1.1;
            w.acc_far *= 0.7;
            w.cooldown_secs *= 0.55;
            w.moving_acc_mult = w.moving_acc_mult.max(0.8);
            "PPSH-41 ASSAULT PACKAGE"
        }
        CommanderSquadUpgrade::ConscriptPtrs => {
            // `conscript_ptrs_package`: three PTRS-41s (`conscipt_ptrs_41_mp`) beside the
            // remaining Mosins.
            crate::push_slot_weapon(sq, "conscipt_ptrs_41_mp", 3, None, Some(upgrade));
            "PTRS-41 TANK HUNTERS"
        }
        // Milestone 64 (BUG-217): the retail G43s in two or three soldiers' hands and the
        // package's own squad modifier, not a multiplier on every rifle.
        CommanderSquadUpgrade::JaegerG43 => crate::commanders::commander_weapon_packages::fit_jaeger_package(sq),
        CommanderSquadUpgrade::InfraredStg44 => {
            w.name = "Infrared StG 44".to_string();
            w.damage *= 1.2;
            w.cooldown_secs *= 0.72;
            w.acc_mid *= 1.2;
            w.moving_acc_mult = w.moving_acc_mult.max(0.75);
            "INFRARED STG 44"
        }
        CommanderSquadUpgrade::VolksMp40 => {
            w.name = "MP40 SMGs".to_string();
            w.acc_near *= 1.5;
            w.acc_far *= 0.7;
            w.cooldown_secs *= 0.6;
            w.moving_acc_mult = w.moving_acc_mult.max(0.8);
            "MP40 ASSAULT PACKAGE"
        }
        CommanderSquadUpgrade::VolksRepairKit => "REPAIR KIT",
        CommanderSquadUpgrade::PanzerCommander => {
            sq.vision_radius *= PANZER_COMMANDER_SIGHT_MULT;
            "PANZER COMMANDER"
        }
        CommanderSquadUpgrade::SpottingScope => "SPOTTING SCOPE",
        CommanderSquadUpgrade::RiflemenM1919 => {
            // `riflemen_30_cal`: one M1919A6 (`riflemen_30cal_lmg_mp`) beside the Garands.
            crate::push_slot_weapon(sq, "riflemen_30cal_lmg_mp", 1, None, Some(upgrade));
            "M1919A6 LMG"
        }
        CommanderSquadUpgrade::RearEchelonRifleGrenade => "RIFLE GRENADES",
        CommanderSquadUpgrade::CaptainBar
        | CommanderSquadUpgrade::LieutenantBazooka
        | CommanderSquadUpgrade::ParatrooperM1919
        | CommanderSquadUpgrade::ParatrooperThompson
        | CommanderSquadUpgrade::ParatrooperBazooka => {
            crate::retail_mechanics::apply_field_upgrade(sq, upgrade)
        }
        // Milestone 64 (BUG-218): one retail Vickers K and +0.25 armour (JD-approved slot fix).
        CommanderSquadUpgrade::HeavyEngineers => crate::commanders::commander_weapon_packages::fit_heavy_engineers(sq),
    }
}

/// The grenade a commander upgrade gives a squad in place of its own: Rear Echelon rifle
/// grenade launchers (Urban Assault Kits).
pub(crate) fn commander_grenade(sq: &Squad) -> Option<SquadGrenade> {
    // The Jaeger Command Squad fires Grenadier rifle grenades
    // (`grenadier_rifle_grenade_ability_mp`), never the Panzergrenadier bundle grenade.
    if crate::is_jaeger_command_squad(sq) {
        return squad_grenade(Faction::Wehrmacht, SquadRole::LineInfantry);
    }
    if sq
        .commander_upgrades
        .contains(&CommanderSquadUpgrade::RearEchelonRifleGrenade)
    {
        return squad_grenade(Faction::Wehrmacht, SquadRole::LineInfantry).map(|g| SquadGrenade {
            name: "M9 Rifle Grenade",
            ..g
        });
    }
    None
}

impl SimWorld {
    /// True once `player_id` has finished `tech` (whichever state holds it: Battle Phases and
    /// US Forces HQ techs in [`crate::PlayerState::faction_techs`], Soviet and British HQ
    /// researches in their `unlocked_*` flags, the rest in
    /// [`crate::PlayerState::building_techs`]). Mobilize Reserves also counts once the
    /// Mechanized Armor Kampaneya has granted it.
    pub fn has_building_tech(&self, player_id: PlayerId, tech: BuildingTech) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        if p.faction != tech.faction() {
            return false;
        }
        if let Some(ft) = tech.as_faction_tech() {
            return p.faction_techs.contains(&ft);
        }
        match tech {
            BuildingTech::SovietGrenadePackage => p.unlocked_molotov,
            BuildingTech::SovietFieldInfirmary => p.unlocked_medics,
            BuildingTech::BritishPlatoonPost => p.unlocked_platoon_post,
            BuildingTech::BritishCompanyPost => p.unlocked_company_post,
            BuildingTech::BritishWeaponRacks => p.unlocked_weapon_racks,
            _ => p.building_techs.contains(&tech),
        }
    }

    /// `(seconds left, total seconds)` while `player_id` researches `tech`.
    pub fn building_tech_progress(
        &self,
        player_id: PlayerId,
        tech: BuildingTech,
    ) -> Option<(f32, f32)> {
        let p = self.players.get(player_id as usize)?;
        if p.faction != tech.faction() {
            return None;
        }
        if let Some(ft) = tech.as_faction_tech() {
            return self.faction_tech_progress(player_id, ft);
        }
        let left = match tech {
            BuildingTech::SovietGrenadePackage => p.molotov_research_secs,
            BuildingTech::SovietFieldInfirmary => p.medics_research_secs,
            BuildingTech::BritishPlatoonPost => p.platoon_post_research_secs,
            BuildingTech::BritishCompanyPost => p.company_post_research_secs,
            BuildingTech::BritishWeaponRacks => p.weapon_racks_research_secs,
            _ => p.building_tech_research.get(&tech).copied().unwrap_or(0.0),
        };
        (left > 0.0).then_some((left, tech.research_secs()))
    }

    /// The researches `player_id`'s `kind` building offers on its card ([`building_techs`]
    /// for the player's army). Empty for a player that does not exist.
    ///
    /// [`building_techs`]: crate::protocol::building_techs
    pub fn building_techs_for(&self, player_id: PlayerId, kind: BuildingKind) -> Vec<BuildingTech> {
        self.players
            .get(player_id as usize)
            .map(|p| crate::protocol::building_techs(p.faction, kind))
            .unwrap_or_default()
    }

    /// The finished building `tech` would be researched at now: its owner building, or the
    /// HQ for the British Company Command Post.
    pub fn building_tech_site(
        &self,
        player_id: PlayerId,
        tech: BuildingTech,
    ) -> Option<BuildingKind> {
        // BUG-256 (M68): the Major falls back to either command post.
        [
            tech.owner_building(),
            BuildingKind::Hq,
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
        ]
        .into_iter()
        .find(|&k| tech.researchable_at(k) && self.has_building(player_id, k))
    }

    /// Whether `player_id` may start `tech` now: its army, the building finished, not done or
    /// under way, the prerequisite done, the exclusive partner neither done nor under way,
    /// the building's own rule (Mobilize Reserves before any T4, Retreat Point after a second
    /// truck or Panzer Authorization), no other research running at that building, and the
    /// price.
    pub fn can_research_building_tech(&self, player_id: PlayerId, tech: BuildingTech) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        if p.faction != tech.faction()
            || self.has_building_tech(player_id, tech)
            || self.building_tech_progress(player_id, tech).is_some()
        {
            return false;
        }
        let Some(site) = self.building_tech_site(player_id, tech) else {
            return false;
        };
        if tech
            .prerequisite()
            .is_some_and(|pre| !self.has_building_tech(player_id, pre))
        {
            return false;
        }
        if tech.exclusive_with().is_some_and(|ex| {
            self.has_building_tech(player_id, ex)
                || self.building_tech_progress(player_id, ex).is_some()
        }) {
            return false;
        }
        match tech {
            // `required_not required_structure tank_depot_mp` (construction not required).
            BuildingTech::SovietMobilizeReserves
                if self.has_structure_placed(player_id, BuildingKind::TankDepot) =>
            {
                return false;
            }
            // `required_any_in_list building_1 / building_2`.
            BuildingTech::OkwRetreatPoint
                if !self.has_building(player_id, BuildingKind::SupportDepot)
                    && !self.has_building_tech(player_id, BuildingTech::OkwPanzerAuthorization) =>
            {
                return false;
            }
            BuildingTech::UsfActivatePlatoon
            | BuildingTech::UsfActivateCompany
            | BuildingTech::UsfActivateBattalion
                if !self.usf_activation_allowed(player_id, tech) =>
            {
                return false;
            }
            _ => {}
        }
        if let Some(ft) = tech.as_faction_tech() {
            return self.can_research_faction_tech(player_id, ft);
        }
        if tech.as_tech_upgrade().is_some() {
            // Runs through `SimCommand::ResearchUpgrade`, which needs a standing HQ.
            if !self.has_building(player_id, BuildingKind::Hq) {
                return false;
            }
        } else if p
            .building_tech_research
            .keys()
            .any(|t| t.owner_building() == site)
        {
            return false;
        }
        let (mp, mun, fuel) = tech.cost();
        p.resources.manpower >= mp && p.resources.munitions >= mun && p.resources.fuel >= fuel
    }

    /// Start `tech` when [`SimWorld::can_research_building_tech`] allows it.
    pub(crate) fn research_building_tech(&mut self, player_id: PlayerId, tech: BuildingTech) {
        if !self.can_research_building_tech(player_id, tech) {
            return;
        }
        if let Some(ft) = tech.as_faction_tech() {
            self.research_faction_tech(player_id, ft);
            return;
        }
        if let Some(upgrade) = tech.as_tech_upgrade() {
            self.apply_command_now(player_id, &SimCommand::ResearchUpgrade { upgrade });
            return;
        }
        let (mp, mun, fuel) = tech.cost();
        let p = &mut self.players[player_id as usize];
        p.resources.manpower -= mp;
        p.resources.munitions -= mun;
        p.resources.fuel -= fuel;
        p.building_tech_research.insert(tech, tech.research_secs());
    }

    /// True when Conscripts may buy the 7-man upgrade: Mobilize Reserves researched, or a
    /// finished Mechanized Armor Kampaneya (which grants it).
    pub fn mobilize_reserves_active(&self, player_id: PlayerId) -> bool {
        self.has_building_tech(player_id, BuildingTech::SovietMobilizeReserves)
            || self.has_building(player_id, BuildingKind::TankDepot)
    }

    /// Whether `player_id` may field the retail squad `sbps` as far as base research goes
    /// (Stuart: Mechanized Platoon; Panther: Panzer Authorization; Comet: Hammer; ...).
    pub fn sbps_tech_unlocked(&self, player_id: PlayerId, sbps: &str) -> bool {
        roster_unit_building_tech(sbps).is_none_or(|t| self.has_building_tech(player_id, t))
    }

    /// The British Company Command Post specialization `player_id` chose, if any.
    pub fn british_specialization(&self, player_id: PlayerId) -> Option<BuildingTech> {
        [
            BuildingTech::BritishHammerSpec,
            BuildingTech::BritishAnvilSpec,
        ]
        .into_iter()
        .find(|&t| self.has_building_tech(player_id, t))
    }

    /// Where a squad of `player_id` at `(x, z)` retreats to: the HQ, or the nearest Soviet
    /// Airborne Rally Point or live USF Major retreat point when nearer, or the OKW
    /// Battlegroup HQ once the Retreat Point is set and that building is nearer.
    pub fn retreat_destination(&self, player_id: PlayerId, x: f32, z: f32) -> (f32, f32) {
        let Some(p) = self.players.get(player_id as usize) else {
            return (x, z);
        };
        let hq = (p.hq_x, p.hq_z);
        // Soviet Airborne Rally Points (`airbourne_retreat_point_mp`, Milestone 42) and USF
        // Major retreat points (`officer_retreat_point_mp`, Milestone 50).
        let rally = self
            .rally_point_retreats(player_id)
            .into_iter()
            .chain(self.officer_retreat_points(player_id))
            // BUG-228 (M66): a Forward Assembly with its retreat point researched.
            .chain(self.forward_assembly_retreat_points(player_id))
            .min_by(|a, b| dist_sq(x, z, a.0, a.1).total_cmp(&dist_sq(x, z, b.0, b.1)));
        if let Some(rp) = rally
            && dist_sq(x, z, rp.0, rp.1) < dist_sq(x, z, hq.0, hq.1)
        {
            return rp;
        }
        let point = self
            .okw_retreat_points(player_id)
            .into_iter()
            .min_by(|a, b| dist_sq(x, z, a.0, a.1).total_cmp(&dist_sq(x, z, b.0, b.1)));
        match point {
            Some(rp) if dist_sq(x, z, rp.0, rp.1) < dist_sq(x, z, hq.0, hq.1) => rp,
            _ => hq,
        }
    }

    /// Whether `player_id` bought the commander passive behind `unlock`.
    pub fn has_doctrine_unlock(&self, player_id: PlayerId, unlock: DoctrineUnlock) -> bool {
        self.players.get(player_id as usize).is_some_and(|p| {
            p.doctrine_unlocks
                .iter()
                .any(|path| unlock.retail_keys().contains(&doctrine_key(path)))
        })
    }

    /// Whether the commander (or the Anvil specialization) behind `upgrade` is in place.
    pub fn commander_upgrade_unlocked(
        &self,
        player_id: PlayerId,
        upgrade: CommanderSquadUpgrade,
    ) -> bool {
        // Officer and Paratrooper field upgrades need no commander.
        if upgrade.is_field_upgrade() {
            return self
                .players
                .get(player_id as usize)
                .is_some_and(|p| p.faction == upgrade.faction());
        }
        if upgrade == CommanderSquadUpgrade::HeavyEngineers {
            return self.has_building_tech(player_id, BuildingTech::BritishAnvilSpec);
        }
        DoctrineUnlock::ALL
            .into_iter()
            .filter(|u| u.squad_upgrade() == Some(upgrade))
            .any(|u| self.has_doctrine_unlock(player_id, u))
    }

    /// Whether `sq` is the kind of squad `upgrade` is for (ignoring unlocks and price).
    fn commander_upgrade_fits(&self, sq: &Squad, upgrade: CommanderSquadUpgrade) -> bool {
        let Some(faction) = self.players.get(sq.owner as usize).map(|p| p.faction) else {
            return false;
        };
        if faction != upgrade.faction() {
            return false;
        }
        // `jaeger_officer_squad_mp` `squad_upgrade_ext.upgrades` is empty.
        if crate::is_jaeger_command_squad(sq) {
            return false;
        }
        let m64_upgrade = matches!(
            upgrade,
            CommanderSquadUpgrade::JaegerG43 | CommanderSquadUpgrade::HeavyEngineers
        );
        if upgrade.is_weapon() && !m64_upgrade && !sq.has_free_weapon_slot() {
            return false;
        }
        // Milestone 64: the Jaeger packages and Heavy Engineers ask the free slots their
        // retail items fill, supplied territory where retail asks it, and their exclusions.
        if m64_upgrade
            && (sq.free_weapon_slots()
                < crate::commanders::commander_weapon_packages::commander_upgrade_free_slots_needed(sq, upgrade)
                || !crate::commanders::commander_weapon_packages::commander_upgrade_retail_gate(
                    sq,
                    upgrade,
                    self.squad_in_supply(sq),
                ))
        {
            return false;
        }
        // When a live `RetailSquadKit` is loaded for `sq`, never offer a commander upgrade
        // that is absent from its retail `squad_upgrade_ext` (except base weapon-rack
        // pickups on squads with open weapon slots).
        if let Some(kit) = self.squad_kit(sq) {
            let rgd = upgrade.retail_path();
            let stem = rgd
                .rsplit('/')
                .next()
                .unwrap_or(rgd)
                .trim_end_matches(".rgd");
            let words: &[&str] = match upgrade {
                CommanderSquadUpgrade::ConscriptPpsh => &["ppsh", "assault_package"],
                CommanderSquadUpgrade::ConscriptPtrs => &["ptrs"],
                CommanderSquadUpgrade::JaegerG43 => &["light_infantry"],
                CommanderSquadUpgrade::InfraredStg44 => &["infrared"],
                CommanderSquadUpgrade::VolksMp40 => &["cqc", "mp40"],
                CommanderSquadUpgrade::VolksRepairKit => &["repair_kit", "repair_package"],
                CommanderSquadUpgrade::PanzerCommander => &["tank_commander", "panzer_commander"],
                CommanderSquadUpgrade::SpottingScope => &["optics", "scope"],
                CommanderSquadUpgrade::RiflemenM1919 => &["m1919"],
                CommanderSquadUpgrade::RearEchelonRifleGrenade => {
                    &["grenade_launcher", "rifle_grenade"]
                }
                CommanderSquadUpgrade::HeavyEngineers => &["heavy_squad", "heavy_engineer"],
                CommanderSquadUpgrade::CaptainBar => &["_bar"],
                CommanderSquadUpgrade::LieutenantBazooka => &["bazooka"],
                CommanderSquadUpgrade::ParatrooperM1919 => &["m1919"],
                CommanderSquadUpgrade::ParatrooperThompson => &["thompson"],
                CommanderSquadUpgrade::ParatrooperBazooka => &["bazooka"],
            };
            let rack_ok =
                stem.contains("weapon_rack") && kit.max_weapon_slots >= upgrade.weapon_slots();
            let kit_has = kit.upgrades.iter().any(|u| {
                u.stem == stem || {
                    let lc = u.stem.to_ascii_lowercase();
                    words.iter().any(|w| lc.contains(w))
                }
            });
            if !kit_has && !rack_ok {
                return false;
            }
        }
        match upgrade {
            CommanderSquadUpgrade::ConscriptPpsh | CommanderSquadUpgrade::ConscriptPtrs => {
                sq.role == SquadRole::LineInfantry && is_conscript(sq) && !sq.has_seven_man
            }
            CommanderSquadUpgrade::JaegerG43 => match sq.role {
                SquadRole::LineInfantry => !sq.has_upgrade(SquadUpgrade::Mg42Lmg),
                SquadRole::EliteInfantry => true,
                _ => false,
            },
            CommanderSquadUpgrade::InfraredStg44 => sq.role == SquadRole::EliteInfantry,
            CommanderSquadUpgrade::VolksMp40 => {
                sq.role == SquadRole::LineInfantry && !sq.has_upgrade(SquadUpgrade::Stg44)
            }
            CommanderSquadUpgrade::VolksRepairKit => sq.role == SquadRole::LineInfantry,
            CommanderSquadUpgrade::PanzerCommander => is_okw_panzer(sq),
            CommanderSquadUpgrade::SpottingScope => {
                sq.role.is_vehicle() && !sq.role.is_team_weapon()
            }
            CommanderSquadUpgrade::RiflemenM1919 => {
                sq.role == SquadRole::LineInfantry
                    && self.players.get(sq.owner as usize).is_some_and(|p| {
                        dist_sq(sq.x, sq.z, p.hq_x, p.hq_z)
                            <= COMMANDER_WEAPON_RACK_RADIUS_M * COMMANDER_WEAPON_RACK_RADIUS_M
                    })
                    && self.has_building(sq.owner, BuildingKind::Hq)
            }
            CommanderSquadUpgrade::RearEchelonRifleGrenade => sq.role == SquadRole::Pioneer,
            CommanderSquadUpgrade::HeavyEngineers => sq.role == SquadRole::Pioneer,
            CommanderSquadUpgrade::CaptainBar | CommanderSquadUpgrade::LieutenantBazooka => {
                upgrade.field_upgrade_squad() == Some(sq.retail_squad.as_str())
                    && sq.free_weapon_slots() >= upgrade.weapon_slots()
                    && self.squad_in_supply(sq)
            }
            CommanderSquadUpgrade::ParatrooperM1919 => {
                sq.retail_squad.starts_with("paratrooper") && sq.free_weapon_slots() >= 1
            }
            CommanderSquadUpgrade::ParatrooperThompson
            | CommanderSquadUpgrade::ParatrooperBazooka => {
                sq.retail_squad.starts_with("paratrooper")
                    && sq.free_weapon_slots() >= upgrade.weapon_slots()
            }
        }
    }

    /// The commander-granted (and Anvil) upgrades `squad_id` of `player_id` may buy right
    /// now, for the squad card's upgrade buttons; one bought while the squad fits another
    /// upgrade waits its turn ([`crate::squads::upgrade_queue`]). Empty while the squad
    /// retreats or is not the player's.
    pub fn commander_unlocked_squad_upgrades(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
    ) -> Vec<CommanderSquadUpgrade> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        if sq.owner != player_id
            || sq.models == 0
            || sq.retreating
        {
            return Vec::new();
        }
        // Bought and not fitted yet: neither those nor what they exclude is on offer.
        let mut taken = sq.commander_upgrades.clone();
        taken.extend(sq.pending_commander_upgrade.map(|(u, _)| u));
        taken.extend(
            self.m23
                .upgrade_queue
                .get(&squad_id)
                .into_iter()
                .flatten()
                .filter_map(|q| q.commander.map(|(u, _)| u)),
        );
        CommanderSquadUpgrade::ALL
            .into_iter()
            .filter(|u| !taken.contains(u))
            .filter(|u| !u.excludes().iter().any(|x| taken.contains(x)))
            .filter(|&u| self.commander_upgrade_unlocked(player_id, u))
            .filter(|&u| self.commander_upgrade_fits(sq, u))
            // Bought already on the squad's own card.
            .filter(|&u| {
                let stem = doctrine_key(u.retail_path());
                !self.squad_kit_state(squad_id).is_some_and(|s| {
                    s.installed_kit_upgrades.contains(stem)
                        || s.pending_kit_upgrade.as_ref().is_some_and(|p| p.0 == stem)
                })
            })
            .collect()
    }

    /// Buy `upgrade` for `squad_id` when it is on offer and affordable.
    pub(crate) fn upgrade_squad_commander(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        upgrade: CommanderSquadUpgrade,
    ) {
        if self.is_fitting_upgrade(squad_id) {
            return;
        }
        if !self
            .commander_unlocked_squad_upgrades(player_id, squad_id)
            .contains(&upgrade)
        {
            return;
        }
        let Some(((mp, mun, fuel), secs, slots)) = self.squads.get(&squad_id).map(|s| {
            // Field upgrades take weapon slots; the single M1919A6 is the cheaper one-slot
            // package (`paratrooper_m1919a6_lmg_1_mp`). Milestone 64: the Jaeger packages and
            // Heavy Engineers hold the slots of their retail items from the purchase on.
            if upgrade.is_field_upgrade() {
                upgrade.cost_for_free_slots(s.free_weapon_slots())
            } else {
                (
                    crate::commanders::commander_weapon_packages::commander_upgrade_cost(s, upgrade),
                    upgrade.install_secs(),
                    crate::commanders::commander_weapon_packages::commander_upgrade_slots(s, upgrade),
                )
            }
        }) else {
            return;
        };
        let r = &mut self.players[player_id as usize].resources;
        if r.manpower < mp || r.munitions < mun || r.fuel < fuel {
            return;
        }
        r.manpower -= mp;
        r.munitions -= mun;
        r.fuel -= fuel;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if slots > 0 {
            sq.commander_weapon_slots = sq.commander_weapon_slots.saturating_add(slots);
            sq.refresh_weapon_slots();
        }
        sq.pending_upgrade_refund = Some((mp, mun, fuel));
        let (x, z) = (sq.x, sq.z);
        let label = if secs <= 0.0 {
            sq.commander_upgrades.push(upgrade);
            apply_commander_upgrade(sq, upgrade)
        } else {
            sq.pending_commander_upgrade = Some((upgrade, secs));
            "FITTING UPGRADE..."
        };
        self.push_ticker(x, z, label, TickerKind::Xp);
    }

    /// Whether `squad_id` (of `player_id`) carries Panzer Tactician smoke dischargers.
    pub fn has_commander_smoke(&self, player_id: PlayerId, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        sq.owner == player_id
            && sq.models > 0
            && sq.role.is_vehicle()
            && !sq.role.is_team_weapon()
            && self
                .players
                .get(player_id as usize)
                .is_some_and(|p| p.faction == Faction::Wehrmacht)
            && self.has_doctrine_unlock(player_id, DoctrineUnlock::PanzerTactician)
    }

    /// Panzer Tactician: the vehicle smokes itself (free, 60 s recharge).
    pub(crate) fn pop_vehicle_smoke(&mut self, player_id: PlayerId, squad_id: SquadId) {
        if !self.has_commander_smoke(player_id, squad_id) {
            return;
        }
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if sq.smoke_cd_secs > 0.0 {
            return;
        }
        sq.smoke_cd_secs = VEHICLE_SMOKE_RECHARGE_SECS;
        let (x, z) = (sq.x, sq.z);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.smoke_clouds.push(SmokeCloud {
            id,
            x,
            z,
            radius: SMOKE_ZONE_RADIUS,
            remaining_secs: SMOKE_ZONE_SECS,
        });
        self.push_ticker(x, z, "SMOKE DISCHARGERS!", TickerKind::Xp);
    }

    /// Whether Soviet Conscripts and Penal Battalions of `player_id` may repair (Conscript
    /// Repair Kit commander passive).
    pub fn can_conscript_repair(&self, player_id: PlayerId) -> bool {
        self.players
            .get(player_id as usize)
            .is_some_and(|p| p.faction == Faction::Soviet)
            && self.has_doctrine_unlock(player_id, DoctrineUnlock::ConscriptRepairKit)
    }

    /// Whether `squad_id` may repair vehicles: engineers always, Conscripts and Penal
    /// Battalions with the Conscript Repair Kit, Volksgrenadiers with their repair kit, US
    /// Forces dismounted vehicle crews (`vehicle_crew_repair_ability_mp`).
    pub fn can_squad_repair_vehicles(&self, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.role == SquadRole::Pioneer || sq.retail_squad == crate::US_VEHICLE_CREW_SQUAD {
            return true;
        }
        if sq
            .commander_upgrades
            .contains(&CommanderSquadUpgrade::VolksRepairKit)
        {
            return true;
        }
        // Milestone 72 (BUG-360): whoever has a repair ability open on the card may repair:
        // the Panzergrenadiers' and Volksgrenadiers' support packages, the Infantry Section
        // under Defensive Operations.
        let open = self.squad_kit(sq).is_some_and(|k| {
            k.abilities.iter().any(|a| {
                a.archetype == crate::squad_kits::AbilityArchetype::Repair
                    && a.stem.contains("repair")
                    && !a.gates.is_empty()
                    && self.ability_displayed(sq, a)
                    && !matches!(
                        self.ability_lock(sq, a),
                        Some(
                            crate::abilities::squad_kit_card::AbilityLockReason::Tech
                                | crate::abilities::squad_kit_card::AbilityLockReason::Commander
                                | crate::abilities::squad_kit_card::AbilityLockReason::Vet(_)
                        )
                    )
            })
        });
        if open {
            return true;
        }
        (is_penal(sq) || (sq.role == SquadRole::LineInfantry && is_conscript(sq)))
            && self.can_conscript_repair(sq.owner)
    }

    /// Extra field defenses a commander passive lets `squad_id` build: Wehrmacht Entrenching
    /// Tools (slit trench, sandbags, wire for Grenadiers and Pioneers), British Defensive
    /// Operations (sandbags and wire for Infantry Sections).
    pub(crate) fn commander_field_defense(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
        kind: FieldDefenseKind,
    ) -> bool {
        let (Some(sq), Some(faction)) = (
            self.squads.get(&squad_id),
            self.players.get(player_id as usize).map(|p| p.faction),
        ) else {
            return false;
        };
        match faction {
            Faction::Wehrmacht => {
                matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer)
                    && matches!(
                        kind,
                        FieldDefenseKind::SlitTrench
                            | FieldDefenseKind::Sandbags
                            | FieldDefenseKind::BarbedWire
                    )
                    && self.has_doctrine_unlock(player_id, DoctrineUnlock::EntrenchingTools)
            }
            Faction::British => {
                sq.role == SquadRole::LineInfantry
                    && matches!(
                        kind,
                        FieldDefenseKind::Sandbags | FieldDefenseKind::BarbedWire
                    )
                    && self.has_doctrine_unlock(player_id, DoctrineUnlock::DefensiveOperations)
            }
            _ => false,
        }
    }

    /// Whether US Forces Riflemen of `player_id` may lay sandbags and mines (Riflemen Field
    /// Defenses: retail `aef_sandbags` and `aef_mine_riflemen_mp` require it).
    pub fn riflemen_field_defenses(&self, player_id: PlayerId) -> bool {
        self.has_doctrine_unlock(player_id, DoctrineUnlock::RiflemenFieldDefenses)
    }

    /// Whether `defense_id` has been hardened by Improved Fortification.
    pub fn emplacement_fortified(&self, defense_id: u32) -> bool {
        self.fortified_defenses.contains(&defense_id)
    }

    /// Whether `player_id` may buy Improved Fortification for `defense_id` now.
    pub fn can_fortify_emplacement(&self, player_id: PlayerId, defense_id: u32) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let Some(d) = self.field_defenses.iter().find(|d| d.id == defense_id) else {
            return false;
        };
        let (mp, mun, fuel) = IMPROVED_FORTIFICATION_COST;
        p.faction == Faction::British
            && d.owner == player_id
            && !d.destroyed
            && d.build_progress >= 1.0
            && d.kind.is_british_emplacement()
            && !self.fortified_defenses.contains(&defense_id)
            && self.has_doctrine_unlock(player_id, DoctrineUnlock::ImprovedFortification)
            && p.resources.manpower >= mp
            && p.resources.munitions >= mun
            && p.resources.fuel >= fuel
    }

    /// Improved Fortification: +20% maximum (and current) health on one emplacement.
    pub(crate) fn fortify_emplacement(&mut self, player_id: PlayerId, defense_id: u32) {
        if !self.can_fortify_emplacement(player_id, defense_id) {
            return;
        }
        let (mp, mun, fuel) = IMPROVED_FORTIFICATION_COST;
        let r = &mut self.players[player_id as usize].resources;
        r.manpower -= mp;
        r.munitions -= mun;
        r.fuel -= fuel;
        self.fortified_defenses.insert(defense_id);
        let mut at = None;
        if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == defense_id) {
            d.max_hp *= IMPROVED_FORTIFICATION_HP_MULT;
            d.hp *= IMPROVED_FORTIFICATION_HP_MULT;
            at = Some((d.x, d.z));
        }
        if let Some((x, z)) = at {
            self.push_ticker(x, z, "IMPROVED FORTIFICATION", TickerKind::Xp);
        }
    }

    /// Base research effects on a squad as it is fielded: Bolster Squads (one more soldier
    /// for Infantry Sections and Royal Engineers) and Mobilize Reserves (Penal Battalion
    /// veterancy).
    pub(crate) fn apply_base_tech_to_spawn(&self, player_id: PlayerId, sq: &mut Squad) {
        if self.has_building_tech(player_id, BuildingTech::BritishBolsterSquads)
            && is_bolster_squad(sq)
        {
            sq.max_models += 1;
            sq.models += 1;
            sq.model_hps.push(sq.hp_per_model);
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
            sq.slot_offsets.push((0.0, 2.2));
        }
        if self.has_building_tech(player_id, BuildingTech::SovietMobilizeReserves) && is_penal(sq) {
            sq.bulletin_mods.experience *= PENAL_MOBILIZE_XP_MULT;
        }
    }

    fn on_building_tech_finished(&mut self, player_id: PlayerId, tech: BuildingTech) {
        match tech {
            BuildingTech::BritishBolsterSquads => {
                for sq in self.squads.values_mut().filter(|s| s.owner == player_id) {
                    if is_bolster_squad(sq) {
                        // A free slot: the squad reinforces up to five.
                        sq.max_models += 1;
                        sq.slot_offsets.push((0.0, 2.2));
                    }
                }
            }
            BuildingTech::SovietMobilizeReserves => {
                for sq in self.squads.values_mut().filter(|s| s.owner == player_id) {
                    if is_penal(sq) {
                        sq.bulletin_mods.experience *= PENAL_MOBILIZE_XP_MULT;
                    }
                }
            }
            BuildingTech::UsfActivatePlatoon
            | BuildingTech::UsfActivateCompany
            | BuildingTech::UsfActivateBattalion => {
                // The post sets up beside the HQ and announces itself; its officer reports.
                self.raise_usf_post(player_id, tech);
                return;
            }
            _ => {}
        }
        if let Some((x, z)) = self
            .players
            .get(player_id as usize)
            .map(|p| (p.hq_x, p.hq_z))
        {
            self.push_ticker(
                x,
                z,
                format!("{} READY!", tech.label().to_uppercase()),
                TickerKind::Xp,
            );
        }
    }

    /// Per tick: base research timers, the free Mobilize Reserves at T4, commander upgrade
    /// fitting, OKW Repair Pioneers and Spotting Scopes.
    pub(crate) fn step_base_tech(&mut self) {
        let mut finished: Vec<(PlayerId, BuildingTech)> = Vec::new();
        for p in &mut self.players {
            let mut done = Vec::new();
            for (tech, left) in p.building_tech_research.iter_mut() {
                *left -= SIM_DT;
                if *left <= 0.0 {
                    done.push(*tech);
                }
            }
            for tech in done {
                p.building_tech_research.remove(&tech);
                p.building_techs.insert(tech);
                finished.push((p.id, tech));
            }
        }
        // The finished Mechanized Armor Kampaneya grants Mobilize Reserves for free.
        let soviet_t4: Vec<PlayerId> = self
            .players
            .iter()
            .filter(|p| {
                p.faction == Faction::Soviet
                    && !p
                        .building_techs
                        .contains(&BuildingTech::SovietMobilizeReserves)
            })
            .map(|p| p.id)
            .filter(|&pid| self.has_building(pid, BuildingKind::TankDepot))
            .collect();
        for pid in soviet_t4 {
            let p = &mut self.players[pid as usize];
            if let Some(left) = p
                .building_tech_research
                .remove(&BuildingTech::SovietMobilizeReserves)
            {
                // Refund a research the free grant overtook.
                let _ = left;
                let (mp, mun, fuel) = BuildingTech::SovietMobilizeReserves.cost();
                p.resources.manpower += mp;
                p.resources.munitions += mun;
                p.resources.fuel += fuel;
            }
            p.building_techs
                .insert(BuildingTech::SovietMobilizeReserves);
            finished.push((pid, BuildingTech::SovietMobilizeReserves));
        }
        for (pid, tech) in finished {
            self.on_building_tech_finished(pid, tech);
        }
        self.step_commander_upgrades();
        self.step_spotting_scopes();
    }

    /// Milestone 72 (BUG-376): the squad's own kit package behind a commander upgrade's
    /// button. The PPSh, MP40, Thompson, infrared StG, repair kit, rifle grenade, tank
    /// commander and scope buttons used to apply invented multipliers (or nothing) while the
    /// same package on the squad's card handed out the retail weapons.
    fn commander_kit_package(
        &self,
        sq: &Squad,
        upgrade: CommanderSquadUpgrade,
    ) -> Option<crate::squad_kits::RetailSquadUpgradeSpec> {
        use CommanderSquadUpgrade as C;
        if !matches!(
            upgrade,
            C::ConscriptPpsh
                | C::InfraredStg44
                | C::VolksMp40
                | C::VolksRepairKit
                | C::PanzerCommander
                | C::SpottingScope
                | C::RearEchelonRifleGrenade
                | C::ParatrooperThompson
        ) {
            return None;
        }
        self.squad_kit(sq)?
            .upgrade(doctrine_key(upgrade.retail_path()))
            .cloned()
    }

    pub(crate) fn step_commander_upgrades(&mut self) {
        let mut packages = Vec::new();
        for sq in self.squads.values() {
            if let Some((upgrade, left)) = sq.pending_commander_upgrade
                && left - SIM_DT <= 0.0
                && sq.models > 0
                && !sq.commander_upgrades.contains(&upgrade)
                && let Some(u) = self.commander_kit_package(sq, upgrade)
            {
                packages.push((sq.id, upgrade, u));
            }
        }
        for (id, upgrade, u) in packages {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.pending_commander_upgrade = None;
                sq.commander_upgrades.push(upgrade);
                // The package counts the slots it fills itself.
                sq.commander_weapon_slots = sq
                    .commander_weapon_slots
                    .saturating_sub(upgrade.weapon_slots());
            }
            self.install_kit_upgrade(id, &u);
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.refresh_weapon_slots();
            }
        }
        let mut tickers: Vec<(f32, f32, &'static str)> = Vec::new();
        for sq in self.squads.values_mut() {
            let Some((upgrade, left)) = sq.pending_commander_upgrade else {
                continue;
            };
            if sq.models == 0 {
                sq.pending_commander_upgrade = None;
                continue;
            }
            let left = left - SIM_DT;
            if left > 0.0 {
                sq.pending_commander_upgrade = Some((upgrade, left));
                continue;
            }
            sq.pending_commander_upgrade = None;
            if !sq.commander_upgrades.contains(&upgrade) {
                sq.commander_upgrades.push(upgrade);
                let label = apply_commander_upgrade(sq, upgrade);
                tickers.push((sq.x, sq.z, label));
            }
        }
        for (x, z, label) in tickers {
            self.push_ticker(x, z, label, TickerKind::Xp);
        }
    }

    /// Spotting Scope: a vehicle that stands still sees twice as far.
    fn step_spotting_scopes(&mut self) {
        for sq in self.squads.values_mut() {
            // A scope fitted as its kit package carries the retail sight itself (BUG-343).
            let fitted =
                |u: &String| u == doctrine_key(CommanderSquadUpgrade::SpottingScope.retail_path());
            if !sq
                .commander_upgrades
                .contains(&CommanderSquadUpgrade::SpottingScope)
                || sq.installed_upgrades.iter().any(fitted)
            {
                continue;
            }
            let still = sq.cur_speed < 0.1 && sq.target_pos.is_none() && sq.waypoints.is_empty();
            if still && sq.scope_sight_bonus <= 0.0 {
                let bonus = sq.vision_radius * (SPOTTING_SCOPE_SIGHT_MULT - 1.0);
                sq.vision_radius += bonus;
                sq.scope_sight_bonus = bonus;
            } else if !still && sq.scope_sight_bonus > 0.0 {
                sq.vision_radius = (sq.vision_radius - sq.scope_sight_bonus).max(1.0);
                sq.scope_sight_bonus = 0.0;
            }
        }
    }
}
