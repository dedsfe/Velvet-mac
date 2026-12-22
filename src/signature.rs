//! The "Velvet" signature: hand-placed points, smoothed into curves, drawn like a
//! fast marker stroke. The same shape is the launch animation and the titlebar logo.

use gpui::{point, px, Bounds, Hsla, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, Window};
use lyon::tessellation::{LineCap, LineJoin};

/// Strokes in a 300 x 100 box (y down), before the slant.
const STROKES: &[&[(f32, f32)]] = &[
    // Lead-in swash that rises into the V.
    &[
        (2.0, 66.0), (20.0, 50.0), (42.0, 30.0), (60.0, 15.0), (66.0, 36.0), (73.0, 60.0),
        (80.0, 84.0), (92.0, 58.0), (105.0, 30.0), (121.0, 3.0),
    ],
    // "elvet", one quick connected run.
    &[
        (112.0, 70.0), (126.0, 64.0), (133.0, 55.0), (127.0, 49.0), (118.0, 57.0), (120.0, 72.0),
        (133.0, 79.0), (146.0, 71.0), (154.0, 50.0), (161.0, 26.0), (164.0, 9.0), (158.0, 12.0),
        (153.0, 40.0), (155.0, 69.0), (162.0, 80.0), (171.0, 70.0), (176.0, 55.0), (181.0, 72.0),
        (186.0, 81.0), (192.0, 63.0), (199.0, 50.0), (203.0, 64.0), (215.0, 60.0), (220.0, 52.0),
        (214.0, 48.0), (206.0, 56.0), (208.0, 71.0), (220.0, 79.0), (234.0, 70.0), (241.0, 52.0),
        (247.0, 24.0), (243.0, 44.0), (241.0, 66.0), (246.0, 80.0), (259.0, 75.0),
    ],
    // The long t-cross flourish.
    &[(222.0, 42.0), (252.0, 35.0), (300.0, 22.0)],
];

const SLANT: f32 = 0.16;

/// Catmull-Rom through the points, sampled densely, so the line reads hand-drawn.
fn smooth(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let p: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x + (100.0 - y) * SLANT, y)).collect();
    if p.len() < 3 {
        return p;
    }
    let mut out = Vec::new();
    for i in 0..p.len() - 1 {
        let p0 = p[i.saturating_sub(1)];
        let p1 = p[i];
        let p2 = p[i + 1];
        let p3 = p[(i + 2).min(p.len() - 1)];
        for s in 0..8 {
            let t = s as f32 / 8.0;
            let t2 = t * t;
            let t3 = t2 * t;
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * ((2.0 * b) + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push((f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    out.push(*p.last().unwrap());
    out
}

pub struct Signature {
    strokes: Vec<Vec<(f32, f32)>>,
    total: f32,
}

impl Signature {
    pub fn new() -> Self {
        let strokes: Vec<Vec<(f32, f32)>> = STROKES.iter().map(|s| smooth(s)).collect();
        let total = strokes.iter().map(|s| length(s)).sum();
        Self { strokes, total }
    }

    /// Paints the first `progress` (0..1) of the signature, fitted into `bounds`.
    pub fn paint(&self, bounds: Bounds<Pixels>, progress: f32, width: Pixels, color: Hsla, window: &mut Window) {
        let box_w = 300.0 + 100.0 * SLANT;
        let scale = (f32::from(bounds.size.width) / box_w).min(f32::from(bounds.size.height) / 100.0);
        let ox = f32::from(bounds.origin.x) + (f32::from(bounds.size.width) - box_w * scale) / 2.0;
        let oy = f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - 100.0 * scale) / 2.0;
        let at = |(x, y): (f32, f32)| -> Point<Pixels> { point(px(ox + x * scale), px(oy + y * scale)) };

        let mut budget = self.total * progress.clamp(0.0, 1.0);
        for stroke in &self.strokes {
            if budget <= 0.0 {
                break;
            }
            let mut builder = PathBuilder::stroke(width).with_style(PathStyle::Stroke(
                StrokeOptions::default()
                    .with_line_width(f32::from(width))
                    .with_line_cap(LineCap::Round)
                    .with_line_join(LineJoin::Round),
            ));
            builder.move_to(at(stroke[0]));
            let mut drawn = false;
            for w in stroke.windows(2) {
                let seg = dist(w[0], w[1]);
                if budget >= seg {
                    builder.line_to(at(w[1]));
                    budget -= seg;
                    drawn = true;
                } else {
                    let t = budget / seg;
                    builder.line_to(at((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t)));
                    budget = 0.0;
                    drawn = true;
                    break;
                }
            }
            if drawn {
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn length(s: &[(f32, f32)]) -> f32 {
    s.windows(2).map(|w| dist(w[0], w[1])).sum()
}
