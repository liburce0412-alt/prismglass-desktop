"""Run the exact shipped OCR helper on generated inputs, never desktop pixels.
Supply the project-pinned OCR models in --root/models, plus the project-pinned
OpenVINO/OpenCV/Pillow. CPU and NPU runs are always reported separately.
"""
import argparse
import hashlib
import json
from pathlib import Path
import sys

import cv2
import numpy as np
import openvino as ov
from PIL import Image, ImageDraw, ImageFont

PROJECT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(PROJECT / "tools/PrismNpu"))
from main import PrismNpu  # exact source embedded by rust/desktop/src/local_tools.rs


def checked(root):
    sums = {
        "ocr-det.onnx": "4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae",
        "ocr-rec.onnx": "5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5",
    }
    for name, expected in sums.items():
        got = hashlib.sha256((root / "models" / name).read_bytes()).hexdigest()
        if got != expected:
            raise ValueError("Unexpected model bytes: " + name)
    return sums


def run(root, device, font):
    sums = checked(root)
    engine = PrismNpu(root, device)
    face = ImageFont.truetype(font, 72) if font else ImageFont.load_default(size=72)
    cases = []
    # Different aspect ratios, padding axes, and off-centre source positions.
    for name, size, xy in [("wide", (1200, 230), (109, 63)), ("tall", (800, 1800), (117, 1130))]:
        image = Image.new("RGB", size, "white")
        draw = ImageDraw.Draw(image)
        draw.text(xy, "PRISMGLASS", font=face, fill="black")
        a,b,c,d = draw.textbbox(xy, "PRISMGLASS", font=face)
        out = engine.ocr(np.asarray(image))
        assert out["device"] == device and out["text"].strip().upper() == "PRISMGLASS", (name,out)
        assert len(out["lines"]) == 1, (name,out)
        points = np.array(out["lines"][0]["box"])
        assert points.shape == (4,2) and (points >= 0).all()
        assert (points[:,0] < size[0]).all() and (points[:,1] < size[1]).all()
        left,top = points.min(axis=0).tolist()
        right,bottom = points.max(axis=0).tolist()
        assert left < (a+c)/2 < right and top < (b+d)/2 < bottom, (name,points,(a,b,c,d))
        intersect = max(0,min(right,c)-max(left,a))*max(0,min(bottom,d)-max(top,b))
        covered = intersect / ((c-a)*(d-b))
        union = (right-left)*(bottom-top) + (c-a)*(d-b) - intersect
        iou = intersect / union if union else 0.
        # A box the size of the entire image also covers all ink; exclude it.
        assert covered >= .75 and iou >= .4, (name,covered,iou,points,(a,b,c,d))
        cases.append(dict(case=name, size=size, ink=[a,b,c,d], recognized=out["text"],
                          box=points.tolist(), inkCoverage=round(covered,3), boxIoU=round(iou,3)))
    colors = [(255,255,255), (0,0,0), (53,106,167)]
    for color in colors:
        blank = engine.ocr(np.full((190,680,3),color,dtype=np.uint8))
        assert blank["device"] == device and blank["lines"] == [] and blank["text"] == "", (color,blank)
    missing_npu = "not exercised"
    if "NPU" not in engine.core.available_devices:
        try:
            PrismNpu(root, "NPU")
        except RuntimeError as exc:
            assert "设备不可用" in str(exc)
            missing_npu = "explicit unavailable-device error (no silent CPU fallback)"
        else:
            raise AssertionError("Absent NPU advertised as selected")
    return dict(openvino=ov.__version__, opencv=cv2.__version__, font=face.getname(),
                device=device, absentNPU=missing_npu, images="Synthetic, generated in memory", models=sums, cases=cases,
                blank=dict(uniformRGB=colors, result="no text or boxes"), excluded="Windows selection/cancel, NPU if device is CPU, other layouts and real screen")


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root",type=Path,required=True)
    parser.add_argument("--device",choices=["CPU","NPU"],required=True)
    parser.add_argument("--font",help="Optional font file used solely on generated images")
    args=parser.parse_args()
    print(json.dumps(run(args.root,args.device,args.font),ensure_ascii=False,indent=2))
