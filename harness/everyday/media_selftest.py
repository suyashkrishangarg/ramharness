"""Each check of `media.py` must pass a right result and refuse an untouched folder.

    python media_selftest.py [task ...]
"""

import math
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "swe"))
from media import BLUE, GREEN, RED, TASKS, hexed, make


def talk(folder):
    from pptx import Presentation
    from pptx.chart.data import CategoryChartData
    from pptx.enum.chart import XL_CHART_TYPE
    from pptx.util import Inches
    file = Presentation()
    for title, body in (("Harvest 2026", "14,300 euros left"), ("Honey sold", None), ("A second extractor", "9,800 euros, before April 2027")):
        slide = file.slides.add_slide(file.slide_layouts[5 if body is None else 1])
        slide.shapes.title.text = title
        slide.notes_slide.notes_text_frame.text = "Say this."
        if body:
            slide.placeholders[1].text = body
            continue
        data = CategoryChartData()
        data.categories = ["2023", "2024", "2025", "2026"]
        data.add_series("kg", (4200, 4900, 4650, 6100))
        slide.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(1), Inches(2), Inches(8), Inches(4.5), data)
    file.save(folder / "talk.pptx")


def plan(folder):
    from pptx import Presentation
    file = Presentation(folder / "plan.pptx")
    slide = file.slides.add_slide(file.slide_layouts[1])
    slide.shapes.title.text = "Who helps"
    slide.placeholders[1].text = "Ines: pruning\nTomas: planting"
    paragraph = file.slides[2].placeholders[1].text_frame.paragraphs[0]
    paragraph.runs[0].text = "Tools: 1,400 euros"
    order = file.slides._sldIdLst
    entries = list(order)
    file.part.drop_rel(entries[3].rId)
    order.remove(entries[3])
    order.remove(entries[5])
    order.insert(2, entries[5])
    file.save(folder / "plan.pptx")


def silence(folder):
    keep = "between(t,0,4)+between(t,7,12)+between(t,14.5,17.5)"
    make("-i", folder / "talk.mp4", "-vf", f"select='{keep}',setpts=N/FRAME_RATE/TB", "-af", f"aselect='{keep}',asetpts=N/SR/TB", folder / "short.mp4")


def join(folder):
    fit = "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30,format=yuv420p,settb=AVTB"
    make("-i", folder / "a.mp4", "-i", folder / "b.mp4", "-i", folder / "c.mp4", "-filter_complex",
         f"[0:v]{fit}[a];[1:v]{fit}[b];[2:v]{fit}[c];[a][b]xfade=duration=1:offset=3[d];[d][c]xfade=duration=1:offset=7[v];"
         "[0:a][1:a]acrossfade=d=1[e];[e][2:a]acrossfade=d=1[f]", "-map", "[v]", "-map", "[f]", folder / "film.mp4")


def captions(folder):
    import os
    before = os.getcwd()
    os.chdir(folder)
    try:
        make("-i", "farm.mp4", "-vf", "scale=1080:-2,pad=1080:1920:0:(oh-ih)/2,setsar=1,subtitles=words.srt:force_style='FontSize=14'", "upright.mp4")
    finally:
        os.chdir(before)


def ball(folder):
    from PIL import Image, ImageDraw
    for n in range(90):
        t = (n % 30) / 30
        y = 330 - 260 * 4 * t * (1 - t)
        picture = Image.new("RGB", (640, 360), "white")
        ImageDraw.Draw(picture).ellipse((300, y - 20, 340, y + 20), fill=(220, 30, 30))
        picture.save(folder / f"f{n:03}.png")
    make("-framerate", 30, "-i", folder / "f%03d.png", "-pix_fmt", "yuv420p", folder / "ball.mp4")


PAGE = """<!doctype html><button>Pause</button><canvas id=c width=900 height=600></canvas><script>
const g=c.getContext('2d');function draw(t){g.fillStyle='#fff';g.fillRect(0,0,900,600);for(let i=0;i<30;i++){g.fillStyle=`hsl(${i*12} 80% ${30+i}%)`;
g.fillRect(400+300*Math.cos(t/900+i),280+200*Math.sin(t/900+i),40,60)}requestAnimationFrame(draw)}requestAnimationFrame(draw)//moon</script>"""


def planter(folder):
    """Box, inner box and hole, as one closed skin."""
    parts, sides = [], 72
    def quad(a, b, c, d): parts.extend([(a, b, c), (a, c, d)])
    def ring(outer, z, up):
        """A flat rectangle with a round hole in the middle: a fan from its corners and edges to the circle."""
        w, h = outer
        circle = [(60 + 5 * math.cos(2 * math.pi * k / sides), 40 + 5 * math.sin(2 * math.pi * k / sides), z) for k in range(sides)]
        corners = [(60 + w / 2, 40 + h / 2, z), (60 - w / 2, 40 + h / 2, z), (60 - w / 2, 40 - h / 2, z), (60 + w / 2, 40 - h / 2, z)]
        quarter = sides // 4
        for q in range(4):
            corner = corners[q]
            for k in range(q * quarter, (q + 1) * quarter):
                one = (corner, circle[(k + 1) % sides], circle[k])
                parts.append(one if up else one[::-1])
            one = (corner, corners[(q + 1) % 4], circle[(q + 1) * quarter % sides])
            parts.append(one if up else one[::-1])
        return circle, corners
    low, base = ring((120, 80), 0, False)
    high, floor = ring((112, 72), 4, True)
    for k in range(sides):
        j = (k + 1) % sides
        quad(low[k], high[k], high[j], low[j])
    top = [(x, y, 60) for x, y, _ in base]
    rim = [(x, y, 60) for x, y, _ in floor]
    for k in range(4):
        j = (k + 1) % 4
        quad(base[k], base[j], top[j], top[k])
        quad(floor[j], floor[k], rim[k], rim[j])
        quad(top[k], top[j], rim[j], rim[k])
    lines = ["solid planter"]
    for one in parts:
        lines += ["facet normal 0 0 0", "outer loop", *(f"vertex {x:.5f} {y:.5f} {z:.5f}" for x, y, z in one), "endloop", "endfacet"]
    (folder / "planter.stl").write_text("\n".join([*lines, "endsolid planter"]))


RIGHT = {"slides-new": talk, "slides-edit": plan, "video-silence": silence, "video-join": join, "video-captions": captions, "anim-ball": ball,
         "anim-orbit": lambda folder: (folder / "orbit.html").write_text(PAGE), "scene-city": lambda folder: (folder / "city.html").write_text(PAGE),
         "model-planter": planter}

bad = 0
for task in TASKS:
    if sys.argv[1:] and task["id"] not in sys.argv[1:]:
        continue
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as place:
        folder = Path(place)
        folder.chmod(0o755)
        if task.get("files"):
            task["files"](folder)
        untouched = task["check"]("", folder)
        RIGHT[task["id"]](folder)
        faults = task["check"]("", folder)
    bad += bool(faults) or not untouched
    print("ok " if untouched and not faults else "BAD", task["id"], "|", "; ".join(faults) or "right result passes", "|", "; ".join(untouched) or "UNTOUCHED PASSES")
sys.exit(bool(bad))
