use rwp_common::ipc::{client::send, IpcCommand, IpcResponse};
use rwp_common::{paths, AppSettings};
use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TW: usize = 640;
const TH: usize = 360;
const FONT: &[u8] = include_bytes!("../../rwp-studio/assets/GreatVibes-Regular.ttf");

/// Bộ đệm BGRA (alpha nhân sẵn) gắn với một DC của GDI.
struct Surface { dc: HDC, px: *mut u32, w: usize, h: usize }

impl Surface {
    unsafe fn new(w: usize, h: usize) -> Option<Surface> {
        let dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        SelectObject(dc, bmp.into());
        Some(Surface { dc, px: bits.cast(), w, h })
    }
    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.px, self.w * self.h) }
    }
}

/// Mặt nạ chữ đã dựng sẵn bằng GDI: chỉ vẽ lại khi đổi bài, mỗi khung chỉ trộn đúng vùng chứa chữ.
struct CachedText {
    x0: usize,
    w: usize,
    h: usize,
    alpha: Vec<u8>,
}

impl CachedText {
    unsafe fn render(mask: &mut Surface, font: HFONT, s: &str) -> CachedText {
        let t: Vec<u16> = s.encode_utf16().collect();
        SelectObject(mask.dc, font.into());
        SetTextColor(mask.dc, COLORREF(0xFFFFFF));
        SetBkMode(mask.dc, TRANSPARENT);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(mask.dc, &t, &mut size);
        let mw = mask.w;
        let mh = mask.h;
        let pad = 16i32; // chừa mép cho nét nghiêng/hoa văn của phông Great Vibes
        let tx = (mw as i32 - size.cx) / 2;
        let x0 = (tx - pad).max(0) as usize;
        let x1 = (tx + size.cx + pad).min(mw as i32).max(x0 as i32) as usize;
        let w = x1 - x0;
        let m = mask.pixels();
        for row in 0..mh {
            let start = row * mw + x0;
            m[start..start + w].fill(0);
        }
        let _ = TextOutW(mask.dc, tx, 0, &t);
        let _ = GdiFlush();

        let mut alpha = Vec::with_capacity(w * mh);
        let m = mask.pixels();
        for row in 0..mh {
            let start = row * mw + x0;
            for &px in &m[start..start + w] {
                alpha.push((px & 255) as u8);
            }
        }
        CachedText { x0, w, h: mh, alpha }
    }

    /// Trộn chữ trắng lên `dst` bằng phép tính số nguyên, bỏ qua điểm ảnh trong suốt.
    fn blit(&self, dst: &mut Surface, y: i32, alpha: f32) {
        let a256 = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        if a256 == 0 || self.w == 0 {
            return;
        }
        let (dw, dh, top) = (dst.w, dst.h, y.max(0) as usize);
        let rows = self.h.min(dh.saturating_sub(top));
        let d = dst.pixels();
        let white = 0xFFFF_FFFFu32;
        for row in 0..rows {
            let drow = &mut d[(top + row) * dw + self.x0..(top + row) * dw + self.x0 + self.w];
            let arow = &self.alpha[row * self.w..(row + 1) * self.w];
            for (out, &cov) in drow.iter_mut().zip(arow.iter()) {
                if cov == 0 {
                    continue;
                }
                let a = (cov as u32 * a256 + 128) >> 8;
                *out = if a >= 255 { white } else { mix(*out, white, a) };
            }
        }
    }
}

type V3 = [f32; 3];

/// Vẽ hình bình hành 3D `o + u*U + v*V` (u, v trong 0..1) bằng phép chiếu ngược từng điểm ảnh,
/// cắt chính xác đoạn `[xa, xb)` trên từng hàng quét để giảm đáng kể pixel thừa.
/// Trả về `(y_min, y_max)` đã vẽ để khung kế tiếp chỉ xóa đúng vùng bẩn.
#[allow(clippy::too_many_arguments)]
fn quad(s: &mut Surface, f: f32, o: V3, u: V3, v: V3, tex: Option<&[u32]>, solid: [f32; 3], alpha: f32) -> Option<(usize, usize)> {
    let (cx, cy) = (s.w as f32 / 2.0, s.h as f32 * 0.42);
    // [X, Y, W] = M * [u, v, 1]
    let m = [[u[0], v[0], o[0]], [u[1], v[1], o[1]], [u[2] / f, v[2] / f, 1.0 + o[2] / f]];
    let co = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det = m[0][0] * co(0, 0) + m[0][1] * co(0, 1) + m[0][2] * co(0, 2);
    if det.abs() < 1e-3 {
        return None;
    }
    let inv: [[f32; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| co(c, r) / det));

    // Chiếu 4 đỉnh theo vòng để cắt hình thang trên từng hàng.
    let mut pts = [(0.0f32, 0.0f32); 4];
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (idx, (a, b)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].into_iter().enumerate() {
        let p: V3 = std::array::from_fn(|r| m[r][0] * a + m[r][1] * b + m[r][2]);
        let (x, y) = (p[0] / p[2] + cx, p[1] / p[2] + cy);
        pts[idx] = (x, y);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let (wu, hv) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let (width, height) = (s.w, s.h);
    let ya = (y0 - 1.0).max(0.0) as usize;
    let yb = (y1.ceil() + 1.0).max(0.0).min(height as f32) as usize;
    if yb <= ya {
        return None;
    }
    let px = s.pixels();
    let alpha8 = (alpha * 256.0) as u32;
    let solid = pack(solid[0] as u32, solid[1] as u32, solid[2] as u32);
    let border = pack(240, 240, 240);
    let wf = width as f32;

    for y in ya..yb {
        let yf = y as f32 + 0.5;
        // Tìm giao điểm [lx, rx] của hàng quét với 4 cạnh tứ giác (chừa biên khử răng cưa 2 px).
        let (mut lx, mut rx) = (f32::MAX, f32::MIN);
        for i in 0..4 {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) & 3];
            let (lo, hi) = (ay.min(by), ay.max(by));
            if yf >= lo - 1.0 && yf <= hi + 1.0 {
                let dy = by - ay;
                if dy.abs() < 1e-4 {
                    lx = lx.min(ax.min(bx));
                    rx = rx.max(ax.max(bx));
                } else {
                    let t = ((yf - ay) / dy).clamp(0.0, 1.0);
                    let ix = ax + (bx - ax) * t;
                    lx = lx.min(ix);
                    rx = rx.max(ix);
                }
            }
        }
        if rx < lx {
            continue;
        }
        let xa = (lx - 2.0).clamp(0.0, wf) as usize;
        let xb = (rx + 2.0).ceil().clamp(0.0, wf) as usize;
        if xb <= xa {
            continue;
        }
        let (dx, dy) = (xa as f32 + 0.5 - cx, yf - cy);
        let (mut q0, mut q1, mut q2) = (
            inv[0][0] * dx + inv[0][1] * dy + inv[0][2],
            inv[1][0] * dx + inv[1][1] * dy + inv[1][2],
            inv[2][0] * dx + inv[2][1] * dy + inv[2][2],
        );
        let (d0, d1, d2) = (inv[0][0], inv[1][0], inv[2][0]);
        for out in &mut px[y * width + xa..y * width + xb] {
            let iz = 1.0 / q2;
            let (a, b) = (q0 * iz, q1 * iz);
            q0 += d0;
            q1 += d1;
            q2 += d2;
            let edge = (a.min(1.0 - a) * wu).min(b.min(1.0 - b) * hv); // cách mép, tính bằng điểm ảnh
            if edge <= -0.5 {
                continue;
            }
            let src = match tex {
                Some(_) if edge < 2.5 => border,
                Some(t) => sample(t, a, b),
                None => solid,
            };
            let cover = if edge >= 0.5 { alpha8 } else { (alpha8 as f32 * (edge + 0.5)) as u32 };
            *out = if cover >= 256 { src } else { mix(*out, src, cover) };
        }
    }
    Some((ya, yb))
}

#[inline(always)]
fn pack(r: u32, g: u32, b: u32) -> u32 {
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

/// Trộn `src` đục lên `dst` (alpha nhân sẵn) với độ phủ 0..=256, xử lý hai kênh một lần.
#[inline(always)]
fn mix(dst: u32, src: u32, a: u32) -> u32 {
    let k = 256 - a;
    let rb = (((src & 0x00FF_00FF) * a + (dst & 0x00FF_00FF) * k) >> 8) & 0x00FF_00FF;
    let ag = (((src >> 8) & 0x00FF_00FF) * a + ((dst >> 8) & 0x00FF_00FF) * k) & 0xFF00_FF00;
    rb | ag
}

/// Lấy mẫu song tuyến nhanh trên ảnh đã đổi sẵn sang BGRA.
#[inline(always)]
fn sample(t: &[u32], a: f32, b: f32) -> u32 {
    let tx = (a.clamp(0.0, 1.0) * ((TW - 1) * 256) as f32) as usize;
    let ty = (b.clamp(0.0, 1.0) * ((TH - 1) * 256) as f32) as usize;
    let (ix, iy) = ((tx >> 8).min(TW - 2), (ty >> 8).min(TH - 2));
    let (fx, fy) = ((tx & 255) as u32, (ty & 255) as u32);
    let i = iy * TW + ix;
    let top = mix(t[i], t[i + 1], fx);
    let bot = mix(t[i + TW], t[i + TW + 1], fx);
    mix(top, bot, fy)
}

/// Cửa sổ ảnh bìa được giữ lại quanh thẻ đang chọn (đủ cho 9 thẻ đang vẽ và lúc trượt).
const CACHE_RADIUS: i64 = 6;

fn in_window(i: usize, center: i64, n: i64, radius: i64) -> bool {
    let d = (i as i64 - center).rem_euclid(n);
    d <= radius || d >= n - radius
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

pub fn run(dir: i64) {
    let items = paths::list_rwp_files();
    if items.is_empty() {
        return;
    }
    let cur = AppSettings::load().current_wallpaper.and_then(|c| items.iter().position(|p| p.to_string_lossy() == c.as_str())).unwrap_or(0) as i64;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("RwpSwitcher");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: class, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() });
        let make = |y: i32, h: i32| CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class, w!(""), WS_POPUP, 0, y, sw, h, None, None, Some(hinst), None);
        // Lớp làm tối không tốn bộ đệm; lớp khối hình chỉ là một dải giữa màn hình.
        let (bh, by) = (sh * 11 / 20, sh * 9 / 40);
        let (Ok(dim), Ok(hwnd)) = (make(0, sh - 1), make(by, bh)) else { return };
        let _ = SetLayeredWindowAttributes(dim, COLORREF(0), 0, LWA_ALPHA);
        let th = (sw / 24).max(40);
        let (Some(mut band), Some(mut mask)) = (Surface::new(sw as usize, bh as usize), Surface::new(sw as usize, th as usize)) else { return };
        let mut count = 0u32;
        AddFontMemResourceEx(FONT.as_ptr().cast(), FONT.len() as u32, None, &mut count);
        let font = |h: i32, face| CreateFontW(h, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, face);
        let (script, small) = (font(th * 3 / 4, w!("Great Vibes")), font(18, w!("Segoe UI")));
        let _ = ShowWindow(dim, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let n = items.len() as i64;
        let (img_tx, img_rx) = channel();
        let (done_tx, done_rx) = channel::<bool>();
        let mut tex: HashMap<usize, Option<Vec<u32>>> = HashMap::new();
        let (mut target, mut pos, mut vel, mut open) = (cur + dir, cur as f32, 0.0f32, 0.0f32);
        let (mut applying, mut leaving, mut zoom, mut had_focus, mut dirty) = (false, false, 0.0f32, false, true);
        let mut last = Instant::now();
        let mut msg = MSG::default();
        let (mut frames, mut draw_ms) = (0u32, 0.0f32);
        let mut prev_dim_alpha: u8 = 0;
        let mut prev_rows: (usize, usize) = (0, bh as usize);
        let mut cached_sel: Option<usize> = None;
        let mut cached_title: Option<CachedText> = None;
        let mut cached_hint: Option<CachedText> = None;

        // Ưu tiên nạp ảnh ở giữa trước để thẻ trung tâm hiện ngay từ những khung đầu.
        const LOAD_ORDER: [i64; 9] = [0, 1, -1, 2, -2, 3, -3, 4, -4];

        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_KEYDOWN && !applying && !leaving {
                    let k = VIRTUAL_KEY(msg.wParam.0 as u16);
                    match k {
                        VK_RIGHT | VK_DOWN => target += 1,
                        VK_LEFT | VK_UP => target -= 1,
                        VK_ESCAPE => leaving = true,
                        VK_RETURN | VK_SPACE => {
                            applying = true;
                            let path = items[target.rem_euclid(n) as usize].to_string_lossy().into_owned();
                            let tx = done_tx.clone();
                            std::thread::spawn(move || {
                                let ok = matches!(send(&IpcCommand::LoadWallpaper { path: path.clone() }, Duration::from_secs(10)), Ok(IpcResponse::Ok));
                                if ok {
                                    let mut s = AppSettings::load();
                                    s.current_wallpaper = Some(path);
                                    let _ = s.save();
                                }
                                let _ = tx.send(ok);
                            });
                        }
                        _ => {}
                    }
                    dirty = true;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let focused = GetForegroundWindow() == hwnd;
            had_focus |= focused;
            leaving |= had_focus && !focused && !applying;
            if let Ok(ok) = done_rx.try_recv() {
                applying = false;
                leaving = ok;
                dirty = true;
            }
            for off in LOAD_ORDER {
                let i = (target + off).rem_euclid(n) as usize;
                if !tex.contains_key(&i) {
                    tex.insert(i, None);
                    let (p, tx) = (items[i].with_extension("jpg"), img_tx.clone());
                    std::thread::spawn(move || {
                        if let Ok(img) = image::open(p) {
                            let _ = tx.send((i, img.resize_to_fill(TW as u32, TH as u32, image::imageops::FilterType::Triangle).to_rgb8().pixels().map(|p| pack(p[0] as u32, p[1] as u32, p[2] as u32)).collect::<Vec<u32>>()));
                        }
                    });
                }
            }
            while let Ok((i, t)) = img_rx.try_recv() {
                tex.insert(i, Some(t));
                dirty = true;
            }
            // Ảnh bìa nằm ngoài cửa sổ đang xem thì bỏ khỏi bộ nhớ (mỗi ảnh ~0,9 MB), tránh phình RAM khi lướt nhiều.
            let center = target.rem_euclid(n);
            tex.retain(|&i, _| in_window(i, center, n, CACHE_RADIUS));

            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f32().min(0.05);
            last = now;
            // Lò xo giảm chấn tới hạn.
            let (om, x) = (13.5f32, pos - target as f32);
            let (decay, t) = ((-om * dt).exp(), (vel + om * x) * dt);
            vel = (vel - om * t) * decay;
            pos = target as f32 + (x + t) * decay;
            let moving = x.abs() > 0.001 || vel.abs() > 0.01 || open < 1.0 || applying || leaving;
            if !moving && !dirty {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            dirty = false;
            open = (open + dt * 4.5).min(1.0);
            if applying || leaving {
                zoom = (zoom + dt * if leaving { 5.0 } else { 2.0 }).min(if leaving { 1.0 } else { 0.4 });
            } else {
                zoom = 0.0;
            }
            let ease = 1.0 - (1.0 - open).powi(3);
            let fade = if leaving { 1.0 - zoom } else { 1.0 };

            let started = Instant::now();
            // Chỉ xóa dải hàng đã vẽ ở khung trước.
            let bw = band.w;
            let (py0, py1) = prev_rows;
            if py1 > py0 {
                band.pixels()[py0 * bw..py1 * bw].fill(0);
            }
            let (mut row_min, mut row_max) = (band.h, 0usize);

            let (cw, f) = (sw as f32 * 0.19, sw as f32 * 0.9);
            let base = pos.round() as i64;
            let mut slots: [i64; 9] = std::array::from_fn(|i| base - 4 + i as i64);
            slots.sort_by(|a, b| (*b as f32 - pos).abs().total_cmp(&(*a as f32 - pos).abs()));
            for slot in slots {
                let d = slot as f32 - pos;
                let alpha = (3.5 - d.abs()).clamp(0.0, 1.0);
                if alpha <= 0.0 {
                    continue;
                }
                let (side, center) = ((d * 2.0).tanh(), (-2.5 * d * d).exp());
                let k = 1.0 + center * (0.3 + zoom * 0.6);
                let (w, h) = (cw * k, cw * k * 9.0 / 16.0);
                let (sin, cos) = (-0.7 * side).sin_cos();
                let mid = [cw * (0.68 * d + 0.5 * side), (1.0 - ease) * 60.0, cw * 0.4 * ((d * d + 0.1).sqrt() - 0.316) - cw * 0.15 * center];
                let (u, v) = ([w * cos, 0.0, -w * sin], [0.0, h, 0.0]);
                let o: V3 = std::array::from_fn(|i| mid[i] - u[i] / 2.0 - v[i] / 2.0);
                let depth = [cw * 0.11 * sin, 0.0, cw * 0.11 * cos];
                // Chỉ vẽ cạnh bên đang quay về phía người xem.
                for (s, shift) in [(1.0f32, u), (-1.0, [0.0; 3])] {
                    let face: V3 = std::array::from_fn(|i| o[i] + shift[i] + v[i] / 2.0);
                    if s * (cos * face[0] - sin * (face[2] + f)) < 0.0 {
                        let so: V3 = std::array::from_fn(|i| o[i] + shift[i]);
                        if let Some((a, b)) = quad(&mut band, f, so, depth, v, None, [160.0; 3], alpha) {
                            row_min = row_min.min(a);
                            row_max = row_max.max(b);
                        }
                    }
                }
                let drawn = match tex.get(&(slot.rem_euclid(n) as usize)).and_then(|t| t.as_deref()) {
                    Some(t) => quad(&mut band, f, o, u, v, Some(t), [0.0; 3], alpha),
                    None => quad(&mut band, f, o, u, v, None, [45.0; 3], alpha),
                };
                if let Some((a, b)) = drawn {
                    row_min = row_min.min(a);
                    row_max = row_max.max(b);
                }
            }
            let sel = target.rem_euclid(n) as usize;
            if cached_sel != Some(sel) {
                cached_sel = Some(sel);
                let name = items[sel].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                cached_title = Some(CachedText::render(&mut mask, script, &name));
                cached_hint = Some(CachedText::render(&mut mask, small, &format!("{} / {n}    ← →    Enter    Esc", sel + 1)));
            }
            let ty = bh * 42 / 100 + (cw * 0.45) as i32;
            if let Some(title) = &cached_title {
                title.blit(&mut band, ty, ease);
                row_min = row_min.min(ty.max(0) as usize);
                row_max = row_max.max((ty.max(0) as usize + title.h).min(band.h));
            }
            if let Some(hint) = &cached_hint {
                let hy = ty + th;
                hint.blit(&mut band, hy, ease * 0.7);
                row_min = row_min.min(hy.max(0) as usize);
                row_max = row_max.max((hy.max(0) as usize + hint.h).min(band.h));
            }
            prev_rows = if row_max > row_min { (row_min, row_max) } else { (0, 0) };

            frames += 1;
            draw_ms += started.elapsed().as_secs_f32() * 1000.0;
            let win_alpha = (255.0 * ease * fade) as u8;
            let blendf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: win_alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&POINT { x: 0, y: by }), Some(&SIZE { cx: sw, cy: bh }), Some(band.dc), Some(&POINT::default()), COLORREF(0), Some(&blendf), ULW_ALPHA);
            let dim_alpha = (165.0 * ease * fade) as u8;
            if dim_alpha != prev_dim_alpha {
                prev_dim_alpha = dim_alpha;
                let _ = SetLayeredWindowAttributes(dim, COLORREF(0), dim_alpha, LWA_ALPHA);
            }
            if leaving && zoom >= 1.0 {
                break;
            }
            let _ = DwmFlush();
        }
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut mem, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
        let line = format!(
            "RAM cao nhất: {:.1} MB | vẽ trung bình: {:.1} ms/khung ({frames} khung, {sw}x{sh})\n",
            mem.PeakWorkingSetSize as f32 / 1048576.0,
            draw_ms / frames.max(1) as f32
        );
        let _ = std::fs::write(paths::data_dir().join("switcher.log"), line);
    }
}
