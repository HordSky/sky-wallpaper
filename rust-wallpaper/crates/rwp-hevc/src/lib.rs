//! Đọc VPS, SPS, PPS, slice header H.265/HEVC (ITU-T H.265 mục 7.3) và kiểm tra luồng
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

/// Đọc từng bit trực tiếp từ payload NAL (bỏ 2 byte tiêu đề HEVC), giải mã byte chống trùng
/// `00 00 03` theo nhu cầu để `parse_slice` không phải cấp phát hay copy cả slice.
struct RbspBits<'a> {
    d: &'a [u8],
    idx: usize,
    zeros: u8,
    cur: u8,
    rem: u8,
    bits_read: usize,
}

impl<'a> RbspBits<'a> {
    fn new(nal: &'a [u8]) -> Self {
        RbspBits {
            d: nal.get(2..).unwrap_or(&[]),
            idx: 0,
            zeros: 0,
            cur: 0,
            rem: 0,
            bits_read: 0,
        }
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

    fn skip(&mut self, n: u32) -> Result<()> {
        for _ in 0..n {
            self.bit()?;
        }
        Ok(())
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
}

/// Thông tin header 2 byte của NAL HEVC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NalHeader {
    pub nal_type: u8,
    pub layer_id: u8,
    pub temporal_id: u8,
}

pub fn parse_nal_header(nal: &[u8]) -> Result<NalHeader> {
    let &[b0, b1, ..] = nal else { return Err("NAL HEVC quá ngắn") };
    if b0 & 0x80 != 0 {
        return Err("forbidden_zero_bit khác 0");
    }
    let tid_plus1 = b1 & 0x07;
    if tid_plus1 == 0 {
        return Err("nuh_temporal_id_plus1 bằng 0");
    }
    Ok(NalHeader {
        nal_type: (b0 >> 1) & 0x3F,
        layer_id: ((b0 & 1) << 5) | (b1 >> 3),
        temporal_id: tid_plus1 - 1,
    })
}

pub fn is_vcl(nal_type: u8) -> bool {
    nal_type < 32
}

pub fn is_idr(nal_type: u8) -> bool {
    matches!(nal_type, 19 | 20)
}

pub fn is_irap(nal_type: u8) -> bool {
    matches!(nal_type, 16..=21)
}

pub fn is_rasl_or_radl(nal_type: u8) -> bool {
    matches!(nal_type, 6..=9)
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

/// Bỏ 2 byte tiêu đề NAL HEVC và các byte chống trùng start code (`00 00 03`).
fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0u32;
    for &b in nal.iter().skip(2) {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn ceil_log2(n: usize) -> u32 {
    if n <= 1 {
        0
    } else {
        usize::BITS - (n - 1).leading_zeros()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileTierLevel {
    pub profile_space: u8,
    pub tier_flag: bool,
    pub profile_idc: u8,
    pub level_idc: u8,
    pub progressive_source: bool,
    pub interlaced_source: bool,
    pub frame_only_constraint: bool,
}

fn parse_ptl(r: &mut Bits<'_>, profile_present: bool, max_sub_layers_minus1: u8) -> Result<ProfileTierLevel> {
    let mut ptl = ProfileTierLevel::default();
    if profile_present {
        ptl.profile_space = r.u(2)? as u8;
        ptl.tier_flag = r.bit()?;
        ptl.profile_idc = r.u(5)? as u8;
        r.skip(32)?; // general_profile_compatibility_flag[32]
        ptl.progressive_source = r.bit()?;
        ptl.interlaced_source = r.bit()?;
        r.bit()?; // general_non_packed_constraint_flag
        ptl.frame_only_constraint = r.bit()?;
        r.skip(44)?; // constraint flags + inbld
    }
    ptl.level_idc = r.u(8)? as u8;
    let mut sub_prof = [false; 8];
    let mut sub_lvl = [false; 8];
    for i in 0..usize::from(max_sub_layers_minus1) {
        sub_prof[i] = r.bit()?;
        sub_lvl[i] = r.bit()?;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.u(2)?;
        }
    }
    for i in 0..usize::from(max_sub_layers_minus1) {
        if sub_prof[i] {
            r.skip(88)?;
        }
        if sub_lvl[i] {
            r.skip(8)?;
        }
    }
    Ok(ptl)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vps {
    pub id: u8,
    pub max_layers_minus1: u8,
    pub max_sub_layers_minus1: u8,
    pub ptl: ProfileTierLevel,
}

pub fn parse_vps(nal: &[u8]) -> Result<Vps> {
    let h = parse_nal_header(nal)?;
    if h.nal_type != 32 {
        return Err("NAL không phải VPS");
    }
    let data = rbsp(nal);
    let r = &mut Bits::from_rbsp(&data);
    let id = r.u(4)? as u8;
    let _base_internal = r.bit()?;
    let _base_available = r.bit()?;
    let max_layers_minus1 = r.u(6)? as u8;
    let max_sub_layers_minus1 = r.u(3)? as u8;
    if max_sub_layers_minus1 > 6 {
        return Err("vps_max_sub_layers_minus1 vượt giới hạn");
    }
    let _temporal_nesting = r.bit()?;
    r.u(16)?; // vps_reserved_0xffff_16bits
    let ptl = parse_ptl(r, true, max_sub_layers_minus1)?;
    Ok(Vps { id, max_layers_minus1, max_sub_layers_minus1, ptl })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShortTermRps {
    pub num_negative_pics: u8,
    pub num_positive_pics: u8,
    pub num_delta_pocs: u8,
    pub delta_poc: [i32; 16],
    pub used: [bool; 16],
}

fn parse_st_rps<S: BitSource>(
    r: &mut BitReader<S>,
    st_rps_idx: usize,
    num_sps_sets: usize,
    sets: &[ShortTermRps],
) -> Result<(ShortTermRps, u8)> {
    let inter = if st_rps_idx != 0 { r.bit()? } else { false };
    let mut s = ShortTermRps::default();
    if inter {
        let delta_idx_minus1 = if st_rps_idx == num_sps_sets {
            r.ue_max(st_rps_idx as u32 - 1)? as usize
        } else {
            0
        };
        let ref_idx = st_rps_idx.checked_sub(1 + delta_idx_minus1).ok_or("ref_rps_idx âm")?;
        let rref = sets.get(ref_idx).ok_or("thiếu reference RPS")?;
        let delta_rps_sign = r.bit()?;
        let abs_delta_rps_minus1 = r.ue_max(32767)? as i32;
        let delta_rps = (1 - 2 * i32::from(delta_rps_sign)) * (abs_delta_rps_minus1 + 1);
        let n_ref = usize::from(rref.num_delta_pocs);
        let mut used_by_curr = [false; 17];
        let mut use_delta = [false; 17];
        for j in 0..=n_ref {
            used_by_curr[j] = r.bit()?;
            use_delta[j] = if !used_by_curr[j] { r.bit()? } else { true };
        }
        // Xây danh sách âm trước (theo thứ tự H.265 7-61), rồi dương (7-62).
        let mut i = 0usize;
        let ref_neg = usize::from(rref.num_negative_pics);
        let ref_pos = usize::from(rref.num_positive_pics);
        for k in (0..ref_pos).rev() {
            let j = ref_neg + k;
            let d = rref.delta_poc[j] + delta_rps;
            if d < 0 && use_delta[j] {
                if i >= 16 {
                    return Err("quá nhiều delta POC trong RPS");
                }
                s.delta_poc[i] = d;
                s.used[i] = used_by_curr[j];
                i += 1;
            }
        }
        if delta_rps < 0 && use_delta[n_ref] {
            if i >= 16 {
                return Err("quá nhiều delta POC trong RPS");
            }
            s.delta_poc[i] = delta_rps;
            s.used[i] = used_by_curr[n_ref];
            i += 1;
        }
        for j in 0..ref_neg {
            let d = rref.delta_poc[j] + delta_rps;
            if d < 0 && use_delta[j] {
                if i >= 16 {
                    return Err("quá nhiều delta POC trong RPS");
                }
                s.delta_poc[i] = d;
                s.used[i] = used_by_curr[j];
                i += 1;
            }
        }
        s.num_negative_pics = i as u8;

        for j in (0..ref_neg).rev() {
            let d = rref.delta_poc[j] + delta_rps;
            if d > 0 && use_delta[j] {
                if i >= 16 {
                    return Err("quá nhiều delta POC trong RPS");
                }
                s.delta_poc[i] = d;
                s.used[i] = used_by_curr[j];
                i += 1;
            }
        }
        if delta_rps > 0 && use_delta[n_ref] {
            if i >= 16 {
                return Err("quá nhiều delta POC trong RPS");
            }
            s.delta_poc[i] = delta_rps;
            s.used[i] = used_by_curr[n_ref];
            i += 1;
        }
        for k in 0..ref_pos {
            let j = ref_neg + k;
            let d = rref.delta_poc[j] + delta_rps;
            if d > 0 && use_delta[j] {
                if i >= 16 {
                    return Err("quá nhiều delta POC trong RPS");
                }
                s.delta_poc[i] = d;
                s.used[i] = used_by_curr[j];
                i += 1;
            }
        }
        s.num_positive_pics = (i - usize::from(s.num_negative_pics)) as u8;
        s.num_delta_pocs = i as u8;
        Ok((s, rref.num_delta_pocs))
    } else {
        s.num_negative_pics = r.ue_max(15)? as u8;
        s.num_positive_pics = r.ue_max(15)? as u8;
        s.num_delta_pocs = s.num_negative_pics + s.num_positive_pics;
        if s.num_delta_pocs > 15 {
            return Err("quá nhiều ảnh tham chiếu ngắn hạn");
        }
        let mut prev = 0i32;
        let neg = usize::from(s.num_negative_pics);
        for i in 0..neg {
            let d = r.ue_max(32767)? as i32 + 1;
            prev -= d;
            s.delta_poc[i] = prev;
            s.used[i] = r.bit()?;
        }
        prev = 0;
        for i in neg..usize::from(s.num_delta_pocs) {
            let d = r.ue_max(32767)? as i32 + 1;
            prev += d;
            s.delta_poc[i] = prev;
            s.used[i] = r.bit()?;
        }
        Ok((s, 0))
    }
}

fn skip_scaling_list_data(r: &mut Bits<'_>) -> Result<()> {
    for size_id in 0..4u32 {
        let count = if size_id == 3 { 2 } else { 6 };
        for _ in 0..count {
            let pred_mode = r.bit()?;
            if !pred_mode {
                r.ue_max(5)?; // scaling_list_pred_matrix_id_delta
            } else {
                let coef_num = 64usize.min(1usize << (4 + (size_id << 1)));
                if size_id > 1 {
                    r.se()?; // scaling_list_dc_coef_minus8
                }
                for _ in 0..coef_num {
                    r.se()?; // scaling_list_delta_coef
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sps {
    pub vps_id: u8,
    pub max_sub_layers_minus1: u8,
    pub ptl: ProfileTierLevel,
    pub id: u8,
    pub chroma_format_idc: u8,
    pub separate_colour_plane: bool,
    pub pic_width: u32,
    pub pic_height: u32,
    pub width: u32,
    pub height: u32,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub log2_max_poc_lsb_minus4: u8,
    pub max_dec_pic_buffering_minus1: u8,
    pub max_num_reorder_pics: u8,
    pub log2_min_luma_cb_size_minus3: u8,
    pub log2_diff_max_min_luma_cb_size: u8,
    pub log2_min_transform_size_minus2: u8,
    pub log2_diff_max_min_transform_size: u8,
    pub max_transform_hierarchy_depth_inter: u8,
    pub max_transform_hierarchy_depth_intra: u8,
    pub scaling_list_enabled: bool,
    pub scaling_list_present: bool,
    pub amp_enabled: bool,
    pub sao_enabled: bool,
    pub pcm_enabled: bool,
    pub pcm_sample_bit_depth_luma_minus1: u8,
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    pub log2_min_pcm_cb_size_minus3: u8,
    pub log2_diff_max_min_pcm_cb_size: u8,
    pub pcm_loop_filter_disabled: bool,
    pub short_term_rps: Vec<ShortTermRps>,
    pub long_term_ref_pics_present: bool,
    pub num_long_term_ref_pics_sps: u8,
    pub sps_temporal_mvp_enabled: bool,
    pub strong_intra_smoothing_enabled: bool,
    pub full_range: Option<bool>,
    pub matrix: Option<u8>,
}

impl Sps {
    pub fn min_cb_size(&self) -> u32 {
        1u32 << (self.log2_min_luma_cb_size_minus3 + 3)
    }

    pub fn ctb_size(&self) -> u32 {
        1u32 << (self.log2_min_luma_cb_size_minus3 + 3 + self.log2_diff_max_min_luma_cb_size)
    }

    pub fn pic_size_in_ctbs_y(&self) -> u32 {
        let ctb = self.ctb_size();
        let w = self.pic_width.div_ceil(ctb);
        let h = self.pic_height.div_ceil(ctb);
        w * h
    }
}

pub fn parse_sps(nal: &[u8]) -> Result<Sps> {
    let h = parse_nal_header(nal)?;
    if h.nal_type != 33 {
        return Err("NAL không phải SPS");
    }
    let data = rbsp(nal);
    let r = &mut Bits::from_rbsp(&data);
    let mut s = Sps {
        vps_id: r.u(4)? as u8,
        max_sub_layers_minus1: r.u(3)? as u8,
        ..Sps::default()
    };
    if s.max_sub_layers_minus1 > 6 {
        return Err("sps_max_sub_layers_minus1 vượt giới hạn");
    }
    let _temporal_nesting = r.bit()?;
    s.ptl = parse_ptl(r, true, s.max_sub_layers_minus1)?;
    s.id = r.ue_max(15)? as u8;
    s.chroma_format_idc = r.ue_max(3)? as u8;
    if s.chroma_format_idc == 3 {
        s.separate_colour_plane = r.bit()?;
    }
    s.pic_width = r.ue_max(16384)?;
    s.pic_height = r.ue_max(16384)?;
    if s.pic_width == 0 || s.pic_height == 0 {
        return Err("kích thước HEVC bằng 0");
    }
    let mut crop = [0u32; 4];
    if r.bit()? {
        for c in &mut crop {
            *c = r.ue_max(4096)?;
        }
    }
    let sub_w = if matches!(s.chroma_format_idc, 1 | 2) { 2 } else { 1 };
    let sub_h = if s.chroma_format_idc == 1 { 2 } else { 1 };
    s.width = s.pic_width.checked_sub(sub_w * (crop[0] + crop[1])).ok_or("crop HEVC sai")?;
    s.height = s.pic_height.checked_sub(sub_h * (crop[2] + crop[3])).ok_or("crop HEVC sai")?;

    s.bit_depth_luma_minus8 = r.ue_max(8)? as u8;
    s.bit_depth_chroma_minus8 = r.ue_max(8)? as u8;
    s.log2_max_poc_lsb_minus4 = r.ue_max(12)? as u8;
    let sub_ordering = r.bit()?;
    let start_sub = if sub_ordering { 0 } else { s.max_sub_layers_minus1 };
    for _ in start_sub..=s.max_sub_layers_minus1 {
        s.max_dec_pic_buffering_minus1 = r.ue_max(15)? as u8;
        s.max_num_reorder_pics = r.ue_max(15)? as u8;
        r.ue()?; // max_latency_increase_plus1
    }
    s.log2_min_luma_cb_size_minus3 = r.ue_max(3)? as u8;
    s.log2_diff_max_min_luma_cb_size = r.ue_max(3)? as u8;
    s.log2_min_transform_size_minus2 = r.ue_max(3)? as u8;
    s.log2_diff_max_min_transform_size = r.ue_max(3)? as u8;
    s.max_transform_hierarchy_depth_inter = r.ue_max(4)? as u8;
    s.max_transform_hierarchy_depth_intra = r.ue_max(4)? as u8;
    s.scaling_list_enabled = r.bit()?;
    if s.scaling_list_enabled && r.bit()? {
        s.scaling_list_present = true;
        skip_scaling_list_data(r)?;
    }
    s.amp_enabled = r.bit()?;
    s.sao_enabled = r.bit()?;
    s.pcm_enabled = r.bit()?;
    if s.pcm_enabled {
        s.pcm_sample_bit_depth_luma_minus1 = r.u(4)? as u8;
        s.pcm_sample_bit_depth_chroma_minus1 = r.u(4)? as u8;
        s.log2_min_pcm_cb_size_minus3 = r.ue_max(3)? as u8;
        s.log2_diff_max_min_pcm_cb_size = r.ue_max(3)? as u8;
        s.pcm_loop_filter_disabled = r.bit()?;
    }
    let n_rps = r.ue_max(64)? as usize;
    s.short_term_rps.reserve(n_rps);
    for idx in 0..n_rps {
        let (rps, _) = parse_st_rps(r, idx, n_rps, &s.short_term_rps)?;
        s.short_term_rps.push(rps);
    }
    s.long_term_ref_pics_present = r.bit()?;
    if s.long_term_ref_pics_present {
        s.num_long_term_ref_pics_sps = r.ue_max(32)? as u8;
        let bits = u32::from(s.log2_max_poc_lsb_minus4) + 4 + 1;
        for _ in 0..s.num_long_term_ref_pics_sps {
            r.skip(bits)?;
        }
    }
    s.sps_temporal_mvp_enabled = r.bit()?;
    s.strong_intra_smoothing_enabled = r.bit()?;
    if r.bit()? {
        // VUI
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
                r.u(16)?; // colour_primaries, transfer_characteristics
                s.matrix = Some(r.u(8)? as u8);
            }
        }
    }
    Ok(s)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pps {
    pub id: u8,
    pub sps_id: u8,
    pub dependent_slice_segments_enabled: bool,
    pub output_flag_present: bool,
    pub num_extra_slice_header_bits: u8,
    pub sign_data_hiding_enabled: bool,
    pub cabac_init_present: bool,
    pub num_ref_idx_l0_default_active_minus1: u8,
    pub num_ref_idx_l1_default_active_minus1: u8,
    pub init_qp_minus26: i8,
    pub constrained_intra_pred: bool,
    pub transform_skip_enabled: bool,
    pub cu_qp_delta_enabled: bool,
    pub diff_cu_qp_delta_depth: u8,
    pub cb_qp_offset: i8,
    pub cr_qp_offset: i8,
    pub slice_chroma_qp_offsets_present: bool,
    pub weighted_pred: bool,
    pub weighted_bipred: bool,
    pub transquant_bypass_enabled: bool,
    pub tiles_enabled: bool,
    pub entropy_coding_sync_enabled: bool,
    pub uniform_spacing: bool,
    pub num_tile_columns_minus1: u8,
    pub num_tile_rows_minus1: u8,
    pub column_width_minus1: [u16; 19],
    pub row_height_minus1: [u16; 21],
    pub loop_filter_across_tiles_enabled: bool,
    pub loop_filter_across_slices_enabled: bool,
    pub deblocking_filter_control_present: bool,
    pub deblocking_filter_override_enabled: bool,
    pub deblocking_filter_disabled: bool,
    pub beta_offset_div2: i8,
    pub tc_offset_div2: i8,
    pub scaling_list_present: bool,
    pub lists_modification_present: bool,
    pub log2_parallel_merge_level_minus2: u8,
    pub slice_segment_header_extension_present: bool,
}

pub fn parse_pps(nal: &[u8], sps: &Sps) -> Result<Pps> {
    let h = parse_nal_header(nal)?;
    if h.nal_type != 34 {
        return Err("NAL không phải PPS");
    }
    let data = rbsp(nal);
    let r = &mut Bits::from_rbsp(&data);
    let mut p = Pps {
        id: r.ue_max(63)? as u8,
        sps_id: r.ue_max(15)? as u8,
        // Giá trị suy ra khi không có trong bitstream (H.265 7.4.3.3).
        loop_filter_across_tiles_enabled: true,
        uniform_spacing: true,
        ..Pps::default()
    };
    if p.sps_id != sps.id {
        return Err("PPS trỏ tới SPS khác");
    }
    p.dependent_slice_segments_enabled = r.bit()?;
    p.output_flag_present = r.bit()?;
    p.num_extra_slice_header_bits = r.u(3)? as u8;
    p.sign_data_hiding_enabled = r.bit()?;
    p.cabac_init_present = r.bit()?;
    p.num_ref_idx_l0_default_active_minus1 = r.ue_max(14)? as u8;
    p.num_ref_idx_l1_default_active_minus1 = r.ue_max(14)? as u8;
    p.init_qp_minus26 = r.se()?.clamp(-128, 127) as i8;
    p.constrained_intra_pred = r.bit()?;
    p.transform_skip_enabled = r.bit()?;
    p.cu_qp_delta_enabled = r.bit()?;
    if p.cu_qp_delta_enabled {
        p.diff_cu_qp_delta_depth = r.ue_max(3)? as u8;
    }
    p.cb_qp_offset = r.se()?.clamp(-12, 12) as i8;
    p.cr_qp_offset = r.se()?.clamp(-12, 12) as i8;
    p.slice_chroma_qp_offsets_present = r.bit()?;
    p.weighted_pred = r.bit()?;
    p.weighted_bipred = r.bit()?;
    p.transquant_bypass_enabled = r.bit()?;
    p.tiles_enabled = r.bit()?;
    p.entropy_coding_sync_enabled = r.bit()?;
    if p.tiles_enabled {
        p.num_tile_columns_minus1 = r.ue_max(18)? as u8;
        p.num_tile_rows_minus1 = r.ue_max(20)? as u8;
        p.uniform_spacing = r.bit()?;
        let cols = usize::from(p.num_tile_columns_minus1) + 1;
        let rows = usize::from(p.num_tile_rows_minus1) + 1;
        if !p.uniform_spacing {
            // Cột/hàng cuối không ghi trong bitstream: suy ra từ số CTB còn lại (như FFmpeg).
            let ctb = sps.ctb_size();
            let mut left_w = sps.pic_width.div_ceil(ctb);
            let mut left_h = sps.pic_height.div_ceil(ctb);
            for i in 0..cols - 1 {
                let v = r.ue_max(4095)?;
                left_w = left_w.checked_sub(v + 1).filter(|&x| x > 0).ok_or("độ rộng tile sai")?;
                p.column_width_minus1[i] = v as u16;
            }
            for i in 0..rows - 1 {
                let v = r.ue_max(4095)?;
                left_h = left_h.checked_sub(v + 1).filter(|&x| x > 0).ok_or("độ cao tile sai")?;
                p.row_height_minus1[i] = v as u16;
            }
            p.column_width_minus1[cols - 1] = (left_w - 1) as u16;
            p.row_height_minus1[rows - 1] = (left_h - 1) as u16;
        }
        p.loop_filter_across_tiles_enabled = r.bit()?;
    }
    p.loop_filter_across_slices_enabled = r.bit()?;
    p.deblocking_filter_control_present = r.bit()?;
    if p.deblocking_filter_control_present {
        p.deblocking_filter_override_enabled = r.bit()?;
        p.deblocking_filter_disabled = r.bit()?;
        if !p.deblocking_filter_disabled {
            p.beta_offset_div2 = r.se()?.clamp(-6, 6) as i8;
            p.tc_offset_div2 = r.se()?.clamp(-6, 6) as i8;
        }
    }
    p.scaling_list_present = r.bit()?;
    if p.scaling_list_present {
        skip_scaling_list_data(r)?;
    }
    p.lists_modification_present = r.bit()?;
    p.log2_parallel_merge_level_minus2 = r.ue_max(4)? as u8;
    p.slice_segment_header_extension_present = r.bit()?;
    Ok(p)
}

#[derive(Debug, Clone, Default)]
pub struct Slice {
    pub nal_type: u8,
    pub temporal_id: u8,
    pub idr: bool,
    pub irap: bool,
    pub first_slice: bool,
    pub dependent: bool,
    /// Trong HEVC: 0 = B, 1 = P, 2 = I.
    pub slice_type: u8,
    pub poc_lsb: u32,
    pub rps: ShortTermRps,
    pub st_rps_bits: u16,
    pub ref_rps_num_delta_pocs: u8,
    pub num_ref_idx_l0: u8,
}

pub fn parse_slice(nal: &[u8], sps: &Sps, pps: &Pps) -> Result<Slice> {
    let nh = parse_nal_header(nal)?;
    if !is_vcl(nh.nal_type) {
        return Err("NAL không phải slice HEVC");
    }
    let r = &mut BitReader { src: RbspBits::new(nal) };
    let mut s = Slice {
        nal_type: nh.nal_type,
        temporal_id: nh.temporal_id,
        idr: is_idr(nh.nal_type),
        irap: is_irap(nh.nal_type),
        first_slice: r.bit()?,
        ..Slice::default()
    };
    if s.irap {
        r.bit()?; // no_output_of_prior_pics_flag
    }
    if r.ue_max(63)? as u8 != pps.id {
        return Err("slice trỏ tới PPS khác");
    }
    if !s.first_slice {
        if pps.dependent_slice_segments_enabled {
            s.dependent = r.bit()?;
        }
        let addr_bits = ceil_log2(sps.pic_size_in_ctbs_y() as usize);
        r.skip(addr_bits)?; // slice_segment_address
        if s.dependent {
            return Ok(s);
        }
    }
    if pps.num_extra_slice_header_bits > 0 {
        r.skip(u32::from(pps.num_extra_slice_header_bits))?;
    }
    s.slice_type = r.ue_max(2)? as u8;
    if pps.output_flag_present {
        r.bit()?; // pic_output_flag
    }
    if sps.separate_colour_plane {
        r.u(2)?;
    }
    if !s.idr {
        s.poc_lsb = r.u(u32::from(sps.log2_max_poc_lsb_minus4) + 4)?;
        let st_from_sps = r.bit()?;
        if !st_from_sps {
            let b0 = r.src.bits_read;
            let n = sps.short_term_rps.len();
            let (rps, ref_n) = parse_st_rps(r, n, n, &sps.short_term_rps)?;
            s.st_rps_bits = (r.src.bits_read - b0) as u16;
            s.rps = rps;
            s.ref_rps_num_delta_pocs = ref_n;
        } else {
            let n = sps.short_term_rps.len();
            if n == 0 {
                return Err("slice dùng short_term_ref_pic_set_sps_flag nhưng SPS không có RPS");
            }
            let idx = if n > 1 { r.u(ceil_log2(n))? as usize } else { 0 };
            let rps = *sps.short_term_rps.get(idx).ok_or("chỉ số RPS ngoài phạm vi")?;
            s.rps = rps;
        }
        if sps.long_term_ref_pics_present {
            return Err("chưa hỗ trợ tham chiếu dài hạn trong HEVC");
        }
        if sps.sps_temporal_mvp_enabled {
            r.bit()?; // slice_temporal_mvp_enabled_flag
        }
    }
    if sps.sao_enabled {
        r.bit()?; // slice_sao_luma_flag
        let chroma_array_type = if sps.separate_colour_plane { 0 } else { sps.chroma_format_idc };
        if chroma_array_type != 0 {
            r.bit()?; // slice_sao_chroma_flag
        }
    }
    if s.slice_type != 2 {
        s.num_ref_idx_l0 = pps.num_ref_idx_l0_default_active_minus1 + 1;
        if r.bit()? {
            s.num_ref_idx_l0 = r.ue_max(14)? as u8 + 1;
            if s.slice_type == 0 {
                r.ue_max(14)?;
            }
        }
    }
    Ok(s)
}

#[derive(Debug, Default)]
pub struct Report {
    pub vps: Option<Vps>,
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

/// Kiểm tra luồng HEVC từng NAL một trước khi đóng gói thành `.rwp` v3.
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

    pub fn vps(&self) -> Option<&Vps> {
        self.rep.vps.as_ref()
    }

    pub fn sps(&self) -> Option<&Sps> {
        self.rep.sps.as_ref()
    }

    pub fn feed(&mut self, nal: &[u8]) -> Result<()> {
        if nal.is_empty() {
            return Ok(());
        }
        let h = parse_nal_header(nal)?;
        let rep = &mut self.rep;
        match h.nal_type {
            32 => {
                let v = parse_vps(nal)?;
                rep.require(v.ptl.profile_idc == 1, "profile không phải Main");
                let same = match &rep.vps {
                    Some(old) => *old == v,
                    None => true,
                };
                rep.require(same, "VPS đổi giữa chừng");
                rep.vps = Some(v);
            }
            33 => {
                let s = parse_sps(nal)?;
                rep.require(s.ptl.profile_idc == 1, "profile không phải Main");
                rep.require(
                    s.chroma_format_idc == 1
                        && !s.separate_colour_plane
                        && s.bit_depth_luma_minus8 == 0
                        && s.bit_depth_chroma_minus8 == 0,
                    "không phải 8-bit 4:2:0",
                );
                rep.require(
                    s.ptl.progressive_source && !s.ptl.interlaced_source,
                    "video interlaced",
                );
                rep.require(s.max_num_reorder_pics == 0, "có sắp xếp lại khung (B-frame)");
                rep.require(s.max_dec_pic_buffering_minus1 <= 1, "hơn 1 khung tham chiếu");
                let ok_dim = (128..=8192).contains(&s.width)
                    && (128..=8192).contains(&s.height)
                    && s.width % 2 == 0
                    && s.height % 2 == 0
                    && s.pic_width % 8 == 0
                    && s.pic_height % 8 == 0;
                rep.require(ok_dim, "kích thước ngoài khoảng 128..=8192 (pic_width/height bội 8)");
                rep.require(s.full_range != Some(true), "dải màu full, cần 16-235");
                rep.require(
                    s.matrix.is_none() || matches!(s.matrix, Some(0 | 1 | 2)),
                    "ma trận màu không phải BT.709",
                );
                // Player chỉ nộp ma trận lượng tử phẳng: cả bảng mặc định (enabled, không có dữ liệu) cũng không phẳng.
                rep.require(
                    !s.scaling_list_enabled && !s.scaling_list_present,
                    "có bảng lượng tử riêng (chưa hỗ trợ)",
                );
                rep.require(!s.long_term_ref_pics_present, "có tham chiếu dài hạn");
                let same = match &rep.sps {
                    Some(old) => *old == s,
                    None => true,
                };
                rep.require(same, "SPS đổi giữa chừng");
                rep.sps = Some(s);
            }
            34 => {
                let p = parse_pps(nal, rep.sps.as_ref().ok_or("PPS đứng trước SPS")?)?;
                rep.require(!p.scaling_list_present, "có bảng lượng tử riêng (chưa hỗ trợ)");
                // `.rwp` chỉ lưu một PPS.
                rep.require(self.pps.as_ref().is_none_or(|old| *old == p), "PPS đổi giữa chừng");
                self.pps = Some(p);
            }
            0..=21 => {
                let sps = rep.sps.as_ref().ok_or("slice đứng trước SPS")?;
                let s = parse_slice(nal, sps, self.pps.as_ref().ok_or("slice đứng trước PPS")?)?;
                if s.first_slice {
                    rep.require(rep.pictures > 0 || s.idr, "khung đầu không phải IDR");
                    rep.pictures += 1;
                    rep.idr += u32::from(s.idr);
                    self.gop = if s.idr { 1 } else { self.gop + 1 };
                    rep.max_gop = rep.max_gop.max(self.gop);
                }
                if !s.dependent {
                    rep.require(s.slice_type != 0, "có B-frame");
                    rep.require(s.num_ref_idx_l0 <= 1, "slice dùng hơn 1 khung tham chiếu");
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Report> {
        self.rep.require(self.rep.vps.is_some(), "thiếu VPS");
        self.rep.require(self.rep.pictures > 0, "không có khung hình nào");
        Ok(self.rep)
    }
}

pub fn check(data: &[u8]) -> Result<Report> {
    let mut c = Checker::new();
    for nal in nal_units(data) {
        c.feed(nal)?;
    }
    c.finish()
}
