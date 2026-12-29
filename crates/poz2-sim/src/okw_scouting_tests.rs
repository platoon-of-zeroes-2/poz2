//! The Raketenwerfer's net and the Kubelwagen's minimap contacts ([`crate::okw_scouting`]).
use crate::okw_scouting::{RAK_NET_STEM, UHU_SBPS};
use crate::*;

const RAK: &str = "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp";
const KUBEL: &str = "kubelwagen_squad_mp";
const T34: &str = "t_34_76_squad_mp";
const SNIPER: &str = "sniper_team_mp";
const MEN: &str = "conscript_squad_mp";

/// Two players a side, nobody on the field.
fn field() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 88,
            players: vec![
                (0, Faction::Okw),
                (1, Faction::Soviet),
                (0, Faction::Wehrmacht),
                (1, Faction::Soviet),
            ],
        },
    );
    w.points.clear();
    w.squads.clear();
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w
}

fn unit(w: &mut SimWorld, player: PlayerId, sbps: &str, at: (f32, f32), vet: u8) -> SquadId {
    let bp = match sbps {
        T34 => w.stats.get_for_faction(Faction::Soviet, SquadRole::LightTank).clone(),
        SNIPER => w.stats.get_for_faction(Faction::Soviet, SquadRole::Sniper).clone(),
        MEN => w.stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).clone(),
        _ => w.stats.roster_blueprint(roster_unit(sbps).unwrap()),
    };
    let id = w.spawn_blueprint(player, bp).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = at;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.order = OrderKind::None;
    sq.vet_level = vet;
    sq.hold_fire = true;
    id
}

fn run(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
}

fn press_net(w: &mut SimWorld, id: SquadId) {
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: RAK_NET_STEM.into(),
            target_x: x,
            target_z: z,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
}

fn moved(w: &mut SimWorld, id: SquadId, to: (f32, f32), secs: f32) -> f32 {
    let from = (w.squads[&id].x, w.squads[&id].z);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: to.0,
            z: to.1,
            facing: None,
        }],
    );
    run(w, secs);
    dist_sq(from.0, from.1, w.squads[&id].x, w.squads[&id].z).sqrt()
}

#[test]
fn a_raketenwerfer_hides_from_vet_one_and_stays_put_until_its_net_is_off() {
    let mut w = field();
    let rak = unit(&mut w, 0, RAK, (0.0, 60.0), 0);
    press_net(&mut w, rak);
    run(&mut w, 1.0);
    assert!(!w.squads[&rak].stealthed, "refused at Vet 0");
    w.squads.get_mut(&rak).unwrap().vet_level = 1;
    press_net(&mut w, rak);
    run(&mut w, 1.0);
    assert!(w.squads[&rak].stealthed);
    let gone = moved(&mut w, rak, (0.0, 30.0), 6.0);
    assert!(gone < 0.5, "it moved {gone} m under its net");
    assert!(w.squads[&rak].stealthed);
    // The second press takes the net off, and it goes.
    press_net(&mut w, rak);
    run(&mut w, 1.0);
    assert!(!w.squads[&rak].stealthed, "the net came off");
    let gone = moved(&mut w, rak, (0.0, 30.0), 6.0);
    assert!(gone > 5.0, "it moved only {gone} m");
    assert!(!w.squads[&rak].stealthed);
}

#[test]
fn a_raketenwerfer_under_its_net_can_be_sent_home() {
    let mut w = field();
    let rak = unit(&mut w, 0, RAK, (0.0, 0.0), 1);
    press_net(&mut w, rak);
    run(&mut w, 1.0);
    assert!(w.squads[&rak].stealthed);
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: rak }]);
    let from = (w.squads[&rak].x, w.squads[&rak].z);
    run(&mut w, 4.0);
    let sq = &w.squads[&rak];
    assert!(!sq.stealthed);
    assert!(dist_sq(from.0, from.1, sq.x, sq.z) > 25.0);
}

#[test]
fn a_shot_gives_the_net_away() {
    let mut w = field();
    let rak = unit(&mut w, 0, RAK, (0.0, 0.0), 3);
    let tank = unit(&mut w, 1, T34, (0.0, 30.0), 0);
    press_net(&mut w, rak);
    w.squads.get_mut(&rak).unwrap().facing_yaw = 0.0;
    run(&mut w, 1.0);
    assert!(w.squads[&rak].stealthed);
    assert!(w.rak_first_strike(&w.squads[&rak]));
    let before = w.squads[&tank].current_model_hp;
    w.squads.get_mut(&rak).unwrap().hold_fire = false;
    let mut shown = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        shown |= !w.squads[&rak].stealthed;
    }
    assert!(shown, "it shot and stayed hidden");
    assert!(w.squads.get(&tank).is_none_or(|t| t.current_model_hp < before));
    assert!(!w.rak_first_strike(&w.squads[&rak]), "only the first shot");
}

#[test]
fn a_kubelwagen_in_detection_mode_shows_infantry_on_its_owners_minimap() {
    let mut w = field();
    let car = unit(&mut w, 0, KUBEL, (0.0, 0.0), 0);
    let near = unit(&mut w, 1, MEN, (0.0, 70.0), 0);
    let sniper = unit(&mut w, 1, SNIPER, (60.0, 0.0), 0);
    w.add_crater(60.0, 0.0, 3.0, 0.5, false);
    unit(&mut w, 1, MEN, (0.0, 90.0), 0);
    unit(&mut w, 1, T34, (0.0, -60.0), 0);
    unit(&mut w, 2, MEN, (0.0, 20.0), 0);
    let look = [SimCommand::ToggleVehicleDetection { squad_id: car }];
    w.apply_commands(0, &look);
    assert!(w.minimap_contacts(0).is_empty(), "Vet 0 has no such mode");
    w.squads.get_mut(&car).unwrap().vet_level = 1;
    assert!(w.minimap_contacts(0).is_empty(), "it is off");
    w.apply_commands(0, &look);
    run(&mut w, 1.0);
    assert!(w.squads[&sniper].stealthed, "the sniper hides");
    let seen = w.minimap_contacts(0);
    assert_eq!(seen.len(), 2, "one squad and the hidden sniper: {seen:?}");
    let at = |id: SquadId| (w.squads[&id].x, w.squads[&id].z);
    for id in [near, sniper] {
        assert!(seen.iter().any(|c| (c.x, c.z) == at(id)));
        assert!(!w.is_squad_visible_to_team(id, 0), "a dot is not a view");
    }
    assert!(w.minimap_contacts(2).is_empty(), "not on a team mate's");
    assert!(w.minimap_contacts(1).is_empty());
}

/// The infrared half-track looks all the time, farther, and finds vehicles too.
#[test]
fn an_infrared_half_track_shows_everything_within_90_m_on_its_owners_minimap() {
    let mut w = field();
    let uhu = unit(&mut w, 0, UHU_SBPS, (0.0, 0.0), 0);
    let near = unit(&mut w, 1, MEN, (0.0, 85.0), 0);
    let tank = unit(&mut w, 1, T34, (0.0, -85.0), 0);
    unit(&mut w, 1, MEN, (95.0, 0.0), 0);
    unit(&mut w, 2, MEN, (0.0, 20.0), 0);
    run(&mut w, 1.0);
    let seen = w.minimap_contacts(0);
    assert_eq!(seen.len(), 2, "{seen:?}");
    for id in [near, tank] {
        assert!(seen.iter().any(|c| (c.x, c.z) == (w.squads[&id].x, w.squads[&id].z)));
        assert!(!w.is_squad_visible_to_team(id, 0), "a dot is not a view");
    }
    assert!(w.minimap_contacts(2).is_empty(), "not on a team mate's");
    assert_eq!(
        crate::visibility::camouflage::squad_camo_detection_radius(&w.squads[&uhu]),
        25.0
    );
    w.squads.remove(&uhu);
    assert!(w.minimap_contacts(0).is_empty());
}

#[test]
fn a_second_press_takes_the_net_off() {
    let mut w = field();
    let rak = unit(&mut w, 0, RAK, (0.0, 60.0), 1);
    press_net(&mut w, rak);
    run(&mut w, 1.0);
    assert!(w.squads[&rak].stealthed);
    press_net(&mut w, rak);
    run(&mut w, 20.0);
    assert!(!w.squads[&rak].stealthed);
}
