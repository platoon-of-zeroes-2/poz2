//! What a player of an army can ever own, so that the pages leave out what nobody can have:
//! Relic copied squads from one army to another and left upgrades and abilities on them that ask
//! for an unlock only the first army's commanders grant, or for one of the Ardennes Assault
//! campaign.

use std::collections::HashSet;

use poz2_sim::doctrine::{DoctrineAbility, sbps_stem};
use poz2_sim::squad_kits::RetailSquadKit;
use poz2_sim::{BuildingTech, Faction, FactionTech, RETAIL_DOCTRINE_ABILITIES};

/// The retail names a finished `tech` answers to: its own, that of the player upgrade a
/// building's button hands out (`company_anvil_building_mp` gives `company_anvil_mp`), and the
/// command post it raises.
pub(super) fn granted_by(tech: BuildingTech) -> Vec<String> {
    let own = tech.retail_blueprint();
    let mut out = vec![own.to_string()];
    out.extend(own.strip_suffix("_building_mp").map(|name| format!("{name}_mp")));
    match tech {
        BuildingTech::BritishPlatoonPost => out.push("structure:british_building_1_mp".into()),
        BuildingTech::BritishCompanyPost => out.push("structure:british_building_2_mp".into()),
        _ => {}
    }
    out
}

/// Everything the commanders and the research of one army can unlock, by retail name.
pub(super) struct Unlocks(HashSet<String>);

impl Unlocks {
    pub(super) fn of(army: Faction) -> Self {
        let cards = army.commander_roster().into_iter().flat_map(|c| &c.abilities);
        let mut all: HashSet<String> = cards.clone().map(|slot| sbps_stem(slot.rgd_path).to_string()).collect();
        let rows = cards.filter_map(|slot| DoctrineAbility::by_path(slot.rgd_path));
        all.extend(rows.map(|row| row.upgrade.to_string()).filter(|up| !up.is_empty()));
        all.extend(BuildingTech::ALL.into_iter().filter(|tech| tech.faction() == army).flat_map(granted_by));
        all.extend(FactionTech::for_faction(army).iter().map(|tech| tech.retail_blueprint().to_string()));
        Self(all)
    }

    /// The upgrades of `kit` that no player of the army can ever buy.
    pub(super) fn never<'a>(&self, kit: &'a RetailSquadKit) -> Vec<&'a str> {
        let mut never: Vec<&str> = Vec::new();
        // One that waits for such an upgrade is out of reach too.
        loop {
            let more = kit.upgrades.iter().find(|u| !never.contains(&u.stem.as_str()) && !self.offers(&u.gates, &u.display_gates, &never));
            let Some(more) = more else { return never };
            never.push(&more.stem);
        }
    }

    /// Whether a squad can ever be offered an upgrade or an ability that asks for `gates`, when
    /// those of `shown` keep the button off its card until they are met
    /// (`SimWorld::player_retail_upgrades` and the display gates of the command card). `never` are
    /// the squad's own upgrades that it cannot have ([`Self::never`]).
    pub(super) fn offers(&self, gates: &[String], shown: &[String], never: &[&str]) -> bool {
        let owned = |gate: &str| match gate.split_once(':') {
            Some(("player", up)) => self.0.contains(up),
            Some(("squad", up)) => !never.contains(&up),
            _ => true,
        };
        let appears = shown.iter().all(|gate| match gate.strip_prefix("any:") {
            Some(any) => any.split('|').any(owned),
            None => owned(gate),
        });
        // One of the plain gates is enough, a building among them too. A gate that no
        // commander of any army has is the game's own flag (an Oberkommando headquarters).
        let doctrine = |up: &str| RETAIL_DOCTRINE_ABILITIES.iter().any(|r| r.upgrade == up || sbps_stem(r.rgd_path) == up);
        let locks: Vec<&str> = gates.iter().filter_map(|g| g.strip_prefix("player:")).collect();
        let locked = !locks.is_empty()
            && !gates.iter().any(|g| g.starts_with("structure:"))
            && locks.iter().all(|up| !self.0.contains(*up) && doctrine(up));
        appears && !locked
    }

    /// Whether a construction with `RetailConstructionSpec::req_upgrades` can ever be built.
    pub(super) fn opens(&self, required: &[String]) -> bool {
        required.is_empty() || required.iter().any(|entry| entry.split('+').all(|term| self.0.contains(term)))
    }
}
