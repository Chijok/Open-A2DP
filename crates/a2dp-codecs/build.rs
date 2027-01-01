use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_c_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("c") {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !name.contains("test")
                            && !name.contains("armv")
                            && !name.contains("neon")
                        {
                            files.push(path);
                        }
                    }
                }
            }
        }
    }
    files.sort();
    files
}

fn collect_c_and_h_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if ext.eq_ignore_ascii_case("c") || ext.eq_ignore_ascii_case("h") {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !name.contains("test")
                            && !name.contains("armv")
                            && !name.contains("neon")
                        {
                            files.push(path);
                        }
                    }
                }
            }
        }
    }
    files.sort();
    files
}

fn is_c_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_c_keyword(s: &str) -> bool {
    matches!(
        s,
        "auto"
            | "break"
            | "case"
            | "char"
            | "const"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extern"
            | "float"
            | "for"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "register"
            | "restrict"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "struct"
            | "switch"
            | "typedef"
            | "union"
            | "unsigned"
            | "void"
            | "volatile"
            | "while"
            | "main"
    )
}

/// Extracts top-level non-static C function and global variable names defined in `src/*.c` and `src/*.h`.
/// Critical on MSVC because AOSP `AptxParameters.h` defines `XBT_INLINE_` as bare `inline` (not `static inline`)
/// under `_MSC_VER`, emitting externally visible COMDAT symbols for header functions like `QmfAnalysisFilter`,
/// `packCodeword`, `invertQuantisation`, `performPredictionFiltering`, and `xbtEncinsertSync`.
/// Prefixing all internal `encoder_for_aptxhd` symbols prevents MSVC `link.exe` from silently merging
/// 24-bit aptX HD header functions with 16-bit classic aptX symbols from `aosp_aptx_static.lib`.
fn extract_exported_c_symbols(files: &[PathBuf]) -> BTreeSet<String> {
    let mut syms = BTreeSet::new();
    for path in files {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        let mut brace_depth: i32 = 0;
        let mut in_block_comment = false;

        for raw_line in text.lines() {
            let mut line = raw_line.trim();
            if in_block_comment {
                if let Some(end) = line.find("*/") {
                    in_block_comment = false;
                    line = line[end + 2..].trim();
                } else {
                    continue;
                }
            }
            if let Some(start) = line.find("/*") {
                if line[start + 2..].find("*/").is_none() {
                    in_block_comment = true;
                    line = line[..start].trim();
                }
            }
            if let Some(idx) = line.find("//") {
                line = line[..idx].trim();
            }

            let at_top_level = brace_depth == 0;
            for ch in line.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => brace_depth = (brace_depth - 1).max(0),
                    _ => {}
                }
            }

            if !at_top_level
                || line.is_empty()
                || line.starts_with('#')
                || line.starts_with("static ")
                || line.starts_with("typedef ")
                || line.starts_with("extern ")
                || line.starts_with("struct ")
                || line.starts_with("enum ")
                || line.starts_with("union ")
                || line.starts_with('*')
                || line.starts_with('}')
                || line.starts_with('{')
            {
                continue;
            }

            let delim_pos = line
                .find('(')
                .or_else(|| line.find('['))
                .or_else(|| line.find('='));
            if let Some(pos) = delim_pos {
                let prefix = line[..pos].trim_end();
                let bytes = prefix.as_bytes();
                let mut end = bytes.len();
                while end > 0 && !is_c_ident_char(bytes[end - 1]) {
                    end -= 1;
                }
                let mut start = end;
                while start > 0 && is_c_ident_char(bytes[start - 1]) {
                    start -= 1;
                }
                if start < end {
                    let ident = &prefix[start..end];
                    if ident.len() >= 3
                        && !ident.as_bytes()[0].is_ascii_digit()
                        && !is_c_keyword(ident)
                        && !ident.starts_with("SizeofAptx")
                        && !ident.starts_with("aptxbtenc_")
                        && !ident.starts_with("aptxhdbtenc_")
                    {
                        syms.insert(ident.to_string());
                    }
                }
            }
        }
    }
    syms
}

fn force_include_flag(build: &mut cc::Build, header: &Path) {
    let compiler = build.get_compiler();
    if compiler.is_like_msvc() {
        build.flag(format!("/FI{}", header.display()));
    } else {
        build.flag("-include");
        build.flag(header.display().to_string());
    }
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(have_aosp_aptx)");
    println!("cargo::rustc-check-cfg=cfg(have_aosp_aptxhd)");
    println!("cargo::rustc-check-cfg=cfg(have_ldac)");
    println!("cargo::rustc-check-cfg=cfg(have_aosp_sbc)");
    println!("cargo::rustc-check-cfg=cfg(have_lhdcv5)");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let third_party = manifest_dir.join("../../third_party");

    // Generate MSVC C compatibility header (strips GCC __attribute__, enables math defines)
    let msvc_compat = out_dir.join("opena2dp_msvc_compat.h");
    fs::write(
        &msvc_compat,
        r#"#ifndef OPENA2DP_MSVC_COMPAT_H
#define OPENA2DP_MSVC_COMPAT_H
#ifdef _MSC_VER
#ifndef __attribute__
#define __attribute__(x)
#endif
#ifndef _USE_MATH_DEFINES
#define _USE_MATH_DEFINES
#endif
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <stdint.h>
#ifndef __builtin_mul_overflow
/* AOSP sbc_packing.c Mult64 uses __builtin_mul_overflow(int32_t, uint16_t, int64_t*) to compute a full 64-bit product */
#define __builtin_mul_overflow(a, b, res) ((*(res) = (int64_t)(a) * (int64_t)(b)), 0)
#endif
#endif
#endif
"#,
    )
    .expect("failed to write opena2dp_msvc_compat.h");

    // Generate minimal POSIX header shims (unistd.h) for MSVC builds of AOSP libldac / sbc
    let msvc_shims = out_dir.join("msvc_shims");
    fs::create_dir_all(&msvc_shims).expect("failed to create msvc_shims dir");
    fs::write(
        msvc_shims.join("unistd.h"),
        r#"#ifndef OPENA2DP_MSVC_UNISTD_H
#define OPENA2DP_MSVC_UNISTD_H
#include <io.h>
#include <process.h>
#include <stddef.h>
#include <stdint.h>
#ifndef ssize_t
typedef ptrdiff_t ssize_t;
#endif
#endif
"#,
    )
    .expect("failed to write msvc_shims/unistd.h");

    // 1. Official Qualcomm AOSP aptX encoder (Apache-2.0)
    let aptx_root = third_party.join("aosp_aptx/encoder_for_aptx");
    let aptx_src = aptx_root.join("src");
    println!("cargo:rerun-if-changed={}", aptx_src.display());
    let aptx_files = collect_c_files(&aptx_src);
    if !aptx_files.is_empty() {
        let mut build = cc::Build::new();
        for f in &aptx_files {
            println!("cargo:rerun-if-changed={}", f.display());
            build.file(f);
        }
        build
            .include(aptx_root.join("include"))
            .include(&aptx_src)
            .opt_level(3)
            .warnings(false);
        if build.get_compiler().is_like_gnu() {
            build.flag("-fgnu89-inline");
        }
        force_include_flag(&mut build, &msvc_compat);
        build.compile("aosp_aptx_static");
        println!("cargo:rustc-cfg=have_aosp_aptx");
    }

    // 2. Official Qualcomm AOSP aptX HD encoder (Apache-2.0)
    let aptxhd_root = third_party.join("aosp_aptx/encoder_for_aptxhd");
    let aptxhd_src = aptxhd_root.join("src");
    println!("cargo:rerun-if-changed={}", aptxhd_src.display());
    let aptxhd_files = collect_c_files(&aptxhd_src);
    let aptxhd_all_files = collect_c_and_h_files(&aptxhd_src);
    if !aptxhd_files.is_empty() {
        let aptxhd_syms = extract_exported_c_symbols(&aptxhd_all_files);
        let prefix_header = out_dir.join("opena2dp_aptxhd_prefix.h");
        let mut prefix_code = String::from("#ifndef OPENA2DP_APTXHD_PREFIX_H\n#define OPENA2DP_APTXHD_PREFIX_H\n");
        for sym in &aptxhd_syms {
            prefix_code.push_str(&format!("#define {sym} aptxhd_priv_{sym}\n"));
        }
        prefix_code.push_str("#endif\n");
        fs::write(&prefix_header, prefix_code).expect("failed to write opena2dp_aptxhd_prefix.h");

        let mut build = cc::Build::new();
        for f in &aptxhd_files {
            println!("cargo:rerun-if-changed={}", f.display());
            build.file(f);
        }
        build
            .define("_STDQMFOUTERCOEFF", None)
            .include(aptxhd_root.join("include"))
            .include(&aptxhd_src)
            .opt_level(3)
            .warnings(false);
        if build.get_compiler().is_like_gnu() {
            build.flag("-fgnu89-inline");
        }
        force_include_flag(&mut build, &msvc_compat);
        force_include_flag(&mut build, &prefix_header);
        build.compile("aosp_aptxhd_static");
        println!("cargo:rustc-cfg=have_aosp_aptxhd");
    }

    // 3. Official AOSP libldac encoder (Apache-2.0, via third_party/ldacBT/libldac)
    let ldac_root = third_party.join("ldacBT/libldac");
    let ldac_main = ldac_root.join("src/ldaclib.c");
    println!("cargo:rerun-if-changed={}", ldac_main.display());
    if ldac_main.exists() {
        let candidate_sources = [
            "src/ldaclib.c",
            "src/ldacBT.c",
            "src/ldacBT_abr.c",
            "abr/src/ldacBT_abr.c",
        ];
        let mut build = cc::Build::new();
        for s in candidate_sources {
            let p = ldac_root.join(s);
            if p.exists() {
                println!("cargo:rerun-if-changed={}", p.display());
                build.file(p);
            }
        }
        build
            .include(ldac_root.join("inc"))
            .include(ldac_root.join("src"))
            .include(ldac_root.join("abr/inc"))
            .opt_level(3)
            .warnings(false);
        if build.get_compiler().is_like_msvc() {
            build.include(&msvc_shims);
        }
        force_include_flag(&mut build, &msvc_compat);
        build.compile("ldac_static");
        println!("cargo:rustc-cfg=have_ldac");
    }

    // 4. Official AOSP SBC encoder (Apache-2.0, fallback for universal compatibility)
    let sbc_root = third_party.join("aosp_aptx/sbc_encoder");
    let sbc_src = sbc_root.join("srce");
    let sbc_wrapper = manifest_dir.join("csrc/aosp_sbc_wrapper.c");
    println!("cargo:rerun-if-changed={}", sbc_src.display());
    println!("cargo:rerun-if-changed={}", sbc_wrapper.display());
    let sbc_files = collect_c_files(&sbc_src);
    if !sbc_files.is_empty() && sbc_wrapper.exists() {
        let mut build = cc::Build::new();
        for f in &sbc_files {
            println!("cargo:rerun-if-changed={}", f.display());
            build.file(f);
        }
        build
            .file(&sbc_wrapper)
            .include(sbc_root.join("include"))
            .include(&sbc_src)
            .opt_level(3)
            .warnings(false);
        if build.get_compiler().is_like_msvc() {
            build.include(&msvc_shims);
        }
        force_include_flag(&mut build, &msvc_compat);
        build.compile("aosp_sbc_static");
        println!("cargo:rustc-cfg=have_aosp_sbc");
    }

    // 5. Portable C99 LHDC v5 encoder (Apache-2.0, via third_party/lhdcv5)
    let lhdc_root = third_party.join("lhdcv5");
    let lhdc_src = lhdc_root.join("src");
    let lhdc_hdr = lhdc_root.join("include/lhdcv5_enc.h");
    let lhdc_wrapper = manifest_dir.join("csrc/lhdcv5_wrapper.c");
    println!("cargo:rerun-if-changed={}", lhdc_src.display());
    println!("cargo:rerun-if-changed={}", lhdc_wrapper.display());
    let lhdc_files = collect_c_files(&lhdc_src);
    if !lhdc_files.is_empty() && lhdc_hdr.exists() && lhdc_wrapper.exists() {
        let mut build = cc::Build::new();
        for f in &lhdc_files {
            println!("cargo:rerun-if-changed={}", f.display());
            build.file(f);
        }
        build
            .file(&lhdc_wrapper)
            .define("LHDCV5_MAX_SAMPLE_RATE", "96000")
            .include(lhdc_root.join("include"))
            .include(&lhdc_src)
            .opt_level(3)
            .warnings(false);
        if build.get_compiler().is_like_msvc() {
            build.include(&msvc_shims);
        }
        force_include_flag(&mut build, &msvc_compat);
        build.compile("lhdcv5_static");
        println!("cargo:rustc-cfg=have_lhdcv5");
    }
}
