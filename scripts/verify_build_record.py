"""Check release bindings and remeasure a package after verifying its signatures."""

import argparse
from pathlib import Path
import subprocess
import zipfile

from build_record import (digest, inventory, package_kind, read_record, release_files, require,
                          validate_package, validate_release_header)
from measure_package import file_sha256, measure_package


def verify(args):
    record = read_record(args.record)
    validate_release_header(record, args.tag, args.commit)
    inputs = record['inputs']
    target, record_name, package_name = release_files(inputs, args.tag)
    require(target == args.target, 'release target')
    require(args.record.name == record_name, 'release record name')
    kind = package_kind(inputs)
    if kind == 'flatpak':
        require(record['build']['signing'] == 'signed', 'Flatpak release signing mode')
    outputs = record.get('outputs')
    require(isinstance(outputs, dict), 'outputs')
    validate_package(outputs, kind)
    inventory(outputs, kind)
    require(digest(outputs.get('extensionSha256')), 'extension digest')
    require(args.package.name == outputs['packageName'] == package_name, 'release package name')
    require(file_sha256(args.package) == outputs['packageSha256'], 'release package digest')
    if not args.binding_only:
        require(measure_package(args.package, inputs) == outputs, 'delivered package measurements')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tag', required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--target', required=True, help='macos, windows or flatpak[-no-hardware]-ARCH')
    parser.add_argument('--binding-only', action='store_true',
                        help='publisher check before signing, skips extraction and remeasurement')
    parser.add_argument('record', type=Path)
    parser.add_argument('package', type=Path)
    args = parser.parse_args()
    try:
        verify(args)
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError, zipfile.BadZipFile) as error:
        parser.error(str(error))
