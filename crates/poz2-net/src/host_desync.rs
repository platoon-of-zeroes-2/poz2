//! What a LAN or P2P host does when a guest's match is no longer its own.
//!
//! Guests report the hash of their world for the ticks the host sent one with
//! ([`ClientMsg::StateHash`]). The first one that differs stops the match for everybody: each
//! player is told who fell out of step ([`ResyncMsg::DesyncAlert`]), and the host's game stops
//! sealing ticks while [`NetHost::is_desync_paused`]. It hands in its own world
//! ([`NetHost::provide_resync_snapshot`]), which a guest gets when it asks for it
//! ([`ClientMsg::RequestResync`]). Once every guest has loaded it the match goes on by itself.

use std::collections::BTreeSet;

use super::{Inner, NetHost, Shared, deliver, deliver_frame, hang_up};
use crate::protocol::{MAX_FRAME_BYTES, NetMessage, ResyncMsg, ServerMsg, SlotController, TickBundle, json_len};
use crate::reject;

/// Room in a [`ResyncMsg::ResyncSnapshot`] frame for everything but the world and its ticks.
const FRAME_HEADROOM: usize = 64 * 1024;

/// What the hosting game has to know and do when a guest falls out of step. Drained by
/// [`NetHost::poll_desync_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesyncEvent {
    /// The worlds of `players` (lobby seats, called `names`) differ from the host's since `tick` at
    /// the latest. Every guest is told too. Stop the match until [`DesyncEvent::Resolved`].
    Detected {
        tick: u64,
        players: Vec<u8>,
        names: Vec<String>,
    },
    /// Hand in the present world with [`NetHost::provide_resync_snapshot`]: a guest needs it.
    SnapshotWanted,
    /// Every guest is in step again, or gone: the match goes on.
    Resolved,
}

/// The host's side of keeping every guest in step.
#[derive(Debug, Default)]
pub(super) struct Resync {
    /// Seats whose world differs from the host's. The match waits while there are any.
    out_of_step: BTreeSet<u8>,
    /// Seats that asked for the host's world and have not got it yet.
    asked: BTreeSet<u8>,
    /// The world to send, if it is still good.
    snapshot: Option<Snapshot>,
    /// Seats a world was sent to, with its tick and hash, until they say it is loaded.
    sent: Vec<(u8, u64, u64)>,
    /// Reports from before this tick are about the world a seat has thrown away.
    in_step_since: Vec<(u8, u64)>,
}

#[derive(Debug, Clone)]
struct Snapshot {
    tick: u64,
    state_hash: u64,
    packed: Vec<u8>,
}

impl Resync {
    /// Another match, or none: nothing of the last one counts.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn forget(&mut self, seat: u8) {
        self.out_of_step.remove(&seat);
        self.asked.remove(&seat);
        self.sent.retain(|(id, ..)| *id != seat);
        self.in_step_since.retain(|(id, _)| *id != seat);
    }
}

impl NetHost {
    /// Non-blocking drain of what happened to guests out of step since the last call.
    #[must_use]
    pub fn poll_desync_events(&self) -> Vec<DesyncEvent> {
        let rx = self.desyncs.lock().unwrap_or_else(|err| err.into_inner());
        rx.try_iter().collect()
    }

    /// A guest is playing another match than the host, and everybody has been told. Seal no tick
    /// until this is over ([`DesyncEvent::Resolved`]).
    pub fn is_desync_paused(&self) -> bool {
        !self.shared.lock().resync.out_of_step.is_empty()
    }

    /// The seats whose world differs from the host's.
    pub fn desynced_players(&self) -> Vec<u8> {
        self.shared.lock().resync.out_of_step.iter().copied().collect()
    }

    /// Answer to [`DesyncEvent::SnapshotWanted`]: the host's world as it stands before the orders of
    /// `tick`, its hash and its serialized bytes. Guests that asked get it now, others when they do.
    /// `Err` when it is too large to send; such a player has to rejoin.
    pub fn provide_resync_snapshot(&self, tick: u64, state_hash: u64, bytes: &[u8]) -> Result<(), String> {
        let packed = crate::GamePeer::pack_snapshot(bytes);
        if packed.len().div_ceil(3) * 4 + FRAME_HEADROOM > MAX_FRAME_BYTES {
            return Err("this match is too large to send to a player; they have to rejoin".to_string());
        }
        let mut inner = self.shared.lock();
        inner.resync.snapshot = Some(Snapshot { tick, state_hash, packed });
        for seat in std::mem::take(&mut inner.resync.asked) {
            inner.send_world(seat);
        }
        Ok(())
    }

    /// Go on without the players who are out of step: they are let go and may rejoin. For a guest
    /// whose game cannot load the host's world.
    pub fn drop_desynced_players(&self) {
        let mut inner = self.shared.lock();
        for seat in inner.resync.out_of_step.clone() {
            let conn = inner.conns.iter().find(|conn| conn.player_id == Some(seat));
            if let Some(id) = conn.map(|conn| conn.id) {
                inner.send_to(id, ServerMsg::Error { message: reject::OUT_OF_STEP.to_string() });
                hang_up(&self.shared, &mut inner, id);
            }
        }
    }
}

/// `seat` says its world before the orders of `tick` hashes to `hash`.
pub(super) fn state_hash(shared: &Shared, inner: &mut Inner, seat: u8, tick: u64, hash: u64) {
    if inner.resync.in_step_since.iter().any(|(id, since)| *id == seat && tick < *since) {
        return;
    }
    let Some(expected) = inner.bundle(tick).and_then(|bundle| bundle.host_state_hash) else {
        return;
    };
    if hash == expected || !inner.resync.out_of_step.insert(seat) {
        return;
    }
    let players: Vec<u8> = inner.resync.out_of_step.iter().copied().collect();
    let names: Vec<String> = players.iter().map(|id| inner.name_of(*id)).collect();
    // A world from before the drift is as good as any, but asking for the present one makes the
    // catch-up short.
    if players.len() == 1 {
        inner.resync.snapshot = None;
        let _ = shared.desyncs.send(DesyncEvent::SnapshotWanted);
    }
    inner.broadcast_frame(&NetMessage::Resync(ResyncMsg::DesyncAlert { tick, players: players.clone(), names: names.clone() }));
    let _ = shared.desyncs.send(DesyncEvent::Detected { tick, players, names });
}

/// `seat` wants the host's world, because it was told it is out of step or its player thinks so.
pub(super) fn request(shared: &Shared, inner: &mut Inner, seat: u8) -> Result<(), String> {
    if !inner.lobby.started {
        return Err("no match to resync with".to_string());
    }
    if inner.resync.out_of_step.contains(&seat) && inner.resync.snapshot.is_some() {
        inner.send_world(seat);
    } else if inner.resync.asked.insert(seat) {
        let _ = shared.desyncs.send(DesyncEvent::SnapshotWanted);
    }
    Ok(())
}

/// `seat` loaded the world sent to it, which hashes to `hash` there.
pub(super) fn acknowledge(shared: &Shared, inner: &mut Inner, seat: u8, tick: u64, hash: u64) {
    let Some(at) = inner.resync.sent.iter().position(|(id, sent, _)| *id == seat && *sent == tick) else {
        return;
    };
    let (_, _, expected) = inner.resync.sent.remove(at);
    if hash != expected {
        let message = "resync failed: your game could not load the host's match. Try again, or leave and rejoin.";
        if let Some(conn) = inner.conns.iter().find(|conn| conn.player_id == Some(seat)) {
            deliver(&conn.outbox, ServerMsg::Error { message: message.to_string() });
        }
        return;
    }
    inner.resync.in_step_since.retain(|(id, _)| *id != seat);
    inner.resync.in_step_since.push((seat, tick));
    if inner.resync.out_of_step.remove(&seat) {
        resolved(shared, inner);
    }
}

/// `seat` is gone or plays a fresh world: whatever it was out of step with is over.
pub(super) fn left(shared: &Shared, inner: &mut Inner, seat: u8) {
    let was_out = inner.resync.out_of_step.contains(&seat);
    inner.resync.forget(seat);
    if was_out {
        resolved(shared, inner);
    }
}

/// Let the match go on once nobody is out of step.
fn resolved(shared: &Shared, inner: &mut Inner) {
    if !inner.resync.out_of_step.is_empty() {
        return;
    }
    inner.resync.snapshot = None;
    inner.broadcast_frame(&NetMessage::Resync(ResyncMsg::DesyncResolved { tick: inner.current_tick }));
    let _ = shared.desyncs.send(DesyncEvent::Resolved);
}

impl Inner {
    fn bundle(&self, tick: u64) -> Option<&TickBundle> {
        let at = self.history.binary_search_by_key(&tick, |bundle| bundle.tick).ok()?;
        self.history.get(at)
    }

    fn name_of(&self, seat: u8) -> String {
        let slot = self.lobby.slots.iter().find(|slot| slot.player_id == seat);
        let name = match slot.map(|slot| &slot.controller) {
            Some(SlotController::Human { name, .. }) => name.as_str(),
            _ => "",
        };
        super::fallback_name(name, seat)
    }

    /// Send `seat` the host's world and every tick since. What does not fit into the frame
    /// follows as ordinary ticks.
    fn send_world(&mut self, seat: u8) {
        let Some(Snapshot { tick, state_hash, packed }) = self.resync.snapshot.clone() else {
            return;
        };
        let Some(outbox) = self.conns.iter().find(|conn| conn.player_id == Some(seat)).map(|conn| conn.outbox.clone())
        else {
            return;
        };
        let budget = MAX_FRAME_BYTES - FRAME_HEADROOM - (packed.len().div_ceil(3) * 4).min(MAX_FRAME_BYTES - FRAME_HEADROOM);
        let since = &self.history[self.history.partition_point(|bundle| bundle.tick < tick)..];
        let mut used = 0usize;
        let fits = since
            .iter()
            .take_while(|bundle| {
                used += json_len(bundle) + 1;
                used <= budget
            })
            .count();
        let (first, rest) = since.split_at(fits);
        let world = ResyncMsg::ResyncSnapshot { tick, state_hash, snapshot_bytes: packed, catch_up: first.to_vec() };
        deliver_frame(&outbox, &NetMessage::Resync(world));
        for bundle in rest {
            deliver(&outbox, ServerMsg::TickAdvance(bundle.clone()));
        }
        self.resync.sent.retain(|(id, ..)| *id != seat);
        self.resync.sent.push((seat, tick, state_hash));
    }
}
