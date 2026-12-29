//! Attacking team weapons whose crew is gone, and the wreck an OKW truck leaves.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

impl SimWorld {
    /// [`SimCommand::AttackAbandonedWeapon`]: walk into range of a dropped team weapon and
    /// shoot it until it breaks.
    pub fn order_attack_abandoned_weapon(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        weapon_id: u32,
    ) {
        let Some((dx, dz)) = self
            .dropped_weapons
            .iter()
            .find(|d| d.id == weapon_id)
            .map(|d| (d.x, d.z))
        else {
            return;
        };
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && !s.retreating && s.models > 0 && s.weapon_online())
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        self.release_garrison_for_order(player_id, squad_id);
        let range = self
            .squads
            .get(&squad_id)
            .map(abandoned_weapon_attack_range)
            .unwrap_or(25.0);
        let in_range = dist_sq(sx, sz, dx, dz) <= range * range;
        let path = if in_range {
            Vec::new()
        } else {
            self.nav.find_path_for(sx, sz, dx, dz, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::AttackAbandonedWeapon(weapon_id);
            sq.capturing_point = None;
            if in_range {
                sq.waypoints.clear();
                sq.target_pos = None;
            } else {
                sq.waypoints = if path.is_empty() {
                    vec![(dx, dz)]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
    }

    /// Team weapons that have arrived stay put: no walking target and no creeping speed, so
    /// an MG behind a wall does not dance.
    ///
    /// Milestone 85 (BUG-483): their crews used to be put on their places in the same tick,
    /// so every order that gave a standing crew a new layout (a facing, a step to the side)
    /// moved three men by three to ten metres at once. They walk there now, like anyone.
    pub(crate) fn settle_team_weapons(&mut self) {
        for sq in self.squads.values_mut() {
            if !sq.role.is_team_weapon() || sq.models == 0 || sq.retreating {
                continue;
            }
            if sq.waypoints.is_empty() {
                if let Some((tx, tz)) = sq.target_pos
                    && dist_sq(sq.x, sq.z, tx, tz) <= 0.6 * 0.6
                {
                    sq.target_pos = None;
                }
                if sq.target_pos.is_none() {
                    sq.cur_speed = 0.0;
                }
            }
        }
    }
}

/// How near (m) `sq` goes to the empty gun it is ordered to shoot.
pub(crate) fn drop_attack_range(sq: &Squad) -> f32 {
    if matches!(sq.order, OrderKind::AttackAbandonedWeapon(_)) {
        abandoned_weapon_attack_range(sq)
    } else {
        sq.weapon.range_far.max(25.0)
    }
}

impl SimWorld {
    /// Whether `sq` stands in reach of the empty gun or field defense it was ordered to break:
    /// [`SimWorld::step_attack_drops`] and [`SimWorld::m55_step_defense_attacks`] fire its main
    /// gun then.
    pub(crate) fn shoots_an_ordered_object(&self, sq: &Squad) -> bool {
        let (at, range) = match sq.order {
            OrderKind::AttackDrop(did) | OrderKind::AttackAbandonedWeapon(did) => (
                self.dropped_weapons
                    .iter()
                    .find(|d| d.id == did)
                    .map(|d| (d.x, d.z)),
                drop_attack_range(sq),
            ),
            _ => (
                self.m55.defense_attacks.get(&sq.id).and_then(|did| {
                    self.field_defenses
                        .iter()
                        .find(|d| d.id == *did && !d.destroyed)
                        .map(|d| (d.x, d.z))
                }),
                Self::defense_attack_range(sq),
            ),
        };
        at.is_some_and(|(x, z)| dist_sq(sq.x, sq.z, x, z) <= range * range)
    }
}

impl SimWorld {
    /// `damage` to the empty gun `id`, which breaks when nothing is left of it.
    pub(crate) fn hurt_dropped_weapon(&mut self, id: u32, damage: f32) {
        let Some(at) = self.dropped_weapons.iter().position(|d| d.id == id) else {
            return;
        };
        let gun = &mut self.dropped_weapons[at];
        gun.hp -= damage;
        if gun.hp > 0.0 {
            return;
        }
        let (x, z) = (gun.x, gun.z);
        self.dropped_weapons.remove(at);
        self.explosions.push(ExplosionEvent {
            x,
            z,
            radius: 2.5,
            remaining_secs: 0.45,
        });
        self.push_ticker(x, z, "WEAPON DESTROYED!", TickerKind::Penetration);
    }
}

/// Range (m) a squad shoots an abandoned team weapon from.
pub fn abandoned_weapon_attack_range(sq: &Squad) -> f32 {
    sq.weapon.range_far.max(sq.weapon.range_mid).max(12.0)
}

impl SimWorld {
    /// An OKW forward HQ (Battlegroup, Mechanized, Schwerer Panzer) destroyed in place:
    /// the sWS truck it was set up from stays as a wreck.
    pub(crate) fn leave_okw_truck_wreck(&mut self, x: f32, z: f32, yaw: f32, kind: BuildingKind) {
        let display_name = match kind {
            BuildingKind::Barracks => "Battlegroup Headquarters",
            BuildingKind::SupportDepot => "Mechanized Regiment Headquarters",
            BuildingKind::MotorPool | BuildingKind::TankDepot => "Schwerer Panzer Headquarters",
            _ => "sWS Halftrack",
        };
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.wrecks.push(TankWreck {
            id,
            faction: Faction::Okw,
            role: SquadRole::Halftrack,
            display_name: display_name.to_string(),
            x,
            z,
            yaw,
            retail_squad: "sws_halftrack_squad_mp".to_string(),
        });
    }
}
