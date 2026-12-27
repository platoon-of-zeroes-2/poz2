//! OKW vehicle mechanics from `AttribArchive.sga` (patch 4.0.24336.0): the Kubelwagen's
//! capture, in-cover camouflage and Detection Mode, the Luchs's Vet 1 camouflage, and the
//! sWS Supply Half-Track setting up as an OKW headquarters.

use crate::*;

/// `kubelwagen_squad_mp` `squad_capture_strategic_point_ext/capture_rate_multiplier`.
pub const KUBELWAGEN_CAPTURE_RATE: f32 = 1.15;
/// `tiger_prowl_mp` (Luchs Vet 1 camouflage): `required_in_state in_combat_since 5.5`.
pub const LUCHS_CAMO_OUT_OF_COMBAT_SECS: f32 = 5.5;
/// `tiger_prowl_mp` and `kubelwagen_detection_mp` both apply `speed_maximum_modifier 0.5`.
pub const OKW_TOGGLE_SPEED_MULT: f32 = 0.5;
/// `kubelwagen_detection_mp`: `detect_global_camouflage_radius` +20.
pub const KUBELWAGEN_DETECTION_BONUS_M: f32 = 20.0;
/// `kubelwagen_type_82_mp` `sight_ext/detect_camouflage tp_global 25` (was 10, the
/// infantry value; Milestone 50).
pub const KUBELWAGEN_BASE_DETECTION_M: f32 = 25.0;

impl Squad {
    /// The OKW Kubelwagen (`kubelwagen_squad_mp`).
    pub fn is_kubelwagen(&self) -> bool {
        self.retail_squad == "kubelwagen_squad_mp"
            || (self.retail_squad.is_empty()
                && self.display_name.to_ascii_lowercase().contains("kubel"))
    }

    /// The OKW Panzer II Luchs (`panzer_ii_luchs_squad_mp`).
    pub fn is_luchs(&self) -> bool {
        self.retail_squad == "panzer_ii_luchs_squad_mp"
            || (self.retail_squad.is_empty()
                && self.display_name.to_ascii_lowercase().contains("luchs"))
    }

    /// The sWS Supply Half-Track (`sws_halftrack_squad_mp`).
    pub fn is_sws_truck(&self) -> bool {
        self.retail_squad == "sws_halftrack_squad_mp"
    }

    /// Whether this vehicle may switch [`SimCommand::ToggleVehicleCamo`] now: the Kubelwagen
    /// always (its in-cover camouflage is always on), the Luchs from Vet 1 (`tiger_prowl_mp`
    /// `required_squad_veterancy 1`).
    pub fn can_toggle_vehicle_camo(&self) -> bool {
        self.models > 0 && (self.is_kubelwagen() || (self.is_luchs() && self.vet_level >= 1))
    }

    /// A vehicle squad that captures territory by itself (retail
    /// `squad_capture_strategic_point_ext` with a capture rate above 0 and nothing that
    /// switches it off): the Kubelwagen and, BUG-634 (M86), the armed WC51 and an M3A1 scout
    /// car of veterancy 2.
    pub fn vehicle_captures_alone(&self) -> bool {
        self.role.is_vehicle()
            && self.models > 0
            && (self.is_kubelwagen() || crate::combat::situational_modifiers::captures_alone(self))
    }

    /// Speed multiplier from an OKW toggle that slows the vehicle (Luchs camouflage or
    /// Kubelwagen Detection Mode).
    pub fn okw_toggle_speed_mult(&self) -> f32 {
        if (self.vehicle_camo && self.is_luchs()) || self.vehicle_detection {
            OKW_TOGGLE_SPEED_MULT
        } else {
            1.0
        }
    }

    /// Range at which this squad sees camouflaged units, when it is more than the default.
    pub fn camo_detection_radius(&self) -> Option<f32> {
        if self.vehicle_detection {
            Some(KUBELWAGEN_BASE_DETECTION_M + KUBELWAGEN_DETECTION_BONUS_M)
        } else {
            None
        }
    }
}

impl SimWorld {
    /// [`SimCommand::ToggleVehicleCamo`].
    pub(crate) fn toggle_vehicle_camo(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id && s.can_toggle_vehicle_camo())
        else {
            return;
        };
        sq.vehicle_camo = !sq.vehicle_camo;
        if !sq.vehicle_camo {
            sq.stealthed = false;
        }
        let (x, z) = (sq.x, sq.z);
        let label = if sq.vehicle_camo {
            "CAMOUFLAGE ON"
        } else {
            "CAMOUFLAGE OFF"
        };
        self.push_ticker(x, z, label, TickerKind::Bounce);
    }

    /// [`SimCommand::ToggleVehicleDetection`] (Kubelwagen only).
    pub(crate) fn toggle_vehicle_detection(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0 && s.is_kubelwagen())
            // `kubelwagen_detection_mp`: `required_squad_veterancy 1`.
            .filter(|s| s.vehicle_detection || s.vet_level >= crate::KUBELWAGEN_DETECTION_VET)
        else {
            return;
        };
        sq.vehicle_detection = !sq.vehicle_detection;
        let (x, z) = (sq.x, sq.z);
        let label = if sq.vehicle_detection {
            "DETECTION MODE ON"
        } else {
            "DETECTION MODE OFF"
        };
        self.push_ticker(x, z, label, TickerKind::Bounce);
    }

    /// Kubelwagen and Luchs camouflage for this tick (called from the stealth step).
    pub(crate) fn step_vehicle_camo(&mut self) {
        let quiet_ticks = (LUCHS_CAMO_OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let updates: Vec<(SquadId, bool)> = self
            .squads
            .values()
            .filter(|s| s.role.is_vehicle() && (s.is_kubelwagen() || s.is_luchs()))
            .map(|s| {
                let active = s.models > 0 && !s.retreating && s.vehicle_camo;
                let stationary = s.cur_speed < 0.25 && s.target_pos.is_none();
                let hidden = active
                    && stationary
                    && s.stealth_reveal_ticks == 0
                    && if s.is_kubelwagen() {
                        // A shell hole shelters men; it does not hide a car.
                        self.standing_cover_at(s.x, s.z) != CoverLevel::Open
                    } else {
                        s.vet_level >= 1
                            && s.last_combat_tick
                                .is_none_or(|t| tick.saturating_sub(t) >= quiet_ticks)
                    };
                (s.id, hidden)
            })
            .collect();
        for (id, hidden) in updates {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.stealthed = hidden;
            }
        }
    }

    /// Whether `(x, z)` lies in territory `team` owns and supplies (retail construct
    /// abilities: `required_in_territory in_supply`). Maps without territory allow it.
    pub(crate) fn point_in_team_supply(&self, team: TeamId, x: f32, z: f32) -> bool {
        let Some(terr) = self.map.territory.as_ref() else {
            return true;
        };
        let sec = terr.sector_at_world(x, z, self.playable_width, self.playable_height);
        if sec == 0 {
            return true;
        }
        self.sector_owner(sec) == Some(team) && self.is_sector_supplied(team, sec)
    }

    /// [`SimCommand::DeploySwsTruck`]: the truck becomes the headquarters where it stands,
    /// paying that building's price, and sets itself up over the building's build time.
    pub(crate) fn deploy_sws_truck(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        kind: BuildingKind,
    ) {
        if !matches!(
            kind,
            BuildingKind::Barracks | BuildingKind::SupportDepot | BuildingKind::MotorPool
        ) {
            return;
        }
        let Some((x, z, team, yaw)) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.is_sws_truck() && s.models > 0 && !s.retreating)
            .map(|s| (s.x, s.z, s.team, s.facing_yaw))
        else {
            return;
        };
        let faction = self.players[player_id as usize].faction;
        if faction != Faction::Okw
            || self.has_structure_placed(player_id, kind)
            || !self.building_unlocked(player_id, kind)
        {
            return;
        }
        if !self.point_in_team_supply(team, x, z) {
            self.push_ticker(x, z, "MUST BE IN SUPPLIED TERRITORY", TickerKind::Bounce);
            return;
        }
        if !self.can_place_building(x, z, kind) {
            self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
            return;
        }
        let (mp, fuel) = building_cost_for_faction(faction, kind);
        let p = &mut self.players[player_id as usize];
        if p.resources.manpower < mp || p.resources.fuel < fuel {
            self.note_resource_denied(player_id, mp, 0.0, fuel, 0);
            return;
        }
        p.resources.manpower -= mp;
        p.resources.fuel -= fuel;
        self.release_sws_dispatch(squad_id);
        let p = &mut self.players[player_id as usize];
        if let Some(truck) = self.squads.remove(&squad_id) {
            p.popcap_used = p.popcap_used.saturating_sub(truck.popcap);
        }
        self.m69.sws_called.insert(player_id);
        let max_hp = crate::building_max_hp_for_faction(faction, kind);
        let id = self.next_building_id;
        self.next_building_id += 1;
        self.buildings.push(PlacedBuilding {
            id,
            owner: player_id,
            team,
            kind,
            x,
            z,
            yaw,
            hp: max_hp * 0.20,
            max_hp,
            fire_cooldown: 0.0,
            build_progress: 0.0,
            build_time_secs: building_build_secs_for_faction(faction, kind),
            rally_point: None,
            production_queue: Vec::new(),
        });
        self.nav
            .set_obstacle_disc(x, z, building_obstacle_radius(kind), true);
        self.sws_setups.push(id);
        self.push_ticker(x, z, "SETTING UP", TickerKind::Xp);
    }

    /// Advance the headquarters that sWS trucks are setting up; returns the ones that
    /// finished this tick.
    pub(crate) fn advance_sws_setups(&mut self) -> Vec<BuildingId> {
        let mut finished = Vec::new();
        for &bid in &self.sws_setups {
            let Some(b) = self.buildings.iter_mut().find(|b| b.id == bid) else {
                continue;
            };
            if b.hp <= 0.0 || b.is_complete() {
                continue;
            }
            let gain = SIM_DT / b.build_time_secs.max(0.05);
            let new_p = (b.build_progress + gain).min(1.0);
            let applied = new_p - b.build_progress;
            b.hp = (b.hp + b.max_hp * 0.80 * applied).min(b.max_hp);
            b.build_progress = new_p;
            if b.build_progress >= 0.999 {
                b.build_progress = 1.0;
                finished.push(bid);
            }
        }
        let buildings = &self.buildings;
        self.sws_setups.retain(|id| {
            buildings
                .iter()
                .any(|b| b.id == *id && b.hp > 0.0 && !b.is_complete())
        });
        finished
    }
}
