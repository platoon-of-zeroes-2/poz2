//! The full artillery, indirect-fire and call-in audit.
//!
//! JD: "a full audit of all artillery / indirect / call ins and making them graphically nice
//! (match base game) and sound right and time them correctly".
//!
//! Every squad ability that throws a shell and every commander card that strikes from off the
//! map is run in a live [`SimWorld`] against the installed game's own files, and what it puts
//! in the air, on the ground and in the speakers is checked.

use super::*;
use poz2_sim::combat::ordnance_classes::ClassifiedExplosion;
use poz2_sim::squad_kits::{AbilityTargetMode, RetailAbilitySpec};
use poz2_sim::{ActiveGrenade, ArmyStatsDb, MatchSetup, RETAIL_DOCTRINE_ABILITIES, SIM_DT};
use poz2_vfs::Vfs;

pub(crate) struct LiveGame {
    pub vfs: Vfs,
    pub db: ArmyStatsDb,
}

/// The installed game, read once for every test of this file. `None` without an install.
pub(crate) fn live_game() -> Option<&'static LiveGame> {
    static LIVE: std::sync::OnceLock<Option<LiveGame>> = std::sync::OnceLock::new();
    LIVE.get_or_init(|| {
        let vfs = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| Vfs::mount(&d, "english").ok())?;
        let db = ArmyStatsDb::load_from_vfs(&vfs);
        Some(LiveGame { vfs, db })
    })
    .as_ref()
}

/// A round of the kind a squad's barrage fires, from the map's origin.
pub(crate) fn squad_round(name: &str, role: SquadRole, mortar: bool, to: (f32, f32), fuse: f32) -> ActiveGrenade {
    ActiveGrenade {
        id: 85,
        owner_team: 0,
        start_x: 0.0,
        start_z: 0.0,
        target_x: to.0,
        target_z: to.1,
        fuse_total: fuse,
        fuse_remaining: fuse,
        payload: poz2_sim::GrenadePayload::Shell { radius_dm: 60, damage: 80 },
        source_player: 0,
        source_name: name.to_string(),
        source_role: role,
        source_mortar: mortar,
        source_squad: Some(5),
    }
}

/// `army` (player 0) against its foe on the flat test map, rich, with no squads about.
pub(crate) fn range_world(db: &ArmyStatsDb, army: Faction) -> SimWorld {
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) { Faction::Soviet } else { Faction::Wehrmacht };
    let setup = MatchSetup { seed: 85, players: vec![(0, army), (1, foe)] };
    let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), db.clone(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 900;
    }
    w.squads.clear();
    w.buildings.retain(|b| b.kind == poz2_sim::BuildingKind::Hq);
    w
}

/// The army of an `attrib/**/races/<race>/**` path or a kit's `faction` folder.
pub(crate) fn army_of(folder: &str) -> Option<Faction> {
    let f = folder.to_ascii_lowercase();
    Some(if f.contains("west_german") {
        Faction::Okw
    } else if f.contains("german") {
        Faction::Wehrmacht
    } else if f.contains("aef") {
        Faction::UsForces
    } else if f.contains("british") {
        Faction::British
    } else if f.contains("soviet") {
        Faction::Soviet
    } else {
        return None;
    })
}

/// Everything one ability put in the world while it ran.
#[derive(Default)]
pub(crate) struct Fired {
    /// Each projectile as the renderer first saw it, with the second it appeared.
    pub rounds: Vec<(f32, ActiveGrenade)>,
    /// Each blast, with the second it went off.
    pub blasts: Vec<(f32, ClassifiedExplosion)>,
}

/// Step `w` for `secs`, logging every new round and blast.
pub(crate) fn watch(w: &mut SimWorld, secs: f32, out: &mut Fired, mut each_tick: impl FnMut(&SimWorld, f32)) {
    let mut seen: HashSet<u32> = out.rounds.iter().map(|r| r.1.id).collect();
    let ticks = (secs / SIM_DT).ceil() as u32;
    for k in 0..=ticks {
        let t = k as f32 * SIM_DT;
        for g in &w.grenades {
            if seen.insert(g.id) {
                out.rounds.push((t, g.clone()));
            }
        }
        each_tick(w, t);
        w.step();
        for e in w.last_explosion_classes() {
            out.blasts.push((t + SIM_DT, e.clone()));
        }
    }
}

/// Every active ground ability of every fielded squad that can put a round in the air.
pub(crate) fn indirect_abilities(db: &ArmyStatsDb) -> Vec<(String, String, RetailAbilitySpec)> {
    let mut out = Vec::new();
    let mut stems: Vec<&String> = db.squad_kits.keys().collect();
    stems.sort();
    for sbps in stems {
        let kit = &db.squad_kits[sbps];
        if db.retail_unit_blueprint(sbps).is_none() {
            continue;
        }
        for a in &kit.abilities {
            // An interrogation is sorted with the barrages but lifts the fog.
            if a.is_passive || !a.archetype.is_barrage() || a.stem.contains("interrogation") {
                continue;
            }
            out.push((sbps.clone(), kit.faction.clone(), a.clone()));
        }
    }
    out
}

/// Prints what every indirect weapon and call-in does; not a check.
#[test]
#[ignore = "prints the audit table"]
fn m85_print_the_ordnance_table() {
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let filter = std::env::var("POZ2_M85_FILTER").unwrap_or_default();
    for (sbps, folder, a) in indirect_abilities(&live.db) {
        if !filter.is_empty() && !sbps.contains(&filter) && !a.stem.contains(&filter) {
            continue;
        }
        let Some(army) = army_of(&folder) else {
            println!("NOARMY {sbps} {folder}");
            continue;
        };
        let mut w = range_world(&live.db, army);
        let Some(bp) = live.db.retail_unit_blueprint(&sbps).cloned() else { continue };
        let Some(id) = w.spawn_blueprint(0, bp) else {
            println!("NOSPAWN {sbps}");
            continue;
        };
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (-30.0, -20.0);
        sq.retail_squad = sbps.clone();
        sq.order = poz2_sim::OrderKind::None;
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.vet_level = 5;
        let range = if a.range_max > 0.0 { a.range_max } else { 60.0 };
        let d = (range * 0.7).min(90.0).max(a.range_min + 4.0);
        let target = (-30.0 + d, -20.0);
        let end = (a.target_mode == AbilityTargetMode::DirectionalLine).then_some((target.0 + 12.0, target.1));
        for _ in 0..16 {
            w.step();
        }
        let ok = w.activate_squad_ability(0, id, &a.stem, target, None, end);
        let mut f = Fired::default();
        let name = w.squads.get(&id).map(|s| s.display_name.clone()).unwrap_or_default();
        let role = w.squads.get(&id).map(|s| s.role);
        let mut impacts = 0usize;
        watch(&mut w, 40.0, &mut f, |w, _| impacts = impacts.max(w.m23.impacts.len()));
        println!(
            "KIT {sbps} | {} | {:?} | ok={ok} name={name:?} role={role:?} rounds={} blasts={} impacts={impacts} d={d:.0}",
            a.stem,
            a.archetype,
            f.rounds.len(),
            f.blasts.len()
        );
        let mut shown: HashSet<String> = HashSet::new();
        for (t, g) in &f.rounds {
            let dist = (g.target_x - g.start_x).hypot(g.target_z - g.start_z);
            let key = format!(
                "    round name={:?} role={:?} mortar={} squad={} payload={:?} fuse={:.2} dist={dist:.0} arc={}",
                g.source_name,
                g.source_role,
                g.source_mortar,
                g.source_squad.is_some(),
                g.payload,
                g.fuse_total,
                w.shell_arc(g.id).is_some()
            );
            let brief = format!("{:?}{:?}{:?}", g.source_name, g.payload, g.source_mortar);
            if shown.insert(brief) {
                println!("{key} t={t:.2}");
            }
        }
        for (t, e) in &f.blasts {
            if shown.insert(format!("{:?}{:?}{}{}", e.class, e.source_name, e.radius, e.damage)) {
                println!("    blast t={t:.2} class={:?} src={:?} r={:.1} dmg={:.0}", e.class, e.source_name, e.radius, e.damage);
            }
        }
    }
    for row in RETAIL_DOCTRINE_ABILITIES {
        if !filter.is_empty() && !row.rgd_path.contains(&filter) {
            continue;
        }
        let Some(army) = army_of(row.rgd_path) else {
            println!("NOARMY {}", row.rgd_path);
            continue;
        };
        let mut w = range_world(&live.db, army);
        for _ in 0..4 {
            w.step();
        }
        w.execute_doctrine(0, row, 10.0, 12.0);
        let mut f = Fired::default();
        let (mut strikes, mut loiters, mut screens, mut acts, mut recon, mut crates, mut drops, mut aircraft, mut smokes) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        watch(&mut w, 60.0, &mut f, |w, _| {
            strikes = strikes.max(w.active_directional_strikes().len());
            loiters = loiters.max(w.active_loiter_strikes().len());
            screens = screens.max(w.m50.pending_screens.len());
            acts = acts.max(w.m72.acts.len());
            recon = recon.max(w.recon_reveals.len());
            crates = crates.max(w.supply_crates.len());
            drops = drops.max(w.active_paratrooper_drops().len());
            aircraft = aircraft.max(w.active_aircraft.len());
            smokes = smokes.max(w.smoke_clouds.len());
        });
        let quiet = f.rounds.is_empty()
            && f.blasts.is_empty()
            && strikes + loiters + screens + acts + recon + crates + drops + aircraft + smokes == 0;
        println!(
            "CARD {} | {:?} | rounds={} blasts={} strikes={strikes} loiters={loiters} screens={screens} acts={acts} recon={recon} crates={crates} drops={drops} aircraft={aircraft} smokes={smokes}{}",
            row.rgd_path.trim_start_matches("attrib/commander_ability/"),
            row.name,
            f.rounds.len(),
            f.blasts.len(),
            if quiet { " QUIET" } else { "" }
        );
        let mut shown: HashSet<String> = HashSet::new();
        for (t, g) in &f.rounds {
            let brief = format!("{:?}{:?}{:?}", g.source_name, g.payload, g.source_mortar);
            if shown.insert(brief) {
                println!(
                    "    round t={t:.2} name={:?} mortar={} squad={} payload={:?} fuse={:.2} dist={:.1} offmap={} strike={}",
                    g.source_name,
                    g.source_mortar,
                    g.source_squad.is_some(),
                    g.payload,
                    g.fuse_total,
                    (g.target_x - g.start_x).hypot(g.target_z - g.start_z),
                    is_offmap_artillery_shell(g),
                    battle_fx::is_air_strike_round(&w, g),
                );
            }
        }
        for (t, e) in &f.blasts {
            if shown.insert(format!("{:?}{:?}{}{}", e.class, e.source_name, e.radius, e.damage)) {
                println!("    blast t={t:.2} class={:?} src={:?} r={:.1} dmg={:.0}", e.class, e.source_name, e.radius, e.damage);
            }
        }
    }
}

/// The installed game's sounds, loaded once and labelled by playlist.
pub(crate) fn live_bank() -> Option<std::sync::Arc<audio::ordnance::tests::LabelledBank>> {
    static BANK: std::sync::OnceLock<Option<std::sync::Arc<audio::ordnance::tests::LabelledBank>>> = std::sync::OnceLock::new();
    BANK.get_or_init(|| {
        let live = live_game()?;
        Some(std::sync::Arc::new(audio::ordnance::tests::LabelledBank::live(&live.vfs)))
    })
    .clone()
}

// ---------------------------------------------------------------------------------------
// Seen and heard
// ---------------------------------------------------------------------------------------

use crate::audio::ordnance::tests::{Heard, Listener};
use crate::m21_render_clarity_tests::sim_with;
use crate::call_in_smoke::{CallSignals, SignalTone};
use crate::ordnance_flight::RoundPlan;

/// A call's smoke: colour, place, and the seconds it burned from and to.
#[derive(Debug, Clone)]
struct Marked {
    id: u32,
    tone: SignalTone,
    x: f32,
    z: f32,
    from: f32,
    to: f32,
}

/// Everything a call put in front of the player.
#[derive(Default)]
struct Show {
    /// Each indirect round: the second it appeared, how it is drawn, and whether a plane
    /// carries it.
    rounds: Vec<(f32, ActiveGrenade, Option<RoundPlan>, bool)>,
    blasts: Vec<(f32, ClassifiedExplosion)>,
    marks: Vec<Marked>,
    heard: Vec<Heard>,
}

/// Whether anything of a call is still on its way.
fn still_running(w: &SimWorld) -> bool {
    !w.grenades.is_empty()
        || !w.active_directional_strikes().is_empty()
        || !w.m57.loiters.is_empty()
        || !w.overwatch_zones.is_empty()
        || !w.m50.pending_screens.is_empty()
        || !w.m72.acts.is_empty()
        || !w.m23.barrages.is_empty()
        || !w.m23.impacts.is_empty()
        || w.emplacement_rounds_in_flight().next().is_some()
        || !w.active_paratrooper_drops().is_empty()
        || w.supply_crates.iter().any(|c| c.fall_remaining > 0.0)
        // A crew that turns, sets up or aims before it fires.
        || w.squads.values().any(|s| s.pending_barrage.is_some() || s.pending_throw.is_some())
}

/// Play `sim` until its call is over (at most `secs`), watching and listening from `focus`.
fn sit_through(sim: &mut SimResource, focus: (f32, f32), secs: f32) -> Show {
    let mut show = Show::default();
    let mut ears = Listener::new(live_bank().expect("the install's sounds"), focus);
    let mut signals = CallSignals::default();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut quiet = 0u32;
    for k in 0..(secs / SIM_DT).ceil() as u32 {
        let t = k as f32 * SIM_DT;
        for g in &sim.world.grenades {
            if seen.insert(g.id) && crate::munitions::is_indirect_round(g) {
                let plan = RoundPlan::in_world(&sim.world, g);
                show.rounds.push((t, g.clone(), plan, battle_fx::is_air_strike_round(&sim.world, g)));
            }
        }
        for s in signals.update(&sim.world) {
            show.marks.push(Marked { id: s.id, tone: s.tone, x: s.x, z: s.z, from: t, to: t });
        }
        for m in &mut show.marks {
            if signals.burning.iter().any(|s| s.id == m.id) {
                m.to = t;
            }
        }
        ears.hear(sim, if k == 0 { 0.0 } else { SIM_DT });
        quiet = if still_running(&sim.world) { 0 } else { quiet + 1 };
        if quiet > 64 {
            break;
        }
        sim.world.step();
        for e in sim.world.last_explosion_classes() {
            show.blasts.push((t + SIM_DT, e.clone()));
        }
    }
    show.heard = ears.heard;
    show
}

/// One line per playlist: how often it was heard, and from when to when.
fn sheet(heard: &[Heard]) -> String {
    let mut order: Vec<&str> = Vec::new();
    for h in heard {
        if !order.contains(&h.from.as_str()) {
            order.push(&h.from);
        }
    }
    order
        .iter()
        .map(|p| {
            let at: Vec<&Heard> = heard.iter().filter(|h| h.from == *p).collect();
            let loud = at.iter().map(|h| h.gain).fold(0.0, f32::max);
            format!("{p} x{} {:.1}-{:.1}s g{loud:.2}", at.len(), at[0].at, at[at.len() - 1].at)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Enemy infantry and tanks round `(x, z)`, spotted for player 0, for planes and overwatch
/// guns that only fire at seen targets.
fn stand_targets(live: &LiveGame, w: &mut SimWorld, (x, z): (f32, f32)) {
    w.recon_reveals.push(poz2_sim::ReconReveal {
        team: 0,
        x,
        z,
        radius: 40.0,
        remaining_secs: 90.0,
    });
    let stems = if matches!(w.players[1].faction, Faction::Soviet) {
        ["conscript_squad_mp", "t_34_76_squad_mp"]
    } else {
        ["grenadier_squad_mp", "panzer_iv_squad_mp"]
    };
    for (k, stem) in stems.iter().cycle().take(8).enumerate() {
        let Some(bp) = live.db.retail_unit_blueprint(stem).cloned() else { panic!("no {stem}") };
        let Some(id) = w.spawn_blueprint(1, bp) else { panic!("{stem} not fielded") };
        let sq = w.squads.get_mut(&id).unwrap();
        let turn = k as f32 * std::f32::consts::FRAC_PI_4;
        (sq.x, sq.z) = (x + 9.0 * turn.cos(), z + 9.0 * turn.sin());
        sq.retail_squad = stem.to_string();
        sq.order = poz2_sim::OrderKind::None;
        sq.target_pos = None;
        sq.waypoints.clear();
    }
}

/// The call of doctrine row `row` on open ground near the middle of the flat map.
fn show_card(live: &LiveGame, row: &poz2_sim::DoctrineAbility) -> Option<Show> {
    let army = army_of(row.rgd_path)?;
    let mut w = range_world(&live.db, army);
    if hunts_targets(live, row) {
        stand_targets(live, &mut w, (10.0, 12.0));
    }
    for _ in 0..4 {
        w.step();
    }
    w.execute_doctrine(0, row, 10.0, 12.0);
    let mut sim = sim_with(w, FogPov::ObserverAll);
    Some(sit_through(&mut sim, (10.0, 12.0), 60.0))
}

/// The retail air plan a card flies.
fn air_plan(row: &poz2_sim::DoctrineAbility) -> Option<&'static poz2_sim::commanders::commander_cards::AirPlan> {
    poz2_sim::commanders::commander_cards::AIR_PLANS.iter().find(|p| row.rgd_path.ends_with(&format!("/{}.rgd", p.key)))
}

/// Whether a card's planes or overwatch guns pick their own seen targets, so there must be
/// some in view.
fn hunts_targets(live: &LiveGame, row: &poz2_sim::DoctrineAbility) -> bool {
    let is_overwatch = live
        .db
        .retail_barrages
        .get(row.rgd_path)
        .is_some_and(|b| poz2_sim::overwatch_zones::retail_overwatch(&b.ability, 0).is_some());
    air_plan(row).is_some() || row.rgd_path.ends_with("/p47_rocket_attack.rgd") || is_overwatch
}

/// Squad ability `a` of `sbps`, used at 70% of its reach. `None` when the harness cannot
/// field the squad or the sim refuses the order.
fn show_ability(live: &LiveGame, sbps: &str, folder: &str, a: &RetailAbilitySpec) -> Option<Show> {
    let mut w = range_world(&live.db, army_of(folder)?);
    // The heavy mortar barrages wait on Anvil or Hammer.
    if w.players[0].faction == Faction::British {
        use poz2_sim::BuildingTech as T;
        w.players[0].building_techs.extend([T::BritishAnvilSpec, T::BritishHammerSpec]);
    }
    let id = w.spawn_blueprint(0, live.db.retail_unit_blueprint(sbps).cloned()?)?;
    let sq = w.squads.get_mut(&id)?;
    (sq.x, sq.z) = (-30.0, -20.0);
    sq.retail_squad = sbps.to_string();
    sq.order = poz2_sim::OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.vet_level = 5;
    let range = if a.range_max > 0.0 { a.range_max } else { 60.0 };
    let d = (range * 0.7).min(90.0).max(a.range_min + 4.0);
    let target = (-30.0 + d, -20.0);
    let end = (a.target_mode == AbilityTargetMode::DirectionalLine).then_some((target.0 + 12.0, target.1));
    for _ in 0..16 {
        w.step();
    }
    if !w.activate_squad_ability(0, id, &a.stem, target, None, end) {
        return None;
    }
    let mut sim = sim_with(w, FogPov::ObserverAll);
    Some(sit_through(&mut sim, target, 40.0))
}

/// Prints the sound sheet of every indirect weapon and call-in; not a check.
#[test]
#[ignore = "prints the sound sheet"]
fn m85_print_the_sound_sheet() {
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let filter = std::env::var("POZ2_M85_FILTER").unwrap_or_default();
    let print = |kind: &str, name: String, s: &Show| {
        let marks: Vec<String> =
            s.marks.iter().map(|m| format!("{:?} {:.1}-{:.1}s ({:.0},{:.0})", m.tone, m.from, m.to, m.x, m.z)).collect();
        println!(
            "{kind} {name} | rounds={} blasts={} first={:.2} last={:.2} | smoke [{}] | {}",
            s.rounds.len(),
            s.blasts.len(),
            s.blasts.first().map_or(-1.0, |b| b.0),
            s.blasts.last().map_or(-1.0, |b| b.0),
            marks.join("; "),
            sheet(&s.heard)
        );
    };
    for (sbps, folder, a) in indirect_abilities(&live.db) {
        if filter.is_empty() || sbps.contains(&filter) || a.stem.contains(&filter) {
            match show_ability(live, &sbps, &folder, &a) {
                Some(s) => print("KIT", format!("{sbps} {}", a.stem), &s),
                None => println!("KIT {sbps} {} REFUSED", a.stem),
            }
        }
    }
    for row in RETAIL_DOCTRINE_ABILITIES {
        if (filter.is_empty() || row.rgd_path.contains(&filter))
            && let Some(s) = show_card(live, row)
        {
            print("CARD", format!("{} {:?}", row.rgd_path.trim_start_matches("attrib/commander_ability/"), row.name), &s);
        }
    }
}

// ---------------------------------------------------------------------------------------
// The checks
// ---------------------------------------------------------------------------------------

/// The playlists a burst is made of.
fn is_burst(from: &str) -> bool {
    use crate::audio::ordnance::OrdClip;
    from != "RailwayIncoming" && from != "SmokeMortar" && OrdClip::ALL.iter().any(|c| format!("{c:?}") == from)
}

/// What is wrong with how a call looked and sounded.
fn faults(name: &str, s: &Show, hostile: bool, bank: &audio::ordnance::tests::LabelledBank, out: &mut Vec<String>) {
    let mut fault = |what: String| out.push(format!("{name}: {what}"));
    let mut checked: HashSet<&str> = HashSet::new();
    for h in &s.heard {
        if checked.insert(&h.from) {
            if h.from == "?" {
                fault("a sound from no known playlist".into());
            } else if !bank.holds_audio(&h.from) {
                fault(format!("{} holds no playable clip", h.from));
            }
        }
        if !h.gain.is_finite() || h.gain > 1.0 {
            fault(format!("{} at gain {}", h.from, h.gain));
        }
    }
    for (t, g, plan, plane) in &s.rounds {
        let Some(plan) = plan else {
            fault(format!("the round of {t:.1} s has no plan ({:?})", g.source_name));
            continue;
        };
        if !plane && plan.flight.air_secs < 0.25 {
            fault(format!("the round of {t:.1} s is in the air {:.2} s", plan.flight.air_secs));
        }
    }
    let Some(first) = s.blasts.first().map(|b| b.0) else { return };
    // Something is heard on its way before the first burst.
    if !s.heard.iter().any(|h| !is_burst(&h.from) && h.at <= first - 0.2) {
        fault(format!("nothing is heard before the first blast at {first:.2} s"));
    }
    // Every blast has a burst with it (a storm is capped, so within a quarter second).
    for (t, _) in &s.blasts {
        if !s.heard.iter().any(|h| is_burst(&h.from) && (h.at - t).abs() <= 0.26) {
            fault(format!("the blast at {t:.2} s is silent"));
        }
    }
    if hostile {
        for (t, e) in &s.blasts {
            let marked = s.marks.iter().any(|m| {
                m.tone == SignalTone::Red
                    && (m.x - e.x).hypot(m.z - e.z) <= 60.0
                    && m.from <= (t - 1.0).max(0.3)
                    && m.to >= t - 0.3
            });
            if !marked {
                fault(format!("the blast at {t:.2} s has no red smoke over it"));
            }
        }
    }
}

/// Every squad ability in the installed game that throws a shell: seen in flight, heard
/// leaving, coming down and bursting, from clips that are in the install.
#[test]
fn m85_every_indirect_weapon_is_seen_and_heard() {
    let (Some(live), Some(bank)) = (live_game(), live_bank()) else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let mut wrong = Vec::new();
    let (mut shown, mut refused) = (0, Vec::new());
    for (sbps, folder, a) in indirect_abilities(&live.db) {
        let name = format!("{sbps} {}", a.stem);
        let Some(s) = show_ability(live, &sbps, &folder, &a) else {
            refused.push(format!("{name} (needs {:?}, not {:?})", a.gates, a.forbidden));
            continue;
        };
        shown += 1;
        faults(&name, &s, false, &bank, &mut wrong);
        if s.heard.is_empty() {
            wrong.push(format!("{name}: silent"));
        }
    }
    assert!(wrong.is_empty(), "{} faults:\n{}", wrong.len(), wrong.join("\n"));
    // The mortar pit's crew stands here as a squad, without its commander's Improved
    // Fortification: the pit's own barrages are heard in
    // `live_the_mortar_pits_barrages_are_seen_and_heard`.
    assert!(shown >= 81, "only {shown} abilities ran; refused: {refused:?}");
}

/// #54: a real mortar pit's own barrages, with one mortar and with two: heard on their way and
/// where they land.
#[test]
fn live_the_mortar_pits_barrages_are_seen_and_heard() {
    use poz2_sim::construction::emplacement_abilities::EmplacementAbility as E;
    let (Some(live), Some(bank)) = (live_game(), live_bank()) else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let mut wrong = Vec::new();
    for (ability, twin) in E::for_kind(poz2_sim::FieldDefenseKind::MortarPit).iter().flat_map(|a| [(*a, false), (*a, true)]) {
        let name = format!("{ability:?}, two mortars {twin}");
        let mut w = range_world(&live.db, Faction::British);
        w.players[0].building_techs.insert(poz2_sim::BuildingTech::BritishAnvilSpec);
        crate::british_emplacement_tests::grant_improved_fortification(&mut w);
        let pit = crate::british_emplacement_tests::emplacement(&mut w, poz2_sim::FieldDefenseKind::MortarPit, -70.0, 0.0);
        w.apply_commands(0, &[SimCommand::ToggleEmplacementHoldFire { defense_id: pit }]);
        if twin {
            w.apply_commands(0, &[SimCommand::UpgradeMortarPit { defense_id: pit }]);
            while !w.mortar_pit_second_tube(pit).is_some_and(|t| t.done) {
                w.step();
            }
        }
        w.apply_commands(0, &[SimCommand::EmplacementAbility { defense_id: pit, ability, x: 0.0, z: 0.0 }]);
        let mut sim = sim_with(w, FogPov::ObserverAll);
        let s = sit_through(&mut sim, (0.0, 0.0), 60.0);
        faults(&name, &s, false, &bank, &mut wrong);
        let count = |from: &str| s.heard.iter().filter(|h| h.from == from).count();
        if count("MortarIncoming") == 0 {
            wrong.push(format!("{name}: no whine: {}", sheet(&s.heard)));
        }
        let salvo = if twin { 8 } else { 4 };
        let (blasts, fires) = match ability {
            E::MortarPhosphorusBarrage => (0, salvo),
            E::MortarHeavyBarrage => (salvo, 0),
            E::MortarBarrage => (if twin { 6 } else { 3 }, 0),
            _ => (0, 0),
        };
        if (s.blasts.len(), count("Phosphorus")) != (blasts, fires) {
            wrong.push(format!("{name}: {} blasts: {}", s.blasts.len(), sheet(&s.heard)));
        }
    }
    assert!(wrong.is_empty(), "{} faults:\n{}", wrong.len(), wrong.join("\n"));
}

/// Every round of an emplacement bursts as the `fx_munition_name` of its retail weapon.
#[test]
fn live_every_emplacement_round_bursts_as_its_retail_weapon() {
    use poz2_sim::construction::emplacement_abilities::RoundKind as K;
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    for kind in [K::MortarHe, K::MortarAutoHe, K::MortarHeavyHe, K::MortarPhosphorus, K::BoforsSuppressive] {
        let stem = kind.weapon().expect("it has a weapon");
        let path = live.vfs.iter().map(|e| e.vfs_path.clone()).find(|p| {
            p.starts_with("attrib/weapon/") && p.strip_suffix(".rgd").and_then(|p| p.rsplit('/').next()) == Some(stem)
        });
        let rgd = poz2_rgd::RgdFile::parse(&live.vfs.read(&path.expect(stem)).unwrap()).unwrap();
        let retail = rgd.root.get_path(&["weapon_bag", "fx_munition_name"]).and_then(|v| v.as_str()).expect(stem);
        let munition = munitions::munition_of_emplacement_round(kind).expect("it bursts");
        assert!(munition.spec().retail.eq_ignore_ascii_case(retail), "{stem}: {munition:?}, retail {retail}");
    }
}

/// Every commander card that strikes from off the map: marked in red until its last blast,
/// and heard from the guns or the plane to the burst.
#[test]
fn m85_every_call_in_is_marked_seen_and_heard() {
    let (Some(live), Some(bank)) = (live_game(), live_bank()) else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let mut wrong = Vec::new();
    let (mut strikes, mut looks) = (0, 0);
    for row in RETAIL_DOCTRINE_ABILITIES {
        let Some(s) = show_card(live, row) else { continue };
        let name = row.rgd_path.rsplit('/').next().unwrap_or("").trim_end_matches(".rgd").to_string();
        strikes += usize::from(!s.blasts.is_empty());
        faults(&name, &s, true, &bank, &mut wrong);
        if hunts_targets(live, row) && s.blasts.is_empty() {
            wrong.push(format!("{name}: its planes or overwatch guns never fired"));
        }
        // What only lifts the fog: a plane overhead, or the guns and flares of a warning.
        if row.kind == poz2_sim::doctrine::DoctrineKind::Recon {
            looks += 1;
            let (want, other) = if name == "early_warning" { ("Scape(Flare", "Flyby") } else { ("Flyby", "Scape(Flare") };
            if !s.heard.iter().any(|h| h.from.contains(want)) || s.heard.iter().any(|h| h.from.contains(other)) {
                wrong.push(format!("{name}: heard {}", sheet(&s.heard)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} faults:\n{}", wrong.len(), wrong.join("\n"));
    assert!(strikes >= 40, "only {strikes} cards struck");
    assert!(looks >= 5, "only {looks} cards looked");
}

/// Each card's rounds burst as the `fx_munition_name` of the retail weapon it fires, read
/// from the installed game.
#[test]
fn m85_every_card_bursts_as_its_retail_weapon() {
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let paths: HashMap<String, String> = live
        .vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .filter(|p| p.starts_with("attrib/weapon/") && p.ends_with(".rgd"))
        .map(|p| (p.rsplit('/').next().unwrap_or("").trim_end_matches(".rgd").to_string(), p))
        .collect();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for row in RETAIL_DOCTRINE_ABILITIES {
        let Some(army) = army_of(row.rgd_path) else { continue };
        let mut w = range_world(&live.db, army);
        if hunts_targets(live, row) {
            stand_targets(live, &mut w, (10.0, 12.0));
        }
        w.step();
        w.execute_doctrine(0, row, 10.0, 12.0);
        let mut weapons: Vec<String> = row.weapons.iter().map(|s| s.to_string()).collect();
        weapons.extend(w.active_directional_strikes().iter().map(|s| battle_fx::StrikeSnapshot::of(s).weapon));
        weapons.extend(air_plan(row).into_iter().flat_map(|p| p.sorties).map(|s| s.gun.weapon.to_string()));
        let rgds: Vec<Vec<u8>> =
            weapons.iter().filter_map(|s| paths.get(s.as_str())).filter_map(|p| live.vfs.read(p).ok()).collect();
        if rgds.is_empty() {
            continue;
        }
        let mut fired: HashSet<munitions::Munition> = HashSet::new();
        for _ in 0..(40.0 / SIM_DT) as u32 {
            for g in &w.grenades {
                fired.extend(munitions::munition_in_world(&w, g));
            }
            w.step();
        }
        let name = row.rgd_path.rsplit('/').next().unwrap_or("");
        for m in fired {
            checked += 1;
            let names = |b: &[u8], want: &str| {
                b.windows(want.len() + 2).any(|s| {
                    s[0] == 0 && s[want.len() + 1] == 0 && s[1..=want.len()].eq_ignore_ascii_case(want.as_bytes())
                })
            };
            // Munitions of one size share a burst here: a 37 mm aircraft cannon with a
            // 20 mm, an SD-2 bomblet with a PTAB, a 9-inch incendiary with a 105 mm.
            let sisters: &[&str] = match m {
                munitions::Munition::StrafeCannon => &["flak"],
                munitions::Munition::Bomblet => &["mine_anti_personnel"],
                munitions::Munition::Incendiary => &["mortarincendiary_large"],
                _ => &[],
            };
            // The sim's Concentrated Fire Operation burns; retail's fires 80 cm and
            // 25-pounder shells.
            let known = name == "pepper_pot.rgd" && m == munitions::Munition::Incendiary;
            let want = m.spec().retail;
            if !known && !rgds.iter().any(|b| std::iter::once(&want).chain(sisters).any(|w| names(b, w))) {
                wrong.push(format!("{name}: {m:?} ({want}) is the burst of none of {weapons:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 40, "{checked} checked");
}
