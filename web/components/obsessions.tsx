"use client";

import { useAuth } from "@/lib/auth";
import { formatNumber } from "@/lib/format";
import { useApi } from "@/lib/use-api";
import { useArtworks } from "@/lib/use-artwork";
import { Badge } from "@/components/ui/badge";
import { TrackText } from "@/components/track-text";
import { Skeleton } from "@/components/ui/skeleton";

export interface Obsession {
  artist: string;
  track: string;
  album: string | null;
  plays: number;
  prev_plays: number;
  rank: number;
  rank_delta: number | null;
  is_new: boolean;
}

function Trend({ delta, isNew }: { delta: number | null; isNew: boolean }) {
  if (isNew) {
    return <Badge variant="secondary">New</Badge>;
  }
  if (delta === null || delta === 0) {
    return <span className="font-mono text-xs text-muted-foreground">–</span>;
  }
  if (delta > 0) {
    return <span className="font-mono text-xs font-bold tabular-nums text-primary">▲{formatNumber(delta)}</span>;
  }
  return (
    <span className="font-mono text-xs tabular-nums text-muted-foreground">▽{formatNumber(-delta)}</span>
  );
}

/** Heavy rotation over the last 7 days with movement vs the prior week. */
export function Obsessions({ username }: { username: string }) {
  const { session } = useAuth();
  const data = useApi<{ items: Obsession[] }>(
    session ? `/api/v1/users/${username}/obsessions` : null,
  );
  const art = useArtworks(
    (data.data?.items ?? []).map((o) => ({ artist: o.artist, track: o.track, album: o.album })),
  );
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;

  if (data.loading) {
    return (
      <div className="flex flex-col gap-2">
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
        <Skeleton className="h-12 w-full" />
      </div>
    );
  }
  if (!data.data?.items.length) {
    return <p className="text-sm text-muted-foreground">Nothing on repeat this week.</p>;
  }
  return (
    <ol className="flex flex-col">
      {data.data.items.map((o) => (
        <li
          key={`${o.artist}-${o.track}`}
          className="flex items-center gap-3 border-b py-2.5 last:border-0"
        >
          <span className="w-6 shrink-0 font-mono text-sm tabular-nums text-muted-foreground">
            {String(o.rank).padStart(2, "0")}
          </span>
          {art[artKey(o.artist, o.track, o.album)]?.cover ? (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={art[artKey(o.artist, o.track, o.album)]!.cover!.url}
              alt=""
              className="size-11 shrink-0 rounded-md object-cover"
              loading="lazy"
            />
          ) : (
            <span className="size-11 shrink-0 rounded-md bg-muted" />
          )}
          <div className="min-w-0 flex-1">
            <TrackText
              track={o.track}
              artist={o.artist}
              detail={`${formatNumber(o.plays)} plays this week${o.prev_plays > 0 ? ` · ${formatNumber(o.prev_plays)} before` : ""}`}
            />
          </div>
          <Trend delta={o.rank_delta} isNew={o.is_new} />
        </li>
      ))}
    </ol>
  );
}
