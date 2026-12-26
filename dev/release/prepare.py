"""Fetch the locked workspace once, then check both native and extension inputs."""

import argparse
import os
from pathlib import Path
import subprocess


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
        subprocess.run(
            [*cargo, 'metadata', '--locked', '--format-version', '1',
             '--filter-platform', platform, *features],
            check=True, stdout=subprocess.DEVNULL, env={**os.environ, 'CARGO_NET_OFFLINE': 'true'},
        )
    if lock.read_bytes() != original:
        raise RuntimeError('release preparation changed Cargo.lock')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('target', choices=['aarch64-apple-darwin', 'x86_64-pc-windows-msvc'])
    prepare(parser.parse_args().target)
