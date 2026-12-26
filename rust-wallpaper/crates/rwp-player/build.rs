//! Biên dịch trước shader HLSL sang DXBC (bytecode) và nhúng vào exe bằng
//! `include_bytes!`, nên rwp-player KHÔNG nạp d3dcompiler_47.dll (~4.5 MB) lúc chạy.
//!
//! * Build trên Windows: dùng d3dcompiler_47.dll có sẵn trong System32 để biên dịch
//!   `shaders/fullscreen.hlsl` (kết quả luôn khớp với HLSL nguồn).
//! * Không biên dịch được (build chéo, thiếu DLL...): dùng bytecode dựng sẵn trong
//!   `shaders/precompiled/{vs,ps}.cso`.

use std::path::PathBuf;

#[cfg(windows)]
include!("shaders/fxc_compile.rs");

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
    } else if target_os == "linux" {
        #[cfg(target_os = "linux")]
        {
            println!("cargo:rerun-if-changed=src/linux_va.c");
            cc::Build::new()
                .file("src/linux_va.c")
                .flag_if_supported("-Wall")
                .flag_if_supported("-Wextra")
                .compile("rwp_va_shim");
            println!("cargo:rustc-link-lib=va");
            println!("cargo:rustc-link-lib=va-drm");
            println!("cargo:rustc-link-lib=va-x11");
            println!("cargo:rustc-link-lib=X11");
        }
    }
    // Đổi logo hoặc app.rc thì phải nhúng lại vào exe.
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=sky.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=shaders/fullscreen.hlsl");
    println!("cargo:rerun-if-changed=shaders/fxc_compile.rs");
    println!("cargo:rerun-if-changed=shaders/precompiled/vs.cso");
    println!("cargo:rerun-if-changed=shaders/precompiled/ps.cso");

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("shaders");

    #[allow(unused_mut)]
    let mut done = false;

    #[cfg(windows)]
    {
        let src = std::fs::read(dir.join("fullscreen.hlsl")).expect("thiếu shaders/fullscreen.hlsl");
        match (fxc_compile(&src, "vs_main", "vs_4_0"), fxc_compile(&src, "ps_main", "ps_4_0")) {
            (Ok(vs), Ok(ps)) => {
                std::fs::write(out.join("vs.cso"), vs).unwrap();
                std::fs::write(out.join("ps.cso"), ps).unwrap();
                done = true;
            }
            (a, b) => {
                for e in [a.err(), b.err()].into_iter().flatten() {
                    println!("cargo:warning=Biên dịch shader tại chỗ thất bại ({e}); dùng bản dựng sẵn.");
                }
            }
        }
    }

    if !done {
        for name in ["vs.cso", "ps.cso"] {
            let from = dir.join("precompiled").join(name);
            std::fs::copy(&from, out.join(name))
                .unwrap_or_else(|e| panic!("thiếu {} ({e})", from.display()));
        }
    }
}
