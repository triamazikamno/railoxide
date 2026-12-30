// Browser identity stays in this worker module. Page messages supply only RPC input.
const remote = new Set([
  'eth_call', 'eth_getBalance', 'eth_blockNumber', 'eth_getCode', 'eth_getStorageAt',
  'eth_getTransactionCount', 'eth_getBlockByHash', 'eth_getBlockByNumber',
  'eth_getBlockTransactionCountByHash', 'eth_getBlockTransactionCountByNumber',
  'eth_getTransactionByHash', 'eth_getTransactionReceipt', 'eth_getTransactionByBlockHashAndIndex',
  'eth_getTransactionByBlockNumberAndIndex', 'eth_getBlockReceipts', 'eth_getLogs',
  'eth_gasPrice', 'eth_maxPriorityFeePerGas', 'eth_feeHistory', 'eth_estimateGas',
]);
const approval = new Set(['eth_requestAccounts', 'personal_sign', 'eth_signTypedData',
  'eth_signTypedData_v4', 'eth_sendTransaction', 'wallet_switchEthereumChain',
  'wallet_addEthereumChain', 'wallet_watchAsset']);
const local = new Set(['eth_accounts', 'eth_chainId', 'net_version']);
const supported = method => remote.has(method) || approval.has(method) || local.has(method);
const failure = code => ({ code, message: ({ 4100: 'Wallet access unavailable.',
  4200: 'Unsupported provider method.', 4900: 'Desktop provider disconnected.',
  4901: 'Requested chain unavailable.',
  '-32005': 'Provider request capacity exceeded.', '-32002': 'Provider state changed.' })[code] });

function webOrigin(url) {
  if (typeof url !== 'string') return null;
  try {
    const parsed = new URL(url);
    return ['https:', 'http:'].includes(parsed.protocol) ? parsed.origin : null;
  } catch { return null; }
}

const nonNegativeInteger = value => Number.isSafeInteger(value) && value >= 0;
const nonEmptyString = value => typeof value === 'string' && value !== '';
const knownCode = (code, codes, fallback) => codes.includes(code) ? code : fallback;
// Approval and account requests outlast a provider state change.
const survivesInvalidation = method => approval.has(method) || method === 'eth_accounts';
const validRequest = message => !!message && typeof message.id === 'string' && message.id.length <= 128;
// The desktop takes at most 1 MiB of approval params. Reads it admits serialize smaller, except an
// eth_call whose state override lists thousands of accounts, which is refused here.
const MAX_PARAMS_LENGTH = 1024 * 1024;
// The largest forwarded request: up to three UTF-8 bytes per UTF-16 unit of params, plus envelope and
// record overhead. Requiring this much room for every request also keeps at least 1 MiB free for sends
// the bridge doesn't gate, such as document registration and heartbeats.
const MAX_REQUEST_BYTES = 4 * 1024 * 1024;
const paramsFit = params => {
  try { return JSON.stringify(params).length <= MAX_PARAMS_LENGTH; } catch { return false; }
};
// Native registration errors have no request owner.
const isRegistrationFailure = message => message.request_id === '' && message.document_generation === 0 &&
  Object.hasOwn(message, 'error');
const currentGeneration = (doc, message) =>
  message.document_generation === doc.documentGeneration && message.generation === doc.generation;

function staleCode(doc, previous) {
  if (doc.owner.locked) return 4100;
  return previous.generation === doc.generation ? doc.invalidationCode : -32002;
}

// Sandboxed pages can have opaque origins. Related URLs can inherit an origin without being web URLs.
function senderOriginMatches(sender) {
  const urlOrigin = webOrigin(sender.url);
  return urlOrigin !== null && sender.origin === urlOrigin;
}

// The port was opened by this extension's content script in a live document of a tab.
function trustedSender(sender, extensionId) {
  return sender?.id === extensionId && nonNegativeInteger(sender.tab?.id) && sender.frameId === 0 &&
    nonEmptyString(sender.documentId) && nonEmptyString(sender.url) && senderOriginMatches(sender);
}

// A provider state no older than the document's, with nothing exposed while locked.
function acceptableState(message, doc, expected) {
  if (message.document_generation < doc.documentGeneration) return false;
  if (!Array.isArray(message.accounts) || !message.accounts.every(account => typeof account === 'string')) return false;
  if (!(message.chain_id === null || typeof message.chain_id === 'string')) return false;
  return !(expected.locked && (message.accounts.length || message.chain_id !== null));
}

// The page's reply to a pending request the desktop answered.
function providerReply({ id, method, selectionRevision }, message, doc) {
  if (!currentGeneration(doc, message)) {
    if (method === 'eth_accounts' && !doc.accounts.length) return { type: 'response', id, result: [] };
    return { type: 'response', id, error: failure(staleCode(doc, message)) };
  }
  if (Object.hasOwn(message, 'error')) return { type: 'response', id, error: message.error };
  // A query can precede the first state that tells us the site has its own chain.
  if (!doc.accounts.length && selectionRevision !== undefined && selectionRevision !== doc.owner.selectionRevision) {
    return { type: 'response', id, error: failure(-32002) };
  }
  if (Object.hasOwn(message, 'result')) return { type: 'response', id, result: message.result };
  return { type: 'response', id, error: failure(4900) };
}

// The frame's web origin while it is still the port's active document at its first origin, or null.
function attestedOrigin(frame, doc) {
  const origin = webOrigin(frame?.url);
  if (!frame || frame.documentId !== doc.browserDocument || frame.documentLifecycle !== 'active') return null;
  return origin === doc.url ? origin : null;
}

// Whether a navigation event in the document's tab leaves the document in place.
function survivesNavigation(doc, event, committed) {
  if (doc.frameId !== event.frameId) return !(committed && event.frameId === 0);
  if (!committed && nonEmptyString(event.documentId) && event.documentId !== doc.browserDocument) return true;
  return event.documentId === doc.browserDocument && doc.url !== null && webOrigin(event.url) === doc.url &&
    event.documentLifecycle === 'active';
}

function endPort(port, type) {
  try { port.postMessage({ type }); } catch { /* Already disconnected. */ }
  port.disconnect();
}

export function createPageBridge({ chrome, crypto, send, sendRoom, session, preferences, allowed, inject, changed }) {
  const documents = new Map();
  let paused;
  let resume;
  let totalPending = 0;
  let attesting = 0;
  function post(doc, value) {
    // Defer lock/reset notifications and local replies as well as native
    // results while a browser permission change is being checked.
    if (paused && live(doc)) {
      void paused.then(() => { if (live(doc)) post(doc, value); });
      return;
    }
    try { doc.port.postMessage(value); } catch { close(doc); }
  }
  function failPending(doc, code, ordinaryOnly = false) {
    for (const [id, pending] of doc.pending) {
      if (ordinaryOnly && survivesInvalidation(pending.method)) continue;
      doc.pending.delete(id);
      totalPending -= 1;
      post(doc, { type: 'response', id: pending.id, error: failure(code) });
    }
  }
  function purge(doc, code) {
    failPending(doc, code);
    doc.generation = -1;
    doc.documentGeneration = -1;
    doc.accounts = [];
    post(doc, { type: 'reset', error: failure(code) });
    changed();
  }
  function unregister(doc) {
    if (doc.owner && doc.owner === session()) {
      try { send(doc.owner, { type: 'unregister_document', version: 1, document: doc.id }); } catch { /* Transport teardown also retires native ownership. */ }
    }
    doc.owner = null;
  }
  function close(doc, outcome = 'refused') {
    if (!documents.delete(doc.port)) return;
    unregister(doc);
    if (doc.admitted) {
      failPending(doc, 4900);
      changed();
    }
    endPort(doc.port, outcome);
  }
  function live(doc) {
    return documents.get(doc.port) === doc;
  }
  async function attest(doc) {
    if (attesting >= 1280) throw new Error('Browser attestation capacity exceeded.');
    attesting += 1;
    let frame;
    try {
      frame = await chrome.webNavigation.getFrame({ tabId: doc.tabId, frameId: doc.frameId, documentId: doc.browserDocument });
    } finally { attesting -= 1; }
    while (paused) await paused;
    if (!live(doc)) return false;
    const origin = attestedOrigin(frame, doc);
    if (origin === null) {
      close(doc);
      return false;
    }
    return true;
  }
  async function register(doc) {
    const expected = session();
    if (!expected || doc.owner) return;
    if (doc.registering) return;
    doc.registering = true;
    try {
      if (!await attest(doc)) return;
      if (!live(doc) || session() !== expected) return;
      doc.registrationFailure = null;
      doc.id = crypto.randomUUID();
      doc.owner = expected;
      doc.published = null;
      doc.generation = -1;
      doc.documentGeneration = -1;
      send(expected, { type: 'register_document', version: 1, document: doc.id, url: doc.url });
      changed();
    } catch { close(doc, 'retry'); }
    finally {
      doc.registering = false;
      if (live(doc) && session() !== expected) void register(doc);
    }
  }
  // The error code that refuses a page request now, or null to forward it.
  function refusal(doc, method, params, expected) {
    if (typeof method !== 'string' || !supported(method)) return 4200;
    if (doc.registrationFailure !== null) return doc.registrationFailure;
    if (!expected || doc.owner !== expected) return 4900;
    if (atCapacity(doc) || !paramsFit(params)) return -32005;
    return null;
  }
  // Includes requests awaiting browser attestation. Desktop admission remains authoritative.
  const atCapacity = doc => doc.pending.size >= 128 || totalPending >= 1024 || attesting >= 1280;
  async function forward(doc, expected, requestId, pending, params) {
    // The worker can see a switch before the paused page receives it.
    const published = doc.published;
    if (!await attest(doc) || session() !== expected) return;
    if (doc.owner !== expected || doc.pending.get(requestId) !== pending) return;
    // Only local queries ask for current state. Remote reads and approvals belong to the published scope.
    const stale = published && !local.has(pending.method) && !currentGeneration(doc, published);
    // A send that overflows the socket buffer ends the session for every tab, so refuse only this request.
    if (stale || sendRoom(expected) < MAX_REQUEST_BYTES) {
      doc.pending.delete(requestId);
      totalPending -= 1;
      post(doc, { type: 'response', id: pending.id, error: failure(stale ? staleCode(doc, published) : -32005) });
      return;
    }
    // Default-chain changes leave an unconnected document's generation untouched.
    if (pending.method === 'eth_chainId' || pending.method === 'net_version') {
      pending.selectionRevision = expected.selectionRevision;
    }
    send(expected, { type: 'provider_request', version: 1, document: doc.id, request_id: requestId,
      method: pending.method, params });
  }
  function request(doc, message) {
    if (!live(doc) || !validRequest(message)) return;
    const expected = session();
    const params = message.params === undefined ? [] : message.params;
    const code = refusal(doc, message.method, params, expected);
    if (code !== null) {
      post(doc, { type: 'response', id: message.id, error: failure(code) });
      return;
    }
    const requestId = String(++doc.sequence);
    const pending = { id: message.id, method: message.method };
    doc.pending.set(requestId, pending);
    totalPending += 1;
    void forward(doc, expected, requestId, pending, params).catch(() => close(doc, 'retry'));
  }
  // The isolated script stays silent until admission. No desktop session is needed.
  async function admit(doc, loaded = false) {
    while (paused) await paused;
    if (!await allowed(doc.url)) return close(doc);
    const options = await preferences();
    if (!await attest(doc) || !live(doc)) return;
    if (!loaded && !await startProvider(doc)) return;
    while (paused) await paused;
    if (!live(doc)) return;
    doc.admitted = true;
    await register(doc);
    if (!live(doc)) return;
    post(doc, { type: 'admitted' });
    post(doc, { type: 'preferences', uuid: crypto.randomUUID(), ...options });
    changed();
  }
  async function startProvider(doc) {
    // Brave's Tor profile supports document attestation, but executeScript
    // requires a tab-only lookup that fails even with a valid document ID.
    const needsLauncher = doc.port.sender.tab.incognito &&
      !await chrome.webNavigation.getFrame({ tabId: doc.tabId, frameId: 0 });
    while (paused) await paused;
    if (!live(doc)) return false;
    if (needsLauncher) {
      doc.loadingProvider = true;
      post(doc, { type: 'load_provider' });
      return false;
    }
    await inject(doc.tabId, doc.browserDocument);
    return true;
  }
  function fromContent(doc, message) {
    if (doc.admitted) return request(doc, message);
    if (!doc.loadingProvider) return;
    doc.loadingProvider = false;
    if (message?.type !== 'provider_loaded') return close(doc, 'retry');
    void admit(doc, true).catch(() => close(doc, 'retry'));
  }
  function connect(port) {
    const sender = port.sender;
    if (port.name !== 'gateway-provider-v1') return false;
    if (sender?.documentLifecycle === 'prerender') endPort(port, 'defer');
    else if (!trustedSender(sender, chrome.runtime.id)) endPort(port, 'refused');
    else if (documents.size >= 256) endPort(port, 'retry');
    else {
      const doc = { port, tabId: sender.tab.id, frameId: sender.frameId, browserDocument: sender.documentId,
        url: sender.origin, pending: new Map(), owner: null, generation: -1, documentGeneration: -1, sequence: 0,
        admitted: false, accounts: [], registering: false, registrationFailure: null };
      documents.set(port, doc);
      port.onDisconnect.addListener(() => close(doc));
      port.onMessage.addListener(message => fromContent(doc, message));
      void admit(doc).catch(() => close(doc, 'retry'));
    }
    return true;
  }
  function applyState(doc, message) {
    if (!currentGeneration(doc, message)) {
      doc.invalidationCode = knownCode(message.invalidation_code, [4100, 4900, 4901, -32002], -32002);
      if (doc.documentGeneration >= 0) failPending(doc, doc.invalidationCode, true);
    }
    doc.generation = message.generation;
    doc.documentGeneration = message.document_generation;
    doc.accounts = message.accounts;
    doc.chainAvailable = message.chain_id !== null;
    changed();
  }
  function receiveResponse(doc, message) {
    const pending = doc.pending.get(message.request_id);
    if (!pending) return;
    doc.pending.delete(message.request_id);
    totalPending -= 1;
    post(doc, providerReply(pending, message, doc));
  }
  function receive(expected, message) {
    if (expected !== session()) return;
    if (message.generation !== expected.generation || !nonNegativeInteger(message.document_generation)) return;
    const doc = [...documents.values()].find(value => value.id === message.document && value.owner === expected);
    if (!doc) return;
    // Permission checks pause page delivery, never the revocation of authority.
    if (message.type === 'provider_state') {
      if (!acceptableState(message, doc, expected)) return;
      applyState(doc, message);
    } else if (isRegistrationFailure(message)) {
      // Retire the rejected registration now. Only its page notifications wait for resume.
      doc.registrationFailure = knownCode(message.error?.code, [4100, 4900, 4901, -32002, -32005], 4900);
      doc.owner = null;
      return purge(doc, doc.registrationFailure);
    }
    deliver(doc, message);
  }
  function deliver(doc, message) {
    if (paused) {
      void paused.then(() => deliver(doc, message));
      return;
    }
    if (!live(doc) || doc.id !== message.document) return;
    if (!doc.owner || doc.owner !== session()) return;
    // Drop superseded disclosures, but settle terminal replies exactly once.
    if (message.type === 'provider_response') receiveResponse(doc, message);
    else if (message.type === 'provider_state' && currentGeneration(doc, message)) {
      doc.published = { generation: message.generation, document_generation: message.document_generation };
      post(doc, { type: 'state', accounts: message.accounts, chainId: message.chain_id });
    }
  }
  function admittedDocument(tabId, documentId, origin) {
    return [...documents.values()].find(doc => doc.admitted && doc.tabId === tabId &&
      doc.browserDocument === documentId && doc.url === origin);
  }
  function navigation(event, committed = false) {
    for (const doc of documents.values()) {
      if (doc.tabId === event.tabId && !survivesNavigation(doc, event, committed)) close(doc);
    }
  }
  chrome.webNavigation.onCommitted.addListener(event => navigation(event, true));
  chrome.webNavigation.onHistoryStateUpdated.addListener(navigation);
  chrome.webNavigation.onReferenceFragmentUpdated.addListener(navigation);
  return {
    connect, receive,
    documentId(tabId, origin) {
      return [...documents.values()].find(doc => doc.admitted && doc.tabId === tabId && doc.url === origin)?.browserDocument;
    },
    origins() { return [...new Set([...documents.values()].map(doc => doc.url))]; },
    restrict(keep) {
      for (const doc of documents.values()) if (!keep(doc.url)) close(doc);
    },
    pause() {
      if (!paused) paused = new Promise(resolve => { resume = resolve; });
    },
    resume() {
      paused = null;
      resume?.();
    },
    status(tab) {
      const doc = tab && admittedDocument(tab.id, tab.documentId, tab.origin);
      const registered = Boolean(doc?.owner && doc.owner === session());
      // A disabled grant chain preserves the address but disconnects the provider.
      return { loaded: Boolean(doc), registered, accounts: registered && doc.chainAvailable ? doc.accounts : [] };
    },
    async connectTab(tabId, documentId, origin, stillCurrent) {
      const expected = session();
      const doc = admittedDocument(tabId, documentId, origin);
      if (!expected || doc?.owner !== expected) return false;
      if (!await attest(doc) || session() !== expected) return false;
      if (!stillCurrent() || doc.owner !== expected) return false;
      send(expected, { type: 'public_view', version: 1, generation: expected.generation,
        command: { type: 'connect_tab', document: doc.id } });
      return true;
    },
    authenticated() {
      for (const doc of documents.values()) if (doc.admitted) void register(doc);
    },
    retire() {
      for (const doc of documents.values()) {
        unregister(doc);
        if (doc.admitted) purge(doc, 4900);
      }
    },
    lockState(locked, generationChanged = false) {
      if (!locked && !generationChanged) return;
      for (const doc of documents.values()) {
        if (!doc.admitted) continue;
        failPending(doc, locked ? 4100 : -32002, true);
        doc.generation = -1;
        doc.accounts = [];
        post(doc, { type: 'state', accounts: [], chainId: null });
      }
      changed();
    },
  };
}
