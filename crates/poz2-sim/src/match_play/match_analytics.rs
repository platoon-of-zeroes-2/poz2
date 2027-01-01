//! Post-match analytics: spending, float, map control and the build order.
//!
//! * **Command books.** [`SimWorld::apply_command_now`] asks [`SimWorld::m77_before_command`]
//!   for the player's bank and production queues before the outermost command, and
//!   [`SimWorld::m77_after_command`] books what it spent (purchases, reinforcements,
//!   abilities; cancels refund) and, for a purchase, appends a [`BuildOrderEntry`] with
//!   the bank left right after it. Gifts to a teammate are not spending.
//! * **Per-tick analytics.** [`SimWorld::m77_step_match_analytics`] sums each player's bank
//!   (time-weighted float, the Float Score) and their team's share of the map's points
//!   every tick; once a second it counts cutoffs and the longest-lived veteran squad.
//! * **AI Coach.** The same step keeps a [`CoachLog`]: when each squad was lost and to what,
//!   when each player's first armor and first anti-tank unit came, how long manpower lay idle
//!   and how long a team held more victory points. [`SimWorld::coach_highlights`] turns it
//!   into three to six lines for the scorecard. Nothing in the simulation reads the log and
//!   it is not part of `state_hash`; a replay or a snapshot rebuilds the same one.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    PlayerId, PointKind, SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole, TeamId,
};
use crate::match_play::match_rules::VictoryMode;
use crate::protocol::{
    BuildEntryKind, BuildOrderEntry, VehicleClass, VeteranSquadRecord,
};

/// What [`SimWorld::m77_before_command`] saw before an outermost command.
pub(crate) struct CommandBooks {
    /// `false` for a command another command issued (already booked by its parent).
    outer: bool,
    bank: [f32; 3],
    /// `(building id, queue length)` of the player's buildings.
    queues: Vec<(u32, usize)>,
}

/// `ForwardAssemblyUpgrade::MedicStation` → `"Medic Station"`.
pub fn pretty_identifier(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for ch in raw.chars() {
        if ch == '_' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        out.push(ch);
    }
    let trimmed = out.trim().trim_end_matches(" mp").to_string();
    let mut words: Vec<String> = Vec::new();
    for word in trimmed.split(' ').filter(|w| !w.is_empty()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            words.push(first.to_uppercase().chain(chars).collect());
        }
    }
    words.join(" ")
}

impl SimWorld {
    /// Orders `player_id` issued this tick count toward APM. Pings and votes do not.
    pub(crate) fn m77_count_commands(&mut self, player_id: PlayerId, commands: &[SimCommand]) {
        let counted = commands
            .iter()
            .filter(|c| {
                !matches!(
                    c,
                    SimCommand::TacticalPing { .. }
                        | SimCommand::SetAiStance { .. }
                        | SimCommand::VoteSurrender { .. }
                        | SimCommand::SetAiTakeover { .. }
                        | SimCommand::SetAutoVault { .. }
                )
            })
            .count() as u32;
        if let Some(stats) = self.match_stats.players.get_mut(player_id as usize) {
            stats.commands_issued = stats.commands_issued.saturating_add(counted);
        }
    }

    pub(crate) fn m77_before_command(&mut self, player_id: PlayerId) -> CommandBooks {
        let outer = self.match_stats.command_depth == 0;
        self.match_stats.command_depth = self.match_stats.command_depth.saturating_add(1);
        let bank = self
            .players
            .get(player_id as usize)
            .map(|p| [p.resources.manpower, p.resources.munitions, p.resources.fuel])
            .unwrap_or([0.0; 3]);
        let queues = if outer {
            self.buildings
                .iter()
                .filter(|b| b.owner == player_id)
                .map(|b| (b.id, b.production_queue.len()))
                .collect()
        } else {
            Vec::new()
        };
        CommandBooks {
            outer,
            bank,
            queues,
        }
    }

    pub(crate) fn m77_after_command(
        &mut self,
        player_id: PlayerId,
        cmd: &SimCommand,
        books: CommandBooks,
    ) {
        self.match_stats.command_depth = self.match_stats.command_depth.saturating_sub(1);
        if !books.outer {
            return;
        }
        let Some(after) = self
            .players
            .get(player_id as usize)
            .map(|p| [p.resources.manpower, p.resources.munitions, p.resources.fuel])
        else {
            return;
        };
        // A gift to a teammate leaves the bank but is not spent.
        if matches!(cmd, SimCommand::TransferResources { .. }) {
            return;
        }
        let spent: [f32; 3] = std::array::from_fn(|i| (books.bank[i] - after[i]).max(0.0));
        let refund: [f32; 3] = std::array::from_fn(|i| (after[i] - books.bank[i]).max(0.0));
        let is_cancel = matches!(
            cmd,
            SimCommand::CancelProduction { .. }
                | SimCommand::CancelBuildingTech { .. }
                | SimCommand::CancelTechUpgrade { .. }
                | SimCommand::CancelSquadUpgrade { .. }
                | SimCommand::CancelQueuedSquadUpgrade { .. }
                | SimCommand::CancelBuilding { .. }
                | SimCommand::CancelFieldDefense { .. }
                | SimCommand::CancelReinforce { .. }
        );
        let entry = if spent.iter().any(|v| *v > 0.001) {
            self.m77_build_entry(player_id, cmd, &books)
        } else {
            None
        };
        let tick = self.tick;
        let Some(stats) = self.match_stats.players.get_mut(player_id as usize) else {
            return;
        };
        stats.manpower_spent += spent[0];
        stats.munitions_spent += spent[1];
        stats.fuel_spent += spent[2];
        if is_cancel {
            stats.manpower_spent = (stats.manpower_spent - refund[0]).max(0.0);
            stats.munitions_spent = (stats.munitions_spent - refund[1]).max(0.0);
            stats.fuel_spent = (stats.fuel_spent - refund[2]).max(0.0);
        }
        if let Some(mut entry) = entry {
            entry.tick = tick;
            entry.cost_mp = spent[0];
            entry.cost_mun = spent[1];
            entry.cost_fuel = spent[2];
            entry.float_mp = after[0];
            entry.float_mun = after[1];
            entry.float_fuel = after[2];
            stats.build_order.push(entry);
        }
    }

    /// The build-order row for a purchase `cmd` just paid for; `None` for spending that is
    /// not a purchase (reinforcements, grenades, barrages, abilities).
    fn m77_build_entry(
        &self,
        player_id: PlayerId,
        cmd: &SimCommand,
        books: &CommandBooks,
    ) -> Option<BuildOrderEntry> {
        let faction = self.players.get(player_id as usize)?.faction;
        let entry = |kind: BuildEntryKind, name: String| BuildOrderEntry {
            kind,
            name,
            ..BuildOrderEntry::default()
        };
        let retail_slot = |slot: u8| -> String {
            self.players
                .get(player_id as usize)
                .and_then(|p| p.active_retail_commander)
                .and_then(crate::protocol::RetailCommander::by_server_id)
                .and_then(|c| c.abilities.get(slot as usize))
                .map(|a| a.name.to_string())
                .unwrap_or_else(|| "Commander Ability".to_string())
        };
        Some(match cmd {
            SimCommand::Produce { .. }
            | SimCommand::ProduceVariant { .. }
            | SimCommand::ProduceRetail { .. } => self.m77_queued_unit_entry(player_id, books)?,
            SimCommand::BuildStructure { kind, .. }
            | SimCommand::DeploySwsTruck { kind, .. }
            | SimCommand::SendSwsTruck { kind, .. } => {
                BuildOrderEntry {
                    building: Some(*kind),
                    ..entry(
                        BuildEntryKind::Building,
                        crate::building_display_name(faction, *kind).to_string(),
                    )
                }
            }
            SimCommand::BuildFieldDefense { kind, .. } => entry(
                BuildEntryKind::Building,
                kind.display_name(faction).to_string(),
            ),
            SimCommand::BuildRetailConstruction { squad_id, ebp, .. } => {
                let spec = self
                    .squad_retail_constructions(*squad_id)
                    .into_iter()
                    .find(|v| v.spec.ebp == *ebp)
                    .map(|v| v.spec);
                match spec {
                    Some(spec) => BuildOrderEntry {
                        icon_key: spec.icon_name.clone(),
                        ..entry(BuildEntryKind::Building, spec.display_name.clone())
                    },
                    None => entry(BuildEntryKind::Building, pretty_identifier(ebp)),
                }
            }
            SimCommand::PlaceRadioBeacon { .. } => {
                entry(BuildEntryKind::Building, "Radio Beacon".to_string())
            }
            SimCommand::UseCommanderAbility { ability, .. } => {
                entry(BuildEntryKind::CallIn, ability.display_name().to_string())
            }
            SimCommand::UseRetailCommanderAbility { slot, .. }
            | SimCommand::UseDirectionalCommanderAbility { slot, .. }
            | SimCommand::CallOffMapDirectional { slot, .. } => {
                entry(BuildEntryKind::CallIn, retail_slot(*slot))
            }
            SimCommand::CallInEmergencyEngineers => BuildOrderEntry {
                role: Some(SquadRole::Pioneer),
                ..entry(BuildEntryKind::CallIn, "Emergency Engineers".to_string())
            },
            SimCommand::ResearchUpgrade { upgrade } => entry(
                BuildEntryKind::Research,
                upgrade.label(faction).to_string(),
            ),
            SimCommand::ResearchFactionTech { tech } => {
                entry(BuildEntryKind::Research, tech.label().to_string())
            }
            SimCommand::ResearchBuildingTech { tech } => {
                entry(BuildEntryKind::Research, tech.label().to_string())
            }
            SimCommand::UpgradeSquad { upgrade, .. } => {
                entry(BuildEntryKind::Upgrade, upgrade.label().to_string())
            }
            SimCommand::UpgradeSquadCommander { upgrade, .. } => {
                entry(BuildEntryKind::Upgrade, upgrade.label().to_string())
            }
            SimCommand::PurchaseSquadKitUpgrade { upgrade_stem, .. } => {
                entry(BuildEntryKind::Upgrade, pretty_identifier(upgrade_stem))
            }
            SimCommand::UpgradeBunker { upgrade, .. } => entry(
                BuildEntryKind::Upgrade,
                format!("Bunker {}", pretty_identifier(&format!("{upgrade:?}"))),
            ),
            SimCommand::UpgradeForwardAssembly { upgrade, .. } => entry(
                BuildEntryKind::Upgrade,
                pretty_identifier(&format!("{upgrade:?}")),
            ),
            SimCommand::FortifyEmplacement { .. } => {
                entry(BuildEntryKind::Upgrade, "Fortify Emplacement".to_string())
            }
            _ => return None,
        })
    }

    /// The unit a `Produce*` command just put on the end of one of the player's queues.
    fn m77_queued_unit_entry(
        &self,
        player_id: PlayerId,
        books: &CommandBooks,
    ) -> Option<BuildOrderEntry> {
        let faction = self.players.get(player_id as usize)?.faction;
        let building = self.buildings.iter().find(|b| {
            b.owner == player_id
                && b.production_queue.len()
                    > books
                        .queues
                        .iter()
                        .find(|(id, _)| *id == b.id)
                        .map_or(0, |(_, n)| *n)
        })?;
        let item = building.production_queue.last()?;
        let bp = if let Some(unit) = item.retail_sbps.as_deref().and_then(crate::roster_unit) {
            self.stats.roster_blueprint(unit)
        } else if let Some(v) = item.variant {
            crate::variant_blueprint(&self.stats, v)
        } else {
            self.stats.get_for_faction(faction, item.role).clone()
        };
        Some(BuildOrderEntry {
            kind: BuildEntryKind::Unit,
            name: bp.display_name.clone(),
            icon_key: bp.retail_squad.clone(),
            role: Some(bp.role),
            is_mortar: bp.weapon.is_mortar,
            ..BuildOrderEntry::default()
        })
    }

    /// Every tick: the bank and territory sums; once a second, cutoffs and veterans.
    pub(crate) fn m77_step_match_analytics(&mut self) {
        self.step_coach_log();
        let total_points = self.points.len();
        let mut team_points = [0u32; 2];
        for pt in &self.points {
            if let Some(team) = pt.owner_team
                && (team as usize) < team_points.len()
            {
                team_points[team as usize] += 1;
            }
        }
        for (i, player) in self.players.iter().enumerate() {
            let Some(stats) = self.match_stats.players.get_mut(i) else {
                continue;
            };
            let bank = [
                player.resources.manpower,
                player.resources.munitions,
                player.resources.fuel,
            ];
            if stats.float_ticks == 0 {
                // The opening bank: what is there now, plus what orders on the first tick
                // spent, less the first tick's income.
                let spent = [stats.manpower_spent, stats.munitions_spent, stats.fuel_spent];
                let gathered = [
                    stats.manpower_gathered,
                    stats.munitions_gathered,
                    stats.fuel_gathered,
                ];
                stats.start_bank =
                    std::array::from_fn(|k| (bank[k] + spent[k] - gathered[k]).max(0.0));
            }
            for (sum, value) in stats.float_sum.iter_mut().zip(bank) {
                *sum += f64::from(value.max(0.0));
            }
            stats.float_ticks += 1;
            if total_points > 0 {
                let held = team_points.get(player.team as usize).copied().unwrap_or(0);
                stats.territory_share_sum += f64::from(held) / total_points as f64;
            }
        }
        if !self.tick.is_multiple_of(u64::from(SIM_TICK_HZ)) {
            return;
        }
        self.m77_count_cutoffs();
        self.m77_update_veterans();
    }

    /// A team holds a cutoff while an enemy-owned point is out of its owner's supply.
    fn m77_count_cutoffs(&mut self) {
        if self.map.territory.is_none() {
            return;
        }
        let mut cutting = [false; 2];
        for pt in &self.points {
            if let Some(owner) = pt.owner_team
                && (owner as usize) < 2
                && !self.point_in_team_supply(owner, pt.x, pt.z)
            {
                cutting[1 - owner as usize] = true;
            }
        }
        for (i, player) in self.players.iter().enumerate() {
            if cutting.get(player.team as usize).copied().unwrap_or(false)
                && let Some(stats) = self.match_stats.players.get_mut(i)
            {
                stats.cutoff_secs = stats.cutoff_secs.saturating_add(1);
            }
        }
    }

    /// The longest-lived squad with veterancy, per player.
    fn m77_update_veterans(&mut self) {
        let tick = self.tick;
        for stats in &mut self.match_stats.players {
            if let Some(rec) = stats.longest_veteran.as_mut()
                && rec.alive
                && self
                    .squads
                    .get(&rec.squad_id)
                    .is_none_or(|s| s.models == 0)
            {
                rec.alive = false;
            }
        }
        for sq in self.squads.values() {
            if sq.vet_level == 0 || sq.models == 0 {
                continue;
            }
            let born = self.match_stats.squad_born.get(&sq.id).copied().unwrap_or(0);
            let lifetime = tick.saturating_sub(born);
            let Some(stats) = self.match_stats.players.get_mut(sq.owner as usize) else {
                continue;
            };
            let better = stats.longest_veteran.as_ref().is_none_or(|rec| {
                rec.squad_id == sq.id || lifetime > rec.lifetime_ticks
            });
            if better {
                stats.longest_veteran = Some(VeteranSquadRecord {
                    squad_id: sq.id,
                    name: sq.display_name.clone(),
                    role: Some(sq.role),
                    is_mortar: sq.weapon.is_mortar,
                    vet_level: sq.vet_level,
                    lifetime_ticks: lifetime,
                    alive: true,
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The AI Coach: what happened when, and the lines it makes of it
// ---------------------------------------------------------------------------------------

/// Manpower in the bank above which it counts as idle.
pub const COACH_FLOAT_MP: f32 = 650.0;
/// Population that must be free for idle manpower to be a mistake: one more squad.
const COACH_FLOAT_POP: u32 = 8;
/// What a line squad costs, more or less, in every army (manpower).
const COACH_SQUAD_MP: f32 = 280.0;
/// Idle manpower shorter than this is saving for something, not floating (s).
const COACH_FLOAT_MIN_SECS: u64 = 45;
/// A break this short does not end a span (s): one squad bought, one flag contested.
const COACH_SPAN_GAP_SECS: u64 = 10;
/// Tickets a hold of the victory points must drain to be a turning point.
const COACH_MIN_SWING: i32 = 15;
/// Enemy armor this far ahead of the first anti-tank unit is worth a line (s).
const COACH_AT_LATE_SECS: u64 = 30;
/// The coach never says more than this, nor less than [`COACH_MIN_LINES`].
pub const COACH_MAX_LINES: usize = 6;
pub const COACH_MIN_LINES: usize = 3;

/// A squad or vehicle lost for good.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SquadLoss {
    pub tick: u64,
    pub owner: PlayerId,
    pub name: String,
    pub role: SquadRole,
    pub vet_level: u8,
    pub cost_mp: f32,
    pub cost_fuel: f32,
    /// Who finished it, when the scorecard credited somebody.
    pub killer: Option<SquadKiller>,
}

impl SquadLoss {
    /// What the loss weighs: its price (fuel is scarcer, as on the army value graph), more
    /// for a veteran.
    fn weight(&self) -> f32 {
        (self.cost_mp + 2.5 * self.cost_fuel) * (1.0 + 0.2 * f32::from(self.vet_level))
    }

    /// `Vet 2 Grenadiers (320 MP)`.
    fn label(&self) -> String {
        let vet = match self.vet_level {
            0 => String::new(),
            v => format!("Vet {v} "),
        };
        let fuel = match self.cost_fuel.round() {
            f if f >= 1.0 => format!(" / {f:.0} fuel"),
            _ => String::new(),
        };
        format!("{vet}{} ({:.0} MP{fuel})", self.name, self.cost_mp)
    }
}

/// The enemy unit type that finished a squad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SquadKiller {
    pub player: PlayerId,
    pub name: String,
    pub role: SquadRole,
    pub is_mortar: bool,
}

/// The first unit of a kind a player fielded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirstFielded {
    pub tick: u64,
    pub name: String,
}

/// Manpower lay idle while there was population room for another squad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FloatSpan {
    pub player: PlayerId,
    pub from: u64,
    /// Last second it was still so.
    pub to: u64,
    /// The least manpower in the bank during it.
    pub low: f32,
}

/// One team held more victory points than the other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VpHold {
    pub team: TeamId,
    pub from: u64,
    /// Last second it was still so.
    pub to: u64,
    /// The most victory points it held during it.
    pub held: u32,
    pub total: u32,
    /// Tickets of the other team when it began, and when last seen.
    pub tickets: (i32, i32),
}

impl VpHold {
    pub fn drained(&self) -> i32 {
        (self.tickets.0 - self.tickets.1).max(0)
    }
}

/// A squad as the log last saw it alive.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Watched {
    owner: PlayerId,
    name: String,
    role: SquadRole,
    vet_level: u8,
    cost_mp: f32,
    cost_fuel: f32,
}

/// The match as the AI Coach remembers it. Written by the sim, read by the scorecard.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CoachLog {
    /// Oldest first.
    pub losses: Vec<SquadLoss>,
    pub floats: Vec<FloatSpan>,
    pub holds: Vec<VpHold>,
    /// First medium or heavy vehicle by player.
    pub first_armor: BTreeMap<PlayerId, FirstFielded>,
    /// First anti-tank gun, tank destroyer, or own tank by player.
    pub first_answer: BTreeMap<PlayerId, FirstFielded>,
    watched: BTreeMap<SquadId, Watched>,
    /// `squads_lost` and the wipes of each unit type, as of the last tick, by player.
    lost_seen: Vec<u32>,
    wipes_seen: Vec<BTreeMap<String, u32>>,
}

fn is_medium_or_heavier(name: &str, role: SquadRole) -> bool {
    matches!(
        VehicleClass::classify(name, role),
        Some(VehicleClass::Medium | VehicleClass::Heavy)
    )
}

impl SimWorld {
    /// What the AI Coach has written down so far.
    pub fn coach_log(&self) -> &CoachLog {
        &self.m40.coach
    }

    fn step_coach_log(&mut self) {
        // Out of `self` for the step, so the log can read the world while it writes.
        let mut log = std::mem::take(&mut self.m40.coach);
        self.coach_note_losses(&mut log);
        self.coach_watch_squads(&mut log);
        if self.tick.is_multiple_of(u64::from(SIM_TICK_HZ)) {
            self.coach_note_floats(&mut log);
            self.coach_note_holds(&mut log);
        }
        self.m40.coach = log;
    }

    fn coach_note_losses(&self, log: &mut CoachLog) {
        log.lost_seen.resize(self.players.len(), 0);
        log.wipes_seen.resize(self.players.len(), BTreeMap::new());
        let mut fresh = false;
        for (i, player) in self.players.iter().enumerate() {
            let lost = player.squads_lost.saturating_sub(log.lost_seen[i]);
            log.lost_seen[i] = player.squads_lost;
            if lost == 0 {
                continue;
            }
            fresh = true;
            let gone: Vec<SquadId> = log
                .watched
                .iter()
                .filter(|(id, w)| w.owner == player.id && !self.squads.contains_key(id))
                .map(|(id, _)| *id)
                .take(lost as usize)
                .collect();
            for id in gone {
                let Some(w) = log.watched.remove(&id) else {
                    continue;
                };
                log.losses.push(SquadLoss {
                    tick: self.tick,
                    owner: w.owner,
                    killer: self.coach_killer(&w, &log.wipes_seen),
                    name: w.name,
                    role: w.role,
                    vet_level: w.vet_level,
                    cost_mp: w.cost_mp,
                    cost_fuel: w.cost_fuel,
                });
            }
        }
        // A squad's last man can fall some ticks before it is counted as lost, so the wipes
        // are forgotten only once a loss was put down to them.
        if fresh {
            for (seen, stats) in log.wipes_seen.iter_mut().zip(&self.match_stats.players) {
                for (name, unit) in stats.unit_stats.iter().filter(|(_, u)| u.wipes > 0) {
                    if seen.get(name) != Some(&unit.wipes) {
                        seen.insert(name.clone(), unit.wipes);
                    }
                }
            }
        }
    }

    /// The enemy unit type whose wipes rose since the last loss; of several, the one that
    /// has hurt this kind of squad the most.
    fn coach_killer(
        &self,
        victim: &Watched,
        wipes_seen: &[BTreeMap<String, u32>],
    ) -> Option<SquadKiller> {
        let team = self.player_team(victim.owner);
        let hurt = self
            .match_stats
            .players
            .get(victim.owner as usize)
            .and_then(|s| s.unit_stats.get(&victim.name))
            .map(|u| &u.damage_from);
        let mut best: Option<(f32, SquadKiller)> = None;
        for player in self.players.iter().filter(|p| p.team != team) {
            let i = player.id as usize;
            let (Some(stats), Some(seen)) = (self.match_stats.players.get(i), wipes_seen.get(i))
            else {
                continue;
            };
            for unit in stats.unit_stats.values() {
                if unit.wipes <= seen.get(&unit.unit_name).copied().unwrap_or(0) {
                    continue;
                }
                let dealt = hurt
                    .and_then(|h| h.get(&unit.unit_name))
                    .copied()
                    .unwrap_or(0.0);
                if best.as_ref().is_none_or(|(most, _)| dealt > *most) {
                    best = Some((
                        dealt,
                        SquadKiller {
                            player: player.id,
                            name: unit.unit_name.clone(),
                            role: unit.role,
                            is_mortar: unit.is_mortar,
                        },
                    ));
                }
            }
        }
        best.map(|(_, killer)| killer)
    }

    fn coach_watch_squads(&self, log: &mut CoachLog) {
        // Merged or handed-back squads leave without a loss.
        if log.watched.len() > self.squads.len()
            || log.watched.keys().any(|id| !self.squads.contains_key(id))
        {
            log.watched.retain(|id, _| self.squads.contains_key(id));
        }
        for (id, sq) in &self.squads {
            if sq.models == 0 {
                continue;
            }
            if let Some(w) = log.watched.get_mut(id) {
                w.owner = sq.owner;
                w.vet_level = sq.vet_level;
                continue;
            }
            log.watched.insert(
                *id,
                Watched {
                    owner: sq.owner,
                    name: sq.display_name.clone(),
                    role: sq.role,
                    vet_level: sq.vet_level,
                    cost_mp: sq.cost_mp,
                    cost_fuel: sq.cost_fuel,
                },
            );
            let first = || FirstFielded {
                tick: self.tick,
                name: sq.display_name.clone(),
            };
            let tank = is_medium_or_heavier(&sq.display_name, sq.role);
            if tank {
                log.first_armor.entry(sq.owner).or_insert_with(first);
            }
            if tank || matches!(sq.role, SquadRole::AtGun | SquadRole::TankDestroyer) {
                log.first_answer.entry(sq.owner).or_insert_with(first);
            }
        }
    }

    fn coach_note_floats(&self, log: &mut CoachLog) {
        for p in &self.players {
            let mp = p.resources.manpower;
            if mp <= COACH_FLOAT_MP || p.popcap_used + COACH_FLOAT_POP > p.popcap_max {
                continue;
            }
            let open = log.floats.iter_mut().rev().find(|f| f.player == p.id);
            match open.filter(|f| self.tick <= f.to + COACH_SPAN_GAP_SECS * u64::from(SIM_TICK_HZ))
            {
                Some(span) => {
                    span.to = self.tick;
                    span.low = span.low.min(mp);
                }
                None => log.floats.push(FloatSpan {
                    player: p.id,
                    from: self.tick,
                    to: self.tick,
                    low: mp,
                }),
            }
        }
    }

    fn coach_note_holds(&self, log: &mut CoachLog) {
        let mut held = [0u32; 2];
        let mut total = 0;
        for pt in self.points.iter().filter(|p| p.kind == PointKind::Victory) {
            total += 1;
            if let Some(n) = pt.owner_team.and_then(|t| held.get_mut(t as usize)) {
                *n += 1;
            }
        }
        let team: TeamId = match held[0].cmp(&held[1]) {
            std::cmp::Ordering::Greater => 0,
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => return,
        };
        let count = held[team as usize];
        let tickets = self.team_vp[1 - team as usize];
        let gap = COACH_SPAN_GAP_SECS * u64::from(SIM_TICK_HZ);
        match log
            .holds
            .last_mut()
            .filter(|h| h.team == team && self.tick <= h.to + gap)
        {
            Some(hold) => {
                hold.to = self.tick;
                hold.held = hold.held.max(count);
                hold.tickets.1 = tickets;
            }
            None => log.holds.push(VpHold {
                team,
                from: self.tick,
                to: self.tick,
                held: count,
                total,
                tickets: (tickets, tickets),
            }),
        }
    }
}

/// What a highlight is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CoachTopic {
    Loss,
    VictoryPoints,
    Floating,
    AntiTank,
    BestKill,
    Mvp,
    Summary,
}

/// One line of the AI Coach.
#[derive(Debug, Clone, PartialEq)]
pub struct CoachHighlight {
    pub topic: CoachTopic,
    pub tick: u64,
    /// The end of a span (`11:00-13:30`); `None` for a moment.
    pub until: Option<u64>,
    /// Something that went well.
    pub praise: bool,
    /// What happened.
    pub fact: String,
    /// What it cost or was worth, in the match's own numbers, or what stops the unit that did
    /// it. No line says what every player knows (PT-40: "take victory points").
    pub advice: String,
}

impl CoachHighlight {
    fn new(
        topic: CoachTopic,
        tick: u64,
        praise: bool,
        fact: String,
        advice: impl Into<String>,
    ) -> Self {
        Self {
            topic,
            tick,
            until: None,
            praise,
            fact,
            advice: advice.into(),
        }
    }

    /// `08:42`, or `11:00-13:30` for a span.
    pub fn when(&self) -> String {
        match self.until {
            Some(until) => format!("{}-{}", clock(self.tick), clock(until)),
            None => clock(self.tick),
        }
    }

    /// `08:42 - Lost Vet 2 Grenadiers (320 MP) to artillery; watch the red smoke ...`
    pub fn line(&self) -> String {
        format!("{} - {}; {}", self.when(), self.fact, self.advice)
    }
}

fn clock(tick: u64) -> String {
    let secs = tick / u64::from(SIM_TICK_HZ);
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// `3m 20s`, `2m`, `45s`.
fn span_text(ticks: u64) -> String {
    let secs = ticks / u64::from(SIM_TICK_HZ);
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s}s"),
        (m, 0) => format!("{m}m"),
        (m, s) => format!("{m}m {s:02}s"),
    }
}

/// How a squad died, and what stops the unit that killed it; `None` where only a platitude is
/// left to say.
fn cause_and_advice(loss: &SquadLoss) -> (String, Option<&'static str>) {
    let Some(killer) = &loss.killer else {
        return (String::new(), None);
    };
    let by = format!(" to {}", killer.name);
    if killer.is_mortar || matches!(killer.role, SquadRole::Mortar | SquadRole::RocketArtillery) {
        return (
            format!(" to artillery ({})", killer.name),
            Some(match killer.role {
                SquadRole::RocketArtillery => {
                    "a rocket salvo spreads round one spot; walk off it at the first launch."
                }
                _ => "the next shells fall on the same spot; walk the squad off it after the first.",
            }),
        );
    }
    let advice = if loss.role.is_vehicle() {
        match killer.role {
            SquadRole::AtGun => Some("scout the gun with infantry and come from outside its arc."),
            SquadRole::TankDestroyer | SquadRole::LightTank | SquadRole::AssaultGun => None,
            _ => Some("handheld anti-tank weapons and snares need a squad in front of the hull."),
        }
    } else {
        match killer.role {
            SquadRole::MachineGun => Some("smoke the gun or come from outside its arc."),
            SquadRole::Sniper => Some("a scout car or a sniper of your own hunts it down."),
            r if r.is_vehicle() => Some("a snare or an AT gun beside the squad stops that vehicle."),
            _ => None,
        }
    };
    (by, advice)
}

/// `1 squad`, `4 squads`.
fn squads_text(n: usize) -> String {
    format!("{n} squad{}", if n == 1 { "" } else { "s" })
}

/// `part` of `whole` in whole percent.
fn percent(part: f32, whole: f32) -> f32 {
    if whole <= 0.0 { 0.0 } else { (part / whole * 100.0).clamp(0.0, 100.0) }
}

impl SimWorld {
    /// Three to six turning points of the match for `player`, by time, the best unit last.
    /// Read from the recorded match only: the same match gives the same lines everywhere.
    pub fn coach_highlights(&self, player: PlayerId) -> Vec<CoachHighlight> {
        let Some(me) = self.players.get(player as usize) else {
            return Vec::new();
        };
        let Some(stats) = self.match_stats.players.get(player as usize) else {
            return Vec::new();
        };
        if self.tick == 0 {
            return Vec::new();
        }
        let log = self.coach_log();
        // Best first: what does not fit falls off the end.
        let mut lines: Vec<CoachHighlight> = Vec::new();

        let mvp = stats
            .unit_stats
            .values()
            .filter(|u| u.total_damage() > 0.0 || u.kills > 0)
            .max_by(|a, b| {
                (a.mvp_score().total_cmp(&b.mvp_score())).then(b.unit_name.cmp(&a.unit_name))
            });
        if let Some(unit) = mvp {
            let fact = format!(
                "Your MVP: {}, {:.0} damage and {} kills",
                unit.unit_name,
                unit.total_damage(),
                unit.kills
            );
            let all: f32 = stats.unit_stats.values().map(|u| u.total_damage()).sum();
            let advice = format!(
                "that is {:.0}% of all the damage your army did.",
                percent(unit.total_damage(), all)
            );
            lines.push(CoachHighlight::new(CoachTopic::Mvp, self.tick, true, fact, advice));
        }

        let mut lost: Vec<&SquadLoss> = log.losses.iter().filter(|l| l.owner == player).collect();
        lost.sort_by(|a, b| b.weight().total_cmp(&a.weight()).then(a.tick.cmp(&b.tick)));
        let (gone, gone_mp) = (lost.len(), lost.iter().map(|l| l.cost_mp).sum::<f32>());
        let losses: Vec<CoachHighlight> = lost
            .iter()
            .take(2)
            .map(|loss| {
                let (cause, advice) = cause_and_advice(loss);
                let fact = format!("Lost {}{cause}", loss.label());
                let advice = advice.map_or_else(
                    || match gone {
                        1 => "it is the only squad you lost.".to_string(),
                        _ => format!("one of {gone} squads lost, {gone_mp:.0} manpower in all."),
                    },
                    str::to_string,
                );
                CoachHighlight::new(CoachTopic::Loss, loss.tick, false, fact, advice)
            })
            .collect();
        lines.extend(losses.first().cloned());

        let drains = matches!(self.rules.victory_mode, VictoryMode::VictoryPoints(_));
        let swing = |ours: bool| {
            let hold = log
                .holds
                .iter()
                .filter(|h| drains && (h.team == me.team) == ours)
                .max_by(|a, b| a.drained().cmp(&b.drained()).then(b.from.cmp(&a.from)))
                .filter(|h| h.drained() >= COACH_MIN_SWING)?;
            let (who, sign, loser) = if ours {
                ("Your team", '+', 1 - me.team)
            } else {
                ("Enemy", '-', me.team)
            };
            let start = match self.rules.victory_mode {
                VictoryMode::VictoryPoints(n) => n as i32,
                VictoryMode::Annihilation => 0,
            };
            let lost = (start - self.team_vp[usize::from(loser.min(1))]).max(hold.drained());
            let share = percent(hold.drained() as f32, lost as f32);
            let whose = if ours { "they" } else { "you" };
            let all = if hold.held == hold.total { "every point" } else { "the majority" };
            let advice =
                format!("with {all} in one hand went {share:.0}% of the {lost} VPs {whose} lost.");
            let mut line = CoachHighlight::new(
                CoachTopic::VictoryPoints,
                hold.from,
                ours,
                format!(
                    "{who} held {}/{} VPs for {} ({sign}{} VP swing)",
                    hold.held,
                    hold.total,
                    span_text(hold.to - hold.from),
                    hold.drained()
                ),
                advice,
            );
            line.until = Some(hold.to);
            Some(line)
        };
        lines.extend(swing(false));

        let idle = log
            .floats
            .iter()
            .filter(|f| f.player == player)
            .max_by(|a, b| (a.to - a.from).cmp(&(b.to - b.from)).then(b.from.cmp(&a.from)))
            .filter(|f| f.to - f.from >= COACH_FLOAT_MIN_SECS * u64::from(SIM_TICK_HZ));
        if let Some(f) = idle {
            let mut line = CoachHighlight::new(
                CoachTopic::Floating,
                f.from,
                false,
                format!("Floated over {COACH_FLOAT_MP:.0} manpower with population to spare"),
                format!(
                    "for {} at least {:.0} manpower lay idle, the price of {}.",
                    span_text(f.to - f.from),
                    f.low,
                    squads_text((f.low / COACH_SQUAD_MP) as usize)
                ),
            );
            line.until = Some(f.to);
            lines.push(line);
        }

        lines.extend(self.coach_anti_tank(player));

        let kill = log
            .losses
            .iter()
            .filter(|l| l.killer.as_ref().is_some_and(|k| k.player == player))
            .max_by(|a, b| a.weight().total_cmp(&b.weight()).then(b.tick.cmp(&a.tick)));
        if let Some((loss, killer)) = kill.and_then(|l| Some((l, l.killer.as_ref()?))) {
            let fact = format!("Your {} took out {}", killer.name, loss.label());
            let mine = (log.losses.iter())
                .filter(|l| l.killer.as_ref().is_some_and(|k| k.player == player));
            let (n, mp) = mine.fold((0, 0.0), |(n, mp), l| (n + 1, mp + l.cost_mp));
            let advice = match n {
                1 => "it is the one squad your units finished off.".to_string(),
                _ => format!("the dearest of {n} squads you finished off, {mp:.0} manpower in all."),
            };
            lines.push(CoachHighlight::new(CoachTopic::BestKill, loss.tick, true, fact, advice));
        }
        lines.extend(swing(true));
        lines.extend(losses.into_iter().nth(1));
        lines.extend(self.coach_summary(player));
        // The summary only fills up a quiet match.
        let told = lines.iter().filter(|l| l.topic != CoachTopic::Summary).count();
        lines.truncate(told.clamp(COACH_MIN_LINES, COACH_MAX_LINES));
        lines.sort_by_key(|l| (l.topic >= CoachTopic::Mvp, l.tick, l.topic));
        lines
    }

    /// Enemy armor that came well before the player's first answer to it.
    fn coach_anti_tank(&self, player: PlayerId) -> Option<CoachHighlight> {
        let log = self.coach_log();
        let team = self.player_team(player);
        let (_, armor) = log
            .first_armor
            .iter()
            .filter(|(p, _)| self.player_team(**p) != team)
            .min_by_key(|(p, a)| (a.tick, **p))?;
        let hz = u64::from(SIM_TICK_HZ);
        let answer = log.first_answer.get(&player);
        let late = answer.map_or(self.tick, |a| a.tick).saturating_sub(armor.tick);
        if late < COACH_AT_LATE_SECS * hz {
            return None;
        }
        let fact = match answer {
            Some(a) => format!(
                "Enemy {} arrived {} before your first {}",
                armor.name,
                span_text(late),
                a.name
            ),
            None => format!("Enemy {} arrived and you never fielded an AT unit", armor.name),
        };
        let advice = format!(
            "for {} you had no anti-tank gun, tank destroyer or tank against it.",
            span_text(late)
        );
        Some(CoachHighlight::new(CoachTopic::AntiTank, armor.tick, false, fact, advice))
    }

    /// Lines any match has, the most telling first.
    fn coach_summary(&self, player: PlayerId) -> Vec<CoachHighlight> {
        let Some(stats) = self.match_stats.players.get(player as usize) else {
            return Vec::new();
        };
        let line = |praise, fact: String, advice: String| {
            CoachHighlight::new(CoachTopic::Summary, self.tick, praise, fact, advice)
        };
        let land = stats.territory_pct();
        let mut out = vec![line(
            land >= 50.0,
            format!("Your side held {land:.0}% of the map on average"),
            format!("you took {} points and lost {}.", stats.captures, stats.points_lost),
        )];
        let lost = self.coach_log().losses.iter().filter(|l| l.owner == player).count();
        if lost == 0 {
            out.push(line(
                true,
                "You did not lose a single squad".to_string(),
                format!("your squads earned {} veterancy stars.", stats.vet_stars_earned),
            ));
        }
        let share = stats.spending_efficiency_pct();
        let bank = self.players.get(player as usize).map(|p| p.resources.clone()).unwrap_or_default();
        out.push(line(
            share >= 85.0,
            format!("You spent {share:.0}% of your resources"),
            format!(
                "left in the bank: {:.0} manpower, {:.0} munitions, {:.0} fuel.",
                bank.manpower, bank.munitions, bank.fuel
            ),
        ));
        out.push(line(
            stats.units_killed >= stats.units_lost,
            format!("{} kills for {} losses", stats.units_killed, stats.units_lost),
            format!("damage: {:.0} dealt, {:.0} taken.", stats.damage_dealt, stats.damage_taken),
        ));
        out
    }
}
