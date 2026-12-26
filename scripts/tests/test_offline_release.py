"""Non-publishing checks for release preparation and isolation."""

import errno
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
PREPARE = ROOT / 'dev/release/prepare.py'


class PreparationTests(unittest.TestCase):
    def test_locked_preparation_and_missing_source(self):
        # A local Git remote keeps this test independent of the network. It remains
        # available after damaging the cache, so an online retry would succeed.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            remote = root / 'remote'
            for name, folder in [('wallet', root), ('gpui_platform_apple', remote / 'apple'),
                                 ('gpui', remote / 'gpui-1.0.0')]:
                (folder / 'src').mkdir(parents=True)
                (folder / 'src/lib.rs').touch()
                (folder / 'Cargo.toml').write_text(
                    f'[package]\nname = "{name}"\nversion = "1.0.0"\nedition = "2021"\n')
            (remote / 'gpui-1.0.0/src/gpui.rs').touch()
            with (remote / 'apple/Cargo.toml').open('a') as manifest:
                manifest.write('[dependencies]\ngpui = { path = "../gpui-1.0.0" }\n')
            commit = ['-c', 'user.name=test', '-c', 'user.email=test@example.org',
                      'commit', '--no-gpg-sign', '-m', 'fixture']
            for args in (['init'], ['add', '.'], commit):
                subprocess.run(['git', *args], cwd=remote, check=True, capture_output=True)
            with (root / 'Cargo.toml').open('a') as manifest:
                manifest.write(f'[features]\nhardware = []\n[dependencies]\ngpui_platform_apple = {{ git = "{remote.as_uri()}" }}\n')

            home = root / 'prepared'
            env = dict(os.environ, CARGO_HOME=str(home), CARGO_TOOLCHAIN='stable')
            env.pop('CARGO_NET_OFFLINE', None)
            subprocess.run(['cargo', '+stable', 'generate-lockfile'], cwd=root, check=True,
                           env={**env, 'CARGO_HOME': str(root / 'initial')}, capture_output=True)
            prepare = [sys.executable, PREPARE, 'aarch64-apple-darwin']
            subprocess.run(prepare, cwd=root, env=env, check=True, capture_output=True)
            # The Apple shader build looks here before trying a separate Cargo resolution.
            apple, = home.rglob('apple/Cargo.toml')
            sibling = apple.parent / '../gpui/src/gpui.rs'
            self.assertTrue(sibling.samefile(apple.parent / '../gpui-1.0.0/src/gpui.rs'))
            damaged = root / 'damaged'
            shutil.copytree(home, damaged)
            shutil.rmtree(damaged / 'git')
            metadata = ['cargo', '+stable', 'metadata', '--locked', '--format-version', '1']
            offline = {**env, 'CARGO_NET_OFFLINE': 'true'}
            failure = subprocess.run(metadata, cwd=root, capture_output=True, text=True,
                                     env={**offline, 'CARGO_HOME': str(damaged)})
            self.assertNotEqual(failure.returncode, 0)
            self.assertIn('offline', failure.stderr)
            subprocess.run(metadata, cwd=root, capture_output=True, check=True, env=offline)

            lock = root / 'Cargo.lock'
            stale = lock.read_text().replace('version = "1.0.0"', 'version = "0.9.0"')
            lock.write_text(stale)
            result = subprocess.run(prepare, cwd=root, capture_output=True, text=True,
                                    env={**env, 'CARGO_HOME': str(root / 'stale')})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('--locked', result.stderr)
            self.assertEqual(lock.read_text(), stale)


class ProbeTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location('probe', ROOT / 'dev/release/probe.py')
        self.probe = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.probe)
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.path = Path(temporary.name) / 'control'
        self.enterContext(patch.object(self.probe, 'record'))
        self.enterContext(patch.object(self.probe.urllib.request, 'getproxies', return_value={}))

    def test_control_requires_reachability_and_distinguishes_inconclusive_errors(self):
        with patch.object(self.probe, 'run_child', return_value=None):
            with self.assertRaises(RuntimeError):
                self.probe.control(self.path, 'trial')
        self.assertFalse(self.path.exists())
        with patch.object(self.probe.socket, 'getaddrinfo', return_value=[(0, 0, 0, '', ('1.1.1.1', 443))]):
            for code in (None, errno.ECONNREFUSED):
                with patch.object(self.probe, 'attempt', return_value=[code, 0.1]):
                    with self.assertRaises(RuntimeError):
                        self.probe.control_address('IPv4')

    def test_windows_missing_ipv6_record_requires_independent_no_route_evidence(self):
        socket = self.probe.socket
        with patch.object(socket, 'getaddrinfo', side_effect=socket.gaierror(11004, 'WSANO_DATA')), \
                patch.object(socket, 'socket') as create_socket:
            connect = create_socket.return_value.__enter__.return_value.connect_ex
            connect.return_value = 10051  # WSAENETUNREACH
            self.assertIsNone(self.probe.control_address('IPv6'))
            connect.return_value = 0
            with self.assertRaises(socket.gaierror):
                self.probe.control_address('IPv6')

    def test_only_immediate_platform_denials_pass_for_every_reachable_family(self):
        self.path.write_text(json.dumps({'IPv4': '1.1.1.1', 'IPv6': '2606:4700:4700::1111'}))
        for platform, expected in [('linux', errno.ENETUNREACH), ('win32', 10013), ('darwin', errno.EPERM)]:
            denied = {kind: [expected, 0.01] for kind in ('TCP', 'UDP', 'DNS')}
            with self.subTest(platform=platform), patch.object(sys, 'platform', platform):
                with patch.object(self.probe, 'run_child', side_effect=[denied, denied, 'resolved']):
                    self.probe.check(self.path)
                for failure in ({}, {'TCP': [0, 0.01]}, {'UDP': [errno.ECONNREFUSED, 0.01]},
                                {'DNS': [None, 4]}, {'TCP': [expected, 2]}):
                    second = denied | failure if failure else {}
                    with patch.object(self.probe, 'run_child', side_effect=[denied, second]):
                        with self.assertRaises((RuntimeError, KeyError)):
                            self.probe.check(self.path)

    def test_missing_or_hung_child_cannot_supply_evidence(self):
        self.path.write_text(json.dumps({'IPv4': '1.1.1.1', 'IPv6': None}))
        with patch.object(subprocess, 'run', side_effect=subprocess.TimeoutExpired('child', 10)):
            with self.assertRaises(subprocess.TimeoutExpired):
                self.probe.check(self.path)
        with patch.object(subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, stdout='')):
            with self.assertRaises(ValueError):
                self.probe.check(self.path)

    def test_windows_datagrams_require_separate_block_evidence_for_both_destinations(self):
        self.path.write_text(json.dumps({'IPv4': '151.101.22.137', 'IPv6': None}))
        with patch.object(self.probe.socket, 'socket') as create_socket:
            sock = create_socket.return_value.__enter__.return_value
            destinations = self.probe.windows_datagrams(self.path)
            sends = [call.args for call in sock.sendto.call_args_list]
            self.assertEqual([address for _, address in sends],
                             [('151.101.22.137', 443), ('1.1.1.1', 53)])
            self.assertTrue(all(payload for payload, _ in sends))
            self.assertEqual(destinations, [list(address) for _, address in sends])
            sock.sendto.side_effect = TimeoutError()
            with self.assertRaises(RuntimeError):
                self.probe.windows_datagrams(self.path)
