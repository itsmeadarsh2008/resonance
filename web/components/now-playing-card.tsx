import type { ReactNode } from "react";

import { IconDisc } from "@tabler/icons-react";

import { Card, CardContent } from "@/components/ui/card";

interface NowPlayingCardProps {
  state: "now-playing" | "last-played";
  artist: string;
  track: string;
  album: string | null;
  cover: string | null;
  listenedAt?: string | null;
  action?: ReactNode;
  compact?: boolean;
}

export function NowPlayingCard({
  state,
  artist,
  track,
  album,
  cover,
  listenedAt,
  action,
  compact = false,
}: NowPlayingCardProps) {
  const isNowPlaying = state === "now-playing";

  return (
    <Card className="overflow-hidden border-border/70">
      <CardContent
        className={`flex items-center ${
          compact ? "gap-3 p-3 sm:gap-3 sm:p-3" : "gap-4 p-4 sm:gap-5 sm:p-5"
        }`}
      >
        <div
          className={`shrink-0 overflow-hidden rounded-xl bg-muted shadow-md ring-1 ring-border/70 ${
            compact ? "size-14 sm:size-16" : "size-20 sm:size-24"
          }`}
        >
          {cover ? (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={cover}
              alt=""
              className="size-full object-cover"
              fetchPriority="high"
            />
          ) : (
            <div aria-hidden="true" className="grid size-full place-items-center">
              <IconDisc className="size-10 text-muted-foreground" stroke={1.5} />
            </div>
          )}
        </div>
        <div className="min-w-0 flex-1">
          <p
            className={`mb-1 text-[11px] font-semibold uppercase tracking-[0.16em] ${
              isNowPlaying ? "text-primary" : "text-muted-foreground"
            }`}
          >
            {isNowPlaying ? "Now playing" : "Last played"}
          </p>
          <h2
            className={`truncate font-heading font-semibold leading-tight ${
              compact ? "text-base sm:text-lg" : "text-lg sm:text-xl"
            }`}
          >
            {track}
          </h2>
          <p className="truncate text-sm text-muted-foreground">
            {artist}
            {album ? ` · ${album}` : ""}
          </p>
          {!isNowPlaying && listenedAt && (
            <time
              dateTime={listenedAt}
              className="mt-1 block truncate text-xs text-muted-foreground/80"
            >
              {new Date(listenedAt).toLocaleString()}
            </time>
          )}
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </CardContent>
    </Card>
  );
}
