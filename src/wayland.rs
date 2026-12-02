mod input;
mod scale;
mod session;

use std::{collections::HashMap, error::Error, time::Instant};

use crate::pairing::Candidate;
use crate::providers::{
    CLIPBOARD, Jobs, PreviewJob, PreviewResult, PreviewTarget, RECENT, SYNCED, Source,
};
use cairo::{Context, Format, ImageSurface};
use calloop::{EventLoop, LoopHandle, RegistrationToken, channel};
use calloop_wayland_source::WaylandSource;
use cue::{
    adapters::{Error as AdapterError, recent, richclip, synced},
    palette::{Effect, Icon, Palette, Ticket},
    render,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, SurfaceData},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::SeatState,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};

use input::SeatInput;
use scale::Scale;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const PANEL_WIDTH: u32 = 840;
const PANEL_HEIGHT: u32 = 464;

pub fn run() -> Result<(Effect, Option<Candidate>)> {
    let opened = Instant::now();
    let conn = Connection::connect_to_env().map_err(|e| format!("connect to Wayland: {e}"))?;
    let _claim = match session::claim(&conn).map_err(|e| format!("claim Wayland session: {e}"))? {
        session::Claim::AlreadyOpen => return Ok((Effect::Dismiss, None)),
        claim => claim,
    };
    let (globals, queue) = registry_queue_init(&conn)?;
    let qh = queue.handle();
    let mut events = EventLoop::try_new()?;
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = LayerShell::bind(&globals, &qh).map_err(|e| format!("bind layer shell: {e}"))?;
    let shm = Shm::bind(&globals, &qh)?;
    let pool = SlotPool::new(4096, &shm)?;
    let surface = compositor.create_surface(&qh);
    let scale = Scale::bind(&globals, &qh, &surface);

    let candidate = Candidate::observe();

    // Stile assigns an untargeted layer to the keyboard-focused output.
    let layer = shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("cue"), None);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.set_exclusive_zone(0);
    request_available_size(&layer);

    let mut queries = Jobs::default();
    let mut palette = Palette::empty();
    palette.add_on_demand_scope(
        Source::Recent.id(),
        recent::SCOPE,
        "",
        Icon::Tab,
        "No recently closed tabs or windows",
    );
    palette.add_on_demand_scope(
        SYNCED,
        synced::SCOPE,
        "Tabs on other devices",
        Icon::Tab,
        "No synced tabs available",
    );
    let mut overlay = Overlay {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        input: HashMap::new(),
        handle: events.handle(),
        shm,
        pool,
        layer,
        scale,
        opened,
        palette,
        size: None,
        preview: Preview::default(),
        dirty: true,
        awaiting_frame: false,
        exit: None,
        input_error: None,
        restore: None,
        removal: None,
        scope_job: None,
    };
    WaylandSource::new(conn.clone(), queue)
        .insert(events.handle())
        .map_err(|e| e.error)?;

    for source in Source::ALL {
        let ticket = overlay.palette.start_snapshot(source.id());
        overlay.watch_snapshot(source, ticket, &mut queries)?;
    }

    let terminal = loop {
        events.dispatch(None, &mut overlay)?;
        if let Some(error) = overlay.input_error.take() {
            return Err(error);
        }
        if let Some(effect) = overlay.exit.take() {
            break effect;
        }
        overlay.update_preview();
        if overlay.dirty
            && !overlay.awaiting_frame
            && let Some((width, height)) = overlay.size
        {
            overlay.draw(&qh, width, height)?;
        }
    };
    // Destroy the exclusive layer before a caller requests a new focus destination.
    drop(overlay);
    conn.roundtrip()?;
    drop(queries);
    Ok((terminal, candidate))
}

// Measure the usable area before attaching the first buffer, including on small outputs.
fn request_available_size(layer: &LayerSurface) {
    layer.set_anchor(Anchor::all());
    layer.set_size(0, 0);
    layer.commit();
}

#[derive(Default)]
struct Preview {
    selected: Option<PreviewTarget>,
    image: Option<ImageSurface>,
    text: Option<(String, String)>,
    scroll: usize,
    pending: bool,
    worker: Option<PreviewJob>,
}

struct Overlay {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    input: HashMap<WlSeat, SeatInput>,
    handle: LoopHandle<'static, Self>,
    shm: Shm,
    pool: SlotPool,
    scale: Scale,
    layer: LayerSurface,
    palette: Palette,
    preview: Preview,
    size: Option<(u32, u32)>,
    dirty: bool,
    awaiting_frame: bool,
    opened: Instant,
    exit: Option<Effect>,
    input_error: Option<Box<dyn Error>>,
    restore: Option<(RegistrationToken, Jobs)>,
    removal: Option<Jobs>,
    scope_job: Option<(RegistrationToken, Jobs)>,
}

impl Overlay {
    fn watch_snapshot(
        &self,
        source: Source,
        ticket: Ticket,
        jobs: &mut Jobs,
    ) -> Result<RegistrationToken> {
        Ok(self
            .handle
            .insert_source(jobs.snapshot(source), move |event, _, overlay| {
                let result = match event {
                    channel::Event::Msg(result) => result,
                    channel::Event::Closed => source.unavailable(),
                };
                overlay.dirty |=
                    overlay
                        .palette
                        .finish_snapshot_with_notice(ticket, result.rows, result.notice);
            })
            .map_err(|e| e.error)?)
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Stay => {}
            Effect::LoadScope(ticket) => {
                let mut job = Jobs::default();
                let source = match ticket.provider() {
                    RECENT => Source::Recent,
                    SYNCED => Source::Synced,
                    _ => {
                        self.palette
                            .finish_snapshot(ticket, Err(cue::palette::LoadError::Unavailable));
                        self.dirty = true;
                        return;
                    }
                };
                match self.watch_snapshot(source, ticket, &mut job) {
                    Ok(token) => self.scope_job = Some((token, job)),
                    Err(_) => {
                        let failure = source.unavailable();
                        self.palette.finish_snapshot_with_notice(
                            ticket,
                            failure.rows,
                            failure.notice,
                        );
                    }
                }
            }
            Effect::CloseScope => {
                if let Some((token, job)) = self.scope_job.take() {
                    self.handle.remove(token);
                    drop(job);
                }
            }
            Effect::Run {
                provider: CLIPBOARD,
                id,
                action,
            } if action == "restore" => {
                self.restore_clipboard(id);
            }
            Effect::Run {
                provider: CLIPBOARD,
                id,
                action,
            } if action == "delete" => {
                self.remove_clipboard_item(id);
            }
            terminal => {
                self.cancel_restore();
                self.exit.get_or_insert(terminal);
            }
        }
        self.dirty = true;
    }

    fn cancel_restore(&mut self) {
        if let Some((source, job)) = self.restore.take() {
            // Remove its completion first. A late reply cannot act on the next selection.
            self.handle.remove(source);
            drop(job);
        }
    }

    fn restore_clipboard(&mut self, id: String) {
        if self.restore.is_some() || self.removal.is_some() || self.exit.is_some() {
            return;
        }
        let mut job = Jobs::default();
        let mut outcome = Err(AdapterError::Unavailable);
        match self
            .handle
            .insert_source(job.restore(id), move |event, _, overlay| {
                match event {
                    channel::Event::Msg(result) => outcome = result,
                    // Each restore owns one sender, writes one result, and closes it.
                    channel::Event::Closed => {
                        overlay.restore.take();
                        match outcome {
                            Ok(()) => overlay.apply(Effect::Dismiss),
                            Err(error) => {
                                overlay
                                    .palette
                                    .report_action_error(richclip::restore_error(error));
                                overlay.dirty = true;
                            }
                        }
                    }
                }
            }) {
            Ok(source) => self.restore = Some((source, job)),
            Err(_) => self
                .palette
                .report_action_error("Could not confirm the clipboard restore."),
        }
    }

    fn remove_clipboard_item(&mut self, id: String) {
        if self.removal.is_some() || self.restore.is_some() || self.exit.is_some() {
            return;
        }
        let mut job = Jobs::default();
        let mut outcome = Err(AdapterError::Unavailable);
        match self.handle.insert_source(
            job.delete(id.clone()),
            move |event, _, overlay| match event {
                channel::Event::Msg(result) => outcome = result,
                channel::Event::Closed => {
                    overlay.removal.take();
                    match outcome {
                        Ok(()) => overlay.palette.finish_removal(CLIPBOARD, &id),
                        Err(error) => overlay
                            .palette
                            .report_action_error(richclip::delete_error(error)),
                    }
                    overlay.dirty = true;
                }
            },
        ) {
            Ok(_) => {
                self.removal = Some(job);
                self.palette.report_action_error("Removing clipboard item…");
            }
            Err(_) => self
                .palette
                .report_action_error(richclip::delete_error(AdapterError::Unavailable)),
        }
    }

    fn scroll_details(&mut self, lines: isize) {
        if self.preview.text.is_some() {
            self.preview.scroll = self.preview.scroll.saturating_add_signed(lines);
        }
    }

    fn update_preview(&mut self) {
        let target = self
            .size
            .filter(|&(w, h)| render::has_thumbnail_space(w, h))
            .and_then(|_| self.palette.selected_result())
            .filter(|(source, _)| *source == CLIPBOARD)
            .and_then(|(_, item)| {
                richclip::thumbnail::target(item)
                    .map(|id| PreviewTarget::Image(id.into()))
                    .or_else(|| {
                        richclip::text_target(item).map(|(id, mime)| PreviewTarget::Text {
                            id: id.into(),
                            mime: mime.into(),
                        })
                    })
            });
        if self.preview.selected != target {
            self.preview.pending = target.is_some();
            self.preview.selected = target;
            self.preview.image = None;
            self.preview.text = None;
            self.preview.scroll = 0;
            self.dirty = true;
            if let Some(job) = &self.preview.worker {
                // Reap off the input path. The latest selection starts after this worker closes.
                job.cancel();
            }
        }
        if !self.preview.pending || self.preview.worker.is_some() {
            return;
        }
        self.preview.pending = false;
        let Some(id) = self.preview.selected.clone() else {
            return;
        };
        let (job, reply) = PreviewJob::start(id.clone());
        if self
            .handle
            .insert_source(reply, move |event, _, overlay| match event {
                channel::Event::Msg(result) => {
                    if !overlay.preview.pending && overlay.preview.selected.as_ref() == Some(&id) {
                        match result {
                            Some(PreviewResult::Image(image)) => {
                                overlay.preview.image = Some(image.into_inner())
                            }
                            Some(PreviewResult::Text { mime, body }) => {
                                overlay.preview.text = Some((mime, body))
                            }
                            None => {}
                        }
                        overlay.dirty = true;
                    }
                }
                channel::Event::Closed => {
                    overlay.preview.worker.take();
                }
            })
            .is_ok()
        {
            self.preview.worker = Some(job);
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, width: u32, height: u32) -> Result<()> {
        let surface = self.layer.wl_surface();
        let (px_width, px_height) = self.scale.configure(surface, width, height)?;
        let mut image = ImageSurface::create(Format::ARgb32, px_width, px_height)?;
        let context = Context::new(&image)?;
        context.scale(
            f64::from(px_width) / f64::from(width),
            f64::from(px_height) / f64::from(height),
        );
        self.preview.scroll = render::draw_with_preview(
            &context,
            &self.palette,
            width,
            height,
            self.opened.elapsed(),
            render::DetailsPreview {
                thumbnail: self.preview.image.as_ref(),
                text: self
                    .preview
                    .text
                    .as_ref()
                    .map(|(mime, body)| (mime.as_str(), body.as_str())),
                scroll: self.preview.scroll,
            },
        )?;
        drop(context);
        let (buffer, canvas) = self.pool.create_buffer(
            px_width,
            px_height,
            image.stride(),
            wl_shm::Format::Argb8888,
        )?;
        let pixels = image.data()?;
        canvas[..pixels.len()].copy_from_slice(&pixels);
        buffer.attach_to(surface)?;
        surface.damage(0, 0, width as i32, height as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        self.layer.commit();
        self.dirty = false;
        self.awaiting_frame = true;
        Ok(())
    }
}

impl LayerShellHandler for Overlay {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let fit = |available: u32, preferred| {
            if available == 0 {
                preferred
            } else {
                available.min(preferred)
            }
        };
        let width = fit(configure.new_size.0, PANEL_WIDTH);
        let height = fit(configure.new_size.1, PANEL_HEIGHT);
        // River positions a layer from its requested geometry, independently of the buffer.
        self.layer.set_anchor(Anchor::empty());
        self.layer.set_size(width, height);
        self.size = Some((width, height));
        self.palette.set_capacity(render::visible_capacity(height));
        self.dirty = true;
    }
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.apply(Effect::Dismiss);
    }
}

impl CompositorHandler for Overlay {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        factor: i32,
    ) {
        self.scale.integer = factor.max(1);
        self.dirty = true;
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.awaiting_frame = false;
        self.dirty |= self.palette.loading();
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Overlay {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let surface = self.layer.wl_surface();
        if surface
            .data::<SurfaceData<()>>()
            .is_some_and(|data| data.outputs().any(|o| o == output))
        {
            request_available_size(&self.layer);
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}
impl ShmHandler for Overlay {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for Overlay {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_registry!(Overlay);
delegate_dispatch2!(Overlay);
