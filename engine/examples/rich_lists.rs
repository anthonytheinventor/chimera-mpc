//! GPU Face's GPU drawing (src/live_rich.rs) driven by a real engine: plays each mode as the plugin
//! would (the audio thread's cm_face and cm_live_publish once a block), builds the drawing's list
//! 20 times a second of audio as the drawing thread does, and writes every list to
//! build/live_face/rich_lists.bin for tools/live_face/rich_render.cpp to draw on a GPU (Mesa in WSL).
//! Prints the drawing's build time and how often a frame changed.
//!
//!   cargo run --release --example rich_lists
use chimera_mpc_engine::*;
use std::ffi::CString;
use std::io::Write;

const FS: f64 = 44100.0;
const W: f64 = 584.0;
const H: f64 = 540.0;

struct Rig {
    h: *mut ChimeraMpc,
    snap: *const LiveSnapHandle,
    live: *mut live::Live,
    params: Vec<f32>,
    t: f64,
    next_frame: f64,
    out: std::fs::File,
    frames: usize,
    changed: usize,
    build_ms: f64,
    worst_ms: f64,
    scene: String,
    shot: usize,
    /// the last list's commands as hashes (to tell what changed, with RICH_DEBUG set)
    last: Vec<(u64, u8, (u8, u8, u8), u32)>,
}

fn hashes(live: *const live::Live, n: i32) -> Vec<(u64, u8, (u8, u8, u8), u32)> {
    let c = cm_live_cmds(live);
    let p = cm_live_points(live);
    // SAFETY: n commands and their points
    let cmds = unsafe { std::slice::from_raw_parts(c, n as usize) };
    cmds.iter()
        .map(|d| {
            let pts = unsafe { std::slice::from_raw_parts(p.add(2 * d.first as usize), 2 * d.count as usize) };
            let mut h = 0xcbf29ce484222325u64;
            for b in pts.iter().flat_map(|x| x.to_bits().to_le_bytes()).chain([d.kind, d.r, d.g, d.b]).chain(d.o0.to_bits().to_le_bytes()).chain(d.width.to_bits().to_le_bytes()) {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            (h, d.kind, (d.r, d.g, d.b), d.count)
        })
        .collect()
}

impl Rig {
    fn write(&mut self, kind: u32, name: &str, n: i32) {
        let f = &mut self.out;
        f.write_all(&kind.to_le_bytes()).unwrap();
        f.write_all(&(name.len() as u32).to_le_bytes()).unwrap();
        f.write_all(name.as_bytes()).unwrap();
        if kind == 2 {
            return;
        }
        let c = cm_live_cmds(self.live);
        let p = cm_live_points(self.live);
        // SAFETY: n commands from the drawer, points up to the largest first + count
        let cmds = unsafe { std::slice::from_raw_parts(c, n as usize) };
        let np = cmds.iter().map(|d| d.first + d.count).max().unwrap_or(0);
        f.write_all(&n.to_le_bytes()).unwrap();
        f.write_all(&np.to_le_bytes()).unwrap();
        // SAFETY: plain data
        f.write_all(unsafe { std::slice::from_raw_parts(c as *const u8, n as usize * std::mem::size_of::<live::Cmd>()) }).unwrap();
        f.write_all(unsafe { std::slice::from_raw_parts(p as *const u8, np as usize * 8) }).unwrap();
        // the points' own opacities (the 3D head; 0 when none) and whether the lines blend by max
        let al = live::cm_live_alphas(self.live);
        let na = if al.is_null() { 0 } else { np };
        f.write_all(&na.to_le_bytes()).unwrap();
        // SAFETY: the drawer fills an opacity for every point up to the last flagged command's; points
        // past them (2D text) have none, so only as many as the list has are written
        if na > 0 {
            let have = unsafe { (*self.live).alphas.len() } as u32;
            let na = na.min(have);
            f.write_all(unsafe { std::slice::from_raw_parts(al as *const u8, na as usize * 4) }).unwrap();
            for _ in na..np {
                f.write_all(&1.0f32.to_le_bytes()).unwrap();
            }
        }
        f.write_all(&(live::cm_live_blend_max(self.live) as u32).to_le_bytes()).unwrap();
    }

    fn static_list(&mut self) {
        let n = cm_live_build_static(self.live);
        self.write(0, "static", n);
    }

    /// render `seconds` of audio, building the drawing every 50 ms; `shots`: the frames to keep as
    /// pictures are named after the scene
    fn run(&mut self, seconds: f64) {
        let mut buf = [0.0f32; 128];
        let mut face = [0i32; 8];
        let blocks = (seconds * FS / 128.0) as usize;
        for _ in 0..blocks {
            cm_set_params(self.h, self.params.as_ptr(), p::COUNT as i32);
            cm_render(self.h, buf.as_mut_ptr(), 128);
            cm_face(self.h, face.as_mut_ptr());
            // RICH_3D=<degrees>: the 3D head at that turn; RICH_3D=sweep turns it from -40 to 120 every 6 s
            if let Ok(v) = std::env::var("RICH_3D") {
                let turn = if v == "sweep" { -40.0 + 160.0 * ((self.t % 6.0) / 6.0) as f32 } else { v.parse().unwrap_or(35.0) };
                live::cm_live_set_view(self.snap as *const LiveSnapHandle, 1, turn);
            }
            cm_live_publish(self.h, self.snap);
            self.t += 128.0 / FS;
            if self.t >= self.next_frame {
                self.next_frame += 0.05;
                if cm_live_static_dirty(self.live) == 1 {
                    self.static_list();
                }
                let a = std::time::Instant::now();
                let n = cm_live_build_at(self.live, 0, self.t);
                let ms = a.elapsed().as_secs_f64() * 1e3;
                self.build_ms += ms;
                self.worst_ms = self.worst_ms.max(ms);
                self.frames += 1;
                self.shot += 1;
                let name = format!("{}_{:03}", self.scene, self.shot);
                if n > 0 {
                    self.changed += 1;
                    if std::env::var_os("RICH_DEBUG").is_some() {
                        let now = hashes(self.live, n);
                        let gone: Vec<_> = self.last.iter().filter(|x| !now.iter().any(|y| y.0 == x.0)).collect();
                        let new: Vec<_> = now.iter().filter(|x| !self.last.iter().any(|y| y.0 == x.0)).collect();
                        println!("{name}: {} new, {} gone; new: {:?}", new.len(), gone.len(), new.iter().take(6).map(|x| (x.1, x.2, x.3)).collect::<Vec<_>>());
                        // the texts that changed
                        let c = cm_live_cmds(self.live);
                        let p = cm_live_points(self.live);
                        let cmds = unsafe { std::slice::from_raw_parts(c, n as usize) };
                        for (d, hh) in cmds.iter().zip(now.iter()) {
                            if d.kind == 4 && new.iter().any(|x| x.0 == hh.0) {
                                let pts = unsafe { std::slice::from_raw_parts(p.add(2 * d.first as usize), 2 * d.count as usize) };
                                let t: String = (2..d.count as usize).map(|i| char::from_u32(pts[2 * i + 1] as u32).unwrap_or('?')).collect();
                                println!("   text {t:?} at {:.2},{:.2}", pts[4], pts[3]);
                            }
                        }
                        self.last = now;
                    }
                    self.write(1, &name, n);
                } else {
                    self.write(2, &name, 0);
                }
            }
        }
    }

    fn scene(&mut self, name: &str, page: i32) {
        self.scene = name.to_string();
        self.shot = 0;
        cm_live_set_page(self.live, page);
    }
}

fn main() {
    let project = format!("{}/..", env!("CARGO_MANIFEST_DIR"));
    // RICH_CONTENT and RICH_OUT move the Content folder and the output (to run it on an MPC)
    let content = std::env::var("RICH_CONTENT").unwrap_or_else(|_| format!("{project}/Content"));
    let dir = CString::new(content).unwrap();
    let h = cm_new(FS, dir.as_ptr(), std::ptr::null());
    assert!(!h.is_null());
    let snap = cm_live_snap_new();
    let live = cm_live_new_rich(snap, W, H);
    assert!(!live.is_null());
    let out_dir = std::env::var("RICH_OUT").unwrap_or_else(|_| format!("{project}/build/live_face"));
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut params = vec![0.0f32; p::COUNT];
    cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
    let mut r = Rig {
        h,
        snap,
        live,
        params,
        t: 0.0,
        next_frame: 0.0,
        out: std::fs::File::create(format!("{out_dir}/rich_lists.bin")).unwrap(),
        frames: 0,
        changed: 0,
        build_ms: 0.0,
        worst_ms: 0.0,
        scene: String::new(),
        shot: 0,
        last: Vec::new(),
    };
    r.static_list();
    // the worker plans the lyrics and the speech first
    for _ in 0..400 {
        r.scene("wait", 0);
        r.run(0.025);
        if cm_lyrics_ready(h) == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));

    // PLAY: breathe an "ah", then lips shut with the breath on (the cheeks puff)
    r.params[p::MODE] = 1.0;
    r.params[p::BREATHE] = 1.0;
    r.scene("play", 2);
    r.run(1.5);
    r.params[p::LIP_OPEN] = -0.3;
    r.scene("puff", 2);
    r.run(1.0);
    r.params[p::LIP_OPEN] = 0.7;
    r.params[p::BREATHE] = 0.0;
    r.scene("play_quiet", 2);
    r.run(1.5);

    // SING: a little tune with the lyrics
    r.params[p::MODE] = 0.0;
    r.scene("sing", 1);
    for note in [57, 59, 60, 62, 64, 62] {
        cm_note_on(h, note, 100);
        r.run(0.32);
        cm_note_off(h, note);
        r.run(0.06);
    }
    r.run(0.5);

    // SPEAK: the next line
    r.params[p::MODE] = 2.0;
    r.scene("speak", 3);
    r.run(0.2);
    cm_note_on(h, 60, 100);
    r.run(2.2);
    cm_note_off(h, 60);
    r.run(0.4);

    // BEATBOX: a few pads
    r.params[p::MODE] = 3.0;
    r.scene("beatbox", 4);
    for note in [36, 38, 42, 36] {
        cm_note_on(h, note, 110);
        r.run(0.25);
        cm_note_off(h, note);
    }
    r.run(0.4);

    // BODY: a female body in Play
    r.params[p::MODE] = 1.0;
    r.params[p::BODY] = 1.0;
    r.params[p::BREATHE] = 1.0;
    r.scene("female", 6);
    r.run(2.0);

    // BODY: a child body in Play, then singing
    r.params[p::BODY] = 2.0;
    r.scene("child", 6);
    r.run(2.0);
    r.params[p::BREATHE] = 0.0;
    r.params[p::MODE] = 0.0;
    r.scene("child_sing", 1);
    for note in [64, 67, 69] {
        cm_note_on(h, note, 100);
        r.run(0.32);
        cm_note_off(h, note);
        r.run(0.06);
    }

    println!(
        "{} frames, {} changed; build {:.2} ms a frame on average, {:.2} ms at worst (this computer)",
        r.frames,
        r.changed,
        r.build_ms / r.frames.max(1) as f64,
        r.worst_ms
    );
    cm_live_free(live);
    cm_free(h);
    cm_live_snap_free(snap);
}
