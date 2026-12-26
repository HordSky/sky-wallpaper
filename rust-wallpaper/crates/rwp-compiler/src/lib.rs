//! Chuyển video sang `.rwp`.
//!
//! * `bc1`      – bộ nén BC1/DXT1 thuần Rust (rayon)
//! * `resize`   – co giãn/cắt về 16:9
//! * `convert`  – pipeline đọc → co giãn → nén → ghi `.rwp`, có tiến độ + hủy
//! * `h264`     – mp4 H.264 (từ bộ mã hóa Media Foundation) -> `.rwp` v2, thuần Rust
//! * `mf`       – nguồn khung hình bằng Windows Media Foundation (chỉ Windows)
//! * `mf_h264`  – mã hóa video bất kỳ sang mp4 H.264 bằng Media Foundation rồi gọi `h264` (chỉ Windows)

pub mod bc1;
pub mod convert;
pub mod error;
pub mod fallback;
pub mod h264;
pub mod hevc;
pub mod resize;
pub mod source;

#[cfg(windows)]
pub mod mf;
#[cfg(windows)]
pub mod mf_h264;
#[cfg(not(windows))]
pub mod ffmpeg;

pub use convert::{convert_source, part_path, ConvertOptions, ConvertSummary, Progress};
pub use error::CompileError;
pub use h264::{mp4_to_rwp2, H264Progress, H264Summary};
pub use hevc::mp4_to_rwp3;
pub use source::{fit_even_size, FrameRef, FrameSource, SourceInfo};

#[cfg(windows)]
pub use mf::{convert_video, probe_video};
#[cfg(windows)]
pub use mf_h264::{
    convert_video_gpu, convert_video_h264, estimated_bytes_per_sec, optimal_codec_for_size, GpuCodec,
    VideoCompileResult, VideoEncodeOptions,
};
#[cfg(not(windows))]
pub use ffmpeg::{
    convert_video_gpu, estimated_bytes_per_sec, optimal_codec_for_size, probe_ffprobe, GpuCodec,
    VideoCompileResult, VideoEncodeOptions,
};
