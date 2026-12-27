//! PT-14: the squad card's side of the per-squad upgrade queue. A squad fits one upgrade
//! at a time; the ones bought meanwhile wait behind it (`SimWorld::squad_upgrade_queue`).
//! This module says which upgrades a squad may still buy while it is busy, and where a
//! waiting one stands so its tile can show the place and a right click can cancel it.

use super::*;
use poz2_sim::{QueuedUpgradeView, UPGRADE_QUEUE_MAX};

/// Weapon slots a package fills once it is fitted.
fn package_slots(upgrade: SquadUpgrade) -> u8 {
    match upgrade {
        SquadUpgrade::Ptrs | SquadUpgrade::Dp28 => 2,
        up if up.is_droppable_weapon() => 1,
        _ => 0,
    }
}

/// Whether another upgrade may join `queue`.
pub(super) fn has_room(queue: &[QueuedUpgradeView]) -> bool {
    queue.iter().filter(|q| !q.fitting).count() < UPGRADE_QUEUE_MAX
}

/// Whether queue entry `q` of `sq` is the package `upgrade`, bought as a package or as the
/// kit's own flamethrower button.
fn is_package(world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad, q: &QueuedUpgradeView, upgrade: SquadUpgrade) -> bool {
    q.package == Some(upgrade)
        || (upgrade == SquadUpgrade::Flamethrower
            && world
                .squad_kit(sq)
                .and_then(|kit| kit.upgrade(&q.stem))
                .is_some_and(|u| u.archetype == poz2_sim::UpgradeArchetype::Flamethrower))
}

/// Whether queue entry `q` is the kit upgrade `stem`. Jaeger packages, Heavy Engineers and
/// the half-track's Quad .50 are bought on the kit card and wait as something else.
fn is_kit_stem(q: &QueuedUpgradeView, stem: &str) -> bool {
    q.stem == stem
        || (q.commander.is_some()
            && poz2_sim::commanders::commander_weapon_packages::commander_upgrade_for_kit_stem(stem) == q.commander)
        || (q.package == Some(SquadUpgrade::QuadFifty) && poz2_sim::vehicles::quad_halftrack::is_m5_quad_stem(stem))
}

fn is_commander(q: &QueuedUpgradeView, upgrade: CommanderSquadUpgrade) -> bool {
    q.commander == Some(upgrade) || q.stem == commander_upgrade_stem(upgrade)
}

/// `sq` as it will stand once everything in `queue` is fitted.
fn with_queue_fitted(
    world: &poz2_sim::SimWorld,
    sq: &poz2_sim::Squad,
    queue: &[QueuedUpgradeView],
) -> poz2_sim::Squad {
    let mut out = sq.clone();
    out.pending_upgrade = None;
    out.quad_fifty_install_secs = 0.0;
    for q in queue {
        if let Some(up) = q.package {
            out.weapon_slots_max = out.weapon_slots_max.saturating_sub(package_slots(up));
            match up {
                SquadUpgrade::SevenMan => out.has_seven_man = true,
                SquadUpgrade::MineSweeper => out.has_minesweeper = true,
                SquadUpgrade::QuadFifty => out.has_quad_fifty = true,
                _ => out.squad_upgrades.push(up),
            }
        }
        out.commander_upgrades.extend(q.commander);
        out.has_flamethrower |= is_package(world, sq, q, SquadUpgrade::Flamethrower);
    }
    out
}

/// What the sim sells `sq` once `planned` stands: its rules by army and role, for the time a
/// package is being fitted and `SimWorld::squad_available_upgrades` lists nothing.
fn sold_after_queue(world: &poz2_sim::SimWorld, planned: &poz2_sim::Squad, upgrade: SquadUpgrade) -> bool {
    let Some(faction) = world.players.get(planned.owner as usize).map(|p| p.faction) else {
        return false;
    };
    let excluded = || planned.commander_upgrades.iter().any(|u| u.excludes_squad_upgrade().contains(&upgrade));
    let by_role = infer_special_upgrades_from_squad(faction, planned)[squad_upgrade_index(upgrade)];
    let sold = match upgrade {
        SquadUpgrade::SevenMan => {
            let guards = faction == Faction::Soviet
                && planned.role != SquadRole::Pioneer
                && planned.display_name.to_ascii_lowercase().contains("guard")
                && !planned.has_seven_man;
            (by_role || guards)
                && world.mobilize_reserves_active(planned.owner)
                && (guards || !poz2_sim::seven_man_blocked(planned))
                && !excluded()
        }
        SquadUpgrade::AmbushCamo => {
            faction == Faction::Wehrmacht
                && world.has_doctrine_unlock(planned.owner, poz2_sim::DoctrineUnlock::AmbushCamouflage)
                && !planned.has_upgrade(SquadUpgrade::AmbushCamo)
                && poz2_sim::ambush_camo_squad(planned)
        }
        SquadUpgrade::Bar | SquadUpgrade::Bazooka => {
            (by_role || poz2_sim::is_usf_officer(&planned.retail_squad))
                && world.weapon_racks_in_reach(planned.owner, planned.x, planned.z)
        }
        SquadUpgrade::Bren | SquadUpgrade::Piat => by_role && world.british_rack_in_reach_of(planned, upgrade),
        _ => by_role && !excluded(),
    };
    sold && (is_rack_pickup(upgrade)
        || world.squad_kit(planned).is_none_or(|kit| poz2_sim::kit_allows_legacy_upgrade(kit, upgrade)))
}

/// The packages `squad_id` may buy now, behind whatever it is fitting already.
pub(super) fn package_offers(world: &poz2_sim::SimWorld, squad_id: SquadId) -> Vec<SquadUpgrade> {
    let queue = world.squad_upgrade_queue(squad_id);
    if queue.is_empty() {
        return world.squad_available_upgrades(squad_id);
    }
    let Some(sq) = world.squads.get(&squad_id) else {
        return Vec::new();
    };
    if sq.models == 0 || sq.retreating || !has_room(&queue) {
        return Vec::new();
    }
    let planned = with_queue_fitted(world, sq, &queue);
    let mut out: Vec<SquadUpgrade> = if sq.pending_upgrade.is_some() || sq.quad_fifty_install_secs > 0.0 {
        ALL_SQUAD_UPGRADES
            .into_iter()
            .filter(|up| sold_after_queue(world, &planned, *up))
            .collect()
    } else {
        world.squad_available_upgrades(squad_id)
    };
    let engineer_package = planned.has_minesweeper || planned.has_flamethrower;
    out.retain(|up| {
        !(up.is_droppable_weapon() && !planned.has_free_weapon_slot()
            || matches!(up, SquadUpgrade::MineSweeper | SquadUpgrade::Flamethrower) && engineer_package
            || !is_rack_pickup(*up) && queue.iter().any(|q| is_package(world, sq, q, *up))
            || *up == SquadUpgrade::SevenMan && planned.has_seven_man)
    });
    out
}

/// Whether `squad_id` still has a weapon slot for one more pick-up, and room to queue it,
/// once everything it bought is fitted.
pub(crate) fn takes_another_weapon(world: &poz2_sim::SimWorld, squad_id: SquadId) -> bool {
    let queue = world.squad_upgrade_queue(squad_id);
    world.squads.get(&squad_id).is_some_and(|sq| {
        has_room(&queue) && with_queue_fitted(world, sq, &queue).has_free_weapon_slot()
    })
}

/// The packages `squad_id` has bought and not fitted yet.
pub(super) fn packages_under_way(world: &poz2_sim::SimWorld, squad_id: SquadId) -> Vec<SquadUpgrade> {
    let queue = world.squad_upgrade_queue(squad_id);
    let Some(sq) = world.squads.get(&squad_id).filter(|_| !queue.is_empty()) else {
        return Vec::new();
    };
    ALL_SQUAD_UPGRADES
        .into_iter()
        .filter(|up| queue.iter().any(|q| is_package(world, sq, q, *up)))
        .collect()
}

/// Whether `squad_id` may buy `upgrade` behind what it is fitting already.
pub(super) fn commander_upgrade_open(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    squad_id: SquadId,
    upgrade: CommanderSquadUpgrade,
) -> bool {
    let queue = world.squad_upgrade_queue(squad_id);
    has_room(&queue)
        && !queue.iter().any(|q| is_commander(q, upgrade))
        && world.commander_unlocked_squad_upgrades(pid, squad_id).contains(&upgrade)
}

/// Selected squads in the order a click serves them: the one with the least to fit first.
pub(super) fn by_shortest_queue(world: &poz2_sim::SimWorld, mut ids: Vec<SquadId>) -> Vec<SquadId> {
    ids.sort_by_cached_key(|id| (world.squad_upgrade_queue(*id).len(), *id));
    ids
}

/// Where a bought upgrade waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct QueuePlace {
    pub squad_id: SquadId,
    /// `index` of [`SimCommand::CancelQueuedSquadUpgrade`].
    pub index: u8,
    /// 1 for the next one to be fitted.
    pub turn: usize,
}

impl QueuePlace {
    pub fn badge(self) -> String {
        format!("Queue {}", self.turn)
    }

    pub fn tooltip_line(self) -> String {
        match self.turn {
            1 => "Paid for and next to be fitted.".to_string(),
            n => format!("Paid for and waiting: number {n} in this squad's queue."),
        }
    }

    pub fn cancel(self) -> SimCommand {
        SimCommand::CancelQueuedSquadUpgrade {
            squad_id: self.squad_id,
            index: self.index,
        }
    }
}

/// The last waiting entry of `queue` that `wanted` accepts.
fn waiting_place(
    squad_id: SquadId,
    queue: &[QueuedUpgradeView],
    wanted: impl Fn(&QueuedUpgradeView) -> bool,
) -> Option<QueuePlace> {
    queue
        .iter()
        .enumerate()
        .filter(|(_, q)| !q.fitting)
        .enumerate()
        .filter(|(_, (_, q))| wanted(q))
        .last()
        .map(|(n, (index, _))| QueuePlace {
            squad_id,
            index: index as u8,
            turn: n + 1,
        })
}

/// Where the upgrade of tile `action` waits in a selected squad's queue. The kit card's
/// tiles carry their own queue ([`KitCard::queue_place`]).
pub(super) fn tile_queue_place(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    action: GuiAction,
) -> Option<QueuePlace> {
    if !matches!(action, GuiAction::SquadUpgrade(_) | GuiAction::UpgradeSquadCommander(_)) {
        return None;
    }
    owned_live_selection(world, pid, ctrl).into_iter().find_map(|sq| {
        waiting_place(sq.id, &world.squad_upgrade_queue(sq.id), |q| match action {
            GuiAction::SquadUpgrade(up) => is_package(world, sq, q, up),
            GuiAction::UpgradeSquadCommander(up) => is_commander(q, up),
            _ => false,
        })
    })
}

/// [`tile_queue_place`] while no other selected squad could buy the upgrade, so the tile
/// stands for the waiting one and not for a purchase.
pub(super) fn tile_shows_queue(
    world: &poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    action: GuiAction,
) -> Option<QueuePlace> {
    let place = tile_queue_place(world, pid, ctrl, action)?;
    let open = match action {
        GuiAction::SquadUpgrade(up) => ctrl
            .selected
            .iter()
            .any(|id| world.squads.get(id).is_some_and(|s| s.owner == pid) && package_offers(world, *id).contains(&up)),
        GuiAction::UpgradeSquadCommander(up) => commander_upgrade_squad(world, pid, ctrl, up).is_some(),
        _ => false,
    };
    (!open).then_some(place)
}

impl KitCard {
    /// Where upgrade button `i` waits in the squad's queue.
    pub(super) fn queue_place(&self, i: usize) -> Option<QueuePlace> {
        let stem = &self.upgrades.get(i)?.spec.stem;
        waiting_place(self.squad?, &self.queue, |q| is_kit_stem(q, stem))
    }
}

/// Kit upgrade buttons read the queue: a waiting upgrade carries no lock, and one that what
/// is bought rules out (the other package of its button, or one it excludes) says so.
pub(super) fn settle_kit_upgrades(
    kit: Option<&poz2_sim::RetailSquadKit>,
    queue: &[QueuedUpgradeView],
    upgrades: &mut [poz2_sim::RetailUpgradeView],
) {
    use poz2_sim::UpgradeLockReason as R;
    use poz2_sim::vehicles::universal_carrier::is_uc_upgrade_stem;
    for u in upgrades.iter_mut().filter(|u| !u.installed && !u.in_progress) {
        if queue.iter().any(|q| is_kit_stem(q, &u.spec.stem)) {
            u.locked_reason = None;
            continue;
        }
        let ruled_out = queue.iter().any(|q| {
            let same_button = kit
                .and_then(|k| k.upgrade(&q.stem))
                .is_some_and(|o| o.archetype == u.spec.archetype && o.ui_pos_raw == u.spec.ui_pos_raw);
            same_button
                || u.spec.forbidden.iter().any(|f| f.strip_prefix("squad:") == Some(q.stem.as_str()))
                || (is_uc_upgrade_stem(&q.stem) && is_uc_upgrade_stem(&u.spec.stem))
        });
        if ruled_out && matches!(u.locked_reason, None | Some(R::Resources)) {
            u.locked_reason = Some(R::MutuallyExclusive);
        }
    }
}

#[cfg(test)]
#[path = "upgrade_queue_tests.rs"]
mod tests;
