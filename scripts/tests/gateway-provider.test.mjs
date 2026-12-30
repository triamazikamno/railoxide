import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { webcrypto } from 'node:crypto';
import test from 'node:test';
import vm from 'node:vm';

const read = name => readFile(new URL(`../../extensions/railoxide/${name}`, import.meta.url), 'utf8');
const { createPageBridge } = await import(`data:text/javascript,${encodeURIComponent(await read('gateway-page-bridge.js'))}`);
const providerSource = await read('gateway-provider.js');
const contentSource = await read('gateway-content.js');
const channel = 'railoxide-provider-v2';
const flush = () => new Promise(setImmediate);
function event() {
  const listeners = new Set();
  return { addListener: listener => listeners.add(listener), fire: value => { for (const listener of listeners) listener(value); } };
}
function bridgeHarness({ allowed = async () => true, inject = async () => {}, offline = false } = {}) {
  let owner = offline ? null : { generation: 1, locked: false };
  let frameHook;
  const frames = new Map();
  const sent = [];
  const navigation = { onCommitted: event(), onHistoryStateUpdated: event(), onReferenceFragmentUpdated: event(),
    async getFrame(query) { await frameHook?.(); return frames.get(query.documentId); } };
  const bridge = createPageBridge({ chrome: { runtime: { id: 'extension' }, webNavigation: navigation }, crypto: webcrypto,
    send: (session, value) => sent.push({ session, ...value }), sendRoom: () => Infinity, session: () => owner,
    preferences: () => ({ takeover: false, metamask: false }), allowed, inject, changed() {} });
  const urlOrigin = url => { try { return new URL(url).origin; } catch { return 'null'; } };
  function port(url = 'https://example.test/path?query#fragment', frameId = 0, id = webcrypto.randomUUID(),
    origin = urlOrigin(url), tabId = frames.size + 1, documentLifecycle = 'active') {
    const sender = { id: 'extension', tab: { id: tabId }, frameId, documentId: id, url, origin, documentLifecycle };
    frames.set(id, { documentId: id, documentLifecycle: 'active', url });
    const result = { name: 'gateway-provider-v1', sender, messages: [], onMessage: event(), onDisconnect: event(),
      postMessage(value) { this.messages.push(structuredClone(value)); },
      disconnect() { this.closed = true; this.onDisconnect.fire(); } };
    bridge.connect(result);
    return result;
  }
  return { bridge, sent, navigation, port, frames, get owner() { return owner; },
    reconnect() { bridge.retire(); owner = { generation: 1, locked: false }; bridge.authenticated(); },
    hook(value) { frameHook = value; },
    state(document, document_generation = 0, accounts = [], invalidation_code) {
      bridge.receive(owner, { type: 'provider_state', document, generation: owner.generation, document_generation, invalidation_code, accounts, chain_id: '0x1' });
    } };
}

test('page input cannot dispatch UI methods or replace browser identity and params', async () => {
  const h = bridgeHarness();
  const p = h.port('https://EXAMPLE.test:443/path?query#fragment');
  await flush();
  const registration = h.sent[0];
  assert.equal(registration.url, 'https://example.test');
  for (const method of ['pair', 'configure', 'retry', 'preferences', 'resolve_connect', 'eth_subscribe', 'eth_sendRawTransaction', 'eth_sign', 'debug_traceCall']) {
    p.onMessage.fire({ id: method, method, type: 'pair', code: '123456' });
    assert.equal(p.messages.at(-1).error.code, 4200);
  }
  assert.equal(h.sent.length, 1);
  const params = [{ input: '0x00', future: { unchanged: true } }, { blockHash: '0x01' }];
  p.onMessage.fire({ id: 'page-id', method: 'eth_call', params, type: 'configure', document: 'forged', url: 'https://forged.test', peer: 'forged' });
  await flush();
  const wire = h.sent.at(-1);
  assert.equal(wire.document, registration.document);
  assert.notEqual(wire.request_id, 'page-id');
  assert.equal(wire.type, 'provider_request');
  assert.deepEqual(wire.params, params);
  assert.equal(Object.hasOwn(wire, 'url'), false);
});

test('navigation preserves matching documents but retires replaced documents and changed origins', async () => {
  const h = bridgeHarness();
  const old = h.port();
  await flush();
  const oldDocuments = h.sent.map(value => value.document);
  const p = h.port(old.sender.url, 0, undefined, undefined, old.sender.tab.id);
  await flush();
  const document = h.sent.at(-1).document;
  h.state(document);
  p.onMessage.fire({ id: 'sent', method: 'eth_blockNumber' });
  await flush();
  const request = h.sent.at(-1);
  const navigation = { tabId: 1, frameId: 0, documentId: p.sender.documentId,
    documentLifecycle: 'active', url: p.sender.url };
  h.navigation.onCommitted.fire(navigation);
  assert.equal(old.closed, true);
  assert.equal(p.closed, undefined);
  assert.deepEqual(h.sent.filter(value => value.type === 'unregister_document').map(value => value.document), oldDocuments);
  h.navigation.onHistoryStateUpdated.fire(navigation);
  h.navigation.onReferenceFragmentUpdated.fire(navigation);
  h.navigation.onHistoryStateUpdated.fire({ ...navigation, documentId: old.sender.documentId, url: 'https://example.test/old' });
  assert.equal(p.closed, undefined);
  assert.equal(p.messages.some(value => value.type === 'response'), false);
  let release;
  h.hook(() => new Promise(resolve => { release = resolve; }));
  p.onMessage.fire({ id: 'attesting', method: 'eth_getBalance' });
  h.navigation.onReferenceFragmentUpdated.fire({ ...navigation, url: 'https://other.test/path' });
  assert.equal(p.closed, true);
  assert.equal(h.sent.at(-1).type, 'unregister_document');
  assert.equal(h.sent.at(-1).document, document);
  assert.deepEqual(p.messages.filter(value => value.type === 'response').map(value => value.error.code), [4900, 4900]);
  const before = p.messages.length;
  release(); await flush();
  h.bridge.receive(h.owner, { type: 'provider_response', document, request_id: request.request_id,
    generation: 1, document_generation: 0, result: 'stale' });
  assert.equal(p.messages.length, before);
  assert.equal(h.sent.filter(value => value.type === 'provider_request').length, 1);
});

test('fresh ports attest current origins and preserve provider promises across hash and history navigation', async () => {
  const h = bridgeHarness();
  const initialUrl = 'https://swap.cow.fi/';
  const p = h.port(initialUrl, 0);
  const frame = h.frames.get(p.sender.documentId);
  frame.url = `${initialUrl}#/1/swap/WETH/USDC`;
  await flush();
  assert.equal(p.closed, undefined);
  const registration = h.sent.at(-1);
  assert.equal(registration.url, 'https://swap.cow.fi');
  const provider = page();
  let delivered = 0;
  const deliver = () => { for (; delivered < p.messages.length; delivered += 1) provider.deliver(p.messages[delivered]); };
  deliver();
  h.state(registration.document, 0, ['account']);
  deliver();
  const events = [];
  for (const name of ['accountsChanged', 'chainChanged', 'disconnect']) provider.provider.on(name, () => events.push(name));
  const pending = ['eth_requestAccounts', 'eth_call'].map(method => {
    const promise = provider.provider.request({ method });
    p.onMessage.fire(provider.outbound.at(-1));
    return promise;
  });
  const result = Promise.all(pending);
  // Attach a rejection handler before exercising navigation, including failing regressions.
  result.catch(() => {});
  await flush();
  const requests = h.sent.filter(value => value.type === 'provider_request');
  for (const [event, url] of [
    [h.navigation.onReferenceFragmentUpdated, `${initialUrl}#/1/swap/USDC/WETH`],
    [h.navigation.onHistoryStateUpdated, `${initialUrl}trade?chain=1#review`],
  ]) {
    frame.url = url;
    event.fire({ tabId: 1, frameId: 0, ...frame });
    deliver();
    assert.equal(p.closed, undefined);
    assert.equal(provider.provider.isConnected(), true);
    h.state(registration.document, 0, ['account']);
    deliver();
    assert.deepEqual(events, []);
    assert.equal(p.messages.some(value => value.type === 'response'), false);
    p.onMessage.fire({ id: url, method: 'eth_accounts' });
    await flush();
    assert.equal(h.sent.at(-1).type, 'provider_request');
    assert.equal(h.sent.at(-1).document, registration.document);
  }
  assert.equal(h.sent.filter(value => value.type === 'register_document').length, 1);
  assert.equal(h.sent.some(value => value.type === 'unregister_document'), false);
  for (const request of requests) h.bridge.receive(h.owner, {
    type: 'provider_response', document: registration.document, request_id: request.request_id,
    generation: 1, document_generation: 0, result: request.method === 'eth_call' ? '0x01' : ['account'],
  });
  deliver();
  assert.deepEqual(await result, [['account'], '0x01']);
});

test('excluded origins, frames and documents never get page access or desktop registration', async () => {
  const injected = [];
  const h = bridgeHarness({ allowed: origin => origin === 'https://example.test', inject: (...args) => injected.push(args) });
  const rejected = ['data:text/html,hello', 'about:blank', 'file:///tmp/page.html', 'ftp://example.test/page', 'blob:null/id', 'not a URL'].map(url => h.port(url));
  // A sandboxed document keeps the site's URL but has an opaque origin.
  rejected.push(h.port('https://example.test/sandboxed', undefined, undefined, 'null'));
  rejected.push(h.port('blob:https://example.test/document', 0), h.port('https://example.test/', 1),
    h.port('https://example.test:8443/'));
  const replaced = h.port();
  h.frames.get(replaced.sender.documentId).url = 'blob:https://example.test/document';
  rejected.push(replaced);
  await flush();
  assert.ok(rejected.every(port => port.closed));
  for (const p of rejected) assert.deepEqual(p.messages, [{ type: 'refused' }]);
  assert.deepEqual(h.sent, []);
  assert.deepEqual(injected, []);
  // A stale admission must not inject after the user removes the site while
  // the browser is still attesting a previously allowed document.
  let release;
  h.hook(() => new Promise(resolve => { release = resolve; }));
  const pending = h.port();
  await flush();
  h.bridge.restrict(() => false);
  h.hook(null);
  release();
  await flush();
  assert.deepEqual(pending.messages, [{ type: 'refused' }]);
  assert.deepEqual(injected, []);
  const enabled = h.port('https://example.test:443/path');
  await flush();
  assert.deepEqual(injected, [[enabled.sender.tab.id, enabled.sender.documentId]]);
  assert.equal(h.sent[0].url, 'https://example.test');
});

test('temporary admission failures stay silent and recover without a desktop session', async () => {
  let readFails = true;
  let injectFails = true;
  const h = bridgeHarness({ offline: true,
    allowed() { if (readFails) throw new Error('Storage unavailable'); return true; },
    inject() { if (injectFails) throw new Error('Injection failed'); } });
  const denied = h.port();
  await flush();
  readFails = false;
  const failed = h.port();
  await flush();
  injectFails = false;
  const occupied = Array.from({ length: 256 }, () => h.port());
  const full = h.port();
  await flush();
  for (const p of [denied, failed, full]) assert.deepEqual(p.messages, [{ type: 'retry' }]);
  occupied[0].disconnect();
  const admitted = h.port();
  await flush();
  assert.deepEqual(admitted.messages.map(message => message.type), ['admitted', 'preferences']);
  assert.deepEqual(h.sent, []);
});

test('policy retirement stops two tabs, drops delayed results and preserves a retained live bridge', async () => {
  const h = bridgeHarness();
  const p = h.port(); const q = h.port(); const retained = h.port('https://saved.test/');
  await flush();
  const [a, b, saved] = h.sent;
  const tab = port => ({ id: port.sender.tab.id, documentId: port.sender.documentId, origin: port.sender.origin });
  for (const doc of [a, b, saved]) h.state(doc.document, 0, ['account']);
  assert.deepEqual(h.bridge.status(tab(p)), { loaded: true, registered: true, accounts: ['account'] });
  for (const port of [p, q]) port.onMessage.fire({ id: 'pending', method: 'eth_requestAccounts' });
  await flush();
  const requests = h.sent.filter(message => message.type === 'provider_request');
  assert.equal(requests.length, 2);
  h.bridge.restrict(origin => origin === saved.url);
  h.bridge.pause();
  for (const port of [p, q]) {
    assert.equal(port.closed, true);
    assert.deepEqual(port.messages.filter(message => message.type === 'response').map(value => value.error.code), [4900]);
    assert.deepEqual(h.bridge.status(tab(port)), { loaded: false, registered: false, accounts: [] });
  }
  assert.deepEqual(h.sent.filter(message => message.type === 'unregister_document').map(value => value.document),
    [a.document, b.document]);
  const counts = [p, q, retained].map(port => port.messages.length);
  for (const request of requests) h.bridge.receive(h.owner, { ...request, type: 'provider_response',
    generation: 1, document_generation: 0, result: ['late'] });
  for (const doc of [a, b, saved]) h.state(doc.document, 1, ['changed']);
  retained.onMessage.fire({ id: 'live', method: 'eth_accounts' });
  const waiting = h.port('https://saved.test/new');
  await flush();
  assert.deepEqual([p, q, retained].map(port => port.messages.length), counts);
  assert.deepEqual(waiting.messages, []);
  assert.equal(h.sent.at(-1).type, 'unregister_document');
  h.bridge.resume();
  await flush();
  assert.deepEqual(retained.messages.at(-1).accounts, ['changed']);
  assert.ok(h.sent.some(message => message.type === 'provider_request' && message.document === saved.document));
  assert.equal(waiting.messages[0].type, 'admitted');
  h.reconnect();
  await flush();
  assert.ok(h.sent.slice(-2).every(message => message.type === 'register_document' && message.url === saved.url));
  assert.deepEqual([p.messages.length, q.messages.length], counts.slice(0, 2));
});

test('a network switch during permission replacement cannot rebind transactions or remote reads', async () => {
  const h = bridgeHarness();
  const port = h.port();
  await flush();
  const { document } = h.sent[0];
  const from = '0x1111111111111111111111111111111111111111';
  h.state(document, 1, [from]);
  const transact = id => port.onMessage.fire({ id, method: 'eth_sendTransaction', params: [{ from, to: from }] });
  const read = id => port.onMessage.fire({ id, method: 'eth_call', params: [{ to: from }, 'latest'] });
  h.bridge.pause();
  transact('before-switch');
  await flush();
  h.bridge.receive(h.owner, { type: 'provider_state', document, generation: 1, document_generation: 2,
    accounts: [from], chain_id: '0xa', invalidation_code: -32002 });
  transact('before-notification');
  read('read-before-notification');
  h.bridge.resume();
  await flush();
  const requests = () => h.sent.filter(message => message.type === 'provider_request').map(m => m.method);
  assert.deepEqual(requests(), []);
  assert.deepEqual(port.messages.filter(m => m.type === 'response').map(m => [m.id, m.error?.code]),
    [['before-switch', -32002], ['before-notification', -32002], ['read-before-notification', -32002]]);
  transact('after-notification');
  read('read-after-notification');
  await flush();
  assert.deepEqual(requests(), ['eth_sendTransaction', 'eth_call']);
});

test('revocation during permission replacement invalidates queued signatures and account state', async () => {
  const h = bridgeHarness();
  const port = h.port();
  await flush();
  const { document } = h.sent[0];
  h.state(document, 1, ['account']);
  port.onMessage.fire({ id: 'sign', method: 'personal_sign' });
  await flush();
  const request = h.sent.at(-1);
  const before = port.messages.length;
  h.bridge.pause();
  h.state(document, 1, ['account']);
  h.bridge.receive(h.owner, { type: 'provider_response', document, request_id: request.request_id,
    generation: 1, document_generation: 1, result: 'signature' });
  h.state(document, 2, [], 4100);
  assert.equal(port.messages.length, before);
  h.bridge.resume();
  await flush();
  const delivered = port.messages.slice(before);
  const replies = delivered.filter(message => message.type === 'response');
  assert.deepEqual(replies.map(m => [m.id, m.error?.code, m.result]), [['sign', 4100, undefined]]);
  assert.deepEqual(delivered.filter(m => m.type === 'state').map(m => m.accounts), [[]]);
});

test('a lock during permission replacement settles completed requests without replay or stale disclosure', async () => {
  const h = bridgeHarness();
  const port = h.port();
  await flush();
  const { document } = h.sent[0];
  h.state(document, 1, ['account']);
  for (const method of ['eth_sendTransaction', 'eth_accounts', 'personal_sign']) port.onMessage.fire({ id: method, method });
  await flush();
  const requests = () => h.sent.filter(message => message.type === 'provider_request');
  const [send, accounts, signing] = requests();
  const reply = (request, result) => h.bridge.receive(h.owner, { type: 'provider_response', document,
    request_id: request.request_id, generation: h.owner.generation, document_generation: 1, result });
  const responses = () => port.messages.filter(message => message.type === 'response');
  h.bridge.pause();
  reply(send, 'submitted-hash');
  reply(accounts, ['account']);
  h.owner.generation += 1;
  h.owner.locked = true;
  h.bridge.lockState(true, true);
  assert.deepEqual(responses(), []);
  h.bridge.resume();
  await flush();
  assert.deepEqual(responses().map(m => [m.id, m.error?.code, m.result]), [
    ['eth_sendTransaction', 4100, undefined], ['eth_accounts', undefined, []],
  ]);
  // An approval the desktop has not answered yet can still complete after unlock.
  h.owner.generation += 1;
  h.owner.locked = false;
  h.bridge.lockState(false, true);
  h.state(document, 1, ['account']);
  reply(signing, 'signature');
  assert.equal(responses().at(-1).result, 'signature');
  assert.equal(responses().length, 3);
  assert.equal(requests().length, 3);
});

test('document generations isolate origins and preserve complete remote errors only for live owners', async () => {
  const h = bridgeHarness();
  const p = h.port(); const q = h.port('https://other.test/'); await flush();
  const [a, b] = h.sent;
  h.state(a.document); h.state(b.document);
  p.onMessage.fire({ id: 'a', method: 'eth_call' }); q.onMessage.fire({ id: 'b', method: 'eth_call' }); await flush();
  const request = h.sent.at(-1);
  h.state(a.document, 1, [], 4100);
  assert.equal(p.messages.at(-2).error.code, 4100);
  p.onMessage.fire({ id: 'chain', method: 'eth_blockNumber' }); await flush();
  h.state(a.document, 2, [], 4901);
  assert.equal(p.messages.at(-2).error.code, 4901);
  const error = { code: -32000, message: 'endpoint error', data: { nested: ['0xdead'] }, unknown: { retained: null } };
  h.bridge.receive(h.owner, { type: 'provider_response', document: b.document, request_id: request.request_id,
    generation: 1, document_generation: 0, error });
  assert.deepEqual(q.messages.at(-1).error, error);
  assert.equal(p.messages.some(value => value.error?.message === error.message), false);
  h.owner.generation = 2; h.owner.locked = true; h.bridge.lockState(true);
  h.bridge.receive(h.owner, { type: 'provider_state', document: b.document, generation: 1, document_generation: 0, accounts: ['leak'], chain_id: '0x1' });
  assert.deepEqual(q.messages.at(-1).accounts, []);
});

function page(preferences = {}, ethereum) {
  const listeners = new Map(); const announcements = []; const outbound = [];
  const window = { ethereum, addEventListener(name, listener) { if (!listeners.has(name)) listeners.set(name, []); listeners.get(name).push(listener); },
    dispatchEvent(value) { if (value.type === 'eip6963:announceProvider') announcements.push(value.detail); for (const listener of listeners.get(value.type) ?? []) listener(value); },
    postMessage(value) { outbound.push(structuredClone(value)); } };
  const deliver = value => window.dispatchEvent({ type: 'message', source: window, data: { channel, direction: 'provider', ...value } });
  const inject = () => vm.runInNewContext(providerSource, { window, console: { warn() {}, log() {} }, CustomEvent: class { constructor(type, values) { this.type = type; Object.assign(this, values); } } });
  inject();
  deliver({ type: 'preferences', uuid: webcrypto.randomUUID(), ...preferences });
  return { window, announcements, outbound, deliver, inject, provider: announcements[0].provider };
}

test('net_version reaches the desktop through both provider allowlists', async () => {
  const h = bridgeHarness();
  const port = h.port();
  await flush();
  h.state(h.sent.at(-1).document);
  const client = page();
  client.deliver(port.messages.at(-1));
  const pending = client.provider.request({ method: 'net_version', params: [] });
  pending.catch(() => {});
  port.onMessage.fire(client.outbound.at(-1));
  await flush();
  const request = h.sent.at(-1);
  assert.equal(request.method, 'net_version');
  h.bridge.receive(h.owner, { type: 'provider_response', document: request.document, request_id: request.request_id,
    generation: 1, document_generation: 0, result: '42161' });
  client.deliver(port.messages.at(-1));
  assert.equal(await pending, '42161');
});

test('EIP-6963 discovery coexists with another wallet and opt-ins are independent', () => {
  for (const takeover of [false, true]) for (const metamask of [false, true]) {
    const existing = { otherWallet: true };
    const h = page({ takeover, metamask }, existing);
    assert.equal(h.window.ethereum, takeover ? h.provider : existing);
    assert.equal(h.provider.isMetaMask === true, metamask);
    h.window.dispatchEvent({ type: 'eip6963:requestProvider' });
    assert.equal(h.announcements.at(-1), h.announcements[0]);
    assert.equal(Object.isFrozen(h.announcements[0]), true);
    assert.equal(Object.isFrozen(h.announcements[0].info), true);
    assert.match(h.announcements[0].info.icon, /^data:image\//);
    h.deliver({ type: 'preferences', takeover: !takeover, metamask: !metamask });
    assert.equal(h.window.ethereum, takeover ? h.provider : existing);
    assert.equal(h.provider.isMetaMask === true, metamask);
  }
});

test('re-enabling reannounces the same provider without replaying or requesting accounts', async () => {
  const h = page();
  const [detail] = h.announcements;
  h.inject();
  h.window.dispatchEvent({ type: 'eip6963:requestProvider' });
  assert.deepEqual(h.announcements, [detail, detail]);
  const pending = h.provider.request({ method: 'eth_accounts' });
  h.deliver({ type: 'reset', inactive: true, error: { code: 4900, message: 'Disconnected' } });
  await assert.rejects(pending, error => error.code === 4900);
  await assert.rejects(h.provider.request({ method: 'eth_accounts' }), error => error.code === 4900);
  h.window.dispatchEvent({ type: 'eip6963:requestProvider' });
  assert.equal(h.announcements.length, 2);
  h.inject();
  h.deliver({ type: 'preferences', uuid: webcrypto.randomUUID() });
  assert.equal(h.announcements.length, 3);
  assert.equal(h.announcements.at(-1), detail);
  assert.deepEqual(h.outbound.filter(value => value.method).map(value => value.method), ['eth_accounts']);
});

test('provider rejects promises with all remote error fields and emits owned state events', async () => {
  const h = page();
  const before = h.outbound.length;
  for (const method of ['resolve_connect', 'eth_subscribe', 'eth_sendRawTransaction', 'unknown']) {
    await assert.rejects(h.provider.request({ method }), value => value.code === 4200);
  }
  assert.equal(h.outbound.length, before);
  h.deliver({ type: 'preferences' });
  const seen = []; const listener = value => seen.push(value);
  h.provider.on('accountsChanged', listener);
  h.deliver({ type: 'state', accounts: ['account'], chainId: '0x1' });
  h.provider.removeListener('accountsChanged', listener);
  h.deliver({ type: 'state', accounts: [], chainId: null });
  assert.deepEqual(seen, [['account']]);
  const request = h.provider.request({ method: 'eth_call', params: [] });
  const error = { code: -32000, message: 'remote', data: ['0x123'], future: { retained: true } };
  h.deliver({ type: 'response', id: h.outbound.at(-1).id, error });
  await assert.rejects(request, value => { assert.deepEqual(JSON.parse(JSON.stringify(value)), error); return true; });
});

function isolated(prerendering = false) {
  const listeners = new Map(); const ports = []; const delivered = []; const timers = new Set();
  const window = { addEventListener: (name, callback) => listeners.set(name, callback),
    removeEventListener: name => listeners.delete(name), postMessage: value => delivered.push(structuredClone(value)) };
  const document = { prerendering, addEventListener: window.addEventListener };
  const runtime = { connect() {
    const port = { sent: [], onMessage: event(), onDisconnect: event(),
      postMessage(value) { this.sent.push(structuredClone(value)); },
      disconnect() { this.onDisconnect.fire(); } };
    ports.push(port); return port;
  } };
  const context = vm.createContext({ window, document, chrome: { runtime, extension: { inIncognitoContext: true } },
    setTimeout(callback) { timers.add(callback); return callback; }, clearTimeout: callback => timers.delete(callback) });
  const start = () => vm.runInContext(contentSource, context);
  const request = value => listeners.get('message')?.({ source: window,
    data: { channel, direction: 'request', ...value } });
  function tick() {
    const [callback] = timers;
    timers.delete(callback);
    callback();
  }
  start();
  return { start, listeners, ports, delivered, timers, tick, request, document, context };
}

test('Tor discovery needs worker admission and no web-accessible extension script', async () => {
  const manifest = JSON.parse(await read('manifest.json'));
  assert.deepEqual(manifest.web_accessible_resources ?? [], []);
  const launcher = (await read('gateway-tor.js')).replace('/* gateway-provider.js */', providerSource);
  for (const admitted of [false, true]) {
    const { context, listeners, ports, tick } = isolated();
    const [worker] = ports;
    vm.runInContext(await read('gateway-tor-receiver.js'), context);
    const pageMessages = [];
    let start;
    const window = {
      addEventListener() {},
      dispatchEvent(event) {
        start = event.ports[0];
        listeners.get(event.type)(event);
      },
      postMessage(value) { pageMessages.push(value); },
    };
    vm.runInNewContext(launcher, { window, MessageChannel, MessageEvent });
    try {
      assert.equal(window[Symbol.for(channel)], undefined);
      worker.onMessage.fire({ type: admitted ? 'load_provider' : 'refused' });
      if (admitted) {
        worker.onDisconnect.fire();
        tick();
        ports[1].onMessage.fire({ type: 'load_provider' });
      }
      await flush();
      await flush();
      assert.equal(Boolean(window[Symbol.for(channel)]), admitted);
      assert.deepEqual(pageMessages.map(m => m.type), admitted ? ['ready'] : []);
      assert.deepEqual(worker.sent, []);
      if (admitted) assert.deepEqual(ports[1].sent.map(m => m.type), ['provider_loaded']);
    } finally { start.close(); }
  }
});

test('a tab kept open across the 0.3.3 upgrade isolates legacy requests and resets', async () => {
  const legacy = 'railoxide-provider-v1';
  const client = page();
  const bridge = isolated();
  const [port] = bridge.ports;
  port.onMessage.fire({ type: 'admitted' });
  bridge.request({ channel: legacy, id: 'legacy', method: 'eth_requestAccounts' });
  assert.deepEqual(port.sent, []);
  const pending = client.provider.request({ method: 'eth_requestAccounts' });
  const request = client.outbound.at(-1);
  bridge.request(request);
  client.deliver({ channel: legacy, type: 'reset', error: { code: 4900, message: 'Disconnected' } });
  port.onMessage.fire({ type: 'response', id: request.id, result: ['account'] });
  client.deliver(bridge.delivered.at(-1));
  assert.deepEqual(await pending, ['account']);
});

test('isolated bridge stays silent until admission and replays only the live port state', () => {
  const { start, ports, listeners, delivered, request, timers, tick } = isolated();
  start();
  assert.equal(ports.length, 1);
  const original = ports[0];
  const preferences = { type: 'preferences', takeover: true, metamask: true };
  const state = { type: 'state', accounts: ['account'], chainId: '0x1' };
  const replay = () => {
    delivered.length = 0;
    request({ type: 'ready' });
    return delivered.map(({ channel, direction, ...value }) => value);
  };
  original.onMessage.fire(state);
  assert.equal(listeners.has('message'), false);
  assert.deepEqual(delivered, []);
  original.onMessage.fire({ type: 'admitted' });
  original.onMessage.fire(preferences);
  original.onMessage.fire(state);
  request({ id: 'pending', method: 'eth_accounts', params: [], type: 'preferences', url: 'spoof', document: 'spoof', peer: 'spoof' });
  assert.deepEqual(replay(), [preferences, state]);
  assert.equal(ports.length, 1);
  assert.deepEqual(original.sent, [{ id: 'pending', method: 'eth_accounts', params: [] }]);
  original.onMessage.fire({ type: 'response', id: 'pending', result: ['account'] });
  assert.equal(delivered.at(-1).id, 'pending');
  const reset = { type: 'reset', error: { code: 4100, message: 'Wallet access unavailable.' } };
  original.onMessage.fire(reset);
  assert.deepEqual(replay(), [preferences, reset]);
  original.onMessage.fire(state);
  original.disconnect();
  assert.equal(delivered.at(-1).inactive, true);
  assert.deepEqual(replay(), []);
  original.onMessage.fire(state);
  original.onDisconnect.fire();
  assert.equal(delivered.length, 0);
  assert.equal(timers.size, 1);
  tick();
  ports[1].onMessage.fire({ type: 'admitted' });
  assert.deepEqual(replay(), []);
  assert.deepEqual(ports[1].sent, []);
  ports[1].onMessage.fire(state);
  listeners.get('pagehide')({ isTrusted: true });
  assert.deepEqual(replay(), []);
  assert.equal(ports.length, 2);
  listeners.get('pageshow')({ isTrusted: true, persisted: true });
  ports[2].onMessage.fire({ type: 'refused' });
  assert.equal(listeners.has('message'), false);
  assert.deepEqual(delivered, []);
  assert.equal(timers.size, 0);
});

test('retry budget counts consecutive failures only and a refusal needs explicit re-enablement', () => {
  const { start, ports, delivered, timers, tick, listeners } = isolated();
  for (let i = 0; i < 10; i += 1) {
    ports.at(-1).onMessage.fire({ type: 'admitted' });
    ports.at(-1).disconnect();
    tick();
  }
  delivered.length = 0;
  for (let i = 0; i < 30; i += 1) {
    if (i % 2) ports.at(-1).disconnect();
    else ports.at(-1).onMessage.fire({ type: 'retry' });
    if (!timers.size) break;
    tick();
  }
  assert.equal(timers.size, 0);
  assert.ok(ports.length > 11);
  start();
  ports.at(-1).onMessage.fire({ type: 'refused' });
  assert.equal(timers.size, 0);
  assert.deepEqual(delivered, []);
  assert.equal(listeners.has('message'), false);
  start();
  ports.at(-1).onMessage.fire({ type: 'admitted' });
  assert.ok(listeners.has('message'));
});

test('prerender waits for activation and uses a fresh top-level port even if activation raced the reply', async () => {
  const isolatedPage = isolated(true);
  assert.equal(isolatedPage.ports.length, 0);
  isolatedPage.document.prerendering = false;
  isolatedPage.listeners.get('prerenderingchange')();
  assert.equal(isolatedPage.ports.length, 1);
  const h = bridgeHarness({ allowed: () => false });
  const provisional = h.port(undefined, 4, 'prerender', undefined, 1, 'prerender');
  assert.deepEqual(provisional.messages, [{ type: 'defer' }]);
  isolatedPage.ports[0].onMessage.fire(provisional.messages[0]);
  assert.equal(isolatedPage.ports.length, 2);
  const active = h.port(undefined, 0, 'prerender', undefined, 1);
  await flush();
  assert.deepEqual(active.messages, [{ type: 'refused' }]);
  isolatedPage.ports[1].onMessage.fire(active.messages[0]);
  assert.deepEqual(isolatedPage.delivered, []);
  assert.equal(isolatedPage.timers.size, 0);
  assert.deepEqual(h.sent, []);
});

test('attestation waiting is bounded and cannot dispatch after its browser origin changes', async () => {
  const h = bridgeHarness(); const p = h.port(); await flush();
  const releases = [];
  h.hook(() => new Promise(resolve => releases.push(resolve)));
  for (let i = 0; i < 129; i += 1) p.onMessage.fire({ id: String(i), method: 'eth_blockNumber' });
  assert.equal(p.messages.at(-1).error.code, -32005);
  assert.equal(releases.length, 128);
  h.frames.get(p.sender.documentId).url = 'https://example.test:8443/changed';
  for (const release of releases) release();
  await flush();
  assert.equal(p.closed, true);
  assert.equal(h.sent.some(value => value.type === 'provider_request'), false);
});


test('connectivity transitions commit before callbacks and preserve bridge pending policy', async () => {
  const h = bridgeHarness(); const port = h.port(); const p = page(); await flush();
  let delivered = 0;
  const deliver = () => { for (; delivered < port.messages.length; delivered += 1) p.deliver(port.messages[delivered]); };
  deliver();
  const seen = [];
  for (const name of ['accountsChanged', 'chainChanged', 'connect', 'disconnect']) {
    p.provider.on(name, value => seen.push({ name, connected: p.provider.isConnected(), code: value?.code }));
  }
  const document = h.sent[0].document;
  const state = (chain, generation = 1) => {
    h.bridge.receive(h.owner, { type: 'provider_state', document, generation: h.owner.generation,
      document_generation: generation, accounts: chain === null ? [] : ['account'], chain_id: chain });
    deliver();
  };
  state(null); state(null);
  assert.deepEqual(seen, []);
  state('0x1');
  assert.equal(seen.filter(value => value.name === 'connect').length, 1);
  assert.ok(seen.every(value => value.connected));
  const requests = ['eth_requestAccounts', 'eth_accounts', 'eth_call'].map(method => {
    const promise = p.provider.request({ method });
    const wire = p.outbound.at(-1);
    port.onMessage.fire(wire);
    return { method, promise, id: wire.id };
  });
  const ordinaryFailure = assert.rejects(requests[2].promise, error => error.code === -32002);
  await flush();
  h.owner.generation += 1;
  h.bridge.lockState(false, true); deliver();
  assert.equal(p.provider.isConnected(), false);
  assert.deepEqual(seen.filter(value => value.name === 'disconnect'), [{ name: 'disconnect', connected: false, code: 4900 }]);
  await ordinaryFailure;
  assert.equal(port.messages.filter(value => value.type === 'response').length, 1);
  state('0x1');
  assert.equal(seen.filter(value => value.name === 'connect').length, 2);
  for (const request of requests.slice(0, 2)) {
    const wire = h.sent.find(value => value.method === request.method);
    h.bridge.receive(h.owner, { type: 'provider_response', document, generation: h.owner.generation,
      document_generation: 1, request_id: wire.request_id, result: ['account'] });
    deliver(); assert.deepEqual(await request.promise, ['account']);
  }
  state('0xa', 2);
  assert.equal(seen.filter(value => value.name === 'disconnect').length, 1);
  assert.equal(seen.filter(value => value.name === 'connect').length, 2);
  state(null, 3); state(null, 3);
  assert.equal(seen.filter(value => value.name === 'disconnect').length, 2);
  state('0xa', 4);
  h.bridge.retire(); deliver();
  h.bridge.retire(); deliver();
  assert.equal(seen.filter(value => value.name === 'disconnect').length, 3);
  assert.ok(seen.filter(value => value.name === 'connect').every(value => value.connected));
  assert.ok(seen.filter(value => value.name === 'disconnect').every(value => !value.connected && value.code === 4900));
  assert.equal(seen.at(-1).connected, false);
});


test('a registration rejection survives lock and unlock while page delivery is paused', async () => {
  const h = bridgeHarness();
  const port = h.port();
  await flush();
  const { document } = h.sent[0];
  const tab = { id: port.sender.tab.id, documentId: port.sender.documentId, origin: port.sender.origin };
  h.bridge.pause();
  port.onMessage.fire({ id: 'pending', method: 'eth_accounts' });
  h.bridge.receive(h.owner, { type: 'provider_response', document, request_id: '',
    generation: 1, document_generation: 0, error: { code: -32005 } });
  for (const locked of [true, false]) {
    h.owner.generation += 1;
    h.owner.locked = locked;
    h.bridge.lockState(locked, true);
  }
  const replies = () => port.messages.filter(m => m.type === 'response').map(m => [m.id, m.error?.code]);
  assert.deepEqual(replies(), []);
  h.bridge.resume();
  await flush();
  assert.equal(h.bridge.status(tab).registered, false);
  port.onMessage.fire({ id: 'after', method: 'eth_requestAccounts' });
  await flush();
  assert.deepEqual(replies(), [['pending', -32005], ['after', -32005]]);
  assert.equal(h.sent.some(m => m.type === 'provider_request'), false);
});

test('registration capacity rejection releases pending quota without retiring accepted documents', async () => {
  const h = bridgeHarness();
  // Stands in for the desktop's global document cap; the per-session cap exceeds the bridge's port cap.
  const accepted = Array.from({ length: 128 }, () => h.port());
  const rejected = Array.from({ length: 8 }, () => h.port());
  await flush();
  const registrations = h.sent.slice();
  for (const registration of registrations.slice(0, 128)) h.state(registration.document);
  // Fill the worker quota with requests from documents awaiting native registration.
  const releases = [];
  h.hook(() => new Promise(resolve => releases.push(resolve)));
  for (const port of rejected) {
    for (let i = 0; i < 128; i += 1) port.onMessage.fire({ id: String(i), method: 'eth_blockNumber' });
  }
  accepted[0].onMessage.fire({ id: 'full', method: 'eth_blockNumber' });
  assert.equal(accepted[0].messages.at(-1).error.code, -32005);
  const oldOwner = h.owner;
  const rejection = document => ({ type: 'provider_response', document, request_id: '',
    generation: 1, document_generation: 0, error: { code: -32005, message: 'Provider request capacity exceeded.' } });
  for (const registration of registrations.slice(128)) h.bridge.receive(oldOwner, rejection(registration.document));
  for (const port of rejected) {
    assert.equal(port.closed, undefined);
    const replies = port.messages.filter(value => value.type === 'response');
    assert.equal(replies.length, 128);
    assert.ok(replies.every(value => value.error.code === -32005));
    port.onMessage.fire({ id: 'after', method: 'eth_blockNumber' });
    assert.equal(port.messages.at(-1).error.code, -32005);
  }
  for (const release of releases) release();
  h.hook(null); await flush();
  assert.equal(h.sent.filter(value => value.type === 'provider_request').length, 0);
  // The released quota is available to an accepted document immediately.
  accepted[0].onMessage.fire({ id: 'live', method: 'eth_blockNumber' });
  await flush();
  const wire = h.sent.at(-1);
  assert.equal(wire.type, 'provider_request');
  h.bridge.receive(h.owner, { ...wire, type: 'provider_response', generation: 1, document_generation: 0, result: '0x1' });
  assert.equal(accepted[0].messages.at(-1).result, '0x1');
  h.reconnect(); await flush();
  const replacement = h.sent.filter(value => value.type === 'register_document').slice(-136)[128];
  h.state(replacement.document);
  // Even an envelope naming the replacement document cannot act for an old session.
  h.bridge.receive(oldOwner, rejection(replacement.document));
  rejected[0].onMessage.fire({ id: 'replacement', method: 'eth_blockNumber' });
  await flush();
  assert.equal(h.sent.at(-1).document, replacement.document);
  assert.equal(h.sent.at(-1).type, 'provider_request');
});
