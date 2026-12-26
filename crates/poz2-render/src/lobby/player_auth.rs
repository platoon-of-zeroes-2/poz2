//! Proving to a matchmaker who the player is, with the key this installation keeps.
//!
//! A server sends a challenge when a connection opens, and a new one after every proof. Only
//! the first is answered, and a later one when the player changed their name: a connection may
//! prove itself a limited number of times.
//!
//! A verified player's name is refused to everybody who did not prove its key, so what goes out
//! under the name ([`needs_proof`]) waits until the server has checked the proof.

use std::time::{Duration, Instant};

use poz2_net::{DirectoryClient, DirectoryMsg, PlayerIdentity};

/// A server that says nothing about the proof for this long knows no player keys.
const PROOF_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq)]
pub enum AuthState {
    /// No connection, or no key to prove.
    #[default]
    Idle,
    /// The proof is on its way, or the challenge for it.
    Pending,
    Verified {
        steam_linked: bool,
        /// 0 when unrated.
        global_elo: f64,
    },
    /// Why the server knows this player by name only.
    Failed(String),
}

/// The proof of one matchmaker connection.
#[derive(Debug, Default)]
pub struct PlayerAuth {
    pub state: AuthState,
    /// The newest challenge nobody answered.
    nonce: Option<String>,
    /// The name of the last proof.
    proved_name: Option<String>,
    since: Option<Instant>,
    held: Vec<DirectoryMsg>,
}

/// Messages that claim the player's name.
fn needs_proof(msg: &DirectoryMsg) -> bool {
    matches!(
        msg,
        DirectoryMsg::QueueAutomatch(_)
            | DirectoryMsg::PartyCreate { .. }
            | DirectoryMsg::PartyJoin { .. }
            | DirectoryMsg::PartyQueue { .. }
            | DirectoryMsg::PartyQueueAi { .. }
    )
}

/// Messages that start a search.
pub(super) fn starts_search(msg: &DirectoryMsg) -> bool {
    matches!(
        msg,
        DirectoryMsg::QueueAutomatch(_) | DirectoryMsg::PartyQueue { .. } | DirectoryMsg::PartyQueueAi { .. }
    )
}

impl PlayerAuth {
    /// A new connection starts over.
    pub fn connected(&mut self, has_key: bool) {
        *self = Self::default();
        if has_key {
            self.state = AuthState::Pending;
            self.since = Some(Instant::now());
        }
    }

    pub fn challenged(&mut self, nonce_hex: String) {
        self.nonce = Some(nonce_hex);
    }

    /// Answer the open challenge as `name`, unless this connection has proved that name.
    pub fn prove(&mut self, client: &DirectoryClient, key: &PlayerIdentity, name: &str) {
        if self.proved_name.as_deref() == Some(name) {
            return;
        }
        let Some(nonce) = self.nonce.take() else { return };
        self.proved_name = Some(name.to_string());
        self.since = Some(Instant::now());
        self.state = match client.answer_challenge(key, &nonce, name) {
            Ok(()) => AuthState::Pending,
            Err(err) => AuthState::Failed(format!("{err:#}")),
        };
    }

    pub fn finished(&mut self, state: AuthState) {
        self.state = state;
    }

    /// Take `msg` if it has to wait for the proof, else give it back to be sent.
    pub fn hold(&mut self, msg: DirectoryMsg) -> Option<DirectoryMsg> {
        if self.state == AuthState::Pending && needs_proof(&msg) {
            self.held.push(msg);
            return None;
        }
        Some(msg)
    }

    /// What waited, once the wait is over: the server answered, or it never will.
    pub fn release(&mut self) -> Vec<DirectoryMsg> {
        if self.state == AuthState::Pending {
            if self.since.is_none_or(|at| at.elapsed() < PROOF_TIMEOUT) {
                return Vec::new();
            }
            self.state = AuthState::Failed("this server did not check it".into());
        }
        std::mem::take(&mut self.held)
    }

    pub fn drop_search(&mut self) {
        self.held.retain(|msg| !starts_search(msg));
    }
}
