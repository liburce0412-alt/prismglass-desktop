"""Export a validated, relocatable desktop preview (never the build tree)."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED


def export(root: Path, destination: Path):
    launcher = 'prismglass-desktop-launcher.exe'
    payload = {'prismglass-desktop.exe', 'THIRD-PARTY.txt', 'LICENSE.txt'}
    seed = (root / 'seed.json').read_bytes()
    manifest = json.loads(seed)
    release = manifest['release']
    if (manifest['schema'] != 1 or release['product'] != 'prismglass-desktop'
            or not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', release['version'])
            or not re.fullmatch(r'[0-9a-f]{16}', release['build'])):
        raise ValueError('Invalid desktop release identity')
    if len(manifest['files']) != len(payload) or {f['path'] for f in manifest['files']} != payload:
        raise ValueError('Unexpected desktop release file list')
    version = 'versions/' + release['version'] + '-' + release['build'] + '/'
    if (root / (version + 'manifest.json')).read_bytes() != seed:
        raise ValueError('Seed and version manifest differ')
    names = [launcher, 'PrismGlass.ico', 'seed.json', version + 'manifest.json']
    for entry in manifest['files']:
        rel = version + entry['path']
        file = root / rel
        if file.stat().st_size != entry['size'] or hashlib.sha256(file.read_bytes()).hexdigest() != entry['sha256']:
            raise ValueError('Payload differs from manifest: ' + entry['path'])
        names.append(rel)
    destination.parent.mkdir(parents=True, exist_ok=True)
    # An interrupted or rejected export must never replace an earlier candidate.
    with tempfile.TemporaryDirectory(dir=destination.parent) as scratch:
        staging = Path(scratch) / 'portable.zip'
        with ZipFile(staging, 'x', compression=ZIP_DEFLATED) as out:
            for name in names:
                out.write(root / name, name)
        with ZipFile(staging) as check:
            if check.testzip() is not None:
                raise ValueError('Portable ZIP failed integrity check')
            if check.read('seed.json') != seed or check.read(version + 'manifest.json') != seed:
                raise ValueError('Release manifest changed during export')
            for entry in manifest['files']:
                with check.open(version + entry['path']) as stream:
                    digest = hashlib.sha256()
                    size = 0
                    for chunk in iter(lambda: stream.read(1024 * 1024), b''):
                        size += len(chunk)
                        digest.update(chunk)
                if size != entry['size'] or digest.hexdigest() != entry['sha256']:
                    raise ValueError('Archived payload differs from manifest: ' + entry['path'])
        # Both paths share a volume. Atomically fail if a previous candidate exists.
        os.link(staging, destination)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bundle', type=Path, help='Build-Products.ps1 -PortableDesktop version/build directory')
    parser.add_argument('destination', type=Path, help='new .zip path; an existing file is never overwritten')
    args = parser.parse_args()
    export(args.bundle, args.destination)
