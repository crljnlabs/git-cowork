#!/usr/bin/env python3
"""Drive the app with real X11 input in a hidden Xvfb display.

    scripts/drive.py OUTDIR STEPS -- [app args…]

STEPS is a file with one step per line:

    wait 2                  seconds
    move X Y                pointer to window pixel X, Y
    click X Y [right|middle|shift|ctrl] press and release a button there
                            (shift/ctrl: the left button with that key held)
    dclick X Y              double-click there
    scroll X Y N            N wheel steps down (negative: up)
    drag X1 Y1 X2 Y2        press at the first point, move in steps, release at the second
    press X Y / release     left button down there / up where the pointer is (move between)
    type some text          types the text (ASCII)
    key ctrl+shift+p        a key chord (X keysym names joined by +)
    shot NAME               screenshot to OUTDIR/NAME.png

Nothing opens on the desktop: the app runs on its own Xvfb server, and
both processes are stopped by their own PIDs at the end.
"""

import ctypes
import os
import subprocess
import sys
import time

from PIL import ImageGrab

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
APP = os.environ.get("APP", os.path.join(ROOT, "target/release/git-cowork"))


def main():
    out, steps_file = sys.argv[1], sys.argv[2]
    app_args = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    os.makedirs(out, exist_ok=True)
    display = ":%d" % (90 + os.getpid() % 100)
    xvfb = subprocess.Popen(["Xvfb", display, "-screen", "0", "1500x940x24", "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    app = None
    try:
        time.sleep(1.5)
        # No window manager here, so no window is ever "active": pretend it is.
        env = dict(os.environ, DISPLAY=display, GIT_COWORK_NO_RECENT="1", GIT_COWORK_NO_SYNC="1", GIT_COWORK_ASSUME_ACTIVE="1")
        if os.environ.get("DRIVE_SYNC") == "1":  # only for repos whose remote is a throwaway
            env.pop("GIT_COWORK_NO_SYNC")
        if os.environ.get("DRIVE_PERSIST") == "1":  # set XDG_CONFIG_HOME / XDG_STATE_HOME to a scratch folder too
            home = os.path.expanduser("~")
            for var in ["XDG_CONFIG_HOME", "XDG_STATE_HOME"]:
                v = os.environ.get(var, "")
                if not v or v.startswith(home):
                    sys.exit("DRIVE_PERSIST needs %s set to a scratch folder" % var)
            env.pop("GIT_COWORK_NO_RECENT")
            # Without GIT_COWORK_NO_RECENT a fresh state folder would open the
            # first-launch setup over the click targets: mark it as shown.
            state = os.path.join(env["XDG_STATE_HOME"], "git-cowork")
            os.makedirs(state, exist_ok=True)
            open(os.path.join(state, "onboarding"), "a").close()
        else:
            # Settings and state of its own (kept in OUT to look at): never the user's.
            for var, sub in [("XDG_CONFIG_HOME", "xdg-config"), ("XDG_STATE_HOME", "xdg-state")]:
                env[var] = os.path.join(out, sub)
                os.makedirs(env[var], exist_ok=True)
        # A runtime folder of its own: credential-cache sockets of signed-in
        # test accounts land here, never in the user's session.
        runtime = os.path.join(out, "xdg-runtime")
        os.makedirs(runtime, mode=0o700, exist_ok=True)
        os.chmod(runtime, 0o700)
        env["XDG_RUNTIME_DIR"] = runtime
        # A home of its own too: SSH keys go to ~/.ssh, a clone to ~. Never
        # the user's agent.
        home = os.path.join(out, "home")
        os.makedirs(home, mode=0o700, exist_ok=True)
        env["HOME"] = home
        env.pop("SSH_AUTH_SOCK", None)
        env.pop("WAYLAND_DISPLAY", None)
        log = open(os.path.join(out, "app.log"), "w")
        app = subprocess.Popen([APP] + app_args, env=env, stdout=log, stderr=log)
        x = ctypes.cdll.LoadLibrary("libX11.so.6")
        xt = ctypes.cdll.LoadLibrary("libXtst.so.6")
        x.XOpenDisplay.restype = ctypes.c_void_p
        x.XStringToKeysym.restype = ctypes.c_ulong
        dpy = ctypes.c_void_p(x.XOpenDisplay(display.encode()))
        if not dpy:
            sys.exit("no display")

        def flush():
            x.XFlush(dpy)
            time.sleep(0.05)

        def keycode(name):
            sym = x.XStringToKeysym(name.encode())
            return x.XKeysymToKeycode(dpy, ctypes.c_ulong(sym))

        def chord(spec):
            names = [{"ctrl": "Control_L", "shift": "Shift_L", "alt": "Alt_L"}.get(n, n) for n in spec.split("+")]
            codes = [keycode(n) for n in names]
            for c in codes:
                xt.XTestFakeKeyEvent(dpy, c, True, 0)
            for c in reversed(codes):
                xt.XTestFakeKeyEvent(dpy, c, False, 0)
            flush()

        special = {" ": "space", ".": "period", "/": "slash", "-": "minus", ":": "colon", "_": "underscore",
                   "!": "exclam", "@": "at", "#": "numbersign", "?": "question", ",": "comma", "(": "parenleft", ")": "parenright",
                   "=": "equal", "+": "equal", "<": "comma", ">": "period", "'": "apostrophe", ";": "semicolon"}
        for line in open(steps_file):
            parts = line.strip().split(" ")
            if not parts[0] or parts[0].startswith("#"):
                continue
            op = parts[0]
            if op == "wait":
                time.sleep(float(parts[1]))
            elif op in ("move", "click", "dclick"):
                xt.XTestFakeMotionEvent(dpy, -1, int(parts[1]), int(parts[2]), 0)
                flush()
                if op in ("click", "dclick"):
                    button = {"right": 3, "middle": 2}.get(parts[3], 1) if len(parts) > 3 else 1
                    held = [keycode({"shift": "Shift_L", "ctrl": "Control_L"}[parts[3]])] if len(parts) > 3 and parts[3] in ("shift", "ctrl") else []
                    for c in held:
                        xt.XTestFakeKeyEvent(dpy, c, True, 0)
                    flush()
                    for n in range(2 if op == "dclick" else 1):
                        if n:
                            time.sleep(0.08)
                        xt.XTestFakeButtonEvent(dpy, button, True, 0)
                        flush()
                        xt.XTestFakeButtonEvent(dpy, button, False, 0)
                        flush()
                    for c in held:
                        xt.XTestFakeKeyEvent(dpy, c, False, 0)
                    flush()
                time.sleep(0.3)
            elif op == "scroll":
                # scroll X Y N: N wheel steps down (negative: up) at X, Y
                px_, py_, n = int(parts[1]), int(parts[2]), int(parts[3])
                xt.XTestFakeMotionEvent(dpy, -1, px_, py_, 0)
                flush()
                for _ in range(abs(n)):
                    b = 5 if n > 0 else 4
                    xt.XTestFakeButtonEvent(dpy, b, True, 0)
                    flush()
                    xt.XTestFakeButtonEvent(dpy, b, False, 0)
                    flush()
                    time.sleep(0.03)
                time.sleep(0.3)
            elif op == "press":
                xt.XTestFakeMotionEvent(dpy, -1, int(parts[1]), int(parts[2]), 0)
                flush()
                xt.XTestFakeButtonEvent(dpy, 1, True, 0)
                flush()
                time.sleep(0.2)
            elif op == "release":
                xt.XTestFakeButtonEvent(dpy, 1, False, 0)
                flush()
                time.sleep(0.5)
            elif op == "drag":
                x1, y1, x2, y2 = map(int, parts[1:5])
                xt.XTestFakeMotionEvent(dpy, -1, x1, y1, 0)
                flush()
                xt.XTestFakeButtonEvent(dpy, 1, True, 0)
                flush()
                for i in range(1, 21):
                    xt.XTestFakeMotionEvent(dpy, -1, x1 + (x2 - x1) * i // 20, y1 + (y2 - y1) * i // 20, 0)
                    flush()
                time.sleep(0.3)
                xt.XTestFakeButtonEvent(dpy, 1, False, 0)
                flush()
                time.sleep(0.5)
            elif op == "type":
                for ch in line.strip()[5:]:
                    if ch.isupper() or ch in ":_!@#$%^&*()+{}|\"<>?~":
                        chord("shift+" + special.get(ch, ch.lower()))
                    else:
                        chord(special.get(ch, ch))
                time.sleep(0.3)
            elif op == "key":
                chord(parts[1])
                time.sleep(0.3)
            elif op == "run":  # a shell command while the app runs (e.g. change a file)
                # The app's environment: Xvfb's display, the scratch HOME.
                subprocess.run(line.strip()[4:], shell=True, env=env)
            elif op == "shot":
                time.sleep(0.4)
                ImageGrab.grab(xdisplay=display).save(os.path.join(out, parts[1] + ".png"))
                print(os.path.join(out, parts[1] + ".png"))
    finally:
        # Xvfb must go even when the app doesn't quit in time.
        for p in [app, xvfb]:
            if p:
                p.terminate()
                try:
                    p.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
        # The app was terminated, so its quit hook didn't stop the caches.
        socks = os.path.join(out, "xdg-runtime", "git-cowork")
        if os.path.isdir(socks):
            for name in os.listdir(socks):
                if name.startswith("credentials") and name.endswith(".sock"):
                    subprocess.run(["git", "credential-cache", "--socket", os.path.join(socks, name), "exit"],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)


if __name__ == "__main__":
    main()
