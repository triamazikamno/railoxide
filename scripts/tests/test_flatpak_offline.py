"""Run a tiny Flatpak through the real download and offline package commands."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
APP = 'io.github.triamazikamno.RailOxide'
EPOCH = 1609459200


@unittest.skipUnless(shutil.which('flatpak-builder'), 'needs flatpak-builder')
class FlatpakOfflineTests(unittest.TestCase):
    def setUp(self):
        if subprocess.run(['flatpak', 'info', 'org.freedesktop.Sdk//25.08'], capture_output=True).returncode:
            self.skipTest('needs Freedesktop SDK 25.08')
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = root = Path(temporary.name)

        # The local origin stays reachable even in a network namespace. A build
        # that forgot --disable-download could therefore recover the missing Git source.
        def git(*args):
            return subprocess.check_output(
                ['git', *args], cwd=root, text=True,
                env=dict(os.environ, GIT_COMMITTER_DATE=f'@{EPOCH} +0000'),
            ).strip()

        git('init', '-q')
        (root / 'input').write_text('fixture')
        git('add', 'input')
        git('-c', 'user.name=test', '-c', 'user.email=test@example.org',
            'commit', '--no-gpg-sign', '-qm', 'fixture')
        self.commit = git('rev-parse', 'HEAD')
        (root / 'Cargo.lock').write_text(f'source = "git+{root.as_uri()}#{self.commit}"\n')
        (root / 'scripts').mkdir()
        shutil.copy(ROOT / 'scripts/build-wallet-flatpak', root / 'scripts')
        packaging = root / 'bins/wallet/packaging/flatpak'
        packaging.mkdir(parents=True)
        (root / 'bins/wallet/Cargo.toml').write_text('[package]\nversion = "1.0.0"\n')
        for sibling in ('rust-toolchain.yml', 'wasm-bindgen.yml', 'sccache.yml'):
            (root / sibling).touch()
        (packaging / f'{APP}.yml').write_text(f'''id: {APP}
runtime: org.freedesktop.Platform
runtime-version: "25.08"
sdk: org.freedesktop.Sdk
source-date-epoch: @SOURCE_DATE_EPOCH@
modules:
  - name: fixture
    buildsystem: simple
    build-commands:
      - install -D input /app/share/input
    sources:
      - cargo-sources.json
''')
        (root / 'dev/release').mkdir(parents=True)
        (root / 'dev/release/probe.py').write_text('''import os, sys
from pathlib import Path
state = Path(sys.argv[2])
namespace = os.readlink('/proc/self/ns/net')
if sys.argv[1] == 'control':
    state.write_text(namespace)
elif namespace == state.read_text():
    sys.exit(30)
''')
        self.wrapper('flatpak-builder', 'exec "$BUILDER" --disable-rofiles-fuse "$@"')
        self.wrapper('unshare', '''
case "$MODE" in
  unavailable|local) exit 31 ;;
  damaged) mv damaged/git removed-git ;;
esac
if [ "$(id -u)" != 0 ]; then set -- --user --map-root-user "$@"; fi
exec "$UNSHARE" "$@"
''')

    def wrapper(self, name, body):
        path = self.root / name
        path.write_text('#!/usr/bin/env bash\nset -eu\n' + body)
        path.chmod(0o755)

    def build(self, mode, commit):
        sources = [{'type': 'git', 'url': self.root.as_uri(), 'commit': commit}]
        (self.root / 'sources.json').write_text(json.dumps(sources))
        args = [] if mode == 'local' else ['--isolate']
        return subprocess.run(
            ['scripts/build-wallet-flatpak', '--no-install-deps', '--cargo-sources', 'sources.json',
             '--state-dir', mode, '--repo', f'{mode}-repo', '--bundle', f'{mode}.flatpak', *args],
            cwd=self.root, capture_output=True, text=True,
            env=dict(os.environ, PATH=f'{self.root}:{os.environ["PATH"]}',
                     BUILDER=shutil.which('flatpak-builder'), UNSHARE=shutil.which('unshare'), MODE=mode),
        )

    @unittest.skipUnless(shutil.which('ostree'), 'needs ostree')
    def test_clean_exports_use_the_git_epoch_and_produce_the_same_app_commit(self):
        ref = f'app/{APP}/{os.uname().machine}/stable'
        # Builder versions before 1.3.1 omit source-date-epoch.
        builder_help = subprocess.check_output(['flatpak-builder', '--help'], text=True)

        def export(mode):
            result = self.build(mode, self.commit)
            self.assertEqual(result.returncode, 0, result.stderr)
            repo = self.root / f'{mode}-repo'

            def ostree(*args):
                return subprocess.check_output(['ostree', f'--repo={repo}', *args], text=True)

            self.assertIn(f'uint64 {EPOCH}', ostree('show', '--raw', ref))
            if '--override-source-date-epoch' in builder_help:
                manifest = json.loads(ostree('cat', ref, '/files/manifest.json'))
                self.assertEqual(manifest['source-date-epoch'], EPOCH)
            return ostree('rev-parse', ref).strip()

        self.assertEqual(export('first'), export('second'))

    def test_isolation_is_optional_and_never_retries_with_downloads(self):
        for mode, status in [('local', 0), ('unavailable', 31), ('damaged', 1), ('isolated', 0)]:
            with self.subTest(mode=mode):
                result = self.build(mode, self.commit)
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertEqual((self.root / f'{mode}.flatpak').exists(), status == 0)
                if mode == 'damaged':
                    self.assertTrue(any((self.root / 'removed-git').glob('*')))
                    self.assertFalse(any((self.root / 'damaged/git').glob('*')))

    def test_stale_source_manifest_is_rejected_before_fetching(self):
        result = self.build('stale', self.commit[:7] + '0' * 33)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.root / 'stale/git').exists())
