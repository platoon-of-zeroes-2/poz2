//! The per-squad upgrade queue (PT-14).
//!
//! A squad fits one upgrade at a time, whichever of the three upgrade paths it comes from
//! (the squad card's kit upgrades, a commander's squad upgrades, the older
//! [`SquadUpgrade`] packages). An upgrade ordered while another is being fitted is paid for
//! and waits its turn, first in first out. Until now each path only knew its own upgrades:
//! Panzergrenadiers fitted camouflage and G43s side by side, and a second kit upgrade on a
//! half-track was refused until the first was done.
//!
//! What waits is exactly what the purchase left behind ([`UpgradeInFitting`]), so an upgrade
//! that waited is fitted, charged and refunded the same way as one that did not.

use serde::{Deserialize, Serialize};

use crate::base_tech::doctrine_key;
use crate::protocol::{retail_squad_upgrade, CommanderSquadUpgrade, SquadUpgrade};
use crate::{Faction, PlayerId, SimCommand, SimWorld, Squad, SquadId};

/// Most upgrades that wait behind the one being fitted.
pub const UPGRADE_QUEUE_MAX: usize = 5;

/// An upgrade that is bought and not fitted yet, as its purchase path keeps it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpgradeInFitting {
    /// [`SquadUpgrade`]: the upgrade, seconds left, seconds in all.
    pub package: Option<(SquadUpgrade, f32, f32)>,
    /// Commander upgrade and seconds left.
    pub commander: Option<(CommanderSquadUpgrade, f32)>,
    /// Kit upgrade stem, seconds left, seconds in all.
    pub kit: Option<(String, f32, f32)>,
    /// What cancelling a package or commander upgrade gives back.
    pub refund: Option<(f32, f32, f32)>,
}

impl UpgradeInFitting {
    pub fn is_empty(&self) -> bool {
        self.package.is_none() && self.commander.is_none() && self.kit.is_none()
    }
}

/// One entry of [`SimWorld::squad_upgrade_queue`], for the squad card.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedUpgradeView {
    /// Retail `attrib/upgrade/**` stem, empty when the upgrade has none.
    pub stem: String,
    pub package: Option<SquadUpgrade>,
    pub commander: Option<CommanderSquadUpgrade>,
    /// Being fitted now; every other entry waits.
    pub fitting: bool,
    pub remaining_secs: f32,
    pub total_secs: f32,
}

/// Upgrades counted as fitted while the next purchase is checked, and what to take off again.
#[derive(Default)]
struct CountedAsFitted {
    packages: Vec<SquadUpgrade>,
    commander: Vec<CommanderSquadUpgrade>,
    kit: Vec<String>,
    installed: Vec<String>,
    seven_man: bool,
    minesweeper: bool,
    flamethrower: bool,
    quad: bool,
    /// Weapon slots the waiting packages will fill (kit and commander purchases hold theirs).
    slots: u8,
}

fn package_slots(up: SquadUpgrade) -> u8 {
    match up {
        SquadUpgrade::Ptrs | SquadUpgrade::Dp28 => 2,
        up if up.is_droppable_weapon() => 1,
        _ => 0,
    }
}

impl SimWorld {
    /// Whether `squad_id` is fitting an upgrade of any kind.
    pub fn is_fitting_upgrade(&self, squad_id: SquadId) -> bool {
        self.squads.get(&squad_id).is_some_and(|s| {
            s.pending_upgrade.is_some()
                || s.quad_fifty_install_secs > 0.0
                || s.pending_commander_upgrade.is_some()
        }) || self.fitting_kit_upgrade(squad_id)
    }

    pub(crate) fn fitting_kit_upgrade(&self, squad_id: SquadId) -> bool {
        self.m23
            .squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_kit_upgrade.is_some())
    }

    /// The upgrade `squad_id` is fitting and those that wait behind it, in order. An entry's
    /// place (0 = the one being fitted) is the `index` of
    /// [`SimCommand::CancelQueuedSquadUpgrade`].
    pub fn squad_upgrade_queue(&self, squad_id: SquadId) -> Vec<QueuedUpgradeView> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let faction = self
            .players
            .get(sq.owner as usize)
            .map_or(sq.origin_faction, |p| p.faction);
        let current = self.upgrade_in_fitting(squad_id);
        std::iter::once((true, &current))
            .chain(
                self.m23
                    .upgrade_queue
                    .get(&squad_id)
                    .into_iter()
                    .flatten()
                    .map(|q| (false, q)),
            )
            .filter(|(_, u)| !u.is_empty())
            .map(|(fitting, u)| {
                let mut view = QueuedUpgradeView {
                    stem: String::new(),
                    package: None,
                    commander: None,
                    fitting,
                    remaining_secs: 0.0,
                    total_secs: 0.0,
                };
                if let Some((up, left, total)) = u.package {
                    view.stem = retail_squad_upgrade(up, faction).unwrap_or("").to_string();
                    view.package = Some(up);
                    (view.remaining_secs, view.total_secs) = (left, total);
                } else if let Some((up, left)) = u.commander {
                    view.stem = doctrine_key(up.retail_path()).to_string();
                    view.commander = Some(up);
                    (view.remaining_secs, view.total_secs) = (left, up.install_secs());
                } else if let Some((stem, left, total)) = &u.kit {
                    view.stem = stem.clone();
                    (view.remaining_secs, view.total_secs) = (*left, *total);
                }
                view
            })
            .collect()
    }

    fn upgrade_in_fitting(&self, squad_id: SquadId) -> UpgradeInFitting {
        let Some(sq) = self.squads.get(&squad_id) else {
            return UpgradeInFitting::default();
        };
        UpgradeInFitting {
            package: sq
                .pending_upgrade
                .map(|u| (u, sq.upgrade_remaining_secs, sq.upgrade_total_secs))
                .or_else(|| {
                    let left = sq.quad_fifty_install_secs;
                    (left > 0.0).then_some((SquadUpgrade::QuadFifty, left, left))
                }),
            commander: sq.pending_commander_upgrade,
            kit: self
                .m23
                .squads
                .get(&squad_id)
                .and_then(|s| s.pending_kit_upgrade.clone()),
            refund: sq.pending_upgrade_refund,
        }
    }

    /// Make `u` the upgrade `squad_id` is fitting, in place of the one it was.
    fn set_upgrade_in_fitting(&mut self, squad_id: SquadId, u: UpgradeInFitting) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            let (package, left, total) = match u.package {
                Some((up, left, total)) => (Some(up), left, total),
                None => (None, 0.0, 0.0),
            };
            sq.pending_upgrade = package;
            sq.upgrade_remaining_secs = left;
            sq.upgrade_total_secs = total;
            sq.quad_fifty_install_secs = if package == Some(SquadUpgrade::QuadFifty) {
                left
            } else {
                0.0
            };
            sq.pending_commander_upgrade = u.commander;
            sq.pending_upgrade_refund = u.refund;
        }
        if u.kit.is_some() {
            self.m23.squads.entry(squad_id).or_default().pending_kit_upgrade = u.kit;
        } else if let Some(s) = self.m23.squads.get_mut(&squad_id) {
            s.pending_kit_upgrade = None;
        }
    }

    /// An upgrade order for a squad that is already fitting one: buy it with everything
    /// bought before it counted as fitted, so that prices, technology, exclusions and weapon
    /// slots are checked as they will stand, and let it wait. Returns `false` when the squad
    /// is free and the order takes its usual way.
    pub(crate) fn queue_upgrade_order(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        cmd: &SimCommand,
    ) -> bool {
        if !self.is_fitting_upgrade(squad_id) {
            return false;
        }
        let waiting = self.m23.upgrade_queue.get(&squad_id).map_or(0, |q| q.len());
        if self.squads.get(&squad_id).is_none_or(|s| s.owner != player_id)
            || waiting >= UPGRADE_QUEUE_MAX
        {
            return true;
        }
        let current = self.upgrade_in_fitting(squad_id);
        self.set_upgrade_in_fitting(squad_id, UpgradeInFitting::default());
        let counted = self.count_as_fitted(squad_id, &current);
        self.apply_command_now_inner(player_id, cmd);
        let bought = self.upgrade_in_fitting(squad_id);
        self.uncount_as_fitted(squad_id, counted);
        self.set_upgrade_in_fitting(squad_id, current);
        if !bought.is_empty() {
            self.m23
                .upgrade_queue
                .entry(squad_id)
                .or_default()
                .push_back(bought);
        }
        self.recount_weapon_slots(squad_id);
        true
    }

    fn count_as_fitted(
        &mut self,
        squad_id: SquadId,
        current: &UpgradeInFitting,
    ) -> CountedAsFitted {
        let mut c = CountedAsFitted::default();
        let mut bought = vec![current.clone()];
        bought.extend(self.m23.upgrade_queue.get(&squad_id).into_iter().flatten().cloned());
        let faction = self
            .squads
            .get(&squad_id)
            .and_then(|s| self.players.get(s.owner as usize))
            .map_or(Faction::Soviet, |p| p.faction);
        let mut stems: Vec<String> = Vec::new();
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return c;
        };
        for u in bought {
            if let Some((up, _, _)) = u.package {
                stems.extend(retail_squad_upgrade(up, faction).map(str::to_string));
                let flag = match up {
                    SquadUpgrade::SevenMan => Some((&mut sq.has_seven_man, &mut c.seven_man)),
                    SquadUpgrade::MineSweeper => {
                        Some((&mut sq.has_minesweeper, &mut c.minesweeper))
                    }
                    SquadUpgrade::Flamethrower => {
                        Some((&mut sq.has_flamethrower, &mut c.flamethrower))
                    }
                    SquadUpgrade::QuadFifty => Some((&mut sq.has_quad_fifty, &mut c.quad)),
                    _ => None,
                };
                if let Some((has, counted)) = flag {
                    if !*has {
                        (*has, *counted) = (true, true);
                    }
                } else if !sq.squad_upgrades.contains(&up) {
                    sq.squad_upgrades.push(up);
                    c.packages.push(up);
                }
                c.slots = c.slots.saturating_add(package_slots(up));
            }
            if let Some((up, _)) = u.commander {
                stems.push(doctrine_key(up.retail_path()).to_string());
                if !sq.commander_upgrades.contains(&up) {
                    sq.commander_upgrades.push(up);
                    c.commander.push(up);
                }
            }
            stems.extend(u.kit.map(|(stem, _, _)| stem));
        }
        c.slots = c.slots.min(sq.weapon_slots_max);
        sq.weapon_slots_max -= c.slots;
        let state = self.m23.squads.entry(squad_id).or_default();
        for stem in stems {
            if state.installed_kit_upgrades.insert(stem.clone()) {
                c.kit.push(stem.clone());
            }
            if !sq.installed_upgrades.contains(&stem) {
                sq.installed_upgrades.push(stem.clone());
                c.installed.push(stem);
            }
        }
        c
    }

    fn uncount_as_fitted(&mut self, squad_id: SquadId, c: CountedAsFitted) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.squad_upgrades.retain(|u| !c.packages.contains(u));
            sq.commander_upgrades.retain(|u| !c.commander.contains(u));
            sq.installed_upgrades.retain(|u| !c.installed.contains(u));
            sq.has_seven_man &= !c.seven_man;
            sq.has_minesweeper &= !c.minesweeper;
            sq.has_flamethrower &= !c.flamethrower;
            sq.has_quad_fifty &= !c.quad;
            sq.weapon_slots_max += c.slots;
        }
        if let Some(s) = self.m23.squads.get_mut(&squad_id) {
            s.installed_kit_upgrades.retain(|u| !c.kit.contains(u));
        }
    }

    /// Weapon slots `squad_id` holds: what it carries, and what its bought kit upgrades will
    /// fill (a commander upgrade's are counted by the squad itself).
    pub(crate) fn recount_weapon_slots(&mut self, squad_id: SquadId) {
        let held: u8 = {
            let Some(sq) = self.squads.get(&squad_id) else {
                return;
            };
            let kit = self.squad_kit(sq);
            let stems = self
                .m23
                .squads
                .get(&squad_id)
                .and_then(|s| s.pending_kit_upgrade.as_ref())
                .into_iter()
                .chain(
                    self.m23
                        .upgrade_queue
                        .get(&squad_id)
                        .into_iter()
                        .flatten()
                        .filter_map(|u| u.kit.as_ref()),
                );
            stems
                .filter_map(|(stem, _, _)| kit?.upgrade(stem))
                .map(|u| u.slots_taken)
                .sum()
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.refresh_weapon_slots();
            sq.weapon_slots_used = sq.weapon_slots_used.saturating_add(held);
        }
    }

    /// Weapon slots held by commander upgrades that wait in the queue.
    pub(crate) fn queued_commander_slots(&self, squad_id: SquadId) -> u8 {
        let slots = |sq: &Squad, up: CommanderSquadUpgrade| {
            if up.is_field_upgrade() {
                up.weapon_slots()
            } else {
                crate::commanders::commander_weapon_packages::commander_upgrade_slots(sq, up)
            }
        };
        let Some(sq) = self.squads.get(&squad_id) else {
            return 0;
        };
        self.m23
            .upgrade_queue
            .get(&squad_id)
            .into_iter()
            .flatten()
            .filter_map(|u| u.commander)
            .map(|(up, _)| slots(sq, up))
            .sum()
    }

    /// [`SimCommand::CancelQueuedSquadUpgrade`]: drop entry `index` of
    /// [`SimWorld::squad_upgrade_queue`] and give back its price.
    pub(crate) fn cancel_queued_upgrade(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        index: u8,
    ) {
        if self.squads.get(&squad_id).is_none_or(|s| s.owner != player_id) {
            return;
        }
        let fitting = self.is_fitting_upgrade(squad_id);
        let place = usize::from(index);
        if fitting && place == 0 {
            self.cancel_squad_upgrade(player_id, squad_id);
            return;
        }
        let Some(dropped) = self
            .m23
            .upgrade_queue
            .get_mut(&squad_id)
            .and_then(|q| q.remove(place - usize::from(fitting)))
        else {
            return;
        };
        // The one being fitted waits at the head of the queue while the dropped one is
        // cancelled in its place.
        let current = self.upgrade_in_fitting(squad_id);
        let queue = self.m23.upgrade_queue.entry(squad_id).or_default();
        queue.push_front(current);
        self.set_upgrade_in_fitting(squad_id, dropped);
        self.cancel_squad_upgrade(player_id, squad_id);
        let current = self
            .m23
            .upgrade_queue
            .get_mut(&squad_id)
            .and_then(|q| q.pop_front())
            .unwrap_or_default();
        self.set_upgrade_in_fitting(squad_id, current);
        self.recount_weapon_slots(squad_id);
    }

    /// Per tick, after every kind of upgrade has been stepped: a squad that is done starts
    /// the next one it was given.
    pub(crate) fn step_upgrade_queue(&mut self) {
        if self.m23.upgrade_queue.is_empty() {
            return;
        }
        let squads = &self.squads;
        self.m23
            .upgrade_queue
            .retain(|id, q| !q.is_empty() && squads.get(id).is_some_and(|s| s.models > 0));
        let ids: Vec<SquadId> = self.m23.upgrade_queue.keys().copied().collect();
        for id in ids {
            if self.is_fitting_upgrade(id) {
                continue;
            }
            let Some(next) = self
                .m23
                .upgrade_queue
                .get_mut(&id)
                .and_then(|q| q.pop_front())
            else {
                continue;
            };
            let quad = next
                .package
                .is_some_and(|(up, _, _)| up == SquadUpgrade::QuadFifty);
            self.set_upgrade_in_fitting(id, next);
            self.recount_weapon_slots(id);
            if quad {
                self.unload_transport(id, false);
            }
        }
    }

    pub(crate) fn upgrade_queue_hash_words(&self) -> Vec<u64> {
        let text = |s: &str| {
            s.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            })
        };
        let mut out = Vec::new();
        for (id, queue) in &self.m23.upgrade_queue {
            for u in queue {
                out.push(u64::from(*id) ^ 0x5147_0000_0000_0000);
                if let Some((up, left, _)) = u.package {
                    out.push(up as u64 ^ (u64::from(left.to_bits()) << 16));
                }
                if let Some((up, left)) = u.commander {
                    out.push(up as u64 ^ (u64::from(left.to_bits()) << 16) ^ (1 << 60));
                }
                if let Some((stem, left, _)) = &u.kit {
                    out.push(text(stem) ^ u64::from(left.to_bits()));
                }
            }
        }
        out
    }
}
