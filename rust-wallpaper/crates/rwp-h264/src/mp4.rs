//! Đọc MP4 (ISO BMFF) thuần Rust, chỉ phần player cần: SPS/PPS trong `avcC` và bảng mẫu H.264.
//! Dữ liệu vào không tin cậy: mọi kích thước, offset và phép nhân đều được kiểm tra.

use crate::Result;
use std::io::{Read, Seek, SeekFrom};

const MAX_MOOV: u64 = 32 << 20;
const MAX_SAMPLES: usize = 1 << 20;
const MAX_SAMPLE_SIZE: u32 = 8 << 20;
const READ_ERR: &str = "mp4: lỗi đọc file";

#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub offset: u64,
    pub size: u32,
    /// Thời điểm giải mã, đơn vị `timescale`.
    pub dts: u64,
    /// Điểm vào (khung IDR).
    pub sync: bool,
}

#[derive(Debug, Default)]
pub struct Mp4 {
    pub width: u32,
    pub height: u32,
    pub timescale: u32,
    /// Tổng thời lượng các mẫu, đơn vị `timescale`.
    pub duration: u64,
    /// Số byte ghi độ dài đứng trước mỗi NAL trong mẫu.
    pub nal_len_size: usize,
    /// Thứ tự hiển thị khác thứ tự giải mã (thường là có B-frame).
    pub has_reorder: bool,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    pub samples: Vec<Sample>,
}

impl Mp4 {
    pub fn average_fps(&self) -> f64 {
        if self.duration == 0 {
            return 0.0;
        }
        self.samples.len() as f64 * f64::from(self.timescale) / self.duration as f64
    }

    /// Đọc mẫu thứ `i` vào `buf`.
    pub fn read_sample<R: Read + Seek>(&self, r: &mut R, i: usize, buf: &mut Vec<u8>) -> Result<()> {
        let s = self.samples.get(i).ok_or("mp4: không có mẫu này")?;
        buf.clear();
        buf.resize(s.size as usize, 0);
        r.seek(SeekFrom::Start(s.offset)).map_err(|_| READ_ERR)?;
        r.read_exact(buf).map_err(|_| READ_ERR)
    }

    /// Tách một mẫu thành các NAL (bỏ phần độ dài).
    pub fn nals<'a>(&self, sample: &'a [u8]) -> Result<Vec<&'a [u8]>> {
        let n = self.nal_len_size;
        if !(1..=4).contains(&n) {
            return Err("mp4: cỡ độ dài NAL sai");
        }
        let mut rest = sample;
        let mut out = Vec::new();
        while !rest.is_empty() {
            let head = rest.get(..n).ok_or("mp4: mẫu bị cụt")?;
            let len = head.iter().fold(0usize, |v, &b| (v << 8) | usize::from(b));
            let end = n.checked_add(len).ok_or("mp4: độ dài NAL tràn số")?;
            if len == 0 {
                return Err("mp4: NAL rỗng");
            }
            out.push(rest.get(n..end).ok_or("mp4: NAL dài hơn mẫu")?);
            rest = &rest[end..];
        }
        Ok(out)
    }
}

fn be16(d: &[u8], at: usize) -> Result<u16> {
    let b = d.get(at..at + 2).ok_or("mp4: box bị cụt")?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn be32(d: &[u8], at: usize) -> Result<u32> {
    let b = d.get(at..at + 4).ok_or("mp4: box bị cụt")?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn be64(d: &[u8], at: usize) -> Result<u64> {
    Ok((u64::from(be32(d, at)?) << 32) | u64::from(be32(d, at + 4)?))
}

type Boxes<'a> = Vec<([u8; 4], &'a [u8])>;

/// Các box con nằm liền nhau trong `d`.
fn children(mut d: &[u8]) -> Result<Boxes<'_>> {
    let mut out = Vec::new();
    while d.len() >= 8 {
        let (mut size, mut head) = (u64::from(be32(d, 0)?), 8u64);
        let kind = [d[4], d[5], d[6], d[7]];
        if size == 1 {
            size = be64(d, 8)?;
            head = 16;
        } else if size == 0 {
            size = d.len() as u64;
        }
        if size < head || size > d.len() as u64 {
            return Err("mp4: kích thước box sai");
        }
        out.push((kind, &d[head as usize..size as usize]));
        d = &d[size as usize..];
    }
    Ok(out)
}

fn find<'a>(boxes: &Boxes<'a>, kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes.iter().find(|(k, _)| k == kind).map(|(_, p)| *p)
}

fn need<'a>(boxes: &Boxes<'a>, kind: &[u8; 4], msg: &'static str) -> Result<&'a [u8]> {
    find(boxes, kind).ok_or(msg)
}

/// Bảng dạng "version/flags, (`skip` byte), số phần tử, các phần tử cỡ `each`".
fn table(body: &[u8], skip: usize, each: usize) -> Result<(usize, &[u8])> {
    let count = be32(body, 4 + skip)? as usize;
    let rest = body.get(8 + skip..).ok_or("mp4: box bị cụt")?;
    match count.checked_mul(each) {
        Some(n) if n <= rest.len() => Ok((count, &rest[..n])),
        _ => Err("mp4: số phần tử vượt kích thước bảng"),
    }
}

/// Đọc phần mô tả của cả file. `r` chỉ cần đọc và nhảy vị trí.
pub fn parse<R: Read + Seek>(r: &mut R) -> Result<Mp4> {
    let file_len = r.seek(SeekFrom::End(0)).map_err(|_| READ_ERR)?;
    let mut pos = 0u64;
    let mut moov: Option<Vec<u8>> = None;
    while file_len - pos >= 8 {
        let mut h = [0u8; 16];
        r.seek(SeekFrom::Start(pos)).map_err(|_| READ_ERR)?;
        r.read_exact(&mut h[..8]).map_err(|_| READ_ERR)?;
        let (mut size, mut head) = (u64::from(be32(&h, 0)?), 8u64);
        if size == 1 {
            r.read_exact(&mut h[8..]).map_err(|_| READ_ERR)?;
            size = be64(&h, 8)?;
            head = 16;
        } else if size == 0 {
            size = file_len - pos;
        }
        if size < head || size > file_len - pos {
            return Err("mp4: box vượt quá file");
        }
        match &h[4..8] {
            b"moof" => return Err("mp4: không hỗ trợ MP4 phân mảnh"),
            b"moov" => {
                if size > MAX_MOOV {
                    return Err("mp4: phần mô tả quá lớn");
                }
                let mut v = vec![0u8; (size - head) as usize];
                r.seek(SeekFrom::Start(pos + head)).map_err(|_| READ_ERR)?;
                r.read_exact(&mut v).map_err(|_| READ_ERR)?;
                moov = Some(v);
            }
            _ => {}
        }
        pos += size;
    }
    let moov = moov.ok_or("mp4: không tìm thấy moov (không phải MP4?)")?;
    let top = children(&moov)?;
    if find(&top, b"mvex").is_some() {
        return Err("mp4: không hỗ trợ MP4 phân mảnh");
    }
    for (kind, trak) in &top {
        if kind != b"trak" {
            continue;
        }
        let mdia = children(need(&children(trak)?, b"mdia", "mp4: thiếu mdia")?)?;
        if need(&mdia, b"hdlr", "mp4: thiếu hdlr")?.get(8..12) != Some(b"vide".as_slice()) {
            continue;
        }
        let mdhd = need(&mdia, b"mdhd", "mp4: thiếu mdhd")?;
        let timescale = be32(mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 })?;
        if timescale == 0 {
            return Err("mp4: timescale bằng 0");
        }
        let minf = children(need(&mdia, b"minf", "mp4: thiếu minf")?)?;
        let stbl = children(need(&minf, b"stbl", "mp4: thiếu stbl")?)?;
        let mut m = Mp4 {
            timescale,
            ..Mp4::default()
        };
        parse_stsd(need(&stbl, b"stsd", "mp4: thiếu stsd")?, &mut m)?;
        parse_samples(&stbl, &mut m, file_len)?;
        return Ok(m);
    }
    Err("mp4: không có track video")
}

fn parse_stsd(stsd: &[u8], m: &mut Mp4) -> Result<()> {
    let entries = children(stsd.get(8..).ok_or("mp4: stsd bị cụt")?)?;
    let (kind, entry) = *entries.first().ok_or("mp4: stsd rỗng")?;
    if &kind != b"avc1" && &kind != b"avc3" {
        return Err("mp4: video không phải H.264");
    }
    m.width = u32::from(be16(entry, 24)?);
    m.height = u32::from(be16(entry, 26)?);
    let inner = children(entry.get(78..).ok_or("mp4: mục video bị cụt")?)?;
    parse_avcc(need(&inner, b"avcC", "mp4: thiếu avcC")?, m)
}

fn parse_avcc(d: &[u8], m: &mut Mp4) -> Result<()> {
    if d.first() != Some(&1) {
        return Err("mp4: avcC sai phiên bản");
    }
    m.nal_len_size = usize::from(*d.get(4).ok_or("mp4: avcC bị cụt")? & 3) + 1;
    if m.nal_len_size == 3 {
        return Err("mp4: cỡ độ dài NAL sai");
    }
    let mut at = 5;
    for (mask, list) in [(31u8, &mut m.sps), (255, &mut m.pps)] {
        let count = *d.get(at).ok_or("mp4: avcC bị cụt")? & mask;
        at += 1;
        for _ in 0..count {
            let len = usize::from(be16(d, at)?);
            let nal = d.get(at + 2..at + 2 + len).ok_or("mp4: avcC bị cụt")?;
            if nal.is_empty() {
                return Err("mp4: tham số rỗng trong avcC");
            }
            list.push(nal.to_vec());
            at += 2 + len;
        }
    }
    if m.sps.is_empty() || m.pps.is_empty() {
        return Err("mp4: avcC thiếu SPS hoặc PPS");
    }
    Ok(())
}

fn parse_samples(stbl: &Boxes, m: &mut Mp4, file_len: u64) -> Result<()> {
    // Cỡ từng mẫu.
    let stsz = need(stbl, b"stsz", "mp4: thiếu stsz")?;
    let fixed = be32(stsz, 4)?;
    let count = be32(stsz, 8)? as usize;
    if count == 0 || count > MAX_SAMPLES {
        return Err("mp4: số phần tử vượt kích thước bảng (số mẫu không hợp lệ)");
    }
    let sizes = if fixed == 0 { table(stsz, 4, 4)?.1 } else { &[][..] };
    m.samples = Vec::with_capacity(count);
    for i in 0..count {
        let size = if fixed == 0 { be32(sizes, i * 4)? } else { fixed };
        if size == 0 || size > MAX_SAMPLE_SIZE {
            return Err("mp4: cỡ mẫu không hợp lệ");
        }
        m.samples.push(Sample {
            size,
            ..Sample::default()
        });
    }

    // Thời điểm giải mã.
    let (n, stts) = table(need(stbl, b"stts", "mp4: thiếu stts")?, 0, 8)?;
    let (mut idx, mut dts) = (0usize, 0u64);
    for e in 0..n {
        let (run, delta) = (be32(stts, e * 8)? as usize, u64::from(be32(stts, e * 8 + 4)?));
        if run > count - idx {
            return Err("mp4: stts nhiều mẫu hơn stsz");
        }
        for s in &mut m.samples[idx..idx + run] {
            s.dts = dts;
            dts = dts.checked_add(delta).ok_or("mp4: thời gian tràn số")?;
        }
        idx += run;
    }
    if idx != count {
        return Err("mp4: stts không phủ hết các mẫu");
    }
    m.duration = dts;

    // Vị trí.
    let (chunks, offsets, wide) = match find(stbl, b"stco") {
        Some(b) => {
            let (n, d) = table(b, 0, 4)?;
            (n, d, false)
        }
        None => {
            let (n, d) = table(need(stbl, b"co64", "mp4: thiếu stco/co64")?, 0, 8)?;
            (n, d, true)
        }
    };
    let (n, stsc) = table(need(stbl, b"stsc", "mp4: thiếu stsc")?, 0, 12)?;
    let mut runs = Vec::with_capacity(n);
    for e in 0..n {
        runs.push((be32(stsc, e * 12)?, be32(stsc, e * 12 + 4)?));
    }
    // stsc phải bắt đầu từ chunk 1 và tăng dần, để duyệt một lượt (không quét lại).
    if runs.first().map(|e| e.0) != Some(1) || runs.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err("mp4: stsc không hợp lệ");
    }
    // Vị trí từng mẫu: duyệt chunk, mỗi chunk có `per` mẫu liên tiếp.
    let mut idx = 0usize;
    let mut run = 0usize;
    for c in 0..chunks {
        let chunk_no = (c + 1) as u32;
        while run + 1 < runs.len() && runs[run + 1].0 <= chunk_no {
            run += 1;
        }
        let mut off = if wide {
            be64(offsets, c * 8)?
        } else {
            u64::from(be32(offsets, c * 4)?)
        };
        for _ in 0..runs[run].1 {
            if idx == count {
                break;
            }
            let s = &mut m.samples[idx];
            s.offset = off;
            off = off.checked_add(u64::from(s.size)).ok_or("mp4: vị trí tràn số")?;
            if off > file_len {
                return Err("mp4: mẫu nằm ngoài file");
            }
            idx += 1;
        }
    }
    if idx != count {
        return Err("mp4: bảng chunk không đủ cho mọi mẫu");
    }

    // Điểm vào: không có stss nghĩa là mẫu nào cũng là điểm vào.
    match find(stbl, b"stss") {
        None => m.samples.iter_mut().for_each(|s| s.sync = true),
        Some(b) => {
            let (n, d) = table(b, 0, 4)?;
            for e in 0..n {
                let no = be32(d, e * 4)? as usize;
                m.samples
                    .get_mut(no.wrapping_sub(1))
                    .ok_or("mp4: stss trỏ sai mẫu")?
                    .sync = true;
            }
        }
    }

    // ctts với độ lệch không đổi vẫn giữ nguyên thứ tự.
    if let Some(b) = find(stbl, b"ctts") {
        let (n, d) = table(b, 0, 8)?;
        for e in 1..n {
            if be32(d, e * 8 + 4)? != be32(d, 4)? {
                m.has_reorder = true;
                break;
            }
        }
    }
    Ok(())
}
