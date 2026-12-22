//! `examples/assets` (roadmap 9.8) builds and runs in Debug and Release:
//! workers with an arena each load meshes for the main thread, frames that
//! come too early leave inside their render pass, and the workers stop.

mod support;

use std::path::Path;
use std::process::Command;

const EXPECTED: &str = "\
frame 1 left early: tree.mesh is not here yet
the first whole frame drew 2120 points
every pass ended
broken.mesh: line 441 is not three numbers
missing.mesh: no such file
";

#[test]
fn assets_load_while_frames_go_on() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let dir = std::env::temp_dir().join(format!("lilac-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    for mode in ["debug", "release"] {
        let exe = dir.join(format!("{mode}{}", std::env::consts::EXE_SUFFIX));
        let built = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q"])
            .arg(format!("--mode={mode}"))
            .arg(format!("--build-dir={}", dir.join("build").display()))
            .arg("-o")
            .arg(&exe)
            .arg(&example)
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        let errors = String::from_utf8_lossy(&built.stderr);
        assert!(built.status.success(), "{mode}: {errors}");
        let ran = Command::new(&exe).output().expect("runs the example");
        let printed = String::from_utf8_lossy(&ran.stdout);
        let errors = String::from_utf8_lossy(&ran.stderr);
        assert!(
            ran.status.success() && printed == EXPECTED,
            "{mode}: {:?}\n{printed}{errors}",
            ran.status
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
