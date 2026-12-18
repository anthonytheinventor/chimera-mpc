#!/usr/bin/env python3
"""make_manual.py - builds the CHIMERA MPC user manual (PDF) from the text in manual/.

Run it from anywhere (Windows, macOS or Linux; needs Python 3.8+, Pillow for make_skin.py's
import, and Chrome, Edge or Chromium for the PDF):

    python "plugins/CHIMERA MPC/tools/make_manual.py"

Reads   plugin.json                 the version
        build/params.json           parameters and defaults (written by the build)
        build/face.json             the head and the vocal tract, in body cm (cover and figures)
        build/preview/page_N_*.png  the ten screens (make_skin.py writes them)
        the built skin              BODY's MPE button and the MPE page (mpe_pictures.py)
        src/CHIMERAMPC.cpp          each knob's range and unit, and the built-in programs
        tools/make_skin.py          pages, groups, geometry and palette (imported; it draws and
                                    writes nothing here)
        skins/Q-Links.json          the Q-Links in the MPC's Program mode
        ../chimera-vocal-synth      CHIMERA's beat patterns (crates/chimera/src/phonetics/beatbox.rs)
                                    and the Hershey Simplex font the screen uses
        manual/manual.md            the chapters
        manual/controls.md          one entry per control
        manual/screen.md            one entry per screen item that is not a control
        manual/programs.md          one line per program
        manual/manual.css           the look
Writes  manual/CHIMERA-MPC-Manual.html   (kept: open it in a browser to check the text)
        manual/CHIMERA-MPC-Manual.pdf

The checks: the build STOPS if a control has no entry in controls.md, a screen item has no entry in
screen.md, a program has no line in programs.md, a page has no [[controls PAGE]], or the text names
something the manual must never name (see BANNED), or leaves out the unofficial notice. It WARNS
about stale screenshots and about sentences that look passive or use a "not X but Y" turn (the
house style: active voice, plain statements).

Options
    --html-only        write the HTML, skip the PDF
    --browser PATH     the Chrome / Edge / Chromium executable to print with (or CHIMERA_MANUAL_BROWSER)
"""

import argparse
import base64
import html
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True          # importing make_skin must not leave __pycache__ in the repo

HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(HERE)
MANUAL = os.path.join(PROJECT, "manual")
OUT_HTML = os.path.join(MANUAL, "CHIMERA-MPC-Manual.html")
OUT_PDF = os.path.join(MANUAL, "CHIMERA-MPC-Manual.pdf")

# Never printed: a trademark that has nothing to do with this plugin.
BANNED = ["D" + "olby"]
# Always printed: Jameson Hodge's condition for the name and the look.
REQUIRED = ["unofficial"]

WARNINGS = []


def warn(msg):
    WARNINGS.append(msg)
    print("make_manual: WARNING: " + msg)


def die(msgs):
    if isinstance(msgs, str):
        msgs = [msgs]
    print("make_manual: STOPPED. Nothing was written.", file=sys.stderr)
    for m in msgs:
        print("  - " + m, file=sys.stderr)
    sys.exit(1)


def read(path):
    with open(path, "r", encoding="utf-8") as f:
        return f.read()


def esc(s):
    return html.escape(str(s), quote=True)


def rgb(c):
    return "#%02x%02x%02x" % tuple(c[:3])


def slug(s):
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")


def base_name(name):
    """Step 5 -> Step, Note 12 -> Note, Accent 3 -> Accent: one entry covers all sixteen."""
    m = re.match(r"^(Step|Note|Accent) \d+$", name)
    return m.group(1) if m else name


def rel(path):
    return os.path.relpath(path, MANUAL).replace(os.sep, "/")


# --------------------------------------------------------------------------------------------
# Inputs
# --------------------------------------------------------------------------------------------
def load_skin():
    try:
        sys.path.insert(0, HERE)
        return __import__("make_skin")
    except Exception as e:  # noqa: BLE001
        die("cannot import tools/make_skin.py (%s: %s). It needs Pillow and the SDK's tools/gen_ui.py." % (type(e).__name__, e))


NUM = r"(-?\d+(?:\.\d+)?)f?"


def source_ranges(cpp):
    """{name: (lo, hi, unit)} from the floatParam / logParam lines, and the pct() helper (0..100 %)."""
    ranges = {}
    r = re.compile(r'(?:floatParam|logParam)\s*\(\s*"[^"]*"\s*,\s*"([^"]+)"\s*,\s*' + NUM + r"\s*,\s*" + NUM +
                   r'\s*,\s*[^,]+,\s*"([^"]*)"')
    for m in r.finditer(cpp):
        ranges[m.group(1)] = (float(m.group(2)), float(m.group(3)), m.group(4))
    for m in re.finditer(r'pct\(\s*"[^"]*"\s*,\s*"([^"]+)"\s*,', cpp):
        ranges[m.group(1)] = (0.0, 100.0, "%")
    return ranges


def source_programs(cpp):
    """[(name, [14 values or None])] in the MPC's order; None where the source uses a default."""
    out = []
    for m in re.finditer(r'addProgram\(\s*"([^"]+)"\s*,\s*\{(.*?)\}\s*\)', cpp, re.S):
        vals = []
        for tok in re.split(r",(?![^\[]*\])", m.group(2)):
            tok = tok.strip()
            mm = re.match(r"^" + NUM + r"$", tok)
            vals.append(float(mm.group(1)) if mm else None)
        out.append((m.group(1), vals))
    return out


def beat_presets(chimera):
    path = os.path.join(chimera, "crates", "chimera", "src", "phonetics", "beatbox.rs")
    if not os.path.isfile(path):
        die("CHIMERA's beatbox.rs not found at %s (the fork belongs beside the SDK folder)" % path)
    out = []
    for m in re.finditer(r'BeatPreset\s*\{\s*name:\s*"([^"]+)",\s*bpm:\s*' + NUM + r",\s*swing:\s*" + NUM + r',\s*text:\s*"([^"]+)"', read(path)):
        steps = [s for s in m.group(4).replace("|", " ").split() if s]
        out.append({"name": m.group(1), "bpm": float(m.group(2)), "swing": float(m.group(3)), "steps": steps})
    if len(out) != 7:
        warn("beatbox.rs: found %d beat presets, the plugin lists 7" % len(out))
    return out


def parse_entries(path, keyed, keys=("what", "listen", "try", "note", "range")):
    text = re.sub(r"<!--.*?-->", "", read(path), flags=re.S)
    entries, name, key = {}, None, None
    for n, line in enumerate(text.split("\n"), 1):
        if line.startswith("## "):
            name = line[3:].strip()
            if name in entries:
                die("%s: entry '%s' appears twice" % (os.path.basename(path), name))
            entries[name] = {} if keyed else {"text": ""}
            key = None
            continue
        if not line.strip() or name is None:
            if line.strip():
                die("%s line %d: text before the first '## name'" % (os.path.basename(path), n))
            continue
        if keyed:
            m = re.match(r"^([a-z]+):\s*(.*)$", line)
            if m:
                key = m.group(1)
                if key not in keys:
                    die("%s line %d: unknown key '%s:' in entry '%s'" % (os.path.basename(path), n, key, name))
                entries[name][key] = m.group(2).strip()
            elif key:
                s = line.strip()
                entries[name][key] += ("\n- " + s[2:].strip()) if s.startswith("- ") else (" " + s)
            else:
                die("%s line %d: expected 'what: ...' in entry '%s'" % (os.path.basename(path), n, name))
        else:
            entries[name]["text"] = (entries[name]["text"] + " " + line.strip()).strip()
    return entries


def entry_parts(text):
    parts = text.split("\n- ")
    return parts[0].strip(), [p.strip() for p in parts[1:]]


UNIT_TEXT = {"ct": " cents", "cmH2O": " cmH₂O", "%": "%", "dB": " dB", "ms": " ms", "Hz": " Hz", "cm": " cm",
             "cm2": " cm²", "bpm": " BPM", "x": "×", "": ""}


def fmt_num(v):
    return ("%g" % v).replace("-", "−")


def with_unit(value, unit):
    return "%s%s" % (str(value).replace("-", "−") if re.match(r"^-?[\d.]+$", str(value)) else value, UNIT_TEXT.get(unit, " " + unit))


class Data:
    pass


# --------------------------------------------------------------------------------------------
# The pages: numbered Q-Link cells and lettered screen items, in make_skin's own geometry
# --------------------------------------------------------------------------------------------
def page_model(d, page, pi):
    mk = d.mk
    pm = {"name": page["name"], "index": pi, "fn": page["fn"], "sub": page["sub"], "groups": [], "cells": [], "callouts": []}
    # ---- numbered cells (the Q-Link encoders) ----
    if page.get("groups"):
        n = 0
        for g, (title, names) in enumerate(page["groups"]):
            frame, _, cells, _, _ = mk.group_layout(g)
            members = []
            for i, name in enumerate(names):
                if not name:
                    continue
                n += 1
                x, y, w, h = cells[i]
                c = {"n": n, "name": name, "base": base_name(name), "group": title, "g": g, "row": i, "slot": i,
                     "qlink": mk.qlink_for(g, i), "xy": (x + 17, y + 70), "where": "column %d, knob %d" % (g + 1, i + 1)}
                members.append(c)
                pm["cells"].append(c)
            if members:
                pm["groups"].append({"title": title, "g": g, "cells": members})
    elif page.get("left") == "words":
        members = []
        for i, name in enumerate(mk.WORDS_ROW):
            x = 12 + round(i * 137.5)
            c = {"n": i + 1, "name": name, "base": name, "group": "WORDS", "g": 0, "row": i, "slot": i,
                 "qlink": 13 + i, "xy": (x + 16, mk.TOP + 66), "where": "the row, knob %d" % (i + 1)}
            members.append(c)
            pm["cells"].append(c)
        pm["groups"].append({"title": "WORDS", "g": 0, "cells": members})
    # ---- lettered items (top bar, the right screen, the squares) ----
    co = []

    def add(kind, key, x, y, label=None):
        co.append({"kind": kind, "key": key, "xy": (x, y), "label": label or key})

    T, SX, SW = mk.TOP, mk.SX, mk.SW
    if page.get("main"):
        text, pname = page["main"]
        bx, by, bw, bh = mk.MAIN_BTN
        add("param", pname, bx + bw - 2, by + bh / 2, "%s (the main button)" % text.title())
    x = mk.PAGE_CHIPS_X if page.get("main") else mk.MAIN_BTN[0]
    for text, pname, w in page.get("chips", []):
        add("param", pname, x + w - 2, 24, "%s chip" % text.title() if text != pname.upper() else pname)
        x += w + 8
    if page.get("body_chips"):
        add("param", "Body", 12 + 4 * 112 - 10, 24, "Body chips")
    mx, mw = mk.MODE_CHIPS[-1][1], mk.MODE_CHIPS[-1][2]
    add("param", "Mode", mx + mw - 2, 24, "Mode chips")
    hx, hw = mk.HQ_CHIP
    add("param", "HQ", hx + hw - 2, 24, "HQ chip")
    left, right = page.get("left"), page.get("right")
    if left == "steps":
        add("param", "Step", mk.GRID_X + 160 - 18, T + 18, "The sixteen squares")
    if left == "notes":
        add("param", "Note", mk.GRID_X + 160 - 18, T + 60, "Each square's note")
        add("param", "Accent", mk.GRID_X + 14 + 132, T + 115, "Each square's Accent")
    if right == "face":
        add("screen", "head", SX + SW - 26, T + 26, "The vocal tract")
        if page.get("readouts"):
            add("screen", "readouts", SX + 14 + 250, T + 470)
        if page.get("now_next") == "sing":
            add("screen", "now-next-sing", SX + 150, T + 392)
        if page.get("now_next") == "speak":
            add("screen", "now-next-speak", SX + 345, T + 512)
        if page.get("credit"):
            import mpe_pictures
            bx, by = mpe_pictures.button_spot()
            add("screen", "mpe-button", bx + 118, by + 16)
            add("screen", "credit", SX + 345, T + 488)
        if left in ("steps", "notes"):
            add("param", "Beat", SX + 14 + 176, T + 56, "Beat name")
            add("param", "Tempo", SX + 104, T + 87, "Tempo readout")
        if left == "steps":
            add("screen", "last-note", SX + 176, T + 153)
            add("param", "Pad Layout", SX + 176, T + 207, "Pads readout")
            add("screen", "auto-pads", SX + 14 + 142, T + 251)
            add("screen", "learn-4", SX + 14 + 142, T + 293)
            add("screen", "learn-all", SX + 14 + 142, T + 335)
    if right == "vowel":
        add("screen", "vowel-pad", SX + SW - 26, T + 26)
    if right == "sounds":
        add("param", "Consonant", SX + 18 + 104, T + 34, "Consonant buttons")
        add("param", "Pad Vowel", SX + 18 + 4 * 140 - 6, T + 500, "Vowel chips")
    if right == "pads":
        add("param", "Pad", SX + 10 + 288 + 280 - 4, T + 36, "Pads")
    if left == "words":
        add("param", "Cursor", 580 + 676 - 4, T + 34, "Text box")
        add("param", "Key", mk.KEYS_X + 9 * mk.KEY_PITCH_X + mk.KEY_W - 4, mk.KEYS_Y + 4, "Keyboard")
    for k, c in enumerate(co):
        c["letter"] = chr(ord("A") + k)
    pm["callouts"] = co
    return pm


def load():
    d = Data()
    errors = []
    d.plugin = json.loads(read(os.path.join(PROJECT, "plugin.json")))
    d.version, d.vendor, d.url = d.plugin.get("version", ""), d.plugin.get("manufacturer", ""), d.plugin.get("url", "")
    pj = os.path.join(PROJECT, "build", "params.json")
    if not os.path.isfile(pj):
        die("build/params.json not found. A build writes it (build_chimera.py).")
    d.built = json.loads(read(pj))
    a, b, c = (int(x) for x in (d.version.split(".") + ["0", "0"])[:3])
    if int(d.built.get("version", -1)) != a * 1000 + b * 100 + c:
        warn("build/params.json says version %s, plugin.json %s: rebuild" % (d.built.get("version"), d.version))
    d.mk = mk = load_skin()
    cpp = read(os.path.join(PROJECT, "src", "CHIMERAMPC.cpp"))
    d.ranges = source_ranges(cpp)
    d.params = {p["name"]: p for p in d.built["params"]}
    d.names = [p["name"] for p in d.built["params"]]
    # (the MPE page's settings are the SDK's: the chapter Playing it has them in a table)
    d.settings = [p for p in d.built["params"] if p.get("automatable", True) and not p["name"].startswith("MPE")]
    d.bases = []
    for p in d.settings:
        bn = base_name(p["name"])
        if bn not in d.bases:
            d.bases.append(bn)
    d.programs = source_programs(cpp)
    if [n for n, _ in d.programs] != list(d.built.get("programs", [])):
        errors.append("the programs in src/CHIMERAMPC.cpp and build/params.json differ (rebuild)")
    d.face = json.loads(read(os.path.join(PROJECT, "build", "face.json")))
    d.beats = beat_presets(mk.CHIMERA)
    d.hershey = mk.HERSHEY
    if not os.path.isfile(d.hershey):
        die("Hershey Simplex not found at %s" % d.hershey)

    # ---- the pages ----------------------------------------------------------------------------
    d.pages = [page_model(d, page, pi) for pi, page in enumerate(mk.PAGES)]
    d.where = {}
    for pm in d.pages:
        for c in pm["cells"]:
            if c["name"] not in d.params:
                errors.append("make_skin.py shows '%s', which build/params.json does not have" % c["name"])
            d.where.setdefault(c["base"], []).append((pm["name"], str(c["n"])))
        for c in pm["callouts"]:
            if c["kind"] == "param":
                d.where.setdefault(c["key"], []).append((pm["name"], c["letter"]))
    for bn in d.bases:
        if bn not in d.where:
            errors.append("control '%s' is on no page of the manual (tools/make_manual.py page_model)" % bn)
    # a control the MPC can't automate (GPU Face, 3D) still gets its entry when a page shows it
    for pm in d.pages:
        for c in pm["cells"]:
            if c["base"] not in d.bases and c["name"] in d.params:
                d.bases.append(c["base"])

    # ---- Q-Links in Program mode --------------------------------------------------------------
    qmap = json.loads(read(os.path.join(PROJECT, "skins", "Q-Links.json")))
    by_index = {p["index"]: p["name"] for p in d.built["params"]}
    d.program_qlinks = [(int(k.split()[-1]), by_index.get(v, "?"))
                        for k, v in sorted(qmap.get("Program Mode Q-Links", {}).items(), key=lambda kv: int(kv[0].split()[-1]))]
    screen_map = {(e["Tab"], e["SubTab"]): e["Q-Links"] for e in qmap["Screen Mode Q-Links"]["map"]}
    for pm in d.pages:
        q = screen_map.get((pm["fn"] + 1, pm["sub"] + 1), {})
        for c in pm["cells"]:
            if q.get("Q-Link %d" % c["qlink"]) != d.params.get(c["name"], {}).get("index"):
                errors.append("skins/Q-Links.json: Q-Link %d on %s is not '%s' (rerun make_skin.py)" % (c["qlink"], pm["name"], c["name"]))

    # ---- the text files ------------------------------------------------------------------------
    d.controls = parse_entries(os.path.join(MANUAL, "controls.md"), keyed=True)
    for bn in d.bases:
        e = d.controls.get(bn)
        if e is None:
            errors.append("manual/controls.md has no entry '## %s'" % bn)
        elif not e.get("what"):
            errors.append("manual/controls.md: entry '%s' has no 'what:' line" % bn)
    for name in d.controls:
        if name not in d.bases:
            warn("manual/controls.md has an entry '%s' that matches no control: remove it" % name)
    d.screen = parse_entries(os.path.join(MANUAL, "screen.md"), keyed=True, keys=("title", "what", "note"))
    used_screen = {c["key"] for pm in d.pages for c in pm["callouts"] if c["kind"] == "screen"}
    for key in sorted(used_screen):
        if not d.screen.get(key, {}).get("what"):
            errors.append("manual/screen.md has no entry '## %s' with a 'what:' line" % key)
    d.program_text = parse_entries(os.path.join(MANUAL, "programs.md"), keyed=False)
    for name, _ in d.programs:
        if not d.program_text.get(name, {}).get("text"):
            errors.append("manual/programs.md has no line for '%s'" % name)

    # ---- the control facts ----------------------------------------------------------------------
    d.info = {}
    for bn in d.bases:
        p = d.params[bn if bn in d.params else bn + " 1"]
        e = d.controls.get(bn, {})
        info = {"default": p["display"]}
        if bn in d.ranges:
            info["default"] = with_unit(p["display"], d.ranges[bn][2])
        if p["kind"] == "bool":
            info["kind"], info["range"] = "switch", "Off / On"
            info["default"] = p["display"]
        elif p["kind"] == "choice":
            info["kind"] = "selector"
            ch = p.get("choices", [])
            info["range"] = e.get("range") or (" · ".join(ch) if len(ch) <= 12 else "")
            if not info["range"]:
                errors.append("'%s' has %d choices: give its range with a 'range:' line in controls.md" % (bn, len(ch)))
        else:
            info["kind"] = "knob"
            if e.get("range"):
                info["range"] = e["range"]
            elif bn in d.ranges:
                lo, hi, unit = d.ranges[bn]
                info["range"] = "%s to %s%s" % (fmt_num(lo), fmt_num(hi), UNIT_TEXT.get(unit, " " + unit))
            else:
                errors.append("no range for '%s': give it with a 'range:' line in controls.md" % bn)
        d.info[bn] = info

    # ---- screenshots ---------------------------------------------------------------------------
    d.shots = {}
    tui = os.path.join(PROJECT, "skins", "TUI.json")
    for pm in d.pages:
        path = os.path.join(PROJECT, "build", "preview", "page_%d_%s.png" % (pm["index"] + 1, pm["name"].lower()))
        if not os.path.isfile(path):
            errors.append("no screenshot %s (tools/make_skin.py writes it)" % os.path.relpath(path, PROJECT))
            continue
        d.shots[pm["name"]] = path
        if os.path.getmtime(path) < os.path.getmtime(tui) - 10:
            warn("%s is older than skins/TUI.json: rerun tools/make_skin.py" % os.path.relpath(path, PROJECT))
    if errors:
        die(errors)
    # the SDK's MPE page, and BODY with its button (the build adds them to the skin)
    import mpe_pictures
    work = os.path.join(PROJECT, "build", "preview")
    with mpe_pictures.Image.open(d.shots["BODY"]) as im:
        body = mpe_pictures.with_button(im.convert("RGB"))
    page = mpe_pictures.mpe_page()
    for name, im in (("BODY", body), ("MPE", page)):
        d.shots[name] = os.path.join(work, "manual_%s.png" % name.lower())
        im.save(d.shots[name])
    return d


# --------------------------------------------------------------------------------------------
# The palette (make_skin's, which is CHIMERA's own)
# --------------------------------------------------------------------------------------------
class Pal:
    pass


P = Pal()


def set_palette(mk):
    P.blue, P.blue_mid, P.blue_dim, P.frame = rgb(mk.BLUE), rgb(mk.BLUE_MID), rgb(mk.BLUE_DIM), rgb(mk.FRAME)
    P.green, P.red, P.pink, P.white, P.amber = rgb(mk.GREEN), rgb(mk.RED), rgb(mk.PINK), rgb(mk.WHITE), rgb(mk.AMBER)
    P.ink, P.label, P.quiet = rgb(mk.INK), rgb(mk.LABEL), rgb(mk.QUIET)
    P.slots = [P.green, P.red, P.pink, P.white]
    P.bg = "#000000"


_uid = [0]


def uid(prefix):
    _uid[0] += 1
    return "%s%d" % (prefix, _uid[0])


def pts(p):
    return " ".join("%.2f,%.2f" % q for q in p)


def line(points, color, w, o=1.0, closed=False, hot=False, cap="round"):
    """A polyline; hot ones glow (two wide faint strokes under the core), as the screen draws them."""
    tag = "polygon" if closed else "polyline"
    out = []
    if hot:
        for gw, ga in ((4.0, .10), (2.2, .22)):
            out.append('<%s points="%s" fill="none" stroke="%s" stroke-width="%.3f" stroke-opacity="%.2f" stroke-linejoin="round" stroke-linecap="%s"/>'
                       % (tag, pts(points), color, w * gw, ga * o, cap))
    out.append('<%s points="%s" fill="none" stroke="%s" stroke-width="%.3f" stroke-opacity="%.2f" stroke-linejoin="round" stroke-linecap="%s"/>'
               % (tag, pts(points), color, w, o, cap))
    return "".join(out)


def text(x, y, s, size, color, anchor="start", weight=400, track=0.0, family="Hershey", o=1.0, glow=False):
    g = ' filter="url(#glow)"' if glow else ""
    return ('<text x="%.2f" y="%.2f" text-anchor="%s" font-family="%s" font-weight="%d" font-size="%.2f" letter-spacing="%.2f" fill="%s" fill-opacity="%.2f"%s>%s</text>'
            % (x, y, anchor, family, weight, size, track, color, o, g, esc(s)))


def rect(x, y, w, h, color, sw, o=1.0, fill="none", rx=0):
    return ('<rect x="%.2f" y="%.2f" width="%.2f" height="%.2f" rx="%.2f" fill="%s" stroke="%s" stroke-width="%.3f" stroke-opacity="%.2f"/>'
            % (x, y, w, h, rx, fill, color, sw, o))


GLOW_DEF = ('<defs><filter id="glow" x="-20%" y="-60%" width="140%" height="220%"><feGaussianBlur stdDeviation=".7" result="b"/>'
            '<feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>')


def corner_frame(x0, y0, x1, y1, color, arm, w):
    """The four corner brackets of a frame."""
    o = []
    for (cx, cy, dx, dy) in ((x0, y0, 1, 1), (x1, y0, -1, 1), (x0, y1, 1, -1), (x1, y1, -1, -1)):
        o.append(line([(cx + dx * arm, cy), (cx, cy), (cx, cy + dy * arm)], color, w, hot=True, cap="square"))
    return "".join(o)


def slot_bar(x, y, w, h):
    """The four Q-Link colors, as the screen colors its rows: green, red, pink, white."""
    out, seg = [], w / 4.0
    for k, c in enumerate(P.slots):
        out.append('<rect x="%.2f" y="%.2f" width="%.2f" height="%.2f" fill="%s"/>' % (x + k * seg + .4, y, seg - .8, h, c))
    return "".join(out)


# --------------------------------------------------------------------------------------------
# The head, from build/face.json (the engine's own outlines, in body cm)
# --------------------------------------------------------------------------------------------
class Head:
    """Maps body cm to figure units: s units per cm, the head facing left (as on the screen)."""

    def __init__(self, face, x0, y0, s, mirror=True):
        self.f, self.s, self.mirror = face["rest"], s, mirror
        hx = [p[0] for k, v in self.f["head"].items() if k not in ("vertebrae", "turbinates", "rings", "fibres") for p in v]
        hy = [p[1] for k, v in self.f["head"].items() if k not in ("vertebrae", "turbinates", "rings", "fibres") for p in v]
        self.minx, self.maxx, self.miny, self.maxy = min(hx), max(hx), min(hy), max(hy)
        self.x0, self.y0 = x0, y0

    @property
    def size(self):
        return (self.maxx - self.minx) * self.s, (self.maxy - self.miny) * self.s

    def p(self, q):
        x = (self.maxx - q[0]) if self.mirror else (q[0] - self.minx)
        return (self.x0 + x * self.s, self.y0 + (self.maxy - q[1]) * self.s)

    def P(self, seq):
        return [self.p(q) for q in seq]

    def draw(self, fan=True, handles=True, wscale=1.0):
        h, s = self.f["head"], self.s
        px = s / 27.0 * wscale            # one screen px (27 px per cm), in figure units

        def L(name, color, w, o=1.0, closed=False, hot=False):
            return line(self.P(h[name]), color, w * px, o, closed, hot)
        out = []
        if fan:
            for ox, oy, ix, iy, region in self.f["grid"]:
                if region in (1, 2):
                    out.append(line(self.P([(ox, oy), (ix, iy)]), P.amber, 1.1 * px, .55, hot=False))
        out += [L("inset", P.blue_dim, .9, .9), L("skull", P.blue_dim, .9), L("brain", P.blue_mid, 1.1), L("sulcus", P.blue_dim, .9),
                L("eye", P.blue_mid, 1.1), L("lens", P.blue_dim, .9)]
        out += [line(self.P(v), P.blue_dim, 1.0 * px, closed=True) for v in h["vertebrae"]]
        out += [L("cord_a", P.blue_dim, .8, .8), L("cord_b", P.blue_dim, .8, .6), L("nasal", P.blue_mid, 1.0)]
        out += [line(self.P(t), P.blue_dim, .9 * px, closed=True) for t in h["turbinates"]]
        out += [L("pal_oral", P.blue_mid, 1.1), L("pal_nasal", P.blue_mid, 1.1), L("skin_upper", P.blue, 1.7, hot=True),
                L("skin_lower", P.blue, 1.7, hot=True), L("wall", P.blue, 1.4, hot=True), L("palate", P.blue, 1.4, hot=True),
                L("upper_teeth", P.blue_mid, 1.1), L("lower_teeth", P.blue_mid, 1.1)]
        # larynx
        out += [L("hyoid", P.blue_dim, 1.0), L("thyroid", P.blue_dim, 1.0), L("trachea_l", P.blue_mid, 1.0), L("trachea_r", P.blue_mid, 1.0)]
        out += [line(self.P(r), P.blue_dim, .9 * px, closed=True) for r in h["rings"]]
        out += [L("glottis_wall", P.blue, 1.2, .8), L("fold_l", P.blue, 1.0, closed=True), L("fold_r", P.blue, 1.0, closed=True),
                line(self.P(h["epiglottis"]), P.blue, 2.2 * px, .85)]
        # tongue (its fibres clipped to it), jaw, soft palate, lips
        cid = uid("tg")
        out.append('<clipPath id="%s"><polygon points="%s"/></clipPath><g clip-path="url(#%s)">%s</g>'
                   % (cid, pts(self.P(h["tongue"])), cid, "".join(line(self.P(fb), P.green, .8 * px, .32) for fb in h["fibres"])))
        out += [L("tongue", P.green, 1.6, closed=True, hot=True), L("jaw_lower", P.red, 1.5, hot=True), L("jaw_upper", P.red, 1.0, .45),
                L("velum", P.white, 1.25, .92), L("upper_lip", P.pink, 1.5, hot=True), L("lower_lip", P.pink, 1.5, hot=True)]
        if handles:
            for key, color, r in (("tongue", P.green, 8), ("tip", P.blue_mid, 5), ("jaw", P.red, 7), ("lips", P.pink, 7),
                                  ("velum", P.white, 6), ("larynx", P.blue_mid, 5)):
                x, y = self.p(self.f["handles"][key])
                rr = r * px
                out.append('<circle cx="%.2f" cy="%.2f" r="%.2f" fill="none" stroke="%s" stroke-width="%.3f"/>' % (x, y, rr, color, 1.2 * px))
                out.append(line([(x - rr * 1.5, y), (x - rr * .5, y)], color, px))
                out.append(line([(x + rr * .5, y), (x + rr * 1.5, y)], color, px))
                out.append(line([(x, y - rr * 1.5), (x, y - rr * .5)], color, px))
                out.append(line([(x, y + rr * .5), (x, y + rr * 1.5)], color, px))
        return "".join(out)


# --------------------------------------------------------------------------------------------
# Cover, banners, openers
# --------------------------------------------------------------------------------------------
def pulse_train(x0, x1, y, amp, period, color, w, o=1.0):
    """Glottal flow: the pulses the vocal folds let through, the source of every voiced sound."""
    pts_, x = [], x0
    while x <= x1:
        ph = ((x - x0) % period) / period
        v = (0.5 - 0.5 * math.cos(math.pi * ph / 0.6)) if ph < 0.6 else (math.cos(math.pi * (ph - 0.6) / 0.8) if ph < 0.8 else 0.0)
        v = max(v, 0.0)
        pts_.append((x, y - amp * v))
        x += period / 40.0
    return line(pts_, color, w, o, hot=True)


def cover_html(d, kv):
    W, H = 210.0, 297.0
    svg = ['<svg class="scene" viewBox="0 0 210 297" xmlns="http://www.w3.org/2000/svg">', GLOW_DEF]
    svg.append('<rect width="210" height="297" fill="%s"/>' % P.bg)
    svg.append(rect(10, 10, W - 20, H - 20, P.frame, .35))
    svg.append(corner_frame(10, 10, W - 10, H - 10, P.blue, 9, .5))
    # the top bar, as the screen's: the mode chips
    for k, name in enumerate(("SING", "PLAY", "SPEAK", "BEATBOX")):
        x = 36 + k * 36
        on = k == 0
        svg.append(rect(x, 17, 32, 8, P.blue, .35, fill=P.blue if on else "none", o=1 if on else .9))
        svg.append(text(x + 16, 22.6, name, 3.1, "#06121c" if on else P.blue, "middle", track=.5))
    svg.append(slot_bar(36, 28, 140, .8))
    # the head, fitted between the subtitle and the pulse train, its neck fading out
    top, bottom = 106.0, 268.0
    probe = Head(d.face, 0, 0, 1.0)
    hcm, wcm = probe.maxy - probe.miny, probe.maxx - probe.minx
    s = min((bottom - top) / hcm, 150.0 / wcm)
    hd = Head(d.face, 0, 0, s)
    w, h = hd.size
    hd.x0, hd.y0 = (W - w) / 2 + 4, top
    cid = uid("cv")
    svg.append('<clipPath id="%s"><rect x="11" y="11" width="188" height="%.1f"/></clipPath>' % (cid, bottom - 11))
    svg.append('<linearGradient id="fade" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#000" stop-opacity="0"/>'
               '<stop offset="1" stop-color="#000" stop-opacity="1"/></linearGradient>')
    svg.append('<g clip-path="url(#%s)">%s</g>' % (cid, hd.draw(fan=True, handles=True, wscale=1.15)))
    svg.append('<rect x="11" y="%.1f" width="188" height="24" fill="url(#fade)"/>' % (bottom - 24))
    # the voice it makes
    svg.append(pulse_train(24, 186, 274, 4.5, 9.0, P.amber, .45, .9))
    svg.append('</svg>')
    return ('<div class="cover">%s<div class="kicker">%s</div><div class="word">CHIMERA<span>MPC</span></div>'
            '<div class="line">%s</div><div class="sub">%s</div><div class="ver">%s</div></div>'
            % ("".join(svg), esc(kv.get("tag", "USER MANUAL")), md_inline(kv.get("line", "")), md_inline(kv.get("sub", "")),
               esc("VERSION %s  /  %s" % (d.version, d.vendor.upper()))))


def banner_html(ch, n, total):
    W, H = 178.0, 40.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H)]
    svg.append(rect(.4, .4, W - .8, H - .8, P.frame, .35, fill="#020509"))
    svg.append(corner_frame(.4, .4, W - .4, H - .4, P.blue, 4.5, .4))
    svg.append(slot_bar(8, 5, 46, .7))
    if n:
        svg.append(text(57, 6.4, "%02d / %02d" % (n, total), 2.6, P.quiet, track=.5))
        svg.append(text(W - 8, 31, "%02d" % n, 25, P.blue, "end", track=1.0, o=.95))
    else:
        svg.append(text(57, 6.4, "CHIMERA MPC", 2.6, P.quiet, track=.5))
    svg.append(pulse_train(110, W - 40, 35.5, 3.0, 5.2, P.amber, .3, .55))
    svg.append('</svg>')
    return ('<div class="banner">%s<div class="word">%s</div><div class="epi">%s</div></div>'
            % ("".join(svg), esc(ch["title"]), md_inline(ch.get("epigraph", ""))))


def markers_svg(d, pm):
    out = []
    for c in pm["cells"]:
        x, y = c["xy"]
        ring = P.slots[c["slot"]]
        out.append('<circle cx="%.1f" cy="%.1f" r="13" fill="%s" stroke="%s" stroke-width="3"/>'
                   '<text x="%.1f" y="%.1f" text-anchor="middle" font-family="Roboto" font-weight="900" font-size="15" fill="#000">%d</text>'
                   % (x, y, P.ink, ring, x, y + 5.3, c["n"]))
    for c in pm["callouts"]:
        x, y = c["xy"]
        out.append('<circle cx="%.1f" cy="%.1f" r="13" fill="%s" stroke="%s" stroke-width="3"/>'
                   '<text x="%.1f" y="%.1f" text-anchor="middle" font-family="Roboto" font-weight="900" font-size="15" fill="#000">%s</text>'
                   % (x, y, P.amber, "#000", x, y + 5.3, c["letter"]))
    return "".join(out)


def shot_html(d, page_name, overlay="", cls="shot"):
    mk = d.mk
    return ('<div class="%s"><img src="%s" alt="The %s page"><svg viewBox="0 0 %d %d" xmlns="http://www.w3.org/2000/svg">%s</svg></div>'
            % (cls, esc(rel(d.shots[page_name])), esc(page_name), mk.W, mk.H, overlay))


PAGE_KEYS = {(0, 0): "F1", (1, 0): "F2", (1, 1): "F2 again", (2, 0): "F3", (2, 1): "F3 again", (3, 0): "F4",
             (3, 1): "F4 again", (3, 2): "F4 a third time", (4, 0): "F5", (5, 0): "F6"}


def opener_html(d, ch):
    pm = ch["pm"]
    svg = ['<svg class="scene" viewBox="0 0 210 297" xmlns="http://www.w3.org/2000/svg">', GLOW_DEF, '<rect width="210" height="297" fill="%s"/>' % P.bg]
    svg.append(rect(10, 10, 190, 277, P.frame, .35))
    svg.append(corner_frame(10, 10, 200, 287, P.blue, 9, .5))
    svg.append(slot_bar(19, 18, 60, .8))
    svg.append(text(83, 19.3, "PAGE %d OF %d  /  FUNCTION KEY %s" % (pm["index"] + 1, len(d.pages), PAGE_KEYS[(pm["fn"], pm["sub"])].upper()),
                    3.0, P.quiet, track=.6))
    svg.append(pulse_train(19, 191, 279, 3.6, 7.0, P.amber, .35, .5))
    svg.append('</svg>')
    blocks = []
    for gr in pm["groups"]:
        cells = "".join('<div class="lg-cell s%d"><span class="n">%d</span><span class="c">%s</span><span class="d">%s</span></div>'
                        % (c["slot"], c["n"], esc(c["name"].upper()), esc(d.info[c["base"]]["default"])) for c in gr["cells"])
        blocks.append('<div class="lg-block"><div class="lg-head">%s</div>%s</div>' % (esc(gr["title"]), cells))
    grid = '<div class="lg-grid n%d">%s</div>' % (max(len(blocks), 1), "".join(blocks)) if blocks else ""
    letters = "".join('<div class="lg-letter"><span class="l">%s</span><span class="c">%s</span></div>'
                      % (c["letter"], esc(callout_title(d, c))) for c in pm["callouts"])
    hint = ("The numbers mark the Q-Link knobs, each with its value when CHIMERA MPC first loads. "
            "The letters mark the rest of the screen. The next pages explain each one.") if blocks else \
        "The letters mark what is on the screen. The next pages explain each one."
    return ('<div class="opener" id="%s">%s<div class="word">%s</div><div class="epi">%s</div>%s'
            '<div class="legend"><div class="hint">%s</div>%s<div class="lg-letters">%s</div></div></div>'
            % (ch["id"], "".join(svg), esc(pm["name"]), md_inline(ch.get("epigraph", "")),
               shot_html(d, pm["name"], markers_svg(d, pm)), hint, grid, letters))


def callout_title(d, c):
    if c["kind"] == "screen":
        return d.screen.get(c["key"], {}).get("title", c["key"])
    return c["label"]


# --------------------------------------------------------------------------------------------
# Figures
# --------------------------------------------------------------------------------------------
def fig(svg, caption, cls="fig"):
    cap = "<figcaption>%s</figcaption>" % md_inline(caption) if caption else ""
    return '<figure class="%s">%s%s</figure>' % (cls, svg, cap)


def airway_fig(d):
    W, H = 178.0, 128.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H), GLOW_DEF]
    hd = Head(d.face, 0, 0, 4.6)
    w, h = hd.size
    hd.x0, hd.y0 = (W - w) / 2, 3
    svg.append(hd.draw(fan=True, handles=False, wscale=1.1))
    f = d.face["rest"]
    hh = f["head"]

    def mean(seq):
        return (sum(p[0] for p in seq) / len(seq), sum(p[1] for p in seq) / len(seq))
    wall = hh["wall"]
    anchors = {
        "nose": mean(f["nasal_cavity"]), "velum": f["handles"]["velum"], "tongue": f["handles"]["tongue"],
        "jaw": f["handles"]["jaw"], "lips": f["handles"]["lips"], "throat": wall[len(wall) // 3],
        "folds": tuple(f["glottis"][0]) if isinstance(f["glottis"][0], list) else tuple(f["glottis"]),
        "lungs": hh["trachea_l"][-1] if hh["trachea_l"][-1][1] < hh["trachea_l"][0][1] else hh["trachea_l"][0],
    }
    # front parts on the left (the head faces left), back parts on the right
    left = [("nose", "NOSE", "Open to the sound while the soft palate is open", 18),
            ("lips", "LIPS", "Lips Open · Rounding · Protrude", 44),
            ("tongue", "TONGUE", "Tongue Fwd · Tongue Up · Tip Fwd · Tip Up · Tongue Root · Tip Curl", 62),
            ("jaw", "JAW", "Jaw", 82)]
    right = [("velum", "SOFT PALATE", "Soft Palate: the door to the nose", 30),
             ("throat", "THROAT", "Larynx · Twang · Ring · False Folds", 58),
             ("folds", "VOCAL FOLDS", "Pitch · Pressed · Bright · Breathy · Rough · Fry · Vibrato", 86),
             ("lungs", "LUNGS", "Breath: the push behind every sound", 114)]
    colors = {"nose": P.blue, "lips": P.pink, "tongue": P.green, "jaw": P.red, "velum": P.white, "throat": P.blue,
              "folds": P.blue, "lungs": P.blue}
    for side, items in (("l", left), ("r", right)):
        for key, title, sub, ty in items:
            ax, ay = hd.p(anchors[key])
            col = colors[key]
            if side == "l":
                tx = 2.0
                elbow = (40.0, ty - 1.2)
                svg.append(line([(tx + 36, ty - 1.2), elbow, (ax, ay)], col, .22, .8))
                svg.append(text(tx, ty - 2, title, 3.0, col, track=.4))
                svg.append(text(tx, ty + 2.4, "", 2.2, P.label, family="Roboto"))
                svg.append('<foreignObject x="%.2f" y="%.2f" width="38" height="12"><div xmlns="http://www.w3.org/1999/xhtml" class="lbl">%s</div></foreignObject>'
                           % (tx, ty - .4, esc(sub)))
            else:
                tx = W - 40.0
                elbow = (W - 42.0, ty - 1.2)
                svg.append(line([(tx - 2, ty - 1.2), elbow, (ax, ay)], col, .22, .8))
                svg.append(text(tx, ty - 2, title, 3.0, col, track=.4))
                svg.append('<foreignObject x="%.2f" y="%.2f" width="38" height="12"><div xmlns="http://www.w3.org/1999/xhtml" class="lbl">%s</div></foreignObject>'
                           % (tx, ty - .4, esc(sub)))
            svg.append('<circle cx="%.2f" cy="%.2f" r=".8" fill="%s"/>' % (ax, ay, col))
    svg.append('</svg>')
    return fig("".join(svg), "The airway CHIMERA simulates, from the engine's own outlines, and the controls that move each part. "
                             "The amber lines mark the cross-sections the sound travels through.")


def signal_fig(d):
    W, H = 178.0, 74.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H)]

    def box(x, y, w, h, title, sub, color):
        o = [rect(x, y, w, h, color, .35, fill="#03070c")]
        o.append(text(x + w / 2, y + h / 2 - .4, title, 3.0, color, "middle", track=.35))
        o.append(text(x + w / 2, y + h / 2 + 3.6, sub, 2.35, P.label, "middle", family="Roboto"))
        return "".join(o)

    def arrow(x0, y0, x1, y1, color=None):
        color = color or P.quiet
        ang = math.atan2(y1 - y0, x1 - x0)
        a = 1.5
        p1 = (x1 - a * math.cos(ang - .45), y1 - a * math.sin(ang - .45))
        p2 = (x1 - a * math.cos(ang + .45), y1 - a * math.sin(ang + .45))
        return line([(x0, y0), (x1, y1)], color, .35) + '<polygon points="%s" fill="%s"/>' % (pts([(x1, y1), p1, p2]), color)

    bh = 15.0
    top = [(2, "NOTES", "keys, pads, the beat", P.quiet), (36, "MODE", "Sing · Play · Speak · Beatbox", P.amber),
           (74, "GESTURES", "where each part moves, when", P.amber), (112, "MOUTH SHAPE", "every 4 control steps", P.green),
           (146, "VOICE SOURCE", "Breath, Pitch, Pressed", P.blue)]
    widths = [30, 34, 34, 30, 30]
    for (x, t, s, c), w in zip(top, widths):
        svg.append(box(x, 6, w, bh, t, s, c))
    for i in range(len(top) - 1):
        svg.append(arrow(top[i][0] + widths[i], 6 + bh / 2, top[i + 1][0], 6 + bh / 2))
    # airway row
    y2 = 38
    row = [(2, "LUNGS", "Breath", P.blue, 26), (32, "VOCAL FOLDS", "two-mass model", P.blue, 30),
           (66, "TRACT", "throat, mouth, lips", P.green, 30), (100, "TONE", "Standard or HQ (2x)", P.white, 32),
           (136, "OUT", "Mic FX, Gain, limiter", P.amber, 40)]
    for x, t, s, c, w in row:
        svg.append(box(x, y2, w, bh, t, s, c))
    for i in range(len(row) - 1):
        svg.append(arrow(row[i][0] + row[i][4], y2 + bh / 2, row[i + 1][0], y2 + bh / 2))
    svg.append(box(66, y2 + 21, 30, 11, "NOSE", "behind the soft palate", P.white))
    svg.append(line([(81, y2 + bh), (81, y2 + 21)], P.white, .3, .8))
    svg.append(arrow(127, 6 + bh, 81, y2 - .2, P.green))
    svg.append(arrow(161, 6 + bh, 47, y2 - .2, P.blue))
    svg.append(text(176, y2 + bh / 2 + 1, "L + R", 2.6, P.quiet, "end", family="Roboto"))
    svg.append('</svg>')
    return fig("".join(svg), "From a key to the speaker: the mode turns notes into gestures, the gestures move the mouth and set the "
                             "voice source, and the airway turns breath into sound.")


def vowels_fig(d):
    mk = d.mk
    W, H = 178.0, 98.0
    x0, y0, x1, y1 = 22.0, 8.0, 150.0, 86.0
    examples = {"i": "see", "ɪ": "sit", "e": "say", "ɛ": "bed", "æ": "cat", "a": "spa (front)", "ɑ": "father", "ɔ": "law",
                "o": "go", "ʊ": "book", "u": "food", "ʌ": "cup", "ə": "about"}
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H), GLOW_DEF]
    svg.append(rect(x0, y0, x1 - x0, y1 - y0, P.frame, .35, fill="#02060a"))
    for k in range(1, 4):
        xx = x0 + (x1 - x0) * k / 4
        yy = y0 + (y1 - y0) * k / 4
        svg.append(line([(xx, y0), (xx, y1)], P.frame, .2, .8))
        svg.append(line([(x0, yy), (x1, yy)], P.frame, .2, .8))
    for ipa, f1, f2 in mk.VOWEL_CHART:
        u = (math.log(mk.F2_RANGE[1]) - math.log(f2)) / (math.log(mk.F2_RANGE[1]) - math.log(mk.F2_RANGE[0]))
        v = (math.log(f1) - math.log(mk.F1_RANGE[0])) / (math.log(mk.F1_RANGE[1]) - math.log(mk.F1_RANGE[0]))
        x, y = x0 + 4 + u * (x1 - x0 - 8), y0 + 4 + v * (y1 - y0 - 8)
        svg.append(text(x, y + 1.6, ipa, 5.2, P.blue, "middle", family="Segoe UI, Roboto", glow=True))
        svg.append(text(x, y + 5.2, examples.get(ipa, ""), 2.3, P.label, "middle", family="Roboto"))
    svg.append(text((x0 + x1) / 2, y1 + 6, "FRONT  ←   tongue   →  BACK", 2.8, P.quiet, "middle", track=.4))
    svg.append('<text transform="translate(%.2f %.2f) rotate(-90)" text-anchor="middle" font-family="Hershey" font-size="2.8" letter-spacing=".4" fill="%s">CLOSE  ←   jaw   →  OPEN</text>'
               % (x0 - 5, (y0 + y1) / 2, P.quiet))
    lx = 156
    svg.append(text(lx, 16, "THE PAD", 2.8, P.amber, track=.4))
    for k, s in enumerate(("Drag left for a", "front vowel (ee),", "right for a back", "one (oo), down to", "open the mouth", "(ah).")):
        svg.append(text(lx, 22 + k * 3.6, s, 2.5, P.label, family="Roboto"))
    svg.append('</svg>')
    return fig("".join(svg), "The VOWEL page's chart places CHIMERA's reference vowels for the male body by their first two "
                             "formants. The example words are English vowels near each sound.")


def blend_fig(d):
    W, H = 178.0, 78.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H), GLOW_DEF]
    M, F, C = (16.0, 66.0), (104.0, 66.0), (60.0, 8.0)

    def at(f, c):
        wm, wf, wc = (1 - c) * (1 - f), (1 - c) * f, c
        return (wm * M[0] + wf * F[0] + wc * C[0], wm * M[1] + wf * F[1] + wc * C[1])
    svg.append(line([M, F, C], P.blue, .45, closed=True, hot=True))
    for k in range(1, 4):
        t = k / 4.0
        svg.append(line([at(0, t), at(1, t)], P.frame, .25))
        svg.append(line([at(t, 0), C], P.frame, .25))
    for (p, name, sub, anchor, dy) in ((M, "MALE", "Female 0%, Child 0%", "middle", 7), (F, "FEMALE", "Female 100%, Child 0%", "middle", 7),
                                       (C, "CHILD", "Child 100%", "middle", -3.6)):
        svg.append(text(p[0], p[1] + dy, name, 3.2, P.ink, anchor, track=.4))
        if dy > 0:
            svg.append(text(p[0], p[1] + dy + 3.6, sub, 2.3, P.label, anchor, family="Roboto"))
    for f, c, lab in ((0.5, 0.0, "Blend's default"), (0.5, 0.5, "Female 50%, Child 50%"), (0.8, 0.25, "Female 80%, Child 25%")):
        x, y = at(f, c)
        svg.append('<circle cx="%.2f" cy="%.2f" r="1.4" fill="%s"/>' % (x, y, P.amber))
        svg.append(text(x + 2.4, y - 1.2, lab, 2.4, P.amber, family="Roboto"))
    lx = 116
    lines_ = ["Child moves the voice toward the", "top corner. Female moves it from", "the male corner to the female one.",
              "", "Weights:", "male (1 − Child) × (1 − Female)", "female (1 − Child) × Female", "child  Child"]
    for k, s in enumerate(lines_):
        svg.append(text(lx, 14 + k * 4.4, s, 2.7, P.label if k < 4 else P.ink, family="Roboto"))
    svg.append('</svg>')
    return fig("".join(svg), "Blend mixes the three bodies: the throat and mouth sizes, the vowels and consonants, "
                             "and the natural pitch, all by the same weights.")


def note_name(n):
    names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]
    return "%s%d" % (names[n % 12], n // 12 - 2)


SOUND_NAMES = {"B": "Kick", "t": "Hat", "Pf": "Snare", "K": "Rim", "^K": "Inward", "!": "Click", "P!": "Pop", "tss": "Open Hat",
               "kch": "Crash", "m": "Hum"}
SOUND_COLOR = {"B": "red", "t": "blue", "tss": "blue", "kch": "blue", "Pf": "pink", "K": "pink", "^K": "pink", "!": "green",
               "P!": "green", "m": "amber"}


def beats_fig(d):
    rows = d.beats
    W = 178.0
    rh = 10.2
    H = 9 + rh * len(rows) + 2
    gx, cw = 46.0, 8.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H)]
    for k in range(16):
        x = gx + k * cw + (k // 4) * 1.6
        svg.append(text(x + cw / 2, 5, str(k + 1), 2.3, P.quiet, "middle", family="Roboto"))
    names = {"Boots and cats": "Boots+Cats", "Four on the floor": "4 on Floor", "Breakbeat": "Breakbeat", "Rimshot shuffle": "Rim Shuffle",
             "Inward snare": "Inward Snr", "Clicks and pops": "Clicks+Pops", "Hum bass": "Hum Bass"}
    for r, b in enumerate(rows):
        y = 8 + r * rh
        svg.append(text(2, y + 4.4, names.get(b["name"], b["name"]).upper(), 2.9, P.ink, track=.3))
        svg.append(text(2, y + 8.0, "%g BPM%s" % (b["bpm"], (", swing %d%%" % round(b["swing"] * 100)) if b["swing"] else ""),
                        2.3, P.label, family="Roboto"))
        for k in range(16):
            x = gx + k * cw + (k // 4) * 1.6
            s = b["steps"][k] if k < len(b["steps"]) else "."
            sym, _, note = s.partition(":")
            col = getattr(P, SOUND_COLOR.get(sym, "frame"))
            if sym == ".":
                svg.append(rect(x + .4, y + .6, cw - .8, rh - 2.2, P.frame, .25))
                continue
            svg.append(rect(x + .4, y + .6, cw - .8, rh - 2.2, col, .3, fill=col, o=1) .replace('fill="%s"' % col, 'fill="%s" fill-opacity=".14"' % col))
            svg.append(text(x + cw / 2, y + 4.6 + (0 if not note else -1.0), sym, 3.0, col, "middle", family="Roboto", weight=700))
            if note:
                svg.append(text(x + cw / 2, y + 7.4, note_name(int(note)), 2.0, P.amber, "middle", family="Roboto"))
    svg.append('</svg>')
    return fig("".join(svg), "The seven beats, as CHIMERA writes them. Hum Bass also sets three hum notes, which appear under the `m`; "
                             "the other beats put every note back to `-`.")


def pads_fig(d):
    W, H = 178.0, 76.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H)]
    sx, sy, s, g = 4.0, 3.0, 17.0, 1.4
    sent = [72 + 12 * (k // 7) + (0, 2, 4, 5, 7, 9, 11)[k % 7] for k in range(16)]   # C major from C4
    for k in range(16):
        c, r = k % 4, 3 - k // 4
        x, y = sx + c * (s + g), sy + r * (s + g)
        svg.append(rect(x, y, s, s, P.blue_dim if c == 0 else P.frame, .35, fill="#03070c"))
        svg.append(text(x + 1.6, y + 3.6, str(k + 1), 2.8, P.quiet, family="Roboto", weight=700))
        svg.append(text(x + s / 2, y + 10.4, note_name(sent[k]), 3.4, P.blue, "middle", family="Roboto", weight=700))
        svg.append(text(x + s / 2, y + 14.4, "note %d" % sent[k], 2.2, P.label, "middle", family="Roboto"))
    lx = 84
    rows = [("SQUARE n", "is pad n on the MPC: 1 to 4 on the bottom row, 13 to 16 on top."),
            ("Q-LINK n", "turns square n: the Q-Links sit as the pads do."),
            ("AUTO", "the default: works out which pad is which from the notes they send."),
            ("LEARN 4", "another key or scale: hit pads 1 to 4, and the rest follow."),
            ("LEARN ALL 16", "a layout of your own: learns each pad's note, one pad at a time.")]
    y = 6
    for t, s_ in rows:
        svg.append(text(lx, y, t, 2.8, P.amber, track=.35))
        svg.append('<foreignObject x="%.2f" y="%.2f" width="92" height="12"><div xmlns="http://www.w3.org/1999/xhtml" class="lbl wide">%s</div></foreignObject>'
                   % (lx, y + 1, esc(s_)))
        y += 14
    svg.append('</svg>')
    return fig("".join(svg), "The squares on BEATBOX and NOTES sit as the MPC's pads do. Each shows the note its pad sends "
                             "on a new MPC track.")


def latency_fig(d):
    W, H = 178.0, 64.0
    x0, x1 = 30.0, 172.0
    lo, hi = -200.0, 260.0

    def X(ms):
        return x0 + (ms - lo) / (hi - lo) * (x1 - x0)
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H)]
    for ms in range(-200, 261, 20):
        svg.append(line([(X(ms), 8), (X(ms), 58)], P.frame, .18, .8))
        if ms % 100 == 0:
            svg.append(text(X(ms), 6, "%d ms" % ms, 2.3, P.quiet, "middle", family="Roboto"))
    svg.append(line([(X(0), 8), (X(0), 58)], P.amber, .35, .9))
    svg.append(text(X(0) + 1, 61.5, "THE STEP OR THE NOTE", 2.4, P.amber, track=.3))
    rows = [("BEAT", [(-174, 0, P.pink, "gets ready ahead")], 0.0),
            ("PADS", [(0, 174, P.pink, "the mouth gets ready (100 to 174 ms)")], 174.0),
            ("SING", [(0, 90, P.green, "consonants"), (90, 200, P.blue, "the vowel")], None)]
    for r, (name, segs, hit) in enumerate(rows):
        y = 14 + r * 15
        svg.append(text(2, y + 4, name, 2.9, P.ink, track=.35))
        for a, b, col, lab in segs:
            svg.append(rect(X(a), y, X(b) - X(a), 6, col, .3, fill=col).replace('fill="%s"' % col, 'fill="%s" fill-opacity=".16"' % col, 1))
            svg.append(text(X(a) + 1.2, y + 4.1, lab, 2.3, P.label, family="Roboto"))
        if hit is not None:
            svg.append('<circle cx="%.2f" cy="%.2f" r="1.2" fill="%s"/>' % (X(hit), y + 3, P.amber))
    svg.append('</svg>')
    return fig("".join(svg), "Beatbox's own beat gets ready ahead of its steps, so its hits land on them. "
                             "A pad's hit comes once the mouth is ready; a sung note starts at once, consonants first.")


def pagemap_fig(d):
    W, H = 178.0, 58.0
    svg = ['<svg viewBox="0 0 %g %g" xmlns="http://www.w3.org/2000/svg">' % (W, H), GLOW_DEF]
    cols = [[], [], [], [], [], []]
    for pm in d.pages:
        cols[pm["fn"]].append(pm["name"])
    cw = 28.0
    for k, names in enumerate(cols):
        x = 2 + k * (cw + 1.6)
        svg.append(rect(x, 2, cw, 8, P.blue, .35, fill="#0b2233"))
        svg.append(text(x + cw / 2, 7.2, "F%d" % (k + 1), 3.2, P.blue, "middle", track=.4))
        for j, n in enumerate(names):
            y = 13 + j * 13.5
            svg.append(rect(x, y, cw, 10, P.blue_dim if j == 0 else P.frame, .35, fill="#03070c"))
            svg.append(text(x + cw / 2, y + 6.4, n, 3.0, P.ink if j == 0 else P.label, "middle", track=.35))
            if j:
                svg.append(text(x + cw / 2, y - 1.0, "press again", 1.9, P.quiet, "middle", family="Roboto"))
    svg.append('</svg>')
    return fig("".join(svg), "The ten pages under the MPC's six function keys.")


# --------------------------------------------------------------------------------------------
# The small Markdown
# --------------------------------------------------------------------------------------------
def md_inline(s):
    s = html.escape(s, quote=False)
    s = re.sub(r"`([^`]+)`", r"<code>\1</code>", s)
    s = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", r'<a class="ext" href="\2">\1</a>', s)
    s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
    s = re.sub(r"(?<![\w*])\*([^*\n]+)\*(?![\w*])", r"<em>\1</em>", s)
    s = re.sub(r"\^([^^\n]+)\^", r'<span class="pr">\1</span>', s)       # ^NAME^: as printed on the screen
    s = s.replace(" -- ", " — ")
    return s


def keyvals(lines, where):
    out = {}
    for ln in lines:
        if not ln.strip():
            continue
        m = re.match(r"^([a-z]+):\s*(.*)$", ln)
        if not m:
            die("manual.md: expected 'key: value' in the ::: %s block, got: %s" % (where, ln))
        out[m.group(1)] = m.group(2).strip()
    return out


ICONS = {
    "knob": '<svg class="ico" viewBox="0 0 44 28"><path d="M14.93 22.07 A10 10 0 1 1 29.07 22.07" fill="none" stroke="{dim}" stroke-width="2" stroke-linecap="round"/>'
            '<circle cx="22" cy="15" r="7.4" fill="none" stroke="{acc}" stroke-width="1.6"/><line x1="22" y1="15" x2="17.5" y2="10.5" stroke="{acc}" stroke-width="1.8" stroke-linecap="round"/>'
            '<circle cx="22" cy="15" r="1.4" fill="{acc}"/></svg>',
    "switch": '<svg class="ico" viewBox="0 0 44 28"><rect x="6" y="7" width="32" height="14" fill="{acc}"/>'
              '<text x="22" y="17.4" text-anchor="middle" font-family="Hershey" font-size="7" letter-spacing=".8" fill="#000">ON</text></svg>',
    "selector": '<svg class="ico" viewBox="0 0 44 28"><rect x="2" y="8" width="18" height="12" fill="{acc}"/>'
                '<rect x="24" y="8" width="18" height="12" fill="none" stroke="{acc}" stroke-width="1.2"/></svg>',
}


class Book:
    def __init__(self, d):
        self.d = d
        self.chapters = []
        self.used_pages = set()
        self.has_programs = False
        self.dest_pages = {}
        self.described = {}       # base -> (page name, label, anchor id)
        self.links = set()

    # ---- directives -------------------------------------------------------------------------
    def directive(self, text_):
        d = self.d
        parts = text_.split()
        name, args = parts[0], parts[1:]
        if name == "toc":
            return "<!--TOC-->"
        if name == "pagebreak":
            return '<div class="pb"></div>'
        if name == "controls":
            pg = [p for p in d.pages if p["name"] == (args[0] if args else "")]
            if not pg:
                die("manual.md: [[controls %s]] names no page" % " ".join(args))
            self.used_pages.add(pg[0]["name"])
            return self.controls_html(pg[0])
        if name == "programs":
            self.has_programs = True
            return self.programs_html()
        if name == "screenshot":
            pname, _, caption = " ".join(args).partition("|")
            pname = pname.strip()
            if pname not in d.shots:
                die("manual.md: [[screenshot %s]] names no page" % pname)
            cap = "<figcaption>%s</figcaption>" % md_inline(caption.strip()) if caption.strip() else ""
            return '<figure class="wide">%s%s</figure>' % (shot_html(d, pname), cap)
        if name == "program-qlinks":
            return self.program_qlinks_html()
        figs = {"airway": airway_fig, "signal": signal_fig, "vowels": vowels_fig, "blend": blend_fig, "beats": beats_fig,
                "pads": pads_fig, "latency": latency_fig, "pagemap": pagemap_fig}
        if name in figs:
            return figs[name](d)
        die("manual.md: unknown directive [[%s]]" % text_)

    def program_qlinks_html(self):
        rows = ['<tr><td class="no">Q-LINK %d</td><td class="cap">%s</td></tr>' % (q, esc(n.upper())) for q, n in self.d.program_qlinks]
        half = (len(rows) + 1) // 2
        head = '<thead><tr><th>Q-LINK</th><th>CONTROL</th></tr></thead>'
        return ('<div class="cols2"><table class="ql">%s<tbody>%s</tbody></table><table class="ql">%s<tbody>%s</tbody></table></div>'
                % (head, "".join(rows[:half]), head, "".join(rows[half:])))

    def programs_html(self):
        d = self.d
        names = d.names[:14]
        init = None
        rows = []
        for n, (prog, vals) in enumerate(d.programs, 1):
            shown = []
            for i, pname in enumerate(names):
                v = vals[i] if i < len(vals) else None
                if v is None:
                    disp = d.params[pname]["display"]
                elif d.params[pname]["kind"] == "choice":
                    disp = d.params[pname]["choices"][int(v)]
                elif pname in ("Breath", "Gain", "Vib Rate"):
                    disp = "%.1f" % v
                else:
                    disp = "%d" % round(v)
                if pname in d.ranges and d.params[pname]["kind"] != "choice":
                    disp = with_unit(disp, d.ranges[pname][2])
                shown.append((pname, disp))
            if init is None:
                init = dict(shown)
            body = dict(shown).get("Body")
            bits = ['<span class="kv"><b>%s</b> %s</span>' % (esc(p.upper()), esc(v)) for p, v in shown
                    if (prog == "Init" or v != init[p] or p == "Body") and (p not in ("Female", "Child") or body == "Blend")]
            rows.append('<tr><td class="no">%02d</td><td class="name">%s</td><td>%s<div class="set">%s</div></td></tr>'
                        % (n, esc(prog), md_inline(d.program_text[prog]["text"]), "".join(bits)))
        return ('<table class="programs long"><thead><tr><th>NO.</th><th>PRESET</th><th>WHAT IT DOES, AND THE SETTINGS THAT DIFFER FROM INIT</th></tr></thead>'
                '<tbody>%s</tbody></table>' % "".join(rows))

    # ---- one page's entries -------------------------------------------------------------------
    def pages_of(self, base):
        seen = []
        for pg, _ in self.d.where.get(base, []):
            if pg not in seen:
                seen.append(pg)
        return seen

    def full_entry(self, pm, base, badge, cls, acc, where_rows):
        d = self.d
        e = d.controls[base]
        info = d.info[base]
        anchor = "ctl-%s" % slug(base)
        self.described[base] = (pm["name"], badge, anchor)
        more = ""
        for key, tag in (("listen", "LISTEN"), ("try", "TRY"), ("note", "NOTE")):
            if e.get(key):
                head, items = entry_parts(e[key])
                more += '<p class="more"><span class="tag">%s</span>%s</p>%s' % (tag, md_inline(head), self.items(items, "more"))
        pages = self.pages_of(base)
        rows = [("RANGE", info["range"], ""), ("DEFAULT", info["default"], "v")] + where_rows
        if len(pages) > 1:
            rows.append(("PAGES", " · ".join(pages), ""))
        dl = "".join('<dt>%s</dt><dd class="%s">%s</dd>' % (k, c, esc(v)) for k, v, c in rows)
        icon = ICONS[info["kind"]].format(dim=P.frame, acc=acc)
        what_head, what_items = entry_parts(e["what"])
        return ('<div class="ctl %s" id="%s"><div class="meta"><div class="id"><span class="n">%s</span><span class="cap">%s</span>%s</div>'
                '<dl>%s</dl></div><div class="txt"><p class="what">%s</p>%s%s</div></div>'
                % (cls, anchor, esc(badge), esc(base.upper()), icon, dl, md_inline(what_head), self.items(what_items, "what"), more))

    def seen_row(self, base, badge, cls, label, where):
        pg, b, anchor = self.described[base]
        self.links.add(anchor)
        return ('<tr class="%s"><td class="b"><span class="n">%s</span></td><td class="cap">%s</td><td class="w">%s</td>'
                '<td class="see"><a href="#%s">%s page, %s<span class="pg" data-dest="%s"></span></a></td></tr>'
                % (cls, esc(badge), esc(label.upper()), esc(where), anchor, esc(pg), esc(b), anchor))

    def controls_html(self, pm):
        d = self.d
        out, seen_rows = [], []
        for gr in pm["groups"]:
            fresh = [c for c in gr["cells"] if c["base"] not in self.described]
            for c in gr["cells"]:
                if c["base"] in self.described:
                    seen_rows.append(self.seen_row(c["base"], str(c["n"]), "s%d" % c["slot"], c["name"],
                                                   "Q-Link %d" % c["qlink"]))
            if not fresh:
                continue
            out.append('<div class="blk"><span class="t">%s</span><span class="r"></span><span class="q">COLUMN %d</span></div>'
                       % (esc(gr["title"]), gr["g"] + 1))
            for c in fresh:
                where = [("Q-LINK", "%d (%s)" % (c["qlink"], c["where"]), "")]
                out.append(self.full_entry(pm, c["base"], str(c["n"]), "s%d" % c["slot"], P.slots[c["slot"]], where))
        screen_items = []
        for c in pm["callouts"]:
            if c["kind"] == "screen" and ("screen", c["key"]) in self.described:
                seen_rows.append(self.seen_row(("screen", c["key"]), c["letter"], "lt", callout_title(d, c), "on the screen"))
            elif c["kind"] == "screen":
                e = d.screen[c["key"]]
                self.described[("screen", c["key"])] = (pm["name"], c["letter"], "scr-%s" % c["key"])
                head, items = entry_parts(e["what"])
                note = ""
                if e.get("note"):
                    nh, ni = entry_parts(e["note"])
                    note = '<p class="more"><span class="tag">NOTE</span>%s</p>%s' % (md_inline(nh), self.items(ni, "more"))
                screen_items.append('<div class="ctl lt" id="scr-%s"><div class="meta"><div class="id"><span class="n">%s</span><span class="cap">%s</span></div></div>'
                                    '<div class="txt"><p class="what">%s</p>%s%s</div></div>'
                                    % (c["key"], c["letter"], esc(e.get("title", c["key"]).upper()), md_inline(head), self.items(items, "what"), note))
            elif c["key"] in self.described:
                seen_rows.append(self.seen_row(c["key"], c["letter"], "lt", c["label"], "on the screen"))
            else:
                screen_items.append(self.full_entry(pm, c["key"], c["letter"], "lt", P.amber, [("WHERE", c["label"], "")]))
        if screen_items:
            out.append('<div class="blk lt"><span class="t">ON THE SCREEN</span><span class="r"></span></div>')
            out += screen_items
        if seen_rows:
            out.append('<div class="blk seen"><span class="t">ALSO ON THIS PAGE</span><span class="r"></span></div>'
                       '<table class="seen"><tbody>%s</tbody></table>' % "".join(seen_rows))
        return "".join(out)

    @staticmethod
    def items(items, cls):
        return ('<ul class="%s">%s</ul>' % (cls, "".join("<li>%s</li>" % md_inline(i) for i in items))) if items else ""

    # ---- blocks ---------------------------------------------------------------------------------
    def blocks(self, lines):
        out, para, i = [], [], 0

        def flush():
            if para:
                out.append("<p>%s</p>" % md_inline(" ".join(s.strip() for s in para)))
                del para[:]

        while i < len(lines):
            ln = lines[i]
            s = ln.strip()
            if not s:
                flush()
                i += 1
            elif s.startswith(":::"):
                flush()
                head = s[3:].strip()
                j = i + 1
                while j < len(lines) and lines[j].strip() != ":::":
                    j += 1
                if j >= len(lines):
                    die("manual.md: a '::: %s' block is never closed" % head)
                body = lines[i + 1:j]
                kind, _, arg = head.partition(" ")
                if kind in ("note", "tip"):
                    out.append('<div class="note %s"><div class="nt">%s</div>%s</div>' % (kind, md_inline(arg), self.blocks(body)))
                elif kind == "steps":
                    out.append('<div class="steps">%s</div>' % self.blocks(body))
                elif kind == "cols":
                    out.append('<div class="twocol">%s</div>' % self.blocks(body))
                else:
                    die("manual.md: unknown block ':::%s'" % head)
                i = j + 1
            elif re.match(r"^\[\[.+\]\]$", s):
                flush()
                out.append(self.directive(s[2:-2].strip()))
                i += 1
            elif s.startswith("### "):
                flush()
                out.append("<h3>%s</h3>" % md_inline(s[4:]))
                i += 1
            elif s.startswith("## "):
                flush()
                out.append("<h2><span>%s</span></h2>" % md_inline(s[3:]))
                i += 1
            elif s.startswith("```"):
                flush()
                j = i + 1
                while j < len(lines) and not lines[j].strip().startswith("```"):
                    j += 1
                out.append('<pre class="file">%s</pre>' % esc("\n".join(lines[i + 1:j])))
                i = j + 1
            elif s.startswith("|"):
                flush()
                rows = []
                while i < len(lines) and lines[i].strip().startswith("|"):
                    rows.append([c.strip() for c in lines[i].strip().strip("|").split("|")])
                    i += 1
                if len(rows) < 2 or not all(re.match(r"^:?-+:?$", c) for c in rows[1]):
                    die("manual.md: a table needs a header row and a |---| row (near: %s)" % " | ".join(rows[0]))
                head = "".join("<th>%s</th>" % md_inline(c.upper()) for c in rows[0])
                body = "".join("<tr>%s</tr>" % "".join("<td>%s</td>" % md_inline(c) for c in r) for r in rows[2:])
                out.append('<table class="%s"><thead><tr>%s</tr></thead><tbody>%s</tbody></table>' % ("long" if len(rows) > 14 else "whole", head, body))
            elif re.match(r"^(- |\d+\. )", s):
                flush()
                ordered = not s.startswith("- ")
                items = []
                while i < len(lines):
                    t = lines[i].strip()
                    m = re.match(r"^(- |\d+\. )(.*)$", t)
                    if m and (m.group(1) == "- ") != ordered:
                        items.append(m.group(2))
                    elif t and items and lines[i].startswith("  "):
                        items[-1] += " " + t
                    else:
                        break
                    i += 1
                tag = "ol" if ordered else "ul"
                out.append("<%s>%s</%s>" % (tag, "".join("<li>%s</li>" % md_inline(x) for x in items), tag))
            else:
                para.append(ln)
                i += 1
        flush()
        return "".join(out)

    def toc_html(self):
        rows, n = [], 0
        for ch in self.chapters:
            if ch.get("toc") == "-":
                continue
            if ch["kind"] == "chapter":
                n += 1
                num = "%02d" % n
            else:
                num = "·"
            rows.append('<a href="#%s" class="%s"><span class="num">%s</span><span class="t">%s</span><span class="w">%s</span>'
                        '<span class="dots"></span><span class="p">%s</span></a>'
                        % (ch["id"], ch["kind"], num, esc(ch["title"]), md_inline(ch.get("toc", "")), self.dest_pages.get(ch["id"], "")))
        return '<div class="toc">%s</div>' % "".join(rows)

    def render(self, text_):
        d = self.d
        lines = text_.split("\n")
        parts, buf, i = [], [], 0
        while i < len(lines):
            m = re.match(r"^:::\s*(cover|chapter|page)\b\s*(.*)$", lines[i].strip())
            if m:
                j = i + 1
                while j < len(lines) and lines[j].strip() != ":::":
                    j += 1
                if j >= len(lines):
                    die("manual.md: the '::: %s' block is never closed" % m.group(1))
                parts.append(("md", buf))
                buf = []
                parts.append((m.group(1), m.group(2).strip(), keyvals(lines[i + 1:j], m.group(1))))
                i = j + 1
            else:
                buf.append(lines[i])
                i += 1
        parts.append(("md", buf))
        for part in parts:
            if part[0] == "chapter":
                kv = part[2]
                for need in ("id", "title"):
                    if need not in kv:
                        die("manual.md: a ::: chapter block has no '%s:' line" % need)
                kv["kind"] = "chapter"
                self.chapters.append(kv)
            elif part[0] == "page":
                pg = [p for p in d.pages if p["name"] == part[1]]
                if not pg:
                    die("manual.md: '::: page %s' names no page" % part[1])
                kv = part[2]
                kv.update(kind="page", pm=pg[0], id="page-" + pg[0]["name"].lower(), title="The %s page" % pg[0]["name"])
                self.chapters.append(kv)
        out, n, open_section = [], 0, False
        banners = [c for c in self.chapters if c["kind"] == "chapter" and c.get("toc") != "-"]
        for part in parts:
            if part[0] == "md":
                out.append(self.blocks(part[1]))
                continue
            if open_section:
                out.append("</section>")
                open_section = False
            if part[0] == "cover":
                out.append(cover_html(d, part[2]))
                continue
            ch = part[2]
            if ch["kind"] == "page":
                out.append(opener_html(d, ch))
                out.append('<section class="after-opener">')
            else:
                numbered = ch.get("toc") != "-"
                n += 1 if numbered else 0
                out.append('<section class="chapter" id="%s">%s' % (ch["id"], banner_html(ch, n if numbered else 0, len(banners))))
            open_section = True
        if open_section:
            out.append("</section>")
        errors = ["manual.md has no [[controls %s]]" % p["name"] for p in d.pages if p["name"] not in self.used_pages]
        if not self.has_programs:
            errors.append("manual.md has no [[programs]]")
        missing = [b for b in d.bases if b not in self.described]
        if missing:
            errors.append("these controls are never described (their pages' [[controls]] did not reach them): " + ", ".join(missing))
        if errors:
            die(errors)
        body = "".join(out)
        # page numbers of the entries the "also on this page" rows point at (known after a first print)
        return re.sub(r'<span class="pg" data-dest="([^"]+)"></span>',
                      lambda m: (' <span class="pg">p.&#8239;%s</span>' % self.dest_pages[m.group(1)]) if m.group(1) in self.dest_pages else "", body)


# --------------------------------------------------------------------------------------------
# Style checks on the finished text
# --------------------------------------------------------------------------------------------
# Active voice only. "is open" and "is on" describe states; every other participle after a form of "be" or "get"
# counts as passive, and so does a participle with an agent ("squeezed by", "placed by") or a reduced passive
# ("laid out as", "drawn from", "fitted to").
PASSIVE_OK = {"open"}
IRREGULAR = {"sent", "found", "heard", "brought", "chosen", "driven", "written", "drawn", "hidden", "lost", "led", "run", "fed",
             "made", "done", "given", "taken", "shown", "seen", "known", "built", "held", "kept", "left", "put", "set", "cut",
             "laid", "spread", "shut", "lit", "read", "told", "sung", "said", "meant", "worn"}
REDUCED = r"\b(?:laid out|drawn from|placed by|fitted to|shaped by|separated by|kept for|named \S|set in)\b"


def style_check(plain):
    sentences = re.split(r"(?<=[.!?])\s+", re.sub(r"\s+", " ", plain))
    for s in sentences:
        for m in re.finditer(r"\b(is|are|was|were|be|been|being|gets|get|got|getting)\s+(?:\w+ly\s+|not\s+|also\s+|still\s+)?(\w+)\b", s, re.I):
            w = m.group(2).lower()
            if (w.endswith("ed") or w in IRREGULAR) and w not in PASSIVE_OK:
                warn("style passive? '%s' in: %s" % (m.group(0), s[:160]))
        for m in re.finditer(r"\b(\w+ed|%s)\s+by\b" % "|".join(sorted(IRREGULAR)), s, re.I):
            warn("style passive? '%s' in: %s" % (m.group(0), s[:160]))
        for m in re.finditer(REDUCED, s, re.I):
            warn("style passive? '%s' in: %s" % (m.group(0), s[:160]))
        if re.search(r"\bnot\b[^.;:]{0,60}?,?\s+but\b", s, re.I) or re.search(r"\brather than\b|\binstead of\b", s, re.I):
            warn("style not-X-but-Y? in: %s" % s[:160])


def checks_on_html(page):
    plain = html.unescape(re.sub(r"<[^>]+>", " ", re.sub(r"<(style|pre)\b.*?</\1>", " ", page, flags=re.S)))
    errors = []
    for word in BANNED:
        if re.search(re.escape(word), plain, re.I):
            errors.append("the manual names '%s', which it must never print" % word)
    for word in REQUIRED:
        if not re.search(re.escape(word), plain, re.I):
            errors.append("the manual must say '%s' (the port's notice)" % word)
    if errors:
        die(errors)
    style_check(plain)


# --------------------------------------------------------------------------------------------
# PDF (Chrome / Edge / Chromium, headless)
# --------------------------------------------------------------------------------------------
def find_browser(explicit):
    cands = [c for c in (explicit, os.environ.get("CHIMERA_MANUAL_BROWSER")) if c]
    if sys.platform == "win32":
        for base in (os.environ.get("ProgramFiles"), os.environ.get("ProgramFiles(x86)"), os.environ.get("LOCALAPPDATA")):
            if base:
                cands.append(os.path.join(base, "Google", "Chrome", "Application", "chrome.exe"))
                cands.append(os.path.join(base, "Microsoft", "Edge", "Application", "msedge.exe"))
    elif sys.platform == "darwin":
        cands += ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                  "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                  "/Applications/Chromium.app/Contents/MacOS/Chromium"]
    for name in ("chrome", "google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "msedge", "microsoft-edge"):
        w = shutil.which(name)
        if w:
            cands.append(w)
    for c in cands:
        if c and os.path.isfile(c.strip('"')):
            return c.strip('"')
    die("no Chrome, Edge or Chromium found. Name one with --browser PATH; --html-only skips the PDF.")


def print_pdf(browser, html_path, pdf_path):
    profile = tempfile.mkdtemp(prefix="chimera-manual-browser-")
    tmp_pdf = pdf_path + ".tmp"
    url = "file:///" + html_path.replace(os.sep, "/").lstrip("/").replace(" ", "%20")
    try:
        last = ""
        for headless in ("--headless=new", "--headless"):
            if os.path.exists(tmp_pdf):
                os.remove(tmp_pdf)
            cmd = [browser, headless, "--disable-gpu", "--no-first-run", "--disable-extensions", "--no-pdf-header-footer",
                   "--user-data-dir=" + profile, "--print-to-pdf=" + tmp_pdf, url]
            try:
                r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=300)
                last = r.stdout.decode("utf-8", "replace")[-600:]
            except subprocess.TimeoutExpired:
                last = "timed out after 300 s"
            if os.path.isfile(tmp_pdf) and os.path.getsize(tmp_pdf) > 1000:
                with open(tmp_pdf, "rb") as f:
                    data = f.read()
                if data[:5] == b"%PDF-":
                    try:
                        os.replace(tmp_pdf, pdf_path)
                    except OSError as e:
                        die("cannot write %s (%s). Is the PDF open in a viewer?" % (pdf_path, e))
                    return data
        die("the browser made no PDF (%s). Its last words: %s" % (browser, last.strip() or "none"))
    finally:
        shutil.rmtree(profile, ignore_errors=True)
        if os.path.exists(tmp_pdf):
            try:
                os.remove(tmp_pdf)
            except OSError:
                pass


def pdf_pages_of_dests(data):
    try:
        objs = {int(m.group(1)): m.group(2) for m in re.finditer(rb"(\d+) 0 obj\s*(<<.*?>>)\s*(?:stream|endobj)", data, re.S)}
        cat = [b for b in objs.values() if re.search(rb"/Type\s*/Catalog", b)][0]
        root = int(re.search(rb"/Pages (\d+) 0 R", cat).group(1))
        order = []

        def walk(n):
            body = objs[n]
            if re.search(rb"/Type\s*/Pages", body):
                for kid in re.findall(rb"(\d+) 0 R", re.search(rb"/Kids\s*\[(.*?)\]", body, re.S).group(1)):
                    walk(int(kid))
            else:
                order.append(n)

        walk(root)
        dests = {}
        m = re.search(rb"/Dests (\d+) 0 R", cat)
        if m:
            for name, page in re.findall(rb"/([^\s/\[\]<>]+)\s*\[\s*(\d+) 0 R", objs[int(m.group(1))]):
                if int(page) in order:
                    dests[name.decode("latin-1")] = order.index(int(page)) + 1
        return dests, len(order)
    except Exception:  # noqa: BLE001
        return {}, 0


# --------------------------------------------------------------------------------------------
def build_html(d, css, dest_pages):
    _uid[0] = 0
    text_ = re.sub(r"<!--.*?-->", "", read(os.path.join(MANUAL, "manual.md")), flags=re.S)
    values = {"version": d.version, "vendor": d.vendor, "url": d.url, "controls": str(len(d.bases)),
              "pages": str(len(d.pages)), "programs": str(len(d.programs)), "beats": str(len(d.beats))}

    def sub(m):
        if m.group(1) not in values:
            die("manual.md: unknown {{%s}}" % m.group(1))
        return values[m.group(1)]

    text_ = re.sub(r"\{\{(\w+)\}\}", sub, text_)
    book = Book(d)
    book.dest_pages = dest_pages
    body = book.render(text_).replace("<!--TOC-->", book.toc_html())
    title = "CHIMERA MPC %s User Manual" % d.version
    page = ('<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><title>%s</title>\n<meta name="author" content="%s">\n'
            '<!-- Written by tools/make_manual.py. Do not edit: change manual/*.md and run it again. -->\n'
            '<style>\n%s\n</style></head><body>\n%s\n</body></html>\n' % (esc(title), esc(d.vendor), css, body))
    return page, book


def main():
    ap = argparse.ArgumentParser(description="Build the CHIMERA MPC user manual (manual/CHIMERA-MPC-Manual.pdf).")
    ap.add_argument("--html-only", action="store_true")
    ap.add_argument("--browser")
    args = ap.parse_args()
    d = load()
    set_palette(d.mk)
    with open(d.hershey, "rb") as f:
        hershey = base64.b64encode(f.read()).decode("ascii")
    tokens = {"bg": P.bg, "blue": P.blue, "blue_mid": P.blue_mid, "blue_dim": P.blue_dim, "frame": P.frame, "green": P.green,
              "red": P.red, "pink": P.pink, "white": P.white, "amber": P.amber, "ink": P.ink, "label": P.label, "quiet": P.quiet,
              "hershey": hershey, "footer_left": "CHIMERA MPC  /  USER MANUAL  /  V%s" % d.version}
    css = read(os.path.join(MANUAL, "manual.css"))

    def tok(m):
        if m.group(1) not in tokens:
            die("manual.css: unknown {{%s}}" % m.group(1))
        return tokens[m.group(1)]

    css = re.sub(r"\{\{(\w+)\}\}", tok, css)
    page, book = build_html(d, css, {})
    checks_on_html(page)
    with open(OUT_HTML, "w", encoding="utf-8", newline="\n") as f:
        f.write(page)
    print("make_manual: wrote %s" % os.path.relpath(OUT_HTML, PROJECT))
    if not args.html_only:
        browser = find_browser(args.browser)
        data = print_pdf(browser, OUT_HTML, OUT_PDF)
        pages = 0
        for _ in range(3):                 # page numbers in the contents and the "also on" rows settle in a pass or two
            dests, pages = pdf_pages_of_dests(data)
            wanted = [ch["id"] for ch in book.chapters if ch.get("toc") != "-"] + sorted(book.links)
            if not all(w in dests for w in wanted):
                warn("could not read every page number back from the PDF: some references have none")
            known = {k: str(v) for k, v in dests.items()}
            if known == {k: str(v) for k, v in book.dest_pages.items()}:
                break
            page, book = build_html(d, css, known)
            with open(OUT_HTML, "w", encoding="utf-8", newline="\n") as f:
                f.write(page)
            data = print_pdf(browser, OUT_HTML, OUT_PDF)
        else:
            warn("the page numbers still moved after three passes: run again")
        print("make_manual: wrote %s (%d pages, %.1f MB)" % (os.path.relpath(OUT_PDF, PROJECT), pages, os.path.getsize(OUT_PDF) / 1048576.0))
    print("make_manual: version %s, %d controls on %d pages, %d presets" % (d.version, len(d.bases), len(d.pages), len(d.programs)))
    if WARNINGS:
        print("make_manual: %d warning(s), listed above." % len(WARNINGS))


if __name__ == "__main__":
    main()
