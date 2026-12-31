//! Milestone 70 (sim lane): intel bulletins reach everything the sim fields (BUG-290).
//!
//! Every bulletin a lobby can pick is equipped; the ones that used to do nothing named an
//! ability, upgrade, emplacement or aura the sim already had without asking the bulletins
//! about it. [`SimWorld::effective_ability`] and [`SimWorld::effective_upgrade`] are the one
//! place a squad card's numbers meet its owner's bulletins.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use crate::protocol::{BulletinApply, BulletinFilter, BulletinModifier, BulletinStat, UnitBody};
use crate::squad_kits::{RetailAbilitySpec, RetailSquadUpgradeSpec};
use crate::{Faction, FieldDefenseKind, PlayerId, RetailUnitIdentity, SimWorld, Squad, SquadId};

/// Milestone 70 sim state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M70State {
    /// Players whose retail loadout came in by command ([`crate::SimCommand::SetRetailLoadout`]).
    #[serde(default)]
    pub loadouts_set: BTreeSet<PlayerId>,
    /// Squads sent to cut barbed wire.
    #[serde(default)]
    pub wire_cuts: crate::vehicles::vehicle_crush::WireCuts,
    /// BUG-685: finished wire that waits for its builders to come back round it, by the
    /// defense's id, and for how many ticks it has.
    #[serde(default)]
    pub(crate) wire_gates: BTreeMap<u32, u8>,
    /// What hulls crushed and engineers cut in the last two seconds.
    #[serde(default)]
    pub crush_events: Vec<crate::vehicles::vehicle_crush::CrushEvent>,
    #[serde(default)]
    pub next_crush_id: u64,
    /// The wrecks and defenses stamped on the nav grid for vehicles.
    #[serde(default)]
    pub(crate) bars: Vec<crate::vehicles::vehicle_crush::VehicleBar>,
    /// Rolls drawn so far for fire at structures (BUG-288).
    #[serde(default)]
    pub(crate) structure_rolls: u32,
    /// The weapon whose shell the next blast is, when it is a gun's own.
    #[serde(skip)]
    pub(crate) blast_shell: Option<crate::combat::structure_armor::BlastShell>,
    /// Wall panels of the map houses read from the live archive, by house (BUG-301).
    #[serde(default)]
    pub houses: BTreeMap<u32, crate::garrison::house_durability::HousePanels>,
    /// The `cover_table` of the round bursting now: what soldiers in each kind of cover take
    /// of it ([`SimWorld::shell_cover_rows`]); `None` for a blast with no weapon file.
    #[serde(skip)]
    pub(crate) blast_cover: Option<crate::stats::WeaponCoverTable>,
    /// The mortar, howitzer or launcher whose shell is bursting now
    /// ([`SimWorld::reveal_shelling`]).
    #[serde(skip)]
    pub(crate) shelling: Option<crate::indirect::shelling_reveal::ShellPiece>,
}

/// Seconds into a match during which [`crate::SimCommand::SetRetailLoadout`] is accepted: long
/// enough for a session's input delay, too short to train anything.
pub const LOADOUT_WINDOW_TICKS: u64 = 3 * crate::SIM_TICK_HZ as u64;

/// Ability and upgrade stems on the retail cards of each army's fielded squads.
struct FieldedStems {
    abilities: BTreeSet<(u8, String)>,
    upgrades: BTreeSet<(u8, String)>,
}

fn army_key(f: Faction) -> u8 {
    Faction::all().iter().position(|x| *x == f).unwrap_or(0) as u8
}

fn fielded_stems() -> &'static FieldedStems {
    static STEMS: OnceLock<FieldedStems> = OnceLock::new();
    STEMS.get_or_init(|| {
        let mut out = FieldedStems {
            abilities: BTreeSet::new(),
            upgrades: BTreeSet::new(),
        };
        for (sbps, kit) in crate::squad_kits::offline_squad_kits().iter() {
            let Some(unit) = RetailUnitIdentity::by_sbps(sbps) else {
                continue;
            };
            let army = army_key(unit.faction);
            out.abilities
                .extend(kit.abilities.iter().map(|a| (army, a.stem.clone())));
            out.upgrades
                .extend(kit.upgrades.iter().map(|u| (army, u.stem.clone())));
        }
        // The Universal Carrier's packages are bought outside its card (`m56`).
        for stem in [crate::vehicles::universal_carrier::UC_VICKERS_STEM, crate::vehicles::universal_carrier::UC_WASP_STEM] {
            out.upgrades
                .insert((army_key(Faction::British), stem.to_string()));
        }
        out
    })
}

/// Whether a squad `faction` fields has `stem` on its command card.
pub fn fielded_kit_ability(faction: Faction, stem: &str) -> bool {
    fielded_stems()
        .abilities
        .contains(&(army_key(faction), stem.to_string()))
}

/// Whether a squad `faction` fields can buy the upgrade `stem`.
pub fn fielded_kit_upgrade(faction: Faction, stem: &str) -> bool {
    fielded_stems()
        .upgrades
        .contains(&(army_key(faction), stem.to_string()))
}

/// An officer aura an intel bulletin adds (`add_aura` of its reward upgrade).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfficerAura {
    pub faction: Faction,
    /// `intel_bag.server_item.server_id` of the bulletin.
    pub server_id: u32,
    /// `add_aura/aura`, also the key of the effect on a squad.
    pub aura: &'static str,
    /// `area_info/radius`.
    pub radius_m: f32,
    /// `required_any_in_list` unit or squad types that carry it.
    pub officers: &'static [&'static str],
    /// `received_suppression_squad_modifier` on the owner's infantry nearby.
    pub received_suppression: f32,
    /// `accuracy_weapon_modifier` on hardpoint 1 of the owner's infantry nearby.
    pub accuracy: f32,
}

/// The two retail aura bulletins, from live `AttribArchive.sga`: "Officer Rally"
/// (`officer_suppression_resist_mp`, x0.9 although its text says 6%, exclusive) and "Make
/// Every Shot Count" (`sturmoffizier_accuracy_mp`, x1.02).
pub const OFFICER_AURAS: [OfficerAura; 2] = [
    OfficerAura {
        faction: Faction::UsForces,
        server_id: 395_926,
        aura: "officer_suppression_resist_mp",
        radius_m: 10.0,
        officers: &["aef_lieutenant", "aef_captain", "aef_major"],
        received_suppression: 0.9,
        accuracy: 1.0,
    },
    OfficerAura {
        faction: Faction::Okw,
        server_id: 396_526,
        aura: "sturmoffizier_accuracy_mp",
        radius_m: 20.0,
        officers: &["sturmoffizier"],
        received_suppression: 1.0,
        accuracy: 1.02,
    },
];

/// The aura bulletin of `faction`, if retail has one.
pub fn officer_aura(faction: Faction) -> Option<&'static OfficerAura> {
    OFFICER_AURAS.iter().find(|a| a.faction == faction)
}

/// Seconds an aura effect outlives the last check that found the squad inside.
const AURA_LINGER_SECS: f32 = 0.5;

/// Emplacements and base attendants the sim fields without a squad, by the unit type retail
/// bulletins name, and what of them a bulletin scales.
const EMPLACEMENT_BULLETINS: [(Faction, &str, BulletinStat); 4] = [
    (Faction::Okw, "pak43_atgun", BulletinStat::Reload),
    (
        Faction::British,
        "brits_17_pounder_atgun",
        BulletinStat::Reload,
    ),
    (Faction::British, "brits_bofors", BulletinStat::Armor),
    (Faction::British, "brit_medic", BulletinStat::MaxSpeed),
];

/// Whether `m` scales an emplacement or medic of `faction` ([`SimWorld::unit_type_bulletin_mult`]).
pub(crate) fn emplacement_modifier(faction: Faction, m: &BulletinModifier) -> bool {
    matches!(m.apply, BulletinApply::Weapon(1) | BulletinApply::Entity)
        && EMPLACEMENT_BULLETINS.iter().any(|(f, t, s)| {
            *f == faction && *s == m.stat && m.filter == BulletinFilter::UnitType(t)
        })
}

/// The unit type a bulletin names for a field defense.
fn defense_unit_type(kind: FieldDefenseKind) -> Option<&'static str> {
    match kind {
        FieldDefenseKind::Pak43 => Some("pak43_atgun"),
        FieldDefenseKind::SeventeenPounder => Some("brits_17_pounder_atgun"),
        FieldDefenseKind::Bofors => Some("brits_bofors"),
        _ => None,
    }
}

/// Vehicle guns besides the main one whose suppression a bulletin raises: "Massacre" makes
/// the Ostwind's hull MG34 suppress (+0.00007 a round; retail gives it none).
pub(crate) const SECONDARY_GUN_BULLETINS: [(&str, u8); 1] = [("ostwind_squad_mp", 2)];

/// The slot weapon the sim hands out for the retail weapon `stem`. Retail has two
/// Panzerschreck files; the sim fields the one launcher for every German army.
pub(crate) fn fielded_slot_weapon(stem: &'static str) -> &'static str {
    match stem {
        "panzerschreck_atw_mp" => "panzerschreck_54_atw_mp",
        s => s,
    }
}

impl SimWorld {
    /// Fit the suppression bulletins of `player_id` to the hull and turret machine guns of a
    /// `retail_squad` vehicle about to spawn.
    pub(crate) fn fit_secondary_bulletins(
        &self,
        player_id: PlayerId,
        retail_squad: &str,
        guns: &mut [crate::vehicles::vehicle_secondary_weapons::VehicleSecondaryWeapon],
    ) {
        let Some(unit) = RetailUnitIdentity::by_sbps(retail_squad) else {
            return;
        };
        for gun in guns {
            if SECONDARY_GUN_BULLETINS.contains(&(unit.sbps, gun.hardpoint)) {
                gun.weapon.suppression_per_shot = self.unit_hardpoint_bulletin(
                    player_id,
                    unit,
                    gun.hardpoint,
                    BulletinStat::Suppression,
                    gun.weapon.suppression_per_shot,
                );
            }
        }
    }

    /// `base` with `player_id`'s bulletins on `stat` of hardpoint `hp` of `unit`.
    fn unit_hardpoint_bulletin(
        &self,
        player_id: PlayerId,
        unit: &RetailUnitIdentity,
        hp: u8,
        stat: BulletinStat,
        base: f32,
    ) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return base;
        };
        p.retail_bulletins
            .iter()
            .flatten()
            .filter_map(|id| crate::RetailBulletin::by_server_id(*id))
            .flat_map(|row| row.modifiers_for(p.faction))
            .filter(|m| {
                m.stat == stat && m.apply == BulletinApply::Weapon(hp) && unit.matches(m.filter)
            })
            .fold(base, |acc, m| m.apply_to(acc))
    }

    /// Kit ability `a` as `sq` uses it now: its veterancy ([`crate::abilities::squad_kit_barrages::vet_ability`]) and
    /// its owner's intel bulletins on price, recharge, range and duration.
    pub fn effective_ability(&self, sq: &Squad, a: &RetailAbilitySpec) -> RetailAbilitySpec {
        let mut out = crate::abilities::squad_kit_barrages::vet_ability(sq, a);
        let mult = |stat| self.bulletin_target_mult(sq.owner, &a.stem, stat);
        out.cost_mun *= mult(BulletinStat::AbilityMunitionCost);
        out.recharge_secs *= mult(BulletinStat::AbilityRecharge);
        out.range_max *= mult(BulletinStat::AbilityRange);
        // M75 (BUG-410): suppressed infantry reach 67% as far.
        out.range_max *= crate::abilities::grenade_aim::suppressed_range_mult(sq);
        out.duration_secs *= mult(BulletinStat::AbilityDuration);
        out
    }

    /// Kit upgrade `u` at the price and install time `player_id` gets with their bulletins.
    pub fn effective_upgrade(
        &self,
        player_id: PlayerId,
        u: &RetailSquadUpgradeSpec,
    ) -> RetailSquadUpgradeSpec {
        let mut out = u.clone();
        let mult = |stat| self.bulletin_target_mult(player_id, &u.stem, stat);
        out.cost_mp *= mult(BulletinStat::UpgradeManpowerCost);
        out.cost_mun *= mult(BulletinStat::UpgradeMunitionCost);
        out.cost_fuel *= mult(BulletinStat::UpgradeFuelCost);
        out.time_secs *= mult(BulletinStat::UpgradeTime);
        out
    }

    /// Multiplier `player_id`'s bulletins put on `stat` of everything of the retail unit
    /// type `unit_type` that the sim fields without a squad (emplacements, base medics).
    pub fn unit_type_bulletin_mult(
        &self,
        player_id: PlayerId,
        unit_type: &str,
        stat: BulletinStat,
    ) -> f32 {
        let Some(p) = self.players.get(player_id as usize) else {
            return 1.0;
        };
        p.retail_bulletins
            .iter()
            .flatten()
            .filter_map(|id| crate::RetailBulletin::by_server_id(*id))
            .flat_map(|row| row.modifiers_for(p.faction))
            .filter(|m| {
                m.stat == stat && matches!(m.filter, BulletinFilter::UnitType(t) if t == unit_type)
            })
            .fold(1.0, |acc, m| m.apply_to(acc))
    }

    /// Bulletin multiplier on `stat` of the field defense `kind` of `player_id`.
    pub(crate) fn defense_bulletin_mult(
        &self,
        player_id: PlayerId,
        kind: FieldDefenseKind,
        stat: BulletinStat,
    ) -> f32 {
        defense_unit_type(kind).map_or(1.0, |t| self.unit_type_bulletin_mult(player_id, t, stat))
    }

    /// [`crate::SimCommand::SetRetailLoadout`]: the commanders and bulletins a player picked in
    /// the lobby, once, at the start of the match. A session sends every seat's loadout this
    /// way so all peers equip the same.
    pub(crate) fn set_retail_loadout(
        &mut self,
        player_id: PlayerId,
        commanders: [Option<u32>; 3],
        bulletins: [Option<u32>; 3],
    ) {
        if self.tick > LOADOUT_WINDOW_TICKS || !self.m70.loadouts_set.insert(player_id) {
            return;
        }
        self.set_player_retail_commanders(player_id, commanders);
        self.set_player_retail_bulletins(player_id, bulletins);
    }

    /// Put `player_id`'s just-equipped bulletins on the squads it already fields: the ones
    /// every army starts with are on the map before any loadout is known. Only at the start
    /// of a match, and only on a squad no bulletin has touched.
    pub(crate) fn refit_starting_squads(&mut self, player_id: PlayerId) {
        if self.tick > LOADOUT_WINDOW_TICKS {
            return;
        }
        let ids: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.owner == player_id
                    && s.bulletin_mods.is_neutral()
                    && s.bulletin_weapon_types.is_empty()
            })
            .map(|s| s.id)
            .collect();
        for id in ids {
            let sbps = self.squads[&id].retail_squad.clone();
            let mods = self.unit_bulletin_mods(player_id, &sbps);
            let types = self.squad_weapon_type_bulletin_mods(player_id, &sbps);
            let mut guns = self.squads[&id].secondary_weapons.clone();
            self.fit_secondary_bulletins(player_id, &sbps, &mut guns);
            let sq = self.squads.get_mut(&id).expect("squad");
            mods.apply_squad(sq);
            for slot in &mut sq.slot_weapons {
                let stem = slot.weapon.weapon_stem.to_string();
                mods.apply_weapon(&mut slot.weapon);
                for t in &types {
                    t.apply(&stem, &mut slot.weapon);
                }
            }
            sq.secondary_weapons = guns;
            sq.bulletin_mods = mods;
            sq.bulletin_weapon_types = types;
        }
    }

    /// One Milestone 70 tick.
    pub(crate) fn step_m70(&mut self) {
        self.expire_crush_events();
        self.step_wire_cuts();
        if self.tick.is_multiple_of(2) {
            self.step_officer_auras();
        }
    }

    /// The infantry near an officer whose owner equipped the army's aura bulletin.
    fn step_officer_auras(&mut self) {
        let mut inside: BTreeMap<SquadId, &'static OfficerAura> = BTreeMap::new();
        for p in &self.players {
            let Some(aura) = officer_aura(p.faction) else {
                continue;
            };
            if !p.retail_bulletins.contains(&Some(aura.server_id)) {
                continue;
            }
            let officers: Vec<(f32, f32)> = self
                .squads
                .values()
                .filter(|s| s.owner == p.id && s.models > 0)
                .filter(|s| {
                    RetailUnitIdentity::by_sbps(&s.retail_squad).is_some_and(|u| {
                        u.unit_types
                            .iter()
                            .chain(u.squad_types)
                            .any(|t| aura.officers.contains(t))
                    })
                })
                .map(|s| (s.x, s.z))
                .collect();
            if officers.is_empty() {
                continue;
            }
            for s in self
                .squads
                .values()
                .filter(|s| s.owner == p.id && s.models > 0)
            {
                let infantry = RetailUnitIdentity::by_sbps(&s.retail_squad)
                    .map_or(!s.role.is_vehicle(), |u| u.body != UnitBody::Vehicle);
                let r2 = aura.radius_m * aura.radius_m;
                if infantry
                    && officers
                        .iter()
                        .any(|&(x, z)| crate::dist_sq(x, z, s.x, s.z) <= r2)
                {
                    inside.insert(s.id, aura);
                }
            }
        }
        for (id, aura) in inside {
            self.refresh_aura_buff(
                id,
                aura.aura,
                aura.received_suppression,
                aura.accuracy,
                AURA_LINGER_SECS,
            );
        }
    }
}
