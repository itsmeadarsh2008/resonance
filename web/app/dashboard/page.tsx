"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { useArtworks } from "@/lib/use-artwork";
import type { ListenItem } from "@/lib/api";

interface Wrapped {
  total_plays: number;
  minutes: number;
  streak_days: number;
  new_artists: number;
  top_artists: { artist: string; plays: number }[];
  top_tracks: { artist: string; track: string; plays: number }[];
  listening_clock: number[][];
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
              title={`${h}:00 ${days[d]} — ${v} plays`}
              className="aspect-square w-full rounded-sm"
              style={{ opacity: 0.08 + 0.92 * (v / max), backgroundColor: "var(--primary)" }}
            />
          ))}
        </div>
      ))}
    </div>
  );
}

export default function DashboardPage() {
  const { session } = useAuth();
  const router = useRouter();

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const wrapped = useApi<Wrapped>(
    session ? `/api/v1/users/${session.username}/wrapped?period=month` : null,
  );
  const nowPlaying = useApi<{ now_playing: { artist: string; track: string; album: string | null } | null }>(
    session ? `/api/v1/users/${session.username}/nowplaying` : null,
  );
  const recent = useApi<{ items: ListenItem[] }>(
    session ? `/api/v1/users/${session.username}/listens?limit=10` : null,
  );

  const np = nowPlaying.data?.now_playing ?? null;
  const art = useArtworks([
    ...(np ? [{ artist: np.artist, track: np.track, album: np.album }] : []),
    ...(wrapped.data?.top_artists.map((a) => ({ artist: a.artist })) ?? []),
    ...(wrapped.data?.top_tracks.map((t) => ({ artist: t.artist, track: t.track })) ?? []),
  ]);
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;

  if (!session) return null;

  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center gap-4">
        {np && art[artKey(np.artist, np.track, np.album)]?.cover ? (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src={art[artKey(np.artist, np.track, np.album)]!.cover!.url}
            alt={`${np.album ?? np.track} cover`}
            className="size-16 shrink-0 rounded-md object-cover"
          />
        ) : (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src="/avatar.jpg"
            alt={`${session.username} profile image`}
            className="size-16 shrink-0 rounded-md object-cover"
          />
        )}
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Last 30 days
          </p>
          <h1 className="truncate font-heading text-2xl font-bold md:text-3xl">
            Good to see you, {session.username}
          </h1>
          {np && (
            <p className="mt-1 truncate text-sm text-muted-foreground">
              Now playing — {np.artist} — {np.track}
            </p>
          )}
        </div>
      </div>

      <div className="grid gap-4 md:grid-cols-4">
        {[
          ["Plays", "last 30 days", wrapped.data?.total_plays],
          ["Minutes", "time listening", wrapped.data?.minutes],
          ["Day streak", "consecutive days", wrapped.data?.streak_days],
          ["New artists", "first-time plays", wrapped.data?.new_artists],
        ].map(([label, hint, value]) => (
          <Card key={label as string}>
            <CardHeader className="pb-1">
              <CardTitle className="text-sm font-medium">{label}</CardTitle>
              <CardDescription>{hint}</CardDescription>
            </CardHeader>
            <CardContent className="font-mono text-2xl font-bold tabular-nums">
              {wrapped.loading ? <Skeleton className="h-8 w-16" /> : (value ?? 0)}
            </CardContent>
          </Card>
        ))}
      </div>

      <div className="grid gap-4 md:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Top artists</CardTitle>
            <CardDescription>Last 30 days, by plays</CardDescription>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-1 text-sm">
              {wrapped.data?.top_artists.map((a, i) => (
                <li key={a.artist} className="flex items-center justify-between gap-2">
                  <span className="flex min-w-0 items-center gap-2">
                    <Avatar className="size-8">
                      {art[artKey(a.artist)]?.artist_image && (
                        <AvatarImage
                          src={art[artKey(a.artist)]!.artist_image!.url}
                          alt={a.artist}
                        />
                      )}
                      <AvatarFallback className="text-[10px]">
                        {a.artist.slice(0, 2).toUpperCase()}
                      </AvatarFallback>
                    </Avatar>
                    <span className="truncate">
                      <span className="mr-2 font-mono text-muted-foreground">{String(i + 1).padStart(2, "0")}</span>
                      {a.artist}
                    </span>
                  </span>
                  <span className="shrink-0 font-mono tabular-nums text-muted-foreground">{a.plays}</span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Top tracks</CardTitle>
            <CardDescription>Last 30 days, by plays</CardDescription>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-1 text-sm">
              {wrapped.data?.top_tracks.map((t, i) => (
                <li key={`${t.artist}-${t.track}`} className="flex items-center justify-between gap-2">
                  <span className="flex min-w-0 items-center gap-2">
                    {art[artKey(t.artist, t.track)]?.cover ? (
                      // eslint-disable-next-line @next/next/no-img-element
                      <img
                        src={art[artKey(t.artist, t.track)]!.cover!.url}
                        alt=""
                        className="size-8 rounded-md object-cover"
                        loading="lazy"
                      />
                    ) : (
                      <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-muted font-mono text-[10px] text-muted-foreground">
                        {String(i + 1).padStart(2, "0")}
                      </span>
                    )}
                    <span className="truncate">
                      {t.artist} — {t.track}
                    </span>
                  </span>
                  <span className="shrink-0 font-mono tabular-nums text-muted-foreground">{t.plays}</span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Listening clock</CardTitle>
          <CardDescription>Plays by hour and weekday, last 30 days</CardDescription>
        </CardHeader>
        <CardContent>
          {wrapped.data ? (
            <Clock clock={wrapped.data.listening_clock} />
          ) : (
            <Skeleton className="h-24 w-full" />
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>
            <Link className="underline-offset-4 hover:underline" href="/history">
              Recent scrobbles
            </Link>
          </CardTitle>
          <CardDescription>Latest first</CardDescription>
        </CardHeader>
        <CardContent>
          <ol className="flex flex-col gap-1 text-sm">
            {recent.data?.items.map((l) => (
              <li key={l.id} className="flex justify-between gap-2">
                <span className="truncate">
                  {l.artist} — {l.track}
                </span>
                <span className="shrink-0 text-muted-foreground">
                  {new Date(l.listened_at).toLocaleString()}
                </span>
              </li>
            ))}
          </ol>
        </CardContent>
      </Card>
    </div>
  );
}
