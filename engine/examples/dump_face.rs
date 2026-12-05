//! The outlines the skin's face is drawn from, as JSON on stdout (tools/make_skin.py reads it):
//! the male body's tract at rest ("rest", for the parts that stay put) and at every frame of each
//! moving layer, from the same functions the engine picks frames with (src/face.rs): "jaw",
//! "larynx", "velum", "tongue" (the clustered outlines in src/face_tables.rs), "upper" (the upper
//! lip) and "lower" (the lower lip: one list per pair of jaw frames). Points are body centimeters (x forward, y up).
//!
//! Each frame also carries "head": the head around the tract (skin, skull, brain, eye, nasal
//! cavity, palate, vertebrae, larynx, tongue fibres...), ported from CHIMERA's head template
//! (src/ui/render/profile.ts buildProfile, as docs/mockups/gen/face.ts draws it), and "handles":
//! the ring positions on the tongue, jaw, lips and soft palate. Built on the same frame and P()
//! mapping as the airway, so the head lines up with the moving mouth exactly.
//!
//!     cargo run --release --example dump_face > ../build/face.json
//!
//! Each frame also has "wall" (the back wall of the throat up to the soft palate's lid), "palate"
//! (the hard palate's landmarks), "neck_front" (the skin under the chin, part of skin_lower) and
//! "grid" (the tract's cross-section lines: outer point, inner point, region), from which the
//! skin draws the amber sound fan.
use chimera::anatomy::geom::Vec2;
use chimera::anatomy::human::{BODY_MALE, HumanArtic, HumanFrame, HumanVocalTract, NEUTRAL, rest_tip};
use chimera::phonetics::planner::vowel_table;
use chimera_mpc_engine::{face, head};

fn pts(v: &[Vec2]) -> String {
    let inner: Vec<String> = v.iter().map(|p| format!("[{:.4},{:.4}]", p.x, p.y)).collect();
    format!("[{}]", inner.join(","))
}

/// The head template for one frame (src/head.rs), as JSON object members.
fn head_json(t: &HumanVocalTract, f: &HumanFrame, a: &HumanArtic) -> String {
    let h = head::head(t, f, a);
    let mut members: Vec<String> = h.single.iter().map(|(n, q)| format!("\"{n}\":{}", pts(q))).collect();
    for (n, list) in &h.multi {
        let inner: Vec<String> = list.iter().map(|q| pts(q)).collect();
        members.push(format!("\"{n}\":[{}]", inner.join(",")));
    }
    let hs: Vec<String> = h.handles.iter().map(|(n, q)| format!("\"{n}\":[{:.4},{:.4}]", q.x, q.y)).collect();
    format!("\"head\":{{{}}},\"handles\":{{{}}}", members.join(","), hs.join(","))
}

fn frame_json(t: &mut HumanVocalTract, a: &HumanArtic) -> String {
    let mut f = HumanFrame::with_capacity();
    t.compute(a, &mut f);
    let parts: [(&str, &[Vec2]); 11] = [
        ("outer", &f.outer),
        ("inner", &f.inner),
        ("tongue", &f.tongue),
        ("velum", &f.velum),
        ("upper_lip", &f.upper_lip),
        ("lower_lip", &f.lower_lip),
        ("upper_teeth", &f.upper_teeth),
        ("lower_teeth", &f.lower_teeth),
        ("jaw_bone", &f.jaw_bone),
        ("epiglottis", &f.epiglottis),
        ("nasal_cavity", &f.nasal_cavity),
    ];
    let body: Vec<String> = parts.iter().map(|(k, v)| format!("\"{k}\":{}", pts(v))).collect();
    let head = head_json(t, &f, a);
    let grid: Vec<String> = f.grid.iter().map(|g| format!("[{:.4},{:.4},{:.4},{:.4},{}]", g.outer.x, g.outer.y, g.inner.x, g.inner.y, g.region)).collect();
    format!("{{{},\"glottis\":[{:.4},{:.4}],\"grid\":[{}],{head}}}", body.join(","), f.glottis.x, f.glottis.y, grid.join(","))
}

fn main() {
    let mut t = HumanVocalTract::new(BODY_MALE);
    let frames = |list: Vec<HumanArtic>, t: &mut HumanVocalTract| -> String {
        let v: Vec<String> = list.iter().map(|a| frame_json(t, a)).collect();
        format!("[{}]", v.join(","))
    };
    let with = |f: &dyn Fn(&mut HumanArtic)| {
        let mut a = NEUTRAL;
        f(&mut a);
        a
    };
    let rest = frame_json(&mut t, &NEUTRAL);
    let jaw = frames((0..face::JAW_FRAMES).map(|i| with(&|a| a.jaw = face::jaw_value(i))).collect(), &mut t);
    let larynx = frames((0..face::LARYNX_FRAMES).map(|i| with(&|a| a.larynx = face::larynx_value(i))).collect(), &mut t);
    let velum = frames((0..face::VELUM_FRAMES).map(|i| with(&|a| a.velum = face::velum_value(i))).collect(), &mut t);
    let tongue = frames((0..face::TONGUE_FRAMES).map(face::tongue_value).collect(), &mut t);
    let upper = frames(
        (0..face::UPPER_FRAMES)
            .map(|i| {
                let (ap, prot) = face::upper_value(i);
                with(&|a| {
                    a.lip_ap = ap;
                    a.lip_prot = prot;
                })
            })
            .collect(),
        &mut t,
    );
    let lower: Vec<String> = (0..face::LOWER_GATES)
        .map(|g| {
            let list = (0..face::LOWER_FRAMES)
                .map(|i| {
                    let (ap, prot) = face::lower_value(i);
                    with(&|a| {
                        a.jaw = face::lower_gate_jaw(g);
                        a.lip_ap = ap;
                        a.lip_prot = prot;
                    })
                })
                .collect();
            frames(list, &mut t)
        })
        .collect();
    // postures to judge the layers by: the frames the engine picks for each, and its true outline
    let incisor = t.palate().last().map(|q| (q.x, q.y)).unwrap();
    let vowel = |ipa: &str| vowel_table().get("male").and_then(|v| v.get(ipa)).map(|v| v.artic.apply_to(&NEUTRAL)).unwrap_or(NEUTRAL);
    let mut checks: Vec<(&str, HumanArtic)> = vec![("rest", NEUTRAL), ("a", vowel("ɑ")), ("i", vowel("i")), ("u", vowel("u"))];
    // a closed consonant: the lips pressed shut for /p/
    checks.push(("p", with(&|a| {
        a.lip_ap = -0.2;
        a.jaw = 0.35;
    })));
    // the tongue tip rests where the jaw and the tongue body put it, as the voice holds it
    for (_, a) in checks.iter_mut() {
        let tip = rest_tip(a.jaw, a.tb_x, a.tb_y);
        (a.tt_x, a.tt_y) = (tip.x, tip.y);
    }
    let posture: Vec<String> = checks
        .iter()
        .map(|(name, a)| {
            let pick = [face::jaw_frame(a.jaw), face::tongue_frame(a, usize::MAX), face::upper_frame(a, incisor), face::lower_frame(a, incisor), face::larynx_frame(a.larynx), face::velum_frame(a.velum)];
            format!("\"{name}\":{{\"frames\":{:?},\"true\":{}}}", pick, frame_json(&mut t, a))
        })
        .collect();
    println!(
        "{{\"rest\":{rest},\"jaw\":{jaw},\"larynx\":{larynx},\"velum\":{velum},\"tongue\":{tongue},\"upper\":{upper},\"lower\":[{}],\"postures\":{{{}}}}}",
        lower.join(","),
        posture.join(",")
    );
}
