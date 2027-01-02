//! Surfaces, input and frame timing.
//!
//! Each monitor has a thin strip at its top edge that notices the pointer and
//! shows a line for the workspaces. The island itself is one surface that exists
//! only while something is shown, so a hidden island costs the compositor
//! nothing. While the main key is held, the other monitors have one as well.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use calloop::{EventLoop, channel};
use calloop_wayland_source::WaylandSource;
use jiff::ZonedDateTime;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    globals::GlobalData,
    output::{OutputHandler, OutputInfo, OutputState},
    reexports::protocols::wp::viewporter::client::{
        wp_viewport::{self, WpViewport},
        wp_viewporter::{self, WpViewporter},
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{
            KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers, RawModifiers, RepeatInfo,
        },
        pointer::{
            AxisScroll, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec,
            ThemedPointer,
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
    config::{Config, Problem, history_path, tabs_dir, welcomed_path},
    gesture::{Drag, Gesture, Scroll, Target},
    ipc, keys,
    launch::{self, Clips, History, Launcher, Mode, Target as Launch},
    line::{self, Line},
    motion::{GAUGES, GROWN, Motion, reveal},
    notes::{self, Note},
    render::{
        Canvas, Fonts, Frame, Rect, Scene,
        scene::{Around, Hit, Paint, shine_step, shining},
        text::{Cell, scaled},
    },
    repeat::Repeat,
    scale::Scale,
    sources::{self, Controls, Meter, Reason},
    state::{
        Action, Clip, Command, Event, Flash, Help, Light, Model, Page, PanelItem, Push, Slide,
        Timer, Ui, View,
    },
    tabs::{self, Plan, Run},
    update, views,
};

/// Layer namespace, for compositor rules.
const NAMESPACE: &str = "isle";
/// Assume a frame callback got lost after this long, as on a locked screen.
const LOST_FRAME: Duration = Duration::from_millis(100);
/// No picture is replaced sooner than this. A screen that is much faster gets a new
/// one on every second or third turn: nobody can tell, and it is half the work.
const SHOWN_FOR: f64 = 0.008;
/// After a crash, it has to run for this long before notifications are written
/// down again.
const PROVEN: Duration = Duration::from_secs(60);
const BLINK: Duration = Duration::from_millis(530);
/// Stop blinking after a while, so an abandoned launcher does not keep waking.
const BLINKS_FOR: Duration = Duration::from_secs(10);
/// One step of the equaliser bars.
const BEAT: Duration = Duration::from_millis(125);
/// The light that passes over what isle waits for.
const SHINES_FOR: Duration = Duration::from_secs(60);
/// The line comes back this long after someone picked an area for a screenshot.
/// The picture is only taken then.
const PICTURE: Duration = Duration::from_secs(1);
/// Nobody picks one for longer than this. Then isle missed the end of it.
const PICKING: Duration = Duration::from_secs(120);
const LEFT_BUTTON: u32 = 0x110;
const RIGHT_BUTTON: u32 = 0x111;
const MIDDLE_BUTTON: u32 = 0x112;
/// The pointer has to move this far before the island reacts to it, so that
/// nothing lights up when a view opens below a resting pointer.
const WAKE: f64 = 4.0;
/// A click this soon after a view changed was aimed at what was there before,
/// unless the pointer moved in between.
const SURPRISE: Duration = Duration::from_millis(300);

/// Room in pixels for the largest view, with this gap above it.
pub fn size(cell: Cell, top: i32) -> (i32, i32) {
    (cell.w * 96 + cell.px(60), top + cell.h * 13 + cell.px(96))
}

/// How long to wait on this monitor before the next picture. The last turn that it
/// skips has to be over, and the one after that must not have begun.
fn pause(info: &OutputInfo) -> Duration {
    let rate = info.modes.iter().find(|m| m.current).map_or(0, |m| m.refresh_rate);
    pause_at(rate as f64 / 1000.0)
}

fn pause_at(rate: f64) -> Duration {
    // Rates are seldom exact, such as 119.98.
    let skipped = (SHOWN_FOR * rate - 0.05).ceil() - 1.0;
    if skipped < 1.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64((skipped + 0.3) / rate)
}

struct Screen {
    output: wl_output::WlOutput,
    name: String,
    scale: Scale,
    /// Its width for the compositor.
    width: i32,
    edge: Option<Strip>,
}

/// A surface that takes input. Only a line may be seen on it.
struct Strip {
    layer: LayerSurface,
    viewport: WpViewport,
    scale: Scale,
    mapped: bool,
    size: (i32, i32),
    /// Whether the island is on the same monitor.
    below: bool,
    /// Part that lets input through, in pixels of the island.
    hole: Rect,
    /// What is drawn on it.
    line: Line,
    /// Where that takes input, for the compositor.
    reach: Rect,
}

impl Strip {
    /// Notice the pointer at the edge of a screen and on the line. Anywhere else,
    /// this would be in the way of what is below it.
    fn notice(&self, compositor: &CompositorState, wide: i32) -> Result<()> {
        let region = Region::new(compositor)?;
        region.add(0, 0, wide, 2);
        region.add(self.reach.x, self.reach.y, self.reach.w, self.reach.h);
        self.layer.wl_surface().set_input_region(Some(region.wl_region()));
        Ok(())
    }
}

impl Drop for Strip {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

struct Island {
    layer: LayerSurface,
    viewport: WpViewport,
    monitor: String,
    scale: Scale,
    /// Size for the compositor.
    size: (i32, i32),
    configured: bool,
    /// When the frame callback we are waiting for was requested.
    waiting: Option<Instant>,
    /// How long to wait after that callback, and until when this is.
    pause: Duration,
    paused: Option<Instant>,
    keyboard: bool,
    input: Rect,
    painted: Rect,
    /// What the part around the box looks like.
    around: Option<Around>,
    /// It has been on screen, so the line below can go.
    drawn: bool,
}

impl Drop for Island {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

impl Island {
    /// Size in pixels.
    fn pixels(&self) -> (i32, i32) {
        (self.scale.up(self.size.0), self.scale.up(self.size.1))
    }

    fn set_keyboard(&mut self, modal: bool) {
        if self.keyboard != modal {
            self.keyboard = modal;
            self.layer.set_keyboard_interactivity(interactivity(modal));
            self.layer.commit();
        }
    }

    /// Whether the compositor wants another picture by now.
    fn is_free(&self, now: Instant) -> bool {
        self.configured
            && self.waiting.is_none_or(|since| now >= since + LOST_FRAME)
            && self.paused.is_none_or(|until| now >= until)
    }

    /// Show a new picture, with the box at some place on it.
    fn present(
        &mut self,
        buffer: &Buffer,
        paint: &Paint,
        input: Rect,
        compositor: &CompositorState,
        qh: &QueueHandle<App>,
        now: Instant,
    ) -> Result<()> {
        let surface = self.layer.wl_surface();
        if input != self.input || self.painted.is_empty() {
            let region = Region::new(compositor)?;
            let area = self.scale.around(input);
            region.add(area.x, area.y, area.w, area.h);
            surface.set_input_region(Some(region.wl_region()));
            self.input = input;
        }
        let (w, h) = self.pixels();
        let rect = paint.extent().intersect(&Rect::new(0, 0, w, h));
        // The compositor copies what is named here. Most of it is the shadow, which
        // stays the same while only the content of the box changes.
        let around = Some(paint.around());
        let still = rect == self.painted && around == self.around;
        let damage = if still { paint.rect() } else { rect.union(&self.painted) };
        self.around = around;
        surface.damage_buffer(damage.x, damage.y, damage.w, damage.h);
        self.painted = rect;
        surface.frame(qh, FrameCallbackData(surface.clone()));
        self.waiting = Some(now);
        self.drawn = true;
        buffer.attach_to(surface)?;
        self.layer.commit();
        Ok(())
    }

    /// When to draw it next, if there is a reason to.
    fn next_frame(&self, now: Instant) -> Instant {
        // The frame callback wakes us before this.
        let ready = self.paused.map_or(now, |until| until.max(now));
        self.waiting.map_or(ready, |since| since + LOST_FRAME)
    }
}

/// The workspaces of another monitor, next to those on the island. It trades
/// places with the island when the focus goes there.
struct Twin {
    island: Island,
    scene: Scene,
    motion: Motion,
    dirty: bool,
    /// It shrinks back into the line.
    leaving: bool,
}

impl Twin {
    /// Whether the line has taken its place.
    fn is_over(&self) -> bool {
        self.leaving && !self.dirty && self.motion.settled()
    }
}

/// The pointer, while it is on the island.
struct Mouse {
    at: (f64, f64),
    /// Where it came to rest before it last moved.
    from: (f64, f64),
    awake: bool,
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

    config: Config,
    fonts: Fonts,
    controls: Controls,
    /// Reads the load while its slide is open.
    meter: Option<Meter>,
    /// The tab of the user on show, when to run its program again, and what came
    /// of the last time, for each of them.
    own: Option<&'static str>,
    run_at: Option<Instant>,
    runs: BTreeMap<&'static str, Run>,
    model: Model,
    /// The notifications that are written down in this file, for the next start.
    kept: Vec<Note>,
    keeps_from: Instant,
    inbox: PathBuf,
    ui: Ui,
    clips: Clips,

    screens: Vec<Screen>,
    /// Catch clicks next to an open launcher or panel, one per monitor.
    scrims: Vec<Strip>,
    /// Where the pointer came to the edge of the screen.
    edge_from: (f64, f64),
    /// When the volume gauge last unfolded on the bar.
    unfolded: Option<Instant>,
    twins: Vec<Twin>,
    island: Option<Island>,
    pool: SlotPool,
    clear: Buffer,

    scene: Scene,
    /// The slide with the same gauges as in it.
    gauges: Slide,
    shown: View,
    slide: Slide,
    help: Help,
    shown_at: Instant,
    /// Since when it tells its keys.
    told_at: Option<Instant>,
    /// Since when something shines.
    shines_at: Option<Instant>,
    /// How far that was in the last picture.
    shone: Option<f32>,
    /// How much of the text the last picture had. The one with all of it must
    /// not be missed when nothing else moves.
    typed: f32,
    /// The notification on screen, to notice when another takes its place.
    note: Option<u32>,
    /// When what is below the pointer last moved by itself.
    moved_at: Instant,
    motion: Motion,
    dirty: bool,
    typed_at: Instant,
    started: Instant,

    keyboard: Option<wl_keyboard::WlKeyboard>,
    repeat: Repeat,
    pointer: Option<ThemedPointer>,
    modifiers: Modifiers,
    /// Number of the keyboard layout.
    layout: usize,
    /// Whether each layout has the letters from a to z.
    latin: Vec<bool>,
    mouse: Option<Mouse>,
    /// The slider being dragged.
    drag: Option<(Drag, Action)>,
    gesture: Option<Gesture>,
    /// What the pointer rests on.
    hover: Option<Hit>,
    cursor: CursorIcon,
    /// Nobody has used isle here before.
    new: bool,
    /// When it last looked for a newer version.
    looked: i64,
    /// When the line comes back, while it stays out of a screenshot.
    line_back: Option<Instant>,
    exit: bool,
}

/// Run the island. What is wrong with the settings is shown once it is up.
/// `again` is after a crash.
pub fn run(config: Config, problems: &[Problem], again: bool) -> Result<()> {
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
    let fonts = Fonts::new(config.font(), &config.icon_font, config.font_size);
    let now = ZonedDateTime::now();
    let mut model = Model::new(now.datetime(), now.timestamp().as_second());
    let inbox = ipc::path()?.with_extension("inbox");
    model.notes = notes::load(&inbox);
    model.notes.retain(|note| !update::is_old_news(note));
    if again {
        // In case one of them was the reason.
        let _ = std::fs::remove_file(&inbox);
    }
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
        motion: Motion::closed(&Line::default(), started),
        fonts,
        controls: Controls::start(tx, &config, &model.notes)?,
        meter: None,
        own: None,
        run_at: None,
        runs: BTreeMap::new(),
        kept: if again { Vec::new() } else { model.notes.clone() },
        keeps_from: if again { started + PROVEN } else { started },
        inbox,
        model,
        ui: Ui::new(Launcher::new(History::load(history_path()))),
        clips: Clips::default(),
        config,
        screens: Vec::new(),
        scrims: Vec::new(),
        edge_from: (0.0, 0.0),
        unfolded: None,
        twins: Vec::new(),
        island: None,
        pool,
        clear,
        scene: Scene::default(),
        gauges: Slide::Sound,
        shown: View::Hidden,
        slide: Slide::Time,
        help: Help::Anywhere,
        shown_at: started,
        told_at: None,
        shines_at: None,
        shone: None,
        typed: 1.0,
        note: None,
        moved_at: started,
        dirty: false,
        typed_at: started,
        started,
        keyboard: None,
        repeat: Repeat::default(),
        pointer: None,
        modifiers: Modifiers::default(),
        layout: 0,
        latin: Vec::new(),
        mouse: None,
        drag: None,
        gesture: None,
        hover: None,
        cursor: CursorIcon::Default,
        line_back: None,
        new: !history_path().exists() && !welcomed_path().exists(),
        looked: 0,
        exit: false,
    };

    app.settle_ui();
    app.tell(problems);
    if again {
        app.ui.warn(Flash::Failed("isle crashed, and started again".into()));
    }

    while !app.exit {
        let now = Instant::now();
        let wake = app.next_deadline(now).into_iter().chain(app.repeat.deadline()).min();
        let wait = wake.map(|at| at.saturating_duration_since(now));
        event_loop.dispatch(wait, &mut app)?;
        if let Some(event) = app.repeat.due(Instant::now()) {
            app.key(event, true);
        }
        app.tick(Instant::now());
        app.keep_notes(Instant::now());
    }
    Ok(())
}

impl App {
    /// Go on with settings that were just saved.
    fn settle(&mut self, new: Config, now: Instant) {
        let old = std::mem::replace(&mut self.config, new);
        let new = &self.config;
        let font = (old.font(), &old.icon_font, old.font_size)
            != (new.font(), &new.icon_font, new.font_size);
        let cell = self.fonts.cell();
        if font {
            self.fonts = Fonts::new(new.font(), &new.icon_font, new.font_size);
            self.fonts.scale_to(cell.scale);
        }
        let resized = self.fonts.cell() != cell;
        if resized || (old.top, old.edge_width) != (new.top, new.edge_width) {
            // All surfaces have another size now.
            self.ui.close(now);
            self.change_view(View::Hidden, now);
            (self.island, self.scene) = (None, Scene::default());
            self.twins.clear();
            self.scrims.clear();
            self.screens.iter_mut().for_each(|s| s.edge = None);
            self.sync_edges();
        }
        for edge in self.screens.iter_mut().filter_map(|s| s.edge.as_mut()) {
            // The same, but with other colours. No line is ever equal to this one.
            edge.line = Line::none(0.0);
        }
        self.twins.iter_mut().for_each(|t| t.dirty = true);
        self.dirty = self.island.is_some();
        self.controls.settle(&self.config);
        self.settle_ui();
    }

    fn settle_ui(&mut self) {
        let Config { timer_minutes, timer_presets, idle, tabs, .. } = &self.config;
        self.ui.tabs = tabs.clone();
        self.ui.minutes = *timer_minutes;
        self.model.habits = self.config.habits();
        self.ui.presets = timer_presets.clone();
        self.ui.patience = (*idle > 0.0).then(|| Duration::from_secs_f32(*idle));
    }

    /// Show what is wrong with the settings, as soon as someone can see it.
    fn tell(&mut self, problems: &[Problem]) {
        problems.iter().for_each(|p| eprintln!("isle: {p}"));
        self.ui.take_back_failure();
        if let Some(first) = problems.first() {
            let more = problems.len() - 1;
            let more = if more > 0 { format!(" (+{more})") } else { String::new() };
            self.ui.warn(Flash::Failed(format!("{first}{more}")));
        }
    }

    /// Every hour, as most of them are too early or may be without a network.
    fn look_for_update(&mut self, now: Instant) {
        self.touch_clock(now);
        let unix = self.model.unix;
        if self.config.updates && !(self.looked..self.looked + 3600).contains(&unix) {
            self.looked = unix;
            self.controls.look_for_update(unix);
        }
    }

    /// Once is enough.
    fn welcomed(&self) -> Result<()> {
        let path = welcomed_path();
        std::fs::create_dir_all(path.parent().context("no state directory")?)?;
        Ok(std::fs::write(path, "")?)
    }

    fn event(&mut self, event: Event) {
        let now = Instant::now();
        if matches!(event, Event::Minute) {
            self.look_for_update(now);
        }
        match event {
            Event::Command(Command::Quit) => self.exit = true,
            Event::Command(Command::Radius(px)) => {
                self.config.radius = px;
                self.dirty = true;
            }
            Event::Command(Command::Border(border)) => self.config.border = Some(border),
            Event::Command(Command::Welcome) => {
                self.ui.close(now);
                self.ui.show_flash(Flash::Welcome, &self.model, now);
            }
            Event::Command(Command::Volume(by)) => {
                self.act(Action::VolumeStep(by));
                // At the end of the range nothing changes. Showing that is
                // the answer to the key.
                self.ui.show_flash(Flash::Volume, &self.model, now);
            }
            Event::Command(Command::VolumeTo(percent)) => {
                self.set_volume(percent as f32 / 100.0, now);
                self.ui.show_flash(Flash::Volume, &self.model, now);
            }
            Event::Command(Command::Light(_) | Command::LightTo(_))
                if self.model.brightness.is_none() =>
            {
                self.fail("no screen with a backlight".into(), now);
            }
            Event::Command(Command::Light(by)) => self.step_light(by, now),
            Event::Command(Command::LightTo(percent)) => {
                if let Some(light) = self.model.brightness {
                    let light = light.at(percent as f64 / 100.0);
                    self.set_light(light, now);
                    self.ui.show_flash(Flash::Brightness(light.seen()), &self.model, now);
                }
            }
            Event::Command(Command::ToggleMute) => self.act(Action::ToggleMute),
            Event::Command(Command::ToggleMic) => self.act(Action::ToggleMic),
            Event::Command(Command::StartTimer(minutes)) => {
                self.act(Action::StartTimer(minutes));
            }
            Event::Command(Command::Clear) => self.act(Action::ClearNotes),
            Event::Command(Command::ToggleDnd) => self.act(Action::ToggleDnd),
            Event::Command(Command::Dismiss) => {
                if let Some(id) = self.ui.target_note() {
                    self.act(Action::DismissNote(id));
                } else if self.ui.end_alarm(now) {
                    self.act(Action::StopTimer);
                } else if self.ui.flash() == Some(&Flash::Welcome) {
                    self.ui.dismiss(now);
                }
            }
            Event::Command(Command::Open) if self.ui.target_note().is_some() => {
                self.act(Action::OpenNote(self.ui.target_note().unwrap_or_default()));
            }
            Event::Note(note) => self.note_came(note, now),
            Event::NoteGone(id) => {
                self.take_note(id, now);
                self.rest_on_inbox(now);
            }
            Event::Failed(why) => self.fail(why, now),
            Event::Picking(on) => {
                self.line_back = Some(now + if on { PICKING } else { PICTURE });
            }
            Event::Settings(config, problems) => {
                self.settle(*config, now);
                self.tell(&problems);
            }
            Event::Command(command) => {
                self.touch_clock(now);
                self.ui.launcher.set_now(self.model.unix);
                self.ui.command(command, &self.model, now);
                if let Command::Launch(mode) = command {
                    self.scan(mode);
                }
                self.typed_at = now;
            }
            Event::Entries(mode, entries) => self.ui.launcher.set_entries(mode, entries),
            Event::Devices(_) => {
                let paths =
                    |m: &Model| m.devices.iter().map(|d| d.path.clone()).collect::<Vec<_>>();
                let before = paths(&self.model);
                self.model.apply(event);
                let after = paths(&self.model);
                if before != after {
                    self.ui.follow_device(&before, &after);
                    if self.shown == View::Panel && self.slide == Slide::System {
                        // Another one may be below the pointer now.
                        self.moved_at = now;
                        self.rest_pointer();
                    }
                }
            }
            Event::Tab(name, page) => self.tab_news(name, page, now),
            Event::Clip(clip) => {
                self.touch_clock(now);
                match clip {
                    Clip::Text(text) => self.clips.add(text, self.model.unix),
                    Clip::Other => self.clips.pass(),
                    Clip::Blank => self.clips.blank(),
                }
                if self.ui.view() == View::Launcher {
                    self.scan(Mode::Clipboard);
                }
            }
            event => {
                self.model.instant = now;
                let hypr = matches!(event, Event::Hypr(_));
                let news = matches!(event, Event::Player(_) | Event::Timer(_));
                let timed = matches!(event, Event::Timer(Some(Timer::Running(_))));
                // The first keys to know are the ones that Hyprland has.
                let greets = matches!(event, Event::Shortcuts(_)) && std::mem::take(&mut self.new);
                let active = |m: &Model| m.hypr.focused().map(|m| m.workspace.clone());
                let track = |m: &Model| m.player.as_ref().map(|p| p.id.clone());
                let (before, played) = (active(&self.model), track(&self.model));
                let monitors = if hypr { self.model.hypr.monitors.clone() } else { Vec::new() };
                if timed {
                    self.ui.end_alarm(now);
                }
                if let Some(flash) = self.model.apply(event) {
                    self.touch_clock(now);
                    self.ui.show_flash(flash, &self.model, now);
                }
                if greets {
                    self.touch_clock(now);
                    self.ui.show_flash(Flash::Welcome, &self.model, now);
                    if let Err(e) = self.welcomed() {
                        eprintln!("isle: cannot remember the welcome: {e:#}");
                    }
                }
                if self.model.seeking.is_some() && track(&self.model) != played {
                    // The song ended below the pointer. The next one has not
                    // asked for this position.
                    (self.drag, self.model.seeking) = (None, None);
                }
                if news {
                    self.drop_told(now);
                }
                if hypr {
                    if active(&self.model) != before {
                        // The pointer may also just have gone to another monitor.
                        let switched = self.model.hypr.monitors.iter().any(|m| {
                            monitors.iter().any(|o| o.name == m.name && o.workspace != m.workspace)
                        });
                        self.ui.workspace_changed(&self.model, switched, now);
                    }
                    self.sync_edges();
                }
            }
        }
    }

    // ---- Notifications ----

    fn note_came(&mut self, mut note: Note, now: Instant) {
        self.touch_clock(now);
        note.at = self.model.unix;
        let quiet = self.model.dnd == Some(true) && !note.is_critical();
        let told = self.is_told(&note);
        let id = note.id;
        if told || (note.transient && quiet) {
            self.take_note(id, now);
            return self.controls.close_note(id, Reason::Expired);
        }
        for id in self.model.add_note(note) {
            self.ui.forget_note(id, &self.model, now);
            self.controls.close_note(id, Reason::Expired);
        }
        if !quiet {
            self.ui.show_note(id, &self.model, now);
        }
        self.rest_on_inbox(now);
    }

    /// The list below the pointer may have moved.
    fn rest_on_inbox(&mut self, now: Instant) {
        if self.shown == View::Panel && self.slide == Slide::Inbox {
            self.moved_at = now;
            self.rest_pointer();
        }
    }

    fn is_told(&self, note: &Note) -> bool {
        let timer = self.config.timer.file_name().unwrap_or_default().to_string_lossy();
        self.model.is_told(note, &timer, &self.config.players)
    }

    /// An app can be faster than the news that the island gets about it.
    fn drop_told(&mut self, now: Instant) {
        let told = self.model.notes.iter().filter(|n| self.is_told(n)).map(|n| n.id);
        for id in told.collect::<Vec<_>>() {
            self.take_note(id, now);
            self.controls.close_note(id, Reason::Expired);
        }
    }

    /// Remove a notification, wherever it is.
    fn take_note(&mut self, id: u32, now: Instant) -> Option<Note> {
        self.ui.step_off(id, &self.model);
        let note = self.model.remove_note(id);
        self.ui.forget_note(id, &self.model, now);
        self.moved_at = now;
        note
    }

    fn dismiss_note(&mut self, id: u32, now: Instant) {
        if self.take_note(id, now).is_some() {
            self.controls.close_note(id, Reason::Dismissed);
        }
    }

    /// Do what a notification is about, or one of the other things it offers.
    fn open_note(&mut self, id: u32, action: Option<usize>, now: Instant) {
        let Some(note) = self.model.note(id).cloned() else { return };
        let key = match action {
            Some(at) => note.actions.get(at).map(|(key, _)| key.clone()),
            None => note.default.then(|| "default".to_owned()),
        };
        if action.is_none() && !note.opens() {
            return self.dismiss_note(id, now);
        }
        if !note.resident {
            self.take_note(id, now);
        }
        if self.ui.is_modal() {
            self.ui.close(now);
        }
        self.controls.open_note(note, key);
    }

    /// Write the notifications down, as they would be lost when isle stops.
    fn keep_notes(&mut self, now: Instant) {
        if now < self.keeps_from || self.kept == self.model.notes {
            return;
        }
        self.kept = self.model.notes.clone();
        if let Err(e) = notes::save(&self.inbox, &self.kept) {
            eprintln!("isle: cannot remember the notifications: {e}");
        }
    }

    /// What was only meant to be shown is over once it was.
    fn tidy_notes(&mut self, now: Instant) {
        for id in self.ui.take_shown() {
            if self.model.note(id).is_some_and(|n| n.transient) {
                self.take_note(id, now);
                self.controls.close_note(id, Reason::Expired);
            }
        }
    }

    fn touch_clock(&mut self, now: Instant) {
        let zoned = ZonedDateTime::now();
        self.model.now = zoned.datetime();
        self.model.agenda.set_zone(zoned.time_zone());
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

    /// The same for the keys that come later.
    fn told(&self, now: Instant) -> f32 {
        match self.told_at.filter(|_| self.config.motion) {
            Some(at) => reveal(now.saturating_duration_since(at)),
            None => 1.0,
        }
    }

    /// For how many seconds a light has been passing over something. Whoever has
    /// not looked by the end is not there.
    fn shine(&self, now: Instant) -> Option<f32> {
        let since = now.saturating_duration_since(self.shines_at.filter(|_| self.config.motion)?);
        (since < SHINES_FOR).then(|| shining(since, &self.config.colors))
    }

    fn moving(&self, now: Instant) -> bool {
        self.typed.min(self.typed_out(now)).min(self.told(now)) < 1.0 || !self.motion.settled()
    }

    /// Whether there is a cursor.
    fn is_written(&self) -> bool {
        match self.shown {
            View::Launcher => true,
            View::Panel => self.ui.slide() == Slide::Timer && self.ui.is_typing(),
            _ => false,
        }
    }

    /// When the cursor blinks next.
    fn next_blink(&self, now: Instant) -> Option<Instant> {
        let idle = now.saturating_duration_since(self.typed_at);
        let flips = idle.as_millis() / BLINK.as_millis() + 1;
        (self.is_written() && idle <= BLINKS_FOR).then(|| self.typed_at + BLINK * flips as u32)
    }

    fn cursor_on(&self, now: Instant) -> bool {
        let idle = now.saturating_duration_since(self.typed_at);
        idle > BLINKS_FOR || (idle.as_millis() / BLINK.as_millis()).is_multiple_of(2)
    }

    /// When to wake up if nothing happens until then.
    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let ui = [self.ui.next_deadline(), self.model.next_deadline()].into_iter().flatten().min();
        let twins = self.twins.iter().filter(|t| t.island.configured);
        let twins = twins.filter(|t| t.dirty || t.leaving || !t.motion.settled());
        let ui = twins.map(|t| t.island.next_frame(now)).chain(ui).chain(self.line_back).min();
        let Some(island) = self.island.as_ref().filter(|i| i.configured) else {
            return ui;
        };
        // After the last picture, the surface itself has to go.
        let busy = self.dirty || self.moving(now) || self.shown == View::Hidden;
        let frame = busy.then(|| island.next_frame(now));
        let content = match self.shown {
            View::Hidden => None,
            _ if views::animates(&self.ui, &self.model) => Some(now + BEAT),
            View::Launcher => None,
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
        let shine = self.shine(now).map(|_| now + shine_step(&self.config.colors));
        [ui, frame, content, shine, self.next_blink(now), self.run_at].into_iter().flatten().min()
    }

    fn tick(&mut self, now: Instant) {
        self.touch_clock(now);
        self.tick_island(now);
        if let Err(e) = self.tick_twins(now) {
            eprintln!("isle: cannot draw on another monitor: {e:#}");
        }
        self.line_back = self.line_back.filter(|at| *at > now);
        if let Err(e) = self.draw_lines() {
            eprintln!("isle: cannot draw the workspaces: {e:#}");
        }
    }

    fn tick_island(&mut self, now: Instant) {
        self.model.settle_volume(now);
        self.model.settle_light(now);
        if let Some((_, Action::VolumeSlider)) = self.drag {
            // Holding still is part of dragging.
            self.ui.volume_changed(now);
        }
        let waits = |name| self.model.pages.get(name) == Some(&Page::Waiting);
        if self.drag.is_some() || self.own.is_some_and(waits) {
            // Nobody should have to open it again to see what came of it.
            self.ui.touch(now);
        }
        self.ui.tick(&self.model, now);
        self.tidy_notes(now);
        let view = self.ui.view();
        self.watch_load(view == View::Panel && self.ui.slide() == Slide::Load);
        self.watch_tab(now);
        if self.ui.note() != self.note {
            self.note = self.ui.note();
            if view == View::Flash && self.shown == View::Flash {
                // Another one in the same place.
                self.shown_at = now;
                self.let_go();
            }
        }
        if view == View::Hidden && self.island.is_none() {
            // They must not outlive it, as when its monitor is unplugged.
            self.scrims.clear();
            return;
        }
        match (self.ui.adjusting(), self.unfolded) {
            (true, None) => self.unfolded = Some(now),
            (false, Some(_)) => self.unfolded = None,
            _ => {}
        }
        if view != self.shown {
            self.change_view(view, now);
        }
        if view != View::Hidden {
            self.ensure_island(now);
            self.touch_clock(now);
            self.change_slide(now);
            self.change_help(now);
            let mut scene = views::scene(&self.ui, &self.model, &self.config.colors);
            scene.border = self.config.border();
            scene.style = self.config.style;
            match scene.shines() {
                true => _ = self.shines_at.get_or_insert(now),
                false => self.shines_at = None,
            }
            match scene.hints.is_empty() {
                true => self.told_at = None,
                false => _ = self.told_at.get_or_insert(now),
            }
            self.dirty |= self.shines_at.is_some_and(|_| self.shine(now) != self.shone);
            if scene != self.scene {
                // The load has nothing to do with the volume, so neither may
                // start where the other one was.
                let gauges = self.ui.gauges();
                let glides = self.drag.is_none() && gauges == self.gauges;
                let glide = if glides { self.scene.gauges().count() } else { 0 };
                let gauge_stays = glide > 0 && scene.gauges().next().is_some();
                self.gauges = gauges;
                self.motion.aim_gauges(scene.gauges(), glide, now);
                let (cell, before) =
                    (self.fonts.cell(), self.scene.frame_target(self.fonts.cell()));
                self.scene = scene;
                let frame = self.scene.frame_target(cell);
                self.motion.open(frame, self.top(), now);
                if gauge_stays && self.motion.is_whole() {
                    self.motion.ride((frame.w - before.w) as f32);
                }
                self.dirty = true;
            }
            self.update_hover();
            if self.is_written() {
                // Repaint when the cursor blinks.
                self.dirty |= self.cursor_on(now) != self.cursor_on(self.motion.stepped);
            }
        } else if let Some(monitor) = self.island.as_ref().map(|i| i.monitor.clone()) {
            // It may have changed on the way there.
            let line = self.line_on(&monitor);
            self.motion.close(&line, now);
        }
        self.sync_modal();

        let input = self.input_area();
        let Some(island) = &self.island else { return };
        // A notice that outlives the bar no longer catches clicks.
        self.dirty |= input != island.input;
        if island.is_free(now) {
            if self.dirty || self.moving(now) {
                if let Err(e) = self.draw(now) {
                    eprintln!("isle: cannot draw: {e:#}");
                }
            } else if self.shown == View::Hidden {
                // By now, the line is back below it and looks the same.
                self.island = None;
                self.scene = Scene::default();
            }
        }
        if let Err(e) = self.cut_scrim() {
            eprintln!("isle: cannot set the input area: {e:#}");
        }
    }

    /// While the main key is held, every other monitor shows its workspaces too.
    fn tick_twins(&mut self, now: Instant) -> Result<()> {
        self.twins.retain(|t| !(t.is_over() && t.island.is_free(now)));
        let here = self.island.as_ref().map(|i| i.monitor.clone());
        let wanted = here.is_some() && self.ui.is_everywhere();
        if wanted {
            for at in 0..self.screens.len() {
                let Screen { name, output, .. } = &self.screens[at];
                let there = self.twins.iter().any(|t| t.island.monitor == *name);
                // A film goes on without them.
                if there || here.as_ref() == Some(name) || self.model.hypr.fullscreen_on(name) {
                    continue;
                }
                let (output, name) = (output.clone(), name.clone());
                let (island, line) = (self.surface_on(&output, &name), self.line_on(&name));
                self.twins.push(Twin {
                    island,
                    scene: Scene::default(),
                    motion: Motion::closed(&line, now),
                    dirty: true,
                    leaving: false,
                });
            }
        }

        let on: Vec<String> = self.twins.iter().map(|t| t.island.monitor.clone()).collect();
        let lines: Vec<Line> = on.iter().map(|monitor| self.line_on(monitor)).collect();
        for (twin, line) in self.twins.iter_mut().zip(&lines) {
            let (scale, size) = (twin.island.scale, twin.island.pixels());
            self.fonts.scale_to(scale.share());
            let (cell, top) = (self.fonts.cell(), scale.up(self.config.top));
            let covered = self.model.hypr.fullscreen_on(&twin.island.monitor);
            if !wanted || covered || here.as_ref() == Some(&twin.island.monitor) {
                twin.leaving = true;
                twin.island.set_keyboard(false);
                twin.motion.close(line, now);
            } else {
                let colors = &self.config.colors;
                let mut scene = views::workspaces(&twin.island.monitor, &self.model, colors);
                scene.border = self.config.border();
                scene.style = self.config.style;
                if std::mem::take(&mut twin.leaving) || scene != twin.scene {
                    twin.motion.open(scene.frame_target(cell), top, now);
                    twin.scene = scene;
                    twin.dirty = true;
                }
            }
            if !twin.island.is_free(now) || (!twin.dirty && twin.motion.settled()) {
                continue;
            }
            if !twin.island.drawn {
                // The wait for the surface is not part of the movement.
                twin.motion.stepped = now;
            }
            twin.motion.step(now, self.config.motion);
            let gauges = [0.0; GAUGES];
            let paint = Paint {
                scene: &twin.scene,
                theme: &self.config.colors,
                frame: twin.motion.frame(),
                centre: size.0 / 2,
                top: twin.motion.top.px(),
                shift: 0,
                reveal: 1.0,
                cursor_on: false,
                gauges: &gauges,
                hinted: 1.0,
                shine: None,
                hover: None,
                radius: self.config.radius,
                scale: scale.share(),
                line,
                grown: twin.motion.grown.pos / GROWN as f32,
            };
            let input = if twin.leaving {
                Rect::default()
            } else {
                input_area(twin.scene.frame_target(cell), size.0, top, cell)
            };
            let (buffer, data) =
                self.pool.create_buffer(size.0, size.1, size.0 * 4, wl_shm::Format::Argb8888)?;
            let mut canvas = Canvas::new(data, size.0, size.1);
            canvas.clear();
            paint.draw(&mut canvas, &mut self.fonts);
            twin.island.present(&buffer, &paint, input, &self.compositor, &self.qh, now)?;
            twin.dirty = false;
        }
        self.fit_fonts();
        Ok(())
    }

    /// Reading the sensors costs a little, so do it only for the slide.
    fn watch_load(&mut self, on: bool) {
        if !on {
            self.meter = None;
        } else if self.meter.is_none() {
            // What it said last time is long out of date.
            self.model.load = sources::chips();
            self.meter = Some(self.controls.watch_load());
        }
    }

    /// Run the program of a tab when it opens, and for as long as it stays.
    fn watch_tab(&mut self, now: Instant) {
        let open = match (self.ui.view(), self.ui.slide()) {
            (View::Panel, Slide::Own(name)) => Some(name),
            _ => None,
        };
        let opened = open != self.own;
        self.own = open;
        let Some(name) = open else {
            self.run_at = None;
            return;
        };
        if !opened && self.run_at.is_none_or(|at| now < at) {
            return;
        }
        self.run_at = None;
        let script = match tabs::find(&tabs_dir(), name) {
            Ok(script) => script,
            Err(trouble) => {
                self.runs.remove(name);
                self.model.pages.insert(name, Page::Failed(trouble));
                return;
            }
        };
        match tabs::plan(self.runs.get(name), &script, opened, SystemTime::now()) {
            Plan::Stay => {}
            Plan::Wait(left) => self.run_at = Some(now + left),
            Plan::Run { fresh } => {
                if fresh {
                    self.model.pages.remove(name);
                }
                self.controls.run_tab(name, script.clone());
                self.runs.insert(name, Run { script, done: None, worked: false });
            }
        }
    }

    /// The program of a tab said something, or takes a moment.
    fn tab_news(&mut self, name: &'static str, page: Page, now: Instant) {
        if page != Page::Waiting
            && let Some(run) = self.runs.get_mut(name)
        {
            (run.done, run.worked) = (Some(SystemTime::now()), matches!(page, Page::Lines(_)));
            if self.own == Some(name) {
                self.run_at = run.script.every.map(|every| now + every);
            }
        }
        self.model.apply(Event::Tab(name, page));
    }

    fn change_slide(&mut self, now: Instant) {
        let slide = self.ui.slide();
        if slide == self.slide {
            return;
        }
        if self.shown == View::Panel && self.scene.dots.is_some() {
            if self.slide == Slide::Inbox {
                self.model.notes.iter_mut().for_each(|n| n.seen = true);
            }
            self.push(self.ui.is_after(slide, self.slide), now);
        }
        self.slide = slide;
    }

    fn change_help(&mut self, now: Instant) {
        let page = self.ui.help();
        if page != self.help && self.shown == View::Help && self.shown_at != now {
            self.push(page as u8 > self.help as u8, now);
        }
        self.help = page;
    }

    /// Other content comes in from the side.
    fn push(&mut self, forward: bool, now: Instant) {
        let distance = 5.0 * self.fonts.cell().w as f32;
        self.motion.push(if forward { distance } else { -distance }, now);
        self.shown_at = now;
        self.let_go();
    }

    fn change_view(&mut self, view: View, now: Instant) {
        // To hide, it keeps the last scene while it shrinks.
        if view != View::Hidden {
            self.shown_at = now;
            self.reopen(now);
        }
        if view == View::Bar || view == View::Panel {
            self.controls.refresh_network();
        }
        if self.shown == View::Panel && self.slide == Slide::Inbox {
            // Whoever had the list open has seen it.
            self.model.notes.iter_mut().for_each(|n| n.seen = true);
        }
        self.shown = view;
        self.let_go();
        self.dirty = true;
    }

    /// The island may be on its way out, and look the same as before.
    fn reopen(&mut self, now: Instant) {
        if self.scene.cols > 0.0 {
            let frame = self.scene.frame_target(self.fonts.cell());
            self.motion.open(frame, self.top(), now);
        }
    }

    /// Forget what the pointer was doing. It has something else below it now.
    fn let_go(&mut self) {
        self.drag = None;
        self.model.seeking = None;
        self.rest_pointer();
    }

    /// Ignore the pointer until it moves on purpose.
    fn rest_pointer(&mut self) {
        if let Some(mouse) = &mut self.mouse {
            mouse.awake = false;
            mouse.from = mouse.at;
        }
    }

    // ---- Surfaces ----

    fn strip(
        &self,
        Screen { output, scale, .. }: &Screen,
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
        Strip {
            layer,
            viewport,
            scale: *scale,
            mapped: false,
            size: (0, 0),
            below: false,
            hole: Rect::default(),
            line: Line::default(),
            reach: Rect::default(),
        }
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
                let scale = screen.scale;
                let wide = scale.width(scale.up(self.config.edge_width as i32), screen.width);
                let high = scale.height(scaled(line::HEIGHT, scale.share()));
                let size = (wide as u32, high as u32);
                let edge = self.strip(screen, size, Anchor::TOP, "isle-edge");
                let _ = edge.notice(&self.compositor, size.0 as i32);
                edge
            });
            self.screens[i].edge = edge;
            if !wanted && self.mouse.is_none() {
                self.ui.edge_gone(&self.screens[i].name, Instant::now());
            }
        }
    }

    /// Show the workspaces of each monitor at its top edge, except where the
    /// island is right now.
    fn draw_lines(&mut self) -> Result<()> {
        // One takes the place of the other, without a moment of neither.
        let over = self.shown == View::Hidden && self.motion.settled() && !self.dirty;
        let island = self.island.as_ref().filter(|_| !over);
        let twins = self.twins.iter().filter(|t| !t.is_over()).map(|t| &t.island);
        let drawn = island.into_iter().chain(twins).filter(|i| i.drawn);
        let covered: Vec<&str> = drawn.map(|i| &*i.monitor).collect();
        let lined = self.has_line();
        for screen in &mut self.screens {
            let Some(edge) = screen.edge.as_mut().filter(|e| e.mapped) else { continue };
            self.fonts.scale_to(screen.scale.share());
            let covered = covered.contains(&&*screen.name);
            let line = match covered {
                true => Line::default(),
                false if !lined => Line::none(screen.scale.share()),
                false => {
                    Line::new(&self.model.hypr, &screen.name).at(self.model.clock(), &self.fonts)
                }
            };
            let (w, h) = (edge.scale.up(edge.size.0), edge.scale.up(edge.size.1));
            let reach = match covered {
                // A notice lets the pointer through to the windows.
                true if self.ui.is_ghost() && self.ui.monitor == screen.name => Rect::default(),
                // The box may be wider than the bar that came out of it, and the
                // pointer at its end must not lose both.
                true => edge.reach,
                false => edge.scale.around(line.rect(w / 2)),
            };
            if reach != edge.reach {
                edge.reach = reach;
                edge.notice(&self.compositor, edge.size.0)?;
                edge.layer.commit();
            }
            if line == edge.line {
                continue;
            }
            let (buffer, data) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
            let canvas = &mut Canvas::new(data, w, h);
            line.draw(canvas, &mut self.fonts, w, &self.config.colors);
            let surface = edge.layer.wl_surface();
            surface.damage_buffer(0, 0, w, h);
            buffer.attach_to(surface)?;
            edge.layer.commit();
            edge.line = line;
        }
        self.fit_fonts();
        Ok(())
    }

    fn ensure_island(&mut self, now: Instant) {
        if self.island.as_ref().is_some_and(|i| i.monitor == self.ui.monitor) {
            return;
        }
        self.mouse = None;
        self.scrims.clear();
        let twin = self.twins.iter().position(|t| t.island.monitor == self.ui.monitor);
        if let (Some(at), Some(island)) = (twin, &mut self.island) {
            let twin = &mut self.twins[at];
            std::mem::swap(island, &mut twin.island);
            std::mem::swap(&mut self.scene, &mut twin.scene);
            std::mem::swap(&mut self.motion, &mut twin.motion);
            (self.hover, self.dirty, twin.dirty, twin.leaving) = (None, true, true, false);
            self.fit_fonts();
            self.reopen(now);
            return;
        }
        if let Some(island) = self.island.take().filter(|i| i.drawn) {
            // What is left behind shrinks back there.
            let motion = Motion::closed(&Line::default(), now);
            self.twins.push(Twin {
                island,
                scene: std::mem::take(&mut self.scene),
                motion: std::mem::replace(&mut self.motion, motion),
                dirty: true,
                leaving: true,
            });
        }
        let screen = self.screens.iter().find(|s| s.name == self.ui.monitor);
        let Some(output) = screen.or(self.screens.first()).map(|s| s.output.clone()) else {
            self.ui.close(now);
            return;
        };
        let monitor = self.ui.monitor.clone();
        let mut island = self.surface_on(&output, &monitor);
        island.set_keyboard(self.ui.is_modal());
        let line = self.line_on(&monitor);
        self.island = Some(island);
        self.fit_fonts();
        self.scene = Scene::default();
        self.motion = Motion::closed(&line, now);
        self.shown_at = now;
        self.dirty = true;
    }

    /// Take the island away from a monitor at once.
    fn leave_monitor(&mut self, name: &str) {
        self.twins.retain(|t| t.island.monitor != name);
        if self.island.as_ref().is_some_and(|i| i.monitor == name) {
            self.ui.close(Instant::now());
            self.shown = View::Hidden;
            self.island = None;
            self.scrims.clear();
        }
    }

    fn surface_on(&mut self, output: &wl_output::WlOutput, monitor: &str) -> Island {
        let screen = self.screens.iter().find(|s| s.output == *output);
        let (scale, width) = screen.map_or((Scale::ONE, 0), |s| (s.scale, s.width));
        self.fonts.scale_to(scale.share());
        let (w, h) = size(self.fonts.cell(), scale.up(self.config.top));
        let (w, h) = (scale.width(w, width), scale.height(h));
        self.fit_fonts();
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self.viewporter.get_viewport(&surface, &self.qh, GlobalData);
        viewport.set_destination(w, h);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(NAMESPACE),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP);
        layer.set_size(w as u32, h as u32);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(interactivity(false));
        layer.commit();
        Island {
            layer,
            viewport,
            monitor: monitor.to_owned(),
            scale,
            size: (w, h),
            configured: false,
            waiting: None,
            pause: self.output_state.info(output).as_ref().map_or(Duration::ZERO, pause),
            paused: None,
            keyboard: false,
            input: Rect::default(),
            painted: Rect::default(),
            around: None,
            drawn: false,
        }
    }

    /// The scale of the monitor that the island is on.
    fn scale(&self) -> Scale {
        self.island.as_ref().map_or(Scale::ONE, |i| i.scale)
    }

    /// The fonts are for the monitor with the island, except for the moment when
    /// something is drawn on another one.
    fn fit_fonts(&mut self) {
        self.fonts.scale_to(self.scale().share());
    }

    /// Size of the surface of the island in pixels.
    fn size(&self) -> (i32, i32) {
        self.island.as_ref().map_or((0, 0), |i| i.pixels())
    }

    /// Height of the gap above the island in pixels.
    fn top(&self) -> i32 {
        self.scale().up(self.config.top)
    }

    /// Keyboard focus and the scrim follow the launcher and the panel.
    fn sync_modal(&mut self) {
        let modal = self.ui.is_modal();
        if !modal {
            self.scrims.clear();
        } else if self.scrims.is_empty() {
            // Every monitor, as the keyboard belongs to the island on all.
            let all = Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
            for screen in &self.screens {
                let mut scrim = self.strip(screen, (0, 0), all, "isle-scrim");
                scrim.below = screen.name == self.ui.monitor;
                self.scrims.push(scrim);
            }
        }
        if let Some(island) = &mut self.island {
            island.set_keyboard(modal);
        }
    }

    /// The scrim may be above the island, so it must not take input there.
    fn cut_scrim(&mut self) -> Result<()> {
        let scrim = self.scrims.iter_mut().find(|s| s.below);
        let (Some(island), Some(scrim)) = (&self.island, scrim) else {
            return Ok(());
        };
        if !scrim.mapped || scrim.hole == island.input {
            return Ok(());
        }
        let hole = island.input;
        let region = Region::new(&self.compositor)?;
        region.add(0, 0, scrim.size.0, scrim.size.1);
        let area = island.scale.around(hole);
        let left = (scrim.size.0 - island.size.0) / 2;
        region.subtract(left + area.x, area.y, area.w, area.h);
        scrim.layer.wl_surface().set_input_region(Some(region.wl_region()));
        scrim.layer.commit();
        scrim.hole = hole;
        Ok(())
    }

    fn input_area(&self) -> Rect {
        if self.shown == View::Hidden || self.ui.is_ghost() {
            return Rect::default();
        }
        let f = self.scene.frame_target(self.fonts.cell());
        input_area(f, self.size().0, self.top(), self.fonts.cell())
    }

    /// Whether there is a line at the top edge. It stays out of screenshots.
    fn has_line(&self) -> bool {
        self.config.line && self.line_back.is_none()
    }

    /// The line that the island on this monitor comes from and goes back to.
    fn line_on(&mut self, monitor: &str) -> Line {
        let screen = self.screens.iter().find(|s| s.name == monitor);
        let Some(Screen { scale, edge, .. }) = screen else { return Line::default() };
        if !self.has_line() || !edge.as_ref().is_some_and(|e| e.mapped) {
            return Line::none(scale.share());
        }
        self.fonts.scale_to(scale.share());
        let line = Line::new(&self.model.hypr, monitor).at(self.model.clock(), &self.fonts);
        self.fit_fonts();
        line
    }

    fn draw(&mut self, now: Instant) -> Result<()> {
        if self.island.as_ref().is_some_and(|i| !i.drawn) {
            // The wait for the surface is not part of the movement.
            self.motion.stepped = now;
        }
        let monitor = self.island.as_ref().map(|i| i.monitor.clone()).unwrap_or_default();
        let line = self.line_on(&monitor);
        let (w, h) = self.size();
        let input = self.input_area();
        let animate = self.config.motion;
        self.motion.step(now, animate);
        let hiding = self.shown == View::Hidden;
        let gauges = self.motion.gauges.map(|g| g.pos / 1000.0);
        let paint = Paint {
            scene: &self.scene,
            theme: &self.config.colors,
            frame: self.motion.frame(),
            centre: w / 2,
            top: self.motion.top.px(),
            shift: self.motion.shift.px(),
            reveal: self.typed_out(now),
            cursor_on: self.cursor_on(now),
            gauges: &gauges,
            hinted: self.told(now),
            shine: self.shine(now),
            hover: self.hover.as_ref().filter(|_| !hiding),
            radius: self.config.radius,
            scale: self.scale().share(),
            line: &line,
            grown: self.motion.grown.pos / GROWN as f32,
        };
        let Some(island) = &mut self.island else {
            return Ok(());
        };

        let (buffer, data) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        let mut canvas = Canvas::new(data, w, h);
        canvas.clear();
        paint.draw(&mut canvas, &mut self.fonts);

        island.present(&buffer, &paint, input, &self.compositor, &self.qh, now)?;
        self.dirty = false;
        self.shone = self.shine(now);
        self.typed = self.typed_out(now).min(self.told(now));
        Ok(())
    }

    // ---- Input ----

    fn act(&mut self, action: Action) {
        let now = Instant::now();
        match &action {
            Action::Show(slide) => self.ui.show_slide(*slide),
            Action::Help(page) => self.ui.show_help(*page),
            Action::VolumeStep(by) => {
                if let Some(audio) = &self.model.audio {
                    self.set_volume(audio.stepped(*by), now);
                }
            }
            Action::LightStep(by) => {
                if let Some(light) = self.model.brightness {
                    self.set_light(light.stepped(*by), now);
                }
            }
            Action::ToggleMute => {
                if let Some(audio) = &self.model.audio {
                    self.controls.perform(&Action::Mute(!audio.muted), false);
                    self.ui.volume_changed(now);
                }
            }
            Action::SeekStep(by) => {
                let step = Duration::from_secs(by.unsigned_abs());
                let at = self.model.position();
                self.seek(if *by > 0 { at + step } else { at.saturating_sub(step) }, now);
            }
            Action::ToggleTimer => {
                self.touch_clock(now);
                if self.ui.is_typing() || self.model.timer_left().is_none() {
                    // What was typed makes no sense yet, as `0`.
                    if let minutes @ 1.. = self.ui.chosen() {
                        self.ui.choose(minutes);
                        self.start_timer(minutes, now);
                    }
                    return;
                }
                let unix = self.model.unix;
                self.change_timer(|timer| Some(timer.toggled(unix)), now);
                self.ui.show_flash(Flash::Timer, &self.model, now);
            }
            Action::StartTimer(minutes) => self.start_timer(*minutes, now),
            Action::TimerStep(minutes) => {
                if self.model.timer == Some(Timer::Done) {
                    // Make room for the next one, whose length this is about.
                    self.change_timer(|_| None, now);
                }
                if self.ui.is_typing() || self.model.timer_left().is_none() {
                    return self.ui.step_minutes(*minutes);
                }
                let (minutes, unix) = (*minutes, self.model.unix);
                self.change_timer(|timer| Some(timer.stepped(minutes, unix)), now);
            }
            Action::ResetTimer => {
                if let Some(minutes) = self.model.timer_minutes() {
                    self.ui.choose(minutes);
                }
                self.change_timer(|_| None, now);
            }
            Action::StopTimer => {
                self.ui.end_alarm(now);
                self.change_timer(|_| None, now);
            }
            Action::Dismiss => self.ui.dismiss(now),
            Action::TurnMonth(by) => self.ui.turn_month(*by),
            Action::PickDay(day) => self.ui.pick_day(*day, &self.model),
            Action::FocusPlan(at) => self.ui.focus(PanelItem::Plan(*at)),
            Action::OpenTool => self.open_tool(now),
            Action::Pick(at) => {
                self.ui.launcher.select(*at);
                self.launch(self.modifiers.shift, now);
            }
            Action::SwitchMode(mode) => {
                self.ui.launcher.switch(*mode);
                self.scan(*mode);
            }
            Action::ToggleDevice(at) => {
                let device = self.model.devices.get_mut(*at).filter(|d| !d.busy);
                if let Some(device) = device {
                    device.busy = true;
                    let device = device.clone();
                    let on = !device.connected;
                    self.controls.connect(device, on);
                }
            }
            Action::OpenNote(id) => self.open_note(*id, None, now),
            Action::Offer(id, at) => self.open_note(*id, Some(*at), now),
            Action::FocusNote(id) => self.ui.focus(PanelItem::Note(*id)),
            Action::DismissNote(id) => self.dismiss_note(*id, now),
            Action::ClearNotes => {
                for id in self.model.notes.iter().map(|n| n.id).collect::<Vec<_>>() {
                    self.dismiss_note(id, now);
                }
            }
            system => self.controls.perform(system, self.model.dnd == Some(true)),
        }
    }

    /// Bring the list for the launcher up to date.
    fn scan(&mut self, mode: Mode) {
        match mode {
            Mode::Clipboard => {
                let entries = self.clips.entries(self.model.unix);
                self.ui.launcher.set_entries(mode, entries);
            }
            _ => self.controls.scan(mode),
        }
    }

    /// Open what is selected. An app that is open already comes to the front,
    /// unless another window of it is wanted.
    fn launch(&mut self, another: bool, now: Instant) {
        let Some(entry) = self.ui.launcher.selected().cloned() else {
            return;
        };
        if !self.ui.launcher.confirm(now) {
            return;
        }
        self.ui.close(now);
        // What was copied is nobody's business, and windows do not last.
        if !matches!(entry.target, Launch::Copy(_) | Launch::Window) {
            self.ui.launcher.record(&entry.key);
        }
        let result = match entry.target {
            Launch::Project(dir) => return self.controls.enter_project(dir),
            Launch::Hyprland(requests) => return self.controls.ask_hyprland(requests),
            Launch::Copy(text) => {
                self.clips.add(text.clone(), self.model.unix);
                self.controls.copy(text)
            }
            _ if entry.window.is_some() && !another => return self.controls.go_to(entry),
            Launch::Window => return self.controls.go_to(entry),
            _ => launch::run(&entry, &self.config),
        };
        if let Err(e) = result {
            self.fail(format!("{e:#}"), now);
        }
    }

    /// Take the selected text out of the list of what was copied.
    fn forget_clip(&mut self) {
        if self.ui.launcher.mode() == Mode::Clipboard
            && let Some(entry) = self.ui.launcher.remove()
        {
            self.clips.remove(&entry.key);
        }
    }

    /// Go on to the full tool behind the slide.
    fn open_tool(&mut self, now: Instant) {
        let open = &self.config.open;
        let players = &self.config.players;
        let line = match self.ui.slide() {
            // With several players, the one that it shows.
            Slide::Music => match &self.model.player {
                Some(player) if open.music.is_empty() || players.contains(&open.music) => {
                    &player.app
                }
                _ => &open.music,
            },
            Slide::Sound => &open.sound,
            Slide::Time | Slide::Timer => &open.time,
            Slide::System => &open.system,
            Slide::Load => &open.load,
            Slide::Own(_) => return,
            Slide::Inbox => {
                if let Some(id) = self.ui.item(&self.model).and_then(PanelItem::note) {
                    self.open_note(id, None, now);
                }
                return;
            }
        };
        if !line.trim().is_empty() {
            self.controls.open_tool(line.clone());
            self.ui.close(now);
        }
    }

    /// Start a timer, in place of any other. That is all there was to do, so
    /// the island goes back to being small.
    fn start_timer(&mut self, minutes: u32, now: Instant) {
        self.touch_clock(now);
        self.ui.end_alarm(now);
        let end = self.model.unix + minutes as i64 * 60;
        // Shown at once. If the script does not start, it goes away again.
        self.model.set_timer(None);
        self.model.set_timer(Some(Timer::Running(end)));
        self.controls.start_timer(end);
        self.ui.close(now);
        self.ui.show_flash(Flash::Timer, &self.model, now);
    }

    fn change_timer(&mut self, to: impl FnOnce(Timer) -> Option<Timer>, now: Instant) {
        match Controls::change_timer(to) {
            Ok(timer) => drop(self.model.set_timer(timer)),
            Err(e) => self.fail(format!("timer: {e:#}"), now),
        }
    }

    fn fail(&mut self, text: String, now: Instant) {
        eprintln!("isle: {text}");
        self.ui.show_flash(Flash::Failed(text), &self.model, now);
    }

    fn set_volume(&mut self, to: f32, now: Instant) {
        let Some(audio) = &self.model.audio else {
            return;
        };
        let (from, muted, sink) = (audio.volume, audio.muted, audio.sink.clone());
        if to > from && muted {
            self.controls.perform(&Action::Mute(false), false);
        }
        let (to, push) = self.model.turn_volume(to, now);
        let share = self.scale().share();
        match push {
            Push::Free => {}
            Push::Hit => {
                let by = 6.0 + 4.0 * self.model.wall.hits() as f32;
                self.motion.strain(by * share, now);
            }
            Push::Broke => self.motion.strain(14.0 * share, now),
        }
        if to != from {
            self.model.set_volume(to, now);
            self.controls.set_volume(sink, to);
        }
        self.ui.volume_changed(now);
    }

    fn set_light(&mut self, to: Light, now: Instant) {
        if self.model.brightness.is_some_and(|light| light != to) {
            self.model.set_light(to, now);
            self.controls.set_light(to.level);
        }
    }

    /// Make the screen brighter or darker with a key, and answer it also at the
    /// end of the range, where nothing changes.
    fn step_light(&mut self, by: i32, now: Instant) {
        self.act(Action::LightStep(by));
        if let Some(light) = self.model.brightness {
            self.ui.show_flash(Flash::Brightness(light.seen()), &self.model, now);
        }
    }

    fn seek(&mut self, to: Duration, now: Instant) {
        let Some(player) = &mut self.model.player else {
            return;
        };
        if player.id.is_empty() || player.length.is_zero() {
            return;
        }
        // Stop just short of the end, where some players would skip ahead.
        let to = to.min(player.length.saturating_sub(Duration::from_secs(1)));
        (player.position, player.since) = (to, now);
        self.controls.seek(player.id.clone(), to);
    }

    // ---- Pointer ----

    /// Cell size, centre and top of the box, to find what is at a position.
    fn place(&self) -> (Cell, i32, i32) {
        (self.fonts.cell(), self.size().0 / 2, self.top())
    }

    fn pointer_moved(&mut self, at: (f64, f64), now: Instant) {
        let wake = WAKE * f64::from(self.scale().share());
        let Some(mouse) = &mut self.mouse else {
            return;
        };
        mouse.at = at;
        self.ui.touch(now);
        mouse.awake |= (at.0 - mouse.from.0).hypot(at.1 - mouse.from.1) >= wake;
        let awake = mouse.awake;
        if let Some((drag, what)) = &mut self.drag {
            let to = drag.to(at.0, self.modifiers.shift);
            let what = what.clone();
            self.dragged(&what, to, now);
        } else if awake {
            self.ui.island_hover();
            self.focus_below(at);
        }
    }

    /// Focus follows the pointer, so there is only ever one highlight.
    fn focus_below(&mut self, at: (f64, f64)) {
        if !self.motion.placed() {
            return;
        }
        let (cell, centre, top) = self.place();
        match self.shown {
            View::Panel => {
                if let Some(item) = self.scene.focus_at(cell, centre, top, at) {
                    self.ui.focus(item);
                }
            }
            View::Launcher => {
                let hit = self.scene.click_at(cell, centre, top, at);
                if let Some(Action::Pick(at)) = hit.and_then(|h| h.click.as_ref()) {
                    self.ui.launcher.select(*at);
                }
            }
            _ => {}
        }
    }

    fn dragged(&mut self, what: &Action, to: f32, now: Instant) {
        match what {
            Action::VolumeSlider => self.set_volume((to * 100.0).round() / 100.0, now),
            Action::LightSlider => {
                if let Some(light) = self.model.brightness {
                    self.set_light(light.at(to.into()), now);
                }
            }
            Action::SeekSlider => {
                self.model.seeking = self.model.player.as_ref().map(|p| p.length.mul_f32(to));
            }
            _ => {}
        }
    }

    fn drop_slider(&mut self, now: Instant) {
        if let Some((_, Action::SeekSlider)) = self.drag.take()
            && let Some(to) = self.model.seeking.take()
        {
            self.seek(to, now);
        }
    }

    /// Someone clicked on the line of a monitor.
    fn open_time(&mut self, monitor: &str, now: Instant) {
        self.ui.touch(now);
        self.touch_clock(now);
        self.ui.open_time(monitor);
    }

    fn press(&mut self, button: u32, at: (f64, f64), now: Instant) {
        self.ui.touch(now);
        let (cell, centre, top) = self.place();
        if self.shown == View::Bar && button == LEFT_BUTTON && now < self.shown_at + SURPRISE {
            // The bar has only just come out of the line, which this was aimed at.
            let monitor = self.ui.monitor.clone();
            if self.line_on(&monitor).rect(centre).contains(at) {
                return self.open_time(&monitor, now);
            }
        }
        let awake = self.mouse.as_ref().is_some_and(|m| m.awake);
        let changed = self.shown_at.max(self.moved_at);
        if self.shown == View::Hidden || (!awake && now < changed + SURPRISE) {
            return;
        }
        match button {
            RIGHT_BUTTON => match self.ui.note() {
                Some(id) => self.dismiss_note(id, now),
                None => self.ui.dismiss(now),
            },
            MIDDLE_BUTTON => {
                if self.scene.scroll_at(cell, centre, top, at) == Some(Target::Volume) {
                    self.act(Action::ToggleMute);
                }
            }
            LEFT_BUTTON => {
                let Some(hit) = self.scene.click_at(cell, centre, top, at).cloned() else {
                    return;
                };
                match hit.click.clone() {
                    Some(Action::VolumeSlider)
                        if self.shown == View::Bar
                            && self.unfolded.is_none_or(|at| now < at + SURPRISE) =>
                    {
                        // Meant for the glyph that was here until just now.
                    }
                    Some(
                        what @ (Action::VolumeSlider | Action::LightSlider | Action::SeekSlider),
                    ) => {
                        let (left, width) = self.scene.extent(cell, centre, &hit);
                        let value = self.slider_value(&what);
                        let drag = Drag::new(left, width, at.0, value, self.modifiers.shift);
                        let to = drag.value();
                        // The first jump glides, the drag then sticks to the
                        // pointer.
                        self.dragged(&what, to, now);
                        self.drag = Some((drag, what));
                    }
                    Some(action) => self.act(action),
                    None => {}
                }
            }
            _ => {}
        }
    }

    fn slider_value(&self, what: &Action) -> f32 {
        match what {
            Action::VolumeSlider => self.model.audio.as_ref().map_or(0.0, |a| a.volume),
            Action::LightSlider => self.model.brightness.map_or(0.0, Light::seen),
            _ => {
                let length = self.model.player.as_ref().map_or(0.0, |p| p.length.as_secs_f32());
                self.model.position().as_secs_f32() / length.max(1.0)
            }
        }
    }

    fn scrolled(
        &mut self,
        (sideways, down): (AxisScroll, AxisScroll),
        source: Option<wl_pointer::AxisSource>,
        at: (f64, f64),
        now: Instant,
    ) {
        self.ui.touch(now);
        let wheel = !matches!(
            source,
            Some(wl_pointer::AxisSource::Finger | wl_pointer::AxisSource::Continuous)
        );
        let scroll = |a: &AxisScroll| match (a.value120, a.discrete) {
            _ if !wheel => Scroll::Touch(a.absolute),
            (0, 0) => Scroll::Touch(a.absolute),
            (0, notches) => Scroll::Wheel(notches as f64),
            (parts, _) => Scroll::Wheel(parts as f64 / 120.0),
        };
        let (sideways, down) = (scroll(&sideways), scroll(&down));
        let across = sideways.notches().abs() > down.notches().abs();
        if sideways.notches() == 0.0 && down.notches() == 0.0 {
            // The fingers were lifted. What they do next still belongs to it.
            if let Some(gesture) = &mut self.gesture {
                gesture.lift();
            }
            return;
        }
        let (cell, centre, top) = self.place();
        if !self.gesture.as_ref().is_some_and(|g| g.continues(at, now)) {
            let below = self.scene.scroll_at(cell, centre, top, at);
            let target = match self.shown {
                View::Launcher => Target::List,
                View::Panel if across => Target::Slides,
                View::Panel => below.unwrap_or(Target::Slides),
                View::Help => Target::Slides,
                View::Bar => match below {
                    Some(target) => target,
                    None => return,
                },
                View::Flash | View::Hidden | View::Workspaces => return,
            };
            self.gesture = Some(Gesture::new(target, at, now));
        }
        let Some(gesture) = &mut self.gesture else {
            return;
        };
        match gesture.target {
            Target::Volume => {
                gesture.touch(now);
                let Some(audio) = &self.model.audio else { return };
                let mut to = audio.volume + down.slider(self.modifiers.shift);
                if down.is_whole() {
                    // Whole percents, unless the wheel sends parts of a notch.
                    to = (to * 100.0).round() / 100.0;
                }
                self.set_volume(to, now);
            }
            Target::Light => {
                // Less than a notch could be less than one level, and get lost.
                let notches = -gesture.rows(down, now);
                let step = if self.modifiers.shift { 1 } else { 2 };
                if notches != 0 {
                    self.act(Action::LightStep(notches * step));
                }
            }
            Target::Timer => {
                let notches = -gesture.rows(down, now);
                let step = if self.modifiers.shift { 1 } else { 5 };
                for _ in 0..notches.abs() {
                    self.act(Action::TimerStep(notches.signum() * step));
                }
            }
            Target::Notes => {
                let rows = gesture.rows(down, now);
                if rows != 0 && self.shown == View::Panel {
                    self.ui.step_item(0, rows, &self.model);
                    self.rest_pointer();
                }
            }
            Target::Slides => {
                let way = gesture.slides(if across { sideways } else { down }, now);
                match self.shown {
                    _ if way == 0 => {}
                    View::Panel => self.ui.turn(way, &self.model),
                    View::Help => self.ui.turn_help(way),
                    _ => {}
                }
            }
            Target::List => {
                let rows = gesture.rows(down, now);
                if rows != 0 && self.shown == View::Launcher {
                    self.ui.launcher.scroll(rows);
                    // The hand moves the mouse a little while scrolling. That
                    // must not select what is below the pointer.
                    self.rest_pointer();
                }
            }
        }
    }

    /// Find what the pointer rests on, and show it.
    fn update_hover(&mut self) {
        let (cell, centre, top) = self.place();
        let resting = self.mouse.as_ref().filter(|m| m.awake && self.motion.placed());
        let hover = match &self.drag {
            Some(_) => self.hover.clone(),
            None => resting.and_then(|m| self.scene.click_at(cell, centre, top, m.at)).cloned(),
        };
        if hover != self.hover {
            self.hover = hover;
            self.dirty = true;
        }
        let cursor = if self.hover.is_some() { CursorIcon::Pointer } else { CursorIcon::Default };
        if self.mouse.is_some() && cursor != self.cursor {
            self.set_cursor(cursor);
        }
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        if let Some(pointer) = &self.pointer {
            let _ = pointer.set_cursor(&self.conn, cursor);
            self.cursor = cursor;
        }
    }

    // ---- Keyboard ----

    fn key(&mut self, event: KeyEvent, repeated: bool) {
        self.typed_at = Instant::now();
        self.ui.touch(self.typed_at);
        self.dirty = true;
        // Using the keyboard puts out the light below the pointer.
        self.rest_pointer();
        match self.shown {
            View::Launcher => self.launcher_key(event, repeated),
            View::Panel => self.panel_key(event, repeated),
            View::Help => self.help_key(event, repeated),
            _ => {}
        }
    }

    fn is_latin(&self) -> bool {
        self.latin.get(self.layout).copied().unwrap_or(true)
    }

    fn shortcut(&self, event: &KeyEvent) -> Option<char> {
        keys::shortcut(event.keysym.key_char(), event.raw_code, self.is_latin())
    }

    fn launcher_key(&mut self, event: KeyEvent, repeated: bool) {
        let shortcut = self.shortcut(&event);
        let latin = self.is_latin();
        let now = self.typed_at;
        let l = &mut self.ui.launcher;
        if self.modifiers.ctrl {
            match shortcut {
                Some('n' | 'j') => return l.step(1),
                Some('p' | 'k') => return l.step(-1),
                Some('d' | 'f') => return l.step_page(1),
                Some('b') => return l.step_page(-1),
                Some('u') => return l.clear(),
                Some('w') => return l.delete_word(),
                Some('h') => return l.backspace(),
                Some('c' | 'g' | '[') => return self.ui.close(now),
                Some('m') if !repeated => return self.launch(self.modifiers.shift, now),
                Some('x') => return self.forget_clip(),
                _ if event.keysym == Keysym::BackSpace => return l.delete_word(),
                // Ctrl may still be down from the key before.
                _ => {}
            }
        }
        match event.keysym {
            Keysym::Down => l.step(1),
            Keysym::Up => l.step(-1),
            Keysym::Page_Down => l.step_page(1),
            Keysym::Page_Up => l.step_page(-1),
            Keysym::BackSpace => l.backspace(),
            Keysym::Escape => self.ui.close(now),
            Keysym::Delete => self.forget_clip(),
            Keysym::Return | Keysym::KP_Enter if !repeated => {
                self.launch(self.modifiers.shift, now);
            }
            Keysym::Tab | Keysym::ISO_Left_Tab if !repeated => {
                let back = event.keysym == Keysym::ISO_Left_Tab;
                let mode = l.mode().turn(if back { -1 } else { 1 });
                self.act(Action::SwitchMode(mode));
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::Tab | Keysym::ISO_Left_Tab => {}
            _ if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo => {}
            _ => {
                if let Some(text) = event.utf8.filter(|t| !t.is_empty()) {
                    // Shift does not matter: matching ignores case.
                    l.insert(&text, keys::us(event.raw_code).filter(|_| !latin));
                }
            }
        }
    }

    fn panel_key(&mut self, event: KeyEvent, repeated: bool) {
        let mut typed = self.shortcut(&event);
        let key = event.keysym;
        if key == Keysym::Escape {
            return self.ui.close(self.typed_at);
        }
        if self.modifiers.alt || self.modifiers.logo {
            // Part of a shortcut, such as the one that opened the panel.
            return;
        }
        if self.modifiers.ctrl {
            // The same as in the launcher.
            typed = match typed {
                Some('n') => Some('j'),
                Some('p') => Some('k'),
                Some('c' | '[') => Some('q'),
                Some(c @ ('j' | 'k')) => Some(c),
                _ => return,
            };
        }
        // Shift makes steps small, here as on the pointer.
        let fine = self.modifiers.shift;
        let step = if fine { 1 } else { 5 };

        // There, numbers are for the minutes.
        let on_timer = self.ui.slide() == Slide::Timer;
        // Holding these keys down repeats them.
        match (typed, key) {
            (Some('j'), _) | (_, Keysym::Down) => return self.go(0, 1, repeated),
            (Some('k'), _) | (_, Keysym::Up) => return self.go(0, -1, repeated),
            (Some('h'), _) | (_, Keysym::Left) => return self.go(-1, 0, repeated),
            (Some('l'), _) | (_, Keysym::Right) => return self.go(1, 0, repeated),
            (Some(c @ ('-' | '=')), _) if on_timer => {
                return self.act(Action::TimerStep(if c == '-' { -5 } else { 5 }));
            }
            (_, Keysym::BackSpace) if on_timer => return self.ui.untype(false),
            (Some(c @ ('-' | '=')), _) => {
                self.act(Action::VolumeStep(if c == '-' { -step } else { step }));
                return self.ui.show_flash(Flash::Volume, &self.model, self.typed_at);
            }
            (Some(c @ ('[' | ']')), _) => {
                return self.step_light(if c == '[' { -step } else { step }, self.typed_at);
            }
            _ if repeated => return,
            _ => {}
        }
        // These would flip back and forth.
        let action = match (typed, key) {
            (_, Keysym::Tab) => return self.ui.turn(1, &self.model),
            (_, Keysym::ISO_Left_Tab) => return self.ui.turn(-1, &self.model),
            (Some('q'), _) => return self.ui.close(self.typed_at),
            _ if on_timer && typed.is_some_and(|c| c.is_ascii_digit()) => {
                return self.ui.type_time(typed.unwrap_or_default());
            }
            (Some(';' | ':' | '.'), _) if on_timer => return self.ui.type_time(':'),
            (Some(n @ '1'..='9'), _) => match self.ui.tabs.get(n as usize - '1' as usize) {
                Some(slide) => Action::Show(*slide),
                None => return,
            },
            (Some(' '), _) | (_, Keysym::Return | Keysym::KP_Enter) => return self.toggle(),
            (Some('n'), _) => Action::Next,
            (Some('p'), _) => Action::Previous,
            (Some('m'), _) => Action::ToggleMute,
            (Some('i'), _) => Action::ToggleMic,
            (Some('o'), _) => Action::CycleSink(1),
            (Some('d'), _) => Action::ToggleDnd,
            (Some('t'), _) if !on_timer => Action::Show(Slide::Timer),
            (Some('t'), _) => Action::ToggleTimer,
            // Only where it can be seen, as there is no way back.
            (Some('r' | 'x'), _) if on_timer && self.ui.is_typing() => {
                return self.ui.untype(true);
            }
            (Some('r' | 'x'), _) if on_timer => Action::ResetTimer,
            (Some('x'), _) if self.ui.slide() == Slide::Inbox => {
                if fine {
                    Action::ClearNotes
                } else {
                    match self.ui.item(&self.model).and_then(PanelItem::note) {
                        Some(id) => Action::DismissNote(id),
                        None => return,
                    }
                }
            }
            (Some('e'), _) => Action::OpenTool,
            _ => return,
        };
        self.act(action);
    }

    fn help_key(&mut self, event: KeyEvent, repeated: bool) {
        let typed = self.shortcut(&event);
        let now = self.typed_at;
        if event.keysym == Keysym::Escape {
            return self.ui.close(now);
        }
        if self.modifiers.ctrl && matches!(typed, Some('c' | '[')) {
            return self.ui.close(now);
        }
        let Modifiers { ctrl, alt, logo, .. } = self.modifiers;
        if repeated || ctrl || alt || logo {
            return;
        }
        match (typed, event.keysym) {
            (Some('l'), _) | (_, Keysym::Tab | Keysym::Right) => self.ui.turn_help(1),
            (Some('h'), _) | (_, Keysym::ISO_Left_Tab | Keysym::Left) => self.ui.turn_help(-1),
            (Some(n @ '1'..='3'), _) => self.ui.show_help(Help::ALL[n as usize - '1' as usize]),
            (Some('q'), _) => self.ui.close(now),
            _ => {}
        }
    }

    /// Move the slider of the slide if it has one that way, or else the focus.
    fn go(&mut self, across: i32, down: i32, repeated: bool) {
        let step = if self.modifiers.shift { 1 } else { 5 };
        match self.ui.item(&self.model) {
            Some(PanelItem::Calendar) if across != 0 => {
                if !repeated {
                    self.ui.turn_month(across);
                }
            }
            Some(PanelItem::Plan(_)) if across != 0 => self.ui.step_day(across, &self.model),
            Some(PanelItem::Timer) if down != 0 => self.act(Action::TimerStep(-down)),
            Some(PanelItem::Timer) => {
                if self.ui.is_typing() || self.model.timer_left().is_none() {
                    self.ui.step_preset(across);
                } else {
                    self.act(Action::TimerStep(across * step));
                }
            }
            Some(PanelItem::Volume) if across != 0 => {
                self.act(Action::VolumeStep(across * step));
            }
            Some(PanelItem::Light) if across != 0 => self.act(Action::LightStep(across * step)),
            Some(PanelItem::Player) if across != 0 => {
                self.act(Action::SeekStep((across * step) as i64));
            }
            _ => self.ui.step_item(across, down, &self.model),
        }
    }

    fn toggle(&mut self) {
        let action = match self.ui.item(&self.model) {
            // It cannot be switched off.
            None | Some(PanelItem::Light) => return,
            // Back to today.
            Some(PanelItem::Calendar) => return self.ui.turn_month(0),
            Some(PanelItem::Timer) => Action::ToggleTimer,
            Some(PanelItem::Plan(_)) => Action::OpenTool,
            Some(PanelItem::Player) if self.model.player.is_none() => Action::OpenTool,
            Some(PanelItem::Player) => Action::PlayPause,
            Some(PanelItem::Volume) => Action::ToggleMute,
            Some(PanelItem::Output) => Action::CycleSink(1),
            Some(PanelItem::Mic) => Action::ToggleMic,
            Some(PanelItem::Layout) => Action::CycleLayout,
            Some(PanelItem::Dnd) => Action::ToggleDnd,
            Some(PanelItem::Device(at)) => Action::ToggleDevice(at),
            Some(PanelItem::Note(id)) => Action::OpenNote(id),
            Some(PanelItem::NoteAction(id, at)) => Action::Offer(id, at),
        };
        self.act(action);
    }
}

/// Take input where the box will be, up to the screen edge, so that moving down
/// from the edge never leaves the island.
fn input_area(f: Frame, width: i32, top: i32, cell: Cell) -> Rect {
    let more = cell.px(6);
    Rect::new(width / 2 - f.w / 2 - more, 0, f.w + 2 * more, top + f.h + more)
}

/// The scale of a monitor, and its width for the compositor.
fn measure(info: &OutputInfo) -> (Scale, i32) {
    (Scale::of(info), info.logical_size.map_or(0, |(w, _)| w))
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
        let islands = self.twins.iter_mut().map(|t| &mut t.island).chain(&mut self.island);
        for island in islands.filter(|i| i.layer.wl_surface() == surface) {
            island.waiting = None;
            island.paused = Some(Instant::now() + island.pause);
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
        let info = self.output_state.info(&output);
        let (scale, width) = info.as_ref().map_or((Scale::ONE, 0), measure);
        let name = info.and_then(|i| i.name).unwrap_or_default();
        self.screens.push(Screen { output, name, scale, width, edge: None });
        self.sync_edges();
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some((scale, width)) = self.output_state.info(&output).as_ref().map(measure) else {
            return;
        };
        let Some(screen) = self.screens.iter_mut().find(|s| s.output == output) else { return };
        if (screen.scale, screen.width) == (scale, width) {
            return;
        }
        (screen.scale, screen.width, screen.edge) = (scale, width, None);
        let name = screen.name.clone();
        // What is there has another size now.
        self.leave_monitor(&name);
        self.sync_edges();
    }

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
        self.leave_monitor(&gone.name);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        for screen in &mut self.screens {
            screen.edge.take_if(|e| e.layer == *layer);
        }
        self.scrims.retain(|s| s.layer != *layer);
        self.twins.retain(|t| t.island.layer != *layer);
        if self.island.take_if(|i| i.layer == *layer).is_some() {
            self.ui.close(Instant::now());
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
        let mut islands = self.twins.iter_mut().map(|t| &mut t.island).chain(&mut self.island);
        if let Some(island) = islands.find(|i| i.layer == *layer) {
            island.configured = true;
            return;
        }
        let edges = self.screens.iter_mut().filter_map(|s| s.edge.as_mut());
        if let Some(strip) = edges.chain(self.scrims.iter_mut()).find(|s| s.layer == *layer) {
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
            match self.seats.get_keyboard(qh, &seat, None) {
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
                self.repeat.leave();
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
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.repeat.enter(surface);
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        // Releasing a key now goes to someone else.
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
        self.repeat.press(&event, Instant::now());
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
        self.modifiers = modifiers;
        self.layout = layout as usize;
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        self.latin = keys::latin(&keymap.as_string());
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

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let now = Instant::now();
        // The compositor counts in its own pixels.
        let on = |island: &Island, (x, y): (f64, f64)| {
            let share = f64::from(island.scale.share());
            (x * share, y * share)
        };
        for event in events {
            let is = |layer: &LayerSurface| *layer.wl_surface() == event.surface;
            let (x, y) = event.position;
            if matches!(event.kind, PointerEventKind::Enter { .. }) {
                self.set_cursor(CursorIcon::Default);
            }

            if let Some(twin) = self.twins.iter().find(|t| is(&t.island.layer)) {
                if twin.leaving || matches!(event.kind, PointerEventKind::Leave { .. }) {
                    continue;
                }
                // From here on, it is the island that the pointer is on.
                self.ui.monitor = twin.island.monitor.clone();
                self.ensure_island(now);
                self.ui.island_enter();
                let at = self.island.as_ref().map_or((x, y), |i| on(i, (x, y)));
                self.mouse = Some(Mouse { at, from: at, awake: false });
            }
            if let Some(scrim) = self.scrims.iter().find(|s| is(&s.layer)) {
                // The box can shrink away from the pointer when a slide turns.
                let near = scrim.below && now < self.shown_at + 2 * SURPRISE;
                match event.kind {
                    PointerEventKind::Press { .. } if !near => self.ui.close(now),
                    PointerEventKind::Axis { horizontal, vertical, source, .. } if scrim.below => {
                        // Same place, in the coordinates of the island.
                        let Some(island) = &self.island else { continue };
                        let left = (scrim.size.0 - island.size.0) / 2;
                        let at = on(island, (x - f64::from(left), y));
                        self.scrolled((horizontal, vertical), source, at, now);
                    }
                    _ => {}
                }
            } else if let Some(island) = self.island.as_ref().filter(|i| is(&i.layer)) {
                let at = on(island, (x, y));
                match event.kind {
                    PointerEventKind::Enter { .. } => {
                        self.ui.island_enter();
                        self.mouse = Some(Mouse { at, from: at, awake: false });
                    }
                    PointerEventKind::Leave { .. } => {
                        self.drop_slider(now);
                        self.mouse = None;
                        self.ui.island_leave(now);
                    }
                    PointerEventKind::Motion { .. } => self.pointer_moved(at, now),
                    PointerEventKind::Press { button, .. } => self.press(button, at, now),
                    PointerEventKind::Release { button: LEFT_BUTTON, .. } => self.drop_slider(now),
                    PointerEventKind::Release { .. } => {}
                    PointerEventKind::Axis { horizontal, vertical, source, .. } => {
                        self.scrolled((horizontal, vertical), source, at, now);
                    }
                }
            } else {
                let edge = |s: &&Screen| s.edge.as_ref().is_some_and(|e| is(&e.layer));
                let Some(screen) = self.screens.iter().find(edge) else { continue };
                let on_line = screen.edge.as_ref().is_some_and(|e| e.reach.contains((x, y)));
                let name = screen.name.clone();
                match event.kind {
                    PointerEventKind::Enter { .. } => {
                        self.edge_from = (x, y);
                        self.ui.edge_enter(&name, false, now);
                    }
                    PointerEventKind::Motion { .. } => {
                        let moved = (x - self.edge_from.0).abs() >= 2.0 * WAKE;
                        self.ui.edge_enter(&name, moved, now);
                    }
                    PointerEventKind::Press { button: LEFT_BUTTON, .. } if on_line => {
                        self.open_time(&name, now);
                    }
                    PointerEventKind::Leave { .. } => self.ui.edge_leave(now),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_screens_skip_pictures() {
        for rate in [0.0, 59.94, 60.0, 75.0, 119.98, 120.0] {
            assert_eq!(pause_at(rate), Duration::ZERO, "{rate}");
        }
        for (rate, turns) in [(144.0, 2.0), (165.0, 2.0), (240.0, 2.0), (360.0, 3.0)] {
            // It has to be after one turn and before the next, with some room.
            let at = pause_at(rate).as_secs_f64() * rate;
            assert!(at > turns - 0.9 && at < turns - 0.5, "{rate}: {at}");
        }
    }
}
