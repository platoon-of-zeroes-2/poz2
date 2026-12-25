//! Milestone 23 wave 1: the retail command card in the sim.
//!
//! Every squad whose `retail_squad` has a [`RetailSquadKit`] fights with exactly that kit:
//!
//! - [`SimCommand::ActivateSquadAbility`] fires one of the kit's abilities, and
//!   [`SimCommand::PurchaseSquadKitUpgrade`] buys one of its upgrades; any other stem is
//!   refused (the zero-extra rule).
//! - The legacy commands (grenades, smoke, AT grenades, barrages, squad upgrades,
//!   Prioritize Vehicles, vehicle smoke) are checked against the kit first
//!   ([`SimWorld::m23_gate_command`]): a squad cannot use them to reach a weapon its retail
//!   card lacks, and a grenade the legacy table gets wrong is rerouted to the kit's own.
//! - Mortar and artillery barrages fire one shell every `shell_interval_secs` from a
//!   sequential queue ([`ActiveKitBarrage`]) instead of dumping the salvo at once.
//!
//! Per-squad cooldowns, toggles, timed buffs and installed upgrades live in [`M23State`]
//! and are part of [`SimWorld::state_hash`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::squad_kits::{
    AbilityArchetype, AbilityTargetMode, RetailAbilitySpec, RetailSquadKit, RetailSquadUpgradeSpec,
    UpgradeArchetype,
};
use crate::*;

// ---------------------------------------------------------------------------------------
// Tuning (retail where the archive states it, this build's own where it does not)
// ---------------------------------------------------------------------------------------

/// Vehicle self-repair: health restored per second while the crew repairs (retail
/// `vehicle_self_repair` heals 10-14 HP/s).
pub const KIT_SELF_REPAIR_HP_PER_SEC: f32 = 12.0;
/// Seconds a self-repair lasts when the ability states no duration.
pub const KIT_SELF_REPAIR_SECS: f32 = 30.0;
/// Sprint / Blitzkrieg / Emergency War Speed / Overdrive speed multiplier.
pub const KIT_SPEED_BURST_MULT: f32 = 1.35;
/// Seconds a timed ability lasts when its `duration_time` is unset.
pub const KIT_DEFAULT_BUFF_SECS: f32 = 10.0;
/// Officer aura reach (m).
pub const KIT_AURA_RADIUS_M: f32 = 25.0;
/// Seconds an officer aura lasts when unset.
pub const KIT_AURA_SECS: f32 = 15.0;
/// Mortar illumination flare: fog lifted around the impact (m) and for how long (s).
pub const KIT_FLARE_REVEAL_RADIUS_M: f32 = 30.0;
pub const KIT_FLARE_REVEAL_SECS: f32 = 25.0;
/// Marked targets show through fog and take extra fire for this long (s).
pub const KIT_MARK_TARGET_SECS: f32 = 15.0;
/// Marked targets are this much easier to hit (`target_size` multiplier).
pub const KIT_MARK_RECEIVED_ACC_MULT: f32 = 1.25;
/// Sight added by a self-spotting ability (binoculars, scope) (m).
pub const KIT_SPOTTING_SIGHT_M: f32 = 15.0;
/// Demolition charge: damage, blast radius and the fuse after it is planted.
pub const DEMO_CHARGE_DAMAGE: f32 = 400.0;
pub const DEMO_CHARGE_RADIUS_M: f32 = 8.0;
pub const DEMO_CHARGE_FUSE_SECS: f32 = 8.0;
/// Structure damage of a demolition charge (wrecks a house).
pub const DEMO_CHARGE_STRUCTURE_DAMAGE: f32 = 1200.0;
/// Seconds a planter needs at the spot before the charge is set: retail `engineer_demo_mp`,
/// `combat_engineer_timed_demo_mp`, `commando_demo_mp`, `ranger_limited_demo_mp` and
/// `avre_crew_demolition_charge_mp` `start_target_actions/delay` 10 s (progress bar on),
/// `paratrooper_timed_demo_mp` 5 s ([`demo_charge_plant_secs`]).
pub const DEMO_CHARGE_PLANT_SECS: f32 = 10.0;
/// Retail `paratrooper_timed_demo_mp` plant delay.
pub const PARATROOPER_DEMO_PLANT_SECS: f32 = 5.0;
/// The planter must stay within this distance of the charge while planting: retail ability
/// `range` 4 m plus 2 m for the squad's spread.
pub const DEMO_CHARGE_PLANT_REACH_M: f32 = 6.0;

/// Seconds the retail ability `stem` spends planting its charge.
pub fn demo_charge_plant_secs(stem: &str) -> f32 {
    if stem == "paratrooper_timed_demo_mp" {
        PARATROOPER_DEMO_PLANT_SECS
    } else {
        DEMO_CHARGE_PLANT_SECS
    }
}
/// Ram (T-34/76 `ram_mp`): damage dealt, the speed boost while charging and its timeout.
pub const KIT_RAM_DAMAGE: f32 = 160.0;
pub const KIT_RAM_SPEED_MULT: f32 = 1.6;
pub const KIT_RAM_TIMEOUT_SECS: f32 = 10.0;
/// Ram contact distance between hull centres (m).
pub const KIT_RAM_CONTACT_M: f32 = 6.5;
/// The rammer's crew is shaken for this long (s).
pub const KIT_RAM_SELF_STUN_SECS: f32 = 3.0;
/// Fire of a flame attack or a scorched-earth trap (an incendiary barrage burns by its own
/// weapon's numbers, [`crate::m48::RetailBurn`]).
pub const INCENDIARY_BARRAGE_FIRE_SECS: f32 = 10.0;
pub const INCENDIARY_BARRAGE_FIRE_DPS: f32 = 10.0;
/// Extra fuse of a delayed-fuse shell after it lands (s), of a weapon that
/// `retail_indirect.json` does not list. Those it lists lie there for their own
/// ([`crate::SimWorld::shell_ground_secs`]: 3 s the 120 mm bomb, 2 s the 81 mm).
pub const DELAYED_FUSE_EXTRA_SECS: f32 = 1.0;
/// Heal: health restored to each soldier (a full medkit heals the soldier to full).
pub const KIT_HEAL_RADIUS_M: f32 = 10.0;
/// Shell flight time limits (s).
pub const KIT_SHELL_FLIGHT_MIN_SECS: f32 = 1.6;
pub const KIT_SHELL_FLIGHT_MAX_SECS: f32 = 4.0;

// ---------------------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------------------

/// Why an ability button is greyed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AbilityLockReason {
    /// Needs this veterancy rank.
    Vet(u8),
    /// Needs a commander unlock the player has not bought.
    Commander,
    /// Needs a research, structure or squad upgrade the player lacks.
    Tech,
    /// The player cannot pay for it.
    Resources,
    /// Recharging.
    Cooldown,
    /// A one-shot ability already spent.
    AlreadyUsed,
}

/// Why an upgrade button is greyed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpgradeLockReason {
    /// Not enough free weapon slots.
    Slots,
    Tech,
    Commander,
    Vet(u8),
    Resources,
    /// Another variant of this button (or an upgrade it excludes) is fitted.
    MutuallyExclusive,
}

/// One ability button of a squad's command card with its live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailAbilityView {
    /// The variant the button fires now (the first usable one of its button).
    pub spec: RetailAbilitySpec,
    pub cooldown_remaining_secs: f32,
    pub active_toggle: bool,
    pub locked_reason: Option<AbilityLockReason>,
}

/// One upgrade button of a squad's command card with its live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailUpgradeView {
    pub spec: RetailSquadUpgradeSpec,
    pub installed: bool,
    pub in_progress: bool,
    /// Install progress `0..=1` (`1` when installed).
    pub progress: f32,
    pub locked_reason: Option<UpgradeLockReason>,
}

/// Stat changes of a running ability, applied multiplicatively (and undone exactly).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KitBuffProfile {
    pub speed: f32,
    pub accuracy: f32,
    /// Weapon cooldown / reload multiplier (`< 1` fires faster).
    pub cooldown: f32,
    pub penetration: f32,
    pub damage: f32,
    /// `target_size` multiplier (`< 1` is harder to hit).
    pub received_accuracy: f32,
    pub armor: f32,
    pub received_suppression: f32,
    /// Sight added (m).
    pub vision_add: f32,
    /// The squad holds still while it runs (moving cancels it).
    pub immobile: bool,
    /// Sight multiplier (Tracking x1.4, Take Aim! x1.75). `1` on saves before M26.
    #[serde(default = "one_f32")]
    pub vision_mult: f32,
    /// Weapon range added (m) (Take Aim! +10).
    #[serde(default)]
    pub range_add: f32,
}

fn one_f32() -> f32 {
    1.0
}

impl KitBuffProfile {
    pub const NEUTRAL: KitBuffProfile = KitBuffProfile {
        speed: 1.0,
        accuracy: 1.0,
        cooldown: 1.0,
        penetration: 1.0,
        damage: 1.0,
        received_accuracy: 1.0,
        armor: 1.0,
        received_suppression: 1.0,
        vision_add: 0.0,
        immobile: false,
        vision_mult: 1.0,
        range_add: 0.0,
    };

    fn apply(&self, sq: &mut Squad, on: bool) {
        let k = |v: f32| if on { v } else { 1.0 / v.max(1e-3) };
        sq.speed *= k(self.speed);
        scale_accuracy(&mut sq.weapon, k(self.accuracy));
        sq.weapon.cooldown_secs *= k(self.cooldown);
        sq.weapon.reload_secs *= k(self.cooldown);
        sq.weapon.pen_near *= k(self.penetration);
        sq.weapon.pen_mid *= k(self.penetration);
        sq.weapon.pen_far *= k(self.penetration);
        sq.weapon.damage *= k(self.damage);
        sq.target_size *= k(self.received_accuracy);
        sq.armor_front *= k(self.armor);
        sq.armor_rear *= k(self.armor);
        sq.bulletin_mods.received_suppression *= k(self.received_suppression);
        sq.vision_radius += if on {
            self.vision_add
        } else {
            -self.vision_add
        };
        sq.vision_radius *= k(self.vision_mult);
        let r = if on { self.range_add } else { -self.range_add };
        sq.weapon.range_far += r;
    }
}

fn scale_accuracy(w: &mut WeaponStats, k: f32) {
    w.acc_near *= k;
    w.acc_mid *= k;
    w.acc_far *= k;
}

/// A running ability effect on a squad (keyed by ability stem in [`SquadKitState`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveKitBuff {
    /// Seconds left; `None` runs until toggled off.
    pub remaining_secs: Option<f32>,
    pub profile: KitBuffProfile,
    /// Seconds until its retail modifiers start (Milestone 72, [`crate::m72_abilities`]).
    #[serde(default)]
    pub delay_secs: f32,
}

/// Kit bookkeeping of one squad.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SquadKitState {
    /// Seconds until each ability (by stem) recharges.
    pub ability_cooldowns: BTreeMap<String, f32>,
    /// Toggle abilities switched on.
    pub active_toggles: BTreeSet<String>,
    /// Timed or toggled stat effects, by the ability stem that started them.
    pub active_buffs: BTreeMap<String, ActiveKitBuff>,
    /// Kit upgrades fitted.
    pub installed_kit_upgrades: BTreeSet<String>,
    /// Kit upgrade being fitted: `(stem, seconds left, total seconds)`.
    pub pending_kit_upgrade: Option<(String, f32, f32)>,
    /// One-shot abilities spent.
    pub used_once: BTreeSet<String>,
    /// Seconds of vehicle self-repair left (`0` = not repairing).
    pub self_repair_secs: f32,
    /// Health at the end of the last tick (self-repair stops when it drops).
    pub last_total_hp: f32,
    /// Conditions its upgrades' modifiers run under now (Milestone 72, [`crate::m72`]).
    #[serde(default)]
    pub upgrade_conditions: u8,
    /// Ticks it has stood still (Spotting Scopes wait 1.5 s).
    #[serde(default)]
    pub halted_ticks: u16,
}

/// A barrage walking shells onto its target one at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveKitBarrage {
    pub squad_id: SquadId,
    pub owner: PlayerId,
    pub team: TeamId,
    pub stem: String,
    pub archetype: AbilityArchetype,
    pub target: (f32, f32),
    /// Far end of a creeping barrage.
    pub creep_end: Option<(f32, f32)>,
    pub shells_total: u32,
    pub shells_remaining: u32,
    /// Seconds until the next shell leaves the tube.
    pub next_shell_secs: f32,
    pub interval_secs: f32,
    pub damage: f32,
    pub radius: f32,
    /// Scatter cap (`distance_scatter_max`, m).
    pub scatter: f32,
    /// `distance_scatter_ratio`: the scatter disc is this fraction of the shot distance,
    /// capped at [`Self::scatter`] (Milestone 26).
    #[serde(default)]
    pub scatter_ratio: f32,
    pub name: String,
    pub role: SquadRole,
    pub is_mortar: bool,
    /// Sim tick each shell left (for tests and the HUD).
    pub fired_ticks: Vec<u64>,
}

/// A shell whose impact leaves something besides a blast (smoke, fire, a flare).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitImpact {
    pub x: f32,
    pub z: f32,
    pub secs: f32,
    pub team: TeamId,
    pub owner: PlayerId,
    pub archetype: AbilityArchetype,
    pub squad_id: SquadId,
}

/// A planted demolition charge ([`SimWorld::demo_charges`]).
///
/// Two retail kinds share it. Timed charges (`paratrooper_timed_demo_mp` spawns
/// `timed_charge`, "on a 5 second timer") count `fuse_secs` down and go off. Player-
/// triggered charges (every ability that spawns a `demolition_charge_ext` entity, see
/// [`demo_charge_is_player_triggered`]) finish planting (`arm_secs`), then wait, armed,
/// until their owner sends [`crate::SimCommand::DetonateDemoCharge`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DemoCharge {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    /// Seconds until it goes off: a timed charge's fuse, or the last tick of a triggered one.
    pub fuse_secs: f32,
    pub damage: f32,
    pub radius: f32,
    pub planted_by: SquadId,
    /// Waits for its owner's `DetonateDemoCharge` instead of a fuse.
    #[serde(default)]
    pub player_triggered: bool,
    /// Seconds of planting left (Milestone 35: every charge, timed or triggered). While it
    /// is above zero the planter must stay within [`DEMO_CHARGE_PLANT_REACH_M`], standing,
    /// not retreating and alive, or the planting is interrupted and the charge is gone.
    /// Only a planted charge counts down or can be fired. Progress for the UI:
    /// [`SimWorld::demo_charge_build_progress`].
    #[serde(default)]
    pub arm_secs: f32,
    /// The owner fired it: it goes off when `fuse_secs` runs out (next tick).
    #[serde(default)]
    pub detonating: bool,
}

impl DemoCharge {
    /// Planted and waiting for its owner's trigger.
    pub fn is_armed(&self) -> bool {
        self.is_planted() && self.player_triggered && !self.detonating && self.arm_secs <= 0.0
    }

    /// The planter finished setting it.
    pub fn is_planted(&self) -> bool {
        self.arm_secs <= 0.0
    }

    /// Still counting toward a blast (timed, or triggered and going off).
    fn is_counting_down(&self) -> bool {
        self.is_planted() && (!self.player_triggered || self.detonating)
    }
}

/// Retail abilities whose charge waits for the owner's trigger: each spawns an entity with
/// `demolition_charge_ext` (`demo_charge_mp`, `demo_charge_usf_rangers`,
/// `avre_crew_demo_charge`), the "Player triggered." charge of the UCS help text. The
/// paratroopers' `timed_charge` (no `demolition_charge_ext`, 5 s timer) and the booby
/// traps keep their fuse.
pub fn demo_charge_is_player_triggered(ability_stem: &str) -> bool {
    matches!(
        ability_stem,
        "engineer_demo_mp"
            | "combat_engineer_timed_demo_mp"
            | "commando_demo_mp"
            | "ranger_limited_demo_mp"
            | "avre_crew_demolition_charge_mp"
    )
}

/// A targeted ability the squad is walking into range for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingKitAbility {
    pub stem: String,
    pub target: (f32, f32),
    pub target_squad: Option<SquadId>,
    pub range: f32,
}

/// A ram under way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitRam {
    pub target: SquadId,
    pub secs_left: f32,
    pub stem: String,
}

/// Milestone 23 per-match state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M23State {
    pub squads: BTreeMap<SquadId, SquadKitState>,
    pub barrages: Vec<ActiveKitBarrage>,
    pub impacts: Vec<KitImpact>,
    /// Barrage ability (stem) a squad is walking into range to fire.
    pub pending_kit_barrage: BTreeMap<SquadId, String>,
    pub pending_abilities: BTreeMap<SquadId, PendingKitAbility>,
    /// Squads with counter-battery armed, with the arming stem.
    pub counter_battery: BTreeMap<SquadId, String>,
    pub rams: BTreeMap<SquadId, KitRam>,
    /// Marked enemy squads: seconds left.
    pub marked: BTreeMap<SquadId, f32>,
    /// Kit barrage shells launched (squad, tick) since the match began, newest last; capped.
    pub shell_log: Vec<(SquadId, u64)>,
    /// Total planting seconds of each demolition charge still being planted, by charge id
    /// (Milestone 35), for [`SimWorld::demo_charge_build_progress`].
    pub demo_plant_secs: BTreeMap<u32, f32>,
}

const SHELL_LOG_CAP: usize = 256;

// ---------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// The retail command card of `squad` (by its `retail_squad`), if the stats database
    /// holds one.
    pub fn squad_kit(&self, squad: &Squad) -> Option<&RetailSquadKit> {
        if squad.retail_squad.is_empty() {
            return None;
        }
        // The Ostheer's Cargo Truck locks down as the ZIS-6 does (BUG-370).
        let stem = match squad.retail_squad.as_str() {
            crate::m72_commander::CARGO_TRUCK => "zis_6_supply_truck_mp",
            stem => stem,
        };
        self.stats.squad_kits.get(stem)
    }

    /// Kit bookkeeping of a squad (`None` until it first uses its kit).
    pub fn squad_kit_state(&self, squad_id: SquadId) -> Option<&SquadKitState> {
        self.m23.squads.get(&squad_id)
    }

    /// Every icon symbol across all loaded kits, sorted and unique, so the HUD can preload
    /// them.
    pub fn all_kit_icon_symbols(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for kit in self.stats.squad_kits.values() {
            for icon in kit.icon_symbols() {
                set.insert(icon.to_string());
            }
        }
        set.into_iter().collect()
    }

    /// The squad's ability buttons (variants of one button folded together; the view
    /// carries the variant the button fires now).
    pub fn squad_retail_abilities(&self, squad_id: SquadId) -> Vec<RetailAbilityView> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let Some(kit) = self.squad_kit(sq) else {
            return Vec::new();
        };
        let state = self.m23.squads.get(&squad_id);
        let mut out = Vec::new();
        for button in kit.buttons() {
            let pick = button
                .iter()
                .rev()
                .find(|a| self.ability_lock(sq, a).is_none())
                .or_else(|| {
                    // A locked button shows its least-gated variant.
                    button
                        .iter()
                        .min_by_key(|a| (a.vet_required, a.gates.len()))
                })
                .copied()
                .unwrap_or(button[0]);
            let cooldown = state
                .and_then(|s| s.ability_cooldowns.get(&pick.stem))
                .copied()
                .unwrap_or(0.0)
                .max(self.shared_barrage_cooldown(sq, pick));
            let active_toggle = button.iter().any(|a| self.ability_is_on(sq, a));
            out.push(RetailAbilityView {
                spec: self.effective_ability(sq, pick),
                cooldown_remaining_secs: cooldown,
                active_toggle,
                locked_reason: if active_toggle && pick.target_mode == AbilityTargetMode::Toggle {
                    None
                } else {
                    self.ability_lock(sq, pick)
                },
            });
        }
        out
    }

    /// The squad's upgrade buttons, one view per kit upgrade.
    pub fn squad_retail_upgrades(&self, squad_id: SquadId) -> Vec<RetailUpgradeView> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let Some(kit) = self.squad_kit(sq) else {
            return Vec::new();
        };
        let state = self.m23.squads.get(&squad_id);
        kit.upgrades
            .iter()
            .filter(|u| {
                // A package and its single-weapon replacement share one button: only the
                // one that fits what the squad carries shows (Milestone 35).
                let fitted = state.is_some_and(|s| {
                    s.installed_kit_upgrades.contains(&u.stem)
                        || s.pending_kit_upgrade
                            .as_ref()
                            .is_some_and(|p| p.0 == u.stem)
                });
                fitted
                    || (!SimWorld::kit_upgrade_hidden(sq, kit, u) && self.upgrade_displayed(sq, u))
            })
            .map(|u| {
                let installed = state.is_some_and(|s| s.installed_kit_upgrades.contains(&u.stem));
                let pending = state
                    .and_then(|s| s.pending_kit_upgrade.as_ref())
                    .filter(|p| p.0 == u.stem);
                let progress = if installed {
                    1.0
                } else if let Some((_, left, total)) = pending {
                    (1.0 - left / total.max(1e-3)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut view = RetailUpgradeView {
                    spec: self.effective_upgrade(sq.owner, u),
                    installed,
                    in_progress: pending.is_some(),
                    progress,
                    locked_reason: if installed || pending.is_some() {
                        None
                    } else {
                        self.upgrade_lock(sq, kit, u)
                    },
                };
                self.m64_patch_kit_view(sq, &mut view);
                view
            })
            .collect()
    }

    pub(crate) fn ability_is_on(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        let state = self.m23.squads.get(&sq.id);
        match a.archetype {
            AbilityArchetype::HoldFire => sq.hold_fire,
            AbilityArchetype::Prioritize => sq.prioritize_vehicles,
            AbilityArchetype::CounterBattery => self.m23.counter_battery.contains_key(&sq.id),
            _ => state.is_some_and(|s| {
                s.active_toggles.contains(&a.stem) || s.active_buffs.contains_key(&a.stem)
            }),
        }
    }

    fn shared_barrage_cooldown(&self, sq: &Squad, a: &RetailAbilitySpec) -> f32 {
        if is_primary_barrage(self.squad_kit(sq), a) {
            sq.barrage_cd_secs.max(0.0)
        } else {
            0.0
        }
    }

    /// Retail upgrade stems the player owns: finished faction and building research and
    /// the doctrine upgrades bought from the commander.
    pub fn player_retail_upgrades(&self, player_id: PlayerId) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(p) = self.players.get(player_id as usize) else {
            return out;
        };
        for t in &p.faction_techs {
            out.insert(t.retail_blueprint().to_string());
        }
        for t in &p.building_techs {
            out.insert(t.retail_blueprint().to_string());
        }
        for path in &p.doctrine_unlocks {
            out.insert(path_stem(path).to_string());
            if let Some(row) = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.rgd_path == path.as_str())
                && !row.upgrade.is_empty()
            {
                out.insert(row.upgrade.to_string());
            }
        }
        // Milestone 72 (BUG-363): and those a card that casts an ability granted at its CP.
        if let Some(commander) = self.active_retail_commander(player_id) {
            for row in commander.doctrine() {
                if self.commander_card_upgrade_granted(player_id, row) {
                    out.insert(row.upgrade.to_string());
                }
            }
        }
        // The sim's own research flags, by the retail upgrades they stand for.
        if p.unlocked_molotov {
            out.insert("base_conscript_molotov_unlock_mp".to_string());
            out.insert("hq_grenade_package_mp".to_string());
        }
        if p.unlocked_weapon_racks {
            out.insert("weapon_rack_unlock_mp".to_string());
        }
        if p.unlocked_medics {
            out.insert("troop_support_medics".to_string());
        }
        out
    }

    /// `Err` with the lock when a gate token list is not met.
    fn gates_status(
        &self,
        sq: &Squad,
        kit: Option<&RetailSquadKit>,
        gates: &[String],
        forbidden: &[String],
    ) -> Result<(), GateFail> {
        let owned = self.player_retail_upgrades(sq.owner);
        let state = self.m23.squads.get(&sq.id);
        let installed = |stem: &str| state.is_some_and(|s| s.installed_kit_upgrades.contains(stem));
        let toggled = |stem: &str| state.is_some_and(|s| s.active_toggles.contains(stem));
        // Player gates: one owned unlock of the listed ones is enough (`required_any`). An
        // unlock the sim has no way to grant (a scripted or command-point unlock) counts as
        // met; the ability is on the retail card either way.
        let player: Vec<&str> = gates
            .iter()
            .filter_map(|g| g.strip_prefix("player:"))
            .collect();
        let all_modeled = player.iter().all(|u| sim_models_player_upgrade(u));
        if !player.is_empty() && all_modeled && !player.iter().any(|u| owned.contains(*u)) {
            return Err(if player.iter().all(|u| is_tech_unlock(u)) {
                GateFail::Tech
            } else {
                GateFail::Commander
            });
        }
        for g in gates {
            if let Some(up) = g.strip_prefix("squad:") {
                // A kit upgrade must be fitted; markers the sim does not model pass.
                let is_kit_upgrade = kit.is_some_and(|k| k.upgrade(up).is_some());
                if is_kit_upgrade && !installed(up) {
                    return Err(GateFail::Tech);
                }
                if up == "base_conscript_molotov_unlock_mp" && !owned.contains(up) {
                    return Err(GateFail::Tech);
                }
                // Milestone 57 (BUG-132): spawn markers only some blueprints carry.
                if !is_kit_upgrade
                    && crate::m57::spawn_marker_met(sq, up, installed(up)) == Some(false)
                {
                    return Err(GateFail::Tech);
                }
            } else if let Some(item) = g.strip_prefix("slot:") {
                // Any fitted kit upgrade that grants the item meets the gate.
                let granters: Vec<&str> = kit
                    .map(|k| {
                        k.upgrades
                            .iter()
                            .filter(|u| u.grants_slot_items.iter().any(|s| s == item))
                            .map(|u| u.stem.as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                if !granters.is_empty() && !granters.iter().any(|u| installed(u)) {
                    return Err(GateFail::Tech);
                }
            }
        }
        for f in forbidden {
            if let Some(up) = f.strip_prefix("squad:") {
                let counter = up.contains("counter_barrage") || up.contains("counter_battery");
                if installed(up)
                    || toggled(up)
                    || (counter && self.m23.counter_battery.contains_key(&sq.id))
                {
                    return Err(GateFail::Exclusive);
                }
            } else if let Some(up) = f.strip_prefix("player:")
                && owned.contains(up)
            {
                return Err(GateFail::Exclusive);
            } else if let Some(item) = f.strip_prefix("slot:")
                && self.m53_carries_slot_item(sq, kit, item)
            {
                // Milestone 53 (BUG-085): retail `max_owned 0` slot rows exclude.
                return Err(GateFail::Exclusive);
            }
        }
        Ok(())
    }

    /// Whether ability `a` is on `sq`'s card at all (Milestone 39): every retail
    /// `usage_and_display` gate is met, else the button is hidden rather than greyed out. A
    /// `player:` gate needs the upgrade owned (a commander or tech unlock not yet bought
    /// keeps its buttons off the card); a `squad:` gate naming a kit upgrade needs it
    /// fitted; a stance marker (`hulldown_activated`, `command_vehicle_active`,
    /// `…_is_on`) needs that toggle running; any other `squad:` marker (granted at spawn)
    /// counts as met. `any:` tokens need one of their gates. Passive abilities are never
    /// buttons.
    pub fn ability_displayed(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        if a.is_passive {
            return false;
        }
        self.display_gates_met(sq, &a.display_gates)
    }

    /// Whether kit upgrade `u` is on `sq`'s card (Milestone 57, BUG-121): its retail
    /// `usage_and_display` gates are met, the same rule as [`Self::ability_displayed`].
    /// Stock Riflemen do not see the M1 carbine package until the commander's
    /// `riflemen_carbine_specialization` is owned.
    pub fn upgrade_displayed(&self, sq: &Squad, u: &RetailSquadUpgradeSpec) -> bool {
        self.display_gates_met(sq, &u.display_gates)
    }

    pub(crate) fn display_gates_met(&self, sq: &Squad, display_gates: &[String]) -> bool {
        if display_gates.is_empty() {
            return true;
        }
        let owned = self.player_retail_upgrades(sq.owner);
        let kit = self.squad_kit(sq);
        let state = self.m23.squads.get(&sq.id);
        let met = |g: &str| -> bool {
            if let Some(up) = g.strip_prefix("player:") {
                owned.contains(up)
            } else if let Some(up) = g.strip_prefix("squad:") {
                let fitted = state.is_some_and(|s| {
                    s.installed_kit_upgrades.contains(up)
                        || s.active_toggles.contains(up)
                        || s.active_buffs.contains_key(up)
                });
                let stance =
                    up.ends_with("activated") || up.ends_with("_active") || up.ends_with("_is_on");
                if stance {
                    // The marker's own toggle is not named; any running stance counts.
                    fitted
                        || state.is_some_and(|s| {
                            !s.active_toggles.is_empty()
                                || s.active_buffs
                                    .keys()
                                    .any(|k| !crate::m72_commander::is_army_key(k))
                        })
                } else if kit.is_some_and(|k| k.upgrade(up).is_some()) {
                    fitted
                } else {
                    crate::m57::spawn_marker_met(sq, up, fitted).unwrap_or(true)
                }
            } else {
                true
            }
        };
        display_gates.iter().all(|g| match g.strip_prefix("any:") {
            Some(list) => list.split('|').any(&met),
            None => met(g),
        })
    }

    /// Why `a` cannot be fired by `sq` right now (`None` when it can).
    pub fn ability_lock(&self, sq: &Squad, a: &RetailAbilitySpec) -> Option<AbilityLockReason> {
        // Milestone 72 (BUG-375): a button that is not on the card cannot be pressed. The
        // any-of list of `gates` let Riflemen throw Molotovs, light flares and Fire Up once
        // any officer post stood, with no commander that brings them.
        if !a.is_passive && !self.ability_displayed(sq, a) {
            return Some(
                if a.display_gates
                    .iter()
                    .all(|g| g.strip_prefix("player:").is_some_and(is_tech_unlock))
                {
                    AbilityLockReason::Tech
                } else {
                    AbilityLockReason::Commander
                },
            );
        }
        if a.vet_required > 0 && sq.vet_level < a.vet_required {
            return Some(AbilityLockReason::Vet(a.vet_required));
        }
        match self.gates_status(sq, self.squad_kit(sq), &a.gates, &a.forbidden) {
            Err(GateFail::Commander) => return Some(AbilityLockReason::Commander),
            Err(GateFail::Tech | GateFail::Exclusive) => return Some(AbilityLockReason::Tech),
            Ok(()) => {}
        }
        let state = self.m23.squads.get(&sq.id);
        if state.is_some_and(|s| s.used_once.contains(&a.stem)) {
            return Some(AbilityLockReason::AlreadyUsed);
        }
        let cd = state
            .and_then(|s| s.ability_cooldowns.get(&a.stem))
            .copied()
            .unwrap_or(0.0)
            .max(self.shared_barrage_cooldown(sq, a));
        let reloading = a.stem == crate::m72_orders::STURMTIGER_RELOAD
            && state.is_some_and(|s| s.active_buffs.contains_key(&a.stem));
        if cd > 0.0 || reloading {
            return Some(AbilityLockReason::Cooldown);
        }
        let r = &self.players.get(sq.owner as usize)?.resources;
        // Priced as this squad pays it (veterancy and bulletins), whichever copy came in.
        let cost_mun = self
            .squad_kit(sq)
            .and_then(|k| k.ability(&a.stem))
            .map_or(a.cost_mun, |raw| self.effective_ability(sq, raw).cost_mun);
        if r.manpower < a.cost_mp || r.munitions < cost_mun || r.fuel < a.cost_fuel {
            return Some(AbilityLockReason::Resources);
        }
        None
    }

    pub(crate) fn upgrade_lock(
        &self,
        sq: &Squad,
        kit: &RetailSquadKit,
        u: &RetailSquadUpgradeSpec,
    ) -> Option<UpgradeLockReason> {
        let state = self.m23.squads.get(&sq.id);
        // Another variant of the same button fitted or being fitted.
        let same_button = |o: &RetailSquadUpgradeSpec| {
            o.stem != u.stem && o.archetype == u.archetype && o.ui_pos_raw == u.ui_pos_raw
        };
        // A replacement after a drop may be bought beside the package it replaces.
        let replaces_drop =
            crate::m35::is_replacement_stem(&u.stem) && !SimWorld::kit_upgrade_hidden(sq, kit, u);
        if let Some(s) = state.filter(|_| !replaces_drop) {
            let busy_variant = kit.upgrades.iter().filter(|o| same_button(o)).any(|o| {
                s.installed_kit_upgrades.contains(&o.stem)
                    || s.pending_kit_upgrade
                        .as_ref()
                        .is_some_and(|p| p.0 == o.stem)
            });
            if busy_variant {
                return Some(UpgradeLockReason::MutuallyExclusive);
            }
        }
        if !self.upgrade_displayed(sq, u) {
            return Some(UpgradeLockReason::Commander);
        }
        if u.vet_required > 0 && sq.vet_level < u.vet_required {
            return Some(UpgradeLockReason::Vet(u.vet_required));
        }
        match self.gates_status(sq, Some(kit), &u.gates, &u.forbidden) {
            Err(GateFail::Commander) => return Some(UpgradeLockReason::Commander),
            Err(GateFail::Tech) => return Some(UpgradeLockReason::Tech),
            Err(GateFail::Exclusive) => return Some(UpgradeLockReason::MutuallyExclusive),
            Ok(()) => {}
        }
        if u.slot_item_size > 0 {
            let used = u32::from(sq.weapon_slots_used);
            // M75 (BUG-407): a team weapon's crew carries no slot items, whatever its
            // retail `num_slots` (the pack howitzer's 1, the 17-pounder's 4).
            let max = if sq.role.is_team_weapon() {
                0
            } else {
                u32::from(kit.max_weapon_slots.max(sq.weapon_slots_max))
            };
            if used + u32::from(u.slot_item_size) > max {
                return Some(UpgradeLockReason::Slots);
            }
        }
        // BUG-151 (M58): retail `required_in_territory in_supply`.
        if self.upgrade_out_of_supply(sq, &u.stem) {
            return Some(UpgradeLockReason::Tech);
        }
        let r = &self.players.get(sq.owner as usize)?.resources;
        let u = &self.effective_upgrade(sq.owner, u);
        if r.manpower < u.cost_mp || r.munitions < u.cost_mun || r.fuel < u.cost_fuel {
            return Some(UpgradeLockReason::Resources);
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateFail {
    Commander,
    Tech,
    Exclusive,
}

/// Whether the sim can grant this retail player upgrade: commander abilities, faction and
/// building research, and the sim's own research flags.
pub fn sim_models_player_upgrade(name: &str) -> bool {
    static KNOWN: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    KNOWN
        .get_or_init(|| {
            let mut set = BTreeSet::new();
            for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
                set.insert(path_stem(row.rgd_path).to_string());
                if !row.upgrade.is_empty() {
                    set.insert(row.upgrade.to_string());
                }
            }
            for t in crate::protocol::FactionTech::ALL {
                set.insert(t.retail_blueprint().to_string());
            }
            for t in crate::protocol::BuildingTech::ALL {
                set.insert(t.retail_blueprint().to_string());
            }
            for flag in [
                "base_conscript_molotov_unlock_mp",
                "hq_grenade_package_mp",
                "weapon_rack_unlock_mp",
                "troop_support_medics",
            ] {
                set.insert(flag.to_string());
            }
            set
        })
        .contains(name)
}

/// Player upgrades that are base research, not commander unlocks.
fn is_tech_unlock(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    crate::protocol::FactionTech::ALL
        .iter()
        .any(|t| t.retail_blueprint() == n)
        || crate::protocol::BuildingTech::ALL
            .iter()
            .any(|t| t.retail_blueprint() == n)
        || [
            "battle_phase",
            "building_",
            "dispatched",
            "command_unlock",
            "hq_",
            "mills_bomb",
            "rifle_command",
            "weapon_rack",
            "company_hammer",
            "company_anvil",
            "tech_structure",
            "bereich",
            "battle_group",
            "panzer_authorization",
            "medic_healing",
            "repair_engineers",
            "retreat_point",
            "increased_squad_size",
            "conscript_ptrs",
            "conscript_repair_kit",
            "conscript_assault_package",
            "mobilize_reserves",
            "panzerschreck_unlocked",
            "troop_support_medics",
        ]
        .iter()
        .any(|w| n.contains(w))
}

fn path_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rgd").unwrap_or(name)
}

/// The squad's main barrage: what the legacy `Barrage` command fires.
fn primary_barrage(kit: &RetailSquadKit) -> Option<&RetailAbilitySpec> {
    // The OKW Stuka zu Fuss's only main barrage is its creeping one.
    let order = [
        AbilityArchetype::BarrageHe,
        AbilityArchetype::BarrageRocket,
        AbilityArchetype::BarrageDelayedFuse,
        AbilityArchetype::Airburst,
        AbilityArchetype::BarrageCreeping,
    ];
    order.iter().find_map(|&arch| {
        kit.abilities_of(arch)
            .min_by_key(|a| (a.vet_required, a.gates.len(), a.ui_pos_raw))
    })
}

/// Kit ability `a` as squad `sq` uses it at its veterancy (Milestone 63, BUG-214): retail
/// ranks shorten the recharge, lengthen the range, cut the munitions price or stretch the
/// duration of single abilities (`apply_to_ability` modifiers,
/// [`crate::stats::VetAbilityMod`]).
pub(crate) fn vet_ability(sq: &Squad, a: &RetailAbilitySpec) -> RetailAbilitySpec {
    let mut out = a.clone();
    let mut m = crate::stats::VetAbilityMod::new(&a.stem);
    let mut any = false;
    for r in sq
        .vet_ranks
        .iter()
        .filter(|r| r.rank > 0 && r.rank <= sq.vet_level)
    {
        if let Some(x) = r.ability_mod(&a.stem) {
            m.combine(x);
            any = true;
        }
    }
    // Milestone 72: an upgrade may reprice one ability too (a Veteran Squad Leader's
    // Grenadiers heal for free).
    if let Some(x) = sq
        .upgrade_mods
        .as_ref()
        .and_then(|u| u.ability_mod(&a.stem))
    {
        m.combine(x);
        any = true;
    }
    if any {
        out.recharge_secs = m.recharge(a.recharge_secs);
        out.range_max = m.range(a.range_max);
        out.cost_mun = m.cost_mun(a.cost_mun);
        out.duration_secs = m.duration(a.duration_secs);
    }
    out
}

fn is_primary_barrage(kit: Option<&RetailSquadKit>, a: &RetailAbilitySpec) -> bool {
    kit.and_then(primary_barrage)
        .is_some_and(|p| p.stem == a.stem)
}

/// Legacy `Barrage` spec of a kit squad, from the offline kit table (the renderer's
/// reticle reads it through [`barrage_spec`] too); `None` when the squad has no kit
/// barrage.
pub(crate) fn kit_legacy_barrage_spec(
    sq: &Squad,
    legacy: Option<BarrageSpec>,
) -> Option<BarrageSpec> {
    let kit = crate::squad_kits::offline_kit_static(&sq.retail_squad)?;
    let a = primary_barrage(kit)?;
    Some(barrage_spec_from_ability(a, legacy))
}

/// A [`BarrageSpec`] carrying a kit ability's retail numbers. Names and icons come from
/// the offline table (`'static`), else a fixed label.
pub(crate) fn barrage_spec_from_ability(
    a: &RetailAbilitySpec,
    legacy: Option<BarrageSpec>,
) -> BarrageSpec {
    let (name, icon): (&'static str, &'static str) =
        crate::squad_kits::offline_ability_static(&a.stem)
            .map(|s| (s.display_name.as_str(), s.icon_name.as_str()))
            .unwrap_or(("Barrage", ""));
    let fallback = legacy.unwrap_or(BarrageSpec {
        name,
        icon,
        shells: 4,
        first_delay_secs: 1.5,
        interval_secs: 5.0,
        range: 80.0,
        recharge_secs: 30.0,
        cost_mun: 0.0,
        damage: 80.0,
        radius: 4.0,
        scatter: 5.0,
    });
    BarrageSpec {
        name,
        icon,
        shells: if a.shells > 0 {
            u32::from(a.shells)
        } else {
            fallback.shells.max(1)
        },
        first_delay_secs: if a.windup_secs > 0.0 {
            a.windup_secs.clamp(0.5, 2.5)
        } else {
            fallback.first_delay_secs
        },
        interval_secs: if a.shell_interval_secs > 0.0 {
            a.shell_interval_secs
        } else {
            fallback.interval_secs
        },
        range: if a.range_max > 0.0 {
            a.range_max
        } else {
            fallback.range
        },
        recharge_secs: a.recharge_secs,
        cost_mun: a.cost_mun,
        damage: if a.damage > 0.0 {
            a.damage
        } else {
            fallback.damage
        },
        radius: if a.aoe_radius > 0.0 {
            a.aoe_radius
        } else {
            fallback.radius
        },
        scatter: if a.scatter > 0.0 {
            a.scatter
        } else {
            fallback.scatter
        },
    }
}

/// Words of a legacy [`SquadUpgrade`] in retail upgrade stems (the Stage 1 audit's table).
fn legacy_upgrade_words(upgrade: SquadUpgrade) -> &'static [&'static str] {
    match upgrade {
        SquadUpgrade::SevenMan => &["mobilize", "7_man", "seven"],
        SquadUpgrade::QuadFifty => &["quad", "m17", "aa_gun"],
        SquadUpgrade::MineSweeper => &["minesweeper", "sweeper", "hazard"],
        SquadUpgrade::Flamethrower => &["flame"],
        SquadUpgrade::Ptrs => &["ptrs"],
        SquadUpgrade::Dp28 => &["dp-28", "dp28", "dp_28"],
        SquadUpgrade::Mg42Lmg => &["lmg42", "lmg_42", "mg42", "mg34", "lmg"],
        SquadUpgrade::Panzerschreck => &["schreck"],
        SquadUpgrade::Bar => &["_bar", "bar_", "m1918", "browning"],
        SquadUpgrade::Bazooka => &["bazooka"],
        SquadUpgrade::Stg44 => &["stg44", "stg_44", "stg", "mp44"],
        SquadUpgrade::Bren => &["bren"],
        SquadUpgrade::Piat => &["piat"],
        SquadUpgrade::AmbushCamo => &["ambush", "camo"],
    }
}

/// Whether the kit lists a retail upgrade for a legacy [`SquadUpgrade`].
pub fn kit_allows_legacy_upgrade(kit: &RetailSquadKit, upgrade: SquadUpgrade) -> bool {
    let words = legacy_upgrade_words(upgrade);
    kit.upgrades.iter().any(|u| {
        let key = format!("{} {}", u.stem, u.display_name).to_ascii_lowercase();
        words.iter().any(|w| key.contains(w))
    })
}

/// Upgrades retail lists on the vehicle's entity blueprint (`ebps` `upgrade_ext/
/// standard_upgrades`) rather than its squad blueprint, so the squad kit never carries them:
/// the M5 Half-track's M17 Quad .50 package (`m5_halftrack_mp` ->
/// `m5_halftrack_72k_aa_gun_package_mp`, live 4.0.24336.0).
fn entity_upgrade_allowed(sq: &Squad, upgrade: SquadUpgrade) -> bool {
    upgrade == SquadUpgrade::QuadFifty && sq.is_m5_halftrack()
}

/// Kit archetypes that may carry a legacy grenade payload.
fn payload_archetypes(payload: GrenadePayload) -> &'static [AbilityArchetype] {
    use AbilityArchetype as A;
    match payload {
        GrenadePayload::Blast => &[A::GrenadeFrag, A::GrenadeBundle],
        GrenadePayload::BundleGrenade => &[A::GrenadeBundle, A::GrenadeFrag],
        GrenadePayload::RifleGrenade => &[A::RifleGrenade],
        GrenadePayload::SatchelCharge => &[A::Satchel],
        GrenadePayload::Molotov | GrenadePayload::IncendiaryGrenade => &[A::GrenadeIncendiary],
        GrenadePayload::IncendiaryShell | GrenadePayload::Shell { .. } => &[
            A::GrenadeFrag,
            A::GrenadeBundle,
            A::GrenadeIncendiary,
            A::RifleGrenade,
        ],
    }
}

const KIT_GRENADE_ORDER: [AbilityArchetype; 5] = [
    AbilityArchetype::GrenadeFrag,
    AbilityArchetype::GrenadeBundle,
    AbilityArchetype::GrenadeIncendiary,
    AbilityArchetype::RifleGrenade,
    AbilityArchetype::Satchel,
];

// ---------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// Check a legacy command against the squad's retail kit: `None` refuses it, `Some`
    /// passes it on (possibly rerouted to the kit's own ability). Squads without a kit
    /// pass everything.
    pub(crate) fn m23_gate_command(
        &self,
        player_id: PlayerId,
        cmd: &SimCommand,
    ) -> Option<SimCommand> {
        if let SimCommand::Queued(inner) = cmd {
            return self
                .m23_gate_command(player_id, inner)
                .map(|c| SimCommand::Queued(Box::new(c)));
        }
        let Some(id) = cmd.squad_id() else {
            return Some(cmd.clone());
        };
        let Some(sq) = self.squads.get(&id) else {
            return Some(cmd.clone());
        };
        let Some(kit) = self.squad_kit(sq) else {
            return Some(cmd.clone());
        };
        use AbilityArchetype as A;
        let reroute = |a: &RetailAbilitySpec, x: f32, z: f32| SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: a.stem.clone(),
            target_x: x,
            target_z: z,
            target_squad: None,
            end_x: None,
            end_z: None,
        };
        match cmd {
            SimCommand::ThrowGrenade { x, z, .. } => {
                // The legacy grenade runs (its costs and bulletins apply) when the card has a
                // usable grenade of that kind. A Molotov the card does not need researched, or
                // a grenade the card lacks, is thrown from the card instead (Guards throw their
                // RGD-33, never a satchel); a locked card grenade refuses the order.
                // A grenade a bought commander upgrade carries (Urban Assault rifle grenades)
                // comes with that upgrade's slot item, not the base card.
                if base_tech::commander_grenade(sq).is_some() {
                    return Some(cmd.clone());
                }
                let payload = self.legacy_grenade_payload(player_id, sq);
                let usable = |arch: AbilityArchetype| {
                    kit.abilities_of(arch)
                        .find(|a| self.ability_lock(sq, a).is_none())
                };
                let wanted = payload_archetypes(payload);
                if let Some(a) = wanted.iter().find_map(|&a| usable(a)) {
                    let molotov_unresearched = matches!(payload, GrenadePayload::Molotov)
                        && !self
                            .players
                            .get(player_id as usize)
                            .is_some_and(|p| p.unlocked_molotov);
                    return Some(if molotov_unresearched {
                        reroute(a, *x, *z)
                    } else {
                        cmd.clone()
                    });
                }
                if wanted.iter().any(|&a| kit.has_archetype(a)) {
                    return None;
                }
                KIT_GRENADE_ORDER
                    .iter()
                    .find_map(|&a| usable(a))
                    .map(|a| reroute(a, *x, *z))
            }
            SimCommand::ThrowSmoke { x, z, .. } => {
                if kit.has_archetype(A::SmokeGrenade) {
                    Some(cmd.clone())
                } else if sq.role.is_vehicle() {
                    kit.abilities_of(A::VehicleSmoke)
                        .next()
                        .map(|a| reroute(a, *x, *z))
                } else {
                    None
                }
            }
            // Milestone 60 (BUG-175): the Riflemen's AT rifle grenade sits on their card as a
            // rifle grenade; it is their snare all the same.
            SimCommand::ThrowAtGrenade { .. } => {
                self.m60_kit_carries_snare(sq).then(|| cmd.clone())
            }
            // Barrages fire a card ability, so its own lock (veterancy, unlocks, its own
            // recharge) applies; the legacy handler still checks the cost.
            SimCommand::Barrage { .. } => {
                let a = primary_barrage(kit)?;
                self.lock_allows_legacy(sq, a).then(|| cmd.clone())
            }
            SimCommand::CreepingBarrage { .. } => {
                let a = kit
                    .abilities_of(A::BarrageCreeping)
                    .min_by_key(|a| (a.vet_required, a.gates.len()))?;
                self.lock_allows_legacy(sq, a).then(|| cmd.clone())
            }
            SimCommand::TogglePrioritizeVehicles { .. } => {
                kit.has_archetype(A::Prioritize).then(|| cmd.clone())
            }
            SimCommand::PopVehicleSmoke { .. } => {
                kit.has_archetype(A::VehicleSmoke).then(|| cmd.clone())
            }
            // BUG-558 (M85): the flamethrower on the card, one man's own retail weapon. The
            // old order armed the whole squad with it and kept the firing cycle of the gun it
            // replaced: Pioneers burnt ten times the men Combat Engineers did.
            SimCommand::UpgradeSquad {
                squad_id,
                upgrade: SquadUpgrade::Flamethrower,
            } => kit
                .upgrades
                .iter()
                .filter(|u| u.archetype == UpgradeArchetype::Flamethrower)
                .find(|u| self.upgrade_lock(sq, kit, u).is_none())
                .map(|u| SimCommand::PurchaseSquadKitUpgrade {
                    squad_id: *squad_id,
                    upgrade_stem: u.stem.clone(),
                }),
            SimCommand::UpgradeSquad { upgrade, .. } => (kit_allows_legacy_upgrade(kit, *upgrade)
                || self.legacy_rack_pickup(sq, *upgrade)
                || entity_upgrade_allowed(sq, *upgrade))
            .then(|| cmd.clone()),
            _ => Some(cmd.clone()),
        }
    }

    /// A legacy order may fire a card ability when nothing but its cost holds it back (the
    /// legacy handler charges and checks that itself).
    fn lock_allows_legacy(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        matches!(
            self.ability_lock(sq, a),
            None | Some(AbilityLockReason::Resources)
        )
    }

    /// Weapon-rack pickups (Bazooka, BAR, Bren, PIAT at the base racks) are retail pickups,
    /// not squad upgrades: they stay open beside a kit.
    fn legacy_rack_pickup(&self, sq: &Squad, upgrade: SquadUpgrade) -> bool {
        // BUG-463 (M82): a British Bren or PIAT order passes while that weapon's rack
        // stands; away from it the squad walks there first.
        if matches!(upgrade, SquadUpgrade::Bren | SquadUpgrade::Piat)
            && self.has_british_racks(sq.owner)
        {
            return self
                .british_weapon_rack(sq.owner, upgrade)
                .is_some_and(|r| r.built);
        }
        matches!(
            upgrade,
            SquadUpgrade::Bazooka | SquadUpgrade::Bar | SquadUpgrade::Bren | SquadUpgrade::Piat
        ) && self.weapon_racks_in_reach(sq.owner, sq.x, sq.z)
    }

    /// The payload the legacy `ThrowGrenade` handler would throw for `sq`.
    fn legacy_grenade_payload(&self, player_id: PlayerId, sq: &Squad) -> GrenadePayload {
        let faction = self
            .players
            .get(player_id as usize)
            .map(|p| p.faction)
            .unwrap_or(Faction::Soviet);
        let frag = soviet_line_throws_frag(faction, sq.role, &sq.display_name);
        let own = if frag {
            None
        } else {
            base_tech::commander_grenade(sq).or_else(|| squad_grenade(faction, sq.role))
        };
        match own {
            Some(g) => g.payload,
            None if faction == Faction::Soviet && sq.role == SquadRole::LineInfantry && !frag => {
                GrenadePayload::Molotov
            }
            None => GrenadePayload::Blast,
        }
    }

    /// The two kit commands.
    pub(crate) fn m23_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match cmd {
            SimCommand::ActivateSquadAbility {
                squad_id,
                ability_stem,
                target_x,
                target_z,
                target_squad,
                end_x,
                end_z,
            } => {
                let end = match (end_x, end_z) {
                    (Some(x), Some(z)) => Some((*x, *z)),
                    _ => None,
                };
                self.activate_squad_ability(
                    player_id,
                    *squad_id,
                    ability_stem,
                    (*target_x, *target_z),
                    *target_squad,
                    end,
                );
            }
            SimCommand::PurchaseSquadKitUpgrade {
                squad_id,
                upgrade_stem,
            } => {
                self.purchase_squad_kit_upgrade(player_id, *squad_id, upgrade_stem);
            }
            _ => {}
        }
    }

    /// A new order cancels the kit ability the squad was walking toward and its barrage.
    pub(crate) fn m23_cancel_for_order(&mut self, squad_id: SquadId) {
        self.m23.pending_abilities.remove(&squad_id);
        self.m23.pending_kit_barrage.remove(&squad_id);
        self.m23.barrages.retain(|b| b.squad_id != squad_id);
        self.m85.plans.remove(&squad_id);
        self.m23.rams.remove(&squad_id);
        // BUG-463 (M82): a new order calls off a walk to a British rack.
        self.m82.rack_walks.remove(&squad_id);
    }

    /// Fire a kit ability. Returns whether the order was taken.
    pub fn activate_squad_ability(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        stem: &str,
        target: (f32, f32),
        target_squad: Option<SquadId>,
        end: Option<(f32, f32)>,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating {
            return false;
        }
        let Some(kit) = self.squad_kit(sq) else {
            return false;
        };
        let Some(spec) = kit.ability(stem).map(|a| self.effective_ability(sq, a)) else {
            return false;
        };
        if spec.is_passive {
            return false;
        }
        // Conscript Merge (`merge_ability_mp`, retail range 3, own squads only): into the
        // clicked squad, or the closest eligible squad near the clicked point (Milestone 26).
        if spec.stem.contains("merge") && !spec.stem.contains("emergency") {
            return self.m26_merge_ability(player_id, squad_id, target, target_squad);
        }
        // A toggle that is on switches off for free.
        let is_toggle = spec.target_mode == AbilityTargetMode::Toggle;
        if is_toggle && self.ability_is_on(sq, &spec) {
            // Milestone 53 (BUG-088): a toggle with retail `toggled_recharge_time_on/off`
            // (Guards Firing Positions) cannot switch off until its on-recharge ran, and
            // switching off starts its off-recharge.
            if let Some((_, off)) = crate::m53::toggled_recharge(&spec.stem) {
                let left = self
                    .m23
                    .squads
                    .get(&squad_id)
                    .and_then(|s| s.ability_cooldowns.get(&spec.stem))
                    .copied()
                    .unwrap_or(0.0);
                if left > 0.0 {
                    return false;
                }
                self.toggle_off(squad_id, &spec);
                self.m23
                    .squads
                    .entry(squad_id)
                    .or_default()
                    .ability_cooldowns
                    .insert(spec.stem.clone(), off);
                return true;
            }
            self.toggle_off(squad_id, &spec);
            return true;
        }
        if let Some(lock) = self.ability_lock(sq, &spec) {
            // Firing an empty Sturmtiger loads it (BUG-361); the AI only knows "fire".
            if spec.stem == crate::m72_orders::STURMTIGER_ROCKET
                && lock != AbilityLockReason::Resources
            {
                self.activate_squad_ability(
                    player_id,
                    squad_id,
                    crate::m72_orders::STURMTIGER_RELOAD,
                    target,
                    None,
                    None,
                );
                return false;
            }
            if lock == AbilityLockReason::Resources {
                let owner = sq.owner;
                self.note_resource_denied(owner, spec.cost_mp, spec.cost_mun, spec.cost_fuel, 0);
            }
            return false;
        }
        let (sx, sz) = (sq.x, sq.z);
        // Unit-aimed abilities aim at the unit; it must be a live squad of the right side.
        let mut aim = target;
        if matches!(
            spec.target_mode,
            AbilityTargetMode::EnemyUnit
                | AbilityTargetMode::EnemyVehicle
                | AbilityTargetMode::FriendlyUnit
        ) {
            let team = sq.team;
            let want_enemy = spec.target_mode != AbilityTargetMode::FriendlyUnit;
            let pick = target_squad
                .and_then(|t| self.squads.get(&t))
                .filter(|t| t.models > 0 && (t.team != team) == want_enemy)
                .filter(|t| {
                    spec.target_mode != AbilityTargetMode::EnemyVehicle || t.role.is_vehicle()
                })
                .map(|t| (t.id, t.x, t.z));
            match pick {
                Some((_, tx, tz)) => aim = (tx, tz),
                None if spec.target_mode == AbilityTargetMode::FriendlyUnit => {
                    // Heal / repair with no unit: the squad itself.
                    aim = (sx, sz);
                }
                None => return false,
            }
        }
        // Milestone 55 (BUG-108): a barrage or rifle grenade aimed inside its retail minimum
        // range is refused, with a ticker.
        if self.m55_refuse_kit_ability(squad_id, &spec, aim) {
            return false;
        }
        let barrage = !crate::m72_orders::is_order_not_barrage(&spec.stem);
        if barrage && spec.archetype.is_barrage()
            || spec.archetype == AbilityArchetype::CounterBattery && !is_toggle && spec.shells > 0
        {
            return self.order_kit_barrage(player_id, squad_id, &spec, aim, end);
        }
        // Milestone 72 (BUG-359): retail measures an ability's reach to the edge of the thing
        // clicked, not its middle: menders and wire cutters walk up to the edge themselves.
        let walks_itself =
            spec.archetype == AbilityArchetype::Repair || crate::m70_crush::is_wire_cutter(&spec);
        if spec.target_mode.replaces_order() && spec.range_max > 0.0 && !walks_itself {
            let d = dist_sq(sx, sz, aim.0, aim.1).sqrt();
            if d > spec.range_max + 0.5 {
                self.walk_into_range(squad_id, aim, spec.range_max);
                self.m23.pending_abilities.insert(
                    squad_id,
                    PendingKitAbility {
                        stem: spec.stem.clone(),
                        target: aim,
                        target_squad,
                        range: spec.range_max,
                    },
                );
                return true;
            }
        }
        self.execute_kit_ability(squad_id, &spec, aim, target_squad, end)
    }

    /// Walk a squad to just inside `range` of `aim`.
    fn walk_into_range(&mut self, squad_id: SquadId, aim: (f32, f32), range: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let (sx, sz, agent, owner) = (sq.x, sq.z, sq.nav_agent(), sq.owner);
        self.release_garrison_for_order(owner, squad_id);
        let d = dist_sq(sx, sz, aim.0, aim.1).sqrt().max(0.01);
        let k = (range * 0.9) / d;
        let (gx, gz) = (aim.0 + (sx - aim.0) * k, aim.1 + (sz - aim.1) * k);
        let path = self.nav.find_path_for(sx, sz, gx, gz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.waypoints = if path.is_empty() {
                vec![(gx, gz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
            if is_crewed_weapon(sq.role) {
                sq.setup_progress = 0.0;
            }
        }
    }

    /// Order a kit barrage: walk into range, then [`SimWorld::step_barrages`] queues it.
    pub(crate) fn order_kit_barrage(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        end: Option<(f32, f32)>,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let range = if spec.range_max > 0.0 {
            spec.range_max
        } else {
            80.0
        };
        let d = dist_sq(sq.x, sq.z, aim.0, aim.1).sqrt();
        if spec.range_min > 0.0 && d < spec.range_min {
            return false;
        }
        let creep = self.creep_box(sq, &spec.stem);
        self.release_garrison_for_order(player_id, squad_id);
        if d > range {
            self.walk_into_range(squad_id, aim, range);
        } else if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.pending_barrage = Some(aim);
            // Milestone 85 (BUG-505): the drag aims every barrage that walks along a box (two
            // smoke barrages do too), and the box is as long as its ability's.
            sq.pending_creep_end =
                if creep.is_some() || spec.archetype == AbilityArchetype::BarrageCreeping {
                    let length = creep.map_or(CREEPING_BARRAGE_LENGTH_M, |(length, _)| length);
                    let away = (aim.0 - sq.x, aim.1 - sq.z);
                    let (dx, dz) = end
                        .map(|(ex, ez)| (ex - aim.0, ez - aim.1))
                        .filter(|(dx, dz)| dx * dx + dz * dz > 0.01)
                        .unwrap_or(away);
                    let len = (dx * dx + dz * dz).sqrt().max(0.01);
                    Some((aim.0 + dx / len * length, aim.1 + dz / len * length))
                } else {
                    None
                };
            sq.order = OrderKind::None;
        }
        self.m23
            .pending_kit_barrage
            .insert(squad_id, spec.stem.clone());
        true
    }

    /// The [`BarrageSpec`] a pending kit barrage fires with (`step_barrages`).
    pub(crate) fn pending_kit_barrage_spec(
        &self,
        sq: &Squad,
    ) -> Option<(BarrageSpec, AbilityArchetype, String)> {
        let stem = self.m23.pending_kit_barrage.get(&sq.id)?;
        let a = &self.effective_ability(sq, self.squad_kit(sq)?.ability(stem)?);
        let legacy = barrage_spec(
            self.players
                .get(sq.owner as usize)
                .map_or(Faction::Soviet, |p| p.faction),
            sq,
        );
        let mut spec = barrage_spec_from_ability(a, legacy);
        if a.scatter > 0.0 {
            // The fallback spread already carries the bulletin (`barrage_spec`).
            spec.scatter *= sq.bulletin_mods.barrage_scatter;
        }
        if a.shell_interval_secs > 0.0 {
            spec.interval_secs *= sq.bulletin_mods.barrage_reload;
        }
        Some((spec, a.archetype, stem.clone()))
    }

    /// Whether `stem` is the squad's main barrage (the one sharing `barrage_cd_secs`).
    pub(crate) fn kit_barrage_is_primary(&self, squad_id: SquadId, stem: &str) -> bool {
        self.squads
            .get(&squad_id)
            .and_then(|s| self.squad_kit(s))
            .and_then(primary_barrage)
            .is_none_or(|p| p.stem == stem)
    }

    /// The kit ability behind a legacy barrage of a kit squad: its creeping barrage for a
    /// creeping order, else its main barrage. The spec carries the retail numbers.
    pub(crate) fn legacy_kit_barrage(
        &self,
        sq: &Squad,
    ) -> Option<(BarrageSpec, AbilityArchetype, String)> {
        let kit = self.squad_kit(sq)?;
        let a = if sq.pending_creep_end.is_some() {
            kit.abilities_of(AbilityArchetype::BarrageCreeping)
                .min_by_key(|a| (a.vet_required, a.gates.len()))
                .or_else(|| primary_barrage(kit))?
        } else {
            primary_barrage(kit)?
        };
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        let mut spec =
            barrage_spec_from_ability(&self.effective_ability(sq, a), barrage_spec(faction, sq));
        if a.scatter > 0.0 {
            // The fallback spread already carries the bulletin (`barrage_spec`).
            spec.scatter *= sq.bulletin_mods.barrage_scatter;
        }
        if a.shell_interval_secs > 0.0 {
            spec.interval_secs *= sq.bulletin_mods.barrage_reload;
        }
        Some((spec, a.archetype, a.stem.clone()))
    }

    /// Pay for a kit ability and start its recharge.
    pub(crate) fn pay_kit_ability(&mut self, squad_id: SquadId, spec: &RetailAbilitySpec) -> bool {
        let Some(owner) = self.squads.get(&squad_id).map(|s| s.owner) else {
            return false;
        };
        // `spec` already carries the owner's intel bulletins (`SimWorld::effective_ability`).
        let cost_mun = spec.cost_mun;
        // Milestone 53 (BUG-088): a toggle's on-recharge is its retail
        // `toggled_recharge_time_on`, not the base `recharge_time`.
        let recharge = match crate::m53::toggled_recharge(&spec.stem) {
            Some((on, _)) => {
                on * self.bulletin_target_mult(owner, &spec.stem, BulletinStat::AbilityRecharge)
            }
            None => spec.recharge_secs,
        };
        let Some(p) = self.players.get_mut(owner as usize) else {
            return false;
        };
        let r = &mut p.resources;
        if r.manpower < spec.cost_mp || r.munitions < cost_mun || r.fuel < spec.cost_fuel {
            return false;
        }
        r.manpower -= spec.cost_mp;
        r.munitions -= cost_mun;
        r.fuel -= spec.cost_fuel;
        self.m72_tube_fired(squad_id, &spec.stem);
        let state = self.m23.squads.entry(squad_id).or_default();
        if recharge > 0.0 {
            state.ability_cooldowns.insert(spec.stem.clone(), recharge);
        }
        // M75 (BUG-410): retail `shared_timer` partners recharge with it.
        self.m75_share_cooldown(squad_id, &spec.stem, recharge);
        true
    }

    fn kit_buff_secs(spec: &RetailAbilitySpec) -> f32 {
        if spec.duration_secs > 0.0 {
            spec.duration_secs
        } else {
            KIT_DEFAULT_BUFF_SECS
        }
    }

    /// Start a stat effect on a squad (replacing a running one from the same stem).
    fn start_kit_buff(
        &mut self,
        squad_id: SquadId,
        key: &str,
        profile: KitBuffProfile,
        secs: Option<f32>,
    ) {
        self.end_kit_buff(squad_id, key);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            profile.apply(sq, true);
            if crate::m47::is_firing_positions_key(key) && !sq.role.is_vehicle() {
                sq.firing_positions_active = true;
            }
            if profile.immobile {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        } else {
            return;
        }
        self.m23
            .squads
            .entry(squad_id)
            .or_default()
            .active_buffs
            .insert(
                key.to_string(),
                ActiveKitBuff {
                    remaining_secs: secs,
                    profile,
                    delay_secs: 0.0,
                },
            );
    }

    /// Keep an aura effect (Milestone 70) running on a squad for `secs` more seconds.
    pub(crate) fn refresh_aura_buff(
        &mut self,
        squad_id: SquadId,
        key: &str,
        received_suppression: f32,
        accuracy: f32,
        secs: f32,
    ) {
        let running = self
            .m23
            .squads
            .get_mut(&squad_id)
            .and_then(|s| s.active_buffs.get_mut(key));
        if let Some(buff) = running {
            buff.remaining_secs = Some(secs);
            return;
        }
        let profile = KitBuffProfile {
            received_suppression,
            accuracy,
            ..KitBuffProfile::NEUTRAL
        };
        self.start_kit_buff(squad_id, key, profile, Some(secs));
    }

    /// Retail modifiers on a squad busy cutting wire, until [`Self::end_wire_cut_buff`].
    pub(crate) fn start_wire_cut_buff(&mut self, squad_id: SquadId, key: &str) {
        let profile = KitBuffProfile {
            received_accuracy: crate::m70_crush::WIRE_CUT_RECEIVED_ACCURACY,
            ..KitBuffProfile::NEUTRAL
        };
        self.start_kit_buff(squad_id, key, profile, None);
    }

    pub(crate) fn end_wire_cut_buff(&mut self, squad_id: SquadId, key: &str) {
        self.end_kit_buff(squad_id, key);
    }

    pub(crate) fn end_kit_buff(&mut self, squad_id: SquadId, key: &str) {
        let Some(buff) = self
            .m23
            .squads
            .get_mut(&squad_id)
            .and_then(|s| s.active_buffs.remove(key))
        else {
            return;
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            buff.profile.apply(sq, false);
            if crate::m47::is_firing_positions_key(key) {
                sq.firing_positions_active = false;
            }
        }
        self.m72_part_ended(squad_id, key, &buff);
    }

    fn toggle_off(&mut self, squad_id: SquadId, spec: &RetailAbilitySpec) {
        match spec.archetype {
            AbilityArchetype::HoldFire => {
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.hold_fire = false;
                }
            }
            AbilityArchetype::Prioritize => {
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.prioritize_vehicles = false;
                }
            }
            AbilityArchetype::CounterBattery => {
                self.m23.counter_battery.remove(&squad_id);
            }
            AbilityArchetype::Camouflage => {
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.vehicle_camo = false;
                    sq.stealthed = false;
                }
            }
            _ => {}
        }
        if spec.stem == crate::m26::FOCUSED_SIGHT_STEM {
            self.stop_focused_sight(squad_id);
        }
        self.end_kit_buff(squad_id, &spec.stem);
        if let Some(s) = self.m23.squads.get_mut(&squad_id) {
            s.active_toggles.remove(&spec.stem);
            if spec.archetype == AbilityArchetype::VehicleSelfRepair {
                s.self_repair_secs = 0.0;
            }
        }
    }

    /// Run a kit ability's effect now (range and gates already checked).
    pub(crate) fn execute_kit_ability(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
        target_squad: Option<SquadId>,
        end: Option<(f32, f32)>,
    ) -> bool {
        use AbilityArchetype as A;
        // BUG-244 (M66): an AT snare is aimed first and fires after its retail wind-up.
        if spec.archetype == A::AtGrenade && !self.m66.releasing_snare {
            return self.queue_kit_snare(squad_id, spec, aim, target_squad);
        }
        // BUG-478 (M84): the Universal Carrier's Crew Repair runs its own retail rule; it
        // needs a damaged hull and is not paid without one.
        if crate::m84::is_crew_repair_stem(&spec.stem) && !self.m84_crew_repair_allowed(squad_id) {
            return false;
        }
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (sx, sz, owner, team, is_vehicle) =
            (sq.x, sq.z, sq.owner, sq.team, sq.role.is_vehicle());
        let is_toggle = spec.target_mode == AbilityTargetMode::Toggle;
        if let Some(taken) = self.m72_order(squad_id, spec, aim, target_squad) {
            return taken;
        }
        if !self.pay_kit_ability(squad_id, spec) {
            return false;
        }
        let kit_recharge = spec.recharge_secs;
        let label = if spec.display_name.is_empty() {
            spec.stem.to_uppercase()
        } else {
            spec.display_name.to_uppercase()
        };
        let mark_toggle = |w: &mut SimWorld| {
            if is_toggle {
                w.m23
                    .squads
                    .entry(squad_id)
                    .or_default()
                    .active_toggles
                    .insert(spec.stem.clone());
            }
        };
        let timed = if is_toggle {
            None
        } else {
            Some(Self::kit_buff_secs(spec))
        };
        // Milestone 72 (BUG-351): the ability's own retail effect.
        if let Some(shot) = crate::m72_abilities::accessory_shot(&spec.stem) {
            self.m72_accessory_shot(squad_id, shot, aim, target_squad);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        if self.m72_run_ability(squad_id, spec, aim, target_squad) {
            mark_toggle(self);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        // SU-85 Focused Sight (`cone_los_toggle_ability_mp`): sight +30 m in a narrow cone,
        // speed x0.5 (Milestone 26).
        if spec.stem == crate::m26::FOCUSED_SIGHT_STEM {
            let profile = KitBuffProfile {
                speed: crate::m26::FOCUSED_SIGHT_SPEED_MULT,
                vision_add: crate::m26::FOCUSED_SIGHT_RANGE_ADD_M,
                ..KitBuffProfile::NEUTRAL
            };
            self.start_kit_buff(squad_id, &spec.stem, profile, timed);
            self.start_focused_sight(squad_id);
            mark_toggle(self);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        // KV-8: flamethrower <-> 45 mm gun (`kv-8_flame_45mm_toggle_mp`).
        if spec.stem == crate::m26::KV8_TOGGLE_STEM {
            self.toggle_kv8_weapon(squad_id);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        // Retail sight / aim buffs: Tracking, Take Aim!, Vickers Take Aim.
        if let Some(profile) = crate::m26::retail_aim_buff(&spec.stem) {
            self.start_kit_buff(squad_id, &spec.stem, profile, timed);
            mark_toggle(self);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        match spec.archetype {
            A::HoldFire => {
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.toggle_hold_fire();
                }
                mark_toggle(self);
            }
            A::Prioritize => {
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.prioritize_vehicles = !sq.prioritize_vehicles;
                }
                mark_toggle(self);
            }
            A::StanceToggle | A::FireMode => {
                let profile = stance_profile(&spec.stem, &spec.display_name, is_vehicle);
                self.start_kit_buff(squad_id, &spec.stem, profile, timed);
                mark_toggle(self);
            }
            A::SpeedBurst => {
                let profile = KitBuffProfile {
                    speed: KIT_SPEED_BURST_MULT,
                    ..KitBuffProfile::NEUTRAL
                };
                self.start_kit_buff(squad_id, &spec.stem, profile, timed);
                mark_toggle(self);
                // Sprinting shakes off soft suppression.
                if let Some(sq) = self.squads.get_mut(&squad_id)
                    && sq.suppression_status != SuppressionStatus::Pinned
                {
                    sq.suppression = 0.0;
                    sq.suppression_status = SuppressionStatus::Normal;
                }
            }
            A::VehicleSelfRepair if !is_vehicle => {
                // Engineers' critical repair: the friendly vehicle at the point is mended.
                let t = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.team == team && t.role.is_vehicle())
                    .map(|t| t.id)
                    .or_else(|| {
                        self.squads
                            .values()
                            .filter(|v| v.team == team && v.role.is_vehicle() && v.models > 0)
                            .filter(|v| dist_sq(v.x, v.z, aim.0, aim.1) <= 64.0)
                            .min_by(|a, b| {
                                dist_sq(a.x, a.z, aim.0, aim.1)
                                    .total_cmp(&dist_sq(b.x, b.z, aim.0, aim.1))
                            })
                            .map(|v| v.id)
                    });
                if let Some(v) = t.and_then(|t| self.squads.get_mut(&t)) {
                    v.engine_damaged = false;
                    v.engine_damaged_ticks = 0;
                    v.engine_destroyed = false;
                    v.main_gun_destroyed = false;
                    v.optics_damaged = false;
                }
            }
            A::VehicleSelfRepair if crate::m84::is_crew_repair_stem(&spec.stem) => {
                self.m84_start_crew_repair(squad_id, &spec.stem);
            }
            A::VehicleSelfRepair => {
                let secs = if spec.duration_secs > 0.0 {
                    spec.duration_secs
                } else {
                    KIT_SELF_REPAIR_SECS
                };
                let hp = self.squads.get(&squad_id).map_or(0.0, |s| s.total_hp());
                let state = self.m23.squads.entry(squad_id).or_default();
                state.self_repair_secs = secs;
                state.last_total_hp = hp;
                mark_toggle(self);
                let profile = KitBuffProfile {
                    immobile: true,
                    ..KitBuffProfile::NEUTRAL
                };
                self.start_kit_buff(squad_id, &spec.stem, profile, Some(secs));
                if (spec.stem.contains("critical")
                    || spec.display_name.to_ascii_lowercase().contains("critical"))
                    && let Some(sq) = self.squads.get_mut(&squad_id)
                {
                    sq.engine_damaged = false;
                    sq.engine_damaged_ticks = 0;
                    sq.engine_destroyed = false;
                    sq.main_gun_destroyed = false;
                    sq.optics_damaged = false;
                }
            }
            A::OfficerAura => {
                let key = spec.stem.to_ascii_lowercase();
                if key == crate::m50::OFFICER_RETREAT_POINT_STEM {
                    // The USF Major's Establish Retreat Point is a toggle that sets a retreat
                    // point where he stands, not a forced retreat (Milestone 50).
                    if self.m50_establish_retreat_point(squad_id) {
                        mark_toggle(self);
                    }
                } else if key.contains("retreat")
                    || spec.target_mode == AbilityTargetMode::EnemyUnit
                {
                    if let Some(t) = target_squad.filter(|t| self.squads.contains_key(t)) {
                        // A forced retreat sends AT guns home too (`withdraw_only` squads).
                        self.force_retreat(t);
                    }
                } else {
                    let secs = if spec.duration_secs > 0.0 {
                        spec.duration_secs
                    } else {
                        KIT_AURA_SECS
                    };
                    let friends: Vec<SquadId> = self
                        .squads
                        .values()
                        .filter(|s| {
                            s.team == team
                                && s.models > 0
                                && dist_sq(s.x, s.z, sx, sz)
                                    <= KIT_AURA_RADIUS_M * KIT_AURA_RADIUS_M
                        })
                        .map(|s| s.id)
                        .collect();
                    let profile = KitBuffProfile {
                        accuracy: 1.2,
                        cooldown: 0.85,
                        received_suppression: 0.6,
                        ..KitBuffProfile::NEUTRAL
                    };
                    for f in friends {
                        self.start_kit_buff(f, &spec.stem, profile, Some(secs));
                    }
                }
            }
            A::SpecialRoundsAntiTank => {
                let vehicle_target = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.role.is_vehicle() && t.team != team)
                    .map(|t| t.id);
                if let Some(t) = vehicle_target {
                    // Button Vehicle / Firing Positions: the crew buttons up, the vehicle
                    // slows and its gunner sees half as well.
                    let profile = KitBuffProfile {
                        speed: 0.5,
                        accuracy: 0.5,
                        vision_add: -10.0,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(t, &format!("debuff:{}", spec.stem), profile, timed);
                } else {
                    let profile = KitBuffProfile {
                        penetration: 1.5,
                        damage: 1.2,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(squad_id, &spec.stem, profile, timed.or(Some(30.0)));
                    mark_toggle(self);
                }
            }
            A::SpecialRoundsAntiInfantry => {
                if spec.target_mode == AbilityTargetMode::GroundPoint {
                    let dmg = if spec.damage > 0.0 { spec.damage } else { 60.0 };
                    let rad = if spec.aoe_radius > 0.0 {
                        spec.aoe_radius
                    } else {
                        4.0
                    };
                    self.launch_kit_shell(squad_id, aim, dmg, rad, 0.6, false);
                } else {
                    let profile = KitBuffProfile {
                        accuracy: 1.2,
                        damage: 1.25,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(squad_id, &spec.stem, profile, timed.or(Some(30.0)));
                    mark_toggle(self);
                }
            }
            A::SpottingMarkTarget => {
                let mark = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.team != team)
                    .map(|t| (t.id, t.x, t.z));
                if let Some((t, tx, tz)) = mark {
                    let profile = KitBuffProfile {
                        received_accuracy: KIT_MARK_RECEIVED_ACC_MULT,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(
                        t,
                        &format!("mark:{}", spec.stem),
                        profile,
                        Some(KIT_MARK_TARGET_SECS),
                    );
                    self.m23.marked.insert(t, KIT_MARK_TARGET_SECS);
                    self.recon_reveals.push(ReconReveal {
                        team,
                        x: tx,
                        z: tz,
                        radius: 12.0,
                        remaining_secs: KIT_MARK_TARGET_SECS,
                    });
                } else if spec.target_mode == AbilityTargetMode::GroundPoint {
                    self.recon_reveals.push(ReconReveal {
                        team,
                        x: aim.0,
                        z: aim.1,
                        radius: 20.0,
                        remaining_secs: KIT_MARK_TARGET_SECS,
                    });
                } else {
                    let profile = KitBuffProfile {
                        vision_add: KIT_SPOTTING_SIGHT_M,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(squad_id, &spec.stem, profile, timed.or(Some(20.0)));
                    mark_toggle(self);
                }
            }
            A::Heal => {
                let center = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .map(|t| (t.x, t.z))
                    .unwrap_or((sx, sz));
                let ids: Vec<SquadId> = self
                    .squads
                    .values()
                    .filter(|s| {
                        s.team == team
                            && s.models > 0
                            && !s.role.is_vehicle()
                            && dist_sq(s.x, s.z, center.0, center.1)
                                <= KIT_HEAL_RADIUS_M * KIT_HEAL_RADIUS_M
                    })
                    .map(|s| s.id)
                    .collect();
                for id in ids {
                    if let Some(s) = self.squads.get_mut(&id) {
                        let full = s.hp_per_model;
                        s.model_hps.fill(full);
                        s.current_model_hp = full;
                    }
                }
            }
            A::Camouflage => {
                // The Raketenwerfer has a net of its own ([`crate::okw_scouting`]).
                if let Some(sq) = self
                    .squads
                    .get_mut(&squad_id)
                    .filter(|s| !crate::m75::is_raketenwerfer(s))
                {
                    if sq.role.is_vehicle() {
                        sq.vehicle_camo = true;
                    } else if !sq.squad_upgrades.contains(&SquadUpgrade::AmbushCamo) {
                        sq.squad_upgrades.push(SquadUpgrade::AmbushCamo);
                    }
                    if sq.cur_speed < 0.25 {
                        sq.stealthed = true;
                    }
                }
                mark_toggle(self);
            }
            // BUG-242 (M66): a ground-targeted vehicle smoke (the Cromwell's
            // `cromwell_smoke_shell_shot_mp`) is a smoke shell from the main gun.
            A::VehicleSmoke if spec.target_mode == AbilityTargetMode::GroundPoint => {
                self.fire_tank_smoke_shell(squad_id, aim, spec.range_max);
            }
            A::VehicleSmoke => {
                self.push_kit_smoke(sx, sz, SMOKE_ZONE_RADIUS, SMOKE_ZONE_SECS);
            }
            A::SmokeGrenade => {
                // M75 (BUG-410): wound up and thrown, not an instant cloud.
                let windup = (spec.windup_secs > 0.0).then_some(spec.windup_secs);
                self.m75_throw_smoke(squad_id, aim, SMOKE_ZONE_RADIUS, SMOKE_ZONE_SECS, windup);
            }
            A::GrenadeFrag
            | A::GrenadeBundle
            | A::GrenadeIncendiary
            | A::RifleGrenade
            | A::Satchel => {
                let (payload, default_windup, fuse) = kit_grenade_payload(spec);
                let windup = if spec.windup_secs > 0.0 {
                    spec.windup_secs
                } else {
                    default_windup
                };
                // Milestone 58 (BUG-154): a retail "grenade assault" is one grenade a man.
                match crate::m58::volley_grenade_damage(&spec.stem) {
                    Some(dmg) => self.m58.pending_volleys.insert(squad_id, dmg),
                    None => self.m58.pending_volleys.remove(&squad_id),
                };
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.grenade_cd_secs = sq.grenade_cd_secs.max(kit_recharge);
                    sq.waypoints.clear();
                    sq.target_pos = None;
                    sq.cur_speed = 0.0;
                    crate::m26::face_or_turn(sq, (aim.0 - sx).atan2(aim.1 - sz));
                    sq.pending_throw = Some(PendingThrow {
                        target_x: aim.0,
                        target_z: aim.1,
                        windup_remaining: windup,
                        payload,
                        fuse_secs: fuse,
                    });
                }
            }
            A::AtGrenade => {
                let target = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.role.is_vehicle() && t.team != team)
                    .map(|t| t.id);
                if let Some(t) = target {
                    let dmg = if spec.damage > 0.0 {
                        spec.damage
                    } else {
                        AT_GRENADE_DAMAGE
                    };
                    let source =
                        DamageSource::labeled(owner, label.clone(), SquadRole::LineInfantry, false);
                    // Milestone 48: the snare weapon's retail penetration against the facing
                    // armor, and the retail engine critical only on a hull below 75% health.
                    let (sx, sz) = self.squads.get(&squad_id).map_or(aim, |s| (s.x, s.z));
                    let throw = self
                        .squads
                        .get(&t)
                        .map_or(0.0, |v| dist_sq(sx, sz, v.x, v.z).sqrt());
                    let pen =
                        crate::stats::retail_at_snare(&spec.stem).map(|r| r.penetration_at(throw));
                    let armor = self.squads.get(&t).map_or(0.0, |v| {
                        if !v.role.is_vehicle() {
                            0.0
                        } else if crate::is_rear_armor_hit(sx, sz, v.x, v.z, v.facing_yaw) {
                            v.armor_rear
                        } else {
                            v.armor_front
                        }
                    });
                    let ratio = pen.map_or(1.0, |p| crate::penetration_ratio(p, armor));
                    // Milestone 58 (BUG-154): in a retail "grenade assault" every man of the
                    // squad throws his own grenade; each rolls its own penetration.
                    let throws = crate::m58::at_grenade_throws(
                        &spec.stem,
                        self.squads.get(&squad_id).map_or(1, |s| s.models),
                    );
                    // BUG-448 (M79): a deflected snare still lands its weapon's retail
                    // `deflection_damage_multiplier` share; it never misses.
                    let glance = dmg
                        * crate::stats::retail_at_snare(&spec.stem)
                            .map_or(0.0, |r| crate::m79::snare_deflection_damage_mult(r.weapon));
                    for _ in 0..throws {
                        if !crate::shot_penetrates(self.next_rand_f32(), ratio) {
                            if let Some((tx, tz)) = self.squads.get(&t).map(|v| (v.x, v.z)) {
                                self.push_ticker(tx, tz, "DEFLECTED", TickerKind::Bounce);
                            }
                            if glance > 0.0 && self.hurt_and_record(t, glance, &source) {
                                self.cleanup_dead_squads(vec![t]);
                                break;
                            }
                            continue;
                        }
                        let before = self.squads.get(&t).map_or(1.0, |v| v.hp_ratio());
                        let dead = self.hurt_and_record(t, dmg, &source);
                        if let Some(v) = self.squads.get_mut(&t)
                            && (before < 0.75 || v.hp_ratio() < 0.75)
                        {
                            v.engine_damaged = true;
                            v.engine_damaged_ticks = v.engine_damaged_ticks.max(ENGINE_SNARE_TICKS);
                        }
                        if dead {
                            self.cleanup_dead_squads(vec![t]);
                            break;
                        }
                    }
                }
            }
            A::FieldDemolition if crate::m70_crush::is_wire_cutter(spec) => {
                // Milestone 70 (BUG-287): cutters take their retail 4.5 s, on wire only.
                if !self.cut_wire_at(squad_id, aim, spec.range_max.max(2.0) + 1.0) {
                    return false;
                }
            }
            A::FieldDemolition => {
                // Wire cutters and cover demolition: field works around the point go.
                let reach = spec.range_max.max(3.0) + 2.0;
                for d in &mut self.field_defenses {
                    if !d.destroyed
                        && dist_sq(d.x, d.z, aim.0, aim.1) <= reach * reach
                        && matches!(
                            d.kind,
                            FieldDefenseKind::Sandbags
                                | FieldDefenseKind::BarbedWire
                                | FieldDefenseKind::TankTrap
                        )
                    {
                        d.hp = 0.0;
                        d.destroyed = true;
                    }
                }
            }
            A::DemolitionCharge => {
                let id = self.next_fx_id;
                self.next_fx_id += 1;
                let dmg = spec.damage.max(DEMO_CHARGE_DAMAGE);
                let radius = if spec.aoe_radius > 0.0 {
                    spec.aoe_radius.max(5.0)
                } else {
                    DEMO_CHARGE_RADIUS_M
                };
                let fuse = if spec.duration_secs > 0.0 {
                    spec.duration_secs.min(30.0)
                } else {
                    DEMO_CHARGE_FUSE_SECS
                };
                // The planter spends the retail delay setting it (`build_progress`), then a
                // timed charge counts down its fuse and a player-triggered one is armed.
                let player_triggered = demo_charge_is_player_triggered(&spec.stem);
                // The planter stops where it stands to set the charge.
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.target_pos = None;
                    sq.waypoints.clear();
                }
                self.demo_charges.push(DemoCharge {
                    id,
                    owner,
                    team,
                    x: aim.0,
                    z: aim.1,
                    fuse_secs: fuse,
                    damage: dmg,
                    radius,
                    planted_by: squad_id,
                    player_triggered,
                    arm_secs: demo_charge_plant_secs(&spec.stem),
                    detonating: false,
                });
                self.m23
                    .demo_plant_secs
                    .insert(id, demo_charge_plant_secs(&spec.stem));
                self.m39_note_demo_charge(id, &spec.stem);
            }
            A::Ram => {
                let Some(t) = target_squad
                    .and_then(|t| self.squads.get(&t))
                    .filter(|t| t.role.is_vehicle() && t.team != team)
                    .map(|t| t.id)
                else {
                    return true;
                };
                let profile = KitBuffProfile {
                    speed: KIT_RAM_SPEED_MULT,
                    ..KitBuffProfile::NEUTRAL
                };
                self.start_kit_buff(squad_id, &spec.stem, profile, Some(KIT_RAM_TIMEOUT_SECS));
                self.m23.rams.insert(
                    squad_id,
                    KitRam {
                        target: t,
                        secs_left: KIT_RAM_TIMEOUT_SECS,
                        stem: spec.stem.clone(),
                    },
                );
            }
            A::CounterBattery => {
                self.m23.counter_battery.insert(squad_id, spec.stem.clone());
                mark_toggle(self);
                if !is_toggle && spec.duration_secs > 0.0 {
                    let profile = KitBuffProfile::NEUTRAL;
                    self.start_kit_buff(squad_id, &spec.stem, profile, Some(spec.duration_secs));
                }
            }
            A::Repair => {
                // Field repair: the target vehicle (or the squad's own) mends fully over time
                // through the existing repair order when one exists; here, a quick patch.
                let t = target_squad.unwrap_or(squad_id);
                if let Some(v) = self.squads.get_mut(&t).filter(|v| v.role.is_vehicle()) {
                    let full = v.hp_per_model;
                    for hp in &mut v.model_hps {
                        *hp = (*hp + full * 0.25).min(full);
                    }
                    v.current_model_hp = v.model_hps.last().copied().unwrap_or(0.0);
                }
            }
            A::MineLaying => {
                // BUG-249 (M67): the 251's Riegel 43 and the M20's M6 lay their retail heavy AT
                // mine, which blows the treads off the vehicle that sets it off.
                let heavy = crate::m25_constructions::ability_mine_ebp(&spec.stem)
                    .and_then(|ebp| self.lay_ability_retail_mine(owner, ebp, aim));
                if heavy.is_none() {
                    let kind = if spec.stem.contains("teller") || spec.stem.contains("at_mine") {
                        FieldDefenseKind::TellerMine
                    } else {
                        FieldDefenseKind::LandMine
                    };
                    self.kit_place_defense(owner, team, kind, aim);
                }
            }
            A::Tripwire => {
                self.kit_place_defense(owner, team, FieldDefenseKind::BarbedWire, aim);
            }
            A::FlameAttack => {
                let source = DamageSource::labeled(owner, label.clone(), SquadRole::Pioneer, false);
                self.spawn_fire_zone(
                    aim.0,
                    aim.1,
                    4.0,
                    team,
                    (INCENDIARY_BARRAGE_FIRE_SECS * SIM_TICK_HZ as f32) as u32,
                    INCENDIARY_BARRAGE_FIRE_DPS,
                    &source,
                );
            }
            A::Offmap if crate::m55::directional_air_strike(&spec.stem).is_some() => {
                // Milestone 55 (BUG-096): a retail directional air strike (the Guards'
                // IL-2 strafe, the Luftwaffe officer's Stuka run) flies its corridor along the
                // drag, or from the squad across the target on a plain click.
                if let Some(strike) = crate::m55::directional_air_strike(&spec.stem).copied() {
                    let heading = match end {
                        Some(e) if dist_sq(aim.0, aim.1, e.0, e.1) >= 1.0 => {
                            (e.0 - aim.0).atan2(e.1 - aim.1)
                        }
                        _ if dist_sq(sx, sz, aim.0, aim.1) >= 1.0 => (aim.0 - sx).atan2(aim.1 - sz),
                        _ => 0.0,
                    };
                    let name = if spec.display_name.is_empty() {
                        spec.stem.clone()
                    } else {
                        spec.display_name.clone()
                    };
                    self.launch_directional_strike(owner, &strike, &name, aim, heading);
                }
            }
            A::Airburst | A::Propaganda | A::Offmap => {
                // Ground strikes without a barrage weapon: one shell on the point.
                let dmg = if spec.damage > 0.0 { spec.damage } else { 60.0 };
                let rad = if spec.aoe_radius > 0.0 {
                    spec.aoe_radius
                } else {
                    6.0
                };
                self.launch_kit_shell(squad_id, aim, dmg, rad, 2.0, true);
            }
            A::EquipWeapon | A::HqDeploy => {
                if spec.recharge_secs <= 0.0 {
                    self.m23
                        .squads
                        .entry(squad_id)
                        .or_default()
                        .used_once
                        .insert(spec.stem.clone());
                }
                if spec.archetype == A::EquipWeapon {
                    let profile = KitBuffProfile {
                        damage: 1.15,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(squad_id, &spec.stem, profile, None);
                }
                mark_toggle(self);
            }
            _ => {
                // Barrages are queued elsewhere; anything else is a plain timed buff.
                if !spec.archetype.is_barrage() {
                    let profile = KitBuffProfile {
                        accuracy: 1.1,
                        ..KitBuffProfile::NEUTRAL
                    };
                    self.start_kit_buff(squad_id, &spec.stem, profile, timed);
                    mark_toggle(self);
                }
            }
        }
        self.push_ticker(sx, sz, label, TickerKind::Xp);
        true
    }

    fn push_kit_smoke(&mut self, x: f32, z: f32, radius: f32, secs: f32) {
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.smoke_clouds.push(SmokeCloud {
            id,
            x,
            z,
            radius,
            remaining_secs: secs,
        });
    }

    pub(crate) fn kit_place_defense(
        &mut self,
        owner: PlayerId,
        team: TeamId,
        kind: FieldDefenseKind,
        at: (f32, f32),
    ) {
        let id = self.next_defense_id;
        self.next_defense_id += 1;
        let faction = self
            .players
            .get(owner as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        let max_hp = kind.max_hp();
        self.field_defenses.push(FieldDefense {
            id,
            owner,
            team,
            faction,
            kind,
            x: at.0,
            z: at.1,
            yaw: 0.0,
            hp: max_hp,
            max_hp,
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::default(),
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
    }

    /// One shell from `squad_id` onto `aim` (fixed flight), with an HE blast.
    fn launch_kit_shell(
        &mut self,
        squad_id: SquadId,
        aim: (f32, f32),
        damage: f32,
        radius: f32,
        flight: f32,
        mortar: bool,
    ) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let (sx, sz, team, owner, name, role) = (
            sq.x,
            sq.z,
            sq.team,
            sq.owner,
            sq.display_name.clone(),
            sq.role,
        );
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.grenades.push(ActiveGrenade {
            id,
            owner_team: team,
            start_x: sx,
            start_z: sz,
            target_x: aim.0,
            target_z: aim.1,
            fuse_total: flight,
            fuse_remaining: flight,
            payload: GrenadePayload::Shell {
                radius_dm: (radius * 10.0).round().clamp(1.0, 65535.0) as u16,
                damage: damage.round().clamp(0.0, 65535.0) as u16,
            },
            source_player: owner,
            source_name: name,
            source_role: role,
            source_mortar: mortar,
            source_squad: Some(squad_id),
        });
    }

    // -----------------------------------------------------------------------------------
    // Upgrades
    // -----------------------------------------------------------------------------------

    /// Buy a kit upgrade. Returns whether the purchase started.
    pub fn purchase_squad_kit_upgrade(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        stem: &str,
    ) -> bool {
        if crate::m53::is_m5_quad_stem(stem) {
            return self.m53_buy_m5_quad(player_id, squad_id);
        }
        if crate::m56::is_uc_upgrade_stem(stem) {
            return self.m56_buy_uc_upgrade(player_id, squad_id, stem);
        }
        // Milestone 64: the Jaeger packages and Heavy Engineers fit through the commander
        // path, which arms individual soldiers with the retail G43s / Vickers K.
        if let Some(upgrade) = crate::m64::commander_upgrade_for_kit_stem(stem) {
            let _live_slot_weapons =
                crate::m36::LiveSlotWeaponScope::enter(self.stats.live_slot_weapons.clone());
            return self.m64_buy_kit_as_commander(player_id, squad_id, upgrade);
        }
        let _live_slot_weapons =
            crate::m36::LiveSlotWeaponScope::enter(self.stats.live_slot_weapons.clone());
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating {
            return false;
        }
        if sq.pending_upgrade.is_some() || sq.pending_commander_upgrade.is_some() {
            return false;
        }
        let Some(kit) = self.squad_kit(sq) else {
            return false;
        };
        let Some(u) = kit
            .upgrade(stem)
            .map(|u| self.effective_upgrade(player_id, u))
        else {
            return false;
        };
        let state = self.m23.squads.get(&squad_id);
        if state.is_some_and(|s| {
            s.installed_kit_upgrades.contains(stem) || s.pending_kit_upgrade.is_some()
        }) {
            return false;
        }
        if Self::kit_upgrade_hidden(sq, kit, &u) {
            return false;
        }
        if let Some(lock) = self.upgrade_lock(sq, kit, &u) {
            if lock == UpgradeLockReason::Resources {
                self.note_resource_denied(player_id, u.cost_mp, u.cost_mun, u.cost_fuel, 0);
            }
            return false;
        }
        let r = &mut self.players[player_id as usize].resources;
        r.manpower -= u.cost_mp;
        r.munitions -= u.cost_mun;
        r.fuel -= u.cost_fuel;
        // Weapon slots are held from the purchase on: the ones its items take
        // (Milestone 63, BUG-215), not the free ones it asked for.
        if u.slots_taken > 0
            && let Some(sq) = self.squads.get_mut(&squad_id)
        {
            sq.weapon_slots_used = sq.weapon_slots_used.saturating_add(u.slots_taken);
        }
        let state = self.m23.squads.entry(squad_id).or_default();
        if u.time_secs <= 0.0 {
            self.install_kit_upgrade(squad_id, &u);
        } else {
            state.pending_kit_upgrade = Some((u.stem.clone(), u.time_secs, u.time_secs));
        }
        true
    }

    pub(crate) fn install_kit_upgrade(&mut self, squad_id: SquadId, u: &RetailSquadUpgradeSpec) {
        use UpgradeArchetype as U;
        self.m23
            .squads
            .entry(squad_id)
            .or_default()
            .installed_kit_upgrades
            .insert(u.stem.clone());
        let faction = self
            .squads
            .get(&squad_id)
            .and_then(|s| self.players.get(s.owner as usize))
            .map_or(Faction::Soviet, |p| p.faction);
        // Milestone 72 (BUG-344): every army's flamethrower is its own retail weapon
        // (`flamethrower_roks3_mp`, `pioneer_flamethrower_mp`, `assault_engineer_flamethrower`:
        // 16 damage, 20 m). Until M72 all but the British carried an invented ROKS.
        let live_flame = (u.archetype == U::Flamethrower)
            .then(|| self.stats.slot_weapon(&u.weapon_stem))
            .flatten();
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        // Milestone 36: the squad remembers the retail upgrade stem, which wakes the
        // secondary weapons (pintle MGs) and animator states that upgrade fits.
        if !sq.installed_upgrades.contains(&u.stem) {
            sq.installed_upgrades.push(u.stem.clone());
        }
        // More of the gun it already carries (the Fallschirmjäger's FG 42s) joins what is there.
        let taken: Vec<String> = u
            .effects
            .weapons_removed
            .iter()
            .filter(|w| **w != u.weapon_stem)
            .cloned()
            .collect();
        crate::m72::take_back_weapons(sq, &taken);
        let live_secondary = sq
            .secondary_weapons
            .iter()
            .any(|sw| sw.required_upgrade.as_deref() == Some(u.stem.as_str()));
        // Milestone 63 (BUG-215): as many soldiers carry it as the upgrade hands out weapons
        // (three DP-28 for the Airborne Guards, three Thompsons for the Assault Guards).
        let carriers = u32::from(if u.weapons_granted > 0 {
            u.weapons_granted
        } else {
            u.slot_item_size.max(1)
        });
        let weapons_before = sq.slot_weapons.len();
        // A foot squad's "pintle" kit is a hand-held gun (the Raid Section's Vickers K).
        let archetype = if u.archetype == U::Pintle && !sq.role.is_vehicle() {
            U::Lmg
        } else {
            u.archetype
        };
        match archetype {
            // Milestone 72 (BUG-342): the upgrade swaps every soldier's own gun (`effects.guns`).
            _ if !u.effects.guns.is_empty() => {}
            U::Lmg | U::AssaultWeapon | U::AtWeapon => {
                let stem = if stats::retail_slot_weapon(&u.weapon_stem).is_some() {
                    u.weapon_stem.clone()
                } else {
                    fallback_slot_weapon(u.archetype, faction).to_string()
                };
                push_slot_weapon(sq, &stem, carriers, None, None);
            }
            U::Flamethrower => {
                sq.has_flamethrower = true;
                let mut weapon = crate::m56::sapper_flamethrower(&sq.weapon, live_flame);
                if !u.weapon_stem.is_empty() {
                    weapon.weapon_stem = u.weapon_stem.clone();
                }
                let mag = weapon.mag_size.max(1);
                sq.slot_weapons.push(SlotWeapon {
                    upgrade: None,
                    commander_upgrade: None,
                    weapon,
                    carriers: 1,
                    cooldown_secs: 0.0,
                    mag_remaining: mag,
                    fixed: false,
                    item_slots: 0,
                });
            }
            U::Minesweeper => sq.has_minesweeper = true,
            U::Medkit => {}
            U::Camouflage => {
                if sq.role.is_vehicle() {
                    sq.vehicle_camo = true;
                } else if !sq.squad_upgrades.contains(&SquadUpgrade::AmbushCamo) {
                    sq.squad_upgrades.push(SquadUpgrade::AmbushCamo);
                }
            }
            // Spotting Scopes: sight while halted, in the upgrade's effects (Milestone 72).
            U::Optics => {}
            // On infantry the classifier's "commander" kits are weapons (the Rear Echelon M17
            // rifle-grenade launcher): fit the weapon, not a tank commander.
            U::VehicleCommander if !sq.role.is_vehicle() => {
                if stats::retail_slot_weapon(&u.weapon_stem).is_some() {
                    push_slot_weapon(sq, &u.weapon_stem, carriers, None, None);
                }
            }
            // Accuracy and sight come from the upgrade's own modifiers (Milestone 72).
            U::VehicleCommander => {}
            U::Pintle => {
                let stem = if stats::retail_slot_weapon(&u.weapon_stem).is_some() {
                    u.weapon_stem.clone()
                } else {
                    fallback_slot_weapon(U::Lmg, faction).to_string()
                };
                // The retail pintle gun is a secondary on its own mount; only units the
                // archive gives none keep the generic slot-weapon stand-in.
                if !live_secondary {
                    push_slot_weapon(sq, &stem, 1, None, None);
                }
            }
            U::VehicleArmor => {}
            // The seventh Conscript and his effects follow in the upgrade's effects.
            U::SquadSize => sq.has_seven_man = true,
            U::Other => {
                // Milestone 63 (BUG-216): a package outside the weapon archetypes still hands
                // out what its `slot_item_add` actions name (the Fallschirmjäger's two more
                // FG42s, the Grenadier squad leader's MP44).
                if u.weapons_granted > 0
                    && stats::RETAIL_SLOT_WEAPON_STEMS.contains(&u.weapon_stem.as_str())
                {
                    push_slot_weapon(sq, &u.weapon_stem, carriers, None, None);
                }
            }
        }
        // Milestone 63 (BUG-215): the slots the upgrade holds stay counted on a recount, on
        // the weapon it handed out (freed with it when its carriers fall) or on the squad.
        // A flamethrower's one slot is already counted with the carried flamethrower
        // ([`Squad::droppable_weapons`]).
        if u.slots_taken > 0 && !sq.role.is_vehicle() && archetype != U::Flamethrower {
            let handed_out = sq.slot_weapons.len() > weapons_before;
            match sq.slot_weapons.last_mut().filter(|_| handed_out) {
                Some(sw) => sw.item_slots = u.slots_taken,
                None => sq.kit_item_slots = sq.kit_item_slots.saturating_add(u.slots_taken),
            }
        }
        if crate::m56::is_uc_upgrade_stem(&u.stem) {
            crate::m56::apply_uc_package(sq, &u.stem);
        }
        let (x, z) = (sq.x, sq.z);
        self.m72_fit_effects(squad_id, &u.effects);
        let label = format!("{} FITTED", u.display_name.to_uppercase());
        self.push_ticker(x, z, label, TickerKind::Xp);
    }

    // -----------------------------------------------------------------------------------
    // Per-tick
    // -----------------------------------------------------------------------------------

    /// Milestone 23 tick, before movement: cooldowns, buffs, upgrades, pending abilities,
    /// rams, barrages, impacts and demolition charges.
    pub(crate) fn step_m23(&mut self) {
        let alive: BTreeSet<SquadId> = self.squads.keys().copied().collect();
        self.m23.squads.retain(|id, _| alive.contains(id));
        self.m23
            .pending_abilities
            .retain(|id, _| alive.contains(id));
        self.m23
            .pending_kit_barrage
            .retain(|id, _| alive.contains(id));
        self.m23.counter_battery.retain(|id, _| alive.contains(id));
        self.m23.marked.retain(|id, _| alive.contains(id));
        self.m23.rams.retain(|id, _| alive.contains(id));

        // A pending kit barrage whose squad dropped the order is forgotten.
        let dropped: Vec<SquadId> = self
            .m23
            .pending_kit_barrage
            .keys()
            .copied()
            .filter(|id| {
                self.squads
                    .get(id)
                    .is_none_or(|s| s.pending_barrage.is_none())
            })
            .collect();
        for id in dropped {
            self.m23.pending_kit_barrage.remove(&id);
        }

        // Cooldowns, buffs, upgrades, self-repair.
        let ids: Vec<SquadId> = self.m23.squads.keys().copied().collect();
        let mut expired: Vec<(SquadId, String)> = Vec::new();
        let mut held_prone: Vec<SquadId> = Vec::new();
        let mut finished_upgrades: Vec<(SquadId, String)> = Vec::new();
        for id in ids {
            let (moving, hp, models, retreating) = self
                .squads
                .get(&id)
                .map(|s| {
                    (
                        !s.waypoints.is_empty() || s.target_pos.is_some(),
                        s.total_hp(),
                        s.models,
                        s.retreating,
                    )
                })
                .unwrap_or((false, 0.0, 0, true));
            let Some(state) = self.m23.squads.get_mut(&id) else {
                continue;
            };
            for cd in state.ability_cooldowns.values_mut() {
                *cd = (*cd - SIM_DT).max(0.0);
            }
            state.ability_cooldowns.retain(|_, cd| *cd > 0.0);
            for (stem, buff) in state.active_buffs.iter_mut() {
                if let Some(left) = buff.remaining_secs.as_mut() {
                    *left -= SIM_DT;
                    if *left <= 0.0 {
                        expired.push((id, stem.clone()));
                        continue;
                    }
                }
                // Milestone 47: Firing Positions pins the squad: a move order only turns it
                // (retail `facing_only_enable`); retreating still ends it.
                if buff.profile.immobile
                    && moving
                    && !retreating
                    && (crate::m47::is_firing_positions_key(stem)
                        || crate::m72_abilities::is_pinned_key(stem))
                {
                    held_prone.push(id);
                    continue;
                }
                // Hull Down, self-repair: moving or retreating ends them.
                if buff.profile.immobile && (moving || retreating) {
                    expired.push((id, stem.clone()));
                }
            }
            if let Some((stem, left, _)) = state.pending_kit_upgrade.as_mut() {
                *left -= SIM_DT;
                if *left <= 0.0 {
                    finished_upgrades.push((id, stem.clone()));
                }
            }
            if state.self_repair_secs > 0.0 {
                let hurt = hp + 0.01 < state.last_total_hp;
                if hurt || moving || retreating || models == 0 {
                    state.self_repair_secs = 0.0;
                } else {
                    state.self_repair_secs = (state.self_repair_secs - SIM_DT).max(0.0);
                }
            }
        }
        for id in held_prone {
            if let Some(sq) = self.squads.get_mut(&id) {
                crate::m47::hold_prone_squad(sq);
            }
        }
        for (id, stem) in expired {
            self.end_kit_buff(id, &stem);
            if let Some(s) = self.m23.squads.get_mut(&id) {
                s.active_toggles.remove(&stem);
                if s.self_repair_secs > 0.0 && stem.contains("repair") {
                    s.self_repair_secs = 0.0;
                }
            }
            if self
                .m23
                .counter_battery
                .get(&id)
                .is_some_and(|s| *s == stem)
            {
                self.m23.counter_battery.remove(&id);
            }
        }
        for (id, stem) in finished_upgrades {
            if let Some(spec) = crate::m56::uc_upgrade_spec(&stem) {
                if let Some(s) = self.m23.squads.get_mut(&id) {
                    s.pending_kit_upgrade = None;
                }
                self.install_kit_upgrade(id, &spec);
                // Retail `enable_hold_action switch_on false` runs on completion: any
                // passengers climb out and the Carrier carries no one again (BUG-115).
                self.unload_transport(id, false);
                continue;
            }
            let spec = self
                .squads
                .get(&id)
                .and_then(|s| self.squad_kit(s))
                .and_then(|k| k.upgrade(&stem))
                .cloned();
            if let Some(s) = self.m23.squads.get_mut(&id) {
                s.pending_kit_upgrade = None;
            }
            if let Some(u) = spec {
                self.install_kit_upgrade(id, &u);
                if u.stem == crate::m72::FLAME_HALFTRACK_UPGRADE {
                    self.unload_transport(id, false);
                }
            }
        }
        // Self-repair heals; a squad whose repair stopped ends its hold.
        let repairing: Vec<(SquadId, bool)> = self
            .m23
            .squads
            .iter()
            .map(|(id, s)| (*id, s.self_repair_secs > 0.0))
            .collect();
        for (id, on) in repairing {
            if on {
                if let Some(sq) = self.squads.get_mut(&id) {
                    let full = sq.hp_per_model;
                    let mut left = KIT_SELF_REPAIR_HP_PER_SEC * SIM_DT;
                    for hp in &mut sq.model_hps {
                        let add = (full - *hp).clamp(0.0, left);
                        *hp += add;
                        left -= add;
                    }
                    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
                    let done = sq.model_hps.iter().all(|h| *h >= full - 0.01);
                    let hp = sq.total_hp();
                    if let Some(s) = self.m23.squads.get_mut(&id) {
                        s.last_total_hp = hp;
                        if done {
                            s.self_repair_secs = 0.0;
                        }
                    }
                }
            } else {
                let stale: Vec<String> = self
                    .m23
                    .squads
                    .get(&id)
                    .map(|s| {
                        s.active_buffs
                            .keys()
                            .filter(|k| self.is_self_repair_stem(id, k))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                for k in stale {
                    self.end_kit_buff(id, &k);
                    if let Some(s) = self.m23.squads.get_mut(&id) {
                        s.active_toggles.remove(&k);
                    }
                }
                let hp = self.squads.get(&id).map_or(0.0, |s| s.total_hp());
                if let Some(s) = self.m23.squads.get_mut(&id) {
                    s.last_total_hp = hp;
                }
            }
        }
        for left in self.m23.marked.values_mut() {
            *left -= SIM_DT;
        }
        self.m23.marked.retain(|_, l| *l > 0.0);

        self.step_m72();
        self.step_m72_abilities();
        self.step_pending_kit_abilities();
        self.step_kit_rams();
        self.step_kit_barrages();
        self.step_kit_impacts();
        self.step_demo_charges();
    }

    fn is_self_repair_stem(&self, id: SquadId, stem: &str) -> bool {
        self.squads
            .get(&id)
            .and_then(|s| self.squad_kit(s))
            .and_then(|k| k.ability(stem))
            .is_some_and(|a| a.archetype == AbilityArchetype::VehicleSelfRepair)
    }

    fn step_pending_kit_abilities(&mut self) {
        let pending: Vec<(SquadId, PendingKitAbility)> = self
            .m23
            .pending_abilities
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (id, p) in pending {
            let Some(sq) = self.squads.get(&id) else {
                self.m23.pending_abilities.remove(&id);
                continue;
            };
            if sq.models == 0 || sq.retreating {
                self.m23.pending_abilities.remove(&id);
                continue;
            }
            // Follow a moving unit target.
            let unit = p.target_squad.and_then(|t| self.squads.get(&t));
            let target = unit.map(|t| (t.x, t.z)).unwrap_or(p.target);
            // BUG-456 (M80): retail reach ends at the hull, and a squad on foot cannot walk
            // into a tank's middle: it used to press against the hull until it gave up.
            let hull = unit
                .filter(|t| t.team == sq.team && t.role.is_vehicle() && !sq.role.is_vehicle())
                .map_or(0.0, crate::formation::steer_radius);
            let reach = p.range + 0.5 + hull;
            let in_range = dist_sq(sq.x, sq.z, target.0, target.1) <= reach * reach;
            if in_range {
                self.m23.pending_abilities.remove(&id);
                if let Some(sq) = self.squads.get_mut(&id) {
                    sq.waypoints.clear();
                    sq.target_pos = None;
                    sq.cur_speed = 0.0;
                }
                let spec = self
                    .squads
                    .get(&id)
                    .and_then(|s| self.squad_kit(s))
                    .and_then(|k| k.ability(&p.stem))
                    .zip(self.squads.get(&id))
                    .map(|(a, s)| self.effective_ability(s, a));
                if let Some(spec) = spec
                    && self
                        .squads
                        .get(&id)
                        .is_some_and(|s| self.ability_lock(s, &spec).is_none())
                {
                    self.execute_kit_ability(id, &spec, target, p.target_squad, None);
                }
            } else if sq.waypoints.is_empty() && sq.target_pos.is_none() {
                // The walk ended short (blocked): give up.
                self.m23.pending_abilities.remove(&id);
            }
        }
    }

    fn step_kit_rams(&mut self) {
        let rams: Vec<(SquadId, KitRam)> =
            self.m23.rams.iter().map(|(k, v)| (*k, v.clone())).collect();
        for (id, mut ram) in rams {
            ram.secs_left -= SIM_DT;
            let Some((tx, tz, alive)) = self
                .squads
                .get(&ram.target)
                .map(|t| (t.x, t.z, t.models > 0))
            else {
                self.m23.rams.remove(&id);
                continue;
            };
            let Some((sx, sz, retreating, owner, role)) = self
                .squads
                .get(&id)
                .map(|s| (s.x, s.z, s.retreating, s.owner, s.role))
            else {
                self.m23.rams.remove(&id);
                continue;
            };
            if !alive || ram.secs_left <= 0.0 || retreating {
                self.m23.rams.remove(&id);
                self.end_kit_buff(id, &ram.stem);
                continue;
            }
            if dist_sq(sx, sz, tx, tz) <= KIT_RAM_CONTACT_M * KIT_RAM_CONTACT_M {
                self.m23.rams.remove(&id);
                self.end_kit_buff(id, &ram.stem);
                let source = DamageSource::labeled(owner, "RAM", role, false);
                let dead = self.hurt_and_record(ram.target, KIT_RAM_DAMAGE, &source);
                if let Some(t) = self.squads.get_mut(&ram.target) {
                    t.engine_damaged = true;
                    t.engine_damaged_ticks = t.engine_damaged_ticks.max(ENGINE_SNARE_TICKS);
                    t.main_gun_destroyed = true;
                }
                if let Some(me) = self.squads.get_mut(&id) {
                    me.crew_shocked_ticks = me
                        .crew_shocked_ticks
                        .max((KIT_RAM_SELF_STUN_SECS * SIM_TICK_HZ as f32) as u32);
                    me.waypoints.clear();
                    me.target_pos = None;
                    me.cur_speed = 0.0;
                }
                self.push_ticker(tx, tz, "RAMMED!", TickerKind::Critical);
                if dead {
                    self.cleanup_dead_squads(vec![ram.target]);
                }
                continue;
            }
            if let Some(me) = self.squads.get_mut(&id) {
                me.waypoints = vec![(tx, tz)];
                me.target_pos = Some((tx, tz));
            }
            self.m23.rams.insert(id, ram);
        }
    }

    /// Queue a barrage that just arrived in range: shells leave one at a time.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn queue_kit_barrage(
        &mut self,
        squad_id: SquadId,
        stem: String,
        archetype: AbilityArchetype,
        target: (f32, f32),
        creep_end: Option<(f32, f32)>,
        spec: &BarrageSpec,
    ) {
        self.m85.plans.remove(&squad_id);
        // Milestone 48: an off-map kit call fires its live multi-wave timeline.
        if self.m48_fire_kit_offmap_barrage(squad_id, &stem, target) {
            self.m23.barrages.retain(|b| b.squad_id != squad_id);
            return;
        }
        // Milestone 85 (BUG-501): the gun fires its retail plan, tube by tube.
        let plan = self.m85_plan(squad_id, &stem, archetype, target, creep_end);
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        let scatter_ratio = self
            .squad_kit(sq)
            .and_then(|k| k.abilities.iter().find(|a| a.stem == stem))
            .or_else(|| crate::squad_kits::offline_ability_static(&stem))
            .map(|a| a.scatter_ratio)
            .filter(|r| *r > 0.0)
            .unwrap_or(crate::m26::BARRAGE_DISTANCE_SCATTER_RATIO);
        self.m23.barrages.retain(|b| b.squad_id != squad_id);
        self.m23.barrages.push(ActiveKitBarrage {
            squad_id,
            owner: sq.owner,
            team: sq.team,
            stem,
            archetype,
            target,
            creep_end: match &plan {
                Some(p) => p.lane.map(|l| l.end()),
                None => creep_end,
            },
            shells_total: plan.as_ref().map_or(spec.shells.max(1), |p| p.total()),
            shells_remaining: plan.as_ref().map_or(spec.shells.max(1), |p| p.total()),
            next_shell_secs: plan
                .as_ref()
                .map_or(spec.first_delay_secs.max(0.0), |p| p.next_in()),
            interval_secs: plan
                .as_ref()
                .map_or(spec.interval_secs, |p| p.mean_gap())
                .max(0.25),
            damage: spec.damage,
            radius: spec.radius,
            scatter: plan.as_ref().map_or(spec.scatter, |p| p.spread_m),
            scatter_ratio,
            name: sq.display_name.clone(),
            role: sq.role,
            is_mortar: sq.weapon.is_mortar || sq.role == SquadRole::Mortar,
            fired_ticks: Vec::new(),
        });
        if let Some(plan) = plan {
            self.m85.plans.insert(squad_id, plan);
        }
    }

    fn step_kit_barrages(&mut self) {
        let mut barrages = std::mem::take(&mut self.m23.barrages);
        let mut launched: Vec<(SquadId, TeamId, (f32, f32))> = Vec::new();
        for b in &mut barrages {
            let Some(sq) = self.squads.get(&b.squad_id) else {
                b.shells_remaining = 0;
                continue;
            };
            if sq.models == 0 || sq.retreating {
                b.shells_remaining = 0;
                continue;
            }
            let (sx, sz) = (sq.x, sq.z);
            if let Some((fired, left)) = self.m85_step_plan(b.squad_id) {
                for _ in 0..fired {
                    b.fired_ticks.push(self.tick);
                    self.m23.shell_log.push((b.squad_id, self.tick));
                    launched.push((b.squad_id, b.team, (sx, sz)));
                }
                b.shells_remaining = left;
                if let Some(plan) = self.m85.plans.get(&b.squad_id) {
                    b.next_shell_secs = plan.next_in();
                    b.interval_secs = plan.mean_gap().max(0.25);
                }
                continue;
            }
            if let Some(sq) = self.squads.get_mut(&b.squad_id) {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
                crate::m26::face_or_turn(sq, (b.target.0 - sx).atan2(b.target.1 - sz));
                sq.turret_yaw = sq.facing_yaw;
            }
            b.next_shell_secs -= SIM_DT;
            while b.shells_remaining > 0 && b.next_shell_secs <= 0.0 {
                let index = b.shells_total - b.shells_remaining;
                let aim = match b.creep_end {
                    Some((ex, ez)) => {
                        let t = index as f32 / b.shells_total.saturating_sub(1).max(1) as f32;
                        (
                            b.target.0 + (ex - b.target.0) * t,
                            b.target.1 + (ez - b.target.1) * t,
                        )
                    }
                    None => b.target,
                };
                // Retail distance scatter: the disc grows with shot distance up to the cap.
                let max = if b.scatter > 0.0 { b.scatter } else { 4.0 };
                let shot = dist_sq(sx, sz, aim.0, aim.1).sqrt();
                let scatter = crate::m26::barrage_scatter_at(1.0, shot, b.scatter_ratio, max);
                let r = scatter * self.next_rand_f32().sqrt();
                let a = self.next_rand_f32() * std::f32::consts::TAU;
                let impact = (aim.0 + a.sin() * r, aim.1 + a.cos() * r);
                let d = dist_sq(sx, sz, impact.0, impact.1).sqrt();
                // Milestone 53 (BUG-093): a gun's flat HE shell flies its retail arc.
                let flight = self.m53_kit_shell_flight(b, d).unwrap_or_else(|| {
                    (d / 25.0).clamp(KIT_SHELL_FLIGHT_MIN_SECS, KIT_SHELL_FLIGHT_MAX_SECS)
                });
                self.fire_kit_shell(b, (sx, sz), impact, flight);
                b.fired_ticks.push(self.tick);
                self.m23.shell_log.push((b.squad_id, self.tick));
                b.shells_remaining -= 1;
                b.next_shell_secs += b.interval_secs;
                launched.push((b.squad_id, b.team, (sx, sz)));
            }
        }
        barrages.retain(|b| b.shells_remaining > 0);
        // Barrages queued while this one stepped (counter-battery) are kept.
        barrages.append(&mut self.m23.barrages);
        self.m23.barrages = barrages;
        if self.m23.shell_log.len() > SHELL_LOG_CAP {
            let cut = self.m23.shell_log.len() - SHELL_LOG_CAP;
            self.m23.shell_log.drain(..cut);
        }
        for (shooter, team, pos) in launched {
            self.answer_counter_battery(shooter, team, pos);
        }
    }

    fn fire_kit_shell(
        &mut self,
        b: &ActiveKitBarrage,
        from: (f32, f32),
        impact: (f32, f32),
        flight: f32,
    ) {
        use AbilityArchetype as A;
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let (damage, extra) = match b.archetype {
            A::BarrageSmoke | A::BarrageFlare | A::Propaganda => (0.0, 0.0),
            A::BarrageWhitePhosphorus => (b.damage.max(10.0), 0.0),
            A::BarrageDelayedFuse => (b.damage.max(120.0), DELAYED_FUSE_EXTRA_SECS),
            _ => (b.damage, 0.0),
        };
        if damage > 0.0 {
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: b.team,
                start_x: from.0,
                start_z: from.1,
                target_x: impact.0,
                target_z: impact.1,
                fuse_total: flight + extra,
                fuse_remaining: flight + extra,
                payload: GrenadePayload::Shell {
                    radius_dm: (b.radius.max(1.0) * 10.0).round().min(65535.0) as u16,
                    damage: damage.round().min(65535.0) as u16,
                },
                source_player: b.owner,
                source_name: b.name.clone(),
                source_role: b.role,
                source_mortar: b.is_mortar || b.role == SquadRole::AtGun,
                source_squad: Some(b.squad_id),
            });
            self.m53_tag_shell(id, &b.stem, from, impact, flight);
            let pen = self
                .squads
                .get(&b.squad_id)
                .and_then(|s| self.squad_kit(s))
                .and_then(|k| k.abilities.iter().find(|a| a.stem == b.stem))
                .or_else(|| crate::squad_kits::offline_ability_static(&b.stem))
                .map_or(0.0, |a| a.blast_pen);
            if pen > 0.0 {
                self.m72.shell_pen.insert(id, pen);
            }
        }
        if matches!(
            b.archetype,
            A::BarrageSmoke | A::BarrageFlare | A::BarrageWhitePhosphorus | A::BarrageIncendiary
        ) {
            self.m23.impacts.push(KitImpact {
                x: impact.0,
                z: impact.1,
                secs: flight,
                team: b.team,
                owner: b.owner,
                archetype: b.archetype,
                squad_id: b.squad_id,
            });
        }
    }

    fn step_kit_impacts(&mut self) {
        use AbilityArchetype as A;
        let mut landed = Vec::new();
        for imp in &mut self.m23.impacts {
            imp.secs -= SIM_DT;
            if imp.secs <= 0.0 {
                landed.push(imp.clone());
            }
        }
        self.m23.impacts.retain(|i| i.secs > 0.0);
        for imp in landed {
            let name = self
                .squads
                .get(&imp.squad_id)
                .map(|s| s.display_name.clone())
                .unwrap_or_default();
            let source = DamageSource::labeled(imp.owner, name, SquadRole::Mortar, true);
            // Milestone 85 (BUG-514, BUG-515): the round's own smoke and fire.
            let round = self.m85_round_down(imp.x, imp.z);
            let burn = round.as_ref().and_then(|s| s.burn);
            let smoke_secs = round
                .map(|s| s.smoke_secs)
                .filter(|s| *s > 0.0)
                .unwrap_or(crate::m50::OFFMAP_SMOKE_SECS);
            match imp.archetype {
                A::BarrageSmoke => {
                    let radius = crate::m50::SMOKE_ROUND_RADIUS_M;
                    self.push_kit_smoke(imp.x, imp.z, radius, smoke_secs)
                }
                A::BarrageFlare => {
                    self.recon_reveals.push(ReconReveal {
                        team: imp.team,
                        x: imp.x,
                        z: imp.z,
                        radius: KIT_FLARE_REVEAL_RADIUS_M,
                        remaining_secs: KIT_FLARE_REVEAL_SECS,
                    });
                }
                A::BarrageWhitePhosphorus => {
                    let radius = crate::m50::SMOKE_ROUND_RADIUS_M;
                    self.push_kit_smoke(imp.x, imp.z, radius, smoke_secs);
                    let dps = burn.map_or(crate::m50::OFFMAP_WP_BURN_DPS, |b| b.dps);
                    self.m50_light_phosphorus(imp.x, imp.z, imp.team, dps, &source);
                }
                A::BarrageIncendiary if burn.is_some() => {
                    if let Some(burn) = burn {
                        self.m85_light((imp.x, imp.z), &burn, imp.team, &source);
                    }
                }
                A::BarrageIncendiary => {
                    self.spawn_fire_zone(
                        imp.x,
                        imp.z,
                        INCENDIARY_FIRE_RADIUS,
                        imp.team,
                        (INCENDIARY_BARRAGE_FIRE_SECS * SIM_TICK_HZ as f32) as u32,
                        INCENDIARY_BARRAGE_FIRE_DPS,
                        &source,
                    );
                }
                _ => {}
            }
        }
    }

    /// Armed counter-battery squads fire their main barrage back at an enemy indirect-fire
    /// squad that just launched within their range.
    fn answer_counter_battery(&mut self, shooter: SquadId, shooter_team: TeamId, pos: (f32, f32)) {
        let armed: Vec<SquadId> = self.m23.counter_battery.keys().copied().collect();
        for id in armed {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            if sq.team == shooter_team || sq.models == 0 || sq.retreating {
                continue;
            }
            if self.m23.barrages.iter().any(|b| b.squad_id == id) || sq.pending_barrage.is_some() {
                continue;
            }
            let Some(kit) = self.squad_kit(sq) else {
                continue;
            };
            let Some(main) = primary_barrage(kit).map(|a| self.effective_ability(sq, a)) else {
                continue;
            };
            let range = if main.range_max > 0.0 {
                main.range_max
            } else {
                80.0
            };
            if dist_sq(sq.x, sq.z, pos.0, pos.1) > range * range {
                continue;
            }
            let on_cd = self
                .m23
                .squads
                .get(&id)
                .and_then(|s| s.ability_cooldowns.get(&main.stem))
                .is_some_and(|c| *c > 0.0)
                || sq.barrage_cd_secs > 0.0;
            if on_cd {
                continue;
            }
            let legacy = barrage_spec(
                self.players
                    .get(sq.owner as usize)
                    .map_or(Faction::Soviet, |p| p.faction),
                sq,
            );
            let spec = barrage_spec_from_ability(&main, legacy);
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.barrage_cd_secs = spec.recharge_secs;
                sq.barrage_cooldown_secs = spec.recharge_secs;
                sq.barrage_max_cooldown_secs = spec.recharge_secs;
            }
            self.m23
                .squads
                .entry(id)
                .or_default()
                .ability_cooldowns
                .insert(main.stem.clone(), spec.recharge_secs.max(SIM_DT));
            self.queue_kit_barrage(id, main.stem.clone(), main.archetype, pos, None, &spec);
            let _ = shooter;
            self.push_ticker(pos.0, pos.1, "COUNTER-BATTERY!", TickerKind::Critical);
        }
    }

    /// [`SimCommand::DetonateDemoCharge`]: the owner fires an armed, player-triggered
    /// charge. It goes off on this tick's [`Self::step_demo_charges`] (blast, full AoE
    /// damage, structure damage), so the renderer shows the blast at once. Returns whether
    /// the charge was fired; another player's charge, a timed charge and one still being
    /// planted are refused.
    /// Planting progress of demolition charge `charge_id`, 0 to 1 (1 once planted, and for
    /// a charge that is not there).
    pub fn demo_charge_build_progress(&self, charge_id: u32) -> f32 {
        let Some(c) = self.demo_charges.iter().find(|c| c.id == charge_id) else {
            return 1.0;
        };
        if c.is_planted() {
            return 1.0;
        }
        let total = self
            .m23
            .demo_plant_secs
            .get(&charge_id)
            .copied()
            .unwrap_or(DEMO_CHARGE_PLANT_SECS)
            .max(SIM_DT);
        (1.0 - c.arm_secs / total).clamp(0.0, 1.0)
    }

    pub fn detonate_demo_charge(&mut self, player_id: PlayerId, charge_id: u32) -> bool {
        let Some(c) = self
            .demo_charges
            .iter_mut()
            .find(|c| c.id == charge_id && c.owner == player_id)
        else {
            return false;
        };
        if !c.is_armed() {
            return false;
        }
        c.detonating = true;
        c.fuse_secs = SIM_DT;
        true
    }

    fn step_demo_charges(&mut self) {
        // Planting: the planter stays by the charge, standing, or the planting is lost.
        let mut interrupted = Vec::new();
        for i in 0..self.demo_charges.len() {
            let c = &self.demo_charges[i];
            if c.is_planted() {
                continue;
            }
            let ok = self.squads.get(&c.planted_by).is_some_and(|s| {
                s.models > 0
                    && !s.retreating
                    && s.target_pos.is_none()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
                    && dist_sq(s.x, s.z, c.x, c.z)
                        <= DEMO_CHARGE_PLANT_REACH_M * DEMO_CHARGE_PLANT_REACH_M
            });
            if !ok {
                interrupted.push((c.id, c.x, c.z));
                continue;
            }
            let c = &mut self.demo_charges[i];
            c.arm_secs = (c.arm_secs - SIM_DT).max(0.0);
            if c.arm_secs <= 0.0 {
                let id = c.id;
                self.m23.demo_plant_secs.remove(&id);
            }
        }
        for (id, x, z) in interrupted {
            self.demo_charges.retain(|c| c.id != id);
            self.m23.demo_plant_secs.remove(&id);
            self.push_ticker(x, z, "DEMOLITION INTERRUPTED", TickerKind::Bounce);
        }
        let mut blown = Vec::new();
        for c in &mut self.demo_charges {
            if !c.is_counting_down() {
                continue;
            }
            c.fuse_secs -= SIM_DT;
            if c.fuse_secs <= 0.0 {
                blown.push(c.clone());
            }
        }
        self.demo_charges
            .retain(|c| !c.is_counting_down() || c.fuse_secs > 0.0);
        for c in blown {
            let source =
                DamageSource::labeled(c.owner, "DEMOLITION CHARGE", SquadRole::Pioneer, false);
            // The satchel pipeline breaches hedgerows, wrecks props and shakes squads.
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: c.team,
                start_x: c.x,
                start_z: c.z,
                target_x: c.x,
                target_z: c.z,
                fuse_total: SIM_DT,
                fuse_remaining: SIM_DT * 0.5,
                payload: GrenadePayload::SatchelCharge,
                source_player: c.owner,
                source_name: "Demolition Charge".to_string(),
                source_role: SquadRole::Pioneer,
                source_mortar: false,
                source_squad: Some(c.planted_by),
            });
            // Everything inside the blast takes the full charge, the planter's own side too
            // (Milestone 55, BUG-103: JD's rule over retail `engineer_demoliion_mp`'s 0.25).
            let victims: Vec<(SquadId, bool)> = self
                .squads
                .values()
                .filter(|s| s.models > 0 && dist_sq(s.x, s.z, c.x, c.z) <= c.radius * c.radius)
                .map(|s| (s.id, s.team == c.team))
                .collect();
            let mut dead = Vec::new();
            for (v, friendly) in victims {
                let ff = if friendly {
                    crate::m55::DEMOLITION_FRIENDLY_FIRE.near
                } else {
                    1.0
                };
                let dmg = c.damage * ff;
                if self.hurt_and_record(v, dmg, &source) {
                    dead.push(v);
                }
            }
            self.cleanup_dead_squads(dead);
            self.damage_world_buildings_near(c.x, c.z, DEMO_CHARGE_STRUCTURE_DAMAGE, Some(&source));
            // A demolition charge leaves a deep crater: Heavy cover, never heals.
            self.add_demolition_crater(c.x, c.z);
            self.push_ticker(c.x, c.z, "DEMOLITION!", TickerKind::Critical);
        }
    }

    /// Mix the milestone 23 state into the state hash.
    pub(crate) fn hash_m23(&self, h: &mut u64) {
        let mut mix = |v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        let s = |t: &str| {
            let mut x: u64 = 0xcbf2_9ce4_8422_2325;
            for b in t.as_bytes() {
                x ^= u64::from(*b);
                x = x.wrapping_mul(0x0000_0100_0000_01b3);
            }
            x
        };
        for (id, st) in &self.m23.squads {
            mix(u64::from(*id));
            for (k, v) in &st.ability_cooldowns {
                mix(s(k));
                mix(u64::from(v.to_bits()));
            }
            for k in &st.active_toggles {
                mix(s(k));
            }
            for (k, b) in &st.active_buffs {
                mix(s(k));
                mix(u64::from(b.remaining_secs.unwrap_or(-1.0).to_bits()));
            }
            for k in &st.installed_kit_upgrades {
                mix(s(k));
            }
            if let Some((k, left, total)) = &st.pending_kit_upgrade {
                mix(s(k));
                mix(u64::from(left.to_bits()));
                mix(u64::from(total.to_bits()));
            }
            for k in &st.used_once {
                mix(s(k));
            }
            mix(u64::from(st.self_repair_secs.to_bits()));
            mix(u64::from(st.upgrade_conditions) << 16 | u64::from(st.halted_ticks));
        }
        for b in &self.m23.barrages {
            mix(u64::from(b.squad_id));
            mix(s(&b.stem));
            mix(u64::from(b.shells_remaining));
            mix(u64::from(b.next_shell_secs.to_bits()));
        }
        for (id, stem) in &self.m23.pending_kit_barrage {
            mix(u64::from(*id));
            mix(s(stem));
        }
        for (id, p) in &self.m23.pending_abilities {
            mix(u64::from(*id));
            mix(s(&p.stem));
        }
        for id in self.m23.counter_battery.keys() {
            mix(u64::from(*id));
        }
        for (id, r) in &self.m23.rams {
            mix(u64::from(*id));
            mix(u64::from(r.target));
            mix(u64::from(r.secs_left.to_bits()));
        }
        for imp in &self.m23.impacts {
            mix(u64::from(imp.x.to_bits()));
            mix(u64::from(imp.secs.to_bits()));
        }
        for c in &self.demo_charges {
            mix(u64::from(c.id));
            mix(u64::from(c.x.to_bits()));
            mix(u64::from(c.z.to_bits()));
            mix(u64::from(c.fuse_secs.to_bits()));
            mix(u64::from(c.arm_secs.to_bits()));
            mix(u64::from(c.player_triggered) | (u64::from(c.detonating) << 1));
        }
    }
}

/// A stance's stat profile from its stem and name.
fn stance_profile(stem: &str, name: &str, vehicle: bool) -> KitBuffProfile {
    let key = format!("{stem} {name}").to_ascii_lowercase();
    let n = KitBuffProfile::NEUTRAL;
    if !vehicle && crate::m47::is_firing_positions_key(&key) {
        // Milestone 47: live `guard_hit_the_dirt_mp` ("Firing Positions"): prone and
        // `facing_only_enable` (no moving), weapon `cooldown` x0.75 and `range` +2.5 m. It
        // authors no accuracy or received-accuracy change.
        KitBuffProfile {
            cooldown: crate::m47::FIRING_POSITIONS_COOLDOWN_MULT,
            range_add: crate::m47::FIRING_POSITIONS_RANGE_ADD_M,
            immobile: true,
            ..n
        }
    } else if key.contains("hull") {
        KitBuffProfile {
            armor: 1.25,
            cooldown: 0.85,
            received_accuracy: 0.8,
            immobile: true,
            ..n
        }
    } else if key.contains("blitz") {
        KitBuffProfile {
            speed: 1.35,
            received_accuracy: 0.75,
            ..n
        }
    } else if key.contains("spearhead") {
        KitBuffProfile {
            speed: 0.9,
            accuracy: 1.15,
            vision_add: 10.0,
            ..n
        }
    } else if key.contains("sustained") || key.contains("suppressive") {
        KitBuffProfile {
            accuracy: 1.1,
            cooldown: 0.8,
            speed: 0.6,
            ..n
        }
    } else if key.contains("dug")
        || key.contains("brace")
        || key.contains("hunker")
        || key.contains("defensive")
        || key.contains("firing_position")
        || key.contains("firing position")
        || key.contains("hit_the_dirt")
        || key.contains("entrench")
    {
        KitBuffProfile {
            received_accuracy: 0.7,
            received_suppression: 0.5,
            accuracy: 1.1,
            immobile: !vehicle || key.contains("brace"),
            ..n
        }
    } else if key.contains("aggressive") || key.contains("assault") {
        KitBuffProfile {
            accuracy: 1.15,
            received_accuracy: 1.1,
            ..n
        }
    } else {
        KitBuffProfile {
            accuracy: 1.1,
            received_accuracy: 0.9,
            ..n
        }
    }
}

/// Payload, default wind-up and release-to-detonation seconds of a kit grenade.
pub(crate) fn kit_grenade_payload(spec: &RetailAbilitySpec) -> (GrenadePayload, f32, f32) {
    use AbilityArchetype as A;
    let key = format!("{} {}", spec.stem, spec.display_name).to_ascii_lowercase();
    match spec.archetype {
        // Milestone 52 (BUG-080): the heavy Gammon bomb (`british_gammon_bomb_heavy`) lies
        // 3.3 s before it goes off; every other bundle 1.25 s.
        // Milestone 58 closed the damage half: retail `tommy_gammon_bomb_heavy` is a satchel
        // in all but name (damage 340, radius 5, bands 1.25 / 2.5 / 3.75 at x1 / 0.75 /
        // 0.25, penetration 1000), not the 100-damage bundle it shared a payload with. Its
        // own friendly-fire bands (0.5 / 0.5 / 0.25) still come from its name (`m55`).
        A::GrenadeBundle if key.contains("gammon_bomb_heavy") => (
            GrenadePayload::SatchelCharge,
            AXIS_GRENADE_WINDUP_SECS,
            SATCHEL_FLIGHT_SECS + crate::m52_suppression::GAMMON_HEAVY_DELAY_SECS,
        ),
        A::GrenadeBundle => (
            GrenadePayload::BundleGrenade,
            AXIS_GRENADE_WINDUP_SECS,
            FRAG_GRENADE_FUSE_SECS,
        ),
        A::GrenadeIncendiary if key.contains("molotov") => (
            GrenadePayload::Molotov,
            MOLOTOV_WINDUP_SECS,
            MOLOTOV_FLIGHT_SECS,
        ),
        A::GrenadeIncendiary => (
            GrenadePayload::IncendiaryGrenade,
            AXIS_GRENADE_WINDUP_SECS,
            INCENDIARY_GRENADE_FUSE_SECS,
        ),
        A::RifleGrenade => (
            GrenadePayload::RifleGrenade,
            RIFLE_GRENADE_WINDUP_SECS,
            RIFLE_GRENADE_FLIGHT_SECS,
        ),
        A::Satchel => (
            GrenadePayload::SatchelCharge,
            SATCHEL_WINDUP_SECS,
            SATCHEL_FLIGHT_SECS + SATCHEL_FUSE_SECS,
        ),
        // Retail `delay_detonate_time`: the RG-42 (`rg_42_mp`) 0.75 s, and the Paratrooper and
        // Ranger Mk 2 (`aef_mk_2_frag_grenade_short_timer_mp`) 0.75 s. The RGD-33
        // (`rgd_33_sleeved_grenade_mp`) waits 1.25 s like the other frags (Milestone 52: it
        // used to share the RG-42's 0.75 s).
        _ if key.contains("rg_42") || key.contains("rg-42") => (
            GrenadePayload::Blast,
            SOVIET_FRAG_WINDUP_SECS,
            SOVIET_FRAG_FUSE_SECS,
        ),
        _ if key.contains("paratrooper_mk2") || key.contains("ranger_mk2") => (
            GrenadePayload::Blast,
            ALLIED_FRAG_WINDUP_SECS,
            SOVIET_FRAG_FUSE_SECS,
        ),
        _ if key.contains("rgd") || key.contains("defensive_grenade") => (
            GrenadePayload::Blast,
            crate::m52_suppression::RGD33_WINDUP_SECS,
            FRAG_GRENADE_FUSE_SECS,
        ),
        _ => (
            GrenadePayload::Blast,
            ALLIED_FRAG_WINDUP_SECS,
            FRAG_GRENADE_FUSE_SECS,
        ),
    }
}

/// A handheld weapon for a kit slot upgrade whose retail weapon has no embedded table.
fn fallback_slot_weapon(archetype: UpgradeArchetype, faction: Faction) -> &'static str {
    use UpgradeArchetype as U;
    match (archetype, faction) {
        (U::Lmg, Faction::Soviet) => "guard_troop_dp-28_light_machine_gun_mp",
        (U::Lmg, Faction::Wehrmacht | Faction::Okw) => "grenadier_mg42lmg_mp",
        (U::Lmg, Faction::UsForces) => "riflemen_30cal_lmg_mp",
        (U::Lmg, Faction::British) => "tommy_bren_light_machine_gun_mp",
        (U::AtWeapon, Faction::Soviet) => "guard_troop_ptrs_41_mp",
        (U::AtWeapon, Faction::Wehrmacht | Faction::Okw) => "panzerschreck_54_atw_mp",
        (U::AtWeapon, Faction::UsForces) => "m9_bazooka_mp",
        (U::AtWeapon, Faction::British) => "piat_launcher_mp",
        (_, Faction::Wehrmacht | Faction::Okw) => "volksgrenadier_mp44_smg_mp",
        (_, Faction::UsForces) => "riflemen_bar_30_06_light_machine_gun_mp",
        (_, Faction::British) => "tommy_bren_light_machine_gun_mp",
        (_, Faction::Soviet) => "guard_troop_dp-28_light_machine_gun_mp",
    }
}
