"""Portable validation of RailOxide version 1 build evidence."""

import json
import re
from pathlib import Path


MAC = 'aarch64-apple-darwin'
WINDOWS = 'x86_64-pc-windows-msvc'
LINUX = ('aarch64-unknown-linux-gnu', 'x86_64-unknown-linux-gnu')
TARGETS = {(MAC, True), (WINDOWS, True)} | {
    (target, hardware) for target in LINUX for hardware in (False, True)
}
PLATFORM_FIELDS = {
    'dmg': ('xcode', 'xcodeBuild', 'sdk', 'sdkBuild', 'deploymentTarget', 'clang', 'metal', 'linker'),
    'zip': ('msvc', 'cl', 'link', 'windowsSdk'),
    'flatpak': ('sdkCommit', 'runtimeCommit', 'cc', 'linker', 'builder', 'manifestSha256'),
}
DIAGNOSTICS = {'dmg': ('codesign', 'hdiutil'), 'zip': (), 'flatpak': ('flatpak', 'signing')}
FLATPAK_ID = 'io.github.triamazikamno.RailOxide'


def unique_object(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError(f'duplicate key {key}')
        result[key] = value
    return result


def reject_constant(value):
    raise ValueError(f'invalid JSON number {value}')


def read_record(path):
    record = json.loads(Path(path).read_text(encoding='utf-8'), object_pairs_hook=unique_object,
                        parse_constant=reject_constant)
    if not isinstance(record, dict):
        raise ValueError('expected a JSON object')
    return record


def require(condition, field):
    if not condition:
        raise ValueError(f'missing or invalid {field}')


def text(value):
    return isinstance(value, str) and bool(value.strip())


def digest(value, length=64):
    return text(value) and len(value) == length and re.fullmatch('[0-9a-f]+', value) is not None


def strings(values):
    return isinstance(values, list) and all(text(value) for value in values)


def target_key(inputs):
    triple = inputs.get('target')
    features = inputs.get('features')
    require(strings(features) and features == sorted(set(features)), 'inputs.features')
    key = triple, 'hardware' in features
    require(text(triple) and key in TARGETS, 'inputs.target or hardware variant')
    return key


def package_kind(inputs):
    triple, _ = target_key(inputs)
    return {MAC: 'dmg', WINDOWS: 'zip'}.get(triple, 'flatpak')


def release_files(inputs, tag):
    triple, hardware = target_key(inputs)
    prefix = f'RailOxide-{tag}'
    if triple == MAC:
        return 'macos', f'{prefix}-macos-build-provenance.json', f'{prefix}-macos-arm64.dmg'
    if triple == WINDOWS:
        return 'windows', f'{prefix}-windows-build-provenance.json', f'{prefix}-windows-x64.zip'
    variant = '' if hardware else '-no-hardware'
    arch = triple.split('-')[0]
    target = f'flatpak{variant}-{arch}'
    return target, f'{target}.json', f'{prefix}{variant}-{arch}.flatpak'


def validate_inputs(inputs):
    require(isinstance(inputs, dict), 'inputs')
    require(digest(inputs.get('commit'), 40), 'inputs.commit')
    require(digest(inputs.get('lockSha256')), 'inputs.lockSha256')
    require(inputs.get('wasmTarget') == 'wasm32-unknown-unknown', 'inputs.wasmTarget')
    require(inputs.get('profile') == 'release', 'inputs.profile')
    epoch = inputs.get('sourceDateEpoch')
    require(type(epoch) is int and epoch > 0, 'inputs.sourceDateEpoch')
    for key in ('rustc', 'cargo'):
        version = inputs.get(key)
        require(text(version) and re.match(rf'{key} [^ ]+ \([0-9a-f]{{7,40}} ', version), f'inputs.{key}')
    for key in ('wasmBindgen', 'pythonImplementation', 'pythonVersion', 'zlibRuntime'):
        require(text(inputs.get(key)), f'inputs.{key}')
    flags = inputs.get('flags')
    require(isinstance(flags, dict), 'inputs.flags')
    for key in ('native', 'wasm', 'rust', 'wasmRust', 'c', 'cxx'):
        require(strings(flags.get(key)), f'inputs.flags.{key}')
    require(flags['native'] and flags['wasm'], 'inputs.flags build arguments')
    platform = inputs.get('platform')
    require(isinstance(platform, dict), 'inputs.platform')
    for key in PLATFORM_FIELDS[package_kind(inputs)]:
        check = digest if key.endswith(('Commit', 'Sha256')) else text
        require(check(platform.get(key)), f'inputs.platform.{key}')


def validate_build(build, kind):
    require(isinstance(build, dict), 'build')
    producer = build.get('producer')
    require(isinstance(producer, dict), 'build.producer')
    keys = {'invocation'} if 'invocation' in producer else {'run', 'attempt', 'job'}
    require(producer.keys() == keys and all(text(v) for v in producer.values()), 'build.producer')
    for key in ('checkout', 'cargoHome', *DIAGNOSTICS[kind]):
        require(text(build.get(key)), f'build.{key}')
    for key in ('tag', 'image', 'imageRevision'):
        require(build.get(key) is None or text(build[key]), f'build.{key}')
    if kind == 'flatpak':
        require(build['signing'] in ('signed', 'unsigned'), 'build.signing')


def validate_header(record):
    version = record.get('schemaVersion')
    require(type(version) is int and version == 1, 'schemaVersion')
    validate_inputs(record.get('inputs'))
    validate_build(record.get('build'), package_kind(record['inputs']))


def validate_release_header(record, tag, commit):
    validate_header(record)
    require(record['inputs']['commit'] == commit, 'source commit')
    require(record['build'].get('tag') == tag, 'release tag')
    require(not record['build'].get('preFix'), 'release build type')


def valid_path(path):
    return (text(path) and '\\' not in path and '\x00' not in path
            and not set(path.split('/')).intersection(('', '.', '..')))


def validate_entry(entry):
    require(isinstance(entry, dict) and valid_path(entry.get('path')), 'inventory path')
    path = entry['path']
    mode = entry.get('mode')
    require(type(mode) is int and 0 <= mode <= 0o7777, f'{path} mode')
    kind = entry.get('type')
    if kind == 'file':
        require(digest(entry.get('sha256')), f'{path} sha256')
    elif kind == 'symlink':
        require(text(entry.get('target')), f'{path} symlink target')
    else:
        require(kind == 'directory', f'{path} type')


def executable_path(kind, paths):
    if kind == 'dmg':
        return 'Contents/MacOS/RailOxide'
    if kind == 'flatpak':
        return 'bin/' + FLATPAK_ID
    wallets = [path for path in paths if path.endswith('/wallet.exe')]
    require(len(wallets) == 1, 'unique wallet.exe in inventory')
    return wallets[0]


def inventory(outputs, kind):
    entries = outputs.get('inventory')
    require(isinstance(entries, list) and entries, 'outputs.inventory')
    for entry in entries:
        validate_entry(entry)
    paths = [entry['path'] for entry in entries]
    require(paths == sorted(set(paths)), 'inventory order or duplicate path')
    result = dict(zip(paths, entries))
    wallet = result.get(executable_path(kind, paths))
    require(wallet and wallet['type'] == 'file', 'inventory executable')
    require(wallet['sha256'] == outputs.get('executableSha256'), 'inventory executable digest')
    if kind == 'flatpak':
        require(text(outputs.get('permissions')), 'outputs.permissions')
    return result


def validate_package(outputs, kind):
    require(outputs.get('packageKind') == kind, 'outputs.packageKind')
    name = outputs.get('packageName')
    require(valid_path(name) and '/' not in name and name.endswith('.' + kind), 'outputs.packageName')
    require(digest(outputs.get('packageSha256')), 'outputs.packageSha256')
