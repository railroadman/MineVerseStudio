//! Timeline helpers for moments (typed intervals of a video): lane layout and jumping, typed times,
//! type icon images. No UI, no DB.

use crate::db::Moment;
use anyhow::Result;

/// Colour and glyph of a newly added type (Moment Types dialog, MCP `add_moment_type`).
pub const NEW_TYPE_COLOR: [u8; 3] = [0x90, 0xa4, 0xae];
pub const NEW_TYPE_GLYPH: &str = "📌";
/// Own icon images are stored at most this big (PNG).
const ICON_SIZE: u32 = 32;

/// Own icon image as stored in the catalog: fits ICON_SIZE, PNG (keeps transparency).
pub fn type_icon_png(img: image::DynamicImage) -> Result<Vec<u8>> {
    let img = img.thumbnail(ICON_SIZE, ICON_SIZE).to_rgba8();
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut buf, image::ImageFormat::Png)?;
    Ok(buf.into_inner())
}

/// Built-in icons offered for moment types (drawn by egui's default emoji fonts, tinted with the type colour).
pub const GLYPHS: &[&str] = &[
    "😂", "😀", "😎", "😮", "😱", "😡", "😢", "😍", "👍", "👎", "👀", "💬", "⭐", "🔥", "❗", "❓", "❤", "💀", "🎵", "🎬",
    "📌", "🏆", "💡", "⚡", "💥", "🎉", "🚀", "⚠", "✔", "✖",
];

/// `[` within this many seconds after a moment's start goes to the moment before it (like "previous track").
const PREV_GRACE: f64 = 1.0;
/// `]` skips a moment starting this close after the current time (the player may stop a bit before the target).
const NEXT_GRACE: f64 = 0.5;

/// Lane (0..max) for each moment, in input order: by start time, each moment takes the first lane that is
/// free at its start; when all are busy it shares the last one.
pub fn lanes(ms: &[Moment], max: usize) -> Vec<usize> {
    let max = max.max(1);
    let mut order: Vec<usize> = (0..ms.len()).collect();
    order.sort_by(|&a, &b| ms[a].start.total_cmp(&ms[b].start).then(ms[a].end.total_cmp(&ms[b].end)));
    let mut ends: Vec<f64> = Vec::new();
    let mut out = vec![0; ms.len()];
    for i in order {
        let lane = match ends.iter().position(|e| *e <= ms[i].start) {
            Some(l) => l,
            None if ends.len() < max => {
                ends.push(f64::NEG_INFINITY);
                ends.len() - 1
            }
            None => max - 1,
        };
        ends[lane] = ends[lane].max(ms[i].end);
        out[i] = lane;
    }
    out
}

/// Moment playing at `t`; of overlapping ones the latest started.
pub fn at(ms: &[Moment], t: f64) -> Option<&Moment> {
    ms.iter().filter(|m| m.start <= t && t < m.end).max_by(|a, b| a.start.total_cmp(&b.start))
}

/// First moment starting after `t`.
pub fn next(ms: &[Moment], t: f64) -> Option<&Moment> {
    ms.iter().filter(|m| m.start > t + NEXT_GRACE).min_by(|a, b| a.start.total_cmp(&b.start))
}

/// Last moment starting before `t` (ignoring one that started just now).
pub fn prev(ms: &[Moment], t: f64) -> Option<&Moment> {
    ms.iter().filter(|m| m.start < t - PREV_GRACE).max_by(|a, b| a.start.total_cmp(&b.start))
}

/// Seconds of a typed time: "hh:mm:ss", "mm:ss" or "ss", the last part may have a fraction ("01:02.5").
pub fn parse_time(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let (last, rest) = parts.split_last()?;
    let mut t = 0.0;
    for p in rest {
        t = t * 60.0 + p.trim().parse::<u32>().ok()? as f64;
    }
    let secs: f64 = last.trim().parse().ok().filter(|x: &f64| x.is_finite() && *x >= 0.0)?;
    Some(t * 60.0 + secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: i64, start: f64, end: f64) -> Moment {
        Moment { id, start, end, ..Default::default() }
    }

    #[test]
    fn lanes_stack_overlaps_greedily() {
        // input order is not time order
        let ms = [m(1, 50.0, 60.0), m(2, 0.0, 10.0), m(3, 5.0, 20.0), m(4, 10.0, 12.0), m(5, 6.0, 7.0), m(6, 8.0, 9.0)];
        // 2 -> lane 0 (ends 10), 3 -> lane 1 (ends 20), 5 -> lane 2 (ends 7), 6 -> lane 2 (free at 8),
        // 4 -> lane 0 (free at 10), 1 -> lane 0
        assert_eq!(lanes(&ms, 3), vec![0, 0, 1, 0, 2, 2]);
        // only 2 lanes: 5 and 6 share the last one
        assert_eq!(lanes(&ms, 2), vec![0, 0, 1, 0, 1, 1]);
        assert_eq!(lanes(&ms, 0), vec![0; 6]);
        assert!(lanes(&[], 3).is_empty());
    }

    #[test]
    fn current_next_previous() {
        let ms = [m(1, 10.0, 30.0), m(2, 20.0, 25.0), m(3, 40.0, 41.0)];
        assert_eq!(at(&ms, 5.0), None);
        assert_eq!(at(&ms, 10.0).map(|m| m.id), Some(1));
        assert_eq!(at(&ms, 22.0).map(|m| m.id), Some(2)); // inner one wins
        assert_eq!(at(&ms, 30.0), None); // end is exclusive

        assert_eq!(next(&ms, 0.0).map(|m| m.id), Some(1));
        assert_eq!(next(&ms, 9.8).map(|m| m.id), Some(2)); // seek landed just before 1's start
        assert_eq!(next(&ms, 20.0).map(|m| m.id), Some(3));
        assert_eq!(next(&ms, 40.0), None);

        assert_eq!(prev(&ms, 45.0).map(|m| m.id), Some(3));
        assert_eq!(prev(&ms, 40.5).map(|m| m.id), Some(2)); // just started 3: go before it
        assert_eq!(prev(&ms, 15.0).map(|m| m.id), Some(1));
        assert_eq!(prev(&ms, 10.5), None);
    }

    #[test]
    fn parses_typed_times() {
        assert_eq!(parse_time("01:02:03"), Some(3723.0));
        assert_eq!(parse_time(" 2:05 "), Some(125.0));
        assert_eq!(parse_time("90"), Some(90.0));
        assert_eq!(parse_time("00:01.5"), Some(1.5));
        for bad in ["", "a", "1:2:3:4", "-5", "1:-2", "1.5:00", "1::2", "inf"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn icon_image_is_small_png() {
        let png = type_icon_png(image::DynamicImage::ImageRgba8(image::RgbaImage::new(300, 100))).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert!(img.width() == 32 && (10..=11).contains(&img.height()), "{}x{}", img.width(), img.height());
        assert_eq!(image::guess_format(&png).unwrap(), image::ImageFormat::Png);
    }

    #[test]
    fn glyphs_are_single_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for g in GLYPHS {
            assert_eq!(g.chars().count(), 1, "{g}");
            assert!(seen.insert(g), "{g} twice");
        }
    }
}
