//! Thứ tự giải mã khi phát `.rwp` v2 (H.264) và v3 (H.265/HEVC): đọc khung, chọn mặt NV12,
//! nhảy về IDR, giải mã bù.
//!
//! Không đụng GPU (việc giải mã thật được truyền vào dưới dạng hàm), nên chạy test được ở mọi
//! hệ điều hành trên video thật.

use crate::pacing::{decode_plan, DecodePlan};
use rwp_common::v2::{self, Reader, VERSION_V2, VERSION_V3};
use rwp_h264::dxva as h264_dxva;
use rwp_hevc::dxva as hevc_dxva;
use std::path::Path;

/// Số mặt NV12 trong mảng texture dùng chung cho decoder và decode swapchain.
pub const SURFACES: u8 = 4;
/// Giá trị đã được kiểm chứng trên máy người dùng (mặc định của FFmpeg cho H.264).
pub const RESERVED16: u16 = 3;

pub enum FrameParams<'a> {
    H264(&'a h264_dxva::PicParams),
    Hevc(&'a hevc_dxva::PicParams),
}

enum DecoderSession {
    H264(h264_dxva::Session),
    Hevc(hevc_dxva::Session),
}

/// Hàm giải mã thật: `(mặt, tham số ảnh, các slice)`.
pub type DecodeFn<'a> = dyn FnMut(u8, FrameParams<'_>, &[&[u8]]) -> Result<(), String> + 'a;

pub struct Stream {
    reader: Reader,
    session: DecoderSession,
    buf: Vec<u8>,
    /// Các mặt vừa được HIỂN THỊ (mới nhất trước), tối đa 2: không được giải mã đè lên.
    shown: [u8; 2],
    shown_len: u8,
    /// Khung đã giải mã gần nhất và mặt chứa nó.
    decoded: Option<(u32, u8)>,
    pub width: u32,
    pub height: u32,
    pub coded_w: u32,
    pub coded_h: u32,
    pub fps: u32,
    pub frame_count: u32,
}

impl Stream {
    pub fn open(path: &Path) -> Result<Stream, String> {
        let reader = Reader::open(path).map_err(|e| e.to_string())?;
        let h = reader.header.clone();
        let session = match h.version {
            VERSION_V2 => {
                let sps = rwp_h264::parse_sps(&h.sps)?;
                let pps = rwp_h264::parse_pps(&h.pps, &sps)?;
                if (sps.width_in_mbs * 16, sps.height_in_mbs * 16) != (h.coded_width, h.coded_height)
                    || (sps.width, sps.height) != (h.width, h.height)
                {
                    return Err("SPS H.264 không khớp header .rwp".into());
                }
                DecoderSession::H264(h264_dxva::Session::new(sps, pps, SURFACES)?)
            }
            VERSION_V3 => {
                let _vps = rwp_hevc::parse_vps(&h.vps)?;
                let sps = rwp_hevc::parse_sps(&h.sps)?;
                let pps = rwp_hevc::parse_pps(&h.pps, &sps)?;
                if (sps.pic_width, sps.pic_height) != (h.coded_width, h.coded_height)
                    || (sps.width, sps.height) != (h.width, h.height)
                {
                    return Err("SPS HEVC không khớp header .rwp".into());
                }
                DecoderSession::Hevc(hevc_dxva::Session::new(sps, pps, SURFACES)?)
            }
            v => return Err(format!("Phiên bản .rwp {v} chưa được hỗ trợ")),
        };
        // Không giữ sẵn cả khung lớn nhất ngay khi mở tệp: `Reader::read_next` đã có nhánh
        // resize nên vùng đệm chỉ lớn dần đúng tới kích thước khung thực tế được đọc.
        Ok(Stream {
            reader,
            session,
            buf: Vec::new(),
            shown: [0; 2],
            shown_len: 0,
            decoded: None,
            width: h.width,
            height: h.height,
            coded_w: h.coded_width,
            coded_h: h.coded_height,
            fps: h.fps_rounded(),
            frame_count: h.frame_count,
        })
    }

    pub fn is_hevc(&self) -> bool {
        matches!(self.session, DecoderSession::Hevc(_))
    }

    #[cfg(target_os = "linux")]
    pub fn h264_params(&self) -> Option<(&[u8], &[u8])> {
        if self.is_hevc() {
            None
        } else {
            Some((&self.reader.header.sps, &self.reader.header.pps))
        }
    }

    #[cfg(target_os = "linux")]
    pub fn hevc_params(&self) -> Option<(&[u8], &[u8], &[u8])> {
        if self.is_hevc() {
            Some((&self.reader.header.vps, &self.reader.header.sps, &self.reader.header.pps))
        } else {
            None
        }
    }

    /// Giải mã khung `i` (khung kế tiếp mà `reader` sẽ đọc) bằng `decode(mặt, tham số ảnh, các slice)`.
    fn decode_one(&mut self, i: u32, decode: &mut DecodeFn<'_>) -> Result<u8, String> {
        let (idx, _) = self.reader.read_next(&mut self.buf).map_err(|e| e.to_string())?.ok_or("hết video")?;
        if idx != i {
            return Err(format!("đọc lệch khung: cần {i}, được {idx}"));
        }
        let shown = self.shown;
        let shown_slice = &shown[..usize::from(self.shown_len)];
        let one: [&[u8]; 1];
        let parsed: Vec<&[u8]>;
        let nals: &[&[u8]] = if let Some(single) = v2::single_nal(&self.buf).map_err(|e| e.to_string())? {
            one = [single];
            &one
        } else {
            parsed = v2::split_nals(&self.buf).map_err(|e| e.to_string())?;
            &parsed
        };
        match &mut self.session {
            DecoderSession::H264(sess) => {
                let mut pic = sess.begin_picture(nals, shown_slice)?;
                pic.pic.reserved16_bits = RESERVED16;
                decode(pic.surface, FrameParams::H264(&pic.pic), nals)?;
                sess.finish_picture(&pic);
                Ok(pic.surface)
            }
            DecoderSession::Hevc(sess) => {
                let pic = sess.begin_picture(nals, shown_slice)?;
                decode(pic.surface, FrameParams::Hevc(&pic.pic), nals)?;
                sess.finish_picture(&pic);
                Ok(pic.surface)
            }
        }
    }

    /// Đưa bộ giải mã tới khung `target` và trả về mặt chứa nó.
    pub fn advance_with(
        &mut self,
        target: u32,
        decode: &mut DecodeFn<'_>,
    ) -> Result<u8, String> {
        let target = target.min(self.frame_count.saturating_sub(1));
        let start = match decode_plan(self.decoded.map(|d| d.0), target) {
            DecodePlan::Same => return Ok(self.decoded.map_or(0, |d| d.1)),
            DecodePlan::Continue(from) => {
                let k = self.reader.idr_at_or_before(target);
                if k > from {
                    self.reader.seek_to(k).map_err(|e| e.to_string())?;
                    match &mut self.session {
                        DecoderSession::H264(s) => s.reset(),
                        DecoderSession::Hevc(s) => s.reset(),
                    }
                    self.decoded = None;
                    k
                } else {
                    from
                }
            }
            DecodePlan::Restart => {
                let k = self.reader.idr_at_or_before(target);
                self.reader.seek_to(k).map_err(|e| e.to_string())?;
                match &mut self.session {
                    DecoderSession::H264(s) => s.reset(),
                    DecoderSession::Hevc(s) => s.reset(),
                }
                self.decoded = None;
                k
            }
        };
        let mut surface = 0;
        for i in start..=target {
            surface = self.decode_one(i, decode)?;
            self.decoded = Some((i, surface));
        }
        Ok(surface)
    }

    /// Ghi nhận mặt vừa được hiển thị.
    pub fn mark_shown(&mut self, surface: u8) {
        self.shown[1] = self.shown[0];
        self.shown[0] = surface;
        self.shown_len = (self.shown_len + 1).min(2);
    }

    /// Hai mặt vừa hiển thị (cho test).
    #[cfg(test)]
    pub fn shown(&self) -> &[u8] {
        &self.shown[..usize::from(self.shown_len)]
    }
}

#[cfg(test)]
mod tests;
