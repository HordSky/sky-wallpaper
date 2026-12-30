//! Mã hóa video bất kỳ sang mp4 H.264 hoặc H.265/HEVC bằng Media Foundation (chỉ Windows),
//! rồi đổi sang `.rwp` v2 (H.264) hoặc v3 (HEVC) bằng `h264::mp4_to_rwp2` / `hevc::mp4_to_rwp3`.
//! Player không bao giờ nạp Media Foundation: việc này chỉ xảy ra trong Studio.

use crate::error::CompileError;
use crate::fallback::{fallback_reason, Stage};
use crate::h264::{mp4_to_rwp2, H264Progress, H264Summary};
use crate::hevc::mp4_to_rwp3;
use crate::mf::{hr_text, split_u64, MfRuntime};
use crate::source::{fit_even_size, output_size_for};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, GUID};
use windows::Win32::Media::MediaFoundation::*;

const VIDEO: u32 = 0xFFFF_FFFC; // MF_SOURCE_READER_FIRST_VIDEO_STREAM
const ALL: u32 = 0xFFFF_FFFE; // MF_SOURCE_READER_ALL_STREAMS
const MEDIASOURCE: u32 = 0xFFFF_FFFF; // MF_SOURCE_READER_MEDIASOURCE

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuCodec {
    H264,
    Hevc,
}

impl GpuCodec {
    pub fn label(self) -> &'static str {
        match self {
            GpuCodec::H264 => "H.264",
            GpuCodec::Hevc => "H.265",
        }
    }
}

/// Độ phân giải đích khi chuyển đổi sang `.rwp` v2/v3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncodeOptions {
    /// Kích thước đầu ra; `None` = giữ nguyên kích thước gốc của video nguồn (chẵn, tối đa 4096).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub max_fps: u32,
    /// `None` = tự chọn codec tối ưu nhất cho độ phân giải.
    pub codec: Option<GpuCodec>,
    /// Cho phép tự lùi sang H.264 nếu máy không có bộ mã hóa phần cứng H.265.
    pub allow_fallback: bool,
}

impl Default for VideoEncodeOptions {
    fn default() -> Self {
        VideoEncodeOptions {
            width: Some(1920),
            height: Some(1080),
            max_fps: 60,
            codec: None,
            allow_fallback: true,
        }
    }
}

/// Chọn codec tối ưu mặc định theo độ phân giải:
/// - `<= 1080p` (720p, 1080p): giữ H.264 (ổn định, không phụ thuộc encoder phần cứng, nhẹ).
/// - `2K` (`2560×1440`) & `4K` (`3840×2160`): sẽ ưu tiên codec nhẹ hơn đã kiểm chứng trên GPU.
pub fn optimal_codec_for_size(w: u32, h: u32) -> GpuCodec {
    let px = u64::from(w) * u64::from(h);
    if px <= 1920 * 1088 {
        GpuCodec::H264
    } else {
        GpuCodec::Hevc
    }
}

fn bitrates_for(w: u32, h: u32, codec: GpuCodec) -> (u32, u32, u32) {
    let px = u64::from(w) * u64::from(h);
    match codec {
        GpuCodec::H264 => {
            if px <= 1280 * 720 {
                (10_000_000, 12_000_000, 1)
            } else if px <= 1920 * 1088 {
                (20_000_000, 24_000_000, 1)
            } else if px <= 2560 * 1440 {
                (28_000_000, 34_000_000, 2)
            } else {
                (42_000_000, 52_000_000, 2)
            }
        }
        GpuCodec::Hevc => {
            if px <= 1280 * 720 {
                (7_000_000, 10_000_000, 2)
            } else if px <= 1920 * 1088 {
                (13_000_000, 17_000_000, 2)
            } else if px <= 2560 * 1440 {
                (18_000_000, 24_000_000, 2)
            } else {
                (28_000_000, 36_000_000, 2)
            }
        }
    }
}

/// Ước tính dung lượng `.rwp` mỗi giây video (byte), theo bitrate trung bình của bộ mã hóa VBR.
/// Chỉ là ước lượng để hiển thị: video ít chuyển động thường nhẹ hơn.
pub fn estimated_bytes_per_sec(w: u32, h: u32, codec: GpuCodec) -> u64 {
    u64::from(bitrates_for(w, h, codec).0) / 8
}

fn media(e: windows::core::Error) -> CompileError {
    CompileError::Media(hr_text(&e))
}

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

unsafe fn video_type(sub: &GUID, w: u32, h: u32, rate: u64) -> Result<IMFMediaType, CompileError> {
    let t = MFCreateMediaType().map_err(media)?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(media)?;
    t.SetGUID(&MF_MT_SUBTYPE, sub).map_err(media)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h)).map_err(media)?;
    t.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(media)?;
    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1)).map_err(media)?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(media)?;
    t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32).map_err(media)?;
    t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32).map_err(media)?;
    Ok(t)
}

/// Xóa file tạm khi xong, lỗi hay hủy.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Mã hóa `input` sang `temp` (mp4 H.264 hoặc HEVC). `on_progress(phần trăm 0..100, số khung đã ghi)`.
fn encode(
    input: &Path,
    temp: &Path,
    opts: &VideoEncodeOptions,
    codec: GpuCodec,
    cancel: &Arc<AtomicBool>,
    stage: &mut Stage,
    on_progress: &mut dyn FnMut(f32, u32),
) -> Result<(u32, u32), CompileError> {
    let _rt = MfRuntime::new()?;
    unsafe {
        let mut attr = None;
        MFCreateAttributes(&mut attr, 1).map_err(media)?;
        let attr = attr.ok_or_else(|| CompileError::Media("MFCreateAttributes thất bại".into()))?;
        attr.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1).map_err(media)?;
        let reader = crate::mf::source_reader_for_path(input, Some(&attr)).map_err(|e| {
            CompileError::Unsupported(format!(
                "Windows không mở được tệp video này ({}). Hãy dùng MP4 H.264 hoặc cài HEVC Video Extensions.",
                hr_text(&e)
            ))
        })?;
        reader.SetStreamSelection(ALL, false).map_err(media)?;
        let native = reader.GetNativeMediaType(VIDEO, 0).map_err(|_| {
            CompileError::Unsupported("Tệp không có luồng video nào Windows đọc được".into())
        })?;
        reader.SetStreamSelection(VIDEO, true).map_err(media)?;

        let (sw, sh) = native.GetUINT64(&MF_MT_FRAME_SIZE).map(split_u64).map_err(media)?;
        if sw == 0 || sh == 0 || sw > 16384 || sh > 16384 {
            return Err(CompileError::Unsupported(format!("Kích thước video lạ: {sw}x{sh}")));
        }
        let (dw, dh) = match (opts.width, opts.height) {
            (Some(w), Some(h)) => output_size_for(sw, sh, w.clamp(128, 4096), h.clamp(128, 4096)),
            _ => fit_even_size(sw, sh, 4096),
        };

        let (rate, target, decimate) =
            resolve_frame_rate(native.GetUINT64(&MF_MT_FRAME_RATE).ok(), opts.max_fps);
        let step = 1e7 / f64::from(target);
        let duration = reader
            .GetPresentationAttribute(MEDIASOURCE, &MF_PD_DURATION)
            .ok()
            .and_then(|pv| u64::try_from(&pv).ok())
            .filter(|&d| d > 0);

        reader
            .SetCurrentMediaType(VIDEO, None, &video_type(&MFVideoFormat_NV12, dw, dh, rate)?)
            .map_err(|e| {
                CompileError::Unsupported(format!(
                    "Không có bộ giải mã Windows cho video này: {}",
                    hr_text(&e)
                ))
            })?;

        // Từ đây nguồn đã mở và giải mã được: mọi lỗi `Unsupported` còn lại thuộc về bộ mã hóa.
        *stage = Stage::Encoder;
        let (mean, peak, gop_secs) = bitrates_for(dw, dh, codec);
        let out = wide(temp);
        let writer = if codec == GpuCodec::Hevc {
            let mut wa = None;
            MFCreateAttributes(&mut wa, 1).map_err(media)?;
            let wa = wa.ok_or_else(|| CompileError::Media("MFCreateAttributes thất bại".into()))?;
            wa.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).map_err(media)?;
            MFCreateSinkWriterFromURL(PCWSTR(out.as_ptr()), None, &wa).map_err(media)?
        } else {
            MFCreateSinkWriterFromURL(PCWSTR(out.as_ptr()), None, None).map_err(media)?
        };
        let (subtype, profile) = match codec {
            GpuCodec::H264 => (MFVideoFormat_H264, eAVEncH264VProfile_High.0 as u32),
            GpuCodec::Hevc => (MFVideoFormat_HEVC, eAVEncH265VProfile_Main_420_8.0 as u32),
        };
        let enc_type = video_type(&subtype, dw, dh, rate)?;
        enc_type.SetUINT32(&MF_MT_AVG_BITRATE, mean).map_err(media)?;
        enc_type.SetUINT32(&MF_MT_MPEG2_PROFILE, profile).map_err(media)?;
        let stream = writer.AddStream(&enc_type).map_err(|e| {
            CompileError::Unsupported(format!("Không mở được bộ mã hóa {}: {}", codec.label(), hr_text(&e)))
        })?;

        let mut cfg = None;
        MFCreateAttributes(&mut cfg, 6).map_err(media)?;
        let cfg = cfg.ok_or_else(|| CompileError::Media("MFCreateAttributes thất bại".into()))?;
        for (key, v) in [
            (CODECAPI_AVEncCommonRateControlMode, 1),
            (CODECAPI_AVEncCommonMeanBitRate, mean),
            (CODECAPI_AVEncCommonMaxBitRate, peak),
            (CODECAPI_AVEncMPVGOPSize, target.saturating_mul(gop_secs).max(1)),
            (CODECAPI_AVEncMPVDefaultBPictureCount, 0),
            (CODECAPI_AVEncVideoMaxNumRefFrame, 1),
        ] {
            cfg.SetUINT32(&key, v).map_err(media)?;
        }
        let cur = reader.GetCurrentMediaType(VIDEO).map_err(media)?;
        writer.SetInputMediaType(stream, &cur, &cfg).map_err(|e| {
            CompileError::Unsupported(format!("Bộ mã hóa {} từ chối cấu hình {dw}x{dh}: {}", codec.label(), hr_text(&e)))
        })?;
        writer.BeginWriting().map_err(|e| {
            CompileError::Unsupported(format!("Không bắt đầu ghi {} ({dw}x{dh}): {}", codec.label(), hr_text(&e)))
        })?;

        let (mut written, mut first, mut next_out) = (0u32, None::<i64>, 0.0f64);
        let mut last_report = Instant::now() - Duration::from_secs(1);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(CompileError::Cancelled);
            }
            let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
            reader
                .ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))
                .map_err(media)?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(CompileError::Media("Source Reader báo lỗi khi đọc video".into()));
            }
            if let Some(s) = sample {
                let base = *first.get_or_insert(ts);
                let rel_100ns = (ts - base).max(0);
                let rel = rel_100ns as f64;
                let keep = !decimate || rel >= next_out;
                if keep {
                    if decimate {
                        let t = (f64::from(written) * step) as i64;
                        s.SetSampleTime(t).map_err(media)?;
                        s.SetSampleDuration(step as i64).map_err(media)?;
                        next_out += step;
                    } else {
                        s.SetSampleTime(rel_100ns).map_err(media)?;
                    }
                    writer.WriteSample(stream, &s).map_err(media)?;
                    written += 1;
                }
                if last_report.elapsed() >= Duration::from_millis(40) {
                    last_report = Instant::now();
                    let pct = duration.map_or(0.0, |d| (rel / d as f64 * 100.0).min(99.9) as f32);
                    on_progress(pct, written);
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        if written == 0 {
            return Err(CompileError::NoFrames);
        }
        writer.Finalize().map_err(media)?;
        on_progress(100.0, written);
        Ok((dw, dh))
    }
}

#[derive(Debug, Clone)]
pub struct VideoCompileResult {
    pub summary: H264Summary,
    pub codec: GpuCodec,
    pub width: u32,
    pub height: u32,
    pub note: Option<String>,
}

/// Đọc trước kích thước gốc (nếu mở được bằng MF) để chọn codec tự động cho chế độ giữ kích thước gốc.
fn probe_native_size(input: &Path) -> Option<(u32, u32)> {
    let _rt = MfRuntime::new().ok()?;
    unsafe {
        let reader = crate::mf::source_reader_for_path(input, None).ok()?;
        let native = reader.GetNativeMediaType(VIDEO, 0).ok()?;
        native.GetUINT64(&MF_MT_FRAME_SIZE).map(split_u64).ok()
    }
}

/// Lỗi của một lần chuyển đổi, kèm giai đoạn xảy ra lỗi để quyết định có lùi codec hay không.
struct Failure {
    err: CompileError,
    stage: Stage,
}

fn convert_single(
    input: &Path,
    output: &Path,
    opts: &VideoEncodeOptions,
    codec: GpuCodec,
    cancel: &Arc<AtomicBool>,
    on_progress: &mut impl FnMut(H264Progress),
) -> Result<(H264Summary, u32, u32), Failure> {
    // Thư mục đích (cache) có thể chưa tồn tại trên máy mới: tạo trước khi Sink Writer ghi tệp tạm,
    // nếu không Windows báo "The system cannot find the path specified" (0x80070003).
    if let Some(dir) = output.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Failure {
            err: CompileError::Io(format!("Không tạo được thư mục {}: {e}", dir.display())),
            stage: Stage::Input,
        })?;
    }
    let mut temp_name = output.as_os_str().to_owned();
    temp_name.push(".enc.mp4");
    let temp = TempFile(PathBuf::from(temp_name));
    let _ = std::fs::remove_file(&temp.0);

    let mut stage = Stage::Input;
    let (w, h) = encode(input, &temp.0, opts, codec, cancel, &mut stage, &mut |pct, frames| {
        on_progress(H264Progress {
            current_frame: frames,
            total_frames: 0,
            progress_percent: pct * 0.95,
            bytes_written: 0,
        });
    })
    .map_err(|err| Failure { err, stage })?;
    // Encode xong nghĩa là nguồn đã ổn: nếu bước đổi mp4 -> .rwp từ chối luồng thì lỗi thuộc về bộ mã hóa.
    let summary = match codec {
        GpuCodec::H264 => mp4_to_rwp2(&temp.0, output, cancel, |p| {
            on_progress(H264Progress { progress_percent: 95.0 + p.progress_percent * 0.05, ..p });
        }),
        GpuCodec::Hevc => mp4_to_rwp3(&temp.0, output, cancel, |p| {
            on_progress(H264Progress { progress_percent: 95.0 + p.progress_percent * 0.05, ..p });
        }),
    }
    .map_err(|err| Failure { err, stage: Stage::Encoder })?;
    Ok((summary, w, h))
}

/// Chuyển `input` sang `.rwp` v2 (H.264) hoặc v3 (H.265/HEVC) theo `opts`.
pub fn convert_video_gpu(
    input: &Path,
    output: &Path,
    opts: &VideoEncodeOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(H264Progress),
) -> Result<VideoCompileResult, CompileError> {
    if !input.is_file() {
        return Err(CompileError::Io(format!("Không tìm thấy tệp: {}", input.display())));
    }
    let chosen = opts.codec.unwrap_or_else(|| {
        let (w, h) = opts
            .width
            .zip(opts.height)
            .or_else(|| probe_native_size(input))
            .unwrap_or((1920, 1080));
        optimal_codec_for_size(w, h)
    });

    match convert_single(input, output, opts, chosen, cancel, &mut on_progress) {
        Ok((summary, width, height)) => Ok(VideoCompileResult {
            summary,
            codec: chosen,
            width,
            height,
            note: None,
        }),
        Err(f) => {
            let hevc = chosen == GpuCodec::Hevc;
            let Some(why) = fallback_reason(hevc, opts.allow_fallback, f.stage, &f.err) else {
                return Err(f.err);
            };
            let note = format!("Máy chưa mã hóa được H.265 ({why}), đã tự chuyển sang H.264.");
            if cancel.load(Ordering::Relaxed) {
                return Err(CompileError::Cancelled);
            }
            let (summary, width, height) =
                convert_single(input, output, opts, GpuCodec::H264, cancel, &mut on_progress)
                    .map_err(|f2| match f2.err {
                        CompileError::Cancelled => CompileError::Cancelled,
                        e @ (CompileError::Io(_) | CompileError::DiskSpace { .. }) => e,
                        other => CompileError::Unsupported(format!(
                            "H.265 lỗi ({why}), đã tự chuyển sang H.264 nhưng cũng lỗi ({other})."
                        )),
                    })?;
            Ok(VideoCompileResult { summary, codec: GpuCodec::H264, width, height, note: Some(note) })
        }
    }
}

/// Chuyển `input` sang `.rwp` v2 (H.264 1080p, giữ tương thích API cũ cho `rwp-pack`).
pub fn convert_video_h264(
    input: &Path,
    output: &Path,
    max_fps: u32,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(H264Progress),
) -> Result<H264Summary, CompileError> {
    let opts = VideoEncodeOptions { max_fps, codec: Some(GpuCodec::H264), ..Default::default() };
    convert_video_gpu(input, output, &opts, cancel, on_progress).map(|r| r.summary)
}

/// Chọn `(MF_MT_FRAME_RATE, target_fps, decimate)` hợp lệ; fallback về `30/1` khi thiếu/sai.
fn resolve_frame_rate(raw: Option<u64>, max_fps: u32) -> (u64, u32, bool) {
    let (native_rate, native_fps) = match raw {
        Some(r) => {
            let (rn, rd) = split_u64(r);
            let fps = if rn == 0 || rd == 0 { 0.0 } else { f64::from(rn) / f64::from(rd) };
            if fps.is_finite() && fps >= 1.0 {
                (r, fps)
            } else {
                (pair(30, 1), 30.0)
            }
        }
        None => (pair(30, 1), 30.0),
    };
    let target = (native_fps.round() as u32).clamp(1, max_fps.clamp(1, 240));
    let decimate = native_fps > f64::from(target) * 1.02;
    let rate = if decimate { pair(target, 1) } else { native_rate };
    (rate, target, decimate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_frame_rate_falls_back_on_missing_or_invalid() {
        for raw in [None, Some(pair(0, 0)), Some(pair(0, 1)), Some(pair(1, 2))] {
            assert_eq!(resolve_frame_rate(raw, 60), (pair(30, 1), 30, false));
        }
    }

    #[test]
    fn resolve_frame_rate_preserves_ntsc_and_decimates_high_fps() {
        assert_eq!(resolve_frame_rate(Some(pair(30000, 1001)), 60), (pair(30000, 1001), 30, false));
        assert_eq!(resolve_frame_rate(Some(pair(60, 1)), 30), (pair(30, 1), 30, true));
    }
}
