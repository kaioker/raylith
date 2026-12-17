fn main() {
    // scripts/build.mjs sets it (vYY.WW.NN); other builds show "dev"
    println!("cargo:rerun-if-env-changed=RAYLITH_VERSION");
    tauri_build::build()
}
