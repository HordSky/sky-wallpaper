//! Zero-copy Wayland `wlr-layer-shell` + `zwp_linux_dmabuf_v1` + `wp_viewporter` presenter.
//!
//! Creates a `Layer::Background` surface per output (when `sync_all_monitors` is enabled)
//! or on the primary output, anchored to all edges with an empty input region so desktop
//! icons remain clickable. Uses `wp_viewporter` for aspect-ratio-preserving cover-crop
//! scaling and attaches VA-API exported NV12 DMA-BUF surfaces directly as `wl_buffer`
//! objects (zero CPU frame copies, zero OpenGL/Vulkan runtime).

use std::os::fd::{AsRawFd, BorrowedFd};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

#[repr(C)]
pub struct DmaBufFrame {
    pub fds: [i32; 4],
    pub num_objects: u32,
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    pub num_layers: u32,
    pub layer_object: [u32; 4],
    pub layer_offset: [u32; 4],
    pub layer_pitch: [u32; 4],
    pub modifier: u64,
}

impl Drop for DmaBufFrame {
    fn drop(&mut self) {
        for fd in &mut self.fds {
            if *fd >= 0 {
                unsafe {
                    libc::close(*fd);
                }
                *fd = -1;
            }
        }
    }
}

struct MonitorConfig {
    width: u32,
    height: u32,
    configured: bool,
    closed: bool,
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    outputs: Vec<wl_output::WlOutput>,
    monitors: Vec<MonitorConfig>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor = Some(reg.bind(name, version.min(6), qh, ()));
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(reg.bind(name, version.min(4), qh, ()));
                }
                "zwp_linux_dmabuf_v1" if version >= 3 => {
                    state.dmabuf = Some(reg.bind(name, version.min(4), qh, ()));
                }
                "wp_viewporter" => {
                    state.viewporter = Some(reg.bind(name, 1, qh, ()));
                }
                "wl_output" => {
                    state.outputs.push(reg.bind(name, version.min(4), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for State {
    fn event(_: &mut Self, _: &wl_compositor::WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_region::WlRegion, ()> for State {
    fn event(_: &mut Self, _: &wl_region::WlRegion, _: wl_region::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(_: &mut Self, _: &wl_output::WlOutput, _: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for State {
    fn event(_: &mut Self, _: &zwlr_layer_shell_v1::ZwlrLayerShellV1, _: zwlr_layer_shell_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        ls: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(mon) = state.monitors.get_mut(*idx) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                ls.ack_configure(serial);
                mon.width = width;
                mon.height = height;
                mon.configured = true;
            }
            zwlr_layer_surface_v1::Event::Closed => {
                mon.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for State {
    fn event(_: &mut Self, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wp_viewport::WpViewport, ()> for State {
    fn event(_: &mut Self, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for State {
    fn event(_: &mut Self, _: &zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, _: zwp_linux_dmabuf_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, ()> for State {
    fn event(_: &mut Self, _: &zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, _: zwp_linux_buffer_params_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(_: &mut Self, buffer: &wl_buffer::WlBuffer, event: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if matches!(event, wl_buffer::Event::Release) {
            buffer.destroy();
        }
    }
}

struct MonitorSurface {
    surface: wl_surface::WlSurface,
    layer_surface: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
}

/// Compute aspect-ratio-preserving cover-crop rectangle in source video coordinates.
fn cover_crop(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (f64, f64, f64, f64) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return (0.0, 0.0, src_w.max(1) as f64, src_h.max(1) as f64);
    }
    let sw = src_w as f64;
    let sh = src_h as f64;
    let src_ar = sw / sh;
    let dst_ar = (dst_w as f64) / (dst_h as f64);
    if src_ar > dst_ar {
        let crop_w = (sh * dst_ar).min(sw).max(1.0);
        ((sw - crop_w) * 0.5, 0.0, crop_w, sh)
    } else {
        let crop_h = (sw / dst_ar).min(sh).max(1.0);
        (0.0, (sh - crop_h) * 0.5, sw, crop_h)
    }
}

pub struct WaylandPresenter {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    monitors: Vec<MonitorSurface>,
}

impl WaylandPresenter {
    pub fn open(sync_all_monitors: bool) -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("Wayland connect failed: {e}"))?;
        let display = conn.display();
        let mut queue = conn.new_event_queue::<State>();
        let qh = queue.handle();
        let _registry = display.get_registry(&qh, ());

        let mut state = State::default();
        queue.roundtrip(&mut state).map_err(|e| format!("Wayland roundtrip failed: {e}"))?;

        let compositor = state
            .compositor
            .clone()
            .ok_or("Wayland compositor missing wl_compositor")?;
        let layer_shell = state
            .layer_shell
            .clone()
            .ok_or("Wayland compositor missing zwlr_layer_shell_v1 (required for desktop background layer)")?;
        let _dmabuf = state
            .dmabuf
            .clone()
            .ok_or("Wayland compositor missing zwp_linux_dmabuf_v1 v3+")?;
        let viewporter = state.viewporter.clone();

        let target_outputs: Vec<Option<wl_output::WlOutput>> = if sync_all_monitors && !state.outputs.is_empty() {
            state.outputs.iter().cloned().map(Some).collect()
        } else {
            vec![state.outputs.first().cloned()]
        };

        let mut monitors = Vec::with_capacity(target_outputs.len());
        for (idx, out) in target_outputs.iter().enumerate() {
            state.monitors.push(MonitorConfig {
                width: 0,
                height: 0,
                configured: false,
                closed: false,
            });
            let surface = compositor.create_surface(&qh, ());
            // Empty input region so clicks pass straight through to desktop icons.
            let empty = compositor.create_region(&qh, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();

            let viewport = viewporter.as_ref().map(|vp| vp.get_viewport(&surface, &qh, ()));
            let layer_surface = layer_shell.get_layer_surface(
                &surface,
                out.as_ref(),
                zwlr_layer_shell_v1::Layer::Background,
                "sky-wallpaper".to_string(),
                &qh,
                idx,
            );
            layer_surface.set_anchor(
                zwlr_layer_surface_v1::Anchor::Top
                    | zwlr_layer_surface_v1::Anchor::Bottom
                    | zwlr_layer_surface_v1::Anchor::Left
                    | zwlr_layer_surface_v1::Anchor::Right,
            );
            layer_surface.set_exclusive_zone(-1);
            layer_surface.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
            surface.commit();

            monitors.push(MonitorSurface {
                surface,
                layer_surface,
                viewport,
            });
        }

        queue.roundtrip(&mut state).map_err(|e| format!("Wayland configure failed: {e}"))?;
        if !state.monitors.iter().any(|m| m.configured) {
            for m in monitors {
                if let Some(vp) = m.viewport {
                    vp.destroy();
                }
                m.layer_surface.destroy();
                m.surface.destroy();
            }
            return Err("Wayland layer surface was not configured".into());
        }

        Ok(WaylandPresenter { conn, queue, state, monitors })
    }

    pub fn monitor_count(&self) -> usize {
        self.state.monitors.iter().filter(|m| m.configured && !m.closed).count()
    }

    pub fn is_closed(&self) -> bool {
        self.state.monitors.iter().all(|m| m.closed)
    }

    fn create_dmabuf_buffer(&self, frame: &DmaBufFrame) -> Result<wl_buffer::WlBuffer, String> {
        let dmabuf = self
            .state
            .dmabuf
            .as_ref()
            .ok_or("zwp_linux_dmabuf_v1 unavailable")?;
        let qh = self.queue.handle();
        let params = dmabuf.create_params(&qh, ());

        let mod_hi = (frame.modifier >> 32) as u32;
        let mod_lo = (frame.modifier & 0xFFFF_FFFF) as u32;

        for plane in 0..frame.num_layers.min(4) as usize {
            let obj = frame.layer_object[plane] as usize;
            let raw_fd = *frame.fds.get(obj).ok_or("DMA-BUF plane object index out of range")?;
            if raw_fd < 0 {
                params.destroy();
                return Err("DMA-BUF file descriptor invalid".into());
            }
            let fd = unsafe { BorrowedFd::borrow_raw(raw_fd) };
            params.add(
                fd,
                plane as u32,
                frame.layer_offset[plane],
                frame.layer_pitch[plane],
                mod_hi,
                mod_lo,
            );
        }

        let buf = params.create_immed(
            frame.width as i32,
            frame.height as i32,
            frame.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &qh,
            (),
        );
        params.destroy();
        Ok(buf)
    }

    /// `src_w`/`src_h` are the visible video dimensions (after SPS cropping); the
    /// exported DMA-BUF is `frame.width` x `frame.height` (coded size), so the
    /// padding on the right/bottom must be cropped out by the viewport, exactly
    /// like Windows' `SetSourceRect`.
    pub fn present_dmabuf(&mut self, frame: &DmaBufFrame, src_w: u32, src_h: u32) -> Result<(), String> {
        let vis_w = src_w.min(frame.width);
        let vis_h = src_h.min(frame.height);
        for (idx, mon) in self.monitors.iter().enumerate() {
            let Some(cfg) = self.state.monitors.get(idx) else {
                continue;
            };
            if !cfg.configured || cfg.closed {
                continue;
            }
            let buf = self.create_dmabuf_buffer(frame)?;
            if let Some(vp) = &mon.viewport {
                if cfg.width > 0 && cfg.height > 0 {
                    let (sx, sy, sw, sh) = cover_crop(vis_w, vis_h, cfg.width, cfg.height);
                    vp.set_source(sx, sy, sw, sh);
                    vp.set_destination(cfg.width as i32, cfg.height as i32);
                }
            }
            mon.surface.attach(Some(&buf), 0, 0);
            mon.surface.damage_buffer(0, 0, frame.width as i32, frame.height as i32);
            mon.surface.commit();
        }

        self.conn.flush().map_err(|e| format!("Wayland flush failed: {e}"))?;
        self.pump();
        Ok(())
    }

    pub fn pump(&mut self) {
        let _ = self.conn.flush();
        let _ = self.queue.dispatch_pending(&mut self.state);
        if let Some(guard) = self.queue.prepare_read() {
            let mut pfd = libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
            if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
        let _ = self.queue.dispatch_pending(&mut self.state);
    }
}

impl Drop for WaylandPresenter {
    fn drop(&mut self) {
        for m in &self.monitors {
            if let Some(vp) = &m.viewport {
                vp.destroy();
            }
            m.layer_surface.destroy();
            m.surface.destroy();
        }
        let _ = self.conn.flush();
    }
}
