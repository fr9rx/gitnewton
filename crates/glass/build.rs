//! Compiles the shaders with `fxc.exe` from the Windows SDK, so nothing is compiled at startup.

use std::{env, path::PathBuf, process::Command};

const SHADERS: [&str; 10] = [
    "blur_vertex",
    "blur_fragment",
    "panel_vertex",
    "panel_fragment",
    "tube_vertex",
    "tube_fragment",
    "tree_vertex",
    "tree_fragment",
    "disc_vertex",
    "disc_fragment",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/glass.hlsl");
    println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let compiler = find_compiler();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let running: Vec<_> = SHADERS
        .iter()
        .map(|entry| {
            let profile = if entry.ends_with("vertex") {
                "vs_4_1"
            } else {
                "ps_4_1"
            };
            let child = Command::new(&compiler)
                .args(["/nologo", "/O3", "/T", profile, "/E", entry, "/Fo"])
                .arg(out_dir.join(format!("{entry}.cso")))
                .arg("src/glass.hlsl")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap_or_else(|error| panic!("could not run {}: {error}", compiler.display()));
            (entry, child)
        })
        .collect();
    for (entry, child) in running {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "compiling {entry} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn find_compiler() -> PathBuf {
    if let Some(path) = env::var_os("GPUI_FXC_PATH") {
        return path.into();
    }
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let sdk = find_msvc_tools::find_windows_sdk(&arch).expect("the Windows SDK is not installed");
    sdk.path()
        .map(|directory| directory.join("fxc.exe"))
        .find(|path| path.is_file())
        .expect("the Windows SDK has no fxc.exe; set GPUI_FXC_PATH to one")
}
