"use client";

/**
 * Tiny IndexedDB wrapper for the uploaded video backdrop. Videos are far
 * too large for localStorage data URLs, so the blob lives here and the
 * appearance settings only keep a lookup id.
 */

const DB_NAME = "resonance-appearance";
const STORE = "backdrop";
const VIDEO_KEY = "video";

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore(STORE);
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("indexeddb open failed"));
  });
}

async function withStore<T>(
  mode: IDBTransactionMode,
  fn: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await openDb();
  try {
    return await new Promise<T>((resolve, reject) => {
      const tx = db.transaction(STORE, mode);
      const req = fn(tx.objectStore(STORE));
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error ?? new Error("indexeddb request failed"));
    });
  } finally {
    db.close();
  }
}

export async function putBackdropVideo(blob: Blob): Promise<void> {
  await withStore("readwrite", (s) => s.put(blob, VIDEO_KEY));
}

export async function getBackdropVideo(): Promise<Blob | null> {
  try {
    const blob = await withStore("readonly", (s) => s.get(VIDEO_KEY));
    return blob instanceof Blob ? blob : null;
  } catch {
    return null;
  }
}

export async function clearBackdropVideo(): Promise<void> {
  try {
    await withStore("readwrite", (s) => s.delete(VIDEO_KEY));
  } catch {
    /* freeing space is best-effort */
  }
}
