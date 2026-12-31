use std::time::Duration;

use crate::render::{Frame, text::Cell};

/// The small box the island grows out of and shrinks back into.
pub fn closed_frame(cell: Cell) -> Frame {
    Frame { w: cell.w * 16, h: cell.h + 8, inset: 4 }
}

/// How much text has been typed out some time after a view appeared.
pub fn reveal(since: Duration) -> f32 {
    ((since.as_secs_f32() - 0.03) / 0.2).clamp(0.0, 1.0)
}
