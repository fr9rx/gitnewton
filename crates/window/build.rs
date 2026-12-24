//! Puts the icon into the exe file. GPUI uses icon number 1 for its windows, and Windows
//! shows it in the taskbar and in folders.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icon.rc");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    embed_resource::compile("icon.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("the icon can be built in");
}
