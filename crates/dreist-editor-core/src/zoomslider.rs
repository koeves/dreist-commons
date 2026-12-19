//! The zoom bar logic of the layer wave display ([re:28a1ae] ([re:bd0c5b]..)
//! and the [re:1402db] zoom): the view is (start, size) as fractions of the
//! file. Each app draws the bar itself. See the dreist-re GUI notes (Zoom
//! slider, Wave display zoom).

/// Thumb (x, width) in a track `tw` wide.
pub fn thumb(view: (f32, f32), tw: f32) -> (f32, f32) {
    (view.0 * tw, view.1 * tw)
}

/// The original's edge zone: within 2 px [re:89f320].
pub const EDGE_GRAB: f32 = 2.0;

/// The edge zone of a bar that draws 10 px discs on its thumb edges: the
/// whole disc grabs (Dreist #251; at the strip's ends half the disc lies
/// outside the control, which left the 2 px zone almost nothing).
pub const DISC_GRAB: f32 = 5.0;

/// Left press [re:89f320]: 2 left edge, 3 right edge (within 2 px),
/// 1 inside the thumb.
pub fn hit(view: (f32, f32), tw: f32, h: f32, x: f32, y: f32) -> Option<u8> {
    hit_within(view, tw, h, x, y, EDGE_GRAB)
}

/// [`hit`] with the edges grabbed within `grab` px.
pub fn hit_within(view: (f32, f32), tw: f32, h: f32, x: f32, y: f32, grab: f32) -> Option<u8> {
    let (tx, thw) = thumb(view, tw);
    if y < 0.0 || y >= h {
        None
    } else if (x - tx).abs() < grab {
        Some(2)
    } else if (x - (tx + thw)).abs() < grab {
        Some(3)
    } else if x >= tx && x < tx + thw {
        Some(1)
    } else {
        None
    }
}

/// [re:632a19] without a press: within
/// 2 px of a thumb edge the left / right cursor, else the arrow.
pub fn over_edge(view: (f32, f32), tw: f32, h: f32, x: f32, y: f32) -> bool {
    over_edge_within(view, tw, h, x, y, EDGE_GRAB)
}

/// [`over_edge`] with the edges within `grab` px.
pub fn over_edge_within(view: (f32, f32), tw: f32, h: f32, x: f32, y: f32, grab: f32) -> bool {
    let (tx, thw) = thumb(view, tw);
    y >= 0.0 && y < h && ((x - tx).abs() < grab || (x - (tx + thw)).abs() < grab)
}

/// The zone drags (centre [re:109246], left
/// [re:3ef21b], right [re:4f55d9]): the new view after moving
/// from `last` to `x` (thumb at least 20 px and `min` of the track).
pub fn drag(view: (f32, f32), tw: f32, mode: u8, last: f32, x: f32, min: f32) -> (f32, f32) {
    let (mut tx, mut thw) = thumb(view, tw);
    let min_w = min * tw;
    match mode {
        1 => tx = (tx + x - last).clamp(0.0, (tw - thw).max(0.0)),
        2 => {
            let right = tx + thw;
            let nx = x.min(right - 20.0).min(right - min_w).max(0.0);
            thw = (right - nx).max(0.0);
            tx = nx;
        }
        _ => {
            let right = x.max(tx + 20.0f32.max(min_w)).min(tw);
            thw = (right - tx).max(0.0);
        }
    }
    clamp((tx / tw.max(1.0), (thw / tw.max(1.0)).max(min)))
}

/// Keep a view inside the file.
pub fn clamp(view: (f32, f32)) -> (f32, f32) {
    let size = view.1.clamp(1e-6, 1.0);
    (view.0.clamp(0.0, 1.0 - size), size)
}

/// The view widened to reach `at` (a fraction of the file), within 0..1: a
/// marker dragged past the display's edge stays in sight.
pub fn widen((v0, vl): (f32, f32), at: f32) -> (f32, f32) {
    let at = at.clamp(0.0, 1.0);
    let (a, b) = (v0.min(at), (v0 + vl).max(at).min(1.0));
    (a, (b - a).max(vl.min(1.0 - a)))
}

/// [re:34ae9d]: size / `factor` (at least `track_w /
/// frames`), the start moving by (old − new)·`centre`.
pub fn zoom_in(view: (f32, f32), factor: f32, centre: f32, track_w: f32, frames: u32) -> (f32, f32) {
    if factor == 1.0 || factor == 0.0 || frames == 0 {
        return view;
    }
    let size = (view.1 / factor).max(track_w / frames as f32).min(1.0);
    clamp((view.0 + (view.1 - size) * centre, size))
}

/// Auto zoom (`AutoZoomGroup`, option `WaveDisplayZoomMode`): 1
/// both markers [re:338aad] (the markers ± 500 frames), 2
/// start marker [re:d6b60d] / 3 end marker [re:e23870] (1 %
/// of the file centred on the marker); `None` for mode 0.
pub fn auto_zoom(mode: i64, frames: u32, start: u32, end: u32) -> Option<(f32, f32)> {
    if !(1..=3).contains(&mode) {
        return None;
    }
    if frames < 2 {
        return Some((0.0, 1.0));
    }
    let n1 = (frames - 1) as f32;
    let v = match mode {
        1 => {
            let a = (start as i64 - 500).max(0);
            let b = (end as i64 + 500).min(frames as i64 - 1);
            let s = if start == 0 { 0.0 } else { (a as f32 - 1.0) / n1 };
            (s, (b - a) as f32 / n1)
        }
        _ => {
            let m = if mode == 2 { start } else { end };
            let half = ((frames as f32 * 0.01) as i64) / 2;
            let s = if m == 0 { 0.0 } else { ((m as i64 - half) as f32 - 1.0) / n1 };
            (s.max(0.0), 0.01)
        }
    };
    Some(clamp(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widen_reaches_the_marker() {
        assert_eq!(widen((0.2, 0.3), 0.8), (0.2, 0.6));
        assert_eq!(widen((0.5, 0.25), 0.1), (0.1, 0.65));
        assert_eq!(widen((0.5, 0.5), 1.5), (0.5, 0.5));
    }

    #[test]
    fn zooms() {
        assert_eq!(zoom_in((0.0, 1.0), 2.0, 0.5, 100.0, 1000), (0.25, 0.5));
        let (s, z) = auto_zoom(1, 10001, 1000, 2000).unwrap();
        assert!((s - 0.0499).abs() < 1e-3 && (z - 0.2).abs() < 1e-3, "{s} {z}");
        assert_eq!(auto_zoom(2, 10001, 0, 2000), Some((0.0, 0.01)));
        assert_eq!(auto_zoom(0, 10001, 0, 2000), None);
        assert_eq!(drag((0.0, 0.5), 100.0, 1, 10.0, 30.0, 0.0), (0.2, 0.5));
    }

    /// Dreist #251: at full view the disc on the right end grabs 4 px in;
    /// the original's 2 px zone does not.
    #[test]
    fn disc_edges_grab_the_whole_disc() {
        assert_eq!(hit((0.0, 1.0), 100.0, 20.0, 96.0, 10.0), Some(1));
        assert_eq!(hit_within((0.0, 1.0), 100.0, 20.0, 96.0, 10.0, DISC_GRAB), Some(3));
        assert_eq!(hit_within((0.0, 1.0), 100.0, 20.0, 4.0, 10.0, DISC_GRAB), Some(2));
        assert_eq!(hit_within((0.0, 1.0), 100.0, 20.0, 50.0, 10.0, DISC_GRAB), Some(1));
        assert!(over_edge_within((0.25, 0.5), 100.0, 20.0, 29.0, 10.0, DISC_GRAB) && !over_edge((0.25, 0.5), 100.0, 20.0, 29.0, 10.0));
    }
}
