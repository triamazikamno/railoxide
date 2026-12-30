// Registered only alongside gateway-tor.js. Consume the synchronous port
// handoff at document_start, before site scripts can observe it.
window.addEventListener('railoxide-launcher', event => {
  event.stopImmediatePropagation();
  const [launcher] = event.ports;
  if (!chrome.extension.inIncognitoContext) return launcher.close();
  // Reattaching workers share one activation, including while it is in flight.
  let activation;
  globalThis[Symbol.for('railoxide-launcher')] = () => activation ??= new Promise(resolve => {
    launcher.onmessage = ({ data }) => {
      if (data === 'loaded') launcher.close();
      else activation = null;
      resolve(data === 'loaded');
    };
    launcher.postMessage('start');
  });
}, { capture: true, once: true });
