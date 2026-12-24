//! Milestone 86: the retail `.rec` parser on whole, cut and garbled files.

use poz2_replay::{ReplayCommandKind, ReplayError, ReplayFile};

fn le(v: usize) -> [u8; 4] {
    (v as u32).to_le_bytes()
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn chunk(kind: &[u8; 8], body: &[u8]) -> Vec<u8> {
    let mut out = kind.to_vec();
    out.extend(le(1));
    out.extend(le(body.len()));
    out.extend(le(0));
    out.extend([0; 8]);
    out.extend(body);
    out
}

fn packet(kind: usize, body: &[u8]) -> Vec<u8> {
    [&le(kind)[..], &le(body.len()), body].concat()
}

fn tick(tick: usize, bundles: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut body = vec![0];
    body.extend(le(tick));
    body.extend(le(0));
    body.extend(le(bundles.len()));
    for (player, bundle) in bundles {
        body.extend(le(*player));
        body.extend(le(0));
        body.extend(le(bundle.len()));
        body.extend(bundle);
    }
    packet(0, &body)
}

fn order(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 16];
    out[3] = opcode;
    out.extend(payload);
    out
}

fn player(name: &str, team: usize, faction: &str) -> Vec<u8> {
    let mut out = vec![0xee; 8];
    out.extend(le(name.encode_utf16().count()));
    out.extend(utf16(name));
    out.extend(le(team));
    out.extend(le(faction.len()));
    out.extend(faction.as_bytes());
    out
}

/// A minimal `.rec`, and where its command stream starts.
fn sample() -> (Vec<u8>, usize) {
    let mut out = le(24336).to_vec();
    out.extend(b"COH2_REC");
    out.extend(utf16("2026-04-06 21:41\0"));
    for _ in 0..2 {
        out.extend(b"Relic Chunky\r\n\x1a\0");
        out.extend(le(3));
        out.extend([0; 16]);
    }
    let map = b"DATA:scenarios\\mp\\test_map";
    out.extend(chunk(b"DATASDSC", &[&le(map.len())[..], map].concat()));
    let players = [player("Ana", 0, "soviet"), player("Bjørn", 1, "west_german")].concat();
    out.extend(chunk(b"FOLDINFO", &chunk(b"DATADATA", &players)));
    let stream = out.len();

    out.extend(tick(8, &[(1, order(0x03, &le(1234)))]));
    let pos: Vec<u8> = [1.5f32, 0.0, -20.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    out.extend(tick(16, &[(2, order(0x26, &pos)), (2, order(0x68, &[]))]));
    let mut chat = vec![0; 12];
    for text in ["Ana", "gl hf"] {
        chat.extend(le(text.len()));
        chat.extend(utf16(text));
    }
    out.extend(packet(1, &chat));
    out.extend(tick(80, &[(1, order(0x4f, &[&le(77)[..], &pos].concat()))]));
    (out, stream)
}

#[test]
fn a_whole_file_parses() {
    let rec = ReplayFile::parse(&sample().0).unwrap();
    assert_eq!(rec.version, 24336);
    assert_eq!(rec.timestamp, "2026-04-06 21:41");
    assert_eq!(rec.map_vfs_path, "DATA:scenarios\\mp\\test_map");
    let players: Vec<_> = rec
        .players
        .iter()
        .map(|p| (p.name.as_str(), p.team, p.faction.as_str(), p.total_actions))
        .collect();
    assert_eq!(players, [("Ana", 0, "soviet", 2), ("Bjørn", 1, "west_german", 1)]);
    assert_eq!((rec.total_ticks, rec.duration_secs), (80, 10.0));
    let kinds: Vec<_> = rec.commands.iter().map(|c| (c.tick, c.kind, c.pbgid)).collect();
    assert_eq!(
        kinds,
        [
            (8, ReplayCommandKind::BuildSquad, Some(1234)),
            (16, ReplayCommandKind::Move, None),
            (80, ReplayCommandKind::ConstructBuilding, Some(77)),
        ]
    );
    assert_eq!(rec.commands[1].world_pos, Some([1.5, 0.0, -20.0]));
    assert_eq!((rec.chat[0].tick, rec.chat[0].message.as_str()), (16, "gl hf"));
}

#[test]
fn a_cut_file_keeps_its_commands_or_reports_a_broken_header() {
    let (bytes, stream) = sample();
    let whole = ReplayFile::parse(&bytes).unwrap();
    let mut seen = 0;
    for cut in 0..bytes.len() {
        match ReplayFile::parse(&bytes[..cut]) {
            Ok(rec) if cut >= stream => {
                assert_eq!(rec.players.len(), 2);
                assert!(rec.commands.len() >= seen, "cut at {cut}");
                seen = rec.commands.len();
                assert!(rec.total_ticks <= whole.total_ticks);
            }
            Ok(rec) => assert!(rec.commands.is_empty(), "header bytes read as orders at {cut}"),
            Err(e) => {
                assert!(cut < stream, "cut at {cut}: {e}");
                assert!(matches!(e, ReplayError::Invalid(_)));
            }
        }
    }
    assert_eq!(seen, 2);
}

#[test]
fn hostile_lengths_and_garbled_bytes_never_panic() {
    let (bytes, _) = sample();
    for at in 0..bytes.len() {
        for b in [0, 1, 0x7f, 0xff] {
            let mut bad = bytes.clone();
            bad[at] = b;
            let _ = ReplayFile::parse(&bad);
        }
        for word in [u32::MAX, u32::MAX - 27, 0x7fff_ffff, 0x8000_0000] {
            let mut bad = bytes.clone();
            let end = (at + 4).min(bad.len());
            bad[at..end].copy_from_slice(&word.to_le_bytes()[..end - at]);
            let _ = ReplayFile::parse(&bad);
        }
    }
    // The chunky header right on top of the magic, with no timestamp between them.
    let mut squeezed = b"COH2_REC".to_vec();
    squeezed.extend(b"Relic ChunkyRelic Chunky");
    squeezed.extend([0xff; 200]);
    let _ = ReplayFile::parse(&squeezed);
}

#[test]
fn a_damaged_tick_id_does_not_stretch_the_match() {
    let (mut bytes, _) = sample();
    bytes.extend(tick(u32::MAX as usize, &[]));
    assert_eq!(ReplayFile::parse(&bytes).unwrap().total_ticks, 80);
}
