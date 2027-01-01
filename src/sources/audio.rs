use std::{
    borrow::Cow,
    cell::RefCell,
    io::{Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    rc::Rc,
    sync::mpsc,
};

use anyhow::{Context as _, Result, bail};
use libpulse_binding::{
    callbacks::ListResult,
    context::{Context, FlagSet, State, introspect::SinkInfo, subscribe::InterestMaskSet},
    mainloop::{
        api::Mainloop as _,
        events::io::FlagSet as IoFlags,
        standard::{IterateResult, Mainloop},
    },
    volume::{ChannelVolumes, Volume},
};

use super::{Tx, watch};
use crate::state::{Audio, Event, Sink};

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// The volume of an output. It is not meant for the one that took over
    /// in the meantime.
    Set(String, f32),
    Mute(bool),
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

/// What the server says about an output. What it does not know is empty.
#[derive(Default)]
struct About {
    /// The device and what it is set to, or any name that someone gave it.
    description: String,
    bus: String,
    device: String,
    card: String,
    profile: String,
    port: String,
    /// The name of the screen, if it is one.
    nick: String,
}

impl About {
    fn new(sink: &SinkInfo) -> About {
        let is = |key| sink.proplist.get_str(key).unwrap_or_default();
        let text = |text: Option<&Cow<str>>| text.map(|t| t.to_string()).unwrap_or_default();
        About {
            description: text(sink.description.as_ref().or(sink.name.as_ref())),
            bus: is("device.bus"),
            device: is("device.description"),
            card: is("device.nick"),
            profile: is("device.profile.description"),
            port: text(sink.active_port.as_ref().and_then(|p| p.description.as_ref())),
            nick: is("node.nick"),
        }
    }

    /// The part that tells what it is. `Raptor Lake-P/U/H cAVS Speaker` is the
    /// speaker.
    fn short(&self) -> &str {
        let is_plug = |s: &str| ["HDMI", "DisplayPort"].iter().any(|plug| s.contains(plug));
        let screen = !is_plug(&self.nick) && self.nick != self.card && self.nick != self.device;
        // Some servers have the setting in the name of the device.
        let endings = [&*self.profile, "Analog Stereo", "Digital Stereo (IEC958)"];
        let bare =
            endings.iter().filter(|e| !e.is_empty()).find_map(|e| self.device.strip_suffix(e));
        let names: [&str; 3] = match &*self.bus {
            _ if !self.description.starts_with(&self.device) => [""; 3],
            "pci" if screen && (is_plug(&self.port) || is_plug(&self.profile)) => {
                [&self.nick, &self.port, &self.profile]
            }
            "pci" => [&self.port, &self.profile, ""],
            "usb" | "bluetooth" => [bare.unwrap_or_default().trim_end(), &self.device, ""],
            _ => [""; 3],
        };
        names.into_iter().find(|name| !name.is_empty()).unwrap_or(&self.description)
    }
}

/// What to call each output. Those with the same short name keep the long one.
fn labels(all: &[&About]) -> Vec<String> {
    let twins = |a: &About| all.iter().filter(|b| b.short() == a.short()).count() > 1;
    let label = |a: &&About| if twins(a) { &a.description } else { a.short() }.replace('_', " ");
    all.iter().map(label).collect()
}

struct Output {
    name: String,
    about: About,
    volume: ChannelVolumes,
    muted: bool,
}

/// What the server last told us, gathered over several replies.
#[derive(Default)]
struct Snapshot {
    sink: String,
    source: String,
    sinks: Vec<Output>,
    mic_muted: Option<bool>,
}

impl Snapshot {
    /// An output that was set up twice has the same name twice. The server only
    /// goes by the name, so there is no way from one to the other.
    fn add(&mut self, sink: Output) {
        if self.sinks.iter().all(|s| s.name != sink.name) {
            self.sinks.push(sink);
        }
    }

    fn default_sink(&self) -> Option<&Output> {
        self.sinks.iter().find(|s| s.name == self.sink)
    }

    fn audio(&self) -> Option<Audio> {
        let sink = self.default_sink()?;
        let labels = labels(&self.sinks.iter().map(|s| &s.about).collect::<Vec<_>>());
        let names = self.sinks.iter().map(|s| s.name.clone());
        Some(Audio {
            volume: sink.volume.max().0 as f32 / Volume::NORMAL.0 as f32,
            muted: sink.muted,
            sink: self.sink.clone(),
            sinks: names.zip(labels).map(|(name, label)| Sink { name, label }).collect(),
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
        for command in newest(inbox.try_iter()) {
            // Apply on top of current values, not ones the last command made
            // stale. Waiting for each to finish keeps a scroll wheel from
            // sending more than the server can take.
            if stale.replace(false) {
                refresh(&mut mainloop, &context, &snapshot)?;
            }
            let (done, end) = pair(false);
            if run(command, &mut context.borrow_mut(), &snapshot.borrow(), end) {
                wait(&mut mainloop, &context, &done)?;
            }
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
            let about = About::new(i);
            snap.borrow_mut().add(Output { name, about, volume: i.volume, muted: i.mute });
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

/// Volumes replace each other, so of several in a row only the last counts.
fn newest(commands: impl Iterator<Item = Command>) -> Vec<Command> {
    let mut kept: Vec<Command> = Vec::new();
    for command in commands {
        if let (Command::Set(to, _), Some(last @ Command::Set(..))) = (&command, kept.last_mut())
            && matches!(last, Command::Set(sink, _) if sink == to)
        {
            *last = command;
        } else {
            kept.push(command);
        }
    }
    kept
}

/// Ask the server for a change. Returns whether `end` will be set once it is
/// done.
fn run(command: Command, context: &mut Context, snapshot: &Snapshot, end: Shared<bool>) -> bool {
    let mut introspect = context.introspect();
    let Some(sink) = snapshot.default_sink() else {
        return false;
    };
    let done = Box::new(move |_| *end.borrow_mut() = true);
    match command {
        Command::Set(name, _) if name != sink.name => return false,
        Command::Set(_, to) => {
            // Scaling keeps the balance between channels.
            let mut volume = sink.volume;
            volume.scale(Volume((to.max(0.0) * Volume::NORMAL.0 as f32).round() as u32));
            introspect.set_sink_volume_by_name(&sink.name, &volume, Some(done));
        }
        Command::Mute(on) => {
            introspect.set_sink_mute_by_name(&sink.name, on, Some(done));
        }
        Command::ToggleMic => {
            let Some(muted) = snapshot.mic_muted else { return false };
            introspect.set_source_mute_by_name(&snapshot.source, !muted, Some(done));
        }
        Command::CycleSink(by) => {
            let len = snapshot.sinks.len() as i32;
            let at = snapshot.sinks.iter().position(|s| s.name == sink.name);
            let next = (at.unwrap_or(0) as i32 + by).rem_euclid(len) as usize;
            context.set_default_sink(&snapshot.sinks[next].name, done);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{About, ChannelVolumes, Command::*, Output, Snapshot, labels, newest};

    /// Bus, description, device, profile, port and nick.
    fn about([bus, description, device, profile, port, nick]: [&str; 6]) -> About {
        About {
            description: description.into(),
            bus: bus.into(),
            device: device.into(),
            card: "sof-hda-dsp".into(),
            profile: profile.into(),
            port: port.into(),
            nick: nick.into(),
        }
    }

    #[test]
    fn outputs_are_called_what_they_are() {
        let lake = "Raptor Lake-P/U/H cAVS";
        let speaker =
            ["pci", "Raptor Lake-P/U/H cAVS Speaker", lake, "Speaker", "Speaker", "Speaker"];
        let hdmi = "Raptor Lake-P/U/H cAVS HDMI / DisplayPort 1 Output";
        let plug = "HDMI / DisplayPort 1 Output";
        for (facts, label) in [
            (speaker, "Speaker"),
            (
                [
                    "pci",
                    "Built-in Audio Analog Stereo",
                    "Built-in Audio",
                    "Analog Stereo",
                    "Headphones",
                    "",
                ],
                "Headphones",
            ),
            (["pci", "Built-in Audio Pro", "Built-in Audio", "Pro", "", ""], "Pro"),
            (["pci", hdmi, lake, plug, plug, "DELL U2720Q"], "DELL U2720Q"),
            // Without a screen, it is called after the plug or the card.
            (["pci", hdmi, lake, plug, plug, "HDMI 0"], plug),
            (["pci", hdmi, lake, plug, plug, "sof-hda-dsp"], plug),
            (["pci", hdmi, lake, plug, plug, ""], plug),
            (
                [
                    "usb",
                    "Scarlett Solo USB Analog Stereo",
                    "Scarlett Solo USB Analog Stereo",
                    "Analog Stereo",
                    "Analog Output",
                    "Scarlett Solo USB",
                ],
                "Scarlett Solo USB",
            ),
            (
                ["usb", "Scarlett Solo USB Pro", "Scarlett Solo USB", "Pro", "", "Scarlett"],
                "Scarlett Solo USB",
            ),
            (
                [
                    "bluetooth",
                    "WH-1000XM4",
                    "WH-1000XM4",
                    "High Fidelity Playback (A2DP Sink)",
                    "Headset",
                    "",
                ],
                "WH-1000XM4",
            ),
            (["", "Simultaneous_Output", "Simultaneous_Output", "", "", ""], "Simultaneous Output"),
            // Someone gave it another name.
            (["pci", "Desk", lake, "Speaker", "Speaker", "Speaker"], "Desk"),
            (["pci", "Something", "", "", "", ""], "Something"),
        ] {
            assert_eq!(labels(&[&about(facts)]), [label], "{facts:?}");
        }
    }

    #[test]
    fn outputs_with_the_same_name_keep_the_long_one() {
        let output = |device: &str, port| {
            about(["pci", &format!("{device} {port}"), device, port, port, port])
        };
        let all = [
            output("HDA Intel", "Line Out"),
            output("Xonar_DX", "Line Out"),
            output("HDA Intel", "Speaker"),
        ];
        assert_eq!(labels(&all.each_ref()), ["HDA Intel Line Out", "Xonar DX Line Out", "Speaker"]);
    }

    #[test]
    fn an_output_that_is_there_twice_counts_once() {
        let mut all = Snapshot::default();
        for name in ["combined", "combined", "speaker", "combined"] {
            let (about, volume) = (About::default(), ChannelVolumes::default());
            all.add(Output { name: name.into(), about, volume, muted: false });
        }
        let names: Vec<&str> = all.sinks.iter().map(|s| &*s.name).collect();
        assert_eq!(names, ["combined", "speaker"]);
    }

    #[test]
    fn only_the_last_of_several_volumes_counts() {
        let set = |to| Set("a".into(), to);
        let sent = [set(0.5), set(0.4), Mute(true), set(0.3), set(0.2), set(0.1)];
        assert_eq!(newest(sent.into_iter()), [set(0.4), Mute(true), set(0.1)]);
        let other = Set("b".into(), 0.5);
        assert_eq!(newest([set(0.1), other.clone()].into_iter()), [set(0.1), other]);
        assert!(newest([].into_iter()).is_empty());
    }
}
