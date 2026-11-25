"use client";

import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";

export interface ArtworkEntry {
  cover: { url: string; source: string; attribution?: string | null } | null;
  artist_image: { url: string; source: string; attribution?: string | null } | null;
}

export interface ArtworkKey {
  artist: string;
  track?: string | null;
  album?: string | null;
}

function keyOf(k: ArtworkKey) {
  return `${k.artist}|||${k.track ?? ""}|||${k.album ?? ""}`;
}

/** Session memory: tiles remount on every tab switch, the network should not. */
const clientCache = new Map<string, ArtworkEntry>();
/** In-flight dedupe: one request per key no matter how many tiles ask. */
const inflight = new Map<string, Promise<ArtworkEntry>>();

function fetchEntry(
  key: string,
  token: string,
  item: ArtworkKey,
): Promise<ArtworkEntry> {
  const cached = clientCache.get(key);
  if (cached) return Promise.resolve(cached);
  let p = inflight.get(key);
  if (!p) {
    const params = new URLSearchParams({ artist: item.artist });
    if (item.track) params.set("track", item.track);
    if (item.album) params.set("album", item.album);
    p = api<ArtworkEntry>(
      `/api/v1/metadata/artwork?${params.toString()}`,
      token,
    ).then(
      (entry) => {
        inflight.delete(key);
        clientCache.set(key, entry);
        return entry;
      },
      (err) => {
        inflight.delete(key);
        throw err;
      },
    );
    inflight.set(key, p);
  }
  return p;
}

/** Batch-fetch artwork for a set of entities (cached client- and server-side). */
export function useArtworks(items: ArtworkKey[]) {
  const { session } = useAuth();
  const [art, setArt] = useState<Record<string, ArtworkEntry>>({});
  const signature = items.map(keyOf).join("\n");

  useEffect(() => {
    if (!session || items.length === 0) return;
    let live = true;
    // Serve what the session already knows immediately; fetch the rest once.
    const base: Record<string, ArtworkEntry> = {};
    const missing: { key: string; item: ArtworkKey }[] = [];
    for (const item of items) {
      const k = keyOf(item);
      const hit = clientCache.get(k);
      if (hit) base[k] = hit;
      else missing.push({ key: k, item });
    }
    if (Object.keys(base).length > 0) setArt(base);
    if (missing.length === 0) return;
    (async () => {
      const out: Record<string, ArtworkEntry> = {};
      await Promise.all(
        missing.map(async ({ key, item }) => {
          try {
            out[key] = await fetchEntry(key, session.token, item);
          } catch {
            /* art is decorative; the row renders without it */
          }
        }),
      );
      if (live) setArt({ ...base, ...out });
    })();
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session, signature]);

  return art;
}
