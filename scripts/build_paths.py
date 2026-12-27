"""Compiler path mappings shared by the native release builds and their WASM builds."""

import os
from pathlib import Path
import shlex
import sys


def cargo_home():
    return Path(os.environ.get('CARGO_HOME') or Path.home() / '.cargo').resolve()


def build_roots(root):
    return [(root.resolve(), '/railoxide'), (cargo_home(), '/cargo')]


def mappings(root):
    # rustc applies the last matching prefix. A Cargo home can be inside the checkout.
    checkout, home = build_roots(root)
    roots = (home, checkout) if checkout[0].is_relative_to(home[0]) else (checkout, home)
    return [f'{path}={logical}' for path, logical in roots]


def rust_remap_flags(root):
    return ['--remap-path-prefix=' + mapping for mapping in mappings(root)]


if __name__ == '__main__':
    if sys.argv[1:] == ['home']:
        print(cargo_home())
    elif sys.argv[1:] == ['rust']:
        flags = os.getenv('CARGO_ENCODED_RUSTFLAGS')
        existing = flags.split('\x1f') if flags else os.getenv('RUSTFLAGS', '').split()
        print('\x1f'.join(existing + rust_remap_flags(Path.cwd())))
    elif sys.argv[1:] == ['clang']:
        print(shlex.join('-ffile-prefix-map=' + mapping for mapping in mappings(Path.cwd())))
    else:
        raise SystemExit('expected home, rust or clang')
