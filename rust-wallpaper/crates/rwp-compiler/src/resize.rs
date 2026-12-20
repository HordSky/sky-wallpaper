//! Co giãn BGRA về kích thước đích theo kiểu "cover" (lấp đầy, cắt phần thừa
//! ở giữa để giữ đúng tỷ lệ), nội suy song tuyến tính, song song theo hàng.

use rayon::prelude::*;

pub struct Resampler {
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    /// Với mỗi cột đích: (x0, x1, trọng số của x1 trong 0..=256)
    xs: Vec<(u32, u32, u32)>,
    ys: Vec<(u32, u32, u32)>,
}

fn axis_table(src_len: usize, dst_len: usize, crop_start: f64, crop_len: f64) -> Vec<(u32, u32, u32)> {
    let step = crop_len / dst_len as f64;
    (0..dst_len)
        .map(|i| {
            let s = (crop_start + (i as f64 + 0.5) * step - 0.5).clamp(0.0, (src_len - 1) as f64);
            let i0 = s.floor() as usize;
            let i1 = (i0 + 1).min(src_len - 1);
            let w = ((s - i0 as f64) * 256.0).round() as u32;
            (i0 as u32, i1 as u32, w.min(256))
        })
        .collect()
}

impl Resampler {
    pub fn new(sw: usize, sh: usize, dw: usize, dh: usize) -> Self {
        assert!(sw > 0 && sh > 0 && dw > 0 && dh > 0);
        // "cover": scale = max(dw/sw, dh/sh); vùng nguồn được dùng có kích thước dw/scale x dh/scale.
        let scale = (dw as f64 / sw as f64).max(dh as f64 / sh as f64);
        let crop_w = dw as f64 / scale;
        let crop_h = dh as f64 / scale;
        let x0 = (sw as f64 - crop_w) / 2.0;
        let y0 = (sh as f64 - crop_h) / 2.0;
        Resampler {
            sw,
            sh,
            dw,
            dh,
            xs: axis_table(sw, dw, x0, crop_w),
            ys: axis_table(sh, dh, y0, crop_h),
        }
    }

    pub fn source_size(&self) -> (usize, usize) {
        (self.sw, self.sh)
    }

    /// `src`: BGRA top-down, pitch = sw*4. `dst`: dw*dh*4 byte.
    pub fn apply(&self, src: &[u8], dst: &mut [u8]) {
        assert!(src.len() >= self.sw * self.sh * 4);
        assert!(dst.len() >= self.dw * self.dh * 4);
        let spitch = self.sw * 4;
        if self.sw == self.dw && self.sh == self.dh {
            dst[..self.dw * self.dh * 4].copy_from_slice(&src[..self.sw * self.sh * 4]);
            return;
        }
        dst[..self.dw * self.dh * 4]
            .par_chunks_mut(self.dw * 4)
            .enumerate()
            .for_each(|(y, row)| {
                let (y0, y1, wy) = self.ys[y];
                let r0 = &src[y0 as usize * spitch..][..spitch];
                let r1 = &src[y1 as usize * spitch..][..spitch];
                for (x, d) in row.chunks_exact_mut(4).enumerate() {
                    let (x0, x1, wx) = self.xs[x];
                    let (a, b) = (x0 as usize * 4, x1 as usize * 4);
                    for c in 0..3 {
                        let top = r0[a + c] as u32 * (256 - wx) + r0[b + c] as u32 * wx;
                        let bot = r1[a + c] as u32 * (256 - wx) + r1[b + c] as u32 * wx;
                        d[c] = ((top * (256 - wy) + bot * wy + 32768) >> 16) as u8;
                    }
                    d[3] = 255;
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_copy() {
        let src: Vec<u8> = (0..8 * 8 * 4).map(|i| (i * 7) as u8).collect();
        let mut dst = vec![0u8; src.len()];
        Resampler::new(8, 8, 8, 8).apply(&src, &mut dst);
        assert_eq!(src, dst);
    }

    #[test]
    fn solid_color_stays_solid_and_wide_source_is_cropped() {
        // nguồn 32x8 (rộng hơn 16:9 nhiều) -> đích 16x9
        let mut src = vec![0u8; 32 * 8 * 4];
        for p in src.chunks_exact_mut(4) {
            p.copy_from_slice(&[10, 20, 30, 255]);
        }
        let mut dst = vec![0u8; 16 * 9 * 4];
        Resampler::new(32, 8, 16, 9).apply(&src, &mut dst);
        for p in dst.chunks_exact(4) {
            assert_eq!(p, &[10, 20, 30, 255]);
        }
    }

    #[test]
    fn horizontal_gradient_is_monotonic() {
        let (sw, sh, dw, dh) = (64usize, 36usize, 32usize, 18usize);
        let mut src = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                let o = (y * sw + x) * 4;
                src[o..o + 4].copy_from_slice(&[(x * 4) as u8, (x * 4) as u8, (x * 4) as u8, 255]);
            }
        }
        let mut dst = vec![0u8; dw * dh * 4];
        Resampler::new(sw, sh, dw, dh).apply(&src, &mut dst);
        for x in 1..dw {
            assert!(dst[x * 4] >= dst[(x - 1) * 4]);
        }
    }
}
