//! What happens when a squad uses its kit: command gates, abilities, buffs, upgrades and rams.
//!
//! Every squad whose `retail_squad` has a [`RetailSquadKit`] fights with exactly that kit.
//! Per-squad cooldowns, toggles, timed buffs and installed upgrades live in [`M23State`] and
//! are part of [`SimWorld::state_hash`].
//!
//! - [`SimCommand::ActivateSquadAbility`] fires one of the kit's abilities, and
//!   [`SimCommand::PurchaseSquadKitUpgrade`] buys one of its upgrades; any other stem is
//!   refused (the zero-extra rule).
//! - The legacy commands (grenades, smoke, AT grenades, barrages, squad upgrades,
//!   Prioritize Vehicles, vehicle smoke) are checked against the kit first
//!   ([`SimWorld::m23_gate_command`]): a squad cannot use them to reach a weapon its retail
//!   card lacks, and a grenade the legacy table gets wrong is rerouted to the kit's own.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use crate::*;
use crate::abilities::grenade_aim::SharedUse;
use crate::abilities::demo_charges::{
    demo_charge_is_player_triggered, demo_charge_plant_secs, DEMO_CHARGE_DAMAGE,
    DEMO_CHARGE_FUSE_SECS, DEMO_CHARGE_RADIUS_M, DemoCharge,
};
use crate::abilities::squad_kit_barrages::{
    primary_barrage, ActiveKitBarrage, INCENDIARY_BARRAGE_FIRE_DPS, INCENDIARY_BARRAGE_FIRE_SECS,
    KitImpact,
};
use crate::abilities::squad_kit_card::{
    entity_upgrade_allowed, AbilityLockReason, UpgradeLockReason,
};
use crate::squad_kits::{
    AbilityArchetype, AbilityTargetMode, RetailAbilitySpec, RetailSquadKit, RetailSquadUpgradeSpec,
    UpgradeArchetype,
};

// ---------------------------------------------------------------------------------------
// Tuning (retail where the archive states it, this build's own where it does not)
// ---------------------------------------------------------------------------------------

/// Vehicle self-repair: health restored per second by an ability whose heal runs behind a
/// `delay` (the German emergency repairs: 20 behind 3 s, and the file does not say whether that
/// is once or every second). The others heal what their own [`crate::squad_kits::HealStep`]s say.
pub const KIT_SELF_REPAIR_HP_PER_SEC: f32 = 12.0;
/// Sprint / Blitzkrieg / Emergency War Speed / Overdrive speed multiplier.
pub const KIT_SPEED_BURST_MULT: f32 = 1.35;
/// Seconds a timed ability lasts when its `duration_time` is unset.
pub const KIT_DEFAULT_BUFF_SECS: f32 = 10.0;
/// Officer aura reach (m).
pub const KIT_AURA_RADIUS_M: f32 = 25.0;
/// Seconds an officer aura lasts when unset.
pub const KIT_AURA_SECS: f32 = 15.0;
/// Marked targets show through fog and take extra fire for this long (s).
pub const KIT_MARK_TARGET_SECS: f32 = 15.0;
/// Marked targets are this much easier to hit (`target_size` multiplier).
pub const KIT_MARK_RECEIVED_ACC_MULT: f32 = 1.25;
/// Sight added by a self-spotting ability (binoculars, scope) (m).
pub const KIT_SPOTTING_SIGHT_M: f32 = 15.0;
/// A ram ([`crate::abilities::ramming`]) gives up after this long.
pub const KIT_RAM_TIMEOUT_SECS: f32 = 10.0;
/// Ram contact distance between hull centres (m).
pub const KIT_RAM_CONTACT_M: f32 = 6.5;
/// Heal: health restored to each soldier (a full medkit heals the soldier to full).
pub const KIT_HEAL_RADIUS_M: f32 = 10.0;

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
    /// Seconds until its retail modifiers start (Milestone 72, [`crate::abilities::ability_effects`]).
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
    /// What it heals a second and when, read off its ability.
    #[serde(default)]
    pub self_repair_heals: Vec<crate::squad_kits::HealStep>,
    /// Health at the end of the last tick (self-repair stops when it drops).
    pub last_total_hp: f32,
    /// Conditions its upgrades' modifiers run under now (Milestone 72, [`crate::abilities::upgrade_effects`]).
    #[serde(default)]
    pub upgrade_conditions: u8,
    /// Ticks it has stood still (Spotting Scopes wait 1.5 s).
    #[serde(default)]
    pub halted_ticks: u16,
}

/// A targeted ability the squad is walking into range for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingKitAbility {
    pub stem: String,
    pub target: (f32, f32),
    pub target_squad: Option<SquadId>,
    /// The second click of a directional ability.
    #[serde(default)]
    pub end: Option<(f32, f32)>,
    pub range: f32,
    /// Seconds until the walk may be planned again after a unit target that drove on.
    #[serde(default)]
    pub replan_secs: f32,
    /// Walks that ended out of reach without bringing the squad nearer; the order is given
    /// up at [`crate::behavioral_parity::CHASE_MAX_STALLS`].
    #[serde(default)]
    pub stalls: u8,
    /// Nearest the squad has come to its target (m), squared; `0` before the first check.
    #[serde(default)]
    pub nearest_sq: f32,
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
    /// Seconds until the engine of a tank that began a ram gives, whatever became of the ram.
    #[serde(default)]
    pub ram_engines: BTreeMap<SquadId, f32>,
    /// Marked enemy squads: seconds left.
    pub marked: BTreeMap<SquadId, f32>,
    /// Kit barrage shells launched (squad, tick) since the match began, newest last; capped.
    pub shell_log: Vec<(SquadId, u64)>,
    /// Total planting seconds of each demolition charge still being planted, by charge id
    /// (Milestone 35), for [`SimWorld::demo_charge_build_progress`].
    pub demo_plant_secs: BTreeMap<u32, f32>,
    /// Upgrades each squad has bought and will fit after the present one, in order (PT-14).
    #[serde(default)]
    pub upgrade_queue: BTreeMap<SquadId, std::collections::VecDeque<crate::UpgradeInFitting>>,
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

/// Kit archetypes that may carry a legacy grenade payload.
pub(crate) fn payload_archetypes(payload: GrenadePayload) -> &'static [AbilityArchetype] {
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
    pub(crate) fn lock_allows_legacy(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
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
            } if !self.queue_upgrade_order(player_id, *squad_id, cmd) => {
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
        if let Some(ram) = self.m23.rams.remove(&squad_id) {
            self.end_kit_buff(squad_id, &ram.stem);
        }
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
        mut target_squad: Option<SquadId>,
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
        // The Pathfinders' beacon is a thing they build, not a stance.
        if spec.stem == crate::abilities::ability_orders::PLANT_BEACON {
            let planted = self.radio_beacons.len();
            self.place_radio_beacon(player_id, squad_id, target.0, target.1);
            return self.radio_beacons.len() > planted;
        }
        // A toggle that is on switches off for free.
        let is_toggle = spec.target_mode == AbilityTargetMode::Toggle;
        if is_toggle && self.ability_is_on(sq, &spec) {
            // Milestone 53 (BUG-088): a toggle with retail `toggled_recharge_time_on/off`
            // (Guards Firing Positions) cannot switch off until its on-recharge ran, and
            // switching off starts its off-recharge.
            if let Some((_, off)) = crate::abilities::squad_kit_actions::toggled_recharge(&spec.stem) {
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
            if spec.stem == crate::abilities::ability_orders::STURMTIGER_ROCKET
                && lock != AbilityLockReason::Resources
            {
                self.activate_squad_ability(
                    player_id,
                    squad_id,
                    crate::abilities::ability_orders::STURMTIGER_RELOAD,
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
            let charge = spec.stem == crate::abilities::ability_orders::HEROIC_CHARGE;
            // BUG-671: a snare clicked beside the hull takes the vehicle under the cursor.
            if spec.target_mode == AbilityTargetMode::EnemyVehicle
                && !target_squad
                    .and_then(|t| self.squads.get(&t))
                    .is_some_and(|t| t.role.is_vehicle())
            {
                target_squad = self.enemy_vehicle_under_click(team, target);
            }
            let pick = target_squad
                .and_then(|t| self.squads.get(&t))
                .filter(|t| t.models > 0 && (t.team != team) == want_enemy)
                .filter(|t| {
                    spec.target_mode != AbilityTargetMode::EnemyVehicle || t.role.is_vehicle()
                })
                .filter(|t| {
                    !charge
                        || (t.id != squad_id
                            && t.owner == player_id
                            && t.role.is_infantry()
                            && !t.role.is_team_weapon())
                })
                .map(|t| (t.id, t.x, t.z));
            match pick {
                Some((_, tx, tz)) => aim = (tx, tz),
                None if charge => return false,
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
        // It turns from the field defence it was shooting at.
        if spec.target_mode.replaces_order() {
            self.m55_cancel_for_order(squad_id);
        }
        let barrage = !crate::abilities::ability_orders::is_order_not_barrage(&spec.stem);
        if barrage && spec.archetype.is_barrage()
            || spec.archetype == AbilityArchetype::CounterBattery && !is_toggle && spec.shells > 0
        {
            return self.order_kit_barrage(player_id, squad_id, &spec, aim, end);
        }
        // Milestone 72 (BUG-359): retail measures an ability's reach to the edge of the thing
        // clicked, not its middle: menders and wire cutters walk up to the edge themselves.
        let walks_itself =
            spec.archetype == AbilityArchetype::Repair || crate::vehicles::vehicle_crush::is_wire_cutter(&spec);
        if spec.target_mode.replaces_order() && spec.range_max > 0.0 && !walks_itself {
            let far = dist_sq(sx, sz, aim.0, aim.1).sqrt() > spec.range_max + 0.5;
            let unlaid = self
                .squads
                .get(&squad_id)
                .is_some_and(|sq| crate::abilities::laid_shots::must_lay_first(sq, &spec.stem, aim));
            if far || unlaid {
                if far {
                    self.walk_into_range(squad_id, aim, spec.range_max);
                } else if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.order = OrderKind::None;
                    sq.capturing_point = None;
                    sq.focus_target = None;
                }
                self.m23.pending_abilities.insert(
                    squad_id,
                    PendingKitAbility {
                        stem: spec.stem.clone(),
                        target: aim,
                        target_squad,
                        end,
                        range: spec.range_max,
                        replan_secs: crate::behavioral_parity::CHASE_REPLAN_SECS,
                        stalls: 0,
                        nearest_sq: 0.0,
                    },
                );
                return true;
            }
        }
        self.execute_kit_ability(squad_id, &spec, aim, target_squad, end)
    }

    /// Walk a squad to just inside `range` of `aim`.
    pub(crate) fn walk_into_range(&mut self, squad_id: SquadId, aim: (f32, f32), range: f32) {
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
        }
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
        let recharge = match crate::abilities::squad_kit_actions::toggled_recharge(&spec.stem) {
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
        if self.squads.get(&squad_id).is_some_and(|sq| self.is_snare_ability(sq, spec)) {
            self.snare_recharges(squad_id, recharge);
        }
        // M75 (BUG-410): retail `shared_timer` partners recharge with it.
        self.m75_share_cooldown(squad_id, SharedUse::Kit(&spec.stem), recharge);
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
            if crate::garrison::firing_positions::is_firing_positions_key(key) && !sq.role.is_vehicle() {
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

    /// Lay the squad down in its Firing Positions (`stem`), without the order and its timers.
    pub(crate) fn take_firing_positions(&mut self, squad_id: SquadId, stem: &str) {
        self.start_kit_buff(squad_id, stem, stance_profile(stem, "", false), None);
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
            received_accuracy: crate::vehicles::vehicle_crush::WIRE_CUT_RECEIVED_ACCURACY,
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
            if crate::garrison::firing_positions::is_firing_positions_key(key) {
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
        if spec.stem == crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_STEM {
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
        if crate::squads::crew_repair::is_crew_repair_stem(&spec.stem) && !self.m84_crew_repair_allowed(squad_id) {
            return false;
        }
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (sx, sz, owner, team, is_vehicle) =
            (sq.x, sq.z, sq.owner, sq.team, sq.role.is_vehicle());
        let is_toggle = spec.target_mode == AbilityTargetMode::Toggle;
        if let Some(taken) = self.m72_order(squad_id, spec, aim, target_squad, end) {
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
        if let Some(shot) = crate::abilities::ability_effects::accessory_shot(&spec.stem) {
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
        if spec.stem == crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_STEM {
            let profile = KitBuffProfile {
                speed: crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_SPEED_MULT,
                vision_add: crate::combat::aim_and_sight_buffs::FOCUSED_SIGHT_RANGE_ADD_M,
                ..KitBuffProfile::NEUTRAL
            };
            self.start_kit_buff(squad_id, &spec.stem, profile, timed);
            self.start_focused_sight(squad_id);
            mark_toggle(self);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        // KV-8: flamethrower <-> 45 mm gun (`kv-8_flame_45mm_toggle_mp`).
        if spec.stem == crate::vehicles::kv8_weapons::KV8_TOGGLE_STEM {
            self.toggle_kv8_weapon(squad_id);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            return true;
        }
        // Retail sight / aim buffs: Tracking, Take Aim!, Vickers Take Aim.
        if let Some(profile) = crate::combat::aim_and_sight_buffs::retail_aim_buff(&spec.stem) {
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
            A::VehicleSelfRepair if crate::squads::crew_repair::is_crew_repair_stem(&spec.stem) => {
                self.m84_start_crew_repair(squad_id, &spec.stem);
            }
            A::VehicleSelfRepair => {
                let heals: Vec<crate::squad_kits::HealStep> =
                    spec.heals.iter().filter(|h| h.after_secs <= 0.0).cloned().collect();
                let (hp, missing) = self.squads.get(&squad_id).map_or((0.0, 0.0), |s| (s.total_hp(), s.max_hp() - s.total_hp()));
                let secs = if spec.duration_secs > 0.0 {
                    spec.duration_secs
                } else {
                    // A toggle with no duration runs until the hull is whole.
                    let rate: f32 = heals.iter().filter(|h| h.calm_secs <= 0.0).map(|h| h.hp).sum();
                    missing / if rate > 0.0 { rate } else { KIT_SELF_REPAIR_HP_PER_SEC } + 1.0
                };
                let state = self.m23.squads.entry(squad_id).or_default();
                state.self_repair_secs = secs;
                state.self_repair_heals = heals;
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
                if key == crate::base::reinforcement_points::OFFICER_RETREAT_POINT_STEM {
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
                // [`crate::visibility::squad_camouflage`] hides it by the ability's own rule.
                if let Some(sq) = self.squads.get_mut(&squad_id).filter(|s| s.role.is_vehicle()) {
                    sq.vehicle_camo = true;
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
                match crate::abilities::grenade_volleys::volley_grenade_damage(&spec.stem) {
                    Some(dmg) => self.m58.pending_volleys.insert(squad_id, dmg),
                    None => self.m58.pending_volleys.remove(&squad_id),
                };
                let onto =
                    target_squad.filter(|_| crate::homing_satchels::is_homing_satchel(&spec.stem));
                self.aim_satchel(squad_id, onto);
                if let Some(sq) = self.squads.get_mut(&squad_id) {
                    sq.grenade_cd_secs = sq.grenade_cd_secs.max(kit_recharge);
                    sq.waypoints.clear();
                    sq.target_pos = None;
                    sq.cur_speed = 0.0;
                    sq.wind_up_throw(aim, windup, payload, fuse);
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
                    let throws = crate::abilities::grenade_volleys::at_grenade_throws(
                        &spec.stem,
                        self.squads.get(&squad_id).map_or(1, |s| s.models),
                    );
                    // BUG-448 (M79): a deflected snare still lands its weapon's retail
                    // `deflection_damage_multiplier` share; it never misses.
                    let glance = dmg
                        * crate::stats::retail_at_snare(&spec.stem)
                            .map_or(0.0, |r| crate::abilities::at_snares::snare_deflection_damage_mult(r.weapon));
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
                        let dead = self.hurt_and_record(t, dmg, &source);
                        if let Some(v) = self.squads.get_mut(&t)
                            && crate::abilities::at_snares::snares_engine(v.hp_ratio())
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
            A::FieldDemolition if crate::vehicles::vehicle_crush::is_wire_cutter(spec) => {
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
                    speed: crate::abilities::ramming::RETAIL_T34_RAM.speed_mult,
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
                // Ordered again, the engine is no fresher: the first charge still wears it out.
                self.m23
                    .ram_engines
                    .entry(squad_id)
                    .or_insert(crate::abilities::ramming::RETAIL_T34_RAM.self_engine_secs);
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
                let heavy = crate::construction::retail_constructions::ability_mine_ebp(&spec.stem)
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
            A::Offmap if crate::commanders::directional_air_strikes::directional_air_strike(&spec.stem).is_some() => {
                // Milestone 55 (BUG-096): a retail directional air strike (the Guards'
                // IL-2 strafe, the Luftwaffe officer's Stuka run) flies its corridor along the
                // drag, or from the squad across the target on a plain click.
                if let Some(strike) = crate::commanders::directional_air_strikes::directional_air_strike(&spec.stem).copied() {
                    let heading = match end {
                        Some(e) if dist_sq(aim.0, aim.1, e.0, e.1) >= 1.0 => {
                            (e.0 - aim.0).patan2(e.1 - aim.1)
                        }
                        _ if dist_sq(sx, sz, aim.0, aim.1) >= 1.0 => (aim.0 - sx).patan2(aim.1 - sz),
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
        if crate::vehicles::quad_halftrack::is_m5_quad_stem(stem) {
            return self.m53_buy_m5_quad(player_id, squad_id);
        }
        if crate::vehicles::universal_carrier::is_uc_upgrade_stem(stem) {
            return self.m56_buy_uc_upgrade(player_id, squad_id, stem);
        }
        // Milestone 64: the Jaeger packages and Heavy Engineers fit through the commander
        // path, which arms individual soldiers with the retail G43s / Vickers K.
        if let Some(upgrade) = crate::commanders::commander_weapon_packages::commander_upgrade_for_kit_stem(stem) {
            let _live_slot_weapons =
                crate::combat::live_slot_weapons::LiveSlotWeaponScope::enter(self.stats.live_slot_weapons.clone());
            return self.m64_buy_kit_as_commander(player_id, squad_id, upgrade);
        }
        let _live_slot_weapons =
            crate::combat::live_slot_weapons::LiveSlotWeaponScope::enter(self.stats.live_slot_weapons.clone());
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
        crate::abilities::upgrade_effects::take_back_weapons(sq, &taken);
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
                let mut weapon = crate::combat::flamethrowers::sapper_flamethrower(live_flame);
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
        if crate::vehicles::universal_carrier::is_uc_upgrade_stem(&u.stem) {
            crate::vehicles::universal_carrier::apply_uc_package(sq, &u.stem);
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
                    && (crate::garrison::firing_positions::is_firing_positions_key(stem)
                        || crate::abilities::ability_effects::is_pinned_key(stem))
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
                // A repair that heals more once out of combat goes on under fire.
                let goes_on = state.self_repair_heals.iter().any(|h| h.calm_secs > 0.0);
                let hurt = hp + 0.01 < state.last_total_hp;
                if hurt && !goes_on || moving || retreating || models == 0 {
                    state.self_repair_secs = 0.0;
                } else {
                    state.self_repair_secs = (state.self_repair_secs - SIM_DT).max(0.0);
                }
            }
        }
        for id in held_prone {
            if let Some(sq) = self.squads.get_mut(&id) {
                crate::garrison::firing_positions::hold_prone_squad(sq);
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
            if let Some(spec) = crate::vehicles::universal_carrier::uc_upgrade_spec(&stem) {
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
                if u.stem == crate::abilities::upgrade_effects::FLAME_HALFTRACK_UPGRADE {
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
                let tick = self.tick;
                let heals = self.m23.squads.get(&id).map(|s| s.self_repair_heals.clone()).unwrap_or_default();
                if let Some(sq) = self.squads.get_mut(&id) {
                    let calm = sq.last_combat_tick.map_or(f32::MAX, |t| tick.saturating_sub(t) as f32 * SIM_DT);
                    let rate = if heals.is_empty() {
                        KIT_SELF_REPAIR_HP_PER_SEC
                    } else {
                        heals.iter().filter(|h| sq.vet_level >= h.vet && calm >= h.calm_secs).map(|h| h.hp).sum()
                    };
                    let full = sq.hp_per_model;
                    let mut left = rate * SIM_DT;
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
            // BUG-671: no cast at an enemy the team has lost sight of.
            let seen = unit
                .is_none_or(|t| t.team == sq.team || self.is_squad_visible_to_team(t.id, sq.team));
            let in_range = seen && dist_sq(sq.x, sq.z, target.0, target.1) <= reach * reach;
            if in_range {
                if self.step_laid_shot(id, &p, target) {
                    continue;
                }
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
                    self.execute_kit_ability(id, &spec, target, p.target_squad, p.end);
                }
            } else {
                self.chase_ability_target(id);
            }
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
        for w in self.upgrade_queue_hash_words() {
            mix(w);
        }
        for (id, stem) in &self.m23.pending_kit_barrage {
            mix(u64::from(*id));
            mix(s(stem));
        }
        for (id, p) in &self.m23.pending_abilities {
            mix(u64::from(*id));
            mix(s(&p.stem));
            if let Some((x, z)) = p.end {
                mix(u64::from(x.to_bits()) | u64::from(z.to_bits()) << 32);
            }
        }
        for id in self.m23.counter_battery.keys() {
            mix(u64::from(*id));
        }
        for (id, r) in &self.m23.rams {
            mix(u64::from(*id));
            mix(u64::from(r.target));
            mix(u64::from(r.secs_left.to_bits()));
        }
        for (id, secs) in &self.m23.ram_engines {
            mix(u64::from(*id));
            mix(u64::from(secs.to_bits()));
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
    if !vehicle && crate::garrison::firing_positions::is_firing_positions_key(&key) {
        // Milestone 47: live `guard_hit_the_dirt_mp` ("Firing Positions"): prone and
        // `facing_only_enable` (no moving), weapon `cooldown` x0.75 and `range` +2.5 m. It
        // authors no accuracy or received-accuracy change.
        KitBuffProfile {
            cooldown: crate::garrison::firing_positions::FIRING_POSITIONS_COOLDOWN_MULT,
            range_add: crate::garrison::firing_positions::FIRING_POSITIONS_RANGE_ADD_M,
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
            SATCHEL_FLIGHT_SECS + crate::indirect::shell_flight::GAMMON_HEAVY_DELAY_SECS,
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
        // The Churchill crew's grenade (`churchill_crew_grenades`) lies 1.5 s, out of a hatch.
        _ if key.contains("churchill_crew") => (
            GrenadePayload::Blast,
            ALLIED_FRAG_WINDUP_SECS,
            crate::abilities::hatch_grenades::HATCH_GRENADE_FUSE_SECS,
        ),
        _ if key.contains("paratrooper_mk2") || key.contains("ranger_mk2") => (
            GrenadePayload::Blast,
            ALLIED_FRAG_WINDUP_SECS,
            SOVIET_FRAG_FUSE_SECS,
        ),
        _ if key.contains("rgd") || key.contains("defensive_grenade") => (
            GrenadePayload::Blast,
            crate::indirect::shell_flight::RGD33_WINDUP_SECS,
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

/// Retail toggles whose recharge differs by direction, read from `ability_bag`
/// (`stem`, `toggled_recharge_time_on`, `toggled_recharge_time_off`). Guards Firing
/// Positions (`guard_hit_the_dirt_mp`): 1.5 s after switching on, 10 s after switching off
/// (`recharge_time 15` is not used by a toggle).
pub const TOGGLED_RECHARGES: [(&str, f32, f32); 1] = [("guard_hit_the_dirt_mp", 1.5, 10.0)];

/// `(on, off)` recharge of a direction-dependent toggle (BUG-088).
pub fn toggled_recharge(stem: &str) -> Option<(f32, f32)> {
    TOGGLED_RECHARGES
        .iter()
        .find(|(s, _, _)| *s == stem)
        .map(|&(_, on, off)| (on, off))
}
