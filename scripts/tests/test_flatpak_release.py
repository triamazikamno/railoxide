"""Verify the Flatpak build records that travel with signed releases."""

import json
from pathlib import Path
import shutil
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

with patch.object(sys, 'path', [str(Path(__file__).parent), *sys.path]):
    from test_build_records import COMMIT, SCRIPTS, record
    from test_extension_packaging import load_script, write_zip
    from test_release_assets import Keys, TAG, run


measure = load_script('measure_package')


@unittest.skipUnless(shutil.which('ostree') and shutil.which('flatpak'), 'needs ostree and flatpak')
class FlatpakReleaseTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = root = Path(temporary.name)
        keys = Keys(root)
        self.addCleanup(keys.close)
        self.home = keys.homes['release']
        listing = run('gpg', '--homedir', self.home, '--with-colons', '--fingerprint', cwd=root)
        self.key = next(line.split(':')[9] for line in listing.stdout.splitlines() if line.startswith('fpr:'))
        for sibling in ('rust-toolchain.yml', 'wasm-bindgen.yml', 'sccache.yml', 'cargo-sources.json'):
            (root / sibling).touch()
        (root / 'generator-metadata').write_text(
            f'flatpak_cargo_generator_commit={COMMIT}\nflatpak_cargo_generator_sha256={"b" * 64}\n')
        write_zip(root / 'extension.zip')

    def export(self, arch, hardware):
        directory = self.root / arch / ('hardware' if hardware else 'no-hardware')
        branch = 'stable' if hardware else 'stable-no-hardware'
        app = directory / 'app'
        binary = app / 'files/bin' / measure.FLATPAK_ID
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b'wallet' + (self.root / 'extension.zip').read_bytes())
        binary.chmod(0o755)
        (app / 'export').mkdir()
        (app / 'files/manifest.json').write_text('{}')
        (app / 'metadata').write_text(
            f'[Application]\nname={measure.FLATPAK_ID}\nruntime=org.freedesktop.Platform/{arch}/25.08\n'
            f'sdk=org.freedesktop.Sdk/{arch}/25.08\ncommand={measure.FLATPAK_ID}\n')
        run('flatpak', 'build-export', '--arch=' + arch, '--collection-id=' + measure.FLATPAK_ID,
            'repo', 'app', branch, cwd=directory)
        build = record('1', arch + '-unknown-linux-gnu', hardware)
        build['build']['tag'] = TAG
        build['outputs'] = measure.measure_flatpak_repo(directory / 'repo', build['inputs'])
        (directory / 'repo.build.json').write_text(json.dumps(build))
        return build

    def package(self, output, check=True):
        return run(SCRIPTS / 'package-wallet-flatpak-release', '--tag', TAG, '--input-dir', '.',
                   '--output-dir', output, '--cargo-sources', 'cargo-sources.json',
                   '--generator-metadata', 'generator-metadata', '--source-commit', COMMIT,
                   '--gpg-homedir', self.home, '--gpg-key-id', self.key, cwd=self.root, check=check)

    def test_signed_archive_binds_each_export_to_its_producer(self):
        producers = {}
        for arch in ('x86_64', 'aarch64'):
            producers[arch] = self.export(arch, True)
            producers[f'no-hardware-{arch}'] = self.export(arch, False)
        self.package('good')
        release = self.root / 'good/release'
        run('gpgv', '--keyring', self.root / 'release-public.gpg', 'SHA256SUMS.asc', 'SHA256SUMS', cwd=release)
        run('sha256sum', '-c', 'SHA256SUMS', cwd=release)
        name = f'RailOxide-{TAG}-build-provenance'
        bundles = {variant: f'RailOxide-{TAG}-{variant}.flatpak' for variant in producers}
        signed = [line.split()[1] for line in (release / 'SHA256SUMS').read_text().splitlines()]
        self.assertCountEqual(signed, [*bundles.values(), f'{name}.tar.gz'])
        with tarfile.open(release / f'{name}.tar.gz') as archive:
            for variant, bundle in bundles.items():
                build = json.load(archive.extractfile(f'{name}/flatpak-{variant}.json'))
                self.assertEqual(build['inputs'], producers[variant]['inputs'])
                self.assertEqual(build['build']['producer'], producers[variant]['build']['producer'])
                self.assertEqual(build['build']['signing'], 'signed')
                self.assertEqual(measure.measure_package(release / bundle, build['inputs']), build['outputs'])

        # The variants deliberately have identical app bytes and permissions.
        shutil.copyfile(self.root / 'x86_64/hardware/repo.build.json',
                        self.root / 'x86_64/no-hardware/repo.build.json')
        self.assertNotEqual(self.package('swapped', check=False).returncode, 0)
        self.assertFalse((self.root / 'swapped/release/SHA256SUMS.asc').exists())
