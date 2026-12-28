//! The explicit vault over light cover.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, is_crewed_weapon, PlayerId, SIM_DT, SimWorld, Squad, SquadId};
use crate::protocol::FieldDefenseKind;

/// Explicit vault over a fence or sandbag line (s).
pub const VAULT_COVER_SECS: f32 = 0.75;
/// A vault starts only when the squad is this close to the cover it hops (m).
pub const VAULT_COVER_REACH_M: f32 = 6.0;
/// Farthest a vault carries the squad (m).
pub const VAULT_COVER_MAX_HOP_M: f32 = 8.0;

/// One squad vaulting cover.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Vault {
    pub(crate) from: (f32, f32),
    pub(crate) to: (f32, f32),
    elapsed: f32,
    /// Seconds it takes ([`vault_secs`]).
    #[serde(default = "shortest_vault")]
    secs: f32,
    /// The squad's route when it took off. A different one at the landing is a new order's.
    #[serde(default)]
    route: Vec<(f32, f32)>,
}

fn shortest_vault() -> f32 {
    VAULT_COVER_SECS
}

/// Milestone 85 (BUG-561): the middle of `sq` goes the `hop` metres over a wall at the squad's
/// own pace, in whole ticks. It took 0.75 s for any distance up to eight metres.
fn vault_secs(sq: &Squad, hop: f32) -> f32 {
    let pace = if sq.is_suppressed() {
        sq.speed * crate::SUPPRESSED_SPEED_MULT
    } else {
        sq.speed.max(sq.cur_speed)
    };
    ((hop / pace.max(1.0) / SIM_DT).round() * SIM_DT).max(VAULT_COVER_SECS)
}

/// `sq` sets out over a wall to `to` and goes on along `route` from there. Milestone 85
/// (BUG-559): it keeps its route on the way. A squad without one has arrived: its next Shift
/// order began, and whatever it was told in the air was wiped.
fn take_off(sq: &mut Squad, to: (f32, f32), route: Vec<(f32, f32)>) -> Vault {
    let from = (sq.x, sq.z);
    let secs = vault_secs(sq, dist_sq(from.0, from.1, to.0, to.1).sqrt());
    sq.waypoints = if route.is_empty() { vec![to] } else { route };
    sq.target_pos = sq.waypoints.first().copied();
    sq.vault_timer = secs;
    sq.facing_yaw = (to.0 - from.0).patan2(to.1 - from.1);
    Vault {
        from,
        to,
        elapsed: 0.0,
        secs,
        route: sq.waypoints.clone(),
    }
}

impl SimWorld {
    pub(crate) fn order_vault_cover(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || sq.models == 0
            || sq.role.is_vehicle()
            || is_crewed_weapon(sq.role)
            || sq.retreating
            || sq.garrisoned_in.is_some()
            || sq.boarded_in.is_some()
            || self.m21.vaults.contains_key(&squad_id)
        {
            return;
        }
        let (sx, sz) = (sq.x, sq.z);
        let hop = dist_sq(sx, sz, x, z).sqrt();
        if hop < 0.5 {
            return;
        }
        // Clip the hop to its maximum length.
        let k = (VAULT_COVER_MAX_HOP_M / hop).min(1.0);
        let to = (sx + (x - sx) * k, sz + (z - sz) * k);
        // Milestone 60 (BUG-165): over any map wall retail gives `vaultable_ext` (a low
        // stone wall is heavy cover and vaults too), never over one it does not.
        let map_wall = self
            .nav
            .vaultable_wall_crossed((sx, sz), to)
            .is_some_and(|(_, hit)| dist_sq(hit.0, hit.1, sx, sz) <= VAULT_COVER_REACH_M.powi(2));
        if !(map_wall || self.vaultable_cover_between((sx, sz), to))
            || self.nav.foot_wall_crossed_pad((sx, sz), to, true, 0.05)
        {
            return;
        }
        self.release_garrison_for_order(player_id, squad_id);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.capturing_point = None;
            sq.cur_speed = 0.0;
            let v = take_off(sq, to, Vec::new());
            self.m21.vaults.insert(squad_id, v);
            self.m60.hop_trails.remove(&squad_id);
        }
    }

    /// Milestone 55: `squad_id`'s vault in progress (`from`, `to`, how much of it is done).
    #[allow(
        clippy::type_complexity,
        reason = "tuple result, destructured at its few call sites"
    )]
    pub(crate) fn m21_vault(&self, squad_id: SquadId) -> Option<((f32, f32), (f32, f32), f32)> {
        self.m21
            .vaults
            .get(&squad_id)
            .map(|v| (v.from, v.to, (v.elapsed / v.secs).clamp(0.0, 1.0)))
    }

    /// Milestone 55: start a vault from `from` to `to` straight away (the caller already
    /// checked the wall); from there the squad goes on along `route`. The hop is clipped to
    /// [`VAULT_COVER_MAX_HOP_M`].
    pub(crate) fn m21_begin_vault(
        &mut self,
        squad_id: SquadId,
        from: (f32, f32),
        to: (f32, f32),
        route: Vec<(f32, f32)>,
    ) {
        if self.m21.vaults.contains_key(&squad_id) {
            return;
        }
        // BUG-452 (M79): backstop for every vault path: none lands in barbed wire the squad
        // is not already standing in. Vaulting out of wire stays allowed.
        if self.m79_vault_lands_in_wire(from, to) {
            return;
        }
        let hop = dist_sq(from.0, from.1, to.0, to.1).sqrt();
        if hop < 0.05 {
            return;
        }
        let k = (VAULT_COVER_MAX_HOP_M / hop).min(1.0);
        let to = (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.x = from.0;
        sq.z = from.1;
        let v = take_off(sq, to, route);
        self.m21.vaults.insert(squad_id, v);
        // One step a tick: it may just have landed behind the wall before this one.
        if !self.m21.carried.contains_key(&squad_id) {
            self.carry_over(squad_id);
        }
    }

    /// Milestone 85 (BUG-559): a squad that got an order on its way over a wall sets out on
    /// it from where it landed; the route it was given began in the air.
    fn go_on_from_landing(&mut self, squad_id: SquadId, v: &Vault) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        let (Some(&goal), agent) = (sq.waypoints.last(), sq.nav_agent()) else {
            return;
        };
        if sq.waypoints == v.route {
            return;
        }
        let way = self.nav.find_path_for(sq.x, sq.z, goal.0, goal.1, agent);
        if !way.is_empty() {
            sq.target_pos = way.first().copied();
            sq.waypoints = way;
        }
    }

    /// Light cover (fences, low walls) or a sandbag wall crosses the hop, close to its start.
    fn vaultable_cover_between(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        let (dx, dz) = (to.0 - from.0, to.1 - from.1);
        let len = (dx * dx + dz * dz).sqrt().max(0.01);
        let samples = (len / 0.4).ceil() as usize;
        let near_start =
            |px: f32, pz: f32| dist_sq(px, pz, from.0, from.1) <= VAULT_COVER_REACH_M.powi(2);
        let objects = &self.map.cover.objects;
        let wire = |id: u32| {
            let e = self.map.placed_entities.iter().find(|e| e.id == id);
            e.is_some_and(|e| crate::pathing::is_barbed_wire(&e.ebp_name))
        };
        for i in 0..=samples {
            let t = i as f32 / samples as f32;
            let (px, pz) = (from.0 + dx * t, from.1 + dz * t);
            if !near_start(px, pz) {
                break;
            }
            let light = objects.iter().any(|o| {
                o.destructible && !o.blocks_infantry && o.level == 1 && {
                    let (ox, oz) = (px - o.x, pz - o.z);
                    (ox * o.tangent_x + oz * o.tangent_z).abs() <= o.half_len + 0.2
                        && (ox * o.normal_x + oz * o.normal_z).abs() <= o.half_depth + 0.4
                        && !wire(o.entity_id)
                }
            });
            let sandbag = self.field_defenses.iter().any(|d| {
                d.kind == FieldDefenseKind::Sandbags && !d.destroyed && {
                    let (tx, tz) = crate::protocol::defense_axis(d.yaw);
                    let (nx, nz) = crate::protocol::defense_normal(d.yaw);
                    let (ox, oz) = (px - d.x, pz - d.z);
                    (ox * tx + oz * tz).abs() <= self.sandbag_half_len(d.id)
                        && (ox * nx + oz * nz).abs() <= 0.9
                }
            });
            if light || sandbag {
                return true;
            }
        }
        false
    }

    pub(crate) fn step_vaults(&mut self) {
        self.m21.carried.clear();
        let ids: Vec<SquadId> = self.m21.vaults.keys().copied().collect();
        for id in ids {
            self.carry_over(id);
        }
    }

    /// Take the middle of a vaulting squad on by one tick. Its men walk over by themselves
    /// ([`SimWorld::step_movement`], BUG-561).
    fn carry_over(&mut self, id: SquadId) {
        let Some(mut v) = self.m21.vaults.remove(&id) else {
            return;
        };
        let Some(sq) = self.squads.get_mut(&id) else {
            return;
        };
        // One on its way home over a fence (BUG-613) has begun this hop since.
        if sq.models == 0 || sq.retreating && !self.m60.hops_home.contains(&id) {
            return;
        }
        v.elapsed += SIM_DT;
        let t = (v.elapsed / v.secs).min(1.0);
        self.m21.carried.insert(id, (sq.x, sq.z));
        sq.x = v.from.0 + (v.to.0 - v.from.0) * t;
        sq.z = v.from.1 + (v.to.1 - v.from.1) * t;
        sq.vault_timer = (v.secs - v.elapsed).max(0.0);
        if t >= 1.0 {
            self.go_on_from_landing(id, &v);
        } else {
            self.m21.vaults.insert(id, v);
        }
    }
}
