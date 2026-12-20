//! Tham số DXVA cho H.265/HEVC (slice ngắn), POC và khung tham chiếu. Không phụ thuộc Windows.
//! Cấu trúc khớp `dxva.h` (232 byte cho `DXVA_PicParams_HEVC`); cách điền theo `dxva2_hevc.c`
//! của FFmpeg và đặc tả DXVA HEVC của Microsoft.

use crate::{is_rasl_or_radl, parse_slice, Pps, Result, Slice, Sps};

pub const START_CODE: [u8; 3] = [0, 0, 1];
const ALIGN: usize = 128;
/// Số mặt khi chỉ chạy thử `Session` (không có GPU); bằng số mặt player dùng.
pub const SURFACES_DRY_RUN: u8 = 4;

/// `DXVA_PicParams_HEVC` (232 byte).
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
    pub pic_width_in_min_cbs_y: u16,
    pub pic_height_in_min_cbs_y: u16,
    pub format_and_sequence_info_flags: u16,
    pub curr_pic: u8,
    pub sps_max_dec_pic_buffering_minus1: u8,
    pub log2_min_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_luma_coding_block_size: u8,
    pub log2_min_transform_block_size_minus2: u8,
    pub log2_diff_max_min_transform_block_size: u8,
    pub max_transform_hierarchy_depth_inter: u8,
    pub max_transform_hierarchy_depth_intra: u8,
    pub num_short_term_ref_pic_sets: u8,
    pub num_long_term_ref_pics_sps: u8,
    pub num_ref_idx_l0_default_active_minus1: u8,
    pub num_ref_idx_l1_default_active_minus1: u8,
    pub init_qp_minus26: i8,
    pub uc_num_delta_pocs_of_ref_rps_idx: u8,
    pub w_num_bits_for_short_term_rps_in_slice: u16,
    pub reserved_bits2: u16,
    pub dw_coding_param_tool_flags: u32,
    pub dw_coding_setting_picture_property_flags: u32,
    pub pps_cb_qp_offset: i8,
    pub pps_cr_qp_offset: i8,
    pub num_tile_columns_minus1: u8,
    pub num_tile_rows_minus1: u8,
    pub column_width_minus1: [u16; 19],
    pub row_height_minus1: [u16; 21],
    pub diff_cu_qp_delta_depth: u8,
    pub pps_beta_offset_div2: i8,
    pub pps_tc_offset_div2: i8,
    pub log2_parallel_merge_level_minus2: u8,
    pub curr_pic_order_cnt_val: i32,
    pub ref_pic_list: [u8; 15],
    pub reserved_bits5: u8,
    pub pic_order_cnt_val_list: [i32; 15],
    pub ref_pic_set_st_curr_before: [u8; 8],
    pub ref_pic_set_st_curr_after: [u8; 8],
    pub ref_pic_set_lt_curr: [u8; 8],
    pub reserved_bits6: u16,
    pub reserved_bits7: u16,
    pub status_report_feedback_number: u32,
}

impl Default for PicParams {
    fn default() -> Self {
        let mut p: PicParams = unsafe { std::mem::zeroed() };
        p.ref_pic_list = [0xFF; 15];
        p.ref_pic_set_st_curr_before = [0xFF; 8];
        p.ref_pic_set_st_curr_after = [0xFF; 8];
        p.ref_pic_set_lt_curr = [0xFF; 8];
        p
    }
}

/// `DXVA_Qmatrix_HEVC` (1000 byte).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Qmatrix {
    pub uc_scaling_lists0: [[u8; 16]; 6],
    pub uc_scaling_lists1: [[u8; 64]; 6],
    pub uc_scaling_lists2: [[u8; 64]; 6],
    pub uc_scaling_lists3: [[u8; 64]; 2],
    pub uc_scaling_list_dc_coef_size_id2: [u8; 6],
    pub uc_scaling_list_dc_coef_size_id3: [u8; 2],
}

pub const FLAT_QMATRIX: Qmatrix = Qmatrix {
    uc_scaling_lists0: [[16; 16]; 6],
    uc_scaling_lists1: [[16; 64]; 6],
    uc_scaling_lists2: [[16; 64]; 6],
    uc_scaling_lists3: [[16; 64]; 2],
    uc_scaling_list_dc_coef_size_id2: [16; 6],
    uc_scaling_list_dc_coef_size_id3: [16; 2],
};

/// `DXVA_Slice_HEVC_Short` (10 byte).
#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct SliceShort {
    pub bs_nal_unit_data_location: u32,
    pub slice_bytes_in_buffer: u32,
    pub bad_slice_chopping: u16,
}

/// Kích thước mặt NV12 cho HEVC: đặc tả DXVA HEVC yêu cầu bội số 128 (FFmpeg `dxva2.c` cũng làm vậy).
/// `SampleWidth/Height` của decoder vẫn là kích thước mã hóa; phần đệm bị cắt bởi vùng nguồn của swapchain.
pub fn surface_size(coded_w: u32, coded_h: u32) -> (u32, u32) {
    (coded_w.next_multiple_of(128), coded_h.next_multiple_of(128))
}

fn bytes_of<T>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

impl PicParams {
    pub fn as_bytes(&self) -> &[u8] {
        bytes_of(std::slice::from_ref(self))
    }
}

impl Qmatrix {
    pub fn as_bytes(&self) -> &[u8] {
        bytes_of(std::slice::from_ref(self))
    }
}

pub fn slices_as_bytes(s: &[SliceShort]) -> &[u8] {
    bytes_of(s)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PocState {
    prev_msb: i64,
    prev_lsb: i64,
}

impl PocState {
    pub fn next(&mut self, sps: &Sps, s: &Slice) -> Result<i32> {
        let poc = if s.idr {
            self.prev_msb = 0;
            self.prev_lsb = 0;
            0
        } else {
            let max = 1i64 << (sps.log2_max_poc_lsb_minus4 + 4);
            let lsb = i64::from(s.poc_lsb);
            let msb = if lsb < self.prev_lsb && self.prev_lsb - lsb >= max / 2 {
                self.prev_msb + max
            } else if lsb > self.prev_lsb && lsb - self.prev_lsb > max / 2 {
                self.prev_msb - max
            } else {
                self.prev_msb
            };
            if s.temporal_id == 0 && !is_rasl_or_radl(s.nal_type) && !matches!(s.nal_type, 0 | 2 | 4 | 6 | 8) {
                self.prev_msb = msb;
                self.prev_lsb = lsb;
            }
            msb + lsb
        };
        i32::try_from(poc).map_err(|_| "POC HEVC tràn số")
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RefFrame {
    pub surface: u8,
    pub poc: i32,
}

pub struct Picture {
    pub surface: u8,
    pub idr: bool,
    pub is_ref: bool,
    pub poc: i32,
    pub pic: PicParams,
    poc_next: PocState,
}

pub fn is_slice(nal: &[u8]) -> bool {
    nal.first().is_some_and(|b| ((b >> 1) & 0x3F) < 32)
}

pub struct Session {
    sps: Sps,
    pps: Pps,
    surfaces: u8,
    poc: PocState,
    reference: Option<RefFrame>,
    feedback: u32,
}

impl Session {
    pub fn new(sps: Sps, pps: Pps, surfaces: u8) -> Result<Session> {
        if !(3..=127).contains(&surfaces) {
            return Err("số mặt giải mã không hợp lệ");
        }
        if sps.chroma_format_idc != 1
            || sps.separate_colour_plane
            || sps.bit_depth_luma_minus8 != 0
            || sps.bit_depth_chroma_minus8 != 0
        {
            return Err("chỉ hỗ trợ HEVC Main 8-bit 4:2:0");
        }
        if sps.max_num_reorder_pics != 0 {
            return Err("không hỗ trợ sắp xếp lại khung (B-frame)");
        }
        if sps.max_dec_pic_buffering_minus1 > 1 {
            return Err("chỉ hỗ trợ tối đa 1 khung tham chiếu");
        }
        if sps.long_term_ref_pics_present {
            return Err("chưa hỗ trợ tham chiếu dài hạn");
        }
        if sps.scaling_list_enabled || sps.scaling_list_present || pps.scaling_list_present {
            return Err("chưa hỗ trợ bảng lượng tử riêng");
        }
        Ok(Session { sps, pps, surfaces, poc: PocState::default(), reference: None, feedback: 0 })
    }

    pub fn reset(&mut self) {
        self.poc = PocState::default();
        self.reference = None;
    }

    pub fn reference(&self) -> Option<RefFrame> {
        self.reference
    }

    pub fn pick_surface(&self, in_use: &[u8]) -> Result<u8> {
        let busy = |i: u8| in_use.contains(&i) || self.reference.is_some_and(|r| r.surface == i);
        (0..self.surfaces).find(|&i| !busy(i)).ok_or("không còn mặt trống để giải mã")
    }

    pub fn begin_picture(&mut self, slices: &[&[u8]], in_use: &[u8]) -> Result<Picture> {
        let (head, rest) = slices.split_first().ok_or("khung không có slice")?;
        let first = parse_slice(head, &self.sps, &self.pps)?;
        if !first.first_slice {
            return Err("khung thiếu slice đầu");
        }
        if first.slice_type == 0 {
            return Err("không hỗ trợ B slice");
        }
        if first.num_ref_idx_l0 > 1 {
            return Err("chỉ hỗ trợ 1 khung tham chiếu");
        }
        for nal in rest {
            let s = parse_slice(nal, &self.sps, &self.pps)?;
            if s.first_slice {
                return Err("nhiều khung trong một gói");
            }
            if !s.dependent {
                if s.slice_type == 0 {
                    return Err("không hỗ trợ B slice");
                }
                if s.num_ref_idx_l0 > 1 {
                    return Err("chỉ hỗ trợ 1 khung tham chiếu");
                }
            }
        }
        let is_ref = !matches!(first.nal_type, 0 | 2 | 4 | 6 | 8);
        let intra = first.slice_type == 2 || first.irap;
        let reference = if first.idr { None } else { self.reference };
        if reference.is_none() && !intra {
            return Err("khung P không có khung tham chiếu");
        }
        let surface = self.pick_surface(in_use)?;
        let mut poc_next = self.poc;
        let poc = poc_next.next(&self.sps, &first)?;

        self.feedback = self.feedback.wrapping_add(1).max(1);
        let mut pp = PicParams {
            curr_pic: surface,
            curr_pic_order_cnt_val: poc,
            status_report_feedback_number: self.feedback,
            ..PicParams::default()
        };
        self.fill(&mut pp, &first, poc, reference)?;
        Ok(Picture { surface, idr: first.idr, is_ref, poc, pic: pp, poc_next })
    }

    pub fn finish_picture(&mut self, p: &Picture) {
        self.poc = p.poc_next;
        if p.is_ref {
            self.reference = Some(RefFrame { surface: p.surface, poc: p.poc });
        }
    }

    fn fill(&self, pp: &mut PicParams, s: &Slice, poc: i32, reference: Option<RefFrame>) -> Result<()> {
        let (sps, pps) = (&self.sps, &self.pps);
        let min_cb = sps.min_cb_size();
        pp.pic_width_in_min_cbs_y = (sps.pic_width / min_cb) as u16;
        pp.pic_height_in_min_cbs_y = (sps.pic_height / min_cb) as u16;
        pp.format_and_sequence_info_flags = u16::from(sps.chroma_format_idc)
            | u16::from(sps.separate_colour_plane) << 2
            | u16::from(sps.bit_depth_luma_minus8) << 3
            | u16::from(sps.bit_depth_chroma_minus8) << 6
            | u16::from(sps.log2_max_poc_lsb_minus4) << 9; // NoPicReordering/NoBiPred = 0 như FFmpeg
        pp.sps_max_dec_pic_buffering_minus1 = sps.max_dec_pic_buffering_minus1;
        pp.log2_min_luma_coding_block_size_minus3 = sps.log2_min_luma_cb_size_minus3;
        pp.log2_diff_max_min_luma_coding_block_size = sps.log2_diff_max_min_luma_cb_size;
        pp.log2_min_transform_block_size_minus2 = sps.log2_min_transform_size_minus2;
        pp.log2_diff_max_min_transform_block_size = sps.log2_diff_max_min_transform_size;
        pp.max_transform_hierarchy_depth_inter = sps.max_transform_hierarchy_depth_inter;
        pp.max_transform_hierarchy_depth_intra = sps.max_transform_hierarchy_depth_intra;
        pp.num_short_term_ref_pic_sets = sps.short_term_rps.len() as u8;
        pp.num_long_term_ref_pics_sps = sps.num_long_term_ref_pics_sps;
        pp.num_ref_idx_l0_default_active_minus1 = pps.num_ref_idx_l0_default_active_minus1;
        pp.num_ref_idx_l1_default_active_minus1 = pps.num_ref_idx_l1_default_active_minus1;
        pp.init_qp_minus26 = pps.init_qp_minus26;
        pp.uc_num_delta_pocs_of_ref_rps_idx = s.ref_rps_num_delta_pocs;
        pp.w_num_bits_for_short_term_rps_in_slice = s.st_rps_bits;

        pp.dw_coding_param_tool_flags = u32::from(sps.scaling_list_enabled)
            | u32::from(sps.amp_enabled) << 1
            | u32::from(sps.sao_enabled) << 2
            | u32::from(sps.pcm_enabled) << 3
            | u32::from(sps.pcm_sample_bit_depth_luma_minus1) << 4
            | u32::from(sps.pcm_sample_bit_depth_chroma_minus1) << 8
            | u32::from(sps.log2_min_pcm_cb_size_minus3) << 12
            | u32::from(sps.log2_diff_max_min_pcm_cb_size) << 14
            | u32::from(sps.pcm_loop_filter_disabled) << 16
            | u32::from(sps.long_term_ref_pics_present) << 17
            | u32::from(sps.sps_temporal_mvp_enabled) << 18
            | u32::from(sps.strong_intra_smoothing_enabled) << 19
            | u32::from(pps.dependent_slice_segments_enabled) << 20
            | u32::from(pps.output_flag_present) << 21
            | u32::from(pps.num_extra_slice_header_bits) << 22
            | u32::from(pps.sign_data_hiding_enabled) << 25
            | u32::from(pps.cabac_init_present) << 26;

        pp.dw_coding_setting_picture_property_flags = u32::from(pps.constrained_intra_pred)
            | u32::from(pps.transform_skip_enabled) << 1
            | u32::from(pps.cu_qp_delta_enabled) << 2
            | u32::from(pps.slice_chroma_qp_offsets_present) << 3
            | u32::from(pps.weighted_pred) << 4
            | u32::from(pps.weighted_bipred) << 5
            | u32::from(pps.transquant_bypass_enabled) << 6
            | u32::from(pps.tiles_enabled) << 7
            | u32::from(pps.entropy_coding_sync_enabled) << 8
            | u32::from(pps.uniform_spacing) << 9
            | u32::from(pps.tiles_enabled && pps.loop_filter_across_tiles_enabled) << 10
            | u32::from(pps.loop_filter_across_slices_enabled) << 11
            | u32::from(pps.deblocking_filter_override_enabled) << 12
            | u32::from(pps.deblocking_filter_disabled) << 13
            | u32::from(pps.lists_modification_present) << 14
            | u32::from(pps.slice_segment_header_extension_present) << 15
            | u32::from(s.irap) << 16
            | u32::from(s.idr) << 17
            | u32::from(s.irap) << 18; // IntraPicFlag: slice sau có thể là P dù slice đầu là I

        pp.pps_cb_qp_offset = pps.cb_qp_offset;
        pp.pps_cr_qp_offset = pps.cr_qp_offset;
        if pps.tiles_enabled {
            pp.num_tile_columns_minus1 = pps.num_tile_columns_minus1;
            pp.num_tile_rows_minus1 = pps.num_tile_rows_minus1;
            if !pps.uniform_spacing {
                pp.column_width_minus1 = pps.column_width_minus1;
                pp.row_height_minus1 = pps.row_height_minus1;
            }
        }
        pp.diff_cu_qp_delta_depth = pps.diff_cu_qp_delta_depth;
        pp.pps_beta_offset_div2 = pps.beta_offset_div2;
        pp.pps_tc_offset_div2 = pps.tc_offset_div2;
        pp.log2_parallel_merge_level_minus2 = pps.log2_parallel_merge_level_minus2;

        if let Some(r) = reference {
            let mut before_n = 0usize;
            let mut used_ref = false;
            // Một phần tử trong RefPicList0 và không sửa danh sách: chỉ ảnh đầu tiên (gần nhất) được tham chiếu
            // (H.265 8.3.4); các ảnh xa hơn còn giữ trong RPS (vd. x265) không cần nộp.
            let nearest_only = s.num_ref_idx_l0 == 1 && !pps.lists_modification_present;
            for j in 0..usize::from(s.rps.num_delta_pocs) {
                let want_poc = poc + s.rps.delta_poc[j];
                if want_poc == r.poc && s.rps.used[j] {
                    if !used_ref {
                        pp.ref_pic_list[0] = r.surface;
                        pp.pic_order_cnt_val_list[0] = r.poc;
                        used_ref = true;
                    }
                    if s.rps.delta_poc[j] < 0 && before_n < 8 {
                        pp.ref_pic_set_st_curr_before[before_n] = 0;
                        before_n += 1;
                    }
                } else if s.rps.used[j] && s.slice_type != 2 && !(nearest_only && used_ref) {
                    return Err("thiếu khung tham chiếu đúng POC");
                }
            }
        }
        Ok(())
    }
}

fn raw_len(slices: &[&[u8]]) -> usize {
    slices.iter().map(|s| START_CODE.len() + s.len()).sum()
}

pub fn write_bitstream_into(dst: &mut [u8], slices: &[&[u8]], ctrl: &mut Vec<SliceShort>) -> Result<usize> {
    if slices.is_empty() || slices.iter().any(|s| s.is_empty()) {
        return Err("slice rỗng");
    }
    let raw = raw_len(slices);
    if dst.len() < raw {
        return Err("bộ đệm bitstream của driver quá nhỏ");
    }
    ctrl.clear();
    let mut pos = 0usize;
    for s in slices {
        let size = START_CODE.len() + s.len();
        dst[pos..pos + 3].copy_from_slice(&START_CODE);
        dst[pos + 3..pos + size].copy_from_slice(s);
        ctrl.push(SliceShort {
            bs_nal_unit_data_location: u32::try_from(pos).map_err(|_| "bitstream quá lớn")?,
            slice_bytes_in_buffer: u32::try_from(size).map_err(|_| "slice quá lớn")?,
            bad_slice_chopping: 0,
        });
        pos += size;
    }
    let padding = (ALIGN - (raw & (ALIGN - 1))).min(dst.len() - raw);
    dst[raw..raw + padding].fill(0);
    if let Some(last) = ctrl.last_mut() {
        last.slice_bytes_in_buffer += padding as u32;
    }
    Ok(raw + padding)
}

#[cfg(test)]
mod tests;
