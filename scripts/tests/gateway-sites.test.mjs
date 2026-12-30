import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

const source = await readFile(new URL('../../extensions/railoxide/gateway-sites.js', import.meta.url), 'utf8');
const { createSites } = await import(`data:text/javascript,${encodeURIComponent(source)}`);
const flush = () => new Promise(setImmediate);
const wildcard = ['http://*/*', 'https://*/*'];
const loopback = 'http://127.0.0.1/*';
const current = { origin: 'https://example.test', token: 'current', id: 1, documentId: 'original' };
const enable = { action: 'enable', token: current.token };
const individual = { action: 'individual' };

// Chromium drops trailing dots from extension match patterns, including port-specific ones.
const browserPattern = pattern => pattern.replace(/\.+(?=(:\d+)?\/\*$)/, '');

function covers(patterns, host) {
  return patterns.has(host) || patterns.has(host.replace(/:\d+\/\*$/, '/*')) ||
    patterns.has(host.split(':')[0] + '://*/*');
}

function browser() {
  const events = [];
  function event() {
    const handlers = [];
    events.push(handlers);
    return { addListener(handler) { handlers.push(handler); }, fire() { handlers.forEach(handle => handle()); } };
  }
  const granted = new Set([loopback]);
  const changes = [];
  const data = {}, session = {};
  function area(values) {
    return {
      async get() { return structuredClone(values); },
      async set(value) { Object.assign(values, structuredClone(value)); },
      async remove(key) { delete values[key]; },
    };
  }
  const registrations = new Map();
  const chrome = {
    extension: { async isAllowedIncognitoAccess() { return false; } },
    runtime: { onInstalled: event(), onStartup: event() },
    permissions: {
      onAdded: event(), onRemoved: event(),
      async getAll() { return { origins: [...granted] }; },
      async request({ origins }) {
        changes.push(['request', ...origins]);
        origins.forEach(origin => granted.add(browserPattern(origin)));
        this.onAdded.fire();
        return true;
      },
      async remove({ origins }) {
        changes.push(['remove', ...origins]);
        const removed = new Set(origins.map(browserPattern));
        for (const host of granted) if (covers(removed, host)) granted.delete(host);
        this.onRemoved.fire();
        return true;
      },
      async contains({ origins }) {
        return origins.every(host => covers(granted, browserPattern(host)));
      },
    },
    scripting: {
      async getRegisteredContentScripts({ ids }) { return [...registrations.values()].filter(s => ids.includes(s.id)); },
      async registerContentScripts(scripts) {
        for (const script of scripts) {
          assert.ok(!registrations.has(script.id));
          registrations.set(script.id, script);
        }
      },
      async updateContentScripts(scripts) {
        for (const script of scripts) {
          // Brave appends an updated script after the other registrations.
          assert.ok(registrations.delete(script.id));
          registrations.set(script.id, script);
        }
      },
      async unregisterContentScripts({ ids }) { ids.forEach(id => registrations.delete(id)); },
    },
    storage: { local: area(data), session: area(session) },
  };
  function worker(endpoint = null) {
    for (const handlers of events) handlers.length = 0;
    const tabs = new Set();
    const bridge = {
      origins: () => [...tabs],
      status: tab => ({ loaded: tabs.has(tab.origin) }),
      restrict(keep) { for (const origin of tabs) if (!keep(origin)) tabs.delete(origin); },
      paused: false, pause() { this.paused = true; }, resume() { this.paused = false; },
    };
    const activated = [];
    const sites = createSites({ chrome, bridge, endpoint: () => endpoint, changed() {}, activate: async tab => activated.push(tab) });
    return { ...sites, tabs, bridge, activated };
  }
  return { chrome, worker, registrations, changes, granted, data };
}

test('choices survive a worker restart and keep origin policy stricter than host permission', async () => {
  const h = browser();
  h.granted.add('https://example.test/*');
  const sites = h.worker();
  await sites.initialize();
  assert.equal(await sites.allowed(current.origin), false);
  assert.equal(h.registrations.size, 0);
  await sites.command(enable, current);
  const [temporary] = h.registrations.values();
  assert.equal(temporary.persistAcrossSessions, true);
  temporary.persistAcrossSessions = false;
  const reopened = h.worker();
  await reopened.initialize();
  assert.equal(await reopened.allowed(new URL('https://EXAMPLE.test:443/other').origin), true);
  for (const other of ['https://example.test:9443', 'http://example.test', 'https://other.example.test']) {
    assert.equal(await reopened.allowed(other), false);
  }
  assert.equal(h.registrations.size, 1);
  const [script] = h.registrations.values();
  assert.deepEqual(script.matches, ['https://example.test/*']);
  assert.equal(script.persistAcrossSessions, true);
  assert.equal(script.allFrames, false);
  assert.equal(script.world, 'ISOLATED');
  assert.equal(script.runAt, 'document_start');
  // Allowing private windows adds the dormant Tor launcher on exactly the
  // same hosts. Removing the last choice must retire both registrations.
  h.chrome.extension.isAllowedIncognitoAccess = async () => true;
  await reopened.refresh();
  const [receiver, launcher] = h.registrations.values();
  assert.equal(receiver.js[0], 'gateway-tor-receiver.js');
  assert.equal(launcher.world, 'MAIN');
  assert.deepEqual(launcher.matches, script.matches);
  assert.equal(launcher.allFrames, false);
  // A pair left in reverse order has matching files but loses the one-shot handoff.
  await h.chrome.scripting.updateContentScripts([receiver]);
  await reopened.refresh();
  assert.deepEqual([...h.registrations.values()], [receiver, launcher]);
  assert.equal(await reopened.allowed('https://example.test:9443'), false);
  await reopened.command({ action: 'remove', origin: current.origin });
  assert.equal(h.registrations.size, 0);
});

test('browser access to one saved port admits and retains only that origin', async () => {
  const h = browser();
  const origin = current.origin + ':8443';
  h.data.gatewaySites = { all: false, origins: [origin, current.origin] };
  h.granted.add(origin + '/*');
  const sites = h.worker();
  await sites.initialize();
  assert.equal(await sites.allowed(origin), true);
  assert.equal(await sites.allowed(current.origin), false);
  sites.tabs.add(origin);
  h.chrome.permissions.onAdded.fire();
  await flush();
  assert.ok(sites.tabs.has(origin));
  assert.deepEqual(sites.snapshot({ origin }).missing, [current.origin]);
  // URL.origin strips explicit default ports, browser permission patterns need not.
  h.granted.add(current.origin + ':443/*');
  h.chrome.permissions.onAdded.fire();
  await flush();
  assert.equal(await sites.allowed(current.origin), true);
  assert.deepEqual(sites.snapshot(current).missing, []);
});

test('a late permission answer saves only the origin confirmed by the current token', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.initialize();
  await sites.command({ ...enable, token: 'stale' }, current);
  assert.deepEqual(h.changes, []);
  h.chrome.permissions.request = async () => false;
  await sites.command(enable, current);
  h.granted.add('https://example.test/*');
  h.chrome.permissions.onAdded.fire();
  await flush();
  assert.equal(await sites.allowed(current.origin), false);
  let grant;
  h.chrome.permissions.request = () => new Promise(resolve => { grant = resolve; });
  const result = sites.command(enable, current);
  const other = { origin: 'https://other.example.test', token: 'new' };
  assert.equal(sites.snapshot(other).busy, true);
  grant(true);
  await result;
  assert.equal(await sites.allowed(current.origin), true);
  assert.equal(await sites.allowed(other.origin), false);
  assert.deepEqual(sites.activated, [current]);
});

test('a permission recheck refuses a reduction without reporting that the site was hidden', async () => {
  const remove = { action: 'remove', origin: current.origin };
  for (const [all, command] of [[false, remove], [true, remove], [true, individual]]) {
    const h = browser();
    const sites = h.worker();
    await sites.initialize();
    await sites.command(enable, current);
    if (all) await sites.command({ action: 'all' });
    let finish;
    const check = new Promise(resolve => { finish = resolve; });
    const { permissions } = h.chrome;
    const contains = permissions.contains;
    permissions.contains = async query => { await check; return contains(query); };
    permissions.onAdded.fire();
    assert.equal(await sites.command(command), 'busy');
    assert.deepEqual(h.data.gatewaySites, { all, origins: [current.origin] });
    finish();
    await flush();
    const notice = await sites.command(command);
    const stillVisible = all && command === remove;
    assert.equal(notice, stillVisible ? undefined : 'hidden');
    assert.deepEqual(h.data.gatewaySites, { all: stillVisible, origins: command === remove ? [] : [current.origin] });
  }
});

test('one switch-off click narrows access without retiring saved pages on permission notifications', async () => {
  const h = browser();
  const endpoint = 'http://desktop.test/*';
  const sites = h.worker(endpoint);
  await sites.initialize();
  await sites.command(enable, current);
  await sites.command({ action: 'all' });
  const other = { ...current, origin: 'https://second.test' };
  await sites.command(enable, other);
  assert.deepEqual(sites.activated, [current], 'Keep this site leaves the open document untouched');
  const excluded = 'https://third.test';
  for (const origin of [current.origin, other.origin, excluded]) sites.tabs.add(origin);
  assert.equal(await sites.allowed(excluded), true);
  const initial = h.changes.length;
  const finish = sites.command(individual);
  const needed = [endpoint, loopback, 'https://example.test/*', 'https://second.test/*'];
  assert.deepEqual(h.changes[initial], ['remove', ...wildcard]);
  assert.deepEqual(new Set(h.changes[initial + 1].slice(1)), new Set(needed));
  assert.equal(sites.tabs.has(excluded), false);
  assert.equal(sites.bridge.paused, true);
  await finish;
  h.chrome.permissions.onRemoved.fire();
  await flush();
  assert.equal(sites.bridge.paused, false);
  assert.deepEqual(h.granted, new Set(needed));
  assert.deepEqual(sites.tabs, new Set([current.origin, other.origin]));
  assert.equal(await sites.allowed(excluded), false);
  assert.equal(await sites.allowed('http://desktop.test'), false);
  assert.equal(await sites.allowed(other.origin), true);
  h.granted.delete('https://second.test/*');
  h.chrome.permissions.onRemoved.fire();
  await flush();
  assert.deepEqual(sites.tabs, new Set([current.origin]));
  assert.deepEqual(sites.snapshot(other).missing, [other.origin]);
  await sites.command({ action: 'restore' });
  assert.equal(await sites.allowed(other.origin), true);
});

test('switch-off keeps individual visibility even when wildcard cleanup fails', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.initialize();
  await sites.command({ action: 'all' });
  const remove = h.chrome.permissions.remove;
  h.chrome.permissions.remove = async () => { throw new Error('removal failed'); };
  await sites.command(individual);
  assert.equal(await sites.allowed(current.origin), false);
  assert.equal(sites.snapshot(current).cleanup, true);
  h.chrome.permissions.remove = remove;
  await sites.command({ action: 'retry' });
  assert.deepEqual(h.granted, new Set([loopback]));
  assert.equal(sites.snapshot(current).cleanup, false);
});

test('declining a loopback retry preserves a live site and a custom endpoint', async () => {
  const h = browser();
  const endpoint = 'http://desktop.test/*';
  h.granted.add(endpoint);
  const sites = h.worker(endpoint);
  await sites.initialize();
  await sites.command(enable, current);
  sites.tabs.add(current.origin);
  h.granted.delete(loopback);
  h.chrome.permissions.onRemoved.fire();
  await flush();
  assert.equal(sites.snapshot(current).cleanup, true);
  h.chrome.permissions.request = async () => false;
  await sites.command({ action: 'retry' });
  assert.equal(await sites.allowed(current.origin), true);
  assert.ok(sites.tabs.has(current.origin));
  assert.ok(h.granted.has(endpoint));
  assert.equal(sites.snapshot(current).cleanup, true);
});

test('correcting broad browser access clears cleanup and leaves revoked sites restorable', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.initialize();
  await sites.command(enable, current);
  wildcard.forEach(pattern => h.granted.add(pattern));
  h.chrome.permissions.onAdded.fire();
  await flush();
  assert.equal(sites.snapshot(current).cleanup, true);
  wildcard.forEach(pattern => h.granted.delete(pattern));
  h.granted.delete('https://example.test/*');
  h.chrome.permissions.onRemoved.fire();
  await flush();
  const view = sites.snapshot(current);
  assert.equal(view.cleanup, false);
  assert.equal(view.error, '');
  assert.deepEqual(view.missing, [current.origin]);
});

test('a denied loopback replacement still offers cleanup after the worker goes idle', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.initialize();
  await sites.command(enable, current);
  await sites.command({ action: 'all' });
  const request = h.chrome.permissions.request;
  h.chrome.permissions.request = async () => false;
  await sites.command(individual);
  const reopened = h.worker();
  await reopened.initialize();
  assert.equal(reopened.snapshot(current).cleanup, true);
  h.chrome.permissions.request = request;
  await reopened.command({ action: 'retry' });
  assert.equal(reopened.snapshot(current).cleanup, false);
  assert.deepEqual(h.granted, new Set([loopback]));
  assert.deepEqual(reopened.snapshot(current).missing, [current.origin]);
  await reopened.command({ action: 'restore' });
  assert.deepEqual(h.granted, new Set([loopback, 'https://example.test/*']));
});

test('gateway Retry leaves a browser-revoked saved site blocked until Restore', async () => {
  const h = browser();
  const endpoint = 'http://desktop.test/*';
  h.granted.add(endpoint);
  const sites = h.worker(endpoint);
  await sites.initialize();
  await sites.command(enable, current);
  h.granted.delete(endpoint);
  h.granted.delete('https://example.test/*');
  h.chrome.permissions.onRemoved.fire();
  await flush();
  assert.equal(sites.snapshot(current).cleanup, true);
  await sites.command({ action: 'retry' });
  assert.deepEqual(h.changes.at(-1), ['request', endpoint]);
  assert.equal(sites.snapshot(current).cleanup, false);
  assert.equal(await sites.allowed(current.origin), false);
  await sites.command({ action: 'restore' });
  assert.equal(await sites.allowed(current.origin), true);
});

test('a missing custom gateway still offers Retry after loopback returns and the worker goes idle', async () => {
  const h = browser();
  const endpoint = 'http://desktop.test/*';
  const sites = h.worker(endpoint);
  await sites.initialize();
  await sites.command({ action: 'all' });
  const request = h.chrome.permissions.request;
  h.chrome.permissions.request = async () => false;
  await sites.command(individual);
  h.chrome.permissions.request = request;
  await sites.command(enable, { ...current, origin: 'http://127.0.0.1:8000' });
  assert.deepEqual(h.granted, new Set([loopback]));
  const reopened = h.worker(endpoint);
  await reopened.initialize();
  assert.equal(reopened.snapshot(current).cleanup, true);
  assert.ok(reopened.snapshot(current).error);
  await reopened.command({ action: 'retry' });
  assert.equal(reopened.snapshot(current).cleanup, false);
  assert.ok(h.granted.has(endpoint));
  assert.equal(await reopened.allowed('http://desktop.test'), false);
});

test('a confirmation after a failed settings read reports the missed change and waits for Retry', async () => {
  const h = browser();
  const saved = 'https://saved.test';
  h.data.gatewaySites = { all: false, origins: [saved] };
  const sites = h.worker();
  const read = h.chrome.storage.local.get;
  h.chrome.storage.local.get = async () => { throw new Error('unavailable'); };
  await sites.initialize();
  const loadError = sites.snapshot(current).error;
  h.chrome.storage.local.get = read;
  for (const command of [enable, { action: 'all' }]) {
    await sites.command(command, current);
    const state = sites.snapshot(current);
    assert.ok(state.error);
    assert.notEqual(state.error, loadError);
    assert.equal(state.retry, true);
    assert.deepEqual(h.changes, []);
  }
  await sites.command({ action: 'retry' });
  assert.deepEqual(sites.snapshot(current).origins, [saved]);
  assert.equal(sites.snapshot(current).error, '');
  await sites.command(enable, current);
  assert.deepEqual(h.data.gatewaySites, { all: false, origins: [saved, current.origin] });
});

test('failed reads retry on admission, while malformed choices clear a stale registration', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.command(enable, current);
  assert.deepEqual(h.changes, []);
  await sites.initialize();
  await sites.command(enable, current);
  const reopened = h.worker();
  const read = h.chrome.storage.local.get;
  h.chrome.storage.local.get = async () => { throw new Error('unavailable'); };
  await reopened.initialize();
  assert.equal(reopened.snapshot(current).retry, true);
  await assert.rejects(reopened.allowed(current.origin));
  h.chrome.storage.local.get = read;
  assert.equal(await reopened.allowed(current.origin), true);
  h.data.gatewaySites = { all: true, origins: ['https://example.test/invalid'] };
  const invalid = h.worker();
  await invalid.initialize();
  assert.equal(await invalid.allowed(current.origin), false);
  assert.equal(h.registrations.size, 0);
});

test('registration failure rolls back an enable, while removal takes effect before cleanup succeeds', async () => {
  const h = browser();
  const sites = h.worker();
  const api = h.chrome.scripting;
  await sites.initialize();
  await sites.command(enable, current);
  const update = api.updateContentScripts;
  const fail = async () => { throw new Error('scripting failed'); };
  api.updateContentScripts = fail;
  const other = { ...current, origin: 'https://other.test' };
  await sites.command(enable, other);
  assert.ok(sites.snapshot(other).error);
  assert.equal(await sites.allowed(other.origin), false);
  assert.equal(h.granted.has('https://other.test/*'), false);
  assert.deepEqual(h.data.gatewaySites.origins, [current.origin]);
  api.updateContentScripts = update;
  await sites.command(enable, other);
  api.updateContentScripts = fail;
  await sites.command({ action: 'remove', origin: current.origin });
  assert.equal(await sites.allowed(current.origin), false);
  assert.equal(sites.snapshot(other).retry, true);
  api.updateContentScripts = update;
  await sites.command({ action: 'retry' });
  assert.deepEqual([...h.registrations.values()][0].matches, ['https://other.test/*']);
  assert.equal(sites.snapshot(other).retry, false);
});

test('a failed save preserves pre-existing browser access on another port and reports remaining access', async () => {
  const h = browser();
  const port = 'https://example.test:8443/*';
  h.granted.add(port);
  const sites = h.worker();
  await sites.initialize();
  h.chrome.storage.local.set = async () => { throw new Error('disk full'); };
  await sites.command(enable, current);
  assert.ok(h.granted.has(port));
  assert.equal(await sites.allowed(current.origin), false);
  assert.match(sites.snapshot(current).error, /browser/i);
  assert.equal(h.registrations.size, 0);
});

test('two ports share one registration and removing the last preserves endpoint permission', async () => {
  const h = browser();
  const endpoint = 'https://example.test/*';
  const sites = h.worker(endpoint);
  const alternate = { ...current, origin: current.origin + ':1234' };
  await sites.initialize();
  await sites.command(enable, current);
  await sites.command(enable, alternate);
  assert.deepEqual([...h.registrations.values()][0].matches, [endpoint]);
  await sites.command({ action: 'remove', origin: current.origin });
  assert.equal(await sites.allowed(current.origin), false);
  assert.equal(await sites.allowed(alternate.origin), true);
  await sites.command({ action: 'remove', origin: alternate.origin });
  assert.equal(h.granted.has(endpoint), true);
  assert.equal(await sites.allowed(alternate.origin), false);
});

test('a trailing dot separates site choices but shares browser access with sites and the gateway', async () => {
  const h = browser();
  const sites = h.worker();
  const dotted = { ...current, origin: current.origin + '.' };
  await sites.initialize();
  await sites.command(enable, current);
  assert.equal(await sites.allowed(dotted.origin), false);
  await sites.command(enable, dotted);
  sites.tabs.add(current.origin);
  sites.tabs.add(dotted.origin);
  await sites.command({ action: 'remove', origin: dotted.origin });
  assert.equal(await sites.allowed(dotted.origin), false);
  assert.equal(await sites.allowed(current.origin), true);
  assert.deepEqual(sites.tabs, new Set([current.origin]));

  const endpoint = dotted.origin + '/*';
  const reopened = h.worker(endpoint);
  await reopened.initialize();
  await reopened.command({ action: 'remove', origin: current.origin });
  assert.equal(await reopened.hasAccess(endpoint), true);
  assert.equal(await reopened.allowed(current.origin), false);
});

test('partial replacement retires only pages without access and never re-enables all sites', async () => {
  const h = browser();
  const sites = h.worker();
  const lost = { ...current, origin: 'https://lost.test' };
  await sites.initialize();
  await sites.command(enable, current);
  await sites.command(enable, lost);
  await sites.command({ action: 'all' });
  sites.tabs.add(current.origin);
  sites.tabs.add(lost.origin);
  const request = h.chrome.permissions.request;
  h.chrome.permissions.request = async () => {
    h.granted.add(loopback);
    h.granted.add('https://example.test/*');
    return false;
  };
  await sites.command(individual);
  assert.deepEqual(sites.tabs, new Set([current.origin]));
  assert.equal(sites.snapshot(lost).cleanup, true);
  assert.equal(sites.snapshot(lost).enabled, false);
  assert.equal(h.data.gatewaySites.all, false);
  h.chrome.permissions.request = request;
  await sites.command({ action: 'all' });
  assert.equal(sites.snapshot(lost).cleanup, false);
});

test('after wildcard revocation a newly admitted page reflects its remaining narrow access', async () => {
  const h = browser();
  const blocked = 'http://example.test';
  const fresh = { origin: 'http://127.0.0.1:8000' };
  h.data.gatewaySites = { all: false, origins: [blocked, 'http://127.0.0.1:9000'] };
  const sites = h.worker();
  await sites.initialize();
  await sites.command({ action: 'all' });
  h.granted.delete('http://*/*');
  h.chrome.permissions.onRemoved.fire();
  await flush();
  assert.equal(sites.snapshot({ origin: blocked }).enabled, false);
  assert.equal(await sites.allowed(blocked), false);
  assert.deepEqual(new Set(sites.snapshot(fresh).missing), new Set(['http://*/*', blocked]));
  assert.equal(await sites.allowed(fresh.origin), true);
  assert.equal(sites.snapshot(fresh).enabled, true);
  sites.tabs.add(fresh.origin);
  assert.equal(sites.snapshot(fresh).enabled, true);
});

test('failed removal survives worker replacement while another port retains host access', async () => {
  const h = browser();
  const sites = h.worker();
  await sites.initialize();
  await sites.command(enable, current);
  const other = { ...current, origin: current.origin + ':1234' };
  await sites.command(enable, other);
  sites.tabs.add(current.origin);
  const write = h.chrome.storage.local.set;
  h.chrome.storage.local.set = async () => { throw new Error('disk full'); };
  await sites.command({ action: 'remove', origin: current.origin });
  assert.equal(sites.tabs.size, 0);
  assert.equal(sites.snapshot(current).retry, true);
  assert.equal(await sites.allowed(current.origin), false);
  const reopened = h.worker();
  await reopened.initialize();
  assert.equal(await reopened.allowed(current.origin), false);
  assert.equal(await reopened.allowed(other.origin), true);
  assert.equal(reopened.snapshot(current).retry, true);
  assert.ok(reopened.snapshot(current).error);
  h.chrome.storage.local.set = write;
  await reopened.command({ action: 'retry' });
  assert.deepEqual(h.data.gatewaySites.origins, [other.origin]);
  const saved = h.worker();
  await saved.initialize();
  assert.equal(saved.snapshot(current).retry, false);
  assert.equal(await saved.allowed(current.origin), false);
});
