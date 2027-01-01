//! Team weapons manned by the squad that captured them.
//!
//! * **Captured team weapons (BUG-408).** The capturer's own crew mans the gun
//!   ([`Squad::captured_crew_stem`], [`Squad::crew_faction`]).
//! * **Raketenwerfer (BUG-409).** The one AT gun allowed into a building.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Faction, Squad, UnitBlueprintStats};

impl Squad {
    /// The squad stem its soldiers come from: a captured gun's capturer crew
    /// ([`Squad::captured_crew_stem`], BUG-408), else its own [`Squad::retail_squad`].
    pub fn crew_stem(&self) -> &str {
        self.captured_crew_stem
            .as_deref()
            .unwrap_or(self.retail_squad.as_str())
    }
}

/// BUG-408: crew `gun` (another army's team weapon) with `crew_faction`'s own crew of the
/// same role (`crew_bp`): its stem for the renderer and reinforcing, its soldiers' health.
pub fn crew_captured_weapon(gun: &mut Squad, crew_faction: Faction, crew_bp: &UnitBlueprintStats) {
    gun.crew_faction = Some(crew_faction);
    gun.captured_crew_stem = Some(crew_bp.retail_squad.clone()).filter(|s| !s.is_empty());
    if crew_bp.hp_per_model > 0.0 {
        gun.hp_per_model = crew_bp.hp_per_model;
        for hp in &mut gun.model_hps {
            *hp = hp.min(crew_bp.hp_per_model);
        }
        gun.current_model_hp = gun.model_hps.last().copied().unwrap_or(0.0);
    }
}

/// BUG-409: the OKW Raketenwerfer, the one AT gun retail lets into a building.
pub fn is_raketenwerfer(sq: &Squad) -> bool {
    sq.retail_squad.contains(RAKETENWERFER)
}

const RAKETENWERFER: &str = "raketenwerfer";

/// BUG-409: an AT gun that may not garrison: every one but the Raketenwerfer.
pub fn at_gun_kept_out_of_buildings(sq: &Squad) -> bool {
    gun_kept_out_of_buildings(sq.role, &sq.retail_squad)
}

/// [`at_gun_kept_out_of_buildings`] for a unit that nobody has fielded yet.
pub(crate) fn gun_kept_out_of_buildings(role: crate::SquadRole, retail_squad: &str) -> bool {
    role == crate::SquadRole::AtGun && !retail_squad.contains(RAKETENWERFER)
}
