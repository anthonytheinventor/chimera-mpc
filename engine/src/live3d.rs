//! The face screen in 3D: a port of CHIMERA's src/ui/render/anatomy3d.ts (class Anatomy3D,
//! buildRest) and the line kit of src/ui/render/beams3d.ts (MIT, Jameson Hodge).
//!
//! The midsagittal anatomy of the 2D view grown into a head you can turn, as glowing polylines.
//! Width comes from three places (as upstream):
//!  - the area function: each line of the airway's measuring grid has a gap and an area, which make
//!    an elliptical cross-section, so the 3D airway is the tube the acoustics see;
//!  - the articulators' midline outlines swept sideways with anatomical widths (tongue, soft
//!    palate, lips);
//!  - fixed proportions for everything else (head, mandible, teeth, larynx, vertebrae, eyes, ears).
//!
//! Body cm throughout: x forward, y up, z out of the right side of the face, glottis at the origin.
//! There is no rendering here: [`Anatomy3D::update`] appends one frame's polylines to a [`Lines3`]
//! (what upstream hands its `Beams`) and the caller projects and draws them. Where upstream reads
//! three.js state (the camera, the fog) it comes from [`Camera3`]; the head's own nod and tilt
//! (upstream's group transform) is [`Anatomy3D::to_world`]. The look is upstream's default
//! (`APP_DRAWING`: every part at gain 1, no neck fade, the lips' own skin drawn).
//!
//! Left out against upstream: the vocal folds' stroboscope (the MPC telemetry carries no glottal
//! area, so the folds stay at rest, as upstream draws them without it); the wandering gaze and the
//! expression's springs (the caller owns them and passes [`Gaze3`] and [`Face3`]); the `HeadDrawing`
//! variants for a body that wears the head (src/rig).
use crate::head::{self, Head};
use crate::live_rich::Tele;
use chimera::anatomy::geom::{Vec2, catmull_rom, dist, rotate_about, v};
use chimera::anatomy::human::{HumanArtic, HumanBody, HumanFrame, HumanVocalTract, NEUTRAL};
use chimera::math::{PI, asin, cos, exp, ln, log10, pow, sin, tan};

pub type Rgb = (u8, u8, u8);
type V3 = [f64; 3];

// ---- colors (src/ui/colors.ts) --------------------------------------------------------------------
pub const BLUE: Rgb = (0x4f, 0xb6, 0xf2);
pub const BLUE_MID: Rgb = (0x34, 0x87, 0xc4);
pub const BLUE_DIM: Rgb = (0x1f, 0x5f, 0x8c);
pub const GREEN: Rgb = (0x5b, 0xe3, 0x81);
pub const RED: Rgb = (0xff, 0x5d, 0x40);
pub const PINK: Rgb = (0xff, 0x73, 0xcf);
pub const WHITE: Rgb = (0xee, 0xf6, 0xf8);
/// the airflow's streaks and the turbulence's sparks (anatomy3d.ts literals)
pub const STREAK: Rgb = (0xff, 0xe2, 0xa8);
pub const SPARK: Rgb = (0xf4, 0xfb, 0xff);
const HEAT: [(f64, Rgb); 5] = [(0.0, (0x3a, 0x24, 0x08)), (0.35, (0xc9, 0x82, 0x2a)), (0.6, (0xff, 0xb3, 0x40)), (0.82, (0xff, 0xe3, 0x9a)), (1.0, (0xff, 0xf8, 0xec))];

/// mix two colors (colors.ts mix: rounded per channel)
pub fn mix(a: Rgb, b: Rgb, u: f64) -> Rgb {
    let ch = |x: u8, y: u8| (x as f64 * (1.0 - u) + y as f64 * u).round() as u8;
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// the whitish core a `hot` line also gets, at 0.42 of its width (colors.ts core, beams3d.ts line)
pub fn core(c: Rgb) -> Rgb {
    mix(c, (255, 255, 255), 0.55)
}
pub const CORE_WIDTH: f32 = 0.42;

/// sound level 0..1: dim amber, amber, pale yellow, white (colors.ts heat)
fn heat(level: f64) -> Rgb {
    let x = level.clamp(0.0, 1.0);
    for i in 1..HEAT.len() {
        if x <= HEAT[i].0 {
            return mix(HEAT[i - 1].1, HEAT[i].1, (x - HEAT[i - 1].0) / (HEAT[i].0 - HEAT[i - 1].0));
        }
    }
    HEAT[HEAT.len() - 1].1
}

/// pressure RMS (dyn/cm2) to 0..1 on a log scale (colors.ts pressureLevel, as live_rich.rs has it)
fn pressure_level(rms: f64) -> f64 {
    if rms.is_nan() || rms <= 0.0 {
        return 0.0;
    }
    let (lo, hi) = (log10(40.0), log10(4000.0));
    ((log10(rms) - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}
/// JavaScript's Math.sign (0 stays 0, unlike f64::signum)
fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}
fn hyp3(x: f64, y: f64, z: f64) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

type Table = [(f64, f64)];

fn interp(tab: &Table, x: f64) -> f64 {
    if x <= tab[0].0 {
        return tab[0].1;
    }
    for i in 1..tab.len() {
        if x <= tab[i].0 {
            let ((x0, y0), (x1, y1)) = (tab[i - 1], tab[i]);
            return y0 + ((y1 - y0) * (x - x0)) / (x1 - x0);
        }
    }
    tab[tab.len() - 1].1
}

// ---- the line kit (beams3d.ts) -----------------------------------------------------------------------

/// One polyline of a frame: `count` points from `first` in [`Lines3::pts`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line3 {
    pub first: u32,
    pub count: u32,
    pub rgb: Rgb,
    /// CSS px as upstream gives it (the kit snaps to the nearest of 0.6, 0.85, 1.05, 1.3, 1.6, 2.1,
    /// 2.6 and 3.2 px; not snapped here)
    pub width: f32,
    /// also draw the whitish core: [`core`] of the color at [`CORE_WIDTH`] of the width, same alpha
    pub hot: bool,
    /// draw a segment from the last point back to the first
    pub closed: bool,
    /// depends only on the body: neither the posture, the time nor the camera move it (the rest
    /// pose's fixed parts: ears, nose, brain, vertebrae, nasal cavity, upper teeth, palate)
    pub fixed: bool,
}

/// One frame's lines. Lines blend by maximum, not by adding (beams3d.ts): a polyline's segments
/// overlap at every joint, and adding would bead each joint.
pub struct Lines3 {
    pub pts: Vec<[f32; 3]>,
    /// pts and alpha run in parallel: alpha[i] is point i's opacity (the kit's alpha x gain x vertical
    /// fade band x the side cut), before any depth fog.
    pub alpha: Vec<f32>,
    pub lines: Vec<Line3>,
    /// every line added from now on is this bright (1: as given)
    pub gain: f64,
    /// lines fade out going down to height y and vanish below it, over band (body cm): (y, band).
    /// Upstream fades each segment by its middle's height; here each point by its own.
    pub fade: Option<(f64, f64)>,
    fixed: bool,
}

impl Default for Lines3 {
    fn default() -> Self {
        Lines3::new()
    }
}

impl Lines3 {
    pub fn new() -> Lines3 {
        Lines3 { pts: Vec::with_capacity(16384), alpha: Vec::with_capacity(16384), lines: Vec::with_capacity(1024), gain: 1.0, fade: None, fixed: false }
    }

    pub fn clear(&mut self) {
        self.pts.clear();
        self.alpha.clear();
        self.lines.clear();
    }

    /// a line's points
    pub fn points(&self, l: &Line3) -> &[[f32; 3]] {
        &self.pts[l.first as usize..(l.first + l.count) as usize]
    }
    pub fn alphas(&self, l: &Line3) -> &[f32] {
        &self.alpha[l.first as usize..(l.first + l.count) as usize]
    }

    fn fade_at(&self, y: f64) -> f64 {
        match self.fade {
            None => 1.0,
            Some((fy, band)) => smooth(0.0, 1.0, (y - fy) / band),
        }
    }

    /// a polyline through the points (beams3d.ts line); fewer than two draw nothing
    pub fn line(&mut self, a: &[V3], c: Rgb, width: f64, alpha: f64, hot: bool, close: bool) {
        if a.len() < 2 {
            return;
        }
        let first = self.pts.len() as u32;
        for p in a {
            self.pts.push([p[0] as f32, p[1] as f32, p[2] as f32]);
            // above 1 a gain would saturate the color on the GPU; as an opacity it holds at 1
            self.alpha.push((alpha * self.gain * self.fade_at(p[1])).clamp(0.0, 1.0) as f32);
        }
        self.lines.push(Line3 { first, count: a.len() as u32, rgb: c, width: width as f32, hot, closed: close, fixed: self.fixed });
    }

    pub fn poly(&mut self, p: &Poly, c: Rgb, width: f64, alpha: f64, hot: bool, close: bool) {
        self.line(&p.a, c, width, alpha, hot, close);
    }

    /// one segment
    pub fn seg(&mut self, p0: V3, p1: V3, c: Rgb, width: f64, alpha: f64) {
        self.line(&[p0, p1], c, width, alpha, false, false);
    }
}

/// A growable polyline, reused between frames (beams3d.ts Poly).
#[derive(Default)]
pub struct Poly {
    pub a: Vec<V3>,
}
impl Poly {
    pub fn reset(&mut self) -> &mut Self {
        self.a.clear();
        self
    }
    pub fn p(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        self.a.push([x, y, z]);
        self
    }
    fn pv(&mut self, q: V3) -> &mut Self {
        self.a.push(q);
        self
    }
}

/// polylines built in one go (anatomy3d.ts Lines)
#[derive(Default)]
struct Lines {
    lines: Vec<Vec<V3>>,
    cur: Vec<V3>,
}
impl Lines {
    fn p(&mut self, x: f64, y: f64, z: f64) -> &mut Self {
        self.cur.push([x, y, z]);
        self
    }
    fn pv(&mut self, q: V3) -> &mut Self {
        self.cur.push(q);
        self
    }
    fn end(&mut self, close: bool) {
        if close && !self.cur.is_empty() {
            let f = self.cur[0];
            self.cur.push(f);
        }
        let cur = std::mem::take(&mut self.cur);
        if cur.len() >= 2 {
            self.lines.push(cur);
        }
    }
    /// an ellipse c + u cos + v sin from angle a0 to a1
    fn ellipse(&mut self, c: V3, u: V3, w: V3, n: usize, a0: f64, a1: f64) {
        for i in 0..=n {
            let an = a0 + ((a1 - a0) * i as f64) / n as f64;
            let (cs, sn) = (cos(an), sin(an));
            self.p(c[0] + u[0] * cs + w[0] * sn, c[1] + u[1] * cs + w[1] * sn, c[2] + u[2] * cs + w[2] * sn);
        }
        self.end(false);
    }
}

// ---- proportions (template cm: the adult male, before the body's scale), by template height ------

/// half-width of the head and neck
const WIDTH: &Table = &[(-4.6, 5.3), (0.0, 5.4), (2.5, 5.5), (4.5, 5.25), (6.5, 5.5), (8.5, 6.1), (10.5, 6.6), (12.5, 7.0), (15.0, 7.3), (17.5, 7.65), (19.5, 7.4), (21.0, 6.5), (22.2, 4.6), (23.0, 1.0)];
/// the face's surface beside the midline features (chin, lips, nose), as body x
const PLANE: &Table = &[(3.4, 5.9), (4.6, 6.2), (5.7, 6.15), (6.5, 6.2), (8.0, 6.35), (9.5, 6.35), (10.6, 6.55), (11.6, 6.75), (12.6, 6.9), (13.9, 7.15), (15.0, 7.45), (16.1, 7.95)];
/// half-width of the midline feature: the chin, then the nose
const FEATURE: &Table = &[(3.4, 2.0), (4.6, 2.2), (5.7, 2.4), (6.5, 2.6), (10.6, 1.7), (11.0, 1.75), (11.65, 1.2), (12.6, 0.95), (13.9, 0.75), (15.0, 0.9), (16.1, 1.6)];
/// where the head is widest, as a fraction of the way from the back to the face
const WIDEST: &Table = &[(-4.6, 0.5), (3.0, 0.5), (6.0, 0.42), (12.0, 0.42), (16.0, 0.45), (23.0, 0.45)];
/// the jaw's lower border in the side view (x to y): the skin below it is the neck's
const JAW_BORDER: &Table = &[(-3.0, 8.5), (-1.6, 8.0), (-0.6, 6.4), (1.2, 4.6), (3.5, 3.6), (5.3, 3.0), (7.3, 3.3), (8.6, 4.4)];
/// the back edge of the ramus (y to x): the skin behind it stays with the skull
const RAMUS_BACK: &Table = &[(6.0, -0.6), (7.4, -0.8), (9.6, -1.9), (10.6, -2.5), (12.0, -2.6)];
const BRAIN_WIDTH: &Table = &[(12.3, 4.0), (13.0, 5.6), (14.5, 6.4), (16.5, 6.9), (18.5, 6.6), (20.0, 5.4), (21.0, 3.6), (21.45, 0.5)];
/// the tongue's half-width and how far its sides fall below the midline, root (0) to tip (1)
const TONGUE_W: &Table = &[(0.0, 1.5), (0.15, 1.9), (0.35, 2.35), (0.6, 2.45), (0.8, 2.2), (0.92, 1.5), (1.0, 0.55)];
const TONGUE_H: &Table = &[(0.0, 1.3), (0.35, 1.1), (0.7, 0.9), (0.9, 0.55), (1.0, 0.25)];
/// teeth from the midline back, upper and lower: crown width along the arch, height, thickness
const UPPER_TEETH: [(f64, f64, f64); 7] = [(0.85, 1.05, 0.7), (0.68, 0.95, 0.65), (0.78, 1.1, 0.8), (0.7, 0.85, 0.9), (0.68, 0.8, 0.9), (1.0, 0.75, 1.1), (0.92, 0.7, 1.05)];
const LOWER_TEETH: [(f64, f64, f64); 7] = [(0.54, 0.9, 0.6), (0.6, 0.92, 0.62), (0.7, 1.0, 0.75), (0.7, 0.85, 0.8), (0.72, 0.8, 0.85), (1.1, 0.72, 1.05), (1.05, 0.7, 1.0)];
/// the lips' patch reaches this far to each side (template cm), past the widest mouth
const LIP_HALF: f64 = 3.0;
/// superellipse exponent of the back half of a cross-section
const PB: f64 = 2.2;
/// how far the cheeks push out at full puff (template cm): to the side, and a little forward
const PUFF_OUT: f64 = 1.7;
const PUFF_FWD: f64 = 0.55;
const ECHO_AGES: [f64; 3] = [0.09, 0.06, 0.03];
/// the perspective camera's vertical field of view (anatomy3d.ts PerspectiveCamera(24, ...))
pub const FOV_DEG: f64 = 24.0;

/// A head (or brain) cross-section at one height: front and back on the midline, the bare front
/// beside the midline feature, half-width, where it is widest, the feature's size and width, and
/// the superellipse exponent of the front half (the back half uses PB).
#[derive(Clone, Copy, Debug)]
struct Section {
    f: f64,
    bk: f64,
    fs: f64,
    w: f64,
    xw: f64,
    e: f64,
    wf: f64,
    pf: f64,
}

fn bump(u: f64) -> f64 {
    if u.abs() < 1.0 { (1.0 - u * u) * (1.0 - u * u) } else { 0.0 }
}

/// x of the front surface at lateral z (without the midline feature when bare)
fn front_x(s: &Section, z: f64, bare: bool) -> f64 {
    let u = (z.abs() / s.w).min(1.0);
    let c = pow(1.0 - pow(u, s.pf), 1.0 / s.pf);
    s.xw + (s.fs - s.xw) * c + if bare { 0.0 } else { s.e * bump(z / s.wf) }
}

/// half-width of the surface at x (for things on the side of the head)
fn side_z(s: &Section, x: f64) -> f64 {
    let front = x > s.xw;
    let c = if front { (x - s.xw) / (s.fs - s.xw).max(1e-6) } else { (s.xw - x) / (s.xw - s.bk).max(1e-6) };
    let p = if front { s.pf } else { PB };
    s.w * pow((1.0 - pow(c.min(1.0), p)).max(0.0), 1.0 / p)
}

/// one side of a cross-section, from the back (z = 0) round to the front (z = 0), as (x, z) pairs
fn half_ring(s: &Section, zf: f64, out: &mut Vec<(f64, f64)>) {
    out.clear();
    let (nb, nf, np) = (12, 10, 16);
    for i in 0..nb {
        let th = PI - (i as f64 / nb as f64) * (PI / 2.0);
        out.push((s.xw - (s.xw - s.bk) * pow(cos(th).abs(), 2.0 / PB), s.w * pow(sin(th), 2.0 / PB)));
    }
    let thf = asin(pow(zf / s.w, s.pf / 2.0).min(1.0));
    for i in 0..nf {
        let th = PI / 2.0 - (i as f64 / nf as f64) * (PI / 2.0 - thf);
        let z = s.w * pow(sin(th), 2.0 / s.pf);
        out.push((s.xw + (s.fs - s.xw) * pow(cos(th), 2.0 / s.pf) + s.e * bump(z / s.wf), z));
    }
    for i in 0..=np {
        let z = zf * (1.0 - i as f64 / np as f64);
        out.push((front_x(s, z, false), z));
    }
}

/// A closed outline's cross-sections by height, tabulated (rest shapes are built once per body).
struct Shape {
    rows: Vec<Option<Section>>,
    dy: f64,
    y0: f64,
    y1: f64,
}

impl Shape {
    fn new(outline: &[Vec2], dy: f64, make: impl Fn(f64, f64, f64) -> Section) -> Shape {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in outline {
            lo = lo.min(p.y);
            hi = hi.max(p.y);
        }
        let mut rows = Vec::new();
        // as upstream: the open outline's segments only (no closing chord), y stepped by adding dy
        let mut y = lo;
        while y <= hi {
            let (mut f, mut bk) = (f64::NEG_INFINITY, f64::INFINITY);
            for w in outline.windows(2) {
                let (a, b) = (w[0], w[1]);
                if (a.y > y) == (b.y > y) {
                    continue;
                }
                let x = a.x + ((b.x - a.x) * (y - a.y)) / (b.y - a.y);
                f = f.max(x);
                bk = bk.min(x);
            }
            rows.push(if f > bk { Some(make(y, f, bk)) } else { None });
            y += dy;
        }
        Shape { rows, dy, y0: lo, y1: hi }
    }

    fn at(&self, y: f64) -> Option<Section> {
        let u = (y - self.y0) / self.dy;
        let i = u.floor();
        if !(i >= 0.0 && i < self.rows.len() as f64 - 1.0) {
            return None;
        }
        let i = i as usize;
        let (a, b) = (self.rows[i], self.rows[i + 1]);
        let (Some(a), Some(b)) = (a, b) else { return a.or(b) };
        let t = u - i as f64;
        let l = |p: f64, q: f64| p + (q - p) * t;
        Some(Section { f: l(a.f, b.f), bk: l(a.bk, b.bk), fs: l(a.fs, b.fs), w: l(a.w, b.w), xw: l(a.xw, b.xw), e: l(a.e, b.e), wf: l(a.wf, b.wf), pf: l(a.pf, b.pf) })
    }
}

/// static lines in one style
struct Group {
    lines: Vec<Vec<V3>>,
    color: Rgb,
    width: f64,
    alpha: f64,
}

/// a polyline whose points the jaw carries by weight w (the lower face's skin), and the cheeks' puff by c
struct Skinned {
    a: Vec<V3>,
    w: Vec<f64>,
    c: Vec<f64>,
}

/// everything that only depends on the body, in the rest pose (jaw closed)
struct Rest {
    body: HumanBody,
    tract: HumanVocalTract,
    head: Shape,
    condyle: Vec2,
    /// the lips' patch reaches this far to each side (the shell leaves a hole for it)
    lip_half: f64,
    center: V3,
    shell: Vec<Skinned>,
    fixed: Vec<Group>,
    /// carried by the jaw
    jaw: Vec<Group>,
    /// the chin's midline outline (rest pose): part of the midsagittal section
    chin: Vec<V3>,
    eyes: [V3; 2],
    eye_r: f64,
}

/// template height from a body height (the pharynx below 7 cm is shortened by the body's factor)
fn un_by(k: f64, ph: f64, y: f64) -> f64 {
    if y / k >= 7.0 { y / k } else { 7.0 - (7.0 - y / k) / ph }
}

/// how much of the jaw's rotation a point of the face's skin follows (rest pose, body cm)
fn jaw_weight(k: f64, ph: f64, x: f64, y: f64) -> f64 {
    let xx = x / k;
    let yy = un_by(k, ph, y);
    let wv = 1.0 - smooth(7.6, 9.1, yy); // the cheek above the mouth's corners stays with the skull
    let yb = interp(JAW_BORDER, xx);
    let wl = smooth(yb - 1.5, yb + 0.15, yy); // the neck below the jaw stays
    let xr = interp(RAMUS_BACK, yy);
    let wb = smooth(xr - 0.7, xr + 0.9, xx); // and behind the ramus, the ear and the back of the neck
    wv * wl * wb
}

/// How much of the cheeks' puff a point of the face's skin takes (rest pose, body cm): a mound
/// behind the mouth's corners, over the buccinators, fading out before the lips, the nose and the
/// jaw's lower border.
fn cheek_weight(k: f64, ph: f64, x: f64, y: f64) -> f64 {
    let xx = x / k;
    let yy = un_by(k, ph, y);
    let r2 = ((xx - 5.2) / 2.3).powi(2) + ((yy - 8.3) / 2.4).powi(2);
    if r2 < 1.0 { (1.0 - r2) * (1.0 - r2) } else { 0.0 }
}

/// the cheeks' push at a point (rest pose): (dx, dz) for its weight c, side of the face z and the puff
fn puff_at(k: f64, c: f64, z: f64, puff: f64) -> (f64, f64) {
    if c == 0.0 || puff == 0.0 {
        return (0.0, 0.0);
    }
    let m = c * puff * k;
    (PUFF_FWD * m, sign(z) * PUFF_OUT * m * smooth(0.4 * k, 2.6 * k, z.abs()))
}

/// split a polyline into the runs whose points are kept
fn kept_runs(pts: &[V3], keep: &[bool], closed: bool) -> Vec<Vec<V3>> {
    let n = keep.len();
    if keep.iter().all(|&k| k) {
        let mut r = pts.to_vec();
        if closed && !pts.is_empty() {
            r.push(pts[0]);
        }
        return vec![r];
    }
    let mut out = Vec::new();
    // a closed loop starts just after a dropped point, so no run wraps round the seam
    let start = if closed { keep.iter().position(|&k| !k).map_or(0, |i| i + 1) } else { 0 };
    let mut run: Vec<V3> = Vec::new();
    for j in 0..n {
        let i = (start + j) % n;
        if keep[i] {
            run.push(pts[i]);
        } else {
            if run.len() >= 2 {
                out.push(std::mem::take(&mut run));
            }
            run.clear();
        }
    }
    if run.len() >= 2 {
        out.push(run);
    }
    out
}

fn cumulative(p: &[Vec2]) -> Vec<f64> {
    let mut c = Vec::with_capacity(p.len());
    c.push(0.0);
    for i in 1..p.len() {
        c.push(c[i - 1] + dist(p[i], p[i - 1]));
    }
    c
}

/// the point at fraction t of a polyline's length (at least two points)
fn along(p: &[Vec2], cum: &[f64], t: f64) -> Vec2 {
    let s = t * cum[cum.len() - 1];
    let mut j = 0;
    while j + 2 < p.len() && cum[j + 1] < s {
        j += 1;
    }
    let u = (s - cum[j]) / (cum[j + 1] - cum[j]).max(1e-9);
    v(p[j].x + (p[j + 1].x - p[j].x) * u, p[j].y + (p[j + 1].y - p[j].y) * u)
}

/// a polyline resampled to n points evenly along its length (at least two points)
fn resample(p: &[Vec2], n: usize) -> Vec<Vec2> {
    let cum = cumulative(p);
    let total = cum[cum.len() - 1];
    let mut out = Vec::with_capacity(n);
    let mut j = 0;
    for i in 0..n {
        let s = (total * i as f64) / (n as f64 - 1.0);
        while j + 2 < p.len() && cum[j + 1] < s {
            j += 1;
        }
        let t = (s - cum[j]) / (cum[j + 1] - cum[j]).max(1e-9);
        out.push(v(p[j].x + (p[j + 1].x - p[j].x) * t, p[j].y + (p[j + 1].y - p[j].y) * t));
    }
    out
}

/// Chaikin corner cutting of a closed outline (vector.ts chaikin: the ends meet)
fn closed_chaikin(p: &[Vec2], it: usize) -> Vec<Vec2> {
    let mut q: Vec<Vec2> = if p.len() > 1 && p[0] == p[p.len() - 1] { p[..p.len() - 1].to_vec() } else { p.to_vec() };
    for _ in 0..it {
        let n = q.len();
        let mut o = Vec::with_capacity(2 * n);
        for i in 0..n {
            let (a, b) = (q[i], q[(i + 1) % n]);
            o.push(v(a.x * 0.75 + b.x * 0.25, a.y * 0.75 + b.y * 0.25));
            o.push(v(a.x * 0.25 + b.x * 0.75, a.y * 0.25 + b.y * 0.75));
        }
        q = o;
    }
    if let Some(&f) = q.first() {
        q.push(f);
    }
    q
}

/// an outline that head.rs closed (its first point appended) without that point again
fn unclosed(p: &[Vec2]) -> &[Vec2] {
    if p.len() > 1 && p[0] == p[p.len() - 1] { &p[..p.len() - 1] } else { p }
}

fn flat(pts: &[Vec2], z: f64) -> Vec<V3> {
    pts.iter().map(|p| [p.x, p.y, z]).collect()
}

fn rot_xy(x: f64, y: f64, c: Vec2, ang: f64) -> (f64, f64) {
    let (dx, dy, cs, sn) = (x - c.x, y - c.y, cos(ang), sin(ang));
    (c.x + dx * cs - dy * sn, c.y + dx * sn + dy * cs)
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm3(a: V3) -> V3 {
    let l = hyp3(a[0], a[1], a[2]);
    let l = if l == 0.0 { 1.0 } else { l };
    [a[0] / l, a[1] / l, a[2] / l]
}
fn scale3(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// the jaw's rotation (radians, about the condyle) for an opening at the incisors (profile.ts jawAngle)
fn jaw_angle(t: &HumanVocalTract, jaw: f64) -> f64 {
    (-jaw.clamp(-0.2, 3.0) * t.scale()) / dist(t.p(-2.5, 10.5), t.p(6.95, 7.75))
}

/// each telemetry node's distance from the glottis (cm) (analysis.ts nodeS)
fn node_s(t: &Tele) -> Vec<f64> {
    let mut s = Vec::with_capacity(t.n_ph + t.n_or);
    for i in 0..t.n_ph {
        s.push((i as f64 + 0.5) / t.n_ph as f64 * t.ph_len);
    }
    for i in 0..t.n_or {
        s.push(t.ph_len + (i as f64 + 0.5) / t.n_or as f64 * t.or_len);
    }
    s
}

/// the value at the node nearest s (anatomy3d.ts nodeValueAtS)
fn node_value(values: &[f32], ns: &[f64], s: f64) -> f64 {
    let (mut best, mut bd) = (0, f64::INFINITY);
    for (i, x) in ns.iter().enumerate() {
        let d = (x - s).abs();
        if d < bd {
            bd = d;
            best = i;
        }
    }
    values.get(best).copied().unwrap_or(0.0) as f64
}

/// the head at rest: the jaw and lips closed (what its shapes are built for)
pub const REST_ARTIC: HumanArtic = HumanArtic { jaw: 0.0, lip_ap: 0.0, labiodental: 0.0, ..NEUTRAL };

// ---- the rest pose (buildRest) -----------------------------------------------------------------------

fn build_rest(body: HumanBody) -> Rest {
    let mut tract = HumanVocalTract::new(body);
    let k = tract.scale();
    let ph = body.pharynx;
    let b = |x: f64, y: f64| v(x * k, (if y < 7.0 { 7.0 - (7.0 - y) * ph } else { y }) * k);
    let by = |yy: f64| b(0.0, yy).y;
    // jaw closed, lips together
    let frame = tract.compute_new(&REST_ARTIC);
    let tract = tract;
    let p = |x: f64, y: f64| tract.p(x, y);
    let prof = head::head(&tract, &frame, &REST_ARTIC);
    let mut skin = prof.get("skin_lower").to_vec();
    skin.extend_from_slice(prof.get("skin_upper"));
    let head = Shape::new(&skin, 0.08 * k, |y, f, bk| {
        let yy = un_by(k, ph, y);
        let plane = if (3.4..=16.1).contains(&yy) { interp(PLANE, yy) * k } else { f64::INFINITY };
        let fs = f.min(plane);
        let pf = 2.2 + 0.4 * smooth(2.5, 3.5, yy) * (1.0 - smooth(17.0, 18.5, yy));
        Section { f, bk, fs, w: interp(WIDTH, yy) * k, xw: bk + (fs - bk) * interp(WIDEST, yy), e: f - fs, wf: interp(FEATURE, yy) * k, pf }
    });
    let condyle = p(-2.5, 10.5);
    let lip_top = frame.upper_lip[frame.upper_lip.len() - 1].y;
    let lip_bottom = frame.lower_lip[frame.lower_lip.len() - 1].y;
    let lip_half = LIP_HALF * k;
    let in_lips = |x: f64, y: f64, z: f64, s: &Section| y > lip_bottom && y < lip_top && z.abs() < lip_half && x > s.xw;

    // ---- the head's shell: rings by height, verticals over the face, meridians round the back
    let mut shell: Vec<Skinned> = Vec::new();
    let mut add_shell = |pts: &[V3], keep: &[bool], closed: bool| {
        for run in kept_runs(pts, keep, closed) {
            if run.len() < 2 {
                continue;
            }
            let w = run.iter().map(|q| jaw_weight(k, ph, q[0], q[1])).collect();
            let c = run.iter().map(|q| cheek_weight(k, ph, q[0], q[1])).collect();
            shell.push(Skinned { a: run, w, c });
        }
    };
    let mut half: Vec<(f64, f64)> = Vec::new();
    let ring_step = 1.4 * k;
    let mut y = head.y0 + 0.25 * k;
    while y < head.y1 - 0.2 * k {
        if let Some(s) = head.at(y)
            && s.w >= 0.2 * k
        {
            half_ring(&s, (0.6 * s.w).min(3.6 * k), &mut half);
            let n = half.len();
            // right side from the back to the front, then the left side back again (no doubled ends)
            let mut pts: Vec<V3> = half.iter().map(|&(x, z)| [x, y, z]).collect();
            for i in (1..n - 1).rev() {
                pts.push([half[i].0, y, -half[i].1]);
            }
            let keep: Vec<bool> = pts.iter().map(|q| !in_lips(q[0], y, q[2], &s)).collect();
            add_shell(&pts, &keep, true);
        }
        y += ring_step;
    }
    let vstep = 0.3 * k;
    for z in [-3.6, -2.4, -1.2, 1.2, 2.4, 3.6].map(|q| q * k) {
        let (mut pts, mut keep): (Vec<V3>, Vec<bool>) = (Vec::new(), Vec::new());
        let mut y = head.y0 + 0.1 * k;
        while y <= head.y1 {
            match head.at(y) {
                Some(s) if z.abs() <= 0.97 * s.w => {
                    let x = front_x(&s, z, false);
                    pts.push([x, y, z]);
                    keep.push(!in_lips(x, y, z, &s));
                }
                _ => {
                    add_shell(&pts, &keep, false);
                    pts.clear();
                    keep.clear();
                }
            }
            y += vstep;
        }
        add_shell(&pts, &keep, false);
    }
    for th in [0.5, 0.8].map(|q| q * PI) {
        for side in [1.0, -1.0] {
            let mut pts: Vec<V3> = Vec::new();
            let mut y = head.y0 + 0.1 * k;
            while y <= head.y1 {
                if let Some(s) = head.at(y)
                    && s.w >= 0.2 * k
                {
                    pts.push([s.xw - (s.xw - s.bk) * pow(cos(th).abs(), 2.0 / PB), y, side * s.w * pow(sin(th), 2.0 / PB)]);
                }
                y += vstep;
            }
            let keep = vec![true; pts.len()];
            add_shell(&pts, &keep, false);
        }
    }

    let mut fixed: Vec<Group> = Vec::new();
    let mut jaw: Vec<Group> = Vec::new();
    let group = |into: &mut Vec<Group>, color: Rgb, width: f64, alpha: f64, fill: &dyn Fn(&mut Lines)| {
        let mut l = Lines::default();
        fill(&mut l);
        into.push(Group { lines: l.lines, color, width, alpha });
    };
    // a template outline on the side of the head, standing out from it by `off` (body cm)
    let on_side = |l: &mut Lines, pts: &[(f64, f64)], off: &dyn Fn(usize, usize) -> f64, side: f64| {
        let curve = catmull_rom(&pts.iter().map(|&(x, y)| b(x, y)).collect::<Vec<_>>(), 4);
        let n = curve.len();
        for (i, q) in curve.iter().enumerate() {
            let sz = head.at(q.y).map_or(0.0, |s| side_z(&s, q.x));
            l.p(q.x, q.y, side * (sz + off(i, n)));
        }
        l.end(false);
    };

    // ---- ears
    group(&mut fixed, BLUE_DIM, 1.05, 0.9, &|l| {
        for side in [1.0, -1.0] {
            on_side(l, &[(-2.55, 13.4), (-2.85, 14.75), (-3.65, 15.45), (-4.6, 15.25), (-5.2, 14.25), (-5.4, 12.8), (-5.05, 11.3), (-4.55, 10.2), (-3.95, 9.55), (-3.35, 9.65), (-3.0, 10.35)], &|i, n| (0.25 + 1.2 * pow(sin((PI * i as f64) / (n as f64 - 1.0)), 1.5)) * k, side);
            on_side(l, &[(-3.15, 14.3), (-3.95, 14.45), (-4.55, 13.5), (-4.6, 12.1), (-4.15, 11.05)], &|_, _| 0.55 * k, side);
            on_side(l, &[(-2.7, 11.2), (-2.55, 11.85), (-2.75, 12.35)], &|_, _| 0.35 * k, side);
            let concha: Vec<(f64, f64)> = (0..=16).map(|i| (-3.5 + 0.6 * cos((i as f64 / 16.0) * PI * 2.0), 12.0 + 0.85 * sin((i as f64 / 16.0) * PI * 2.0))).collect();
            on_side(l, &concha, &|_, _| 0.12 * k, side);
        }
    });
    // ---- the nose's sides and wings, so it reads from the front
    group(&mut fixed, BLUE_MID, 1.0, 0.8, &|l| {
        for side in [1.0, -1.0] {
            let mut yy = 14.6;
            while yy >= 11.3 {
                let y = by(yy);
                if let Some(s) = head.at(y) {
                    let z = side * (0.3 + (1.05 * (14.6 - yy)) / 3.3) * k;
                    l.p(front_x(&s, z, false), y, z);
                }
                yy -= 0.15;
            }
            l.end(false);
            for (x, yy, z) in [(7.95, 11.05, 0.95), (7.4, 11.15, 1.45), (7.25, 11.6, 1.55), (7.55, 12.1, 1.35), (8.2, 12.15, 1.0)] {
                l.p(x * k, by(yy), side * z * k);
            }
            l.end(false);
        }
    });
    // ---- nostrils, under the tip of the nose
    group(&mut fixed, BLUE_MID, 1.0, 0.9, &|l| {
        for side in [1.0, -1.0] {
            l.ellipse([8.05 * k, by(10.98), side * 0.62 * k], [0.42 * k, 0.04 * k, 0.0], [0.0, 0.0, 0.26 * k], 16, 0.0, 2.0 * PI);
        }
    });

    // ---- brain: rings and meridians over the 2D outline (the skull and its base stay on the midline)
    let brain = Shape::new(unclosed(prof.get("brain")), 0.08 * k, |y, f, bk| Section { f, bk, fs: f, w: interp(BRAIN_WIDTH, un_by(k, ph, y)) * k, xw: bk + (f - bk) * 0.48, e: 0.0, wf: 1.0, pf: 2.3 });
    let brain_x = |s: &Section, c: f64| {
        let p = if c >= 0.0 { s.pf } else { PB };
        (if c >= 0.0 { s.xw + (s.fs - s.xw) * pow(c, 2.0 / p) } else { s.xw - (s.xw - s.bk) * pow(-c, 2.0 / p) }, p)
    };
    group(&mut fixed, BLUE_MID, 0.85, 0.32, &|l| {
        let mut y = brain.y0 + 0.6 * k;
        while y < brain.y1 - 0.15 * k {
            if let Some(s) = brain.at(y) {
                for i in 0..=48 {
                    let th = (i as f64 / 48.0) * PI * 2.0;
                    let (c, sn) = (cos(th), sin(th));
                    let (x, p) = brain_x(&s, c);
                    l.p(x, y, sign(sn) * s.w * pow(sn.abs(), 2.0 / p));
                }
                l.end(false);
            }
            y += 1.5 * k;
        }
        for th in [0.3, 0.7].map(|q| q * PI) {
            for side in [1.0, -1.0] {
                let mut y = brain.y0;
                while y <= brain.y1 {
                    if let Some(s) = brain.at(y) {
                        let (c, sn) = (cos(th), sin(th));
                        let (x, p) = brain_x(&s, c);
                        l.p(x, y, side * s.w * pow(sn, 2.0 / p));
                    }
                    y += 0.3 * k;
                }
                l.end(false);
            }
        }
    });

    // ---- cervical vertebrae: bodies, arches, processes; the spinal cord through them
    let wall_x = |y: f64| -1.2 - 0.025 * y;
    group(&mut fixed, BLUE_DIM, 0.9, 0.6, &|l| {
        for i in 0..9 {
            let y0 = -4.4 + i as f64 * 1.75;
            if y0 > 10.5 {
                break;
            }
            let x0 = wall_x(y0) - 2.25;
            let (lo, hi) = (p(x0, y0 + 0.08), p(x0, y0 + 1.32));
            let (cx, rx, rz) = (p(x0 + 0.8, 0.0).x, 0.8 * k, 1.05 * k);
            for y in [lo.y, hi.y] {
                l.ellipse([cx, y, 0.0], [rx, 0.0, 0.0], [0.0, 0.0, rz], 24, 0.0, 2.0 * PI);
            }
            for a in [0.25, 0.75, 1.25, 1.75].map(|q| q * PI) {
                l.p(cx + rx * cos(a), lo.y, rz * sin(a)).p(cx + rx * cos(a), hi.y, rz * sin(a)).end(false);
            }
            let (ym, ax) = ((lo.y + hi.y) / 2.0, cx - 2.15 * k);
            l.ellipse([ax, ym, 0.0], [0.72 * k, 0.0, 0.0], [0.0, 0.0, 0.88 * k], 20, 0.0, 2.0 * PI);
            for s in [1.0, -1.0] {
                l.p(cx - 0.7 * k, ym, s * 0.55 * k).p(ax + 0.45 * k, ym, s * 0.72 * k).end(false);
                l.p(cx - 0.5 * k, ym, s * 0.95 * k).p(cx - 0.9 * k, ym - 0.1 * k, s * 2.3 * k).end(false);
            }
            l.p(ax - 0.72 * k, ym, 0.0).p(ax - 1.8 * k, ym - 0.55 * k, 0.0).end(false);
        }
    });
    group(&mut fixed, BLUE_DIM, 0.85, 0.5, &|l| {
        let cx = p(-4.9, 0.0).x;
        let mut y = -4.4;
        while y <= 11.0 {
            l.ellipse([cx, p(0.0, y).y, 0.0], [0.42 * k, 0.0, 0.0], [0.0, 0.0, 0.6 * k], 16, 0.0, 2.0 * PI);
            y += 1.75;
        }
        for s in [1.0, -1.0] {
            l.p(cx, p(0.0, -4.6).y, s * 0.6 * k).p(cx, p(0.0, 11.4).y, s * 0.6 * k).end(false);
        }
    });

    // ---- nasal cavity: the septum is the 2D outline; its side walls and the turbinates beside it
    // (profile.ts's turbinate ellipses have 40 segments; head.rs draws them with 48)
    let turbinates: Vec<Vec<Vec2>> = [(3.0, 11.45, 2.1, 0.32), (3.5, 12.45, 1.9, 0.3), (4.0, 13.3, 1.45, 0.22)].iter().map(|&(cx, cy, rx, ry)| head::ellipse(b(cx, cy), rx * k, ry * k, -0.04, 40)).collect();
    let nasal = unclosed(prof.get("nasal"));
    group(&mut fixed, BLUE_DIM, 0.9, 0.7, &|l| {
        for s in [1.0, -1.0] {
            for q in nasal {
                l.p(q.x, q.y, s * 1.2 * k);
            }
            l.end(true);
            for tb in &turbinates {
                for q in tb {
                    l.p(q.x, q.y, s * 0.95 * k);
                }
                l.end(false);
            }
        }
    });

    // ---- upper teeth on their arch, the palate's vault between them
    let (up_front, up_depth, up_half) = (p(7.3, 0.0).x, 4.2 * k, 2.65 * k);
    group(&mut fixed, BLUE, 1.0, 0.8, &|l| teeth(l, k, up_front, up_depth, up_half, &UPPER_TEETH, &|u| (7.95 + 0.3 * u * u) * k, 1.0));
    let pal_oral = prof.get("pal_oral");
    group(&mut fixed, BLUE_MID, 1.0, 0.6, &|l| {
        for i in [0, 2, 4, 5, 6, 7] {
            let m = pal_oral[i];
            // the arch's half-width at this depth, inside the teeth
            let u = ((up_front - m.x) / up_depth).max(0.0);
            let za = (if u >= 1.0 { up_half } else { up_half * pow(u, 1.0 / 1.85) }) - 0.45 * k;
            let ya = (8.95 + 0.3 * (za / up_half).min(1.0).powi(2)) * k;
            if za < 0.6 * k || m.y < ya + 0.15 * k {
                continue;
            }
            for j in 0..=20 {
                let z = za * (j as f64 / 10.0 - 1.0);
                l.p(m.x, ya + (m.y - ya) * pow((1.0 - pow(z.abs() / za, 2.4)).max(0.0), 0.7), z);
            }
            l.end(false);
        }
    });

    // ---- the mandible (rest pose; the jaw turns it about the condyles)
    let m3 = |x: f64, y: f64, z: f64| -> V3 {
        let q = p(x, y);
        [q.x, q.y, z * k]
    };
    // a smooth curve through mandible landmarks (template x, y and z)
    let mline = |l: &mut Lines, pts: &[(f64, f64, f64)], side: f64| {
        let q: Vec<V3> = pts.iter().map(|&(x, y, z)| m3(x, y, side * z)).collect();
        for i in 0..q.len() - 1 {
            let (p0, p1, p2, p3) = (q[i.saturating_sub(1)], q[i], q[i + 1], q[(i + 2).min(q.len() - 1)]);
            for j in 0..4 {
                let t = j as f64 / 4.0;
                let (t2, t3) = (t * t, t * t * t);
                let c = |a: f64, b: f64, cc: f64, d: f64| 0.5 * (2.0 * b + (-a + cc) * t + (2.0 * a - 5.0 * b + 4.0 * cc - d) * t2 + (-a + 3.0 * b - 3.0 * cc + d) * t3);
                l.p(c(p0[0], p1[0], p2[0], p3[0]), c(p0[1], p1[1], p2[1], p3[1]), c(p0[2], p1[2], p2[2], p3[2]));
            }
        }
        l.pv(q[q.len() - 1]);
        l.end(false);
    };
    group(&mut jaw, RED, 1.25, 0.9, &|l| {
        for side in [1.0, -1.0] {
            // lower border, then the ramus up to the condyle
            mline(l, &[(6.4, 4.6, 0.0), (5.6, 4.45, 1.5), (4.5, 4.4, 2.6), (3.2, 4.5, 3.5), (1.8, 4.85, 4.15), (0.4, 5.6, 4.6), (-0.55, 6.6, 4.85), (-0.9, 7.6, 4.9), (-1.45, 8.9, 4.95), (-1.9, 9.7, 5.0), (-2.15, 10.2, 5.0)], side);
            // condyle neck forward, the notch, the coronoid and the ramus' front edge down to the teeth
            mline(l, &[(-1.8, 10.25, 4.95), (-0.9, 9.4, 4.85), (0.15, 10.1, 4.6), (0.6, 8.9, 4.35), (1.1, 7.7, 4.0), (1.9, 7.2, 3.55)], side);
            let c = m3(-2.5, 10.5, side * 4.95);
            l.ellipse(c, [0.45 * k, 0.0, 0.0], [0.0, 0.12 * k, 0.85 * k], 16, 0.0, 2.0 * PI);
        }
    });
    group(&mut jaw, RED, 1.0, 0.55, &|l| {
        for side in [1.0, -1.0] {
            // the alveolar border along the lower teeth, and the body's height at a few places
            mline(l, &[(1.9, 7.2, 3.55), (3.0, 7.15, 3.15), (4.3, 7.1, 2.6), (5.4, 7.05, 1.85), (6.2, 7.05, 1.05), (6.72, 7.15, 0.0)], side);
            for (xa, za, xb, yb, zb) in [(3.0, 3.15, 3.2, 4.5, 3.5), (5.4, 1.85, 5.6, 4.45, 1.5), (1.9, 3.55, 1.8, 4.85, 4.15)] {
                mline(l, &[(xa, 7.15, za), ((xa + xb) / 2.0, 5.9, (za + zb) / 2.0 + 0.15), (xb, yb, zb)], side);
            }
        }
    });
    // the chin on the midline: the 2D view's jaw outline
    let mut chin_l = Lines::default();
    mline(&mut chin_l, &[(7.25, 6.75, 0.0), (7.4, 5.4, 0.0), (6.4, 4.6, 0.0), (5.6, 5.0, 0.0), (5.9, 6.2, 0.0), (6.45, 6.55, 0.0)], 1.0);
    let chin = chin_l.lines.swap_remove(0);
    let (lo_front, lo_depth, lo_half) = (p(6.98, 0.0).x, 4.0 * k, 2.5 * k);
    group(&mut jaw, BLUE, 1.0, 0.8, &|l| teeth(l, k, lo_front, lo_depth, lo_half, &LOWER_TEETH, &|u| (7.75 + 0.45 * pow(u, 1.5)) * k, -1.0));

    // eyes: the 2D view draws one on the midline; here they sit either side of the nose
    let eye_c = b(6.15, 15.35);
    let center = [0.3 * k, (head.y0 + head.y1) / 2.0, 0.0];
    Rest {
        body,
        tract,
        head,
        condyle,
        lip_half,
        center,
        shell,
        fixed,
        jaw,
        chin,
        eyes: [[eye_c.x, eye_c.y, 3.15 * k], [eye_c.x, eye_c.y, -3.15 * k]],
        eye_r: 1.05 * k,
    }
}

/// the arch x(z) = front - depth (|z|/halfW)^1.85, sampled along its length (as (x, z) in a Vec2)
fn arch(front: f64, depth: f64, half_w: f64) -> (Vec<Vec2>, Vec<f64>) {
    let pts: Vec<Vec2> = (0..=60)
        .map(|i| {
            let z = (half_w * i as f64) / 60.0;
            v(front - depth * pow(z / half_w, 1.85), z)
        })
        .collect();
    let cum = cumulative(&pts);
    (pts, cum)
}

/// teeth on an arch: each crown's face towards the lips and cheeks, and its biting surface
#[allow(clippy::too_many_arguments)]
fn teeth(l: &mut Lines, k: f64, front: f64, depth: f64, half_w: f64, spec: &[(f64, f64, f64)], occ: &dyn Fn(f64) -> f64, dir: f64) {
    let (ap, ac) = arch(front, depth, half_w);
    let len = ac[ac.len() - 1];
    let total: f64 = spec.iter().map(|q| q.0).sum();
    let scale = (0.97 * len) / (total * k);
    for side in [1.0, -1.0] {
        let mut s0 = 0.0;
        for &(w0, h0, th0) in spec {
            let (w, h, th) = (w0 * k * scale, h0 * k, th0 * k);
            let tc = (s0 + w / 2.0) / len;
            s0 += w;
            let c = along(&ap, &ac, tc);
            let (c1, c0) = (along(&ap, &ac, (tc + 0.01).min(1.0)), along(&ap, &ac, (tc - 0.01).max(0.0)));
            // tangent along the arch (x, z) and the outward normal
            let (mut tx, mut tz) = (c1.x - c0.x, c1.y - c0.y);
            let tl = (tx * tx + tz * tz).sqrt();
            let tl = if tl == 0.0 { 1.0 } else { tl };
            tx /= tl;
            tz /= tl;
            let (nx, nz) = (tz, -tx); // outward (front at the midline)
            let y0 = occ(c.y / half_w);
            let p3 = |u: f64, vv: f64, inward: f64| -> V3 { [c.x + tx * u - nx * inward, y0 + dir * vv, side * (c.y + tz * u - nz * inward)] };
            // the face towards the lips and cheeks: flat biting edge, narrowing to the gum
            for (u, vv) in [(-0.5, 0.0), (-0.5, 0.55), (-0.38, 1.0), (0.0, 1.08), (0.38, 1.0), (0.5, 0.55), (0.5, 0.0)] {
                l.pv(p3(u * w, vv * h, 0.0));
            }
            l.end(true);
            // the biting surface
            for (u, vv) in [(-0.45, 0.1), (0.45, 0.1), (0.45, 0.9), (-0.45, 0.9)] {
                l.pv(p3(u * w, 0.0, vv * th));
            }
            l.end(true);
        }
    }
}

// ---- the inputs ---------------------------------------------------------------------------------------

/// The camera, in body cm, given by the caller each frame (it looks from `eye` at `target`).
#[derive(Clone, Copy, Debug)]
pub struct Camera3 {
    pub eye: [f64; 3],
    pub target: [f64; 3],
}

/// The face's expression (expression.ts): what the lines need of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Face3 {
    /// cheeks: 0 at rest, 1 fully puffed
    pub puff: f64,
    /// brows: +1 raised, -1 lowered and knit
    pub brow: f64,
    /// eyelids: 0 open, 1 shut
    pub lid: f64,
    /// extra gaze pitch (radians up): the eyes roll up on high notes
    pub look_up: f64,
    /// the head's chin up (+) or down, radians
    pub nod: f64,
    /// the head tilted towards its right shoulder (+), radians
    pub tilt: f64,
}

/// Where the eyes look (profile.ts Gaze): pitch up (+), yaw towards +z.
#[derive(Clone, Copy, Debug, Default)]
pub struct Gaze3 {
    pub pitch: f64,
    pub yaw: f64,
}

/// The view's switches (anatomy.ts ViewFlags), by default as the desktop store starts them.
#[derive(Clone, Copy, Debug)]
pub struct View3 {
    /// the airway's rings lit by the sound pressure there
    pub pressure: bool,
    /// airflow streaks
    pub particles: bool,
    /// the airway's rings brighter (without pressure)
    pub grid: bool,
    /// the ring at the narrowest constriction
    pub calipers: bool,
}
impl Default for View3 {
    fn default() -> Self {
        View3 { pressure: true, particles: true, grid: false, calipers: true }
    }
}

/// the narrowest constriction this frame (for a measurement label), body cm, in the head's frame
#[derive(Clone, Copy, Debug)]
pub struct Caliper {
    pub at: [f64; 3],
    pub area: f64,
}

struct Particle {
    s: f64,
    u: f64,
    v: f64,
    life: f64,
    prev: Option<V3>,
}

/// what the tongue, jaw and lips looked like a moment ago
struct Echo {
    t: f64,
    lines: Vec<(Vec<V3>, Rgb)>,
}

const RING_MAX: usize = 80;
/// the airway's cross-sections this frame: centre, the grid line's direction, half-gap, half-width
struct Ring {
    n: usize,
    s: [f64; RING_MAX],
    cx: [f64; RING_MAX],
    cy: [f64; RING_MAX],
    ux: [f64; RING_MAX],
    uy: [f64; RING_MAX],
    a: [f64; RING_MAX],
    b: [f64; RING_MAX],
}

/// The lips' patch for a frame (anatomy3d.ts lipPatch): `pt` gives its points.
struct LipPatch {
    up: Vec<Vec2>,
    lo: Vec<Vec2>,
    cu: Vec<f64>,
    cl: Vec<f64>,
    ul: Vec2,
    ll: Vec2,
    yc: f64,
    bulge0u: f64,
    bulge0l: f64,
    avg0: f64,
    y_top: f64,
    y_bot: f64,
    /// the opening's half-width and the patch's
    wm: f64,
    wl: f64,
    /// the lips are apart in the engine's frame
    open: bool,
    k: f64,
    ph: f64,
    c: Vec2,
    phi: f64,
    puff: f64,
}

impl LipPatch {
    fn new(rest: &Rest, f: &HumanFrame, a: &HumanArtic, phi: f64, puff: f64) -> LipPatch {
        let k = rest.tract.scale();
        let c = rest.condyle;
        let wl = rest.lip_half;
        let wm = (0.3 * k).max(((1.1 + (rest.body.lip_width - 1.1) * clamp01(a.lip_width)) * k) / 2.0);
        let up: Vec<Vec2> = f.upper_lip[6..].to_vec(); // edge to nose
        let lo: Vec<Vec2> = f.lower_lip[6..].iter().map(|q| rotate_about(*q, c, -phi)).collect(); // edge to chin, as if the jaw were closed
        let (cu, cl) = (cumulative(&up), cumulative(&lo));
        let (ul, ll) = (up[0], lo[0]);
        let yc = (ul.y + ll.y) / 2.0;
        let base = |y: f64| rest.head.at(y).map_or(0.0, |s| front_x(&s, 0.0, true));
        let (bulge0u, bulge0l) = (ul.x - base(ul.y), ll.x - base(ll.y));
        let avg0 = (bulge0u + bulge0l) / 2.0;
        let (y_top, y_bot) = (up[up.len() - 1].y, lo[lo.len() - 1].y);
        let open = f.upper_lip[6].y - f.lower_lip[6].y > 0.02 * k;
        LipPatch { up, lo, cu, cl, ul, ll, yc, bulge0u, bulge0l, avg0, y_top, y_bot, wm, wl, open, k, ph: rest.body.pharynx, c, phi, puff }
    }

    /// a point of the patch: upper or lower lip, t from the edge (0) to the patch's far edge (1), at z
    fn pt(&self, head: &Shape, upper: bool, t: f64, z: f64) -> V3 {
        let base = |y: f64, z: f64| head.at(y).map_or(0.0, |s| front_x(&s, z, true));
        let sz = (1.0 - (z / self.wm).powi(2)).max(0.0).sqrt();
        let m = if upper { along(&self.up, &self.cu, t) } else { along(&self.lo, &self.cl, t) };
        let (edge, far) = if upper { (self.ul, self.y_top) } else { (self.ll, self.y_bot) };
        let ye = self.yc + (edge.y - self.yc) * sz;
        let span = far - edge.y;
        let y = ye + ((m.y - edge.y) * (far - ye)) / (if span.abs() < 1e-4 { 1e-4 } else { span });
        let g = pow((1.0 - (z / self.wl).powi(2)).max(0.0), 1.5);
        let bulge = m.x - base(m.y, 0.0) + (self.avg0 - if upper { self.bulge0u } else { self.bulge0l }) * (1.0 - sz) * (1.0 - t);
        let x = base(y, z) + bulge * g;
        let natural = if upper { 0.5 * (1.0 - sz) * (1.0 - t) } else { 0.5 * (1.0 + sz) + 0.5 * (1.0 - sz) * t };
        let w = natural + (jaw_weight(self.k, self.ph, x, y) - natural) * smooth(self.wm, self.wl, z.abs());
        // the cheeks' puff, as the shell beside the patch takes it
        let (dx, dz) = puff_at(self.k, cheek_weight(self.k, self.ph, x, y), z, self.puff);
        let (rx, ry) = if w != 0.0 { rot_xy(x + dx, y, self.c, self.phi * w) } else { (x + dx, y) };
        [rx, ry, z + dz]
    }

    fn row(&self, head: &Shape, out: &mut Poly, upper: bool, t: &dyn Fn(f64) -> f64, z0: f64, z1: f64, n: usize) {
        out.reset();
        for i in 0..=n {
            let z = z0 + ((z1 - z0) * i as f64) / n as f64;
            out.pv(self.pt(head, upper, t(z), z));
        }
    }
}

/// The 3D head (anatomy3d.ts Anatomy3D): keeps the body's rest shapes and what moves with time
/// (the airflow's particles, the outlines' afterglow).
pub struct Anatomy3D {
    rest: Option<Rest>,
    clock: f64,
    tmp: Poly,
    particles: Vec<Particle>,
    echoes: Vec<Echo>,
    last_echo: f64,
    spark_seed: u64,
    rng: u32,
    ring: Ring,
    /// the body's scale this frame
    k: f64,
    /// the camera in the head's own frame (the head nods and tilts under it)
    eye: V3,
    /// the head's turn this frame: world = pivot + turn (p - pivot)
    turn: [[f64; 3]; 3],
    pivot: V3,
    /// the depth fog's near and far (view depth, body cm): fully bright to near, black at far
    fog: (f64, f64),
    /// the narrowest constriction this frame (with the calipers on)
    pub caliper: Option<Caliper>,
}

impl Default for Anatomy3D {
    fn default() -> Self {
        Anatomy3D::new()
    }
}

impl Anatomy3D {
    pub fn new() -> Anatomy3D {
        let mut a = Anatomy3D {
            rest: None,
            clock: 0.0,
            tmp: Poly { a: Vec::with_capacity(256) },
            particles: Vec::with_capacity(200),
            echoes: Vec::new(),
            last_echo: -1.0,
            spark_seed: 7,
            rng: 0x9e37_79b9,
            ring: Ring { n: 0, s: [0.0; RING_MAX], cx: [0.0; RING_MAX], cy: [0.0; RING_MAX], ux: [0.0; RING_MAX], uy: [0.0; RING_MAX], a: [0.0; RING_MAX], b: [0.0; RING_MAX] },
            k: 1.0,
            eye: [0.0; 3],
            turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            pivot: [0.0; 3],
            fog: (50.0, 100.0),
            caliper: None,
        };
        for _ in 0..200 {
            let (s, u, w, life) = (a.random() * 17.0, a.random() * 2.0 - 1.0, a.random() * 2.0 - 1.0, a.random());
            a.particles.push(Particle { s, u, v: w, life, prev: None });
        }
        a
    }

    /// 0..1 (upstream uses Math.random; a small xorshift here)
    fn random(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x as f64 / 4294967296.0
    }

    fn rest_for(&mut self, body: &HumanBody) -> Rest {
        match self.rest.take() {
            Some(r) if r.body == *body => r,
            _ => build_rest(*body),
        }
    }

    /// forget the motion so far (a replay jumped): the outline echoes and the airflow's trails
    pub fn reset_motion(&mut self) {
        self.echoes.clear();
        self.last_echo = -1.0;
        for p in &mut self.particles {
            p.prev = None;
        }
    }

    /// The head's centre (the camera's target) and the camera's distance for this body
    /// (anatomy3d.ts poses): the distance fits a male's head at the 24 degree field of view, so
    /// bodies compare; `aspect` is the view's width over its height.
    pub fn target_and_distance(&mut self, body: &HumanBody, aspect: f64) -> ([f64; 3], f64) {
        let r = self.rest_for(body);
        let half = tan((FOV_DEG * PI) / 360.0);
        let d = 1.1 * (15.2 / half).max(11.0 / (half * aspect.max(0.3)));
        let c = r.center;
        self.rest = Some(r);
        (c, d)
    }

    /// The turned "home" view's eye (anatomy3d.ts poses home): `az` 0.62 shows the face to the right
    /// (pi - 0.62 to the left), 0 is the 2D view's side, pi/2 straight at the face; el 0.2 above.
    pub fn eye_at(target: [f64; 3], d: f64, az: f64, el: f64) -> [f64; 3] {
        [target[0] + sin(az) * cos(el) * d, target[1] + sin(el) * d, target[2] + cos(az) * cos(el) * d]
    }

    /// a point of the frame (the head's own frame) where it is in the world: turned by the head's
    /// nod and tilt about the top of the neck (upstream's group transform)
    pub fn to_world(&self, p: [f32; 3]) -> [f64; 3] {
        let q = [p[0] as f64 - self.pivot[0], p[1] as f64 - self.pivot[1], p[2] as f64 - self.pivot[2]];
        let m = &self.turn;
        [
            self.pivot[0] + m[0][0] * q[0] + m[0][1] * q[1] + m[0][2] * q[2],
            self.pivot[1] + m[1][0] * q[0] + m[1][1] * q[1] + m[1][2] * q[2],
            self.pivot[2] + m[2][0] * q[0] + m[2][1] * q[1] + m[2][2] * q[2],
        ]
    }

    /// the camera in the head's own frame, this frame
    pub fn eye(&self) -> [f64; 3] {
        self.eye
    }

    /// a direction of the world in the head's own frame (the inverse of the nod and tilt: the transpose)
    pub fn to_head(&self, d: [f64; 3]) -> [f64; 3] {
        let m = &self.turn;
        std::array::from_fn(|i| m[0][i] * d[0] + m[1][i] * d[1] + m[2][i] * d[2])
    }

    /// The depth fog this frame (three.js linear fog, black): near, far as view depth (body cm).
    pub fn fog(&self) -> (f64, f64) {
        self.fog
    }

    /// how bright a point of the frame is after the depth fog (1: in front of the head's middle,
    /// falling to 0 far behind it): multiply its alpha by this
    pub fn fog_at(&self, cam: &Camera3, p: [f32; 3]) -> f32 {
        let w = self.to_world(p);
        let f = norm3(sub3(cam.target, cam.eye));
        let depth = (w[0] - cam.eye[0]) * f[0] + (w[1] - cam.eye[1]) * f[1] + (w[2] - cam.eye[2]) * f[2];
        (1.0 - smooth(self.fog.0, self.fog.1, depth)) as f32
    }

    /// The head nods (chin up) and tilts about the top of the neck: kept as `turn` and `pivot`
    /// (to_world), and the camera brought into the head's frame (what faces it uses that).
    fn head_pose(&mut self, rest: &Rest, k: f64, face: &Face3, cam: &Camera3) {
        self.pivot = [-2.4 * k, rest.head.y0 + 0.42 * (rest.condyle.y - rest.head.y0), 0.0];
        // three.js Euler(tilt, 0, nod) in XYZ order: Rx(tilt) Rz(nod)
        let (cx, sx, cz, sz) = (cos(face.tilt), sin(face.tilt), cos(face.nod), sin(face.nod));
        self.turn = [[cz, -sz, 0.0], [cx * sz, cx * cz, -sx], [sx * sz, sx * cz, cx]];
        let q = sub3(cam.eye, self.pivot);
        let m = &self.turn;
        // the inverse turn is the transpose
        self.eye = [
            self.pivot[0] + m[0][0] * q[0] + m[1][0] * q[1] + m[2][0] * q[2],
            self.pivot[1] + m[0][1] * q[0] + m[1][1] * q[1] + m[2][1] * q[2],
            self.pivot[2] + m[0][2] * q[0] + m[1][2] * q[1] + m[2][2] * q[2],
        ];
    }

    // ---- one frame --------------------------------------------------------------------------------
    /// Everything anatomy3d.ts update() draws for one frame, appended to `out` (the caller clears
    /// it). `body` is the voice's body (the tract `f` and the head `hd` are its: `hd` is
    /// `head::head` for `f` and `a`); `tele` None draws no airflow, echoes, pressure or sparks; `dt`
    /// is the time since the last frame (s).
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, body: &HumanBody, f: &HumanFrame, a: &HumanArtic, hd: &Head, tele: Option<&Tele>, face: &Face3, gaze: &Gaze3, view: &View3, cam: &Camera3, dt: f64, out: &mut Lines3) {
        self.clock += dt;
        let rest = self.rest_for(body);
        let k = rest.tract.scale();
        self.k = k;
        self.head_pose(&rest, k, face, cam);
        let phi = jaw_angle(&rest.tract, a.jaw);
        let c = rest.condyle;
        // dim with depth: full brightness up to just in front of the head's middle
        let d = sub3(cam.eye, rest.center);
        let dd = hyp3(d[0], d[1], d[2]);
        self.fog = (dd - 3.0 * k, dd + 30.0 * k);

        // The midsagittal section is the 2D view's drawing: full on from the side, but seen edge-on
        // (from the front, back or above) its lines pile into one bright bar down the middle, so it
        // fades as the head turns and the 3D shapes take over; the articulators' outlines fade less.
        let to_cam = norm3(sub3(self.eye, rest.center));
        let side = smooth(0.25, 0.8, to_cam[2].abs());
        let cut = 0.22 + 0.78 * side;
        let art_cut = 0.45 + 0.55 * side;
        let rot = |x: f64, y: f64, ang: f64| if ang == 0.0 { (x, y) } else { rot_xy(x, y, c, ang) };

        // ---- the fixed and jaw-carried structures
        out.fixed = true;
        for g in &rest.fixed {
            for l in &g.lines {
                out.line(l, g.color, g.width, g.alpha, false, false);
            }
        }
        out.fixed = false;
        for g in &rest.jaw {
            for l in &g.lines {
                let p = self.tmp.reset();
                for q in l {
                    let (x, y) = rot(q[0], q[1], phi);
                    p.p(x, y, q[2]);
                }
                out.poly(&self.tmp, g.color, g.width, g.alpha, false, false);
            }
        }
        for sk in &rest.shell {
            let p = self.tmp.reset();
            for i in 0..sk.w.len() {
                let z = sk.a[i][2];
                let (dx, dz) = puff_at(k, sk.c[i], z, face.puff);
                let (x, y) = rot(sk.a[i][0] + dx, sk.a[i][1], phi * sk.w[i]);
                p.p(x, y, z + dz);
            }
            out.poly(&self.tmp, BLUE_DIM, 0.85, 0.42, false, false);
        }

        // ---- the midsagittal section, as the 2D view draws it (head.rs closes skull, brain and
        // nasal with their first point, where upstream draws them `close`)
        let mut line = |pts: &[Vec2], c: Rgb, w: f64, alpha: f64, hot: bool| out.line(&flat(pts, 0.0), c, w, alpha, hot, false);
        line(hd.get("inset"), BLUE_DIM, 0.9, 0.5 * cut, false);
        line(hd.get("skull"), BLUE_DIM, 0.9, 0.6 * cut, false);
        line(hd.get("brain"), BLUE_MID, 1.0, 0.75 * cut, false);
        line(hd.get("sulcus"), BLUE_DIM, 0.9, cut, false);
        line(hd.get("nasal"), BLUE_MID, 1.0, cut, false);
        line(hd.get("pal_oral"), BLUE_MID, 1.1, cut, false);
        line(hd.get("pal_nasal"), BLUE_MID, 1.1, cut, false);
        line(hd.get("skin_lower"), BLUE, 1.5, cut, false);
        line(hd.get("skin_upper"), BLUE, 1.5, cut, false);
        line(hd.get("outer_wall"), BLUE, 1.4, cut, true);
        line(&f.inner, BLUE, 1.3, 0.9 * cut, false);
        line(hd.get("glottis_wall"), BLUE, 1.2, 0.8 * cut, false);

        self.eyes(&rest, face, gaze, out);
        self.airway(f, tele, view, k, out);
        self.velum(f, k, out);
        self.epiglottis(f, k, art_cut, out);
        self.larynx(&rest, f, a, k, rest.head.y0, cut, out);

        let tongue_outline = flat(&f.tongue, 0.0);
        let upper_lip = flat(&closed_chaikin(&f.upper_lip, 2), 0.0);
        let lower_lip = flat(&closed_chaikin(&f.lower_lip, 2), 0.0);
        let mouth = self.lips(&rest, f, a, phi, face.puff, out);
        let chin_now: Vec<V3> = rest
            .chin
            .iter()
            .map(|q| {
                let (x, y) = rot(q[0], q[1], phi);
                [x, y, 0.0]
            })
            .collect();

        // afterglow: where the tongue, jaw and lips were a moment ago
        if tele.is_some() && self.clock - self.last_echo >= 0.028 {
            self.last_echo = self.clock;
            let mut lines = vec![(tongue_outline.clone(), GREEN), (chin_now.clone(), RED), (upper_lip.clone(), PINK), (lower_lip.clone(), PINK)];
            if let Some(m) = &mouth {
                lines.push((m.clone(), PINK));
            }
            self.echoes.push(Echo { t: self.clock, lines });
            let clock = self.clock;
            self.echoes.retain(|e| clock - e.t <= 0.12);
        }
        if tele.is_some() {
            // the nearest echo within 16 ms of each age (upstream); at the MPC's ~20 frames a second
            // within 0.6 of a frame instead, and never the same echo twice (as live_rich.rs)
            let tol = 0.016f64.max(dt * 0.6);
            let mut drawn: [Option<usize>; 3] = [None; 3];
            for (i, age) in ECHO_AGES.iter().enumerate() {
                let want = self.clock - age;
                let best = self.echoes.iter().enumerate().filter(|(_, e)| (e.t - want).abs() < tol && e.t < self.clock - 1e-6).min_by(|x, y| (x.1.t - want).abs().total_cmp(&(y.1.t - want).abs())).map(|(j, _)| j);
                let Some(j) = best else { continue };
                if drawn.contains(&Some(j)) {
                    continue;
                }
                drawn[i] = Some(j);
                for (l, col) in &self.echoes[j].lines {
                    out.line(l, *col, 1.0, (0.1 + 0.07 * i as f64) * art_cut, false, false);
                }
            }
        }

        self.tongue(f, a, k, out);
        out.line(&tongue_outline, GREEN, 1.6, art_cut, true, false);
        out.line(&chin_now, RED, 1.5, art_cut, true, false);
        out.line(&upper_lip, PINK, 1.5, art_cut, true, false);
        out.line(&lower_lip, PINK, 1.5, art_cut, true, false);
        out.line(&flat(&closed_chaikin(&f.velum, 3), 0.0), WHITE, 1.25, 0.92 * art_cut, false, false);

        if let Some(t) = tele {
            if view.particles {
                self.draw_particles(f, t, dt, out);
            }
            self.draw_turbulence(f, t, out);
        }
        self.caliper = None;
        if view.calipers {
            self.draw_caliper(f, out);
        }
        self.rest = Some(rest);
    }

    // ---- eyes ---------------------------------------------------------------------------------------
    fn eyes(&mut self, rest: &Rest, e: &Face3, g: &Gaze3, out: &mut Lines3) {
        let cam = self.eye;
        let r = rest.eye_r;
        // where they look: forward, turned by the gaze (yaw towards +z, pitch up), lifted on a high note
        let pitch = g.pitch + 1.3 * e.look_up;
        let d: V3 = [cos(pitch) * cos(g.yaw), sin(pitch), cos(pitch) * sin(g.yaw)];
        let basis = |n: V3| -> (V3, V3) {
            let up: V3 = if n[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
            let u = norm3(cross(up, n));
            (u, cross(n, u))
        };
        // the iris shows less as the lids close
        let seen = 1.0 - smooth(0.4, 0.9, e.lid);
        let wide = e.brow.max(0.0);
        let style: [(Rgb, f64, f64); 6] = [(BLUE_MID, 1.0, 0.35), (BLUE, 1.0, 0.9 * seen), (BLUE, 1.0, 0.7 * seen), (BLUE, 1.25, 0.95), (BLUE, 1.05, 0.75), (BLUE_MID, 1.3, 0.8)];
        for c in rest.eyes {
            // a sphere's outline is the circle facing the camera
            let to_cam = norm3(sub3(cam, c));
            let (u, w) = basis(to_cam);
            let mut l = Lines::default();
            l.ellipse(c, scale3(u, r), scale3(w, r), 36, 0.0, 2.0 * PI);
            let (iu, iv) = basis(d);
            let ic: V3 = [c[0] + d[0] * r * 0.86, c[1] + d[1] * r * 0.86, c[2] + d[2] * r * 0.86];
            l.ellipse(ic, scale3(iu, r * 0.5), scale3(iv, r * 0.5), 24, 0.0, 2.0 * PI);
            let pc: V3 = [c[0] + d[0] * r * 0.97, c[1] + d[1] * r * 0.97, c[2] + d[2] * r * 0.97];
            l.ellipse(pc, scale3(iu, r * 0.2), scale3(iv, r * 0.2), 14, 0.0, 2.0 * PI);
            // the lids: an almond over the front of the eyeball, inner corner towards the nose; the
            // upper one opens wide on a high note and comes down onto the lower one to shut
            let side = sign(c[2]);
            let lid_at = |open: f64, sv: f64, sgn: f64| open * (1.0 - sv * sv) + 0.06 * sv * side * sgn;
            for upper in [true, false] {
                for i in 0..=16 {
                    let sv = -1.0 + i as f64 / 8.0;
                    let al = side * sv * 0.95;
                    let lo = lid_at(-0.36, sv, -1.0);
                    let be = if upper { lid_at(0.5 + 0.2 * wide, sv, 1.0) * (1.0 - e.lid) + (lo + 0.03) * e.lid } else { lo };
                    l.p(c[0] + 1.04 * r * cos(be) * cos(al), c[1] + 1.04 * r * sin(be), c[2] + 1.04 * r * cos(be) * sin(al));
                }
                l.end(false);
            }
            // the brow above it: up with the pitch, knit (inner end down) on a low note, and on a
            // long high note with the eyes shut, the inner end up (the singer feeling it)
            let (lift, knit, feel) = (0.3 * e.brow, 0.28 * (-e.brow).max(0.0), 0.22 * e.lid * wide);
            for i in 0..=12 {
                let sv = -1.0 + i as f64 / 6.0;
                let al = side * (0.15 + sv * 0.62);
                let inner = (1.0 - sv) / 2.0;
                let be = 0.82 + 0.12 * (1.0 - sv * sv) - 0.06 * sv + lift + (feel - knit) * inner;
                l.p(c[0] + 1.32 * r * cos(be) * cos(al), c[1] + 1.32 * r * sin(be), c[2] + 1.32 * r * cos(be) * sin(al));
            }
            l.end(false);
            for (i, q) in l.lines.iter().enumerate() {
                let (col, w, al) = style[i];
                out.line(q, col, w, al, false, false);
            }
        }
    }

    // ---- the lips -------------------------------------------------------------------------------------
    /// The lips as a patch over the mouth: the engine's midline outlines swept sideways. The
    /// opening's width is the engine's lip width and its height the midline gap, closing to the
    /// corners. The upper lip stays with the skull and the lower with the jaw; the corners go half
    /// way, and towards the patch's edges each point follows the face's skin. Returns the opening's
    /// outline (for the afterglow) when the lips are apart.
    fn lips(&mut self, rest: &Rest, f: &HumanFrame, a: &HumanArtic, phi: f64, puff: f64, out: &mut Lines3) -> Option<Vec<V3>> {
        let k = rest.tract.scale();
        let lp = LipPatch::new(rest, f, a, phi, puff);
        let head = &rest.head;
        let p = &mut self.tmp;
        let (wm, wl) = (lp.wm, lp.wl);
        for upper in [true, false] {
            // the patch's own lines of skin
            for t in [0.66, 0.88] {
                lp.row(head, p, upper, &|_| t, -wl, wl, 24);
                out.poly(p, BLUE_DIM, 0.85, 0.42, false, false);
            }
            for z in [-0.8, -0.5, 0.5, 0.8].map(|q| q * wl) {
                p.reset();
                for i in 0..=8 {
                    p.pv(lp.pt(head, upper, 0.45 + (0.55 * i as f64) / 8.0, z));
                }
                out.poly(p, BLUE_DIM, 0.85, 0.42, false, false);
            }
            // the vermilion border, closing to the corners; the upper one with a Cupid's bow
            let wv = wl.min(wm + 0.3 * k);
            let border = |z: f64| {
                let s = (1.0 - (z / wv).powi(2)).max(0.0).sqrt();
                let bow = if upper { -0.07 * exp(-(z / (0.32 * k)).powi(2)) + 0.05 * exp(-((z.abs() - 0.55 * k) / (0.3 * k)).powi(2)) } else { 0.0 };
                ((if upper { 0.42 } else { 0.45 }) * s + bow * s).max(0.0)
            };
            lp.row(head, p, upper, &border, -wv, wv, 28);
            out.poly(p, PINK, 1.3, 0.95, false, false);
            lp.row(head, p, upper, &|z| 0.45 * border(z), -wv, wv, 28);
            out.poly(p, PINK, 1.0, 0.45, false, false);
        }
        // where the lips meet beyond the corners
        for s in [1.0, -1.0] {
            lp.row(head, p, true, &|_| 0.0, s * wm, s * wl, 6);
            out.poly(p, PINK, 1.0, 0.6, false, false);
        }
        // the opening
        let n = 24;
        p.reset();
        for i in 0..=n {
            p.pv(lp.pt(head, true, 0.0, -wm + (2.0 * wm * i as f64) / n as f64));
        }
        if lp.open {
            for i in (1..n).rev() {
                p.pv(lp.pt(head, false, 0.0, -wm + (2.0 * wm * i as f64) / n as f64));
            }
        }
        out.poly(p, PINK, 2.1, 1.0, true, lp.open);
        if lp.open { Some(p.a.clone()) } else { None }
    }

    // ---- the tongue ---------------------------------------------------------------------------------
    fn tongue(&mut self, f: &HumanFrame, a: &HumanArtic, k: f64, out: &mut Lines3) {
        let t = &f.tongue;
        let mut i_tip = 0;
        let mut bd = f64::INFINITY;
        for (i, q) in t.iter().enumerate() {
            let d = (q.x - f.tip.x).powi(2) + (q.y - f.tip.y).powi(2);
            if d < bd {
                bd = d;
                i_tip = i;
            }
        }
        if i_tip < 1 {
            return;
        }
        // the upper surface from the root over the dorsum to the tip, in even stations
        const N: usize = 22;
        let st = resample(&t[..=i_tip], N);
        let lateral = clamp01(a.lateral);
        // (point, outward normal, half-width, how far the sides fall)
        let frames: Vec<(Vec2, f64, f64, f64, f64)> = (0..N)
            .map(|i| {
                let (q0, q1) = (st[i.saturating_sub(1)], st[(i + 1).min(N - 1)]);
                let (mut tx, mut ty) = (q1.x - q0.x, q1.y - q0.y);
                let tl = (tx * tx + ty * ty).sqrt();
                let tl = if tl == 0.0 { 1.0 } else { tl };
                tx /= tl;
                ty /= tl;
                let sg = i as f64 / (N - 1) as f64;
                // outward: the surface runs root to tip with the tongue below it, so its left normal
                (st[i], -ty, tx, interp(TONGUE_W, sg) * k, (interp(TONGUE_H, sg) + 0.8 * lateral * smooth(0.45, 0.8, sg)) * k)
            })
            .collect();
        let at = |fr: &(Vec2, f64, f64, f64, f64), ph: f64| -> V3 {
            let drop = fr.4 * (1.0 - cos(ph));
            [fr.0.x - fr.1 * drop, fr.0.y - fr.2 * drop, fr.3 * sin(ph)]
        };
        let p = &mut self.tmp;
        for fr in frames.iter().take(N - 1).skip(1).step_by(2) {
            p.reset();
            for j in 0..=12 {
                p.pv(at(fr, -PI / 2.0 + (PI * j as f64) / 12.0));
            }
            out.poly(p, GREEN, 1.0, 0.5, false, false);
        }
        for ph in [-PI / 2.0, -PI / 4.0, PI / 4.0, PI / 2.0] {
            p.reset();
            for fr in &frames {
                p.pv(at(fr, ph));
            }
            let edge = ph.abs() > 1.0;
            out.poly(p, GREEN, if edge { 1.25 } else { 1.0 }, if edge { 0.8 } else { 0.45 }, false, false);
        }
    }

    // ---- the airway ---------------------------------------------------------------------------------
    fn airway(&mut self, f: &HumanFrame, tele: Option<&Tele>, view: &View3, k: f64, out: &mut Lines3) {
        let g = &f.grid;
        let r = &mut self.ring;
        r.n = 0;
        if g.len() < 2 {
            return;
        }
        let ns = tele.map(node_s);
        let pressure = view.pressure && tele.is_some_and(|t| t.n_ph + t.n_or > 0);
        let (mut ux, mut uy) = (-1.0, 0.0);
        for s in g.iter() {
            if r.n >= RING_MAX {
                break;
            }
            let (dx, dy) = (s.outer.x - s.inner.x, s.outer.y - s.inner.y);
            let d = (dx * dx + dy * dy).sqrt();
            if d > 1e-4 {
                ux = dx / d;
                uy = dy / d;
            }
            // the acoustic gap hangs from the outer wall (contact models can shorten the ray's gap)
            let half = s.d / 2.0;
            let j = r.n;
            r.n += 1;
            r.s[j] = s.s;
            r.cx[j] = s.outer.x - ux * half;
            r.cy[j] = s.outer.y - uy * half;
            r.ux[j] = ux;
            r.uy[j] = uy;
            r.a[j] = half;
            // an ellipse with this midsagittal gap and the section's area
            r.b[j] = if s.d > 0.01 { (3.5 * k).min((2.0 * s.area) / (PI * s.d)) } else { 0.0 };
        }
        let r = &self.ring;
        let p = &mut self.tmp;
        let cam = self.eye;
        for j in (0..r.n).step_by(2) {
            p.reset();
            for i in 0..=24 {
                let an = (i as f64 / 24.0) * PI * 2.0;
                let (c, sn) = (cos(an) * r.a[j], sin(an) * r.b[j]);
                p.p(r.cx[j] + r.ux[j] * c, r.cy[j] + r.uy[j] * c, sn);
            }
            // the ring's plane faces along the tract (its normal is across the grid line)
            let (vx, vy, vz) = (cam[0] - r.cx[j], cam[1] - r.cy[j], cam[2]);
            let h = hyp3(vx, vy, vz);
            let facing = (r.uy[j] * vx - r.ux[j] * vy).abs() / if h == 0.0 { 1.0 } else { h };
            let fade = 1.0 - 0.65 * facing * facing;
            if pressure {
                let t = tele.unwrap();
                let lvl = pow(pressure_level(node_value(&t.pressure[..t.n_ph + t.n_or], ns.as_ref().unwrap(), r.s[j])), 0.85);
                out.poly(p, heat(lvl), 0.85, (0.25 + 0.65 * lvl) * fade, false, false);
            } else {
                out.poly(p, BLUE_DIM, 0.85, (if view.grid { 0.8 } else { 0.45 }) * fade, false, false);
            }
        }
        // the tube's side walls
        for side in [1.0, -1.0] {
            p.reset();
            for j in 0..r.n {
                p.p(r.cx[j], r.cy[j], side * r.b[j]);
            }
            out.poly(p, BLUE, 1.0, 0.55, false, false);
        }
        // the epilarynx: a short round tube up from the folds
        let gl = f.glottis;
        for u in [0.3, 0.65] {
            let (cx, cy, rr) = (gl.x + (r.cx[0] - gl.x) * u, gl.y + (r.cy[0] - gl.y) * u, (0.55 + 0.25 * u) * k);
            p.reset();
            for i in 0..=20 {
                let an = (i as f64 / 20.0) * PI * 2.0;
                p.p(cx + rr * cos(an), cy, rr * sin(an));
            }
            out.poly(p, BLUE_DIM, 0.9, 0.6, false, false);
        }
    }

    /// a point in the airway at s (cm from the glottis), across (u) and sideways (v), each -1..1
    fn air_point(&self, f: &HumanFrame, s: f64, u: f64, w: f64) -> Option<V3> {
        let r = &self.ring;
        if r.n < 2 {
            return None;
        }
        let k = self.k;
        if s <= r.s[0] {
            let t = (s / r.s[0].max(0.01)).max(0.0);
            let g = f.glottis;
            return Some([g.x + (r.cx[0] - g.x) * t + u * 0.3 * k, g.y + (r.cy[0] - g.y) * t, w * 0.45 * k]);
        }
        let (mut lo, mut hi) = (0, r.n - 1);
        if s >= r.s[hi] {
            return None;
        }
        while hi - lo > 1 {
            let m = (lo + hi) >> 1;
            if r.s[m] <= s {
                lo = m;
            } else {
                hi = m;
            }
        }
        let t = (s - r.s[lo]) / (r.s[hi] - r.s[lo]).max(1e-6);
        let l = |q: &[f64; RING_MAX]| q[lo] + (q[hi] - q[lo]) * t;
        let (aa, bb) = (l(&r.a) * u * 0.82, l(&r.b) * w * 0.82);
        Some([l(&r.cx) + l(&r.ux) * aa, l(&r.cy) + l(&r.uy) * aa, bb])
    }

    /// airflow streaks moving at the local particle speed u = U/A
    fn draw_particles(&mut self, f: &HumanFrame, t: &Tele, dt: f64, out: &mut Lines3) {
        let n = t.n_ph + t.n_or;
        let ns = node_s(t);
        let l = f.lip_s;
        let mut ps = std::mem::take(&mut self.particles);
        for p in ps.iter_mut() {
            let flow = node_value(&t.flow[..n], &ns, p.s);
            let area = node_value(&t.area[..n], &ns, p.s).max(0.05);
            let u = flow / area; // particle velocity cm/s
            let vis = sign(u) * 2.2 * ln(1.0 + u.abs() / 30.0); // perceptual speed (cm/s on screen)
            p.s += vis * dt;
            p.life -= dt * 0.25;
            if (p.s > l || p.s < 0.0 || p.life <= 0.0 || u.abs() < 3.0) && !(u.abs() < 3.0 && p.life > 0.0) {
                p.s = self.random() * 0.8;
                p.u = self.random() * 2.0 - 1.0;
                p.v = self.random() * 2.0 - 1.0;
                p.life = 0.6 + self.random() * 0.8;
                p.prev = None;
                continue;
            }
            let Some(pos) = self.air_point(f, p.s, p.u, p.v) else { continue };
            if let Some(q) = p.prev {
                let band = ((vis.abs() / 6.0).min(1.0) * p.life.min(1.0) * 3.0).floor().min(2.0);
                out.seg(q, pos, STREAK, 1.05, 0.16 + 0.2 * band);
            }
            p.prev = Some(pos);
        }
        self.particles = ps;
    }

    /// white sparks at the loudest noise source
    fn draw_turbulence(&mut self, f: &HumanFrame, t: &Tele, out: &mut Lines3) {
        if !(t.noise_level > 1.0) || t.noise_s < 0.0 {
            return;
        }
        let s = t.noise_s;
        let intensity = (log10(t.noise_level) / 3.2).min(1.0);
        if intensity <= 0.05 {
            return;
        }
        self.spark_seed = (self.spark_seed * 16807) % 2147483647;
        let mut seed = self.spark_seed;
        let mut rnd = || {
            seed = (seed * 16807) % 2147483647;
            seed as f64 / 2147483647.0
        };
        for _ in 0..40 {
            let (a, b, c) = (rnd(), rnd(), rnd());
            let pos = self.air_point(f, s + 0.2 + a * 1.2, b * 2.0 - 1.0, c * 2.0 - 1.0);
            let Some(pos) = pos else { continue };
            let r = 0.02 + rnd() * 0.05;
            let al = 0.15 + 0.7 * intensity * rnd();
            out.seg([pos[0] - r, pos[1], pos[2]], [pos[0] + r, pos[1], pos[2]], SPARK, 1.6, al);
        }
    }

    /// the ring at the narrowest constriction
    fn draw_caliper(&mut self, f: &HumanFrame, out: &mut Lines3) {
        let r = &self.ring;
        let (mut mi, mut ma) = (None, f64::INFINITY);
        for i in 2..f.grid.len().saturating_sub(1) {
            if f.grid[i].area < ma {
                ma = f.grid[i].area;
                mi = Some(i);
            }
        }
        let Some(mi) = mi else { return };
        if ma >= 1.2 || mi >= r.n {
            return;
        }
        let p = &mut self.tmp;
        p.reset();
        for i in 0..=24 {
            let an = (i as f64 / 24.0) * PI * 2.0;
            let (c, sn) = (cos(an) * r.a[mi], sin(an) * r.b[mi]);
            p.p(r.cx[mi] + r.ux[mi] * c, r.cy[mi] + r.uy[mi] * c, sn);
        }
        out.poly(p, WHITE, 1.3, 1.0, true, false);
        let g = &f.grid[mi];
        self.caliper = Some(Caliper { at: [g.outer.x, g.outer.y, 0.0], area: ma });
    }

    // ---- soft palate, epiglottis, larynx ------------------------------------------------------------
    fn velum(&mut self, f: &HumanFrame, k: f64, out: &mut Lines3) {
        let vl = &f.velum;
        if vl.len() < 4 {
            return;
        }
        let n = vl.len() / 2 - 1; // 0..n along the nasal side
        // (x, y, nx, ny, half-width, droop)
        let fr: Vec<(f64, f64, f64, f64, f64, f64)> = (0..=n)
            .map(|i| {
                let (a, b) = (vl[i], vl[vl.len() - 1 - i]);
                let (mut nx, mut ny) = (a.x - b.x, a.y - b.y);
                let l = (nx * nx + ny * ny).sqrt();
                let l = if l == 0.0 { 1.0 } else { l };
                nx /= l;
                ny /= l;
                let u = i as f64 / n as f64;
                ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, nx, ny, (1.95 - 1.5 * pow(u, 1.5)) * k, 0.45 * k * u)
            })
            .collect();
        let at = |q: &(f64, f64, f64, f64, f64, f64), u: f64| -> V3 {
            let off = 0.12 * k * (1.0 - u * u) - q.5 * u * u;
            [q.0 + q.2 * off, q.1 + q.3 * off, q.4 * u]
        };
        let p = &mut self.tmp;
        for i in [1, 3, 5, 7, 9].into_iter().filter(|&i| i <= n) {
            p.reset();
            for j in 0..=12 {
                p.pv(at(&fr[i], -1.0 + j as f64 / 6.0));
            }
            out.poly(p, WHITE, 1.0, 0.5, false, false);
        }
        for u in [-1.0, 1.0] {
            p.reset();
            for q in &fr {
                p.pv(at(q, u));
            }
            out.poly(p, WHITE, 1.0, 0.65, false, false);
        }
    }

    fn epiglottis(&mut self, f: &HumanFrame, k: f64, cut: f64, out: &mut Lines3) {
        if f.epiglottis.len() < 2 {
            return;
        }
        let (base, tip) = (f.epiglottis[0], f.epiglottis[1]);
        let (mut dx, mut dy) = (tip.x - base.x, tip.y - base.y);
        let l = (dx * dx + dy * dy).sqrt();
        let l = if l == 0.0 { 1.0 } else { l };
        dx /= l;
        dy /= l;
        // it is a leaf, curling back towards the larynx at its edges
        let back = v(-dy, dx); // the side away from the tongue
        let half_w = |u: f64| (0.22 + 0.9 * pow(sin((u * PI) / 2.0), 1.3)) * k;
        let p = &mut self.tmp;
        p.reset();
        const N: usize = 10;
        for i in 0..=N {
            let u = i as f64 / N as f64;
            let (w, curl) = (half_w(u), 0.28 * k * (half_w(u) / (1.12 * k)));
            p.p(base.x + dx * l * u + back.x * curl, base.y + dy * l * u + back.y * curl, w);
        }
        let hw1 = half_w(1.0);
        for i in 1..12 {
            let z = hw1 * (1.0 - (2.0 * i as f64) / 12.0);
            let curl = 0.28 * k * (z.abs() / (1.12 * k)).powi(2);
            let lip = 0.08 * k * (1.0 - (z / hw1).powi(2));
            p.p(tip.x + back.x * curl + dx * lip, tip.y + back.y * curl + dy * lip, z);
        }
        for i in (0..=N).rev() {
            let u = i as f64 / N as f64;
            let (w, curl) = (half_w(u), 0.28 * k * (half_w(u) / (1.12 * k)));
            p.p(base.x + dx * l * u + back.x * curl, base.y + dy * l * u + back.y * curl, -w);
        }
        out.poly(p, BLUE, 1.1, 0.75, false, false);
        out.line(&[[base.x, base.y, 0.0], [tip.x, tip.y, 0.0]], BLUE, 2.1, 0.85 * cut, false, false);
    }

    /// the larynx's cartilages and folds round the glottis, the trachea down to the neck's end (bottom)
    #[allow(clippy::too_many_arguments)]
    fn larynx(&mut self, rest: &Rest, f: &HumanFrame, a: &HumanArtic, k: f64, bottom: f64, cut: f64, out: &mut Lines3) {
        let g = f.glottis;
        let at = |x: f64, y: f64, z: f64| -> V3 { [g.x + x * k, g.y + y * k, z * k] };
        let mut l = Lines::default();
        let pl = |l: &mut Lines, pts: &[(f64, f64, f64)]| {
            for &(x, y, z) in pts {
                l.pv(at(x, y, z));
            }
            l.end(false);
        };
        // thyroid cartilage: two plates meeting at the front (the Adam's apple)
        for s in [1.0, -1.0] {
            pl(&mut l, &[(1.45, 1.75, 0.0), (0.75, 2.0, s * 1.2), (-0.5, 1.95, s * 1.9), (-0.6, -0.6, s * 1.85), (0.25, -0.85, s * 1.5), (1.05, -0.8, s * 0.55), (1.2, -0.75, 0.0), (1.6, 0.05, 0.0), (1.9, 1.15, 0.0), (1.45, 1.75, 0.0)]);
            pl(&mut l, &[(-0.5, 1.95, s * 1.9), (-0.7, 2.85, s * 1.85)]);
            pl(&mut l, &[(-0.6, -0.6, s * 1.85), (-0.45, -1.25, s * 1.7)]);
        }
        // cricoid: a signet ring, low in front and tall behind
        for (y0, rise) in [(-1.75, 0.15), (-1.4, 1.1)] {
            for i in 0..=28 {
                let an = (i as f64 / 28.0) * PI * 2.0;
                l.pv(at(0.1 + 1.0 * cos(an), y0 + (rise * (1.0 - cos(an))) / 2.0, 1.1 * sin(an)));
            }
            l.end(false);
        }
        for q in &l.lines {
            out.line(q, BLUE_MID, 1.0, 0.85, false, false);
        }
        // trachea: C-shaped rings, open at the back
        let mut tr = Lines::default();
        let (top, cx) = (g.y - 2.1 * k, g.x + 0.08 * k);
        let mut y = top;
        while y > bottom {
            tr.ellipse([cx, y, 0.0], [0.82 * k, 0.0, 0.0], [0.0, 0.0, 0.95 * k], 20, -0.8 * PI, 0.8 * PI);
            y -= 0.5 * k;
        }
        for s in [1.0, -1.0] {
            tr.p(cx, top, s * 0.95 * k).p(cx, bottom, s * 0.95 * k).end(false);
        }
        for q in &tr.lines {
            out.line(q, BLUE_DIM, 0.9, 0.85, false, false);
        }
        // its front and back walls on the midline, as the 2D view draws them
        for s in [1.0, -1.0] {
            out.line(&[[cx + s * 0.82 * k, g.y, 0.0], [cx + s * 0.82 * k, bottom, 0.0]], BLUE_MID, 1.0, cut, false, false);
        }
        // hyoid: a U open at the back, riding above the larynx
        let mut hl = Lines::default();
        let hy = v(rest.tract.p(1.6, 0.0).x, rest.tract.p(0.0, 2.9).y + 0.6 * a.larynx * k);
        for dy in [-0.16, 0.16] {
            for i in 0..=20 {
                let u = -1.0 + i as f64 / 10.0;
                hl.p(hy.x + (0.35 - 0.65 * u * u) * k, hy.y + dy * k, 1.15 * u * k);
            }
            hl.end(false);
            for s in [1.0, -1.0] {
                hl.p(hy.x - 0.3 * k, hy.y + dy * k, s * 1.15 * k).p(hy.x - 2.8 * k, hy.y + (0.7 + dy) * k, s * 2.05 * k).end(false);
            }
        }
        for q in &hl.lines {
            out.line(q, BLUE_MID, 1.0, 0.85, false, false);
        }

        // the vocal folds: upstream opens them as the glottal area does (replayed slowly, as the
        // stroboscope shows it); the MPC's telemetry has no glottal area, so they rest as upstream's
        // do without it
        let open = 0.0;
        let mut fl = Lines::default();
        for s in [1.0, -1.0] {
            fl.pv(at(0.72, 0.1, 0.0)).pv(at(-0.55, 0.1, s * (0.06 + open / k))).end(false);
            fl.pv(at(0.72, 0.0, 0.0)).pv(at(-0.6, 0.0, s * 0.62)).end(false);
            fl.pv(at(0.65, 0.45, 0.0)).pv(at(-0.5, 0.45, s * 0.45)).end(false);
            fl.ellipse(at(-0.72, 0.15, s * (0.3 + open / k)), [0.18 * k, 0.0, 0.0], [0.0, 0.12 * k, 0.12 * k], 10, 0.0, 2.0 * PI);
        }
        for (i, q) in fl.lines.iter().enumerate() {
            let edge = i % 4 == 0;
            out.line(q, if edge { WHITE } else { BLUE_MID }, if edge { 1.3 } else { 1.0 }, if i % 4 == 2 { 0.6 } else { 0.9 }, edge, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chimera::anatomy::human::{BODY_CHILD, BODY_FEMALE, BODY_MALE};

    fn with(f: impl Fn(&mut HumanArtic)) -> HumanArtic {
        let mut a = NEUTRAL;
        f(&mut a);
        a
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(an: &mut Anatomy3D, body: HumanBody, a: &HumanArtic, tele: Option<&Tele>, face: &Face3, az: f64, dt: f64, out: &mut Lines3) {
        let mut t = HumanVocalTract::new(body);
        let f = t.compute_new(a);
        let h = head::head(&t, &f, a);
        let (target, d) = an.target_and_distance(&body, 1.0);
        let cam = Camera3 { eye: Anatomy3D::eye_at(target, d, az, 0.2), target };
        out.clear();
        an.update(&body, &f, a, &h, tele, face, &Gaze3 { pitch: 0.1, yaw: 0.3 }, &View3::default(), &cam, dt, out);
    }

    /// a voiced vowel's telemetry, roughly: pressure rising to the glottis, air flowing, a noise source
    fn fake_tele() -> Tele {
        let mut t = Tele { fs: 48000.0, f0: 120.0, voicing: 1.0, gate: 1.0, out_rms: 0.1, p_lung: 8.0, noise_level: 300.0, noise_s: 14.0, ph_len: 8.0, or_len: 9.0, n_ph: 20, n_or: 24, ..Default::default() };
        for i in 0..44 {
            t.pressure[i] = 3000.0 - 60.0 * i as f32;
            t.flow[i] = 250.0;
            t.area[i] = 1.0 + (i % 7) as f32 * 0.5;
        }
        t
    }

    fn check(out: &Lines3) {
        assert_eq!(out.pts.len(), out.alpha.len());
        assert!(out.pts.iter().all(|p| p.iter().all(|x| x.is_finite())), "a point is not finite");
        assert!(out.alpha.iter().all(|a| (0.0..=1.0).contains(a)), "an alpha is out of 0..=1");
        let mut next = 0;
        for l in &out.lines {
            assert_eq!(l.first, next, "lines run in order");
            assert!(l.count >= 2);
            next += l.count;
        }
        assert_eq!(next as usize, out.pts.len());
    }

    #[test]
    fn neutral_frame_is_a_head() {
        for body in [BODY_MALE, BODY_FEMALE, BODY_CHILD] {
            let (mut an, mut out) = (Anatomy3D::new(), Lines3::new());
            draw(&mut an, body, &NEUTRAL, None, &Face3::default(), 0.62, 0.05, &mut out);
            check(&out);
            assert!(out.pts.len() > 3000, "{}: {} points", body.name, out.pts.len());
            let k = body.scale as f32;
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in &out.pts {
                for i in 0..3 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
            let span = [(hi[0] - lo[0]) / k, (hi[1] - lo[1]) / k, (hi[2] - lo[2]) / k];
            eprintln!("{}: {} points, {} lines, box {lo:?}..{hi:?}, span/k {span:?}", body.name, out.pts.len(), out.lines.len());
            // front to back about 19 cm, chin-neck to crown about 27, ear to ear about 17 (adult male)
            assert!((15.0..24.0).contains(&span[0]), "{}: depth {}", body.name, span[0]);
            assert!((22.0..32.0).contains(&span[1]), "{}: height {}", body.name, span[1]);
            assert!((13.0..21.0).contains(&span[2]), "{}: width {}", body.name, span[2]);
            assert!((lo[2] + hi[2]).abs() < 0.5, "{}: left and right should match", body.name);
            assert!(out.lines.iter().any(|l| l.fixed) && out.lines.iter().any(|l| !l.fixed));
        }
    }

    #[test]
    fn the_jaw_turns_the_mandible() {
        let mandible = |jaw: f64| {
            let (mut an, mut out) = (Anatomy3D::new(), Lines3::new());
            draw(&mut an, BODY_MALE, &with(|a| a.jaw = jaw), None, &Face3::default(), 0.62, 0.05, &mut out);
            out.lines.iter().filter(|l| l.rgb == RED && l.width == 1.25).flat_map(|l| out.points(l).to_vec()).collect::<Vec<_>>()
        };
        let (shut, open) = (mandible(0.2), mandible(2.0));
        assert!(!shut.is_empty());
        assert_eq!(shut.len(), open.len());
        let moved = shut.iter().zip(&open).map(|(p, q)| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()).fold(0.0f32, f32::max);
        assert!(moved > 0.8, "the chin moved {moved} cm");
        // z stays: the jaw turns about the condyles' axis
        assert!(shut.iter().zip(&open).all(|(p, q)| (p[2] - q[2]).abs() < 1e-5));
    }

    #[test]
    fn telemetry_postures_and_bodies_draw() {
        let (mut an, mut out) = (Anatomy3D::new(), Lines3::new());
        let tele = fake_tele();
        let face = Face3 { puff: 0.8, brow: 0.6, lid: 0.3, look_up: 0.1, nod: 0.1, tilt: -0.05 };
        let postures = [NEUTRAL, REST_ARTIC, with(|a| a.jaw = 2.4), with(|a| a.jaw = -0.2), with(|a| a.lip_ap = -0.3), with(|a| a.lip_ap = 2.0), with(|a| a.lip_width = 1.0), with(|a| a.larynx = -1.5), with(|a| a.velum = 1.2), with(|a| a.lateral = 1.0)];
        let mut n = 0;
        for body in [BODY_MALE, BODY_CHILD, BODY_FEMALE] {
            for (i, a) in postures.iter().enumerate() {
                for az in [0.0, 0.62, 1.57, 3.14, -0.62] {
                    draw(&mut an, body, a, if i % 3 == 2 { None } else { Some(&tele) }, &face, az, 0.03, &mut out);
                    check(&out);
                    n += 1;
                }
            }
        }
        assert!(n > 100);
        // the streaks and sparks show with telemetry
        draw(&mut an, BODY_MALE, &NEUTRAL, Some(&tele), &face, 0.62, 0.03, &mut out);
        assert!(out.lines.iter().any(|l| l.rgb == STREAK));
        assert!(out.lines.iter().any(|l| l.rgb == SPARK));
    }
}
