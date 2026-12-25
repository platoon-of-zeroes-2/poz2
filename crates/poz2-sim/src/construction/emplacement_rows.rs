//! Which emplacements a builder's menu offers.

use crate::*;
use crate::construction::retail_constructions::offline_retail_constructions;

/// Retail mesh of the British 3-inch mortar pit (`brit_3_inch_mortar_emplacement`).
pub const BRITISH_MORTAR_PIT_RGM: &str =
    "data/art/armies/british/structures/pit_mortar/pit_mortar.rgm";

/// Mortar pit, 17-pounder and Bofors rows the sapper menu already carries.
pub fn british_emplacement_row(
    ebp: &str,
) -> Option<crate::construction::retail_constructions::RetailConstructionRow> {
    offline_retail_constructions()
        .iter()
        .find(|r| r.spec.ebp == ebp)
        .cloned()
}

// ---- BUG-276 / BUG-282: bunkers and emplacements from the live builder menus --------------

impl SimWorld {
    /// The bunker or emplacement of `kind` on builder `sbps`'s retail menu: `bunker_mp`,
    /// `fighting_position_mp`, the British pits, the PaK 43. A howitzer site, a bunker that
    /// comes with its MG and the lighter works (wire, sandbags, traps, mines) are not.
    pub(crate) fn emplacement_row(
        &self,
        sbps: &str,
        kind: FieldDefenseKind,
    ) -> Option<&construction::retail_constructions::RetailConstructionRow> {
        use construction::retail_constructions::ConstructionRuntime as R;
        if !kind.is_weapon_emplacement() {
            return None;
        }
        self.stats.retail_constructions.iter().find(|r| {
            r.builder_sbps == sbps
                && construction::engineer_constructions::howitzer_emplacement_squad(&r.spec.ebp).is_none()
                && match construction_runtime(&r.spec.ebp) {
                    R::Field(k) => k == kind,
                    R::Bunker {
                        mg: false,
                        reinforce_m,
                    } => kind == FieldDefenseKind::Bunker && reinforce_m <= 0.0,
                    _ => false,
                }
        })
    }

    /// The construction squad `squad_id` raises for a `kind` order and whether its
    /// requirements are met ([`Self::emplacement_row`] of the squad's own menu, or of its
    /// army's engineers for an engineer without one).
    pub fn squad_emplacement_row(
        &self,
        squad_id: SquadId,
        kind: FieldDefenseKind,
    ) -> Option<(String, bool)> {
        let sq = self.squads.get(&squad_id)?;
        let p = self.players.get(sq.owner as usize)?;
        let engineers = || {
            (sq.role == SquadRole::Pioneer)
                .then(|| {
                    self.emplacement_row(construction::retail_constructions::retail_builder_sbps(p.faction), kind)
                })
                .flatten()
        };
        let row = self
            .emplacement_row(&sq.retail_squad, kind)
            .or_else(engineers)?;
        Some((
            row.spec.ebp.clone(),
            self.retail_construction_unlocked(sq.owner, &row.spec),
        ))
    }
}
