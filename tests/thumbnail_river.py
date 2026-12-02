"""Exercise thumbnail selection, command cancellation and compact mode on River."""
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import time

from PIL import Image
from headless import color_bounds, eventually


def check_thumbnails(output, base_env, start_cue, run, stile, frame):
    runtime = Path(base_env["XDG_RUNTIME_DIR"])
    cache = runtime / "thumbnail-cache"
    env = {**base_env, "PATH": str(runtime / "bin"), "HOME": str(runtime),
           "RICHCLIP_DATA_DIR": str(runtime / "thumbnail-data"), "RICHCLIP_CACHE_DIR": str(cache),
           "RICHCLIP_SOCKET": str(runtime / "unused-richclip.sock")}
    list_args = ["list", "--json", "--limit", "50"]
    producer = env.get("CUE_TEST_RICHCLIP_BINARY")
    source = Image.new("RGB", (384, 192), "#d224ab")
    source.paste("#18d3bc", (192, 0, 384, 192))
    if producer:
        png = BytesIO()
        source.save(png, format="PNG")

        def add(mime, data):
            return subprocess.check_output([producer, "add", "--set-mime", mime + "=-"],
                                           input=data, env=env, timeout=5).decode().strip()

        image_id = add("image/png", png.getvalue())
        text_id = add("text/plain", b"Thumbnail control text")
        # The producer normally generates the cached file on add. Make the CLI regenerate it.
        (cache / "thumbs" / (image_id + ".png")).unlink()
        rows = json.loads(subprocess.check_output([producer, *list_args], env=env, timeout=5))
        assert rows[0]["id"] == text_id and rows[1]["id"] == image_id
    else:
        image_id = "de9a867c-dc31-4716-a25c-627485624704"
        text_id = "32a627e4-44ed-4315-8d45-ccc94eec2b19"
        (cache / "thumbs").mkdir(parents=True)
        source.resize((256, 128)).save(cache / "thumbs" / (image_id + ".png"))
        (runtime / "thumbnail-entries.json").write_text(json.dumps([
            {"id": text_id, "label": "Thumbnail control text", "formats": [{"mime": "text/plain"}]},
            {"id": image_id, "label": None, "formats": [{"mime": "image/png"}],
             "thumbnail": "/synthetic/not-used.png"}]))

    (runtime / "richclip-replies").write_text("thumbnails ok")
    calls = runtime / "richclip-calls"
    offset = calls.stat().st_size
    preview = ["thumbnail", image_id]
    hold = runtime / "thumbnail-hold"
    pid = runtime / "thumbnail-pid"

    def trace():
        return [args for line in calls.read_bytes()[offset:].splitlines()
                if (args := json.loads(line))[0] != "decode"]

    def open_palette():
        proc = start_cue(env=env, stderr=subprocess.PIPE)
        eventually("Cue acquired input", lambda: stile("get", "state")["exclusive_layer_focus"])
        return proc

    def close_palette(proc):
        run("wtype", "-k", "Escape")
        _, stderr = proc.communicate(timeout=5)
        assert proc.returncode == 0 and not stderr, (proc.returncode, stderr)

    def sampled():
        image = frame(output)
        pane = color_bounds(image, "#20221d")
        if pane:
            detail = image.crop(pane)
            if color_bounds(detail, "#d224ab") and color_bounds(detail, "#18d3bc"):
                return detail

    hold.touch()
    proc = open_palette()
    eventually("thumbnail fixture listed", lambda: trace() == [list_args])
    run("wtype", "image/png")
    def pending():
        child, started = eventually("selected image started thumbnail generation",
                                    lambda: pid.exists() and pid.read_text()).split()
        return Path("/proc", child), float(started)

    def canceled(request):
        child, started = request
        eventually("superseded thumbnail process reaped", lambda: not child.exists())
        assert time.monotonic() - started < 1.5, "thumbnail survived until the 2-second timeout"

    request = pending()
    assert trace() == [list_args, preview]
    run("wtype", "!")
    canceled(request)
    assert proc.poll() is None and sampled() is None
    hold.unlink()
    run("wtype", "-k", "BackSpace")
    image = eventually("matching colors inside the detail pane", sampled)
    assert trace() == [list_args, preview, preview]
    if directory := os.environ.get("CUE_SCREENSHOT_DIR"):
        image.save(Path(directory) / "river-clipboard-thumbnail.png")

    def scale(value):
        stile("output", "configure", "--json", json.dumps({"name": output, "scale": value}))
        eventually("output scale " + str(value), lambda: any(
            o["name"] == output and o["scale"] == value for o in stile("get", "outputs")))

    original = next(o for o in stile("get", "outputs") if o["name"] == output)
    run("wtype", "!")
    eventually("no rows for changed query", lambda: not color_bounds(frame(output), "#455740"))
    pid.unlink()
    hold.touch()
    run("wtype", "-k", "BackSpace")
    request = pending()
    try:
        scale(4)
        canceled(request)
        hold.unlink()
        def compact_image_selected():
            image = frame(output)
            return color_bounds(image, "#455740") and not color_bounds(image, "#20221d")
        eventually("pending image selection became compact", compact_image_selected)
        close_palette(proc)
        proc = open_palette()
        eventually("compact palette listed", lambda: trace()[-1:] == [list_args])
        run("wtype", "~")
        eventually("compact empty query result", lambda: not color_bounds(frame(output), "#455740"))
        run("wtype", "-k", "BackSpace", "image/png")
        eventually("image selected in list-only layout", compact_image_selected)
        close_palette(proc)
        assert trace() == [list_args, preview, preview, preview, list_args]
    finally:
        scale(original["scale"])
    # Richclip has exited when Cue enters the cache read. Keep that read blocked
    # until after Escape, as a regular file on an unresponsive mount can block.
    shim = runtime / "hold_thumbnail_read.so"
    source = Path(__file__).with_name("fixtures") / "hold_thumbnail_read.c"
    subprocess.run(["cc", "-shared", "-fPIC", "-Wall", "-Werror", source, "-o", shim],
                   timeout=15, check=True)
    read_gate = runtime / "hold-cache-read"
    read_entered = runtime / "cache-read-entered"
    read_gate.touch()
    try:
        blocked_env = {**env, "LD_PRELOAD": str(shim), "CUE_TEST_READ_GATE": str(read_gate),
                       "CUE_TEST_READ_ENTERED": str(read_entered),
                       "CUE_TEST_EXECUTABLE": str(Path(proc.args[0]).resolve()),
                       "CUE_TEST_THUMBNAIL_FILE": str(cache / "thumbs" / (image_id + ".png"))}
        proc = start_cue(env=blocked_env, stderr=subprocess.PIPE)
        eventually("Cue acquired input for blocked read", lambda: stile("get", "state")["exclusive_layer_focus"])
        run("wtype", "image/png")
        eventually("Cue reached the selected PNG read", read_entered.exists)
        run("wtype", "-k", "Escape")
        try:
            _, stderr = proc.communicate(timeout=2)
        except subprocess.TimeoutExpired as exc:
            raise AssertionError("Escape waited for the held thumbnail cache read") from exc
        assert proc.returncode == 0 and not stderr, (proc.returncode, stderr)
        eventually("keyboard focus released during blocked cache read",
                   lambda: not stile("get", "state")["exclusive_layer_focus"])
        assert trace()[-2:] == [list_args, preview]
    finally:
        read_gate.unlink()
    print(f"{'Real Richclip' if producer else 'Synthetic Richclip'}: selected PNG displayed, "
          "superseded thumbnail reaped, compact image selection made no thumbnail request, "
          "and Escape closed Cue during a stalled cache read.", flush=True)
