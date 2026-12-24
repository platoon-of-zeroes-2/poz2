//! Milestone 70 (BUG-299): which optional parts of a vehicle hull show.
//!
//! One retail hull file often carries several vehicles. `churchill.rgm` holds the gun tank,
//! the AVRE's spigot mortar and the Crocodile's hull flamethrower; `stug_iii.rgm` the Ausf.
//! E and G superstructures; `sherman_m4a3.rgm` the 75 mm gun, the 105 mm howitzer and the
//! dozer blade. The `.rgo` beside it says which strips go with which animator state. The
//! state comes from three places, in this order:
//!
//! 1. the squad's own upgrades and veterancy (`Squad::visual_states`);
//! 2. the entity blueprint's spawn actions (`action_apply_ext`), [`spawn_variant_states`];
//! 3. the machine's default in the `.rgo` (`DATA:DTBP`), [`parse_rgo_defaults`].

use std::collections::HashMap;

use poz2_art::{RgmModel, RgoCondition, RgoMeshSet};
use poz2_sim::AnimatorState;

/// Name of the extra mesh set [`crate::units::read_mesh_sets`] appends: it draws no strips
/// and its conditions list the `.rgo`'s default state of every animator machine.
pub(crate) const DEFAULT_STATES_SET: &str = "#rgo-defaults";

/// Animator machines that pick which vehicle (or which load) a shared hull is drawn as.
const VARIANT_MACHINES: &[&str] = &[
    "variant",
    "variety_name",
    "varient",
    "vehicle_variant",
    "tank_variation",
    "maingun_variation",
    "variations",
    "us6_state",
    "canopy_visibile",
    "set_random_supplies",
    "supplies_loaded",
    "benches_visible",
    "vampire_state",
    "mortar_state",
];

/// Whether `machine` picks a hull variant.
pub(crate) fn is_variant_machine(machine: &str) -> bool {
    VARIANT_MACHINES.iter().any(|m| m.eq_ignore_ascii_case(machine))
}

/// Whether an undecided `machine` falls back to its `.rgo` default. Firing, damage and
/// ability machines do not: their parts draw as they did.
pub(crate) fn uses_rgo_default(machine: &str) -> bool {
    is_variant_machine(machine) || machine.to_ascii_lowercase().contains("upgrade")
}

/// Default state of every animator machine a `.rgo` declares (`DATA:DTBP` v3: the event
/// names, then per machine its name, its states and the default one), lowercase.
pub(crate) fn parse_rgo_defaults(bytes: &[u8]) -> HashMap<String, String> {
    fn u32_at(b: &[u8], o: &mut usize) -> Option<u32> {
        let v = u32::from_le_bytes(b.get(*o..*o + 4)?.try_into().ok()?);
        *o += 4;
        Some(v)
    }
    fn str_at(b: &[u8], o: &mut usize) -> Option<String> {
        let n = u32_at(b, o)? as usize;
        if n > 4096 {
            return None;
        }
        let s = String::from_utf8_lossy(b.get(*o..*o + n)?).to_ascii_lowercase();
        *o += n;
        Some(s)
    }
    /// `DATA`, `DTBP`, version, size, name length, 8 reserved bytes.
    const HEADER: usize = 28;
    let mut out = HashMap::new();
    let Some(at) = bytes.windows(8).position(|w| w == b"DATADTBP") else {
        return out;
    };
    let mut name_len_at = at + 16;
    let Some(name_len) = u32_at(bytes, &mut name_len_at) else {
        return out;
    };
    let Some(body) = bytes.get(at + HEADER + name_len as usize..) else {
        return out;
    };
    let mut o = 0;
    let mut read = || -> Option<()> {
        for _ in 0..u32_at(body, &mut o)?.min(1024) {
            str_at(body, &mut o)?;
        }
        for _ in 0..u32_at(body, &mut o)?.min(1024) {
            let machine = str_at(body, &mut o)?;
            for _ in 0..u32_at(body, &mut o)?.min(1024) {
                str_at(body, &mut o)?;
            }
            let default = str_at(body, &mut o)?;
            out.insert(machine, default);
        }
        Some(())
    };
    let _ = read();
    out
}

/// [`parse_rgo_defaults`] as a mesh set ([`DEFAULT_STATES_SET`]), machines in name order.
pub(crate) fn default_states_set(bytes: &[u8]) -> Option<RgoMeshSet> {
    let defaults = parse_rgo_defaults(bytes);
    if defaults.is_empty() {
        return None;
    }
    let mut conditions: Vec<RgoCondition> = defaults
        .into_iter()
        .map(|(machine, state)| RgoCondition {
            machine,
            state: Some(state),
            negate: false,
        })
        .collect();
    conditions.sort_by(|a, b| a.machine.cmp(&b.machine));
    Some(RgoMeshSet {
        name: DEFAULT_STATES_SET.to_string(),
        strips: Vec::new(),
        conditions,
    })
}

/// The `.rgo` defaults of the machines `conditions` read.
pub(crate) fn defaults_for(sets: &[RgoMeshSet], conditions: &[Vec<RgoCondition>]) -> Vec<AnimatorState> {
    let Some(defaults) = sets.iter().find(|s| s.name == DEFAULT_STATES_SET) else {
        return Vec::new();
    };
    defaults
        .conditions
        .iter()
        .filter(|d| uses_rgo_default(&d.machine) && conditions.iter().flatten().any(|c| c.machine == d.machine))
        .map(|d| AnimatorState {
            machine: d.machine.clone(),
            state: d.state.clone().unwrap_or_default(),
        })
        .collect()
}

/// Animator states a vehicle spawns with that differ from its hull's `.rgo` defaults, by
/// retail squad blueprint: the `animator_set_state` actions of the entity blueprint's
/// `action_apply_ext`. The sim's visual profile keeps only skirts, blades and nets of them.
/// `m70_vehicle_audit` checks this table against the live archives.
pub(crate) fn spawn_variant_states(retail_squad: &str) -> &'static [(&'static str, &'static str)] {
    match retail_squad {
        "churchill_avre_squad_mp" => &[("variant", "avre")],
        "churchill_crocodile_mp" => &[("variant", "crocodile")],
        "kv-8_mp" => &[("tank_variation", "kv-8")],
        "m4a3_76mm_sherman_bulldozer_squad_mp" => &[("tank_variation", "dozer"), ("maingun_variation", "105mm")],
        "panzer_iv_command_squad_mp" => &[("vehicle_variant", "f1")],
        "stug_iii_squad_mp" => &[("vehicle_variant", "g")],
        "katyusha_bm-13n_squad_mp" => &[("us6_state", "katyusha")],
        "zis_6_supply_truck_mp" | "opel_blitz_supply_squad" => &[("supplies_loaded", "full")],
        "opel_blitz_squad_mp" => &[("set_random_supplies", "canopy")],
        "sdkfz_251_halftrack_squad_mp" | "sdkfz_251_halftrack_squad_mp_2" => {
            &[("mg42_front_upgrade", "true"), ("mg42_rear_upgrade", "true")]
        }
        "mortar_250_halftrack_squad_mp" => &[("mortar_state", "ready")],
        _ => &[],
    }
}

/// Add the spawn states of `retail_squad` to `states`, except for machines an upgrade or a
/// vet rank already set.
pub(crate) fn add_spawn_variant_states(retail_squad: &str, states: &mut Vec<AnimatorState>) {
    for (machine, state) in spawn_variant_states(retail_squad) {
        if !states.iter().any(|s| s.machine.eq_ignore_ascii_case(machine)) {
            states.push(AnimatorState {
                machine: (*machine).to_string(),
                state: (*state).to_string(),
            });
        }
    }
}

/// Whether the Sd.Kfz. 251 gave up its front MG 42 (the Flammpanzerwagen upgrade sets
/// `mg42_front_upgrade=false`), so its `gunner_pintle` is gone too.
pub(crate) fn front_mg_removed(states: &[AnimatorState]) -> bool {
    states.iter().any(|s| {
        s.machine.eq_ignore_ascii_case("mg42_front_upgrade") && s.state.eq_ignore_ascii_case("false")
    })
}

/// A hull that stores one mesh per strip (`sherman_m4a3.rgm`, `tiger.rgm`) keeps the strip
/// names where a merged hull gets its split keys: give its toggle strips the same
/// `rgo:<set>` keys, so the dozer blade and skirts of these hulls follow their state too.
pub(crate) fn name_unmerged_toggle_parts(model: &mut RgmModel, keys: &HashMap<String, String>) {
    for sub in &mut model.submeshes {
        if let Some(key) = keys.get(&sub.name.to_ascii_lowercase()).filter(|k| k.starts_with("rgo:")) {
            sub.name = key.clone();
        }
    }
}
