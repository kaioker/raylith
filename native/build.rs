//! On Windows, puts the icon and the name into raylith.exe. Nothing to do elsewhere.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/windows.rc");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // 26.53.29, as Windows counts: four numbers
        println!("cargo:rerun-if-env-changed=RAYLITH_VERSION");
        let version = std::env::var("RAYLITH_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let made = embed_resource::compile("resources/windows.rc", [format!("RAYLITH_NUMBERS={},0", version.replace('.', ",")), format!("RAYLITH_TEXT=\"{version}\"")]);
        made.manifest_required().expect("raylith.exe's icon");
    }
}
