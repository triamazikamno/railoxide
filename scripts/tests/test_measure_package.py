"""Measure delivered application files separately from their containers."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

with patch.object(sys, 'path', [str(Path(__file__).parent), *sys.path]):
    from test_build_records import MAC, SCRIPTS, WINDOWS, record
    from test_extension_packaging import load_script, write_zip


measure = load_script('measure_package')


class PackageMeasurementTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        extension = self.root / 'extension.zip'
        write_zip(extension)
        self.wallet = b'wallet' + extension.read_bytes() + b'end'

    def compare(self, first, second, scope):
        paths = []
        for name, value in [('first', first), ('second', second)]:
            path = self.root / f'{name}.json'
            path.write_text(json.dumps(value))
            paths.append(path)
        result = subprocess.run([sys.executable, SCRIPTS / 'compare-builds', '--scope', scope, *paths],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 1, result.stderr + result.stdout)
        return json.loads(result.stdout)['layers']

    def windows(self, comment=b'', resource=b'icon', mode=0o755):
        package = self.root / 'release.zip'
        with zipfile.ZipFile(package, 'w') as bundle:
            bundle.comment = comment
            wallet = zipfile.ZipInfo('RailOxide/wallet.exe')
            wallet.external_attr = (stat.S_IFREG | mode) << 16
            bundle.writestr(wallet, self.wallet)
            bundle.writestr('RailOxide/icon.ico', resource)
        build = record(comment.decode() or 'first')
        build['outputs'] = measure.measure_package(package, build['inputs'])
        return build

    def test_remeasurement_keeps_producer_and_checks_compression_evidence(self):
        packager = load_script('package-browser-extension')
        collector = load_script('collect_build')
        stage = self.root / 'target/browser-extension'
        stage.mkdir(parents=True)
        with zipfile.ZipFile(self.root / 'extension.zip') as archive:
            archive.extractall(stage)
        (self.root / 'Cargo.lock').write_bytes(b'lock')
        tools = record('1')['inputs']
        env = dict(RAILOXIDE_BUILD_INPUTS='snapshot', CARGO_HOME=str(self.root / 'cargo'))
        with patch.dict(os.environ, env, clear=True), patch.object(sys, 'path', [str(SCRIPTS), *sys.path]):
            previous = Path.cwd()
            self.addCleanup(os.chdir, previous)
            os.chdir(self.root)
            with patch.object(packager.zlib, 'ZLIB_RUNTIME_VERSION', '1.2.13'):
                archive = packager.write_archive(stage, stage.iterdir(),
                                                 ['build', '--target', 'wasm32-unknown-unknown', '--release'])
            binary = Path('target') / WINDOWS / 'release/wallet.exe'
            binary.parent.mkdir(parents=True)
            self.wallet = b'wallet' + env['CARGO_HOME'].encode('utf-16le') + archive.read_bytes()
            binary.write_bytes(self.wallet)
            self.windows()
            with patch.object(collector, 'command', side_effect=[tools['commit'], '1798309628']):
                Path('snapshot').write_text(json.dumps(collector.start()))
            with patch.object(collector, 'windows_tools', return_value=tools['platform']), \
                    patch.object(collector, 'command', side_effect=[tools['rustc'], tools['cargo'], '0.2.127']):
                snapshot = collector.capture(WINDOWS, ['build', '--release', '--features', 'hardware'])
            self.assertEqual(snapshot['build']['scans']['wallet.exe']['cargoHome'], 1)
            self.assertNotIn(str(self.root), json.dumps(snapshot))
            with patch.object(collector, 'command', return_value=tools['commit']) as git:
                def finish():
                    return collector.finish(snapshot, self.root / 'release.zip', None)

                first = finish()
                self.assertEqual(first['inputs']['zlibRuntime'], '1.2.13')
                os.environ['GITHUB_ACTIONS'] = 'true'
                self.assertEqual(first['build']['producer'], finish()['build']['producer'])
                git.return_value = 'b' * 40
                with self.assertRaisesRegex(ValueError, 'source commit'):
                    finish()
                git.return_value = tools['commit']
                self.wallet = b'wallet' + (self.root / 'extension.zip').read_bytes()
                self.windows()
                with self.assertRaisesRegex(ValueError, 'delivered extension'):
                    finish()

    def test_macos_scans_the_shader_source_embedded_by_runtime_shaders(self):
        collector = load_script('collect_build')
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(self.root)
        with zipfile.ZipFile('extension.zip') as archive:
            archive.extractall('target/browser-extension')
        output = Path('target/release/build/gpui_platform_apple/fixture/out')
        output.mkdir(parents=True)
        source = b'// generated from ' + os.fsencode(Path.cwd()) + b'/scene.h\n'
        (output / 'stitched_shaders.metal').write_bytes(source)
        Path('target/release/wallet').write_bytes(self.wallet + source)
        with patch.dict(os.environ, CARGO_HOME=str(self.root / 'cargo')):
            scans = collector.scan_outputs(MAC)
        shader = scans['stitched_shaders.metal']
        self.assertEqual(shader['sha256'], hashlib.sha256(source).hexdigest())
        self.assertEqual(shader['checkout'], 1)

    def test_reports_both_archives_recovered_without_a_reference_zip(self):
        first = self.windows()
        archive = self.root / 'extension.zip'
        expected = [hashlib.sha256(archive.read_bytes()).hexdigest()]
        write_zip(archive, content=b'second')
        self.wallet = b'wallet' + archive.read_bytes()
        expected.append(hashlib.sha256(archive.read_bytes()).hexdigest())
        archive.unlink()
        layers = self.compare(first, self.windows(b'second'), 'extension')
        self.assertEqual(layers['extension']['sha256'], expected)
        self.assertEqual(layers['extension']['status'], 'mismatch')

    def test_windows_separates_zip_comment_resource_and_executable_mode(self):
        first = self.windows()
        self.assertEqual(first['outputs']['executableSha256'], hashlib.sha256(self.wallet).hexdigest())
        layers = self.compare(first, self.windows(b'second'), 'package')
        self.assertEqual(layers['package']['status'], 'mismatch')
        for layer in ('executable', 'extension', 'inventory'):
            self.assertEqual(layers[layer]['status'], 'match')
        for path, change in [('icon.ico', {'resource': b'replaced'}), ('wallet.exe', {'mode': 0o644})]:
            with self.subTest(path=path):
                layers = self.compare(first, self.windows(b'second', **change), 'inventory')
                self.assertEqual(layers['inventory']['status'], 'mismatch')
                self.assertEqual(list(layers['inventory']['entries']), ['RailOxide/' + path])

    def test_release_binding_and_independent_remeasurement(self):
        release = self.windows()
        package = (self.root / 'release.zip').rename(self.root / 'RailOxide-v1.0.0-windows-x64.zip')
        release['outputs']['packageName'] = package.name
        release['build']['tag'] = 'v1.0.0'
        path = self.root / 'RailOxide-v1.0.0-windows-build-provenance.json'

        def verify(*options, commit=release['inputs']['commit'], target='windows'):
            path.write_text(json.dumps(release))
            return subprocess.run([sys.executable, SCRIPTS / 'verify_build_record.py', '--tag', 'v1.0.0',
                                   '--commit', commit, '--target', target, *options, path, package],
                                  capture_output=True, text=True)

        for options in [(), ('--binding-only',)]:
            result = verify(*options)
            self.assertEqual(result.returncode, 0, result.stderr)
        with patch.dict(release['build'], tag='v2.0.0'):
            self.assertNotEqual(verify('--binding-only').returncode, 0)
        self.assertNotEqual(verify('--binding-only', commit='b' * 40).returncode, 0)
        self.assertNotEqual(verify('--binding-only', target='macos').returncode, 0)
        with patch.dict(release['outputs'], extensionSha256='f' * 64):
            self.assertNotEqual(verify().returncode, 0)
        package.write_bytes(package.read_bytes() + b'changed')
        self.assertNotEqual(verify('--binding-only').returncode, 0)

    def flatpak(self, run, devices):
        app = self.root / run
        binary = app / 'files/bin' / measure.FLATPAK_ID
        binary.parent.mkdir(parents=True)
        binary.write_bytes(self.wallet)
        binary.chmod(0o755)
        (app / 'export').mkdir()
        (app / 'metadata').write_text(
            f'[Application]\nname={measure.FLATPAK_ID}\nruntime=org.freedesktop.Platform/x86_64/25.08\n'
            f'sdk=org.freedesktop.Sdk/x86_64/25.08\ncommand={measure.FLATPAK_ID}\n\n[Context]\ndevices={devices}\n')
        repo = self.root / 'repo'
        package = self.root / f'{run}.flatpak'
        subprocess.run(['flatpak', 'build-export', '--arch=x86_64', repo, app, 'stable'],
                       check=True, stdout=subprocess.DEVNULL)
        subprocess.run(['flatpak', 'build-bundle', '--arch=x86_64', repo, package, measure.FLATPAK_ID, 'stable'],
                       check=True)
        build = record(run, 'x86_64-unknown-linux-gnu')
        build['outputs'] = measure.measure_package(package, build['inputs'])
        return build

    @unittest.skipUnless(shutil.which('ostree') and shutil.which('flatpak'), 'needs ostree and flatpak')
    def test_flatpak_reads_permissions_and_ref_from_each_bundle(self):
        layers = self.compare(self.flatpak('first', 'dri;usb;'), self.flatpak('second', 'dri;'), 'inventory')
        self.assertEqual(layers['executable']['status'], 'match')
        self.assertEqual(layers['inventory']['status'], 'mismatch')
        self.assertIn('usb', layers['inventory']['permissions'][0])
        self.assertNotIn('usb', layers['inventory']['permissions'][1])
        wrong_variant = record('third', 'x86_64-unknown-linux-gnu', hardware=False)
        with self.assertRaises(subprocess.CalledProcessError):
            measure.measure_package(self.root / 'second.flatpak', wrong_variant['inputs'])
