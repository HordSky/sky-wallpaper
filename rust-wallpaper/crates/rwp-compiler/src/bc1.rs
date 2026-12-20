//! Bộ nén BC1 / DXT1 thuần Rust, chạy song song bằng rayon.
//!
//! Thuật toán nhanh kiểu "bounding box + inset + chọn đường chéo"
//! (J.M.P. van Waveren, *Real-Time DXT Compression*), sau đó chọn chỉ số bằng
//! khoảng cách bình phương nhỏ nhất tới 4 màu của bảng màu. Luôn dùng chế độ
//! 4 màu (color0 > color1), không dùng alpha.

use rayon::prelude::*;

#[inline]
fn pack565(r: i32, g: i32, b: i32) -> u16 {
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}

#[inline]
fn expand565(c: u16) -> [i32; 3] {
    let r5 = ((c >> 11) & 31) as i32;
    let g6 = ((c >> 5) & 63) as i32;
    let b5 = (c & 31) as i32;
    [(r5 << 3) | (r5 >> 2), (g6 << 2) | (g6 >> 4), (b5 << 3) | (b5 >> 2)]
}

/// Nén một khối 4x4. `px` là 16 pixel [B, G, R, A] theo thứ tự hàng.
#[inline]
pub fn compress_block(px: &[[u8; 4]; 16]) -> [u8; 8] {
    let mut min = [255i32; 3]; // r, g, b
    let mut max = [0i32; 3];
    for p in px.iter() {
        let c = [p[2] as i32, p[1] as i32, p[0] as i32];
        for k in 0..3 {
            if c[k] < min[k] {
                min[k] = c[k];
            }
            if c[k] > max[k] {
                max[k] = c[k];
            }
        }
    }

    if min == max {
        // Khối đơn sắc: chỉ số 0 -> color0.
        let c0 = pack565(min[0], min[1], min[2]);
        let mut out = [0u8; 8];
        out[0..2].copy_from_slice(&c0.to_le_bytes());
        out[2..4].copy_from_slice(&c0.to_le_bytes());
        return out;
    }

    // Co hộp màu vào trong một chút để giảm sai số ở các điểm cực trị.
    for k in 0..3 {
        let inset = (max[k] - min[k]) >> 4;
        min[k] += inset;
        max[k] -= inset;
    }

    // Chọn đường chéo của hộp theo tương quan giữa các kênh (so với đỏ).
    let mid = [(min[0] + max[0] + 1) >> 1, (min[1] + max[1] + 1) >> 1, (min[2] + max[2] + 1) >> 1];
    let (mut cov_rg, mut cov_rb) = (0i32, 0i32);
    for p in px.iter() {
        let dr = p[2] as i32 - mid[0];
        cov_rg += (p[1] as i32 - mid[1]) * dr;
        cov_rb += (p[0] as i32 - mid[2]) * dr;
    }
    if cov_rg < 0 {
        std::mem::swap(&mut min[1], &mut max[1]);
    }
    if cov_rb < 0 {
        std::mem::swap(&mut min[2], &mut max[2]);
    }

    let mut c0 = pack565(max[0], max[1], max[2]);
    let mut c1 = pack565(min[0], min[1], min[2]);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    if c0 == c1 {
        let mut out = [0u8; 8];
        out[0..2].copy_from_slice(&c0.to_le_bytes());
        out[2..4].copy_from_slice(&c1.to_le_bytes());
        return out;
    }

    let p0 = expand565(c0);
    let p1 = expand565(c1);
    let pal = [
        p0,
        p1,
        [(2 * p0[0] + p1[0]) / 3, (2 * p0[1] + p1[1]) / 3, (2 * p0[2] + p1[2]) / 3],
        [(p0[0] + 2 * p1[0]) / 3, (p0[1] + 2 * p1[1]) / 3, (p0[2] + 2 * p1[2]) / 3],
    ];

    let mut indices = 0u32;
    for (i, p) in px.iter().enumerate() {
        let (r, g, b) = (p[2] as i32, p[1] as i32, p[0] as i32);
        let mut best = 0u32;
        let mut best_d = i32::MAX;
        for (j, c) in pal.iter().enumerate() {
            let (dr, dg, db) = (r - c[0], g - c[1], b - c[2]);
            let d = dr * dr + dg * dg + db * db;
            if d < best_d {
                best_d = d;
                best = j as u32;
            }
        }
        indices |= best << (2 * i);
    }

    let mut out = [0u8; 8];
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&indices.to_le_bytes());
    out
}

/// Nén cả khung hình BGRA (hàng liên tiếp, pitch = width*4) vào `out`.
/// `out` phải có đúng `(width/4)*(height/4)*8` byte (có thể dài hơn: phần dư
/// được để nguyên).
pub fn compress_frame(bgra: &[u8], width: usize, height: usize, out: &mut [u8]) {
    assert!(width % 4 == 0 && height % 4 == 0, "kích thước phải chia hết cho 4");
    assert!(bgra.len() >= width * height * 4);
    let blocks_x = width / 4;
    let row_bytes = blocks_x * 8;
    assert!(out.len() >= row_bytes * (height / 4));

    out[..row_bytes * (height / 4)]
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(by, dst)| {
            let y0 = by * 4;
            for bx in 0..blocks_x {
                let mut px = [[0u8; 4]; 16];
                for y in 0..4 {
                    let base = ((y0 + y) * width + bx * 4) * 4;
                    for x in 0..4 {
                        let o = base + x * 4;
                        px[y * 4 + x] = [bgra[o], bgra[o + 1], bgra[o + 2], bgra[o + 3]];
                    }
                }
                dst[bx * 8..bx * 8 + 8].copy_from_slice(&compress_block(&px));
            }
        });
}

/// Giải mã BC1 (dùng cho kiểm thử).
pub fn decode_block(block: &[u8]) -> [[u8; 3]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let p0 = expand565(c0);
    let p1 = expand565(c1);
    let pal: [[i32; 3]; 4] = if c0 > c1 {
        [
            p0,
            p1,
            [(2 * p0[0] + p1[0]) / 3, (2 * p0[1] + p1[1]) / 3, (2 * p0[2] + p1[2]) / 3],
            [(p0[0] + 2 * p1[0]) / 3, (p0[1] + 2 * p1[1]) / 3, (p0[2] + 2 * p1[2]) / 3],
        ]
    } else {
        [p0, p1, [(p0[0] + p1[0]) / 2, (p0[1] + p1[1]) / 2, (p0[2] + p1[2]) / 2], [0, 0, 0]]
    };
    let idx = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let mut out = [[0u8; 3]; 16];
    for i in 0..16 {
        let c = pal[((idx >> (2 * i)) & 3) as usize];
        out[i] = [c[0] as u8, c[1] as u8, c[2] as u8]; // r, g, b
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse: f64 =
            a.iter().zip(b).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum::<f64>() / a.len() as f64;
        if mse == 0.0 {
            99.0
        } else {
            10.0 * (255.0f64 * 255.0 / mse).log10()
        }
    }

    /// Ảnh thử: gradient mượt + vài hình sắc nét.
    fn test_image(w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                let (mut r, mut g, mut b) = (
                    (x * 255 / w) as i32,
                    (y * 255 / h) as i32,
                    ((x + y) * 255 / (w + h)) as i32,
                );
                if (x / 16 + y / 16) % 5 == 0 {
                    r = 255 - r;
                    b = 40;
                }
                if (x as i32 - 80).pow(2) + (y as i32 - 60).pow(2) < 900 {
                    g = 230;
                    r = 20;
                }
                v[o] = b as u8;
                v[o + 1] = g as u8;
                v[o + 2] = r as u8;
                v[o + 3] = 255;
            }
        }
        v
    }

    fn roundtrip(img: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; (w / 4) * (h / 4) * 8];
        compress_frame(img, w, h, &mut out);
        let mut rec = vec![0u8; w * h * 4];
        for by in 0..h / 4 {
            for bx in 0..w / 4 {
                let blk = decode_block(&out[(by * (w / 4) + bx) * 8..][..8]);
                for i in 0..16 {
                    let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                    let o = (y * w + x) * 4;
                    rec[o] = blk[i][2];
                    rec[o + 1] = blk[i][1];
                    rec[o + 2] = blk[i][0];
                    rec[o + 3] = 255;
                }
            }
        }
        rec
    }

    #[test]
    fn output_size_1080p() {
        assert_eq!((1920 / 4) * (1080 / 4) * 8, 1_036_800);
    }

    #[test]
    fn quality_is_reasonable() {
        let (w, h) = (192, 128);
        let img = test_image(w, h);
        let rec = roundtrip(&img, w, h);
        let p = psnr(&img, &rec);
        assert!(p > 28.0, "PSNR quá thấp: {p:.2} dB");
    }

    #[test]
    fn solid_block_is_close() {
        let px = [[30u8, 120, 200, 255]; 16]; // B, G, R
        let b = compress_block(&px);
        let d = decode_block(&b);
        for p in d {
            assert!((p[0] as i32 - 200).abs() <= 8);
            assert!((p[1] as i32 - 120).abs() <= 4);
            assert!((p[2] as i32 - 30).abs() <= 8);
        }
    }

    #[test]
    fn always_four_color_mode_unless_solid() {
        let img = test_image(64, 64);
        let mut out = vec![0u8; 16 * 16 * 8];
        compress_frame(&img, 64, 64, &mut out);
        for blk in out.chunks(8) {
            let c0 = u16::from_le_bytes([blk[0], blk[1]]);
            let c1 = u16::from_le_bytes([blk[2], blk[3]]);
            if c0 == c1 {
                assert_eq!(&blk[4..8], &[0, 0, 0, 0]);
            } else {
                assert!(c0 > c1);
            }
        }
    }
}
