//! Camouflage that needs cover, and which units may leave it for a moment.
//!
//! Every retail squad with camouflage of its own carries an `always_on` ability that switches
//! it by the cover the squad stands in. They come in two kinds:
//!
//! * **Strictly in cover.** `requirement_action` over `required_in_cover` *adds* the
//!   camouflage: it is there while the squad is in light or heavy cover (a crater counts) and
//!   gone the moment it is not. Goliath (`goliath_in_cover_auto_camouflage_mp`), Jäger Light
//!   Infantry (`jaeger_light_infantry_camo`) and Fallschirmjäger (`fallschrimjaeger_camo` from
//!   the second rank on, `falls_stationary_camouflage_mp`, standing still, before it).
//! * **With a grace.** The camouflage is always there and a `delay` of 2 s (snipers, partisans)
//!   or 3 s (Commandos, Stormtroopers) out of cover takes it away: they slip from one piece of
//!   cover to the next unseen.
//!
//! Neither asks a squad to stand still, and both are off while it has been in combat within
//! the last three or four seconds (`in_combat_since`). A house is none of the cover types they
//! name: a garrison is not camouflaged.
//!
//! Pathfinders ([`super::camouflage::pathfinder_camouflaged_now`]), vehicles with a camouflage
//! order and squads under a bought camouflage have rules of their own.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use super::camouflage::{pathfinder_camo_applies, pathfinder_camouflaged_now};
use crate::{CoverLevel, SIM_TICK_HZ, SimWorld, Squad, SquadId, SquadRole, is_commando_squad};

/// The Goliath's squad.
pub const GOLIATH: &str = "goliath_mp";
/// `detect_specific_camouflage_radius` a minesweeper adds against `camouflage_type` `tp_mine`
/// (m): the Goliath's. Men without one find it within its own `detection_radius`, 10 m, and
/// eyes made for camouflaged soldiers (`tp_global`) no sooner.
pub const SWEEPER_MINE_DETECTION_M: f32 = 25.0;

/// When a squad's own camouflage holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverCamo {
    /// Out of combat this long (s).
    pub calm_secs: f32,
    /// How long it lasts after the squad left cover (s).
    pub grace_secs: f32,
    /// Only while the squad stands still.
    pub still: bool,
}

const fn strict(calm_secs: f32) -> CoverCamo {
    CoverCamo { calm_secs, grace_secs: 0.0, still: false }
}

const fn grace(grace_secs: f32, calm_secs: f32) -> CoverCamo {
    CoverCamo { calm_secs, grace_secs, still: false }
}

/// `sniper_delayed_cover_auto_camouflage_mp`; the Axis and British snipers' differ by a second.
const SOVIET_SNIPER: CoverCamo = grace(2.0, 4.0);
const SNIPER: CoverCamo = grace(2.0, 3.0);
/// `commando_infiltration_camouflage_mp`, `stormtrooper_in_cover_auto_camouflage_mp`.
const COMMANDO: CoverCamo = grace(3.0, 4.0);
/// `fallschrimjaeger_camo` `required_squad_veterancy`.
const FALLSCHIRMJAEGER_VET: u8 = 2;

/// The always-on camouflage of `sq`, if its squad has one.
pub fn cover_camo(sq: &Squad) -> Option<CoverCamo> {
    Some(match sq.retail_squad.as_str() {
        GOLIATH => strict(3.0),
        "jaeger_light_infantry_recon_squad_mp" => strict(4.0),
        "fallschirmjager_squad_mp" => {
            CoverCamo { still: sq.vet_level < FALLSCHIRMJAEGER_VET, ..strict(4.0) }
        }
        "sniper_team_mp" | "partisans_squad_mp" | "partisans_smg_mp"
        | "partisans_panzerschreck_mp" => SOVIET_SNIPER,
        "stormtrooper_squad_mp" => COMMANDO,
        _ if sq.role == SquadRole::Sniper => SNIPER,
        _ if is_commando_squad(sq) => COMMANDO,
        _ => return None,
    })
}

fn ticks(secs: f32) -> u64 {
    (secs * SIM_TICK_HZ as f32).round() as u64
}

impl SimWorld {
    /// Who is camouflaged this tick by the cover it stands in.
    pub(crate) fn step_cover_camouflage(&mut self) {
        let tick = self.tick;
        let mut hidden: Vec<(SquadId, bool)> = Vec::with_capacity(self.squads.len());
        for sq in self.squads.values() {
            let active = sq.models > 0 && !sq.retreating && sq.boarded_in.is_none();
            if active && pathfinder_camo_applies(sq) {
                // BUG-262: retail `pathfinder_in_cover_stationary_camouflage_mp`.
                let now = sq.stealth_reveal_ticks == 0 && pathfinder_camouflaged_now(sq, tick);
                hidden.push((sq.id, now));
                continue;
            }
            // A Kübelwagen or Luchs hides by its order ([`SimWorld::step_vehicle_camo`]).
            if sq.role.is_vehicle() && (sq.is_kubelwagen() || sq.is_luchs()) {
                continue;
            }
            let Some(rule) = cover_camo(sq).filter(|_| active && sq.garrisoned_in.is_none()) else {
                hidden.push((sq.id, false));
                continue;
            };
            let cover = if sq.role.is_vehicle() { self.cover_at(sq.x, sq.z) } else { sq.cover };
            let in_cover = cover != CoverLevel::Open;
            if in_cover && rule.grace_secs > 0.0 {
                self.m50.last_in_cover.insert(sq.id, tick);
            }
            let covered = in_cover
                || rule.grace_secs > 0.0
                    && (self.m50.last_in_cover.get(&sq.id))
                        .is_some_and(|&t| tick.saturating_sub(t) < ticks(rule.grace_secs));
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= ticks(rule.calm_secs));
            let still = !rule.still || sq.cur_speed < 0.25 && sq.target_pos.is_none();
            hidden.push((sq.id, covered && calm && still && sq.stealth_reveal_ticks == 0));
        }
        for (id, now) in hidden {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.stealthed = now;
            }
        }
        let squads = &self.squads;
        self.m50.last_in_cover.retain(|id, _| squads.contains_key(id));
    }
}
