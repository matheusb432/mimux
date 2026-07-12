(function registerServiceWorker() {
  if (!('serviceWorker' in navigator)) return;

  window.addEventListener('load', function onLoad() {
    navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(function report(error) {
      console.warn('service worker registration failed', error);
    });
  });
})();
