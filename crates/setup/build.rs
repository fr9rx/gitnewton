//! Puts the icon, the manifest and the programs to install into the exe files.
//! `scripts/build-installer.ps1` names the programs. In an ordinary build they are empty,
//! and the installer then refuses to run.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=setup.rc");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    let empty = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR")).join("empty");
    fs::write(&empty, []).expect("the build folder can be written");
    for name in ["GITNEWTON_APP", "GITNEWTON_UNINSTALL"] {
        println!("cargo:rerun-if-env-changed={name}");
        let file = env::var_os(name).map_or_else(|| empty.clone(), PathBuf::from);
        println!("cargo:rerun-if-changed={}", file.display());
        println!("cargo:rustc-env={name}_FILE={}", file.display());
    }
    embed_resource::compile("setup.rc", embed_resource::NONE)
        .manifest_required()
        .expect("the icon and manifest can be built in");
}
