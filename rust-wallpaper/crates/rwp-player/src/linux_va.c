/*
 * Minimal zero-bloat libva (VA-API) shim for Sky Wallpaper on Linux.
 * Uses the system's real <va/va*.h> headers directly so struct layouts and
 * bitfields always match the installed libva ABI.
 */
#include <errno.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <va/va.h>
#include <va/va_dec_hevc.h>
#include <va/va_drm.h>
#include <va/va_drmcommon.h>
#include <va/va_x11.h>
#include <X11/Xlib.h>

#define RWP_MAX_SURFACES 8

/* VA-API and X11 are loaded on demand with dlopen()/dlsym() instead of being
 * linked at build time. Linking libva/libva-drm/libva-x11 directly made
 * rwp-player die inside the dynamic loader on machines without the libva
 * runtime packages (e.g. minimal desktops and the AppImage catalog test host),
 * so even an idle daemon could not answer Studio's GetStatus IPC. The daemon
 * now starts everywhere; VA-API is only required once a wallpaper is played. */
static void *g_va_core;
static void *g_va_drm;
static void *g_va_x11;
static void *g_x11;
static char g_va_error[256];

static __typeof__(&vaInitialize) p_vaInitialize;
static __typeof__(&vaTerminate) p_vaTerminate;
static __typeof__(&vaCreateConfig) p_vaCreateConfig;
static __typeof__(&vaDestroyConfig) p_vaDestroyConfig;
static __typeof__(&vaCreateSurfaces) p_vaCreateSurfaces;
static __typeof__(&vaDestroySurfaces) p_vaDestroySurfaces;
static __typeof__(&vaCreateContext) p_vaCreateContext;
static __typeof__(&vaDestroyContext) p_vaDestroyContext;
static __typeof__(&vaSyncSurface) p_vaSyncSurface;
static __typeof__(&vaCreateBuffer) p_vaCreateBuffer;
static __typeof__(&vaDestroyBuffer) p_vaDestroyBuffer;
static __typeof__(&vaBeginPicture) p_vaBeginPicture;
static __typeof__(&vaRenderPicture) p_vaRenderPicture;
static __typeof__(&vaEndPicture) p_vaEndPicture;
static __typeof__(&vaExportSurfaceHandle) p_vaExportSurfaceHandle;
static __typeof__(&vaGetDisplayDRM) p_vaGetDisplayDRM;
static __typeof__(&vaGetDisplay) p_vaGetDisplay;
static __typeof__(&vaPutSurface) p_vaPutSurface;
static Display *(*p_XOpenDisplay)(const char *);
static int (*p_XCloseDisplay)(Display *);
static int (*p_XFlush)(Display *);

static void set_va_error(const char *msg) {
    snprintf(g_va_error, sizeof(g_va_error), "%s", msg);
}

const char *rwp_va_last_error(void) {
    return g_va_error[0] ? g_va_error : "VA-API error";
}

static void *open_first(const char *const *names) {
    for (int i = 0; names[i]; i++) {
        void *h = dlopen(names[i], RTLD_LAZY | RTLD_LOCAL);
        if (h) return h;
    }
    return NULL;
}

static void *find_sym(const char *name) {
    void *handles[4] = {g_va_x11, g_va_drm, g_va_core, g_x11};
    for (int i = 0; i < 4; i++) {
        if (!handles[i]) continue;
        void *p = dlsym(handles[i], name);
        if (p) return p;
    }
    return NULL;
}

#define REQUIRE_SYM(fn, ptr) do { \
    void *sym__ = find_sym(#fn); \
    if (!sym__) { \
        snprintf(g_va_error, sizeof(g_va_error), "symbol %s not found in VA-API/X11 libraries", #fn); \
        return -1; \
    } \
    memcpy(&(ptr), &sym__, sizeof(ptr)); \
} while (0)

#define OPTIONAL_SYM(fn, ptr) do { \
    void *sym__ = find_sym(#fn); \
    if (sym__) memcpy(&(ptr), &sym__, sizeof(ptr)); \
} while (0)

static int load_va_core(void) {
    static const char *const names[] = {"libva.so.2", "libva.so.1", "libva.so", NULL};
    if (!g_va_core) g_va_core = open_first(names);
    if (!g_va_core) {
        set_va_error("libva.so.2 not found (install libva2)");
        return -1;
    }
    REQUIRE_SYM(vaInitialize, p_vaInitialize);
    REQUIRE_SYM(vaTerminate, p_vaTerminate);
    REQUIRE_SYM(vaCreateConfig, p_vaCreateConfig);
    REQUIRE_SYM(vaDestroyConfig, p_vaDestroyConfig);
    REQUIRE_SYM(vaCreateSurfaces, p_vaCreateSurfaces);
    REQUIRE_SYM(vaDestroySurfaces, p_vaDestroySurfaces);
    REQUIRE_SYM(vaCreateContext, p_vaCreateContext);
    REQUIRE_SYM(vaDestroyContext, p_vaDestroyContext);
    REQUIRE_SYM(vaSyncSurface, p_vaSyncSurface);
    REQUIRE_SYM(vaCreateBuffer, p_vaCreateBuffer);
    REQUIRE_SYM(vaDestroyBuffer, p_vaDestroyBuffer);
    REQUIRE_SYM(vaBeginPicture, p_vaBeginPicture);
    REQUIRE_SYM(vaRenderPicture, p_vaRenderPicture);
    REQUIRE_SYM(vaEndPicture, p_vaEndPicture);
    OPTIONAL_SYM(vaExportSurfaceHandle, p_vaExportSurfaceHandle);
    return 0;
}

static int load_va_drm(void) {
    static const char *const names[] = {"libva-drm.so.2", "libva-drm.so.1", "libva-drm.so", NULL};
    if (load_va_core() != 0) return -1;
    if (!g_va_drm) g_va_drm = open_first(names);
    if (!g_va_drm) {
        set_va_error("libva-drm.so.2 not found (install libva-drm2)");
        return -1;
    }
    REQUIRE_SYM(vaGetDisplayDRM, p_vaGetDisplayDRM);
    return 0;
}

static int load_va_x11(void) {
    static const char *const x11_names[] = {"libX11.so.6", "libX11.so", NULL};
    static const char *const va_x11_names[] = {"libva-x11.so.2", "libva-x11.so.1", "libva-x11.so", NULL};
    if (load_va_core() != 0) return -1;
    if (!g_x11) g_x11 = open_first(x11_names);
    if (!g_x11) {
        set_va_error("libX11.so.6 not found");
        return -1;
    }
    REQUIRE_SYM(XOpenDisplay, p_XOpenDisplay);
    REQUIRE_SYM(XCloseDisplay, p_XCloseDisplay);
    REQUIRE_SYM(XFlush, p_XFlush);
    if (!g_va_x11) g_va_x11 = open_first(va_x11_names);
    if (!g_va_x11) {
        set_va_error("libva-x11.so.2 not found (install libva-x11-2)");
        return -1;
    }
    REQUIRE_SYM(vaGetDisplay, p_vaGetDisplay);
    REQUIRE_SYM(vaPutSurface, p_vaPutSurface);
    return 0;
}

typedef struct {
    int drm_fd;
    Display *x11_dpy;
    Window x11_root;
    int x11_w;
    int x11_h;
    VADisplay dpy;
    VAConfigID cfg;
    VAContextID ctx;
    VASurfaceID surfaces[RWP_MAX_SURFACES];
    uint32_t num_surfaces;
    uint32_t coded_w;
    uint32_t coded_h;
    int is_hevc;
} RwpVa;

typedef struct {
    int32_t fds[4];
    uint32_t num_objects;
    uint32_t fourcc;
    uint32_t width;
    uint32_t height;
    uint32_t num_layers;
    uint32_t layer_object[4];
    uint32_t layer_offset[4];
    uint32_t layer_pitch[4];
    uint64_t modifier;
} RwpDmaBuf;

/* Flat structs passed from Rust (exact copy of parsed H.264/HEVC fields). */
typedef struct {
    uint16_t picture_width_in_mbs_minus1;
    uint16_t picture_height_in_mbs_minus1;
    uint8_t curr_surface;
    uint8_t ref_surface;
    uint8_t has_ref;
    uint8_t is_ref;
    int32_t curr_top_poc;
    int32_t curr_bot_poc;
    int32_t ref_top_poc;
    int32_t ref_bot_poc;
    uint16_t curr_frame_num;
    uint16_t ref_frame_num;
    uint8_t bit_depth_luma_minus8;
    uint8_t bit_depth_chroma_minus8;
    uint8_t num_ref_frames;
    uint8_t chroma_format_idc;
    uint8_t entropy_coding_mode_flag;
    uint8_t weighted_pred_flag;
    uint8_t weighted_bipred_idc;
    uint8_t chroma_qp_index_offset;
    int8_t second_chroma_qp_index_offset;
    int8_t pic_init_qp_minus26;
    uint8_t deblocking_filter_control_present_flag;
    uint8_t redundant_pic_cnt_present_flag;
    uint8_t constrained_intra_pred_flag;
    uint8_t transform_8x8_mode_flag;
    uint8_t direct_8x8_inference_flag;
    uint8_t pic_order_present_flag;
    uint8_t delta_pic_order_always_zero_flag;
    uint8_t pic_order_cnt_type;
    uint8_t num_ref_idx_l0_active_minus1;
    uint8_t num_ref_idx_l1_active_minus1;
    /* Slice header fields */
    uint32_t first_mb_in_slice;
    uint8_t slice_type;
    uint8_t direct_spatial_mv_pred_flag;
    uint8_t luma_log2_weight_denom;
    uint8_t chroma_log2_weight_denom;
    int8_t slice_qp_delta;
    uint8_t disable_deblocking_filter_idc;
    int8_t slice_alpha_c0_offset_div2;
    int8_t slice_beta_offset_div2;
    uint32_t slice_data_bit_offset;
} RwpH264Input;

typedef struct {
    uint16_t pic_width_in_luma_samples;
    uint16_t pic_height_in_luma_samples;
    uint8_t curr_surface;
    uint8_t ref_surface;
    uint8_t has_ref;
    uint8_t chroma_format_idc;
    uint8_t sps_max_dec_pic_buffering_minus1;
    uint8_t log2_min_luma_coding_block_size_minus3;
    uint8_t log2_diff_max_min_luma_coding_block_size;
    uint8_t log2_min_transform_block_size_minus2;
    uint8_t log2_diff_max_min_transform_block_size;
    uint8_t max_transform_hierarchy_depth_inter;
    uint8_t max_transform_hierarchy_depth_intra;
    uint8_t num_short_term_ref_pic_sets;
    uint8_t num_long_term_ref_pics_sps;
    uint8_t num_ref_idx_l0_default_active_minus1;
    uint8_t num_ref_idx_l1_default_active_minus1;
    int8_t init_qp_minus26;
    uint8_t log2_parallel_merge_level_minus2;
    uint8_t diff_cu_qp_delta_depth;
    int8_t pps_cb_qp_offset;
    int8_t pps_cr_qp_offset;
    int8_t pps_beta_offset_div2;
    int8_t pps_tc_offset_div2;
    uint8_t num_tile_columns_minus1;
    uint8_t num_tile_rows_minus1;
    uint16_t column_width_minus1[19];
    uint16_t row_height_minus1[21];
    uint32_t dw_coding_param_tool_flags;
    uint32_t dw_coding_setting_picture_property_flags;
    uint16_t format_and_sequence_info_flags;
    int32_t curr_poc;
    int32_t ref_poc;
} RwpHevcInput;

static int open_render_node(void) {
    static const char *nodes[] = {
        "/dev/dri/renderD128",
        "/dev/dri/renderD129",
        "/dev/dri/renderD130",
        "/dev/dri/renderD131",
    };
    for (size_t i = 0; i < sizeof(nodes) / sizeof(nodes[0]); i++) {
        int fd = open(nodes[i], O_RDWR | O_CLOEXEC);
        if (fd >= 0) {
            return fd;
        }
    }
    return -1;
}

void rwp_va_close(RwpVa *va) {
    if (!va) return;
    if (va->dpy) {
        if (va->ctx != VA_INVALID_ID) {
            p_vaDestroyContext(va->dpy, va->ctx);
        }
        if (va->num_surfaces > 0) {
            p_vaDestroySurfaces(va->dpy, va->surfaces, (int)va->num_surfaces);
        }
        if (va->cfg != VA_INVALID_ID) {
            p_vaDestroyConfig(va->dpy, va->cfg);
        }
        p_vaTerminate(va->dpy);
    }
    if (va->drm_fd >= 0) {
        close(va->drm_fd);
    }
    if (va->x11_dpy) {
        p_XCloseDisplay(va->x11_dpy);
    }
    free(va);
}

static RwpVa *rwp_va_init_common(RwpVa *va, uint32_t coded_w, uint32_t coded_h, int is_hevc, uint32_t num_surfaces) {
    int major = 0, minor = 0;
    VAStatus st = p_vaInitialize(va->dpy, &major, &minor);
    if (st != VA_STATUS_SUCCESS) {
        snprintf(g_va_error, sizeof(g_va_error), "vaInitialize failed (VA error %d; check GPU/VA-API drivers)", (int)st);
        /* vaTerminate must only be called on an initialized display; keep rwp_va_close
         * from calling into libva, but still close the DRM fd / X11 display. */
        va->dpy = NULL;
        rwp_va_close(va);
        return NULL;
    }

    VAProfile profile = is_hevc ? VAProfileHEVCMain : VAProfileH264High;
    VAConfigAttrib attr;
    memset(&attr, 0, sizeof(attr));
    attr.type = VAConfigAttribRTFormat;
    attr.value = VA_RT_FORMAT_YUV420;
    st = p_vaCreateConfig(va->dpy, profile, VAEntrypointVLD, &attr, 1, &va->cfg);
    if (st != VA_STATUS_SUCCESS) {
        snprintf(g_va_error, sizeof(g_va_error), "vaCreateConfig failed (VA error %d; profile unsupported)", (int)st);
        rwp_va_close(va);
        return NULL;
    }

    VASurfaceAttrib s_attrs[1];
    memset(s_attrs, 0, sizeof(s_attrs));
    s_attrs[0].type = VASurfaceAttribPixelFormat;
    s_attrs[0].flags = VA_SURFACE_ATTRIB_SETTABLE;
    s_attrs[0].value.type = VAGenericValueTypeInteger;
    s_attrs[0].value.value.i = VA_FOURCC_NV12;

    st = p_vaCreateSurfaces(va->dpy, VA_RT_FORMAT_YUV420, coded_w, coded_h,
                            va->surfaces, num_surfaces, s_attrs, 1);
    if (st != VA_STATUS_SUCCESS) {
        snprintf(g_va_error, sizeof(g_va_error), "vaCreateSurfaces failed (VA error %d)", (int)st);
        rwp_va_close(va);
        return NULL;
    }
    va->num_surfaces = num_surfaces;

    st = p_vaCreateContext(va->dpy, va->cfg, (int)coded_w, (int)coded_h, VA_PROGRESSIVE,
                           va->surfaces, (int)num_surfaces, &va->ctx);
    if (st != VA_STATUS_SUCCESS) {
        snprintf(g_va_error, sizeof(g_va_error), "vaCreateContext failed (VA error %d)", (int)st);
        rwp_va_close(va);
        return NULL;
    }
    return va;
}

RwpVa *rwp_va_open(uint32_t coded_w, uint32_t coded_h, int is_hevc, uint32_t num_surfaces) {
    if (num_surfaces == 0 || num_surfaces > RWP_MAX_SURFACES) {
        return NULL;
    }
    g_va_error[0] = '\0';
    if (load_va_drm() != 0) {
        return NULL;
    }
    RwpVa *va = (RwpVa *)calloc(1, sizeof(RwpVa));
    if (!va) return NULL;
    va->drm_fd = -1;
    va->cfg = VA_INVALID_ID;
    va->ctx = VA_INVALID_ID;
    va->coded_w = coded_w;
    va->coded_h = coded_h;
    va->is_hevc = is_hevc;

    va->drm_fd = open_render_node();
    if (va->drm_fd < 0) {
        set_va_error("no /dev/dri/renderD* device found");
        rwp_va_close(va);
        return NULL;
    }
    va->dpy = p_vaGetDisplayDRM(va->drm_fd);
    if (!va->dpy) {
        set_va_error("vaGetDisplayDRM failed");
        rwp_va_close(va);
        return NULL;
    }
    return rwp_va_init_common(va, coded_w, coded_h, is_hevc, num_surfaces);
}

RwpVa *rwp_va_open_x11(uint32_t coded_w, uint32_t coded_h, int is_hevc, uint32_t num_surfaces) {
    if (num_surfaces == 0 || num_surfaces > RWP_MAX_SURFACES) {
        return NULL;
    }
    g_va_error[0] = '\0';
    if (load_va_x11() != 0) {
        return NULL;
    }
    RwpVa *va = (RwpVa *)calloc(1, sizeof(RwpVa));
    if (!va) return NULL;
    va->drm_fd = -1;
    va->cfg = VA_INVALID_ID;
    va->ctx = VA_INVALID_ID;
    va->coded_w = coded_w;
    va->coded_h = coded_h;
    va->is_hevc = is_hevc;

    va->x11_dpy = p_XOpenDisplay(NULL);
    if (!va->x11_dpy) {
        set_va_error("cannot open X11 display (DISPLAY)");
        rwp_va_close(va);
        return NULL;
    }
    /* DefaultScreen/RootWindow/DisplayWidth/DisplayHeight are Xlib.h macros over
     * fields of Display/Screen, so they need no libX11 symbol at runtime. */
    int screen = DefaultScreen(va->x11_dpy);
    va->x11_root = RootWindow(va->x11_dpy, screen);
    va->x11_w = DisplayWidth(va->x11_dpy, screen);
    va->x11_h = DisplayHeight(va->x11_dpy, screen);

    va->dpy = p_vaGetDisplay(va->x11_dpy);
    if (!va->dpy) {
        set_va_error("vaGetDisplay(X11) failed");
        rwp_va_close(va);
        return NULL;
    }
    return rwp_va_init_common(va, coded_w, coded_h, is_hevc, num_surfaces);
}

int rwp_va_put_x11(RwpVa *va, uint8_t surface, uint32_t src_w, uint32_t src_h) {
    if (!va || !va->x11_dpy || surface >= va->num_surfaces || src_w == 0 || src_h == 0) {
        return -1;
    }
    if (p_vaSyncSurface(va->dpy, va->surfaces[surface]) != VA_STATUS_SUCCESS) {
        return -2;
    }
    int dst_w = va->x11_w;
    int dst_h = va->x11_h;
    if (dst_w <= 0 || dst_h <= 0) {
        return -3;
    }
    /* Aspect-ratio-preserving cover-crop */
    double src_ar = (double)src_w / (double)src_h;
    double dst_ar = (double)dst_w / (double)dst_h;
    short sx = 0, sy = 0;
    unsigned short sw = (unsigned short)src_w;
    unsigned short sh = (unsigned short)src_h;
    if (src_ar > dst_ar) {
        double crop_w = (double)src_h * dst_ar;
        if (crop_w < (double)src_w) {
            sx = (short)(((double)src_w - crop_w) * 0.5);
            sw = (unsigned short)crop_w;
        }
    } else {
        double crop_h = (double)src_w / dst_ar;
        if (crop_h < (double)src_h) {
            sy = (short)(((double)src_h - crop_h) * 0.5);
            sh = (unsigned short)crop_h;
        }
    }
    VAStatus st = p_vaPutSurface(
        va->dpy,
        va->surfaces[surface],
        (Drawable)va->x11_root,
        sx, sy, sw, sh,
        0, 0, (unsigned short)dst_w, (unsigned short)dst_h,
        NULL, 0, VA_FRAME_PICTURE);
    p_XFlush(va->x11_dpy);
    return (st == VA_STATUS_SUCCESS) ? 0 : -4;
}

static void init_va_pic_h264(VAPictureH264 *p) {
    p->picture_id = VA_INVALID_SURFACE;
    p->frame_idx = 0;
    p->flags = VA_PICTURE_H264_INVALID;
    p->TopFieldOrderCnt = 0;
    p->BottomFieldOrderCnt = 0;
}

int rwp_va_decode_h264(RwpVa *va, const RwpH264Input *in, const uint8_t *nal, uint32_t nal_len) {
    if (!va || !in || !nal || nal_len == 0 || in->curr_surface >= va->num_surfaces) {
        return -1;
    }

    VAPictureParameterBufferH264 pp;
    memset(&pp, 0, sizeof(pp));
    pp.CurrPic.picture_id = va->surfaces[in->curr_surface];
    pp.CurrPic.frame_idx = in->curr_frame_num;
    pp.CurrPic.flags = in->is_ref ? VA_PICTURE_H264_SHORT_TERM_REFERENCE : 0;
    pp.CurrPic.TopFieldOrderCnt = in->curr_top_poc;
    pp.CurrPic.BottomFieldOrderCnt = in->curr_bot_poc;

    for (int i = 0; i < 16; i++) {
        init_va_pic_h264(&pp.ReferenceFrames[i]);
    }
    if (in->has_ref && in->ref_surface < va->num_surfaces) {
        pp.ReferenceFrames[0].picture_id = va->surfaces[in->ref_surface];
        pp.ReferenceFrames[0].frame_idx = in->ref_frame_num;
        pp.ReferenceFrames[0].flags = VA_PICTURE_H264_SHORT_TERM_REFERENCE;
        pp.ReferenceFrames[0].TopFieldOrderCnt = in->ref_top_poc;
        pp.ReferenceFrames[0].BottomFieldOrderCnt = in->ref_bot_poc;
    }

    pp.picture_width_in_mbs_minus1 = in->picture_width_in_mbs_minus1;
    pp.picture_height_in_mbs_minus1 = in->picture_height_in_mbs_minus1;
    pp.bit_depth_luma_minus8 = in->bit_depth_luma_minus8;
    pp.bit_depth_chroma_minus8 = in->bit_depth_chroma_minus8;
    pp.num_ref_frames = in->num_ref_frames;
    pp.seq_fields.bits.chroma_format_idc = in->chroma_format_idc;
    pp.seq_fields.bits.frame_mbs_only_flag = 1;
    pp.seq_fields.bits.direct_8x8_inference_flag = in->direct_8x8_inference_flag;
    pp.seq_fields.bits.delta_pic_order_always_zero_flag = in->delta_pic_order_always_zero_flag;
    pp.seq_fields.bits.pic_order_cnt_type = in->pic_order_cnt_type;

    pp.pic_init_qp_minus26 = in->pic_init_qp_minus26;
    pp.chroma_qp_index_offset = (int8_t)in->chroma_qp_index_offset;
    pp.second_chroma_qp_index_offset = in->second_chroma_qp_index_offset;
    pp.pic_fields.bits.entropy_coding_mode_flag = in->entropy_coding_mode_flag;
    pp.pic_fields.bits.weighted_pred_flag = in->weighted_pred_flag;
    pp.pic_fields.bits.weighted_bipred_idc = in->weighted_bipred_idc;
    pp.pic_fields.bits.transform_8x8_mode_flag = in->transform_8x8_mode_flag;
    pp.pic_fields.bits.constrained_intra_pred_flag = in->constrained_intra_pred_flag;
    pp.pic_fields.bits.pic_order_present_flag = in->pic_order_present_flag;
    pp.pic_fields.bits.deblocking_filter_control_present_flag = in->deblocking_filter_control_present_flag;
    pp.pic_fields.bits.redundant_pic_cnt_present_flag = in->redundant_pic_cnt_present_flag;
    pp.pic_fields.bits.reference_pic_flag = in->is_ref;
    pp.frame_num = in->curr_frame_num;

    VAIQMatrixBufferH264 iq;
    memset(&iq, 16, sizeof(iq));

    VASliceParameterBufferH264 sp;
    memset(&sp, 0, sizeof(sp));
    sp.slice_data_size = nal_len;
    sp.slice_data_offset = 0;
    sp.slice_data_flag = VA_SLICE_DATA_FLAG_ALL;
    sp.slice_data_bit_offset = (uint16_t)in->slice_data_bit_offset;
    sp.first_mb_in_slice = (uint16_t)in->first_mb_in_slice;
    sp.slice_type = in->slice_type;
    sp.direct_spatial_mv_pred_flag = in->direct_spatial_mv_pred_flag;
    sp.num_ref_idx_l0_active_minus1 = in->num_ref_idx_l0_active_minus1;
    sp.num_ref_idx_l1_active_minus1 = in->num_ref_idx_l1_active_minus1;
    sp.luma_log2_weight_denom = in->luma_log2_weight_denom;
    sp.chroma_log2_weight_denom = in->chroma_log2_weight_denom;
    sp.slice_qp_delta = in->slice_qp_delta;
    sp.disable_deblocking_filter_idc = in->disable_deblocking_filter_idc;
    sp.slice_alpha_c0_offset_div2 = in->slice_alpha_c0_offset_div2;
    sp.slice_beta_offset_div2 = in->slice_beta_offset_div2;
    for (int i = 0; i < 32; i++) {
        init_va_pic_h264(&sp.RefPicList0[i]);
        init_va_pic_h264(&sp.RefPicList1[i]);
    }
    if (in->has_ref && in->ref_surface < va->num_surfaces) {
        sp.RefPicList0[0] = pp.ReferenceFrames[0];
    }

    VABufferID bufs[4] = {VA_INVALID_ID, VA_INVALID_ID, VA_INVALID_ID, VA_INVALID_ID};
    if (p_vaCreateBuffer(va->dpy, va->ctx, VAPictureParameterBufferType, sizeof(pp), 1, &pp, &bufs[0]) != VA_STATUS_SUCCESS ||
        p_vaCreateBuffer(va->dpy, va->ctx, VAIQMatrixBufferType, sizeof(iq), 1, &iq, &bufs[1]) != VA_STATUS_SUCCESS ||
        p_vaCreateBuffer(va->dpy, va->ctx, VASliceParameterBufferType, sizeof(sp), 1, &sp, &bufs[2]) != VA_STATUS_SUCCESS ||
        p_vaCreateBuffer(va->dpy, va->ctx, VASliceDataBufferType, nal_len, 1, (void *)nal, &bufs[3]) != VA_STATUS_SUCCESS) {
        for (int i = 0; i < 4; i++) {
            if (bufs[i] != VA_INVALID_ID) p_vaDestroyBuffer(va->dpy, bufs[i]);
        }
        return -2;
    }

    VAStatus st = p_vaBeginPicture(va->dpy, va->ctx, va->surfaces[in->curr_surface]);
    if (st == VA_STATUS_SUCCESS) {
        st = p_vaRenderPicture(va->dpy, va->ctx, bufs, 4);
    }
    VAStatus st_end = p_vaEndPicture(va->dpy, va->ctx);
    for (int i = 0; i < 4; i++) {
        p_vaDestroyBuffer(va->dpy, bufs[i]);
    }
    return (st == VA_STATUS_SUCCESS && st_end == VA_STATUS_SUCCESS) ? 0 : -3;
}

/* Multi-slice frames (e.g. H.264/HEVC MP4s produced by hardware encoders with
 * several slices per picture). Frames with a single slice keep using the
 * original functions above unchanged. */
#define RWP_MAX_SLICES 256

typedef struct {
    const uint8_t *data;
    uint32_t size;
    uint32_t first_mb_in_slice;
    uint8_t slice_type;
    uint8_t direct_spatial_mv_pred_flag;
    uint8_t luma_log2_weight_denom;
    uint8_t chroma_log2_weight_denom;
    int8_t slice_qp_delta;
    uint8_t disable_deblocking_filter_idc;
    int8_t slice_alpha_c0_offset_div2;
    int8_t slice_beta_offset_div2;
    uint32_t slice_data_bit_offset;
} RwpH264Slice;

typedef struct {
    const uint8_t *data;
    uint32_t size;
} RwpSliceBuf;

int rwp_va_decode_h264_slices(RwpVa *va, const RwpH264Input *in, const RwpH264Slice *slices, uint32_t count) {
    if (!va || !in || !slices || count < 2 || count > RWP_MAX_SLICES || in->curr_surface >= va->num_surfaces) {
        return -1;
    }
    for (uint32_t i = 0; i < count; i++) {
        if (!slices[i].data || slices[i].size == 0) {
            return -1;
        }
    }

    VAPictureParameterBufferH264 pp;
    memset(&pp, 0, sizeof(pp));
    pp.CurrPic.picture_id = va->surfaces[in->curr_surface];
    pp.CurrPic.frame_idx = in->curr_frame_num;
    pp.CurrPic.flags = in->is_ref ? VA_PICTURE_H264_SHORT_TERM_REFERENCE : 0;
    pp.CurrPic.TopFieldOrderCnt = in->curr_top_poc;
    pp.CurrPic.BottomFieldOrderCnt = in->curr_bot_poc;
    for (int i = 0; i < 16; i++) {
        init_va_pic_h264(&pp.ReferenceFrames[i]);
    }
    if (in->has_ref && in->ref_surface < va->num_surfaces) {
        pp.ReferenceFrames[0].picture_id = va->surfaces[in->ref_surface];
        pp.ReferenceFrames[0].frame_idx = in->ref_frame_num;
        pp.ReferenceFrames[0].flags = VA_PICTURE_H264_SHORT_TERM_REFERENCE;
        pp.ReferenceFrames[0].TopFieldOrderCnt = in->ref_top_poc;
        pp.ReferenceFrames[0].BottomFieldOrderCnt = in->ref_bot_poc;
    }
    pp.picture_width_in_mbs_minus1 = in->picture_width_in_mbs_minus1;
    pp.picture_height_in_mbs_minus1 = in->picture_height_in_mbs_minus1;
    pp.bit_depth_luma_minus8 = in->bit_depth_luma_minus8;
    pp.bit_depth_chroma_minus8 = in->bit_depth_chroma_minus8;
    pp.num_ref_frames = in->num_ref_frames;
    pp.seq_fields.bits.chroma_format_idc = in->chroma_format_idc;
    pp.seq_fields.bits.frame_mbs_only_flag = 1;
    pp.seq_fields.bits.direct_8x8_inference_flag = in->direct_8x8_inference_flag;
    pp.seq_fields.bits.delta_pic_order_always_zero_flag = in->delta_pic_order_always_zero_flag;
    pp.seq_fields.bits.pic_order_cnt_type = in->pic_order_cnt_type;
    pp.pic_init_qp_minus26 = in->pic_init_qp_minus26;
    pp.chroma_qp_index_offset = (int8_t)in->chroma_qp_index_offset;
    pp.second_chroma_qp_index_offset = in->second_chroma_qp_index_offset;
    pp.pic_fields.bits.entropy_coding_mode_flag = in->entropy_coding_mode_flag;
    pp.pic_fields.bits.weighted_pred_flag = in->weighted_pred_flag;
    pp.pic_fields.bits.weighted_bipred_idc = in->weighted_bipred_idc;
    pp.pic_fields.bits.transform_8x8_mode_flag = in->transform_8x8_mode_flag;
    pp.pic_fields.bits.constrained_intra_pred_flag = in->constrained_intra_pred_flag;
    pp.pic_fields.bits.pic_order_present_flag = in->pic_order_present_flag;
    pp.pic_fields.bits.deblocking_filter_control_present_flag = in->deblocking_filter_control_present_flag;
    pp.pic_fields.bits.redundant_pic_cnt_present_flag = in->redundant_pic_cnt_present_flag;
    pp.pic_fields.bits.reference_pic_flag = in->is_ref;
    pp.frame_num = in->curr_frame_num;

    VAIQMatrixBufferH264 iq;
    memset(&iq, 16, sizeof(iq));

    VABufferID bufs[2 + 2 * RWP_MAX_SLICES];
    const int max_bufs = 2 + 2 * (int)RWP_MAX_SLICES;
    for (int i = 0; i < max_bufs; i++) bufs[i] = VA_INVALID_ID;

    int nb = 0;
    VAStatus st = p_vaCreateBuffer(va->dpy, va->ctx, VAPictureParameterBufferType, sizeof(pp), 1, &pp, &bufs[nb]);
    if (st == VA_STATUS_SUCCESS) nb++;
    if (st == VA_STATUS_SUCCESS) {
        st = p_vaCreateBuffer(va->dpy, va->ctx, VAIQMatrixBufferType, sizeof(iq), 1, &iq, &bufs[nb]);
        if (st == VA_STATUS_SUCCESS) nb++;
    }
    for (uint32_t i = 0; st == VA_STATUS_SUCCESS && i < count; i++) {
        VASliceParameterBufferH264 sp;
        memset(&sp, 0, sizeof(sp));
        sp.slice_data_size = slices[i].size;
        sp.slice_data_offset = 0;
        sp.slice_data_flag = VA_SLICE_DATA_FLAG_ALL;
        sp.slice_data_bit_offset = (uint16_t)slices[i].slice_data_bit_offset;
        sp.first_mb_in_slice = (uint16_t)slices[i].first_mb_in_slice;
        sp.slice_type = slices[i].slice_type;
        sp.direct_spatial_mv_pred_flag = slices[i].direct_spatial_mv_pred_flag;
        sp.num_ref_idx_l0_active_minus1 = in->num_ref_idx_l0_active_minus1;
        sp.num_ref_idx_l1_active_minus1 = in->num_ref_idx_l1_active_minus1;
        sp.luma_log2_weight_denom = slices[i].luma_log2_weight_denom;
        sp.chroma_log2_weight_denom = slices[i].chroma_log2_weight_denom;
        sp.slice_qp_delta = slices[i].slice_qp_delta;
        sp.disable_deblocking_filter_idc = slices[i].disable_deblocking_filter_idc;
        sp.slice_alpha_c0_offset_div2 = slices[i].slice_alpha_c0_offset_div2;
        sp.slice_beta_offset_div2 = slices[i].slice_beta_offset_div2;
        for (int j = 0; j < 32; j++) {
            init_va_pic_h264(&sp.RefPicList0[j]);
            init_va_pic_h264(&sp.RefPicList1[j]);
        }
        if (in->has_ref && in->ref_surface < va->num_surfaces) {
            sp.RefPicList0[0] = pp.ReferenceFrames[0];
        }
        st = p_vaCreateBuffer(va->dpy, va->ctx, VASliceParameterBufferType, sizeof(sp), 1, &sp, &bufs[nb]);
        if (st != VA_STATUS_SUCCESS) break;
        nb++;
        st = p_vaCreateBuffer(va->dpy, va->ctx, VASliceDataBufferType, slices[i].size, 1, (void *)slices[i].data, &bufs[nb]);
        if (st != VA_STATUS_SUCCESS) break;
        nb++;
    }

    int rc = 0;
    if (st != VA_STATUS_SUCCESS) {
        rc = -2;
    } else {
        VAStatus st_begin = p_vaBeginPicture(va->dpy, va->ctx, va->surfaces[in->curr_surface]);
        VAStatus st_render = VA_STATUS_SUCCESS;
        if (st_begin == VA_STATUS_SUCCESS) {
            st_render = p_vaRenderPicture(va->dpy, va->ctx, bufs, nb);
        }
        VAStatus st_end = p_vaEndPicture(va->dpy, va->ctx);
        rc = (st_begin == VA_STATUS_SUCCESS && st_render == VA_STATUS_SUCCESS && st_end == VA_STATUS_SUCCESS) ? 0 : -3;
    }
    for (int i = 0; i < nb; i++) {
        if (bufs[i] != VA_INVALID_ID) p_vaDestroyBuffer(va->dpy, bufs[i]);
    }
    return rc;
}

static void init_va_pic_hevc(VAPictureHEVC *p) {
    p->picture_id = VA_INVALID_SURFACE;
    p->pic_order_cnt = 0;
    p->flags = VA_PICTURE_HEVC_INVALID;
}

int rwp_va_decode_hevc(RwpVa *va, const RwpHevcInput *in, const uint8_t *nal, uint32_t nal_len) {
    if (!va || !in || !nal || nal_len == 0 || in->curr_surface >= va->num_surfaces) {
        return -1;
    }

    VAPictureParameterBufferHEVC pp;
    memset(&pp, 0, sizeof(pp));
    pp.CurrPic.picture_id = va->surfaces[in->curr_surface];
    pp.CurrPic.pic_order_cnt = in->curr_poc;
    pp.CurrPic.flags = 0;
    for (int i = 0; i < 15; i++) {
        init_va_pic_hevc(&pp.ReferenceFrames[i]);
    }
    if (in->has_ref && in->ref_surface < va->num_surfaces) {
        pp.ReferenceFrames[0].picture_id = va->surfaces[in->ref_surface];
        pp.ReferenceFrames[0].pic_order_cnt = in->ref_poc;
        pp.ReferenceFrames[0].flags = VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE;
    }

    pp.pic_width_in_luma_samples = in->pic_width_in_luma_samples;
    pp.pic_height_in_luma_samples = in->pic_height_in_luma_samples;
    pp.pic_fields.bits.chroma_format_idc = in->chroma_format_idc;
    pp.pic_fields.bits.amp_enabled_flag = (in->dw_coding_param_tool_flags >> 0) & 1;
    pp.slice_parsing_fields.bits.sample_adaptive_offset_enabled_flag = (in->dw_coding_param_tool_flags >> 1) & 1;
    pp.pic_fields.bits.pcm_enabled_flag = (in->dw_coding_param_tool_flags >> 2) & 1;
    pp.pic_fields.bits.pcm_loop_filter_disabled_flag = (in->dw_coding_param_tool_flags >> 3) & 1;
    pp.slice_parsing_fields.bits.long_term_ref_pics_present_flag = (in->dw_coding_param_tool_flags >> 4) & 1;
    pp.slice_parsing_fields.bits.sps_temporal_mvp_enabled_flag = (in->dw_coding_param_tool_flags >> 5) & 1;
    pp.pic_fields.bits.strong_intra_smoothing_enabled_flag = (in->dw_coding_param_tool_flags >> 6) & 1;
    pp.slice_parsing_fields.bits.dependent_slice_segments_enabled_flag = (in->dw_coding_param_tool_flags >> 7) & 1;
    pp.slice_parsing_fields.bits.output_flag_present_flag = (in->dw_coding_param_tool_flags >> 8) & 1;
    pp.pic_fields.bits.sign_data_hiding_enabled_flag = (in->dw_coding_param_tool_flags >> 10) & 1;
    pp.pic_fields.bits.constrained_intra_pred_flag = (in->dw_coding_param_tool_flags >> 11) & 1;
    pp.pic_fields.bits.transform_skip_enabled_flag = (in->dw_coding_param_tool_flags >> 12) & 1;
    pp.pic_fields.bits.cu_qp_delta_enabled_flag = (in->dw_coding_param_tool_flags >> 13) & 1;
    pp.pic_fields.bits.weighted_pred_flag = (in->dw_coding_param_tool_flags >> 14) & 1;
    pp.pic_fields.bits.weighted_bipred_flag = (in->dw_coding_param_tool_flags >> 15) & 1;
    pp.pic_fields.bits.transquant_bypass_enabled_flag = (in->dw_coding_param_tool_flags >> 16) & 1;
    pp.pic_fields.bits.tiles_enabled_flag = (in->dw_coding_param_tool_flags >> 17) & 1;
    pp.pic_fields.bits.entropy_coding_sync_enabled_flag = (in->dw_coding_param_tool_flags >> 18) & 1;
    pp.pic_fields.bits.pps_loop_filter_across_slices_enabled_flag = (in->dw_coding_param_tool_flags >> 19) & 1;
    pp.pic_fields.bits.loop_filter_across_tiles_enabled_flag = (in->dw_coding_param_tool_flags >> 20) & 1;

    pp.sps_max_dec_pic_buffering_minus1 = in->sps_max_dec_pic_buffering_minus1;
    pp.log2_min_luma_coding_block_size_minus3 = in->log2_min_luma_coding_block_size_minus3;
    pp.log2_diff_max_min_luma_coding_block_size = in->log2_diff_max_min_luma_coding_block_size;
    pp.log2_min_transform_block_size_minus2 = in->log2_min_transform_block_size_minus2;
    pp.log2_diff_max_min_transform_block_size = in->log2_diff_max_min_transform_block_size;
    pp.max_transform_hierarchy_depth_inter = in->max_transform_hierarchy_depth_inter;
    pp.max_transform_hierarchy_depth_intra = in->max_transform_hierarchy_depth_intra;
    pp.num_short_term_ref_pic_sets = in->num_short_term_ref_pic_sets;
    pp.num_long_term_ref_pic_sps = in->num_long_term_ref_pics_sps;
    pp.num_ref_idx_l0_default_active_minus1 = in->num_ref_idx_l0_default_active_minus1;
    pp.num_ref_idx_l1_default_active_minus1 = in->num_ref_idx_l1_default_active_minus1;
    pp.init_qp_minus26 = in->init_qp_minus26;
    pp.log2_parallel_merge_level_minus2 = in->log2_parallel_merge_level_minus2;
    pp.diff_cu_qp_delta_depth = in->diff_cu_qp_delta_depth;
    pp.pps_cb_qp_offset = in->pps_cb_qp_offset;
    pp.pps_cr_qp_offset = in->pps_cr_qp_offset;
    pp.pps_beta_offset_div2 = in->pps_beta_offset_div2;
    pp.pps_tc_offset_div2 = in->pps_tc_offset_div2;
    pp.num_tile_columns_minus1 = in->num_tile_columns_minus1;
    pp.num_tile_rows_minus1 = in->num_tile_rows_minus1;
    memcpy(pp.column_width_minus1, in->column_width_minus1, sizeof(pp.column_width_minus1));
    memcpy(pp.row_height_minus1, in->row_height_minus1, sizeof(pp.row_height_minus1));

    VASliceParameterBufferHEVC sp;
    memset(&sp, 0, sizeof(sp));
    sp.slice_data_size = nal_len;
    sp.slice_data_offset = 0;
    sp.slice_data_flag = VA_SLICE_DATA_FLAG_ALL;
    sp.slice_data_byte_offset = 2; /* 2-byte HEVC NAL header */

    VABufferID bufs[3] = {VA_INVALID_ID, VA_INVALID_ID, VA_INVALID_ID};
    if (p_vaCreateBuffer(va->dpy, va->ctx, VAPictureParameterBufferType, sizeof(pp), 1, &pp, &bufs[0]) != VA_STATUS_SUCCESS ||
        p_vaCreateBuffer(va->dpy, va->ctx, VASliceParameterBufferType, sizeof(sp), 1, &sp, &bufs[1]) != VA_STATUS_SUCCESS ||
        p_vaCreateBuffer(va->dpy, va->ctx, VASliceDataBufferType, nal_len, 1, (void *)nal, &bufs[2]) != VA_STATUS_SUCCESS) {
        for (int i = 0; i < 3; i++) {
            if (bufs[i] != VA_INVALID_ID) p_vaDestroyBuffer(va->dpy, bufs[i]);
        }
        return -2;
    }

    VAStatus st = p_vaBeginPicture(va->dpy, va->ctx, va->surfaces[in->curr_surface]);
    if (st == VA_STATUS_SUCCESS) {
        st = p_vaRenderPicture(va->dpy, va->ctx, bufs, 3);
    }
    VAStatus st_end = p_vaEndPicture(va->dpy, va->ctx);
    for (int i = 0; i < 3; i++) {
        p_vaDestroyBuffer(va->dpy, bufs[i]);
    }
    return (st == VA_STATUS_SUCCESS && st_end == VA_STATUS_SUCCESS) ? 0 : -3;
}

int rwp_va_decode_hevc_slices(RwpVa *va, const RwpHevcInput *in, const RwpSliceBuf *slices, uint32_t count) {
    if (!va || !in || !slices || count < 2 || count > RWP_MAX_SLICES || in->curr_surface >= va->num_surfaces) {
        return -1;
    }
    for (uint32_t i = 0; i < count; i++) {
        if (!slices[i].data || slices[i].size == 0) {
            return -1;
        }
    }

    VAPictureParameterBufferHEVC pp;
    memset(&pp, 0, sizeof(pp));
    pp.CurrPic.picture_id = va->surfaces[in->curr_surface];
    pp.CurrPic.pic_order_cnt = in->curr_poc;
    pp.CurrPic.flags = 0;
    for (int i = 0; i < 15; i++) {
        init_va_pic_hevc(&pp.ReferenceFrames[i]);
    }
    if (in->has_ref && in->ref_surface < va->num_surfaces) {
        pp.ReferenceFrames[0].picture_id = va->surfaces[in->ref_surface];
        pp.ReferenceFrames[0].pic_order_cnt = in->ref_poc;
        pp.ReferenceFrames[0].flags = VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE;
    }
    pp.pic_width_in_luma_samples = in->pic_width_in_luma_samples;
    pp.pic_height_in_luma_samples = in->pic_height_in_luma_samples;
    pp.pic_fields.bits.chroma_format_idc = in->chroma_format_idc;
    pp.pic_fields.bits.amp_enabled_flag = (in->dw_coding_param_tool_flags >> 0) & 1;
    pp.slice_parsing_fields.bits.sample_adaptive_offset_enabled_flag = (in->dw_coding_param_tool_flags >> 1) & 1;
    pp.pic_fields.bits.pcm_enabled_flag = (in->dw_coding_param_tool_flags >> 2) & 1;
    pp.pic_fields.bits.pcm_loop_filter_disabled_flag = (in->dw_coding_param_tool_flags >> 3) & 1;
    pp.slice_parsing_fields.bits.long_term_ref_pics_present_flag = (in->dw_coding_param_tool_flags >> 4) & 1;
    pp.slice_parsing_fields.bits.sps_temporal_mvp_enabled_flag = (in->dw_coding_param_tool_flags >> 5) & 1;
    pp.pic_fields.bits.strong_intra_smoothing_enabled_flag = (in->dw_coding_param_tool_flags >> 6) & 1;
    pp.slice_parsing_fields.bits.dependent_slice_segments_enabled_flag = (in->dw_coding_param_tool_flags >> 7) & 1;
    pp.slice_parsing_fields.bits.output_flag_present_flag = (in->dw_coding_param_tool_flags >> 8) & 1;
    pp.pic_fields.bits.sign_data_hiding_enabled_flag = (in->dw_coding_param_tool_flags >> 10) & 1;
    pp.pic_fields.bits.constrained_intra_pred_flag = (in->dw_coding_param_tool_flags >> 11) & 1;
    pp.pic_fields.bits.transform_skip_enabled_flag = (in->dw_coding_param_tool_flags >> 12) & 1;
    pp.pic_fields.bits.cu_qp_delta_enabled_flag = (in->dw_coding_param_tool_flags >> 13) & 1;
    pp.pic_fields.bits.weighted_pred_flag = (in->dw_coding_param_tool_flags >> 14) & 1;
    pp.pic_fields.bits.weighted_bipred_flag = (in->dw_coding_param_tool_flags >> 15) & 1;
    pp.pic_fields.bits.transquant_bypass_enabled_flag = (in->dw_coding_param_tool_flags >> 16) & 1;
    pp.pic_fields.bits.tiles_enabled_flag = (in->dw_coding_param_tool_flags >> 17) & 1;
    pp.pic_fields.bits.entropy_coding_sync_enabled_flag = (in->dw_coding_param_tool_flags >> 18) & 1;
    pp.pic_fields.bits.pps_loop_filter_across_slices_enabled_flag = (in->dw_coding_param_tool_flags >> 19) & 1;
    pp.pic_fields.bits.loop_filter_across_tiles_enabled_flag = (in->dw_coding_param_tool_flags >> 20) & 1;
    pp.sps_max_dec_pic_buffering_minus1 = in->sps_max_dec_pic_buffering_minus1;
    pp.log2_min_luma_coding_block_size_minus3 = in->log2_min_luma_coding_block_size_minus3;
    pp.log2_diff_max_min_luma_coding_block_size = in->log2_diff_max_min_luma_coding_block_size;
    pp.log2_min_transform_block_size_minus2 = in->log2_min_transform_block_size_minus2;
    pp.log2_diff_max_min_transform_block_size = in->log2_diff_max_min_transform_block_size;
    pp.max_transform_hierarchy_depth_inter = in->max_transform_hierarchy_depth_inter;
    pp.max_transform_hierarchy_depth_intra = in->max_transform_hierarchy_depth_intra;
    pp.num_short_term_ref_pic_sets = in->num_short_term_ref_pic_sets;
    pp.num_long_term_ref_pic_sps = in->num_long_term_ref_pics_sps;
    pp.num_ref_idx_l0_default_active_minus1 = in->num_ref_idx_l0_default_active_minus1;
    pp.num_ref_idx_l1_default_active_minus1 = in->num_ref_idx_l1_default_active_minus1;
    pp.init_qp_minus26 = in->init_qp_minus26;
    pp.log2_parallel_merge_level_minus2 = in->log2_parallel_merge_level_minus2;
    pp.diff_cu_qp_delta_depth = in->diff_cu_qp_delta_depth;
    pp.pps_cb_qp_offset = in->pps_cb_qp_offset;
    pp.pps_cr_qp_offset = in->pps_cr_qp_offset;
    pp.pps_beta_offset_div2 = in->pps_beta_offset_div2;
    pp.pps_tc_offset_div2 = in->pps_tc_offset_div2;
    pp.num_tile_columns_minus1 = in->num_tile_columns_minus1;
    pp.num_tile_rows_minus1 = in->num_tile_rows_minus1;
    memcpy(pp.column_width_minus1, in->column_width_minus1, sizeof(pp.column_width_minus1));
    memcpy(pp.row_height_minus1, in->row_height_minus1, sizeof(pp.row_height_minus1));

    VABufferID bufs[1 + 2 * RWP_MAX_SLICES];
    const int max_bufs = 1 + 2 * (int)RWP_MAX_SLICES;
    for (int i = 0; i < max_bufs; i++) bufs[i] = VA_INVALID_ID;

    int nb = 0;
    VAStatus st = p_vaCreateBuffer(va->dpy, va->ctx, VAPictureParameterBufferType, sizeof(pp), 1, &pp, &bufs[nb]);
    if (st == VA_STATUS_SUCCESS) nb++;
    for (uint32_t i = 0; st == VA_STATUS_SUCCESS && i < count; i++) {
        VASliceParameterBufferHEVC sp;
        memset(&sp, 0, sizeof(sp));
        sp.slice_data_size = slices[i].size;
        sp.slice_data_offset = 0;
        sp.slice_data_flag = VA_SLICE_DATA_FLAG_ALL;
        sp.slice_data_byte_offset = 2; /* 2-byte HEVC NAL header */
        st = p_vaCreateBuffer(va->dpy, va->ctx, VASliceParameterBufferType, sizeof(sp), 1, &sp, &bufs[nb]);
        if (st != VA_STATUS_SUCCESS) break;
        nb++;
        st = p_vaCreateBuffer(va->dpy, va->ctx, VASliceDataBufferType, slices[i].size, 1, (void *)slices[i].data, &bufs[nb]);
        if (st != VA_STATUS_SUCCESS) break;
        nb++;
    }

    int rc = 0;
    if (st != VA_STATUS_SUCCESS) {
        rc = -2;
    } else {
        VAStatus st_begin = p_vaBeginPicture(va->dpy, va->ctx, va->surfaces[in->curr_surface]);
        VAStatus st_render = VA_STATUS_SUCCESS;
        if (st_begin == VA_STATUS_SUCCESS) {
            st_render = p_vaRenderPicture(va->dpy, va->ctx, bufs, nb);
        }
        VAStatus st_end = p_vaEndPicture(va->dpy, va->ctx);
        rc = (st_begin == VA_STATUS_SUCCESS && st_render == VA_STATUS_SUCCESS && st_end == VA_STATUS_SUCCESS) ? 0 : -3;
    }
    for (int i = 0; i < nb; i++) {
        if (bufs[i] != VA_INVALID_ID) p_vaDestroyBuffer(va->dpy, bufs[i]);
    }
    return rc;
}

int rwp_va_export_dmabuf(RwpVa *va, uint8_t surface, RwpDmaBuf *out) {
    if (!va || !out || surface >= va->num_surfaces) {
        return -1;
    }
    memset(out, 0, sizeof(*out));
    for (int i = 0; i < 4; i++) out->fds[i] = -1;

    if (p_vaSyncSurface(va->dpy, va->surfaces[surface]) != VA_STATUS_SUCCESS) {
        return -2;
    }
    if (!p_vaExportSurfaceHandle) {
        set_va_error("vaExportSurfaceHandle missing (libva too old; need libva 2.x)");
        return -4;
    }
    VADRMPRIMESurfaceDescriptor desc;
    memset(&desc, 0, sizeof(desc));
    if (p_vaExportSurfaceHandle(
            va->dpy,
            va->surfaces[surface],
            VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
            VA_EXPORT_SURFACE_READ_ONLY | VA_EXPORT_SURFACE_SEPARATE_LAYERS,
            &desc) != VA_STATUS_SUCCESS) {
        set_va_error("vaExportSurfaceHandle failed");
        return -3;
    }
    out->fourcc = desc.fourcc;
    out->width = desc.width;
    out->height = desc.height;
    out->num_objects = desc.num_objects > 4 ? 4 : desc.num_objects;
    for (uint32_t i = 0; i < out->num_objects; i++) {
        out->fds[i] = desc.objects[i].fd;
        if (i == 0) out->modifier = desc.objects[i].drm_format_modifier;
    }
    out->num_layers = desc.num_layers > 4 ? 4 : desc.num_layers;
    for (uint32_t i = 0; i < out->num_layers; i++) {
        out->layer_object[i] = desc.layers[i].object_index[0];
        out->layer_offset[i] = desc.layers[i].offset[0];
        out->layer_pitch[i] = desc.layers[i].pitch[0];
    }
    return 0;
}
