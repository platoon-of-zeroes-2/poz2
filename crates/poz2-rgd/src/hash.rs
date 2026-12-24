use std::collections::HashMap;

/// Bob Jenkins `lookup2` hash used by Relic's Essence Engine for RGD attribute keys.
pub fn lookup2(data: &[u8], initval: u32) -> u32 {
    let mut a: u32 = 0x9e37_79b9;
    let mut b: u32 = 0x9e37_79b9;
    let mut c: u32 = initval;

    let mut pos = 0;
    let len = data.len();
    while len - pos >= 12 {
        a = a.wrapping_add(u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()));
        b = b.wrapping_add(u32::from_le_bytes(
            data[pos + 4..pos + 8].try_into().unwrap(),
        ));
        c = c.wrapping_add(u32::from_le_bytes(
            data[pos + 8..pos + 12].try_into().unwrap(),
        ));
        mix(&mut a, &mut b, &mut c);
        pos += 12;
    }

    c = c.wrapping_add(len as u32);
    let rem = &data[pos..];
    match rem.len() {
        11 => {
            c = c.wrapping_add(u32::from(rem[10]) << 24);
            c = c.wrapping_add(u32::from(rem[9]) << 16);
            c = c.wrapping_add(u32::from(rem[8]) << 8);
            b = b.wrapping_add(u32::from(rem[7]) << 24);
            b = b.wrapping_add(u32::from(rem[6]) << 16);
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        10 => {
            c = c.wrapping_add(u32::from(rem[9]) << 16);
            c = c.wrapping_add(u32::from(rem[8]) << 8);
            b = b.wrapping_add(u32::from(rem[7]) << 24);
            b = b.wrapping_add(u32::from(rem[6]) << 16);
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        9 => {
            c = c.wrapping_add(u32::from(rem[8]) << 8);
            b = b.wrapping_add(u32::from(rem[7]) << 24);
            b = b.wrapping_add(u32::from(rem[6]) << 16);
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        8 => {
            b = b.wrapping_add(u32::from(rem[7]) << 24);
            b = b.wrapping_add(u32::from(rem[6]) << 16);
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        7 => {
            b = b.wrapping_add(u32::from(rem[6]) << 16);
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        6 => {
            b = b.wrapping_add(u32::from(rem[5]) << 8);
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        5 => {
            b = b.wrapping_add(u32::from(rem[4]));
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        4 => {
            a = a.wrapping_add(u32::from(rem[3]) << 24);
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        3 => {
            a = a.wrapping_add(u32::from(rem[2]) << 16);
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        2 => {
            a = a.wrapping_add(u32::from(rem[1]) << 8);
            a = a.wrapping_add(u32::from(rem[0]));
        }
        1 => {
            a = a.wrapping_add(u32::from(rem[0]));
        }
        _ => {}
    }

    mix(&mut a, &mut b, &mut c);
    c
}

#[inline]
fn mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 13);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 8);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 13);
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 12);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 16);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 5);
    *a = a.wrapping_sub(*b).wrapping_sub(*c) ^ (*c >> 3);
    *b = b.wrapping_sub(*c).wrapping_sub(*a) ^ (*a << 10);
    *c = c.wrapping_sub(*a).wrapping_sub(*b) ^ (*b >> 15);
}

pub fn rgd_key_hash(key: &str) -> u32 {
    lookup2(key.as_bytes(), 0)
}

#[derive(Debug, Clone, Default)]
pub struct KeyDictionary {
    by_hash: HashMap<u32, String>,
}

impl KeyDictionary {
    pub fn with_builtins() -> Self {
        let mut dict = Self::default();
        for key in BUILTIN_KEYS {
            dict.insert(key);
        }
        dict
    }

    pub fn insert(&mut self, key: &str) {
        self.by_hash.insert(rgd_key_hash(key), key.to_string());
    }

    pub fn extend_from_lines(&mut self, text: &str) {
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                self.insert(trimmed);
            }
        }
    }

    /// Harvest ASCII identifier-like strings from binary bytes (e.g. `RelicCoH2.exe`)
    /// to resolve RGD field hashes that are not in the built-in table.
    pub fn harvest_from_bytes(&mut self, bytes: &[u8]) {
        let mut start: Option<usize> = None;
        for (i, &b) in bytes.iter().enumerate() {
            let is_ident = b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
            if is_ident {
                if start.is_none() && !b.is_ascii_digit() {
                    start = Some(i);
                }
            } else if let Some(s) = start.take() {
                let len = i - s;
                if (2..=64).contains(&len)
                    && let Ok(tok) = std::str::from_utf8(&bytes[s..i])
                {
                    let h = rgd_key_hash(tok);
                    self.by_hash.entry(h).or_insert_with(|| tok.to_string());
                }
            }
        }
    }

    /// Build a dictionary with built-ins plus harvested symbols from `RelicCoH2.exe` if present.
    pub fn from_coh2_dir(coh2_dir: &std::path::Path) -> Self {
        let mut dict = Self::with_builtins();
        let exe = coh2_dir.join("RelicCoH2.exe");
        if let Ok(bytes) = std::fs::read(&exe) {
            dict.harvest_from_bytes(&bytes);
        }
        dict
    }

    pub fn resolve(&self, hash: u32) -> Option<&str> {
        self.by_hash.get(&hash).map(String::as_str)
    }

    pub fn format_key(&self, hash: u32) -> String {
        match self.resolve(hash) {
            Some(name) => name.to_string(),
            None => format!("0x{hash:08x}"),
        }
    }
}

const BUILTIN_KEYS: &[&str] = &[
    "$REF",
    "pbgid",
    "ability_bag",
    "weapon_bag",
    "squad_bag",
    "entity_bag",
    "upgrade_bag",
    "race_bag",
    "ebpextensions",
    "sbpextensions",
    "extensions",
    "ui_info",
    "screen_name",
    "help_text",
    "brief_text",
    "extra_text",
    "icon_name",
    "symbol_icon_name",
    "name",
    "desc",
    "cost",
    "manpower",
    "munition",
    "fuel",
    "command",
    "popcap",
    "time_seconds",
    "health_ext",
    "hitpoints",
    "armor",
    "rear_armor",
    "target_size",
    "combat_ext",
    "hardpoints",
    "weapon",
    "weapon_table",
    "damage",
    "min",
    "max",
    "range",
    "near",
    "mid",
    "far",
    "distant",
    "accuracy",
    "penetration",
    "reload",
    "cooldown",
    "burst",
    "duration",
    "rate_of_fire",
    "suppression",
    "amount",
    "nearby_suppression_multiplier",
    "cover_table",
    "tp_defcover",
    "tp_defcover_narrow",
    "tp_light",
    "tp_heavy",
    "tp_garrison_cover",
    "tp_negative",
    "tp_open",
    "tp_smoke",
    "tp_trench",
    "tp_water",
    "moving_ext",
    "speed_max",
    "acceleration",
    "deceleration",
    "rotation_rate",
    "sight_ext",
    "sight_package",
    "outer_radius",
    "inner_radius",
    "cost_ext",
    "time_cost",
    "population_ext",
    "personnel_pop",
    "squad_loadout_ext",
    "unit_list",
    "num",
    "type",
    "squad_combat_stance_ext",
    "squad_retreat_ext",
    "squad_reinforce_ext",
    "squad_capture_strategic_point_ext",
    "capture_rate_multiplier",
    "revert_rate_multiplier",
    "activation",
    "recharge_time",
    "action_list",
    "start_target_actions",
    "start_self_actions",
    "requirements",
    "required_all_in_list",
    "ui_position",
    "ui_hotkey_name",
    "entity_blueprint_ext",
    "animator",
    "sim_entity_ext",
    "type_ext",
    "unit_type_list",
    "ability_ext",
    "abilities",
    "upgrade_ext",
    "upgrades",
    "veterancy_ext",
    "experience_value",
    "rank_info",
    "experience_requirements",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_observed_coh2_hashes() {
        assert_eq!(rgd_key_hash("ability_bag"), 0x388ba9ff);
        assert_eq!(rgd_key_hash("pbgid"), 0x913614f7);
        assert_eq!(rgd_key_hash("ui_info"), 0x092474f8);
    }
}
