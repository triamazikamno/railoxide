(() => {
  // A 0.3.3 content script can still answer v1 requests in an open tab.
  const channel = 'railoxide-provider-v2';
  // This global is confined to the extension's isolated world. Automatic
  // registration and an explicit enable click can start the same document.
  const entry = Symbol.for(channel);
  if (globalThis[entry]) return globalThis[entry]();

  const pending = new Set();
  let port;
  let admitted = false;
  let attempts = 0;
  let retry;
  let latestPreferences;
  let latestState;
  const post = value => window.postMessage({ channel, direction: 'provider', ...value }, '*');

  function detach() {
    clearTimeout(retry);
    retry = null;
    const previous = port;
    port = null;
    previous?.disconnect();
    if (!admitted) return;
    admitted = false;
    window.removeEventListener('message', request);
    pending.clear();
    latestPreferences = latestState = null;
    post({ type: 'reset', inactive: true, error: { code: 4900, message: 'Desktop provider disconnected.' } });
  }
  function interrupted() {
    detach();
    if (attempts >= 5) return;
    retry = setTimeout(() => { retry = null; attach(); }, 250 * 2 ** attempts++);
  }
  function receive(message) {
    if (message.type === 'load_provider') return loadProvider();
    if (message.type === 'refused') return detach();
    if (message.type === 'retry') return interrupted();
    if (message.type === 'defer') {
      detach();
      return attach();
    }
    if (message.type === 'admitted') {
      admitted = true;
      attempts = 0;
      window.addEventListener('message', request);
      return;
    }
    if (admitted) deliver(message);
  }
  // Only the worker can request activation after checking the exact document.
  async function loadProvider() {
    const owner = port;
    const loaded = await globalThis[Symbol.for('railoxide-launcher')]?.();
    postToWorker(owner, { type: loaded ? 'provider_loaded' : 'provider_failed' });
  }
  function postToWorker(owner, message) {
    if (port !== owner) return;
    try { owner.postMessage(message); }
    catch { interrupted(); }
  }
  function deliver(message) {
    if (message.type === 'response') {
      if (!pending.delete(message.id)) return;
    } else if (message.type === 'preferences') latestPreferences = message;
    else if (message.type === 'state' || message.type === 'reset') latestState = message;
    else return;
    if (message.type === 'reset') pending.clear();
    post(message);
  }
  function attach() {
    if (port || retry) return;
    if (document.prerendering) {
      document.addEventListener('prerenderingchange', attach, { once: true });
      return;
    }
    try {
      const next = chrome.runtime.connect({ name: 'gateway-provider-v1' });
      port = next;
      next.onMessage.addListener(message => { if (port === next) receive(message); });
      next.onDisconnect.addListener(() => { if (port === next) interrupted(); });
    } catch { interrupted(); }
  }
  function request(event) {
    const message = event.data;
    if (event.source !== window || message?.channel !== channel || message.direction !== 'request') return;
    if (message.type === 'ready') {
      if (latestPreferences) post(latestPreferences);
      if (latestState) post(latestState);
      return;
    }
    forward(message);
  }
  function forward(message) {
    if (typeof message.id !== 'string' || message.id.length > 128 || pending.has(message.id)) return;
    if (pending.size >= 128) {
      post({ type: 'response', id: message.id, error: { code: -32005, message: 'Provider request capacity exceeded.' } });
      return;
    }
    pending.add(message.id);
    // This channel is controlled by the page. Never pass its command or identity fields.
    postToWorker(port, { id: message.id, method: message.method, params: message.params });
  }
  function start() {
    attempts = 0;
    attach();
  }
  globalThis[entry] = start;
  window.addEventListener('pagehide', event => { if (event.isTrusted) detach(); });
  window.addEventListener('pageshow', event => { if (event.isTrusted && event.persisted) start(); });
  start();
})();
