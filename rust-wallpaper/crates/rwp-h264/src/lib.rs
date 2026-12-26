//! Đọc SPS, PPS, slice header H.264 (ITU-T H.264 mục 7.3) và kiểm tra luồng
//! có đúng yêu cầu của player không. Dữ liệu vào không tin cậy: mọi phép đọc
//! đều kiểm tra biên.

pub mod dxva;
pub mod mp4;

#[cfg(test)]
mod tests;

pub type Result<T> = std::result::Result<T, &'static str>;

trait BitSource {
    fn bit(&mut self) -> Result<bool>;
}

struct SliceBytes<'a> {
    d: &'a [u8],
    pos: usize,
}

impl BitSource for SliceBytes<'_> {
    fn bit(&mut self) -> Result<bool> {
        let byte = *self.d.get(self.pos / 8).ok_or("dữ liệu bị cụt")?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(bit == 1)
    }
}

/// Đọc từng bit trực tiếp từ payload NAL (bỏ byte tiêu đề), giải mã byte chống trùng `00 00 03`
/// theo nhu cầu để `parse_slice` không phải cấp phát hay copy cả slice.
struct RbspBits<'a> {
    d: &'a [u8],
    idx: usize,
    zeros: u8,
    cur: u8,
    rem: u8,
    /// Total RBSP bits consumed since the start of the NAL payload (after the 1-byte NAL header).
    bits_read: usize,
}

impl<'a> RbspBits<'a> {
    fn new(nal: &'a [u8]) -> Self {
        RbspBits { d: nal.get(1..).unwrap_or(&[]), idx: 0, zeros: 0, cur: 0, rem: 0, bits_read: 0 }
    }
}

impl BitSource for RbspBits<'_> {
    #[inline]
    fn bit(&mut self) -> Result<bool> {
        if self.rem == 0 {
            loop {
                let &b = self.d.get(self.idx).ok_or("dữ liệu bị cụt")?;
                self.idx += 1;
                if self.zeros >= 2 && b == 3 {
                    self.zeros = 0;
                    continue;
                }
                self.zeros = if b == 0 { self.zeros.saturating_add(1) } else { 0 };
                self.cur = b;
                self.rem = 8;
                break;
            }
        }
        self.rem -= 1;
        self.bits_read += 1;
        Ok(((self.cur >> self.rem) & 1) == 1)
    }
}

struct BitReader<S> {
    src: S,
}

impl<S: BitSource> BitReader<S> {
    #[inline]
    fn bit(&mut self) -> Result<bool> {
        self.src.bit()
    }

    #[inline]
    fn u(&mut self, n: u32) -> Result<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | u32::from(self.bit()?);
        }
        Ok(v)
    }

    #[inline]
    fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0u32;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return Err("mã Exp-Golomb quá dài");
            }
        }
        Ok((1u32 << zeros) - 1 + self.u(zeros)?)
    }

    /// ue(v) có giới hạn trên.
    #[inline]
    fn ue_max(&mut self, limit: u32) -> Result<u32> {
        let v = self.ue()?;
        if v > limit {
            return Err("giá trị vượt giới hạn");
        }
        Ok(v)
    }

    #[inline]
    fn se(&mut self) -> Result<i32> {
        let k = i64::from(self.ue()?);
        let v = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
        Ok(v as i32)
    }
}

type Bits<'a> = BitReader<SliceBytes<'a>>;

impl<'a> Bits<'a> {
    fn from_rbsp(d: &'a [u8]) -> Self {
        BitReader { src: SliceBytes { d, pos: 0 } }
    }

    fn more_rbsp_data(&self) -> bool {
        match self.src.d.iter().rposition(|&b| b != 0) {
            Some(i) => self.src.pos < i * 8 + 7 - self.src.d[i].trailing_zeros() as usize,
            None => false,
        }
    }
}

/// Tách luồng Annex B thành các NAL (không kèm start code).
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter(|(_, w)| w[0] == 0 && w[1] == 0 && w[2] == 1)
        .map(|(i, _)| i + 3)
        .collect();
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map_or(data.len(), |n| n - 3);
        while e > s && data[e - 1] == 0 {
            e -= 1;
        }
        if e > s {
            out.push(&data[s..e]);
        }
    }
    out
}

/// Bỏ byte tiêu đề NAL và các byte chống trùng start code (00 00 03).
fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0u32;
    for &b in nal.iter().skip(1) {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn skip_scaling_lists(r: &mut Bits<'_>, lists: u32) -> Result<()> {
    for i in 0..lists {
        if !r.bit()? {
            continue;
        }
        let (mut last, mut next) = (8i32, 8i32);
        let size = if i < 6 { 16 } else { 64 };
        for _ in 0..size {
            if next != 0 {
                next = (last + r.se()?.clamp(-128, 127) + 256) % 256;
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sps {
    pub profile_idc: u32,
    pub level_idc: u32,
    pub id: u32,
    pub chroma_format_idc: u32,
    pub bit_depth_luma: u32,
    pub bit_depth_chroma: u32,
    pub scaling_matrix: bool,
    pub log2_max_frame_num: u32,
    pub poc_type: u32,
    pub log2_max_poc_lsb: u32,
    pub delta_pic_order_always_zero: bool,
    pub max_num_ref_frames: u32,
    pub width_in_mbs: u32,
    pub height_in_mbs: u32,
    pub frame_mbs_only: bool,
    pub direct_8x8_inference: bool,
    /// Kích thước hiển thị (sau crop).
    pub width: u32,
    pub height: u32,
    pub full_range: Option<bool>,
    pub matrix: Option<u32>,
}

pub fn parse_sps(nal: &[u8]) -> Result<Sps> {
    let data = rbsp(nal);
    let r = &mut Bits::from_rbsp(&data);
    let mut s = Sps { chroma_format_idc: 1, bit_depth_luma: 8, bit_depth_chroma: 8, ..Sps::default() };
    s.profile_idc = r.u(8)?;
    r.u(8)?; // constraint flags
    s.level_idc = r.u(8)?;
    s.id = r.ue_max(31)?;
    if matches!(s.profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 134 | 135 | 138 | 139) {
        s.chroma_format_idc = r.ue_max(3)?;
        if s.chroma_format_idc == 3 && r.bit()? {
            return Err("không hỗ trợ separate colour plane");
        }
        s.bit_depth_luma = 8 + r.ue_max(6)?;
        s.bit_depth_chroma = 8 + r.ue_max(6)?;
        r.bit()?; // qpprime_y_zero_transform_bypass_flag
        s.scaling_matrix = r.bit()?;
        if s.scaling_matrix {
            skip_scaling_lists(r, if s.chroma_format_idc == 3 { 12 } else { 8 })?;
        }
    }
    s.log2_max_frame_num = 4 + r.ue_max(12)?;
    s.poc_type = r.ue_max(2)?;
    if s.poc_type == 0 {
        s.log2_max_poc_lsb = 4 + r.ue_max(12)?;
    } else if s.poc_type == 1 {
        s.delta_pic_order_always_zero = r.bit()?;
        r.se()?;
        r.se()?;
        for _ in 0..r.ue_max(255)? {
            r.se()?;
        }
    }
    s.max_num_ref_frames = r.ue_max(16)?;
    r.bit()?; // gaps_in_frame_num_value_allowed_flag
    s.width_in_mbs = r.ue_max(511)? + 1;
    let map_units = r.ue_max(511)? + 1;
    s.frame_mbs_only = r.bit()?;
    if !s.frame_mbs_only {
        r.bit()?; // mb_adaptive_frame_field_flag
    }
    let fields = if s.frame_mbs_only { 1 } else { 2 };
    s.height_in_mbs = map_units * fields;
    s.direct_8x8_inference = r.bit()?;
    let mut crop = [0u32; 4]; // trái, phải, trên, dưới
    if r.bit()? {
        for c in &mut crop {
            *c = r.ue_max(4096)?;
        }
    }
    let unit_x = if matches!(s.chroma_format_idc, 1 | 2) { 2 } else { 1 };
    let unit_y = (if s.chroma_format_idc == 1 { 2 } else { 1 }) * fields;
    s.width = (s.width_in_mbs * 16).checked_sub(unit_x * (crop[0] + crop[1])).ok_or("crop sai")?;
    s.height = (s.height_in_mbs * 16).checked_sub(unit_y * (crop[2] + crop[3])).ok_or("crop sai")?;
    if r.bit()? {
        // VUI, chỉ đọc tới phần màu
        if r.bit()? && r.u(8)? == 255 {
            r.u(32)?; // sar_width, sar_height
        }
        if r.bit()? {
            r.bit()?; // overscan_appropriate_flag
        }
        if r.bit()? {
            r.u(3)?; // video_format
            s.full_range = Some(r.bit()?);
            if r.bit()? {
                r.u(16)?; // primaries, transfer
                s.matrix = Some(r.u(8)?);
            }
        }
    }
    Ok(s)
}

#[derive(Debug, Clone, Default)]
pub struct Pps {
    pub id: u32,
    pub sps_id: u32,
    pub entropy_coding_mode: bool,
    pub bottom_field_pic_order_present: bool,
    pub num_ref_idx_l0: u32,
    pub num_ref_idx_l1: u32,
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u32,
    pub pic_init_qp_minus26: i32,
    pub pic_init_qs_minus26: i32,
    pub chroma_qp_index_offset: i32,
    pub second_chroma_qp_index_offset: i32,
    pub deblocking_control_present: bool,
    pub constrained_intra_pred: bool,
    pub redundant_pic_cnt_present: bool,
    pub transform_8x8_mode: bool,
    pub scaling_matrix: bool,
}

pub fn parse_pps(nal: &[u8], sps: &Sps) -> Result<Pps> {
    let data = rbsp(nal);
    let r = &mut Bits::from_rbsp(&data);
    let mut p = Pps { id: r.ue_max(255)?, sps_id: r.ue_max(31)?, ..Pps::default() };
    if p.sps_id != sps.id {
        return Err("PPS trỏ tới SPS khác");
    }
    p.entropy_coding_mode = r.bit()?;
    p.bottom_field_pic_order_present = r.bit()?;
    if r.ue()? != 0 {
        return Err("không hỗ trợ slice group");
    }
    p.num_ref_idx_l0 = r.ue_max(31)? + 1;
    p.num_ref_idx_l1 = r.ue_max(31)? + 1;
    p.weighted_pred = r.bit()?;
    p.weighted_bipred_idc = r.u(2)?;
    p.pic_init_qp_minus26 = r.se()?;
    p.pic_init_qs_minus26 = r.se()?;
    p.chroma_qp_index_offset = r.se()?;
    p.second_chroma_qp_index_offset = p.chroma_qp_index_offset;
    p.deblocking_control_present = r.bit()?;
    p.constrained_intra_pred = r.bit()?;
    p.redundant_pic_cnt_present = r.bit()?;
    if r.more_rbsp_data() {
        p.transform_8x8_mode = r.bit()?;
        p.scaling_matrix = r.bit()?;
        if p.scaling_matrix {
            let per_8x8 = if sps.chroma_format_idc == 3 { 6 } else { 2 };
            skip_scaling_lists(r, 6 + per_8x8 * u32::from(p.transform_8x8_mode))?;
        }
        p.second_chroma_qp_index_offset = r.se()?;
    }
    Ok(p)
}

/// Phần slice header cần cho DXVA slice ngắn (đọc tới hết dec_ref_pic_marking).
#[derive(Debug, Clone, Default)]
pub struct Slice {
    pub nal_ref_idc: u8,
    pub idr: bool,
    pub first_mb: u32,
    /// 0 = P, 1 = B, 2 = I, 3 = SP, 4 = SI
    pub slice_type: u32,
    pub frame_num: u32,
    pub idr_pic_id: u32,
    pub poc_lsb: u32,
    pub delta_poc_bottom: i32,
    pub num_ref_idx_l0: u32,
    pub long_term: bool,
    pub mmco: bool,
}

pub fn parse_slice(nal: &[u8], sps: &Sps, pps: &Pps) -> Result<Slice> {
    let head = *nal.first().ok_or("NAL rỗng")?;
    if !matches!(head & 31, 1 | 5) {
        return Err("NAL không phải slice");
    }
    let r = &mut BitReader { src: RbspBits::new(nal) };
    let mut s = Slice { nal_ref_idc: (head >> 5) & 3, idr: head & 31 == 5, ..Slice::default() };
    s.first_mb = r.ue()?;
    s.slice_type = r.ue_max(9)? % 5;
    if r.ue_max(255)? != pps.id {
        return Err("slice trỏ tới PPS khác");
    }
    if !sps.frame_mbs_only {
        return Err("không hỗ trợ video interlaced");
    }
    s.frame_num = r.u(sps.log2_max_frame_num)?;
    if s.idr {
        s.idr_pic_id = r.ue_max(65535)?;
    }
    if sps.poc_type == 0 {
        s.poc_lsb = r.u(sps.log2_max_poc_lsb)?;
        if pps.bottom_field_pic_order_present {
            s.delta_poc_bottom = r.se()?;
        }
    } else if sps.poc_type == 1 && !sps.delta_pic_order_always_zero {
        r.se()?;
        if pps.bottom_field_pic_order_present {
            r.se()?;
        }
    }
    if pps.redundant_pic_cnt_present {
        r.ue()?;
    }
    let b = s.slice_type == 1;
    let p = matches!(s.slice_type, 0 | 3);
    if b {
        r.bit()?; // direct_spatial_mv_pred_flag
    }
    let (mut l0, mut l1) = (pps.num_ref_idx_l0, pps.num_ref_idx_l1);
    if (p || b) && r.bit()? {
        l0 = r.ue_max(31)? + 1;
        if b {
            l1 = r.ue_max(31)? + 1;
        }
    }
    if p || b {
        s.num_ref_idx_l0 = l0;
    }
    // ref_pic_list_modification
    let lists: u32 = if b { 2 } else { u32::from(p) };
    for _ in 0..lists {
        if r.bit()? {
            let mut n = 0;
            while r.ue_max(3)? != 3 {
                r.ue()?;
                n += 1;
                if n > 64 {
                    return Err("danh sách tham chiếu quá dài");
                }
            }
        }
    }
    // pred_weight_table
    if (p && pps.weighted_pred) || (b && pps.weighted_bipred_idc == 1) {
        let chroma = sps.chroma_format_idc != 0;
        r.ue()?;
        if chroma {
            r.ue()?;
        }
        for count in [l0, if b { l1 } else { 0 }] {
            for _ in 0..count {
                if r.bit()? {
                    r.se()?;
                    r.se()?;
                }
                if chroma && r.bit()? {
                    for _ in 0..4 {
                        r.se()?;
                    }
                }
            }
        }
    }
    // dec_ref_pic_marking
    if s.nal_ref_idc != 0 {
        if s.idr {
            r.bit()?; // no_output_of_prior_pics_flag
            s.long_term = r.bit()?;
        } else {
            s.mmco = r.bit()?;
            if s.mmco {
                for _ in 0..64 {
                    let op = r.ue_max(6)?;
                    if op == 0 {
                        break;
                    }
                    if op != 5 {
                        r.ue()?;
                    }
                    if op == 3 {
                        r.ue()?;
                    }
                }
            }
        }
    }
    Ok(s)
}

/// Extended slice header fields required by long-form hardware decoders (e.g., Linux VA-API).
#[derive(Debug, Clone, Default)]
pub struct SliceDetail {
    pub slice: Slice,
    /// Bit offset from start of NAL (including the 8-bit NAL header byte), excluding emulation prevention bytes.
    pub data_bit_offset: u32,
    pub direct_spatial_mv_pred_flag: u8,
    pub luma_log2_weight_denom: u8,
    pub chroma_log2_weight_denom: u8,
    pub slice_qp_delta: i8,
    pub disable_deblocking_filter_idc: u8,
    pub slice_alpha_c0_offset_div2: i8,
    pub slice_beta_offset_div2: i8,
}

/// Parse full H.264 slice header (through deblocking parameters) for VA-API `VASliceParameterBufferH264`.
pub fn parse_slice_detail(nal: &[u8], sps: &Sps, pps: &Pps) -> Result<SliceDetail> {
    let head = *nal.first().ok_or("NAL rỗng")?;
    if !matches!(head & 31, 1 | 5) {
        return Err("NAL không phải slice");
    }
    let r = &mut BitReader { src: RbspBits::new(nal) };
    let mut d = SliceDetail::default();
    let s = &mut d.slice;
    s.nal_ref_idc = (head >> 5) & 3;
    s.idr = head & 31 == 5;
    s.first_mb = r.ue()?;
    s.slice_type = r.ue_max(9)? % 5;
    if r.ue_max(255)? != pps.id {
        return Err("slice trỏ tới PPS khác");
    }
    if !sps.frame_mbs_only {
        return Err("không hỗ trợ video interlaced");
    }
    s.frame_num = r.u(sps.log2_max_frame_num)?;
    if s.idr {
        s.idr_pic_id = r.ue_max(65535)?;
    }
    if sps.poc_type == 0 {
        s.poc_lsb = r.u(sps.log2_max_poc_lsb)?;
        if pps.bottom_field_pic_order_present {
            s.delta_poc_bottom = r.se()?;
        }
    } else if sps.poc_type == 1 && !sps.delta_pic_order_always_zero {
        r.se()?;
        if pps.bottom_field_pic_order_present {
            r.se()?;
        }
    }
    if pps.redundant_pic_cnt_present {
        r.ue()?;
    }
    let b = s.slice_type == 1;
    let p = matches!(s.slice_type, 0 | 3);
    if b {
        d.direct_spatial_mv_pred_flag = u8::from(r.bit()?);
    }
    let (mut l0, mut l1) = (pps.num_ref_idx_l0, pps.num_ref_idx_l1);
    if (p || b) && r.bit()? {
        l0 = r.ue_max(31)? + 1;
        if b {
            l1 = r.ue_max(31)? + 1;
        }
    }
    if p || b {
        s.num_ref_idx_l0 = l0;
    }
    let lists: u32 = if b { 2 } else { u32::from(p) };
    for _ in 0..lists {
        if r.bit()? {
            let mut n = 0;
            while r.ue_max(3)? != 3 {
                r.ue()?;
                n += 1;
                if n > 64 {
                    return Err("danh sách tham chiếu quá dài");
                }
            }
        }
    }
    if (p && pps.weighted_pred) || (b && pps.weighted_bipred_idc == 1) {
        let chroma = sps.chroma_format_idc != 0;
        d.luma_log2_weight_denom = r.ue_max(7)? as u8;
        if chroma {
            d.chroma_log2_weight_denom = r.ue_max(7)? as u8;
        }
        for count in [l0, if b { l1 } else { 0 }] {
            for _ in 0..count {
                if r.bit()? {
                    r.se()?;
                    r.se()?;
                }
                if chroma && r.bit()? {
                    for _ in 0..4 {
                        r.se()?;
                    }
                }
            }
        }
    }
    if s.nal_ref_idc != 0 {
        if s.idr {
            r.bit()?;
            s.long_term = r.bit()?;
        } else {
            s.mmco = r.bit()?;
            if s.mmco {
                for _ in 0..64 {
                    let op = r.ue_max(6)?;
                    if op == 0 {
                        break;
                    }
                    if op != 5 {
                        r.ue()?;
                    }
                    if op == 3 {
                        r.ue()?;
                    }
                }
            }
        }
    }
    if pps.entropy_coding_mode && !matches!(s.slice_type, 2 | 4) {
        let _cabac_init_idc = r.ue_max(2)?;
    }
    d.slice_qp_delta = r.se()?.clamp(-128, 127) as i8;
    if matches!(s.slice_type, 3 | 4) {
        if s.slice_type == 3 {
            let _ = r.bit()?;
        }
        let _ = r.se()?;
    }
    if pps.deblocking_control_present {
        d.disable_deblocking_filter_idc = r.ue_max(2)? as u8;
        if d.disable_deblocking_filter_idc != 1 {
            d.slice_alpha_c0_offset_div2 = r.se()?.clamp(-128, 127) as i8;
            d.slice_beta_offset_div2 = r.se()?.clamp(-128, 127) as i8;
        }
    }
    d.data_bit_offset = 8 + r.src.bits_read as u32;
    Ok(d)
}

#[derive(Debug, Default)]
pub struct Report {
    pub sps: Option<Sps>,
    pub pictures: u32,
    pub idr: u32,
    pub max_gop: u32,
    /// Rỗng nghĩa là luồng đạt yêu cầu.
    pub problems: Vec<&'static str>,
}

impl Report {
    fn require(&mut self, ok: bool, problem: &'static str) {
        if !ok && !self.problems.contains(&problem) {
            self.problems.push(problem);
        }
    }
}

/// Kiểm tra luồng theo mục 6.1, từng NAL một (không cần nạp cả luồng vào RAM).
#[derive(Default)]
pub struct Checker {
    rep: Report,
    pps: Option<Pps>,
    gop: u32,
}

impl Checker {
    pub fn new() -> Self {
        Self::default()
    }

    /// SPS hiện tại (sau khi đã nạp một NAL SPS).
    pub fn sps(&self) -> Option<&Sps> {
        self.rep.sps.as_ref()
    }

    /// Nạp một NAL (không có start code). NAL loại khác SPS/PPS/slice được bỏ qua.
    pub fn feed(&mut self, nal: &[u8]) -> Result<()> {
        if nal.is_empty() {
            return Ok(());
        }
        let rep = &mut self.rep;
        match nal[0] & 31 {
            7 => {
                let s = parse_sps(nal)?;
                rep.require(s.profile_idc == 100, "profile không phải High");
                rep.require(
                    s.chroma_format_idc == 1 && s.bit_depth_luma == 8 && s.bit_depth_chroma == 8,
                    "không phải 8-bit 4:2:0",
                );
                rep.require(s.frame_mbs_only, "video interlaced");
                rep.require(s.max_num_ref_frames <= 1, "hơn 1 khung tham chiếu");
                let ok_dim = (128..=8192).contains(&s.width)
                    && (128..=8192).contains(&s.height)
                    && s.width % 2 == 0
                    && s.height % 2 == 0;
                rep.require(ok_dim, "kích thước ngoài khoảng 128..=8192 (phải chẵn)");
                let coded_ok = (s.width_in_mbs * 16).checked_sub(s.width).is_some_and(|d| d < 16)
                    && (s.height_in_mbs * 16).checked_sub(s.height).is_some_and(|d| d < 16);
                rep.require(coded_ok, "kích thước mã hóa không khớp hiển thị");
                rep.require(s.full_range != Some(true), "dải màu full, cần 16-235");
                rep.require(s.matrix.is_none() || matches!(s.matrix, Some(1 | 2)), "ma trận màu không phải BT.709");
                rep.require(!s.scaling_matrix, "có bảng lượng tử riêng (chưa hỗ trợ)");
                let same = match &rep.sps {
                    Some(old) => *old == s,
                    None => true,
                };
                rep.require(same, "SPS đổi giữa chừng");
                rep.sps = Some(s);
            }
            8 => {
                let p = parse_pps(nal, rep.sps.as_ref().ok_or("PPS đứng trước SPS")?)?;
                rep.require(!p.scaling_matrix, "có bảng lượng tử riêng (chưa hỗ trợ)");
                self.pps = Some(p);
            }
            1 | 5 => {
                let sps = rep.sps.as_ref().ok_or("slice đứng trước SPS")?;
                let s = parse_slice(nal, sps, self.pps.as_ref().ok_or("slice đứng trước PPS")?)?;
                if s.first_mb == 0 {
                    rep.require(rep.pictures > 0 || s.idr, "khung đầu không phải IDR");
                    rep.pictures += 1;
                    rep.idr += u32::from(s.idr);
                    self.gop = if s.idr { 1 } else { self.gop + 1 };
                    rep.max_gop = rep.max_gop.max(self.gop);
                }
                rep.require(s.slice_type != 1, "có B-frame");
                rep.require(s.slice_type < 3, "có slice SP/SI");
                rep.require(s.num_ref_idx_l0 <= 1, "slice dùng hơn 1 khung tham chiếu");
                rep.require(!s.long_term && !s.mmco, "có tham chiếu dài hạn hoặc MMCO");
            }
            2..=4 => rep.require(false, "có data partitioning"),
            _ => {}
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Report> {
        self.rep.require(self.rep.pictures > 0, "không có khung hình nào");
        Ok(self.rep)
    }
}

/// Kiểm tra cả luồng Annex B theo mục 6.1.
pub fn check(data: &[u8]) -> Result<Report> {
    let mut c = Checker::new();
    for nal in nal_units(data) {
        c.feed(nal)?;
    }
    c.finish()
}
