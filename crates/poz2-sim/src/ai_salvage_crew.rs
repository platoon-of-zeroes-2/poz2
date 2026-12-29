//! Waste not: weapons on the ground, borrowed guns, and Conscripts for the ranks of others.
//!
//! * [`Rule::GrabWeapons`]: a handheld weapon in reach is picked up by whoever has a free hand,
//!   and a gun without a crew is manned.
//! * [`Rule::SkeletonCrew`]: a captured machine gun or mortar keeps the two or three men who
//!   took it until it is a veteran. The gun shoots as well with two as with six, and each man
//!   more costs what a rifleman costs. An anti-tank gun gets its crew: it cannot run.
//! * [`Rule::LateMerge`]: late in the match Conscripts, seven to a squad, fill up Guards, Shock
//!   Troops and gun crews where they fight, and are the ones who go home for cheap new men.

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near};
use crate::{ObservedSquad, PlayerObservation, SimCommand, SquadId, SquadRole};

/// A weapon is fetched from this near (m), with no enemy this near (m) to it.
const FETCH_M: f32 = 24.0;
const FETCH_CLEAR_M: f32 = 22.0;
/// A gun is manned from this near (m), by a squad of this many men, with no enemy this near.
const MAN_M: f32 = 32.0;
const MAN_MEN: u32 = 5;
const MAN_CLEAR_M: f32 = 28.0;
/// The army has a use for so many crewed weapons.
const GUNS: usize = 4;
/// A captured gun is served by so few until it is a veteran.
const SKELETON: u32 = 2;
/// Conscripts merge from this second of the match on ...
pub(crate) const LATE_SECS: u64 = 600;
/// ... from this near (m), if they are this many, into squads short of so many.
const MERGE_M: f32 = 28.0;
const MERGE_MEN: u32 = 4;
const SHORT_OF: u32 = 2;
/// One squad this near (m) to home gets its men there.
const HOME_M: f32 = 45.0;

impl AiM86 {
    /// Whether the crew of the captured gun `id` stays as small as it is.
    pub(crate) fn skeleton(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
        self.has(Rule::SkeletonCrew)
            && sq.role != SquadRole::AtGun
            && sq.models >= SKELETON
            && (obs.m85.m86.craft.borrowed.iter()).any(|b| b.squad == sq.id && b.vet == 0)
    }

    /// After every rule that orders replacements.
    pub(crate) fn keep_crews_small(&mut self, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
        let before = cmds.len();
        cmds.retain(|c| match c {
            SimCommand::Reinforce { squad_id } => {
                own(obs, *squad_id).is_none_or(|s| !self.skeleton(obs, s))
            }
            _ => true,
        });
        if cmds.len() != before {
            self.count(Rule::SkeletonCrew);
        }
    }

    pub(crate) fn grab_weapons(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let hands = |s: &ObservedSquad| {
            !s.in_combat && !s.garrisoned && s.suppression < 0.2 && s.hp_ratio > 0.4
        };
        let mut wanted: Vec<_> = obs.m85.m86.craft.loose.iter().collect();
        wanted.sort_by_key(|w| (!w.anti_tank, w.id));
        for w in wanted {
            let at = (w.x, w.z);
            let key = 100_000 + w.id;
            if !self.ready(Rule::GrabWeapons, key, obs.tick, 12)
                || enemy_near(obs, at, FETCH_CLEAR_M, 4)
            {
                continue;
            }
            let taker = (w.takers.iter())
                .filter_map(|id| own(obs, *id))
                .filter(|s| d.free(s) && hands(s) && s.role != SquadRole::Pioneer)
                .filter(|s| !obs.m80.capturing.iter().any(|c| c.squad == s.id))
                .map(|s| (dist((s.x, s.z), at), s.id))
                .filter(|s| s.0 <= FETCH_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if let Some((_, id)) = taker {
                d.order(
                    id,
                    SimCommand::PickupSlotItem {
                        squad_id: id,
                        item_id: w.id,
                    },
                );
                self.note(Rule::GrabWeapons, key, obs.tick);
            }
        }
        let crews = (obs.own_squads.iter())
            .filter(|s| s.role.is_team_weapon())
            .count();
        for w in &obs.abandoned_weapons {
            let at = (w.x, w.z);
            let key = 200_000 + w.id;
            if crews >= GUNS && w.role != SquadRole::AtGun
                || w.age_ticks < crate::combat::weapon_pickups::PICKUP_REACTION_TICKS
                || !self.ready(Rule::GrabWeapons, key, obs.tick, 12)
                || enemy_near(obs, at, MAN_CLEAR_M, 4)
            {
                continue;
            }
            let crew = (obs.own_squads.iter())
                .filter(|s| {
                    matches!(s.role, SquadRole::LineInfantry | SquadRole::Pioneer)
                        && (s.models >= MAN_MEN || s.role == SquadRole::Pioneer && s.models >= 3)
                        && d.free(s)
                        && hands(s)
                })
                .map(|s| (dist((s.x, s.z), at), s.id))
                .filter(|s| s.0 <= MAN_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if let Some((_, id)) = crew {
                d.order(
                    id,
                    SimCommand::RecrewWeapon {
                        squad_id: id,
                        drop_id: w.id,
                    },
                );
                self.note(Rule::GrabWeapons, key, obs.tick);
            }
        }
    }

    pub(crate) fn merge_ranks(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if obs.tick < LATE_SECS * SEC {
            return;
        }
        let men = &obs.m85.m86.craft.conscripts;
        let mut into: Vec<SquadId> = Vec::new();
        for id in men {
            let Some(sq) = own(obs, *id) else {
                continue;
            };
            if sq.models < MERGE_MEN
                || !d.free(sq)
                || sq.garrisoned
                || sq.suppression >= 0.5
                || !self.ready(Rule::LateMerge, sq.id, obs.tick, 20)
            {
                continue;
            }
            let here = (sq.x, sq.z);
            let short = (obs.own_squads.iter())
                .filter(|t| !men.contains(&t.id) && !into.contains(&t.id) && !t.retreating)
                .filter(|t| t.role == SquadRole::EliteInfantry || t.role.is_team_weapon())
                .filter(|t| t.max_models.saturating_sub(t.models) >= SHORT_OF)
                .filter(|t| !t.garrisoned && !self.skeleton(obs, t))
                .filter(|t| dist((t.x, t.z), obs.hq) > HOME_M)
                .map(|t| (dist(here, (t.x, t.z)), t.id))
                .filter(|t| t.0 <= MERGE_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if let Some((_, target)) = short {
                d.order(
                    sq.id,
                    SimCommand::Merge {
                        squad_id: sq.id,
                        target_squad_id: target,
                    },
                );
                into.push(target);
                self.note(Rule::LateMerge, sq.id, obs.tick);
            }
        }
    }
}
