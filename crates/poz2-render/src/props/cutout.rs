//! Holes in props that are not foliage: wrought iron fences and gates, balcony rails, barbed
//! tops, bent rebar, the torn edge of a roof.
//!
//! Retail's exporter bakes the alpha map a material names (`alphatex`) into the diffuse's own
//! alpha, so a punched diffuse says where the surface ends. Which materials those are cannot be
//! told from their names: a fence called `wroughtiron_brick_m_01` was taken for a solid wall of
//! iron and brick and drawn as a black slab (issue #122).
//!
//! The artists modelled every such sheet twice, once per side, so it keeps its culling.

use poz2_art::RgmMaterial;

use super::normalize_tex_key;

/// Whether the alpha of the material's diffuse says where its surface ends. A material whose
/// alpha map is one of the engine's constants (`shaders\texture_white`) is solid, and the alpha
/// its diffuse happens to carry means something else.
pub(super) fn alpha_is_coverage(m: &RgmMaterial) -> bool {
    !m.alpha_tex.as_deref().is_some_and(|t| normalize_tex_key(t).starts_with("shaders/"))
}
