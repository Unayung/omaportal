//! Gives a program its icon, its name and its version. The build scripts of all of them
//! have this.
use std::{env, path::PathBuf, process::Command};

pub fn add() {
    let folder = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../windows");
    println!("cargo:rerun-if-changed={}", folder.display());
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("resources.o");
    let system = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    // GPUI brings one of its own, which says the same.
    let manifest = env::var("CARGO_PKG_NAME").unwrap() != "omaportal-launcher";
    let done = Command::new(format!("{system}-w64-mingw32-windres"))
        .arg("-I")
        .arg(&folder)
        .arg(format!("-DVERSION={version}"))
        .arg(format!("-DNUMBERS={},0", version.replace('.', ",")))
        .args(manifest.then_some("-DMANIFEST"))
        .arg(folder.join("omaportal.rc"))
        .arg(&object)
        .status();
    assert!(
        done.is_ok_and(|done| done.success()),
        "windres of llvm-mingw is needed"
    );
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
