"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { IconSearch, IconShieldCheck } from "@tabler/icons-react";

import { api } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { useAuth } from "@/lib/auth";
import { ArtworkImage } from "@/components/artwork-image";
import { UserAvatar } from "@/components/user-avatar";
import { TrackText } from "@/components/track-text";
import { useArtworks } from "@/lib/use-artwork";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface LibraryHit {
  artist: string;
  track: string;
  album: string | null;
  plays: number;
  last_played: number;
}

interface Candidate {
  provider: string;
  title: string;
  artist: string;
  album: string | null;
  duration_ms: number | null;
  cover_url: string | null;
  confidence: number;
  attribution?: string | null;
}

interface MetaResult {
  merged: {
    title: string;
    artist: string;
    album: string | null;
    duration_ms: number | null;
    ids: Record<string, string>;
    provenance: string | Record<string, string>;
    confidence: number;
  } | null;
  candidates: Candidate[];
}

type Source = "library" | "metadata" | "people";

interface PersonHit {
  username: string;
  display_name: string;
  avatar: string | null;
  is_admin: boolean;
  following: boolean;
}

export default function SearchPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [q, setQ] = useState("");
  const [source, setSource] = useState<Source>("library");
  const [results, setResults] = useState<LibraryHit[] | null>(null);
  const [meta, setMeta] = useState<MetaResult | null>(null);
  const [people, setPeople] = useState<PersonHit[] | null>(null);
  const [followBusy, setFollowBusy] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [searchedSource, setSearchedSource] = useState<Source | null>(null);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const art = useArtworks(
    (results ?? []).map((r) => ({ artist: r.artist, track: r.track, album: r.album })),
  );
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;

  if (!session) return null;

  async function run(nextSource: Source = source, query: string = q) {
    const term = query.trim();
    if (!term || !session) return;
    setSearchedSource(nextSource);
    if (nextSource === "metadata" && !term.includes(" - ")) {
      setError("Metadata search needs both parts: “artist - track”.");
      return;
    }
    setLoading(true);
    setError(null);
    try {
      if (nextSource === "library") {
        const data = await api<{ items: LibraryHit[] }>(
          `/api/v1/search?q=${encodeURIComponent(term)}`,
          session.token,
        );
        setResults(data.items);
        setMeta(null);
        setPeople(null);
      } else if (nextSource === "people") {
        const data = await api<{ items: PersonHit[] }>(
          `/api/v1/users/search?q=${encodeURIComponent(term)}`,
          session.token,
        );
        setPeople(data.items);
        setResults(null);
        setMeta(null);
      } else {
        const [artist, ...rest] = term.split(" - ");
        const params = new URLSearchParams({
          artist: artist.trim(),
          track: rest.join(" - ").trim(),
        });
        const data = await api<MetaResult>(
          `/api/v1/metadata/search?${params.toString()}`,
          session.token,
        );
        setMeta(data);
        setResults(null);
        setPeople(null);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "search failed");
    } finally {
      setLoading(false);
    }
  }

  async function toggleFollow(person: PersonHit) {
    if (!session || followBusy) return;
    setFollowBusy(person.username);
    try {
      await api(
        person.following ? "/api/v1/unfollow" : "/api/v1/follow",
        session.token,
        {
          method: "POST",
          body: JSON.stringify({ username: person.username }),
        },
      );
      setPeople((current) =>
        current?.map((p) =>
          p.username === person.username ? { ...p, following: !p.following } : p,
        ) ?? null,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "follow failed");
    } finally {
      setFollowBusy(null);
    }
  }

  function fmtDuration(ms: number | null) {
    if (ms == null) return "—";
    const s = Math.round(ms / 1000);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  function fmtProvenance(p: string | Record<string, string>) {
    if (typeof p === "string") return p;
    return [...new Set(Object.values(p))].join(" + ") || "merged";
  }

  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6 sm:gap-8">
      <header className="flex items-start gap-3">
        <span className="mt-1 flex size-10 shrink-0 items-center justify-center rounded-xl bg-muted text-foreground">
          <IconSearch className="size-5" aria-hidden="true" />
        </span>
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Search</p>
          <h1 className="font-heading text-2xl font-bold sm:text-3xl">Find music & people</h1>
          <p className="mt-1 max-w-xl text-sm text-muted-foreground">
            Search your listening history, look up a track across music catalogs, or find
            people to follow.
          </p>
        </div>
      </header>

      <Tabs
        value={source}
        onValueChange={(v) => setSource(v as Source)}
        className="min-w-0 gap-4"
      >
        <Card className="overflow-visible">
          <CardContent className="flex flex-col gap-4 p-4 sm:p-5">
            <TabsList className="grid w-full grid-cols-3">
              <TabsTrigger value="library" className="h-10">
                My library
              </TabsTrigger>
              <TabsTrigger value="metadata" className="h-10">
                Music catalogs
              </TabsTrigger>
              <TabsTrigger value="people" className="h-10">
                People
              </TabsTrigger>
            </TabsList>

            <div className="min-w-0">
              <p className="text-sm font-medium">
                {source === "library"
                  ? "Search your scrobbles"
                  : source === "people"
                    ? "Find people to follow"
                    : "Look up track details"}
              </p>
              <p className="mt-1 text-xs text-muted-foreground">
                {source === "library"
                  ? "Find artists, tracks, or albums in your listening history."
                  : source === "people"
                    ? "Usernames and display names, two or more characters. Only profiles visible to you appear."
                    : "Enter an artist and track, separated by a dash."}
              </p>
            </div>

            <form
              className="flex min-w-0 flex-col gap-2 sm:flex-row"
              onSubmit={(event) => {
                event.preventDefault();
                run();
              }}
            >
              <Input
                className="h-11 min-w-0 flex-1"
                placeholder={
                  source === "library"
                    ? "Artist, track, or album"
                    : source === "people"
                      ? "Username or display name"
                      : "Artist — Track"
                }
                value={q}
                onChange={(e) => setQ(e.target.value)}
                aria-label="Search query"
              />
              <Button className="h-11 sm:min-w-28" type="submit" disabled={loading || !q.trim()}>
                <IconSearch data-icon="inline-start" aria-hidden="true" />
                {loading ? "Searching…" : "Search"}
              </Button>
            </form>
          </CardContent>
        </Card>

        {error && (
          <Alert variant="destructive">
            <AlertTitle>Search failed</AlertTitle>
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}

        <TabsContent value="library" className="mt-0">
          <div className="mb-3 flex items-baseline justify-between gap-3">
            <h2 className="text-sm font-semibold">Listening history</h2>
            {results !== null && (
              <span className="text-xs text-muted-foreground">
                {formatNumber(results.length)} {results.length === 1 ? "match" : "matches"}
              </span>
            )}
          </div>
          {loading && source === "library" ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-16 w-full" />
              <Skeleton className="h-16 w-full" />
              <Skeleton className="h-16 w-full" />
            </div>
          ) : results === null ? (
            searchedSource !== "library" && (
              <Empty className="min-h-52 rounded-xl border border-dashed">
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSearch aria-hidden="true" />
                  </EmptyMedia>
                  <EmptyTitle>Search your library</EmptyTitle>
                  <EmptyDescription>
                    Your most-played matches include play counts and last-listened dates.
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          ) : results.length === 0 ? (
            <Empty className="min-h-52 rounded-xl border border-dashed">
              <EmptyHeader>
                <EmptyTitle>No matches found</EmptyTitle>
                <EmptyDescription>Nothing in your history matches “{q}”. Try another search.</EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : (
            <Card>
              <CardContent className="divide-y p-2 sm:p-3">
                {results.map((r, i) => (
                  <div key={`${r.artist}-${r.track}-${i}`} className="flex min-w-0 items-center gap-3 px-2 py-3">
                    {art[artKey(r.artist, r.track, r.album)]?.cover ? (
                      <ArtworkImage
                        src={art[artKey(r.artist, r.track, r.album)]!.cover!.url}
                        alt=""
                        className="size-11 shrink-0 rounded-lg"
                      />
                    ) : (
                      <span className="size-11 shrink-0 rounded-lg bg-muted" />
                    )}
                    <div className="min-w-0 flex-1">
                      <TrackText
                        track={r.track}
                        artist={r.artist}
                        detail={[r.album, r.plays === 1 ? "1 play" : `${formatNumber(r.plays)} plays`]
                          .filter(Boolean)
                          .join(" · ")}
                      />
                    </div>
                    <time
                      className="shrink-0 text-right text-xs text-muted-foreground"
                      dateTime={new Date(r.last_played * 1000).toISOString()}
                    >
                      {new Date(r.last_played * 1000).toLocaleDateString()}
                    </time>
                  </div>
                ))}
              </CardContent>
            </Card>
          )}
        </TabsContent>
        <TabsContent value="people" className="mt-0">
          <div className="mb-3 flex items-baseline justify-between gap-3">
            <h2 className="text-sm font-semibold">People</h2>
            {people !== null && (
              <span className="text-xs text-muted-foreground">
                {formatNumber(people.length)} {people.length === 1 ? "match" : "matches"}
              </span>
            )}
          </div>
          {loading && source === "people" ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-16 w-full" />
              <Skeleton className="h-16 w-full" />
              <Skeleton className="h-16 w-full" />
            </div>
          ) : people === null ? (
            searchedSource !== "people" && (
              <Empty className="min-h-52 rounded-xl border border-dashed">
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSearch aria-hidden="true" />
                  </EmptyMedia>
                  <EmptyTitle>Find people</EmptyTitle>
                  <EmptyDescription>
                    Only profiles you can view appear here — private accounts stay hidden.
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          ) : people.length === 0 ? (
            <Empty className="min-h-52 rounded-xl border border-dashed">
              <EmptyHeader>
                <EmptyTitle>No people found</EmptyTitle>
                <EmptyDescription>No visible profile matches “{q}”. Try another search.</EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : (
            <Card>
              <CardContent className="divide-y p-2 sm:p-3">
                {people.map((p) => (
                  <div key={p.username} className="flex min-w-0 items-center gap-3 px-2 py-3">
                    <Link
                      href={`/user/${encodeURIComponent(p.username)}`}
                      className="flex min-w-0 flex-1 items-center gap-3"
                    >
                      <UserAvatar
                        name={p.display_name || p.username}
                        avatar={p.avatar}
                        className="size-11 shrink-0 rounded-full"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 truncate text-sm font-medium">
                          <span className="truncate">{p.display_name || p.username}</span>
                          {p.is_admin && (
                            <IconShieldCheck className="size-4 shrink-0 text-primary" aria-label="Instance admin" />
                          )}
                        </div>
                        <div className="truncate text-xs text-muted-foreground">@{p.username}</div>
                      </div>
                    </Link>
                    <Button
                      size="sm"
                      variant={p.following ? "outline" : "default"}
                      disabled={followBusy === p.username}
                      onClick={() => void toggleFollow(p)}
                      className="shrink-0"
                    >
                      {followBusy === p.username
                        ? "Saving…"
                        : p.following
                          ? "Following"
                          : "Follow"}
                    </Button>
                  </div>
                ))}
              </CardContent>
            </Card>
          )}
        </TabsContent>
        <TabsContent value="metadata" className="mt-0">
          <div className="mb-3 flex items-baseline justify-between gap-3">
            <h2 className="text-sm font-semibold">Catalog results</h2>
            {meta?.candidates.length ? (
              <span className="text-xs text-muted-foreground">
                {meta.candidates.length} {meta.candidates.length === 1 ? "source" : "sources"}
              </span>
            ) : null}
          </div>
          {loading && source === "metadata" ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-20 w-full" />
              <Skeleton className="h-20 w-full" />
            </div>
          ) : meta ? (
            <div className="flex flex-col gap-3">
              {meta.merged ? (
                <Card className="border-primary/30">
                  <CardHeader className="pb-3">
                    <CardDescription className="text-xs font-medium uppercase tracking-wide">
                      Best match · {fmtProvenance(meta.merged.provenance)}
                    </CardDescription>
                    <CardTitle className="text-base">
                      {meta.merged.artist} — {meta.merged.title}
                    </CardTitle>
                    <CardDescription>
                      {meta.merged.confidence.toFixed(2)} confidence
                      {meta.merged.duration_ms != null && ` · ${fmtDuration(meta.merged.duration_ms)}`}
                      {meta.merged.album && ` · ${meta.merged.album}`}
                    </CardDescription>
                  </CardHeader>
                </Card>
              ) : (
                <Empty className="min-h-40 rounded-xl border border-dashed">
                  <EmptyHeader>
                    <EmptyTitle>No provider match</EmptyTitle>
                    <EmptyDescription>
                      None of the enabled catalogs recognized “{q}”.
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
              {meta.candidates.length > 0 && (
                <Card>
                  <CardContent className="divide-y p-2 sm:p-3">
                    {meta.candidates.map((c, i) => (
                      <div key={`${c.provider}-${i}`} className="flex min-w-0 items-center gap-3 px-2 py-3 text-sm">
                        {c.cover_url ? (
                          <ArtworkImage
                            src={c.cover_url}
                            alt=""
                            className="size-12 shrink-0 rounded-lg"
                          />
                        ) : (
                          <span className="size-12 shrink-0 rounded-lg bg-muted" />
                        )}
                        <div className="min-w-0 flex-1">
                          <div className="truncate font-medium">{c.artist} — {c.title}</div>
                          <div className="truncate text-xs text-muted-foreground">
                            {[c.album, c.duration_ms != null ? fmtDuration(c.duration_ms) : null]
                              .filter(Boolean)
                              .join(" · ")}
                          </div>
                        </div>
                        <div className="flex shrink-0 flex-col items-end gap-1">
                          <Badge variant="secondary">{c.provider}</Badge>
                          <span className="font-mono text-xs text-muted-foreground">
                            {c.confidence.toFixed(2)}
                          </span>
                        </div>
                      </div>
                    ))}
                  </CardContent>
                </Card>
              )}
            </div>
          ) : (
            searchedSource !== "metadata" && (
              <Empty className="min-h-52 rounded-xl border border-dashed">
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSearch aria-hidden="true" />
                  </EmptyMedia>
                  <EmptyTitle>Search music catalogs</EmptyTitle>
                  <EmptyDescription>
                    Compare track details across MusicBrainz, iTunes, Deezer, and configured providers.
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          )}
        </TabsContent>
      </Tabs>
    </div>
  );
}
