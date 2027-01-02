//! The surfaces of the lock screen, and what happens on them.

use std::{
    os::fd::{AsFd, OwnedFd},
    sync::{Arc, atomic::AtomicU32},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use calloop::{
    EventLoop, Interest, Mode, PostAction,
    channel::{self, Sender},
    generic::Generic,
};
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
    reexports::protocols_wlr::screencopy::v1::client::{
        zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
        zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers, RepeatInfo},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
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
    Connection, Dispatch, QueueHandle, WEnum,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

use super::{
    auth::{self, Answer, Password},
    backdrop::{self, Small},
    clock::Clock,
    finger::{self, Finger, Verdict},
    is_open, within,
};
use crate::{
    anim::Spring,
    config::Config,
    line::{self, Line},
    motion::{GROWN, Motion},
    render::{
        Canvas, Fonts, Rect, Scene,
        canvas::SHADOW,
        scene::{Paint, shine_step, shining},
    },
    repeat::Repeat,
    scale::Scale,
    sources::{clock, hyprland},
    state::Hypr,
    views::lock::{self, Field},
};

/// Assume a frame callback got lost after this long.
const LOST_FRAME: Duration = Duration::from_millis(100);
/// Do not wait longer than this for anything that only makes it look better.
const PATIENCE: Duration = Duration::from_millis(400);
/// Forget what was typed after this long without another key.
const FORGET: Duration = Duration::from_secs(30);
/// How long the reason stays when it did not work.
const TELL: Duration = Duration::from_secs(3);
/// The clock has arrived in the middle. In the range of pixels, like `GROWN`.
const THERE: f32 = 1000.0;
/// How far the island jumps to the side after a wrong password.
const NUDGE: f32 = -14.0;

enum Happening {
    Minute,
    Answer(Answer),
    Finger(Verdict),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Starting,
    Locked,
    /// Right password. New surfaces take over, so that the lock can go at once.
    Leaving,
    /// The lock is gone. Only the picture still fades.
    Open,
}

/// A picture of the screen from before.
enum Shot {
    Waiting,
    Copying(ZwlrScreencopyFrameV1, Buffer),
    Done(Vec<u8>),
    None,
}

/// A surface for the pixels of a whole monitor.
struct Sheet<T> {
    role: T,
    surface: wl_surface::WlSurface,
    viewport: WpViewport,
}

impl<T> Drop for Sheet<T> {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

impl<T> Sheet<T> {
    fn new(
        role: T,
        surface: wl_surface::WlSurface,
        viewporter: &WpViewporter,
        qh: &QueueHandle<Screen>,
    ) -> Self {
        let viewport = viewporter.get_viewport(&surface, qh, GlobalData);
        Sheet { role, surface, viewport }
    }
}

/// What is on one monitor.
struct Pane {
    output: wl_output::WlOutput,
    name: String,
    scale: Scale,
    /// Size for the compositor.
    room: (i32, i32),
    /// Size in pixels.
    size: (i32, i32),
    lock: Option<Sheet<SessionLockSurface>>,
    /// Takes the place of the lock while the picture fades.
    veil: Option<Sheet<LayerSurface>>,
    veiled: bool,
    waiting: Option<Instant>,
    /// The screen from before, until it has faded.
    before: Shot,
    back: Vec<u8>,
    line: Line,
    lined: bool,
    /// Way of the clock to the middle.
    way: Spring,
    motion: Motion,
    scene: Scene,
    stepped: Instant,
    painted: Vec<Rect>,
    /// How far the light over the password was in the last picture.
    shone: Option<f32>,
    dirty: bool,
}

impl Pane {
    fn surface(&self) -> Option<(&wl_surface::WlSurface, &WpViewport)> {
        let veil = self.veil.as_ref().filter(|_| self.veiled).map(|v| (&v.surface, &v.viewport));
        veil.or_else(|| self.lock.as_ref().map(|l| (&l.surface, &l.viewport)))
    }

    fn veils(&self, layer: &LayerSurface) -> bool {
        self.veil.as_ref().is_some_and(|v| v.role == *layer)
    }

    fn moving(&self) -> bool {
        !self.way.settled() || !self.motion.settled()
    }

    fn is_free(&self, now: Instant) -> bool {
        !self.back.is_empty()
            && self.surface().is_some()
            && self.waiting.is_none_or(|since| now >= since + LOST_FRAME)
    }

    fn next_frame(&self, now: Instant) -> Option<Instant> {
        let busy = (self.dirty || self.moving()) && !self.back.is_empty();
        busy.then(|| self.waiting.map_or(now, |since| since + LOST_FRAME))
    }
}

struct Screen {
    registry: RegistryState,
    seats: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: Option<LayerShell>,
    locker: SessionLockState,
    viewporter: WpViewporter,
    shm: Shm,
    pool: SlotPool,
    qh: QueueHandle<Screen>,
    config: Config,
    fonts: Fonts,
    phase: Phase,
    lock: Option<SessionLock>,
    problem: Option<String>,
    /// Without any movement.
    calm: bool,
    panes: Vec<Pane>,
    pictures: Vec<(String, Small)>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    repeat: Repeat,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,
    /// Number of the keyboard layout.
    layout: usize,
    hypr: Hypr,
    /// Monitor with the keyboard.
    focus: Option<String>,
    password: Password,
    typed_at: Instant,
    /// Number of characters that are being checked right now.
    checking: Option<usize>,
    /// PAM has not returned yet, also if the result is known.
    busy: bool,
    /// Typed while the last one was still being checked.
    next: Option<Password>,
    told: Option<(String, Instant)>,
    /// Waits for a finger while the screen is locked.
    finger: Option<Finger>,
    tell: Sender<Happening>,
    time: String,
    left_at: Instant,
}

fn time_now(config: &Config) -> String {
    config.habits().now(ZonedDateTime::now().datetime())
}

/// The blurred wallpaper of each monitor.
fn pictures(config: &Config) -> Vec<(String, Small)> {
    let own = &config.lock_picture;
    let list = match own.as_os_str().is_empty() {
        true => backdrop::wallpapers(),
        false => vec![(String::new(), own.clone())],
    };
    let mut all: Vec<(String, std::path::PathBuf, Small)> = Vec::new();
    for (name, path) in list {
        let same = all.iter().find(|(_, p, _)| *p == path).map(|(.., small)| small.clone());
        match same.map_or_else(|| backdrop::blurred(&path), Ok) {
            Ok(small) => all.push((name, path, small)),
            Err(e) => eprintln!("isle: lock: {e:#}"),
        }
    }
    all.into_iter().map(|(name, _, small)| (name, small)).collect()
}

/// Lock the screen and hold it until the password or the finger was right.
/// `on_locked` runs when nothing can be seen any more, and `on_open` once it is
/// open.
pub fn hold(
    config: &Config,
    calm: bool,
    open: &OwnedFd,
    wrong_fingers: &Arc<AtomicU32>,
    on_locked: &dyn Fn(),
    on_open: &dyn Fn(),
) -> Result<()> {
    let calm = calm || !config.motion;
    // All of this takes a moment, so it happens at the same time.
    let settings = config.clone();
    let pictures = within(PATIENCE, move || pictures(&settings));
    let hypr = within(PATIENCE, || hyprland::look().unwrap_or_default());

    let conn = Connection::connect_to_env().context("cannot connect to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<Screen>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<Screen> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    let (tell, happenings) = channel::channel();
    let shm = Shm::bind(&globals, &qh).context("no wl_shm")?;
    let now = Instant::now();
    let mut app = Screen {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).context("no wl_compositor")?,
        layer_shell: LayerShell::bind(&globals, &qh).ok(),
        locker: SessionLockState::new(&globals, &qh),
        viewporter: globals.bind(&qh, 1..=1, GlobalData).context("no wp_viewporter")?,
        pool: SlotPool::new(16 * 1024 * 1024, &shm)?,
        shm,
        qh: qh.clone(),
        config: config.clone(),
        fonts: Fonts::new(config.font(), &config.icon_font, config.font_size),
        phase: Phase::Starting,
        lock: None,
        problem: None,
        calm,
        panes: Vec::new(),
        pictures: Vec::new(),
        keyboard: None,
        repeat: Repeat::default(),
        pointer: None,
        modifiers: Modifiers::default(),
        layout: 0,
        hypr: Hypr::default(),
        focus: None,
        password: Password::new(),
        typed_at: now,
        checking: None,
        busy: false,
        next: None,
        told: None,
        finger: None,
        tell: tell.clone(),
        time: time_now(config),
        left_at: now,
    };
    // The first one brings the monitors, the second one what they are like.
    queue.roundtrip(&mut app)?;
    queue.roundtrip(&mut app)?;
    if !calm {
        let manager = globals.bind::<ZwlrScreencopyManagerV1, _, _>(&qh, 1..=1, ());
        if let Ok(manager) = &manager {
            for pane in &mut app.panes {
                manager.capture_output(0, &pane.output, &qh, pane.output.clone());
                pane.before = Shot::Waiting;
            }
        }
    }

    fn cannot<E: std::fmt::Display>(e: E) -> anyhow::Error {
        anyhow::anyhow!("cannot watch: {e}")
    }
    WaylandSource::new(conn.clone(), queue).insert(handle.clone()).map_err(cannot)?;
    handle
        .insert_source(happenings, |event, _, app: &mut Screen| match event {
            channel::Event::Msg(Happening::Minute) => app.minute(),
            channel::Event::Msg(Happening::Answer(answer)) => app.answer(answer),
            channel::Event::Msg(Happening::Finger(verdict)) => app.finger(verdict),
            channel::Event::Closed => {}
        })
        .map_err(cannot)?;
    let signal = Generic::new(open.try_clone()?, Interest::READ, Mode::Level);
    handle
        .insert_source(signal, |_, fd, app: &mut Screen| {
            let _ = rustix::io::read(fd.as_fd(), &mut [0u8; 128]);
            app.leave();
            Ok(PostAction::Continue)
        })
        .map_err(cannot)?;
    thread::spawn(move || {
        clock::each_minute(|| tell.send(Happening::Minute).map_err(|_| anyhow::anyhow!("over")))
    });

    let until = Instant::now() + PATIENCE;
    while app.panes.iter().any(|p| matches!(p.before, Shot::Waiting | Shot::Copying(..))) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        event_loop.dispatch(left, &mut app)?;
    }
    app.pictures = pictures().unwrap_or_default();
    app.hypr = hypr().unwrap_or_default();
    app.start(&qh)?;

    let mut said = false;
    while app.phase != Phase::Open || app.panes.iter().any(|p| p.veiled && p.moving()) {
        let now = Instant::now();
        let wait = app.next_deadline(now).map(|at| at.saturating_duration_since(now));
        event_loop.dispatch(wait, &mut app)?;
        if let Some(problem) = app.problem.take() {
            bail!(problem);
        }
        if app.phase == Phase::Locked && !said {
            said = true;
            on_locked();
            if config.fingerprint {
                let tell = app.tell.clone();
                app.finger = Some(finger::watch(wrong_fingers.clone(), move |verdict| {
                    let _ = tell.send(Happening::Finger(verdict));
                }));
            }
        }
        app.tick(Instant::now())?;
        if app.may_open(Instant::now()) {
            app.open();
            conn.roundtrip()?;
            on_open();
        }
    }
    app.panes.clear();
    conn.roundtrip()?;
    Ok(())
}

impl Screen {
    fn start(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        let lock = self.locker.lock(qh).ok().context("the compositor cannot lock the screen")?;
        for at in 0..self.panes.len() {
            self.take_off_time(at);
            let pane = &mut self.panes[at];
            let surface = self.compositor.create_surface(qh);
            let role = lock.create_lock_surface(surface.clone(), &pane.output, qh);
            pane.lock = Some(Sheet::new(role, surface, &self.viewporter, qh));
        }
        self.lock = Some(lock);
        Ok(())
    }

    /// The line on this monitor, for the scale that the fonts are on.
    fn line_on(&self, monitor: &str) -> (Line, bool) {
        let line = Line::new(&self.hypr, monitor).at(time_now(&self.config), &self.fonts);
        let full = self.hypr.monitors.iter().any(|m| m.name == monitor && m.fullscreen);
        let lined = self.config.line && !full && line.rect(0).h > 0;
        (line, lined)
    }

    /// The time leaves the line, so it has to go from the picture of the screen.
    /// If something else is there, nothing changes.
    fn take_off_time(&mut self, at: usize) {
        self.fonts.scale_to(self.panes[at].scale.share());
        let (line, _) = self.line_on(&self.panes[at].name);
        let pane = &mut self.panes[at];
        let (w, h) = (pane.size.0, self.fonts.cell().px(line::HEIGHT));
        pane.line = line;
        let Shot::Done(before) = &mut pane.before else { return };
        let top = &mut before[..(w * h * 4) as usize];
        let mut drawn = vec![0; top.len()];
        pane.line.draw(&mut Canvas::new(&mut drawn, w, h), &mut self.fonts, w, &self.config.colors);
        let same = |(a, b): (&[u8], &[u8])| {
            b[3] < 255 || a[..3].iter().zip(b).all(|(a, b)| a.abs_diff(*b) < 6)
        };
        pane.lined =
            pane.line.rect(0).h > 0 && top.chunks_exact(4).zip(drawn.chunks_exact(4)).all(same);
        if pane.lined {
            let at = |number| pane.line.time_at(w / 2, number);
            let (from, to) = (at(0), at(pane.line.time.len()));
            Canvas::new(top, w, h).fill(Rect::new(from, 0, to - from, h), self.config.colors.base);
        }
    }

    fn pane_of(&mut self, surface: &wl_surface::WlSurface) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| {
            p.lock.as_ref().is_some_and(|l| l.surface == *surface)
                || p.veil.as_ref().is_some_and(|v| v.surface == *surface)
        })
    }

    fn minute(&mut self) {
        if self.phase == Phase::Locked && is_open() {
            // Another program took the lock over, and has opened the screen.
            self.calm = true;
            self.open();
            return;
        }
        self.time = time_now(&self.config);
        self.panes.iter_mut().for_each(|p| p.dirty = true);
    }

    /// What is on the island, if it is there.
    fn field(&self) -> Option<Scene> {
        let told = self.told.as_ref().map(|(text, _)| text.as_str());
        let typed = match self.checking {
            Some(count) if self.password.is_empty() => count,
            _ => self.password.len(),
        };
        if typed == 0 && told.is_none() || matches!(self.phase, Phase::Leaving | Phase::Open) {
            return None;
        }
        let several = self.hypr.layouts.len() > 1;
        let layout = self.hypr.layouts.get(self.layout).filter(|_| several);
        let field = Field {
            typed,
            checking: self.password.is_empty(),
            told: told.filter(|_| typed == 0),
            layout: layout.map(String::as_str),
            caps: self.modifiers.caps_lock,
        };
        let mut scene = lock::scene(&field, &self.config.colors);
        scene.border = self.config.border();
        scene.style = self.config.style;
        Some(scene)
    }

    /// Bring the island on all monitors to what it should be.
    fn refresh(&mut self) {
        let now = Instant::now();
        let scene = self.field();
        let focus = self.focus.clone().or_else(|| self.panes.first().map(|p| p.name.clone()));
        for pane in &mut self.panes {
            pane.dirty = true;
            match scene.as_ref().filter(|_| Some(&pane.name) == focus.as_ref()) {
                Some(scene) => {
                    self.fonts.scale_to(pane.scale.share());
                    let frame = scene.frame_target(self.fonts.cell());
                    pane.scene = scene.clone();
                    pane.motion.open(frame, pane.scale.up(self.config.top), now);
                }
                // The content stays while it shrinks.
                None => pane.motion.close(&Line::none(pane.scale.share()), now),
            }
        }
    }

    fn key(&mut self, event: KeyEvent, repeated: bool) {
        // The text may be part of the password.
        let mut text = event.utf8.unwrap_or_default().into_bytes();
        if self.phase == Phase::Locked {
            let m = self.modifiers;
            match event.keysym {
                // Something may lie on the keyboard.
                keysym if repeated && keysym != Keysym::BackSpace => {}
                Keysym::Return | Keysym::KP_Enter => self.submit(),
                Keysym::Escape => self.password.clear(),
                Keysym::BackSpace if m.ctrl => self.password.clear(),
                Keysym::BackSpace => self.password.pop(),
                Keysym::u | Keysym::U if m.ctrl => self.password.clear(),
                _ if m.ctrl || m.alt || m.logo => {}
                _ => {
                    let typed = std::str::from_utf8(&text).unwrap_or_default();
                    if !typed.is_empty() && !typed.chars().any(char::is_control) {
                        self.password.push(typed);
                        self.told = None;
                    }
                }
            }
            if event.keysym == Keysym::Escape {
                self.told = None;
            }
            self.typed_at = Instant::now();
            self.refresh();
        }
        auth::wipe(&mut text);
    }

    /// For how many seconds a light has been passing over the password while it
    /// is being checked.
    fn shine(&self, now: Instant) -> Option<f32> {
        let checks = self.checking.is_some() && self.password.is_empty();
        let moves = self.phase == Phase::Locked && !self.calm;
        (checks && moves)
            .then(|| shining(now.saturating_duration_since(self.typed_at), &self.config.colors))
    }

    fn submit(&mut self) {
        if self.password.is_empty() {
            return;
        }
        self.checking = Some(self.password.len());
        let password = self.password.take();
        match self.busy {
            true => self.next = Some(password),
            false => self.check(password),
        }
    }

    fn check(&mut self, password: Password) {
        self.busy = true;
        let tell = self.tell.clone();
        auth::check(password, move |answer| {
            let _ = tell.send(Happening::Answer(answer));
        });
    }

    fn answer(&mut self, answer: Answer) {
        let now = Instant::now();
        match answer {
            Answer::Says(text) => {
                let told = self.told.take().filter(|(_, at)| now < *at + TELL);
                let text = match told {
                    Some((before, _)) => format!("{before} {}", text.trim()),
                    None => text.trim().to_owned(),
                };
                self.told = (!text.is_empty()).then_some((text, now));
            }
            // It comes twice if PAM made no pause.
            Answer::Wrong if self.checking.is_none() => {}
            Answer::Wrong if self.next.is_some() => {}
            Answer::Wrong => {
                self.checking = None;
                self.told.get_or_insert(("wrong password".into(), now));
                self.refresh();
                self.nudge(now);
                return;
            }
            Answer::Done(true) => {
                self.leave();
                return;
            }
            Answer::Done(false) => {
                self.busy = false;
                if let Some(password) = self.next.take() {
                    self.told = None;
                    self.check(password);
                }
            }
        }
        self.refresh();
    }

    fn finger(&mut self, verdict: Verdict) {
        let text = match verdict {
            Verdict::Right => return self.leave(),
            Verdict::Failed => return,
            Verdict::Wrong => "wrong finger",
            Verdict::Enough => "wrong finger, use the password",
            Verdict::Unclear(why) => why,
        };
        if !self.password.is_empty() || self.checking.is_some() {
            // It would look as if the password was wrong.
            return;
        }
        let now = Instant::now();
        self.told = Some((text.into(), now));
        self.refresh();
        if matches!(verdict, Verdict::Wrong | Verdict::Enough) {
            self.nudge(now);
        }
    }

    /// Let the island jump to the side.
    fn nudge(&mut self, now: Instant) {
        for pane in self.panes.iter_mut().filter(|_| !self.calm) {
            pane.motion.push(NUDGE * pane.scale.share(), now);
        }
    }

    /// Get ready to open the screen.
    fn leave(&mut self) {
        if self.phase != Phase::Locked {
            return;
        }
        self.phase = Phase::Leaving;
        self.finger = None;
        self.left_at = Instant::now();
        self.password.clear();
        self.next = None;
        self.refresh();
        let Some(shell) = self.layer_shell.as_ref().filter(|_| !self.calm) else { return };
        self.hypr =
            within(PATIENCE / 4, || hyprland::look().unwrap_or_default())().unwrap_or_default();
        for pane in &mut self.panes {
            let surface = self.compositor.create_surface(&self.qh);
            let (layer, output) = (Layer::Overlay, Some(&pane.output));
            let veil =
                shell.create_layer_surface(&self.qh, surface.clone(), layer, Some("isle"), output);
            veil.set_anchor(Anchor::all());
            veil.set_exclusive_zone(-1);
            veil.set_keyboard_interactivity(KeyboardInteractivity::None);
            // The mouse works on what is below right away.
            if let Ok(region) = Region::new(&self.compositor) {
                veil.wl_surface().set_input_region(Some(region.wl_region()));
            }
            veil.commit();
            pane.veil = Some(Sheet::new(veil, surface, &self.viewporter, &self.qh));
        }
    }

    /// Whether the new surfaces show the same as the lock, or nobody can wait for
    /// them any longer.
    fn may_open(&self, now: Instant) -> bool {
        let covered = self.panes.iter().all(|p| p.veil.is_none() || p.veiled);
        self.phase == Phase::Leaving && (covered || now > self.left_at + LOST_FRAME)
    }

    fn open(&mut self) {
        self.phase = Phase::Open;
        self.finger = None;
        if let Some(lock) = self.lock.take() {
            lock.unlock();
        }
        let now = Instant::now();
        for at in 0..self.panes.len() {
            self.fonts.scale_to(self.panes[at].scale.share());
            let (line, lined) = self.line_on(&self.panes[at].name);
            let pane = &mut self.panes[at];
            pane.lock = None;
            pane.line = line;
            pane.lined = lined;
            pane.way.aim(0.0);
            pane.stepped = now;
            if !pane.veiled {
                pane.veil = None;
            }
        }
    }

    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let frames = self.panes.iter().filter_map(|p| p.next_frame(now));
        let forget = (!self.password.is_empty()).then(|| self.typed_at + FORGET);
        let told = self.told.as_ref().map(|(_, at)| *at + TELL);
        let leave = (self.phase == Phase::Leaving).then(|| self.left_at + LOST_FRAME);
        let shine = self.shine(now).map(|_| now + shine_step(&self.config.colors));
        let others = [forget, told, leave, shine, self.repeat.deadline()];
        frames.chain(others.into_iter().flatten()).min()
    }

    fn tick(&mut self, now: Instant) -> Result<()> {
        if let Some(event) = self.repeat.due(now) {
            self.key(event, true);
        }
        if !self.password.is_empty() && now >= self.typed_at + FORGET {
            self.password.clear();
            self.refresh();
        }
        if self.told.as_ref().is_some_and(|(_, at)| now >= *at + TELL) {
            self.told = None;
            self.refresh();
        }
        let shone = self.shine(now);
        for at in 0..self.panes.len() {
            let pane = &mut self.panes[at];
            pane.dirty |= pane.shone != shone;
            if (pane.dirty || pane.moving()) && pane.is_free(now) {
                self.draw(at, now)?;
            }
        }
        Ok(())
    }

    /// Give a monitor its picture for this size.
    fn resize(&mut self, at: usize, room: (i32, i32)) {
        let pane = &mut self.panes[at];
        let room = (room.0.max(1), room.1.max(1));
        let size = (pane.scale.up(room.0), pane.scale.up(room.1));
        let (w, h) = size;
        let bytes = (w * h * 4) as usize;
        if !matches!(&pane.before, Shot::Done(data) if data.len() == bytes && pane.size == size) {
            // Nothing to fade from.
            pane.before = Shot::None;
            pane.lined = false;
        }
        if pane.back.len() != bytes || pane.size != size {
            let own = self.pictures.iter().find(|(name, _)| *name == pane.name);
            pane.back = match own.or(self.pictures.first()) {
                Some((_, small)) => {
                    small.cover(w as usize, h as usize, self.config.colors.is_light())
                }
                None => backdrop::plain(w as usize, h as usize, self.config.colors.base),
            };
        }
        (pane.room, pane.size) = (room, size);
        pane.dirty = true;
        pane.stepped = Instant::now();
    }

    fn draw(&mut self, at: usize, now: Instant) -> Result<()> {
        let shone = self.shine(now);
        let pane = &mut self.panes[at];
        let (w, h) = pane.size;
        let Some((surface, viewport)) = pane.surface() else { return Ok(()) };
        viewport.set_destination(pane.room.0, pane.room.1);
        let surface = surface.clone();
        self.fonts.scale_to(pane.scale.share());
        let leaving = self.phase == Phase::Open;
        let dt = now.saturating_duration_since(pane.stepped).as_secs_f32();
        pane.stepped = now;
        match self.calm {
            true => pane.way.finish(),
            // A long pause is no reason to skip the movement.
            false => pane.way.step(dt.min(0.03)),
        }
        pane.motion.step(now, !self.calm);
        pane.shone = shone;
        let way = (pane.way.pos / THERE).clamp(0.0, 1.0);
        let share = (way * 256.0) as u32;

        let (buffer, data) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        let fading = way < 1.0 && (leaving || matches!(pane.before, Shot::Done(_)));
        match &pane.before {
            Shot::Done(before) if fading && !leaving => {
                backdrop::fade(data, before, &pane.back, share)
            }
            _ => data.copy_from_slice(&pane.back),
        }
        if leaving {
            backdrop::thin(data, share);
            if pane.lined {
                // Its time is on the way back, so nobody should see it there yet.
                let r = pane.line.rect(w / 2);
                let mut bare = vec![0; (w * r.h * 4) as usize];
                pane.line.draw_bare(&mut Canvas::new(&mut bare, w, r.h), w, &self.config.colors);
                backdrop::uncover(data, &bare, &pane.back, share);
            }
        } else if !fading {
            pane.before = Shot::None;
        }

        let mut canvas = Canvas::new(data, w, h);
        let clock = Clock {
            face: self.config.lock_clock(),
            time: &self.time,
            line: &pane.line,
            lined: pane.lined,
            way,
            screen: (w, h),
        };
        let mut painted = vec![clock.draw(&mut canvas, &mut self.fonts, &self.config.colors)];
        if pane.motion.grown.pos > 0.0 {
            // On a piece of its own, as the corners cut into what is below.
            let target = pane.scene.frame_target(self.fonts.cell());
            let px = |length: i32| pane.scale.up(length);
            let iw = target.w + 2 * px(SHADOW) + px(40);
            let ih = target.h + px(self.config.top) + px(SHADOW) + px(20);
            let mut piece = vec![0; (iw * ih * 4) as usize];
            let paint = Paint {
                scene: &pane.scene,
                theme: &self.config.colors,
                frame: pane.motion.frame(),
                centre: iw / 2,
                top: pane.motion.top.px(),
                shift: pane.motion.shift.px(),
                reveal: 1.0,
                cursor_on: true,
                gauges: &[],
                hinted: 1.0,
                shine: shone,
                hover: None,
                radius: self.config.radius,
                scale: pane.scale.share(),
                line: &Line::none(pane.scale.share()),
                grown: pane.motion.grown.pos / GROWN as f32,
            };
            paint.draw(&mut Canvas::new(&mut piece, iw, ih), &mut self.fonts);
            let left = w / 2 - iw / 2;
            canvas.lay(left, 0, iw, &piece);
            painted.push(Rect::new(left, 0, iw, ih));
        }

        let whole = Rect::new(0, 0, w, h);
        let damage = match fading || pane.painted.is_empty() {
            true => vec![whole],
            false => painted.iter().chain(&pane.painted).map(|r| r.intersect(&whole)).collect(),
        };
        for r in damage.iter().filter(|r| !r.is_empty()) {
            surface.damage_buffer(r.x, r.y, r.w, r.h);
        }
        // The first one without fading still has to replace all of it.
        pane.painted = if fading { Vec::new() } else { painted };
        pane.dirty = false;
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        pane.waiting = Some(now);
        buffer.attach_to(&surface)?;
        surface.commit();
        Ok(())
    }
}

impl CompositorHandler for Screen {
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
        if let Some(pane) = self.pane_of(surface) {
            pane.waiting = None;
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

impl OutputHandler for Screen {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let info = self.output_state.info(&output);
        let name = info.as_ref().and_then(|i| i.name.clone()).unwrap_or_default();
        let now = Instant::now();
        let mut way = Spring::at(0.0);
        way.aim(THERE);
        if self.phase != Phase::Starting || self.calm {
            way.finish();
        }
        let lock = self.lock.as_ref().filter(|_| self.phase == Phase::Locked).map(|lock| {
            let surface = self.compositor.create_surface(qh);
            let role = lock.create_lock_surface(surface.clone(), &output, qh);
            Sheet::new(role, surface, &self.viewporter, qh)
        });
        let scale = info.as_ref().map_or(Scale::ONE, Scale::of);
        let room = info.and_then(|i| i.logical_size).unwrap_or_default();
        self.panes.push(Pane {
            output,
            name,
            scale,
            room,
            size: (scale.up(room.0), scale.up(room.1)),
            lock,
            veil: None,
            veiled: false,
            waiting: None,
            before: Shot::None,
            back: Vec::new(),
            line: Line::default(),
            lined: false,
            way,
            motion: Motion::closed(&Line::none(scale.share()), now),
            scene: Scene::default(),
            stepped: now,
            painted: Vec::new(),
            shone: None,
            dirty: true,
        });
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else { return };
        let (scale, at) = (Scale::of(&info), self.panes.iter().position(|p| p.output == output));
        let Some(at) = at.filter(|at| self.panes[*at].scale != scale) else { return };
        self.panes[at].scale = scale;
        if !self.panes[at].back.is_empty() {
            self.resize(at, self.panes[at].room);
            self.refresh();
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.panes.retain(|p| p.output != output);
        self.refresh();
    }
}

impl SessionLockHandler for Screen {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.phase = Phase::Locked;
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.problem = Some(match self.phase {
            Phase::Starting => "the compositor refuses, maybe as it is locked already".into(),
            _ => "the compositor ended the lock".into(),
        });
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        let of = |p: &Pane| p.lock.as_ref().is_some_and(|l| l.surface == *surface.wl_surface());
        if let Some(at) = self.panes.iter().position(of) {
            self.panes[at].waiting = None;
            self.resize(at, (w as i32, h as i32));
        }
    }
}

impl LayerShellHandler for Screen {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        for pane in self.panes.iter_mut().filter(|p| p.veils(layer)) {
            (pane.veil, pane.veiled) = (None, false);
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
        let Some(at) = self.panes.iter().position(|p| p.veils(layer)) else {
            return;
        };
        let (w, h) = (configure.new_size.0 as i32, configure.new_size.1 as i32);
        let pane = &mut self.panes[at];
        if self.phase != Phase::Leaving || (w, h) != pane.room {
            (pane.veil, pane.veiled) = (None, false);
            return;
        }
        // The same picture once more, now on the other surface.
        pane.veiled = true;
        pane.waiting = None;
        pane.painted.clear();
        if let Err(e) = self.draw(at, Instant::now()) {
            self.problem = Some(format!("{e:#}"));
        }
    }
}

impl SeatHandler for Screen {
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
            match self.seats.get_keyboard(qh, &seat, None) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(e) => eprintln!("isle: lock: no keyboard: {e}"),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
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
                self.repeat.leave();
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            Capability::Pointer => {
                if let Some(pointer) = self.pointer.take() {
                    pointer.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Screen {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.repeat.enter(surface);
        self.focus = self.pane_of(surface).map(|p| p.name.clone());
        self.refresh();
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.modifiers = Modifiers::default();
        self.repeat.leave();
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        // Nothing else repeats here, and no part of a password should stay.
        if event.keysym == Keysym::BackSpace {
            self.repeat.press(&event, Instant::now());
        } else {
            self.repeat.stop();
        }
        self.key(event, false);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(event, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.repeat.release(event.raw_code);
        auth::wipe(&mut event.utf8.unwrap_or_default().into_bytes());
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        let caps = modifiers.caps_lock != self.modifiers.caps_lock;
        self.modifiers = modifiers;
        if caps || self.layout != layout as usize {
            self.layout = layout as usize;
            self.refresh();
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        info: RepeatInfo,
    ) {
        self.repeat.set(info);
    }
}

impl PointerHandler for Screen {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if let PointerEventKind::Enter { serial } = event.kind {
                // There is nothing to point at.
                pointer.set_cursor(serial, None, 0, 0);
            }
        }
    }
}

impl ShmHandler for Screen {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl Dispatch<WpViewporter, GlobalData> for Screen {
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

impl Dispatch<WpViewport, GlobalData> for Screen {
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

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Screen {
    fn event(
        _: &mut Self,
        _: &ZwlrScreencopyManagerV1,
        _: zwlr_screencopy_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, wl_output::WlOutput> for Screen {
    fn event(
        app: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        output: &wl_output::WlOutput,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::{Event, Flags};
        let Some(pane) = app.panes.iter_mut().find(|p| p.output == *output) else { return };
        match event {
            Event::Buffer { format: WEnum::Value(format), width, height, stride } => {
                let (w, h, stride) = (width as i32, height as i32, stride as i32);
                let plain = matches!(format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888);
                // On a turned monitor the picture has another size.
                let fits = plain && (w, h) == pane.size && stride == w * 4;
                let buffer = fits.then(|| app.pool.create_buffer(w, h, stride, format).ok());
                let Some((buffer, _)) = buffer.flatten() else {
                    pane.before = Shot::None;
                    return;
                };
                frame.copy(buffer.wl_buffer());
                pane.before = Shot::Copying(frame.clone(), buffer);
            }
            Event::Flags { flags: WEnum::Value(flags) } if flags.contains(Flags::YInvert) => {
                pane.before = Shot::None;
            }
            Event::Ready { .. } => {
                let before = std::mem::replace(&mut pane.before, Shot::None);
                if let Shot::Copying(frame, buffer) = before {
                    if let Some(data) = buffer.canvas(&mut app.pool) {
                        let mut copy = data.to_vec();
                        copy.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                        pane.before = Shot::Done(copy);
                    }
                    frame.destroy();
                }
            }
            Event::Failed => pane.before = Shot::None,
            _ => {}
        }
    }
}

delegate_registry!(Screen);

impl ProvidesRegistryState for Screen {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(Screen);
