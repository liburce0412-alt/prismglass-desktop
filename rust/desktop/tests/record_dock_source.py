"""Record 2.0.1's actual Lua Dock math, with synthetic meters, NOT native Rainmeter."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
TESTS = Path(__file__).resolve().parent
REV = "a299711d7e63a6f1386369b953f775635053fead"
WRAPPER = """unpack = unpack or table.unpack
local cfg={Fixture=arg[1],ProductionScript=arg[2],Cases=arg[3]}
SKIN={GetVariable=function(_,k) return cfg[k] end}
dofile(arg[4]); Initialize()
"""


def output(runner):
    with tempfile.TemporaryDirectory() as folder:
        tmp=Path(folder)
        source=tmp/"Dock.lua"; script=tmp/"run.lua"
        source.write_bytes(subprocess.check_output(["git","show",REV+":rainmeter/PrismGlass/@Resources/Dock.lua"],cwd=ROOT))
        script.write_text(WRAPPER,encoding="utf-8")
        subprocess.run([runner,str(script),str(tmp)+"/",str(source),str(TESTS/"dock-cases.tsv"),str(TESTS/"record-dock.lua")],
                       check=True,cwd=tmp)
        text=(tmp/"legacy-dock.tsv").read_text()
        if not text.endswith("DONE\n"):
            raise ValueError(text.splitlines()[-1])
        return text


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lua",default=shutil.which("lua") or shutil.which("texlua"))
    parser.add_argument("--write",action="store_true",help="regenerate the checked-in source fixture; default checks it")
    args=parser.parse_args()
    if not args.lua: parser.error("supply --lua PATH")
    fixture=TESTS/"release-2.0.1-dock-source.tsv"
    text=output(args.lua)
    if args.write:
        fixture.write_bytes(text.encode())
    elif fixture.read_text()!=text:
        raise SystemExit("2.0.1 source differs from recorded Dock fixture")
    print(f"{len(text.splitlines())-1} Dock slots from 2.0.1 Lua source (synthetic meter host)")
