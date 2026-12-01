"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { useAlbumAccent } from "@/components/accent";
import { ArtworkImage } from "@/components/artwork-image";
import { NowPlayingCard } from "@/components/now-playing-card";
import { useAuth } from "@/lib/auth";
import type { ListenItem } from "@/lib/api";
import { TrackText } from "@/components/track-text";
import { useApi, usePublicApi } from "@/lib/use-api";
import { useArtworks } from "@/lib/use-artwork";
import { sharedArtistsSummary, type TasteComparison } from "@/lib/compatibility";
import { Obsessions } from "@/components/obsessions";
import { IconShieldCheck } from "@tabler/icons-react";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { UserAvatar } from "@/components/user-avatar";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";

interface Profile {
  username: string;
  display_name: string;
  avatar: string | null;
  created_at: number;
  scrobble_count: number;
  is_admin?: boolean;
}

function initials(name: string) {
  return name.slice(0, 2).toUpperCase();
}

export default function ProfileClient({ username }: { username: string }) {
  const { session } = useAuth();
  const router = useRouter();
  const [compare, setCompare] = useState<TasteComparison | null>(null);

  // Credential for public data: the session token when signed in, none
  // when browsing anonymously. Hooks stay idle until auth hydrates so a
  // signed-in user never flashes the anonymous subset.
  const token = session?.token ?? null;
  const ready = session !== undefined;

  const profile = usePublicApi<Profile>(
    ready ? `/api/v1/users/${username}/profile` : null,
    token,
  );
  const wrapped = usePublicApi<{
    total_plays: number;
    total_artists: number;
    streak_days: number;
    top_artists: { artist: string; plays: number }[];
    top_tracks: { artist: string; track: string; plays: number }[];
  }>(ready ? `/api/v1/users/${username}/wrapped?period=all` : null, token);
  const recent = usePublicApi<{ items: ListenItem[] }>(
    ready ? `/api/v1/users/${username}/listens?limit=10` : null,
    token,
  );

  const isPublic = !profile.loading && !profile.error && profile.data !== null;
  useEffect(() => {
    if (session === null && ready && !profile.loading && profile.error) {
      router.replace("/login");
    }
  }, [session, ready, profile.loading, profile.error, router]);
  const nowPlaying = useApi<{
    now_playing: { artist: string; track: string; album: string | null } | null;
  }>(session ? `/api/v1/users/${username}/nowplaying` : null);
  const reloadNowPlaying = nowPlaying.reload;
  useEffect(() => {
    if (!session) return;
    const timer = window.setInterval(() => {
      void reloadNowPlaying();
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [reloadNowPlaying, session]);

  const isSelf = session?.username === username;
  const myFollowing = useApi<{ items: { username: string }[] }>(
    session && !isSelf ? `/api/v1/users/${session.username}/following` : null,
  );
  const myFollowers = useApi<{ items: { username: string }[] }>(
    session && !isSelf ? `/api/v1/users/${session.username}/followers` : null,
  );
  const isFollowing = myFollowing.data?.items.some((f) => f.username === username) ?? false;
  const followsMe = myFollowers.data?.items.some((f) => f.username === username) ?? false;
  const [followBusy, setFollowBusy] = useState(false);

  async function toggleFollow() {
    if (!session || followBusy) return;
    setFollowBusy(true);
    try {
      await api(isFollowing ? "/api/v1/unfollow" : "/api/v1/follow", session.token, {
        method: "POST",
        body: JSON.stringify({ username }),
      });
      myFollowing.reload();
    } finally {
      setFollowBusy(false);
    }
  }

  const np = nowPlaying.error ? null : nowPlaying.data?.now_playing ?? null;
  const lastPlayed = recent.data?.items[0] ?? null;
  const fallbackListen =
    nowPlaying.loading && nowPlaying.data === null && !nowPlaying.error ? null : lastPlayed;
  const featuredTrack = np
    ? { ...np, listenedAt: null }
    : fallbackListen
      ? { ...fallbackListen, listenedAt: fallbackListen.listened_at }
      : null;
  useEffect(() => {
    if (!session || isSelf) return;
    api<TasteComparison>(
      `/api/v1/users/${session.username}/compare?with=${encodeURIComponent(username)}`,
      session.token,
    )
      .then(setCompare)
      .catch(() => setCompare(null));
  }, [session, username, isSelf]);

  const art = useArtworks(
    [
      ...(featuredTrack
        ? [{ artist: featuredTrack.artist, track: featuredTrack.track, album: featuredTrack.album }]
        : []),
      ...(wrapped.data?.top_artists.map((a) => ({ artist: a.artist })) ?? []),
      ...(wrapped.data?.top_tracks.map((t) => ({ artist: t.artist, track: t.track })) ?? []),
      ...(recent.data?.items.map((l) => ({ artist: l.artist, track: l.track, album: l.album })) ??
        []),
    ],
    token,
  );
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;
  const featuredCover = featuredTrack
    ? (art[artKey(featuredTrack.artist, featuredTrack.track, featuredTrack.album)]?.cover?.url ?? null)
    : null;

  // Accent follows the #1 track's art; falls back to the static theme.
  const topTrack = wrapped.data?.top_tracks[0];
  const topTrackCover = topTrack
    ? (art[artKey(topTrack.artist, topTrack.track)]?.cover?.url ?? null)
    : null;
  useAlbumAccent(topTrackCover);

  // Logged out: public profiles render a read-only view, private ones
  // bounce to login (previous behavior) once the check settles.
  if (!ready || profile.loading) return null;
  if (session === null && !isPublic) return null;
  const anonymous = session === null;
  const p = profile.data;

  return (
    <div className="flex flex-col gap-8">
      <div className="flex items-center gap-4">
        <UserAvatar
          name={p?.display_name ?? username}
          avatar={p?.avatar}
          className="size-16"
          fallbackClassName="text-xl font-bold"
        />
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">
            Profile
          </p>
          <h1 className="flex items-center gap-2 truncate font-heading text-2xl font-bold md:text-3xl">
            <span className="truncate">{p?.display_name ?? username}</span>
            {p?.is_admin === true && (
              <span title="Instance admin" aria-label="Instance admin">
                <IconShieldCheck className="size-6 shrink-0 text-primary" aria-hidden="true" />
              </span>
            )}
          </h1>
          <p className="truncate text-sm text-muted-foreground">
            @{username}
            {p && p.created_at > 0 && (
              <> · here since {new Date(p.created_at * 1000).toLocaleDateString()}</>
            )}
          </p>
          {!isSelf && followsMe && !isFollowing && (
            <p className="mt-1">
              <Badge variant="secondary" className="text-[11px]">
                Follows you
              </Badge>
            </p>
          )}
        </div>
        {!anonymous && !isSelf && (
          <div className="ml-auto flex shrink-0 items-center gap-2">
            {isFollowing && followsMe && (
              <Badge variant="outline" className="text-[11px]">
                Mutual
              </Badge>
            )}
            <Button
              size="sm"
              variant={isFollowing ? "outline" : "default"}
              disabled={followBusy}
              onClick={() => void toggleFollow()}
            >
              {followBusy ? "Saving…" : isFollowing ? "Following" : followsMe ? "Follow back" : "Follow"}
            </Button>
          </div>
        )}
        {anonymous && (
          <div className="ml-auto flex shrink-0 items-center gap-2">
            <Button size="sm" onClick={() => router.push("/login")}>
              Sign in to follow
            </Button>
          </div>
        )}
      </div>

      {featuredTrack && np && (
        <NowPlayingCard
          state="now-playing"
          artist={featuredTrack.artist}
          track={featuredTrack.track}
          album={featuredTrack.album}
          cover={featuredCover}
          listenedAt={featuredTrack.listenedAt}
        />
      )}

      {!anonymous && !isSelf && compare && (
        <Card>
          <CardHeader className="flex flex-row items-center gap-4">
            <Avatar className="size-12 shrink-0 rounded-full ring-2 ring-primary ring-offset-2 ring-offset-background">
              {session.avatar && (
                <AvatarImage src={session.avatar} alt="" className="rounded-full" />
              )}
              <AvatarFallback className="rounded-full">
                {initials(session.displayName ?? session.username)}
              </AvatarFallback>
            </Avatar>
            <div className="min-w-0">
              <CardTitle className="text-base">
                Your compatibility estimate with {username} is{" "}
                <Badge variant="outline" className="border-primary/50 bg-primary/10 text-primary">
                  {compare.rating}
                </Badge>
              </CardTitle>
              <CardDescription>
                {compare.rating === "Not enough data"
                  ? "Listen to at least five artists each to estimate a match."
                  : `Smaller-library artist coverage ${formatNumber(compare.coverage_score)}% · top-50 artist match ${formatNumber(compare.compatibility_score)}%`}
                {" · "}
                {formatNumber(compare.shared_count)} shared artists overall · you{" "}
                {formatNumber(compare.artists_user)}, them {formatNumber(compare.artists_other)}
              </CardDescription>
            </div>
          </CardHeader>
          <CardContent>
            <p className="mb-3 text-sm text-muted-foreground">
              {sharedArtistsSummary(compare)}
            </p>
            <ol className="flex flex-col gap-1 text-sm">
              {compare.shared_artists.slice(0, 8).map((s) => (
                <li key={s.artist} className="flex justify-between gap-2">
                  <span className="truncate">{s.artist}</span>
                  <span className="shrink-0 font-mono tabular-nums text-muted-foreground">
                    {formatNumber(s.plays_user)} / {formatNumber(s.plays_other)}
                  </span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
      )}

      {featuredTrack && !np && (
        <NowPlayingCard
          state="last-played"
          artist={featuredTrack.artist}
          track={featuredTrack.track}
          album={featuredTrack.album}
          cover={featuredCover}
          listenedAt={featuredTrack.listenedAt}
        />
      )}

      {!anonymous && (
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
      )}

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
                    <div className="text-xs text-muted-foreground">{formatNumber(a.plays)} plays</div>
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
                    <ArtworkImage
                      src={art[artKey(t.artist, t.track)]!.cover!.url}
                      alt=""
                      className="size-11 shrink-0 rounded-md"
                    />
                  ) : (
                    <span className="size-11 shrink-0 rounded-md bg-muted" />
                  )}
                  <div className="min-w-0 flex-1">
                    <TrackText track={t.track} artist={t.artist} />
                  </div>
                  <span className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">
                    {formatNumber(t.plays)} plays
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
              <li key={l.id} className="flex items-center gap-3">
                {art[artKey(l.artist, l.track, l.album)]?.cover ? (
                  <ArtworkImage
                    src={art[artKey(l.artist, l.track, l.album)]!.cover!.url}
                    alt=""
                    className="size-10 shrink-0 rounded-md"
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
          <p className="mt-3 text-xs text-muted-foreground">
            {anonymous ? (
              <button
                type="button"
                className="underline underline-offset-4"
                onClick={() => router.push("/login")}
              >
                Sign in to browse the full history
              </button>
            ) : (
              <Link className="underline underline-offset-4" href="/history">
                Full history
              </Link>
            )}
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
