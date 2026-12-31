//! What a squad's kit shows on its card: abilities, upgrades and why one is locked.
//!
//! * **Flamethrower and minesweeper are not tech (BUG-085).** Retail `required_slot_item`
//!   rows with `max_owned 0` mean "carries none of it"; the kit parser read them as gates,
//!   so every engineer's flamethrower and sweeper showed a tech lock. They now exclude.
//! - BUG-121: kit upgrades honour their retail `usage_and_display` gates
//!   ([`crate::SimWorld::upgrade_displayed`]); stock Riflemen lose the M1 carbine button and
//!   build retail sandbags, mines and fighting positions only with Riflemen Field Defenses.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use crate::{*, SimWorld, Squad, SquadId};
use crate::abilities::squad_kit_actions::SquadKitState;
use crate::abilities::squad_kit_barrages::is_primary_barrage;
use crate::construction::retail_constructions::{construction_runtime, ConstructionRuntime};
use crate::protocol::FieldDefenseKind;
use crate::squad_kits::{
    AbilityArchetype, AbilityTargetMode, RetailAbilitySpec, RetailSquadKit, RetailSquadUpgradeSpec,
};

// ---------------------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------------------

/// Why an ability button is greyed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AbilityLockReason {
    /// Needs this veterancy rank.
    Vet(u8),
    /// Needs a commander unlock the player has not bought.
    Commander,
    /// Needs a research, structure or squad upgrade the player lacks.
    Tech,
    /// The player cannot pay for it.
    Resources,
    /// Recharging.
    Cooldown,
    /// A one-shot ability already spent.
    AlreadyUsed,
    /// The engine or the tracks are hurt (the ram).
    Damaged,
}

/// Why an upgrade button is greyed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpgradeLockReason {
    /// Not enough free weapon slots.
    Slots,
    Tech,
    Commander,
    Vet(u8),
    Resources,
    /// Another variant of this button (or an upgrade it excludes) is fitted.
    MutuallyExclusive,
}

/// One ability button of a squad's command card with its live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailAbilityView {
    /// The variant the button fires now (the first usable one of its button).
    pub spec: RetailAbilitySpec,
    pub cooldown_remaining_secs: f32,
    pub active_toggle: bool,
    pub locked_reason: Option<AbilityLockReason>,
}

/// One upgrade button of a squad's command card with its live state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailUpgradeView {
    pub spec: RetailSquadUpgradeSpec,
    pub installed: bool,
    pub in_progress: bool,
    /// Install progress `0..=1` (`1` when installed).
    pub progress: f32,
    pub locked_reason: Option<UpgradeLockReason>,
}

// ---------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// The retail command card of `squad` (by its `retail_squad`), if the stats database
    /// holds one.
    pub fn squad_kit(&self, squad: &Squad) -> Option<&RetailSquadKit> {
        if squad.retail_squad.is_empty() {
            return None;
        }
        // The Ostheer's Cargo Truck locks down as the ZIS-6 does (BUG-370).
        let stem = match squad.retail_squad.as_str() {
            crate::commanders::commander_cards::CARGO_TRUCK => "zis_6_supply_truck_mp",
            stem => stem,
        };
        self.stats.squad_kits.get(stem)
    }

    /// Kit bookkeeping of a squad (`None` until it first uses its kit).
    pub fn squad_kit_state(&self, squad_id: SquadId) -> Option<&SquadKitState> {
        self.m23.squads.get(&squad_id)
    }

    /// Every icon symbol across all loaded kits, sorted and unique, so the HUD can preload
    /// them.
    pub fn all_kit_icon_symbols(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for kit in self.stats.squad_kits.values() {
            for icon in kit.icon_symbols() {
                set.insert(icon.to_string());
            }
        }
        set.into_iter().collect()
    }

    /// The squad's ability buttons (variants of one button folded together; the view
    /// carries the variant the button fires now).
    pub fn squad_retail_abilities(&self, squad_id: SquadId) -> Vec<RetailAbilityView> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let Some(kit) = self.squad_kit(sq) else {
            return Vec::new();
        };
        let state = self.m23.squads.get(&squad_id);
        let mut out = Vec::new();
        for button in kit.buttons() {
            let pick = button
                .iter()
                .rev()
                .find(|a| self.ability_lock(sq, a).is_none())
                .or_else(|| {
                    // A locked button shows its least-gated variant.
                    button
                        .iter()
                        .min_by_key(|a| (a.vet_required, a.gates.len()))
                })
                .copied()
                .unwrap_or(button[0]);
            let cooldown = state
                .and_then(|s| s.ability_cooldowns.get(&pick.stem))
                .copied()
                .unwrap_or(0.0)
                .max(self.shared_barrage_cooldown(sq, pick));
            let active_toggle = button.iter().any(|a| self.ability_is_on(sq, a));
            out.push(RetailAbilityView {
                spec: self.effective_ability(sq, pick),
                cooldown_remaining_secs: cooldown,
                active_toggle,
                locked_reason: if active_toggle && pick.target_mode == AbilityTargetMode::Toggle {
                    None
                } else {
                    self.ability_lock(sq, pick)
                },
            });
        }
        out
    }

    /// The squad's upgrade buttons, one view per kit upgrade.
    pub fn squad_retail_upgrades(&self, squad_id: SquadId) -> Vec<RetailUpgradeView> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let Some(kit) = self.squad_kit(sq) else {
            return Vec::new();
        };
        let state = self.m23.squads.get(&squad_id);
        kit.upgrades
            .iter()
            .filter(|u| {
                // A package and its single-weapon replacement share one button: only the
                // one that fits what the squad carries shows (Milestone 35).
                let fitted = state.is_some_and(|s| {
                    s.installed_kit_upgrades.contains(&u.stem)
                        || s.pending_kit_upgrade
                            .as_ref()
                            .is_some_and(|p| p.0 == u.stem)
                });
                fitted
                    || (!SimWorld::kit_upgrade_hidden(sq, kit, u) && self.upgrade_displayed(sq, u))
            })
            .map(|u| {
                let installed = state.is_some_and(|s| s.installed_kit_upgrades.contains(&u.stem));
                let pending = state
                    .and_then(|s| s.pending_kit_upgrade.as_ref())
                    .filter(|p| p.0 == u.stem);
                let progress = if installed {
                    1.0
                } else if let Some((_, left, total)) = pending {
                    (1.0 - left / total.max(1e-3)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut view = RetailUpgradeView {
                    spec: self.effective_upgrade(sq.owner, u),
                    installed,
                    in_progress: pending.is_some(),
                    progress,
                    locked_reason: if installed || pending.is_some() {
                        None
                    } else {
                        self.upgrade_lock(sq, kit, u)
                    },
                };
                self.m64_patch_kit_view(sq, &mut view);
                view
            })
            .collect()
    }

    pub(crate) fn ability_is_on(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        let state = self.m23.squads.get(&sq.id);
        match a.archetype {
            AbilityArchetype::HoldFire => sq.hold_fire,
            AbilityArchetype::Prioritize => sq.prioritize_vehicles,
            AbilityArchetype::CounterBattery => self.m23.counter_battery.contains_key(&sq.id),
            _ => state.is_some_and(|s| {
                s.active_toggles.contains(&a.stem) || s.active_buffs.contains_key(&a.stem)
            }),
        }
    }

    fn shared_barrage_cooldown(&self, sq: &Squad, a: &RetailAbilitySpec) -> f32 {
        if is_primary_barrage(self.squad_kit(sq), a) {
            sq.barrage_cd_secs.max(0.0)
        } else {
            0.0
        }
    }

    /// Retail upgrade stems the player owns: finished faction and building research and
    /// the doctrine upgrades bought from the commander.
    pub fn player_retail_upgrades(&self, player_id: PlayerId) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(p) = self.players.get(player_id as usize) else {
            return out;
        };
        for t in &p.faction_techs {
            out.insert(t.retail_blueprint().to_string());
        }
        for t in &p.building_techs {
            out.insert(t.retail_blueprint().to_string());
            out.extend(specialization_upgrade(*t).map(str::to_string));
        }
        for path in &p.doctrine_unlocks {
            out.insert(path_stem(path).to_string());
            if let Some(row) = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.rgd_path == path.as_str())
                && !row.upgrade.is_empty()
            {
                out.insert(row.upgrade.to_string());
            }
        }
        // Milestone 72 (BUG-363): and those a card that casts an ability granted at its CP.
        if let Some(commander) = self.active_retail_commander(player_id) {
            for row in commander.doctrine() {
                if self.commander_card_upgrade_granted(player_id, row) {
                    out.insert(row.upgrade.to_string());
                }
            }
        }
        // The sim's own research flags, by the retail upgrades they stand for.
        if p.unlocked_molotov {
            out.insert("base_conscript_molotov_unlock_mp".to_string());
            out.insert("hq_grenade_package_mp".to_string());
        }
        if p.unlocked_weapon_racks {
            out.insert("weapon_rack_unlock_mp".to_string());
        }
        if p.unlocked_medics {
            out.insert("troop_support_medics".to_string());
        }
        for u in self.okw_headquarters_upgrades(player_id) {
            out.insert(u.to_string());
        }
        out
    }

    /// Whether `player` owns one whole set of `sets` ([`RetailAbilitySpec::player_sets`]). No
    /// sets, or one the sim cannot grant, asks for nothing.
    pub(crate) fn owns_a_player_set(&self, player: PlayerId, sets: &[Vec<String>]) -> bool {
        if sets.is_empty() || !sets.iter().flatten().all(|u| sim_models_player_upgrade(u)) {
            return true;
        }
        let owned = self.player_retail_upgrades(player);
        sets.iter().any(|set| set.iter().all(|u| owned.contains(u)))
    }

    /// `Err` with the lock when a gate token list is not met.
    fn gates_status(
        &self,
        sq: &Squad,
        kit: Option<&RetailSquadKit>,
        gates: &[String],
        forbidden: &[String],
    ) -> Result<(), GateFail> {
        let owned = self.player_retail_upgrades(sq.owner);
        let state = self.m23.squads.get(&sq.id);
        let installed = |stem: &str| state.is_some_and(|s| s.installed_kit_upgrades.contains(stem));
        let toggled = |stem: &str| state.is_some_and(|s| s.active_toggles.contains(stem));
        // Player gates: one owned unlock of the listed ones is enough (`required_any`). An
        // unlock the sim has no way to grant (a scripted or command-point unlock) counts as
        // met; the ability is on the retail card either way.
        let player: Vec<&str> = gates
            .iter()
            .filter_map(|g| g.strip_prefix("player:"))
            .collect();
        // BUG-672: `required_structure` gates (the Grenadier Panzerfaust's Infanterie or
        // Leichte Mechanized Kompanie) share one `required_any_in_list` with the upgrades
        // beside them: one finished building, or one owned upgrade, is enough.
        let structures: Vec<crate::BuildingKind> = gates
            .iter()
            .filter_map(|g| g.strip_prefix("structure:"))
            .filter_map(crate::behavioral_parity::retail_structure_kind)
            .collect();
        let built = structures.iter().any(|k| self.has_building(sq.owner, *k))
            || structures.contains(&crate::BuildingKind::Barracks)
                && self.fields_grenadiers(sq.owner);
        if !structures.is_empty() && !built && !player.iter().any(|u| owned.contains(*u)) {
            return Err(GateFail::Tech);
        }
        let all_modeled = !built && player.iter().all(|u| sim_models_player_upgrade(u));
        if !player.is_empty() && all_modeled && !player.iter().any(|u| owned.contains(*u)) {
            return Err(if player.iter().all(|u| is_tech_unlock(u)) {
                GateFail::Tech
            } else {
                GateFail::Commander
            });
        }
        for g in gates {
            if let Some(up) = g.strip_prefix("squad:") {
                // A kit upgrade must be fitted; markers the sim does not model pass.
                let is_kit_upgrade = kit.is_some_and(|k| k.upgrade(up).is_some());
                if is_kit_upgrade && !installed(up) {
                    return Err(GateFail::Tech);
                }
                if up == "base_conscript_molotov_unlock_mp" && !owned.contains(up) {
                    return Err(GateFail::Tech);
                }
                // Milestone 57 (BUG-132): spawn markers only some blueprints carry.
                if !is_kit_upgrade
                    && crate::construction::field_defense_art::spawn_marker_met(sq, up, installed(up)) == Some(false)
                {
                    return Err(GateFail::Tech);
                }
            } else if let Some(item) = g.strip_prefix("slot:") {
                // Any fitted kit upgrade that grants the item meets the gate.
                let granters: Vec<&str> = kit
                    .map(|k| {
                        k.upgrades
                            .iter()
                            .filter(|u| u.grants_slot_items.iter().any(|s| s == item))
                            .map(|u| u.stem.as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                if !granters.is_empty() && !granters.iter().any(|u| installed(u)) {
                    return Err(GateFail::Tech);
                }
            }
        }
        for f in forbidden {
            if let Some(up) = f.strip_prefix("squad:") {
                // Retail's counter barrage stance excludes the ordered barrage. The stance of a
                // built howitzer ([`EMPLACEMENT_COUNTER_BATTERY_STEM`]) is the sim's own and
                // does not: it locked the leFH 18, ML-20 and B-4 barrages for good, with a
                // badge that asked for research.
                let counter = (up.contains("counter_barrage") || up.contains("counter_battery"))
                    && self.m23.counter_battery.get(&sq.id).is_some_and(|stance| {
                        stance != crate::construction::engineer_constructions::EMPLACEMENT_COUNTER_BATTERY_STEM
                    });
                if installed(up)
                    || toggled(up)
                    || counter
                {
                    return Err(GateFail::Exclusive);
                }
            } else if let Some(up) = f.strip_prefix("player:")
                && owned.contains(up)
            {
                return Err(GateFail::Exclusive);
            } else if let Some(item) = f.strip_prefix("slot:")
                && self.m53_carries_slot_item(sq, kit, item)
            {
                // Milestone 53 (BUG-085): retail `max_owned 0` slot rows exclude.
                return Err(GateFail::Exclusive);
            }
        }
        Ok(())
    }

    /// Whether ability `a` is on `sq`'s card at all (Milestone 39): every retail
    /// `usage_and_display` gate is met, else the button is hidden rather than greyed out. A
    /// `player:` gate needs the upgrade owned (a commander or tech unlock not yet bought
    /// keeps its buttons off the card); a `squad:` gate naming a kit upgrade needs it
    /// fitted; a stance marker (`hulldown_activated`, `command_vehicle_active`,
    /// `…_is_on`) needs that toggle running; any other `squad:` marker (granted at spawn)
    /// counts as met. `any:` tokens need one of their gates. Passive abilities are never
    /// buttons.
    pub fn ability_displayed(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        if a.is_passive {
            return false;
        }
        self.display_gates_met(sq, &a.display_gates) && !self.ability_replaced(sq, a)
    }

    /// Whether an upgrade the player owns takes `a` off the card and puts another button in its
    /// place: with Hammer the Royal Engineers' Repair gives way to the one that also tunes up a
    /// tank (`required_player_upgrade` absent, `reason display`), and Thorough Salvage does the
    /// same to the Sturmpioneers' Salvage.
    fn ability_replaced(&self, sq: &Squad, a: &RetailAbilitySpec) -> bool {
        if !a.forbidden.iter().any(|f| f.starts_with("player:")) {
            return false;
        }
        let owned = self.player_retail_upgrades(sq.owner);
        self.squad_kit(sq).is_some_and(|kit| {
            a.forbidden
                .iter()
                .filter(|f| f.strip_prefix("player:").is_some_and(|up| owned.contains(up)))
                .any(|f| {
                    kit.abilities.iter().any(|o| {
                        o.stem != a.stem
                            && o.ui_pos_raw == a.ui_pos_raw
                            && o.display_gates.as_slice() == std::slice::from_ref(f)
                    })
                })
        })
    }

    /// #94: whether ability `a` needs an upgrade `sq` can carry but does not, like the Wire
    /// Cutters that come with an engineer's minesweeper. Its button is off the card until the
    /// squad has it: the upgrade's own tile is what the player acts on. An ability behind
    /// research or a commander stays as it is.
    pub fn ability_waits_for_own_upgrade(&self, sq: &Squad, kit: &RetailSquadKit, a: &RetailAbilitySpec) -> bool {
        let state = self.m23.squads.get(&sq.id);
        let fitted = |up: &str| state.is_some_and(|s| s.installed_kit_upgrades.contains(up));
        let waits = |gate: &str| {
            if let Some(up) = gate.strip_prefix("squad:") {
                return kit.upgrade(up).is_some() && !fitted(up);
            }
            let Some(item) = gate.strip_prefix("slot:") else {
                return false;
            };
            let mut givers = kit
                .upgrades
                .iter()
                .filter(|u| u.grants_slot_items.iter().any(|s| s == item))
                .peekable();
            givers.peek().is_some() && !givers.any(|u| fitted(&u.stem))
        };
        a.gates.iter().chain(&a.display_gates).any(|gate| match gate.strip_prefix("any:") {
            Some(list) => list.split('|').all(waits),
            None => waits(gate),
        })
    }

    /// Whether kit upgrade `u` is on `sq`'s card (Milestone 57, BUG-121): its retail
    /// `usage_and_display` gates are met, the same rule as [`Self::ability_displayed`].
    /// Stock Riflemen do not see the M1 carbine package until the commander's
    /// `riflemen_carbine_specialization` is owned.
    pub fn upgrade_displayed(&self, sq: &Squad, u: &RetailSquadUpgradeSpec) -> bool {
        self.display_gates_met(sq, &u.display_gates)
    }

    pub(crate) fn display_gates_met(&self, sq: &Squad, display_gates: &[String]) -> bool {
        if display_gates.is_empty() {
            return true;
        }
        let owned = self.player_retail_upgrades(sq.owner);
        let kit = self.squad_kit(sq);
        let state = self.m23.squads.get(&sq.id);
        let met = |g: &str| -> bool {
            if let Some(up) = g.strip_prefix("player:") {
                owned.contains(up)
            } else if let Some(up) = g.strip_prefix("squad:") {
                let fitted = state.is_some_and(|s| {
                    s.installed_kit_upgrades.contains(up)
                        || s.active_toggles.contains(up)
                        || s.active_buffs.contains_key(up)
                });
                let stance =
                    up.ends_with("activated") || up.ends_with("_active") || up.ends_with("_is_on");
                if up.starts_with("hulldown") {
                    // Hull Down Release shows only on a tank that is dug in: a KV-8 on its
                    // 45 mm gun or a tank holding fire is not.
                    fitted
                        || state.is_some_and(|s| {
                            s.active_toggles
                                .iter()
                                .chain(s.active_buffs.keys())
                                .any(|k| k.contains("hulldown"))
                        })
                } else if stance {
                    // The marker's own toggle is not named; any running stance counts.
                    fitted
                        || state.is_some_and(|s| {
                            !s.active_toggles.is_empty()
                                || s.active_buffs
                                    .keys()
                                    .any(|k| !crate::commanders::commander_cards::is_army_key(k))
                        })
                } else if up == TUNED_UP_MARKER || kit.is_some_and(|k| k.upgrade(up).is_some()) {
                    fitted
                } else {
                    crate::construction::field_defense_art::spawn_marker_met(sq, up, fitted).unwrap_or(true)
                }
            } else {
                true
            }
        };
        display_gates.iter().all(|g| match g.strip_prefix("any:") {
            Some(list) => list.split('|').any(&met),
            None => met(g),
        })
    }

    /// Why `a` cannot be fired by `sq` right now (`None` when it can).
    pub fn ability_lock(&self, sq: &Squad, a: &RetailAbilitySpec) -> Option<AbilityLockReason> {
        // Milestone 72 (BUG-375): a button that is not on the card cannot be pressed. The
        // any-of list of `gates` let Riflemen throw Molotovs, light flares and Fire Up once
        // any officer post stood, with no commander that brings them.
        if !a.is_passive && !self.ability_displayed(sq, a) {
            return Some(
                if a.display_gates
                    .iter()
                    .all(|g| g.strip_prefix("player:").is_some_and(is_tech_unlock))
                {
                    AbilityLockReason::Tech
                } else {
                    AbilityLockReason::Commander
                },
            );
        }
        if a.vet_required > 0 && sq.vet_level < a.vet_required {
            return Some(AbilityLockReason::Vet(a.vet_required));
        }
        match self.gates_status(sq, self.squad_kit(sq), &a.gates, &a.forbidden) {
            Err(GateFail::Commander) => return Some(AbilityLockReason::Commander),
            Err(GateFail::Tech | GateFail::Exclusive) => return Some(AbilityLockReason::Tech),
            Ok(()) => {}
        }
        if !self.owns_a_player_set(sq.owner, &a.player_sets) {
            return Some(AbilityLockReason::Tech);
        }
        let state = self.m23.squads.get(&sq.id);
        if state.is_some_and(|s| s.used_once.contains(&a.stem)) {
            return Some(AbilityLockReason::AlreadyUsed);
        }
        let cd = state
            .and_then(|s| s.ability_cooldowns.get(&a.stem))
            .copied()
            .unwrap_or(0.0)
            .max(self.shared_barrage_cooldown(sq, a));
        let reloading = a.stem == crate::abilities::ability_orders::STURMTIGER_RELOAD
            && state.is_some_and(|s| s.active_buffs.contains_key(&a.stem));
        if cd > 0.0 || reloading {
            return Some(AbilityLockReason::Cooldown);
        }
        if a.archetype == crate::squad_kits::AbilityArchetype::Ram
            && crate::abilities::ramming::too_damaged_to_ram(sq)
        {
            return Some(AbilityLockReason::Damaged);
        }
        let r = &self.players.get(sq.owner as usize)?.resources;
        // Priced as this squad pays it (veterancy and bulletins), whichever copy came in.
        let cost_mun = self
            .squad_kit(sq)
            .and_then(|k| k.ability(&a.stem))
            .map_or(a.cost_mun, |raw| self.effective_ability(sq, raw).cost_mun);
        if r.manpower < a.cost_mp || r.munitions < cost_mun || r.fuel < a.cost_fuel {
            return Some(AbilityLockReason::Resources);
        }
        None
    }

    pub(crate) fn upgrade_lock(
        &self,
        sq: &Squad,
        kit: &RetailSquadKit,
        u: &RetailSquadUpgradeSpec,
    ) -> Option<UpgradeLockReason> {
        let state = self.m23.squads.get(&sq.id);
        // Another variant of the same button fitted or being fitted.
        let same_button = |o: &RetailSquadUpgradeSpec| {
            o.stem != u.stem && o.archetype == u.archetype && o.ui_pos_raw == u.ui_pos_raw
        };
        // A replacement after a drop may be bought beside the package it replaces.
        let replaces_drop =
            crate::abilities::kit_upgrade_visibility::is_replacement_stem(&u.stem) && !SimWorld::kit_upgrade_hidden(sq, kit, u);
        if let Some(s) = state.filter(|_| !replaces_drop) {
            let busy_variant = kit.upgrades.iter().filter(|o| same_button(o)).any(|o| {
                s.installed_kit_upgrades.contains(&o.stem)
                    || s.pending_kit_upgrade
                        .as_ref()
                        .is_some_and(|p| p.0 == o.stem)
            });
            if busy_variant {
                return Some(UpgradeLockReason::MutuallyExclusive);
            }
        }
        if !self.upgrade_displayed(sq, u) {
            return Some(UpgradeLockReason::Commander);
        }
        if u.vet_required > 0 && sq.vet_level < u.vet_required {
            return Some(UpgradeLockReason::Vet(u.vet_required));
        }
        match self.gates_status(sq, Some(kit), &u.gates, &u.forbidden) {
            Err(GateFail::Commander) => return Some(UpgradeLockReason::Commander),
            Err(GateFail::Tech) => return Some(UpgradeLockReason::Tech),
            Err(GateFail::Exclusive) => return Some(UpgradeLockReason::MutuallyExclusive),
            Ok(()) => {}
        }
        if u.slot_item_size > 0 {
            let used = u32::from(sq.weapon_slots_used);
            // M75 (BUG-407): a team weapon's crew carries no slot items, whatever its
            // retail `num_slots` (the pack howitzer's 1, the 17-pounder's 4).
            let max = if sq.role.is_team_weapon() {
                0
            } else {
                u32::from(kit.max_weapon_slots.max(sq.weapon_slots_max))
            };
            if used + u32::from(u.slot_item_size) > max {
                return Some(UpgradeLockReason::Slots);
            }
        }
        // BUG-151 (M58): retail `required_in_territory in_supply`.
        if self.upgrade_out_of_supply(sq, &u.stem) {
            return Some(UpgradeLockReason::Tech);
        }
        let r = &self.players.get(sq.owner as usize)?.resources;
        let u = &self.effective_upgrade(sq.owner, u);
        if r.manpower < u.cost_mp || r.munitions < u.cost_mun || r.fuel < u.cost_fuel {
            return Some(UpgradeLockReason::Resources);
        }
        None
    }
}

/// The marker the Royal Engineers leave on a tank they tuned up. Only Hammer
/// (`company_hammer_mp`) lets them: Emergency War Speed shows on a British tank with either of
/// the two, so without Hammer it is not on the card of a Churchill, which comes with Anvil.
const TUNED_UP_MARKER: &str = "can_tune_up_mp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateFail {
    Commander,
    Tech,
    Exclusive,
}

/// The upgrade a British company specialization gives the army besides the one it is bought
/// as: units ask for this one. It used to be unknown here, and what nobody can grant counts as
/// met, so every British tank had Emergency War Speed, with Anvil or with nothing.
fn specialization_upgrade(t: crate::protocol::BuildingTech) -> Option<&'static str> {
    match t {
        crate::protocol::BuildingTech::BritishHammerSpec => Some("company_hammer_mp"),
        crate::protocol::BuildingTech::BritishAnvilSpec => Some("company_anvil_mp"),
        _ => None,
    }
}

/// Whether the sim can grant this retail player upgrade: commander abilities, faction and
/// building research, and the sim's own research flags.
pub fn sim_models_player_upgrade(name: &str) -> bool {
    static KNOWN: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    KNOWN
        .get_or_init(|| {
            let mut set = BTreeSet::new();
            for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
                set.insert(path_stem(row.rgd_path).to_string());
                if !row.upgrade.is_empty() {
                    set.insert(row.upgrade.to_string());
                }
            }
            for t in crate::protocol::FactionTech::ALL {
                set.insert(t.retail_blueprint().to_string());
            }
            for t in crate::protocol::BuildingTech::ALL {
                set.insert(t.retail_blueprint().to_string());
                set.extend(specialization_upgrade(t).map(str::to_string));
            }
            for flag in [
                "base_conscript_molotov_unlock_mp",
                "hq_grenade_package_mp",
                "weapon_rack_unlock_mp",
                "troop_support_medics",
                "building_1",
                "building_2",
                "building_3",
                "panzerschreck_unlocked",
            ] {
                set.insert(flag.to_string());
            }
            set
        })
        .contains(name)
}

/// Player upgrades that are base research, not commander unlocks.
fn is_tech_unlock(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    crate::protocol::FactionTech::ALL
        .iter()
        .any(|t| t.retail_blueprint() == n)
        || crate::protocol::BuildingTech::ALL
            .iter()
            .any(|t| t.retail_blueprint() == n)
        || [
            "battle_phase",
            "building_",
            "dispatched",
            "command_unlock",
            "hq_",
            "mills_bomb",
            "rifle_command",
            "weapon_rack",
            "company_hammer",
            "company_anvil",
            "tech_structure",
            "bereich",
            "battle_group",
            "panzer_authorization",
            "medic_healing",
            "repair_engineers",
            "retreat_point",
            "increased_squad_size",
            "conscript_ptrs",
            "conscript_repair_kit",
            "conscript_assault_package",
            "mobilize_reserves",
            "panzerschreck_unlocked",
            "troop_support_medics",
        ]
        .iter()
        .any(|w| n.contains(w))
}

fn path_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rgd").unwrap_or(name)
}

/// Upgrades retail lists on the vehicle's entity blueprint (`ebps` `upgrade_ext/
/// standard_upgrades`) rather than its squad blueprint, so the squad kit never carries them:
/// the M5 Half-track's M17 Quad .50 package (`m5_halftrack_mp` ->
/// `m5_halftrack_72k_aa_gun_package_mp`, live 4.0.24336.0).
pub(crate) fn entity_upgrade_allowed(sq: &Squad, upgrade: SquadUpgrade) -> bool {
    upgrade == SquadUpgrade::QuadFifty && sq.is_m5_halftrack()
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-091: commander field defenses
    // -----------------------------------------------------------------------------------

    /// Whether an unlocked retail row of `squad_id`'s construction menu builds field
    /// defense `kind` (its commander upgrade is bought, or it needs none).
    ///
    /// Milestone 54b (BUG-095): a howitzer emplacement is placed as a `Bunker` site that
    /// becomes its crewed gun ([`crate::construction::engineer_constructions::howitzer_emplacement_squad`]); unlocking one
    /// is not a bunker, so it opens no `Bunker` field tile.
    pub fn m53_retail_row_unlocks(&self, squad_id: SquadId, kind: FieldDefenseKind) -> bool {
        self.squad_retail_constructions(squad_id).iter().any(|v| {
            v.unlocked
                && crate::construction::engineer_constructions::howitzer_emplacement_squad(&v.spec.ebp).is_none()
                && construction_runtime(&v.spec.ebp) == ConstructionRuntime::Field(kind)
        })
    }

    // -----------------------------------------------------------------------------------
    // BUG-085: slot items a squad carries
    // -----------------------------------------------------------------------------------

    /// Whether `sq` carries slot item `item`: a fitted kit upgrade grants it, or the
    /// legacy flamethrower / minesweeper flag stands for it.
    pub(crate) fn m53_carries_slot_item(
        &self,
        sq: &Squad,
        kit: Option<&RetailSquadKit>,
        item: &str,
    ) -> bool {
        // Milestone 72 (BUG-373): a detector that was put away is off the soldiers' hands, so
        // the Assault Pioneers' deploy button opens again.
        if item.contains("minesweeper") {
            return sq.has_minesweeper;
        }
        let state = self.m23.squads.get(&sq.id);
        let granted = kit.is_some_and(|k| {
            k.upgrades.iter().any(|u| {
                u.grants_slot_items.iter().any(|s| s == item)
                    // Milestone 72 (BUG-345): a weapon whose carrier fell is gone, so the
                    // Assault Pioneers may buy their Panzerschreck back.
                    && (u.weapons_granted == 0
                        || self.stats.live_slot_weapons.is_none()
                        || sq.slot_weapons.iter().any(|w| w.weapon.weapon_stem == u.weapon_stem))
                    && state.is_some_and(|s| s.installed_kit_upgrades.contains(&u.stem))
            })
        });
        granted || (item.contains("flamethrower") && sq.has_flamethrower)
    }
}
