/* Cross-origin isolation Service Worker for static hosts (e.g. GitHub Pages)
 * that cannot set COOP/COEP HTTP headers. Enables SharedArrayBuffer so
 * homr-web / onnxruntime-web can run multi-threaded WASM (decoder + CPU fallback).
 */
if (typeof window === 'undefined') {
  self.addEventListener('install', () => {
    self.skipWaiting();
  });

  self.addEventListener('activate', (event) => {
    event.waitUntil(self.clients.claim());
  });

  self.addEventListener('fetch', (event) => {
    const req = event.request;
    if (req.cache === 'only-if-cached' && req.mode !== 'same-origin') {
      return;
    }

    let reqUrl;
    try {
      reqUrl = new URL(req.url);
    } catch {
      return;
    }
    // Only decorate same-origin responses; cross-origin CDN/model/font requests
    // already send CORS/CORP headers and must pass through untouched.
    if (reqUrl.origin !== self.location.origin) {
      return;
    }

    event.respondWith(
      fetch(req)
        .then((res) => {
          if (res.status === 0) {
            return res;
          }
          const headers = new Headers(res.headers);
          headers.set('Cross-Origin-Embedder-Policy', 'require-corp');
          headers.set('Cross-Origin-Opener-Policy', 'same-origin');
          headers.set('Cross-Origin-Resource-Policy', 'cross-origin');

          const isNullBody = res.status === 101 || res.status === 204 || res.status === 205 || res.status === 304;
          return new Response(isNullBody ? null : res.body, {
            status: res.status,
            statusText: res.statusText,
            headers,
          });
        })
        .catch(() => fetch(req))
    );
  });
} else {
  (() => {
    const RELOAD_KEY = 'coi-sw-reloaded';

    if (window.crossOriginIsolated) {
      try {
        sessionStorage.removeItem(RELOAD_KEY);
      } catch {
        /* ignore */
      }
      return;
    }

    if (!window.isSecureContext || !('serviceWorker' in navigator)) {
      return;
    }

    const reloadOnce = () => {
      try {
        if (sessionStorage.getItem(RELOAD_KEY) === '1') {
          return;
        }
        sessionStorage.setItem(RELOAD_KEY, '1');
      } catch {
        return;
      }
      window.location.reload();
    };

    const scriptSrc = document.currentScript && document.currentScript.src
      ? document.currentScript.src
      : './coi-serviceworker.js';

    navigator.serviceWorker
      .register(scriptSrc)
      .then((reg) => {
        if (reg.active && !navigator.serviceWorker.controller) {
          reloadOnce();
          return;
        }
        reg.addEventListener('updatefound', () => {
          const worker = reg.installing;
          if (!worker) return;
          worker.addEventListener('statechange', () => {
            if (worker.state === 'activated' && !window.crossOriginIsolated) {
              reloadOnce();
            }
          });
        });
      })
      .catch(() => {
        /* Gracefully fall back to single-threaded WASM if SW is unavailable */
      });

    navigator.serviceWorker.addEventListener('controllerchange', () => {
      if (!window.crossOriginIsolated) {
        reloadOnce();
      }
    });
  })();
}
