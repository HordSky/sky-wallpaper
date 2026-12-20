use super::*;
use std::mem::{offset_of, size_of};

#[test]
fn bo_cuc_khop_dxva_h() {
    assert_eq!(size_of::<PicParams>(), 232);
    assert_eq!(size_of::<Qmatrix>(), 1000);
    assert_eq!(size_of::<SliceShort>(), 10);

    let expect = [
        (offset_of!(PicParams, pic_width_in_min_cbs_y), 0),
        (offset_of!(PicParams, pic_height_in_min_cbs_y), 2),
        (offset_of!(PicParams, format_and_sequence_info_flags), 4),
        (offset_of!(PicParams, curr_pic), 6),
        (offset_of!(PicParams, sps_max_dec_pic_buffering_minus1), 7),
        (offset_of!(PicParams, uc_num_delta_pocs_of_ref_rps_idx), 19),
        (offset_of!(PicParams, w_num_bits_for_short_term_rps_in_slice), 20),
        (offset_of!(PicParams, reserved_bits2), 22),
        (offset_of!(PicParams, dw_coding_param_tool_flags), 24),
        (offset_of!(PicParams, dw_coding_setting_picture_property_flags), 28),
        (offset_of!(PicParams, pps_cb_qp_offset), 32),
        (offset_of!(PicParams, column_width_minus1), 36),
        (offset_of!(PicParams, row_height_minus1), 74),
        (offset_of!(PicParams, diff_cu_qp_delta_depth), 116),
        (offset_of!(PicParams, curr_pic_order_cnt_val), 120),
        (offset_of!(PicParams, ref_pic_list), 124),
        (offset_of!(PicParams, reserved_bits5), 139),
        (offset_of!(PicParams, pic_order_cnt_val_list), 140),
        (offset_of!(PicParams, ref_pic_set_st_curr_before), 200),
        (offset_of!(PicParams, ref_pic_set_st_curr_after), 208),
        (offset_of!(PicParams, ref_pic_set_lt_curr), 216),
        (offset_of!(PicParams, reserved_bits6), 224),
        (offset_of!(PicParams, reserved_bits7), 226),
        (offset_of!(PicParams, status_report_feedback_number), 228),
    ];
    for (i, (got, want)) in expect.iter().enumerate() {
        assert_eq!(got, want, "mục {i}");
    }
    assert_eq!(FLAT_QMATRIX.as_bytes().len(), 1000);
    assert!(PicParams::default().ref_pic_list.iter().all(|&x| x == 0xFF));
}
