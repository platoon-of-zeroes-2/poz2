//! The lobby's commanders and bulletins, sent into the match as a lockstep order.

use super::*;

/// The lobby's three commanders and bulletins as the lockstep order every peer applies
/// (BUG-290).
pub(crate) fn retail_loadout_command(req: &lobby::LaunchMatchRequest) -> SimCommand {
    SimCommand::SetRetailLoadout {
        commanders: req.local_retail_commanders.map(Some),
        bulletins: req.local_retail_bulletins,
    }
}

/// Send a session seat's loadout the moment its match starts. The map still has to load,
/// and the sim only takes a loadout in the first seconds, so this cannot wait for the
/// world. A spectator has no seat and sends nothing.
pub(crate) fn send_session_loadout(link: &mut impl SessionLink, req: &lobby::LaunchMatchRequest) {
    if link.seat().is_some() {
        let _ = link.send_msg(poz2_net::NetMsg::Commands { commands: vec![retail_loadout_command(req)] });
    }
}
