//! Conscripts merging into other squads.
//!
//! * **Conscript merge.** Merged Conscripts keep their own model, health and defensive
//!   stats (target size 1, armor 1) while shooting the receiving squad's weapons;
//!   reinforcements are the receiving squad's own soldiers ([`ModelOrigin`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{penetration_ratio, *, Squad};

/// Ground-click Conscript merge picks the closest eligible squad within this radius (m).
pub const MERGE_PICK_RADIUS_M: f32 = 8.0;

/// Whether `sq` is eligible to receive merging Conscripts: a friendly, below-strength foot
/// squad or team weapon that is not retreating. Retail `merge_ability_mp` excludes
/// vehicles, snipers, officers and partisans.
pub fn is_m26_merge_target(sq: &Squad) -> bool {
    if sq.role.is_vehicle() || sq.role == SquadRole::Sniper {
        return false;
    }
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    if [
        "officer",
        "commissar",
        "lieutenant",
        "captain",
        "major",
        "partisan",
        "commander",
    ]
    .iter()
    .any(|k| key.contains(k))
    {
        return false;
    }
    sq.models > 0 && sq.models < sq.max_models && !sq.retreating
}

impl SimWorld {
    // ---------------------------------------------------------------- 4. merge

    /// The Conscript Merge command-card ability: into `target_squad`, or the closest
    /// eligible friendly squad within [`MERGE_PICK_RADIUS_M`] of the clicked point.
    pub(crate) fn m26_merge_ability(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target: (f32, f32),
        target_squad: Option<SquadId>,
    ) -> bool {
        let pick = target_squad
            .filter(|t| *t != squad_id)
            .filter(|t| {
                self.squads
                    .get(t)
                    .is_some_and(|s| s.owner == player_id && is_m26_merge_target(s))
            })
            .or_else(|| self.closest_merge_target(player_id, squad_id, target));
        let Some(tid) = pick else {
            return false;
        };
        self.order_merge_into(player_id, squad_id, tid)
    }

    fn closest_merge_target(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
        (x, z): (f32, f32),
    ) -> Option<SquadId> {
        let r2 = MERGE_PICK_RADIUS_M * MERGE_PICK_RADIUS_M;
        self.squads
            .values()
            .filter(|s| s.id != squad_id && s.owner == player_id && is_m26_merge_target(s))
            .map(|s| (dist_sq(s.x, s.z, x, z), s.id))
            .filter(|(d, _)| *d <= r2)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    }

    /// Walk `squad_id` to `target` and merge into it ([`OrderKind::Merge`]).
    pub(crate) fn order_merge_into(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        target: SquadId,
    ) -> bool {
        if squad_id == target {
            return false;
        }
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id && s.models > 0 && !s.retreating && !s.role.is_vehicle()
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return false;
        };
        let Some((tx, tz)) = self
            .squads
            .get(&target)
            .filter(|t| t.owner == player_id && is_m26_merge_target(t))
            .map(|t| (t.x, t.z))
        else {
            return false;
        };
        self.release_garrison_for_order(player_id, squad_id);
        let path = self.nav.find_path_for(sx, sz, tx, tz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::Merge(target);
            sq.capturing_point = None;
            sq.desired_facing = None;
            sq.waypoints = if path.is_empty() {
                vec![(tx, tz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        true
    }
}

// ------------------------------------------------------------------ conscript merge

/// Where a soldier of a squad came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModelOrigin {
    /// The squad's own soldier (spawned, reinforced).
    #[default]
    Native,
    /// A Conscript merged in: keeps the Conscript model and defensive stats.
    MergedConscript,
}

/// Retail `base_conscript_soldier_mp` `health_ext/target_size`.
pub const CONSCRIPT_TARGET_SIZE: f32 = 1.0;
/// Retail `base_conscript_soldier_mp` `health_ext/armor`.
pub const CONSCRIPT_ARMOR: f32 = 1.0;

impl Squad {
    /// Origin of soldier `slot` (an index into [`Squad::model_hps`]).
    pub fn model_origin(&self, slot: usize) -> ModelOrigin {
        self.model_origins.get(slot).copied().unwrap_or_default()
    }

    /// Soldiers of this squad that are merged-in Conscripts.
    pub fn merged_conscript_count(&self) -> usize {
        self.model_origins
            .iter()
            .filter(|o| **o == ModelOrigin::MergedConscript)
            .count()
    }

    /// Keep [`Squad::model_origins`] slot for slot with [`Squad::model_hps`]: new soldiers
    /// (reinforcements) are native, and a squad with no merged soldier left drops the list.
    pub(crate) fn sync_model_origins(&mut self) {
        if self.model_origins.is_empty() {
            return;
        }
        self.model_origins
            .resize(self.model_hps.len(), ModelOrigin::Native);
        if !self.model_origins.contains(&ModelOrigin::MergedConscript) {
            self.model_origins.clear();
        }
    }

    /// Whether this is a Conscript squad (its soldiers merge as Conscripts).
    pub fn is_conscript_squad(&self) -> bool {
        let name = self.display_name.to_ascii_lowercase();
        let stem = self.retail_squad.to_ascii_lowercase();
        stem.contains("conscript") || (stem.is_empty() && name.contains("conscript"))
    }
}

/// Damage multiplier on a hit that lands on a merged Conscript instead of one of the
/// squad's own soldiers: the shot was rolled against the squad's target size and armor, so
/// scale it by the Conscript's odds over the squad's (`hit x penetration`).
pub fn merged_conscript_hit_mult(
    hit_chance: f32,
    size_mult: f32,
    pen: f32,
    squad_armor: f32,
) -> f32 {
    let squad_hit = hit_chance.clamp(0.0, 1.0);
    let squad_pen = penetration_ratio(pen, squad_armor);
    if squad_hit <= 0.0 || squad_pen <= 0.0 {
        return 1.0;
    }
    let conscript_hit =
        (hit_chance / size_mult.max(0.05) * CONSCRIPT_TARGET_SIZE.max(0.5)).clamp(0.0, 1.0);
    let conscript_pen = penetration_ratio(pen, CONSCRIPT_ARMOR);
    (conscript_hit * conscript_pen) / (squad_hit * squad_pen)
}
