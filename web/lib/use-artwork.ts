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

/** Batch-fetch artwork for a set of entities (parallel, cached server-side). */
export function useArtworks(items: ArtworkKey[]) {
  const { session } = useAuth();
  const [art, setArt] = useState<Record<string, ArtworkEntry>>({});
  const signature = items.map(keyOf).join("\n");

  useEffect(() => {
    if (!session || items.length === 0) return;
    let live = true;
    (async () => {
      const out: Record<string, ArtworkEntry> = {};
      await Promise.all(
        items.map(async (item) => {
          try {
            const params = new URLSearchParams({ artist: item.artist });
            if (item.track) params.set("track", item.track);
            if (item.album) params.set("album", item.album);
            out[keyOf(item)] = await api<ArtworkEntry>(
              `/api/v1/metadata/artwork?${params.toString()}`,
              session.token,
            );
          } catch {
            /* art is decorative; the row renders without it */
          }
        }),
      );
      if (live) setArt(out);
    })();
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session, signature]);

  return art;
}
