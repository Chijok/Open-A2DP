use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(have_freeaptx)");
    println!("cargo::rustc-check-cfg=cfg(have_ldac)");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let third_party = manifest_dir.join("../../third_party");
    let is_msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");

    // 1. Auto-detect libfreeaptx (aptX & aptX HD)
    let freeaptx_src = third_party.join("libfreeaptx/freeaptx.c");
    println!("cargo:rerun-if-changed={}", freeaptx_src.display());
    if freeaptx_src.exists() {
        cc::Build::new()
            .file(&freeaptx_src)
            .include(third_party.join("libfreeaptx"))
            .opt_level(3)
            .warnings(false)
            .compile("freeaptx_static");
        println!("cargo:rustc-cfg=have_freeaptx");
    }

    // 2. Auto-detect AOSP libldac (via EHfive/ldacBT submodule)
    let ldac_root = third_party.join("ldacBT/libldac");
    let ldac_main = ldac_root.join("src/ldaclib.c");
    println!("cargo:rerun-if-changed={}", ldac_main.display());
    if ldac_main.exists() {
        let compat_h = out_dir.join("ldac_msvc_compat.h");
        std::fs::write(
            &compat_h,
            "#ifdef _MSC_VER\n#ifndef __attribute__\n#define __attribute__(x)\n#endif\n#endif\n",
        )
        .expect("Failed to write ldac_msvc_compat.h");

        let sources = [
            "src/ldaclib.c",
            "src/ldacBT.c",
            "src/ldacBT_abr.c",
        ];
        let mut build = cc::Build::new();
        for s in sources {
            let p = ldac_root.join(s);
            if p.exists() {
                build.file(p);
            }
        }
        if is_msvc {
            let shim_dir = out_dir.join("msvc_shims");
            std::fs::create_dir_all(&shim_dir).expect("Failed to create msvc_shims");
            std::fs::write(shim_dir.join("unistd.h"), "/* MSVC shim for libldac */\n")
                .expect("Failed to write unistd.h shim");
            build.include(&shim_dir);
            build.flag(format!("/FI{}", compat_h.display()));
        }
    }
}