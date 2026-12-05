//! One frame of the 3D head (src/live3d.rs) for a few postures, bodies and camera azimuths, as JSON
//! under ../build/live3d/ (for a picture check), and the time one update() takes.
//!
//!     cargo run --release --example dump3d
//!
//! Each file: the camera (eye, target, vertical field of view in degrees), the depth fog (near, far)
//! and the lines: color, width, hot, closed, fixed, the points (body cm, after the head's own turn)
//! with each point's alpha and its depth-fog factor (multiply them for the brightness).
use chimera::anatomy::human::{BODY_CHILD, BODY_FEMALE, BODY_MALE, HumanArtic, HumanBody, HumanVocalTract, NEUTRAL};
use chimera_mpc_engine::head;
use chimera_mpc_engine::live_rich::Tele;
use chimera_mpc_engine::live3d::{Anatomy3D, Camera3, FOV_DEG, Face3, Gaze3, Lines3, REST_ARTIC, View3};
use std::fmt::Write as _;
use std::time::Instant;

fn with(f: impl Fn(&mut HumanArtic)) -> HumanArtic {
    let mut a = NEUTRAL;
    f(&mut a);
    a
}

/// a voiced vowel's telemetry, roughly (for the airflow, the pressure rings and the sparks)
fn fake_tele() -> Tele {
    let mut t = Tele { fs: 48000.0, f0: 120.0, voicing: 1.0, gate: 1.0, out_rms: 0.1, p_lung: 8.0, noise_level: 300.0, noise_s: 14.0, ph_len: 8.0, or_len: 9.0, n_ph: 20, n_or: 24, ..Default::default() };
    for i in 0..44 {
        t.pressure[i] = 3000.0 - 60.0 * i as f32;
        t.flow[i] = 250.0;
        t.area[i] = 1.0 + (i % 7) as f32 * 0.5;
    }
    t
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn json(an: &Anatomy3D, cam: &Camera3, out: &Lines3) -> String {
    let mut s = String::new();
    let (near, far) = an.fog();
    let _ = write!(s, "{{\"camera\":{{\"eye\":[{:.4},{:.4},{:.4}],\"target\":[{:.4},{:.4},{:.4}],\"fov\":{FOV_DEG}}},\"fog\":[{near:.3},{far:.3}],\"lines\":[", cam.eye[0], cam.eye[1], cam.eye[2], cam.target[0], cam.target[1], cam.target[2]);
    for (i, l) in out.lines.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{{\"rgb\":\"{}\",\"width\":{},\"hot\":{},\"closed\":{},\"fixed\":{},\"pts\":[", hex(l.rgb), l.width, l.hot, l.closed, l.fixed);
        for (j, p) in out.points(l).iter().enumerate() {
            let w = an.to_world(*p);
            let _ = write!(s, "{}[{:.4},{:.4},{:.4}]", if j > 0 { "," } else { "" }, w[0], w[1], w[2]);
        }
        s.push_str("],\"alpha\":[");
        for (j, a) in out.alphas(l).iter().enumerate() {
            let _ = write!(s, "{}{:.3}", if j > 0 { "," } else { "" }, a);
        }
        s.push_str("],\"fog\":[");
        for (j, p) in out.points(l).iter().enumerate() {
            let _ = write!(s, "{}{:.3}", if j > 0 { "," } else { "" }, an.fog_at(cam, *p));
        }
        s.push_str("]}");
    }
    s.push_str("]}");
    s
}

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/live3d");
    std::fs::create_dir_all(&dir).expect("make build/live3d");
    let tele = fake_tele();
    let postures: [(&str, HumanArtic); 4] = [("neutral", NEUTRAL), ("ah", with(|a| { a.jaw = 2.0; a.lip_ap = 1.6; a.tb_y -= 0.8; })), ("oo", with(|a| { a.lip_prot = 1.2; a.lip_width = 0.0; a.lip_ap = 0.3; a.tb_x -= 1.0; a.tb_y += 0.6; })), ("closed", REST_ARTIC)];
    let azimuths: [(&str, f64); 4] = [("side", 0.0), ("home", 0.62), ("front", std::f64::consts::FRAC_PI_2), ("back", 2.4)];
    let bodies: [(&str, HumanBody); 3] = [("male", BODY_MALE), ("female", BODY_FEMALE), ("child", BODY_CHILD)];
    let mut an = Anatomy3D::new();
    let mut out = Lines3::new();
    let mut written = 0;
    for (bname, body) in bodies {
        let mut tract = HumanVocalTract::new(body);
        for (pname, a) in postures.iter() {
            // the other bodies: the neutral posture only
            if bname != "male" && *pname != "neutral" {
                continue;
            }
            let f = tract.compute_new(a);
            let hd = head::head(&tract, &f, a);
            for (aname, az) in azimuths {
                let (target, d) = an.target_and_distance(&body, 1.0);
                let cam = Camera3 { eye: Anatomy3D::eye_at(target, d, az, 0.2), target };
                // a few frames, so the airflow's streaks and the afterglow have a past
                for _ in 0..4 {
                    out.clear();
                    an.update(&body, &f, a, &hd, Some(&tele), &Face3::default(), &Gaze3::default(), &View3::default(), &cam, 1.0 / 30.0, &mut out);
                }
                let path = dir.join(format!("{bname}_{pname}_{aname}.json"));
                std::fs::write(&path, json(&an, &cam, &out)).expect("write");
                written += 1;
                if aname == "home" {
                    println!("{bname} {pname}: {} points, {} lines ({} fixed)", out.pts.len(), out.lines.len(), out.lines.iter().filter(|l| l.fixed).count());
                }
            }
        }
    }
    println!("wrote {written} frames to {}", dir.display());

    // the time per update(), the male body, the posture moving every frame (the tract and head are
    // computed outside the timing, as the caller does)
    let body = BODY_MALE;
    let mut tract = HumanVocalTract::new(body);
    let frames: Vec<_> = (0..64)
        .map(|i| {
            let a = with(|a| a.jaw = 0.6 + 1.2 * (i as f64 * 0.3).sin());
            let f = tract.compute_new(&a);
            let hd = head::head(&tract, &f, &a);
            (a, f, hd)
        })
        .collect();
    let (target, d) = an.target_and_distance(&body, 1.0);
    let cam = Camera3 { eye: Anatomy3D::eye_at(target, d, 0.62, 0.2), target };
    let t0 = Instant::now();
    let mut fresh = Anatomy3D::new();
    out.clear();
    fresh.update(&body, &frames[0].1, &frames[0].0, &frames[0].2, None, &Face3::default(), &Gaze3::default(), &View3::default(), &cam, 0.05, &mut out);
    println!("first update (builds the body's rest shapes): {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);
    for (label, tl) in [("no telemetry", None), ("telemetry", Some(&tele))] {
        let n = 2000;
        let t0 = Instant::now();
        for i in 0..n {
            let (a, f, hd) = &frames[i % frames.len()];
            out.clear();
            fresh.update(&body, f, a, hd, tl, &Face3::default(), &Gaze3::default(), &View3::default(), &cam, 0.05, &mut out);
        }
        let us = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("update(), {label}: {us:.0} us ({} points, {} lines)", out.pts.len(), out.lines.len());
    }
}
