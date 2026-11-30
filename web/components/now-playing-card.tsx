import type { ReactNode } from "react";

import { IconDisc } from "@tabler/icons-react";

import { ArtworkImage } from "@/components/artwork-image";
import { Card, CardContent } from "@/components/ui/card";
import { Visualiser } from "@/components/visualiser";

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
    <Card className="border-border/70 bg-card shadow-sm">
      <CardContent
        className={`flex items-center ${
          compact ? "gap-3 p-3 sm:gap-3 sm:p-3" : "gap-4 p-4 sm:gap-5 sm:p-5"
        }`}
      >
        {/* Artwork with a soft accent ring while playing. */}
        <div
          className={`relative shrink-0 overflow-hidden rounded-2xl bg-muted ring-1 ${
            isNowPlaying ? "shadow-[0_0_28px_-10px_var(--primary)] ring-primary/40" : "ring-border"
          } ${compact ? "size-14 sm:size-16" : "size-20 sm:size-24"}`}
        >
          {cover ? (
            <ArtworkImage
              src={cover}
              alt=""
              eager
              className="size-full rounded-2xl"
            />
          ) : (
            <div aria-hidden="true" className="grid size-full place-items-center">
              <IconDisc
                className={`size-10 text-muted-foreground ${isNowPlaying ? "animate-[spin_9s_linear_infinite]" : ""}`}
                stroke={1.5}
              />
            </div>
          )}
          {isNowPlaying && (
            <span className="absolute bottom-1.5 left-1.5 flex items-center gap-1 rounded-full bg-primary px-2 py-0.5 text-[10px] font-bold uppercase tracking-wider text-primary-foreground shadow">
              <span className="relative flex size-1.5" aria-hidden="true">
                <span className="absolute inline-flex size-full animate-ping rounded-full bg-current opacity-75" />
                <span className="relative inline-flex size-1.5 rounded-full bg-current" />
              </span>
              Live
            </span>
          )}
        </div>

        <div className="min-w-0 flex-1">
          <p className="mb-1 flex items-center gap-2">
            <span
              className={`text-[11px] font-semibold uppercase tracking-[0.16em] ${
                isNowPlaying ? "text-primary" : "text-muted-foreground"
              }`}
            >
              {isNowPlaying ? "Now playing" : "Last played"}
            </span>
            <Visualiser
              active={isNowPlaying}
              bars={compact ? 12 : 16}
              className={compact ? "h-4 w-12" : "h-5 w-16"}
            />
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
