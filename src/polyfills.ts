// Lightweight polyfills for newer ES/TC39 builtins used by pdfjs-dist v6
// so older Safari/iOS/Chrome/Firefox browsers never throw on load.

type WithResolversFn = <T>() => {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
  reject: (reason?: unknown) => void;
};

if (typeof (Promise as unknown as { withResolvers?: WithResolversFn }).withResolvers !== 'function') {
  Object.defineProperty(Promise, 'withResolvers', {
    configurable: true,
    writable: true,
    value<T>() {
      let resolve!: (value: T | PromiseLike<T>) => void;
      let reject!: (reason?: unknown) => void;
      const promise = new Promise<T>((res, rej) => {
        resolve = res;
        reject = rej;
      });
      return { promise, resolve, reject };
    },
  });
}

if (typeof (Map.prototype as unknown as { getOrInsertComputed?: unknown }).getOrInsertComputed !== 'function') {
  Object.defineProperty(Map.prototype, 'getOrInsertComputed', {
    configurable: true,
    writable: true,
    value<K, V>(this: Map<K, V>, key: K, callbackFn: (key: K) => V): V {
      if (this.has(key)) return this.get(key) as V;
      const val = callbackFn(key);
      this.set(key, val);
      return val;
    },
  });
}

if (typeof (WeakMap.prototype as unknown as { getOrInsertComputed?: unknown }).getOrInsertComputed !== 'function') {
  Object.defineProperty(WeakMap.prototype, 'getOrInsertComputed', {
    configurable: true,
    writable: true,
    value<K extends object, V>(this: WeakMap<K, V>, key: K, callbackFn: (key: K) => V): V {
      if (this.has(key)) return this.get(key) as V;
      const val = callbackFn(key);
      this.set(key, val);
      return val;
    },
  });
}

if (typeof (Uint8Array as unknown as { fromBase64?: unknown }).fromBase64 !== 'function') {
  Object.defineProperty(Uint8Array, 'fromBase64', {
    configurable: true,
    writable: true,
    value(str: string): Uint8Array {
      const bin = atob(str.replace(/\s+/g, ''));
      const out = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
      return out;
    },
  });
}

export {};
