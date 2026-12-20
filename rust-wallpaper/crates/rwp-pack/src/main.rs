//! rwp-pack: thử đường chuyển đổi sang `.rwp` v2 (H.264) / v3 (H.265) và kiểm tra tệp.
//!
//!   rwp-pack pack <video vào> <ra.rwp> [720p|1080p|2k|4k|native|WxH] [auto|h264|hevc]   (Windows)
//!       Mã hóa bằng Media Foundation (GPU) rồi đổi sang v2 hoặc v3. Mặc định: 1080p, auto (H.264).
//!       `native` giữ kích thước gốc của video nguồn (tối đa 4096). Hai tùy chọn đặt theo thứ tự tùy ý.
//!   rwp-pack mp4  <vao.mp4> <ra.rwp>    chỉ đổi mp4 H.264 đã đạt yêu cầu (không dùng Media Foundation)
//!   rwp-pack hevc <vao.mp4> <ra.rwp>    chỉ đổi mp4 H.265/HEVC đã đạt yêu cầu (không dùng Media Foundation)
//!   rwp-pack info <tep.rwp>             đọc và kiểm tra toàn bộ tệp .rwp v2/v3
//!   rwp-pack annexb <tep.rwp> <ra.h264|ra.hevc>   xuất luồng thô để ffmpeg tạo bảng đối chiếu
//!
//! Mỗi lần chạy ghi báo cáo vào `<tệp ra>.txt` (hoặc `<tệp vào>.txt` với `info`) để dán lại khi cần.

use rwp_common::v2::{self, Reader};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

fn info(path: &Path) -> Result<String, String> {
    let t = Instant::now();
    let mut r = Reader::open(path).map_err(|e| e.to_string())?;
    let h = r.header.clone();
    let hevc = h.is_hevc();
    let mut buf = Vec::new();
    let (mut n, mut idr, mut bytes) = (0u32, 0u32, 0u64);
    while let Some((_, is_idr)) = r.read_next(&mut buf).map_err(|e| e.to_string())? {
        let nals = v2::split_nals(&buf).map_err(|e| e.to_string())?;
        let all_slices = nals.iter().all(|x| {
            if hevc {
                rwp_hevc::is_vcl((x[0] >> 1) & 0x3F)
            } else {
                matches!(x[0] & 31, 1 | 5)
            }
        });
        if !all_slices {
            return Err(format!("khung {n} chứa NAL không phải slice"));
        }
        n += 1;
        idr += u32::from(is_idr);
        bytes += buf.len() as u64;
    }
    let secs = h.duration_secs();
    let mbs = if secs > 0.0 { h.file_size() as f64 / secs / 1e6 } else { 0.0 };
    let params = if hevc {
        format!("VPS {} byte, SPS {} byte, PPS {} byte", h.vps.len(), h.sps.len(), h.pps.len())
    } else {
        format!("SPS {} byte, PPS {} byte", h.sps.len(), h.pps.len())
    };
    Ok(format!(
        "{}: {}, hiển thị {}x{} (mã hóa {}x{}), {:.3} FPS, {} khung ({:.1} giây), {} IDR\n\
         khung lớn nhất {} byte, dữ liệu {:.1} MB, file {:.1} MB\n\
         bitrate trung bình {:.1} Mbps ({:.2} MB/giây đọc đĩa)\n\
         {}, BT.709 dải giới hạn\n\
         đọc tuần tự toàn bộ {} khung ({} byte) trong {:.2} giây: ĐẠT",
        path.display(),
        if hevc { "v3 H.265" } else { "v2 H.264" },
        h.width,
        h.height,
        h.coded_width,
        h.coded_height,
        h.fps(),
        h.frame_count,
        secs,
        idr,
        h.max_frame_size,
        bytes as f64 / 1e6,
        h.file_size() as f64 / 1e6,
        mbs * 8.0,
        mbs,
        params,
        n,
        bytes,
        t.elapsed().as_secs_f64()
    ))
}

/// Ghép lại luồng Annex B (tham số trước mỗi IDR, rồi các slice) đúng như nội dung tệp `.rwp`.
fn annexb(input: &Path, output: &Path) -> Result<u32, String> {
    const START: [u8; 4] = [0, 0, 0, 1];
    let mut r = Reader::open(input).map_err(|e| e.to_string())?;
    let h = r.header.clone();
    let (mut buf, mut out, mut n) = (Vec::new(), Vec::new(), 0u32);
    while let Some((_, idr)) = r.read_next(&mut buf).map_err(|e| e.to_string())? {
        if idr {
            for ps in [&h.vps, &h.sps, &h.pps].into_iter().filter(|p| !p.is_empty()) {
                out.extend_from_slice(&START);
                out.extend_from_slice(ps);
            }
        }
        for nal in v2::split_nals(&buf).map_err(|e| e.to_string())? {
            out.extend_from_slice(&START);
            out.extend_from_slice(nal);
        }
        n += 1;
    }
    std::fs::write(output, out).map_err(|e| e.to_string())?;
    Ok(n)
}

fn summary(s: &rwp_compiler::H264Summary, secs: f64) -> String {
    format!(
        "OK: {} khung, {:.3} FPS, {} IDR, khung lớn nhất {} byte, file {:.1} MB, mất {secs:.1} giây",
        s.frame_count,
        s.fps,
        s.idr,
        s.max_frame,
        s.bytes as f64 / 1e6
    )
}

/// Codec chọn trên dòng lệnh (kiểu thuần, để phân tích và test trên mọi nền tảng).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodecArg {
    Auto,
    H264,
    Hevc,
}

/// Các tùy chọn sau `<ra.rwp>` của lệnh `pack`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PackSpec {
    /// `None` = giữ kích thước gốc của video nguồn.
    size: Option<(u32, u32)>,
    codec: CodecArg,
}

fn parse_size(t: &str) -> Option<Option<(u32, u32)>> {
    match t {
        "720p" => Some(Some((1280, 720))),
        "1080p" => Some(Some((1920, 1080))),
        "2k" | "1440p" => Some(Some((2560, 1440))),
        "4k" | "2160p" => Some(Some((3840, 2160))),
        "native" | "goc" => Some(None),
        _ => {
            let (w, h) = t.split_once('x')?;
            let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
            ((128..=4096).contains(&w) && (128..=4096).contains(&h)).then_some(Some((w, h)))
        }
    }
}

fn parse_pack_spec(opts: &[String]) -> Result<PackSpec, String> {
    let mut spec = PackSpec { size: Some((1920, 1080)), codec: CodecArg::Auto };
    let (mut got_size, mut got_codec) = (false, false);
    for o in opts {
        let t = o.to_lowercase();
        let codec = match t.as_str() {
            "auto" => Some(CodecArg::Auto),
            "h264" | "avc" => Some(CodecArg::H264),
            "hevc" | "h265" => Some(CodecArg::Hevc),
            _ => None,
        };
        if let Some(c) = codec {
            if std::mem::replace(&mut got_codec, true) {
                return Err("chỉ được chọn codec một lần".into());
            }
            spec.codec = c;
        } else if let Some(sz) = parse_size(&t) {
            if std::mem::replace(&mut got_size, true) {
                return Err("chỉ được chọn độ phân giải một lần".into());
            }
            spec.size = sz;
        } else {
            return Err(format!("không hiểu tùy chọn \"{o}\" (độ phân giải: 720p 1080p 2k 4k native WxH; codec: auto h264 hevc)"));
        }
    }
    Ok(spec)
}

#[cfg(windows)]
fn pack(i: &str, o: &str, opts: &[String], cancel: &Arc<AtomicBool>, t: Instant) -> String {
    use rwp_compiler::{GpuCodec, VideoEncodeOptions};
    let spec = match parse_pack_spec(opts) {
        Ok(s) => s,
        Err(e) => return format!("LỖI: {e}"),
    };
    let encode = VideoEncodeOptions {
        width: spec.size.map(|s| s.0),
        height: spec.size.map(|s| s.1),
        max_fps: 60,
        codec: match spec.codec {
            CodecArg::Auto => None,
            CodecArg::H264 => Some(GpuCodec::H264),
            CodecArg::Hevc => Some(GpuCodec::Hevc),
        },
        allow_fallback: true,
    };
    println!("Đang mã hóa và chuyển đổi, chờ một chút...");
    let r = rwp_compiler::convert_video_gpu(i.as_ref(), o.as_ref(), &encode, cancel, |p| {
        print!("\r  {:.0}%   ", p.progress_percent);
    });
    println!();
    let mut text = match r {
        Ok(r) => {
            let mut s = format!("Định dạng: {} {}x{}\n", r.codec.label(), r.width, r.height);
            if let Some(n) = &r.note {
                s.push_str(&format!("Ghi chú: {n}\n"));
            }
            s.push_str(&summary(&r.summary, t.elapsed().as_secs_f64()));
            s
        }
        Err(e) => format!("LỖI: {e}"),
    };
    if !text.contains("LỖI") {
        text.push('\n');
        text.push_str(&info(Path::new(o)).unwrap_or_else(|e| format!("KIỂM TRA LẠI THẤT BẠI: {e}")));
    }
    text
}

fn run(args: &[String]) -> (String, Option<String>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let t = Instant::now();
    let report = |r: Result<rwp_compiler::H264Summary, rwp_compiler::CompileError>| match r {
        Ok(s) => summary(&s, t.elapsed().as_secs_f64()),
        Err(e) => format!("LỖI: {e}"),
    };
    let log_for = |p: &str| Path::new(p).with_extension("txt").to_string_lossy().into_owned();
    let verify = |mut text: String, o: &str| {
        if !text.starts_with("LỖI") {
            text.push('\n');
            text.push_str(&info(Path::new(o)).unwrap_or_else(|e| format!("KIỂM TRA LẠI THẤT BẠI: {e}")));
        }
        (text, Some(log_for(o)))
    };
    match (args.get(1).map(String::as_str), args.get(2), args.get(3)) {
        #[cfg(windows)]
        (Some("pack"), Some(i), Some(o)) => (pack(i, o, args.get(4..).unwrap_or(&[]), &cancel, t), Some(log_for(o))),
        (Some("mp4"), Some(i), Some(o)) => {
            verify(report(rwp_compiler::mp4_to_rwp2(i.as_ref(), o.as_ref(), &cancel, |_| {})), o)
        }
        (Some("hevc"), Some(i), Some(o)) => {
            verify(report(rwp_compiler::mp4_to_rwp3(i.as_ref(), o.as_ref(), &cancel, |_| {})), o)
        }
        (Some("annexb"), Some(i), Some(o)) => (
            match annexb(i.as_ref(), o.as_ref()) {
                Ok(n) => format!("OK: đã xuất {n} khung ra {o}"),
                Err(e) => format!("LỖI: {e}"),
            },
            None,
        ),
        (Some("info"), Some(i), None) => {
            (info(Path::new(i)).unwrap_or_else(|e| format!("LỖI: {e}")), Some(log_for(i)))
        }
        _ => (
            "Cách dùng:\n  rwp-pack pack <video vào> <ra.rwp> [720p|1080p|2k|4k|native|WxH] [auto|h264|hevc]   (Windows)\n  rwp-pack mp4 <vao.mp4> <ra.rwp>    (mp4 H.264 -> v2)\n  rwp-pack hevc <vao.mp4> <ra.rwp>   (mp4 H.265 -> v3)\n  rwp-pack info <tep.rwp>\n  rwp-pack annexb <tep.rwp> <ra.h264|ra.hevc>"
                .to_string(),
            None,
        ),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (text, log) = run(&args);
    println!("{text}");
    if let Some(path) = log {
        let _ = std::fs::write(path, &text);
    }
}

#[cfg(test)]
mod tests;
