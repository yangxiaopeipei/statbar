use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/StatBar.ico");
    println!("cargo:rerun-if-changed=assets/StatBarTrayDark.ico");
    println!("cargo:rerun-if-changed=assets/StatBarTrayLight.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest = manifest_dir.join("app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );

    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".to_string());
    let minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".to_string());
    let patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".to_string());

    if let Some(rc) = find_rc_exe() {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let version_h = out_dir.join("version.h");
        let version_header = format!(
            "#define STATBAR_VER_MAJOR {major}\n\
             #define STATBAR_VER_MINOR {minor}\n\
             #define STATBAR_VER_PATCH {patch}\n\
             #define STATBAR_VER_STR \"{pkg_ver}\"\n"
        );
        if let Err(err) = std::fs::write(&version_h, version_header) {
            println!("cargo:warning=failed to write version.h: {err}");
            return;
        }

        let res_path = out_dir.join("app.res");
        let rc_path = manifest_dir.join("app.rc");
        let status = Command::new(rc)
            .arg("/nologo")
            .arg("/dSTATBAR_HAS_VERSION_H")
            .arg("/i")
            .arg(&out_dir)
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        } else {
            println!("cargo:warning=rc.exe failed to compile app.rc; executable resources not embedded.");
        }
    } else {
        println!("cargo:warning=Windows SDK rc.exe not found; executable resources not embedded.");
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(status) = Command::new("rc.exe").arg("/?").output() {
        if !status.stdout.is_empty() || !status.stderr.is_empty() {
            return Some(PathBuf::from("rc.exe"));
        }
    }
    let pf86 = std::env::var("ProgramFiles(x86)").ok()?;
    let bin_root = Path::new(&pf86).join(r"Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(bin_root)
        .ok()?
        .flatten()
        .map(|e| e.path().join(r"x64\rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}
