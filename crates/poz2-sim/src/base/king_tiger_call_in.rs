//! The Oberkommando West King Tiger (`king_tiger_dispatch`): a call-in every OKW player has,
//! whatever the commander, once all three truck headquarters stand.
//!
//! It is ordered like any other unit of the headquarters
//! (`SimCommand::ProduceRetail { sbps: "king_tiger_squad_mp" }`), but nothing is trained: the
//! tank drives on from the map edge at once (`reinforcements_action`). 720 manpower and 270
//! fuel, 23 population. `requirements/required_squad` refuses it while the player fields one
//! of the army's other super-heavies, and `requirements_self_recharge` starts its 180 s
//! recharge only when the last one is gone.
use crate::protocol::{BuildingKind, CommanderAbilityKind};
use crate::{Faction, PlayerId, SimWorld, SquadId, TickerKind};

pub const KING_TIGER: &str = "king_tiger_squad_mp";
/// `recharge_time`.
pub const KING_TIGER_RECHARGE_SECS: f32 = 180.0;
/// The headquarters that must stand: Battlegroup, Mechanized Regiment and Schwerer Panzer.
pub const KING_TIGER_HEADQUARTERS: [BuildingKind; 3] =
    [BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool];
/// `requirements/required_squad`: none of these may be in the field.
const BLOCKED_BY: &[&str] =
    &[KING_TIGER, "jagdtiger_td_squad_mp", "panther_commander_squad_mp", "west_german_tiger_squad_mp"];
/// `requirements_self_recharge/required_squad`: the recharge stands still while one lives.
const RECHARGE_WAITS_FOR: &[&str] = &[KING_TIGER, "jagdtiger_td_squad_mp", "west_german_tiger_squad_mp"];

/// Why the King Tiger may not be called now, its price and population aside.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KingTigerBlock {
    /// Another army.
    NotOffered,
    /// This headquarters is not standing yet.
    NeedsHeadquarters(BuildingKind),
    /// The player already fields a super-heavy tank.
    SuperHeavyInField,
    /// Seconds until it is ready again.
    Recharging(f32),
}

impl SimWorld {
    fn fields_any(&self, player: PlayerId, stems: &[&str]) -> bool {
        self.squads
            .values()
            .any(|s| s.owner == player && s.models > 0 && stems.contains(&s.retail_squad.as_str()))
    }

    /// What still stands in the way of `player`'s King Tiger; `None` when it may be called.
    pub fn king_tiger_block(&self, player: PlayerId) -> Option<KingTigerBlock> {
        let Some(p) = self.players.get(player as usize).filter(|p| p.faction == Faction::Okw) else {
            return Some(KingTigerBlock::NotOffered);
        };
        if let Some(kind) =
            KING_TIGER_HEADQUARTERS.into_iter().find(|&k| !self.has_building(player, k))
        {
            return Some(KingTigerBlock::NeedsHeadquarters(kind));
        }
        if self.fields_any(player, BLOCKED_BY) {
            return Some(KingTigerBlock::SuperHeavyInField);
        }
        p.ability_cooldowns
            .get(&CommanderAbilityKind::CallInKingTiger)
            .filter(|&&secs| secs > 0.0)
            .map(|&secs| KingTigerBlock::Recharging(secs))
    }

    /// Bring the tank on. The caller has checked [`Self::king_tiger_block`].
    pub(crate) fn call_in_king_tiger(&mut self, player: PlayerId) -> Option<SquadId> {
        let unit = crate::roster_unit(KING_TIGER)?;
        let bp = self.roster_production_blueprint(player, unit);
        let p = self.players.get(player as usize)?;
        let queued_pop: u32 = self
            .buildings
            .iter()
            .filter(|b| b.owner == player && b.hp > 0.0)
            .flat_map(|b| b.production_queue.iter())
            .map(|item| item.popcap)
            .sum();
        if p.resources.manpower < bp.cost_mp
            || p.resources.munitions < bp.cost_mun
            || p.resources.fuel < bp.cost_fuel
            || p.popcap_used + queued_pop + bp.popcap > p.popcap_max
        {
            self.note_resource_denied(
                player,
                bp.cost_mp,
                bp.cost_mun,
                bp.cost_fuel,
                queued_pop + bp.popcap,
            );
            return None;
        }
        let rally = self
            .buildings
            .iter()
            .find(|b| b.owner == player && b.kind == BuildingKind::Hq && b.is_complete())
            .and_then(|b| b.rally_point);
        let (mp, mun, fuel) = (bp.cost_mp, bp.cost_mun, bp.cost_fuel);
        let dest = rally.unwrap_or_else(|| self.default_call_in_rally(player, true));
        let id = self.deploy_call_in(player, bp, "ARRIVED", dest)?;
        let p = &mut self.players[player as usize];
        p.resources.manpower -= mp;
        p.resources.munitions -= mun;
        p.resources.fuel -= fuel;
        p.ability_cooldowns
            .insert(CommanderAbilityKind::CallInKingTiger, KING_TIGER_RECHARGE_SECS);
        Some(id)
    }

    /// The recharge stands still while the tank (or another of its class) is in the field.
    pub(crate) fn step_king_tiger_recharge(&mut self) {
        for i in 0..self.players.len() {
            if self.players[i].faction == Faction::Okw
                && self.players[i]
                    .ability_cooldowns
                    .get(&CommanderAbilityKind::CallInKingTiger)
                    .is_some_and(|&secs| secs > 0.0)
                && self.fields_any(i as PlayerId, RECHARGE_WAITS_FOR)
            {
                self.players[i]
                    .ability_cooldowns
                    .insert(CommanderAbilityKind::CallInKingTiger, KING_TIGER_RECHARGE_SECS);
            }
        }
    }

    /// Say on the map why the order was refused.
    pub(crate) fn refuse_king_tiger(&mut self, player: PlayerId, block: KingTigerBlock) {
        let text = match block {
            KingTigerBlock::NotOffered => return,
            KingTigerBlock::NeedsHeadquarters(_) => "ALL THREE HEADQUARTERS NEEDED",
            KingTigerBlock::SuperHeavyInField => "ONLY ONE SUPER-HEAVY TANK",
            KingTigerBlock::Recharging(_) => "RECHARGING",
        };
        let (x, z) = (self.players[player as usize].hq_x, self.players[player as usize].hq_z);
        self.push_ticker(x, z, text, TickerKind::Bounce);
    }
}
