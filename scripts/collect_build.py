#!/usr/bin/env python3
"""Capture compiler inputs in the build environment and finish the record on the host."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import uuid

from build_record import (MAC, WINDOWS, package_kind, read_record, release_files, require,
                          validate_header, validate_release_header)


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def first_line(*args):
    return command(*args).splitlines()[0]


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def apple_tools():
    xcode, build = command('xcodebuild', '-version').splitlines()
    return {
        'xcode': xcode.removeprefix('Xcode '),
        'xcodeBuild': build.removeprefix('Build version '),
        'sdk': command('xcrun', '--show-sdk-version'),
        'sdkBuild': command('xcrun', '--show-sdk-build-version'),
        'deploymentTarget': os.environ['MACOSX_DEPLOYMENT_TARGET'],
        'clang': first_line('xcrun', 'clang', '--version'),
        'metal': first_line('xcrun', 'metal', '--version'),
        'linker': subprocess.check_output(['xcrun', 'ld', '-version_details'],
                                          stderr=subprocess.STDOUT, text=True).strip(),
    }


def windows_tools():
    def version(name):
        return command('powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                       f'(Get-Item -LiteralPath (Get-Command {name}.exe).Source).VersionInfo.FileVersion')

    return {
        'msvc': Path(os.environ['VCToolsInstallDir']).name,
        'cl': version('cl'),
        'link': version('link'),
        'windowsSdk': os.environ['WindowsSDKVersion'].rstrip('\\'),
    }


def flatpak_linker(target):
    # Rust uses its bundled LLD by default on x86_64 Linux even when the SDK
    # supplies GNU ld. Prefer the linker identification in the actual wallet.
    comments = command('readelf', '-p', '.comment', 'target/release/wallet')
    for line in comments.splitlines():
        if 'Linker: ' in line:
            return line.split('Linker: ', 1)[1]
    driver = os.environ.get('CARGO_TARGET_' + target.upper().replace('-', '_') + '_LINKER', 'cc')
    return first_line(command(driver, '-print-prog-name=ld'), '--version')


def platform_tools(target):
    if target == MAC:
        return apple_tools()
    if target == WINDOWS:
        return windows_tools()
    return {'cc': first_line(os.environ.get('CC', 'cc'), '--version'),
            'linker': flatpak_linker(target)}


def rust_flags(target):
    if 'CARGO_ENCODED_RUSTFLAGS' in os.environ:
        return os.environ['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
    key = 'CARGO_TARGET_' + target.upper().replace('-', '_') + '_RUSTFLAGS'
    return os.environ.get('RUSTFLAGS', os.environ.get(key, '')).split()


def normalize(flags, roots):
    for root, name in sorted(roots, key=lambda pair: len(pair[0]), reverse=True):
        flags = [flag.replace(root, name) for flag in flags]
    return flags


def compiler_flags(key):
    flags = os.getenv(key, '')
    if os.getenv('CC_SHELL_ESCAPED_FLAGS') == '1':
        return shlex.split(flags)
    return flags.split()


def start(tag=None):
    """Bind the producer before entering the sandbox. Never mint an ID during measurement."""
    commit = command('git', 'rev-parse', 'HEAD')
    if os.getenv('GITHUB_ACTIONS') == 'true':
        require(commit == os.environ['GITHUB_SHA'], 'Actions checkout')
        if tag is None and os.getenv('GITHUB_EVENT_NAME') == 'release':
            tag = os.environ['GITHUB_REF_NAME']
        producer = {'run': os.environ['GITHUB_RUN_ID'], 'attempt': os.environ['GITHUB_RUN_ATTEMPT'],
                    'job': os.environ['GITHUB_JOB']}
    else:
        producer = {'invocation': str(uuid.uuid4())}
    return {
        'commit': commit,
        'sourceDateEpoch': int(command('git', 'show', '-s', '--format=%ct', commit)),
        'build': {'producer': producer, 'tag': tag, 'image': os.getenv('ImageOS'),
                  'imageRevision': os.getenv('ImageVersion')},
    }


def scan_file(path, roots):
    data = path.read_bytes()
    result = {'sha256': hashlib.sha256(data).hexdigest(), 'bytes': len(data)}
    for label, root in roots.items():
        # Cargo can use the configured path or resolve a symlink first.
        paths = {str(root), str(root.resolve())}
        spellings = paths | {name.replace('\\', '/') for name in paths}
        result[label] = sum(data.count(name.encode(encoding))
                            for name in spellings for encoding in ('utf-8', 'utf-16le'))
    return result


def scan_outputs(target):
    roots = {'checkout': Path.cwd(), 'cargoHome': Path(os.environ['CARGO_HOME']).absolute()}
    files = [Path('target/browser-extension') / f'{crate}_bg.wasm'
             for crate in ('browser_frontend', 'dapp_gateway_protocol')]
    files.append(Path(f'target/{target}/release/wallet.exe' if target == WINDOWS else 'target/release/wallet'))
    if target == MAC:
        # gpui-kit enables runtime_shaders. GPUI embeds the generated header
        # and Metal source together and compiles them when the app runs.
        shaders = list(Path('target/release/build').rglob('stitched_shaders.metal'))
        require(len(shaders) == 1, f'unique GPUI shader source (found {len(shaders)})')
        files.extend(shaders)
    return {path.name: scan_file(path, roots) for path in files}


def capture(target, native):
    """Run beside the wallet compilation, before leaving its toolchain and sandbox."""
    origin = read_record(os.environ['RAILOXIDE_BUILD_INPUTS'])
    compression = read_record('target/browser-extension.inputs.json')
    extension = compression.pop('extensionSha256')
    require(extension == sha256('target/browser-extension.zip'), 'compression evidence')
    toolchain = os.environ.get('CARGO_TOOLCHAIN')
    selection = ['+' + toolchain] if toolchain else []
    wasm_target = 'wasm32-unknown-unknown'
    roots = [(str(Path.cwd().resolve()), '$CHECKOUT'),
             (str(Path(os.environ['CARGO_HOME']).resolve()), '$CARGO_HOME')]
    flags = {
        'native': native, 'wasm': compression.pop('wasm'),
        'rust': rust_flags(target), 'wasmRust': compression.pop('wasmRust'),
        'c': compiler_flags('CFLAGS'), 'cxx': compiler_flags('CXXFLAGS'),
    }
    require('--release' in native and '--release' in flags['wasm'], 'release profile')
    require('--target' in flags['wasm'] and flags['wasm'][flags['wasm'].index('--target') + 1] == wasm_target,
            'WASM build target')
    features = native[native.index('--features') + 1].split(',') if '--features' in native else []
    inputs = {
        'commit': origin['commit'], 'sourceDateEpoch': origin['sourceDateEpoch'],
        **compression, 'target': target, 'wasmTarget': wasm_target, 'profile': 'release',
        'features': sorted(features), 'flags': {k: normalize(v, roots) for k, v in flags.items()},
        'lockSha256': sha256('Cargo.lock'),
        'rustc': command('rustc', *selection, '--version'),
        'cargo': command('cargo', *selection, '--version'),
        'wasmBindgen': command('wasm-bindgen', '--version'),
        'platform': platform_tools(target),
    }
    # Keep path variation observable without publishing the checkout or home.
    checkout, home = [hashlib.sha256(os.fsencode(root)).hexdigest() for root, _ in roots]
    build = dict(origin['build'], checkout=checkout, cargoHome=home, scans=scan_outputs(target))
    return {'inputs': inputs, 'build': build, 'extensionSha256': extension}


def flatpak_inputs(inputs, manifest):
    arch = inputs['target'].split('-')[0]

    def commit(name):
        return command('flatpak', 'info', '--arch=' + arch, '--show-commit',
                       f'org.freedesktop.{name}//25.08')

    inputs['platform'].update(sdkCommit=commit('Sdk'), runtimeCommit=commit('Platform'),
                              builder=command('flatpak-builder', '--version'),
                              manifestSha256=sha256(manifest))


def finish(snapshot, package, manifest):
    from measure_package import measure_flatpak_repo, measure_package

    inputs = {**snapshot['inputs'], 'platform': snapshot['inputs']['platform'].copy()}
    build = snapshot['build'].copy()
    require(inputs['commit'] == command('git', 'rev-parse', 'HEAD'), 'source commit')
    require(inputs['lockSha256'] == sha256('Cargo.lock'), 'source lockfile')
    kind = package_kind(inputs)
    if kind == 'flatpak':
        require(manifest, 'generated Flatpak manifest')
        flatpak_inputs(inputs, manifest)
        build.update(flatpak=command('flatpak', '--version'), signing='unsigned')
    elif kind == 'dmg':
        build.update(codesign=sha256('/usr/bin/codesign'), hdiutil=sha256('/usr/bin/hdiutil'))
    record = {'schemaVersion': 1, 'inputs': inputs, 'build': build}
    validate_header(record)
    if kind == 'flatpak' and package.is_dir():
        # Release builders send an unsigned repository to the protected exporter.
        outputs = measure_flatpak_repo(package, inputs)
    else:
        outputs = measure_package(package, inputs)
    require(outputs['extensionSha256'] == snapshot['extensionSha256'], 'delivered extension')
    return {**record, 'outputs': outputs}


def flatpak_release(record, package, tag, commit):
    from measure_package import measure_package

    validate_release_header(record, tag, commit)
    inputs, build = record['inputs'], record['build']
    require(package_kind(inputs) == 'flatpak' and build['signing'] == 'unsigned', 'Flatpak producer record')
    _, record_name, package_name = release_files(inputs, tag)
    require(package.name == package_name, 'Flatpak release architecture or variant')
    outputs = measure_package(package, inputs)
    delivered = {k: outputs[k] for k in ('inventory', 'permissions', 'executableSha256', 'extensionSha256')}
    require(delivered == record['outputs'], 'Flatpak export differs from the built application')
    signed_build = dict(build, flatpak=command('flatpak', '--version'), signing='signed')
    return record_name, {**record, 'build': signed_build, 'outputs': outputs}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='operation', required=True)
    start_parser = commands.add_parser('start')
    start_parser.add_argument('output', type=Path)
    start_parser.add_argument('--tag')
    capture_parser = commands.add_parser('capture')
    capture_parser.add_argument('target')
    capture_parser.add_argument('native', nargs=argparse.REMAINDER)
    finish_parser = commands.add_parser('finish')
    finish_parser.add_argument('snapshot', type=Path)
    finish_parser.add_argument('package', type=Path)
    finish_parser.add_argument('output', type=Path)
    finish_parser.add_argument('--manifest', type=Path)
    release_parser = commands.add_parser('flatpak-release')
    release_parser.add_argument('record', type=Path)
    release_parser.add_argument('package', type=Path)
    release_parser.add_argument('directory', type=Path)
    release_parser.add_argument('--tag', required=True)
    release_parser.add_argument('--commit', required=True)
    args = parser.parse_args()
    if args.operation == 'start':
        record = start(args.tag)
        output = args.output
    elif args.operation == 'capture':
        record = capture(args.target, args.native)
        output = Path(os.environ['RAILOXIDE_BUILD_INPUTS'])
    elif args.operation == 'flatpak-release':
        name, record = flatpak_release(read_record(args.record), args.package, args.tag, args.commit)
        output = args.directory / name
    else:
        record = finish(read_record(args.snapshot), args.package, args.manifest)
        output = args.output
    output.write_text(json.dumps(record, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
