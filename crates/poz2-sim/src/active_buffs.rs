//! What is running on a squad, for the HUD (BUG-683): [`Squad::active_buffs`].
//!
//! For the Fatherland, a sprint, Hull Down or a Command Tank's aura changed a squad's numbers
//! but nothing said so: the state sat in three private books of the world (the kit parts, the
//! army orders and the doctrine buff). Each tick they are written onto the squad itself, one
//! line an effect, with the seconds left.

use serde::{Deserialize, Serialize};

use crate::commanders::commander_cards::ARMY_PREFIX;
use crate::{RETAIL_DOCTRINE_ABILITIES, SimWorld, Squad, SquadId};

/// One timed or standing effect on a squad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveBuff {
    /// Retail stem of the ability, commander order or aura behind it.
    pub key: String,
    /// Its name in the game.
    pub name: String,
    /// Seconds left; `None` runs until it is switched off or the squad leaves the area.
    pub remaining_secs: Option<f32>,
    /// Seconds until its modifiers start (a tank still digging in); 0 once they run.
    pub starts_in_secs: f32,
}

impl Squad {
    /// The running effect of `key` (`for_the_father_land`, `german_hulldown_tanks_mp`).
    pub fn active_buff(&self, key: &str) -> Option<&ActiveBuff> {
        self.active_buffs.iter().find(|b| b.key == key)
    }
}

/// The name players know `key` by.
fn buff_name(key: &str) -> String {
    if let Some(a) = crate::command_auras::command_aura(key) {
        return a.name.to_string();
    }
    if let Some(a) = RETAIL_DOCTRINE_ABILITIES.iter().find(|a| a.key() == key) {
        return a.name.to_string();
    }
    crate::squad_kits::offline_ability_static(key)
        .map(|a| a.display_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            key.trim_end_matches("_mp")
                .split('_')
                .filter(|w| !w.is_empty())
                .map(|w| {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
}

impl SimWorld {
    /// Write what runs on every squad onto it.
    pub(crate) fn publish_active_buffs(&mut self) {
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let owner = self.squads[&id].owner;
            let mut now: Vec<ActiveBuff> = Vec::new();
            if let Some(kit) = self.m23.squads.get(&id) {
                for (k, b) in &kit.active_buffs {
                    let stem = k.rsplit_once('#').map_or(k.as_str(), |(s, _)| s);
                    let (key, left) = match stem.strip_prefix(ARMY_PREFIX) {
                        Some(card) => (
                            card,
                            self.m72
                                .cards
                                .running
                                .iter()
                                .filter(|c| c.player == owner && c.key == card)
                                .map(|c| c.left)
                                .max_by(f32::total_cmp),
                        ),
                        None => (stem, b.remaining_secs),
                    };
                    // The parts of one ability are one effect: it lasts as long as the
                    // longest, and is on when the last has started.
                    if let Some(seen) = now.iter_mut().find(|n| n.key == key) {
                        seen.remaining_secs = match (seen.remaining_secs, left) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            _ => None,
                        };
                        seen.starts_in_secs = seen.starts_in_secs.max(b.delay_secs);
                        continue;
                    }
                    let name = self.squads[&id]
                        .active_buff(key)
                        .map_or_else(|| buff_name(key), |b| b.name.clone());
                    now.push(ActiveBuff {
                        key: key.to_string(),
                        name,
                        remaining_secs: left,
                        starts_in_secs: b.delay_secs.max(0.0),
                    });
                }
            }
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if let Some(b) = sq.doctrine_buff {
                now.push(ActiveBuff {
                    key: "doctrine_buff".into(),
                    name: "Commander Order".into(),
                    remaining_secs: Some(b.remaining_secs),
                    starts_in_secs: 0.0,
                });
            }
            if !(now.is_empty() && sq.active_buffs.is_empty()) {
                sq.active_buffs = now;
            }
        }
    }
}
