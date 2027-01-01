use super::*;
use crate::{
    gesture::Target,
    render::{
        cells, fit,
        scene::{BLOCK, Hit, Op},
    },
    state::{Action, Slide, Timer},
};

const GAP: f32 = 3.0;

/// Widest the bar may get, in cells.
pub const MAX: u16 = 96;

/// The one-line status bar.
pub fn scene(ui: &Ui, model: &Model, t: &Theme) -> Scene {
    // On a crowded bar the track is the first thing to give way.
    const TRACK: usize = 40;
    let s = with_track(ui, model, t, TRACK);
    match s.cols.saturating_sub(MAX) {
        0 => s,
        over => with_track(ui, model, t, TRACK.saturating_sub(over as usize)),
    }
}

/// The bar with at most `track` cells for title and artist, or neither if
/// that leaves too little to read.
fn with_track(ui: &Ui, model: &Model, t: &Theme, track: usize) -> Scene {
    let mut s = Scene { rows: 1.0, pad_y: 3, ..Scene::default() };
    let mut col = 0.0;
    // Parts of the bar, by first and last column, and the slides they open.
    let mut parts: Vec<(f32, f32, Slide)> = Vec::new();

    if let Some(p) =
        model.player.as_ref().filter(|p| p.playing && !p.title.is_empty() && track >= 8)
    {
        s.ops.push(Op::Bars { col, row: 0.0, levels: levels(model.beat, true), color: t.green });
        let title = fit(&p.title, track.min(24));
        let room = track - cells(&title);
        let mut end = s.text(col + 3.0, 0.0, title, t.bright);
        if !p.artist.is_empty() && room >= 6 {
            end = s.text(end + 1.0, 0.0, fit(&p.artist, (room - 1).min(16)), t.dim);
        }
        parts.push((col, end, Slide::Music));
        col = end + GAP;
    }

    let timer = match &model.timer {
        Some(Timer::Running(_)) => {
            Some((format!("{} {}", icons::TIMER, clock(model.timer_left().unwrap_or(0))), t.bright))
        }
        Some(Timer::Paused(left)) => Some((format!("{} {}", icons::PAUSE, clock(*left)), t.dim)),
        Some(Timer::Done) => Some((format!("{} time's up", icons::TIMER), t.clay)),
        None => None,
    };
    if let Some((text, color)) = timer {
        let end = s.text(col, 0.0, text, color);
        parts.push((col, end, Slide::Timer));
        col = end + GAP;
    }

    // Glyphs only. The numbers are one click or key away in the panel. No
    // click here changes anything, so a stray one cannot silence the sound.
    let mut gauge = None;
    if let Some(a) = &model.audio {
        let color = volume_color(a.volume, a.muted, t);
        let end = s.text(col, 0.0, volume_icon(a.volume, a.muted), color);
        parts.push((col, end, Slide::Sound));
        col = end + GAP - 1.0;
        if ui.adjusting() {
            // For a moment, the volume takes the place of the other glyphs.
            // The speaker below the pointer must not move, so neither may
            // the width of the bar.
            let mut other = Scene::default();
            let end = status(&mut other, &mut Vec::new(), col, model, t);
            let blocks = ((end - 5.0 - col + 0.2) / BLOCK).floor();
            let blocks = if blocks >= 3.0 { blocks as u16 } else { 0 };
            gauge = Some((col, blocks));
            let label = percent(a);
            // With hardly any glyphs there is only room for the number, which
            // then goes next to the speaker.
            let at = if blocks > 0 { end - cells(&label) as f32 } else { col - 1.0 };
            s.bold(at, 0.0, label, t.bright);
            parts.last_mut().unwrap().1 = end;
            col = end + 1.0;
        }
    }
    if gauge.is_none() {
        col = status(&mut s, &mut parts, col, model, t) + 1.0;
    }
    let end = s.bold(col, 0.0, model.clock(), t.bright);
    match parts.last_mut() {
        // The date and the time belong together.
        Some((_, last, Slide::Time)) if gauge.is_none() => *last = end,
        _ => parts.push((col, end, Slide::Time)),
    }
    s.cols = end as u16;

    // Neighbours meet halfway, so there are no dead spots in between.
    let last = parts.len() - 1;
    for (i, (from, to, slide)) in parts.iter().enumerate() {
        let from = if i == 0 { -1.0 } else { (parts[i - 1].1 + from) / 2.0 };
        let to = if i == last { end + 1.0 } else { (to + parts[i + 1].0) / 2.0 };
        let click = Some(Action::Show(*slide));
        s.hits.push(Hit { col: from, cols: to - from, rows: 1.0, click, ..Hit::default() });
    }
    if let (Some((col, blocks @ 1..)), Some(a)) = (gauge, &model.audio) {
        let color = gauge_color(a.muted, t);
        s.slider((col, 0.0), blocks, (a.volume, color), Some(Action::VolumeSlider));
    }
    if model.audio.is_some() {
        // Nothing else here can scroll, so there is no need to aim.
        s.scroll(-1.0, 0.0, end + 2.0, 1.0, Target::Volume);
    }
    s
}

/// The glyphs after the speaker, and the date. Returns where they end.
fn status(
    s: &mut Scene,
    parts: &mut Vec<(f32, f32, Slide)>,
    start: f32,
    model: &Model,
    t: &Theme,
) -> f32 {
    // Glyphs with their colours, and a number after some.
    let mut items: Vec<(&str, Rgb, Option<String>)> = Vec::new();
    let (mut col, mut end) = (start, start);
    let unseen = model.unseen();
    let count = (unseen > 0).then(|| unseen.to_string());
    let bell = match (model.dnd, &count) {
        (Some(true), _) => Some((icons::BELL_OFF, t.clay)),
        (_, Some(_)) => Some((icons::BELL, t.plum)),
        _ => None,
    };
    let start = match bell {
        // With something to read, the bell leads there.
        Some((bell, color)) if count.is_some() => {
            s.text(col, 0.0, bell, color);
            // The bell takes two cells, as the battery does.
            end = s.text(col + 3.0, 0.0, count.unwrap_or_default(), t.text);
            parts.push((col, end, Slide::Inbox));
            col = end + GAP - 1.0;
            col
        }
        _ => {
            items.extend(bell.map(|(bell, color)| (bell, color, None)));
            start
        }
    };
    if let Some(net) = &model.net {
        let color = if *net == Net::Offline { t.dim } else { t.blue };
        items.push((net_icon(net), color, None));
    }
    if let Some(b) = &model.battery {
        let charge = (!b.plugged).then(|| format!("{}%", b.percent));
        items.push((battery_icon(b), battery_color(b, t), charge));
    }
    let layouts = &model.hypr.layouts;
    if let Some(name) = layouts.get(model.hypr.layout).filter(|_| layouts.len() > 1) {
        items.push((name, t.text, None));
    }

    for (text, color, number) in items {
        end = s.text(col, 0.0, text, color);
        if let Some(number) = number {
            end = s.text(end + 1.0, 0.0, number, t.text);
        }
        col = end + GAP - 1.0;
    }
    if col > start {
        parts.push((start, end, Slide::System));
    }
    if col > 0.0 {
        col += 1.0;
    }
    let date = model.now.strftime("%a %d").to_string().to_lowercase();
    let end = s.text(col, 0.0, date, t.dim);
    parts.push((col, end, Slide::Time));
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::sample;

    #[test]
    fn changing_the_volume_moves_nothing() {
        let (_, still) = sample("bar").unwrap();
        for name in ["bar-vol", "bar-quiet-vol", "bar-bare-vol"] {
            let (model, ui) = sample(name).unwrap();
            let audio = model.audio.as_ref().unwrap();
            let (icon, number) = (volume_icon(audio.volume, audio.muted), percent(audio));
            let at = |s: &Scene, wanted: &str| {
                s.ops.iter().find_map(|op| match op {
                    Op::Text { col, text, .. } if text == wanted => Some(*col),
                    _ => None,
                })
            };
            let [before, after] =
                [&still, &ui].map(|ui| with_track(ui, &model, &Theme::default(), 40));
            assert_eq!((before.cols, at(&before, icon)), (after.cols, at(&after, icon)), "{name}");
            assert_eq!(at(&before, &number), None, "{name}");
            let gap = at(&after, &number).unwrap() - at(&after, icon).unwrap();
            assert_eq!(gap == 3.0, name == "bar-bare-vol", "{name}: {gap}");
        }
    }
}
