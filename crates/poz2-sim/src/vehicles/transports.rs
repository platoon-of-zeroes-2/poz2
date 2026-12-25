//! Riders in transports: room, boarding, unloading and who survives the wreck.
//!
//! * **The M5 half-track (BUG-086).** Its retail `hold_ext` takes two squads
//!   ([`M5_SQUAD_SLOTS`]) of infantry, mortar, heavy machine gun or sniper; its Quad .50
//!   "Anti-air Package" is a kit button ([`SimWorld::squad_entity_upgrades`]) for 90
//!   munitions and 30 s, and once bought the half-track carries and reinforces no one.
//! * **Transports (BUG-403).** Every multiplayer `hold_ext` ([`crate::squads::retail_roster_tables::RETAIL_HOLDS`])
//!   authors `enable_trigger_attack_in_hold false`: nobody fires from inside.
//!   `percent_unload_on_death 0.5`: when the hull dies half the riders (rounded up) climb
//!   out and the rest die with it; the commando glider (`0.0`) loses everyone. No
//!   `hold_ext` field moves damage from a hit on the hull to the riders, so a shot that does
//!   not kill the vehicle hurts nobody inside. The Vickers K and Wasp packages switch the
//!   carrier's hold off (`enable_hold_action switch_on false`).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{OrderKind, SimWorld, Squad, SquadId, SquadRole};

/// Retail M5 `hold_ext/num_squad_slots` (`m5_halftrack_mp`, `m5_halftrack_usf_mp`,
/// `m5_halftrack_british_mp`): two squads ride at once (`num_slots 14`).
pub const M5_SQUAD_SLOTS: usize = 2;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-086: the M5's two-squad hold and Quad .50
    // -----------------------------------------------------------------------------------

    /// Squads `t` can carry at once: its retail `hold_ext` `num_squad_slots`
    /// ([`crate::squads::retail_roster_tables::RETAIL_HOLDS`], BUG-148: two in every M5, M3 and SdKfz 251 half-track
    /// and the Opel Blitz, one in the scout cars and carriers). A transport the table does
    /// not name seats two when it is an M5 ([`M5_SQUAD_SLOTS`]), else one.
    pub fn transport_capacity(t: &Squad) -> usize {
        if let Some(hold) = crate::squads::retail_roster_tables::retail_hold(&t.retail_squad) {
            return usize::from(hold.squad_slots);
        }
        if t.is_m5_halftrack() {
            M5_SQUAD_SLOTS
        } else {
            1
        }
    }

    /// Every squad riding in `transport_id`, first boarded first.
    pub fn transport_passengers(&self, transport_id: SquadId) -> Vec<SquadId> {
        self.m53_passengers(transport_id)
    }

    pub(crate) fn m53_passengers(&self, transport_id: SquadId) -> Vec<SquadId> {
        let mut out: Vec<SquadId> = self
            .squads
            .get(&transport_id)
            .and_then(|t| t.transport_occupant)
            .into_iter()
            .collect();
        if let Some(extra) = self.m53.transport_extra.get(&transport_id) {
            out.extend(extra.iter().copied());
        }
        out
    }

    /// Whether transport `t` has a free squad seat.
    pub(crate) fn m53_has_room(&self, t: &Squad) -> bool {
        let riding = usize::from(t.transport_occupant.is_some())
            + self.m53.transport_extra.get(&t.id).map_or(0, Vec::len);
        riding < Self::transport_capacity(t)
    }

    /// Whether squad `s` may board transport `transport_id`: foot infantry boards any
    /// transport; an M5's retail hold also takes mortar and heavy machine gun teams
    /// (`hold_mortar`, `hold_heavy_machine_gun`; snipers are infantry already).
    ///
    /// BUG-148 (M58): the transport's own retail hold decides ([`crate::squads::retail_roster_tables::RETAIL_HOLDS`]):
    /// which team weapons it takes (the SdKfz 251 and the M3 take both, the 251 "Stummel"
    /// variant no mortar, scout cars and carriers neither) and how many soldiers fit
    /// (`num_slots`: 14 in an M5, 12 in a 251, 7 in an M3A1).
    pub(crate) fn m53_can_board(&self, s: &Squad, transport_id: SquadId) -> bool {
        let transport = self.squads.get(&transport_id);
        let hold = transport.and_then(|t| crate::squads::retail_roster_tables::retail_hold(&t.retail_squad));
        if let Some(hold) = hold {
            let aboard: u32 = self
                .m53_passengers(transport_id)
                .iter()
                .filter(|id| **id != s.id)
                .filter_map(|id| self.squads.get(id))
                .map(|p| p.models)
                .sum();
            if aboard + s.models > u32::from(hold.model_slots) {
                return false;
            }
        }
        if s.can_board_transport() {
            return true;
        }
        let takes = match (s.role, hold) {
            (SquadRole::MachineGun, Some(hold)) => hold.machine_guns,
            (SquadRole::Mortar, Some(hold)) => hold.mortars,
            (SquadRole::Mortar | SquadRole::MachineGun, None) => {
                transport.is_some_and(Squad::is_m5_halftrack)
            }
            _ => false,
        };
        takes && s.models > 0 && !s.retreating && s.boarded_in.is_none()
    }

    /// Seat `squad_id` in `transport_id` (the first seat, else the next free one).
    pub(crate) fn m53_seat_passenger(&mut self, transport_id: SquadId, squad_id: SquadId) {
        let Some(t) = self.squads.get_mut(&transport_id) else {
            return;
        };
        match t.transport_occupant {
            None => t.transport_occupant = Some(squad_id),
            Some(first) if first == squad_id => {}
            Some(_) => {
                let extra = self.m53.transport_extra.entry(transport_id).or_default();
                if !extra.contains(&squad_id) {
                    extra.push(squad_id);
                }
            }
        }
    }

    /// Drop `squad_id` from `transport_id`'s seats; the next passenger moves up.
    pub(crate) fn m53_forget_passenger(&mut self, transport_id: SquadId, squad_id: SquadId) {
        let promoted = match self.m53.transport_extra.get_mut(&transport_id) {
            Some(extra) => {
                extra.retain(|&p| p != squad_id);
                let first_gone = self
                    .squads
                    .get(&transport_id)
                    .is_some_and(|t| t.transport_occupant == Some(squad_id));
                let next = if first_gone && !extra.is_empty() {
                    Some(extra.remove(0))
                } else {
                    None
                };
                if extra.is_empty() {
                    self.m53.transport_extra.remove(&transport_id);
                }
                next
            }
            None => None,
        };
        if let Some(t) = self.squads.get_mut(&transport_id)
            && t.transport_occupant == Some(squad_id)
        {
            t.transport_occupant = promoted;
        }
    }

    /// Empty `transport_id`'s seats, returning who sat in them.
    pub(crate) fn m53_take_passengers(&mut self, transport_id: SquadId) -> Vec<SquadId> {
        let out = self.m53_passengers(transport_id);
        self.m53.transport_extra.remove(&transport_id);
        if let Some(t) = self.squads.get_mut(&transport_id) {
            t.transport_occupant = None;
        }
        out
    }

    /// One passenger climbs out (a move or retreat order); the others stay aboard.
    pub(crate) fn m53_unload_one(&mut self, transport_id: SquadId, squad_id: SquadId) {
        self.m53_forget_passenger(transport_id, squad_id);
        if !self.squads.contains_key(&transport_id) {
            return;
        }
        if let Some(occ) = self.squads.get_mut(&squad_id) {
            occ.boarded_in = None;
            occ.order = OrderKind::None;
            occ.waypoints.clear();
            occ.target_pos = None;
            occ.cur_speed = 0.0;
        }
        self.m85_climb_out(transport_id, &[squad_id]);
    }
}

/// `hold_ext/percent_unload_on_death` of every multiplayer transport (the glider's 0).
pub const TRANSPORT_UNLOAD_ON_DEATH: f32 = 0.5;
/// `hold_ext/unload_seconds`: one soldier leaves a hold this often.
pub const HOLD_UNLOAD_SECS: f32 = 0.125;

/// BUG-403: riders may fire from inside `transport` (retail `enable_trigger_attack_in_hold`,
/// false for every multiplayer transport).
pub fn riders_fire_from_hold(_transport: &Squad) -> bool {
    false
}

/// BUG-403: soldiers of a `models`-strong squad who climb out of a transport that dies
/// (`percent_unload_on_death`, rounded up).
/// The commando glider (`glider_commandos_only_mp`, `0.0`) unloads nobody.
pub fn riders_surviving_death(transport_squad: &str, models: u32) -> u32 {
    if transport_squad == GLIDER_SQUAD {
        return 0;
    }
    ((models as f32) * TRANSPORT_UNLOAD_ON_DEATH).ceil() as u32
}

/// The commando glider: retail `percent_unload_on_death` 0.0, `unload_seconds` 0.5.
pub const GLIDER_SQUAD: &str = "glider_commandos_only_mp";
