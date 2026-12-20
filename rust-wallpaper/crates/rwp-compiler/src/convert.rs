//! Pipeline: nguồn khung hình -> co giãn 16:9 -> nén BC1 (đa luồng) -> ghi `.rwp`.

use crate::bc1;
use crate::error::CompileError;
use crate::resize::Resampler;
use crate::source::FrameSource;
use rwp_common::{RwpHeader, DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, HEADER_SIZE};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub width: u32,
    pub height: u32,
    /// FPS tối đa của file đầu ra. FPS thực = min(FPS gốc làm tròn, giá trị này).
    pub max_fps: u32,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions { width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT, max_fps: DEFAULT_FPS }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Progress {
    /// Số khung đã ghi vào file.
    pub current_frame: u32,
    /// Số khung ước tính của cả video (0 nếu không biết thời lượng).
    pub estimated_total_frames: u32,
    pub progress_percent: f32,
    pub bytes_written: u64,
    pub estimated_total_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ConvertSummary {
    pub frame_count: u32,
    pub fps: u32,
    pub bytes: u64,
}

/// Xóa file tạm nếu quá trình bị lỗi/hủy.
pub(crate) struct PartGuard {
    pub(crate) path: PathBuf,
    pub(crate) armed: bool,
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn part_path(output: &Path) -> PathBuf {
    let mut s = output.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

#[cfg(windows)]
fn free_disk_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = path.parent().unwrap_or(path);
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), None, None).ok()? };
    Some(avail)
}

#[cfg(not(windows))]
fn free_disk_space(_path: &Path) -> Option<u64> {
    None
}

pub fn convert_source(
    source: &mut dyn FrameSource,
    output: &Path,
    opts: &ConvertOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(Progress),
) -> Result<ConvertSummary, CompileError> {
    let info = source.info().clone();
    if opts.width % 4 != 0 || opts.height % 4 != 0 || opts.width == 0 || opts.height == 0 {
        return Err(CompileError::Media("kích thước đầu ra phải chia hết cho 4".into()));
    }
    let target_fps = match info.fps {
        Some(f) if f.is_finite() && f >= 1.0 => (f.round() as u32).clamp(1, opts.max_fps.max(1)),
        _ => opts.max_fps.clamp(1, 240),
    };
    let step_100ns = 1e7 / target_fps as f64;

    let probe_header = RwpHeader::new(opts.width, opts.height, target_fps, 1);
    let aligned = probe_header.aligned_frame_size as u64;
    let est_frames: u32 = info
        .duration_secs()
        .map(|d| (d * target_fps as f64).ceil() as u32)
        .unwrap_or(0);
    let est_bytes = if est_frames > 0 { HEADER_SIZE as u64 + est_frames as u64 * aligned } else { 0 };

    if cancel.load(Ordering::Relaxed) {
        return Err(CompileError::Cancelled);
    }

    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if est_bytes > 0 {
        if let Some(free) = free_disk_space(output) {
            // Chừa thêm 128 MB để Windows không bị đầy ổ.
            if free < est_bytes + 128 * 1024 * 1024 {
                return Err(CompileError::DiskSpace { needed: est_bytes, free });
            }
        }
    }

    let part = part_path(output);
    let mut guard = PartGuard { path: part.clone(), armed: true };
    let mut file = File::create(&part)?;
    file.write_all(&vec![0u8; HEADER_SIZE])?; // giữ chỗ, ghi lại ở cuối

    let (dw, dh) = (opts.width as usize, opts.height as usize);
    let mut scaled = vec![0u8; dw * dh * 4];
    let mut frame_buf = vec![0u8; aligned as usize]; // BC1 + đệm 0 tới bội của 4096
    let mut resampler: Option<Resampler> = None;

    let mut written: u32 = 0;
    let mut next_out = 0.0f64; // mốc thời gian (100 ns, tương đối) của khung đầu ra kế tiếp
    let mut first_ts: Option<i64> = None;
    let mut counter: u64 = 0;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let src_fps_for_fallback = info.fps.unwrap_or(target_fps as f64).max(1.0);

    let report = |written: u32, force: bool, last: &mut Instant, cb: &mut dyn FnMut(Progress), rel_ts: f64| {
        if !force && last.elapsed() < Duration::from_millis(40) {
            return;
        }
        *last = Instant::now();
        let percent = if est_frames > 0 {
            ((written as f32 / est_frames as f32) * 100.0).min(99.9)
        } else if let Some(d) = info.duration_100ns.filter(|&d| d > 0) {
            ((rel_ts / d as f64) * 100.0).min(99.9) as f32
        } else {
            0.0
        };
        cb(Progress {
            current_frame: written,
            estimated_total_frames: est_frames,
            progress_percent: percent,
            bytes_written: HEADER_SIZE as u64 + written as u64 * aligned,
            estimated_total_bytes: est_bytes,
        });
    };

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CompileError::Cancelled);
        }
        let frame = match source.next_frame()? {
            Some(f) => f,
            None => break,
        };

        let ts = frame
            .timestamp_100ns
            .unwrap_or_else(|| ((counter as f64) * 1e7 / src_fps_for_fallback) as i64);
        counter += 1;
        let base = *first_ts.get_or_insert(ts);
        let rel = (ts - base).max(0) as f64;

        // Số bản sao khung này trong file đầu ra (0 = bỏ khung để giảm FPS).
        let mut copies = 0u32;
        // Dung sai nhỏ: mốc thời gian MF được làm tròn theo đơn vị 100 ns nên
        // một khung có thể "đến sớm" vài tick so với mốc lý tưởng.
        let eps = step_100ns * 0.02 + 2.0;
        while next_out <= rel + eps && copies < 600 {
            copies += 1;
            next_out += step_100ns;
        }
        if copies == 0 {
            continue;
        }

        let (fw, fh) = (frame.width as usize, frame.height as usize);
        if resampler.as_ref().map(|r| r.source_size()) != Some((fw, fh)) {
            resampler = Some(Resampler::new(fw, fh, dw, dh));
        }
        resampler.as_ref().unwrap().apply(frame.bgra, &mut scaled);
        bc1::compress_frame(&scaled, dw, dh, &mut frame_buf);

        for _ in 0..copies {
            file.write_all(&frame_buf)?;
            written += 1;
        }
        report(written, false, &mut last_report, &mut on_progress, rel);
    }

    if written == 0 {
        return Err(CompileError::NoFrames);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(CompileError::Cancelled);
    }

    let header = RwpHeader::new(opts.width, opts.height, target_fps, written);
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header.encode())?;
    file.flush()?;
    file.sync_all().ok();
    drop(file);

    std::fs::rename(&part, output)?;
    guard.armed = false;

    on_progress(Progress {
        current_frame: written,
        estimated_total_frames: written,
        progress_percent: 100.0,
        bytes_written: header.file_size(),
        estimated_total_bytes: header.file_size(),
    });
    Ok(ConvertSummary { frame_count: written, fps: target_fps, bytes: header.file_size() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{FrameRef, SourceInfo};

    struct Synthetic {
        info: SourceInfo,
        n: u32,
        i: u32,
        buf: Vec<u8>,
        fps: f64,
    }

    impl Synthetic {
        fn new(w: u32, h: u32, fps: f64, n: u32) -> Self {
            Synthetic {
                info: SourceInfo {
                    width: w,
                    height: h,
                    fps: Some(fps),
                    duration_100ns: Some((n as f64 / fps * 1e7) as u64),
                    codec: "TEST".into(),
                },
                n,
                i: 0,
                buf: vec![0; (w * h * 4) as usize],
                fps,
            }
        }
    }

    impl FrameSource for Synthetic {
        fn info(&self) -> &SourceInfo {
            &self.info
        }
        fn next_frame(&mut self) -> Result<Option<FrameRef<'_>>, CompileError> {
            if self.i >= self.n {
                return Ok(None);
            }
            let (w, h) = (self.info.width as usize, self.info.height as usize);
            for y in 0..h {
                for x in 0..w {
                    let o = (y * w + x) * 4;
                    self.buf[o] = ((x + self.i as usize * 3) % 256) as u8;
                    self.buf[o + 1] = (y % 256) as u8;
                    self.buf[o + 2] = (self.i * 10 % 256) as u8;
                    self.buf[o + 3] = 255;
                }
            }
            let ts = (self.i as f64 / self.fps * 1e7) as i64;
            self.i += 1;
            Ok(Some(FrameRef {
                bgra: &self.buf,
                width: self.info.width,
                height: self.info.height,
                timestamp_100ns: Some(ts),
            }))
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rwp-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("out.rwp")
    }

    fn small() -> ConvertOptions {
        ConvertOptions { width: 64, height: 36, max_fps: 60 }
    }

    #[test]
    fn writes_valid_file_with_aligned_frames() {
        let out = tmp("ok");
        let mut src = Synthetic::new(160, 90, 30.0, 12);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut last = None;
        let s = convert_source(&mut src, &out, &small(), &cancel, |p| last = Some(p)).unwrap();
        assert_eq!(s.frame_count, 12);
        assert_eq!(s.fps, 30);
        let h = RwpHeader::read_and_check_size(&out).unwrap();
        assert_eq!(h.frame_count, 12);
        assert_eq!(std::fs::metadata(&out).unwrap().len(), h.file_size());
        assert_eq!(h.file_size() % 4096, 0);
        assert!(!part_path(&out).exists());
        let p = last.unwrap();
        assert_eq!(p.progress_percent, 100.0);
    }

    #[test]
    fn halves_frame_count_when_limited_to_half_fps() {
        let out = tmp("fps");
        let mut src = Synthetic::new(160, 90, 60.0, 60);
        let cancel = Arc::new(AtomicBool::new(false));
        let opts = ConvertOptions { max_fps: 30, ..small() };
        let s = convert_source(&mut src, &out, &opts, &cancel, |_| {}).unwrap();
        assert_eq!(s.fps, 30);
        assert!((29..=31).contains(&s.frame_count), "frames = {}", s.frame_count);
    }

    #[test]
    fn cancel_removes_partial_file() {
        let out = tmp("cancel");
        let mut src = Synthetic::new(160, 90, 30.0, 100);
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let r = convert_source(&mut src, &out, &small(), &cancel, move |p| {
            if p.current_frame >= 3 {
                c2.store(true, Ordering::Relaxed);
            }
        });
        assert!(matches!(r, Err(CompileError::Cancelled)));
        assert!(!out.exists());
        assert!(!part_path(&out).exists());
    }
}
