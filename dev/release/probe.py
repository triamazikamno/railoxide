"""Measure reachable controls online and require immediate denial in a build child."""

import argparse
import errno
import ipaddress
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time
import urllib.request


HOST = 'static.crates.io'
FAMILIES = {'IPv4': socket.AF_INET, 'IPv6': socket.AF_INET6}
DENIAL = {'darwin': (errno.EPERM, 'EPERM'), 'win32': (10013, 'WSAEACCES'),
          'linux': (errno.ENETUNREACH, 'ENETUNREACH')}
NO_ROUTE = {errno.ENETUNREACH, errno.EHOSTUNREACH, 10051, 10065}
WSANO_DATA = 11004
RESOLVERS = {'IPv4': '1.1.1.1', 'IPv6': '2606:4700:4700::1111'}
# Standard recursive A query for static.crates.io.
DNS = bytes.fromhex('524f01000001000000000000') + b'\x06static\x06crates\x02io\0\0\1\0\1'


def record(message):
    print(message, flush=True)
    if path := os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(path, 'a', encoding='utf-8') as summary:
            print(message, file=summary, end='\n\n')


def attempt(family, ip, kind):
    tcp = kind == 'TCP'
    with socket.socket(FAMILIES[family], socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as sock:
        sock.settimeout(4)
        start = time.monotonic()
        try:
            if tcp:
                sock.connect((ip, 443))
            else:
                payload = DNS if kind == 'DNS' else b'\x00'
                sock.sendto(payload, destination(family, ip, kind))
        except OSError as error:
            return [getattr(error, 'winerror', None) or error.errno, time.monotonic() - start]
    return [0, time.monotonic() - start]


def no_external_route(family):
    # A UDP connect asks the OS to select a route without sending a packet.
    with socket.socket(FAMILIES[family], socket.SOCK_DGRAM) as sock:
        code = sock.connect_ex((RESOLVERS[family], 53))
    print(f'{family} lookup returned WSANO_DATA, UDP route check returned {code}', file=sys.stderr)
    return code in NO_ROUTE


def resolve_control(family):
    try:
        return socket.getaddrinfo(HOST, 443, FAMILIES[family], socket.SOCK_STREAM)[0][4][0]
    except socket.gaierror as error:
        # Windows can return no AAAA record on IPv4-only runners.
        if error.errno == WSANO_DATA and no_external_route(family):
            return None
        raise


def control_address(family):
    ip = resolve_control(family)
    if ip is None:
        return None
    if not ipaddress.ip_address(ip).is_global:
        raise RuntimeError('control must use an external address')
    code, _ = attempt(family, ip, 'TCP')
    if code in NO_ROUTE:
        return None
    if code != 0:
        raise RuntimeError(f'inconclusive {family} control (error {code})')
    return ip


def system_lookup():
    try:
        socket.getaddrinfo(HOST, 443)
        return 'resolved'
    except socket.gaierror:
        return 'unresolved'


def destination(family, ip, kind):
    return (RESOLVERS[family], 53) if kind == 'DNS' else (ip, 443)


def windows_datagrams(path):
    # Winsock can queue a datagram before the firewall drops it. The runner
    # must independently confirm a WFP block for every returned endpoint.
    endpoints = []
    for family, ip in reachable_addresses(Path(path)):
        for kind in ('UDP', 'DNS'):
            code, seconds = attempt(family, ip, kind)
            if code not in (0, DENIAL['win32'][0]) or seconds >= 1:
                raise RuntimeError(f'inconclusive {family} {kind} send (error {code})')
            endpoints.append(list(destination(family, ip, kind)))
    return endpoints


def restricted_attempts(family, ip, *kinds):
    return {kind: attempt(family, ip, kind) for kind in kinds}


def run_child(*args):
    result = subprocess.run([sys.executable, __file__, 'child', *args], check=True,
                            timeout=10, stdout=subprocess.PIPE, text=True)
    return json.loads(result.stdout)


def control(path, target):
    root = Path(__file__).resolve().parents[2]
    sha = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()
    record(f'### Network control for {target} at {sha}')
    addresses = {}
    for family in FAMILIES:
        addresses[family] = run_child('control', family)
        record(f'{family} control: {addresses[family] or "unavailable (no route)"}')
    if not any(addresses.values()):
        raise RuntimeError('no reachable control')
    path.write_text(json.dumps(addresses), encoding='utf-8')


def check_denial(family, ip, kinds):
    expected, label = DENIAL[sys.platform]
    results = run_child('check', family, ip, *kinds)
    for kind in kinds:
        code, seconds = results[kind]
        if code != expected or seconds >= 1:
            raise RuntimeError(f'{family} {kind}: expected immediate {label}, got {code} after {seconds:.3f}s')
        record(f'{family} {kind}: {label} after {seconds:.3f}s')


def check_proxies():
    proxies = urllib.request.getproxies()
    proxies.pop('no', None)  # NO_PROXY lists exclusions.
    if proxies:
        raise RuntimeError('configured proxy detected')
    record('No configured proxy detected.')


def reachable_addresses(path):
    addresses = json.loads(path.read_text(encoding='utf-8'))
    if addresses.keys() != FAMILIES.keys() or not any(addresses.values()):
        raise RuntimeError('missing control evidence')
    return [(family, ip) for family, ip in addresses.items() if ip is not None]


def check(path, kinds=('TCP', 'UDP', 'DNS')):
    check_proxies()
    for family, ip in reachable_addresses(path):
        check_denial(family, ip, kinds)
    if sys.platform == 'win32':
        record('Windows DNS Client: ' + run_child('resolve') + ' (outside the build SID rule)')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['control', 'check', 'check-tcp', 'child'])
    parser.add_argument('args', nargs='+')
    options = parser.parse_args()
    if options.action == 'child':
        actions = {'control': control_address, 'resolve': system_lookup, 'check': restricted_attempts,
                   'windows-datagrams': windows_datagrams}
        print(json.dumps(actions[options.args[0]](*options.args[1:])))
    else:
        try:
            if options.action == 'control':
                control(Path(options.args[0]), *options.args[1:])
            elif options.action == 'check-tcp':
                check(Path(options.args[0]), ('TCP',))
            else:
                check(Path(options.args[0]))
        except Exception:
            record(f'Network {options.action} failed. See the job log.')
            raise
