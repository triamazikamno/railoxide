"""Portable comparisons of rehearsal, release and independent build records."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
COMMIT = 'a' * 40
WINDOWS = 'x86_64-pc-windows-msvc'
MAC = 'aarch64-apple-darwin'


def record(run, target=WINDOWS, hardware=True):
    build = {'producer': {'run': run, 'attempt': '1', 'job': 'build'},
             'image': 'runner-' + run, 'imageRevision': run,
             'checkout': 'checkout-' + run, 'cargoHome': 'cargo-' + run}
    outputs = {'extensionSha256': '1' * 64, 'executableSha256': '2' * 64,
               'packageSha256': '3' * 64}
    if target == WINDOWS:
        kind = 'zip'
        path = 'RailOxide-v1.0.0-windows-x64/wallet.exe'
        platform = dict(msvc='14.44', cl='19.44', link='14.44', windowsSdk='10.0.26100.0')
    elif target == MAC:
        kind = 'dmg'
        path = 'Contents/MacOS/RailOxide'
        platform = dict(xcode='16.4', xcodeBuild='16F6', sdk='15.5', sdkBuild='24F74',
                        deploymentTarget='15.0', clang='17', metal='32023', linker='1167')
        build.update(codesign='1.0', hdiutil='676')
    else:
        kind = 'flatpak'
        path = 'bin/io.github.triamazikamno.RailOxide'
        platform = dict(sdkCommit='4' * 64, runtimeCommit='5' * 64, cc='gcc 15',
                        linker='ld 2.44', builder='1.4.4', manifestSha256='6' * 64)
        build.update(flatpak='1.16', signing='unsigned')
        outputs['permissions'] = 'devices=dri;usb;' if hardware else 'devices=dri;'
    outputs.update(packageKind=kind, packageName='wallet.' + kind,
                   inventory=[dict(path=path, type='file', mode=0o755, sha256=outputs['executableSha256'])])
    inputs = dict(commit=COMMIT, lockSha256='0' * 64, target=target, wasmTarget='wasm32-unknown-unknown',
                  profile='release', features=['hardware'] if hardware else [], sourceDateEpoch=1798309628,
                  flags=dict(native=['--locked'], wasm=['--locked'], rust=[], wasmRust=[], c=[], cxx=[]),
                  rustc='rustc 1.100.1 (20ddd0171 2026-11-25)', cargo='cargo 1.100.1 (abcd12345 2026-11-25)',
                  wasmBindgen='0.2.127', pythonImplementation='CPython', pythonVersion='3.13.5',
                  zlibRuntime='1.3.1', platform=platform)
    return dict(schemaVersion=1, inputs=inputs, build=build, outputs=outputs)


class ComparisonTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def compare(self, left, right, *args, passed=False):
        paths = []
        for side, value in [('left', left), ('right', right)]:
            path = self.root / side
            if isinstance(value, Path):
                path = value
            else:
                path.write_text(json.dumps(value) if isinstance(value, dict) else value)
            paths.append(path)
        result = subprocess.run([sys.executable, SCRIPTS / 'compare-builds', *args, *paths],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0 if passed else 1, result.stderr + result.stdout)
        return json.loads(result.stdout)

    def test_incompatible_evidence_keeps_both_digests(self):
        left = record('1')
        for field in ('pythonVersion', 'pythonImplementation', 'zlibRuntime', 'lockSha256', 'platform'):
            for missing in (True, False):
                with self.subTest(field=field, missing=missing):
                    right = record('2')
                    if missing:
                        del right['inputs'][field]
                    elif field == 'platform':
                        right['inputs']['platform']['link'] = '14.45'
                    else:
                        right['inputs'][field] = 'a' * 64
                    right['outputs']['extensionSha256'] = '9' * 64
                    report = self.compare(left, right, '--scope', 'executable')
                    self.assertIn(field, str(report['errors']))
                    self.assertEqual(report['layers']['extension']['sha256'], ['1' * 64, '9' * 64])
                    self.assertEqual(report['layers']['executable']['status'], 'inconclusive')

    def test_identity_and_duplicate_evidence(self):
        left = record('1')
        right = record('2')
        self.compare(left, right, passed=True)
        right['build']['producer'] = left['build']['producer']
        self.compare(left, right)
        duplicate = '{"schemaVersion": 1,' + json.dumps(record('2'))[1:]
        self.compare(left, duplicate)
        right = record('2')
        right['outputs']['inventory'][0]['sha256'] = 'f' * 64
        self.compare(left, right, '--scope', 'executable')
        right = record('2')
        right['outputs']['inventory'] *= 2
        self.compare(left, right, '--scope', 'inventory')

    def test_scope_and_missing_recovery(self):
        left, right = record('1'), record('2')
        right['outputs']['packageSha256'] = '7' * 64
        report = self.compare(left, right, '--scope', 'executable', passed=True)
        self.assertEqual(report['layers']['package']['status'], 'mismatch')
        self.compare(left, right, '--scope', 'inventory', passed=True)
        self.compare(left, right, '--scope', 'package')
        self.compare(left, right)
        right['outputs']['extensionSha256'] = '8' * 64
        self.compare(left, right, '--scope', 'extension')
        self.compare(left, right, '--scope', 'executable')
        del right['outputs']['extensionSha256']
        report = self.compare(left, right, '--scope', 'executable')
        self.assertEqual(report['layers']['extension']['status'], 'inconclusive')

    def test_candidate_requires_six_unique_pairs_on_one_commit(self):
        left, right = self.root / 'a', self.root / 'b'
        targets = [(MAC, True), (WINDOWS, True)] + [
            (arch + '-unknown-linux-gnu', hardware)
            for arch in ('x86_64', 'aarch64') for hardware in (True, False)
        ]
        for run, directory in enumerate((left, right)):
            directory.mkdir()
            for index, key in enumerate(targets):
                (directory / f'{index}.json').write_text(json.dumps(record(str(run + 1), *key)))
        args = ('--six', COMMIT, '--scope', 'executable')
        self.compare(left, right, *args, passed=True)
        path = left / '1.json'
        baseline = json.loads(path.read_text())
        baseline['build']['preFix'] = True
        path.write_text(json.dumps(baseline))
        diagnostic = self.compare(left, right, *args)
        self.assertIn('pre-fix', str(diagnostic['errors']))
        path.write_text(json.dumps(record('1')))
        for directory in (left, right):
            path = directory / '0.json'
            path.write_text(path.read_text().replace(COMMIT, 'b' * 40))
        self.compare(left, right, *args)
        (left / '0.json').write_text((left / '1.json').read_text())
        (right / '0.json').unlink()
        report = self.compare(left, right, *args)
        self.assertIn('unique target', str(report['errors']))
        self.assertIn('missing', str(report['errors']))
