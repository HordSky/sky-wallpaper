//! Chuyển mp4 H.264 (do bộ mã hóa Media Foundation tạo, xem `mf_h264`) sang `.rwp` v2.
//!
//! Phần này là Rust thuần, không dùng Media Foundation, nên player và test trên Linux đều dùng được.
//! Luồng bị từ chối nếu không đạt mục 6.1 (High, 1080p mã hóa 1920x1088, không B-frame,
//! 1 khung tham chiếu, progressive, 4:2:0 8-bit, BT.709 dải giới hạn, không bảng lượng tử riêng).

use crate::convert::{part_path, PartGuard};
use crate::error::CompileError;
use rwp_common::v2::{self, VideoInfo, Writer, MAX_FRAME_SIZE, MAX_PARAM_SET};
use rwp_h264::{mp4, Checker};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct H264Progress {
    pub current_frame: u32,
    pub total_frames: u32,
    pub progress_percent: f32,
    pub bytes_written: u64,
}

#[derive(Debug, Clone)]
pub struct H264Summary {
    pub frame_count: u32,
    pub fps: f64,
    pub bytes: u64,
    pub idr: u32,
    pub max_frame: u32,
}

fn media(e: &'static str) -> CompileError {
    CompileError::Media(e.to_string())
}

/// FPS dạng phân số: ưu tiên 24/30/60/120/240 kiểu NTSC (x1000/1001) khi rất sát, rồi tới số nguyên gần nhất.
pub fn fps_fraction(f: f64) -> Option<(u32, u32)> {
    if !f.is_finite() || !(1.0..=240.0).contains(&f) {
        return None;
    }
    for base in [24u32, 30, 60, 120, 240] {
        let ntsc = f64::from(base) * 1000.0 / 1001.0;
        if (f - ntsc).abs() / f < 0.0004 {
            return Some((base * 1000, 1001));
        }
    }
    let n = f.round();
    if (f - n).abs() / n < 0.003 {
        return Some((n as u32, 1));
    }
    Some(((f * 1000.0).round() as u32, 1000))
}

pub fn mp4_to_rwp2(
    input: &Path,
    output: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(H264Progress),
) -> Result<H264Summary, CompileError> {
    let mut file = BufReader::new(File::open(input)?);
    let m = mp4::parse(&mut file).map_err(|e| CompileError::Unsupported(e.to_string()))?;
    if m.has_reorder {
        return Err(CompileError::Unsupported("video có B-frame (thứ tự hiển thị khác thứ tự giải mã)".into()));
    }
    let sps = m.sps.first().ok_or_else(|| media("mp4 không có SPS"))?;
    let pps = m.pps.first().ok_or_else(|| media("mp4 không có PPS"))?;
    if sps.len() > MAX_PARAM_SET || pps.len() > MAX_PARAM_SET {
        return Err(media("SPS/PPS quá lớn"));
    }
    let total = u32::try_from(m.samples.len()).map_err(|_| media("quá nhiều khung"))?;
    if total == 0 {
        return Err(CompileError::NoFrames);
    }
    let fps = m.average_fps();
    let (fps_num, fps_den) = fps_fraction(fps).ok_or_else(|| media("không xác định được FPS"))?;

    let mut chk = Checker::new();
    chk.feed(sps).map_err(media)?;
    chk.feed(pps).map_err(media)?;
    let s = chk.sps().ok_or_else(|| media("SPS không đọc được"))?;
    let info = VideoInfo {
        version: v2::VERSION_V2,
        coded_width: s.width_in_mbs * 16,
        coded_height: s.height_in_mbs * 16,
        width: s.width,
        height: s.height,
        fps_num,
        fps_den,
        sps: sps.clone(),
        pps: pps.clone(),
        vps: Vec::new(),
    };

    let part = part_path(output);
    let mut guard = PartGuard { path: part.clone(), armed: true };
    let mut writer = Writer::create(&part, info).map_err(|e| CompileError::Io(e.to_string()))?;

    let mut buf = Vec::new();
    let mut bytes = v2::HEADER_SIZE_V2 as u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    for i in 0..m.samples.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CompileError::Cancelled);
        }
        m.read_sample(&mut file, i, &mut buf).map_err(media)?;
        let nals = m.nals(&buf).map_err(media)?;
        let mut slices: Vec<&[u8]> = Vec::with_capacity(nals.len());
        let mut idr = false;
        for nal in nals {
            chk.feed(nal).map_err(media)?; // kiểm tra mọi NAL, kể cả SPS/PPS xuất hiện lại
            match nal[0] & 31 {
                1 | 5 => {
                    idr |= nal[0] & 31 == 5;
                    slices.push(nal);
                }
                _ => {} // SPS/PPS đã nằm ở header; SEI/AUD bỏ đi
            }
        }
        if slices.is_empty() {
            return Err(media("có mẫu không chứa slice"));
        }
        let payload = v2::join_nals(&slices);
        if payload.len() > MAX_FRAME_SIZE as usize {
            return Err(media("có khung lớn hơn 8 MB"));
        }
        writer.add_frame(&payload, idr).map_err(|e| CompileError::Io(e.to_string()))?;
        bytes += payload.len() as u64;
        let done = i as u32 + 1;
        if last_report.elapsed() >= Duration::from_millis(40) || done == total {
            last_report = Instant::now();
            on_progress(H264Progress {
                current_frame: done,
                total_frames: total,
                progress_percent: (done as f32 / total as f32 * 100.0).min(99.9),
                bytes_written: bytes,
            });
        }
    }

    let rep = chk.finish().map_err(media)?;
    if !rep.problems.is_empty() {
        return Err(CompileError::Unsupported(format!("luồng H.264 không đạt yêu cầu: {}", rep.problems.join("; "))));
    }
    if rep.pictures != total {
        return Err(media("số khung trong luồng khác số mẫu mp4 (khung nhiều slice?)"));
    }
    let header = writer.finish().map_err(|e| CompileError::Io(e.to_string()))?;
    std::fs::rename(&part, output)?;
    guard.armed = false;
    Ok(H264Summary {
        frame_count: header.frame_count,
        fps: header.fps(),
        bytes: header.file_size(),
        idr: rep.idr,
        max_frame: header.max_frame_size,
    })
}

#[cfg(test)]
mod tests;
