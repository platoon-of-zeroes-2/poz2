//! On-disk report store: `<root>/RPT-0001/report.json` and `<root>/RPT-0001/attachments/`.
//!
//! IDs are sequential. The next number is the larger of an in-memory counter and one past
//! the highest folder on disk, taken under a mutex, and the folder is claimed with
//! `create_dir` (which fails if it exists), so two writers never share an ID. Attachments
//! are written first and `report.json` last, by temp file and rename, so a reader sees
//! either no report or a complete one.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::time::now_rfc3339;
use crate::validate::{FileKind, is_safe_stored_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    New,
    Triaged,
    InProgress,
    Fixed,
    Wontfix,
}

impl Status {
    pub const ALL: [Status; 5] = [
        Status::New,
        Status::Triaged,
        Status::InProgress,
        Status::Fixed,
        Status::Wontfix,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Status::New => "new",
            Status::Triaged => "triaged",
            Status::InProgress => "in_progress",
            Status::Fixed => "fixed",
            Status::Wontfix => "wontfix",
        }
    }
}

impl FromStr for Status {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Status::ALL
            .into_iter()
            .find(|st| st.as_str() == s)
            .ok_or_else(|| {
                format!("unknown status {s:?} (new, triaged, in_progress, fixed, wontfix)")
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub is_image: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    pub created_at: String,
    pub reporter: String,
    pub category: String,
    pub severity: String,
    pub map: String,
    pub army: String,
    pub build: String,
    pub title: String,
    pub description: String,
    pub expected: String,
    pub status: Status,
    pub bug_id: Option<String>,
    pub fixed_in: Option<String>,
    pub triage_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// The validated text of a new report.
#[derive(Clone, Debug, Default)]
pub struct NewReport {
    pub reporter: String,
    pub category: String,
    pub severity: String,
    pub map: String,
    pub army: String,
    pub build: String,
    pub title: String,
    pub description: String,
    pub expected: String,
}

/// A validated upload, ready to store.
#[derive(Clone, Debug)]
pub struct NewFile {
    pub stored_name: String,
    pub kind: FileKind,
    pub bytes: Vec<u8>,
}

/// `RPT-` followed by 4 to 6 digits.
pub fn valid_id(id: &str) -> bool {
    id_number(id).is_some()
}

fn id_number(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("RPT-")?;
    if !(4..=6).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Write `bytes` to `path` by temp file, fsync and rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent"))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub struct Store {
    root: PathBuf,
    next: Mutex<u32>,
}

impl Store {
    /// Open (and create) the data folder.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Store> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let store = Store {
            root,
            next: Mutex::new(1),
        };
        let max = store.max_on_disk();
        *store.next.lock().unwrap_or_else(|e| e.into_inner()) = max + 1;
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn max_on_disk(&self) -> u32 {
        fs::read_dir(&self.root)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| id_number(e.file_name().to_str()?))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    }

    fn dir_of(&self, id: &str) -> Option<PathBuf> {
        valid_id(id).then(|| self.root.join(id))
    }

    /// Store a new report and its files; returns the saved report.
    pub fn create(&self, draft: NewReport, files: Vec<NewFile>) -> io::Result<Report> {
        let (id, dir) = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let mut n = (*next).max(self.max_on_disk() + 1);
            loop {
                let id = format!("RPT-{n:04}");
                let dir = self.root.join(&id);
                match fs::create_dir(&dir) {
                    Ok(()) => {
                        *next = n + 1;
                        break (id, dir);
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                    Err(e) => return Err(e),
                }
            }
        };
        let result = (|| {
            let mut attachments = Vec::with_capacity(files.len());
            if !files.is_empty() {
                let adir = dir.join("attachments");
                fs::create_dir(&adir)?;
                for f in &files {
                    if !is_safe_stored_name(&f.stored_name) {
                        return Err(io::Error::other("unsafe attachment name"));
                    }
                    write_atomic(&adir.join(&f.stored_name), &f.bytes)?;
                    attachments.push(Attachment {
                        filename: f.stored_name.clone(),
                        content_type: f.kind.content_type().to_string(),
                        size_bytes: f.bytes.len() as u64,
                        is_image: f.kind.is_image(),
                    });
                }
            }
            let report = Report {
                id: id.clone(),
                created_at: now_rfc3339(),
                reporter: draft.reporter,
                category: draft.category,
                severity: draft.severity,
                map: draft.map,
                army: draft.army,
                build: draft.build,
                title: draft.title,
                description: draft.description,
                expected: draft.expected,
                status: Status::New,
                bug_id: None,
                fixed_in: None,
                triage_note: None,
                updated_at: None,
                attachments,
            };
            self.write_report(&report)?;
            Ok(report)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }

    fn write_report(&self, report: &Report) -> io::Result<()> {
        let dir = self
            .dir_of(&report.id)
            .ok_or_else(|| io::Error::other("bad id"))?;
        let json = serde_json::to_vec_pretty(report).map_err(io::Error::other)?;
        write_atomic(&dir.join("report.json"), &json)
    }

    /// One report, or `None` if the ID is malformed or unknown.
    pub fn get(&self, id: &str) -> io::Result<Option<Report>> {
        let Some(dir) = self.dir_of(id) else {
            return Ok(None);
        };
        match fs::read(dir.join("report.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Every complete report, newest first, optionally of one status.
    pub fn list(&self, status: Option<Status>) -> io::Result<Vec<Report>> {
        let mut ids: Vec<(u32, String)> = fs::read_dir(&self.root)?
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_string();
                Some((id_number(&name)?, name))
            })
            .collect();
        ids.sort_unstable_by_key(|(n, _)| std::cmp::Reverse(*n));
        let mut out = Vec::with_capacity(ids.len());
        for (_, id) in ids {
            match self.get(&id) {
                Ok(Some(r)) if status.is_none_or(|s| r.status == s) => out.push(r),
                Ok(_) => {}
                Err(e) => eprintln!("poz2-web: skipping {id}: {e}"),
            }
        }
        Ok(out)
    }

    /// Change a report in place (atomic rewrite of `report.json`).
    pub fn update(&self, id: &str, change: impl FnOnce(&mut Report)) -> io::Result<Option<Report>> {
        let Some(mut report) = self.get(id)? else {
            return Ok(None);
        };
        change(&mut report);
        report.updated_at = Some(now_rfc3339());
        self.write_report(&report)?;
        Ok(Some(report))
    }

    /// Remove a report and its files. `false` if it did not exist.
    pub fn delete(&self, id: &str) -> io::Result<bool> {
        let Some(dir) = self.dir_of(id) else {
            return Ok(false);
        };
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The path of an attachment the report lists by exactly this name.
    pub fn attachment(
        &self,
        id: &str,
        filename: &str,
    ) -> io::Result<Option<(PathBuf, Attachment)>> {
        if !is_safe_stored_name(filename) {
            return Ok(None);
        }
        let Some(report) = self.get(id)? else {
            return Ok(None);
        };
        let Some(att) = report
            .attachments
            .into_iter()
            .find(|a| a.filename == filename)
        else {
            return Ok(None);
        };
        Ok(Some((
            self.root.join(id).join("attachments").join(filename),
            att,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "poz2-web-{tag}-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        p
    }

    fn draft(title: &str) -> NewReport {
        NewReport {
            reporter: "Tester".into(),
            category: "Other".into(),
            severity: "Major".into(),
            title: title.into(),
            description: "desc".into(),
            ..Default::default()
        }
    }

    #[test]
    fn ids_are_sequential_and_survive_reopen() {
        let root = temp_root("seq");
        let s = Store::open(&root).unwrap();
        assert_eq!(s.create(draft("a"), vec![]).unwrap().id, "RPT-0001");
        assert_eq!(s.create(draft("b"), vec![]).unwrap().id, "RPT-0002");
        drop(s);
        let s = Store::open(&root).unwrap();
        assert_eq!(s.create(draft("c"), vec![]).unwrap().id, "RPT-0003");
        let list = s.list(None).unwrap();
        assert_eq!(
            list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["RPT-0003", "RPT-0002", "RPT-0001"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn update_and_delete() {
        let root = temp_root("upd");
        let s = Store::open(&root).unwrap();
        let r = s.create(draft("a"), vec![]).unwrap();
        let u = s
            .update(&r.id, |r| {
                r.status = Status::Fixed;
                r.bug_id = Some("BUG-179".into());
                r.fixed_in = Some("abc1234".into());
                r.triage_note = Some("fixed in m61".into());
            })
            .unwrap()
            .unwrap();
        assert_eq!(u.status, Status::Fixed);
        let back = s.get(&r.id).unwrap().unwrap();
        assert_eq!(back.bug_id.as_deref(), Some("BUG-179"));
        assert_eq!(back.fixed_in.as_deref(), Some("abc1234"));
        assert_eq!(back.triage_note.as_deref(), Some("fixed in m61"));
        assert!(back.updated_at.is_some());
        // No temp files left behind by the atomic rewrite.
        let leftovers: Vec<_> = fs::read_dir(root.join(&r.id))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        assert_eq!(s.list(Some(Status::Fixed)).unwrap().len(), 1);
        assert_eq!(s.list(Some(Status::New)).unwrap().len(), 0);
        assert!(s.delete(&r.id).unwrap());
        assert!(!s.delete(&r.id).unwrap());
        assert!(s.get(&r.id).unwrap().is_none());
        assert!(s.get("../etc").unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
