//! No words over a barrage's target: whoever stands there has to hear the shells coming.
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::*;

#[test]
fn a_barrage_does_not_announce_itself() {
    let Some(l) = live() else { return };
    for (army, stem) in [
        (Faction::Soviet, "pm-82_41_mortar_squad_mp"),
        (Faction::UsForces, "m1_75mm_pack_howitzer_squad_mp"),
        (Faction::Okw, "le_ig_18_inf_support_gun_squad_mp"),
        (Faction::Soviet, "katyusha_bm-13n_squad_mp"),
    ] {
        let mut w = range_world(&l.db, army, 2);
        let tubes = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.step();
        }
        w.tickers.clear();
        let at = (0.0, 65.0);
        w.apply_commands(
            0,
            &[SimCommand::Barrage {
                squad_id: tubes,
                x: at.0,
                z: at.1,
            }],
        );
        let mut fires = false;
        for _ in 0..(20 * SIM_TICK_HZ) {
            w.step();
            fires |= w.is_squad_barraging(tubes);
            let words: Vec<&str> = w
                .tickers
                .iter()
                .filter(|t| dist_sq(t.x, t.z, at.0, at.1) < 30.0 * 30.0)
                .map(|t| t.text.as_str())
                .collect();
            assert!(words.is_empty(), "{stem}: {words:?}");
        }
        assert!(fires, "{stem} fired");
    }
}
