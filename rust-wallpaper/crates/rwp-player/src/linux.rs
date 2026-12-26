//! Ultra-lightweight Linux daemon for `rwp-player`.
//!
//! Architecture (zero ffmpeg/mpv/GStreamer/OpenGL/Vulkan overhead):
//! - Container & slice parsing: shared `rwp-common`, `rwp-h264`, `rwp-hevc`
//! - Hardware decode: direct `libva` (VA-API) C shim (`src/linux_va.c`)
//! - Display output: zero-copy Wayland `zwlr_layer_shell_v1` + `zwp_linux_dmabuf_v1`
//! - IPC: non-blocking Unix Domain Socket (`$XDG_RUNTIME_DIR/sky-wallpaper.sock`)
//! - Power & RAM telemetry: `/sys/class/power_supply` and `/proc/self/status` (`VmRSS`)

use crate::linux_wayland::{DmaBufFrame, WaylandPresenter};
use crate::pacing;
use crate::stream::{FrameParams, Stream, SURFACES};
use rwp_common::v2::{self, Kind};
use rwp_common::{paths, AppSettings, IpcCommand, IpcResponse, PauseReason, PlayerState, StatusInfo};
use std::ffi::c_void;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_REQUEST: usize = 64 * 1024;

#[repr(C)]
struct RwpH264Input {
    picture_width_in_mbs_minus1: u16,
    picture_height_in_mbs_minus1: u16,
    curr_surface: u8,
    ref_surface: u8,
    has_ref: u8,
    is_ref: u8,
    curr_top_poc: i32,
    curr_bot_poc: i32,
    ref_top_poc: i32,
    ref_bot_poc: i32,
    curr_frame_num: u16,
    ref_frame_num: u16,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
    num_ref_frames: u8,
    chroma_format_idc: u8,
    entropy_coding_mode_flag: u8,
    weighted_pred_flag: u8,
    weighted_bipred_idc: u8,
    chroma_qp_index_offset: u8,
    second_chroma_qp_index_offset: i8,
    pic_init_qp_minus26: i8,
    deblocking_filter_control_present_flag: u8,
    redundant_pic_cnt_present_flag: u8,
    constrained_intra_pred_flag: u8,
    transform_8x8_mode_flag: u8,
    direct_8x8_inference_flag: u8,
    pic_order_present_flag: u8,
    delta_pic_order_always_zero_flag: u8,
    pic_order_cnt_type: u8,
    num_ref_idx_l0_active_minus1: u8,
    num_ref_idx_l1_active_minus1: u8,
    first_mb_in_slice: u32,
    slice_type: u8,
    direct_spatial_mv_pred_flag: u8,
    luma_log2_weight_denom: u8,
    chroma_log2_weight_denom: u8,
    slice_qp_delta: i8,
    disable_deblocking_filter_idc: u8,
    slice_alpha_c0_offset_div2: i8,
    slice_beta_offset_div2: i8,
    slice_data_bit_offset: u32,
}

#[repr(C)]
struct RwpHevcInput {
    pic_width_in_luma_samples: u16,
    pic_height_in_luma_samples: u16,
    curr_surface: u8,
    ref_surface: u8,
    has_ref: u8,
    chroma_format_idc: u8,
    sps_max_dec_pic_buffering_minus1: u8,
    log2_min_luma_coding_block_size_minus3: u8,
    log2_diff_max_min_luma_coding_block_size: u8,
    log2_min_transform_block_size_minus2: u8,
    log2_diff_max_min_transform_block_size: u8,
    max_transform_hierarchy_depth_inter: u8,
    max_transform_hierarchy_depth_intra: u8,
    num_short_term_ref_pic_sets: u8,
    num_long_term_ref_pics_sps: u8,
    num_ref_idx_l0_default_active_minus1: u8,
    num_ref_idx_l1_default_active_minus1: u8,
    init_qp_minus26: i8,
    log2_parallel_merge_level_minus2: u8,
    diff_cu_qp_delta_depth: u8,
    pps_cb_qp_offset: i8,
    pps_cr_qp_offset: i8,
    pps_beta_offset_div2: i8,
    pps_tc_offset_div2: i8,
    num_tile_columns_minus1: u8,
    num_tile_rows_minus1: u8,
    column_width_minus1: [u16; 19],
    row_height_minus1: [u16; 21],
    dw_coding_param_tool_flags: u32,
    dw_coding_setting_picture_property_flags: u32,
    format_and_sequence_info_flags: u16,
    curr_poc: i32,
    ref_poc: i32,
}

extern "C" {
    fn rwp_va_open(coded_w: u32, coded_h: u32, is_hevc: i32, num_surfaces: u32) -> *mut c_void;
    fn rwp_va_open_x11(coded_w: u32, coded_h: u32, is_hevc: i32, num_surfaces: u32) -> *mut c_void;
    fn rwp_va_close(va: *mut c_void);
    fn rwp_va_decode_h264(va: *mut c_void, input: *const RwpH264Input, nal: *const u8, nal_len: u32) -> i32;
    fn rwp_va_decode_hevc(va: *mut c_void, input: *const RwpHevcInput, nal: *const u8, nal_len: u32) -> i32;
    fn rwp_va_export_dmabuf(va: *mut c_void, surface: u8, out: *mut DmaBufFrame) -> i32;
    fn rwp_va_put_x11(va: *mut c_void, surface: u8, src_w: u32, src_h: u32) -> i32;
}

struct VaDecoder {
    raw: *mut c_void,
    h264_sps: Option<rwp_h264::Sps>,
    h264_pps: Option<rwp_h264::Pps>,
    x11_mode: bool,
}

impl VaDecoder {
    fn open(stream: &Stream, x11_mode: bool) -> Result<Self, String> {
        let is_hevc = stream.is_hevc();
        let (h264_sps, h264_pps) = if let Some((sps_b, pps_b)) = stream.h264_params() {
            let sps = rwp_h264::parse_sps(sps_b)?;
            let pps = rwp_h264::parse_pps(pps_b, &sps)?;
            (Some(sps), Some(pps))
        } else {
            (None, None)
        };
        let raw = unsafe {
            if x11_mode {
                rwp_va_open_x11(stream.coded_w, stream.coded_h, i32::from(is_hevc), u32::from(SURFACES))
            } else {
                rwp_va_open(stream.coded_w, stream.coded_h, i32::from(is_hevc), u32::from(SURFACES))
            }
        };
        if raw.is_null() {
            let kind = if x11_mode { "X11" } else { "DRM" };
            return Err(format!("VA-API ({kind}) init failed (check GPU drivers via vainfo)"));
        }
        Ok(VaDecoder { raw, h264_sps, h264_pps, x11_mode })
    }

    fn decode(&mut self, surface: u8, pp: FrameParams<'_>, slices: &[&[u8]]) -> Result<(), String> {
        let nal = *slices.first().ok_or("frame has no slices")?;
        match pp {
            FrameParams::H264(dx) => {
                let sps = self.h264_sps.as_ref().ok_or("missing H.264 SPS")?;
                let pps = self.h264_pps.as_ref().ok_or("missing H.264 PPS")?;
                let detail = rwp_h264::parse_slice_detail(nal, sps, pps)?;
                let bf = dx.bit_fields;
                let has_ref = u8::from(dx.ref_frame_list[0] != 0xFF);
                let input = RwpH264Input {
                    picture_width_in_mbs_minus1: dx.frame_width_in_mbs_minus1,
                    picture_height_in_mbs_minus1: dx.frame_height_in_mbs_minus1,
                    curr_surface: surface,
                    ref_surface: dx.ref_frame_list[0],
                    has_ref,
                    is_ref: ((bf >> 6) & 1) as u8,
                    curr_top_poc: dx.curr_field_order_cnt[0],
                    curr_bot_poc: dx.curr_field_order_cnt[1],
                    ref_top_poc: dx.field_order_cnt_list[0][0],
                    ref_bot_poc: dx.field_order_cnt_list[0][1],
                    curr_frame_num: dx.frame_num,
                    ref_frame_num: dx.frame_num_list[0],
                    bit_depth_luma_minus8: dx.bit_depth_luma_minus8,
                    bit_depth_chroma_minus8: dx.bit_depth_chroma_minus8,
                    num_ref_frames: dx.num_ref_frames,
                    chroma_format_idc: ((bf >> 4) & 3) as u8,
                    entropy_coding_mode_flag: dx.entropy_coding_mode_flag,
                    weighted_pred_flag: ((bf >> 8) & 1) as u8,
                    weighted_bipred_idc: ((bf >> 9) & 3) as u8,
                    chroma_qp_index_offset: dx.chroma_qp_index_offset as u8,
                    second_chroma_qp_index_offset: dx.second_chroma_qp_index_offset,
                    pic_init_qp_minus26: dx.pic_init_qp_minus26,
                    deblocking_filter_control_present_flag: dx.deblocking_filter_control_present_flag,
                    redundant_pic_cnt_present_flag: dx.redundant_pic_cnt_present_flag,
                    constrained_intra_pred_flag: ((bf >> 7) & 1) as u8,
                    transform_8x8_mode_flag: ((bf >> 13) & 1) as u8,
                    direct_8x8_inference_flag: dx.direct_8x8_inference_flag,
                    pic_order_present_flag: dx.pic_order_present_flag,
                    delta_pic_order_always_zero_flag: dx.delta_pic_order_always_zero_flag,
                    pic_order_cnt_type: dx.pic_order_cnt_type,
                    num_ref_idx_l0_active_minus1: dx.num_ref_idx_l0_active_minus1,
                    num_ref_idx_l1_active_minus1: dx.num_ref_idx_l1_active_minus1,
                    first_mb_in_slice: detail.slice.first_mb,
                    slice_type: detail.slice.slice_type as u8,
                    direct_spatial_mv_pred_flag: detail.direct_spatial_mv_pred_flag,
                    luma_log2_weight_denom: detail.luma_log2_weight_denom,
                    chroma_log2_weight_denom: detail.chroma_log2_weight_denom,
                    slice_qp_delta: detail.slice_qp_delta,
                    disable_deblocking_filter_idc: detail.disable_deblocking_filter_idc,
                    slice_alpha_c0_offset_div2: detail.slice_alpha_c0_offset_div2,
                    slice_beta_offset_div2: detail.slice_beta_offset_div2,
                    slice_data_bit_offset: detail.data_bit_offset,
                };
                let rc = unsafe { rwp_va_decode_h264(self.raw, &input, nal.as_ptr(), nal.len() as u32) };
                if rc != 0 {
                    return Err(format!("VA-API H.264 decode failed (code {rc})"));
                }
            }
            FrameParams::Hevc(dx) => {
                let has_ref = u8::from(dx.ref_pic_list[0] != 0xFF);
                let min_cb_shift = dx.log2_min_luma_coding_block_size_minus3 + 3;
                let input = RwpHevcInput {
                    pic_width_in_luma_samples: dx.pic_width_in_min_cbs_y << min_cb_shift,
                    pic_height_in_luma_samples: dx.pic_height_in_min_cbs_y << min_cb_shift,
                    curr_surface: surface,
                    ref_surface: dx.ref_pic_list[0],
                    has_ref,
                    chroma_format_idc: (dx.format_and_sequence_info_flags & 3) as u8,
                    sps_max_dec_pic_buffering_minus1: dx.sps_max_dec_pic_buffering_minus1,
                    log2_min_luma_coding_block_size_minus3: dx.log2_min_luma_coding_block_size_minus3,
                    log2_diff_max_min_luma_coding_block_size: dx.log2_diff_max_min_luma_coding_block_size,
                    log2_min_transform_block_size_minus2: dx.log2_min_transform_block_size_minus2,
                    log2_diff_max_min_transform_block_size: dx.log2_diff_max_min_transform_block_size,
                    max_transform_hierarchy_depth_inter: dx.max_transform_hierarchy_depth_inter,
                    max_transform_hierarchy_depth_intra: dx.max_transform_hierarchy_depth_intra,
                    num_short_term_ref_pic_sets: dx.num_short_term_ref_pic_sets,
                    num_long_term_ref_pics_sps: dx.num_long_term_ref_pics_sps,
                    num_ref_idx_l0_default_active_minus1: dx.num_ref_idx_l0_default_active_minus1,
                    num_ref_idx_l1_default_active_minus1: dx.num_ref_idx_l1_default_active_minus1,
                    init_qp_minus26: dx.init_qp_minus26,
                    log2_parallel_merge_level_minus2: dx.log2_parallel_merge_level_minus2,
                    diff_cu_qp_delta_depth: dx.diff_cu_qp_delta_depth,
                    pps_cb_qp_offset: dx.pps_cb_qp_offset,
                    pps_cr_qp_offset: dx.pps_cr_qp_offset,
                    pps_beta_offset_div2: dx.pps_beta_offset_div2,
                    pps_tc_offset_div2: dx.pps_tc_offset_div2,
                    num_tile_columns_minus1: dx.num_tile_columns_minus1,
                    num_tile_rows_minus1: dx.num_tile_rows_minus1,
                    column_width_minus1: dx.column_width_minus1,
                    row_height_minus1: dx.row_height_minus1,
                    dw_coding_param_tool_flags: dx.dw_coding_param_tool_flags,
                    dw_coding_setting_picture_property_flags: dx.dw_coding_setting_picture_property_flags,
                    format_and_sequence_info_flags: dx.format_and_sequence_info_flags,
                    curr_poc: dx.curr_pic_order_cnt_val,
                    ref_poc: dx.pic_order_cnt_val_list[0],
                };
                let rc = unsafe { rwp_va_decode_hevc(self.raw, &input, nal.as_ptr(), nal.len() as u32) };
                if rc != 0 {
                    return Err(format!("VA-API HEVC decode failed (code {rc})"));
                }
            }
        }
        Ok(())
    }

    fn export_dmabuf(&self, surface: u8) -> Result<DmaBufFrame, String> {
        let mut frame = DmaBufFrame {
            fds: [-1; 4],
            num_objects: 0,
            fourcc: 0,
            width: 0,
            height: 0,
            num_layers: 0,
            layer_object: [0; 4],
            layer_offset: [0; 4],
            layer_pitch: [0; 4],
            modifier: 0,
        };
        let rc = unsafe { rwp_va_export_dmabuf(self.raw, surface, &mut frame) };
        if rc != 0 {
            return Err(format!("VA-API DMA-BUF export failed (code {rc})"));
        }
        Ok(frame)
    }

    fn put_x11(&self, surface: u8, src_w: u32, src_h: u32) -> Result<(), String> {
        let rc = unsafe { rwp_va_put_x11(self.raw, surface, src_w, src_h) };
        if rc != 0 {
            return Err(format!("VA-API X11 vaPutSurface failed (code {rc})"));
        }
        Ok(())
    }
}

impl Drop for VaDecoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { rwp_va_close(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

struct Daemon {
    settings: AppSettings,
    wallpaper: Option<PathBuf>,
    stream: Option<Stream>,
    decoder: Option<VaDecoder>,
    wayland: Option<WaylandPresenter>,
    state: PlayerState,
    last_error: String,
    elapsed_100ns: i64,
    last_tick: Instant,
    last_frame: Option<u32>,
    quit: bool,
}

impl Daemon {
    fn new() -> Self {
        let mut d = Daemon {
            settings: AppSettings::load(),
            wallpaper: None,
            stream: None,
            decoder: None,
            wayland: None,
            state: PlayerState::Idle,
            last_error: String::new(),
            elapsed_100ns: 0,
            last_tick: Instant::now(),
            last_frame: None,
            quit: false,
        };
        if let Some(p) = d.settings.current_wallpaper.clone() {
            if let Err(e) = d.load_wallpaper(Path::new(&p)) {
                eprintln!("rwp-player: could not load saved wallpaper: {e}");
                d.last_error = e;
            }
        }
        d
    }

    fn stop_gpu(&mut self) {
        self.decoder = None;
        self.wayland = None;
        self.last_frame = None;
    }

    fn load_wallpaper(&mut self, path: &Path) -> Result<(), String> {
        let kind = v2::detect(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match kind {
            Kind::V2H264 | Kind::V3Hevc => {
                let s = Stream::open(path)?;
                self.stop_gpu();
                self.stream = Some(s);
                self.wallpaper = Some(path.to_path_buf());
                self.elapsed_100ns = 0;
                self.last_tick = Instant::now();
                self.last_error = String::new();
                self.try_start_gpu();
                Ok(())
            }
            Kind::V1Bc1 => Err("v1 BC1 wallpapers are not supported on Linux".into()),
        }
    }

    fn try_start_gpu(&mut self) {
        if self.settings.pause_on_battery && on_battery() {
            self.state = PlayerState::HardPause(PauseReason::Battery);
            return;
        }
        let Some(stream) = self.stream.as_mut() else {
            self.state = PlayerState::Idle;
            return;
        };

        // Prefer Wayland (wlr-layer-shell + DMA-BUF + wp_viewporter), fall back to X11 vaPutSurface.
        let mut wayland_err = None;
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            match (WaylandPresenter::open(self.settings.sync_all_monitors), VaDecoder::open(stream, false)) {
                (Ok(wl), Ok(dec)) => {
                    eprintln!(
                        "rwp-player: using Wayland + VA-API DMA-BUF ({} output(s))",
                        wl.monitor_count()
                    );
                    self.decoder = Some(dec);
                    self.wayland = Some(wl);
                    self.state = PlayerState::Playing;
                    self.last_error.clear();
                    self.last_tick = Instant::now();
                    self.step_frame();
                    return;
                }
                (Err(e), _) | (_, Err(e)) => wayland_err = Some(e),
            }
        }

        if std::env::var_os("DISPLAY").is_some() {
            match VaDecoder::open(stream, true) {
                Ok(dec) => {
                    eprintln!("rwp-player: using X11 VA-API fallback (vaPutSurface)");
                    self.decoder = Some(dec);
                    self.wayland = None;
                    self.state = PlayerState::Playing;
                    self.last_error.clear();
                    self.last_tick = Instant::now();
                    self.step_frame();
                    return;
                }
                Err(x_err) => {
                    self.last_error = match wayland_err {
                        Some(w_err) => format!("{w_err}; X11 fallback: {x_err}"),
                        None => x_err,
                    };
                    self.state = PlayerState::ManualPause;
                    return;
                }
            }
        }

        self.last_error = wayland_err.unwrap_or_else(|| "Neither WAYLAND_DISPLAY nor DISPLAY is set".into());
        self.state = PlayerState::ManualPause;
    }

    fn step_frame(&mut self) {
        let (Some(stream), Some(dec)) = (self.stream.as_mut(), self.decoder.as_mut()) else {
            return;
        };
        if let Some(wl) = self.wayland.as_ref() {
            if wl.is_closed() {
                self.stop_gpu();
                self.state = PlayerState::ManualPause;
                self.last_error = "Wayland surface closed by compositor".into();
                return;
            }
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).min(Duration::from_secs(1));
        self.last_tick = now;
        self.elapsed_100ns += (dt.as_nanos() / 100) as i64;
        let idx = pacing::frame_index(self.elapsed_100ns, stream.fps, stream.frame_count, true);
        if self.last_frame == Some(idx) {
            if let Some(wl) = self.wayland.as_mut() {
                wl.pump();
            }
            return;
        }
        let disp_w = stream.coded_w;
        let disp_h = stream.coded_h;
        let x11_mode = dec.x11_mode;
        let res = stream
            .advance_with(idx, &mut |surface, pp, slices| dec.decode(surface, pp, slices))
            .and_then(|surface| {
                if x11_mode {
                    dec.put_x11(surface, disp_w, disp_h)?;
                } else if let Some(wl) = self.wayland.as_mut() {
                    let frame = dec.export_dmabuf(surface)?;
                    wl.present_dmabuf(&frame)?;
                }
                stream.mark_shown(surface);
                Ok(())
            });
        match res {
            Ok(()) => {
                self.last_frame = Some(idx);
            }
            Err(e) => {
                self.last_error = e;
                self.stop_gpu();
                self.state = PlayerState::ManualPause;
            }
        }
    }

    fn tick(&mut self) {
        if self.wallpaper.is_none() {
            self.state = PlayerState::Idle;
            return;
        }
        if self.settings.pause_on_battery && on_battery() {
            if self.state != PlayerState::HardPause(PauseReason::Battery) {
                self.stop_gpu();
                self.state = PlayerState::HardPause(PauseReason::Battery);
            }
            return;
        }
        if self.state == PlayerState::Playing {
            self.step_frame();
        }
    }

    fn frame_sleep(&self) -> Duration {
        match (self.state, &self.stream) {
            (PlayerState::Playing, Some(s)) => {
                let fps = self.settings.fps.min(s.fps).max(1);
                Duration::from_micros(1_000_000 / u64::from(fps))
            }
            _ => Duration::from_millis(200),
        }
    }

    fn handle(&mut self, cmd: IpcCommand) -> IpcResponse {
        match cmd {
            IpcCommand::LoadWallpaper { path } => match self.load_wallpaper(Path::new(&path)) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => {
                    self.last_error = message.clone();
                    IpcResponse::Error { message }
                }
            },
            IpcCommand::UpdateSettings { settings } => {
                let mon_changed = self.settings.sync_all_monitors != settings.sync_all_monitors;
                self.settings = settings.normalized();
                if self.wallpaper.is_some() && (self.state != PlayerState::Playing || mon_changed) {
                    self.stop_gpu();
                    self.try_start_gpu();
                }
                IpcResponse::Ok
            }
            IpcCommand::StopAndUnload => {
                self.stop_gpu();
                self.stream = None;
                self.wallpaper = None;
                self.state = PlayerState::Idle;
                self.last_error.clear();
                IpcResponse::Ok
            }
            IpcCommand::GetStatus => {
                let (frame_count, codec) = match &self.stream {
                    Some(s) => (s.frame_count, if s.is_hevc() { "H.265" } else { "H.264" }.to_string()),
                    None => (0, String::new()),
                };
                IpcResponse::Status(StatusInfo {
                    state: self.state,
                    wallpaper: self.wallpaper.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    ram_bytes: rss_bytes(),
                    fps: self.settings.fps,
                    frame: self.last_frame.unwrap_or(0),
                    frame_count,
                    codec,
                    exe: std::env::current_exe()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    error: self.last_error.clone(),
                })
            }
            IpcCommand::Shutdown => {
                self.quit = true;
                IpcResponse::Ok
            }
        }
    }
}

fn rss_bytes() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                return kb * 1024;
            }
        }
    }
    0
}

fn on_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    let mut has_battery = false;
    let mut ac_online = false;
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Battery" => has_battery = true,
            "Mains" => {
                if std::fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1" {
                    ac_online = true;
                }
            }
            _ => {}
        }
    }
    has_battery && !ac_online
}

fn handle_client(stream: UnixStream, daemon: &mut Daemon) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    let resp = match reader.read_line(&mut line) {
        Ok(0) | Err(_) => IpcResponse::Error { message: "empty request".into() },
        Ok(n) if n > MAX_REQUEST => IpcResponse::Error { message: "request too large".into() },
        Ok(_) => match serde_json::from_str::<IpcCommand>(line.trim()) {
            Ok(cmd) => daemon.handle(cmd),
            Err(e) => IpcResponse::Error { message: format!("invalid command: {e}") },
        },
    };
    if let Ok(mut bytes) = serde_json::to_vec(&resp) {
        bytes.push(b'\n');
        let mut writer = &stream;
        let _ = writer.write_all(&bytes);
        let _ = writer.flush();
    }
}

pub fn run() {
    let sock_path = paths::socket_path();
    if let Some(parent) = sock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    if sock_path.exists() {
        if UnixStream::connect(&sock_path).is_ok() {
            eprintln!("rwp-player is already running ({})", sock_path.display());
            return;
        }
        let _ = std::fs::remove_file(&sock_path);
    }

    let listener = match UnixListener::bind(&sock_path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("rwp-player: failed to bind {}: {e}", sock_path.display());
            return;
        }
    };
    let _ = listener.set_nonblocking(true);

    let mut daemon = Daemon::new();
    eprintln!(
        "rwp-player {} (Linux Wayland + VA-API DMA-BUF, socket: {}, RSS: {:.1} MB)",
        env!("CARGO_PKG_VERSION"),
        sock_path.display(),
        rss_bytes() as f64 / 1_048_576.0
    );

    loop {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    handle_client(stream, &mut daemon);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
            if daemon.quit {
                break;
            }
        }
        if daemon.quit {
            break;
        }
        daemon.tick();
        std::thread::sleep(daemon.frame_sleep());
    }

    let _ = std::fs::remove_file(&sock_path);
}
