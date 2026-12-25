//! Where the command card's hover tooltip sits: above the F1-F5 tier tab strip (BUG-255).

#[cfg(test)]
/// An axis-aligned UI rectangle in px from the screen's bottom-right corner:
/// `right..right + w` leftwards, `bottom..bottom + h` upwards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRect {
    pub right: f32,
    pub bottom: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(test)]
impl CornerRect {
    pub fn overlaps(&self, o: &CornerRect) -> bool {
        self.right < o.right + o.w
            && o.right < self.right + self.w
            && self.bottom < o.bottom + o.h
            && o.bottom < self.bottom + self.h
    }
}

/// Gap (px) between the top of the tier tab strip and the tooltip's bottom edge.
pub const COMMAND_TOOLTIP_GAP_PX: f32 = 8.0;

/// Height (px above the screen bottom) of the top edge of the command card's F1-F5 tier
/// tab strip, which overhangs the card frame (retail `_productionBuildings` at y 0, the
/// frame at y 37).
pub fn tier_tab_strip_top_px() -> f32 {
    use crate::gui::retail_card_gfx as g;
    crate::gui::FIXED_CARD_H + (g::FRAME_Y - g::TABS_Y) * crate::gui::FIXED_CARD_SCALE
}

/// BUG-255: the `bottom` (px) of the floating command tooltip: clear above the tier tab
/// strip, so hovering T1 never hides T2-T4 (the old fixed 194 px laid the tooltip over the
/// tabs and the top grid row).
pub fn command_tooltip_bottom_px() -> f32 {
    tier_tab_strip_top_px() + COMMAND_TOOLTIP_GAP_PX
}

/// The rectangles of the tier tabs (`count` tabs sharing the strip).
#[cfg(test)]
pub fn tier_tab_rects(count: usize) -> Vec<CornerRect> {
    use crate::gui::retail_card_gfx as g;
    let k = crate::gui::FIXED_CARD_SCALE;
    let strip_w = g::TABS_W * k;
    let strip_h = g::TABS_H * k;
    let strip_left_in_card = (g::TABS_X - g::FRAME_X) * k;
    let strip_right = crate::gui::FIXED_CARD_W - strip_left_in_card - strip_w;
    let bottom = tier_tab_strip_top_px() - strip_h;
    let n = count.max(1) as f32;
    let w = strip_w / n;
    (0..count)
        .map(|i| CornerRect { right: strip_right + (count - 1 - i) as f32 * w, bottom, w, h: strip_h })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bug255_tooltip_clears_every_tier_tab_and_the_card() {
        let bottom = command_tooltip_bottom_px();
        let tip = CornerRect { right: 12.0, bottom, w: 410.0, h: 240.0 };
        for n in [5usize, 6] {
            for (i, tab) in tier_tab_rects(n).iter().enumerate() {
                assert!(!tip.overlaps(tab), "tooltip covers tab {i} of {n}: {tip:?} vs {tab:?}");
            }
        }
        let card = CornerRect { right: 0.0, bottom: 0.0, w: crate::gui::FIXED_CARD_W, h: crate::gui::FIXED_CARD_H };
        assert!(!tip.overlaps(&card), "tooltip covers the command grid");
        // The old fixed anchor did cover the tabs (the bug).
        let old = CornerRect { right: 12.0, bottom: 194.0, w: 410.0, h: 240.0 };
        assert!(tier_tab_rects(6).iter().any(|t| old.overlaps(t)));
        // The tabs themselves sit side by side without gaps or overlap.
        let tabs = tier_tab_rects(6);
        for w in tabs.windows(2) {
            assert!(!w[0].overlaps(&w[1]));
        }
    }
}
