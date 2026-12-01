//! Real session backend: DRM/KMS on the primary GPU, libinput, libseat.
//!
//! Adapted from Smithay's `anvil` example (MIT), reduced to one GPU (Intel
//! first). Each connected monitor gets a `DrmOutput`; frames are paced by the
//! monitor's VBlank, and when nothing changed we poll again one frame later.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use anyhow::Context;
use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmEvent, DrmNode, NodeType,
            compositor::FrameFlags,
            exporter::gbm::{GbmFramebufferExporter, NodeFilter},
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            ImportDma, ImportMemWl,
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::render_elements_from_surface_tree,
            },
            gles::GlesRenderer,
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        drm::control::{ModeTypeFlags, connector, crtc},
        input::Libinput,
        rustix::fs::OFlags,
        wayland_server::Resource,
    },
    utils::{DeviceFd, Transform},
    wayland::compositor::with_states,
};
use smithay_drm_extras::{
    display_info,
    drm_scanner::{DrmScanEvent, DrmScanner},
};

use super::{
    Backend,
    cursor::{CursorChoice, CursorImage, CursorKind, cursor_choice},
    modes::{ModeInfo, choose_mode_with},
};
use crate::{
    render::{self, DecorCache, QuiltiElement},
    state::Quilti,
};

const SUPPORTED_FORMATS: &[Fourcc] = &[Fourcc::Abgr8888, Fourcc::Argb8888];

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type OutputManager = DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>;
type Drm = DrmOutput<Allocator, Exporter, (), DrmDeviceFd>;

struct Surface {
    output: Output,
    drm: Drm,
    /// A frame is queued and its VBlank hasn't arrived yet.
    pending: bool,
    /// The redraw generation this monitor last showed.
    rendered_gen: u64,
    /// A render is already queued as an idle callback.
    scheduled: bool,
}

pub struct Udev {
    pub session: LibSeatSession,
    node: DrmNode,
    pub renderer: GlesRenderer,
    manager: OutputManager,
    scanner: DrmScanner,
    surfaces: HashMap<crtc::Handle, Surface>,
    decor: DecorCache,
    cursor: CursorImage,
    cursor_buffer: MemoryRenderBuffer,
    libinput: Libinput,
}

/// The DRM device to use: `QUILTI_DRM_DEVICE`, the seat's primary GPU, or the first GPU.
fn gpu_path(seat: &str) -> anyhow::Result<PathBuf> {
    if let Some(p) = std::env::var_os("QUILTI_DRM_DEVICE") {
        return Ok(PathBuf::from(p));
    }
    if let Ok(Some(p)) = primary_gpu(seat) {
        return Ok(p);
    }
    all_gpus(seat)
        .ok()
        .and_then(|g| g.into_iter().next())
        .context("no GPU found")
}

pub fn init(state: &mut Quilti) -> anyhow::Result<()> {
    let (mut session, notifier) =
        LibSeatSession::new().context("taking the seat (is another compositor running on it?)")?;
    let seat = session.seat();
    let path = gpu_path(&seat)?;
    tracing::info!(gpu = %path.display(), %seat, "starting DRM session");

    let fd = session
        .open(
            &path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
        )
        .with_context(|| format!("opening {}", path.display()))?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let node = DrmNode::from_file(fd.clone()).context("DRM node")?;
    let (drm, drm_events) = DrmDevice::new(fd.clone(), true).context("DRM device")?;
    let gbm = GbmDevice::new(fd.clone()).context("GBM device")?;

    // SAFETY: the GBM device outlives the display (both live in `Udev`).
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.context("EGL display")?;
    let context = EGLContext::new(&display).context("EGL context")?;
    // SAFETY: the context is current-able on this thread only; we never share it.
    let renderer = unsafe { GlesRenderer::new(context) }.context("GLES renderer")?;

    state.shm_state.update_formats(renderer.shm_formats());
    let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
    let render_node = node
        .node_with_type(NodeType::Render)
        .and_then(Result::ok)
        .unwrap_or(node);
    state.enable_dmabuf(renderer.dmabuf_formats(), Some(render_node.dev_id()));
    let manager = DrmOutputManager::new(
        drm,
        GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT),
        GbmFramebufferExporter::new(gbm.clone(), NodeFilter::Node(render_node)),
        Some(gbm),
        SUPPORTED_FORMATS.iter().copied(),
        render_formats,
    );

    let theme = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
    let size = std::env::var("XCURSOR_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(24);
    let cursor = CursorImage::load(&theme, size);
    let cursor_buffer = MemoryRenderBuffer::from_slice(
        &cursor.pixels,
        Fourcc::Abgr8888,
        (cursor.width, cursor.height),
        1,
        Transform::Normal,
        None,
    );

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat)
        .map_err(|()| anyhow::anyhow!("libinput: assigning seat {seat}"))?;

    state.backend = Some(Backend::Udev(Box::new(Udev {
        session,
        node,
        renderer,
        manager,
        scanner: DrmScanner::new(),
        surfaces: HashMap::new(),
        decor: DecorCache::new(),
        cursor,
        cursor_buffer,
        libinput: libinput.clone(),
    })));

    let handle = state.loop_handle.clone();
    handle
        .insert_source(drm_events, |event, _, state| match event {
            DrmEvent::VBlank(crtc) => state.udev_vblank(crtc),
            DrmEvent::Error(err) => tracing::error!(?err, "DRM error"),
        })
        .map_err(|e| anyhow::anyhow!("drm source: {e}"))?;
    handle
        .insert_source(LibinputInputBackend::new(libinput), |event, _, state| {
            state.process_input_event(event)
        })
        .map_err(|e| anyhow::anyhow!("libinput source: {e}"))?;
    handle
        .insert_source(notifier, |event, _, state| state.udev_session_event(event))
        .map_err(|e| anyhow::anyhow!("session source: {e}"))?;
    let udev = UdevBackend::new(&seat).context("udev")?;
    handle
        .insert_source(udev, move |event, _, state| {
            if let UdevEvent::Changed { device_id } = event {
                state.udev_device_changed(device_id);
            }
        })
        .map_err(|e| anyhow::anyhow!("udev source: {e}"))?;

    state.udev_scan_connectors();
    Ok(())
}

impl Quilti {
    fn udev(&mut self) -> Option<&mut Udev> {
        match self.backend.as_mut()? {
            Backend::Udev(u) => Some(u),
            _ => None,
        }
    }

    fn udev_device_changed(&mut self, device_id: u64) {
        if self.udev().is_some_and(|u| u.node.dev_id() == device_id) {
            self.udev_scan_connectors();
        }
    }

    /// Picks up connected and disconnected monitors.
    fn udev_scan_connectors(&mut self) {
        let Some(u) = self.udev() else { return };
        let events = match u.scanner.scan_connectors(u.manager.device()) {
            Ok(r) => r.into_iter().collect::<Vec<_>>(),
            Err(err) => {
                tracing::warn!(?err, "scanning connectors failed");
                return;
            }
        };
        for event in events {
            match event {
                DrmScanEvent::Connected {
                    connector,
                    crtc: Some(crtc),
                } => self.connector_connected(connector, crtc),
                DrmScanEvent::Disconnected { crtc: Some(crtc), .. } => self.connector_disconnected(crtc),
                _ => {}
            }
        }
        self.output_changed();
    }

    fn connector_connected(&mut self, connector: connector::Info, crtc: crtc::Handle) {
        let name = format!("{}-{}", connector.interface().as_str(), connector.interface_id());
        let modes = connector.modes();
        let infos: Vec<ModeInfo> = modes
            .iter()
            .map(|m| ModeInfo {
                w: m.size().0,
                h: m.size().1,
                refresh_hz: m.vrefresh(),
                preferred: m.mode_type().contains(ModeTypeFlags::PREFERRED),
            })
            .collect();
        let cfg = self.output_configs.iter().find(|c| c.name == name).cloned();
        if cfg.as_ref().is_some_and(|c| !c.enabled) {
            tracing::info!(%name, "monitor disabled in config");
            return;
        }
        let wanted = cfg
            .and_then(|c| c.mode)
            .and_then(|m| crate::config::parse_mode(&m));
        let Some(index) = choose_mode_with(&infos, wanted) else {
            tracing::warn!(%name, "connector has no usable mode; skipping");
            return;
        };
        let drm_mode = modes[index];
        let Some(u) = self.udev() else { return };
        let device = u.manager.device();
        let info = display_info::for_connector(device, connector.handle());
        let text = |v: Option<String>| v.unwrap_or_else(|| "Unknown".into());
        let (w_mm, h_mm) = connector.size().unwrap_or((0, 0));
        let output = Output::new(
            name.clone(),
            PhysicalProperties {
                size: (w_mm as i32, h_mm as i32).into(),
                subpixel: connector.subpixel().into(),
                make: text(info.as_ref().and_then(|i| i.make())),
                model: text(info.as_ref().and_then(|i| i.model())),
                serial_number: text(info.as_ref().and_then(|i| i.serial())),
            },
        );
        let wl_mode = WlMode::from(drm_mode);
        output.set_preferred(wl_mode);
        output.change_current_state(Some(wl_mode), Some(Transform::Normal), None, None);
        let planes = device.planes(&crtc).ok();
        let drm = u
            .manager
            .lock()
            .initialize_output::<_, QuiltiElement<GlesRenderer>>(
                crtc,
                drm_mode,
                &[connector.handle()],
                &output,
                planes,
                &mut u.renderer,
                &DrmOutputRenderElements::default(),
            );
        let drm = match drm {
            Ok(d) => d,
            Err(err) => {
                tracing::warn!(%name, ?err, "can't drive this monitor");
                return;
            }
        };
        tracing::info!(%name, w = wl_mode.size.w, h = wl_mode.size.h, refresh = wl_mode.refresh, "monitor on");
        u.surfaces.insert(
            crtc,
            Surface {
                output: output.clone(),
                drm,
                pending: false,
                rendered_gen: 0,
                scheduled: false,
            },
        );
        // Global, configured scale/position (or right of the others), workspaces.
        self.add_output(&output);
        self.loop_handle.insert_idle(move |state| state.udev_render(crtc));
    }

    fn connector_disconnected(&mut self, crtc: crtc::Handle) {
        let Some(u) = self.udev() else { return };
        if let Some(surface) = u.surfaces.remove(&crtc) {
            tracing::info!(name = surface.output.name(), "monitor off");
            self.remove_output(&surface.output);
        }
    }

    fn udev_vblank(&mut self, crtc: crtc::Handle) {
        let Some(u) = self.udev() else { return };
        if let Some(s) = u.surfaces.get_mut(&crtc) {
            if let Err(err) = s.drm.frame_submitted() {
                tracing::warn!(?err, "frame submit failed");
            }
            s.pending = false;
        }
        self.udev_render(crtc);
    }

    /// Renders one monitor if something changed since it last rendered and it
    /// has no frame in flight (then its VBlank renders it).
    fn udev_render(&mut self, crtc: crtc::Handle) {
        let Some(Backend::Udev(mut u)) = self.backend.take() else {
            return;
        };
        let mut retry = None;
        let mut empty = false;
        let generation = self.redraw_gen;
        if let Some(s) = u.surfaces.get_mut(&crtc) {
            s.scheduled = false;
        }
        if let Some(surface) = u.surfaces.get_mut(&crtc)
            && !surface.pending
            && surface.rendered_gen != generation
            && u.session.is_active()
        {
            let output = surface.output.clone();
            let mut elements: Vec<QuiltiElement<GlesRenderer>> = Vec::new();
            cursor_elements(
                self,
                &output,
                &mut u.renderer,
                &u.cursor,
                &u.cursor_buffer,
                &mut elements,
            );
            elements.extend(render::build_elements(
                self,
                &mut u.decor,
                &output,
                &mut u.renderer,
            ));
            match surface.drm.render_frame(
                &mut u.renderer,
                &elements,
                render::CLEAR_COLOR,
                FrameFlags::DEFAULT,
            ) {
                Ok(result) if !result.is_empty => match surface.drm.queue_frame(()) {
                    Ok(()) => {
                        surface.pending = true;
                        surface.rendered_gen = generation;
                        retry = retry_delay(FrameOutcome::Queued);
                    }
                    Err(err) => {
                        tracing::warn!(?err, "queue frame failed");
                        retry = retry_delay(FrameOutcome::QueueFailed);
                    }
                },
                Ok(_) => {
                    surface.rendered_gen = generation;
                    retry = retry_delay(FrameOutcome::Empty);
                    empty = true;
                }
                Err(err) => {
                    tracing::warn!(?err, "render failed");
                    retry = retry_delay(FrameOutcome::RenderFailed);
                }
            }
            self.frames += 1;
            if empty {
                // Nothing reached the screen, so no VBlank paces the clients:
                // answer their frame callbacks one refresh later, not at once,
                // or a client drawing invisibly (behind the lock, under a
                // fullscreen window) would spin.
                let refresh_mhz = output
                    .current_mode()
                    .map(|m| m.refresh)
                    .unwrap_or(60_000)
                    .max(1000);
                let delay = Duration::from_micros(1_000_000_000 / refresh_mhz as u64);
                let later = output.clone();
                let _ = self
                    .loop_handle
                    .insert_source(Timer::from_duration(delay), move |_, _, state| {
                        render::send_frames(state, &later);
                        state.flush();
                        TimeoutAction::Drop
                    });
            } else {
                self.capture_rendered(&output);
                render::send_frames(self, &output);
            }
        }
        self.backend = Some(Backend::Udev(u));
        if let Some(delay) = retry {
            let _ = self
                .loop_handle
                .insert_source(Timer::from_duration(delay), move |_, _, state| {
                    state.udev_render(crtc);
                    TimeoutAction::Drop
                });
        }
        self.flush();
    }

    fn udev_render_all(&mut self) {
        let crtcs: Vec<crtc::Handle> = self
            .udev()
            .map(|u| u.surfaces.keys().copied().collect())
            .unwrap_or_default();
        for crtc in crtcs {
            self.udev_render(crtc);
        }
    }

    /// VT switches pause the session (another VT owns the screen) and resume it.
    fn udev_session_event(&mut self, event: SessionEvent) {
        let Some(u) = self.udev() else { return };
        match event {
            SessionEvent::PauseSession => {
                tracing::info!("session paused");
                u.libinput.suspend();
                u.manager.pause();
            }
            SessionEvent::ActivateSession => {
                tracing::info!("session resumed");
                if u.libinput.resume().is_err() {
                    tracing::error!("libinput resume failed");
                }
                if let Err(err) = u.manager.lock().activate(false) {
                    tracing::error!(?err, "re-activating DRM failed");
                }
                for s in u.surfaces.values_mut() {
                    s.pending = false;
                    // The screen content is gone: draw everything again.
                    s.rendered_gen = 0;
                }
                self.loop_handle.insert_idle(|state| state.udev_render_all());
            }
        }
    }

    /// Something changed: render each idle monitor once, soon. Monitors with
    /// a flip in flight render on their VBlank instead.
    pub fn udev_kick(&mut self) {
        let Some(Backend::Udev(u)) = self.backend.as_mut() else {
            return;
        };
        if !u.session.is_active() {
            return;
        }
        let idle: Vec<crtc::Handle> = u
            .surfaces
            .iter_mut()
            .filter(|(_, s)| !s.pending && !s.scheduled)
            .map(|(crtc, s)| {
                s.scheduled = true;
                *crtc
            })
            .collect();
        for crtc in idle {
            self.loop_handle.insert_idle(move |state| state.udev_render(crtc));
        }
    }

    /// Ctrl+Alt+F1…F12.
    pub fn change_vt(&mut self, vt: i32) {
        if let Some(u) = self.udev()
            && let Err(err) = u.session.change_vt(vt)
        {
            tracing::warn!(?err, vt, "VT switch failed");
        }
    }

    pub fn import_dmabuf_udev(
        &mut self,
        dmabuf: &smithay::backend::allocator::dmabuf::Dmabuf,
    ) -> Option<bool> {
        let u = self.udev()?;
        Some(u.renderer.import_dmabuf(dmabuf, None).is_ok())
    }
}

/// The pointer, drawn on top of everything: the client's cursor surface, or
/// our theme cursor when the client asked for a named one.
/// How a render attempt for one output ended.
#[derive(Debug, Clone, Copy)]
enum FrameOutcome {
    /// A page flip is queued; its VBlank renders the next frame if needed.
    Queued,
    QueueFailed,
    /// Nothing visible changed; the next change schedules a render.
    Empty,
    RenderFailed,
}

/// When to try rendering again. Failures retry soon, or that output would
/// never update again; success waits for VBlank or the next change.
fn retry_delay(outcome: FrameOutcome) -> Option<Duration> {
    match outcome {
        FrameOutcome::Queued | FrameOutcome::Empty => None,
        FrameOutcome::QueueFailed | FrameOutcome::RenderFailed => Some(Duration::from_millis(16)),
    }
}

fn cursor_elements(
    state: &Quilti,
    output: &Output,
    renderer: &mut GlesRenderer,
    image: &CursorImage,
    buffer: &MemoryRenderBuffer,
    out: &mut Vec<QuiltiElement<GlesRenderer>>,
) {
    let Some(pointer) = state.seat.get_pointer() else {
        return;
    };
    let Some(geo) = state.space.output_geometry(output) else {
        return;
    };
    let pos = pointer.current_location() - geo.loc.to_f64();
    if pos.x < 0.0 || pos.y < 0.0 || pos.x >= geo.size.w as f64 || pos.y >= geo.size.h as f64 {
        return;
    }
    let scale = output.current_scale().fractional_scale();
    let kind = match &state.cursor_status {
        CursorImageStatus::Hidden => CursorKind::Hidden,
        CursorImageStatus::Named(_) => CursorKind::Named,
        CursorImageStatus::Surface(s) => CursorKind::Surface { alive: s.is_alive() },
    };
    match (cursor_choice(kind), &state.cursor_status) {
        (CursorChoice::Hidden, _) => {}
        (CursorChoice::Surface, CursorImageStatus::Surface(surface)) => {
            let hotspot = with_states(surface, |s| {
                s.data_map
                    .get::<CursorImageSurfaceData>()
                    .and_then(|d| d.lock().ok().map(|a| a.hotspot))
                    .unwrap_or_default()
            });
            let loc = (pos - hotspot.to_f64()).to_physical_precise_round(scale);
            out.extend(
                render_elements_from_surface_tree(renderer, surface, loc, scale, 1.0, Kind::Cursor)
                    .into_iter()
                    .map(QuiltiElement::Surface),
            );
        }
        _ => {
            // The theme image is in physical pixels; only the position scales.
            let loc = (
                pos.x * scale - image.hotspot.0 as f64,
                pos.y * scale - image.hotspot.1 as f64,
            );
            if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                loc,
                buffer,
                None,
                None,
                None,
                Kind::Cursor,
            ) {
                out.push(QuiltiElement::Text(e));
            }
        }
    }
}

impl Udev {
    /// Renders `output` into an offscreen texture and reads it back as RGBA8
    /// (screenshots and screen capture). Not verified on hardware yet.
    pub fn capture(&mut self, state: &Quilti, output: &Output) -> anyhow::Result<(u32, u32, Vec<u8>)> {
        use smithay::backend::renderer::{Bind, Offscreen, damage::OutputDamageTracker, gles::GlesTexture};
        let mode = output
            .current_mode()
            .ok_or_else(|| anyhow::anyhow!("output has no mode"))?;
        let size = mode.size;
        let mut texture: GlesTexture = self
            .renderer
            .create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())
            .map_err(|e| anyhow::anyhow!("offscreen buffer: {e:?}"))?;
        let mut tracker = OutputDamageTracker::from_output(output);
        let mut fb = self
            .renderer
            .bind(&mut texture)
            .map_err(|e| anyhow::anyhow!("bind: {e:?}"))?;
        render::render_output(
            state,
            &mut self.decor,
            output,
            &mut self.renderer,
            &mut fb,
            &mut tracker,
            0,
        )?;
        let rgba = render::read_rgba(
            &mut self.renderer,
            &fb,
            smithay::utils::Rectangle::from_size(size),
        )?;
        Ok((size.w as u32, size.h as u32, rgba))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_queue_frame_retries() {
        assert_eq!(
            retry_delay(FrameOutcome::QueueFailed),
            Some(Duration::from_millis(16))
        );
        assert_eq!(
            retry_delay(FrameOutcome::RenderFailed),
            Some(Duration::from_millis(16))
        );
        assert_eq!(retry_delay(FrameOutcome::Queued), None);
        // Nothing changed on screen: wait for the next change, don't poll.
        assert_eq!(retry_delay(FrameOutcome::Empty), None);
    }
}
