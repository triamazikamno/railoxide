"""Test Windows release packaging, the Scoop manifest and DLL imports."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile


ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / 'scripts/windows-packaging.py'
VERSION = '0.2.0-beta.10'
ZIP = f'RailOxide-v{VERSION}-windows-x64.zip'
DUMPBIN_OUTPUT = """\
Dump of file wallet.exe

File Type: EXECUTABLE IMAGE

  Image has the following dependencies:

    KERNEL32.dll
    api-ms-win-core-winrt-error-l1-1-0.dll

  Image has the following delay load dependencies:

    API-MS-WIN-CORE-UNLISTED-L1-1-0.dll

  Summary

        1000 .data
"""


def load_helper():
    spec = importlib.util.spec_from_file_location('windows_packaging', HELPER)
    module = importlib.util.module_from_spec(spec)
    with patch.object(sys, 'path', [str(HELPER.parent), *sys.path]):
        spec.loader.exec_module(module)
    return module


class WindowsPackagingTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def render(self, checksums):
        path = self.root / 'SHA256SUMS'
        path.write_text(checksums)
        output = self.root / 'out/railoxide.json'
        result = subprocess.run(
            [sys.executable, HELPER, 'render-manifest',
             '--version', VERSION, '--checksums', path, '--output', output],
            capture_output=True, text=True,
        )
        return result, output

    def test_release_remaps_both_targets_and_limits_msvc_flags_to_the_wallet(self):
        helper = load_helper()
        home = self.root / 'cargo home'
        home.mkdir()
        bundle = self.root / 'extension.zip'
        bundle.write_bytes(b'zip')
        env = {'CARGO_HOME': str(home), 'RAILOXIDE_BUILD_INPUTS': 'snapshot', 'CFLAGS': r'/ID:\include'}
        with patch.dict(os.environ, env, clear=True), patch.object(helper, 'EXTENSION_BUNDLE', bundle), \
                patch.object(helper.shutil, 'which', return_value='tool'), patch.object(helper, 'write_package'), \
                patch.object(helper.subprocess, 'run') as bindgen, patch.object(helper, 'run') as run:
            bindgen.return_value.stdout = 'wasm-bindgen 0.2.127'
            helper.command_package(None)

        calls = run.call_args_list
        wasm, native = [call for call in calls if '--release' in call.args[0] and call.args[0][0] == 'cargo']
        wasm_flags = wasm.kwargs['env']['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        wallet_env = native.kwargs['env']
        wallet_flags = wallet_env['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        split = shlex.split if wallet_env.get('CC_SHELL_ESCAPED_FLAGS') == '1' else str.split
        self.assertIn(env['CFLAGS'], split(wallet_env['CFLAGS']))
        writer, = [call for call in calls if ROOT / 'scripts/package-browser-extension.py' in call.args[0]]
        self.assertEqual(writer.kwargs['env']['CARGO_ENCODED_RUSTFLAGS'].split('\x1f'), wasm_flags)
        for path, logical in [(ROOT, '/railoxide'), (home.resolve(), '/cargo')]:
            mapping = f'--remap-path-prefix={path}={logical}'
            self.assertIn(mapping, wasm_flags)
            self.assertIn(mapping, wallet_flags)
            for variable in ['CFLAGS', 'CXXFLAGS']:
                self.assertIn(f'/d1trimfile:{path}', split(wallet_env[variable]))
        self.assertIn('target-feature=+crt-static', wallet_flags)
        self.assertNotIn('target-feature=+crt-static', wasm_flags)
        self.assertIn('link-arg=/Brepro', native.args[0])
        self.assertNotIn('link-arg=/Brepro', wasm.args[0] + wasm_flags)
        capture, = [call for call in calls if 'capture' in call.args[0]]
        self.assertEqual(capture.kwargs['env'], wallet_env)
        self.assertEqual(capture.args[0][4:], native.args[0][1:])

    @patch.dict(os.environ, SOURCE_DATE_EPOCH='1735689601')
    def test_zip_uses_source_time_and_ignores_file_metadata_and_order(self):
        helper = load_helper()
        files = {name: self.root / name for name in ('wallet.exe', 'LICENSE')}
        for name, path in files.items():
            path.write_bytes(name.encode())
            os.utime(path, (1700000000, 1700000000))
        release = self.root / 'release'
        original = helper.write_package(VERSION, files, release).read_bytes()

        for path in files.values():
            path.chmod(0o755)
            os.utime(path, (1800000000, 1800000000))
        rebuilt = helper.write_package(VERSION, dict(reversed(files.items())), release)
        with zipfile.ZipFile(rebuilt) as archive:
            for name, path in files.items():
                entry = archive.getinfo(f'{rebuilt.stem}/{name}')
                # The commit is one second after midnight UTC. ZIP stores even seconds.
                self.assertEqual(entry.date_time, (2025, 1, 1, 0, 0, 0))
                self.assertEqual(archive.read(entry), path.read_bytes())
        self.assertEqual(rebuilt.read_bytes(), original)

    def test_manifest_pins_release_asset_and_runs_no_scripts(self):
        digest = hashlib.sha256(b'zip').hexdigest()
        result, output = self.render(f'{digest}  RailOxide-v{VERSION}-macos-arm64.dmg\n{digest[::-1]}  {ZIP}\n')
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = json.loads(output.read_text())
        self.assertEqual(manifest['version'], VERSION)
        self.assertEqual(manifest['architecture'], {'64bit': {
            'url': f'https://github.com/triamazikamno/railoxide/releases/download/v{VERSION}/{ZIP}',
            'hash': digest[::-1],
            'extract_dir': f'RailOxide-v{VERSION}-windows-x64',
        }})
        self.assertEqual(manifest['shortcuts'], [['wallet.exe', 'RailOxide', '', 'RailOxide.ico']])
        self.assertIn('not code-signed', manifest['notes'])
        for field in ('bin', 'persist', 'pre_install', 'post_install', 'installer', 'uninstaller',
                      'checkver', 'autoupdate', 'url', 'hash'):
            self.assertNotIn(field, manifest)

    def test_manifest_requires_the_zip_checksum(self):
        digest = hashlib.sha256(b'zip').hexdigest()
        result, output = self.render(f'{digest}  RailOxide-v{VERSION}-windows-SHA256SUMS\n')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(output.exists())

    def test_import_check_reads_both_sections_and_rejects_non_system_dlls(self):
        helper = load_helper()
        names = helper.parse_dependents(DUMPBIN_OUTPUT)
        self.assertEqual(names, [
            'KERNEL32.dll', 'api-ms-win-core-winrt-error-l1-1-0.dll', 'API-MS-WIN-CORE-UNLISTED-L1-1-0.dll',
        ])
        self.assertEqual(helper.disallowed_imports(names), ['API-MS-WIN-CORE-UNLISTED-L1-1-0.dll'])
        rejected = ['VCRUNTIME140.dll', 'api-ms-win-crt-runtime-l1-1-0.dll', 'sqlite3.dll']
        self.assertEqual(helper.disallowed_imports(rejected), rejected)
        allowlist = helper.SYSTEM_DLLS | {'vcomp140.dll'}
        self.assertEqual(helper.disallowed_imports(['VCOMP140.dll'], allowlist), ['VCOMP140.dll'])


if __name__ == '__main__':
    unittest.main()
