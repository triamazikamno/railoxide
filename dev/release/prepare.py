"""Fetch the locked workspace once, then check both native and extension inputs."""

import argparse
import json
import os
from pathlib import Path
import subprocess


def prepare_apple_shaders(home, packages):
    # gpui_platform_apple looks for ../gpui before running cargo metadata with
    # its own lockfile. Give it the workspace's verified source in the job cache.
    def source(name):
        manifest, = (p['manifest_path'] for p in packages if p['name'] == name)
        return Path(manifest).resolve().parent

    apple = source('gpui_platform_apple')
    gpui = source('gpui')
    if not apple.parent.is_relative_to(home.resolve()) or apple.parent != gpui.parent:
        raise RuntimeError('Expected adjacent GPUI sources in the prepared Cargo home')
    if not (gpui / 'src/gpui.rs').is_file():
        raise RuntimeError('Missing GPUI source for Apple shader bindings')
    (apple.parent / 'gpui').symlink_to(gpui.name, target_is_directory=True)


def prepare(target):
    home = Path(os.environ['CARGO_HOME'])
    home.mkdir(parents=True, exist_ok=True)
    if any(home.iterdir()):
        raise RuntimeError('release preparation requires an empty CARGO_HOME')

    cargo = ['cargo', '+' + os.environ['CARGO_TOOLCHAIN']]
    lock = Path('Cargo.lock')
    original = lock.read_bytes()
    # Fetch without a target filter to include host tools and build dependencies.
    subprocess.run([*cargo, 'fetch', '--locked'], check=True)
    for platform, features in [(target, ['--features', 'wallet/hardware']),
                               ('wasm32-unknown-unknown', [])]:
        apple = platform == 'aarch64-apple-darwin'
        result = subprocess.run(
            [*cargo, 'metadata', '--locked', '--format-version', '1',
             '--filter-platform', platform, *features],
            check=True, stdout=subprocess.PIPE if apple else subprocess.DEVNULL,
            env={**os.environ, 'CARGO_NET_OFFLINE': 'true'},
        )
        if apple:
            prepare_apple_shaders(home, json.loads(result.stdout)['packages'])
    if lock.read_bytes() != original:
        raise RuntimeError('release preparation changed Cargo.lock')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('target', choices=['aarch64-apple-darwin', 'x86_64-pc-windows-msvc'])
    prepare(parser.parse_args().target)
