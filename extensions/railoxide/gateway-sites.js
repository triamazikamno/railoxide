// A host permission can cover several ports or belong to the desktop endpoint.
// Only an explicit origin choice (or the global opt-in) authorizes the provider.
const allHosts = ['http://*/*', 'https://*/*'];
const loopback = 'http://127.0.0.1/*';
const scriptId = 'railoxide-provider';
const launcherId = 'railoxide-tor';
const unique = values => [...new Set(values)];
const emptyPolicy = { all: false, origins: [] };
const unsavedWarning = 'Could not save your change. Retry before restarting the browser or reloading the extension.';

function webOrigin(origin) {
  try {
    const url = new URL(origin);
    return ['https:', 'http:'].includes(url.protocol) && url.origin === origin && !url.hostname.includes('*');
  } catch { return false; }
}

function policyFrom(value) {
  if (typeof value?.all !== 'boolean') return emptyPolicy;
  if (!Array.isArray(value.origins) || !value.origins.every(webOrigin)) return emptyPolicy;
  return { all: value.all, origins: unique(value.origins) };
}

function host(origin) {
  const url = new URL(origin);
  // Chromium strips trailing dots from match patterns. Keep saved origins exact.
  return `${url.protocol}//${url.hostname.replace(/\.+$/, '')}/*`;
}

// Browser site controls can grant a single port within a registered host.
function accessPattern(origin) {
  if (origin.endsWith('/*')) return origin;
  const url = new URL(origin);
  const port = url.port || (url.protocol === 'https:' ? '443' : '80');
  return `${url.protocol}//${url.hostname}:${port}/*`;
}

function siteScripts(matches, privateAccess) {
  if (!matches.length) return [];
  const base = { matches, runAt: 'document_start', allFrames: false, matchOriginAsFallback: false,
    persistAcrossSessions: true };
  const js = privateAccess ? ['gateway-tor-receiver.js', 'gateway-content.js'] : ['gateway-content.js'];
  const scripts = [{ ...base, id: scriptId, js, world: 'ISOLATED' }];
  if (privateAccess) scripts.push({ ...base, id: launcherId, js: ['gateway-tor.js'], world: 'MAIN' });
  return scripts;
}

async function register({ scripting, extension }, policy) {
  const matches = policy.all ? allHosts : unique(policy.origins.map(host));
  const scripts = await scripting.getRegisteredContentScripts({ ids: [scriptId, launcherId] });
  const wanted = siteScripts(matches, matches.length && await extension.isAllowedIncognitoAccess());
  // Brave appends updated scripts. Keep the receiver ahead of the one-shot
  // Tor launcher, including when a previous registration reversed the pair.
  const mismatch = scripts.findIndex((s, i) => s.id !== wanted[i]?.id);
  if (mismatch !== -1) {
    const ids = scripts.splice(mismatch).map(s => s.id);
    await scripting.unregisterContentScripts({ ids });
  }
  const update = wanted.slice(0, scripts.length);
  if (update.some((s, i) => !sameScript(scripts[i], s))) await scripting.updateContentScripts(update);
  const add = wanted.slice(scripts.length);
  if (add.length) await scripting.registerContentScripts(add);
}

function sameScript(current, wanted) {
  return Object.entries(wanted).every(([key, value]) => {
    const actual = current[key];
    if (!Array.isArray(value)) return (actual ?? false) === value;
    return actual?.length === value.length && value.every(item => actual.includes(item));
  });
}

async function grantedOrigins(origins, contains) {
  const access = new Set();
  await Promise.all(origins.map(async origin => {
    if (await contains(accessPattern(origin)).catch(() => false)) access.add(origin);
  }));
  return access;
}

// With only Brave Tor windows open, the worker has no prompt host. The
// initiating popup or panel can still show the browser's own dialog.
function promptInView(port, origins) {
  return new Promise((resolve, reject) => {
    function finish(granted) {
      port.onMessage.removeListener(answer);
      port.onDisconnect.removeListener(closed);
      if (typeof granted === 'boolean') resolve(granted);
      else reject(new Error('Site permission prompt unavailable'));
    }
    function answer(message) {
      if (message?.type === 'site_permission') finish(message.granted);
    }
    function closed() { finish(); }
    port.postMessage({ type: 'site_permission', origins });
    port.onMessage.addListener(answer);
    port.onDisconnect.addListener(closed);
  });
}

export function createSites({ chrome, endpoint, bridge, changed, activate, prepare }) {
  const { permissions } = chrome;
  const { local, session } = chrome.storage;
  let policy, loading, switching, checking;
  let started = false;
  let checkAgain = false;
  let retry = false;
  let activeCommand;
  let missing = [];
  let granted = new Set();
  let tabAccess = new WeakMap();
  let error = '';
  let replacementPending = false;
  let cleanup;
  let pendingWarning = '';
  const selected = origin => policy.all || policy.origins.includes(origin);
  const contains = pattern => permissions.contains({ origins: [pattern] });

  const unavailable = () => !started || !!activeCommand || !!loading || !!checking;

  // Check unsaved tabs once per permission refresh. A null result keeps the
  // view from offering a permission request while the exact lookup is pending.
  function narrowAccess(tab) {
    const access = tabAccess;
    if (access.has(tab)) return access.get(tab);
    access.set(tab, null);
    contains(accessPattern(tab.origin)).catch(() => false).then(permitted => {
      if (access !== tabAccess) return;
      access.set(tab, permitted);
      changed();
    });
    return null;
  }

  function enabled(tab) {
    if (!policy || !tab) return false;
    if (policy.origins.includes(tab.origin)) return granted.has(tab.origin);
    if (!policy.all) return false;
    if (granted.has(host(tab.origin)) || granted.has(new URL(tab.origin).protocol + '//*/*')) return true;
    if (bridge.status(tab).loaded) return true;
    return narrowAccess(tab);
  }

  function snapshot(tab) {
    const warning = activeCommand ? '' : pendingWarning;
    return { ...(policy ?? emptyPolicy), missing, cleanup: !!cleanup, retry: retry || !!warning,
      error: warning || cleanup?.message || error, busy: unavailable(), enabled: enabled(tab) };
  }

  // Both the gateway and page admission need the final grant after replacement.
  async function hasAccess(pattern) {
    const permitted = await contains(pattern);
    if (!switching) return permitted;
    await switching;
    return contains(pattern);
  }

  async function allowed(origin) {
    if (!policy) await ensurePolicy();
    if (!webOrigin(origin) || !selected(origin)) return false;
    return await hasAccess(accessPattern(origin)) && selected(origin);
  }

  async function ensurePolicy() {
    if (started) await initialize();
    if (!policy) throw new Error('Site choices unavailable');
  }

  function initialize() {
    started = true;
    if (!loading) loading = load().catch(() => {
      retry = true;
      error = 'Could not load site visibility settings. Try again.';
    }).finally(() => { loading = null; changed(); });
    return loading;
  }

  async function load() {
    await prepare?.();
    const [saved, pending] = await Promise.all([local.get('gatewaySites'), session.get('pendingGatewaySites')]);
    policy = policyFrom(saved.gatewaySites);
    if (Object.hasOwn(pending, 'pendingGatewaySites')) {
      pendingWarning = unsavedWarning;
      // Session data can only narrow permanent choices, never grant access.
      const reduced = policyFrom(pending.pendingGatewaySites);
      const retained = new Set(reduced.origins);
      policy = { all: policy.all && reduced.all, origins: policy.origins.filter(origin => retained.has(origin)) };
    }
    error = '';
    await refresh();
  }

  async function checkAccess() {
    // Known sites need exact permission status even when a wildcard is missing.
    const choices = policy.all ? [...allHosts, ...policy.origins] : policy.origins;
    const gateway = endpoint();
    const origins = unique([...policy.origins, ...bridge.origins(), ...allHosts, loopback, gateway].filter(Boolean));
    granted = await grantedOrigins(origins, contains);
    tabAccess = new WeakMap();
    missing = choices.filter(origin => !granted.has(origin));
    // Documents that arrived during this check make their own admission check.
    const revoked = new Set(origins.filter(origin => !granted.has(origin)));
    bridge.restrict(origin => selected(origin) && !revoked.has(origin));
    if (activeCommand) return;
    // Later site revocations use Restore site access. Gateway access always needs Retry.
    replacementPending = replacementPending && !policy.all && missing.length > 0;
    cleanup = permissionCleanup(gateway);
  }

  // Keep the scope of each Retry tied to the warning the user sees.
  function permissionCleanup(gateway) {
    if (policy.all) return null;
    if (allHosts.some(pattern => granted.has(pattern))) {
      return { message: 'Browser access still covers all sites. Retry to remove broad access.', retry: individual };
    }
    const desktop = [loopback, gateway].filter(pattern => pattern && !granted.has(pattern));
    if (desktop.length) {
      return { message: 'Browser access to the desktop gateway is missing. Retry to restore it.',
        retry: () => requestAccess(desktop) };
    }
    return replacementPending
      ? { message: 'Some saved sites are missing browser access. Retry to restore it.', retry: restore }
      : null;
  }

  // Removing a host also removes grants for individual ports. Start the lookup
  // before requesting access, without yielding the click gesture.
  async function hostWasUnused(pattern) {
    try {
      const { origins } = await permissions.getAll();
      return origins.every(origin => !allHosts.includes(origin) && host(origin) !== pattern);
    } catch { return false; }
  }

  async function undoSiteGrant(pattern, unused) {
    if (!await unused || requiredHosts().includes(pattern)) return false;
    return permissions.remove({ origins: [pattern] }).catch(() => false);
  }

  async function requestAccess(origins) {
    try { return await permissions.request({ origins }); }
    catch (cause) {
      if (cause?.message !== 'Could not find an active window.') throw cause;
      return await promptInView(activeCommand.port, origins) && permissions.contains({ origins });
    }
  }

  async function enable(next, patterns, unused) {
    if (patterns.length && !await requestAccess(patterns)) {
      error = 'Site access declined.';
      return false;
    }
    try {
      if (pendingWarning) await persistReduction();
      await register(chrome, next);
      await local.set({ gatewaySites: next });
    } catch (cause) {
      if (!unused || await undoSiteGrant(patterns[0], unused)) throw cause;
      error = 'Could not make RailOxide visible to this site. Browser access may remain. Try again or review site access in your browser’s extension settings.';
      return false;
    }
    policy = next;
    return true;
  }

  function requiredHosts() {
    return unique([loopback, endpoint(), ...policy.origins].filter(Boolean).map(host));
  }

  async function persistReduction() {
    await local.set({ gatewaySites: policy });
    await session.remove('pendingGatewaySites');
    pendingWarning = '';
  }

  // Keep the narrower policy across idle worker shutdowns until the local
  // write succeeds. Still attempt the durable write if session storage fails.
  async function saveReduction() {
    pendingWarning = unsavedWarning;
    try { await session.set({ pendingGatewaySites: policy }); }
    catch { pendingWarning = 'Could not save your change. Retry now or site access may return.'; }
    await persistReduction();
  }

  async function remove(origin) {
    if (!policy.origins.includes(origin)) return;
    policy = { ...policy, origins: policy.origins.filter(item => item !== origin) };
    bridge.restrict(selected);
    try { await saveReduction(); }
    finally {
      const pattern = host(origin);
      if (!policy.all && !requiredHosts().includes(pattern)) await permissions.remove({ origins: [pattern] });
    }
  }

  // Removing the wildcard can also remove narrower grants. Issue both calls
  // with the same click gesture and inspect final access after BOTH settle.
  async function narrow() {
    const needed = requiredHosts();
    // Removing even an absent wildcard can revoke working grants for that scheme.
    const broad = allHosts.filter(pattern => granted.has(pattern));
    replacementPending = true;
    const removeAll = broad.length ? permissions.remove({ origins: broad }) : null;
    const restore = requestAccess(needed);
    await Promise.allSettled([removeAll, restore]);
  }

  async function individual() {
    policy = { ...policy, all: false };
    bridge.restrict(selected);
    bridge.pause();
    let release;
    switching = new Promise(resolve => { release = resolve; });
    try {
      const [access, saved] = await Promise.allSettled([narrow(), saveReduction()]);
      if (access.status === 'rejected' || saved.status === 'rejected') {
        error = 'Could not finish switching to individual sites. Retry cleanup.';
      }
    } finally {
      switching = null;
      release();
    }
  }

  async function confirmSite(tab, token) {
    const confirmed = token && token === tab?.token;
    if (!confirmed || !webOrigin(tab.origin)) {
      error = 'The current tab changed. Check the site and try again.';
      return;
    }
    const next = { ...policy, origins: unique([...policy.origins, tab.origin]) };
    const pattern = host(tab.origin);
    // Keep this site only changes the list retained after switch-off.
    if (policy.all) return enable(next, enabled(tab) ? [] : [pattern]);
    if (!await enable(next, [pattern], hostWasUnused(pattern))) return;
    try { await activate(tab); }
    catch { error = 'Reload the page to make RailOxide visible.'; }
  }

  function restore() {
    if (!missing.length) return;
    return enable(policy, policy.all ? allHosts : unique(missing.map(host)));
  }

  function retryChange() {
    if (pendingWarning) return saveReduction();
    // Registration failures are retried by the final refresh.
    return cleanup?.retry();
  }

  function apply(message, tab) {
    switch (message.action) {
      case 'enable': return confirmSite(tab, message.token);
      case 'all': return enable({ ...policy, all: true }, allHosts);
      case 'individual': return policy.all && individual();
      case 'remove': return remove(message.origin);
      case 'restore': return restore();
      case 'retry': return retryChange();
    }
  }

  async function command(message, tab, port) {
    if (unavailable()) return 'busy';
    if (!policy) {
      if (message.action === 'retry') return initialize();
      error = 'Change not applied. Select Retry to load site settings, then try again.';
      changed();
      return;
    }
    const previous = policy;
    activeCommand = { port };
    error = '';
    try {
      // Start before yielding. The popup may disappear while approval is pending.
      const operation = apply(message, tab);
      changed();
      await operation;
      // Removing a saved site under all-sites mode leaves it visible.
      if (policy.all) return;
      if (previous.all || previous.origins.length > policy.origins.length) return 'hidden';
    } catch {
      error = 'Couldn’t update site access. Try again.';
    } finally {
      activeCommand = null;
      await refresh();
    }
  }

  // During a prompt the browser can still revoke access elsewhere. Check live
  // documents on those events, but leave registration to the pending command.
  async function reconcile() {
    do {
      checkAgain = false;
      try {
        await checkAccess();
        if (!activeCommand) await register(chrome, policy);
        retry = false;
      } catch {
        error = 'Could not refresh site visibility settings. Try again.';
        retry = true;
      }
    } while (checkAgain);
    checking = null;
    bridge.resume();
    changed();
  }

  function refresh() {
    if (!policy || switching) return;
    if (checking) {
      checkAgain = true;
      return checking;
    }
    checking = reconcile();
    return checking;
  }

  permissions.onAdded.addListener(refresh);
  permissions.onRemoved.addListener(() => {
    if (policy) bridge.pause();
    refresh();
  });
  chrome.runtime.onInstalled.addListener(refresh);
  chrome.runtime.onStartup.addListener(refresh);
  return { initialize, allowed, hasAccess, snapshot, command, refresh };
}
