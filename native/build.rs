//! On Windows, puts the icon and the name into raylith.exe. Nothing to do elsewhere.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/windows.rc");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let made = embed_resource::compile("resources/windows.rc", embed_resource::NONE);
        made.manifest_required().expect("raylith.exe's icon");
    }
}
