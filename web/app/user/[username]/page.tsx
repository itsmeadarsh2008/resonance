"use client";

import Link from "next/link";
import { useParams, useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAlbumAccent } from "@/components/accent";
import { useAuth } from "@/lib/auth";
import { TrackText } from "@/components/track-text";
import { useApi } from "@/lib/use-api";
import { useArtworks } from "@/lib/use-artwork";
import { Obsessions } from "@/components/obsessions";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";

interface Profile {
  username: string;
  display_name: string;
  created_at: number;
  scrobble_count: number;
}

interface CompareResult {
  score: number;
  shared_count: number;
  artists_user: number;
  artists_other: number;
  shared_artists: { artist: string; plays_user: number; plays_other: number }[];
}

function initials(name: string) {
  return name.slice(0, 2).toUpperCase();
}

export default function ProfilePage() {
  const params = useParams<{ username: string }>();
  const username = decodeURIComponent(params.username);
  const { session } = useAuth();
  const router = useRouter();
  const [compare, setCompare] = useState<CompareResult | null>(null);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const profile = useApi<Profile>(session ? `/api/v1/users/${username}/profile` : null);
  const wrapped = useApi<{
    total_plays: number;
    total_artists: number;
    streak_days: number;
    top_artists: { artist: string; plays: number }[];
    top_tracks: { artist: string; track: string; plays: number }[];
  }>(session ? `/api/v1/users/${username}/wrapped?period=all` : null);
  const recent = useApi<{ items: { id: string; listened_at: string; artist: string; track: string }[] }>(
    session ? `/api/v1/users/${username}/listens?limit=10` : null,
  );

  const isSelf = session?.username === username;
  useEffect(() => {
    if (!session || isSelf) return;
    api<CompareResult>(
      `/api/v1/users/${session.username}/compare?with=${encodeURIComponent(username)}`,
      session.token,
    )
      .then(setCompare)
      .catch(() => setCompare(null));
  }, [session, username, isSelf]);

  const art = useArtworks([
    ...(wrapped.data?.top_artists.map((a) => ({ artist: a.artist })) ?? []),
    ...(wrapped.data?.top_tracks.map((t) => ({ artist: t.artist, track: t.track })) ?? []),
  ]);
  const artKey = (artist: string, track?: string | null) => `${artist}|||${track ?? ""}|||`;

  // Accent follows the #1 track's art; falls back to the static theme.
  const topTrack = wrapped.data?.top_tracks[0];
  const topTrackCover = topTrack
    ? (art[artKey(topTrack.artist, topTrack.track)]?.cover?.url ?? null)
    : null;
  useAlbumAccent(topTrackCover);

  if (!session) return null;
  const p = profile.data;

  return (
    <div className="flex flex-col gap-8">
      <div className="flex items-center gap-4">
        {isSelf ? (
          // eslint-disable-next-line @next/next/no-img-element
          <img
            src="/avatar.jpg"
            alt={`${username} profile image`}
            className="size-16 shrink-0 rounded-md object-cover"
          />
        ) : (
          <Avatar className="size-16 rounded-md">
            <AvatarFallback className="rounded-md text-xl font-bold">
              {initials(username)}
            </AvatarFallback>
          </Avatar>
        )}
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Profile
          </p>
          <h1 className="truncate font-heading text-2xl font-bold md:text-3xl">
            {p?.display_name ?? username}
          </h1>
          <p className="truncate text-sm text-muted-foreground">
            @{username}
            {p && p.created_at > 0 && (
              <> · here since {new Date(p.created_at * 1000).toLocaleDateString()}</>
            )}
          </p>
        </div>
      </div>

      {!isSelf && compare && (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">
              You × {username}
              <span className="ml-2 font-mono text-primary">{compare.score}%</span>
            </CardTitle>
            <CardDescription>
              {compare.shared_count} shared artists · you {compare.artists_user}, them{" "}
              {compare.artists_other}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-1 text-sm">
              {compare.shared_artists.slice(0, 8).map((s) => (
                <li key={s.artist} className="flex justify-between gap-2">
                  <span className="truncate">{s.artist}</span>
                  <span className="shrink-0 font-mono tabular-nums text-muted-foreground">
                    {s.plays_user} / {s.plays_other}
                  </span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
      )}

      <div>
        <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
          Current obsessions
        </h2>
        <Card>
          <CardContent className="pt-4">
            <Obsessions username={username} />
          </CardContent>
        </Card>
      </div>

      <div className="grid gap-8 md:grid-cols-2">
        <div>
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Top artists · all time
          </h2>
          {wrapped.loading ? (
            <Skeleton className="h-24 w-full" />
          ) : (
            <ol className="flex flex-col gap-3">
              {wrapped.data?.top_artists.map((a, i) => (
                <li key={a.artist} className="flex items-center gap-3">
                  <Avatar className="size-10 rounded-md">
                    {art[artKey(a.artist)]?.artist_image && (
                      <AvatarImage
                        src={art[artKey(a.artist)]!.artist_image!.url}
                        alt={a.artist}
                      />
                    )}
                    <AvatarFallback className="rounded-md text-xs">
                      {initials(a.artist)}
                    </AvatarFallback>
                  </Avatar>
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-sm font-medium">{a.artist}</div>
                    <div className="text-xs text-muted-foreground">{a.plays} plays</div>
                  </div>
                  <span className="font-mono text-xs text-muted-foreground">
                    {String(i + 1).padStart(2, "0")}
                  </span>
                </li>
              ))}
            </ol>
          )}
        </div>
        <div>
          <h2 className="mb-4 text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Top tracks · all time
          </h2>
          {wrapped.loading ? (
            <Skeleton className="h-24 w-full" />
          ) : (
            <ol className="flex flex-col">
              {wrapped.data?.top_tracks.map((t, i) => (
                <li
                  key={`${t.artist}-${t.track}`}
                  className="flex items-center gap-3 border-b py-2.5 last:border-0"
                >
                  <span className="w-6 shrink-0 font-mono text-sm tabular-nums text-muted-foreground">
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
                    <TrackText track={t.track} artist={t.artist} />
                  </div>
                  <span className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">
                    {t.plays} plays
                  </span>
                </li>
              ))}
            </ol>
          )}
        </div>
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="text-base">Recent scrobbles</CardTitle>
          <CardDescription>Latest first</CardDescription>
        </CardHeader>
        <CardContent>
          <ol className="flex flex-col gap-1 text-sm">
            {recent.data?.items.map((l) => (
              <li key={l.id} className="flex justify-between gap-2">
                <div className="min-w-0">
                  <TrackText track={l.track} artist={l.artist} />
                </div>
                <span className="shrink-0 text-muted-foreground">
                  {new Date(l.listened_at).toLocaleString()}
                </span>
              </li>
            ))}
          </ol>
          <p className="mt-3 text-xs text-muted-foreground">
            <Link className="underline underline-offset-4" href="/history">
              Full history
            </Link>
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
