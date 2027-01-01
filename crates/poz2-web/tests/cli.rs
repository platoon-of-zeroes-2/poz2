//! The real `poz2-web` binary: list, show, update, delete.

use std::process::Command;

use poz2_web::{NewReport, Status, Store};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_poz2-web"))
}

#[test]
fn update_list_show_delete() {
    let root = std::env::temp_dir().join(format!("poz2-web-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let store = Store::open(&root).unwrap();
    let draft = NewReport {
        reporter: "Anonymous".into(),
        category: "AI Behavior".into(),
        severity: "Annoying".into(),
        title: "AI never builds a T-70".into(),
        description: "Watched three games.".into(),
        ..Default::default()
    };
    let id = store.create(draft, vec![]).unwrap().id;
    let dir = root.to_str().unwrap();

    let out = bin()
        .args([
            "update",
            &id,
            "--data-dir",
            dir,
            "--status",
            "fixed",
            "--bug-id",
            "BUG-179",
        ])
        .args(["--fixed-in", "0f25430", "--note", "AI tech tree fixed"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r = store.get(&id).unwrap().unwrap();
    assert_eq!(r.status, Status::Fixed);
    assert_eq!(r.bug_id.as_deref(), Some("BUG-179"));
    assert_eq!(r.fixed_in.as_deref(), Some("0f25430"));
    assert_eq!(r.triage_note.as_deref(), Some("AI tech tree fixed"));
    let names: Vec<String> = std::fs::read_dir(root.join(&id))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["report.json"],
        "the atomic rewrite leaves no temp file"
    );

    // An empty value clears a field.
    let out = bin()
        .args(["update", &id, "--data-dir", dir, "--note", ""])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(store.get(&id).unwrap().unwrap().triage_note, None);

    let out = bin()
        .args(["list", "--data-dir", dir, "--status", "fixed", "--json"])
        .output()
        .unwrap();
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(list[0]["id"], id.as_str());
    let out = bin().args(["list", "--data-dir", dir]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("AI never builds a T-70"));
    let out = bin()
        .args(["show", &id, "--data-dir", dir])
        .output()
        .unwrap();
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shown["bug_id"], "BUG-179");

    let bad = bin()
        .args(["update", &id, "--data-dir", dir, "--status", "bogus"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let missing = bin()
        .args(["show", "RPT-9999", "--data-dir", dir])
        .output()
        .unwrap();
    assert!(!missing.status.success());

    let out = bin()
        .args(["delete", &id, "--data-dir", dir])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(store.get(&id).unwrap().is_none());
    std::fs::remove_dir_all(root).unwrap();
}

/// What `serve` says up to where it takes its port, which somebody else has.
fn serve(args: &[&str], stats: Option<&str>) -> String {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let root = std::env::temp_dir().join(format!("poz2-web-serve-{}", taken.local_addr().unwrap().port()));
    let mut cmd = bin();
    cmd.args(["serve", "--bind", &taken.local_addr().unwrap().to_string(), "--data-dir", root.to_str().unwrap()]);
    cmd.args(args).env_remove("POZ2_WEB_STATS_JSON").envs(stats.map(|file| ("POZ2_WEB_STATS_JSON", file)));
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(root);
    assert!(!out.status.success());
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(said.contains("os error"), "it got as far as its port: {said}");
    said
}

/// An empty value turns an optional part off, and a stats file that is not there takes nothing
/// else down.
#[test]
fn serve_takes_empty_paths_and_goes_on_without_stats() {
    for (args, stats) in [(&["--ladder-dir", ""][..], None), (&["--stats-json", ""], None), (&[], Some(""))] {
        assert!(!serve(args, stats).contains("encyclopedia"), "{args:?}");
    }
    let nowhere = "/nonexistent/stats.json";
    for (args, stats) in [(&["--stats-json", nowhere][..], None), (&[], Some(nowhere))] {
        let said = serve(args, stats);
        assert!(said.contains("the encyclopedia shows estimates: /nonexistent/stats.json"), "{said}");
    }
    let file = std::env::temp_dir().join(format!("poz2-web-serve-stats-{}.json", std::process::id()));
    std::fs::write(&file, poz2_sim::stats_export::to_json(&poz2_sim::ArmyStatsDb::defaults()).unwrap()).unwrap();
    let said = serve(&["--stats-json", file.to_str().unwrap()], None);
    std::fs::remove_file(&file).unwrap();
    assert!(said.contains("encyclopedia stats from") && said.contains("export them again"), "{said}");
}
