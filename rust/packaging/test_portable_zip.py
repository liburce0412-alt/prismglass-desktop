import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile
from portable_zip import export


class PortableExport(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.zip = self.root / 'new.zip'
        self.version = 'versions/0.1.5-0123456789abcdef/'
        dest = self.root / self.version
        dest.mkdir(parents=True)
        self.names = ['prismglass-desktop.exe', 'THIRD-PARTY.txt', 'LICENSE.txt']
        self.manifest = dict(schema=1, release=dict(product='prismglass-desktop', version='0.1.5', build='0123456789abcdef'), files=[])
        for name in self.names:
            data = name.encode()
            (dest / name).write_bytes(data)
            self.manifest['files'].append(dict(path=name, size=len(data), sha256=hashlib.sha256(data).hexdigest()))
        self.set_manifest()
        for name in ['prismglass-desktop-launcher.exe', 'PrismGlass.ico', 'build-inputs.txt', 'active.json', 'personal-settings.json']:
            (self.root / name).write_bytes(name.encode())

    def set_manifest(self):
        for name in ['seed.json', self.version + 'manifest.json']:
            (self.root / name).write_text(json.dumps(self.manifest), encoding='utf8')

    def test_only_release_inputs_exported_and_previous_archive_protected(self):
        export(self.root, self.zip)
        with ZipFile(self.zip) as z:
            self.assertEqual(set(z.namelist()), {'seed.json', 'PrismGlass.ico', 'prismglass-desktop-launcher.exe',
                self.version + 'manifest.json', *(self.version + n for n in self.names)})
        with self.assertRaises(FileExistsError):
            export(self.root, self.zip)

    def test_same_length_corruption_fails_before_zip(self):
        (self.root / self.version / 'LICENSE.txt').write_bytes(b'X' * len('LICENSE.txt'))
        with self.assertRaisesRegex(ValueError, 'differs from manifest'):
            export(self.root, self.zip)
        self.assertFalse(self.zip.exists())

    def test_unexpected_path_and_identity_rejected(self):
        self.manifest['files'][0]['path'] = '../extra-file'
        self.set_manifest()
        with self.assertRaisesRegex(ValueError, 'file list'):
            export(self.root, self.zip)
        self.manifest['release']['version'] = '../../escape'
        self.set_manifest()
        with self.assertRaisesRegex(ValueError, 'identity'):
            export(self.root, self.zip)

    def test_change_during_zip_never_publishes(self):
        original = ZipFile.write
        def replace_then_write(archive, source, name):
            if name == self.version + 'LICENSE.txt':
                source.write_bytes(b'X' * len('LICENSE.txt'))
            return original(archive, source, name)
        with patch.object(ZipFile, 'write', replace_then_write):
            with self.assertRaisesRegex(ValueError, 'Archived payload differs'):
                export(self.root, self.zip)
        self.assertFalse(self.zip.exists())

    def test_mismatched_seed_fails_before_zip(self):
        (self.root / self.version / 'manifest.json').write_text('{}')
        with self.assertRaisesRegex(ValueError, 'manifest differ'):
            export(self.root, self.zip)
        self.assertFalse(self.zip.exists())


if __name__ == '__main__':
    unittest.main()
