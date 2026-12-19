"""Measure the pinned 2.0.1 WebGL render against both D3D11 Dock renders."""

import hashlib
import json
import subprocess
import sys
from pathlib import Path


def pixels(path):
    return subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-frames:v", "1",
        "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
    ])


def measure(folder, case, theme, build):
    width, height = case["crop"][2:]
    x0 = case["plate"][0] - case["crop"][0]
    y0 = case["plate"][1] - case["crop"][1]
    w, h = case["plate"][2:]
    left = folder / f'legacy-{theme}-{case["name"]}'
    right = folder / f'{build}-{theme}-{case["name"]}'
    a, b = (pixels(p.with_suffix(".png")) for p in (left, right))
    a_mask, b_mask = (pixels(str(p) + "-layer.png")[3::4] for p in (left, right))
    assert len(a) == len(b) == width * height * 4
    errors = {"interior": [0, 0], "rim": [0, 0], "corners": [0, 0], "interiorGradient": [0, 0]}
    both, either = 0, 0
    alignment = []
    for i, (first, second) in enumerate(zip(a_mask, b_mask)):
        x, y = i % width, i // width
        solid_a, solid_b = first >= 128, second >= 128
        both += solid_a and solid_b
        either += solid_a or solid_b
        dx, dy = min(x-x0, x0+w-1-x), min(y-y0, y0+h-1-y)
        corner = -4 <= dx < 38 and -4 <= dy < 38
        interior = dx >= 22 and dy >= 22 and first >= 250
        if not (interior or corner or solid_a or solid_b):
            continue
        n = 4*i
        delta = sum(abs(a[n+c]-b[n+c]) for c in range(3))
        group = errors["interior" if interior else "rim"]
        group[0] += delta
        group[1] += 3
        if corner:
            errors["corners"][0] += delta
            errors["corners"][1] += 3
        if interior:
            for offset in (4, width*4):
                errors["interiorGradient"][0] += sum(abs((a[n+c]-a[n+c+offset])-(b[n+c]-b[n+c+offset])) for c in range(3))
                errors["interiorGradient"][1] += 3
            if x % 5 == 0 and y % 3 == 0:
                alignment.append(n)
    assert 0 < both <= either < width*height and all(count for _,count in errors.values())
    def shift_error(dx, dy):
        offset = 4*(dy*width+dx)
        return sum(abs(a[n+c]-b[n+c+offset]) for n in alignment for c in range(3))
    # This compares against *refracted legacy pixels*, including their deliberate displacement.
    shifts = [(shift_error(dx,dy), abs(dx)+abs(dy), dx,dy) for dx in range(-3,4) for dy in range(-3,4)]
    best_error, _, best_dx, best_dy = min(shifts)
    return {
        "coverageIoU": round(both/either, 6),
        "referencePixels": sum(v>=128 for v in a_mask),
        "rustPixels": sum(v>=128 for v in b_mask),
        "rgbMae": {key: round(total/count, 4) for key,(total,count) in errors.items()},
        "bestInteriorShiftPx": [best_dx,best_dy],
        "bestShiftSampleMae": round(best_error/(len(alignment)*3),4),
    }


if __name__ == "__main__":
    folder = Path(sys.argv[1]).resolve()
    fixture = json.loads((folder/"fixture.json").read_text(encoding="utf-8"))
    commit = subprocess.check_output(["git", "rev-parse", "a299711"], text=True).strip()
    result = {
        "referenceCommit": commit,
        "referenceBlob": subprocess.check_output(["git", "rev-parse", f"{commit}:src/LiquidDesktop/glass-renderer.js"], text=True).strip(),
        "referenceHostBlob": subprocess.check_output(["git", "rev-parse", f"{commit}:src/LiquidDesktop/LiquidDesktop.cs"], text=True).strip(),
        "baselineShaderSha256": hashlib.sha256((folder/"baseline-0.1.2.hlsl").read_bytes()).hexdigest(),
        "wallpaperSha256": hashlib.sha256((folder/"wallpaper.png").read_bytes()).hexdigest(),
        "limits": {"minimumCoverageIoU": 0.98, "maximumRgbMae": 1.5,
                   "maximumGradientMae": 2.5, "bestInteriorShiftPx": [0,0]},
        "metrics": {},
    }
    for case in fixture["cases"]:
        for theme in ("sky","astro"):
            key = case["name"] + "-" + theme
            result["metrics"][key] = {build: measure(folder,case,theme,build) for build in ("baseline","candidate")}
    (folder/"dock-optics.json").write_text(json.dumps(result, indent=2)+"\n", encoding="utf-8")
    for name, pair in result["metrics"].items():
        print(name, {key: (row["coverageIoU"],row["rgbMae"],row["bestInteriorShiftPx"]) for key,row in pair.items()})
    limits = result["limits"]
    for name, pair in result["metrics"].items():
        row = pair["candidate"]
        if (row["coverageIoU"] < limits["minimumCoverageIoU"]
                or row["bestInteriorShiftPx"] != limits["bestInteriorShiftPx"]
                or any(row["rgbMae"][zone] > limits["maximumRgbMae"] for zone in ("interior","rim","corners"))
                or row["rgbMae"]["interiorGradient"] > limits["maximumGradientMae"]):
            raise SystemExit("Dock pixels exceed the original-renderer tolerance: " + name)
