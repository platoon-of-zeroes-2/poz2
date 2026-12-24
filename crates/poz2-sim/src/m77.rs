//! Milestone 77: post-match analytics (BUG-434) and the Walk-in Trenches match rule
//! (BUG-439).
//!
//! * **Command books.** [`SimWorld::apply_command_now`] asks [`SimWorld::m77_before_command`]
//!   for the player's bank and production queues before the outermost command, and
//!   [`SimWorld::m77_after_command`] books what it spent (purchases, reinforcements,
//!   abilities; cancels refund) and, for a purchase, appends a [`BuildOrderEntry`] with
//!   the bank left right after it. Gifts to a teammate are not spending.
//! * **Per-tick analytics.** [`SimWorld::m77_step_match_analytics`] sums each player's bank
//!   (time-weighted float, the Float Score) and their team's share of the map's points
//!   every tick; once a second it counts cutoffs and the longest-lived veteran squad.
//! * **Walk-in trenches.** With [`crate::m40::MatchRules::walk_in_trenches`] on, an infantry
//!   squad that stops inside a finished, empty slit trench takes it as its fighting
//!   position: the centre snaps to the trench (its soldiers keep their places and walk
//!   into a line along the dug recess) and the fighting-position rule gives it Heavy cover
//!   all round. Off, nothing here runs.

use std::collections::BTreeSet;

use crate::protocol::{BuildEntryKind, BuildOrderEntry, VeteranSquadRecord};
use crate::{FieldDefenseKind, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole};

/// What [`SimWorld::m77_before_command`] saw before an outermost command.
pub(crate) struct CommandBooks {
    /// `false` for a command another command issued (already booked by its parent).
    outer: bool,
    bank: [f32; 3],
    /// `(building id, queue length)` of the player's buildings.
    queues: Vec<(u32, usize)>,
}

/// Half the dug length of a slit trench (m) a squad's centre may stand along, and how far
/// either side of its line.
pub const WALK_IN_HALF_LEN_M: f32 = 4.5;
pub const WALK_IN_SIDE_M: f32 = 2.0;
/// Soldiers stand at most this far apart along the trench (m).
pub const WALK_IN_SPACING_M: f32 = 1.15;
/// The dug recess the soldiers share (m): 7 men fill it.
pub const WALK_IN_LINE_M: f32 = 7.0;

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
            SimCommand::BuildStructure { kind, .. } | SimCommand::DeploySwsTruck { kind, .. } => {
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

    /// Squads settled in a slit trench under the Walk-in Trenches rule (empty when off).
    pub(crate) fn m77_trench_seated(&self) -> BTreeSet<SquadId> {
        if !self.rules.walk_in_trenches {
            return BTreeSet::new();
        }
        self.m42
            .fighting_positions
            .iter()
            .filter(|(did, sid)| {
                crate::m75::is_slit_trench(self, **did)
                    && self.in_fighting_position(**sid)
                    && self.squads.get(sid).is_some_and(walk_in_idle)
            })
            .map(|(_, sid)| *sid)
            .collect()
    }

    /// Whether `sq` may walk into a slit trench (the trench `hold_ext`: infantry and
    /// machine-gun teams).
    fn m77_walk_in_taker(sq: &crate::Squad) -> bool {
        sq.models > 0
            && !sq.retreating
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
            && sq.role.is_infantry()
            && (!sq.role.is_team_weapon() || sq.role == SquadRole::MachineGun)
    }

    /// BUG-439: seat squads that stopped inside empty trenches, then settle every seated
    /// squad's soldiers along its trench.
    pub(crate) fn m77_step_walk_in_trenches(&mut self) {
        if !self.rules.walk_in_trenches {
            return;
        }
        let trenches: Vec<(u32, f32, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::SlitTrench
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
            })
            .map(|d| (d.id, d.x, d.z, d.yaw))
            .collect();
        for &(did, dx, dz, yaw) in &trenches {
            let held = self
                .m42
                .fighting_positions
                .get(&did)
                .is_some_and(|sid| self.squads.get(sid).is_some_and(|s| s.models > 0));
            if held {
                continue;
            }
            let (ax, az) = crate::defense_axis(yaw);
            let (nx, nz) = crate::defense_normal(yaw);
            let taker = self
                .squads
                .values()
                .filter(|s| Self::m77_walk_in_taker(s) && walk_in_idle(s))
                .filter(|s| self.fighting_position_of(s.id).is_none())
                .find(|s| {
                    let (rx, rz) = (s.x - dx, s.z - dz);
                    (rx * ax + rz * az).abs() <= WALK_IN_HALF_LEN_M
                        && (rx * nx + rz * nz).abs() <= WALK_IN_SIDE_M
                })
                .map(|s| s.id);
            if let Some(sid) = taker {
                self.m42.fighting_positions.insert(did, sid);
            }
        }
        // Settle: the centre snaps onto the trench (each soldier keeps his place), and the
        // men walk into a line along the recess.
        let seated: Vec<(u32, SquadId)> = self
            .m42
            .fighting_positions
            .iter()
            .map(|(d, s)| (*d, *s))
            .collect();
        for (did, sid) in seated {
            let Some(&(_, dx, dz, yaw)) = trenches.iter().find(|t| t.0 == did) else {
                continue;
            };
            let Some(sq) = self.squads.get_mut(&sid) else {
                continue;
            };
            if !walk_in_idle(sq) || !Self::m77_walk_in_taker(sq) {
                continue;
            }
            let (ax, az) = crate::defense_axis(yaw);
            let (rx, rz) = (sq.x - dx, sq.z - dz);
            if (rx * ax + rz * az).abs() > WALK_IN_HALF_LEN_M + 0.5
                || (rx * crate::defense_normal(yaw).0 + rz * crate::defense_normal(yaw).1).abs()
                    > WALK_IN_SIDE_M + 0.5
            {
                continue;
            }
            let shift = (dx - sq.x, dz - sq.z);
            if shift.0.abs() > 1e-4 || shift.1.abs() > 1e-4 {
                sq.x = dx;
                sq.z = dz;
                for slot in &mut sq.slot_offsets {
                    slot.0 -= shift.0;
                    slot.1 -= shift.1;
                }
            }
            let goal = trench_line_offsets(sq.models as usize, yaw);
            crate::set_formation_goal(sq, goal);
        }
    }
}

/// A squad standing still of its own accord: no walk, no retreat.
fn walk_in_idle(sq: &crate::Squad) -> bool {
    sq.target_pos.is_none() && sq.waypoints.is_empty() && !sq.retreating
}

/// Offsets from a trench's centre that put `models` soldiers in a line along its recess,
/// a hand's width either side of the line in turn.
pub fn trench_line_offsets(models: usize, yaw: f32) -> Vec<(f32, f32)> {
    let (ax, az) = crate::defense_axis(yaw);
    let (nx, nz) = crate::defense_normal(yaw);
    let n = models.max(1);
    let spacing = (WALK_IN_LINE_M / n as f32).min(WALK_IN_SPACING_M);
    (0..models)
        .map(|i| {
            let t = (i as f32 - (n as f32 - 1.0) / 2.0) * spacing;
            let side = if i % 2 == 0 { 0.18 } else { -0.18 };
            (ax * t + nx * side, az * t + nz * side)
        })
        .collect()
}
