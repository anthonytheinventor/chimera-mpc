"""mpe_pictures.py - the MPE page and BODY's MPE button as pictures, for the manual and the README.

tools/build.py adds both to the built skin (the SDK draws them; mpe_ui.json places the button), so
make_skin.py's previews do not have them. The SDK's tools/preview_ui.py draws the built skin.
Build the plugin first.
"""
import glob
import json
import os
import subprocess
import sys

from PIL import Image

PROJECT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SDK = os.path.dirname(os.path.dirname(PROJECT))
BUTTON = (120, 32)   # the SDK's MPE button (gen_ui.py MPE_BUTTON_SIZE)


def _draw(name, *options):
    """the built skin's page `name` as a picture"""
    out = os.path.join(PROJECT, "build", "preview", "mpe")
    for f in glob.glob(os.path.join(out, "*.png")):
        os.remove(f)
    subprocess.run([sys.executable, os.path.join(SDK, "tools", "preview_ui.py"), PROJECT, "--file", "TUI.json", "--out", out,
                    "--no-states"] + list(options), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    found = glob.glob(os.path.join(out, "TUI-*-%s.png" % name))
    if len(found) != 1:
        sys.exit("mpe_pictures: tools/preview_ui.py drew no %s page: build the plugin first" % name)
    with Image.open(found[0]) as im:
        return im.convert("RGB")


def mpe_page():
    """the MPE page with MPE on"""
    return _draw("MPE", "--set", "MPE On=1")


def button_spot():
    """the button's top-left corner on BODY"""
    with open(os.path.join(PROJECT, "mpe_ui.json"), encoding="utf-8") as f:
        b = json.load(f)["button"]
    return int(b["x"]), int(b["y"])


def with_button(body):
    """a picture of the BODY page (1280 x 628) with its MPE button"""
    x, y = button_spot()
    box = (x, y, x + BUTTON[0], y + BUTTON[1])
    body = body.copy()
    body.paste(_draw("BODY").crop(box), box)
    return body
