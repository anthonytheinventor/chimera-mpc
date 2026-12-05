"""Build and run live_face_test.cpp on this computer (Windows, zig's x86_64-windows-gnu), then turn its
PPM pictures into PNGs beside the skin's posture previews: build/live_face/<posture>.png and
<posture>_vs_skin.png (left: the skin's layers, right: GPU Face).

    python "plugins/CHIMERA MPC/tools/live_face/build_test.py"
"""
import os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__))
PROJECT = os.path.dirname(os.path.dirname(HERE))
SDK = os.path.dirname(os.path.dirname(PROJECT))
OUT = os.path.join(PROJECT, "build", "live_face")
TARGET = os.environ.get("CHIMERA_TARGET_DIR", os.path.join(PROJECT, "build", "engine-target"))
os.makedirs(OUT, exist_ok=True)
env = dict(os.environ)
subprocess.check_call(["cargo", "+stable", "build", "--release", "--target", "x86_64-pc-windows-gnu", "--target-dir", TARGET],
                      cwd=os.path.join(PROJECT, "engine"), env=env)
lib = os.path.join(TARGET, "x86_64-pc-windows-gnu", "release", "libchimera_mpc_engine.a")
exe = os.path.join(OUT, "live_face_test.exe")
ZIGPY = os.path.join(SDK, ".sdk-tools", "zigenv", "Scripts" if os.name == "nt" else "bin", "python")
subprocess.check_call([ZIGPY, "-m", "ziglang", "c++", "-target", "x86_64-windows-gnu", "-O2", "-std=c++17",
                       os.path.join(HERE, "live_face_test.cpp"), lib, "-lkernel32", "-lntdll", "-luserenv", "-lws2_32", "-ldbghelp",
                       "-o", exe])
subprocess.check_call([exe, OUT])
from PIL import Image
preview = os.path.join(PROJECT, "build", "preview")
for name in ["static", "rest", "a", "i", "u", "p", "a_loud"]:
    ppm = os.path.join(OUT, "live_%s.ppm" % name)
    img = Image.open(ppm).convert("RGB")
    img.save(os.path.join(OUT, "%s.png" % name))
    os.remove(ppm)
    skin = os.path.join(preview, "face_%s.png" % name)
    if os.path.exists(skin):
        s = Image.open(skin).convert("RGB")
        both = Image.new("RGB", (s.width + img.width + 8, max(s.height, img.height)), (40, 40, 40))
        both.paste(s, (0, 0))
        both.paste(img, (s.width + 8, 0))
        both.save(os.path.join(OUT, "%s_vs_skin.png" % name))
print("pictures in", OUT)
