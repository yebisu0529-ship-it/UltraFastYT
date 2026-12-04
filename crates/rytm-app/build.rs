use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=rytm.manifest");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some()
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest_dir = PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR should be set"),
        );
        let manifest = manifest_dir.join("rytm.manifest");
        let arg = format!("/MANIFESTINPUT:{}", manifest.display());
        println!("cargo:rustc-link-arg-bin=rytm=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=rytm={arg}");
        println!("cargo:rustc-link-arg-bin=UltraFastYT=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=UltraFastYT={arg}");
        if std::env::var_os("CARGO_FEATURE_RUSTYOUTUBE").is_some() {
            println!("cargo:rustc-link-arg-bin=ryt=/MANIFEST:EMBED");
            println!("cargo:rustc-link-arg-bin=ryt={arg}");
        }
    }
}
