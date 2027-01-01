use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/opena2dp.ico");
    println!("cargo:rerun-if-changed=assets/icon_64.rgba");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let res_path = out_dir.join("opena2dp_app.res");

    // Try rc.exe on PATH first, then scan standard Windows Kits bin folders
    let mut rc_candidates: Vec<PathBuf> = vec![PathBuf::from("rc.exe")];
    if let Ok(pf86) = env::var("ProgramFiles(x86)") {
        let kits = PathBuf::from(pf86).join("Windows Kits").join("10").join("bin");
        if let Ok(entries) = std::fs::read_dir(&kits) {
            let mut vers: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            vers.sort();
            vers.reverse();
            for v in vers {
                let p = v.join("x64").join("rc.exe");
                if p.exists() {
                    rc_candidates.push(p);
                }
            }
        }
    }

    for rc in rc_candidates {
        let status = Command::new(&rc)
            .args([
                "/nologo",
                "/fo",
                res_path.to_str().unwrap_or("opena2dp_app.res"),
                "assets/app.rc",
            ])
            .status();
        if let Ok(s) = status {
            if s.success() && res_path.exists() {
                println!("cargo:rustc-link-arg={}", res_path.display());
                return;
            }
        }
    }
    println!("cargo:warning=rc.exe not found; a2dp-ui.exe will use runtime window icon only");
}
