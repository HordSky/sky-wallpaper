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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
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
