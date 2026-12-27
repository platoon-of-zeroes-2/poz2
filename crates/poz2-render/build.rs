//! Gives the Windows client its icon and version details (Explorer's Details tab, the
//! task bar, SmartScreen). Any other target does nothing here.
//!
//! The target decides, not the machine that builds: `cargo xwin` on Linux takes `llvm-rc`,
//! a MinGW build takes its own `windres` or else `llvm-windres`, Windows takes the SDK's
//! `rc.exe`. `RC_PATH` and `WINDRES` name another tool. Without a resource compiler the
//! client still builds, with a warning and without the icon.

use std::env;
use std::path::PathBuf;

/// The binary the resources belong to, as the manifest names it.
const CLIENT: &str = "poz2-client";
const ICON: &str = "assets/poz2.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-env-changed=RC_PATH");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(ICON)
        .set("ProductName", "Platoon of Zeroes 2")
        .set("FileDescription", "Platoon of Zeroes 2 Game Client")
        .set("OriginalFilename", "poz2-client.exe")
        .set("InternalName", CLIENT)
        .set("LegalCopyright", "GPL-3.0-or-later")
        .set("ProductVersion", &version)
        .set("FileVersion", &version);
    if let Some(windres) = stand_in_windres() {
        resource.set_windres_path(windres);
    }
    if let Err(why) = resource.compile_for(CLIENT) {
        println!("cargo:warning={CLIENT}.exe gets no icon or version details: {why} (is llvm-rc or windres installed?)");
    }
}

/// `llvm-windres`, for a MinGW build on a machine without the cross toolchain's own.
fn stand_in_windres() -> Option<&'static str> {
    let gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let chosen = env::var_os("WINDRES").is_some() || env::var_os("CROSS_COMPILE").is_some();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let own = on_path(&format!("{arch}-w64-mingw32-windres")) || on_path("windres.exe");
    (gnu && !chosen && !own && on_path("llvm-windres")).then_some("llvm-windres")
}

fn on_path(tool: &str) -> bool {
    env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|dir: PathBuf| dir.join(tool).is_file()))
}
