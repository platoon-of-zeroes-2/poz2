use super::*;

fn pairs(of: &[(String, String)]) -> Vec<(&str, &str)> {
    of.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
}

fn price(of: &Lines) -> Vec<(Price, &str)> {
    of.price.iter().map(|(what, figure)| (*what, figure.as_str())).collect()
}

/// Every way a builder writes a price comes out as the same figures.
#[test]
fn a_price_is_told_apart_however_it_is_written() {
    use Price::*;
    let read = |line: &str| Lines::read(line);
    assert_eq!(price(&read("240 MP / 15 Fuel / 7 Pop / 30s")), [
        (Manpower, "240"),
        (Fuel, "15"),
        (Population, "7"),
        (Time, "30s"),
    ]);
    assert_eq!(price(&read("2 CP  |  60 Mun  |  CD 45s")), [(CommandPoints, "2 CP"), (Munitions, "60"), (Time, "Recharge 45s")]);
    assert_eq!(price(&read("120/30F")), [(Manpower, "120"), (Fuel, "30")]);
    assert_eq!(price(&read("Free")), [(Plain, "Free")]);
    let grenade = read("30 Mun  |  Range 15m");
    assert_eq!(price(&grenade), [(Munitions, "30")]);
    assert_eq!(pairs(&grenade.stats), [("Range", "15m")]);
}

/// A sentence that begins with a figure, or a price further down, is not the price line.
#[test]
fn only_figures_make_a_price() {
    for words in ["4 men with rifles.", "Builds sandbags in 12 seconds", "A light tank."] {
        let read = Lines::read(words);
        assert_eq!((read.price.len(), read.words.as_slice()), (0, [words.to_string()].as_slice()), "{words}");
    }
}

#[test]
fn the_numbers_of_a_unit_are_pairs() {
    let read = Lines::read("280 MP / 6 Pop / 25s\nFights other infantry.\nHP 80x6  |  Arm 1;1\nDPS per weapon 9.1/6.0/2.2 (near/mid/far)\nVehicle damage: 160");
    assert_eq!(read.words, ["Fights other infantry."]);
    assert_eq!(pairs(&read.stats), [
        ("Health", "80x6"),
        ("Armor, front / rear", "1 / 1"),
        ("DPS per weapon, near / mid / far", "9.1 / 6.0 / 2.2"),
        ("Vehicle damage", "160"),
    ]);
}

/// What stands in the way is told from what is done, and both from what to click.
#[test]
fn news_and_hints_stand_apart_from_the_description() {
    let read = Lines::read("Lays mines.\nRequires an engineer.\nReady\nClick to select, then click the ground.");
    assert_eq!(read.words, ["Lays mines."]);
    assert_eq!(read.state, [(News::Bad, "Requires an engineer.".to_string()), (News::Good, "Ready".to_string())]);
    assert_eq!(read.hints, ["Click to select, then click the ground."]);
}

/// The lines are built when the words change and are then left alone.
#[test]
fn the_same_words_are_laid_out_once() {
    let mut app = App::new();
    app.add_systems(Update, lay_out_tooltip);
    let lines = app.world_mut().spawn((TooltipWords("Lays mines.".into()), Node::default())).id();
    app.update();
    let laid = |app: &App| app.world().get::<Children>(lines).map(|c| c.to_vec()).unwrap_or_default();
    let first = laid(&app);
    assert!(!first.is_empty());
    app.update();
    assert_eq!(laid(&app), first, "nothing new, nothing rebuilt");
    app.world_mut().get_mut::<TooltipWords>(lines).unwrap().0 = "Lays wire.".into();
    app.update();
    assert_ne!(laid(&app), first);
}

/// What a rank brings has a width to wrap in, so that it does not shrink to nothing beside its rank.
#[test]
fn what_a_rank_brings_has_room() {
    let mut app = App::new();
    app.add_systems(Update, lay_out_tooltip);
    app.world_mut().spawn((TooltipWords("★1 (340xp): +20% accuracy".into()), Node::default()));
    app.update();
    let mut words = app.world_mut().query::<(&Text, &Node)>();
    let (_, node) = words.iter(app.world()).find(|(text, _)| text.0 == "+20% accuracy").expect("the words of the rank");
    assert!(matches!(node.width, Val::Px(w) if w > 150.0), "{:?}", node.width);
}
