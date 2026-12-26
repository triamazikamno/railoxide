"""UTC timestamps for the embedded extension and the Windows release ZIP."""

import argparse
import os
import subprocess
import time
import zipfile


def _source_epoch(root, allow_source_export):
    if 'SOURCE_DATE_EPOCH' in os.environ:
        return int(os.environ['SOURCE_DATE_EPOCH'])
    if allow_source_export and not (root / '.git').exists():
        # A source export can be unpacked inside an unrelated checkout.
        return 0
    return int(subprocess.check_output(['git', 'show', '-s', '--format=%ct', 'HEAD'], cwd=root))


def zip_timestamp(root, *, allow_source_export=False):
    try:
        timestamp = time.gmtime(_source_epoch(root, allow_source_export))
    except (OSError, subprocess.CalledProcessError, ValueError, OverflowError) as error:
        raise ValueError('Cannot determine ZIP timestamp from SOURCE_DATE_EPOCH or Git') from error
    # Nix shells can also supply a timestamp earlier than the ZIP format allows.
    if allow_source_export and timestamp.tm_year < 1980:
        return (1980, 1, 1, 0, 0, 0)
    if not 1980 <= timestamp.tm_year <= 2107:
        raise ValueError('ZIP timestamps require a year from 1980 to 2107')
    return timestamp[:6]


def verify_archive(path, epoch):
    # ZIP stores seconds in two-second increments. Use the checkout time
    # independently of the build environment's SOURCE_DATE_EPOCH.
    expected = time.gmtime(epoch - epoch % 2)[:6]
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        if not entries:
            raise SystemExit(f'{path} is empty')
        for entry in entries:
            if entry.date_time != expected:
                raise SystemExit(f'{path}: {entry.filename} has ZIP timestamp {entry.date_time}, expected {expected} UTC')
    print(f'Verified {len(entries)} ZIP timestamps in {path} against {expected} UTC')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Verify ZIP timestamps against the checkout commit time.')
    parser.add_argument('epoch', type=int)
    parser.add_argument('archives', nargs='+')
    args = parser.parse_args()
    for path in args.archives:
        verify_archive(path, args.epoch)
