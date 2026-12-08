//! [re:030164] primitives on a tiny-skia pixmap: rectangles,
//! (partially) rounded rectangles, ellipses, arcs, lines and text.
//!
//! Angles follow the original: degrees, 0 = +x, increasing clockwise on
//! screen (y down).

use tiny_skia::{FillRule, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, Point, RadialGradient, SpreadMode, Stroke, StrokeDash, Transform};

use crate::colour::Colour;
use crate::style::{FontSpec, HAlign, VAlign};
use crate::text::Fonts;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    pub fn inset(self, d: f32) -> RectF {
        RectF { x: self.x + d, y: self.y + d, w: self.w - 2.0 * d, h: self.h - 2.0 * d }
    }

    /// [re:7cb0a3]: snap to half pixels for odd line widths.
    pub fn pixel_align(self) -> RectF {
        RectF { x: self.x.floor() + 0.5, y: self.y.floor() + 0.5, w: self.w.round(), h: self.h.round() }
    }
}

fn paint(c: Colour) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.r, c.g, c.b, c.a);
    p.anti_alias = true;
    p
}

/// A linear gradient paint from `p0` to `p1` through `stops` (offset
/// 0..1, colour); a solid paint when the gradient degenerates.
fn gradient_paint(p0: (f32, f32), p1: (f32, f32), stops: &[(f32, Colour)]) -> Paint<'static> {
    let col = |c: Colour| tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a);
    let first = stops.first().map(|s| s.1).unwrap_or(Colour::TRANSPARENT);
    let stops: Vec<GradientStop> = stops.iter().map(|(o, c)| GradientStop::new(*o, col(*c))).collect();
    let mut p = paint(first);
    if let Some(shader) = LinearGradient::new(Point::from_xy(p0.0, p0.1), Point::from_xy(p1.0, p1.1), stops, SpreadMode::Pad, Transform::identity()) {
        p.shader = shader;
    }
    p
}

/// A fill gradient: from the fill colour to `to`, top to bottom (or left
/// to right when `horizontal`) across the shape's bounds, or outwards from
/// a centre when `radial` is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub to: Colour,
    pub horizontal: bool,
    pub radial: Option<Radial>,
}

/// A radial gradient's centre (`cx`, `cy`, fractions of the shape's bounds
/// from its top left) and radii (`r`, `r0`: fractions of the bounds' width
/// across and of their height along, so it is elliptical in non-square
/// shapes): the fill colour up to `r0`, blending to the end colour at `r`
/// and beyond.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radial {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    pub r0: f32,
}

/// A radial gradient paint centred at `(cx, cy)` with radii `rx` / `ry`.
fn radial_paint(cx: f32, cy: f32, rx: f32, ry: f32, stops: &[(f32, Colour)]) -> Paint<'static> {
    let col = |c: Colour| tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a);
    let first = stops.first().map(|s| s.1).unwrap_or(Colour::TRANSPARENT);
    let stops: Vec<GradientStop> = stops.iter().map(|(o, c)| GradientStop::new(*o, col(*c))).collect();
    let mut p = paint(first);
    if rx > 0.0 && ry > 0.0 {
        let t = Transform::from_row(rx, 0.0, 0.0, ry, cx, cy);
        if let Some(shader) = RadialGradient::new(Point::from_xy(0.0, 0.0), 0.0, Point::from_xy(0.0, 0.0), 1.0, stops, SpreadMode::Pad, t) {
            p.shader = shader;
        }
    }
    p
}

/// A small deterministic hash (seeded noise for textures).
fn hash3(a: u32, b: u32, c: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// The noise value (-1..1) of `hash3(seed, a, b)`.
fn unit(seed: u32, a: u32, b: u32) -> f32 {
    (hash3(seed, a, b) & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// Draw `src` with its top left at device pixel (`x`, `y`) of `pm`. A
/// source starting left of or above the pixmap is cut there first: drawn
/// across that edge, it would also cover the column (or row) after it.
/// Composite premultiplied `src` (its corner at `at` in `dst`) over `dst`,
/// source-over, within `area` (x0, y0, x1, y1 in `dst` pixels).
pub fn blend_over(dst: &mut Pixmap, src: &Pixmap, at: (i32, i32), area: (i32, i32, i32, i32)) {
    let (x0, y0) = (area.0.max(0).max(at.0), area.1.max(0).max(at.1));
    let (x1, y1) = (area.2.min(dst.width() as i32).min(at.0 + src.width() as i32), area.3.min(dst.height() as i32).min(at.1 + src.height() as i32));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (dw, sw) = (dst.width() as usize, src.width() as usize);
    let s = src.data();
    let d = dst.data_mut();
    for y in y0..y1 {
        let sy = (y - at.1) as usize;
        let srow = &s[(sy * sw + (x0 - at.0) as usize) * 4..(sy * sw + (x1 - at.0) as usize) * 4];
        let drow = &mut d[(y as usize * dw + x0 as usize) * 4..(y as usize * dw + x1 as usize) * 4];
        // Eight pixels at a time: kept drawings are mostly runs of clear
        // or of opaque pixels, which need no arithmetic.
        let (d8, dtail) = drow.as_chunks_mut::<32>();
        let (s8, stail) = srow.as_chunks::<32>();
        for (dp, sp) in d8.iter_mut().zip(s8) {
            match alpha_run(sp) {
                AlphaRun::Clear => {}
                AlphaRun::Opaque => *dp = *sp,
                AlphaRun::Mixed => blend_pixels(dp, sp),
            }
        }
        blend_pixels(dtail, stail);
    }
}

enum AlphaRun {
    Clear,
    Opaque,
    Mixed,
}

/// Whether eight premultiplied pixels are all clear, all opaque or neither.
#[inline]
fn alpha_run(px: &[u8; 32]) -> AlphaRun {
    const ALPHA: u64 = 0xff00_0000_ff00_0000;
    let (mut any, mut all) = (0u64, ALPHA);
    for w in px.as_chunks::<8>().0 {
        let w = u64::from_le_bytes(*w);
        any |= w;
        all &= w;
    }
    if any == 0 {
        AlphaRun::Clear
    } else if all == ALPHA {
        AlphaRun::Opaque
    } else {
        AlphaRun::Mixed
    }
}

/// Source-over of premultiplied pixels, one at a time.
#[inline]
fn blend_pixels(dst: &mut [u8], src: &[u8]) {
    for (dp, sp) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
        let sa = sp[3] as u32;
        if sa == 255 {
            dp.copy_from_slice(sp);
        } else if sa != 0 {
            let inv = 255 - sa;
            for k in 0..4 {
                let v = dp[k] as u32 * inv + 128;
                dp[k] = (sp[k] as u32 + ((v + (v >> 8)) >> 8)).min(255) as u8;
            }
        }
    }
}

pub fn blit(pm: &mut Pixmap, x: i32, y: i32, src: tiny_skia::PixmapRef, paint: &tiny_skia::PixmapPaint, mask: Option<&Mask>) {
    if x >= 0 && y >= 0 {
        pm.draw_pixmap(x, y, src, paint, Transform::identity(), mask);
        return;
    }
    let (cx, cy) = ((-x).max(0) as u32, (-y).max(0) as u32);
    if cx >= src.width() || cy >= src.height() {
        return;
    }
    let (w, h) = (src.width() - cx, src.height() - cy);
    let Some(mut part) = Pixmap::new(w, h) else { return };
    let (sw, w4) = (src.width() as usize * 4, w as usize * 4);
    for row in 0..h as usize {
        let s0 = (cy as usize + row) * sw + cx as usize * 4;
        part.data_mut()[row * w4..(row + 1) * w4].copy_from_slice(&src.data()[s0..s0 + w4]);
    }
    pm.draw_pixmap(x.max(0), y.max(0), part.as_ref(), paint, Transform::identity(), mask);
}

/// Box-blur premultiplied RGBA `data` (`w` x `h`) by `r` px, three passes
/// each way (close to a gaussian).
fn box_blur(data: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let mut line = vec![0u32; w.max(h) * 4];
    let n = (2 * r + 1) as u32;
    for _ in 0..3 {
        for pass in 0..2 {
            let (len, count) = if pass == 0 { (w, h) } else { (h, w) };
            for j in 0..count {
                let idx = |i: usize| if pass == 0 { (j * w + i) * 4 } else { (i * w + j) * 4 };
                for i in 0..len {
                    let k = idx(i);
                    for ch in 0..4 {
                        line[i * 4 + ch] = data[k + ch] as u32;
                    }
                }
                let mut sum = [0u32; 4];
                // Window [i - r, i + r], zero outside.
                for i in 0..r.min(len) {
                    for ch in 0..4 {
                        sum[ch] += line[i * 4 + ch];
                    }
                }
                for i in 0..len {
                    if i + r < len {
                        for ch in 0..4 {
                            sum[ch] += line[(i + r) * 4 + ch];
                        }
                    }
                    let k = idx(i);
                    for ch in 0..4 {
                        data[k + ch] = (sum[ch] / n) as u8;
                    }
                    if i >= r {
                        for ch in 0..4 {
                            sum[ch] -= line[(i - r) * 4 + ch];
                        }
                    }
                }
            }
        }
    }
}

/// Text drawing options: extra space between letters (logical px), a
/// horizontal scale (below 1 condenses) and a slant (degrees, positive
/// leans right). The default draws plain text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFx {
    pub spacing: f32,
    pub scale_x: f32,
    pub slant: f32,
}

impl Default for TextFx {
    fn default() -> TextFx {
        TextFx { spacing: 0.0, scale_x: 1.0, slant: 0.0 }
    }
}

impl TextFx {
    /// Only letter spacing (or nothing): drawn without a transform.
    fn upright(&self) -> bool {
        (self.scale_x - 1.0).abs() < 1e-4 && self.slant.abs() < 1e-4
    }
}

/// Cubic Bézier approximation of a circular arc (centre, radii, degrees).
fn arc_to(pb: &mut PathBuilder, cx: f32, cy: f32, rx: f32, ry: f32, start: f32, sweep: f32, move_first: bool) {
    let segs = (sweep.abs() / 90.0).ceil().max(1.0) as usize;
    let step = sweep.to_radians() / segs as f32;
    let mut a0 = start.to_radians();
    let pt = |a: f32| (cx + rx * a.cos(), cy + ry * a.sin());
    let (x0, y0) = pt(a0);
    if move_first {
        pb.move_to(x0, y0);
    } else {
        pb.line_to(x0, y0);
    }
    for _ in 0..segs {
        let a1 = a0 + step;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let (x1, y1) = pt(a0);
        let (x2, y2) = pt(a1);
        pb.cubic_to(x1 - k * rx * a0.sin(), y1 + k * ry * a0.cos(), x2 + k * rx * a1.sin(), y2 - k * ry * a1.cos(), x2, y2);
        a0 = a1;
    }
}

/// [re:33681b] with per-corner flags (TL, TR, BL, BR).
pub fn rounded_rect_path(r: RectF, radius: f32, corners: [bool; 4]) -> Option<tiny_skia::Path> {
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let c = |i: usize| if corners[i] { rad } else { 0.0 };
    pb.move_to(x0 + c(0), y0);
    pb.line_to(x1 - c(1), y0);
    if c(1) > 0.0 {
        arc_to(&mut pb, x1 - c(1), y0 + c(1), c(1), c(1), 270.0, 90.0, false);
    }
    pb.line_to(x1, y1 - c(3));
    if c(3) > 0.0 {
        arc_to(&mut pb, x1 - c(3), y1 - c(3), c(3), c(3), 0.0, 90.0, false);
    }
    pb.line_to(x0 + c(2), y1);
    if c(2) > 0.0 {
        arc_to(&mut pb, x0 + c(2), y1 - c(2), c(2), c(2), 90.0, 90.0, false);
    }
    pb.line_to(x0, y0 + c(0));
    if c(0) > 0.0 {
        arc_to(&mut pb, x0 + c(0), y0 + c(0), c(0), c(0), 180.0, 90.0, false);
    }
    pb.close();
    pb.finish()
}

pub struct Painter<'a> {
    pub pm: &'a mut Pixmap,
    pub fonts: &'a mut Fonts,
    /// Translation of the current control's origin.
    pub tx: f32,
    pub ty: f32,
    /// Absolute clip rectangle.
    pub clip: (i32, i32, i32, i32),
    /// The mask of `mask_clip`, built on demand (`mask_for`).
    pub mask: Option<Mask>,
    mask_clip: Option<(i32, i32, i32, i32)>,
    pub scale: f32,
    /// Dash pattern (dash, gap) of the strokes drawn while set.
    pub dash: Option<(f32, f32)>,
    /// A recording painter ([`Painter::recording`]) hashes what it is
    /// asked to draw instead of drawing it.
    record: Option<crate::ctrl::FxHasher>,
}

/// The arguments of a recorded drawing call ([`Painter::record`]).
pub struct Key<'h>(&'h mut crate::ctrl::FxHasher);

impl Key<'_> {
    pub fn u(&mut self, v: u64) -> &mut Self {
        self.0.mix(v);
        self
    }
    pub fn f(&mut self, v: f32) -> &mut Self {
        self.u(v.to_bits() as u64)
    }
    pub fn s(&mut self, v: &str) -> &mut Self {
        self.u(v.len() as u64);
        std::hash::Hasher::write(self.0, v.as_bytes());
        self
    }
    pub fn c(&mut self, c: Colour) -> &mut Self {
        self.u(u32::from_le_bytes([c.r, c.g, c.b, c.a]) as u64)
    }
    pub fn r(&mut self, r: RectF) -> &mut Self {
        self.f(r.x).f(r.y).f(r.w).f(r.h)
    }
    pub fn path(&mut self, p: &tiny_skia::Path) -> &mut Self {
        self.u(p.len() as u64);
        for pt in p.points() {
            self.f(pt.x).f(pt.y);
        }
        for v in p.verbs() {
            self.u(*v as u64);
        }
        self
    }
    pub fn font(&mut self, f: &FontSpec) -> &mut Self {
        self.s(&f.family).f(f.size).u(f.bold as u64)
    }
    pub fn align(&mut self, h: HAlign, v: VAlign) -> &mut Self {
        self.u(h as u64).u(v as u64)
    }
    pub fn fx(&mut self, fx: TextFx) -> &mut Self {
        self.f(fx.spacing).f(fx.scale_x).f(fx.slant)
    }
}

/// Set the device pixels of the clip rectangle `(x, y, w, h)` (logical
/// units at `scale`) to `v`, the pixels the non-anti-aliased rasterizer
/// fills for it.
fn set_rect(m: &mut Mask, (x, y, w, h): (i32, i32, i32, i32), scale: f32, v: u8) {
    if w <= 0 || h <= 0 {
        return;
    }
    // Edges round half up (the rasterizer's pixel-centre rule).
    let edge = |e: f32, n: u32| (((e + 0.5).floor().max(0.0)) as u32).min(n) as usize;
    let (mw, mh) = (m.width(), m.height());
    let (x0, x1) = (edge(x as f32 * scale, mw), edge((x + w) as f32 * scale, mw));
    let (y0, y1) = (edge(y as f32 * scale, mh), edge((y + h) as f32 * scale, mh));
    let stride = mw as usize;
    let data = m.data_mut();
    for row in y0..y1 {
        data[row * stride + x0..row * stride + x1].fill(v);
    }
}

impl<'a> Painter<'a> {
    pub fn new(pm: &'a mut Pixmap, fonts: &'a mut Fonts, scale: f32) -> Painter<'a> {
        let clip = (0, 0, (pm.width() as f32 / scale) as i32, (pm.height() as f32 / scale) as i32);
        Painter { pm, fonts, tx: 0.0, ty: 0.0, clip, mask: None, mask_clip: None, scale, dash: None, record: None }
    }

    /// A painter that draws nothing: every drawing call is hashed (with the
    /// translation, clip, scale and dash it is made under), so the same
    /// calls give the same [`Painter::finish`] and different ones,
    /// almost surely, a different one. `pm` is not touched.
    pub fn recording(pm: &'a mut Pixmap, fonts: &'a mut Fonts, scale: f32) -> Painter<'a> {
        let mut p = Painter::new(pm, fonts, scale);
        p.record = Some(Default::default());
        p
    }

    /// The hash of a recording painter's calls so far.
    pub fn finish(&self) -> Option<u64> {
        self.record.as_ref().map(std::hash::Hasher::finish)
    }

    pub fn is_recording(&self) -> bool {
        self.record.is_some()
    }

    /// When recording: hash call `tag` with its arguments (`args`) and
    /// the state it is drawn in, and return true: the call draws nothing.
    pub fn record(&mut self, tag: u64, args: impl FnOnce(&mut Key)) -> bool {
        let (tx, ty, clip, scale, dash) = (self.tx, self.ty, self.clip, self.scale, self.dash);
        let Some(h) = self.record.as_mut() else { return false };
        let mut k = Key(h);
        k.u(tag).f(tx).f(ty).f(scale).u(clip.0 as u32 as u64).u(clip.1 as u32 as u64).u(clip.2 as u32 as u64).u(clip.3 as u32 as u64);
        let (d, g) = dash.unwrap_or((-1.0, -1.0));
        k.f(d).f(g);
        args(&mut k);
        true
    }

    fn transform(&self) -> Transform {
        Transform::from_translate(self.tx, self.ty).post_scale(self.scale, self.scale)
    }

    /// Restrict drawing to the absolute rectangle (intersected with the
    /// current clip); returns the previous clip state. The clip mask is
    /// only built when a draw actually crosses the clip ([`Self::need_mask`]).
    pub fn push_clip(&mut self, x: i32, y: i32, w: i32, h: i32) -> ((i32, i32, i32, i32), Option<Mask>) {
        let (cx, cy, cw, ch) = self.clip;
        let nx = x.max(cx);
        let ny = y.max(cy);
        let nr = (x + w).min(cx + cw);
        let nb = (y + h).min(cy + ch);
        let prev = self.clip;
        self.clip = (nx, ny, (nr - nx).max(0), (nb - ny).max(0));
        (prev, None)
    }

    pub fn pop_clip(&mut self, prev: ((i32, i32, i32, i32), Option<Mask>)) {
        self.clip = prev.0;
    }

    /// Whether a draw covering the device-pixel rectangle `b` needs the
    /// clip mask: not when `b` lies inside the clip (or the clip is the
    /// whole pixmap). When it does, `self.mask` holds the current clip's
    /// mask afterwards (rebuilt only when the clip changed).
    pub fn need_mask(&mut self, b: (f32, f32, f32, f32)) -> bool {
        let s = self.scale;
        let (cx, cy, cw, ch) = self.clip;
        // The clip's edges on whole device pixels, halves up, as the mask
        // cuts them: a drawing that reaches into an edge pixel is masked,
        // so it gets that pixel the same way in any pixmap.
        let snap = |v: i32| (v as f32 * s + 0.5).floor();
        let (x0, y0, x1, y1) = (snap(cx), snap(cy), snap(cx + cw), snap(cy + ch));
        let (pw, ph) = (self.pm.width() as f32, self.pm.height() as f32);
        let whole = x0 <= 0.0 && y0 <= 0.0 && x1 >= pw && y1 >= ph;
        // The device pixels the draw may touch: anti-aliasing reaches up
        // to half a pixel past its bounds (a drawing ending on a pixel's
        // edge can still tint that pixel). Only the part on the pixmap
        // counts: a partial repaint draws into a pixmap of the repainted
        // area, and a draw crossing its edge must not be masked where a
        // whole frame would not mask it. Masking whenever a pixel could
        // leave the clip keeps every edge the same in any pixmap.
        const AA: f32 = 0.5;
        let bx0 = (b.0 - AA).max(0.0).floor();
        let by0 = (b.1 - AA).max(0.0).floor();
        let bx1 = (b.0 + b.2 + AA).min(pw).ceil();
        let by1 = (b.1 + b.3 + AA).min(ph).ceil();
        if whole || (bx0 >= x0 && by0 >= y0 && bx1 <= x1 && by1 <= y1) {
            return false;
        }
        if self.mask_clip != Some(self.clip) || self.mask.is_none() {
            let (w, h) = (self.pm.width(), self.pm.height());
            let mut m = match self.mask.take() {
                // The mask only ever holds the last clip: unset that, not
                // the whole window.
                Some(mut m) if m.width() == w && m.height() == h => {
                    if let Some(old) = self.mask_clip {
                        set_rect(&mut m, old, s, 0);
                    }
                    m
                }
                _ => Mask::new(w, h).expect("mask"),
            };
            set_rect(&mut m, self.clip, s, 255);
            self.mask = Some(m);
            self.mask_clip = Some(self.clip);
        }
        true
    }

    /// Device-pixel bounds of a path drawn at the current origin, grown by
    /// `pad` (half a stroke width).
    fn device_bounds(&self, path: &tiny_skia::Path, pad: f32) -> (f32, f32, f32, f32) {
        let b = path.bounds();
        let s = self.scale;
        ((b.x() + self.tx - pad) * s, (b.y() + self.ty - pad) * s, (b.width() + 2.0 * pad) * s, (b.height() + 2.0 * pad) * s)
    }

    /// Draw a path (`draw` fills or strokes it under the transform it is
    /// given) covering the device-pixel rectangle `b`, masked where it
    /// needs the clip. tiny-skia cuts a path crossing the pixmap's edge
    /// into new curves that rasterize a little differently, so a small
    /// path crossing the edge (a partial repaint's pixmap cuts through
    /// knobs and buttons) is drawn whole over a copy of the pixels beneath
    /// it and copied back: it gets the pixels a whole frame gives it.
    fn draw_path(&mut self, b: (f32, f32, f32, f32), t: Transform, draw: impl FnOnce(&mut Pixmap, Transform, Option<&Mask>)) {
        /// The largest side drawn whole (larger shapes are panels, whose
        /// straight edges cut the same).
        const WHOLE: f32 = 256.0;
        let m = if self.need_mask(b) { self.mask.as_ref() } else { None };
        debug_assert!(self.record.is_none(), "a recording painter drew");
        let (pw, ph) = (self.pm.width() as f32, self.pm.height() as f32);
        let crosses = b.0 < 1.0 || b.1 < 1.0 || b.0 + b.2 > pw - 1.0 || b.1 + b.3 > ph - 1.0;
        let on = b.0 < pw && b.1 < ph && b.0 + b.2 > 0.0 && b.1 + b.3 > 0.0;
        if !(crosses && on && b.2 <= WHOLE && b.3 <= WHOLE) {
            draw(self.pm, t, m);
            return;
        }
        let (ox, oy) = ((b.0 - 1.0).floor() as i32, (b.1 - 1.0).floor() as i32);
        let (w, h) = ((b.0 + b.2 + 1.0).ceil() as i32 - ox, (b.1 + b.3 + 1.0).ceil() as i32 - oy);
        let Some(mut tmp) = Pixmap::new(w as u32, h as u32) else { return };
        // The part on the pixmap, in both pixmaps' coordinates.
        let (x0, y0) = (ox.max(0), oy.max(0));
        let (x1, y1) = ((ox + w).min(pw as i32), (oy + h).min(ph as i32));
        let (n, pmw, tw) = ((x1 - x0) as usize * 4, pw as usize, w as usize);
        let rows = |y: i32| ((y as usize * pmw + x0 as usize) * 4, ((y - oy) as usize * tw + (x0 - ox) as usize) * 4);
        for y in y0..y1 {
            let (d, t) = rows(y);
            tmp.data_mut()[t..t + n].copy_from_slice(&self.pm.data()[d..d + n]);
        }
        let sub = m.and_then(|m| {
            let mut sm = Mask::new(w as u32, h as u32)?;
            for y in y0..y1 {
                let (d, t) = rows(y);
                sm.data_mut()[t / 4..(t + n) / 4].copy_from_slice(&m.data()[d / 4..(d + n) / 4]);
            }
            Some(sm)
        });
        if m.is_none() || sub.is_some() {
            draw(&mut tmp, t.post_translate(-ox as f32, -oy as f32), sub.as_ref());
        }
        for y in y0..y1 {
            let (d, t) = rows(y);
            self.pm.data_mut()[d..d + n].copy_from_slice(&tmp.data()[t..t + n]);
        }
    }

    pub fn clip_is_empty(&self) -> bool {
        self.clip.2 <= 0 || self.clip.3 <= 0
    }

    pub fn fill_path(&mut self, path: &tiny_skia::Path, c: Colour) {
        // A flat path covers nothing (tiny-skia would log a warning).
        let b = path.bounds();
        if c.a == 0 || b.width() <= 0.0 || b.height() <= 0.0 {
            return;
        }
        if self.record(1, |k| {
            k.path(path).c(c);
        }) {
            return;
        }
        let t = self.transform();
        let b = self.device_bounds(path, 0.0);
        self.draw_path(b, t, |pm, t, m| pm.fill_path(path, &paint(c), FillRule::Winding, t, m));
    }

    pub fn stroke_path(&mut self, path: &tiny_skia::Path, c: Colour, width: f32) {
        if c.a == 0 || width <= 0.0 {
            return;
        }
        if self.record(2, |k| {
            k.path(path).c(c).f(width);
        }) {
            return;
        }
        self.stroke_path_with(path, &paint(c), width);
    }

    fn stroke_path_with(&mut self, path: &tiny_skia::Path, paint: &Paint, width: f32) {
        let t = self.transform();
        let dash = self.dash.filter(|(d, g)| *d > 0.0 && *g > 0.0).and_then(|(d, g)| StrokeDash::new(vec![d, g], 0.0));
        let s = Stroke { width, dash, ..Stroke::default() };
        let b = self.device_bounds(path, width / 2.0);
        self.draw_path(b, t, |pm, t, m| pm.stroke_path(path, paint, &s, t, m));
    }

    /// Fill `path` with a linear gradient from `from` to `g.to` across its
    /// bounds.
    pub fn fill_path_gradient(&mut self, path: &tiny_skia::Path, from: Colour, g: Gradient) {
        let b = path.bounds();
        if (from.a == 0 && g.to.a == 0) || b.width() <= 0.0 || b.height() <= 0.0 {
            return;
        }
        if from == g.to {
            return self.fill_path(path, from);
        }
        if self.record(4, |k| {
            k.path(path).c(from).c(g.to).u(g.horizontal as u64);
            if let Some(r) = g.radial {
                k.f(r.cx).f(r.cy).f(r.r).f(r.r0);
            }
        }) {
            return;
        }
        let stops = [(0.0, from), (1.0, g.to)];
        let paint = match g.radial {
            Some(r) => {
                let inner = if r.r > 0.0 { (r.r0 / r.r).clamp(0.0, 0.999) } else { 0.0 };
                radial_paint(b.left() + r.cx * b.width(), b.top() + r.cy * b.height(), r.r * b.width(), r.r * b.height(), &[(inner, from), (1.0, g.to)])
            }
            None => {
                let (p0, p1) = if g.horizontal { ((b.left(), 0.0), (b.right(), 0.0)) } else { ((0.0, b.top()), (0.0, b.bottom())) };
                gradient_paint(p0, p1, &stops)
            }
        };
        let t = self.transform();
        let db = self.device_bounds(path, 0.0);
        self.draw_path(db, t, |pm, t, m| pm.fill_path(path, &paint, FillRule::Winding, t, m));
    }

    /// Fill `path` in `c`, or with a gradient from `c` when `g` is set.
    pub fn fill_path_opt(&mut self, path: &tiny_skia::Path, c: Colour, g: Option<Gradient>) {
        match g {
            Some(g) => self.fill_path_gradient(path, c, g),
            None => self.fill_path(path, c),
        }
    }

    /// Stroke `path` with a vertical gradient through `stops` (offsets
    /// 0..1 from the top of its bounds to the bottom).
    pub fn stroke_path_vgradient(&mut self, path: &tiny_skia::Path, stops: &[(f32, Colour)], width: f32) {
        let b = path.bounds();
        if width <= 0.0 || b.height() <= 0.0 {
            return;
        }
        if self.record(3, |k| {
            k.path(path).f(width);
            for (o, c) in stops {
                k.f(*o).c(*c);
            }
        }) {
            return;
        }
        self.stroke_path_with(path, &gradient_paint((0.0, b.top()), (0.0, b.bottom()), stops), width);
    }

    /// Overlay `path` with a deterministic brushed texture: light and dark
    /// streaks along x (`streak` logical px long, smoothly interpolated)
    /// plus a per-row shade, `amount` (0..1) the strongest alpha. `seed`
    /// picks the pattern; the same inputs always draw the same pixels.
    pub fn fill_path_noise(&mut self, path: &tiny_skia::Path, amount: f32, streak: f32, seed: u32) {
        let b = path.bounds();
        let amount = amount.clamp(0.0, 1.0);
        if amount <= 0.0 || b.width() <= 0.0 || b.height() <= 0.0 {
            return;
        }
        if self.record(5, |k| {
            k.path(path).f(amount).f(streak).u(seed as u64);
        }) {
            return;
        }
        let s = self.scale;
        let (w, h) = ((b.right() * s).ceil().max(1.0) as u32, (b.bottom() * s).ceil().max(1.0) as u32);
        // Only the texels that can land in the clip (and the pixmap) are
        // made: a small repaint over a large panel stays cheap. Texel
        // (i, j) lies at device (i + tx·s, j + ty·s) either way.
        let (cx, cy, cw, ch) = self.clip;
        let (ox, oy) = (self.tx * s, self.ty * s);
        let lo = |c: i32, o: f32| ((c as f32 * s - o).floor() - 1.0).max(0.0) as u32;
        let hi = |c: i32, o: f32, lim: u32| ((c as f32 * s).min(lim as f32) - o).ceil().max(0.0) as u32 + 1;
        let (x0, y0) = (lo(cx.max(0), ox), lo(cy.max(0), oy));
        let (x1, y1) = (hi(cx + cw, ox, self.pm.width()).min(w), hi(cy + ch, oy, self.pm.height()).min(h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let Some(mut tex) = Pixmap::new(x1 - x0, y1 - y0) else { return };
        let tw = x1 - x0;
        let len = (streak * s).max(1.0);
        let data = tex.data_mut();
        for y in y0..y1 {
            let row = unit(seed, y, 0x0F0F);
            for x in x0..x1 {
                let f = x as f32 / len;
                let k = f.floor();
                let t = f - k;
                let t = t * t * (3.0 - 2.0 * t);
                let a0 = unit(seed, y, k as u32 * 2 + 1);
                let a1 = unit(seed, y, k as u32 * 2 + 3);
                let n = (0.45 * row + 0.55 * (a0 + (a1 - a0) * t)).clamp(-1.0, 1.0);
                let a = (n.abs() * amount * 255.0).round() as u8;
                let v = if n > 0.0 { a } else { 0 };
                let i = (((y - y0) * tw + x - x0) * 4) as usize;
                data[i..i + 4].copy_from_slice(&[v, v, v, a]);
            }
        }
        let place = Transform::from_translate(x0 as f32, y0 as f32).post_scale(1.0 / s, 1.0 / s);
        let shader = tiny_skia::Pattern::new(tex.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Nearest, 1.0, place);
        let paint = Paint { anti_alias: true, shader, ..Default::default() };
        let t = self.transform();
        let db = self.device_bounds(path, 0.0);
        self.draw_path(db, t, |pm, t, m| pm.fill_path(path, &paint, FillRule::Winding, t, m));
    }

    /// A soft glow behind text: `s` drawn as [`text_fx`](Self::text_fx)
    /// would in `c`'s colour, blurred by `radius` logical px and
    /// multiplied by `strength` (above 1 brightens the blur's core).
    #[allow(clippy::too_many_arguments)]
    pub fn text_glow(&mut self, r: RectF, s: &str, c: Colour, font: &FontSpec, h: HAlign, v: VAlign, fx: TextFx, radius: f32, strength: f32) {
        if s.is_empty() || c.a == 0 || r.w <= 0.0 || r.h <= 0.0 || radius <= 0.0 {
            return;
        }
        if self.record(6, |k| {
            k.r(r).s(s).c(c).font(font).align(h, v).fx(fx).f(radius).f(strength);
        }) {
            return;
        }
        let sc = self.scale;
        let pad = (radius * 2.0).ceil() + 1.0;
        let (pw, ph) = (((r.w + 2.0 * pad) * sc).ceil() as u32, ((r.h + 2.0 * pad) * sc).ceil() as u32);
        let Some(mut tmp) = Pixmap::new(pw.max(1), ph.max(1)) else { return };
        {
            let mut tp = Painter::new(&mut tmp, &mut *self.fonts, sc);
            tp.text_fx(RectF::new(pad, pad, r.w, r.h), s, c.with_alpha(1.0), font, h, v, fx);
        }
        let (w, hh) = (tmp.width() as usize, tmp.height() as usize);
        box_blur(tmp.data_mut(), w, hh, ((radius * sc) / 1.7).round().max(1.0) as usize);
        let k = strength.max(0.0) * c.f_alpha();
        for px in tmp.data_mut().iter_mut() {
            *px = (*px as f32 * k).round().min(255.0) as u8;
        }
        let tx = ((r.x - pad + self.tx) * sc + 0.5).floor();
        let ty = ((r.y - pad + self.ty) * sc + 0.5).floor();
        let b = (tx, ty, pw as f32, ph as f32);
        let m = if self.need_mask(b) { self.mask.as_ref() } else { None };
        debug_assert!(self.record.is_none(), "a recording painter drew");
        blit(self.pm, tx as i32, ty as i32, tmp.as_ref(), &tiny_skia::PixmapPaint::default(), m);
    }

    pub fn fill_rect(&mut self, r: RectF, c: Colour) {
        if c.a == 0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        if self.record(7, |k| {
            k.r(r).c(c);
        }) {
            return;
        }
        let s = self.scale;
        // Device rectangle, cut to the clip: a rectangle needs no mask
        // (large panels behind a small repaint stay cheap).
        let (x0, y0, x1, y1) = ((r.x + self.tx) * s, (r.y + self.ty) * s, (r.x + r.w + self.tx) * s, (r.y + r.h + self.ty) * s);
        let (cx, cy, cw, ch) = self.clip;
        // The clip on whole device pixels, halves up, as a clip mask cuts
        // (a fractional clip edge would blend the edge pixel here but not
        // under a mask, so a partial repaint would differ from a frame).
        let snap = |v: i32| (v as f32 * s + 0.5).floor();
        let (cx0, cy0, cx1, cy1) = (snap(cx), snap(cy), snap(cx + cw), snap(cy + ch));
        let (l, t, rr, b) = (x0.max(cx0), y0.max(cy0), x1.min(cx1), y1.min(cy1));
        // Nothing (or a sliver tiny-skia's hairline path rejects) left.
        if rr - l < 0.01 || b - t < 0.01 {
            return;
        }
        let Some(rect) = tiny_skia::Rect::from_ltrb(l, t, rr, b) else { return };
        // Opaque on whole device pixels: the pixels themselves (what the
        // rasterizer gives such a rectangle, without its per-call setup;
        // slice and grid lines come in the hundreds).
        if c.a == 255 && [l, t, rr, b].iter().all(|v| v.fract() == 0.0) {
            debug_assert!(self.record.is_none(), "a recording painter drew");
            let px = tiny_skia::PremultipliedColorU8::from_rgba(c.r, c.g, c.b, 255).expect("opaque");
            let (w, hgt) = (self.pm.width() as usize, self.pm.height() as usize);
            let (x0, x1) = ((l as usize).min(w), (rr as usize).min(w));
            let (y0, y1) = ((t as usize).min(hgt), (b as usize).min(hgt));
            let data = self.pm.pixels_mut();
            for row in y0..y1 {
                data[row * w + x0..row * w + x1].fill(px);
            }
            return;
        }
        if rr - l < 2.0 || b - t < 2.0 {
            // Thin rectangles: tiny-skia's anti-aliased rect fast path
            // trips on slivers; the path filler draws them the same.
            debug_assert!(self.record.is_none(), "a recording painter drew");
            self.pm.fill_path(&PathBuilder::from_rect(rect), &paint(c), FillRule::Winding, Transform::identity(), None);
            return;
        }
        // `Pixmap::fill_rect`: no path rasterizer for the commonest shape.
        debug_assert!(self.record.is_none(), "a recording painter drew");
        self.pm.fill_rect(rect, &paint(c), Transform::identity(), None);
    }

    pub fn stroke_rect(&mut self, r: RectF, c: Colour, width: f32) {
        // As the four rectangles it covers (cut to the clip like any
        // rectangle; see [`Painter::line`]), the sides between the top and
        // bottom edges so no pixel is covered twice.
        if self.dash.is_none() && width > 0.0 && r.w > width && r.h > width {
            let hw = width / 2.0;
            let (x0, y0, x1, y1) = (r.x - hw, r.y - hw, r.x + r.w + hw, r.y + r.h + hw);
            self.fill_rect(RectF::new(x0, y0, x1 - x0, width), c);
            self.fill_rect(RectF::new(x0, y1 - width, x1 - x0, width), c);
            self.fill_rect(RectF::new(x0, y0 + width, width, y1 - y0 - 2.0 * width), c);
            self.fill_rect(RectF::new(x1 - width, y0 + width, width, y1 - y0 - 2.0 * width), c);
            return;
        }
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
            self.stroke_path(&PathBuilder::from_rect(rect), c, width);
        }
    }

    pub fn fill_rounded(&mut self, r: RectF, radius: f32, corners: [bool; 4], c: Colour) {
        if let Some(p) = rounded_rect_path(r, radius, corners) {
            self.fill_path(&p, c);
        }
    }

    pub fn stroke_rounded(&mut self, r: RectF, radius: f32, corners: [bool; 4], c: Colour, width: f32) {
        if let Some(p) = rounded_rect_path(r, radius, corners) {
            self.stroke_path(&p, c, width);
        }
    }

    pub fn fill_ellipse(&mut self, r: RectF, c: Colour) {
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
            if let Some(p) = PathBuilder::from_oval(rect) {
                self.fill_path(&p, c);
            }
        }
    }

    pub fn stroke_ellipse(&mut self, r: RectF, c: Colour, width: f32) {
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
            if let Some(p) = PathBuilder::from_oval(rect) {
                self.stroke_path(&p, c, width);
            }
        }
    }

    /// Arc stroke (rect, start, sweep, clockwise, colour, width).
    pub fn stroke_arc(&mut self, r: RectF, start: f32, sweep: f32, clockwise: bool, c: Colour, width: f32) {
        if sweep.abs() < 1e-3 {
            return;
        }
        let mut pb = PathBuilder::new();
        let s = if clockwise { sweep } else { -sweep };
        arc_to(&mut pb, r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, r.h / 2.0, start, s, true);
        if let Some(p) = pb.finish() {
            self.stroke_path(&p, c, width);
        }
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Colour, width: f32) {
        // Upright and level lines as the rectangle they cover (butt caps):
        // cut to the clip like any rectangle, so a partial repaint that
        // cuts one gives the pixels a whole frame gives (a stroke crossing
        // the repaint's edge is rasterized differently along all of it).
        if self.dash.is_none() && width > 0.0 && (x0 == x1 || y0 == y1) && !(x0 == x1 && y0 == y1) {
            let hw = width / 2.0;
            let r = if x0 == x1 { RectF::new(x0 - hw, y0.min(y1), width, (y1 - y0).abs()) } else { RectF::new(x0.min(x1), y0 - hw, (x1 - x0).abs(), width) };
            return self.fill_rect(r, c);
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            self.stroke_path(&p, c, width);
        }
    }

    pub fn polyline(&mut self, pts: &[(f32, f32)], c: Colour, width: f32) {
        let mut pb = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 {
                pb.move_to(*x, *y);
            } else {
                pb.line_to(*x, *y);
            }
        }
        if let Some(p) = pb.finish() {
            self.stroke_path(&p, c, width);
        }
    }

    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], c: Colour) {
        let mut pb = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 {
                pb.move_to(*x, *y);
            } else {
                pb.line_to(*x, *y);
            }
        }
        pb.close();
        if let Some(p) = pb.finish() {
            self.fill_path(&p, c);
        }
    }

    /// Text rotated −90° (reading upwards): laid out in a `len` × `thick`
    /// rect whose left edge sits on (`x`, `bottom`) and runs up.
    #[allow(clippy::too_many_arguments)]
    pub fn text_up(&mut self, x: f32, bottom: f32, len: f32, thick: f32, s: &str, c: Colour, font: &FontSpec, h: HAlign, v: VAlign) {
        if self.record(8, |k| {
            k.f(x).f(bottom).f(len).f(thick).s(s).c(c).font(font).align(h, v);
        }) {
            return;
        }
        let sc = self.scale;
        let (pw, ph) = ((len * sc).ceil().max(1.0) as u32, (thick * sc).ceil().max(1.0) as u32);
        let Some(mut tmp) = Pixmap::new(pw, ph) else { return };
        {
            let mut tp = Painter::new(&mut tmp, &mut *self.fonts, sc);
            tp.text(RectF::new(0.0, 0.0, len, thick), s, c, font, h, v);
        }
        // temp (u, v) → (x + v, bottom − u), in device pixels.
        let t = Transform::from_row(0.0, -1.0, 1.0, 0.0, (x + self.tx) * sc, (bottom + self.ty) * sc);
        let b = ((x + self.tx) * sc, (bottom + self.ty - len) * sc, thick * sc, len * sc);
        let m = if self.need_mask(b) { self.mask.as_ref() } else { None };
        debug_assert!(self.record.is_none(), "a recording painter drew");
        self.pm.draw_pixmap(0, 0, tmp.as_ref(), &tiny_skia::PixmapPaint::default(), t, m);
    }

    /// `img` scaled into `r` (control coordinates), bilinear. A recording
    /// painter hashes the image by its pixels' address and size (images
    /// are expected to stay put while shown, e.g. in a cache).
    pub fn image(&mut self, img: &Pixmap, r: RectF) {
        if self.record(9, |k| {
            k.u(img.data().as_ptr() as u64).u(img.width() as u64).u(img.height() as u64).r(r);
        }) {
            return;
        }
        let s = self.scale;
        let (sx, sy) = (r.w / img.width().max(1) as f32, r.h / img.height().max(1) as f32);
        let t = Transform::from_row(sx * s, 0.0, 0.0, sy * s, (self.tx + r.x) * s, (self.ty + r.y) * s);
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        let b = ((self.tx + r.x) * s, (self.ty + r.y) * s, r.w * s, r.h * s);
        let m = if self.need_mask(b) { self.mask.as_ref() } else { None };
        debug_assert!(self.record.is_none(), "a recording painter drew");
        self.pm.draw_pixmap(0, 0, img.as_ref(), &paint, t, m);
    }

    /// [re:128485].
    pub fn text(&mut self, r: RectF, s: &str, c: Colour, font: &FontSpec, h: HAlign, v: VAlign) {
        self.text_spaced(r, s, c, font, h, v, 0.0);
    }

    /// The width of `s` in `font` with `spacing` between letters.
    pub fn text_width(&mut self, font: &FontSpec, s: &str, spacing: f32) -> f32 {
        let n = s.chars().count();
        self.fonts.measure(font, s).0 + spacing * n.saturating_sub(1) as f32
    }

    /// [`text`](Self::text) with [`TextFx`]: letter spacing is drawn
    /// directly; a horizontal scale or a slant draws the text into a layer
    /// and transforms it into place (scaled from its aligned edge, slanted
    /// about the rect's vertical middle).
    #[allow(clippy::too_many_arguments)]
    pub fn text_fx(&mut self, r: RectF, s: &str, c: Colour, font: &FontSpec, h: HAlign, v: VAlign, fx: TextFx) {
        if fx.upright() {
            return self.text_spaced(r, s, c, font, h, v, fx.spacing);
        }
        if s.is_empty() || c.a == 0 || r.h <= 0.0 {
            return;
        }
        if self.record(10, |k| {
            k.r(r).s(s).c(c).font(font).align(h, v).fx(fx);
        }) {
            return;
        }
        let sc = self.scale;
        let sx = fx.scale_x.clamp(0.1, 4.0);
        let k = fx.slant.clamp(-45.0, 45.0).to_radians().tan();
        let tw = self.text_width(font, s, fx.spacing);
        const PAD: f32 = 2.0;
        let lw = tw + 2.0 * PAD;
        let (pw, ph) = ((lw * sc).ceil().max(1.0) as u32, (r.h * sc).ceil().max(1.0) as u32);
        let Some(mut tmp) = Pixmap::new(pw, ph) else { return };
        {
            let mut tp = Painter::new(&mut tmp, &mut *self.fonts, sc);
            tp.text_spaced(RectF::new(PAD, 0.0, tw + PAD, r.h), s, c, font, HAlign::Left, v, fx.spacing);
        }
        let sw = tw * sx;
        let start = match h {
            HAlign::Left => r.x,
            HAlign::Center => r.x + (r.w - sw) / 2.0,
            HAlign::Right => r.x + r.w - sw,
        };
        // Layer (u, v) -> (start + sx (u - pad) - k (v - mid), r.y + v), device px.
        let (pad, mid) = (PAD * sc, r.h * sc / 2.0);
        let tx = (start + self.tx) * sc - sx * pad + k * mid;
        let ty = (r.y + self.ty) * sc;
        let t = Transform::from_row(sx, 0.0, -k, 1.0, tx, ty);
        let lean = k.abs() * mid;
        let b = (tx.min(tx - k * r.h * sc) - 1.0, ty, lw * sc * sx + lean * 2.0 + 2.0, r.h * sc);
        let m = if self.need_mask(b) { self.mask.as_ref() } else { None };
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        debug_assert!(self.record.is_none(), "a recording painter drew");
        self.pm.draw_pixmap(0, 0, tmp.as_ref(), &paint, t, m);
    }

    /// [`text`](Self::text) with `spacing` logical px added after every
    /// letter but the last.
    #[allow(clippy::too_many_arguments)]
    pub fn text_spaced(&mut self, r: RectF, s: &str, c: Colour, font: &FontSpec, h: HAlign, v: VAlign, spacing: f32) {
        if s.is_empty() || c.a == 0 {
            return;
        }
        if self.record(11, |k| {
            k.r(r).s(s).c(c).font(font).align(h, v).f(spacing);
        }) {
            return;
        }
        let scale = self.scale;
        let (tx, ty) = (self.tx, self.ty);
        let clip = self.clip;
        self.fonts.prepare(font);
        let fonts = &*self.fonts;
        let size = fonts.size(font) * scale;
        let set = fonts.font_set(font);
        let Some(primary) = set.pick('A') else { return };
        let mut width: f32 = s.chars().map(|ch| set.pick(ch).map(|f| fonts.glyph(f, ch, size).0.advance_width).unwrap_or(0.0)).sum();
        let gap = spacing * scale;
        if gap != 0.0 {
            width += gap * s.chars().count().saturating_sub(1) as f32;
        }
        let (asc, desc) = primary.horizontal_line_metrics(size).map(|m| (m.ascent, m.descent)).unwrap_or((size * 0.8, -size * 0.2));
        let (rx, ry, rw, rh) = ((r.x + tx) * scale, (r.y + ty) * scale, r.w * scale, r.h * scale);
        let x0 = match h {
            HAlign::Left => rx,
            HAlign::Center => rx + (rw - width) / 2.0,
            HAlign::Right => rx + rw - width,
        };
        let text_h = asc - desc;
        let baseline = match v {
            VAlign::Top => ry + asc,
            VAlign::Center => ry + (rh - text_h) / 2.0 + asc,
            VAlign::Bottom => ry + rh + desc,
        };
        // Floors (not truncation): a region repaint's pixmap puts controls
        // left of or above it at negative coordinates.
        let (cx0, cy0) = ((clip.0 as f32 * scale).floor() as i32, (clip.1 as f32 * scale).floor() as i32);
        let (cx1, cy1) = (((clip.0 + clip.2) as f32 * scale).floor() as i32, ((clip.1 + clip.3) as f32 * scale).floor() as i32);
        let pw = self.pm.width() as i32;
        let ph = self.pm.height() as i32;
        // Half up (not `round`, which rounds halves away from zero): the
        // same pixels wherever the pixmap's origin is (a region repaint).
        let mut pen = (x0 + 0.5).floor();
        let baseline = (baseline + 0.5).floor();
        let mut glyphs = Vec::new();
        for ch in s.chars() {
            let Some(f) = set.pick(ch) else { continue };
            let g = fonts.glyph(f, ch, size);
            let m = g.0;
            glyphs.push((pen.floor() as i32 + m.xmin, baseline as i32 - m.height as i32 - m.ymin, m.width, m.height, g));
            pen += m.advance_width + gap;
        }
        debug_assert!(self.record.is_none(), "a recording painter drew");
        let data = self.pm.pixels_mut();
        for (gx, gy, gw, gh, bmp) in glyphs {
            for yy in 0..gh {
                let py = gy + yy as i32;
                if py < cy0.max(0) || py >= cy1.min(ph) {
                    continue;
                }
                for xx in 0..gw {
                    let px = gx + xx as i32;
                    if px < cx0.max(0) || px >= cx1.min(pw) {
                        continue;
                    }
                    let cov = bmp.1[yy * gw + xx] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let a = cov * c.a as u32 / 255;
                    let d = &mut data[(py * pw + px) as usize];
                    let inv = 255 - a;
                    let blend = |s: u8, dd: u8| ((s as u32 * a + dd as u32 * inv) / 255) as u8;
                    *d = tiny_skia::PremultipliedColorU8::from_rgba(
                        blend(c.r, d.red()).min(blend(255, d.alpha())),
                        blend(c.g, d.green()).min(blend(255, d.alpha())),
                        blend(c.b, d.blue()).min(blend(255, d.alpha())),
                        blend(255, d.alpha()),
                    )
                    .unwrap_or(*d);
                }
            }
        }
    }
}

#[cfg(test)]
mod mask_tests {
    use super::*;

    /// The incremental clip mask equals the rasterized rectangle.
    #[test]
    fn clip_masks_match_the_rasterizer() {
        for scale in [1.0f32, 1.5, 2.0, 1.25] {
            let mut prev: Option<(i32, i32, i32, i32)> = None;
            let mut m = Mask::new(300, 200).unwrap();
            for (i, clip) in [(0, 0, 50, 40), (13, 7, 61, 33), (100, 90, 1, 1), (3, 150, 200, 49), (0, 0, 300, 200), (199, 0, 3, 199)].into_iter().enumerate() {
                if let Some(old) = prev {
                    set_rect(&mut m, old, scale, 0);
                }
                set_rect(&mut m, clip, scale, 255);
                prev = Some(clip);
                let mut r = Mask::new(300, 200).unwrap();
                let rect = tiny_skia::Rect::from_xywh(clip.0 as f32, clip.1 as f32, clip.2 as f32, clip.3 as f32).unwrap();
                r.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, false, Transform::from_scale(scale, scale));
                if m.data() != r.data() {
                    let span = |d: &[u8]| {
                        let cols: Vec<usize> = (0..300).filter(|c| (0..200).any(|rw| d[rw * 300 + c] != 0)).collect();
                        let rows: Vec<usize> = (0..200).filter(|rw| (0..300).any(|c| d[rw * 300 + c] != 0)).collect();
                        (cols.first().copied(), cols.last().copied(), rows.first().copied(), rows.last().copied())
                    };
                    panic!("scale {scale} clip {i}: {clip:?} ours {:?} raster {:?}", span(m.data()), span(r.data()));
                }
            }
        }
    }

    /// Brushed noise drawn under a small clip gives the pixels the whole
    /// texture gives there (only the clipped texels are made).
    #[test]
    fn clipped_noise_matches_the_whole_texture() {
        let mut fonts = crate::text::Fonts::new(std::path::Path::new("/nonexistent"));
        for scale in [1.0f32, 2.0, 1.5] {
            let (w, h) = ((240.0 * scale) as u32, (160.0 * scale) as u32);
            let path = rounded_rect_path(RectF::new(3.0, 2.0, 200.0, 140.0), 6.0, [true; 4]).unwrap();
            let draw = |fonts: &mut crate::text::Fonts, clip: Option<(i32, i32, i32, i32)>| {
                let mut pm = Pixmap::new(w, h).unwrap();
                pm.fill(tiny_skia::Color::from_rgba8(40, 50, 60, 255));
                let mut p = Painter::new(&mut pm, fonts, scale);
                p.tx = 17.0;
                p.ty = 9.0;
                if let Some(c) = clip {
                    p.clip = c;
                }
                p.fill_path_noise(&path, 0.4, 24.0, 7);
                drop(p);
                pm
            };
            let whole = draw(&mut fonts, None);
            for clip in [(60, 40, 50, 30), (17, 9, 5, 200), (180, 120, 100, 100), (0, 0, 240, 160)] {
                let part = draw(&mut fonts, Some(clip));
                let (x0, y0) = ((clip.0 as f32 * scale).ceil() as u32, (clip.1 as f32 * scale).ceil() as u32);
                let (x1, y1) = ((((clip.0 + clip.2) as f32 * scale).floor() as u32).min(w), (((clip.1 + clip.3) as f32 * scale).floor() as u32).min(h));
                for y in y0..y1 {
                    for x in x0..x1 {
                        assert_eq!(whole.pixel(x, y), part.pixel(x, y), "scale {scale} clip {clip:?} at ({x}, {y})");
                    }
                }
            }
        }
    }

    /// A layer drawn across the pixmap's left or top edge covers only its
    /// own pixels, as anywhere else.
    #[test]
    fn layers_across_the_edge_cover_only_themselves() {
        let mut layer = Pixmap::new(31, 28).unwrap();
        layer.fill(tiny_skia::Color::from_rgba8(200, 100, 50, 255));
        let paint = tiny_skia::PixmapPaint { opacity: 0.7, ..Default::default() };
        for (x, y) in [(-16, 5), (5, -9), (-16, -9), (4, 3)] {
            let mut pm = Pixmap::new(60, 50).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(10, 10, 10, 255));
            blit(&mut pm, x, y, layer.as_ref(), &paint, None);
            let (r, b) = (x + 31, y + 28);
            let inside = pm.pixel((r - 1) as u32, (b - 1) as u32).unwrap();
            assert_ne!(inside.red(), 10, "({x}, {y}) inside");
            assert_eq!(pm.pixel(r as u32, (b - 1) as u32).unwrap().red(), 10, "({x}, {y}) right of it");
            assert_eq!(pm.pixel((r - 1) as u32, b as u32).unwrap().red(), 10, "({x}, {y}) below it");
        }
    }

    /// Runs of clear and of opaque pixels blend as one pixel at a time does.
    #[test]
    fn blended_runs_match_single_pixels() {
        let (w, h) = (53u32, 7u32);
        let mut src = Pixmap::new(w, h).unwrap();
        let mut seed = 0x2545_f491u32;
        for (i, px) in src.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Stretches of clear, opaque and partly covered pixels.
            let a = match (i / 11) % 4 {
                0 => 0,
                1 => 255,
                2 => (seed >> 24) as u8,
                _ => [0, 255, 128][i % 3],
            };
            let c = |k: u32| ((seed >> k) as u8 as u32 * a as u32 / 255) as u8;
            *px = [c(0), c(8), c(16), a];
        }
        let mut fast = Pixmap::new(w + 6, h + 4).unwrap();
        fast.fill(tiny_skia::Color::from_rgba8(40, 90, 160, 255));
        let mut slow = fast.clone();
        blend_over(&mut fast, &src, (3, 2), (0, 0, w as i32 + 6, h as i32 + 4));
        let sw = slow.width() as usize;
        for y in 0..h as usize {
            let d0 = ((y + 2) * sw + 3) * 4;
            blend_pixels(&mut slow.data_mut()[d0..d0 + w as usize * 4], &src.data()[y * w as usize * 4..(y + 1) * w as usize * 4]);
        }
        assert_eq!(fast.data(), slow.data());
    }
}
