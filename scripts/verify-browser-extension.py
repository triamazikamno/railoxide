#!/usr/bin/env python3
"""Recover the embedded extension ZIP and optionally check it against the build ZIP."""

import argparse
import hashlib
import io
import json
import mmap
from pathlib import Path
import struct
import zipfile
import zlib


# The extension writer emits a single-disk ZIP with ordinary 32-bit offsets.
END_RECORD = struct.Struct('<4s4H2IH')


def archive_at(data, pos):
    _, disk, directory_disk, count, total, size, offset, comment = END_RECORD.unpack_from(data, pos)
    if (disk, directory_disk) != (0, 0) or count != total:
        return None
    start = pos - size - offset
    end = pos + END_RECORD.size + comment
    if start < 0 or end > len(data):
        return None
    if data[start:start + 4] != b'PK\x03\x04' or data[pos - size:pos - size + 4] != b'PK\x01\x02':
        return None
    raw = data[start:end]
    return raw if is_extension(raw, count) else None


def check_extension(bundle):
    manifest = json.loads(bundle.read('manifest.json'))
    if not isinstance(manifest, dict) or not manifest.get('version'):
        raise RuntimeError('Extension manifest has no version')
    for name in ('browser_frontend_bg.wasm', 'dapp_gateway_protocol_bg.wasm'):
        with bundle.open(name) as wasm:
            if wasm.read(4) != b'\0asm':
                raise RuntimeError(f'Missing WASM module: {name}')


def is_extension(raw, count):
    try:
        with zipfile.ZipFile(io.BytesIO(raw)) as bundle:
            names = bundle.namelist()
            if not len(names) == len(set(names)) == count:
                return False
            if min(entry.header_offset for entry in bundle.infolist()) != 0:
                return False
            check_extension(bundle)
            return bundle.testzip() is None
    except (zipfile.BadZipFile, KeyError, ValueError, RuntimeError, EOFError, zlib.error):
        return False


def extensions(data):
    # Local header signatures also occur inside the archive and elsewhere in
    # the executable. Work backwards from each central directory instead.
    pos = data.find(b'PK\x05\x06')
    while pos >= 0 and pos + END_RECORD.size <= len(data):
        raw = archive_at(data, pos)
        if raw is not None:
            yield raw
        pos = data.find(b'PK\x05\x06', pos + 1)


def recover(binary, *, pre_fix=False):
    if not Path(binary).stat().st_size:
        raise RuntimeError(f'{binary} is empty')
    with Path(binary).open('rb') as wallet, mmap.mmap(wallet.fileno(), 0, access=mmap.ACCESS_READ) as data:
        matches = extensions(data)
        found = next(matches, None)
        if found is None:
            raise RuntimeError(f'{binary} contains no intact extension archive')
        # Older Windows and Flatpak binaries repeat the same constant in
        # multiple codegen units. Only diagnostic reads may accept that.
        if any(not pre_fix or other != found for other in matches):
            raise RuntimeError(f'{binary} contains multiple extension archives')
        return found


def verify(binary, archive=None, *, pre_fix=False):
    if archive is None:
        raw = recover(binary, pre_fix=pre_fix)
    else:
        raw = Path(archive).read_bytes()
        with zipfile.ZipFile(io.BytesIO(raw)) as bundle:
            check_extension(bundle)
            if bundle.testzip() is not None:
                raise RuntimeError('Extension ZIP integrity check failed')
        with Path(binary).open('rb') as wallet, mmap.mmap(wallet.fileno(), 0, access=mmap.ACCESS_READ) as data:
            if data.find(raw) == -1:
                raise RuntimeError(f'{binary} does not contain {archive}; rebuild the wallet with RAILOXIDE_EXTENSION_BUNDLE set')
    print(f'Verified embedded extension SHA-256 {hashlib.sha256(raw).hexdigest()}: {binary}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary')
    parser.add_argument('archive', nargs='?')
    parser.add_argument('--pre-fix', action='store_true',
                        help='allow repeated identical ZIP bytes in older downloads for diagnostics')
    args = parser.parse_args()
    if args.pre_fix and args.archive:
        parser.error('--pre-fix is only for diagnosing downloads')
    try:
        verify(args.binary, args.archive, pre_fix=args.pre_fix)
    except (OSError, RuntimeError) as error:
        parser.error(str(error))
