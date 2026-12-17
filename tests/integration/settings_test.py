#!/usr/bin/env python3
"""inktex-settings, used from the keyboard on a headless sway.

1. Private session bus with the stub recognizer (D-Bus activated) and one
   installed model manifest; a settings file choosing a model that is not
   installed.
2. The window lists the installed models through the recognizer.
3. Space toggles the first switch (superscripts and subscripts), Tab moves
   on, Down lowers the candidates per page: each change is saved at once,
   and what was there and not shown (the model) is kept.
4. The undo shortcut's button takes the next key pressed.
5. The erasing switches are saved.

Usage: settings_test.py <inktex-settings> <inktex-recognizer>
"""
import os
import subprocess
import time
import sys

import inktest
from fcitx5_wayland_test import Input, wait_for_socket
from gtkprobe import Lines

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    settings_bin, recognizer = sys.argv[1:]
    inktest.require("sway")

    work = inktest.isolate()
    services = os.path.join(work, "services")
    os.makedirs(services)
    logs = {name: os.path.join(work, f"{name}.log")
            for name in ("compositor", "input", "settings", "recognizer")}
    for path in logs.values():
        open(path, "a").close()
    wrapper = os.path.join(work, "recognizer.sh")
    with open(wrapper, "w") as f:
        f.write(f"#!/bin/sh\nexec {recognizer} serve --backend stub "
                f">>{logs['recognizer']} 2>&1\n")
    os.chmod(wrapper, 0o755)
    with open(os.path.join(services, "org.inktex.Recognizer.service"), "w") as f:
        f.write(f"[D-BUS Service]\nName=org.inktex.Recognizer\nExec={wrapper}\n")
    inktest.private_session_bus(work, service_dirs=[services])
    for var in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK"):
        os.environ.pop(var, None)
    inktest.show_logs_on_failure(*logs.values())

    # An installed model (its manifest is all ListModels reads).
    model = os.path.join(os.environ["XDG_DATA_HOME"], "inktex", "models", "texteller-int8")
    os.makedirs(model)
    with open(os.path.join(HERE, "..", "..", "dist", "models", "texteller-int8",
                           "model.toml")) as src, \
            open(os.path.join(model, "model.toml"), "w") as dst:
        dst.write(src.read())
    config_dir = os.path.join(os.environ["XDG_CONFIG_HOME"], "inktex")
    os.makedirs(config_dir)
    config = os.path.join(config_dir, "config.toml")
    with open(config, "w") as f:
        f.write('[recognition]\nmodel = "elsewhere"\n')

    conf = os.path.join(work, "sway.conf")
    with open(conf, "w") as f:
        f.write("output * resolution 800x600\n")
    sway_env = dict(os.environ, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1")
    sway = inktest.start(["sway", "-c", conf], env=sway_env,
                         stdout=subprocess.DEVNULL, stderr=open(logs["compositor"], "w"))
    wait_for_socket(sway, "sway")
    keys = Input("sway", work, logs["input"])
    keys.attach()

    checks = inktest.Checks()
    env = dict(os.environ, INKTEX_DEBUG="1", GDK_BACKEND="wayland", GTK_A11Y="none",
               GSK_RENDERER="cairo")
    app = inktest.start([settings_bin], env=env,
                        stdout=subprocess.PIPE, stderr=open(logs["settings"], "w"))
    out = Lines(app, "inktex-settings")
    models = out.until(lambda line: line.startswith("inktex-settings: models"),
                       "the model list", timeout=30)
    checks.eq("the installed models are listed", models,
              "inktex-settings: models: texteller-int8")

    def saved():
        with open(config) as f:
            return f.read()

    # The window opens on its first page (typing TeX), with the keyboard on
    # its first control.
    keys.key("space")
    out.until(lambda line: line.startswith("inktex-settings: saved"), "the first save")
    checks.true("space toggles superscripts and subscripts off, saved at once",
                "scripts = false" in saved())
    keys.key("Tab")
    keys.key("Down")
    inktest.wait_for(lambda: "page_size = 8" in saved(), what="the page size saved")
    text = saved()
    checks.true("Down lowers the candidates per page", "page_size = 8" in text)
    checks.true("a model that is not installed stays chosen", 'model = "elsewhere"' in text)

    def next_page(name):
        """Ctrl+Page Down: the next page, the keyboard on its first control."""
        keys.send("ctrl Page_Down")
        out.until(lambda line: line == f"inktex-settings: page {name}", f"the {name} page")
        time.sleep(0.2)

    # Recognition, then the drawing pad: past recording, the scribble switch.
    next_page("recognition")
    next_page("pad")
    keys.key("Tab")
    keys.key("space")
    inktest.wait_for(lambda: "scribble_erases = false" in saved(),
                     what="scribbling turned off")
    checks.true("Ctrl+Page Down reaches the pad page, whose scribble switch turns "
                "erasing by scribbling off",
                "scribble_erases = false" in saved() and "button_erases = true" in saved()
                and "record = false" in saved())
    # Past the side buttons: sliding at the edges, then the pan key.
    keys.key("Tab")
    keys.key("Tab")
    keys.key("space")
    inktest.wait_for(lambda: "edge_slide = false" in saved(), what="edge sliding turned off")
    keys.key("Tab")
    keys.key("space")
    time.sleep(0.3)
    keys.key("Down")
    keys.key("Return")
    inktest.wait_for(lambda: 'pan_key = "super"' in saved(), what="the pan key saved")
    checks.true("the pad page turns sliding at the edges off and makes Super the pan key",
                "edge_slide = false" in saved() and 'pan_key = "super"' in saved())

    # Keys: the undo shortcut's button waits for the next key pressed,
    # which becomes the shortcut; past its button for none, the clear
    # shortcut, set the same way; then the switch for the keys that pick
    # candidates.
    next_page("keys")
    keys.key("space")
    keys.send("ctrl y")
    inktest.wait_for(lambda: 'undo_shortcut = "<Control>y"' in saved(),
                     what="the undo shortcut saved")
    checks.true("the next key pressed becomes the undo shortcut",
                'undo_shortcut = "<Control>y"' in saved())
    for _ in range(2):
        keys.key("Tab")
    keys.key("space")
    keys.send("ctrl d")
    inktest.wait_for(lambda: 'clear_shortcut = "<Control>d"' in saved(),
                     what="the clear shortcut saved")
    checks.true("the clear shortcut is set as the undo shortcut is",
                'clear_shortcut = "<Control>d"' in saved()
                and 'undo_shortcut = "<Control>y"' in saved())
    for _ in range(2):
        keys.key("Tab")
    keys.key("space")
    inktest.wait_for(lambda: "pick_keys = false" in saved(), what="the pick keys turned off")
    checks.true("the keys switch turns picking with keys off", "pick_keys = false" in saved())

    # The tablet page: its first control captures a tablet's pen.
    next_page("tablet")
    keys.key("space")
    inktest.wait_for(lambda: "pen_capture = true" in saved(), what="pen capture turned on")
    checks.true("the capture switch turns pen capture on",
                "pen_capture = true" in saved() and "button_erases = true" in saved())
    # Past the tablet's list, the pressure it takes to draw: Right firms it.
    keys.key("Tab")
    keys.key("Tab")
    keys.key("Right")
    keys.key("Right")
    inktest.wait_for(lambda: "press_threshold = 10" in saved(), what="the pressure saved")
    checks.true("the pressure slider sets how hard the pen presses to draw",
                "press_threshold = 10" in saved())

    # Images: past what draws them, the switch that pastes them.
    next_page("images")
    keys.key("Tab")
    keys.key("space")
    inktest.wait_for(lambda: "paste = true" in saved(), what="pasting images turned on")
    checks.true("the images page's switch turns pasting images on, the renderer left automatic",
                "paste = true" in saved() and 'renderer = "auto"' in saved())

    # Launched again with --page, the open window shows that page.
    again = subprocess.run([settings_bin, "--page", "keys"], env=env, timeout=30,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    shown = out.until(lambda line: line == "inktex-settings: page keys"
                      and out.lines.count(line) > 1, "the keys page again")
    checks.true("a second launch with --page shows that page in the open window",
                again.returncode == 0 and bool(shown))

    # For looking at the window: INKTEX_TEST_SCREENSHOT=out.png (needs grim).
    shot = os.environ.get("INKTEX_TEST_SCREENSHOT")
    if shot:
        subprocess.run(["grim", shot], check=False, timeout=10)
    keys.close()
    checks.exit()


if __name__ == "__main__":
    main()
