// Brave cannot target Tor tabs with executeScript. Hand off a private port at
// document_start. Only the isolated receiver gets to start the provider.
(() => {
  const { port1, port2 } = new MessageChannel();
  port1.onmessage = () => {
    try {
      // The packager embeds the same provider used for direct injection here.
      /* gateway-provider.js */
      port1.postMessage('loaded');
    } catch { port1.postMessage('failed'); }
  };
  window.dispatchEvent(new MessageEvent('railoxide-launcher', { ports: [port2] }));
})();
