"use client";

/**
 * Client-side artwork byte cache. The artwork URL resolver is already
 * cached, but the image *bytes* were re-downloaded from third-party CDNs on
 * every view. This store keeps decoded-ready blobs in IndexedDB so repeat
 * views paint from disk with zero network, and serves object URLs for a
 * single-download pipeline on first view.
 */

const DB_NAME = "resonance-artwork";
const STORE = "images";
const MAX_ENTRIES = 300;

interface Entry {
  url: string;
  blob: Blob;
  at: number;
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => {
      const store = req.result.createObjectStore(STORE, { keyPath: "url" });
      store.createIndex("at", "at", { unique: false });
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("indexeddb open failed"));
  });
}

async function readEntry(url: string): Promise<Entry | null> {
  try {
    const db = await openDb();
    try {
      return await new Promise<Entry | null>((resolve, reject) => {
        const tx = db.transaction(STORE, "readonly");
        const req = tx.objectStore(STORE).get(url);
        req.onsuccess = () => resolve((req.result as Entry | undefined) ?? null);
        req.onerror = () => reject(req.error ?? new Error("indexeddb get failed"));
      });
    } finally {
      db.close();
    }
  } catch {
    return null;
  }
}

async function writeEntry(url: string, blob: Blob): Promise<void> {
  try {
    const db = await openDb();
    try {
      const count: number = await new Promise((resolve, reject) => {
        const tx = db.transaction(STORE, "readonly");
        const req = tx.objectStore(STORE).count();
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error ?? new Error("indexeddb count failed"));
      });
      if (count >= MAX_ENTRIES) {
        await new Promise<void>((resolve) => {
          const tx = db.transaction(STORE, "readwrite");
          const store = tx.objectStore(STORE);
          const cursor = store.index("at").openCursor();
          let pruned = 0;
          cursor.onsuccess = () => {
            const c = cursor.result;
            // Evict the oldest ~10% to amortize pruning cost.
            if (c && pruned < Math.max(1, Math.floor(MAX_ENTRIES / 10))) {
              c.delete();
              pruned += 1;
              c.continue();
            } else {
              resolve();
            }
          };
          cursor.onerror = () => resolve();
        });
      }
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE, "readwrite");
        const req = tx.objectStore(STORE).put({ url, blob, at: Date.now() } satisfies Entry);
        req.onsuccess = () => resolve();
        req.onerror = () => reject(req.error ?? new Error("indexeddb put failed"));
      });
    } finally {
      db.close();
    }
  } catch {
    /* cache is best-effort (private mode, quota); network still works */
  }
}

/** In-flight dedupe: one fetch per URL no matter how many tiles ask. */
const inflight = new Map<string, Promise<string | null>>();

/**
 * Resolve a remote artwork URL to a locally-created object URL. Hits come
 * from IndexedDB with no network; misses download once, persist, and hand
 * back an object URL for the same bytes. Returns null when unresolvable
 * (caller falls back to the remote URL or a placeholder).
 */
export function resolveArtworkObjectUrl(remoteUrl: string): Promise<string | null> {
  if (!/^https?:\/\//i.test(remoteUrl)) return Promise.resolve(null);
  const hit = inflight.get(remoteUrl);
  if (hit) return hit;
  const p = (async (): Promise<string | null> => {
    try {
      const entry = await readEntry(remoteUrl);
      const blob = entry?.blob;
      if (blob instanceof Blob && blob.size > 0 && blob.type.startsWith("image/")) {
        return URL.createObjectURL(blob);
      }
      const res = await fetch(remoteUrl, { mode: "cors", credentials: "omit" });
      if (!res.ok) return null;
      const fresh = await res.blob();
      if (!(fresh.size > 0 && fresh.type.startsWith("image/"))) return null;
      void writeEntry(remoteUrl, fresh);
      return URL.createObjectURL(fresh);
    } catch {
      return null;
    } finally {
      inflight.delete(remoteUrl);
    }
  })();
  inflight.set(remoteUrl, p);
  return p;
}
