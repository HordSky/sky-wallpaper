//! Nguồn khung hình bằng Windows Media Foundation (Source Reader).
//!
//! * chỉ chọn luồng video đầu tiên, tắt mọi luồng khác (không giải mã âm thanh);
//! * yêu cầu Source Reader xuất `MFVideoFormat_RGB32` (BGRX) — nếu Windows không
//!   có bộ giải mã cho codec của file thì báo lỗi ngay (`CompileError::Unsupported`);
//! * mỗi khung được chép sang bộ đệm BGRA top-down liên tục (xử lý cả stride âm).

use crate::convert::{convert_source, ConvertOptions, ConvertSummary, Progress};
use crate::error::CompileError;
use crate::source::{FrameRef, FrameSource, SourceInfo};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, IStream, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;

/// Mở nguồn khung hình từ đường dẫn thô: Shell mở tệp như API file thường (KHÔNG phân tích URL),
/// rồi Media Foundation đọc qua byte stream. Dùng chung cho mọi nơi mở video đầu vào.
pub(crate) unsafe fn source_reader_for_path(
    path: &Path,
    attrs: Option<&IMFAttributes>,
) -> windows::core::Result<IMFSourceReader> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let stream: IStream = SHCreateStreamOnFileEx(PCWSTR(wide.as_ptr()), 0 /* STGM_READ */, 0, false, None::<&IStream>)?;
    let bytes = MFCreateMFByteStreamOnStream(&stream)?;
    MFCreateSourceReaderFromByteStream(&bytes, attrs)
}

const FIRST_VIDEO: u32 = 0xFFFF_FFFC; // MF_SOURCE_READER_FIRST_VIDEO_STREAM
const ALL_STREAMS: u32 = 0xFFFF_FFFE; // MF_SOURCE_READER_ALL_STREAMS
const MEDIASOURCE: u32 = 0xFFFF_FFFF; // MF_SOURCE_READER_MEDIASOURCE

const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

/// Khởi tạo COM + Media Foundation cho vòng đời của đối tượng.
pub(crate) struct MfRuntime {
    com_inited: bool,
}

impl MfRuntime {
    pub(crate) fn new() -> Result<Self, CompileError> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_inited = if hr.is_ok() {
                true
            } else if hr.0 == RPC_E_CHANGED_MODE {
                false
            } else {
                return Err(CompileError::Media(format!("CoInitializeEx lỗi: {hr:?}")));
            };
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                if com_inited {
                    CoUninitialize();
                }
                return Err(CompileError::Media(format!(
                    "Không khởi tạo được Windows Media Foundation: {e}"
                )));
            }
            Ok(MfRuntime { com_inited })
        }
    }
}

impl Drop for MfRuntime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com_inited {
                CoUninitialize();
            }
        }
    }
}

pub struct MfSource {
    // Thứ tự khai báo = thứ tự hủy: reader phải hủy trước khi tắt MF.
    reader: IMFSourceReader,
    _rt: MfRuntime,
    info: SourceInfo,
    width: u32,
    height: u32,
    /// stride mặc định (có thể âm nếu ảnh bottom-up), dùng khi buffer không có IMF2DBuffer.
    default_stride: i32,
    buf: Vec<u8>,
}

fn fourcc_name(g: &GUID) -> String {
    let b = g.data1.to_le_bytes();
    if b.iter().all(|c| c.is_ascii_graphic()) {
        String::from_utf8_lossy(&b).into_owned()
    } else {
        format!("{{{:08X}-…}}", g.data1)
    }
}

pub(crate) fn hr_text(e: &windows::core::Error) -> String {
    format!("{} (0x{:08X})", e.message().trim(), e.code().0 as u32)
}

pub(crate) fn split_u64(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

impl MfSource {
    pub fn open(path: &Path) -> Result<Self, CompileError> {
        if !path.is_file() {
            return Err(CompileError::Io(format!("Không tìm thấy tệp: {}", path.display())));
        }
        let rt = MfRuntime::new()?;
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2).map_err(|e| CompileError::Media(hr_text(&e)))?;
            let attrs = attrs.ok_or_else(|| CompileError::Media("MFCreateAttributes thất bại".into()))?;
            // Cho phép Source Reader tự chuyển YUV -> RGB32.
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;

            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // Mở tệp bằng IStream của Shell: đọc đường dẫn thô như API file thường,
            // KHÔNG phân tích như URL nên tên có khoảng trắng/ký tự đặc biệt vẫn mở được.
            let stream: IStream = SHCreateStreamOnFileEx(PCWSTR(wide.as_ptr()), 0 /* STGM_READ */, 0, false, None::<&IStream>)
                .map_err(|e| CompileError::Io(format!("Không mở được tệp {}: {}", path.display(), hr_text(&e))))?;
            let bytes = MFCreateMFByteStreamOnStream(&stream).map_err(|e| CompileError::Media(hr_text(&e)))?;
            let reader = MFCreateSourceReaderFromByteStream(&bytes, &attrs).map_err(|e| {
                CompileError::Unsupported(format!(
                    "Windows không mở được tệp video này ({}). Hãy dùng MP4 H.264 hoặc HEVC.",
                    hr_text(&e)
                ))
            })?;

            // Chỉ giữ luồng video đầu tiên; mọi luồng khác (âm thanh...) bị tắt.
            reader
                .SetStreamSelection(ALL_STREAMS, false)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;
            let native = reader.GetNativeMediaType(FIRST_VIDEO, 0).map_err(|_| {
                CompileError::Unsupported("Tệp không có luồng video nào Windows đọc được".into())
            })?;
            reader
                .SetStreamSelection(FIRST_VIDEO, true)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;

            let codec = native
                .GetGUID(&MF_MT_SUBTYPE)
                .map(|g| fourcc_name(&g))
                .unwrap_or_else(|_| "không rõ".into());
            let native_fps = native.GetUINT64(&MF_MT_FRAME_RATE).ok().and_then(|v| {
                let (n, d) = split_u64(v);
                (d != 0 && n != 0).then(|| n as f64 / d as f64)
            });

            // Yêu cầu đầu ra RGB32. Nếu thiếu bộ giải mã (vd. HEVC chưa cài) sẽ lỗi ở đây.
            let want = MFCreateMediaType().map_err(|e| CompileError::Media(hr_text(&e)))?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;
            reader.SetCurrentMediaType(FIRST_VIDEO, None, &want).map_err(|e| {
                CompileError::Unsupported(format!(
                    "Codec {codec} không có bộ giải mã Windows Media Foundation trên máy này: {}",
                    hr_text(&e)
                ))
            })?;

            let cur = reader
                .GetCurrentMediaType(FIRST_VIDEO)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;
            let (width, height) = cur
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map(split_u64)
                .map_err(|e| CompileError::Media(hr_text(&e)))?;
            if width == 0 || height == 0 || width > 16384 || height > 16384 {
                return Err(CompileError::Unsupported(format!("Kích thước video lạ: {width}x{height}")));
            }
            let default_stride = cur
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|v| v as i32)
                .unwrap_or((width * 4) as i32);
            let fps = native_fps.or_else(|| {
                cur.GetUINT64(&MF_MT_FRAME_RATE).ok().and_then(|v| {
                    let (n, d) = split_u64(v);
                    (d != 0 && n != 0).then(|| n as f64 / d as f64)
                })
            });

            let duration_100ns = reader
                .GetPresentationAttribute(MEDIASOURCE, &MF_PD_DURATION)
                .ok()
                .and_then(|pv| u64::try_from(&pv).ok())
                .filter(|&d| d > 0);

            Ok(MfSource {
                reader,
                _rt: rt,
                info: SourceInfo { width, height, fps, duration_100ns, codec },
                width,
                height,
                default_stride,
                buf: vec![0u8; width as usize * height as usize * 4],
            })
        }
    }

    unsafe fn refresh_type(&mut self) -> Result<(), CompileError> {
        let cur = self
            .reader
            .GetCurrentMediaType(FIRST_VIDEO)
            .map_err(|e| CompileError::Media(hr_text(&e)))?;
        let (w, h) = cur
            .GetUINT64(&MF_MT_FRAME_SIZE)
            .map(split_u64)
            .map_err(|e| CompileError::Media(hr_text(&e)))?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(CompileError::Unsupported(format!("Kích thước video lạ: {w}x{h}")));
        }
        self.width = w;
        self.height = h;
        self.default_stride = cur
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|v| v as i32)
            .unwrap_or((w * 4) as i32);
        self.buf.resize(w as usize * h as usize * 4, 0);
        Ok(())
    }

    /// Chép mẫu sang `self.buf` (BGRA top-down, pitch = width*4).
    unsafe fn copy_sample(&mut self, sample: &IMFSample) -> Result<(), CompileError> {
        let (w, h) = (self.width as usize, self.height as usize);
        let row_bytes = w * 4;
        let buffer = sample
            .ConvertToContiguousBuffer()
            .map_err(|e| CompileError::Media(hr_text(&e)))?;

        if let Ok(b2d) = buffer.cast::<IMF2DBuffer>() {
            let mut scan0: *mut u8 = std::ptr::null_mut();
            let mut pitch: i32 = 0;
            b2d.Lock2D(&mut scan0, &mut pitch).map_err(|e| CompileError::Media(hr_text(&e)))?;
            let ok = !scan0.is_null() && pitch.unsigned_abs() as usize >= row_bytes;
            if ok {
                for y in 0..h {
                    let src = scan0.offset(y as isize * pitch as isize);
                    std::ptr::copy_nonoverlapping(src, self.buf.as_mut_ptr().add(y * row_bytes), row_bytes);
                }
            }
            let _ = b2d.Unlock2D();
            if !ok {
                return Err(CompileError::Media("Bộ đệm khung hình có pitch không hợp lệ".into()));
            }
            return Ok(());
        }

        // Dự phòng: buffer phẳng.
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        buffer
            .Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
            .map_err(|e| CompileError::Media(hr_text(&e)))?;
        let stride = self.default_stride.unsigned_abs() as usize;
        let bottom_up = self.default_stride < 0;
        let ok = !ptr.is_null() && stride >= row_bytes && cur_len as usize >= stride * (h - 1) + row_bytes;
        if ok {
            for y in 0..h {
                let sy = if bottom_up { h - 1 - y } else { y };
                std::ptr::copy_nonoverlapping(
                    ptr.add(sy * stride),
                    self.buf.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
        }
        let _ = buffer.Unlock();
        if ok {
            Ok(())
        } else {
            Err(CompileError::Media("Bộ đệm khung hình ngắn hơn dự kiến".into()))
        }
    }
}

impl FrameSource for MfSource {
    fn info(&self) -> &SourceInfo {
        &self.info
    }

    fn next_frame(&mut self) -> Result<Option<FrameRef<'_>>, CompileError> {
        unsafe {
            loop {
                let mut flags: u32 = 0;
                let mut ts: i64 = 0;
                let mut sample: Option<IMFSample> = None;
                self.reader
                    .ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample))
                    .map_err(|e| CompileError::Media(hr_text(&e)))?;

                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(CompileError::Media("Source Reader báo lỗi khi đọc video".into()));
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    self.refresh_type()?;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 && sample.is_none() {
                    return Ok(None);
                }
                if let Some(s) = sample {
                    self.copy_sample(&s)?;
                    return Ok(Some(FrameRef {
                        bgra: &self.buf,
                        width: self.width,
                        height: self.height,
                        timestamp_100ns: Some(ts),
                    }));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
                // STREAMTICK / không có mẫu: đọc tiếp.
            }
        }
    }
}

/// Thông tin tóm tắt của video (dùng để kiểm tra nhanh trước khi chuyển đổi).
pub fn probe_video(path: &Path) -> Result<SourceInfo, CompileError> {
    Ok(MfSource::open(path)?.info.clone())
}

/// Chuyển `input` (MP4 H.264/HEVC...) sang `output` (.rwp). Chạy trên luồng gọi;
/// UI nên gọi hàm này từ một luồng nền và truyền `cancel` cho nút Hủy.
pub fn convert_video(
    input: &Path,
    output: &Path,
    opts: &ConvertOptions,
    cancel: &Arc<AtomicBool>,
    on_progress: impl FnMut(Progress),
) -> Result<ConvertSummary, CompileError> {
    let mut src = MfSource::open(input)?;
    convert_source(&mut src, output, opts, cancel, on_progress)
}
