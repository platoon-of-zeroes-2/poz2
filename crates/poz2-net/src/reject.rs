//! Why a host let a connection go.
//!
//! Every host says so in words before it closes a line ([`crate::ServerMsg::Error`],
//! [`crate::NetMsg::Error`]). The wire carries nothing else: a peer on another build has to be
//! able to read it, for a version mismatch above all. [`RejectKind::of`] reads the kind back out
//! of the words, so that a program can tell "try again" from "this will never work".

/// Told to a connection whose seat was taken over by a newer one with the same token.
pub(crate) const SUPERSEDED: &str =
    "replaced: you joined this match again from another connection, so this one was closed";
/// Told to everybody when a host closes its lobby.
pub(crate) const ROOM_CLOSED: &str = "room closed: the host closed this room";
/// Told to somebody who asks for a room this server does not have (any more).
pub(crate) const ROOM_GONE: &str = "room closed: that match is over or was called off";
/// Told to a player whose seat the host gave to the AI, closed or cut off with a smaller map.
pub(crate) const SEAT_TAKEN: &str = "seat closed: the host closed your seat in this room";
/// Told to a spectator of a match with [`crate::SpectatorPolicy::Disabled`].
pub(crate) const SPECTATING_DISABLED: &str = "Spectating is disabled for this match.";
/// Told to a connection beyond the host's limit.
pub(crate) const HOST_BUSY: &str = "host busy: too many connections are open already, try again in a moment";
/// Told to a player whose address holds its share of a server's custom rooms
/// ([`crate::SessionHub::limit_rooms_per_address`]).
pub(crate) const TOO_MANY_ROOMS: &str =
    "host busy: players from your address have enough rooms on this server already; join one of them, or close one first";
/// Told to a connection that never said hello.
pub(crate) const NO_HELLO: &str = "connection timed out: your game never said hello";
/// Told to a player the host heard nothing from.
pub(crate) const SILENT: &str = "connection timed out: the host heard nothing from you";
/// Told to a player whose world would not agree with the match, again and again.
pub(crate) const RESYNC_FAILED: &str = "resync failed three times";
/// Told to a player whose game is out of step and could not be brought back.
pub(crate) const OUT_OF_STEP: &str = "out of step: your game no longer matched the host's; rejoin to come back into the match";
/// Told to a player the others waited for long enough while their game was being resynced.
pub(crate) const RESYNC_OVERDUE: &str = "connection timed out: your game did not load the match in time";
/// Told to a player who comes back to a match with more to replay than fits down the line.
pub(crate) const TOO_LONG: &str = "rejoin refused: this match has run too long to be replayed to a returning player";
/// What a client tells itself when the line closed without a word.
pub(crate) const NO_ANSWER: &str =
    "no answer: the connection closed before the host let you in; the room may be closed or on another POZ2 build";
/// What a client tells itself when the line is open and nobody speaks.
pub(crate) const NO_WELCOME: &str = "no answer: connected, but the host never answered; the room may be closed";

/// Told to a client whose messages cannot be read: most likely it speaks a newer or older
/// protocol.
pub(crate) fn unreadable() -> String {
    format!(
        "version mismatch: the host ({}) cannot read your game's messages; run the same POZ2 build",
        poz2_version::build_version_label()
    )
}

/// What a client tells itself when it cannot read the host.
pub(crate) fn unreadable_host() -> String {
    format!(
        "version mismatch: your game ({}) cannot read the host's messages; run the same POZ2 build",
        poz2_version::build_version_label()
    )
}

/// What kind of refusal a host's words are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectKind {
    /// The two sides run different builds.
    VersionMismatch,
    /// Other mods or other unit stats than the host's.
    SetupMismatch,
    /// Every seat is taken.
    Full,
    /// The match is running and this is not one of its players.
    AlreadyStarted,
    /// The token of a rejoin means nothing to this host: the room was reset, or it is another.
    BadToken,
    /// The same player joined again elsewhere. Rejoining from here would push that one out.
    Superseded,
    /// The room, or the player's seat in it, is gone.
    Closed,
    /// The host cannot take another connection right now.
    Busy,
    /// Nobody answered, or the host could not be reached.
    Unreachable,
    /// One side heard nothing from the other for too long.
    TimedOut,
    /// This game cannot be brought in step with the match any more.
    ResyncFailed,
    /// Anything else, a refused order or chat line among it.
    Other,
}

impl RejectKind {
    /// The kind of a host's message.
    pub fn of(message: &str) -> Self {
        const STARTS: [(&str, RejectKind); 24] = [
            ("version mismatch", RejectKind::VersionMismatch),
            ("mod mismatch", RejectKind::SetupMismatch),
            ("stats mismatch", RejectKind::SetupMismatch),
            ("ranked automatch requires", RejectKind::SetupMismatch),
            ("lobby is full", RejectKind::Full),
            ("spectator seats are full", RejectKind::Full),
            ("match already started", RejectKind::AlreadyStarted),
            ("match in progress", RejectKind::AlreadyStarted),
            ("unknown rejoin token", RejectKind::BadToken),
            ("unknown reconnect token", RejectKind::BadToken),
            ("rejoin seat is gone", RejectKind::BadToken),
            ("replaced:", RejectKind::Superseded),
            ("room closed", RejectKind::Closed),
            ("this match was called off", RejectKind::Closed),
            ("the match was called off", RejectKind::Closed),
            ("seat closed", RejectKind::Closed),
            ("spectating is disabled", RejectKind::Closed),
            ("host busy", RejectKind::Busy),
            ("no answer", RejectKind::Unreachable),
            ("host unreachable", RejectKind::Unreachable),
            ("connection timed out", RejectKind::TimedOut),
            ("resync failed", RejectKind::ResyncFailed),
            (TOO_LONG, RejectKind::ResyncFailed),
            ("this match has moved", RejectKind::Closed),
        ];
        let text = message.trim_start().to_ascii_lowercase();
        STARTS.iter().find(|(start, _)| text.starts_with(start)).map_or(Self::Other, |(_, kind)| *kind)
    }

    /// Trying again with the same game, the same setup and the same token ends the same way, so
    /// nothing should do it by itself.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::VersionMismatch
                | Self::SetupMismatch
                | Self::AlreadyStarted
                | Self::BadToken
                | Self::Superseded
                | Self::Closed
                | Self::ResyncFailed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_a_host_gives_is_recognized() {
        let conflict = crate::session::rejoin_conflict("0.1.0+aaaaaaa", "0.2.0+bbbbbbb").unwrap();
        let mods = crate::ModSet { active_mods: vec!["a@1".into()], mod_set_hash: "ff".into() };
        let mods = mods.conflict_with_host(&crate::ModSet::default()).unwrap();
        let stats = crate::stats_conflict(&"a".repeat(64), &"b".repeat(64)).unwrap();
        for (message, kind, last) in [
            (unreadable().as_str(), RejectKind::VersionMismatch, true),
            (&unreadable_host(), RejectKind::VersionMismatch, true),
            (&conflict, RejectKind::VersionMismatch, true),
            (&mods, RejectKind::SetupMismatch, true),
            (&stats, RejectKind::SetupMismatch, true),
            (crate::RANKED_STATS_REFUSAL, RejectKind::SetupMismatch, true),
            (SUPERSEDED, RejectKind::Superseded, true),
            (ROOM_CLOSED, RejectKind::Closed, true),
            (ROOM_GONE, RejectKind::Closed, true),
            (SEAT_TAKEN, RejectKind::Closed, true),
            (SPECTATING_DISABLED, RejectKind::Closed, true),
            (HOST_BUSY, RejectKind::Busy, false),
            (TOO_MANY_ROOMS, RejectKind::Busy, false),
            (NO_HELLO, RejectKind::TimedOut, false),
            (SILENT, RejectKind::TimedOut, false),
            (RESYNC_FAILED, RejectKind::ResyncFailed, true),
            (TOO_LONG, RejectKind::ResyncFailed, true),
            (NO_ANSWER, RejectKind::Unreachable, false),
            (NO_WELCOME, RejectKind::Unreachable, false),
            ("commands rejected: too many for one tick", RejectKind::Other, false),
        ] {
            assert_eq!(RejectKind::of(message), kind, "{message}");
            assert_eq!(kind.is_final(), last, "{message}");
        }
    }
}
