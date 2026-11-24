"use client";

import { useCallback, useEffect, useState } from "react";

import { Glyph } from "@/components/islandcn/glyph";
import { HeartGlyph, MusicGlyph } from "@/components/islandcn/glyphs";
import {
  BottomBar,
  ExpandedBottom,
  ExpandedSide,
  SensorRow,
} from "@/components/islandcn/island-layout";
import {
  CompactText,
  ContextLabel,
  ExpandedSubtitle,
  MinimalPair,
  TitleStack,
} from "@/components/islandcn/island-text";
import { Artwork } from "@/components/islandcn/artwork";
import { IslandButton } from "@/components/islandcn/island-button";
import { LevelMeter } from "@/components/islandcn/level-meter";
import { TickingTime } from "@/components/islandcn/ticking-time";
import { islandAccent, islandInk } from "@/components/islandcn/theme";
import { useActivity } from "@/components/islandcn/use-activity";
import { API_BASE } from "@/lib/api";
import { useAuth } from "@/lib/auth";

interface Track {
  artist: string;
  track: string;
  album: string | null;
  /** Unix seconds the current play started at (server clock). */
  startedAt: number | null;
}

function Activity({ item, loved, onLove }: { item: Track; loved: boolean; onLove: () => void }) {
  const accent = islandAccent.green;
  const seed = `${item.artist} — ${item.track}`;
  useActivity(
    () => ({
      id: "now-playing",
      group: "playback",
      label: `Now playing ${item.track} by ${item.artist}`,
      compact: {
        leading: <Artwork seed={seed} size={22} />,
        trailing: <LevelMeter bars={4} color={accent} height={14} />,
      },
      minimal: (
        <MinimalPair
          leading={<Artwork seed={seed} size={18} />}
          trailing={<CompactText>Live</CompactText>}
        />
      ),
      expanded: {
        leading: (
          <ExpandedSide>
            <Artwork seed={seed} size={60} />
          </ExpandedSide>
        ),
        center: <TitleStack title={item.track} subtitle={item.artist} />,
        trailing: (
          <ExpandedSide align="end">
            <IslandButton
              onPress={onLove}
              label={loved ? "Loved" : "Love this track"}
            >
              <Glyph icon={HeartGlyph} color={loved ? islandAccent.red : islandInk.secondary} />
            </IslandButton>
          </ExpandedSide>
        ),
        bottom: (
          <ExpandedBottom gap={6}>
            <ExpandedSubtitle color={islandInk.secondary}>
              {item.album ?? "Now scrobbling"}
              {item.startedAt != null && (
                <>
                  {" · "}
                  <TickingTime source={{ kind: "elapsed", since: item.startedAt * 1000 }} />
                </>
              )}
            </ExpandedSubtitle>
            <BottomBar>
              <SensorRow glyph={<Glyph icon={MusicGlyph} color={accent} size={18} />}>
                <ContextLabel>Now playing</ContextLabel>
              </SensorRow>
            </BottomBar>
          </ExpandedBottom>
        ),
      },
    }),
    [item.artist, item.track, item.album, item.startedAt, loved, onLove, accent, seed],
  );
  return null;
}

/** Live now-playing island: polls the API, also listens on the SSE feed. */
export function NowPlayingIsland() {
  const { session } = useAuth();
  const [item, setItem] = useState<Track | null>(null);
  const [loved, setLoved] = useState(false);

  const fetchNow = useCallback(async () => {
    if (!session) {
      setItem(null);
      return;
    }
    try {
      const res = await fetch(
        `${API_BASE}/api/v1/users/${session.username}/nowplaying`,
        { headers: { Authorization: `Bearer ${session.token}` } },
      );
      if (!res.ok) return;
      const data = await res.json();
      const np = data.now_playing;
      setItem(
        np
          ? {
              artist: np.artist as string,
              track: np.track as string,
              album: (np.album as string | null) ?? null,
              startedAt: (np.started_at as number | null) ?? null,
            }
          : null,
      );
    } catch {
      /* offline: island stays idle */
    }
  }, [session]);

  useEffect(() => {
    fetchNow();
    const t = setInterval(fetchNow, 15000);
    return () => clearInterval(t);
  }, [fetchNow]);

  useEffect(() => {
    if (!session) return;
    const es = new EventSource(`${API_BASE}/api/v1/stream?topic=nowplaying`);
    es.onmessage = () => fetchNow();
    es.onerror = () => es.close();
    return () => es.close();
  }, [session, fetchNow]);

  const onLove = useCallback(async () => {
    if (!session || !item) return;
    const next = !loved;
    setLoved(next);
    try {
      await fetch(`${API_BASE}/api/v1/users/${session.username}/loves`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${session.token}`,
        },
        body: JSON.stringify({ artist: item.artist, track: item.track, loved: next }),
      });
    } catch {
      setLoved(!next);
    }
  }, [session, item, loved]);

  if (!item) return null;
  return (
    <Activity
      key={`${item.artist} - ${item.track}`}
      item={item}
      loved={loved}
      onLove={onLove}
    />
  );
}
