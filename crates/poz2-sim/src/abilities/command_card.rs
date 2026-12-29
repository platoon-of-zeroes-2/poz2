//! The fixed 4x3 retail command card: slots, hotkeys and why a button is locked.
//!
//! * the command card: `ability_bag.ui_position` of every playable squad's abilities is
//!   `row * 10 + column` with rows 2-3 and columns 1-4 only, under the core-order row;
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{
    is_conscript_squad, is_merge_target, squad_can_attack_ground,
    squad_can_manually_retreat, SimWorld, Squad, SquadId, SquadRole,
};
use crate::abilities::squad_kit_card::AbilityLockReason;
use crate::squad_kits::AbilityArchetype;

// ---------------------------------------------------------------------------------------
// 2. The fixed 4×3 command card
// ---------------------------------------------------------------------------------------

/// Columns of the retail command card.
pub const COMMAND_CARD_COLUMNS: usize = 4;
/// Rows of the retail command card.
pub const COMMAND_CARD_ROWS: usize = 3;
/// Slots of the retail command card (`[Option<CommandCardAction>; 12]`).
pub const COMMAND_CARD_SLOTS: usize = COMMAND_CARD_COLUMNS * COMMAND_CARD_ROWS;
/// The retail grid hotkeys, slot by slot: `Q W E R` / `A S D F` / `Z X C V`.
pub const COMMAND_CARD_HOTKEYS: [&str; COMMAND_CARD_SLOTS] =
    ["Q", "W", "E", "R", "A", "S", "D", "F", "Z", "X", "C", "V"];

/// Slots of the core-order row.
pub const SLOT_ATTACK_MOVE: usize = 0;
pub const SLOT_STOP: usize = 1;
/// Attack Ground for weapons that can (cannons, mortars, AT, rockets, flamers); Reverse
/// for vehicles.
pub const SLOT_GROUND_OR_REVERSE: usize = 2;
pub const SLOT_RETREAT: usize = 3;

/// What a command-card slot does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandCardActionKind {
    AttackMove,
    Stop,
    AttackGround,
    ReverseMove,
    Retreat,
    /// Buy one soldier back (infantry and team weapons).
    Reinforce,
    /// Conscripts: merge into an under-strength friendly squad.
    Merge,
    /// Transport with a squad aboard: let it out.
    Unload,
    /// Engineers and line infantry: open the construction menu.
    BuildMenu,
    /// Engineers and crews without a retail repair ability: repair a friendly vehicle.
    RepairVehicle,
    /// Hold fire for a squad without a retail kit (snipers, AT guns, mortars).
    HoldFire,
    /// Prioritize Vehicles for a squad without a retail kit (AT guns, armour).
    PrioritizeVehicles,
    /// One button of the squad's retail kit (`SimCommand::ActivateSquadAbility`).
    Ability {
        /// The variant the button fires now.
        stem: String,
        archetype: AbilityArchetype,
        /// `ability_bag.ui_position` of that variant.
        ui_pos_raw: u32,
    },
}

/// One occupied slot of a squad's command card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandCardAction {
    /// `0..12`: row-major, `slot / 4` is the row, `slot % 4` the column.
    pub slot: usize,
    pub kind: CommandCardActionKind,
    pub enabled: bool,
    /// Why the button is greyed out (`None` when enabled).
    pub disabled_reason: Option<&'static str>,
}

impl CommandCardAction {
    pub(crate) fn new(slot: usize, kind: CommandCardActionKind, reason: Option<&'static str>) -> Self {
        Self {
            slot,
            kind,
            enabled: reason.is_none(),
            disabled_reason: reason,
        }
    }

    /// The slot's grid hotkey (`Q`..`V`).
    pub fn hotkey(&self) -> &'static str {
        COMMAND_CARD_HOTKEYS[self.slot.min(COMMAND_CARD_SLOTS - 1)]
    }
}

/// The grid slot of a retail `ui_position` (`row * 10 + column`, rows 2-3, columns 1-4):
/// row 2 is `A S D F`, row 3 `Z X C V`. `None` outside the ability rows.
pub fn retail_ui_pos_slot(ui_pos_raw: u32) -> Option<usize> {
    let (row, col) = (ui_pos_raw / 10, ui_pos_raw % 10);
    if !(2..=3).contains(&row) || !(1..=4).contains(&col) {
        return None;
    }
    Some((row as usize - 1) * COMMAND_CARD_COLUMNS + col as usize - 1)
}

/// Ability-row slots a displaced button or a context action may take, in order.
const FALLBACK_SLOTS: [usize; 8] = [4, 7, 5, 6, 8, 11, 9, 10];

/// Plain-language text of an ability lock.
pub fn ability_lock_text(r: AbilityLockReason) -> &'static str {
    match r {
        AbilityLockReason::Vet(1) => "Requires Veterancy 1",
        AbilityLockReason::Vet(2) => "Requires Veterancy 2",
        AbilityLockReason::Vet(_) => "Requires Veterancy 3",
        AbilityLockReason::Commander => "Requires a commander unlock",
        AbilityLockReason::Tech => "Requires research or an upgrade",
        AbilityLockReason::Resources => "Not enough resources",
        AbilityLockReason::Cooldown => "Recharging",
        AbilityLockReason::AlreadyUsed => "Already used",
        AbilityLockReason::Damaged => "Engine or tracks damaged",
    }
}

/// How visible a locked ability button stays when two share a slot: usable first, then
/// ones only waiting (recharge, price, veterancy), then the research- and commander-gated.
fn lock_rank(r: Option<AbilityLockReason>) -> u8 {
    match r {
        None => 0,
        Some(
            AbilityLockReason::Cooldown
            | AbilityLockReason::Resources
            | AbilityLockReason::AlreadyUsed
            | AbilityLockReason::Damaged,
        ) => 1,
        Some(AbilityLockReason::Vet(_)) => 2,
        Some(AbilityLockReason::Tech) => 3,
        Some(AbilityLockReason::Commander) => 4,
    }
}

impl SimWorld {
    /// Why squad `sq` cannot reinforce right now (`None` when it can), mirroring
    /// [`crate::SimCommand::Reinforce`].
    pub fn reinforce_block_reason(&self, sq: &Squad) -> Option<&'static str> {
        if sq.role.is_vehicle() {
            return Some("Vehicles cannot reinforce");
        }
        if sq.retreating {
            return Some("Retreating");
        }
        if sq.models + sq.reinforce_queue as u32 + 1 > sq.max_models {
            return Some("Squad at full strength");
        }
        if !self.can_reinforce_squad_at(sq.id) {
            return Some("Move near a base building, half-track or reinforcement point");
        }
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let (cost, _) = self.reinforce_cost_and_time(faction, sq.id);
        let mp = self
            .players
            .get(sq.owner as usize)
            .map_or(0.0, |p| p.resources.manpower);
        (mp < cost).then_some("Not enough manpower")
    }

    /// The squad's command card as the retail fixed 4×3 grid. Every button keeps its slot
    /// whatever else the squad can do, so the card never changes size:
    ///
    /// * row 0 (`Q W E R`): Attack Move, Stop, Attack Ground (any weapon that may) or
    ///   Reverse (vehicles), Retreat (everything but vehicles, wheeled AT guns and towed
    ///   howitzers: retail `withdraw_only`);
    /// * rows 1-2 (`A S D F`, `Z X C V`): the retail kit's ability buttons at their
    ///   `ability_bag.ui_position` (row 2 / row 3, columns 1-4). Two retail buttons that
    ///   share a position are alternatives gated by different requirements: the usable one
    ///   has the slot and the other is not shown;
    /// * context actions in the free ability slots (`A` and `F` first): Reinforce,
    ///   Merge (Conscripts), Unload (transports), the build menu (engineers, line
    ///   infantry), Repair (vehicle repairers without a retail repair button), a vehicle's
    ///   Attack Ground, and Hold Fire / Prioritize Vehicles for squads without a kit.
    ///
    /// `None` slots are empty (drawn as blank tiles). Squad upgrades stay in their own
    /// column (retail `upgrade_bag.ui_position` is a separate panel).
    pub fn audit_command_card_slots(
        &self,
        squad_id: SquadId,
    ) -> [Option<CommandCardAction>; COMMAND_CARD_SLOTS] {
        self.command_card_layout(squad_id).0
    }

    /// [`Self::audit_command_card_slots`] and how many buttons found no free slot (always
    /// zero for the retail roster; the 163-squad audit test pins it).
    pub fn command_card_layout(
        &self,
        squad_id: SquadId,
    ) -> ([Option<CommandCardAction>; COMMAND_CARD_SLOTS], usize) {
        let mut overflow = 0usize;
        let mut card: [Option<CommandCardAction>; COMMAND_CARD_SLOTS] = Default::default();
        let Some(sq) = self.squads.get(&squad_id) else {
            return (card, 0);
        };
        let arriving = self
            .is_entering_battlefield(sq)
            .then_some("Arriving on the battlefield");
        let vehicle = sq.role.is_vehicle();

        // Row 0: core orders.
        if sq.weapon.damage > 0.0 {
            let reason =
                arriving.or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            card[SLOT_ATTACK_MOVE] = Some(CommandCardAction::new(
                SLOT_ATTACK_MOVE,
                CommandCardActionKind::AttackMove,
                reason,
            ));
        }
        card[SLOT_STOP] = Some(CommandCardAction::new(
            SLOT_STOP,
            CommandCardActionKind::Stop,
            arriving,
        ));
        let can_ground = squad_can_attack_ground(sq);
        if vehicle {
            let reason = arriving
                .or_else(|| sq.engine_destroyed.then_some("Engine destroyed"))
                .or_else(|| sq.retreating.then_some("Retreating"));
            card[SLOT_GROUND_OR_REVERSE] = Some(CommandCardAction::new(
                SLOT_GROUND_OR_REVERSE,
                CommandCardActionKind::ReverseMove,
                reason,
            ));
        } else if can_ground {
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            card[SLOT_GROUND_OR_REVERSE] = Some(CommandCardAction::new(
                SLOT_GROUND_OR_REVERSE,
                CommandCardActionKind::AttackGround,
                reason,
            ));
        }
        if squad_can_manually_retreat(sq) {
            let reason = arriving.or_else(|| sq.retreating.then_some("Already retreating"));
            card[SLOT_RETREAT] = Some(CommandCardAction::new(
                SLOT_RETREAT,
                CommandCardActionKind::Retreat,
                reason,
            ));
        }

        // Rows 1-2: the retail kit at its retail positions. A button behind an unmet
        // `usage_and_display` requirement, or one that waits for an upgrade of the squad's own
        // (it would hold a cell the build menu needs), is not on the card. Of the buttons that
        // share one retail position (alternatives gated by different requirements) one shows:
        // the usable one, else the least locked, else the most specific (most gates met).
        let mut by_slot: BTreeMap<usize, Vec<(u8, usize, usize, CommandCardAction)>> =
            BTreeMap::new();
        let mut unplaced = Vec::new();
        if let Some(kit) = self.squad_kit(sq) {
            for (i, v) in self
                .squad_retail_abilities(squad_id)
                .into_iter()
                .enumerate()
            {
                let shown = kit
                    .buttons()
                    .into_iter()
                    .find(|b| b.iter().any(|a| a.stem == v.spec.stem))
                    .is_none_or(|b| {
                        b.iter().any(|a| {
                            self.ability_displayed(sq, a) && !self.ability_waits_for_own_upgrade(sq, kit, a)
                        })
                    });
                if !shown {
                    continue;
                }
                let reason = arriving
                    .or_else(|| {
                        (sq.retreating && v.spec.target_mode.replaces_order())
                            .then_some("Retreating")
                    })
                    .or_else(|| v.locked_reason.map(ability_lock_text));
                let action = CommandCardAction::new(
                    0,
                    CommandCardActionKind::Ability {
                        stem: v.spec.stem.clone(),
                        archetype: v.spec.archetype,
                        ui_pos_raw: v.spec.ui_pos_raw,
                    },
                    reason,
                );
                let rank = lock_rank(v.locked_reason);
                match retail_ui_pos_slot(v.spec.ui_pos_raw) {
                    Some(slot) => by_slot.entry(slot).or_default().push((
                        rank,
                        usize::MAX - v.spec.gates.len(),
                        i,
                        action,
                    )),
                    None => unplaced.push(action),
                }
            }
        }
        for (slot, mut rivals) in by_slot {
            rivals.sort_by_key(|r| (r.0, r.1, r.2));
            let (_, _, _, a) = rivals.swap_remove(0);
            card[slot] = Some(CommandCardAction { slot, ..a });
        }
        let mut place = |card: &mut [Option<CommandCardAction>; COMMAND_CARD_SLOTS],
                         a: CommandCardAction| {
            match FALLBACK_SLOTS.iter().copied().find(|s| card[*s].is_none()) {
                Some(slot) => card[slot] = Some(CommandCardAction { slot, ..a }),
                None => overflow += 1,
            }
        };
        for a in unplaced {
            place(&mut card, a);
        }

        // Context actions in the free ability slots.
        let kit = self.squad_kit(sq);
        if !vehicle {
            let reason = arriving.or_else(|| self.reinforce_block_reason(sq));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Reinforce, reason),
            );
        }
        let faction = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.faction)
            .unwrap_or(sq.origin_faction);
        let kit_merges = kit.is_some_and(|k| k.abilities.iter().any(|a| a.stem.contains("merge")));
        if !kit_merges && is_conscript_squad(faction, sq.role, &sq.display_name) {
            let target = self
                .squads
                .values()
                .any(|t| t.id != sq.id && t.owner == sq.owner && is_merge_target(t));
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!target).then_some("No under-strength squad to merge into"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Merge, reason),
            );
        }
        if sq.is_transport_capable() {
            let reason = arriving.or_else(|| {
                sq.transport_occupant
                    .is_none()
                    .then_some("No passengers aboard")
            });
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::Unload, reason),
            );
        }
        // Only what the squad can build now: Riflemen get the menu with the commander ability
        // that opens it.
        let builds = self.squad_can_build_base_structures(sq.id) || self.squad_can_build_defenses(sq.id);
        if builds {
            let reason = arriving.or_else(|| sq.retreating.then_some("Retreating"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::BuildMenu, reason),
            );
        }
        let kit_repairs = kit.is_some_and(|k| k.has_archetype(AbilityArchetype::Repair));
        if !vehicle && !kit_repairs && self.can_squad_repair_vehicles(sq.id) {
            let reason = arriving.or_else(|| sq.retreating.then_some("Retreating"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::RepairVehicle, reason),
            );
        }
        if vehicle && can_ground {
            let reason = arriving
                .or_else(|| sq.retreating.then_some("Retreating"))
                .or_else(|| (!sq.weapon_online()).then_some("Weapon out of action"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::AttackGround, reason),
            );
        }
        if !vehicle && crate::combat::at_gun_handling::can_reverse_move(sq) {
            let reason = arriving.or_else(|| sq.retreating.then_some("Retreating"));
            place(
                &mut card,
                CommandCardAction::new(0, CommandCardActionKind::ReverseMove, reason),
            );
        }
        if kit.is_none() {
            if matches!(
                sq.role,
                SquadRole::Sniper | SquadRole::AtGun | SquadRole::Mortar
            ) {
                place(
                    &mut card,
                    CommandCardAction::new(0, CommandCardActionKind::HoldFire, arriving),
                );
            }
            if sq.role == SquadRole::AtGun || sq.role.is_heavy_armor() {
                place(
                    &mut card,
                    CommandCardAction::new(0, CommandCardActionKind::PrioritizeVehicles, arriving),
                );
            }
        }
        (card, overflow)
    }
}
