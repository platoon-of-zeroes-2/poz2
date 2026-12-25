//! Retail commander doctrine abilities as generic sim effects.
//!
//! Every retail multiplayer commander slots five `attrib/commander_ability/**` files.
//! [`crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES`] holds what each of those 218 files
//! fields (its squad blueprints, abilities, upgrade and weapons, from the retail catalog),
//! and [`DoctrineAbility::effect`] turns that into one of a few execution primitives the sim
//! runs for any commander:
//!
//! - [`DoctrineEffect::CallIn`]: spawn the retail squad blueprint(s), off-map for vehicles,
//!   at the HQ for infantry and team weapons, or dropped on the target for paradrops.
//! - [`DoctrineEffect::Barrage`]: off-map artillery, rocket, bomb and strafing salvos, smoke
//!   barrages and overwatch loiters, landing over the target.
//! - [`DoctrineEffect::Recon`]: reveal the fog over the target for a while.
//! - [`DoctrineEffect::Buff`]: a timed bonus on the caster's squads (For Mother Russia,
//!   Fast March, Hold the Line, ...), or [`DoctrineEffect::MarkTarget`] on enemy vehicles.
//! - [`DoctrineEffect::Supply`] / [`DoctrineEffect::Medical`]: air-dropped crates and aid.
//! - [`DoctrineEffect::Structure`] / [`DoctrineEffect::Mines`]: emplacements and traps.
//! - [`DoctrineEffect::Passive`]: a doctrine upgrade the player buys once with command
//!   points; its stat profile ([`PassiveProfile`]) applies to every fitting squad.
//!
//! Costs, CP, recharge, names and icons come live from the archive through
//! `ArmyStatsDb::doctrine_ability`; the table's own numbers are the offline fallback.

use serde::{Deserialize, Serialize};

use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
use crate::protocol::{
    CommanderSquadUpgrade, Faction, FieldDefenseKind, RETAIL_COMMANDERS, RetailCommander, SquadRole,
};

/// How the retail catalog files a commander ability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DoctrineKind {
    /// Fields one or more squad blueprints.
    CallIn,
    /// Off-map artillery, rocket, bomb, strafe or smoke strike.
    Strike,
    /// Sustained off-map fire over an area for a while.
    Overwatch,
    /// Recon flight or flare.
    Recon,
    /// Timed active bonus.
    Buff,
    /// Air-dropped crates or aid.
    Airdrop,
    /// Placed structure (forward HQ, repair station, observation post).
    Emplacement,
    /// Booby traps and mines.
    Trap,
    /// Commander upgrade bought once with command points.
    Passive,
}

/// One retail commander ability file and what it references.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoctrineAbility {
    /// `attrib/commander_ability/<race>/commander/<ability|passive>/<key>.rgd`.
    pub rgd_path: &'static str,
    /// English UCS `commander_ability_bag.name`.
    pub name: &'static str,
    /// `commander_ability_bag.icon` (a `coh2ui.gfx` symbol).
    pub icon: &'static str,
    pub kind: DoctrineKind,
    /// Fallback command points (live: the upgrade or ability requirement).
    pub cp: u32,
    /// Fallback `(manpower, munitions, fuel)` of the ability itself (live: `ability_bag.cost`).
    pub mp: f32,
    pub mun: f32,
    pub fuel: f32,
    /// Fallback `ability_bag.recharge_time`.
    pub recharge: f32,
    /// `attrib/sbps/**` squads a call-in fields.
    pub squads: &'static [&'static str],
    /// `attrib/abilities/**` stems the commander ability fires (bulletins name these).
    pub abilities: &'static [&'static str],
    /// `attrib/upgrade/**` stem it grants.
    pub upgrade: &'static str,
    /// `attrib/weapon/**` stems its strike fires.
    pub weapons: &'static [&'static str],
}

#[allow(clippy::too_many_arguments)]
pub(crate) const fn da(
    rgd_path: &'static str,
    name: &'static str,
    icon: &'static str,
    kind: DoctrineKind,
    cp: u32,
    mp: f32,
    mun: f32,
    fuel: f32,
    recharge: f32,
    squads: &'static [&'static str],
    abilities: &'static [&'static str],
    upgrade: &'static str,
    weapons: &'static [&'static str],
) -> DoctrineAbility {
    DoctrineAbility {
        rgd_path,
        name,
        icon,
        kind,
        cp,
        mp,
        mun,
        fuel,
        recharge,
        squads,
        abilities,
        upgrade,
        weapons,
    }
}

/// Where a call-in squad enters the battle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallInEntry {
    /// Vehicles drive in from the map edge behind the HQ.
    OffMap,
    /// Infantry and team weapons walk on from the map edge behind the HQ (retail
    /// `reinforcements_action`) to the clicked point.
    Base,
    /// Parachuted or glided onto the target point.
    Drop,
}

/// What a strike shell leaves when it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrikePayload {
    Blast,
    Incendiary,
    Smoke,
}

/// A timed bonus on the caster's squads. Multipliers are `1.0` when untouched.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BuffProfile {
    pub secs: f32,
    pub infantry: bool,
    pub vehicles: bool,
    pub speed: f32,
    pub received_accuracy: f32,
    pub accuracy: f32,
    pub penetration: f32,
    pub received_suppression: f32,
}

impl BuffProfile {
    pub(crate) const NEUTRAL: Self = Self {
        secs: 30.0,
        infantry: true,
        vehicles: false,
        speed: 1.0,
        received_accuracy: 1.0,
        accuracy: 1.0,
        penetration: 1.0,
        received_suppression: 1.0,
    };
}

/// The standing stat profile of a bought doctrine upgrade. Multipliers are `1.0` when
/// untouched; `fortifications` unlocks the commander field defenses for engineers and
/// `vehicle_self_repair` lets out-of-combat vehicles mend themselves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PassiveProfile {
    pub infantry_accuracy: f32,
    pub infantry_received_accuracy: f32,
    pub vehicle_accuracy: f32,
    pub vehicle_received_accuracy: f32,
    pub sight: f32,
    pub experience: f32,
    pub fortifications: bool,
    pub vehicle_self_repair: bool,
}

impl PassiveProfile {
    pub const NEUTRAL: Self = Self {
        infantry_accuracy: 1.0,
        infantry_received_accuracy: 1.0,
        vehicle_accuracy: 1.0,
        vehicle_received_accuracy: 1.0,
        sight: 1.0,
        experience: 1.0,
        fortifications: false,
        vehicle_self_repair: false,
    };

    /// Fold `other` into `self`.
    pub fn combine(&mut self, other: &Self) {
        self.infantry_accuracy *= other.infantry_accuracy;
        self.infantry_received_accuracy *= other.infantry_received_accuracy;
        self.vehicle_accuracy *= other.vehicle_accuracy;
        self.vehicle_received_accuracy *= other.vehicle_received_accuracy;
        self.sight *= other.sight;
        self.experience *= other.experience;
        self.fortifications |= other.fortifications;
        self.vehicle_self_repair |= other.vehicle_self_repair;
    }
}

/// The sim execution primitive of a doctrine ability.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DoctrineEffect {
    CallIn {
        squads: &'static [&'static str],
        entry: CallInEntry,
    },
    Barrage {
        /// Shells (or bombs, rockets, strafing passes) that land.
        shells: u32,
        /// Landing spread around the target, metres.
        spread: f32,
        /// Seconds from the cast to the first impact.
        delay: f32,
        /// Seconds between impacts.
        interval: f32,
        /// Blast radius and damage of one impact.
        radius: f32,
        damage: f32,
        payload: StrikePayload,
        /// Impacts walk along a line through the target (strafing runs).
        line: bool,
    },
    Recon {
        radius: f32,
        secs: f32,
    },
    Buff(BuffProfile),
    MarkTarget,
    Supply {
        manpower: f32,
        munitions: f32,
        fuel: f32,
    },
    Medical {
        radius: f32,
        heal: f32,
    },
    Structure(FieldDefenseKind),
    Mines {
        count: u32,
    },
    Passive(PassiveProfile),
}

/// Retail dispatch abilities whose recharge waits on the player upgrade
/// `enable_commander_initial_ability_mp` (`ability_bag.requirements_self_recharge`, granted
/// by `apply_commander_initial_recharge_mp`): the first call-in waits one full recharge
/// from the start of the match. `(doctrine key, retail dispatch ability, recharge_time s)`,
/// read from `attrib/abilities/**/dispatch_ability/*.rgd`. All six cost 0 CP.
/// (I&R Pathfinders carry the same gate on a squad this build fields through another row, an
/// artillery strike.)
pub const RETAIL_INITIAL_RECHARGE: [(&str, &str, f32); 7] = [
    ("pathfinders", "pathfinders_dispatch", 25.0),
    ("pathfinders_recon", "pathfinders_recon_dispatch", 50.0),
    (
        "assault_engineer_dispatch",
        "assault_engineer_dispatch",
        35.0,
    ),
    ("raid_tommys", "raid_section_mp", 35.0),
    ("assault_tommys", "assault_sections", 35.0),
    ("field_recovery", "field_recovery", 30.0),
    ("assault_grenadiers", "assault_grenadiers", 32.0),
];

fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// Milestone 54b (BUG-095): commander cards that retail files as a bare player upgrade
/// (`commander_ability_bag.ability` empty, `upgrade` set, no cost, a CP gate on the upgrade)
/// whose only effect is opening an engineer construction (`requirement_ext` of the
/// construction's blueprint). Live `AttribArchive.sga`, patch 4.0.24336.0:
///
/// | upgrade | CP | opens |
/// | --- | --- | --- |
/// | `ml_20_howitzer_unlock` | 8 | `m1937_152mm_ml_20_artillery_mp` (Combat Engineers) |
/// | `howtizer_203mm` | 8 | `m1931_203mm_b-4_howitzer_artillery_commander_mp` (Combat Engineers) |
/// | `howitzer_105mm_emplacement` | 8 | `howitzer_105mm_le_fh18_mp` (Pioneers) |
/// | `howitzer_105mm_emplacement_okw` | 8 | `okw_howitzer_105mm_le_fh18_mp` (Sturmpioneers) |
/// | `pak_43_emplacement` | 8 | `pak43_88mm_at_gun_mp`, `pak43_88mm_at_gun_westgerman_mp` |
/// | `forward_hq` | 2 | `soviet_forward_hq_urban_defense_mp` (Combat Engineers) |
///
/// The doctrine table files these as call-ins (the howitzers and the PaK 43 carry their
/// squad) or an emplacement (`forward_hq`), so buying the card fielded the gun from the
/// map edge or placed a bunker and never granted the upgrade the engineer menu checks.
/// [`DoctrineAbility::effect`] makes them free passives the player owns at their CP.
pub const CONSTRUCTION_UNLOCK_UPGRADES: [&str; 6] = [
    "ml_20_howitzer_unlock",
    "howtizer_203mm",
    "howitzer_105mm_emplacement",
    "howitzer_105mm_emplacement_okw",
    "pak_43_emplacement",
    "forward_hq",
];

impl DoctrineAbility {
    /// The retail key, the file stem (`paratroopers_mp`).
    pub fn key(&self) -> &'static str {
        let file = self.rgd_path.rsplit('/').next().unwrap_or(self.rgd_path);
        file.strip_suffix(".rgd").unwrap_or(file)
    }

    /// Army folder of the file (`attrib/commander_ability/<race>/...`).
    pub fn race(&self) -> Option<Faction> {
        self.rgd_path.split('/').nth(2).and_then(Faction::from_code)
    }

    /// The row for this archive path.
    pub fn by_path(rgd_path: &str) -> Option<&'static DoctrineAbility> {
        RETAIL_DOCTRINE_ABILITIES
            .iter()
            .find(|row| row.rgd_path == rgd_path)
    }

    /// The row with this key.
    pub fn by_key(key: &str) -> Option<&'static DoctrineAbility> {
        RETAIL_DOCTRINE_ABILITIES
            .iter()
            .find(|row| row.key() == key)
    }

    /// Every retail ability, upgrade and commander-ability name this ability stands for; the
    /// names a bulletin's `player_target_action` aims at.
    pub fn retail_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.key())
            .chain(self.abilities.iter().copied())
            .chain((!self.upgrade.is_empty()).then_some(self.upgrade))
            // Milestone 70 (BUG-290): the card only unlocks the call-in; the ability it casts
            // (and the "Partisan dispatch" bulletin names) is a file of its own.
            .chain(match self.upgrade {
                "partisan_commander_troops" => Some("partisans_commander_anti_infantry"),
                "partisan_commander_antivehicle_troops" => Some("partisans_commander_anti_vehicle"),
                _ => None,
            })
            .chain(
                crate::commanders::commander_cards::card_ability(self.key())
                    .map(|c| c.ability)
                    .filter(|a| !a.starts_with("partisans_")),
            )
    }

    /// The retail ability the card casts: its own, or the one its upgrade opens.
    pub fn cast_ability(&self) -> Option<&'static str> {
        crate::commanders::commander_cards::card_ability(self.key())
            .map(|c| c.ability)
            .or_else(|| self.abilities.first().copied())
    }

    /// The squads it fields (the table lists none for some cards).
    pub fn fielded_squads(&self) -> &'static [&'static str] {
        crate::commanders::commander_cards::card_squads(self.key()).unwrap_or(self.squads)
    }

    /// What kind of card it plays as ([`Self::kind`] is how the catalog files it).
    pub fn play_kind(&self) -> DoctrineKind {
        crate::commanders::commander_cards::kind_override(self.key()).unwrap_or(self.kind)
    }

    /// Search text for the keyword rules: the key, the ability stems and the weapons.
    fn words(&self) -> String {
        let mut s = String::from(self.key());
        for a in self.abilities.iter().chain(self.weapons) {
            s.push(' ');
            s.push_str(a);
        }
        s.push(' ');
        s.push_str(&self.name.to_ascii_lowercase());
        s
    }

    /// Whether casting needs a map point.
    pub fn needs_target(&self) -> bool {
        match self.effect() {
            DoctrineEffect::CallIn { entry, .. } => entry == CallInEntry::Drop,
            DoctrineEffect::Barrage { .. }
            | DoctrineEffect::Recon { .. }
            | DoctrineEffect::MarkTarget
            | DoctrineEffect::Supply { .. }
            | DoctrineEffect::Medical { .. }
            | DoctrineEffect::Structure(_)
            | DoctrineEffect::Mines { .. } => true,
            // The Designated Command Vehicle is clicked.
            DoctrineEffect::Buff(_) => self.key() == "command_vehicle",
            DoctrineEffect::Passive(_) => false,
        }
    }

    /// Seconds a fresh match waits before this ability can first be used (retail
    /// `requirements_self_recharge` on `enable_commander_initial_ability_mp`); `0` for the
    /// rest, which are ready as soon as their command points are.
    pub fn initial_recharge_secs(&self) -> f32 {
        RETAIL_INITIAL_RECHARGE
            .iter()
            .find(|r| r.0 == self.key())
            .map_or(0.0, |r| r.2)
    }

    /// The retail dispatch ability behind [`Self::initial_recharge_secs`].
    pub fn initial_recharge_ability(&self) -> Option<&'static str> {
        RETAIL_INITIAL_RECHARGE
            .iter()
            .find(|r| r.0 == self.key())
            .map(|r| r.1)
    }

    /// Whether the ability is a directional smoke bombing run (`stuka_smoke_bomb`,
    /// `stuka_smoke_bomb_okw`): a plane flies a player-drawn line and drops smoke along it.
    pub fn is_smoke_plane_run(&self) -> bool {
        matches!(self.key(), "stuka_smoke_bomb" | "stuka_smoke_bomb_okw")
    }

    /// Whether the ability is a one-time upgrade rather than something cast again.
    pub fn is_passive(&self) -> bool {
        matches!(self.effect(), DoctrineEffect::Passive(_))
    }

    /// Fallback recharge when neither the archive nor the table gives one: a call-in waits
    /// as long as its squad takes to arrive, a strike a minute.
    pub fn fallback_recharge(&self) -> f32 {
        if let Some(c) = crate::commanders::commander_cards::card_ability(self.key()) {
            return c.recharge;
        }
        if self.recharge > 0.0 {
            return self.recharge;
        }
        if let Some(&(_, _, secs)) = RETAIL_INITIAL_RECHARGE.iter().find(|r| r.0 == self.key()) {
            return secs;
        }
        match self.kind {
            DoctrineKind::CallIn => 45.0,
            DoctrineKind::Passive => 0.0,
            _ => 60.0,
        }
    }

    /// Whether this card is a bare retail upgrade that opens an engineer construction
    /// ([`CONSTRUCTION_UNLOCK_UPGRADES`]).
    pub fn is_construction_unlock(&self) -> bool {
        CONSTRUCTION_UNLOCK_UPGRADES.contains(&self.upgrade)
    }

    /// Whether this card only unlocks units a base building trains
    /// ([`crate::base::commander_roster::COMMANDER_BUILDS`], the Soviet Tank Depot heavies).
    pub fn is_base_unit_unlock(&self) -> bool {
        crate::base::commander_roster::is_base_unit_unlock(self.key())
    }

    /// The sim primitive this ability runs.
    pub fn effect(&self) -> DoctrineEffect {
        // BUG-095: a construction-unlock card is a free passive upgrade, not a call-in.
        // BUG-278: so is a card that unlocks a unit at a base building.
        if self.kind != DoctrineKind::Passive
            && (self.is_construction_unlock() || self.is_base_unit_unlock())
        {
            return DoctrineEffect::Passive(PassiveProfile::NEUTRAL);
        }
        if let Some(effect) = crate::commanders::commander_cards::effect_override(self) {
            return effect;
        }
        let w = self.words();
        let key = self.key();
        match self.kind {
            DoctrineKind::CallIn => {
                let drop = has_any(
                    &w,
                    &[
                        "paradrop",
                        "paratrooper",
                        "airbourne",
                        "airborne",
                        "fallschrim",
                        "fallschirm",
                        "glider",
                    ],
                );
                let vehicle = self
                    .squads
                    .first()
                    .is_some_and(|s| s.contains("/vehicles/"));
                // Pathfinders (`pathfinders_dispatch`) are a `reinforcements_action` like
                // every other dispatch: they walk on from the map edge. Only the paradrop
                // abilities (`paratroopers_paradrop_mp`, `paradrop_machine_gun`, ...) drop.
                let entry = if drop && !vehicle {
                    CallInEntry::Drop
                } else if vehicle {
                    CallInEntry::OffMap
                } else {
                    CallInEntry::Base
                };
                DoctrineEffect::CallIn {
                    squads: self.squads,
                    entry,
                }
            }
            DoctrineKind::Strike | DoctrineKind::Overwatch => self.strike_effect(&w),
            DoctrineKind::Recon => {
                if has_any(&w, &["flare", "early_warning"]) {
                    DoctrineEffect::Recon {
                        radius: 30.0,
                        secs: 45.0,
                    }
                } else if has_any(&w, &["loiter"]) {
                    DoctrineEffect::Recon {
                        radius: 40.0,
                        secs: 45.0,
                    }
                } else {
                    DoctrineEffect::Recon {
                        radius: 35.0,
                        secs: 25.0,
                    }
                }
            }
            DoctrineKind::Buff => self.buff_effect(key, &w),
            DoctrineKind::Airdrop => {
                if has_any(&w, &["medical", "medic"]) {
                    DoctrineEffect::Medical {
                        radius: 18.0,
                        heal: 0.6,
                    }
                } else if has_any(&w, &["resources", "munition"]) {
                    DoctrineEffect::Supply {
                        manpower: 0.0,
                        munitions: 60.0,
                        fuel: 30.0,
                    }
                } else if has_any(&w, &["weapon", "reinforce_the_front"]) {
                    DoctrineEffect::Supply {
                        manpower: 60.0,
                        munitions: 45.0,
                        fuel: 0.0,
                    }
                } else {
                    DoctrineEffect::Supply {
                        manpower: 120.0,
                        munitions: 0.0,
                        fuel: 35.0,
                    }
                }
            }
            DoctrineKind::Emplacement => DoctrineEffect::Structure(FieldDefenseKind::Bunker),
            DoctrineKind::Trap => DoctrineEffect::Mines {
                count: if has_any(&w, &["cluster", "m83"]) {
                    6
                } else {
                    3
                },
            },
            DoctrineKind::Passive => DoctrineEffect::Passive(self.passive_profile(&w)),
        }
    }

    fn strike_effect(&self, w: &str) -> DoctrineEffect {
        let overwatch = self.kind == DoctrineKind::Overwatch;
        let payload = if has_any(w, &["smoke", "cover_to_cover", "white_phosphorous"])
            && !has_any(w, &["incendiary", "fire"])
        {
            StrikePayload::Smoke
        } else if has_any(w, &["fire", "incendiary", "flame", "napalm"]) {
            StrikePayload::Incendiary
        } else {
            StrikePayload::Blast
        };
        let air = has_any(
            w,
            &[
                "strafe",
                "strafing",
                "straffing",
                "p47",
                "il-2",
                "stuka",
                "typhoon",
                "close_air_support",
                "airborne_assault",
                "sector_assault",
            ],
        );
        let heavy = has_any(
            w,
            &[
                "railway",
                "240mm",
                "siege",
                "pepper_pot",
                "strategic_bombing",
                "bombing",
                "152",
                "anti_tank_bomb",
                "precision",
                "500_lb",
            ],
        );
        let (shells, spread, radius, damage) = match (payload, air, heavy) {
            (StrikePayload::Smoke, _, _) => (4, 14.0, 9.0, 0.0),
            (_, true, true) => (3, 10.0, 7.0, 160.0),
            (_, true, false) => (8, 6.0, 3.5, 60.0),
            (_, false, true) => (5, 14.0, 7.5, 200.0),
            (_, false, false) => (8, 16.0, 4.5, 100.0),
        };
        let (shells, interval, delay) = if overwatch {
            (shells.max(6) * 2, 2.5, 4.0)
        } else if air {
            (shells, 0.35, 3.5)
        } else {
            (shells, 0.7, 2.5)
        };
        DoctrineEffect::Barrage {
            shells,
            spread,
            delay,
            interval,
            radius,
            damage,
            payload,
            line: air && has_any(w, &["strafe", "strafing", "straffing", "rocket"]),
        }
    }

    fn buff_effect(&self, key: &str, w: &str) -> DoctrineEffect {
        let mut b = BuffProfile::NEUTRAL;
        if key == "mark_vehicle" {
            return DoctrineEffect::MarkTarget;
        }
        if has_any(w, &["manpower_blitz"]) {
            return DoctrineEffect::Supply {
                manpower: 200.0,
                munitions: 0.0,
                fuel: 0.0,
            };
        }
        if has_any(w, &["munition_blitz", "munitions_blitz"]) {
            return DoctrineEffect::Supply {
                manpower: 0.0,
                munitions: 100.0,
                fuel: 0.0,
            };
        }
        if has_any(w, &["supply_truck"]) {
            return DoctrineEffect::Supply {
                manpower: 0.0,
                munitions: 0.0,
                fuel: 50.0,
            };
        }
        if has_any(w, &["spy_network", "radio"]) && !has_any(w, &["radio_silence"]) {
            return DoctrineEffect::Recon {
                radius: 60.0,
                secs: 20.0,
            };
        }
        if has_any(
            w,
            &["mother_russia", "hold_the_line", "valiant", "fatherland"],
        ) {
            b.received_accuracy = 0.8;
            b.received_suppression = 0.75;
        } else if has_any(w, &["heat_shells", "command_vehicle", "assault"]) {
            b.infantry = !has_any(w, &["heat_shells"]);
            b.vehicles = true;
            b.accuracy = 1.2;
            b.penetration = 1.25;
        } else if has_any(w, &["radio_silence", "infiltration"]) {
            b.received_accuracy = 0.85;
            b.vehicles = true;
        } else {
            // Fast March, Rapid Advance, Breakthrough, Combined Arms, Raid and Counterattack
            // tactics, Rapid Conscription: move and fight harder for a while.
            b.speed = 1.25;
            b.accuracy = 1.1;
            b.vehicles = has_any(w, &["combined_arms", "breakthrough"]);
        }
        DoctrineEffect::Buff(b)
    }

    fn passive_profile(&self, w: &str) -> PassiveProfile {
        // Rows the sim wires as a real mechanic carry only that mechanic's profile.
        if let Some(unlock) = DoctrineUnlock::for_key(self.key()) {
            return unlock.profile();
        }
        let mut p = PassiveProfile::NEUTRAL;
        if has_any(
            w,
            &[
                "fortif",
                "tank_traps",
                "trench",
                "defensive",
                "bunker",
                "repair_bunker",
            ],
        ) {
            p.fortifications = true;
        }
        // Milestone 72 (BUG-364): the rest only opens something, or is an effect of
        // [`crate::commanders::commander_cards`]. No doctrine upgrade makes the whole army shoot better.
        p
    }

    /// Whether a squad of `role` and retail blueprint `sbps` from this call-in is a vehicle.
    pub fn squad_role(sbps_path: &str) -> SquadRole {
        role_for_sbps(sbps_path)
    }
}

/// A commander passive whose retail effect the sim wires as a real mechanic (a squad
/// upgrade, an ability, a building or a gate), not only a stat profile. Each is one
/// `attrib/commander_ability/<race>/commander/passive/<key>.rgd` row of
/// [`RETAIL_DOCTRINE_ABILITIES`]; the retail upgrade it grants has no actions of its own and
/// is read by the blueprints listed on each variant (`AttribArchive.sga`, patch 4.0.24336.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DoctrineUnlock {
    /// `conscript_assault_package`: Conscripts may buy `conscript_assault_package_ingame`.
    ConscriptAssaultPackage,
    /// `conscript_ptrs`: Conscripts may buy `conscript_ptrs_package`.
    ConscriptPtrs,
    /// `conscript_repair_kit`: Conscripts and Penal Battalions repair vehicles
    /// (`soviet_conscript_repair_ability_mp`).
    ConscriptRepairKit,
    /// `vehicle_self_repair_training`: idle vehicles out of combat repair themselves
    /// (`vehicle_crew_repair_ability_mp`).
    VehicleSelfRepairTraining,
    /// `repair_bunker`: Combat Engineers may build the Repair Station.
    RepairStation,
    /// `tank_traps` / `light_anti_vehicle_mines`: Combat Engineers may build tank traps,
    /// bunkers and mines.
    SovietFieldDefenses,
    /// `jaeger_light_infantry`: Grenadiers / Panzergrenadiers may buy `light_infantry_package`.
    JaegerLightInfantry,
    /// `panzer_tactician`: armored vehicles fire smoke dischargers on themselves.
    PanzerTactician,
    /// `stationary_los_gain`: vehicles may buy `vehicles_optics` (Spotting Scope).
    SpottingScope,
    /// `trench`: Wehrmacht infantry dig slit trenches and lay sandbags and wire.
    EntrenchingTools,
    /// `infrared_stg44`: Obersoldaten may buy `waffen_infrared_stg44`.
    InfraredStg44,
    /// `pyro_volks`: Volksgrenadiers may buy `volks_cqc_upgrade` (MP40).
    PyroVolks,
    /// `through_salvage`: Volksgrenadiers may buy `volks_repair_upgrade_mp`; vehicle kills
    /// pay munitions.
    ThoroughSalvage,
    /// `tank_commander_unlock`: Panzer IV / Panther / King Tiger may buy `tank_commander`.
    PanzerCommander,
    /// `riflemen_30_caliber_lmg`: the HQ weapon rack offers the M1919A6 (`riflemen_30_cal`).
    RiflemenM1919,
    /// `riflemen_defensive_buildings`: Riflemen build sandbags, fighting positions and mines.
    RiflemenFieldDefenses,
    /// `urban_assault_kit`: Rear Echelons may buy rifle grenade launchers.
    UrbanAssaultKits,
    /// `riflemen_flamethrower_unlock`: Rear Echelons may take the M2 flamethrower.
    AdvancedInfantryEquipment,
    /// `crew_repair`: British vehicles repair themselves when idle out of combat
    /// (`brit_vehicle_crew_repair_mp`).
    BritishCrewRepair,
    /// `improved_fortification`: emplacements may buy `improved_fortifcation_squad` (+20% HP).
    ImprovedFortification,
    /// `defensive_operations`: Infantry Sections repair and build emplacements faster.
    DefensiveOperations,
    /// `ambush_camouflage` ("Ambush Training"): Grenadiers, MG42 and PaK 40 crews may buy
    /// `ambush_camou_package` (camouflage in cover, first-strike bonus).
    AmbushCamouflage,
}

impl DoctrineUnlock {
    pub const ALL: [DoctrineUnlock; 22] = [
        Self::ConscriptAssaultPackage,
        Self::ConscriptPtrs,
        Self::ConscriptRepairKit,
        Self::VehicleSelfRepairTraining,
        Self::RepairStation,
        Self::SovietFieldDefenses,
        Self::JaegerLightInfantry,
        Self::PanzerTactician,
        Self::SpottingScope,
        Self::EntrenchingTools,
        Self::InfraredStg44,
        Self::PyroVolks,
        Self::ThoroughSalvage,
        Self::PanzerCommander,
        Self::RiflemenM1919,
        Self::RiflemenFieldDefenses,
        Self::UrbanAssaultKits,
        Self::AdvancedInfantryEquipment,
        Self::BritishCrewRepair,
        Self::ImprovedFortification,
        Self::DefensiveOperations,
        Self::AmbushCamouflage,
    ];

    /// Doctrine row keys (file stems) that grant it.
    pub fn retail_keys(self) -> &'static [&'static str] {
        match self {
            Self::ConscriptAssaultPackage => &["conscript_assault_package"],
            Self::ConscriptPtrs => &["conscript_ptrs"],
            Self::ConscriptRepairKit => &["conscript_repair_kit"],
            Self::VehicleSelfRepairTraining => &["vehicle_self_repair_training"],
            Self::RepairStation => &["repair_bunker"],
            Self::SovietFieldDefenses => &["tank_traps", "light_anti_vehicle_mines"],
            Self::JaegerLightInfantry => &["jaeger_light_infantry"],
            Self::PanzerTactician => &["panzer_tactician"],
            Self::SpottingScope => &["stationary_los_gain"],
            Self::EntrenchingTools => &["trench"],
            Self::InfraredStg44 => &["infrared_stg44"],
            Self::PyroVolks => &["pyro_volks"],
            Self::ThoroughSalvage => &["through_salvage"],
            Self::PanzerCommander => &["tank_commander_unlock"],
            Self::RiflemenM1919 => &["riflemen_30_caliber_lmg"],
            Self::RiflemenFieldDefenses => &["riflemen_defensive_buildings"],
            Self::UrbanAssaultKits => &["urban_assault_kit"],
            Self::AdvancedInfantryEquipment => &["riflemen_flamethrower_unlock"],
            Self::BritishCrewRepair => &["crew_repair"],
            Self::ImprovedFortification => &["improved_fortification"],
            Self::DefensiveOperations => &["defensive_operations"],
            Self::AmbushCamouflage => &["ambush_camouflage"],
        }
    }

    /// The mechanic a doctrine row (by its key) grants.
    pub fn for_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|u| u.retail_keys().contains(&key))
    }

    /// The doctrine rows that grant it.
    pub fn rows(self) -> impl Iterator<Item = &'static DoctrineAbility> {
        RETAIL_DOCTRINE_ABILITIES
            .iter()
            .filter(move |row| self.retail_keys().contains(&row.key()))
    }

    /// The commander squad upgrade it opens, if any.
    pub fn squad_upgrade(self) -> Option<CommanderSquadUpgrade> {
        match self {
            Self::ConscriptAssaultPackage => Some(CommanderSquadUpgrade::ConscriptPpsh),
            Self::ConscriptPtrs => Some(CommanderSquadUpgrade::ConscriptPtrs),
            Self::JaegerLightInfantry => Some(CommanderSquadUpgrade::JaegerG43),
            Self::InfraredStg44 => Some(CommanderSquadUpgrade::InfraredStg44),
            Self::PyroVolks => Some(CommanderSquadUpgrade::VolksMp40),
            Self::ThoroughSalvage => Some(CommanderSquadUpgrade::VolksRepairKit),
            Self::PanzerCommander => Some(CommanderSquadUpgrade::PanzerCommander),
            Self::SpottingScope => Some(CommanderSquadUpgrade::SpottingScope),
            Self::RiflemenM1919 => Some(CommanderSquadUpgrade::RiflemenM1919),
            Self::UrbanAssaultKits => Some(CommanderSquadUpgrade::RearEchelonRifleGrenade),
            _ => None,
        }
    }

    /// The stat profile the purchase itself carries. Unlocks whose effect is a squad
    /// upgrade, ability or building carry no stats; the rest keep the effect the sim models
    /// as a profile (vehicle self-repair, field defenses, veterancy).
    pub fn profile(self) -> PassiveProfile {
        let mut p = PassiveProfile::NEUTRAL;
        match self {
            Self::RepairStation
            | Self::SovietFieldDefenses
            | Self::EntrenchingTools
            | Self::RiflemenFieldDefenses
            | Self::DefensiveOperations => {
                p.fortifications = true;
            }
            _ => {}
        }
        p
    }
}

/// The sim combat role a retail squad blueprint fights as, from its archive path.
pub fn role_for_sbps(sbps_path: &str) -> SquadRole {
    let p = sbps_path.to_ascii_lowercase();
    let file = p.rsplit('/').next().unwrap_or(&p);
    if p.contains("/vehicles/") {
        if has_any(
            file,
            &[
                "howitzer",
                "ml_20",
                "b-4",
                "calliope",
                "katyusha",
                "panzerwerfer",
                "wurfrahmen",
                "priest",
                "sexton",
                "land_mattress",
                "sturmtiger",
                "m21_mortar",
            ],
        ) {
            if has_any(file, &["howitzer", "ml_20", "b-4"]) {
                return SquadRole::Mortar;
            }
            return SquadRole::RocketArtillery;
        }
        if has_any(
            file,
            &[
                "pak43",
                "pak_43",
                "zis-3",
                "zis_3",
                "57mm",
                "6_pounder",
                "17_pounder",
                // BUG-346 (M72): the 45 mm M-42 stands in the archive's vehicle folder too;
                // without its name here it fought as a light tank.
                "at_gun",
            ],
        ) {
            return SquadRole::AtGun;
        }
        if has_any(
            file,
            &[
                "elefant",
                "jagdtiger",
                "su-85",
                "su-100",
                "isu",
                "m10_",
                "m36",
                "jackson",
                "firefly",
                "achilles",
                "hetzer",
                "jagdpanzer",
                "panzerjager",
                "nashorn",
            ],
        ) {
            return SquadRole::TankDestroyer;
        }
        if has_any(
            file,
            &["stug", "su-76", "brummbar", "kv-2", "avre", "scott"],
        ) {
            return SquadRole::AssaultGun;
        }
        if has_any(
            file,
            &[
                "halftrack",
                "half_track",
                "wc51",
                "opel",
                "kubel",
                "carrier",
                "truck",
                "mechanized",
                "251",
                "250",
            ],
        ) {
            return SquadRole::Halftrack;
        }
        if has_any(
            file,
            &[
                "puma",
                "234",
                "222",
                "m20",
                "m8",
                "greyhound",
                "aec",
                "luchs",
                "stuart",
            ],
        ) {
            return SquadRole::ScoutVehicle;
        }
        return SquadRole::LightTank;
    }
    if p.contains("/team_weapons/") || has_any(file, &["mortar", "hmg", "machine_gun", "dshk"]) {
        if has_any(file, &["mortar", "granatewerfer"]) {
            return SquadRole::Mortar;
        }
        if has_any(file, &["at_gun", "pounder", "57mm", "pak", "zis", "bofors"]) {
            return SquadRole::AtGun;
        }
        return SquadRole::MachineGun;
    }
    if has_any(file, &["sniper"]) {
        return SquadRole::Sniper;
    }
    if has_any(file, &["engineer", "pioneer", "sapper"]) {
        return SquadRole::Pioneer;
    }
    SquadRole::EliteInfantry
}

impl RetailCommander {
    /// The doctrine rows of the five slots, in `commander_bag` order.
    pub fn doctrine(&self) -> [&'static DoctrineAbility; 5] {
        self.abilities.map(|slot| {
            DoctrineAbility::by_path(slot.rgd_path)
                .unwrap_or_else(|| panic!("no doctrine row for {}", slot.rgd_path))
        })
    }

    /// The retail commander with this `server_id`.
    pub fn by_server_id(server_id: u32) -> Option<&'static RetailCommander> {
        RETAIL_COMMANDERS.iter().find(|c| c.server_id == server_id)
    }
}

impl Faction {
    /// Server ids of the three commanders the army brings by default (the base-game three).
    pub fn default_retail_commanders(self) -> [u32; 3] {
        self.default_commanders().map(|id| id.retail().server_id)
    }
}

/// Every retail ability, upgrade or commander-ability name a `faction` player can field
/// through some commander; bulletins aimed at these names reach the generic doctrine engine.
pub fn doctrine_names_for(faction: Faction) -> impl Iterator<Item = &'static str> {
    RETAIL_COMMANDERS
        .iter()
        .filter(move |c| c.faction == faction)
        .flat_map(|c| c.doctrine())
        .flat_map(|d| d.retail_names())
}

/// Retail squad blueprints a `faction` player can call in through some commander.
pub fn doctrine_squads_for(faction: Faction) -> impl Iterator<Item = &'static str> {
    RETAIL_COMMANDERS
        .iter()
        .filter(move |c| c.faction == faction)
        .flat_map(|c| c.doctrine())
        .flat_map(|d| d.squads.iter().copied())
}

/// The `attrib/sbps/**` stem of a squad path.
pub fn sbps_stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".rgd").unwrap_or(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_retail_commander_slot_has_a_doctrine_row() {
        let mut slots = 0;
        for commander in RETAIL_COMMANDERS {
            for (slot, row) in commander.abilities.iter().zip(commander.doctrine()) {
                assert_eq!(slot.rgd_path, row.rgd_path);
                assert!(!row.name.is_empty(), "{}", row.rgd_path);
                assert!(!row.icon.is_empty(), "{}", row.rgd_path);
                slots += 1;
            }
        }
        assert_eq!(slots, 340);
        let unique: HashSet<_> = RETAIL_COMMANDERS
            .iter()
            .flat_map(|c| c.abilities.iter().map(|s| s.rgd_path))
            .collect();
        assert_eq!(unique.len(), RETAIL_DOCTRINE_ABILITIES.len());
    }

    #[test]
    fn every_call_in_names_a_retail_squad() {
        for row in RETAIL_DOCTRINE_ABILITIES {
            if let DoctrineEffect::CallIn { squads, .. } = row.effect() {
                assert!(!squads.is_empty(), "{}", row.rgd_path);
                for s in squads {
                    assert!(
                        s.starts_with("attrib/sbps/races/") && s.ends_with(".rgd"),
                        "{s}"
                    );
                }
            }
        }
    }

    #[test]
    fn effects_follow_the_retail_kind() {
        let effect = |key: &str| DoctrineAbility::by_key(key).unwrap().effect();
        assert!(matches!(
            effect("paratroopers_mp"),
            DoctrineEffect::CallIn {
                entry: CallInEntry::Drop,
                ..
            }
        ));
        assert!(matches!(
            effect("is-2_support"),
            DoctrineEffect::CallIn {
                entry: CallInEntry::OffMap,
                ..
            }
        ));
        assert!(matches!(
            effect("guard_troops"),
            DoctrineEffect::CallIn {
                entry: CallInEntry::Base,
                ..
            }
        ));
        assert!(matches!(
            effect("fire_artillery"),
            DoctrineEffect::Barrage {
                payload: StrikePayload::Incendiary,
                ..
            }
        ));
        assert!(matches!(
            effect("off_map_smoke_barrage"),
            DoctrineEffect::Barrage {
                payload: StrikePayload::Smoke,
                ..
            }
        ));
        assert!(matches!(effect("il-2_recon"), DoctrineEffect::Recon { .. }));
        assert!(matches!(effect("mark_vehicle"), DoctrineEffect::MarkTarget));
        assert!(matches!(
            effect("for_mother_russia"),
            DoctrineEffect::Buff(_)
        ));
        assert!(matches!(effect("booby_trap"), DoctrineEffect::Mines { .. }));
        match effect("tank_traps") {
            DoctrineEffect::Passive(p) => assert!(p.fortifications),
            other => panic!("{other:?}"),
        }
        match effect("vehicle_self_repair_training") {
            // Milestone 72 (BUG-364): it opens the crews' repair toggle and mends nothing itself.
            DoctrineEffect::Passive(p) => assert!(!p.vehicle_self_repair),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn call_in_roles_match_the_squad() {
        assert_eq!(
            role_for_sbps("attrib/sbps/races/soviet/vehicles/is-2/is-2_mp.rgd"),
            SquadRole::LightTank
        );
        assert_eq!(
            role_for_sbps(
                "attrib/sbps/races/german/vehicles/elefant_tank_destroyer_squad/elefant_tank_destroyer_squad_mp.rgd"
            ),
            SquadRole::TankDestroyer
        );
        assert_eq!(
            role_for_sbps(
                "attrib/sbps/races/soviet/vehicles/m1937_152mm_ml_20_artillery/m1937_152mm_ml_20_artillery_mp.rgd"
            ),
            SquadRole::Mortar
        );
        assert_eq!(
            role_for_sbps("attrib/sbps/races/soviet/soldiers/troops/shock_troops_mp.rgd"),
            SquadRole::EliteInfantry
        );
        assert_eq!(
            role_for_sbps(
                "attrib/sbps/races/aef/team_weapons/m1_57mm_at_gun_squad/m1_57mm_at_gun_squad_mp.rgd"
            ),
            SquadRole::AtGun
        );
    }
}
