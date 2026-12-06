use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=rytm.manifest");
    println!("cargo:rerun-if-changed=ultrafastyt.rc");
    println!("cargo:rerun-if-changed=ultrafastyt.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=RELEASE_TAG");
    let build_version = std::env::var("RELEASE_TAG")
        .ok()
        .map(|tag| tag.trim().trim_start_matches(['v', 'V']).to_owned())
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    println!("cargo:rustc-env=RYTM_BUILD_VERSION={build_version}");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some()
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest_dir = PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR should be set"),
        );
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR should be set"));

        let rc_path = find_rc_exe().expect(
            "Windows SDK resource compiler rc.exe was not found on PATH, RC env, or Windows Kits 10",
        );
        let rc_src = manifest_dir.join("ultrafastyt.rc");
        let res_out = out_dir.join("ultrafastyt.res");

        let status = Command::new(&rc_path)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_out)
            .arg(&rc_src)
            .current_dir(&manifest_dir)
            .status()
            .unwrap_or_else(|e| panic!("failed to run {}: {e}", rc_path.display()));
        assert!(
            status.success(),
            "rc.exe failed compiling {} (exit={status})",
            rc_src.display()
        );

        let manifest = manifest_dir.join("rytm.manifest");
        println!("cargo:rustc-link-arg-bin=UltraFastYT={}", res_out.display());
        println!("cargo:rustc-link-arg-bin=UltraFastYT=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=UltraFastYT=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(rc_env) = std::env::var_os("RC").filter(|s| !s.is_empty()) {
        let p = PathBuf::from(rc_env);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let arch_dir = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = std::env::var_os(env_key).filter(|s| !s.is_empty()) else {
            continue;
        };
        let kits_bin = Path::new(&root).join("Windows Kits").join("10").join("bin");
        let Ok(entries) = std::fs::read_dir(&kits_bin) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort_by(|a, b| b.cmp(a));
        for ver_dir in versions {
            let direct = ver_dir.join(arch_dir).join("rc.exe");
            if direct.is_file() {
                return Some(direct);
            }
        }
        let fallback = kits_bin.join(arch_dir).join("rc.exe");
        if fallback.is_file() {
            return Some(fallback);
        }
    }

    None
}
