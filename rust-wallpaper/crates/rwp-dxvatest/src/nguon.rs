//! Nguồn khung cho bản thử: `.rwp` v2/v3 (mp4 được đóng gói tạm trước), đi qua đúng `Session` mà
//! player dùng. Không phụ thuộc Windows nên chạy test được ở mọi nơi; việc giải mã GPU được truyền vào.

use rwp_common::v2::{self, Reader};
use rwp_h264::dxva as h264;
use rwp_hevc::dxva as hevc;
use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicBool, Arc};

/// Số mặt NV12 trong mảng texture, bằng số mặt player dùng.
pub const SURFACES: u8 = 4;

pub enum Params<'a> {
    H264(&'a h264::PicParams),
    Hevc(&'a hevc::PicParams),
}

enum Session {
    H264(h264::Session),
    Hevc(hevc::Session),
}

pub type Decode<'a> = dyn FnMut(u8, Params<'_>, &[&[u8]]) -> Result<(), String> + 'a;

pub struct Nguon {
    reader: Reader,
    session: Session,
    buf: Vec<u8>,
    /// Hai mặt vừa giải mã (mới nhất trước): không được giải mã đè lên.
    shown: Vec<u8>,
    temp: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub coded_w: u32,
    pub coded_h: u32,
    pub frames: usize,
    pub fps: f64,
}

fn pack_temp(mp4: &Path) -> Result<PathBuf, String> {
    let name = format!("rwp-dxvatest-{}-{}.rwp", std::process::id(), mp4.file_stem().unwrap_or_default().to_string_lossy());
    let out = std::env::temp_dir().join(name);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Err(a) = rwp_compiler::mp4_to_rwp2(mp4, &out, &cancel, |_| {}) {
        rwp_compiler::mp4_to_rwp3(mp4, &out, &cancel, |_| {}).map_err(|b| format!("không đóng gói được mp4 (H.264: {a}; H.265: {b})"))?;
    }
    Ok(out)
}

impl Nguon {
    pub fn open(path: &Path) -> Result<Nguon, String> {
        let temp = match path.extension() {
            Some(e) if e.eq_ignore_ascii_case("mp4") => Some(pack_temp(path)?),
            _ => None,
        };
        let reader = Reader::open(temp.as_deref().unwrap_or(path)).map_err(|e| e.to_string())?;
        let h = reader.header.clone();
        let session = if h.is_hevc() {
            let sps = rwp_hevc::parse_sps(&h.sps)?;
            let pps = rwp_hevc::parse_pps(&h.pps, &sps)?;
            Session::Hevc(hevc::Session::new(sps, pps, SURFACES)?)
        } else {
            let sps = rwp_h264::parse_sps(&h.sps)?;
            let pps = rwp_h264::parse_pps(&h.pps, &sps)?;
            Session::H264(h264::Session::new(sps, pps, SURFACES)?)
        };
        Ok(Nguon {
            session,
            buf: Vec::new(),
            shown: Vec::new(),
            temp,
            width: h.width,
            height: h.height,
            coded_w: h.coded_width,
            coded_h: h.coded_height,
            frames: h.frame_count as usize,
            fps: h.fps(),
            reader,
        })
    }

    pub fn is_hevc(&self) -> bool {
        matches!(self.session, Session::Hevc(_))
    }

    /// Giải mã khung `i` và trả về mặt chứa nó. Gọi theo thứ tự; `i == 0` quay về đầu.
    pub fn decode(&mut self, i: usize, reserved16: u16, gpu: &mut Decode<'_>) -> Result<u8, String> {
        if i == 0 {
            self.reader.seek_to(0).map_err(|e| e.to_string())?;
            match &mut self.session {
                Session::H264(s) => s.reset(),
                Session::Hevc(s) => s.reset(),
            }
        }
        let (idx, _) = self.reader.read_next(&mut self.buf).map_err(|e| e.to_string())?.ok_or("hết video")?;
        if idx as usize != i {
            return Err(format!("đọc lệch khung: cần {i}, được {idx}"));
        }
        let nals = v2::split_nals(&self.buf).map_err(|e| e.to_string())?;
        let surface = match &mut self.session {
            Session::H264(s) => {
                let mut pic = s.begin_picture(&nals, &self.shown)?;
                pic.pic.reserved16_bits = reserved16;
                gpu(pic.surface, Params::H264(&pic.pic), &nals)?;
                s.finish_picture(&pic);
                pic.surface
            }
            Session::Hevc(s) => {
                let pic = s.begin_picture(&nals, &self.shown)?;
                gpu(pic.surface, Params::Hevc(&pic.pic), &nals)?;
                s.finish_picture(&pic);
                pic.surface
            }
        };
        self.shown.insert(0, surface);
        self.shown.truncate(2);
        Ok(surface)
    }
}

impl Drop for Nguon {
    fn drop(&mut self) {
        if let Some(t) = &self.temp {
            let _ = std::fs::remove_file(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Mẫu H.264 trong kho nhỏ hơn 128 px nên `mp4_to_rwp2` từ chối; đường H.264 kiểm bằng clip thật.
    #[test]
    fn mp4_hevc_di_het_qua_session_hai_vong() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rwp-hevc/tests/mau_hevc.mp4");
        let mut n = Nguon::open(&path).unwrap();
        assert!(n.is_hevc());
        // Hai vòng: kiểm tra cả việc quay về đầu.
        for i in (0..n.frames).chain(0..n.frames) {
            let mut slices = 0;
            n.decode(i, 3, &mut |_, _, s| {
                slices = s.len();
                Ok(())
            })
            .unwrap_or_else(|e| panic!("khung {i}: {e}"));
            assert!(slices > 0);
        }
    }
}
