"""Build the standalone, unsigned x64 desktop preview on a Linux GNU cross host.
No installer, registry writes, release upload or runtime/visual acceptance claims.
Usage: python3 -B rust/packaging/cross_portable.py /new/output/directory
Requires git, rustc, cargo, x86_64-pc-windows-gnu std and matching MinGW binutils.
"""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from zipfile import ZipFile

from portable_zip import export

ROOT = Path(__file__).resolve().parents[2]
TARGET = 'x86_64-pc-windows-gnu'
PREFIX = 'x86_64-w64-mingw32-'
PRODUCT = 'prismglass-desktop'
LICENSE = re.compile(r'^(licen[sc]e|copying|notice|copyright|unlicense)([.-]|$)', re.I)


def run(*args):
    return subprocess.check_output(args, text=True, cwd=ROOT).strip()


def notices(meta):
    pkgs = {p['id']: p for p in meta['packages']}
    edges = {n['id']: n['deps'] for n in meta['resolve']['nodes']}
    roots = [k for k, p in pkgs.items() if p['name'] in (PRODUCT, 'prismglass-launch') and not p['source']]
    assert len(roots) == 2
    pending, used = roots.copy(), set()
    while pending:
        key = pending.pop()
        if key not in used:
            used.add(key)
            pending.extend(d['pkg'] for d in edges[key] if any(kind['kind'] != 'dev' for kind in d['dep_kinds']))
    lines = ['PrismGlass desktop: Windows x64 cross-built preview.',
             'Weather: Microsoft MSN Weather (https://www.msn.cn/zh-cn/weather/forecast).']
    for path in [ROOT/'THIRD-PARTY-NOTICES.md', *sorted((ROOT/'licenses').glob('*.txt')),
                 ROOT/'integrations/Pegline/LICENSE', ROOT/'assets/Cursors/LICENSE.md', ROOT/'src/LiquidDesktop/app-center-pinyin-LICENSE.txt']:
        lines.extend([str(path.relative_to(ROOT)), path.read_text(encoding='utf-8-sig')])
    dependencies = []
    for p in sorted((pkgs[k] for k in used if pkgs[k]['source']), key=lambda p: (p['name'], p['version'])):
        base = Path(p['manifest_path']).parent
        paths = {path for path in base.iterdir() if path.is_file() and LICENSE.match(path.name)}
        if p.get('license_file'):
            paths.add(base / p['license_file'])
        lines.extend([f"{p['name']} {p['version']} · {p.get('license') or ''}", p.get('repository') or ''])
        for path in sorted(paths):
            lines.extend([path.name, path.read_text(encoding='utf-8-sig')])
        dependencies.append(f"{p['name']} {p['version']}")
    version = next(pkgs[k]['version'] for k in roots if pkgs[k]['name'] == PRODUCT)
    return version, '\n\n'.join(lines).encode(), dependencies


def build(dest):
    dest = dest.resolve()
    if dest.is_relative_to(ROOT):
        raise ValueError('Keep exported files outside the source checkout')
    if run('git', 'status', '--porcelain', '--untracked-files=all'):
        raise ValueError('Commit source changes before generating a revision-labeled candidate')
    commit = run('git', 'rev-parse', 'HEAD')
    meta = json.loads(run('cargo', 'metadata', '--locked', '--offline', '--format-version=1', '--filter-platform', TARGET))
    version, notice, dependencies = notices(meta)
    identity = {'schema': 1, 'method': 'Linux cross-build; not native installer or Windows runtime verification',
                'target': TARGET, 'git': commit, 'rustc': run('rustc', '-Vv'), 'linker': run(PREFIX+'gcc', '-dumpfullversion'),
                'notices_sha256': sha256(notice).hexdigest()}
    build_id = sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()[:16]
    release = {'product': PRODUCT, 'version': version, 'build': build_id}
    target = Path(meta['target_directory'])/TARGET/'release'
    subprocess.run(['cargo', 'build', '--release', '--locked', '--offline', '--target', TARGET,
                    '-p', PRODUCT, '-p', 'prismglass-launch', '--bin', PRODUCT, '--bin', PRODUCT+'-launcher'],
                   cwd=ROOT, check=True, env={**os.environ, 'PRISMGLASS_BUILD_ID': build_id})
    dest.mkdir(parents=True, exist_ok=True)
    archive = dest / f'PrismGlass-Desktop-{version}-{build_id}-x64.zip'
    with tempfile.TemporaryDirectory(dir=dest) as tmpdir:
        tmp = Path(tmpdir)
        payload = tmp/'versions'/f'{version}-{build_id}'
        payload.mkdir(parents=True)
        files, imports = [], {}
        for name, folder in [(PRODUCT+'.exe', payload), (PRODUCT+'-launcher.exe', tmp)]:
            path = target/name
            if 'pei-x86-64' not in run(PREFIX+'objdump', '-f', str(path)):
                raise ValueError('Not a Windows x86-64 executable: '+name)
            imports[name] = sorted(set(line.split(': ',1)[1].lower() for line in run(PREFIX+'objdump', '-p', str(path)).splitlines() if 'DLL Name: ' in line))
            shutil.copyfile(path, folder/name)
        shutil.copyfile(ROOT/'LICENSE', payload/'LICENSE.txt')
        (payload/'THIRD-PARTY.txt').write_bytes(notice)
        shutil.copyfile(ROOT/'assets/Brand/prismglass-icon-refined.ico', tmp/'PrismGlass.ico')
        for path in sorted(payload.iterdir()):
            data = path.read_bytes()
            files.append({'path': path.name, 'size': len(data), 'sha256': sha256(data).hexdigest()})
        manifest = json.dumps({'schema': 1, 'release': release, 'files': files}, indent=2).encode()
        (payload/'manifest.json').write_bytes(manifest)
        (tmp/'seed.json').write_bytes(manifest)
        export(tmp, archive)
    with ZipFile(archive) as validated:
        entries = {i.filename:sha256(validated.read(i)).hexdigest() for i in validated.infolist()}
    receipt = {**identity, 'release': release, 'archive': archive.name, 'archive_sha256': sha256(archive.read_bytes()).hexdigest(),
               'entries_sha256': entries, 'imports': imports, 'locked_dependencies': dependencies}
    with archive.with_suffix('.json').open('x', encoding='utf-8') as out:
        json.dump(receipt, out, indent=2, ensure_ascii=False)
    print(archive.name, receipt['archive_sha256'])


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    build(parser.parse_args().destination)
