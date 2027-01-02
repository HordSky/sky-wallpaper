//! Định dạng `.rwp` v2 (H.264) và v3 (H.265/HEVC): luồng nén đã kiểm tra, player tự giải mã bằng GPU (DXVA).
//!
//! ```text
//! offset 0       : header, đúng 4096 byte (little-endian)
//!     0..4    magic            = "RWP2"
//!     4..8    version          = 2 (H.264) hoặc 3 (H.265/HEVC)
//!     8..12   coded_width      (mã hóa: chia hết cho 16 với v2, chia hết cho 8 với v3)
//!     12..16  coded_height     (mã hóa: chia hết cho 16 với v2, chia hết cho 8 với v3)
//!     16..20  width            (hiển thị, <= coded)
//!     20..24  height           (hiển thị, <= coded)
//!     24..28  fps_num
//!     28..32  fps_den
//!     32..36  frame_count
//!     36..40  max_frame_size   (byte, khung lớn nhất, để player cấp bộ đệm)
//!     40..48  data_size        (tổng byte các khung, liền nhau từ offset 4096)
//!     48..56  index_offset     (bội của 4096, ngay sau dữ liệu)
//!     56..60  sps_len          (<= 1024)
//!     60..64  pps_len          (<= 1024)
//!     64      color_matrix     (1 = BT.709)
//!     65      color_range      (0 = giới hạn 16..235)
//!     66..68  để trống (0)
//!     68..72  vps_len          (0 với v2 H.264; 1..=1024 với v3 HEVC)
//!     72..256 để trống (0)
//!     256..   SPS (không có start code)
//!     1280..  PPS (không có start code)
//!     2304..  VPS (chỉ dùng cho v3 HEVC, không có start code)
//! offset 4096    : khung 0, khung 1, ... nằm liền nhau (đọc tuần tự)
//!                  mỗi khung = lặp [u32 độ dài][NAL slice]
//! index_offset   : frame_count mục, mỗi mục 16 byte:
//!                  offset u64 (từ đầu file), size u32, flags u32 (bit 0 = IDR)
//! ```
//!
//! Dữ liệu đưa vào là không tin cậy: mọi kích thước, offset, phép cộng đều được kiểm tra.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const MAGIC_V2: [u8; 4] = *b"RWP2";
pub const VERSION_V2: u32 = 2;
pub const VERSION_V3: u32 = 3;
pub const HEADER_SIZE_V2: usize = 4096;
pub const ENTRY_SIZE: usize = 16;
/// Bộ đệm đọc tuần tự nhỏ để tiết kiệm RAM cho `rwp-player` (Windows đã có cache file ở kernel).
pub const READ_BUFFER: usize = 16 * 1024;
/// Bộ đệm ghi lớn hơn để chuyển đổi video nhanh.
pub const WRITE_BUFFER: usize = 512 * 1024;
pub const MAX_PARAM_SET: usize = 1024;
pub const MAX_FRAME_SIZE: u32 = 8 << 20;
pub const MAX_FRAMES: u32 = 1 << 20;
pub const FLAG_IDR: u32 = 1;
pub const COLOR_BT709: u8 = 1;
pub const RANGE_LIMITED: u8 = 0;

const SPS_AT: usize = 256;
const PPS_AT: usize = 1280;
const VPS_AT: usize = 2304;

/// Loại file `.rwp`/`.rwps` theo chữ ký và phiên bản.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    V1Bc1,
    V2H264,
    V3Hevc,
    V4Rwps,
}

/// Đọc chữ ký (và phiên bản với RWP2) để biết đây là v1 (BC1), v2 (H.264), v3 (HEVC) hay v4 (.rwps scene).
pub fn detect(path: &Path) -> Result<Kind, V2Error> {
    let mut f = File::open(path).map_err(|e| V2Error::Io(e.to_string()))?;
    let mut m = [0u8; 4];
    f.read_exact(&mut m).map_err(|_| V2Error::TooShort)?;
    match &m {
        b"RWP1" => Ok(Kind::V1Bc1),
        b"RWPS" => Ok(Kind::V4Rwps),
        b"RWP2" => {
            let mut v = [0u8; 4];
            f.read_exact(&mut v).map_err(|_| V2Error::TooShort)?;
            match u32::from_le_bytes(v) {
                VERSION_V2 => Ok(Kind::V2H264),
                VERSION_V3 => Ok(Kind::V3Hevc),
                other => Err(V2Error::UnsupportedVersion(other)),
            }
        }
        _ => Err(V2Error::BadMagic),
    }
}

/// Đọc và kiểm tra header của một tệp v2 (chỉ đọc 4096 byte đầu), kèm kiểm tra tệp không bị cắt cụt.
pub fn read_header(path: &Path) -> Result<HeaderV2, V2Error> {
    let mut f = File::open(path)?;
    let actual = f.metadata()?.len();
    let mut hb = [0u8; HEADER_SIZE_V2];
    f.read_exact(&mut hb).map_err(|_| V2Error::TooShort)?;
    let h = HeaderV2::decode(&hb)?;
    if actual < h.file_size() {
        return Err(V2Error::Truncated { expected: h.file_size(), actual });
    }
    Ok(h)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum V2Error {
    Io(String),
    TooShort,
    BadMagic,
    UnsupportedVersion(u32),
    BadDimensions,
    BadFps,
    BadParamSet,
    BadColor,
    EmptyFile,
    TooManyFrames,
    BadIndex(&'static str),
    Truncated { expected: u64, actual: u64 },
    BadFrame(&'static str),
    CountMismatch { expected: u32, actual: u32 },
}

impl std::fmt::Display for V2Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            V2Error::Io(e) => write!(f, "Không đọc/ghi được tệp: {e}"),
            V2Error::TooShort => write!(f, "Tệp .rwp quá ngắn (hỏng header)"),
            V2Error::BadMagic => write!(f, "Không phải tệp .rwp hợp lệ (sai chữ ký)"),
            V2Error::UnsupportedVersion(v) => write!(f, "Phiên bản .rwp {v} chưa được hỗ trợ"),
            V2Error::BadDimensions => write!(f, "Kích thước video không hợp lệ"),
            V2Error::BadFps => write!(f, "FPS không hợp lệ"),
            V2Error::BadParamSet => write!(f, "SPS/PPS trong header không hợp lệ"),
            V2Error::BadColor => write!(f, "Chỉ hỗ trợ BT.709 dải giới hạn"),
            V2Error::EmptyFile => write!(f, "Tệp .rwp không có khung hình nào"),
            V2Error::TooManyFrames => write!(f, "Quá nhiều khung hình"),
            V2Error::BadIndex(why) => write!(f, "Bảng chỉ mục hỏng: {why}"),
            V2Error::Truncated { expected, actual } => write!(
                f,
                "Tệp .rwp bị cắt cụt (cần {expected} byte, chỉ có {actual} byte)"
            ),
            V2Error::BadFrame(why) => write!(f, "Khung hình hỏng: {why}"),
            V2Error::CountMismatch { expected, actual } => {
                write!(f, "Số khung ghi ({actual}) khác số khung khai báo ({expected})")
            }
        }
    }
}

impl std::error::Error for V2Error {}

impl From<std::io::Error> for V2Error {
    fn from(e: std::io::Error) -> Self {
        V2Error::Io(e.to_string())
    }
}

/// Thông tin video, dùng khi ghi và khi đọc lại.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderV2 {
    pub version: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frame_count: u32,
    pub max_frame_size: u32,
    pub data_size: u64,
    pub index_offset: u64,
    pub color_matrix: u8,
    pub color_range: u8,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub vps: Vec<u8>,
}

#[inline]
fn align4k(v: u64) -> Option<u64> {
    v.checked_add(4095).map(|x| x / 4096 * 4096)
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn u64_at(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}

impl HeaderV2 {
    /// FPS làm tròn (để hiển thị và chọn nhịp).
    pub fn fps(&self) -> f64 {
        f64::from(self.fps_num) / f64::from(self.fps_den.max(1))
    }

    pub fn duration_secs(&self) -> f64 {
        f64::from(self.frame_count) / self.fps().max(0.001)
    }

    /// FPS làm tròn thành số nguyên (>= 1), để tính nhịp phát.
    pub fn fps_rounded(&self) -> u32 {
        (self.fps().round() as u32).max(1)
    }

    /// Tổng dung lượng file khi đầy đủ.
    pub fn file_size(&self) -> u64 {
        self.index_offset + u64::from(self.frame_count) * ENTRY_SIZE as u64
    }

    pub fn is_hevc(&self) -> bool {
        self.version == VERSION_V3
    }

    pub fn validate(&self) -> Result<(), V2Error> {
        let (align, max_diff) = match self.version {
            VERSION_V2 => (16u32, 16u32),
            VERSION_V3 => (8u32, 64u32),
            v => return Err(V2Error::UnsupportedVersion(v)),
        };
        let ok_dim = |c: u32, d: u32| c != 0 && c % align == 0 && c <= 8192 && d != 0 && d <= c && c - d < max_diff;
        if !ok_dim(self.coded_width, self.width) || !ok_dim(self.coded_height, self.height) {
            return Err(V2Error::BadDimensions);
        }
        if self.fps_num == 0 || self.fps_den == 0 || self.fps_num / self.fps_den > 240 {
            return Err(V2Error::BadFps);
        }
        if self.sps.is_empty()
            || self.pps.is_empty()
            || self.sps.len() > MAX_PARAM_SET
            || self.pps.len() > MAX_PARAM_SET
            || self.vps.len() > MAX_PARAM_SET
        {
            return Err(V2Error::BadParamSet);
        }
        if self.version == VERSION_V2 {
            if !self.vps.is_empty() || self.sps[0] & 31 != 7 || self.pps[0] & 31 != 8 {
                return Err(V2Error::BadParamSet);
            }
        } else {
            let valid_hevc_nal = |nal: &[u8], kind: u8| {
                nal.len() >= 2 && (nal[0] & 0x80 == 0) && ((nal[0] >> 1) & 63 == kind)
            };
            if !valid_hevc_nal(&self.vps, 32)
                || !valid_hevc_nal(&self.sps, 33)
                || !valid_hevc_nal(&self.pps, 34)
            {
                return Err(V2Error::BadParamSet);
            }
        }
        if self.color_matrix != COLOR_BT709 || self.color_range != RANGE_LIMITED {
            return Err(V2Error::BadColor);
        }
        if self.frame_count == 0 {
            return Err(V2Error::EmptyFile);
        }
        if self.frame_count > MAX_FRAMES {
            return Err(V2Error::TooManyFrames);
        }
        if self.max_frame_size == 0 || self.max_frame_size > MAX_FRAME_SIZE {
            return Err(V2Error::BadIndex("max_frame_size sai"));
        }
        // Dữ liệu tối thiểu mỗi khung là 5 byte (độ dài + 1 byte NAL).
        let min = u64::from(self.frame_count) * 5;
        let max = u64::from(self.frame_count) * u64::from(self.max_frame_size);
        if self.data_size < min || self.data_size > max {
            return Err(V2Error::BadIndex("data_size ngoài khoảng hợp lý"));
        }
        let end = (HEADER_SIZE_V2 as u64)
            .checked_add(self.data_size)
            .ok_or(V2Error::BadIndex("data_size tràn số"))?;
        if Some(self.index_offset) != align4k(end) {
            return Err(V2Error::BadIndex("index_offset không khớp data_size"));
        }
        Ok(())
    }

    /// Mã hóa thành đúng 4096 byte.
    pub fn encode(&self) -> Result<Vec<u8>, V2Error> {
        self.validate()?;
        let mut o = vec![0u8; HEADER_SIZE_V2];
        o[0..4].copy_from_slice(&MAGIC_V2);
        let w32 = |o: &mut [u8], at: usize, v: u32| o[at..at + 4].copy_from_slice(&v.to_le_bytes());
        w32(&mut o, 4, self.version);
        w32(&mut o, 8, self.coded_width);
        w32(&mut o, 12, self.coded_height);
        w32(&mut o, 16, self.width);
        w32(&mut o, 20, self.height);
        w32(&mut o, 24, self.fps_num);
        w32(&mut o, 28, self.fps_den);
        w32(&mut o, 32, self.frame_count);
        w32(&mut o, 36, self.max_frame_size);
        o[40..48].copy_from_slice(&self.data_size.to_le_bytes());
        o[48..56].copy_from_slice(&self.index_offset.to_le_bytes());
        w32(&mut o, 56, self.sps.len() as u32);
        w32(&mut o, 60, self.pps.len() as u32);
        o[64] = self.color_matrix;
        o[65] = self.color_range;
        w32(&mut o, 68, self.vps.len() as u32);
        o[SPS_AT..SPS_AT + self.sps.len()].copy_from_slice(&self.sps);
        o[PPS_AT..PPS_AT + self.pps.len()].copy_from_slice(&self.pps);
        if !self.vps.is_empty() {
            o[VPS_AT..VPS_AT + self.vps.len()].copy_from_slice(&self.vps);
        }
        Ok(o)
    }

    /// Giải mã và kiểm tra từ header 4096 byte.
    pub fn decode(b: &[u8]) -> Result<Self, V2Error> {
        if b.len() < HEADER_SIZE_V2 {
            return Err(V2Error::TooShort);
        }
        if b[0..4] != MAGIC_V2 {
            return Err(V2Error::BadMagic);
        }
        let ver = u32_at(b, 4);
        if ver != VERSION_V2 && ver != VERSION_V3 {
            return Err(V2Error::UnsupportedVersion(ver));
        }
        let sps_len = u32_at(b, 56) as usize;
        let pps_len = u32_at(b, 60) as usize;
        let vps_len = if ver == VERSION_V3 { u32_at(b, 68) as usize } else { 0 };
        if sps_len == 0
            || sps_len > MAX_PARAM_SET
            || pps_len == 0
            || pps_len > MAX_PARAM_SET
            || (ver == VERSION_V3 && (vps_len == 0 || vps_len > MAX_PARAM_SET))
        {
            return Err(V2Error::BadParamSet);
        }
        let h = HeaderV2 {
            version: ver,
            coded_width: u32_at(b, 8),
            coded_height: u32_at(b, 12),
            width: u32_at(b, 16),
            height: u32_at(b, 20),
            fps_num: u32_at(b, 24),
            fps_den: u32_at(b, 28),
            frame_count: u32_at(b, 32),
            max_frame_size: u32_at(b, 36),
            data_size: u64_at(b, 40),
            index_offset: u64_at(b, 48),
            color_matrix: b[64],
            color_range: b[65],
            sps: b[SPS_AT..SPS_AT + sps_len].to_vec(),
            pps: b[PPS_AT..PPS_AT + pps_len].to_vec(),
            vps: if vps_len > 0 { b[VPS_AT..VPS_AT + vps_len].to_vec() } else { Vec::new() },
        };
        h.validate()?;
        Ok(h)
    }
}

/// Một mục trong bảng chỉ mục.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub offset: u64,
    pub size: u32,
    pub flags: u32,
}

impl Entry {
    pub fn is_idr(&self) -> bool {
        self.flags & FLAG_IDR != 0
    }
}

/// Đường nhanh cho khung chỉ có một NAL (trả về `None` nếu khung có từ hai NAL trở lên).
#[inline]
pub fn single_nal(frame: &[u8]) -> Result<Option<&[u8]>, V2Error> {
    let head = frame.get(..4).ok_or(V2Error::BadFrame("thiếu độ dài NAL"))?;
    let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if len == 0 {
        return Err(V2Error::BadFrame("NAL rỗng"));
    }
    let end = 4usize.checked_add(len).ok_or(V2Error::BadFrame("độ dài NAL tràn số"))?;
    let nal = frame.get(4..end).ok_or(V2Error::BadFrame("NAL dài hơn khung"))?;
    if end == frame.len() {
        Ok(Some(nal))
    } else {
        Ok(None)
    }
}

/// Tách một khung thành các NAL vào `out` (tái sử dụng `Vec`). Không tin cậy dữ liệu: có kiểm tra biên.
pub fn split_nals_into<'a>(frame: &'a [u8], out: &mut Vec<&'a [u8]>) -> Result<(), V2Error> {
    out.clear();
    let mut rest = frame;
    while !rest.is_empty() {
        let head = rest.get(..4).ok_or(V2Error::BadFrame("thiếu độ dài NAL"))?;
        let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if len == 0 {
            return Err(V2Error::BadFrame("NAL rỗng"));
        }
        let end = 4usize.checked_add(len).ok_or(V2Error::BadFrame("độ dài NAL tràn số"))?;
        out.push(rest.get(4..end).ok_or(V2Error::BadFrame("NAL dài hơn khung"))?);
        rest = &rest[end..];
    }
    if out.is_empty() {
        return Err(V2Error::BadFrame("khung không có NAL"));
    }
    Ok(())
}

/// Tách một khung thành các NAL (bỏ phần độ dài). Không tin cậy dữ liệu: có kiểm tra biên.
pub fn split_nals(frame: &[u8]) -> Result<Vec<&[u8]>, V2Error> {
    let mut out = Vec::new();
    split_nals_into(frame, &mut out)?;
    Ok(out)
}

/// Gộp các NAL slice thành một khung (độ dài + NAL).
pub fn join_nals(nals: &[&[u8]]) -> Vec<u8> {
    let mut v = Vec::with_capacity(nals.iter().map(|n| n.len() + 4).sum());
    for n in nals {
        v.extend_from_slice(&(n.len() as u32).to_le_bytes());
        v.extend_from_slice(n);
    }
    v
}

// ---------------------------------------------------------------------------
// Ghi
// ---------------------------------------------------------------------------

/// Thông tin cố định của video khi bắt đầu ghi.
#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub version: u32,
    pub coded_width: u32,
    pub coded_height: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub vps: Vec<u8>,
}

/// Ghi tuần tự từng khung; `finish` ghi bảng chỉ mục rồi header.
pub struct Writer {
    out: BufWriter<File>,
    info: VideoInfo,
    entries: Vec<Entry>,
    pos: u64,
    max_frame: u32,
}

impl Writer {
    pub fn create(path: &Path, info: VideoInfo) -> Result<Self, V2Error> {
        let mut f = File::create(path)?;
        f.write_all(&vec![0u8; HEADER_SIZE_V2])?; // chỗ giữ header, ghi lại ở finish
        Ok(Writer {
            out: BufWriter::with_capacity(WRITE_BUFFER, f),
            info,
            entries: Vec::new(),
            pos: HEADER_SIZE_V2 as u64,
            max_frame: 0,
        })
    }

    /// Thêm một khung đã ở dạng [u32 độ dài][NAL]... (xem `join_nals`).
    pub fn add_frame(&mut self, payload: &[u8], idr: bool) -> Result<(), V2Error> {
        if self.entries.len() as u32 >= MAX_FRAMES {
            return Err(V2Error::TooManyFrames);
        }
        if payload.is_empty() || payload.len() > MAX_FRAME_SIZE as usize {
            return Err(V2Error::BadFrame("kích thước khung ngoài giới hạn"));
        }
        split_nals(payload)?; // từ chối khung sai cấu trúc ngay khi ghi
        let size = payload.len() as u32;
        self.out.write_all(payload)?;
        self.entries.push(Entry { offset: self.pos, size, flags: if idr { FLAG_IDR } else { 0 } });
        self.pos += u64::from(size);
        self.max_frame = self.max_frame.max(size);
        Ok(())
    }

    /// Hoàn tất: trả về header đã ghi.
    pub fn finish(mut self) -> Result<HeaderV2, V2Error> {
        if self.entries.is_empty() {
            return Err(V2Error::EmptyFile);
        }
        if !self.entries[0].is_idr() {
            return Err(V2Error::BadIndex("khung đầu không phải IDR"));
        }
        let data_size = self.pos - HEADER_SIZE_V2 as u64;
        let index_offset = align4k(self.pos).ok_or(V2Error::BadIndex("tràn số"))?;
        let pad = (index_offset - self.pos) as usize;
        self.out.write_all(&vec![0u8; pad])?;
        let mut idx = Vec::with_capacity(self.entries.len() * ENTRY_SIZE);
        for e in &self.entries {
            idx.extend_from_slice(&e.offset.to_le_bytes());
            idx.extend_from_slice(&e.size.to_le_bytes());
            idx.extend_from_slice(&e.flags.to_le_bytes());
        }
        self.out.write_all(&idx)?;
        let header = HeaderV2 {
            version: self.info.version,
            coded_width: self.info.coded_width,
            coded_height: self.info.coded_height,
            width: self.info.width,
            height: self.info.height,
            fps_num: self.info.fps_num,
            fps_den: self.info.fps_den,
            frame_count: self.entries.len() as u32,
            max_frame_size: self.max_frame,
            data_size,
            index_offset,
            color_matrix: COLOR_BT709,
            color_range: RANGE_LIMITED,
            sps: self.info.sps.clone(),
            pps: self.info.pps.clone(),
            vps: self.info.vps.clone(),
        };
        let bytes = header.encode()?;
        let mut f = self.out.into_inner().map_err(|e| V2Error::Io(e.to_string()))?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&bytes)?;
        f.flush()?;
        Ok(header)
    }
}

// ---------------------------------------------------------------------------
// Đọc
// ---------------------------------------------------------------------------

/// Mở file, kiểm tra header + bảng chỉ mục, đọc khung tuần tự qua bộ đệm 32 KB.
pub struct Reader {
    file: BufReader<File>,
    pub header: HeaderV2,
    entries: Vec<Entry>,
    next: u32,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, V2Error> {
        let mut f = File::open(path)?;
        let actual = f.metadata()?.len();
        let mut hb = [0u8; HEADER_SIZE_V2];
        f.read_exact(&mut hb).map_err(|_| V2Error::TooShort)?;
        let header = HeaderV2::decode(&hb)?;
        let expected = header.file_size();
        if actual < expected {
            return Err(V2Error::Truncated { expected, actual });
        }
        f.seek(SeekFrom::Start(header.index_offset))?;
        let n = header.frame_count as usize;
        let mut entries = Vec::with_capacity(n);
        let mut chunk = [0u8; 256 * ENTRY_SIZE];
        let mut pos = HEADER_SIZE_V2 as u64;
        let mut max = 0u32;
        let mut rem = n;
        while rem > 0 {
            let take = rem.min(256);
            let slice = &mut chunk[..take * ENTRY_SIZE];
            f.read_exact(slice).map_err(|_| V2Error::TooShort)?;
            for i in 0..take {
                let o = i * ENTRY_SIZE;
                let e = Entry {
                    offset: u64_at(slice, o),
                    size: u32_at(slice, o + 8),
                    flags: u32_at(slice, o + 12),
                };
                if e.offset != pos {
                    return Err(V2Error::BadIndex("các khung không liền nhau"));
                }
                if e.size == 0 || e.size > header.max_frame_size {
                    return Err(V2Error::BadIndex("kích thước khung sai"));
                }
                pos = pos.checked_add(u64::from(e.size)).ok_or(V2Error::BadIndex("tràn số"))?;
                max = max.max(e.size);
                entries.push(e);
            }
            rem -= take;
        }
        if pos != HEADER_SIZE_V2 as u64 + header.data_size {
            return Err(V2Error::BadIndex("tổng kích thước khung không khớp data_size"));
        }
        if max != header.max_frame_size {
            return Err(V2Error::BadIndex("max_frame_size không khớp"));
        }
        if !entries[0].is_idr() {
            return Err(V2Error::BadIndex("khung đầu không phải IDR"));
        }
        f.seek(SeekFrom::Start(HEADER_SIZE_V2 as u64))?;
        Ok(Reader { file: BufReader::with_capacity(READ_BUFFER, f), header, entries, next: 0 })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Chỉ số khung sẽ được đọc tiếp theo.
    pub fn position(&self) -> u32 {
        self.next
    }

    /// Chỉ số khung IDR gần nhất tại hoặc trước `i` (luôn tồn tại vì khung 0 là IDR).
    pub fn idr_at_or_before(&self, i: u32) -> u32 {
        let top = (i as usize).min(self.entries.len().saturating_sub(1));
        (0..=top).rev().find(|&k| self.entries[k].is_idr()).unwrap_or(0) as u32
    }

    /// Nhảy tới khung `i` (thường là một khung IDR); lần `read_next` kế tiếp đọc khung này.
    pub fn seek_to(&mut self, i: u32) -> Result<(), V2Error> {
        let e = self.entries.get(i as usize).ok_or(V2Error::BadIndex("không có khung này"))?;
        self.file.seek(SeekFrom::Start(e.offset))?;
        self.next = i;
        Ok(())
    }

    /// Về khung 0 (lặp video).
    pub fn rewind(&mut self) -> Result<(), V2Error> {
        self.file.seek(SeekFrom::Start(HEADER_SIZE_V2 as u64))?;
        self.next = 0;
        Ok(())
    }

    /// Đọc khung kế tiếp vào `buf`; trả về (chỉ số, cờ IDR). Hết video thì trả `None`.
    pub fn read_next(&mut self, buf: &mut Vec<u8>) -> Result<Option<(u32, bool)>, V2Error> {
        let Some(e) = self.entries.get(self.next as usize).copied() else {
            return Ok(None);
        };
        let size = e.size as usize;
        if buf.len() < size {
            buf.resize(size, 0);
        } else {
            buf.truncate(size);
        }
        self.file.read_exact(buf)?;
        let i = self.next;
        self.next += 1;
        Ok(Some((i, e.is_idr())))
    }
}

/// Kiểm tra bảng chỉ mục: liền nhau, đúng thứ tự, nằm trong vùng dữ liệu.
pub fn parse_index(raw: &[u8], h: &HeaderV2) -> Result<Vec<Entry>, V2Error> {
    let n = h.frame_count as usize;
    if raw.len() != n * ENTRY_SIZE {
        return Err(V2Error::BadIndex("độ dài bảng không khớp số khung"));
    }
    let mut out = Vec::with_capacity(n);
    let mut pos = HEADER_SIZE_V2 as u64;
    let mut max = 0u32;
    for i in 0..n {
        let o = i * ENTRY_SIZE;
        let e = Entry { offset: u64_at(raw, o), size: u32_at(raw, o + 8), flags: u32_at(raw, o + 12) };
        if e.offset != pos {
            return Err(V2Error::BadIndex("các khung không liền nhau"));
        }
        if e.size == 0 || e.size > h.max_frame_size {
            return Err(V2Error::BadIndex("kích thước khung sai"));
        }
        pos = pos.checked_add(u64::from(e.size)).ok_or(V2Error::BadIndex("tràn số"))?;
        max = max.max(e.size);
        out.push(e);
    }
    if pos != HEADER_SIZE_V2 as u64 + h.data_size {
        return Err(V2Error::BadIndex("tổng kích thước khung không khớp data_size"));
    }
    if max != h.max_frame_size {
        return Err(V2Error::BadIndex("max_frame_size không khớp"));
    }
    if !out[0].is_idr() {
        return Err(V2Error::BadIndex("khung đầu không phải IDR"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
