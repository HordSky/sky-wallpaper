//! One-shot video conversion via `ffmpeg` CLI for Linux / non-Windows platforms.
//!
//! `ffmpeg` is spawned only during conversion and exits immediately afterwards,
//! so the background `rwp-player` daemon keeps 0 MB of FFmpeg/GStreamer/mpv overhead.

use crate::error::CompileError;
use crate::h264::{mp4_to_rwp2, H264Progress, H264Summary};
use crate::hevc::mp4_to_rwp3;
use crate::source::{fit_even_size, output_size_for};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuCodec {
    H264,
    Hevc,
}

#[cfg(not(windows))]
impl GpuCodec {
    pub fn label(self) -> &'static str {
        match self {
            GpuCodec::H264 => "H.264",
            GpuCodec::Hevc => "H.265",
        }
    }
}

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncodeOptions {
    /// Target size; `None` keeps source resolution (even, up to 4096).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub max_fps: u32,
    /// `None` picks the optimal codec for the target resolution.
    pub codec: Option<GpuCodec>,
    /// Fall back from H.265 to H.264 if libx265 fails or produces an unsupported stream.
    pub allow_fallback: bool,
}

#[cfg(not(windows))]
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

#[cfg(not(windows))]
#[derive(Debug, Clone)]
pub struct VideoCompileResult {
    pub codec: GpuCodec,
    pub width: u32,
    pub height: u32,
    pub note: Option<String>,
    pub summary: H264Summary,
}

#[cfg(not(windows))]
pub fn optimal_codec_for_size(w: u32, h: u32) -> GpuCodec {
    let px = u64::from(w) * u64::from(h);
    if px <= 1920 * 1088 {
        GpuCodec::H264
    } else {
        GpuCodec::Hevc
    }
}

#[cfg(not(windows))]
pub fn estimated_bytes_per_sec(w: u32, h: u32, codec: GpuCodec) -> u64 {
    let px = u64::from(w) * u64::from(h);
    let bps: u64 = match codec {
        GpuCodec::H264 => {
            if px <= 1280 * 720 {
                10_000_000
            } else if px <= 1920 * 1088 {
                20_000_000
            } else if px <= 2560 * 1440 {
                28_000_000
            } else {
                42_000_000
            }
        }
        GpuCodec::Hevc => {
            if px <= 1280 * 720 {
                6_000_000
            } else if px <= 1920 * 1088 {
                12_000_000
            } else if px <= 2560 * 1440 {
                18_000_000
            } else {
                26_000_000
            }
        }
    };
    bps / 8
}

struct TempFile(PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_mp4_path(output: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    dir.join(format!(".rwp-tmp-{}-{stamp}.mp4", std::process::id()))
}

/// Probe source `(width, height, fps)` using `ffprobe`.
pub fn probe_ffprobe(input: &Path) -> Result<(u32, u32, f64), CompileError> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate",
            "-of",
            "csv=p=0:s=,",
        ])
        .arg(input)
        .output()
        .map_err(|e| CompileError::Media(format!("ffprobe not found or failed to start: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(CompileError::Media(format!("ffprobe failed: {}", err.trim())));
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let mut parts = line.trim().split(',');
    let w: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CompileError::Media("ffprobe missing width".into()))?;
    let h: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CompileError::Media("ffprobe missing height".into()))?;
    let fps_str = parts.next().unwrap_or("30/1");
    let fps = match fps_str.split_once('/') {
        Some((n, d)) => {
            let n: f64 = n.parse().unwrap_or(30.0);
            let d: f64 = d.parse().unwrap_or(1.0);
            if d > 0.0 && (n / d).is_finite() && n / d >= 1.0 {
                n / d
            } else {
                30.0
            }
        }
        None => fps_str.parse::<f64>().ok().filter(|f| f.is_finite() && *f >= 1.0).unwrap_or(30.0),
    };
    Ok((w, h, fps))
}

#[cfg(not(windows))]
fn run_ffmpeg_once(
    input: &Path,
    tmp_mp4: &Path,
    w: u32,
    h: u32,
    fps: u32,
    codec: GpuCodec,
    cancel: &Arc<AtomicBool>,
) -> Result<(), CompileError> {
    let gop = (fps.max(1) * 2).to_string();
    let vf = format!("scale={w}:{h}:flags=lanczos,fps={fps}");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-v", "error", "-i"]).arg(input).args(["-vf", &vf]);
    match codec {
        GpuCodec::H264 => {
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-crf",
                "20",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
                "-bf",
                "0",
                "-refs",
                "1",
                "-g",
                &gop,
                "-keyint_min",
                &gop,
                "-sc_threshold",
                "0",
                "-x264-params",
                "bframes=0:ref=1:weightp=0:mbtree=0:scenecut=0:repeat-headers=0:interlaced=0",
            ]);
        }
        GpuCodec::Hevc => {
            cmd.args([
                "-c:v",
                "libx265",
                "-preset",
                "medium",
                "-crf",
                "22",
                "-profile:v",
                "main",
                "-pix_fmt",
                "yuv420p",
                "-bf",
                "0",
                "-g",
                &gop,
                "-keyint_min",
                &gop,
                "-x265-params",
                "bframes=0:ref=1:open-gop=0:scenecut=0:scaling-lists=0",
            ]);
        }
    }
    cmd.args([
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-colorspace",
        "bt709",
        "-color_range",
        "tv",
        "-an",
        "-movflags",
        "+faststart",
    ])
    .arg(tmp_mp4);

    // Ghi stderr ra tệp tạm thay vì pipe: vừa đọc được thông báo lỗi, vừa hủy được ffmpeg giữa chừng
    // mà không sợ đầy pipe hay mất log.
    let log = TempFile(tmp_mp4.with_extension("log"));
    let err_file = std::fs::File::create(&log.0)
        .map_err(|e| CompileError::Media(format!("ffmpeg log file: {e}")))?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err_file))
        .spawn()
        .map_err(|e| CompileError::Media(format!("ffmpeg not found or failed to start: {e}")))?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CompileError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CompileError::Media(format!("ffmpeg wait failed: {e}")));
            }
        }
    };
    if !status.success() {
        let err = std::fs::read_to_string(&log.0).unwrap_or_default();
        return Err(CompileError::Unsupported(format!(
            "ffmpeg {} encode failed: {}",
            codec.label(),
            err.trim()
        )));
    }
    Ok(())
}

/// Convert any video supported by `ffmpeg` into `.rwp` v2 (H.264) or v3 (H.265/HEVC).
#[cfg(not(windows))]
pub fn convert_video_gpu(
    input: &Path,
    output: &Path,
    opts: &VideoEncodeOptions,
    cancel: &Arc<AtomicBool>,
    mut on_progress: impl FnMut(H264Progress),
) -> Result<VideoCompileResult, CompileError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CompileError::Cancelled);
    }
    let (sw, sh, src_fps) = probe_ffprobe(input)?;
    let (out_w, out_h) = match (opts.width, opts.height) {
        (Some(tw), Some(th)) => output_size_for(sw, sh, tw, th),
        _ => fit_even_size(sw, sh, 4096),
    };
    let target_fps = (src_fps.round() as u32).clamp(1, opts.max_fps.clamp(1, 240));
    let requested = opts.codec.unwrap_or_else(|| optimal_codec_for_size(out_w, out_h));

    let try_codec = |codec: GpuCodec, prog: &mut dyn FnMut(H264Progress)| -> Result<H264Summary, CompileError> {
        let tmp = TempFile(temp_mp4_path(output));
        run_ffmpeg_once(input, &tmp.0, out_w, out_h, target_fps, codec, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(CompileError::Cancelled);
        }
        match codec {
            GpuCodec::H264 => mp4_to_rwp2(&tmp.0, output, cancel, |p| prog(p)),
            GpuCodec::Hevc => mp4_to_rwp3(&tmp.0, output, cancel, |p| prog(p)),
        }
    };

    match try_codec(requested, &mut on_progress) {
        Ok(summary) => Ok(VideoCompileResult {
            codec: requested,
            width: out_w,
            height: out_h,
            note: None,
            summary,
        }),
        Err(CompileError::Cancelled) => Err(CompileError::Cancelled),
        Err(first_err) if requested == GpuCodec::Hevc && opts.allow_fallback => {
            let summary = try_codec(GpuCodec::H264, &mut on_progress)?;
            Ok(VideoCompileResult {
                codec: GpuCodec::H264,
                width: out_w,
                height: out_h,
                note: Some(format!("H.265 unavailable or rejected ({first_err}); fell back to H.264")),
                summary,
            })
        }
        Err(e) => Err(e),
    }
}
