//! Chuyển mp4 H.265/HEVC (do bộ mã hóa Media Foundation tạo) sang `.rwp` v3.
//!
//! Thuần Rust, không phụ thuộc Media Foundation; dùng `rwp-hevc` để kiểm tra luồng
//! (Main 8-bit 4:2:0, progressive, không B-frame reorder, tối đa 1 khung tham chiếu).

use crate::convert::{part_path, PartGuard};
use crate::error::CompileError;
use crate::h264::{fps_fraction, H264Progress, H264Summary};
use rwp_common::v2::{self, VideoInfo, Writer, MAX_FRAME_SIZE, MAX_PARAM_SET, VERSION_V3};
use rwp_hevc::dxva::{Session, SURFACES_DRY_RUN};
use rwp_hevc::{is_idr, mp4, parse_pps, parse_sps, Checker};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn media(e: &'static str) -> CompileError {
    CompileError::Media(e.to_string())
}

/// Mọi lỗi từ bộ kiểm tra/parse luồng HEVC do bộ mã hóa tạo ra đều coi là `Unsupported`
/// để Studio tự lùi về H.264 thay vì dừng hẳn.
fn unsupported(e: &'static str) -> CompileError {
    CompileError::Unsupported(e.to_string())
}

pub fn mp4_to_rwp3(
    input: &Path,
    output: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(H264Progress),
) -> Result<H264Summary, CompileError> {
    let mut file = BufReader::new(File::open(input)?);
    let m = mp4::parse(&mut file).map_err(|e| CompileError::Unsupported(e.to_string()))?;
    if m.has_reorder {
        return Err(CompileError::Unsupported(
            "video HEVC có B-frame (thứ tự hiển thị khác thứ tự giải mã)".into(),
        ));
    }
    let vps = m.vps.first().ok_or_else(|| media("mp4 không có VPS"))?;
    let sps = m.sps.first().ok_or_else(|| media("mp4 không có SPS"))?;
    let pps = m.pps.first().ok_or_else(|| media("mp4 không có PPS"))?;
    if vps.len() > MAX_PARAM_SET || sps.len() > MAX_PARAM_SET || pps.len() > MAX_PARAM_SET {
        return Err(media("VPS/SPS/PPS quá lớn"));
    }
    let total = u32::try_from(m.samples.len()).map_err(|_| media("quá nhiều khung"))?;
    if total == 0 {
        return Err(CompileError::NoFrames);
    }
    let fps = m.average_fps();
    let (fps_num, fps_den) = fps_fraction(fps).ok_or_else(|| media("không xác định được FPS"))?;

    let mut chk = Checker::new();
    chk.feed(vps).map_err(unsupported)?;
    chk.feed(sps).map_err(unsupported)?;
    chk.feed(pps).map_err(unsupported)?;
    let s = chk.sps().ok_or_else(|| unsupported("SPS HEVC không đọc được"))?;
    if s.long_term_ref_pics_present {
        return Err(CompileError::Unsupported(
            "luồng HEVC không đạt yêu cầu: có tham chiếu dài hạn".into(),
        ));
    }
    let info = VideoInfo {
        version: VERSION_V3,
        coded_width: s.pic_width,
        coded_height: s.pic_height,
        width: s.width,
        height: s.height,
        fps_num,
        fps_den,
        sps: sps.clone(),
        pps: pps.clone(),
        vps: vps.clone(),
    };

    // Chạy thử đúng phần chọn khung tham chiếu của player: luồng nào player không phát được thì từ chối
    // ngay lúc chuyển đổi (Studio sẽ tự lùi H.264), không để hỏng lúc phát.
    let parsed_sps = parse_sps(sps).map_err(unsupported)?;
    let parsed_pps = parse_pps(pps, &parsed_sps).map_err(unsupported)?;
    // `Session::new` từ chối thì để `Checker` báo đầy đủ lý do ở cuối.
    let (mut session, mut rejected) = match Session::new(parsed_sps, parsed_pps, SURFACES_DRY_RUN) {
        Ok(s) => (Some(s), None),
        Err(e) => (None, Some(e.to_string())),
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
            chk.feed(nal).map_err(unsupported)?;
            let nt = (nal[0] >> 1) & 0x3F;
            if nt < 32 {
                idr |= is_idr(nt);
                slices.push(nal);
            }
        }
        if slices.is_empty() {
            return Err(media("có mẫu HEVC không chứa slice"));
        }
        if let (Some(s), None) = (session.as_mut(), rejected.as_ref()) {
            match s.begin_picture(&slices, &[]) {
                Ok(p) => s.finish_picture(&p),
                Err(e) => rejected = Some(format!("khung {i}: {e}")),
            }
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
        return Err(CompileError::Unsupported(format!(
            "luồng HEVC không đạt yêu cầu: {}",
            rep.problems.join("; ")
        )));
    }
    if let Some(why) = rejected {
        return Err(CompileError::Unsupported(format!("player không phát được luồng HEVC này ({why})")));
    }
    if rep.pictures != total {
        return Err(media("số khung HEVC trong luồng khác số mẫu mp4"));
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
