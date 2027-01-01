//! British Forward Assembly upgrades and retreat points.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::requirements::Requirement;
use crate::SimWorld;

/// A Forward Assembly upgrade under way.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaResearch {
    pub upgrade: ForwardAssemblyUpgrade,
    pub remaining_secs: f32,
    pub total_secs: f32,
}

// ---- BUG-228: Forward Assembly upgrades -----------------------------------------------------

/// The two stock Forward Assembly (`brit_forward_hq_mp`) upgrades, mutually exclusive.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ForwardAssemblyUpgrade {
    /// `fwd_hq_retreat_mp`: 200 MP, 30 s. Infantry retreat here when it is nearer than
    /// the HQ.
    RetreatPoint,
    /// `advanced_assembly_research_medics_mp`: 60 munitions, 25 s. Two medics heal nearby
    /// infantry.
    MedicStation,
}

impl ForwardAssemblyUpgrade {
    /// The retail upgrade it is.
    pub fn retail_stem(self) -> &'static str {
        match self {
            Self::RetreatPoint => "fwd_hq_retreat_mp",
            Self::MedicStation => "advanced_assembly_research_medics_mp",
        }
    }

    /// What its file asks the player for: the retreat point a finished Company Command Post.
    /// (`live_the_forward_assembly_upgrades_ask_for_what_their_files_say` compares.)
    pub fn requires(self) -> Requirement {
        match self {
            Self::RetreatPoint => Requirement::Structure("british_building_2_mp".to_string()),
            Self::MedicStation => Requirement::default(),
        }
    }

    /// Retail `(manpower, munitions, seconds)`.
    pub fn terms(self) -> (f32, f32, f32) {
        match self {
            Self::RetreatPoint => (200.0, 0.0, 30.0),
            Self::MedicStation => (0.0, 60.0, 25.0),
        }
    }

    /// The bunker upgrade a render card for it sends ([`crate::SimCommand::UpgradeBunker`]):
    /// `Mg` stands for the retreat point (the Forward Assembly carries no MG).
    pub fn from_bunker(upgrade: crate::BunkerUpgrade) -> Option<Self> {
        match upgrade {
            crate::BunkerUpgrade::Mg => Some(Self::RetreatPoint),
            crate::BunkerUpgrade::Medic => Some(Self::MedicStation),
            crate::BunkerUpgrade::Command
            | crate::BunkerUpgrade::MedicCommand
            | crate::BunkerUpgrade::None => None,
        }
    }
}

/// What render shows on a Forward Assembly's upgrade card.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForwardAssemblyStatus {
    /// The upgrade researched or under way, if any.
    pub upgrade: Option<ForwardAssemblyUpgrade>,
    /// 0..1 while researching, 1 once done.
    pub progress: f32,
    pub done: bool,
}

/// Whether placed construction `ebp` is a British Forward Assembly.
pub fn is_forward_assembly_ebp(ebp: &str) -> bool {
    ebp == "brit_forward_hq_mp" || ebp == "brit_forward_hq_commander_mp"
}

impl SimWorld {
    /// Whether field defense `id` is a British Forward Assembly.
    pub fn is_forward_assembly(&self, defense_id: u32) -> bool {
        self.retail_placed
            .get(&defense_id)
            .is_some_and(|p| is_forward_assembly_ebp(&p.ebp))
    }

    /// The Forward Assembly upgrade state of field defense `id` (BUG-228).
    pub fn forward_assembly_status(&self, defense_id: u32) -> ForwardAssemblyStatus {
        if let Some(&u) = self.m66.fa_done.get(&defense_id) {
            return ForwardAssemblyStatus {
                upgrade: Some(u),
                progress: 1.0,
                done: true,
            };
        }
        if let Some(r) = self.m66.fa_research.get(&defense_id) {
            let progress = (1.0 - r.remaining_secs / r.total_secs.max(0.01)).clamp(0.0, 1.0);
            return ForwardAssemblyStatus {
                upgrade: Some(r.upgrade),
                progress,
                done: false,
            };
        }
        ForwardAssemblyStatus {
            upgrade: None,
            progress: 0.0,
            done: false,
        }
    }

    /// Whether `player` has what `upgrade` asks for besides its price.
    pub fn forward_assembly_upgrade_open(&self, player: crate::PlayerId, upgrade: ForwardAssemblyUpgrade) -> bool {
        self.player_meets(player, &upgrade.requires())
    }

    /// Start a Forward Assembly upgrade: paid now, ready after its retail research time.
    /// Refused while another is under way or done (they are exclusive). Returns whether it
    /// started.
    pub(crate) fn start_forward_assembly_upgrade(
        &mut self,
        player_id: crate::PlayerId,
        defense_id: u32,
        upgrade: ForwardAssemblyUpgrade,
    ) -> bool {
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
            })
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        if !self.is_forward_assembly(defense_id)
            || self.m66.fa_done.contains_key(&defense_id)
            || self.m66.fa_research.contains_key(&defense_id)
            || self.m72.cards.assemblies.contains_key(&defense_id)
            || !self.forward_assembly_upgrade_open(player_id, upgrade)
        {
            return false;
        }
        let (mp, mun, secs) = upgrade.terms();
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return false;
        };
        if p.resources.manpower < mp || p.resources.munitions < mun {
            self.note_resource_denied(player_id, mp, mun, 0.0, 0);
            return false;
        }
        p.resources.manpower -= mp;
        p.resources.munitions -= mun;
        self.m66.fa_research.insert(
            defense_id,
            FaResearch {
                upgrade,
                remaining_secs: secs,
                total_secs: secs,
            },
        );
        self.push_ticker(x, z, "RESEARCHING", crate::TickerKind::Xp);
        true
    }

    pub(crate) fn step_forward_assembly_research(&mut self) {
        // A destroyed assembly loses its research and its upgrade.
        let gone: Vec<u32> = self
            .m66
            .fa_research
            .keys()
            .chain(self.m66.fa_done.keys())
            .copied()
            .filter(|id| {
                !self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == *id && !d.destroyed && d.hp > 0.0)
            })
            .collect();
        for id in gone {
            self.m66.fa_research.remove(&id);
            self.m66.fa_done.remove(&id);
        }
        let mut finished = Vec::new();
        for (id, r) in &mut self.m66.fa_research {
            r.remaining_secs -= crate::SIM_DT;
            if r.remaining_secs <= 0.0 {
                finished.push((*id, r.upgrade));
            }
        }
        for (id, upgrade) in finished {
            self.m66.fa_research.remove(&id);
            self.m66.fa_done.insert(id, upgrade);
            if let Some(d) = self.field_defenses.iter().find(|d| d.id == id) {
                let (x, z) = (d.x, d.z);
                let label = match upgrade {
                    ForwardAssemblyUpgrade::RetreatPoint => "RETREAT POINT READY!",
                    ForwardAssemblyUpgrade::MedicStation => "MEDICAL STATION READY!",
                };
                self.push_ticker(x, z, label, crate::TickerKind::Xp);
            }
        }
    }

    /// Whether Forward Assembly `id` has finished `upgrade`.
    pub(crate) fn forward_assembly_has(
        &self,
        defense_id: u32,
        upgrade: ForwardAssemblyUpgrade,
    ) -> bool {
        self.m66.fa_done.get(&defense_id) == Some(&upgrade)
    }

    /// Forward Assemblies with a finished retreat point `player_id`'s infantry may retreat
    /// to: `(x, z)`.
    pub fn forward_assembly_retreat_points(&self, player_id: crate::PlayerId) -> Vec<(f32, f32)> {
        if self.m66.forward_retreat_off.contains(&player_id) {
            return Vec::new();
        }
        self.m66
            .fa_done
            .iter()
            .filter(|(_, u)| **u == ForwardAssemblyUpgrade::RetreatPoint)
            .filter_map(|(id, _)| {
                self.field_defenses
                    .iter()
                    .find(|d| d.id == *id && d.owner == player_id && !d.destroyed && d.hp > 0.0)
                    .map(|d| (d.x, d.z))
            })
            .chain(self.m72_retreat_posts(player_id))
            .collect()
    }
}
