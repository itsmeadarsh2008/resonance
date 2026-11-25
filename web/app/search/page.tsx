"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { IconSearch } from "@tabler/icons-react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useArtworks } from "@/lib/use-artwork";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Field } from "@/components/ui/field";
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

type Source = "library" | "metadata";

export default function SearchPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [q, setQ] = useState("");
  const [source, setSource] = useState<Source>("library");
  const [results, setResults] = useState<LibraryHit[] | null>(null);
  const [meta, setMeta] = useState<MetaResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [searched, setSearched] = useState(false);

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
    if (nextSource === "metadata" && !term.includes(" - ")) {
      setError("Metadata search needs both parts: “artist - track”.");
      setSearched(true);
      return;
    }
    setLoading(true);
    setError(null);
    setSearched(true);
    try {
      if (nextSource === "library") {
        const data = await api<{ items: LibraryHit[] }>(
          `/api/v1/search?q=${encodeURIComponent(term)}`,
          session.token,
        );
        setResults(data.items);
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
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "search failed");
    } finally {
      setLoading(false);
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
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Search</p>
        <h1 className="font-heading text-2xl font-bold">Find music</h1>
      </div>

      <Field orientation="horizontal">
        <Input
          placeholder="Artist, track, or “artist - track”…"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && run()}
          aria-label="Search query"
        />
        <Button onClick={() => { setSource("library"); run("library"); }} disabled={loading}>
          Library
        </Button>
        <Button variant="outline" onClick={() => { setSource("metadata"); run("metadata"); }} disabled={loading}>
          Metadata
        </Button>
      </Field>

      {error && (
        <Alert variant="destructive">
          <AlertTitle>Search failed</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}

      <Tabs value={source} onValueChange={(v) => setSource(v as Source)}>
        <TabsList>
          <TabsTrigger value="library">
            Library{results ? ` (${results.length})` : ""}
          </TabsTrigger>
          <TabsTrigger value="metadata">Metadata</TabsTrigger>
        </TabsList>
        <TabsContent value="library">
          {loading ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          ) : results === null ? (
            !searched && (
              <Empty>
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSearch />
                  </EmptyMedia>
                  <EmptyTitle>Search your library</EmptyTitle>
                  <EmptyDescription>
                    Your scrobbles, ranked by plays with covers and last-played dates.
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          ) : results.length === 0 ? (
            <Empty>
              <EmptyHeader>
                <EmptyTitle>No matches</EmptyTitle>
                <EmptyDescription>Nothing in your history matches “{q}”.</EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : (
            <Card>
              <CardContent className="flex flex-col gap-1 pt-4">
                {results.map((r, i) => (
                  <div key={`${r.artist}-${r.track}-${i}`} className="flex items-center gap-3 py-1 text-sm">
                    {art[artKey(r.artist, r.track, r.album)]?.cover ? (
                      // eslint-disable-next-line @next/next/no-img-element
                      <img
                        src={art[artKey(r.artist, r.track, r.album)]!.cover!.url}
                        alt=""
                        className="size-10 shrink-0 rounded-md bg-muted object-contain"
                        loading="lazy"
                      />
                    ) : (
                      <span className="size-10 shrink-0 rounded-md bg-muted" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-medium">
                        {r.artist} — {r.track}
                      </div>
                      <div className="truncate text-xs text-muted-foreground">
                        {[r.album, r.plays === 1 ? "1 play" : `${r.plays} plays`]
                          .filter(Boolean)
                          .join(" · ")}
                      </div>
                    </div>
                    <span className="shrink-0 text-xs text-muted-foreground">
                      {new Date(r.last_played * 1000).toLocaleDateString()}
                    </span>
                  </div>
                ))}
              </CardContent>
            </Card>
          )}
        </TabsContent>
        <TabsContent value="metadata">
          {loading ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-24 w-full" />
              <Skeleton className="h-24 w-full" />
            </div>
          ) : meta ? (
            <div className="flex flex-col gap-4">
              {meta.merged ? (
                <Card>
                  <CardHeader>
                    <CardTitle className="text-base">
                      {meta.merged.artist} — {meta.merged.title}
                    </CardTitle>
                    <CardDescription>
                      Merged from {fmtProvenance(meta.merged.provenance)} · confidence{" "}
                      {meta.merged.confidence.toFixed(2)}
                      {meta.merged.duration_ms != null &&
                        ` · ${fmtDuration(meta.merged.duration_ms)}`}
                    </CardDescription>
                  </CardHeader>
                </Card>
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyTitle>No provider match</EmptyTitle>
                    <EmptyDescription>
                      None of the enabled metadata providers recognized “{q}”.
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
              {meta.candidates.map((c, i) => (
                <Card key={`${c.provider}-${i}`}>
                  <CardContent className="flex items-center gap-3 pt-4 text-sm">
                    {c.cover_url ? (
                      // eslint-disable-next-line @next/next/no-img-element
                      <img
                        src={c.cover_url}
                        alt=""
                        className="size-12 shrink-0 rounded-md bg-muted object-contain"
                        loading="lazy"
                      />
                    ) : (
                      <span className="size-12 shrink-0 rounded-md bg-muted" />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-medium">
                        {c.artist} — {c.title}
                      </div>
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
                  </CardContent>
                </Card>
              ))}
            </div>
          ) : (
            !searched && (
              <Empty>
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSearch />
                  </EmptyMedia>
                  <EmptyTitle>Search the catalogs</EmptyTitle>
                  <EmptyDescription>
                    Merged metadata from MusicBrainz, iTunes, Deezer and your configured providers.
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
