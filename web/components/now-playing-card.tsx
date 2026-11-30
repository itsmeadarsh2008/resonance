import type { ReactNode } from "react";

import { IconDisc } from "@tabler/icons-react";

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
    <Card className="relative overflow-hidden border-border/70">
      {/* Backdrop: blurred cover wash, or an accent wash without art. */}
      {cover ? (
        <>
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            src={cover}
            alt=""
            aria-hidden="true"
            className="absolute inset-0 size-full scale-110 object-cover opacity-40 blur-2xl"
          />
          <div
            aria-hidden="true"
            className="absolute inset-0 bg-gradient-to-r from-background via-background/80 to-background/40"
          />
        </>
      ) : (
        <div
          aria-hidden="true"
          className="absolute inset-0 bg-gradient-to-r from-primary/15 via-primary/5 to-transparent"
        />
      )}

      <CardContent
        className={`relative flex items-center ${
          compact ? "gap-3 p-3 sm:gap-3 sm:p-3" : "gap-4 p-4 sm:gap-5 sm:p-5"
        }`}
      >
        {/* Artwork with a live glow while playing. */}
        <div
          className={`relative shrink-0 overflow-hidden rounded-2xl bg-muted ring-1 ring-white/20 ${
            isNowPlaying ? "shadow-[0_0_36px_-8px_var(--primary)]" : "shadow-md ring-border/70"
          } ${compact ? "size-14 sm:size-16" : "size-20 sm:size-24"}`}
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
              <IconDisc
                className={`size-10 text-muted-foreground ${isNowPlaying ? "animate-[spin_9s_linear_infinite]" : ""}`}
                stroke={1.5}
              />
            </div>
          )}
        </div>

        <div className="min-w-0 flex-1">
          <p className="mb-1.5 flex items-center gap-2">
            {isNowPlaying && (
              <span className="relative flex size-2 shrink-0" aria-hidden="true">
                <span className="absolute inline-flex size-full animate-ping rounded-full bg-primary opacity-70" />
                <span className="relative inline-flex size-2 rounded-full bg-primary" />
              </span>
            )}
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
