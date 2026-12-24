//! Where Platoon of Zeroes 2 keeps its own per-user files (Milestone 54; renamed in
//! Milestone 76).
//!
//! One folder holds `profiles.json`, `options.json`, `keybinds.json`, `replays/`,
//! `elo.json`, `crash.log`, `poz2.log`, `last_rejoin.json`, `update.json` and native
//! `mods/`:
//!
//! | OS | Folder |
//! | --- | --- |
//! | Windows | `%APPDATA%\poz2` (else `%USERPROFILE%\AppData\Roaming\poz2`) |
//! | Linux and other Unix | `$XDG_DATA_HOME/poz2` (absolute values only), else `~/.local/share/poz2` |
//!
//! `$POZ2_DATA_DIR` overrides both (portable installs and tests); the pre-rebrand
//! `$OPENCOH2_DATA_DIR` is still honoured when the new one is unset.
//!
//! **Backward compatibility (BUG-430).** Builds before v0.76.0 used the same places
//! named `opencoh2`. On start, [`migrate_legacy_data`] copies a legacy folder into a
//! missing `poz2` folder once (the legacy folder stays as it was, so an old build still
//! finds its files), and [`poz2_data_file_for_read`] falls back to a legacy file that the
//! new folder lacks. Writes always go to the `poz2` folder.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The data folder's name.
pub const DATA_DIR_NAME: &str = "poz2";

/// The data folder's name before Milestone 76.
pub const LEGACY_DATA_DIR_NAME: &str = "opencoh2";

/// Environment override for the whole data folder.
pub const DATA_DIR_ENV: &str = "POZ2_DATA_DIR";

/// The pre-rebrand spelling of [`DATA_DIR_ENV`], honoured when that is unset.
pub const LEGACY_DATA_DIR_ENV: &str = "OPENCOH2_DATA_DIR";

/// Which convention [`resolve_data_dir`] follows. Explicit so tests can check the
/// Windows rules on Linux and the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Unix,
}

impl HostOs {
    /// The OS this binary was built for.
    pub const fn current() -> Self {
        if cfg!(windows) { HostOs::Windows } else { HostOs::Unix }
    }
}

/// The environment values the data folder depends on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataDirEnv {
    pub explicit: Option<OsString>,
    /// `$OPENCOH2_DATA_DIR`.
    pub legacy_explicit: Option<OsString>,
    pub xdg_data_home: Option<OsString>,
    pub home: Option<OsString>,
    pub appdata: Option<OsString>,
    pub userprofile: Option<OsString>,
}

impl DataDirEnv {
    /// Read the live process environment.
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name);
        Self {
            explicit: var(DATA_DIR_ENV),
            legacy_explicit: var(LEGACY_DATA_DIR_ENV),
            xdg_data_home: var("XDG_DATA_HOME"),
            home: var("HOME"),
            appdata: var("APPDATA"),
            userprofile: var("USERPROFILE"),
        }
    }

    fn has_explicit(&self) -> bool {
        non_empty(&self.explicit).is_some() || non_empty(&self.legacy_explicit).is_some()
    }
}

fn non_empty(value: &Option<OsString>) -> Option<PathBuf> {
    value.as_ref().filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The per-user folder called `name` under the platform's data root.
fn resolve_named(os: HostOs, vars: &DataDirEnv, name: &str) -> Option<PathBuf> {
    match os {
        HostOs::Windows => non_empty(&vars.appdata)
            .or_else(|| {
                non_empty(&vars.userprofile).map(|p| p.join("AppData").join("Roaming"))
            })
            .or_else(|| non_empty(&vars.home))
            .map(|base| base.join(name)),
        HostOs::Unix => {
            // The XDG spec ignores relative values.
            if let Some(xdg) = non_empty(&vars.xdg_data_home).filter(|p| p.is_absolute()) {
                return Some(xdg.join(name));
            }
            non_empty(&vars.home)
                .or_else(|| non_empty(&vars.userprofile))
                .map(|home| home.join(".local").join("share").join(name))
        }
    }
}

/// The POZ2 data folder for `os` and `vars`. `None` when no home folder is known.
pub fn resolve_data_dir(os: HostOs, vars: &DataDirEnv) -> Option<PathBuf> {
    if let Some(dir) = non_empty(&vars.explicit).or_else(|| non_empty(&vars.legacy_explicit)) {
        return Some(dir);
    }
    resolve_named(os, vars, DATA_DIR_NAME)
}

/// The pre-rebrand `opencoh2` data folder for `os` and `vars`. `None` with an explicit
/// override (a portable install has no legacy folder to fall back to).
pub fn resolve_legacy_data_dir(os: HostOs, vars: &DataDirEnv) -> Option<PathBuf> {
    if vars.has_explicit() {
        return None;
    }
    resolve_named(os, vars, LEGACY_DATA_DIR_NAME)
}

/// The POZ2 data folder of the running process (see the module docs).
pub fn poz2_data_dir() -> Option<PathBuf> {
    resolve_data_dir(HostOs::current(), &DataDirEnv::from_process())
}

/// The pre-rebrand `opencoh2` data folder of the running process.
pub fn legacy_data_dir() -> Option<PathBuf> {
    resolve_legacy_data_dir(HostOs::current(), &DataDirEnv::from_process())
}

/// `name` inside [`poz2_data_dir`]: where it is written.
pub fn poz2_data_file(name: impl AsRef<Path>) -> Option<PathBuf> {
    poz2_data_dir().map(|dir| dir.join(name))
}

/// Where to read `name` from: the `poz2` folder's copy when it exists, else the legacy
/// folder's copy when that exists, else the `poz2` path (which then does not exist).
pub fn data_file_for_read(
    primary: Option<&Path>,
    legacy: Option<&Path>,
    name: impl AsRef<Path>,
) -> Option<PathBuf> {
    let name = name.as_ref();
    let primary = primary.map(|dir| dir.join(name));
    if primary.as_ref().is_some_and(|p| p.exists()) {
        return primary;
    }
    if let Some(old) = legacy.map(|dir| dir.join(name))
        && old.exists()
    {
        return Some(old);
    }
    primary
}

/// [`data_file_for_read`] for the running process.
pub fn poz2_data_file_for_read(name: impl AsRef<Path>) -> Option<PathBuf> {
    data_file_for_read(poz2_data_dir().as_deref(), legacy_data_dir().as_deref(), name)
}

/// What [`migrate_legacy_dir`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Migration {
    /// No legacy folder, or the new folder already has files: nothing to do.
    NotNeeded,
    /// Copied this many files from the legacy folder.
    Copied { files: usize },
}

/// Copy the legacy folder `legacy` into `new` when `new` is missing or empty. Regular
/// files and folders only (links are skipped); `legacy` is left untouched.
pub fn migrate_legacy_dir(new: &Path, legacy: &Path) -> io::Result<Migration> {
    if !legacy.is_dir() || new == legacy {
        return Ok(Migration::NotNeeded);
    }
    if new.is_dir() && std::fs::read_dir(new)?.next().is_some() {
        return Ok(Migration::NotNeeded);
    }
    let mut files = 0;
    copy_tree(legacy, new, &mut files)?;
    Ok(Migration::Copied { files })
}

fn copy_tree(from: &Path, to: &Path, files: &mut usize) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest, files)?;
        } else if kind.is_file() && !dest.exists() {
            std::fs::copy(entry.path(), &dest)?;
            *files += 1;
        }
    }
    Ok(())
}

/// Copy a pre-rebrand `opencoh2` data folder into a missing `poz2` one, once, for the
/// running process. Returns a line for the log when something was copied (or failed).
pub fn migrate_legacy_data() -> Option<String> {
    let new = poz2_data_dir()?;
    let legacy = legacy_data_dir()?;
    match migrate_legacy_dir(&new, &legacy) {
        Ok(Migration::NotNeeded) => None,
        Ok(Migration::Copied { files }) => Some(format!(
            "copied {files} file(s) of the previous data folder {} to {} (the old folder is kept)",
            legacy.display(),
            new.display()
        )),
        Err(e) => Some(format!(
            "could not copy the previous data folder {} to {} ({e}); reading the old files where needed",
            legacy.display(),
            new.display()
        )),
    }
}

/// The user's home folder (`HOME`, else `USERPROFILE`).
pub fn home_dir() -> Option<PathBuf> {
    non_empty(&std::env::var_os("HOME")).or_else(|| non_empty(&std::env::var_os("USERPROFILE")))
}

/// The folder holding the running executable (for `server.json` and `coh2_path.txt`
/// shipped beside it).
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn linux_prefers_xdg_then_home_local_share() {
        let mut env = DataDirEnv { home: os("/users/friend"), ..Default::default() };
        assert_eq!(
            resolve_data_dir(HostOs::Unix, &env),
            Some(PathBuf::from("/users/friend/.local/share/poz2"))
        );
        env.xdg_data_home = os("/data/xdg");
        assert_eq!(resolve_data_dir(HostOs::Unix, &env), Some(PathBuf::from("/data/xdg/poz2")));
        // A relative XDG value is ignored, as the spec says; an empty one too.
        env.xdg_data_home = os("relative/xdg");
        assert_eq!(
            resolve_data_dir(HostOs::Unix, &env),
            Some(PathBuf::from("/users/friend/.local/share/poz2"))
        );
        env.xdg_data_home = os("");
        assert_eq!(
            resolve_data_dir(HostOs::Unix, &env),
            Some(PathBuf::from("/users/friend/.local/share/poz2"))
        );
        // APPDATA means nothing on Linux.
        env.appdata = os("/should/not/be/used");
        assert_eq!(
            resolve_data_dir(HostOs::Unix, &env),
            Some(PathBuf::from("/users/friend/.local/share/poz2"))
        );
    }

    #[test]
    fn windows_uses_appdata_then_userprofile_roaming() {
        let appdata = r"C:\Users\Friend\AppData\Roaming";
        let mut env = DataDirEnv {
            appdata: os(appdata),
            userprofile: os(r"C:\Users\Friend"),
            // A Git-Bash style HOME and an XDG value must not win on Windows.
            home: os("/c/Users/Friend"),
            xdg_data_home: os("/xdg"),
            ..Default::default()
        };
        assert_eq!(
            resolve_data_dir(HostOs::Windows, &env),
            Some(PathBuf::from(appdata).join("poz2"))
        );
        env.appdata = None;
        assert_eq!(
            resolve_data_dir(HostOs::Windows, &env),
            Some(PathBuf::from(r"C:\Users\Friend").join("AppData").join("Roaming").join("poz2"))
        );
        env.userprofile = os("");
        assert_eq!(
            resolve_data_dir(HostOs::Windows, &env),
            Some(PathBuf::from("/c/Users/Friend").join("poz2"))
        );
    }

    #[test]
    fn explicit_override_wins_and_nothing_known_is_none() {
        let env = DataDirEnv {
            explicit: os("/portable/data"),
            home: os("/users/friend"),
            appdata: os(r"C:\AppData"),
            ..Default::default()
        };
        for host in [HostOs::Unix, HostOs::Windows] {
            assert_eq!(resolve_data_dir(host, &env), Some(PathBuf::from("/portable/data")));
            assert_eq!(resolve_data_dir(host, &DataDirEnv::default()), None);
        }
    }

    #[test]
    fn current_os_matches_the_build_target() {
        assert_eq!(HostOs::current() == HostOs::Windows, cfg!(windows));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-paths-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn m76_legacy_folder_sits_beside_the_new_one() {
        let vars = DataDirEnv { home: os("/users/friend"), ..Default::default() };
        assert_eq!(
            resolve_legacy_data_dir(HostOs::Unix, &vars),
            Some(PathBuf::from("/users/friend/.local/share/opencoh2"))
        );
        let win = DataDirEnv { appdata: os(r"C:\AppData"), ..Default::default() };
        assert_eq!(resolve_data_dir(HostOs::Windows, &win), Some(PathBuf::from(r"C:\AppData").join("poz2")));
        assert_eq!(
            resolve_legacy_data_dir(HostOs::Windows, &win),
            Some(PathBuf::from(r"C:\AppData").join("opencoh2"))
        );
        // A portable install (explicit folder) has no legacy fallback.
        let portable = DataDirEnv { explicit: os("/portable"), ..vars.clone() };
        assert_eq!(resolve_legacy_data_dir(HostOs::Unix, &portable), None);
        // The old override still works when the new one is unset; the new one wins.
        let old_override = DataDirEnv { legacy_explicit: os("/old/portable"), ..vars.clone() };
        assert_eq!(resolve_data_dir(HostOs::Unix, &old_override), Some(PathBuf::from("/old/portable")));
        let both = DataDirEnv { explicit: os("/new"), legacy_explicit: os("/old"), ..vars };
        assert_eq!(resolve_data_dir(HostOs::Unix, &both), Some(PathBuf::from("/new")));
    }

    #[test]
    fn m76_reads_fall_back_to_legacy_files() {
        let root = temp_dir("read");
        let (new, old) = (root.join("poz2"), root.join("opencoh2"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(old.join("mods")).unwrap();
        for name in ["server.json", "update.json", "options.json"] {
            std::fs::write(old.join(name), name).unwrap();
        }
        // Only the legacy folder has it: read the legacy copy.
        for name in ["server.json", "update.json", "options.json", "mods"] {
            assert_eq!(data_file_for_read(Some(&new), Some(&old), name), Some(old.join(name)), "{name}");
        }
        // Once the new folder has its own copy, it wins.
        std::fs::write(new.join("options.json"), "new").unwrap();
        assert_eq!(data_file_for_read(Some(&new), Some(&old), "options.json"), Some(new.join("options.json")));
        // Neither has it: the new path, for writing.
        assert_eq!(data_file_for_read(Some(&new), Some(&old), "keybinds.json"), Some(new.join("keybinds.json")));
        assert_eq!(data_file_for_read(None, Some(&old), "x.json"), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn m76_migration_copies_once_and_keeps_the_old_folder() {
        let root = temp_dir("migrate");
        let (new, old) = (root.join("poz2"), root.join("opencoh2"));
        assert_eq!(migrate_legacy_dir(&new, &old).unwrap(), Migration::NotNeeded);
        std::fs::create_dir_all(old.join("mods").join("tweak")).unwrap();
        std::fs::create_dir_all(old.join("replays")).unwrap();
        std::fs::write(old.join("options.json"), "{\"volume\":3}").unwrap();
        std::fs::write(old.join("update.json"), "{}").unwrap();
        std::fs::write(old.join("mods").join("tweak").join("mod.json"), "{}").unwrap();
        std::fs::write(old.join("replays").join("a.oc2rec"), "r").unwrap();
        assert_eq!(migrate_legacy_dir(&new, &old).unwrap(), Migration::Copied { files: 4 });
        assert_eq!(std::fs::read_to_string(new.join("options.json")).unwrap(), "{\"volume\":3}");
        assert!(new.join("mods").join("tweak").join("mod.json").is_file());
        assert!(old.join("options.json").is_file(), "the legacy folder is kept");
        // Never twice, and never over the new folder's own files.
        std::fs::write(new.join("options.json"), "changed").unwrap();
        assert_eq!(migrate_legacy_dir(&new, &old).unwrap(), Migration::NotNeeded);
        assert_eq!(std::fs::read_to_string(new.join("options.json")).unwrap(), "changed");
        let _ = std::fs::remove_dir_all(root);
    }
}
