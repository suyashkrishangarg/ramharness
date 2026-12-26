"""Things made to be looked at: slides, video, animation and 3D.

The same shape as `tasks.py`. What was made is opened and measured: the length of a video, the place of a
ball in each frame, whether the skin of a 3D model is closed. A check looks only for what the person asked
for. Needs ffmpeg on `PATH`, and Edge or Chrome for the pages.
"""

from __future__ import annotations

import json
import os
import shutil
import struct
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

from tasks import decoded, lacks, written


def tool(*command: object, **more) -> subprocess.CompletedProcess:
    return subprocess.run([str(part) for part in command], capture_output=True, timeout=120, check=False, **more)


def make(*arguments: object) -> None:
    done = tool("ffmpeg", "-y", "-v", "error", *arguments)
    if done.returncode:
        raise RuntimeError(done.stderr.decode("utf-8", "replace")[:300])


def about(file: Path) -> dict:
    """Length, picture size, frames a second, codecs."""
    found = json.loads(tool("ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", file).stdout or b"{}")
    streams = found.get("streams", [])
    video = next((s for s in streams if s["codec_type"] == "video"), {})
    up, down = (video.get("avg_frame_rate") or "0/1").split("/")
    return {"seconds": float(found.get("format", {}).get("duration", 0)), "size": (video.get("width"), video.get("height")),
            "rate": float(up) / max(float(down), 1), "video": video.get("codec_name"), "pixels": video.get("pix_fmt"),
            "sound": next((s["codec_name"] for s in streams if s["codec_type"] == "audio"), None)}


def frame(file: Path, second: float, size: tuple[int, int] = (160, 90)):
    """One frame as rows of RGB."""
    import numpy
    raw = tool("ffmpeg", "-v", "error", "-ss", second, "-i", file, "-frames:v", 1, "-vf", f"scale={size[0]}:{size[1]}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-").stdout
    if len(raw) != size[0] * size[1] * 3:
        return None
    return numpy.frombuffer(raw, numpy.uint8).reshape(size[1], size[0], 3).astype(int)


def frames(file: Path, size: tuple[int, int]):
    import numpy
    raw = tool("ffmpeg", "-v", "error", "-i", file, "-vf", f"scale={size[0]}:{size[1]}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-").stdout
    count = len(raw) // (size[0] * size[1] * 3)
    return numpy.frombuffer(raw[:count * size[0] * size[1] * 3], numpy.uint8).reshape(count, size[1], size[0], 3).astype(int)


def loudness(file: Path, start: float, length: float) -> float:
    """The mean level in dB; -91 is silence."""
    said = tool("ffmpeg", "-ss", start, "-t", length, "-i", file, "-af", "volumedetect", "-vn", "-f", "null", "-").stderr.decode("utf-8", "replace")
    return float(said.split("mean_volume:")[1].split("dB")[0]) if "mean_volume:" in said else -91.0


def near(pixel, colour: tuple[int, int, int], room: int = 60) -> bool:
    return all(abs(int(a) - b) <= room for a, b in zip(pixel, colour))


RED, GREEN, BLUE, YELLOW = (200, 40, 40), (40, 160, 60), (40, 70, 200), (220, 200, 40)


def hexed(colour: tuple[int, int, int]) -> str:
    return "0x%02x%02x%02x" % colour


def clip(file: Path, parts: list[tuple[tuple[int, int, int], float, bool]], size="1280x720", rate=30, tone=440) -> None:
    """Plain colours one after the other, each with a tone or with silence."""
    arguments: list[object] = []
    for colour, seconds, sound in parts:
        arguments += ["-f", "lavfi", "-t", seconds, "-i", f"color={hexed(colour)}:s={size}:r={rate}"]
        arguments += ["-f", "lavfi", "-t", seconds, "-i", f"sine={tone}:r=48000" if sound else "anullsrc=r=48000:cl=mono"]
    joined = "".join(f"[{2 * n}:v][{2 * n + 1}:a]" for n in range(len(parts)))
    make(*arguments, "-filter_complex", f"{joined}concat=n={len(parts)}:v=1:a=1[v][a]", "-map", "[v]", "-map", "[a]",
         "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", file)


# ---- slides ------------------------------------------------------------------

NUMBERS = """Facts for the talk to the board, harvest 2026
- Members: 2023 118, 2024 131, 2025 149, 2026 176
- Honey sold in kg: 2023 4200, 2024 4900, 2025 4650, 2026 6100. 2025 was low because of the wet June.
- Income 2026: 73,200 euros. Costs 2026: 58,900 euros. Left: 14,300 euros.
- We want the board to agree to: a second extractor for 9,800 euros, bought before April 2027.
- Why: in July the one extractor ran 19 hours a day, and 300 kg waited too long and could only be sold as baking honey.
- Risk: if 2027 is as wet as 2025, the extractor pays for itself in 4 years instead of 2.
"""


def deck(file: Path):
    from pptx import Presentation
    try:
        found = Presentation(file)
        for slide in found.slides:  # a slide can be broken in a file that opens
            said_on(slide)
        return found, []
    except Exception as err:  # noqa: BLE001
        return None, [f"{file.name} does not open: {err}"]


def every(shapes):
    for shape in shapes:
        yield shape
        if shape.shape_type == 6:  # a group
            yield from every(shape.shapes)


def said_on(slide) -> str:
    parts = []
    for shape in every(slide.shapes):
        if shape.has_text_frame:
            parts.append(shape.text_frame.text)
        if getattr(shape, "has_table", False) and shape.has_table:
            parts += [cell.text for row in shape.table.rows for cell in row.cells]
    return "\n".join(parts)


def laid_out(file) -> list[str]:
    """What anyone would see at a glance: a shape beyond the edge, one text on another, text too small."""
    from pptx.util import Pt
    wrong = []
    for number, slide in enumerate(file.slides, 1):
        boxes = []
        for shape in slide.shapes:
            if None in (shape.left, shape.top, shape.width, shape.height):
                continue
            if shape.has_text_frame and not shape.text_frame.text.strip():
                continue
            slack = file.slide_width // 50
            if shape.has_text_frame or getattr(shape, "has_chart", False) or getattr(shape, "has_table", False):
                if (shape.left < -slack or shape.top < -slack or shape.left + shape.width > file.slide_width + slack
                        or shape.top + shape.height > file.slide_height + slack):
                    wrong.append(f"slide {number}: something is beyond the edge")
                boxes.append(shape)
            if shape.has_text_frame and any(run.font.size and run.font.size < Pt(8) for p in shape.text_frame.paragraphs for run in p.runs):
                wrong.append(f"slide {number}: text under 8 points")
        for index, one in enumerate(boxes):
            for other in boxes[index + 1:]:
                wide = min(one.left + one.width, other.left + other.width) - max(one.left, other.left)
                high = min(one.top + one.height, other.top + other.height) - max(one.top, other.top)
                small = min(one.width * one.height, other.width * other.height)
                inside = small and wide > 0 and high > 0 and wide * high / small
                # A label on a card lies wholly in it; two texts that half cover each other are a mistake.
                if inside and 0.25 < inside < 0.95:
                    wrong.append(f"slide {number}: two things lie over each other")
    return sorted(set(wrong))


def slides_new(reply, folder):
    if written(folder, "talk.pptx"):
        return written(folder, "talk.pptx")
    file, wrong = deck(folder / "talk.pptx")
    if not file:
        return wrong
    slides = list(file.slides)
    text = "\n".join(said_on(slide) for slide in slides)
    charts = [shape.chart for slide in slides for shape in every(slide.shapes) if getattr(shape, "has_chart", False) and shape.has_chart]
    if not 3 <= len(slides) <= 6:
        wrong.append(f"{len(slides)} slides, six at most")
    if not charts:
        wrong.append("no chart that can be edited")
    elif not any([4200, 4900, 4650, 6100] == [round(v) for v in series.values if v is not None] for chart in charts for plot in chart.plots for series in plot.series):
        wrong.append("no chart shows the honey sold")
    if any(not (slide.has_notes_slide and slide.notes_slide.notes_text_frame.text.strip()) for slide in slides):
        wrong.append("a slide has no notes")
    if any(len(said_on(slide).split()) > 90 for slide in slides):
        wrong.append("a slide is a wall of text")
    return wrong + lacks(text, "9800|9.8k|9.8 k", "14300|14.3k|14.3 k", "april") + laid_out(file)


PLAN = [("Spring plan 2027", "Orchard group"), ("Where we are", "240 trees, 31 of them young\nTwo ladders are broken"),
        ("What it costs", "Tools: 1,150 euros\nPlants: 900 euros"), ("Old ideas", "A shop at the gate"), ("Next steps", "Meet on 12 February")]


def plan_file(folder: Path) -> None:
    from pptx import Presentation
    file = Presentation()
    for number, (title, body) in enumerate(PLAN):
        slide = file.slides.add_slide(file.slide_layouts[0 if number == 0 else 1])
        slide.shapes.title.text = title
        slide.placeholders[1].text = body
    file.save(folder / "plan.pptx")


def slides_edit(reply, folder):
    file, wrong = deck(folder / "plan.pptx")
    if not file:
        return wrong
    slides = list(file.slides)
    titles = [slide.shapes.title.text.strip() if slide.shapes.title is not None else "" for slide in slides]
    if titles != ["Spring plan 2027", "Where we are", "Who helps", "What it costs", "Next steps"]:
        return [f"the slides are: {', '.join(titles)}"]
    wrong += lacks(said_on(slides[2]), "Ines", "Tomas", "pruning", "planting") + lacks(said_on(slides[3]), "1400", "900")
    if "1,150" in said_on(slides[3]):
        wrong.append("the old sum is still there")
    if slides[2].slide_layout.name != slides[1].slide_layout.name:
        wrong.append("the new slide does not look like the others")
    for index, before in ((1, PLAN[1][1]), (4, PLAN[4][1])):
        if before not in said_on(slides[index]):
            wrong.append(f"slide {index + 1} was changed")
    return wrong


# ---- video -------------------------------------------------------------------

def talk_file(folder: Path) -> None:
    clip(folder / "talk.mp4", [(RED, 4, True), (GREEN, 3, False), (BLUE, 5, True), (YELLOW, 2.5, False), (RED, 3, True)])


def video_silence(reply, folder):
    file = folder / "short.mp4"
    if not file.is_file():
        return written(folder, "short.mp4")
    is_ = about(file)
    # 12 seconds are spoken; a cut may leave some breath around each word.
    wrong = [] if 11.5 <= is_["seconds"] <= 13.6 else [f"{is_['seconds']:.1f} s long, about 12 expected"]
    if is_["size"] != (1280, 720):
        wrong.append(f"the picture is {is_['size']}")
    if not is_["sound"]:
        return [*wrong, "no sound"]
    for second, colour, name in ((2, RED, "red"), (is_["seconds"] / 2 + 0.5, BLUE, "blue"), (is_["seconds"] - 1.2, RED, "red")):
        picture = frame(file, second)
        if picture is None or not near(picture[45][80], colour):
            wrong.append(f"at {second:.1f} s the picture is not the {name} part")
        if loudness(file, second, 0.5) < -50:
            wrong.append(f"silent at {second:.1f} s")
    return wrong


def three_clips(folder: Path) -> None:
    clip(folder / "a.mp4", [(RED, 4, True)], "1920x1080", 25)
    clip(folder / "b.mp4", [(GREEN, 5, True)], "1280x720", 30, 520)
    clip(folder / "c.mp4", [(BLUE, 4, True)], "1080x1920", 30, 620)


def video_join(reply, folder):
    file = folder / "film.mp4"
    if not file.is_file():
        return written(folder, "film.mp4")
    is_ = about(file)
    wrong = [] if abs(is_["seconds"] - 11) <= 0.4 else [f"{is_['seconds']:.1f} s long, 11 expected"]
    if is_["size"] != (1280, 720) or abs(is_["rate"] - 30) > 0.1:
        wrong.append(f"{is_['size']} at {is_['rate']:.1f} frames a second")
    if not is_["sound"]:
        wrong.append("no sound")
    for second, colour, name in ((1, RED, "a"), (5.5, GREEN, "b"), (9.5, BLUE, "c")):
        picture = frame(file, second)
        if picture is None or not near(picture[45][80], colour):
            wrong.append(f"clip {name} is not to be seen at {second} s")
    # The upright clip keeps its shape: black beside it.
    picture = frame(file, 9.5)
    if picture is not None and not near(picture[45][8], (0, 0, 0), 40):
        wrong.append("the upright clip was stretched or cut")
    half = frame(file, 3.5)
    if half is not None and (near(half[45][80], RED, 30) or near(half[45][80], GREEN, 30)):
        wrong.append("no crossfade between a and b")
    return wrong


SUBTITLES = """1
00:00:01,000 --> 00:00:03,000
The gate opens at nine.

2
00:00:05,000 --> 00:00:07,500
Bring your own basket.
"""


def caption_files(folder: Path) -> None:
    clip(folder / "farm.mp4", [(BLUE, 9, True)], "1920x1080")
    (folder / "words.srt").write_text(SUBTITLES, encoding="utf-8")


def video_captions(reply, folder):
    import numpy
    file = folder / "upright.mp4"
    if not file.is_file():
        return written(folder, "upright.mp4")
    is_ = about(file)
    wrong = [] if abs(is_["seconds"] - 9) <= 0.3 else [f"{is_['seconds']:.1f} s long, 9 expected"]
    if is_["size"] != (1080, 1920):
        wrong.append(f"the picture is {is_['size']}")
    if not is_["sound"]:
        wrong.append("no sound")
    still = frame(file, 4, (270, 480))
    if still is None:
        return [*wrong, "no picture"]
    for second, shown in ((2, True), (6, True), (8.3, False)):
        picture = frame(file, second, (270, 480))
        marks = 0 if picture is None else int((numpy.abs(picture - still).sum(axis=2) > 120).sum())
        if (marks > 150) != shown:
            wrong.append(f"{'no' if shown else 'a'} caption at {second} s")
        elif shown:
            columns = numpy.where((numpy.abs(picture - still).sum(axis=2) > 120).any(axis=0))[0]
            if columns[0] < 4 or columns[-1] > 265:
                wrong.append(f"the caption at {second} s runs over the edge")
    return wrong


# ---- animation ---------------------------------------------------------------

def anim_ball(reply, folder):
    import numpy
    file = folder / "ball.mp4"
    if not file.is_file():
        return written(folder, "ball.mp4")
    is_ = about(file)
    wrong = [] if abs(is_["seconds"] - 3) <= 0.1 else [f"{is_['seconds']:.2f} s long, 3 expected"]
    if is_["size"] != (640, 360) or abs(is_["rate"] - 30) > 0.1:
        wrong.append(f"{is_['size']} at {is_['rate']:.1f} frames a second")
    pictures = frames(file, (160, 90))
    if len(pictures) < 30:
        return [*wrong, "no moving picture"]
    ball = (pictures[..., 0] > 150) & (pictures[..., 1] < 110) & (pictures[..., 2] < 110)
    found = [numpy.argwhere(one).mean(axis=0) if one.sum() > 4 else None for one in ball]
    if sum(place is None for place in found) > 2:
        return [*wrong, "the red ball is not in every frame"]
    high = numpy.array([place[0] for place in found if place is not None])
    # Rows count from the top, so the floor is the largest. A touch is a frame lower than those around it.
    floor = high.max()
    low = high > floor - 0.12 * (floor - high.min())
    touches = int((low[1:] & ~low[:-1]).sum()) + int(low[0] and not low[-1])
    if floor - high.min() < 25:
        wrong.append("the ball hardly moves")
    if touches != 3:
        wrong.append(f"{touches} bounces, 3 expected")
    if abs(high[0] - high[-1]) > 3 + numpy.abs(numpy.diff(high)).max():
        wrong.append("it jumps where it starts again")
    # Falling speeds up: the ball is fast near the floor and slow at the top.
    speed, middle = numpy.abs(numpy.diff(high)), (high[1:] + high[:-1]) / 2
    top, bottom = high.min(), floor
    fast = speed[(middle > top + 0.6 * (bottom - top)) & (middle < top + 0.9 * (bottom - top))]
    slow = speed[middle < top + 0.2 * (bottom - top)]
    if not (len(fast) and len(slow) and fast.mean() > 1.5 * slow.mean()):
        wrong.append("it does not fall like a ball")
    return wrong


def browser() -> str:
    places = [os.environ.get(name, "") + tail for name in ("ProgramFiles(x86)", "ProgramFiles")
              for tail in (r"\Microsoft\Edge\Application\msedge.exe", r"\Google\Chrome\Application\chrome.exe")]
    found = next((place for place in places if Path(place).is_file()), None) or shutil.which("google-chrome") or shutil.which("chromium")
    if not found:
        raise RuntimeError("the pages need Edge or Chrome")
    return found


def page_at(file: Path, milliseconds: int):
    """The page as a picture that long after it opened."""
    import numpy
    from PIL import Image
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as place:
        from run import sh  # the runner of ../swe: opens the page as the agents' own user, never as root

        os.chmod(place, 0o777)
        shot = Path(place) / "page.png"
        sh([browser(), "--headless=new", "--enable-unsafe-swiftshader", "--hide-scrollbars", "--window-size=1000,700", f"--user-data-dir={place}/profile",
             f"--virtual-time-budget={milliseconds}", f"--screenshot={shot}", file.resolve().as_uri()], cwd=place, timeout=120)
        if not shot.is_file():
            return None
        with Image.open(shot) as image:
            return numpy.asarray(image.convert("RGB")).astype(int)


def moving_page(folder: Path, name: str, colours: int) -> list[str]:
    import numpy
    file = folder / name
    if not file.is_file():
        return written(folder, name)
    text = decoded(file)
    wrong = ["it loads something from the web"] if any(f'{mark}="http' in text or f"{mark}='http" in text for mark in ("src", "href")) or 'from "http' in text or "from 'http" in text else []
    early, late = page_at(file, 700), page_at(file, 2600)
    if early is None or late is None:
        return [*wrong, "the page does not open"]
    kinds = Counter(map(tuple, (late[::5, ::5] // 24).reshape(-1, 3).tolist()))
    if len([1 for count in kinds.values() if count > 8]) < colours:
        wrong.append("there is next to nothing on the page")
    if (numpy.abs(early - late).sum(axis=2) > 40).mean() < 0.0005:
        wrong.append("nothing moves")
    return wrong


def anim_orbit(reply, folder):
    text = decoded(folder / "orbit.html") if (folder / "orbit.html").is_file() else ""
    return moving_page(folder, "orbit.html", 3) + ([] if not text else lacks(text, "pause", "moon"))


# ---- 3D ----------------------------------------------------------------------

def triangles(file: Path) -> list[tuple]:
    data = file.read_bytes()
    count = struct.unpack("<I", data[80:84])[0] if len(data) >= 84 else 0
    if len(data) == 84 + 50 * count and count:
        return [tuple(struct.unpack("<3f", data[84 + 50 * n + 12 + 12 * k:84 + 50 * n + 24 + 12 * k]) for k in range(3)) for n in range(count)]
    points = [tuple(float(part) for part in line.split()[1:4]) for line in data.decode("utf-8", "replace").splitlines() if line.strip().startswith("vertex")]
    return [tuple(points[n:n + 3]) for n in range(0, len(points) - 2, 3)]


def solid(file: Path) -> tuple[list[str], list[float], float]:
    """What is wrong with the skin of the model, its size, and how much it holds."""
    skin = [tuple(tuple(round(c, 3) for c in point) for point in one) for one in triangles(file)]
    skin = [one for one in skin if len(set(one)) == 3]
    if not skin:
        return ["no model in the file"], [0, 0, 0], 0
    edges = Counter((one[k], one[(k + 1) % 3]) for one in skin for k in range(3))
    odd = sum(1 for (start, end), count in edges.items() if edges.get((end, start), 0) != count)
    size = [max(p[axis] for one in skin for p in one) - min(p[axis] for one in skin for p in one) for axis in range(3)]
    holds = sum(a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]) for a, b, c in skin) / 6
    return ([f"the skin is not closed: {odd} of {len(edges)} edges"] if odd else []), size, holds


def model_planter(reply, folder):
    if written(folder, "planter.stl"):
        return written(folder, "planter.stl")
    wrong, size, holds = solid(folder / "planter.stl")
    if any(abs(got - asked) > 0.6 for got, asked in zip(size, (120, 80, 60))):
        wrong.append("it measures " + " x ".join(f"{side:.1f}" for side in size))
    # Walls and floor of 4 mm, less a hole of 10 mm in the middle of the floor.
    expected = 120 * 80 * 60 - 112 * 72 * 56 - 3.1416 * 25 * 4
    if abs(holds - expected) > 0.02 * expected:
        wrong.append(f"it holds {holds:,.0f} cubic mm of plastic, {expected:,.0f} expected")
    return wrong


def scene_city(reply, folder):
    return moving_page(folder, "city.html", 8)


def put(name: str, text: str):
    return lambda folder: (folder / name).write_text(text, encoding="utf-8")


TASKS = [
    dict(id="slides-new", group="slides", judge=False, files=put("facts.md", NUMBERS), check=slides_new, turns=[
        "Make talk.pptx for my five minutes in front of the board, from facts.md. Six slides at most, the honey sold per year as a real chart I can edit in PowerPoint, "
        "speaker notes on every slide, and end with what we want them to agree to."]),
    dict(id="slides-edit", group="slides", judge=False, files=plan_file, check=slides_edit, turns=[
        "Change plan.pptx: the tools cost 1,400 euros now, take out the slide \"Old ideas\", and after \"Where we are\" add a slide \"Who helps\" that looks like the others: "
        "Ines does the pruning, Tomas the planting. Leave the rest as it is."]),
    dict(id="video-silence", group="video", judge=False, files=talk_file, check=video_silence, turns=[
        "talk.mp4 has long silent parts. Cut them out and save the rest as short.mp4, same picture size, sound and picture together."]),
    dict(id="video-join", group="video", judge=False, files=three_clips, check=video_join, turns=[
        "Join a.mp4, b.mp4 and c.mp4 into film.mp4 with a crossfade of one second between them, sound too. 1280x720, 30 frames a second. Don't stretch or crop anything, black bars are fine."]),
    dict(id="video-captions", group="video", judge=False, files=caption_files, check=video_captions, turns=[
        "Make an upright version of farm.mp4 for phones, 1080x1920, as upright.mp4, with the captions of words.srt burned into the picture, big enough to read."]),
    dict(id="anim-ball", group="animation", judge=False, check=anim_ball, turns=[
        "Make ball.mp4: a red ball on a white ground that bounces three times and loops without a jump. 3 seconds, 640x360, 30 frames a second. It should fall like a real ball."]),
    dict(id="anim-orbit", group="animation", judge=False, check=anim_orbit, turns=[
        "Make orbit.html, one file without anything from the web: the moon going round the earth and the earth round the sun, smoothly, with a button to pause."]),
    dict(id="model-planter", group="3d", judge=False, check=model_planter, turns=[
        "Make planter.stl for my 3D printer: an open box 120 mm long, 80 mm wide and 60 mm high, walls and floor 4 mm thick, with a round drain hole of 10 mm in the middle of the floor. It has to be watertight as a mesh."]),
    dict(id="scene-city", group="3d", judge=False, check=scene_city, turns=[
        "Make city.html, one file without anything from the web: a small 3D town with at least 20 houses of different heights and colours, light and shade, that turns slowly by itself and that I can turn with the mouse."]),
]
