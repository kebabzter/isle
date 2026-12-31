use std::{
    cell::RefCell,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::net::UnixStream,
    },
    rc::Rc,
    sync::mpsc,
};

use anyhow::{Context as _, Result, bail};
use libpulse_binding::{
    callbacks::ListResult,
    context::{Context, FlagSet, State, subscribe::InterestMaskSet},
    mainloop::{
        api::Mainloop as _,
        events::io::FlagSet as IoFlags,
        standard::{IterateResult, Mainloop},
    },
    volume::{ChannelVolumes, Volume},
};

use super::{Tx, watch};
use crate::state::{Audio, Event, Sink};

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Set(f32),
    Step(f32),
    ToggleMute,
    ToggleMic,
    CycleSink(i32),
}

pub struct Handle {
    commands: mpsc::Sender<Command>,
    /// A byte written here wakes the audio thread.
    wake: UnixStream,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
        let _ = (&self.wake).write(&[1]);
    }
}

pub fn start(tx: Tx) -> Result<Handle> {
    let (commands, inbox) = mpsc::channel();
    let (wake, woken) = UnixStream::pair()?;
    wake.set_nonblocking(true)?;
    woken.set_nonblocking(true)?;
    watch("audio", move || {
        let result = follow(&tx, &inbox, &woken);
        tx.send(Event::Audio(None))?;
        result
    });
    Ok(Handle { commands, wake })
}

/// What the server last told us, gathered over several replies.
#[derive(Default)]
struct Snapshot {
    sink: String,
    source: String,
    sinks: Vec<(Sink, ChannelVolumes, bool)>,
    mic_muted: Option<bool>,
}

impl Snapshot {
    fn default_sink(&self) -> Option<&(Sink, ChannelVolumes, bool)> {
        self.sinks.iter().find(|(s, ..)| s.name == self.sink)
    }

    fn audio(&self) -> Option<Audio> {
        let (_, volume, muted) = self.default_sink()?;
        Some(Audio {
            volume: volume.max().0 as f32 / Volume::NORMAL.0 as f32,
            muted: *muted,
            sink: self.sink.clone(),
            sinks: self.sinks.iter().map(|(s, ..)| s.clone()).collect(),
            mic_muted: self.mic_muted,
        })
    }
}

type Shared<T> = Rc<RefCell<T>>;

fn follow(tx: &Tx, inbox: &mpsc::Receiver<Command>, woken: &UnixStream) -> Result<()> {
    let mut mainloop = Mainloop::new().context("cannot create the audio loop")?;
    let context = Context::new(&mainloop, "isle").context("cannot create an audio context")?;
    let context = Rc::new(RefCell::new(context));
    // Do not start a sound server just to watch it.
    context.borrow_mut().connect(None, FlagSet::NOAUTOSPAWN, None)?;
    loop {
        iterate(&mut mainloop)?;
        match context.borrow().get_state() {
            State::Ready => break,
            State::Failed | State::Terminated => bail!("no sound server"),
            _ => {}
        }
    }

    // Callbacks only set flags. All work happens in the loop below.
    let stale = Rc::new(RefCell::new(true));
    let flag = stale.clone();
    context.borrow_mut().set_subscribe_callback(Some(Box::new(move |_, _, _| {
        *flag.borrow_mut() = true;
    })));
    let mask = InterestMaskSet::SINK | InterestMaskSet::SOURCE | InterestMaskSet::SERVER;
    context.borrow_mut().subscribe(mask, |_| {});
    let _wake = mainloop.new_io_event(
        woken.as_raw_fd(),
        IoFlags::INPUT,
        // Only here to end the blocking iteration. The bytes are read below.
        Box::new(|_, _, _| {}),
    );

    let snapshot = Rc::new(RefCell::new(Snapshot::default()));
    let mut sent = None;
    loop {
        while (&*woken).read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
        while let Ok(command) = inbox.try_recv() {
            // Apply on top of current values, not ones a held key made stale.
            if stale.replace(false) {
                refresh(&mut mainloop, &context, &snapshot)?;
            }
            run(command, &mut context.borrow_mut(), &snapshot.borrow());
            stale.replace(true);
        }
        if stale.replace(false) {
            refresh(&mut mainloop, &context, &snapshot)?;
            let audio = snapshot.borrow().audio();
            if audio != sent {
                tx.send(Event::Audio(audio.clone()))?;
                sent = audio;
            }
            continue;
        }
        iterate(&mut mainloop)?;
        if context.borrow().get_state() != State::Ready {
            bail!("lost the sound server");
        }
    }
}

fn iterate(mainloop: &mut Mainloop) -> Result<()> {
    match mainloop.iterate(true) {
        IterateResult::Success(_) => Ok(()),
        IterateResult::Quit(_) => bail!("the audio loop quit"),
        IterateResult::Err(e) => Err(e).context("the audio loop failed"),
    }
}

/// Run the loop until `done` is set by a reply.
fn wait(mainloop: &mut Mainloop, context: &Shared<Context>, done: &Shared<bool>) -> Result<()> {
    while !*done.borrow() {
        iterate(mainloop)?;
        if context.borrow().get_state() != State::Ready {
            bail!("lost the sound server");
        }
    }
    Ok(())
}

fn refresh(
    mainloop: &mut Mainloop,
    context: &Shared<Context>,
    snapshot: &Shared<Snapshot>,
) -> Result<()> {
    let introspect = context.borrow().introspect();

    let (done, end) = pair(false);
    let snap = snapshot.clone();
    let _op = introspect.get_server_info(move |info| {
        let mut snap = snap.borrow_mut();
        snap.sink = info.default_sink_name.as_deref().unwrap_or_default().to_owned();
        snap.source = info.default_source_name.as_deref().unwrap_or_default().to_owned();
        *end.borrow_mut() = true;
    });
    wait(mainloop, context, &done)?;

    let (done, end) = pair(false);
    let snap = snapshot.clone();
    snap.borrow_mut().sinks.clear();
    let _op = introspect.get_sink_info_list(move |item| match item {
        ListResult::Item(i) => {
            let name = i.name.as_deref().unwrap_or_default().to_owned();
            let label = i.description.as_deref().unwrap_or(&name).to_owned();
            snap.borrow_mut().sinks.push((Sink { name, label }, i.volume, i.mute));
        }
        ListResult::End | ListResult::Error => *end.borrow_mut() = true,
    });
    wait(mainloop, context, &done)?;

    let source = snapshot.borrow().source.clone();
    snapshot.borrow_mut().mic_muted = None;
    // Without a microphone the default source is the monitor of an output.
    if source.is_empty() || source.ends_with(".monitor") {
        return Ok(());
    }
    let (done, end) = pair(false);
    let snap = snapshot.clone();
    let _op = introspect.get_source_info_by_name(&source, move |item| match item {
        ListResult::Item(i) => snap.borrow_mut().mic_muted = Some(i.mute),
        ListResult::End | ListResult::Error => *end.borrow_mut() = true,
    });
    wait(mainloop, context, &done)
}

fn pair<T>(value: T) -> (Shared<T>, Shared<T>) {
    let a = Rc::new(RefCell::new(value));
    (a.clone(), a)
}

fn run(command: Command, context: &mut Context, snapshot: &Snapshot) {
    let mut introspect = context.introspect();
    let Some((sink, volume, muted)) = snapshot.default_sink() else { return };
    let current = volume.max().0 as f32 / Volume::NORMAL.0 as f32;
    let mut set = |to: f32| {
        // Scaling keeps the balance between channels.
        let mut volume = *volume;
        volume.scale(Volume((to * Volume::NORMAL.0 as f32).round() as u32));
        introspect.set_sink_volume_by_name(&sink.name, &volume, None);
    };
    match command {
        Command::Set(to) => set(to.clamp(0.0, 1.0)),
        Command::Step(by) => set(stepped(current, by)),
        Command::ToggleMute => {
            introspect.set_sink_mute_by_name(&sink.name, !muted, None);
        }
        Command::ToggleMic => {
            if let Some(muted) = snapshot.mic_muted {
                introspect.set_source_mute_by_name(&snapshot.source, !muted, None);
            }
        }
        Command::CycleSink(by) => {
            let len = snapshot.sinks.len() as i32;
            let at = snapshot.sinks.iter().position(|(s, ..)| s.name == sink.name);
            let next = (at.unwrap_or(0) as i32 + by).rem_euclid(len) as usize;
            context.set_default_sink(&snapshot.sinks[next].0.name, |_| {});
        }
    }
}

/// Step the volume, never above 100% but without yanking down a volume that
/// something else already set higher.
fn stepped(current: f32, by: f32) -> f32 {
    let to = current + by;
    if by > 0.0 { to.min(current.max(1.0)) } else { to.max(0.0) }
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn steps_stay_in_range() {
        assert_eq!(stepped(0.98, 0.05), 1.0);
        assert_eq!(stepped(0.03, -0.05), 0.0);
        assert_eq!(stepped(1.2, 0.05), 1.2);
        assert!((stepped(1.2, -0.05) - 1.15).abs() < 1e-6);
    }
}
