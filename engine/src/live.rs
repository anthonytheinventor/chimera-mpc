//! GPU Face (experimental): the head drawn on the screen as the voice moves, instead of the skin's
//! film strips.
//!
//! The audio thread publishes the articulators and the output level once a block into a
//! [`Snapshot`] (atomic stores only). A drawing thread in the plugin (src/live_face.h) owns a
//! [`Live`]: it reads the snapshot, works out the tract and the head for that posture (the same code
//! as the skin's pictures: `HumanVocalTract::compute` and `head::head`) and turns them into a draw
//! list in screen pixels, with the skin's colors, widths and layer order (tools/make_skin.py,
//! draw_static .. draw_lower). The plugin rasterizes the list and adds the skin's glow.
//!
//! The list has two parts split by one `FILL` command (the tongue's opaque inside): everything
//! before it is under the tongue (the head, the sound fan, the larynx), everything after it is on
//! top (the tongue's lines, the jaw, the soft palate, the lips). `CLIPPED` lines are drawn only
//! inside the fill (the tongue's fibres).
use crate::head;
use chimera::anatomy::geom::{Vec2, v};
use chimera::anatomy::human::{BODY_MALE, HumanArtic, HumanFrame, HumanVocalTract, NEUTRAL};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

const N_ARTIC: usize = 17;

fn to_arr(a: &HumanArtic) -> [f64; N_ARTIC] {
    [a.jaw, a.tb_x, a.tb_y, a.tt_x, a.tt_y, a.tt_curl, a.root, a.lip_ap, a.lip_prot, a.lip_width, a.labiodental, a.velum, a.larynx, a.epilarynx, a.ventricular, a.lateral, a.dorsum]
}

fn from_arr(x: &[f64; N_ARTIC]) -> HumanArtic {
    HumanArtic {
        jaw: x[0],
        tb_x: x[1],
        tb_y: x[2],
        tt_x: x[3],
        tt_y: x[4],
        tt_curl: x[5],
        root: x[6],
        lip_ap: x[7],
        lip_prot: x[8],
        lip_width: x[9],
        labiodental: x[10],
        velum: x[11],
        larynx: x[12],
        epilarynx: x[13],
        ventricular: x[14],
        lateral: x[15],
        dorsum: x[16],
    }
}

/// The posture and level the audio thread last published. A reader may see one block's values
/// mixed with the next's (each value on its own is whole): harmless for a picture.
pub struct Snapshot {
    vals: [AtomicU64; N_ARTIC + 1],
    serial: AtomicU32,
    /// the values at the last serial (the audio thread's own): the serial moves only once the
    /// posture has moved by more than a tenth of a pixel or the level by more than 0.5 dB, so a
    /// held posture is not drawn again
    seen: std::sync::Mutex<[f64; N_ARTIC + 1]>,
    /// the GPU drawing's extras (live_rich.rs): the airway's sound (pressure, flow, areas), the
    /// voice's pitch and noise, about 60 times a second, as f32 bits
    tele: [AtomicU32; crate::live_rich::TELE_SLOTS],
    tele_serial: AtomicU32,
    /// what is being said or sung, the mode, and the body (try_lock on the audio thread)
    pub(crate) said: std::sync::Mutex<crate::live_rich::Said>,
    /// GPU Face's view: 3D on (1) or off (0), and the 3D head's turn (degrees, f32 bits)
    view_3d: AtomicU32,
    view_turn: AtomicU32,
}

impl Default for Snapshot {
    fn default() -> Self {
        let s = Snapshot {
            vals: std::array::from_fn(|_| AtomicU64::new(0)),
            serial: AtomicU32::new(0),
            seen: std::sync::Mutex::new([f64::NAN; N_ARTIC + 1]),
            tele: std::array::from_fn(|_| AtomicU32::new(0)),
            tele_serial: AtomicU32::new(0),
            said: std::sync::Mutex::new(crate::live_rich::Said::default()),
            view_3d: AtomicU32::new(0),
            view_turn: AtomicU32::new(35.0f32.to_bits()),
        };
        s.publish(&NEUTRAL, 0.0);
        s
    }
}

impl Snapshot {
    /// The audio thread: the telemetry's values (atomic stores only).
    pub fn publish_tele(&self, t: &crate::live_rich::Tele) {
        t.store(&self.tele);
        self.tele_serial.fetch_add(1, Ordering::Release);
    }
    pub fn tele_serial(&self) -> u32 {
        self.tele_serial.load(Ordering::Acquire)
    }
    pub(crate) fn read_tele(&self, out: &mut crate::live_rich::Tele) {
        out.load(&self.tele);
    }
    /// The audio thread: GPU Face's view (atomic stores only).
    pub fn set_view(&self, three_d: bool, turn_degrees: f32) {
        self.view_3d.store(three_d as u32, Ordering::Relaxed);
        if turn_degrees.is_finite() {
            self.view_turn.store(turn_degrees.to_bits(), Ordering::Relaxed);
        }
    }
    /// 3D on, and the turn in degrees
    pub fn view(&self) -> (bool, f32) {
        (self.view_3d.load(Ordering::Relaxed) != 0, f32::from_bits(self.view_turn.load(Ordering::Relaxed)))
    }
    /// what read() gives, for the GPU drawing
    pub(crate) fn posture(&self) -> (HumanArtic, f64) {
        self.read()
    }
}

impl Snapshot {
    /// The audio thread, once a block: the serial moves only when something changed.
    pub fn publish(&self, a: &HumanArtic, level: f64) {
        let arr = to_arr(a);
        // only the audio thread takes the lock (try_lock: never waits)
        let Ok(mut seen) = self.seen.try_lock() else { return };
        let db = |x: f64| 10.0 * (x + 1e-12).log10();
        let moved = arr.iter().zip(seen.iter()).any(|(x, s)| !((x - s).abs() < 0.004)) || !((db(level) - db(seen[N_ARTIC])).abs() < 0.5);
        if !moved {
            return;
        }
        for ((slot, x), s) in self.vals.iter().zip(arr.iter().chain(std::iter::once(&level))).zip(seen.iter_mut()) {
            slot.store(x.to_bits(), Ordering::Relaxed);
            *s = *x;
        }
        self.serial.fetch_add(1, Ordering::Release);
    }
    pub fn serial(&self) -> u32 {
        self.serial.load(Ordering::Acquire)
    }
    fn read(&self) -> (HumanArtic, f64) {
        let mut x = [0.0; N_ARTIC];
        for (o, s) in x.iter_mut().zip(self.vals.iter()) {
            *o = f64::from_bits(s.load(Ordering::Relaxed));
        }
        (from_arr(&x), f64::from_bits(self.vals[N_ARTIC].load(Ordering::Relaxed)))
    }
}

// ---- the draw list ---------------------------------------------------------------------------
pub const LINE: u8 = 0;
/// a line and its whitish core (the skin's `hot`)
pub const HOT: u8 = 1;
/// the tongue's opaque inside: what is before it in the list is hidden inside it
pub const FILL: u8 = 2;
/// a line drawn only inside the FILL polygon
pub const CLIPPED: u8 = 3;
/// text (GPU drawing only, live_rich.rs): points[first] is the anchor (x, y), then one (x, code
/// point) pair a glyph, pen positions on the baseline; width is the size in px, o0 the opacity,
/// pad[0] 1 = turned half a turn about the anchor, 2 = mirrored about the anchor's x
pub const TEXT: u8 = 4;
/// Cmd.pad[0]: the command's points have their own opacities in Live::alphas (the 3D head)
pub const POINT_ALPHA: u8 = 1;

/// One draw command: `count` points from `first` in the point list (x, y pairs, screen px from the
/// head box's top-left corner); width in px; opacity from `o0` at the first point to `o1` at the last.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Cmd {
    pub kind: u8,
    pub closed: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub pad: [u8; 3],
    pub width: f32,
    pub o0: f32,
    pub o1: f32,
    pub first: u32,
    pub count: u32,
}

type Rgb = (u8, u8, u8);
// CHIMERA's palette (src/ui/colors.ts), as make_skin.py has it
const BLUE: Rgb = (0x4f, 0xb6, 0xf2);
const BLUE_MID: Rgb = (0x34, 0x87, 0xc4);
const BLUE_DIM: Rgb = (0x1f, 0x5f, 0x8c);
const GREEN: Rgb = (0x5b, 0xe3, 0x81);
const RED: Rgb = (0xff, 0x5d, 0x40);
const PINK: Rgb = (0xff, 0x73, 0xcf);
const WHITE: Rgb = (0xee, 0xf6, 0xf8);
const AMBER: Rgb = (0xff, 0xb3, 0x40);
/// make_skin.py's WS: CHIMERA's mock-up line widths at 27 px per cm
const WS: f32 = 0.97;
/// the tongue outline's frenulum point (make_skin.py TONGUE_FREN)
const TONGUE_FREN: usize = 50;
/// cm the fan's lines reach into the tongue (hidden by its inside)
const FAN_MARGIN: f64 = 0.15;
/// the sound fan's brightness at the skin's level steps (face.rs SOUND_STEPS_DB, make_skin.py SOUND_LEVELS)
const FAN_DB: [f64; 6] = [-60.0, -50.0, -36.0, -27.0, -20.0, -13.0];
const FAN_O: [f64; 6] = [0.0, 0.22, 0.38, 0.56, 0.78, 1.0];

/// Where the head sits: body cm to the head box's px (make_skin.py hp()).
#[derive(Clone, Copy)]
pub struct View {
    pub scale: f64,
    pub x0: f64,
    pub y1: f64,
    pub box_w: f64,
    pub mirror: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    /// the moving parts of every outline (the static parts are in the static picture)
    Moving,
    /// the parts that never move, once (build_static)
    Static,
    /// record every splittable outline's points (Live::new, over extreme postures)
    Probe,
}

pub struct Live {
    pub(crate) snap: std::sync::Arc<Snapshot>,
    pub(crate) view: View,
    pub(crate) tract: HumanVocalTract,
    frame: HumanFrame,
    /// the GPU drawing's last posture, with its tract and head (compute())
    geo: Option<(HumanArtic, HumanFrame, head::Head)>,
    pub cmds: Vec<Cmd>,
    pub pts: Vec<f32>,
    /// each point's own opacity, for the commands with pad[0] & POINT_ALPHA (the 3D head); one a
    /// point (pts holds pairs), filled up to each such command's last point
    pub alphas: Vec<f32>,
    /// the list's lines blend by their brightest, not by adding (the 3D head)
    pub blend_max: bool,
    built: Option<u32>,
    pub(crate) mode: Mode,
    /// the splittable outline being emitted (counts up through a build)
    site: usize,
    /// per site: how many leading and trailing points never move (from the probes)
    split: Vec<(usize, usize)>,
    probes: Vec<Vec<Vec<(f32, f32)>>>,
    /// the GPU drawing (live_rich.rs): the desktop anatomy view's look; None: the skin's
    pub(crate) rich: Option<Box<crate::live_rich::Rich>>,
}

pub(crate) fn chaikin(p: &[Vec2], it: usize) -> Vec<Vec2> {
    let mut p = p.to_vec();
    for _ in 0..it {
        if p.len() < 3 {
            return p;
        }
        let mut o = vec![p[0]];
        for w in p.windows(2) {
            let (a, b) = (w[0], w[1]);
            o.push(v(0.75 * a.x + 0.25 * b.x, 0.75 * a.y + 0.25 * b.y));
            o.push(v(0.25 * a.x + 0.75 * b.x, 0.25 * a.y + 0.75 * b.y));
        }
        o.push(*p.last().unwrap());
        p = o;
    }
    p
}

/// the wall's points between heights y0 and y1, cut exactly at both (make_skin.py wall_run)
fn wall_run(wall: &[Vec2], y0: f64, y1: f64) -> Vec<Vec2> {
    let mut out = Vec::new();
    if let Some(&w0) = wall.first() {
        if y0 <= w0.y && w0.y <= y1 {
            out.push(w0);
        }
    }
    for w in wall.windows(2) {
        let (p, q) = (w[0], w[1]);
        if (p.y - y0) * (q.y - y0) < 0.0 {
            let u = (y0 - p.y) / (q.y - p.y);
            out.push(v(p.x + u * (q.x - p.x), y0));
        }
        if (p.y - y1) * (q.y - y1) < 0.0 {
            let u = (y1 - p.y) / (q.y - p.y);
            out.push(v(p.x + u * (q.x - p.x), y1));
            return out;
        }
        if y0 <= q.y && q.y <= y1 {
            out.push(q);
        }
    }
    out
}

/// the first distance along o + t d (t > 0) where the ray crosses the closed polygon
fn ray_enter(o: Vec2, d: Vec2, poly: &[Vec2]) -> Option<f64> {
    let n = poly.len();
    let mut best: Option<f64> = None;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (ex, ey) = (b.x - a.x, b.y - a.y);
        let den = d.x * ey - d.y * ex;
        if den.abs() < 1e-12 {
            continue;
        }
        let (wx, wy) = (a.x - o.x, a.y - o.y);
        let t = (wx * ey - wy * ex) / den;
        let u = (wx * d.y - wy * d.x) / den;
        if t > 1e-9 && (0.0..1.0).contains(&u) && best.is_none_or(|b| t < b) {
            best = Some(t);
        }
    }
    best
}

fn fan_opacity(ms: f64) -> f64 {
    let db = 10.0 * (ms + 1e-20).log10();
    if db <= FAN_DB[0] {
        return 0.0;
    }
    for i in 1..FAN_DB.len() {
        if db < FAN_DB[i] {
            let u = (db - FAN_DB[i - 1]) / (FAN_DB[i] - FAN_DB[i - 1]);
            return FAN_O[i - 1] + u * (FAN_O[i] - FAN_O[i - 1]);
        }
    }
    1.0
}

impl Live {
    pub fn new(snap: std::sync::Arc<Snapshot>, view: View) -> Live {
        let mut l = Live {
            snap,
            view,
            tract: HumanVocalTract::new(BODY_MALE),
            frame: HumanFrame::with_capacity(),
            geo: None,
            cmds: Vec::with_capacity(256),
            pts: Vec::with_capacity(16384),
            alphas: Vec::new(),
            blend_max: false,
            built: None,
            mode: Mode::Probe,
            site: 0,
            split: Vec::new(),
            probes: Vec::new(),
            rich: None,
        };
        l.learn_static();
        l
    }

    /// The GPU drawing (live_rich.rs): the whole head in a `box_w` x `box_h` box as the desktop
    /// anatomy view frames it, facing left, with the desktop's extras.
    pub fn new_rich(snap: std::sync::Arc<Snapshot>, box_w: f64, box_h: f64) -> Live {
        let view = crate::live_rich::rich_view(box_w, box_h);
        let mut l = Live {
            snap,
            view,
            tract: HumanVocalTract::new(BODY_MALE),
            frame: HumanFrame::with_capacity(),
            geo: None,
            cmds: Vec::with_capacity(1024),
            pts: Vec::with_capacity(32768),
            alphas: Vec::with_capacity(16384),
            blend_max: false,
            built: None,
            mode: Mode::Probe,
            site: 0,
            split: Vec::new(),
            probes: Vec::new(),
            rich: Some(Box::new(crate::live_rich::Rich::new(box_w, box_h))),
        };
        l.learn_static();
        l
    }

    /// The tract for another body (the GPU drawing follows the voice's body): the parts that never
    /// move are learned again.
    pub(crate) fn set_body(&mut self, body: chimera::anatomy::human::HumanBody) {
        self.tract = HumanVocalTract::new(body);
        self.geo = None;
        self.learn_static();
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.mode == Mode::Moving
    }

    /// Which part of each outline never moves: the points every extreme posture shares with the
    /// rest posture at the start and at the end of the outline (make_skin.py static_prefix and
    /// static_suffix, over the skin's frames there).
    fn learn_static(&mut self) {
        let with = |f: &dyn Fn(&mut HumanArtic)| {
            let mut a = NEUTRAL;
            f(&mut a);
            a
        };
        let postures = [
            NEUTRAL,
            with(&|a| a.jaw = 2.4),
            with(&|a| a.jaw = -0.2),
            with(&|a| a.larynx = 1.5),
            with(&|a| a.larynx = -1.5),
            with(&|a| a.velum = 1.2),
            with(&|a| a.lip_ap = -0.3),
            with(&|a| a.lip_ap = 2.0),
            with(&|a| a.lip_prot = 1.2),
            with(&|a| a.lip_width = 1.0),
            with(&|a| a.lip_width = 0.0),
            with(&|a| {
                a.tb_x += 1.2;
                a.tb_y += 1.0;
            }),
            with(&|a| {
                a.tb_x -= 1.5;
                a.tb_y -= 1.2;
                a.root = -1.0;
            }),
            with(&|a| {
                a.tt_y += 1.5;
                a.tt_curl = 1.0;
            }),
            with(&|a| {
                a.jaw = 2.4;
                a.larynx = -1.5;
                a.lip_prot = 1.2;
                a.velum = 1.2;
            }),
        ];
        self.mode = Mode::Probe;
        let mut runs: Vec<Vec<Vec<(f32, f32)>>> = Vec::new();
        for a in postures.iter() {
            self.probes.clear();
            self.draw(a, 0.0);
            runs.push(std::mem::take(&mut self.probes).into_iter().map(|mut v| v.pop().unwrap_or_default()).collect());
        }
        let sites = runs[0].len();
        let same = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3;
        self.split = (0..sites)
            .map(|i| {
                let rest = &runs[0][i];
                let (mut pre, mut suf) = (rest.len(), rest.len());
                for r in runs.iter().skip(1) {
                    let Some(q) = r.get(i) else { return (0, 0) };
                    if q.len() != rest.len() {
                        return (0, 0);
                    }
                    pre = pre.min(rest.iter().zip(q.iter()).take_while(|(a, b)| same(**a, **b)).count());
                    suf = suf.min(rest.iter().rev().zip(q.iter().rev()).take_while(|(a, b)| same(**a, **b)).count());
                }
                (pre, suf)
            })
            .collect();
        self.mode = Mode::Moving;
        if std::env::var_os("CHIMERA_LIVE_DEBUG").is_some() {
            for (i, (pre, suf)) in self.split.iter().enumerate() {
                eprintln!("site {i}: {} points, static {pre} first, {suf} last", runs[0][i].len());
            }
        }
    }

    /// The static picture's draw list (the rest posture's parts that never move). Read it like a
    /// build's; the next build makes the moving list again.
    pub fn build_static(&mut self) -> usize {
        self.mode = Mode::Static;
        self.cmds.clear();
        self.pts.clear();
        self.alphas.clear();
        if let Some(r) = self.rich.as_mut() {
            r.static_dirty = false;
        }
        self.draw(&NEUTRAL, 0.0);
        self.mode = Mode::Moving;
        self.built = None;
        self.cmds.len()
    }

    pub(crate) fn hp(&self, p: Vec2) -> (f32, f32) {
        let x = (p.x - self.view.x0) * self.view.scale;
        let x = if self.view.mirror { self.view.box_w - x } else { x };
        (x as f32, ((self.view.y1 - p.y) * self.view.scale) as f32)
    }

    /// One outline. Plain lines and hot lines of one opacity, open, are split into the part that
    /// never moves (the static picture) and the part that does; everything else is always moving.
    pub(crate) fn push(&mut self, kind: u8, pts: &[Vec2], c: Rgb, w: f32, o0: f32, o1: f32, closed: bool) {
        let splittable = (kind == LINE || kind == HOT) && o0 == o1;
        if splittable {
            let site = self.site;
            self.site += 1;
            match self.mode {
                Mode::Probe => {
                    let q: Vec<(f32, f32)> = pts.iter().map(|p| self.hp(*p)).collect();
                    self.probes.push(vec![q]);
                    return;
                }
                Mode::Static => {
                    let (pre, suf) = self.split.get(site).copied().unwrap_or((0, 0));
                    let n = pts.len();
                    if pre >= n {
                        self.emit(kind, pts, c, w, o0, o1, closed);
                        return;
                    }
                    if closed {
                        return;   // a closed outline that moves anywhere is drawn whole, moving
                    }
                    if pre >= 2 {
                        self.emit(kind, &pts[..pre], c, w, o0, o1, false);
                    }
                    if suf >= 2 {
                        self.emit(kind, &pts[n - suf..], c, w, o0, o1, false);
                    }
                    return;
                }
                Mode::Moving => {
                    let (pre, suf) = self.split.get(site).copied().unwrap_or((0, 0));
                    let n = pts.len();
                    if pre >= n {
                        return;
                    }
                    if closed {
                        self.emit(kind, pts, c, w, o0, o1, closed);
                        return;
                    }
                    // the moving middle, from the last static point at each end
                    let a = pre.saturating_sub(1);
                    let b = (n - suf + 1).min(n);
                    if b >= a + 2 {
                        self.emit(kind, &pts[a..b], c, w, o0, o1, false);
                    }
                    return;
                }
            }
        }
        if self.mode == Mode::Moving {
            self.emit(kind, pts, c, w, o0, o1, closed);
        }
    }
    pub(crate) fn emit(&mut self, kind: u8, pts: &[Vec2], c: Rgb, w: f32, o0: f32, o1: f32, closed: bool) {
        if pts.len() < 2 {
            return;
        }
        let first = (self.pts.len() / 2) as u32;
        for p in pts {
            let (x, y) = self.hp(*p);
            self.pts.push(x);
            self.pts.push(y);
        }
        self.cmds.push(Cmd { kind, closed: closed as u8, r: c.0, g: c.1, b: c.2, pad: [0; 3], width: w, o0, o1, first, count: pts.len() as u32 });
    }
    fn line(&mut self, p: &[Vec2], c: Rgb, w: f32, o: f32) {
        self.push(LINE, p, c, w * WS, o, o, false);
    }
    fn line_closed(&mut self, p: &[Vec2], c: Rgb, w: f32, o: f32) {
        self.push(LINE, p, c, w * WS, o, o, true);
    }
    fn hot(&mut self, p: &[Vec2], c: Rgb, w: f32, o: f32) {
        self.push(HOT, p, c, w * WS, o, o, false);
    }
    /// a handle's ring in px (make_skin.py handle_ring): a circle and four ticks
    fn ring(&mut self, at: Vec2, c: Rgb, r: f32, o: f32) {
        if self.mode != Mode::Moving {
            return;
        }
        let (x, y) = self.hp(at);
        let first = (self.pts.len() / 2) as u32;
        let n = 28;
        for i in 0..n {
            let an = i as f32 / n as f32 * std::f32::consts::TAU;
            self.pts.push(x + r * an.cos());
            self.pts.push(y + r * an.sin());
        }
        self.cmds.push(Cmd { kind: LINE, closed: 1, r: c.0, g: c.1, b: c.2, pad: [0; 3], width: 1.3, o0: o, o1: o, first, count: n });
        let t = 4.0;
        for (a, b) in [((x - r - t, y), (x - r + 2.0, y)), ((x + r - 2.0, y), (x + r + t, y)), ((x, y - r - t), (x, y - r + 2.0)), ((x, y + r - 2.0), (x, y + r + t))] {
            let first = (self.pts.len() / 2) as u32;
            self.pts.extend_from_slice(&[a.0, a.1, b.0, b.1]);
            self.cmds.push(Cmd { kind: LINE, closed: 0, r: c.0, g: c.1, b: c.2, pad: [0; 3], width: 1.2, o0: o, o1: o, first, count: 2 });
        }
    }

    /// The draw list for the posture now. Returns false when nothing changed since the last build
    /// (and `force` is false): the list is then as it was.
    pub fn build(&mut self, force: bool) -> bool {
        if self.rich.is_some() {
            return self.build_rich(force, None);
        }
        let serial = self.snap.serial();
        if !force && self.built == Some(serial) {
            return false;
        }
        self.built = Some(serial);
        let (a, level) = self.snap.read();
        self.cmds.clear();
        self.pts.clear();
        self.draw(&a, level);
        true
    }

    /// the GPU drawing's (live_rich.rs) or the skin's
    pub(crate) fn draw(&mut self, a: &HumanArtic, level: f64) {
        if let Some(r) = self.rich.as_ref() {
            // the 3D head turns as a whole: it has no static picture
            if r.three_d {
                if self.mode == Mode::Moving {
                    self.draw_3d(a);
                }
            } else {
                self.draw_rich(a);
            }
        } else {
            self.draw_plain(a, level);
        }
    }

    /// the tract and the head for posture `a` (the frame is kept in self.frame)
    /// The tract and the head for posture `a`: the last ones again while the posture holds (the
    /// GPU drawing runs 20 times a second and the posture often stands still while the sound moves)
    pub(crate) fn compute(&mut self, a: &HumanArtic) -> (HumanFrame, head::Head) {
        self.site = 0;
        if let Some((ka, f, h)) = self.geo.take() {
            if ka == *a {
                return (f, h);
            }
            self.frame = f;   // its buffers, for the new frame
        }
        self.tract.compute(a, &mut self.frame);
        let f = std::mem::replace(&mut self.frame, HumanFrame::with_capacity());
        let h = head::head(&self.tract, &f, a);
        (f, h)
    }
    pub(crate) fn keep_frame(&mut self, a: &HumanArtic, f: HumanFrame, h: head::Head) {
        self.geo = Some((*a, f, h));
    }

    /// Every outline of the head for posture `a` and output level `level`, in the skin's order,
    /// through push() (which keeps what the mode asks for).
    fn draw_plain(&mut self, a: &HumanArtic, level: f64) {
        let a = *a;
        self.site = 0;
        self.tract.compute(&a, &mut self.frame);
        let f = std::mem::replace(&mut self.frame, HumanFrame::with_capacity());
        let h = head::head(&self.tract, &f, &a);
        let k = self.tract.scale();

        // ---- under the tongue: the head (make_skin.py draw_static), the sound fan, the larynx
        self.line(h.get("inset"), BLUE_DIM, 0.9, 0.9);
        self.line(h.get("skull"), BLUE_DIM, 0.9, 1.0);
        self.line(h.get("brain"), BLUE_MID, 1.1, 1.0);
        self.line(h.get("sulcus"), BLUE_DIM, 0.9, 1.0);
        self.line(h.get("eye"), BLUE_MID, 1.1, 1.0);
        self.line(h.get("lens"), BLUE_DIM, 0.9, 1.0);
        for q in h.list("vertebrae") {
            self.line_closed(q, BLUE_DIM, 1.0, 1.0);
        }
        self.line(h.get("cord_a"), BLUE_DIM, 0.8, 0.8);
        self.line(h.get("cord_b"), BLUE_DIM, 0.8, 0.6);
        self.line(h.get("nasal"), BLUE_MID, 1.0, 1.0);
        for q in h.list("turbinates") {
            self.line_closed(q, BLUE_DIM, 0.9, 1.0);
        }
        self.line(h.get("pal_oral"), BLUE_MID, 1.1, 1.0);
        self.line(h.get("pal_nasal"), BLUE_MID, 1.1, 1.0);
        self.hot(h.get("skin_upper"), BLUE, 1.7, 1.0);
        self.hot(h.get("neck_front"), BLUE, 1.7, 1.0);
        // the back wall from below the lowest the larynx goes, up to the soft palate's lid
        let wall_bottom = f.glottis.y - (a.larynx + 1.5) * k;
        let mut wall = wall_run(h.get("wall"), wall_bottom, 99.0);
        if f.velum.len() > 11 {
            wall.push(f.velum[11]);
        }
        self.hot(&wall, BLUE, 1.4, 1.0);
        self.hot(h.get("palate"), BLUE, 1.4, 1.0);
        self.line(h.get("upper_teeth"), BLUE_MID, 1.1, 1.0);
        // the sound fan: the throat's and the mouth's cross-section lines, into the tongue
        let fo = fan_opacity(level) as f32;
        if fo > 0.003 {
            for g in &f.grid {
                if g.region != 1 && g.region != 2 {
                    continue;
                }
                let (dx, dy) = (g.inner.x - g.outer.x, g.inner.y - g.outer.y);
                let n = (dx * dx + dy * dy).sqrt();
                if n < 1e-6 {
                    continue;
                }
                let d = v(dx / n, dy / n);
                let end = ray_enter(g.outer, d, &f.tongue).map_or(n, |t| t + FAN_MARGIN);
                let seg = [g.outer, v(g.outer.x + d.x * end, g.outer.y + d.y * end)];
                // (always moving: emit, not push, so the outlines after it keep their sites)
                if self.mode == Mode::Moving {
                    if fo >= 0.78 {
                        self.emit(HOT, &seg, AMBER, 1.15, fo, fo, false);
                    } else {
                        self.emit(LINE, &seg, AMBER, 1.1, fo, fo, false);
                    }
                }
            }
        }
        // the larynx (draw_larynx)
        self.line(h.get("hyoid"), BLUE_DIM, 1.0, 1.0);
        self.line(h.get("thyroid"), BLUE_DIM, 1.0, 1.0);
        self.line(h.get("trachea_l"), BLUE_MID, 1.0, 1.0);
        self.line(h.get("trachea_r"), BLUE_MID, 1.0, 1.0);
        for q in h.list("rings") {
            self.line_closed(q, BLUE_DIM, 0.9, 1.0);
        }
        self.line(h.get("glottis_wall"), BLUE, 1.2, 0.8);
        self.line_closed(h.get("fold_l"), BLUE, 1.0, 1.0);
        self.line_closed(h.get("fold_r"), BLUE, 1.0, 1.0);
        let epi = h.get("epiglottis").to_vec();
        if epi.len() >= 2 {
            self.line(&epi[..2], BLUE, 2.2, 0.85);
        }
        self.ring(h.handle("larynx"), BLUE_MID, 5.0, 0.8);

        // ---- the tongue's inside
        let tongue = h.get("tongue").to_vec();
        self.push(FILL, &tongue, (0, 0, 0), 0.0, 1.0, 1.0, true);

        // ---- on top: the tongue (draw_tongue)
        for q in h.list("fibres") {
            self.push(CLIPPED, q, GREEN, 0.8 * WS, 0.32, 0.32, false);
        }
        if tongue.len() > TONGUE_FREN + 3 {
            self.hot(&tongue[..TONGUE_FREN - 3], GREEN, 1.6, 1.0);
            self.push(HOT, &tongue[TONGUE_FREN - 4..=TONGUE_FREN], GREEN, 1.6 * WS, 1.0, 0.15, false);
        }
        if epi.len() >= 2 {
            self.line(&epi[1..], BLUE, 2.2, 0.85);
        }
        let iw = h.get("inner_wall");
        if iw.len() >= 4 {
            self.line(&iw[1..4], BLUE, 1.3, 0.9);
        }
        self.ring(h.handle("tongue"), GREEN, 8.0, 1.0);
        self.ring(h.handle("tip"), BLUE_MID, 5.0, 0.8);
        // the jaw (draw_jaw)
        self.hot(h.get("jaw_lower"), RED, 1.5, 1.0);
        self.line(h.get("jaw_upper"), RED, 1.0, 0.45);
        self.line(h.get("lower_teeth"), BLUE_MID, 1.1, 1.0);
        if tongue.len() > TONGUE_FREN + 3 {
            self.push(HOT, &tongue[TONGUE_FREN..TONGUE_FREN + 3], GREEN, 1.6 * WS, 0.3, 1.0, false);
        }
        self.ring(h.handle("jaw"), RED, 7.0, 0.95);
        // the soft palate (draw_velum)
        self.line(&chaikin(h.get("velum"), 3), WHITE, 1.25, 0.92);
        self.ring(h.handle("velum"), WHITE, 6.0, 0.9);
        // the lips (draw_upper, draw_lower)
        self.hot(&chaikin(h.get("upper_lip"), 1), PINK, 1.5, 1.0);
        let sl = h.get("skin_lower");
        let nf = h.get("neck_front").len();
        if nf >= 1 && sl.len() > nf {
            self.hot(&sl[nf - 1..], BLUE, 1.7, 1.0);
        }
        self.hot(&chaikin(h.get("lower_lip"), 1), PINK, 1.5, 1.0);
        self.ring(h.handle("lips"), PINK, 7.0, 0.95);
        self.frame = f;
    }
}

/// GPU Face's view, from the audio thread with cm_live_publish: 3D on (1) or off, and the 3D head's
/// turn in degrees from the side view.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_set_view(s: *const crate::LiveSnapHandle, three_d: i32, turn_degrees: f32) {
    if s.is_null() {
        return;
    }
    // SAFETY: the plugin keeps the snapshot alive while engines publish into it
    let snap = unsafe { &*(s as *const Snapshot) };
    snap.set_view(three_d != 0, turn_degrees);
}

/// Each point's own opacity (one float a point), for the commands whose pad[0] has POINT_ALPHA;
/// null when the list has none.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_alphas(l: *const Live) -> *const f32 {
    // SAFETY: a drawer from cm_live_new
    unsafe { l.as_ref() }.filter(|lv| !lv.alphas.is_empty()).map_or(std::ptr::null(), |lv| lv.alphas.as_ptr())
}

/// 1 when the list's lines blend by their brightest instead of adding (the 3D head).
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_blend_max(l: *const Live) -> i32 {
    // SAFETY: a drawer from cm_live_new
    unsafe { l.as_ref() }.is_some_and(|lv| lv.blend_max) as i32
}
