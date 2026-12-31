//! Surfaces, input and frame timing.
//!
//! Each monitor has a thin invisible strip at its top edge that notices the
//! pointer. The island itself is one surface that exists only while something
//! is shown, so a hidden island costs the compositor nothing.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use calloop::{EventLoop, LoopHandle, channel};
use calloop_wayland_source::WaylandSource;
use jiff::ZonedDateTime;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    globals::GlobalData,
    output::{OutputHandler, OutputState},
    reexports::protocols::wp::viewporter::client::{
        wp_viewport::{self, WpViewport},
        wp_viewporter::{self, WpViewporter},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
        },
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

use crate::{
    anim::Spring,
    config::{Config, history_path},
    ipc, keys,
    launch::{self, History, Launcher},
    render::{
        Canvas, Fonts, Frame, Rect, Scene,
        scene::{Hit, Paint},
        text::Cell,
    },
    sources::Controls,
    state::{Action, Command, Event, Flash, Model, PanelRow, Slide, Ui, View},
    views,
};

/// Layer namespace, for compositor rules.
const NAMESPACE: &str = "isle";
/// Assume a frame callback got lost after this long, as on a locked screen.
const LOST_FRAME: Duration = Duration::from_millis(100);
const BLINK: Duration = Duration::from_millis(530);
/// Stop blinking after a while, so an abandoned launcher does not keep waking.
const BLINKS_FOR: Duration = Duration::from_secs(10);
/// One step of the equaliser bars.
const BEAT: Duration = Duration::from_millis(125);
const LEFT_BUTTON: u32 = 0x110;
const RIGHT_BUTTON: u32 = 0x111;

/// Ignore the tail of a swipe for this long.
const SWIPE_REST: Duration = Duration::from_millis(280);

/// The small box the island grows out of and shrinks back into.
pub fn closed_frame(cell: Cell) -> Frame {
    Frame { w: cell.w * 16, h: cell.h + 8, inset: 4 }
}

/// How much text has been typed out some time after a view appeared.
pub fn reveal(since: Duration) -> f32 {
    ((since.as_secs_f32() - 0.03) / 0.2).clamp(0.0, 1.0)
}

/// The animated geometry of the box.
struct Motion {
    w: Spring,
    h: Spring,
    top: Spring,
    inset: Spring,
    /// From 0 to 255, in the same range as pixels so it settles alike.
    opacity: Spring,
    /// Sideways offset of the content.
    shift: Spring,
    stepped: Instant,
}

impl Motion {
    fn closed(cell: Cell, now: Instant) -> Self {
        let f = closed_frame(cell);
        Motion {
            w: Spring::at(f.w as f32),
            h: Spring::at(f.h as f32),
            top: Spring::at(-f.h as f32),
            inset: Spring::at(f.inset as f32),
            opacity: Spring::at(255.0),
            shift: Spring::at(0.0),
            stepped: now,
        }
    }

    /// Already in place but transparent, to fade in without moving.
    fn faded(frame: Frame, top: i32, now: Instant) -> Self {
        Motion {
            w: Spring::at(frame.w as f32),
            h: Spring::at(frame.h as f32),
            top: Spring::at(top as f32),
            inset: Spring::at(frame.inset as f32),
            opacity: Spring::at(0.0),
            shift: Spring::at(0.0),
            stepped: now,
        }
    }

    fn springs(&mut self) -> [&mut Spring; 6] {
        [
            &mut self.w,
            &mut self.h,
            &mut self.top,
            &mut self.inset,
            &mut self.opacity,
            &mut self.shift,
        ]
    }

    fn settled(&self) -> bool {
        [&self.w, &self.h, &self.top, &self.inset, &self.opacity, &self.shift]
            .iter()
            .all(|s| s.settled())
    }

    fn aim(&mut self, frame: Frame, top: i32, now: Instant) {
        if self.settled() {
            // Time spent at rest is not part of the animation.
            self.stepped = now;
        }
        self.w.aim(frame.w as f32);
        self.h.aim(frame.h as f32);
        self.top.aim(top as f32);
        self.inset.aim(frame.inset as f32);
        self.opacity.aim(255.0);
    }

    /// Let the content come in from the side.
    fn push(&mut self, from: f32, now: Instant) {
        if self.settled() {
            self.stepped = now;
        }
        self.shift = Spring::at(from);
        self.shift.aim(0.0);
    }

    fn fade_out(&mut self, now: Instant) {
        if self.settled() {
            self.stepped = now;
        }
        self.opacity.aim(0.0);
    }

    fn step(&mut self, now: Instant, animate: bool) {
        // The first frame already moves, instead of showing the start again.
        let dt = now.saturating_duration_since(self.stepped).as_secs_f32().max(0.004);
        self.stepped = now;
        for s in self.springs() {
            if animate { s.step(dt) } else { s.finish() }
        }
    }

    fn frame(&self) -> Frame {
        Frame { w: self.w.px(), h: self.h.px(), inset: self.inset.px() }
    }
}

struct Screen {
    output: wl_output::WlOutput,
    name: String,
    edge: Option<Strip>,
}

/// An invisible surface that only takes input.
struct Strip {
    layer: LayerSurface,
    viewport: WpViewport,
    mapped: bool,
    size: (i32, i32),
    /// Part that lets input through, in island coordinates.
    hole: Rect,
}

impl Drop for Strip {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

struct Island {
    layer: LayerSurface,
    monitor: String,
    configured: bool,
    /// When the frame callback we are waiting for was requested.
    waiting: Option<Instant>,
    keyboard: bool,
    input: Rect,
    painted: Rect,
}

struct App {
    registry: RegistryState,
    seats: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    viewporter: WpViewporter,
    qh: QueueHandle<App>,
    conn: Connection,
    handle: LoopHandle<'static, App>,

    config: Config,
    fonts: Fonts,
    controls: Controls,
    model: Model,
    ui: Ui,

    screens: Vec<Screen>,
    /// Catches clicks next to an open launcher or panel.
    scrim: Option<Strip>,
    island: Option<Island>,
    pool: SlotPool,
    clear: Buffer,

    scene: Scene,
    shown: View,
    slide: Slide,
    shown_at: Instant,
    motion: Motion,
    dirty: bool,
    typed_at: Instant,
    started: Instant,

    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    modifiers: Modifiers,
    /// The slider being dragged.
    drag: Option<Hit>,
    scrolled: f64,
    swiped: f64,
    swiped_at: Instant,
    exit: bool,
}

pub fn run(config: Config) -> Result<()> {
    let started = Instant::now();
    let conn = Connection::connect_to_env().context("cannot connect to Wayland")?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(handle.clone())
        .map_err(|e| anyhow::anyhow!("cannot watch Wayland: {e}"))?;

    let (tx, rx) = channel::channel();
    // Claim the socket first: a second island should fail before it shows up.
    let _server = ipc::listen(tx.clone())?;
    handle
        .insert_source(rx, |event, _, app: &mut App| {
            if let channel::Event::Msg(event) = event {
                app.event(event);
            }
        })
        .map_err(|e| anyhow::anyhow!("cannot watch events: {e}"))?;

    let shm = Shm::bind(&globals, &qh).context("no wl_shm")?;
    let mut pool = SlotPool::new(4 * 1024 * 1024, &shm)?;
    let (clear, data) = pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888)?;
    data.fill(0);
    let fonts = Fonts::new(&config.font, &config.icon_font, config.font_size);
    let now = ZonedDateTime::now();
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).context("no wl_compositor")?,
        layer_shell: LayerShell::bind(&globals, &qh).context("no layer shell support")?,
        viewporter: globals.bind(&qh, 1..=1, GlobalData).context("no wp_viewporter")?,
        shm,
        qh,
        conn,
        handle,
        motion: Motion::closed(fonts.cell(), started),
        fonts,
        controls: Controls::start(tx, &config)?,
        model: Model::new(now.datetime(), now.timestamp().as_second()),
        ui: Ui::new(Launcher::new(History::load(history_path()))),
        config,
        screens: Vec::new(),
        scrim: None,
        island: None,
        pool,
        clear,
        scene: Scene::default(),
        shown: View::Hidden,
        slide: Slide::Time,
        shown_at: started,
        dirty: false,
        typed_at: started,
        started,
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        drag: None,
        scrolled: 0.0,
        swiped: 0.0,
        swiped_at: Instant::now(),
        exit: false,
    };

    while !app.exit {
        let now = Instant::now();
        let wait = app.next_deadline(now).map(|at| at.saturating_duration_since(now));
        event_loop.dispatch(wait, &mut app)?;
        app.tick(Instant::now());
    }
    Ok(())
}

impl App {
    fn event(&mut self, event: Event) {
        let now = Instant::now();
        match event {
            Event::Command(Command::Quit) => self.exit = true,
            Event::Command(Command::Radius(px)) => {
                self.config.radius = px;
                self.dirty = true;
            }
            Event::Command(command) => {
                self.touch_clock(now);
                self.ui.launcher.set_now(self.model.unix);
                self.ui.command(command, &self.model, now);
                if let Command::Launch(mode) = command {
                    self.controls.scan(mode);
                }
                self.typed_at = now;
            }
            Event::Entries(mode, entries) => self.ui.launcher.set_entries(mode, entries),
            event => {
                let hypr = matches!(event, Event::Hypr(_));
                let active = |m: &Model| m.hypr.focused().map(|m| m.workspace);
                let before = active(&self.model);
                if let Some(flash) = self.model.apply(event) {
                    self.touch_clock(now);
                    self.ui.show_flash(flash, &self.model, now);
                }
                if hypr {
                    if active(&self.model) != before {
                        self.ui.workspace_changed(&self.model, now);
                    }
                    self.sync_edges();
                }
            }
        }
    }

    fn touch_clock(&mut self, now: Instant) {
        let zoned = ZonedDateTime::now();
        self.model.now = zoned.datetime();
        self.model.unix = zoned.timestamp().as_second();
        self.model.instant = now;
        self.model.beat = (now.duration_since(self.started).as_millis() / BEAT.as_millis()) as u32;
    }

    // ---- Timing ----

    /// Progress of the typing effect.
    fn typed_out(&self, now: Instant) -> f32 {
        match self.shown {
            // These should be readable at a glance.
            View::Hidden | View::Workspaces => 1.0,
            _ if !self.config.motion => 1.0,
            _ => reveal(now.saturating_duration_since(self.shown_at)),
        }
    }

    fn moving(&self, now: Instant) -> bool {
        self.typed_out(now) < 1.0 || !self.motion.settled()
    }

    fn cursor_on(&self, now: Instant) -> bool {
        let idle = now.saturating_duration_since(self.typed_at);
        idle > BLINKS_FOR || (idle.as_millis() / BLINK.as_millis()).is_multiple_of(2)
    }

    /// When to wake up if nothing happens until then.
    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let ui = self.ui.next_deadline();
        let Some(island) = self.island.as_ref().filter(|i| i.configured) else {
            return ui;
        };
        let frame = match island.waiting {
            // The frame callback wakes us before this.
            Some(since) if self.dirty || self.moving(now) => Some(since + LOST_FRAME),
            None if self.dirty || self.moving(now) => Some(now),
            _ => None,
        };
        let content = match self.shown {
            View::Hidden => None,
            _ if views::animates(&self.ui, &self.model) => Some(now + BEAT),
            View::Launcher => {
                let idle = now.saturating_duration_since(self.typed_at);
                (idle <= BLINKS_FOR).then(|| {
                    let flips = idle.as_millis() / BLINK.as_millis() + 1;
                    self.typed_at + BLINK * flips as u32
                })
            }
            _ => {
                // The clock, on the next whole second or minute.
                let t = &self.model.now;
                let into = Duration::from_nanos(t.subsec_nanosecond() as u64);
                let mut left = Duration::from_secs(1).saturating_sub(into);
                if self.model.timer.is_none() {
                    left += Duration::from_secs(59 - (t.second().min(59)) as u64);
                }
                Some(self.model.instant + left + Duration::from_millis(5))
            }
        };
        [ui, frame, content].into_iter().flatten().min()
    }

    fn tick(&mut self, now: Instant) {
        self.ui.tick(&self.model, now);
        let view = self.ui.view();
        if view == View::Hidden && self.island.is_none() {
            return;
        }
        if view != self.shown {
            self.change_view(view, now);
        }
        if view != View::Hidden {
            self.ensure_island(now);
            self.touch_clock(now);
            self.change_slide(now);
            let scene = views::scene(&self.ui, &self.model, &self.config.colors);
            if scene != self.scene {
                if view == View::Workspaces && self.scene.cols == 0 {
                    // Nothing was visible before, so appear in place.
                    let frame = scene.frame_target(self.fonts.cell());
                    self.motion = Motion::faded(frame, self.config.top, now);
                }
                self.scene = scene;
                self.motion.aim(self.scene.frame_target(self.fonts.cell()), self.config.top, now);
                self.dirty = true;
            }
            if view == View::Launcher {
                // Repaint when the cursor blinks.
                self.dirty |= self.cursor_on(now) != self.cursor_on(self.motion.stepped);
            }
        }
        self.sync_modal();

        let Some(island) = &self.island else { return };
        let free = island.waiting.is_none_or(|since| now >= since + LOST_FRAME);
        if island.configured && free && (self.dirty || self.moving(now)) {
            if let Err(e) = self.draw(now) {
                eprintln!("isle: cannot draw: {e:#}");
            }
            if self.shown == View::Hidden && self.motion.settled() {
                self.island = None;
                self.scene = Scene::default();
            }
        }
        if let Err(e) = self.cut_scrim() {
            eprintln!("isle: cannot set the input area: {e:#}");
        }
    }

    fn change_slide(&mut self, now: Instant) {
        let slide = self.ui.slide(&self.model);
        if slide == self.slide {
            return;
        }
        if self.shown == View::Panel && self.scene.dots.is_some() {
            let forward = slide as u8 > self.slide as u8;
            let distance = 5.0 * self.fonts.cell().w as f32;
            self.motion.push(if forward { distance } else { -distance }, now);
            self.shown_at = now;
            self.drag = None;
        }
        self.slide = slide;
    }

    fn change_view(&mut self, view: View, now: Instant) {
        if view == View::Hidden && self.shown == View::Workspaces {
            self.motion.fade_out(now);
        } else if view == View::Hidden {
            // Keep the last scene, it slides out with the box.
            let f = closed_frame(self.fonts.cell());
            let narrow = Frame { w: f.w.min(self.motion.w.px()), ..f };
            self.motion.aim(narrow, -f.h - self.config.top, now);
        } else {
            self.shown_at = now;
        }
        if view == View::Bar || view == View::Panel {
            self.controls.refresh_network();
        }
        self.shown = view;
        self.drag = None;
        self.dirty = true;
    }

    // ---- Surfaces ----

    fn strip(
        &self,
        output: &wl_output::WlOutput,
        size: (u32, u32),
        anchor: Anchor,
        name: &str,
    ) -> Strip {
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self.viewporter.get_viewport(&surface, &self.qh, GlobalData);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(name),
            Some(output),
        );
        layer.set_anchor(anchor);
        layer.set_size(size.0, size.1);
        // Ignore space reserved by bars, and reserve none.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        Strip { layer, viewport, mapped: false, size: (0, 0), hole: Rect::default() }
    }

    /// Watch the top edge of every monitor, except below fullscreen windows.
    fn sync_edges(&mut self) {
        for i in 0..self.screens.len() {
            let screen = &self.screens[i];
            let wanted = !self.model.hypr.fullscreen_on(&screen.name);
            if wanted == screen.edge.is_some() {
                continue;
            }
            let edge = wanted.then(|| {
                let size = (self.config.edge_width, 2);
                self.strip(&screen.output, size, Anchor::TOP, "isle-edge")
            });
            self.screens[i].edge = edge;
            if !wanted {
                self.ui.edge_leave();
            }
        }
    }

    fn ensure_island(&mut self, now: Instant) {
        if self.island.as_ref().is_some_and(|i| i.monitor == self.ui.monitor) {
            return;
        }
        self.island = None;
        self.scrim = None;
        let screen = self.screens.iter().find(|s| s.name == self.ui.monitor);
        let Some(output) = screen.or(self.screens.first()).map(|s| s.output.clone()) else {
            self.ui.close();
            return;
        };
        let (w, h) = self.size();
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(NAMESPACE),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP);
        layer.set_size(w as u32, h as u32);
        layer.set_exclusive_zone(-1);
        let keyboard = self.ui.is_modal();
        layer.set_keyboard_interactivity(interactivity(keyboard));
        layer.commit();
        self.island = Some(Island {
            layer,
            monitor: self.ui.monitor.clone(),
            configured: false,
            waiting: None,
            keyboard,
            input: Rect::default(),
            painted: Rect::default(),
        });
        self.scene = Scene::default();
        self.motion = Motion::closed(self.fonts.cell(), now);
        self.shown_at = now;
        self.dirty = true;
    }

    /// Room for the largest view.
    fn size(&self) -> (i32, i32) {
        let cell = self.fonts.cell();
        (cell.w * 96 + 60, cell.h * 13 + 80)
    }

    /// Keyboard focus and the scrim follow the launcher and the panel.
    fn sync_modal(&mut self) {
        let modal = self.ui.is_modal();
        if modal && self.scrim.is_none() {
            let screen = self.screens.iter().find(|s| s.name == self.ui.monitor);
            if let Some(output) = screen.map(|s| s.output.clone()) {
                let all = Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
                self.scrim = Some(self.strip(&output, (0, 0), all, "isle-scrim"));
            }
        } else if !modal {
            self.scrim = None;
        }
        if let Some(island) = self.island.as_mut().filter(|i| i.keyboard != modal) {
            island.keyboard = modal;
            island.layer.set_keyboard_interactivity(interactivity(modal));
            island.layer.commit();
        }
    }

    /// The scrim may be above the island, so it must not take input there.
    fn cut_scrim(&mut self) -> Result<()> {
        let (w, _) = self.size();
        let (Some(island), Some(scrim)) = (&self.island, &mut self.scrim) else {
            return Ok(());
        };
        if !scrim.mapped || scrim.hole == island.input {
            return Ok(());
        }
        let hole = island.input;
        let region = Region::new(&self.compositor)?;
        region.add(0, 0, scrim.size.0, scrim.size.1);
        region.subtract((scrim.size.0 - w) / 2 + hole.x, hole.y, hole.w, hole.h);
        scrim.layer.wl_surface().set_input_region(Some(region.wl_region()));
        scrim.layer.commit();
        scrim.hole = hole;
        Ok(())
    }

    fn draw(&mut self, now: Instant) -> Result<()> {
        let (w, h) = self.size();
        let animate = self.config.motion;
        self.motion.step(now, animate);
        let hiding = self.shown == View::Hidden;
        let paint = Paint {
            scene: &self.scene,
            theme: &self.config.colors,
            frame: self.motion.frame(),
            centre: w / 2,
            top: self.motion.top.px(),
            shift: self.motion.shift.px(),
            reveal: self.typed_out(now),
            cursor_on: self.cursor_on(now),
            radius: self.config.radius,
            opacity: self.motion.opacity.pos / 255.0,
        };
        let Some(island) = &mut self.island else {
            return Ok(());
        };

        let (buffer, data) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        let mut canvas = Canvas::new(data, w, h);
        canvas.clear();
        paint.draw(&mut canvas, &mut self.fonts);

        let surface = island.layer.wl_surface();
        // Take input where the box will be, up to the screen edge, so that
        // moving down from the edge never leaves the island.
        let input = if hiding {
            Rect::default()
        } else {
            let f = self.scene.frame_target(self.fonts.cell());
            Rect::new(w / 2 - f.w / 2 - 6, 0, f.w + 12, self.config.top + f.h + 6)
        };
        if input != island.input || island.painted.is_empty() {
            let region = Region::new(&self.compositor)?;
            region.add(input.x, input.y, input.w, input.h);
            surface.set_input_region(Some(region.wl_region()));
            island.input = input;
        }
        let rect = paint.rect().intersect(&Rect::new(0, 0, w, h));
        let damage = rect.union(&island.painted);
        surface.damage_buffer(damage.x, damage.y, damage.w, damage.h);
        island.painted = rect;
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        island.waiting = Some(now);
        buffer.attach_to(surface)?;
        island.layer.commit();
        self.dirty = false;
        Ok(())
    }

    // ---- Input ----

    fn act(&mut self, action: Action) {
        let now = Instant::now();
        match &action {
            Action::TogglePanel => self.ui.toggle_panel(),
            Action::Show(slide) => self.ui.show_slide(*slide),
            Action::Pick(at) => {
                self.ui.launcher.select(*at);
                self.launch(now);
            }
            Action::SwitchMode(mode) => {
                self.ui.launcher.switch(*mode);
                self.controls.scan(*mode);
            }
            system => self.controls.perform(system, self.model.dnd == Some(true)),
        }
    }

    fn launch(&mut self, now: Instant) {
        let Some(entry) = self.ui.launcher.selected().cloned() else {
            return;
        };
        self.ui.close();
        match launch::run(&entry, &self.config) {
            Ok(()) => self.ui.launcher.record(&entry.key),
            Err(e) => self.fail(format!("{e:#}"), now),
        }
    }

    fn fail(&mut self, text: String, now: Instant) {
        eprintln!("isle: {text}");
        self.ui.show_flash(Flash::Failed(text), &self.model, now);
    }

    fn hit(&self, x: f64, y: f64) -> Option<Hit> {
        let centre = self.size().0 / 2;
        self.scene.hit(self.fonts.cell(), centre, self.config.top, x, y).cloned()
    }

    fn slide(&mut self, hit: &Hit, x: f64) {
        let at = self.scene.along(self.fonts.cell(), self.size().0 / 2, hit, x);
        // Whole blocks are 5% or less, so snap to 5% as the keys do.
        self.act(Action::Volume((at * 20.0).round() / 20.0));
    }

    fn press(&mut self, button: u32, x: f64, y: f64) {
        if button == RIGHT_BUTTON {
            return self.act(Action::TogglePanel);
        }
        if button != LEFT_BUTTON {
            return;
        }
        match self.hit(x, y) {
            Some(hit) => match hit.click.clone() {
                Some(Action::Volume(_)) => {
                    self.slide(&hit, x);
                    self.drag = Some(hit);
                }
                Some(action) => self.act(action),
                None => {}
            },
            // Anywhere else on the bar opens the panel.
            None if self.shown == View::Bar => self.act(Action::TogglePanel),
            None => {}
        }
    }

    fn scroll(&mut self, amount: f64, x: f64, y: f64) {
        // One wheel notch is 15 pixels on most mice, touchpads send less.
        self.scrolled += amount;
        let notches = (self.scrolled / 15.0).trunc();
        self.scrolled -= notches * 15.0;
        if notches == 0.0 {
            return;
        }
        if self.shown == View::Launcher {
            return self.ui.launcher.step(notches as i32);
        }
        if let Some((up, down)) = self.hit(x, y).and_then(|h| h.scroll) {
            let action = if notches < 0.0 { up } else { down };
            for _ in 0..notches.abs().min(4.0) as u32 {
                self.act(action.clone());
            }
        } else {
            self.swipe(notches * 15.0);
        }
    }

    /// Turn the panel's slides. One swipe turns one, however far it goes.
    fn swipe(&mut self, amount: f64) {
        let now = Instant::now();
        if self.shown != View::Panel || now < self.swiped_at + SWIPE_REST {
            return;
        }
        self.swiped += amount;
        if self.swiped.abs() >= 15.0 {
            self.ui.turn(self.swiped.signum() as i32, &self.model);
            self.swiped = 0.0;
            self.swiped_at = now;
        }
    }

    fn key(&mut self, event: KeyEvent) {
        self.typed_at = Instant::now();
        self.dirty = true;
        match self.shown {
            View::Launcher => self.launcher_key(event),
            View::Panel => self.panel_key(event),
            _ => {}
        }
    }

    fn launcher_key(&mut self, event: KeyEvent) {
        let us = keys::us(event.raw_code);
        let l = &mut self.ui.launcher;
        if self.modifiers.ctrl {
            match (us, event.keysym) {
                (Some('n' | 'j'), _) => l.step(1),
                (Some('p' | 'k'), _) => l.step(-1),
                (Some('u'), _) => l.clear(),
                (Some('w'), _) | (_, Keysym::BackSpace) => l.delete_word(),
                (Some('c' | 'g'), _) => self.ui.close(),
                _ => {}
            }
            return;
        }
        match event.keysym {
            Keysym::Escape => self.ui.close(),
            Keysym::Return | Keysym::KP_Enter => self.launch(self.typed_at),
            Keysym::Down => l.step(1),
            Keysym::Up => l.step(-1),
            Keysym::Page_Down => l.step_page(1),
            Keysym::Page_Up => l.step_page(-1),
            Keysym::BackSpace => l.backspace(),
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let other = l.mode().other();
                self.act(Action::SwitchMode(other));
            }
            _ if self.modifiers.alt || self.modifiers.logo => {}
            _ => {
                if let Some(text) = event.utf8.filter(|t| !t.is_empty()) {
                    // Shift does not matter: matching ignores case.
                    l.insert(&text, us);
                }
            }
        }
    }

    fn panel_key(&mut self, event: KeyEvent) {
        let us = keys::us(event.raw_code);
        let key = event.keysym;
        // The first few keys act on the slide, the rest work on any of them.
        let action = match (us, key) {
            (_, Keysym::Escape) | (Some('q'), _) => return self.ui.close(),
            (_, Keysym::Tab) => return self.ui.turn(1, &self.model),
            (_, Keysym::ISO_Left_Tab) => return self.ui.turn(-1, &self.model),
            (Some(n @ '1'..='9'), _) => {
                let slides = Slide::available(&self.model);
                if let Some(slide) = slides.get(n as usize - '1' as usize) {
                    self.ui.show_slide(*slide);
                }
                return;
            }
            (Some('j'), _) | (_, Keysym::Down) => return self.ui.step_row(1, &self.model),
            (Some('k'), _) | (_, Keysym::Up) => return self.ui.step_row(-1, &self.model),
            (Some('h'), _) | (_, Keysym::Left) => return self.adjust(-1),
            (Some('l'), _) | (_, Keysym::Right) => return self.adjust(1),
            (Some(' '), _) | (_, Keysym::Return | Keysym::KP_Enter) => return self.toggle(),
            (Some('n'), _) => Action::Next,
            (Some('p'), _) => Action::Previous,
            (Some('m'), _) => Action::ToggleMute,
            (Some('i'), _) => Action::ToggleMic,
            (Some('o'), _) => Action::CycleSink(1),
            (Some('d'), _) => Action::ToggleDnd,
            (Some('-'), _) => Action::VolumeStep(-0.05),
            (Some('='), _) => Action::VolumeStep(0.05),
            _ => return,
        };
        self.act(action);
    }

    fn adjust(&mut self, by: i32) {
        let action = match self.ui.row(&self.model) {
            // Nothing to adjust, so the keys turn the page.
            None => return self.ui.turn(by, &self.model),
            Some(PanelRow::Player) if by > 0 => Action::Next,
            Some(PanelRow::Player) => Action::Previous,
            Some(PanelRow::Volume) => Action::VolumeStep(0.05 * by as f32),
            Some(PanelRow::Output) => Action::CycleSink(by),
            Some(PanelRow::Mic) => Action::ToggleMic,
            Some(PanelRow::Layout) => Action::CycleLayout,
            Some(PanelRow::Dnd) => Action::ToggleDnd,
        };
        self.act(action);
    }

    fn toggle(&mut self) {
        let action = match self.ui.row(&self.model) {
            None => return,
            Some(PanelRow::Player) => Action::PlayPause,
            Some(PanelRow::Volume) => Action::ToggleMute,
            Some(PanelRow::Output) => Action::CycleSink(1),
            Some(PanelRow::Mic) => Action::ToggleMic,
            Some(PanelRow::Layout) => Action::CycleLayout,
            Some(PanelRow::Dnd) => Action::ToggleDnd,
        };
        self.act(action);
    }
}

fn interactivity(modal: bool) -> KeyboardInteractivity {
    if modal { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if let Some(island) = self.island.as_mut().filter(|i| i.layer.wl_surface() == surface) {
            island.waiting = None;
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let name = self.output_state.info(&output).and_then(|i| i.name).unwrap_or_default();
        self.screens.push(Screen { output, name, edge: None });
        self.sync_edges();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(at) = self.screens.iter().position(|s| s.output == output) else {
            return;
        };
        let gone = self.screens.remove(at);
        if self.island.as_ref().is_some_and(|i| i.monitor == gone.name) {
            self.ui.close();
            self.shown = View::Hidden;
            self.island = None;
            self.scrim = None;
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        for screen in &mut self.screens {
            screen.edge.take_if(|e| e.layer == *layer);
        }
        self.scrim.take_if(|s| s.layer == *layer);
        if self.island.take_if(|i| i.layer == *layer).is_some() {
            self.ui.close();
            self.shown = View::Hidden;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(island) = self.island.as_mut().filter(|i| i.layer == *layer) {
            island.configured = true;
            return;
        }
        let edges = self.screens.iter_mut().filter_map(|s| s.edge.as_mut());
        if let Some(strip) = edges.chain(self.scrim.as_mut()).find(|s| s.layer == *layer) {
            // One transparent pixel, stretched over the whole surface.
            let (w, h) = configure.new_size;
            strip.size = (w.max(1) as i32, h.max(1) as i32);
            strip.hole = Rect::default();
            strip.viewport.set_destination(strip.size.0, strip.size.1);
            if !strip.mapped {
                strip.mapped = true;
                let surface = strip.layer.wl_surface();
                surface.attach(Some(self.clear.wl_buffer()), 0, 0);
                surface.damage_buffer(0, 0, 1, 1);
            }
            strip.layer.commit();
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &wl_keyboard::WlKeyboard, event| {
                app.key(event);
            });
            let handle = self.handle.clone();
            match self.seats.get_keyboard_with_repeat(qh, &seat, None, handle, repeat) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(e) => eprintln!("isle: no keyboard: {e}"),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            let shm = self.shm.wl_shm();
            let theme = ThemeSpec::default();
            match self.seats.get_pointer_with_theme::<_, ()>(qh, &seat, shm, surface, theme) {
                Ok(pointer) => self.pointer = Some(pointer),
                Err(e) => eprintln!("isle: no pointer: {e}"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            Capability::Pointer => self.pointer = None,
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let now = Instant::now();
        for event in events {
            let is = |layer: &LayerSurface| *layer.wl_surface() == event.surface;
            let (x, y) = event.position;
            if matches!(event.kind, PointerEventKind::Enter { .. })
                && let Some(pointer) = &self.pointer
            {
                let _ = pointer.set_cursor(&self.conn, CursorIcon::Default);
            }

            if self.scrim.as_ref().is_some_and(|s| is(&s.layer)) {
                if matches!(event.kind, PointerEventKind::Press { .. }) {
                    self.ui.close();
                }
            } else if self.island.as_ref().is_some_and(|i| is(&i.layer)) {
                match event.kind {
                    PointerEventKind::Enter { .. } => self.ui.island_enter(),
                    PointerEventKind::Leave { .. } => {
                        self.drag = None;
                        self.ui.island_leave(now);
                    }
                    PointerEventKind::Motion { .. } => {
                        if let Some(hit) = self.drag.clone() {
                            self.slide(&hit, x);
                        }
                    }
                    PointerEventKind::Press { button, .. } => self.press(button, x, y),
                    PointerEventKind::Release { .. } => self.drag = None,
                    PointerEventKind::Axis { horizontal, vertical, .. } => {
                        self.swipe(horizontal.absolute);
                        self.scroll(vertical.absolute, x, y);
                    }
                }
            } else {
                let edge = |s: &&Screen| s.edge.as_ref().is_some_and(|e| is(&e.layer));
                let Some(name) = self.screens.iter().find(edge).map(|s| s.name.clone()) else {
                    continue;
                };
                match event.kind {
                    PointerEventKind::Enter { .. } => self.ui.edge_enter(&name, now),
                    PointerEventKind::Leave { .. } => self.ui.edge_leave(),
                    _ => {}
                }
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl Dispatch<WpViewporter, GlobalData> for App {
    fn event(
        _: &mut Self,
        _: &WpViewporter,
        _: wp_viewporter::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpViewport, GlobalData> for App {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(App);
