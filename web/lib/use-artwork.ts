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

function hasArt(e: ArtworkEntry) {
  return e.cover != null || e.artist_image != null;
}

/**
 * Session memory: tiles remount on every tab switch, the network should
 * not. Hits live for the session; misses expire after 2 minutes so tiles
 * that went gray during a provider outage recover on their own.
 */
const MISS_TTL_MS = 2 * 60 * 1000;
// Artwork resolution can fan out to several external catalogs. Fetch the
// first few (currently playing + featured tiles) before the below-the-fold
// grid so those assets don't queue behind slow fallbacks.
const PRIORITY_LOOKUPS = 4;
const clientCache = new Map<string, { at: number; entry: ArtworkEntry }>();
/** In-flight dedupe: one request per key no matter how many tiles ask. */
const inflight = new Map<string, Promise<ArtworkEntry>>();

function cached(key: string): ArtworkEntry | undefined {
  const c = clientCache.get(key);
  if (!c) return undefined;
  if (!hasArt(c.entry) && Date.now() - c.at > MISS_TTL_MS) {
    clientCache.delete(key);
    return undefined;
  }
  return c.entry;
}

function fetchEntry(
  key: string,
  token: string | null,
  item: ArtworkKey,
): Promise<ArtworkEntry> {
  const hit = cached(key);
  if (hit) return Promise.resolve(hit);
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
        clientCache.set(key, { at: Date.now(), entry });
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

/**
 * Batch-fetch artwork for a set of entities (cached client- and
 * server-side). Pass an explicit token for anonymous browsing (null sends
 * no credential); omit it to keep the legacy session requirement, which
 * existing call sites rely on.
 */
export function useArtworks(items: ArtworkKey[], token?: string | null) {
  const { session } = useAuth();
  const effective = token !== undefined ? token : (session?.token ?? null);
  const requireSession = token === undefined;
  const [art, setArt] = useState<Record<string, ArtworkEntry>>({});
  const signature = items.map(keyOf).join("\n");

  useEffect(() => {
    if (items.length === 0) return;
    if (requireSession && !session) return;
    let live = true;
    // Serve what the session already knows immediately; fetch the rest once.
    const base: Record<string, ArtworkEntry> = {};
    const missing: { key: string; item: ArtworkKey }[] = [];
    for (const item of items) {
      const k = keyOf(item);
      const hit = cached(k);
      if (hit) base[k] = hit;
      else missing.push({ key: k, item });
    }
    setArt(base);
    if (missing.length === 0) return;
    const load = async ({ key, item }: { key: string; item: ArtworkKey }) => {
      try {
        const entry = await fetchEntry(key, effective, item);
        if (live) {
          setArt((current) => ({ ...current, [key]: entry }));
        }
      } catch {
        /* art is decorative; the row renders without it */
      }
    };
    void (async () => {
      // Prioritize the now-playing tile and the first featured/list assets.
      await Promise.all(missing.slice(0, PRIORITY_LOOKUPS).map(load));
      if (!live) return;
      // Start lower-priority lookups after the featured assets have had a
      // head start. Results are applied individually as soon as they arrive.
      if (missing.length > PRIORITY_LOOKUPS) {
        await new Promise<void>((resolve) => {
          if ("requestIdleCallback" in window) {
            window.requestIdleCallback(() => resolve(), { timeout: 1500 });
          } else {
            globalThis.setTimeout(resolve, 0);
          }
        });
      }
      const rest = missing.slice(PRIORITY_LOOKUPS);
      for (let i = 0; live && i < rest.length; i += PRIORITY_LOOKUPS) {
        await Promise.all(rest.slice(i, i + PRIORITY_LOOKUPS).map(load));
      }
    })();
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effective, session, signature]);

  return art;
}
