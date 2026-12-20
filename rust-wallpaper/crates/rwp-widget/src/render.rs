//! Vẽ widget tối ưu RAM (< 500 KB/widget):
//! - Không giữ bộ đệm bitmap 32-bit thường trực giữa các lần vẽ.
//! - Mỗi lần cập nhật mới tạo DIB tạm, vẽ hình SDF + chữ GDI (vùng đệm chữ vừa khít kích thước chữ),
//!   đẩy sang DWM qua `UpdateLayeredWindow`, rồi giải phóng ngay DIB và HFONT.
//! - DWM tự giữ bản sao hiển thị nên widget lúc nghỉ gần như không tốn bộ nhớ bitmap.

use crate::skin::{expand_text, parse_color, Clock, Element, Rgba, RuntimeState, Skin, SysSample};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

unsafe fn dib(hdc: HDC, w: i32, h: i32) -> Result<(HBITMAP, *mut u8), String> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        .map_err(|e| format!("CreateDIBSection: {e}"))?;
    Ok((bmp, bits as *mut u8))
}

#[inline]
fn over(px: &mut [u8], c: Rgba, cov: f32) {
    let a = (c.a * cov).clamp(0.0, 1.0);
    let k = 1.0 - a;
    px[0] = (c.b * a * 255.0 + px[0] as f32 * k + 0.5) as u8;
    px[1] = (c.g * a * 255.0 + px[1] as f32 * k + 0.5) as u8;
    px[2] = (c.r * a * 255.0 + px[2] as f32 * k + 0.5) as u8;
    px[3] = (a * 255.0 + px[3] as f32 * k + 0.5) as u8;
}

fn sd_rrect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

struct FrameCanvas {
    w: i32,
    h: i32,
    dc_out: HDC,
    bmp_out: HBITMAP,
    old_out: HGDIOBJ,
    out: *mut u8,
    dc_txt: HDC,
    fonts: Vec<(i32, i32, bool, String, HFONT)>,
}

impl FrameCanvas {
    fn new(w: i32, h: i32) -> Result<FrameCanvas, String> {
        unsafe {
            let screen = GetDC(None);
            let dc_out = CreateCompatibleDC(Some(screen));
            let dc_txt = CreateCompatibleDC(Some(screen));
            let res = dib(screen, w, h);
            ReleaseDC(None, screen);
            let (bmp_out, out) = match res {
                Ok(v) => v,
                Err(e) => {
                    let _ = DeleteDC(dc_out);
                    let _ = DeleteDC(dc_txt);
                    return Err(e);
                }
            };
            let old_out = SelectObject(dc_out, HGDIOBJ(bmp_out.0));
            let _ = SetBkMode(dc_txt, TRANSPARENT);
            let _ = SetTextColor(dc_txt, COLORREF(0x00FF_FFFF));
            std::ptr::write_bytes(out, 0, (w * h * 4) as usize);
            Ok(FrameCanvas { w, h, dc_out, bmp_out, old_out, out, dc_txt, fonts: Vec::new() })
        }
    }

    fn len(&self) -> usize {
        (self.w * self.h * 4) as usize
    }

    fn font(&mut self, px: i32, weight: i32, italic: bool, face: &str) -> HFONT {
        if let Some(f) = self
            .fonts
            .iter()
            .find(|f| f.0 == px && f.1 == weight && f.2 == italic && f.3.eq_ignore_ascii_case(face))
        {
            return f.4;
        }
        let mut lf = LOGFONTW::default();
        lf.lfHeight = -px;
        lf.lfWeight = weight;
        lf.lfItalic = if italic { 1 } else { 0 };
        lf.lfCharSet = DEFAULT_CHARSET;
        lf.lfQuality = ANTIALIASED_QUALITY;
        for (i, c) in face.encode_utf16().take(31).enumerate() {
            lf.lfFaceName[i] = c;
        }
        let f = unsafe { CreateFontIndirectW(&lf) };
        self.fonts.push((px, weight, italic, face.to_string(), f));
        f
    }

    fn shape<F: Fn(f32, f32) -> f32>(&mut self, bb: (f32, f32, f32, f32), pad: f32, sd: F, c: Rgba) {
        if c.a <= 0.0 {
            return;
        }
        let x0 = ((bb.0 - pad - 1.0).floor() as i32).max(0);
        let y0 = ((bb.1 - pad - 1.0).floor() as i32).max(0);
        let x1 = ((bb.2 + pad + 1.0).ceil() as i32).min(self.w);
        let y1 = ((bb.3 + pad + 1.0).ceil() as i32).min(self.h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let n = self.len();
        let dst = unsafe { std::slice::from_raw_parts_mut(self.out, n) };
        for py in y0..y1 {
            for px in x0..x1 {
                let d = sd(px as f32 + 0.5, py as f32 + 0.5);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let i = ((py * self.w + px) * 4) as usize;
                    over(&mut dst[i..i + 4], c, cov);
                }
            }
        }
    }

    fn capsule(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Rgba) {
        let half = width * 0.5;
        let bb = (x1.min(x2) - half, y1.min(y2) - half, x1.max(x2) + half, y1.max(y2) + half);
        let (bax, bay) = (x2 - x1, y2 - y1);
        let l2 = (bax * bax + bay * bay).max(1e-6);
        self.shape(
            bb,
            0.0,
            move |px, py| {
                let (pax, pay) = (px - x1, py - y1);
                let h = ((pax * bax + pay * bay) / l2).clamp(0.0, 1.0);
                (pax - bax * h).hypot(pay - bay * h) - half
            },
            c,
        );
    }

    /// Vẽ cung tròn (Roundline) với độ dày `r_out - r_in`, góc tính từ 12 giờ theo chiều kim đồng hồ.
    fn arc(&mut self, cx: f32, cy: f32, r_in: f32, r_out: f32, start_deg: f32, sweep_deg: f32, c: Rgba) {
        if sweep_deg.abs() < 0.1 || r_out <= r_in {
            return;
        }
        let bb = (cx - r_out, cy - r_out, cx + r_out, cy + r_out);
        let full = sweep_deg.abs() >= 359.5;
        let start_norm = start_deg.rem_euclid(360.0);
        let sweep = sweep_deg;
        let r_mid = (r_in + r_out) * 0.5;
        let half_t = (r_out - r_in) * 0.5;
        self.shape(
            bb,
            0.0,
            move |px, py| {
                let dx = px - cx;
                let dy = py - cy;
                let dist = dx.hypot(dy);
                let radial = (dist - r_mid).abs() - half_t;
                if full {
                    return radial;
                }
                // Góc 0 ở hướng 12 giờ (0, -1), tăng theo chiều kim đồng hồ
                let ang = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
                let rel = if sweep >= 0.0 {
                    (ang - start_norm).rem_euclid(360.0)
                } else {
                    (start_norm - ang).rem_euclid(360.0)
                };
                if rel <= sweep.abs() {
                    radial
                } else {
                    10.0
                }
            },
            c,
        );
    }

    /// Vẽ chữ bằng DIB tạm có kích thước vừa khít đúng khung chữ (tránh cấp thêm 1 bộ đệm toàn màn hình).
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        s: &str,
        x: f32,
        y: f32,
        size: f32,
        weight: i32,
        italic: bool,
        face: &str,
        c: Rgba,
        align: &str,
        valign: &str,
    ) {
        if s.is_empty() || c.a <= 0.0 {
            return;
        }
        let wide: Vec<u16> = s.encode_utf16().collect();
        let f = self.font(size.round().max(6.0) as i32, weight, italic, face);
        let out_len = self.len();
        unsafe {
            let old_font = SelectObject(self.dc_txt, HGDIOBJ(f.0));
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(self.dc_txt, &wide, &mut sz);
            let tw = (sz.cx + 8).clamp(1, self.w);
            let th = (sz.cy + 8).clamp(1, self.h);

            let screen = GetDC(None);
            let res = dib(screen, tw, th);
            ReleaseDC(None, screen);
            let Ok((bmp_tmp, ptr_tmp)) = res else {
                SelectObject(self.dc_txt, old_font);
                return;
            };
            let old_bmp = SelectObject(self.dc_txt, HGDIOBJ(bmp_tmp.0));
            std::ptr::write_bytes(ptr_tmp, 0, (tw * th * 4) as usize);
            let _ = TextOutW(self.dc_txt, 2, 2, &wide);
            let _ = GdiFlush();

            let left = match align {
                "left" => x,
                "right" => x - sz.cx as f32,
                _ => x - sz.cx as f32 / 2.0,
            };
            let top = match valign {
                "top" => y,
                "bottom" => y - sz.cy as f32,
                _ => y - sz.cy as f32 / 2.0,
            };
            let ox = left.round() as i32 - 2;
            let oy = top.round() as i32 - 2;

            let src = std::slice::from_raw_parts(ptr_tmp, (tw * th * 4) as usize);
            let dst = std::slice::from_raw_parts_mut(self.out, out_len);
            for ty in 0..th {
                let py = oy + ty;
                if py < 0 || py >= self.h {
                    continue;
                }
                for tx in 0..tw {
                    let px = ox + tx;
                    if px < 0 || px >= self.w {
                        continue;
                    }
                    let si = ((ty * tw + tx) * 4) as usize;
                    let cov = src[si + 1] as f32 / 255.0;
                    if cov > 0.0 {
                        let di = ((py * self.w + px) * 4) as usize;
                        over(&mut dst[di..di + 4], c, cov);
                    }
                }
            }

            SelectObject(self.dc_txt, old_bmp);
            SelectObject(self.dc_txt, old_font);
            let _ = DeleteObject(HGDIOBJ(bmp_tmp.0));
        }
    }

    fn draw(&mut self, skin: &Skin, s: f32, clk: &Clock, sys: &SysSample, rt: &RuntimeState) {
        for e in &skin.elements {
            match e {
                Element::Rrect { x, y, w, h, r, fill, stroke, sw } => {
                    let (hw, hh) = (*w * s / 2.0, *h * s / 2.0);
                    let (cx, cy) = (*x * s + hw, *y * s + hh);
                    let rr = (*r * s).min(hw).min(hh);
                    let bb = (cx - hw, cy - hh, cx + hw, cy + hh);
                    if let Some(f) = fill {
                        self.shape(bb, 0.0, |px, py| sd_rrect(px, py, cx, cy, hw, hh, rr), parse_color(f));
                    }
                    if let Some(st) = stroke {
                        let half = *sw * s * 0.5;
                        self.shape(
                            bb,
                            half,
                            |px, py| sd_rrect(px, py, cx, cy, hw, hh, rr).abs() - half,
                            parse_color(st),
                        );
                    }
                }
                Element::Circle { cx, cy, r, fill, stroke, sw } => {
                    let (cx, cy, r) = (*cx * s, *cy * s, *r * s);
                    let bb = (cx - r, cy - r, cx + r, cy + r);
                    if let Some(f) = fill {
                        self.shape(bb, 0.0, |px, py| (px - cx).hypot(py - cy) - r, parse_color(f));
                    }
                    if let Some(st) = stroke {
                        let half = *sw * s * 0.5;
                        self.shape(
                            bb,
                            half,
                            |px, py| ((px - cx).hypot(py - cy) - r).abs() - half,
                            parse_color(st),
                        );
                    }
                }
                Element::Line { x1, y1, x2, y2, width, color } => {
                    self.capsule(*x1 * s, *y1 * s, *x2 * s, *y2 * s, *width * s, parse_color(color));
                }
                Element::Text { x, y, size, weight, color, align, valign, font, italic, text } => {
                    let t = expand_text(text, clk, sys, rt);
                    let face = font.as_deref().unwrap_or("Segoe UI");
                    self.text(&t, *x * s, *y * s, *size * s, *weight, *italic, face, parse_color(color), align, valign);
                }
                Element::Hand { cx, cy, len, width, color, unit, tail, value, start_deg, sweep_deg } => {
                    let angle_rad = if let Some(expr) = value {
                        let frac = rt.eval_fraction(expr, clk, sys);
                        (*start_deg + frac * *sweep_deg).to_radians()
                    } else {
                        let frac = match unit.as_str() {
                            "hour" => ((clk.hour % 12) as f32 + clk.minute as f32 / 60.0) / 12.0,
                            "second" => clk.second as f32 / 60.0,
                            _ => (clk.minute as f32 + clk.second as f32 / 60.0) / 60.0,
                        };
                        frac * std::f32::consts::TAU
                    };
                    let (sn, cs) = angle_rad.sin_cos();
                    let (cx, cy) = (*cx * s, *cy * s);
                    let (x2, y2) = (cx + sn * *len * s, cy - cs * *len * s);
                    let (x1, y1) = (cx - sn * *tail * s, cy + cs * *tail * s);
                    self.capsule(x1, y1, x2, y2, *width * s, parse_color(color));
                }
                Element::Ticks { cx, cy, r1, r2, count, width, color } => {
                    let c = parse_color(color);
                    let (cx, cy) = (*cx * s, *cy * s);
                    for i in 0..*count {
                        let a = i as f32 / (*count).max(1) as f32 * std::f32::consts::TAU;
                        let (sn, cs) = a.sin_cos();
                        self.capsule(
                            cx + sn * *r1 * s,
                            cy - cs * *r1 * s,
                            cx + sn * *r2 * s,
                            cy - cs * *r2 * s,
                            *width * s,
                            c,
                        );
                    }
                }
                Element::Bar { x, y, w, h, r, value, orientation, bg, fill, stroke, sw } => {
                    let frac = rt.eval_fraction(value, clk, sys);
                    let (bx, by, bw, bh) = (*x * s, *y * s, *w * s, *h * s);
                    let (hw, hh) = (bw * 0.5, bh * 0.5);
                    let (cx, cy) = (bx + hw, by + hh);
                    let rr = (*r * s).min(hw).min(hh);
                    let bb = (bx, by, bx + bw, by + bh);
                    if let Some(bg_c) = bg {
                        self.shape(bb, 0.0, |px, py| sd_rrect(px, py, cx, cy, hw, hh, rr), parse_color(bg_c));
                    }
                    if frac > 0.001 {
                        let vert = orientation.eq_ignore_ascii_case("vertical");
                        let (fx, fy, fw, fh) = if vert {
                            let fh = (bh * frac).max(1.0);
                            (bx, by + bh - fh, bw, fh)
                        } else {
                            let fw = (bw * frac).max(1.0);
                            (bx, by, fw, bh)
                        };
                        let (fhw, fhh) = (fw * 0.5, fh * 0.5);
                        let (fcx, fcy) = (fx + fhw, fy + fhh);
                        let frr = rr.min(fhw).min(fhh);
                        self.shape(
                            (fx, fy, fx + fw, fy + fh),
                            0.0,
                            |px, py| sd_rrect(px, py, fcx, fcy, fhw, fhh, frr),
                            parse_color(fill),
                        );
                    }
                    if let Some(st) = stroke {
                        let half = *sw * s * 0.5;
                        self.shape(
                            bb,
                            half,
                            |px, py| sd_rrect(px, py, cx, cy, hw, hh, rr).abs() - half,
                            parse_color(st),
                        );
                    }
                }
                Element::Arc { cx, cy, r_in, r_out, start_deg, sweep_deg, value, bg, fill } => {
                    let frac = rt.eval_fraction(value, clk, sys);
                    let (cx, cy, ri, ro) = (*cx * s, *cy * s, *r_in * s, *r_out * s);
                    if let Some(bg_c) = bg {
                        self.arc(cx, cy, ri, ro, *start_deg, *sweep_deg, parse_color(bg_c));
                    }
                    if frac > 0.001 {
                        self.arc(cx, cy, ri, ro, *start_deg, *sweep_deg * frac, parse_color(fill));
                    }
                }
            }
        }
    }

    fn present(&self, hwnd: HWND, x: i32, y: i32) {
        unsafe {
            let size = SIZE { cx: self.w, cy: self.h };
            let src = POINT { x: 0, y: 0 };
            let dst = POINT { x, y };
            let bf = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                Some(self.dc_out),
                Some(&src),
                COLORREF(0),
                Some(&bf),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for FrameCanvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc_out, self.old_out);
            for f in &self.fonts {
                let _ = DeleteObject(HGDIOBJ(f.4 .0));
            }
            let _ = DeleteObject(HGDIOBJ(self.bmp_out.0));
            let _ = DeleteDC(self.dc_out);
            let _ = DeleteDC(self.dc_txt);
        }
    }
}

/// Vẽ toàn bộ skin ra bộ đệm tạm, đẩy lên cửa sổ layered `hwnd`, rồi giải phóng ngay DIB.
#[allow(clippy::too_many_arguments)]
pub fn draw_and_present(
    hwnd: HWND,
    skin: &Skin,
    ds: f32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    clk: &Clock,
    sys: &SysSample,
) -> Result<(), String> {
    let rt = RuntimeState::evaluate(skin, clk, sys);
    let mut canvas = FrameCanvas::new(w, h)?;
    canvas.draw(skin, ds, clk, sys, &rt);
    canvas.present(hwnd, x, y);
    Ok(())
}
