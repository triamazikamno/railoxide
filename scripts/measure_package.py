"""Measure the delivered wallet and application files without running packaged code."""

import hashlib
from importlib import import_module
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import zipfile

from build_record import (FLATPAK_ID, executable_path, inventory, package_kind, require,
                          target_key, validate_package)


recover = import_module('verify-browser-extension').recover


def stream_sha256(source):
    digest = hashlib.sha256()
    while chunk := source.read(1024 * 1024):
        digest.update(chunk)
    return digest.hexdigest()


def file_sha256(path):
    with Path(path).open('rb') as source:
        return stream_sha256(source)


def application(binary, wallet_path, entries, *, pre_fix=False):
    wallet = next((entry for entry in entries if entry['path'] == wallet_path), None)
    require(wallet and wallet['type'] == 'file', 'regular wallet executable')
    return {
        'executableSha256': wallet['sha256'],
        'extensionSha256': hashlib.sha256(recover(binary, pre_fix=pre_fix)).hexdigest(),
        'inventory': sorted(entries, key=lambda entry: entry['path']),
    }


def zip_entry(bundle, member, wallet_path, binary):
    mode = member.external_attr >> 16
    entry = {'path': member.filename.removesuffix('/'), 'mode': stat.S_IMODE(mode)}
    if member.is_dir():
        entry.update(type='directory')
    elif stat.S_ISLNK(mode):
        entry.update(type='symlink', target=bundle.read(member).decode('utf-8'))
    elif member.filename == wallet_path:
        # Never use an archive member name as the extraction destination.
        with bundle.open(member) as source, binary.open('wb') as output:
            shutil.copyfileobj(source, output)
        entry.update(type='file', sha256=file_sha256(binary))
    else:
        with bundle.open(member) as source:
            entry.update(type='file', sha256=stream_sha256(source))
    return entry


def windows_package(package, temporary, *, pre_fix=False):
    binary = temporary / 'wallet.exe'
    with zipfile.ZipFile(package) as bundle:
        wallet_path = executable_path('zip', bundle.namelist())
        entries = [zip_entry(bundle, member, wallet_path, binary) for member in bundle.infolist()]
    return application(binary, wallet_path, entries, pre_fix=pre_fix)


def tree_entries(root, directory):
    # lstat and recurse into real directories only, preserving dangling symlinks.
    for path in directory.iterdir():
        mode = path.lstat().st_mode
        entry = {'path': path.relative_to(root).as_posix(), 'mode': stat.S_IMODE(mode)}
        if stat.S_ISLNK(mode):
            yield dict(entry, type='symlink', target=os.readlink(path))
        elif stat.S_ISDIR(mode):
            yield dict(entry, type='directory')
            yield from tree_entries(root, path)
        else:
            require(stat.S_ISREG(mode), f'regular file {path}')
            yield dict(entry, type='file', sha256=file_sha256(path))


def application_tree(root, kind, *, pre_fix=False):
    require(stat.S_ISDIR(root.lstat().st_mode), 'application directory')
    entries = list(tree_entries(root, root))
    wallet = executable_path(kind, ())
    return application(root / wallet, wallet, entries, pre_fix=pre_fix)


def macos_package(package, temporary, *, pre_fix=False):
    mount = temporary / 'mount'
    mount.mkdir()
    subprocess.run(['hdiutil', 'attach', '-readonly', '-nobrowse', '-mountpoint', mount, package],
                   check=True, stdout=subprocess.DEVNULL)
    try:
        return application_tree(mount / 'RailOxide.app', 'dmg', pre_fix=pre_fix)
    finally:
        if subprocess.run(['hdiutil', 'detach', mount], stdout=subprocess.DEVNULL).returncode:
            subprocess.run(['hdiutil', 'detach', '-force', mount], check=True, stdout=subprocess.DEVNULL)


def measure_flatpak_repo(repo, inputs, *, pre_fix=False):
    target, hardware = target_key(inputs)
    arch = target.split('-')[0]
    branch = 'stable' if hardware else 'stable-no-hardware'
    ref = f'app/{FLATPAK_ID}/{arch}/{branch}'
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary) / 'checkout'
        subprocess.run(['ostree', f'--repo={repo}', 'checkout', '--user-mode', ref, root], check=True)
        outputs = application_tree(root / 'files', 'flatpak', pre_fix=pre_fix)
        metadata = root / 'metadata'
        require(stat.S_ISREG(metadata.lstat().st_mode), 'Flatpak metadata')
        outputs['permissions'] = metadata.read_bytes().decode('utf-8')
        return outputs


def flatpak_package(package, inputs, temporary, *, pre_fix=False):
    # Import the bundle's own ref. Overriding it would mask a swapped variant.
    repo = temporary / 'repo'
    subprocess.run(['ostree', f'--repo={repo}', 'init', '--mode=archive-z2'], check=True)
    subprocess.run(['flatpak', 'build-import-bundle', '--no-update-summary', repo, package],
                   check=True, stdout=subprocess.DEVNULL)
    return measure_flatpak_repo(repo, inputs, pre_fix=pre_fix)


def measure_package(package, inputs, *, pre_fix=False):
    package = Path(package)
    kind = package_kind(inputs)
    outputs = {'packageKind': kind, 'packageName': package.name, 'packageSha256': file_sha256(package)}
    validate_package(outputs, kind)
    with tempfile.TemporaryDirectory() as temporary:
        if kind == 'zip':
            outputs.update(windows_package(package, Path(temporary), pre_fix=pre_fix))
        elif kind == 'dmg':
            outputs.update(macos_package(package, Path(temporary), pre_fix=pre_fix))
        else:
            outputs.update(flatpak_package(package, inputs, Path(temporary), pre_fix=pre_fix))
    inventory(outputs, kind)
    return outputs
