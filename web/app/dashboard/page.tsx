"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useMemo, useState } from "react";

import { IconDisc, IconHeart } from "@tabler/icons-react";

import { api } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { useAlbumAccent } from "@/components/accent";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Obsessions } from "@/components/obsessions";
import { TrackText } from "@/components/track-text";
import { UserAvatar } from "@/components/user-avatar";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useArtworks } from "@/lib/use-artwork";
import type { ListenItem } from "@/lib/api";

type Period = "day" | "week" | "month" | "year" | "all";
const PERIODS: { value: Period; label: string }[] = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
  { value: "month", label: "Month" },
  { value: "year", label: "Year" },
  { value: "all", label: "All" },
];

interface Wrapped {
  total_plays: number;
  minutes: number;
  total_tracks: number;
  total_artists: number;
  total_albums: number;
  days_active: number;
  avg_daily_plays: number;
  longest_streak: number;
  streak_days: number;
  new_artists: number;
  top_artists: { artist: string; plays: number }[];
  top_tracks: { artist: string; track: string; plays: number }[];
  top_albums: { artist: string; album: string; plays: number }[];
  listening_clock: number[][];
  activity: { start: string; weeks: (number | null)[][] };
}

function Clock({ clock }: { clock: number[][] }) {
  const max = Math.max(1, ...clock.flat());
  const days = ["M", "T", "W", "T", "F", "S", "S"];
  return (
    <div className="flex gap-1">
      {clock.map((hours, h) => (
        <div key={h} className="flex flex-1 flex-col gap-1">
          {hours.map((v, d) => (
            <div
              key={d}
              title={`${h}:00 ${days[d]} — ${formatNumber(v)} plays`}
              className="aspect-square w-full rounded-sm"
              style={{ opacity: 0.08 + 0.92 * (v / max), backgroundColor: "var(--primary)" }}
            />
          ))}
        </div>
      ))}
    </div>
  );
}

function Heatmap({ weeks, streak }: { weeks: (number | null)[][]; streak: number }) {
  const max = Math.max(1, ...weeks.flat().filter((v): v is number => v !== null));
  const labels = ["Mon", "", "Wed", "", "Fri", "", ""];
  return (
    <div>
      <div className="flex gap-3">
        <div className="flex flex-col justify-between py-0.5 text-[10px] text-muted-foreground">
          {labels.map((l, i) => (
            <span key={i} className="leading-3">{l}</span>
          ))}
        </div>
        <div className="flex flex-1 gap-[3px] overflow-x-auto pb-1">
          {weeks.map((week, wi) => (
            <div key={wi} className="flex flex-1 flex-col gap-[3px]">
              {week.map((v, di) => (
                <div
                  key={di}
                  title={v === null ? "" : `${formatNumber(v)} plays`}
                  className="aspect-square w-full min-w-2 rounded-[2px]"
                  style={
                    v === null || v === 0
                      ? { backgroundColor: "var(--muted)" }
                      : {
                          backgroundColor: "var(--primary)",
                          opacity: 0.25 + 0.75 * (v / max),
                        }
                  }
                />
              ))}
            </div>
          ))}
        </div>
      </div>
      <div className="mt-2 flex items-center justify-between text-xs text-muted-foreground">
        <span>
          Streak · <span className="font-mono font-bold text-foreground">{formatNumber(streak)}</span>
        </span>
        <span className="flex items-center gap-1">
          Less
          {[0.15, 0.4, 0.65, 1].map((o) => (
            <span
              key={o}
              className="size-2.5 rounded-[2px]"
              style={{ backgroundColor: "var(--primary)", opacity: o }}
            />
          ))}
          More
        </span>
      </div>
    </div>
  );
}

function FeatureCard({
  image,
  title,
  subtitle,
  plays,
  fallback,
}: {
  image?: string | null;
  title: string;
  subtitle?: string;
  plays: number;
  fallback: string;
}) {
  return (
    <div className="relative overflow-hidden rounded-lg border bg-muted">
      {image ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img
          src={image}
          alt={title}
          className="aspect-square w-full object-cover"
          fetchPriority="high"
        />
      ) : (
        <div className="flex aspect-square w-full items-center justify-center font-mono text-4xl font-bold text-muted-foreground">
          {fallback}
        </div>
      )}
      <div className="absolute inset-0 bg-gradient-to-t from-black/85 via-black/20 to-transparent" />
      <div className="absolute inset-x-0 bottom-0 p-4">
        <div className="font-heading text-xl font-bold leading-tight text-white">{title}</div>
        {subtitle && <div className="truncate text-sm text-white/70">{subtitle}</div>}
        <div className="text-sm text-white/70">{formatNumber(plays)} plays</div>
      </div>
    </div>
  );
}

export default function DashboardPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [period, setPeriod] = useState<Period>("month");
  const [showAllStats, setShowAllStats] = useState(false);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const wrapped = useApi<Wrapped>(
    session ? `/api/v1/users/${session.username}/wrapped?period=${period}` : null,
  );
  const nowPlaying = useApi<{
    now_playing: { artist: string; track: string; album: string | null } | null;
  }>(
    session ? `/api/v1/users/${session.username}/nowplaying` : null,
  );
  const recent = useApi<{ items: ListenItem[] }>(
    session ? `/api/v1/users/${session.username}/listens?limit=10` : null,
  );

  const reloadNowPlaying = nowPlaying.reload;
  useEffect(() => {
    if (!session) return;
    const timer = window.setInterval(() => {
      void reloadNowPlaying();
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [reloadNowPlaying, session]);

  const np = nowPlaying.error ? null : nowPlaying.data?.now_playing ?? null;
  const lastPlayed = recent.data?.items[0] ?? null;
  const fallbackListen =
    nowPlaying.loading && nowPlaying.data === null && !nowPlaying.error ? null : lastPlayed;
  const featuredTrack = np
    ? { ...np, listenedAt: null }
    : fallbackListen
      ? { ...fallbackListen, listenedAt: fallbackListen.listened_at }
      : null;
  const recentItems = recent.data?.items ?? [];
  const omitRecentHead = Boolean(
    featuredTrack &&
      recentItems.length > 0 &&
      (!np ||
        (recentItems[0].artist === np.artist && recentItems[0].track === np.track)),
  );
  const visibleRecentItems = omitRecentHead ? recentItems.slice(1) : recentItems;
  const loves = useApi<{ items: { artist: string; track: string }[] }>(
    session ? `/api/v1/users/${session.username}/loves` : null,
  );
  const [lovedOverride, setLovedOverride] = useState<boolean | null>(null);
  useEffect(() => {
    setLovedOverride(null);
  }, [np?.artist, np?.track]);
  const isLoved =
    lovedOverride ??
    (np
      ? (loves.data?.items.some((l) => l.artist === np.artist && l.track === np.track) ?? false)
      : false);

  async function toggleLove() {
    if (!np || !session) return;
    const next = !isLoved;
    setLovedOverride(next);
    try {
      await api(`/api/v1/users/${session.username}/loves`, session.token, {
        method: "POST",
        body: JSON.stringify({ artist: np.artist, track: np.track, loved: next }),
      });
      loves.reload();
    } catch {
      setLovedOverride(!next);
    }
  }

  const art = useArtworks([
    ...(featuredTrack
      ? [{ artist: featuredTrack.artist, track: featuredTrack.track, album: featuredTrack.album }]
      : []),
    ...(wrapped.data?.top_artists.map((a) => ({ artist: a.artist })) ?? []),
    ...(wrapped.data?.top_tracks.map((t) => ({ artist: t.artist, track: t.track })) ?? []),
    ...(wrapped.data?.top_albums.map((a) => ({ artist: a.artist, album: a.album })) ?? []),
    ...(recent.data?.items.map((l) => ({ artist: l.artist, track: l.track, album: l.album })) ??
      []),
  ]);
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;
  const featuredCover = featuredTrack
    ? (art[artKey(featuredTrack.artist, featuredTrack.track, featuredTrack.album)]?.cover?.url ??
      null)
    : null;

  const stats: [string, string][] = useMemo(() => {
    const w = wrapped.data;
    if (!w) return [];
    return [
      [formatNumber(w.total_plays), "Plays"],
      [formatNumber(w.minutes), "Minutes"],
      [formatNumber(w.total_tracks), "Tracks"],
      [formatNumber(w.total_artists), "Artists"],
      [formatNumber(w.total_albums), "Albums"],
      [formatNumber(w.days_active), "Days Active"],
      [formatNumber(w.avg_daily_plays), "Avg. Daily Plays"],
      [formatNumber(w.longest_streak), "Longest Streak"],
      [formatNumber(w.streak_days), "Day Streak"],
      [formatNumber(w.new_artists), "New Artists"],
    ];
  }, [wrapped.data]);

  // Accent follows the #1 album's art; falls back to the static theme.
  const topAlbum = wrapped.data?.top_albums[0];
  const topAlbumCover = topAlbum
    ? (art[artKey(topAlbum.artist, undefined, topAlbum.album)]?.cover?.url ?? null)
    : null;
  useAlbumAccent(topAlbumCover);

  if (!session) return null;
  const topArtist = wrapped.data?.top_artists[0];

  return (
    <div className="flex min-w-0 flex-col gap-6 sm:gap-8">
      <div className="flex min-w-0 items-center gap-3 sm:gap-4">
        <UserAvatar
          name={session.displayName || session.username}
          avatar={session.avatar}
          className="size-12 shrink-0 sm:size-16"
          fallbackClassName="text-lg font-bold sm:text-xl"
        />
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">
            {period === "all" ? "All time stats" : `This ${period}`}
          </p>
          <h1 className="truncate font-heading text-xl font-bold sm:text-2xl md:text-3xl">
            Good to see you, {session.displayName || session.username}
          </h1>
        </div>
      </div>

      <div className="w-full overflow-x-auto">
        <ToggleGroup
          className="mx-auto"
          size="sm"
          spacing={1}
          value={[period]}
          onValueChange={(v) => {
            if (v[0]) setPeriod(v[0] as Period);
          }}
          aria-label="Stats period"
        >
          {PERIODS.map((p) => (
            <ToggleGroupItem
              key={p.value}
              value={p.value}
              aria-label={p.label}
              className="px-1"
            >
              {p.label.toUpperCase()}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>

      <div className="contents lg:grid lg:min-w-0 lg:grid-cols-2 lg:gap-8">
        <div className="order-1 min-w-0 lg:order-none">
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Stats
          </h2>
          {wrapped.loading ? (
            <div className="flex flex-col gap-3">
              <Skeleton className="h-6 w-2/3" />
              <Skeleton className="h-6 w-1/2" />
              <Skeleton className="h-6 w-2/3" />
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-x-4 gap-y-4 sm:gap-x-10">
              {stats.map(([value, label], index) => (
                <div
                  key={label}
                  className={`${index >= 4 && !showAllStats ? "hidden sm:flex" : "flex"} min-w-0 flex-col gap-0.5`}
                >
                  <span className="font-mono text-xl font-bold tabular-nums sm:text-2xl">{value}</span>
                  <span className="text-xs text-muted-foreground sm:text-sm">{label}</span>
                </div>
              ))}
            </div>
          )}
          {stats.length > 4 && (
            <Button
              variant="ghost"
              size="sm"
              className="mt-2 px-0 sm:hidden"
              aria-expanded={showAllStats}
              onClick={() => setShowAllStats((shown) => !shown)}
            >
              {showAllStats ? "Show fewer stats" : "Show all stats"}
            </Button>
          )}
        </div>
        <div className="order-3 min-w-0 lg:order-none">
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Activity
          </h2>
          <Card>
            <CardContent className="pt-4">
              {wrapped.data ? (
                <Heatmap weeks={wrapped.data.activity.weeks} streak={wrapped.data.streak_days} />
              ) : (
                <Skeleton className="h-28 w-full" />
              )}
            </CardContent>
          </Card>
        </div>
      </div>

      <div className="order-2 grid min-w-0 grid-cols-2 gap-x-4 gap-y-7 sm:gap-6 md:grid-cols-2 xl:grid-cols-3 xl:gap-8 lg:order-none">
        <div className="min-w-0">
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Top artists
          </h2>
          {topArtist && (
            <FeatureCard
              image={art[artKey(topArtist.artist)]?.artist_image?.url}
              title={topArtist.artist}
              plays={topArtist.plays}
              fallback={topArtist.artist.slice(0, 2).toUpperCase()}
            />
          )}
          <ol className="mt-3 flex flex-col gap-3">
            {wrapped.data?.top_artists.slice(1).map((a, i) => (
              <li key={a.artist} className="flex items-center gap-3">
                <Avatar className="size-10 rounded-md">
                  {art[artKey(a.artist)]?.artist_image && (
                    <AvatarImage src={art[artKey(a.artist)]!.artist_image!.url} alt={a.artist} />
                  )}
                  <AvatarFallback className="rounded-md text-xs">
                    {a.artist.slice(0, 2).toUpperCase()}
                  </AvatarFallback>
                </Avatar>
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-medium">{a.artist}</div>
                  <div className="text-xs text-muted-foreground">{formatNumber(a.plays)} plays</div>
                </div>
                <span className="font-mono text-xs text-muted-foreground">
                  {String(i + 2).padStart(2, "0")}
                </span>
              </li>
            ))}
          </ol>
        </div>

        <div className="min-w-0">
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Top albums
          </h2>
          {topAlbum && (
            <FeatureCard
              image={art[artKey(topAlbum.artist, undefined, topAlbum.album)]?.cover?.url}
              title={topAlbum.album}
              subtitle={topAlbum.artist}
              plays={topAlbum.plays}
              fallback={topAlbum.album.slice(0, 2).toUpperCase()}
            />
          )}
          <ol className="mt-3 flex flex-col gap-3">
            {wrapped.data?.top_albums.slice(1).map((a, i) => (
              <li key={`${a.artist}-${a.album}`} className="flex items-center gap-3">
                {art[artKey(a.artist, undefined, a.album)]?.cover ? (
                  // eslint-disable-next-line @next/next/no-img-element
                  <img
                    src={art[artKey(a.artist, undefined, a.album)]!.cover!.url}
                    alt=""
                    className="size-10 shrink-0 rounded-md object-cover"
                    loading="lazy"
                  />
                ) : (
                  <span className="flex size-10 shrink-0 items-center justify-center rounded-md bg-muted font-mono text-[10px] text-muted-foreground">
                    {a.album.slice(0, 2).toUpperCase()}
                  </span>
                )}
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-medium">{a.album}</div>
                  <div className="truncate text-xs text-muted-foreground">
                    {a.artist} · {formatNumber(a.plays)} plays
                  </div>
                </div>
                <span className="shrink-0 font-mono text-xs text-muted-foreground">
                  {String(i + 2).padStart(2, "0")}
                </span>
              </li>
            ))}
          </ol>
        </div>

        <div className="col-span-2 min-w-0 md:col-span-2 xl:col-span-1">
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Top tracks
          </h2>
          <ol className="flex flex-col">
            {wrapped.data?.top_tracks.map((t, i) => (
              <li
                key={`${t.artist}-${t.track}`}
                className="flex items-center gap-3 border-b py-3 first:pt-0 last:border-0"
              >
                <span
                  className={`font-mono text-sm tabular-nums ${i === 0 ? "font-bold text-primary" : "text-muted-foreground"}`}
                >
                  {String(i + 1).padStart(2, "0")}
                </span>
                {art[artKey(t.artist, t.track)]?.cover ? (
                  // eslint-disable-next-line @next/next/no-img-element
                  <img
                    src={art[artKey(t.artist, t.track)]!.cover!.url}
                    alt=""
                    className="size-11 shrink-0 rounded-md object-cover"
                    loading="lazy"
                  />
                ) : (
                  <span className="size-11 shrink-0 rounded-md bg-muted" />
                )}
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-medium">{t.track}</div>
                  <div className="truncate text-xs text-muted-foreground">{t.artist}</div>
                </div>
                <span className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">
                  {formatNumber(t.plays)} plays
                </span>
              </li>
            ))}
          </ol>
        </div>
      </div>

      <div className="order-4 grid min-w-0 grid-cols-1 gap-6 lg:grid-cols-2 lg:gap-8 lg:order-none">
        <Card className="min-w-0">
          <CardHeader>
            <CardTitle>Current obsessions</CardTitle>
            <CardDescription>On repeat · last 7 days vs the week before</CardDescription>
          </CardHeader>
          <CardContent>
            <Obsessions username={session.username} />
          </CardContent>
        </Card>

        <Card className="min-w-0">
          <CardHeader>
            <CardTitle>
              <Link className="underline-offset-4 hover:underline" href="/history">
                Recent scrobbles
              </Link>
            </CardTitle>
            <CardDescription>Latest first</CardDescription>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-2 text-sm">
              {featuredTrack && (
                <li className="flex min-w-0 items-center gap-3 rounded-lg border border-primary/25 bg-primary/5 p-2.5">
                  <span aria-hidden="true" className="w-1 self-stretch rounded-full bg-primary" />
                  {featuredCover ? (
                    // eslint-disable-next-line @next/next/no-img-element
                    <img
                      src={featuredCover}
                      alt=""
                      className="size-11 shrink-0 rounded-md object-cover"
                      fetchPriority="high"
                    />
                  ) : (
                    <span className="grid size-11 shrink-0 place-items-center rounded-md bg-muted">
                      <IconDisc className="size-6 text-muted-foreground" stroke={1.5} />
                    </span>
                  )}
                  <div className="min-w-0 flex-1">
                    <p className="text-[10px] font-semibold uppercase tracking-[0.14em] text-primary">
                      {np ? "Now playing" : "Last played"}
                    </p>
                    <p className="truncate font-medium">{featuredTrack.track}</p>
                    <p className="truncate text-xs text-muted-foreground">
                      {featuredTrack.artist}
                      {featuredTrack.album ? ` · ${featuredTrack.album}` : ""}
                    </p>
                    {featuredTrack.listenedAt && (
                      <time
                        dateTime={featuredTrack.listenedAt}
                        className="mt-0.5 block truncate text-[11px] text-muted-foreground/80"
                      >
                        {new Date(featuredTrack.listenedAt).toLocaleString()}
                      </time>
                    )}
                  </div>
                  {np && (
                    <Button
                      variant={isLoved ? "secondary" : "outline"}
                      size="icon"
                      onClick={toggleLove}
                      aria-label={isLoved ? "Unlove this track" : "Love this track"}
                      title={isLoved ? "Loved" : "Love"}
                    >
                      <IconHeart fill={isLoved ? "currentColor" : "none"} />
                    </Button>
                  )}
                </li>
              )}
              {visibleRecentItems.map((l) => (
                <li key={l.id} className="flex min-w-0 items-center gap-3">
                  {art[artKey(l.artist, l.track, l.album)]?.cover ? (
                    // eslint-disable-next-line @next/next/no-img-element
                    <img
                      src={art[artKey(l.artist, l.track, l.album)]!.cover!.url}
                      alt=""
                      className="size-10 shrink-0 rounded-md object-cover"
                      loading="lazy"
                    />
                  ) : (
                    <span className="size-10 shrink-0 rounded-md bg-muted" />
                  )}
                  <div className="min-w-0 flex-1">
                    <TrackText track={l.track} artist={l.artist} />
                  </div>
                  <span className="shrink-0 text-muted-foreground">
                    {new Date(l.listened_at).toLocaleString()}
                  </span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
      </div>

      <Card className="order-5 lg:order-none">
        <CardHeader>
          <CardTitle>Listening clock</CardTitle>
          <CardDescription>Plays by hour and weekday</CardDescription>
        </CardHeader>
        <CardContent>
          {wrapped.data ? (
            <Clock clock={wrapped.data.listening_clock} />
          ) : (
            <Skeleton className="h-24 w-full" />
          )}
        </CardContent>
      </Card>
    </div>
  );
}
