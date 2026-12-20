//! Bản thử bước 3. Ba giai đoạn, mỗi giai đoạn đều ghi nhật ký:
//! 1. Kiểm chứng: giải mã từng khung bằng GPU, đọc ngược, so mã kiểm tra với bảng của ffmpeg.
//! 2. Tốc độ: giải mã liên tục (không hiển thị) để biết GPU giải mã nhanh cỡ nào.
//! 3. Hiển thị: giải mã đúng nhịp FPS của video và hiện sau icon desktop bằng decode swapchain.

use crate::gpu::{self, Decoder, Gpu, Readback};
use crate::nguon::Nguon;
use crate::util::{self, log};
use crate::{adler, desktop, view};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe fn decode(v: &mut Nguon, dec: &Decoder, i: usize, reserved16: u16) -> Result<u8, String> {
    v.decode(i, reserved16, &mut |surface, pp, slices| unsafe { dec.decode(surface, pp, slices) })
}

pub fn run() {
    util::init_log();
    let args: Vec<String> = std::env::args().collect();
    let opt = |name: &str, default: u64| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1)?.parse().ok())
            .unwrap_or(default)
    };
    log(&format!("=== rwp-dxvatest (bước 3) {} ===", env!("CARGO_PKG_VERSION")));
    let Some(path) = args.get(1).filter(|a| !a.starts_with("--")).map(PathBuf::from) else {
        log("Cách dùng: rwp-dxvatest <tep.rwp | video.mp4> [--seconds N] [--sync N]");
        return;
    };
    let secs = opt("--seconds", 25).clamp(10, 600);
    let sync = opt("--sync", 1).min(4) as u32;
    match unsafe { go(&path, secs, sync) } {
        Ok(s) => log(&format!("KẾT QUẢ: {s}")),
        Err(e) => log(&format!("KẾT QUẢ: LỖI — {e}")),
    }
    log("kết thúc");
}

fn mem(label: &str) {
    log(&format!("Memory {label}: {:.1} MB", util::private_ws_mb()));
}

unsafe fn go(path: &Path, secs: u64, sync: u32) -> Result<String, String> {
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    mem("lúc bắt đầu");
    let mut v = Nguon::open(path)?;
    let n = v.frames;
    let fps = v.fps;
    if !(1.0..=240.0).contains(&fps) {
        return Err(format!("FPS của video không hợp lệ: {fps}"));
    }
    log(&format!(
        "Video: {}, {}x{} (mã hóa {}x{}), {n} khung, {fps:.2} FPS",
        if v.is_hevc() { "H.265" } else { "H.264" },
        v.width, v.height, v.coded_w, v.coded_h
    ));
    let g = gpu::create_device()?;
    log(&format!("GPU: {}", g.name));
    mem("sau khi tạo device video");
    let dec = Decoder::new(&g, v.coded_w, v.coded_h, v.is_hevc())?;
    log(&format!("Mặt NV12: {}x{}", dec.tex_w, dec.tex_h));
    mem("sau khi tạo decoder + 4 mặt NV12");

    let (check, r16) = verify(&g, &dec, &mut v, path)?;
    log(&check);

    // 2) Tốc độ. Đọc ngược khung cuối để chắc GPU đã làm xong rồi mới dừng đồng hồ.
    let rb = Readback::new(&g, dec.tex_w, dec.tex_h, v.width, v.height)?;
    let t = Instant::now();
    let mut last = 0;
    for i in 0..n {
        last = decode(&mut v, &dec, i, r16)?;
    }
    rb.read(&g, &dec, last)?;
    let speed = format!(
        "Tốc độ giải mã tối đa: {:.0} khung/s",
        n as f64 / t.elapsed().as_secs_f64().max(1e-6)
    );
    log(&speed);
    drop(rb);

    let shown = display(&g, &dec, &mut v, fps, secs, sync, r16)?;
    Ok(format!(
        "{check}. {speed}. {shown}. Việc nhìn thấy video sau icon do bạn xác nhận bằng mắt."
    ))
}

/// Đường dẫn bảng mã kỳ vọng: cạnh exe, cùng tên với video.
fn expected(video: &Path) -> Option<Vec<u32>> {
    let name = format!("{}.adler.txt", video.file_stem()?.to_string_lossy());
    let exe = std::env::current_exe().ok()?;
    let text = std::fs::read_to_string(exe.parent()?.join(&name))
        .or_else(|_| std::fs::read_to_string(video.with_file_name(&name)))
        .ok()?;
    adler::parse_expected(&text).ok()
}

/// Trả về (câu kết luận, giá trị Reserved16Bits nên dùng tiếp).
unsafe fn verify(g: &Gpu, dec: &Decoder, v: &mut Nguon, path: &Path) -> Result<(String, u16), String> {
    let want = expected(path);
    let rb = Readback::new(g, dec.tex_w, dec.tex_h, v.width, v.height)?;
    let n = v.frames;
    // Nếu khung IDR đầu sai với Reserved16Bits = 3 (mặc định của FFmpeg) thì thử 0.
    let mut r16 = 3u16;
    if let Some(&first) = want.as_ref().and_then(|w| w.first()).filter(|_| !v.is_hevc()) {
        for candidate in [3u16, 0] {
            let s = decode(v, dec, 0, candidate)?;
            let (got, avg) = rb.read(g, dec, s)?;
            log(&format!(
                "Khung 0, Reserved16Bits={candidate}: mã {got:08x}, mong đợi {first:08x}, Y/Cb/Cr {:.1}/{:.1}/{:.1}",
                avg.0, avg.1, avg.2
            ));
            if got == first {
                r16 = candidate;
                break;
            }
        }
    }
    let mut codes = String::new();
    let (mut ok, mut first_bad) = (0usize, None);
    for i in 0..n {
        let s = decode(v, dec, i, r16)?;
        let (got, avg) = rb.read(g, dec, s)?;
        codes.push_str(&format!("{got:08x}\n"));
        match want.as_ref().and_then(|w| w.get(i)) {
            Some(&w) if w == got => ok += 1,
            Some(&w) if first_bad.is_none() => {
                first_bad = Some(format!(
                    "khung sai đầu tiên {i}: mã {got:08x}, mong đợi {w:08x}, Y/Cb/Cr {:.1}/{:.1}/{:.1}",
                    avg.0, avg.1, avg.2
                ));
            }
            _ => {}
        }
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let _ = std::fs::write(util::log_path().with_file_name(format!("dxva-adler-{stem}.txt")), codes);
    let text = match &want {
        None => format!("Đã giải mã {n} khung nhưng KHÔNG có bảng mã cho \"{stem}\" nên chưa kiểm chứng được"),
        Some(w) if ok == n && w.len() == n => format!("Kiểm chứng ĐÚNG {ok}/{n} khung (trùng từng bit với ffmpeg)"),
        Some(w) => format!(
            "Kiểm chứng SAI: đúng {ok}/{n} khung, bảng có {} dòng; {}",
            w.len(),
            first_bad.unwrap_or_else(|| "không có khung lệch mã, chỉ lệch số khung".into())
        ),
    };
    Ok((text, r16))
}

unsafe fn pump() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe fn display(
    g: &Gpu,
    dec: &Decoder,
    v: &mut Nguon,
    fps: f64,
    secs: u64,
    sync: u32,
    r16: u16,
) -> Result<String, String> {
    desktop::register_class();
    let rect = desktop::primary_rect();
    let (ww, wh) = ((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32);
    let hwnd: HWND = desktop::create_window(ww as i32, wh as i32)?;
    let target = desktop::find_target()?;
    desktop::attach(hwnd, &target, rect)?;

    let first = decode(v, dec, 0, r16)?;
    // 0x0003 = COMPOSITIONOBJECT_ALL_ACCESS
    let handle = DCompositionCreateSurfaceHandle(0x0003, None).map_err(|e| format!("surface handle: {e}"))?;
    let dxgi: IDXGIDevice = g.device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
    let adapter = dxgi.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
    let media: IDXGIFactoryMedia = adapter.GetParent().map_err(|e| format!("IDXGIFactoryMedia: {e}"))?;
    let res: IDXGIResource = dec.tex.cast().map_err(|e| format!("IDXGIResource: {e}"))?;
    let sc = media
        .CreateDecodeSwapChainForCompositionSurfaceHandle(
            &g.device,
            Some(handle),
            &DXGI_DECODE_SWAP_CHAIN_DESC { Flags: 0 },
            &res,
            None::<&IDXGIOutput>,
        )
        .map_err(|e| format!("CreateDecodeSwapChain: {e}"))?;
    let (l, t, r, b) = view::cover_source_rect(v.width, v.height, ww, wh);
    sc.SetSourceRect(&RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    })
    .map_err(|e| format!("SetSourceRect: {e}"))?;
    sc.SetTargetRect(&RECT {
        left: 0,
        top: 0,
        right: ww as i32,
        bottom: wh as i32,
    })
    .map_err(|e| format!("SetTargetRect: {e}"))?;
    sc.SetDestSize(ww, wh).map_err(|e| format!("SetDestSize: {e}"))?;
    sc.SetColorSpace(DXGI_MULTIPLANE_OVERLAY_YCbCr_FLAG_BT709)
        .map_err(|e| format!("SetColorSpace: {e}"))?;

    let dc: IDCompositionDevice = DCompositionCreateDevice(&dxgi).map_err(|e| format!("DComposition: {e}"))?;
    let dct = dc
        .CreateTargetForHwnd(hwnd, true)
        .map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
    let visual = dc.CreateVisual().map_err(|e| format!("CreateVisual: {e}"))?;
    let surface = dc
        .CreateSurfaceFromHandle(handle)
        .map_err(|e| format!("CreateSurfaceFromHandle: {e}"))?;
    visual.SetContent(&surface).map_err(|e| format!("SetContent: {e}"))?;
    dct.SetRoot(&visual).map_err(|e| format!("SetRoot: {e}"))?;
    dc.Commit().map_err(|e| format!("Commit: {e}"))?;
    let hr = sc.PresentBuffer(u32::from(first), sync, DXGI_PRESENT(0));
    if hr.is_err() {
        return Err(format!("PresentBuffer đầu tiên: {hr:?}"));
    }
    let _ = ShowWindow(hwnd, SW_SHOWNA);
    mem("sau khi có decode swapchain");
    log(&format!(
        "Đang phát {secs} giây, SyncInterval {sync}. Hãy nhìn desktop: video phải nằm SAU icon."
    ));

    let n = v.frames;
    let period = Duration::from_secs_f64(1.0 / fps);
    let start = Instant::now();
    let mut due = start + period;
    let (mut i, mut frames, mut late, mut errors) = (1 % n, 0u64, 0u64, 0u64);
    let (mut trimmed, mut reported) = (false, false);
    while start.elapsed() < Duration::from_secs(secs) {
        pump();
        let s = decode(v, dec, i, r16)?;
        match due.checked_duration_since(Instant::now()) {
            Some(wait) => std::thread::sleep(wait),
            None if due.elapsed() > period => {
                late += 1;
                due = Instant::now();
            }
            None => {}
        }
        if sc.PresentBuffer(u32::from(s), sync, DXGI_PRESENT(0)).is_err() {
            errors += 1;
        } else {
            frames += 1;
        }
        due += period;
        i = (i + 1) % n;
        let t = start.elapsed().as_secs();
        if !trimmed && t >= 5 {
            util::trim();
            trimmed = true;
        }
        if !reported && t >= 8 {
            mem("sau trim 3 giây (đang giải mã liên tục)");
            reported = true;
        }
    }
    let real = frames as f64 / start.elapsed().as_secs_f64();
    mem("lúc kết thúc phát");
    let out = format!("Phát {real:.1} khung/s (video {fps:.1}), trễ nhịp {late}, lỗi Present {errors}");
    log(&out);
    let _ = ShowWindow(hwnd, SW_HIDE);
    drop((surface, visual, dct, dc, sc));
    let _ = CloseHandle(handle);
    Ok(out)
}
