//! Tham số DXVA cho H.264 (slice ngắn), POC và khung tham chiếu. Không phụ thuộc Windows.
//! Cấu trúc khớp `dxva.h` (đóng gói 1 byte); cách điền theo `dxva2_h264.c` của FFmpeg.
//! Chỉ hỗ trợ đúng loại luồng player cần: progressive, không B-frame, 1 khung tham chiếu.

use crate::{parse_slice, Pps, Result, Slice, Sps};
pub const START_CODE: [u8; 3] = [0, 0, 1];
const ALIGN: usize = 128;

/// `DXVA_PicParams_H264`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PicParams {
    pub frame_width_in_mbs_minus1: u16,
    pub frame_height_in_mbs_minus1: u16,
    pub curr_pic: u8,
    pub num_ref_frames: u8,
    pub bit_fields: u16,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub reserved16_bits: u16,
    pub status_report_feedback_number: u32,
    pub ref_frame_list: [u8; 16],
    pub curr_field_order_cnt: [i32; 2],
    pub field_order_cnt_list: [[i32; 2]; 16],
    pub pic_init_qs_minus26: i8,
    pub chroma_qp_index_offset: i8,
    pub second_chroma_qp_index_offset: i8,
    pub continuation_flag: u8,
    pub pic_init_qp_minus26: i8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub reserved8_bits_a: u8,
    pub frame_num_list: [u16; 16],
    pub used_for_reference_flags: u32,
    pub non_existing_frame_flags: u16,
    pub frame_num: u16,
    pub log2_max_frame_num_minus4: u8,
pub pic_order_cnt_type: u8,
    pub log2_max_pic_order_cnt_lsb_minus4: u8,
    pub delta_pic_order_always_zero_flag: u8,
    pub direct_8x8_inference_flag: u8,
    pub entropy_coding_mode_flag: u8,
    pub pic_order_present_flag: u8,
    pub num_slice_groups_minus1: u8,
    pub slice_group_map_type: u8,
    pub deblocking_filter_control_present_flag: u8,
    pub redundant_pic_cnt_present_flag: u8,
    pub reserved8_bits_b: u8,
    pub slice_group_change_rate_minus1: u16,
    pub slice_group_map: [u8; 810],
}

impl Default for PicParams {
    fn default() -> Self {
        // SAFETY: cấu trúc chỉ gồm số nguyên, toàn byte 0 là giá trị hợp lệ.
        let mut p: PicParams = unsafe { std::mem::zeroed() };
        p.ref_frame_list = [0xFF; 16]; // 0xFF = ô không dùng
        p
    }
}

/// `DXVA_Qmatrix_H264`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Qmatrix {
    pub lists_4x4: [[u8; 16]; 6],
    pub lists_8x8: [[u8; 64]; 2],
}
pub const FLAT_QMATRIX: Qmatrix = Qmatrix { lists_4x4: [[16; 16]; 6], lists_8x8: [[16; 64]; 2] };

/// Ma trận phẳng (toàn 16): đúng khi luồng không có bảng lượng tử riêng.
pub const fn flat_qmatrix() -> Qmatrix {
    FLAT_QMATRIX
}

/// `DXVA_Slice_H264_Short`.
#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct SliceShort {
    pub bs_nal_unit_data_location: u32,
    pub slice_bytes_in_buffer: u32,
    pub bad_slice_chopping: u16,
}

// SAFETY của ba hàm dưới: các kiểu này chỉ gồm số nguyên và không có byte đệm.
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

/// Trạng thái tính POC (mục 8.2.1), kiểu 0 và 2.
#[derive(Debug, Clone, Copy, Default)]
pub struct PocState {
    prev_msb: i64,
    prev_lsb: i64,
    prev_offset: i64,
    prev_frame_num: u32,
}

impl PocState {
    /// POC (trường trên, trường dưới) của khung kế tiếp theo thứ tự giải mã.
    pub fn next(&mut self, sps: &Sps, s: &Slice) -> Result<[i32; 2]> {
        let (top, bottom) = match sps.poc_type {
            0 => {
                let max = 1i64 << sps.log2_max_poc_lsb;
                let (pm, pl) = if s.idr { (0, 0) } else { (self.prev_msb, self.prev_lsb) };
                let lsb = i64::from(s.poc_lsb);
                let msb = if lsb < pl && pl - lsb >= max / 2 {
                    pm + max
                } else if lsb > pl && lsb - pl > max / 2 {
                    pm - max
                } else {
                    pm
                };
                if s.nal_ref_idc != 0 {
                    (self.prev_msb, self.prev_lsb) = (msb, lsb);
                }
                let top = msb + lsb;
                (top, top + i64::from(s.delta_poc_bottom))
}
            2 => {
                let offset = if s.idr {
                    0
                } else if self.prev_frame_num > s.frame_num {
                    self.prev_offset + (1i64 << sps.log2_max_frame_num)
                } else {
                    self.prev_offset
                };
                (self.prev_offset, self.prev_frame_num) = (offset, s.frame_num);
                let n = 2 * (offset + i64::from(s.frame_num));
                let poc = if s.idr {
                    0
                } else if s.nal_ref_idc == 0 {
                    n - 1
                } else {
                    n
                };
                (poc, poc)
            }
            _ => return Err("chưa hỗ trợ POC kiểu 1"),
        };
        let conv = |v: i64| i32::try_from(v).map_err(|_| "POC tràn số");
        Ok([conv(top)?, conv(bottom)?])
    }
}

/// Khung đang dùng làm tham chiếu.
#[derive(Debug, Clone, Copy)]
pub struct RefFrame {
    pub surface: u8,
    pub frame_num: u32,
pub poc: [i32; 2],
}

/// Một khung đã chuẩn bị để nộp cho bộ giải mã.
pub struct Picture {
    /// Mặt đích trong mảng texture.
    pub surface: u8,
    pub idr: bool,
    pub is_ref: bool,
    pub intra: bool,
    pub poc: [i32; 2],
    pub frame_num: u32,
    pub pic: PicParams,
    poc_next: PocState,
}

pub fn is_slice(nal: &[u8]) -> bool {
    nal.first().is_some_and(|b| matches!(b & 31, 1 | 5))
}

/// Phiên giải mã: gọi `begin_picture`, nộp cho GPU, rồi `finish_picture`.
pub struct Session {
    sps: Sps,
    pps: Pps,
    surfaces: u8,
    poc: PocState,
    reference: Option<RefFrame>,
    feedback: u32,
}

impl Session {
    /// `surfaces`: số mặt của mảng texture. Cần ít nhất 3; nên dùng 4 để tránh ghi đè mặt màn hình còn đọc.
pub fn new(sps: Sps, pps: Pps, surfaces: u8) -> Result<Session> {
        if !(3..=127).contains(&surfaces) {
            return Err("số mặt giải mã không hợp lệ");
        }
        if !sps.frame_mbs_only {
            return Err("không hỗ trợ video interlaced");
        }
        if sps.chroma_format_idc != 1 || sps.bit_depth_luma != 8 || sps.bit_depth_chroma != 8 {
            return Err("chỉ hỗ trợ 8-bit 4:2:0");
        }
        if sps.max_num_ref_frames > 1 {
            return Err("chỉ hỗ trợ 1 khung tham chiếu");
        }
        if sps.poc_type == 1 {
            return Err("chưa hỗ trợ POC kiểu 1");
        }
        if sps.scaling_matrix || pps.scaling_matrix {
            return Err("chưa hỗ trợ bảng lượng tử riêng");
        }
        Ok(Session { sps, pps, surfaces, poc: PocState::default(), reference: None, feedback: 0 })
    }

    /// Quên khung tham chiếu (khi tua hoặc lặp): khung tiếp theo phải là IDR.
    pub fn reset(&mut self) {
        self.poc = PocState::default();
        self.reference = None;
    }

    pub fn reference(&self) -> Option<RefFrame> {
        self.reference
    }
/// Chọn mặt đích: không trùng mặt tham chiếu và không trùng các mặt màn hình có thể còn đọc.
    /// `in_use`: những mặt vừa được hiển thị (thường là 2 mặt gần nhất, vì sau khi hiện khung mới,
    /// màn hình còn đọc mặt cũ thêm tối đa một nhịp quét). Với 4 mặt thì luôn còn đúng 1 mặt trống.
    pub fn pick_surface(&self, in_use: &[u8]) -> Result<u8> {
        let busy = |i: u8| in_use.contains(&i) || self.reference.is_some_and(|r| r.surface == i);
        (0..self.surfaces).find(|&i| !busy(i)).ok_or("không còn mặt trống để giải mã")
    }

    /// `slices`: các NAL slice của đúng một khung.
    pub fn begin_picture(&mut self, slices: &[&[u8]], in_use: &[u8]) -> Result<Picture> {
        let (head, rest) = slices.split_first().ok_or("khung không có slice")?;
        let first = parse_slice(head, &self.sps, &self.pps)?;
        if first.first_mb != 0 {
            return Err("khung thiếu slice đầu");
        }
        let is_ref = first.nal_ref_idc != 0;
        let check_slice = |s: &Slice| -> Result<bool> {
            if s.frame_num != first.frame_num || s.idr != first.idr || (s.nal_ref_idc != 0) != is_ref {
                return Err("các slice của khung không khớp nhau");
            }
            if s.slice_type == 1 || s.slice_type == 3 {
                return Err("không hỗ trợ B/SP slice");
            }
            if s.num_ref_idx_l0 > 1 || s.long_term || s.mmco {
                return Err("không hỗ trợ kiểu tham chiếu này");
            }
            Ok(matches!(s.slice_type, 2 | 4))
        };
        let mut intra = check_slice(&first)?;
        for nal in rest {
            let s = parse_slice(nal, &self.sps, &self.pps)?;
            intra &= check_slice(&s)?;
        }
        let reference = if first.idr { None } else { self.reference };
        if reference.is_none() && !intra {
return Err("khung P không có khung tham chiếu");
        }
        let surface = self.pick_surface(in_use)?;
        let mut poc_next = self.poc;
        let poc = poc_next.next(&self.sps, &first)?;

        self.feedback = self.feedback.wrapping_add(1).max(1);
        let mut pp = PicParams { curr_pic: surface, ..PicParams::default() };
        self.fill(&mut pp, &first, is_ref, intra, poc);
        if let Some(r) = reference {
            pp.ref_frame_list[0] = r.surface;
            let mut list = [[0i32; 2]; 16];
            list[0] = r.poc;
            pp.field_order_cnt_list = list;
            let mut nums = [0u16; 16];
            nums[0] = r.frame_num as u16;
            pp.frame_num_list = nums;
            pp.used_for_reference_flags = 0b11; // cả hai trường của ô 0
        }
        Ok(Picture { surface, idr: first.idr, is_ref, intra, poc, frame_num: first.frame_num, pic: pp, poc_next })
    }

    /// Gọi sau khi GPU đã nhận khung.
    pub fn finish_picture(&mut self, p: &Picture) {
        self.poc = p.poc_next;
        if p.is_ref {
            self.reference = Some(RefFrame { surface: p.surface, frame_num: p.frame_num, poc: p.poc });
        }
    }

    fn fill(&self, pp: &mut PicParams, s: &Slice, is_ref: bool, intra: bool, poc: [i32; 2]) {
        let (sps, pps) = (&self.sps, &self.pps);
pp.frame_width_in_mbs_minus1 = (sps.width_in_mbs - 1) as u16;
        pp.frame_height_in_mbs_minus1 = (sps.height_in_mbs - 1) as u16;
        pp.num_ref_frames = sps.max_num_ref_frames as u8;
        pp.bit_fields = (sps.chroma_format_idc as u16) << 4
            | u16::from(is_ref) << 6
            | u16::from(pps.constrained_intra_pred) << 7
            | u16::from(pps.weighted_pred) << 8
            | (pps.weighted_bipred_idc as u16) << 9
            | 1 << 11 // MbsConsecutiveFlag
            | u16::from(sps.frame_mbs_only) << 12
            | u16::from(pps.transform_8x8_mode) << 13
            | u16::from(sps.level_idc >= 31) << 14 // MinLumaBipredSize8x8Flag
            | u16::from(intra) << 15;
        pp.reserved16_bits = 3;
        pp.status_report_feedback_number = self.feedback;
        pp.curr_field_order_cnt = poc;
        pp.pic_init_qs_minus26 = pps.pic_init_qs_minus26 as i8;
        pp.chroma_qp_index_offset = pps.chroma_qp_index_offset as i8;
        pp.second_chroma_qp_index_offset = pps.second_chroma_qp_index_offset as i8;
        pp.continuation_flag = 1;
        pp.pic_init_qp_minus26 = pps.pic_init_qp_minus26 as i8;
        pp.num_ref_idx_l0_active_minus1 = (pps.num_ref_idx_l0.max(1) - 1) as u8;
        pp.num_ref_idx_l1_active_minus1 = (pps.num_ref_idx_l1.max(1) - 1) as u8;
        pp.frame_num = s.frame_num as u16;
        pp.log2_max_frame_num_minus4 = (sps.log2_max_frame_num - 4) as u8;
        pp.pic_order_cnt_type = sps.poc_type as u8;
        if sps.poc_type == 0 {
            pp.log2_max_pic_order_cnt_lsb_minus4 = (sps.log2_max_poc_lsb - 4) as u8;
        }
        pp.direct_8x8_inference_flag = u8::from(sps.direct_8x8_inference);
        pp.entropy_coding_mode_flag = u8::from(pps.entropy_coding_mode);
        pp.pic_order_present_flag = u8::from(pps.bottom_field_pic_order_present);
pp.deblocking_filter_control_present_flag = u8::from(pps.deblocking_control_present);
        pp.redundant_pic_cnt_present_flag = u8::from(pps.redundant_pic_cnt_present);
    }
}

fn raw_len(slices: &[&[u8]]) -> usize {
    slices.iter().map(|s| START_CODE.len() + s.len()).sum()
}

/// Số byte tối đa `write_bitstream` có thể ghi cho các slice này. Đệm theo đúng công thức của
/// FFmpeg, `128 - (độ dài & 127)`: dữ liệu đã tròn 128 byte vẫn được đệm thêm 128 byte 0 (chỉ là
/// byte 0 thừa ở cuối, vô hại), vì cách này đã chạy ổn trên driver của mọi hãng.
pub fn bitstream_len(slices: &[&[u8]]) -> usize {
    let raw = raw_len(slices);
    raw + (ALIGN - (raw & (ALIGN - 1)))
}

/// Ghi các slice vào `dst` (vùng nhớ driver cấp) và điền danh sách điều khiển vào `ctrl`
/// (tái sử dụng `Vec` để tránh cấp phát mỗi khung).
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

/// Ghi các slice vào `dst` (vùng nhớ driver cấp): mỗi slice là `00 00 01` + NAL, cuối cùng đệm 0 cho tròn
/// bội số 128 byte (phần đệm bị giới hạn bởi chỗ trống còn lại của `dst`). Trả về (số byte dữ liệu,
/// điều khiển từng slice). Dữ liệu NAL giữ nguyên, kể cả byte chống trùng start code.
pub fn write_bitstream(dst: &mut [u8], slices: &[&[u8]]) -> Result<(usize, Vec<SliceShort>)> {
    let mut ctrl = Vec::with_capacity(slices.len());
    let len = write_bitstream_into(dst, slices, &mut ctrl)?;
    Ok((len, ctrl))
}

#[cfg(test)]
mod tests;
