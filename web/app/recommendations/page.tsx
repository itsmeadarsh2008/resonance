"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { IconRefresh, IconSparkles } from "@tabler/icons-react";

import { useAuth } from "@/lib/auth";
import { TrackText } from "@/components/track-text";
import { TrackDetails } from "@/components/track-details";
import { API_BASE, problemDetail } from "@/lib/api";
import { useArtworks } from "@/lib/use-artwork";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";

interface Recs {
  engine: string;
  source?: "community" | "deezer" | "unavailable" | "needs_listens";
  phase: string;
  has_more: boolean;
  items: { artist: string; track: string; score: number }[];
}

interface RecommendationUpdate {
  stage: "provisional" | "final";
  append: boolean;
  done: boolean;
  recommendations: Recs;
}

const PAGE_SIZE = 50;

export default function RecommendationsPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [offset, setOffset] = useState(0);
  const [forceRefresh, setForceRefresh] = useState(false);
  const [requestVersion, setRequestVersion] = useState(0);
  const [data, setData] = useState<Recs | null>(null);
  const [stage, setStage] = useState<RecommendationUpdate["stage"] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  useEffect(() => {
    setOffset(0);
    setForceRefresh(false);
    setData(null);
    setStage(null);
    setError(null);
  }, [session?.username]);

  const streamPath = session
    ? `/api/v1/users/${encodeURIComponent(session.username)}/recommendations/stream?limit=${PAGE_SIZE}&offset=${offset}&refresh=${forceRefresh}`
    : null;
  const sessionToken = session?.token;

  useEffect(() => {
    if (!sessionToken || !streamPath) {
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    setData(null);
    setStage(null);

    const readStream = async () => {
      try {
        const response = await fetch(`${API_BASE}${streamPath}`, {
          headers: {
            Authorization: `Bearer ${sessionToken}`,
            Accept: "text/event-stream",
          },
          cache: "no-store",
          signal: controller.signal,
        });
        if (!response.ok) throw new Error(await problemDetail(response));
        if (!response.body) throw new Error("recommendation stream is unavailable");

        const reader = response.body.getReader();
        const decoder = new TextDecoder();
        let buffer = "";
        const dispatchFrame = (frame: string) => {
          let event = "message";
          const dataLines: string[] = [];
          for (const line of frame.split(/\r?\n/)) {
            if (line.startsWith("event:")) event = line.slice(6).trim();
            if (line.startsWith("data:")) dataLines.push(line.slice(5).trimStart());
          }
          if (!dataLines.length) return;
          const payload = dataLines.join("\n");
          if (event === "error") {
            const detail = (JSON.parse(payload) as { detail?: string }).detail;
            setError(detail ?? "recommendations could not be generated");
            setLoading(false);
          } else if (event === "recommendations") {
            const update = JSON.parse(payload) as RecommendationUpdate;
            setData((previous) => {
              if (!update.append || !previous) return update.recommendations;

              const items = [...previous.items];
              const seen = new Set(
                items.map(
                  (item) =>
                    `${item.artist.trim().toLocaleLowerCase()}|||${item.track.trim().toLocaleLowerCase()}`,
                ),
              );
              for (const item of update.recommendations.items) {
                const key = `${item.artist.trim().toLocaleLowerCase()}|||${item.track.trim().toLocaleLowerCase()}`;
                if (!seen.has(key)) {
                  seen.add(key);
                  items.push(item);
                }
              }
              return { ...update.recommendations, items };
            });
            setStage(update.stage);
            setError(null);
            if (update.done) setLoading(false);
          }
        };

        while (true) {
          const { value, done } = await reader.read();
          buffer += decoder.decode(value, { stream: !done });
          let boundary = buffer.search(/\r?\n\r?\n/);
          while (boundary >= 0) {
            const delimiter = buffer.match(/\r?\n\r?\n/)?.[0] ?? "\n\n";
            dispatchFrame(buffer.slice(0, boundary));
            buffer = buffer.slice(boundary + delimiter.length);
            boundary = buffer.search(/\r?\n\r?\n/);
          }
          if (done) break;
        }
        if (buffer.trim()) dispatchFrame(buffer);
        setLoading(false);
      } catch (cause) {
        if (!controller.signal.aborted) {
          setError(cause instanceof Error ? cause.message : "recommendation stream failed");
          setLoading(false);
        }
      }
    };

    void readStream();
    return () => controller.abort();
  }, [sessionToken, streamPath, requestVersion]);
  const art = useArtworks(
    (data?.items ?? []).map((r) => ({ artist: r.artist, track: r.track })),
  );
  const artKey = (artist: string, track?: string | null) => `${artist}|||${track ?? ""}|||`;
  const maxScore = Math.max(0.001, ...(data?.items.map((r) => r.score) ?? [0]));
  const refreshRecommendations = () => {
    if (error) {
      setRequestVersion((version) => version + 1);
      return;
    }
    if (data?.has_more) {
      setForceRefresh(false);
      setOffset((current) => Math.min(current + PAGE_SIZE, 500 - PAGE_SIZE));
    } else if (offset > 0) {
      setForceRefresh(true);
      setOffset(0);
    } else if (!forceRefresh) {
      setForceRefresh(true);
    } else {
      setRequestVersion((version) => version + 1);
    }
  };

  if (!session) return null;

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">
          Discovery
        </p>
        <h1 className="font-heading text-2xl font-bold">For you</h1>
      </div>
      <Card>
        <CardHeader className="flex flex-row items-start justify-between gap-4">
          <div className="min-w-0">
            <CardTitle className="text-base">Recommendations</CardTitle>
            {data && (
              <CardDescription className="mt-1">
                {data.engine} · {data.phase} phase · batch {Math.floor(offset / PAGE_SIZE) + 1}
                {loading && stage === "provisional" && " · refining ranking"}
                {data.source === "deezer" && <> · Deezer artist-radio picks</>}
                {" · "}
                <Link className="underline underline-offset-4" href="/friends">
                  compare taste with a friend
                </Link>
              </CardDescription>
            )}
          </div>
          <Button
            variant="outline"
            size="lg"
            className="gap-2"
            onClick={refreshRecommendations}
            disabled={loading}
          >
            <IconRefresh className={loading ? "animate-spin" : undefined} aria-hidden="true" />
            {data?.has_more ? "Refresh" : offset > 0 ? "Start over" : "Refresh"}
          </Button>
        </CardHeader>
        <CardContent>
          {error && data && (
            <Alert variant="destructive" className="mb-4">
              <AlertTitle>Could not finish personalized ranking</AlertTitle>
              <AlertDescription>
                {error} Showing the provisional recommendations.
              </AlertDescription>
            </Alert>
          )}
          {loading && !data ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          ) : error && !data ? (
            <Alert variant="destructive">
              <AlertTitle>Could not load recommendations</AlertTitle>
              <AlertDescription className="flex flex-col items-start gap-3">
                <span>{error}</span>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => setRequestVersion((version) => version + 1)}
                >
                  Try again
                </Button>
              </AlertDescription>
            </Alert>
          ) : data?.items.length ? (
            <>
              {loading && (
                <p role="status" aria-live="polite" className="mb-3 text-sm text-muted-foreground">
                  {stage === "provisional"
                    ? "Updating the personalized ranking…"
                    : "Finding recommendations…"}
                </p>
              )}
              <ol className="flex flex-col">
                {data.items.map((r, i) => (
                  <li
                    key={`${r.artist}-${r.track}`}
                    className="border-b py-2.5 text-sm last:border-0"
                  >
                    <TrackDetails
                      artist={r.artist}
                      track={r.track}
                      token={session.token}
                    >
                      <span className="w-6 shrink-0 font-mono tabular-nums text-muted-foreground">
                        {String(offset + i + 1).padStart(2, "0")}
                      </span>
                      {art[artKey(r.artist, r.track)]?.cover ? (
                        // eslint-disable-next-line @next/next/no-img-element
                        <img
                          src={art[artKey(r.artist, r.track)]!.cover!.url}
                          alt=""
                          className="size-10 shrink-0 rounded-md object-cover"
                          loading="lazy"
                        />
                      ) : (
                        <span className="size-10 shrink-0 rounded-md bg-muted" />
                      )}
                      <div className="min-w-0 flex-1">
                        <TrackText track={r.track} artist={r.artist} />
                        <div
                          className="mt-1 h-1 overflow-hidden rounded-full bg-muted"
                          role="img"
                          aria-label={`score ${r.score.toFixed(3)}`}
                        >
                          <div
                            className="h-full rounded-full"
                            style={{
                              width: `${Math.round((r.score / maxScore) * 100)}%`,
                              backgroundColor: "var(--primary)",
                            }}
                          />
                        </div>
                      </div>
                      <span className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">
                        {r.score.toFixed(3)}
                      </span>
                    </TrackDetails>
                  </li>
                ))}
              </ol>
            </>
          ) : (
            data && (
              <Empty>
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSparkles />
                  </EmptyMedia>
                  <EmptyTitle>
                    {data?.source === "needs_listens"
                      ? "Build your listening history"
                      : data?.source === "unavailable"
                      ? "Recommendations unavailable"
                      : "Nothing new to suggest"}
                  </EmptyTitle>
                  <EmptyDescription>
                    {data?.source === "needs_listens"
                      ? "Scrobble a few tracks to get recommendations based on your listening."
                      : data?.source === "unavailable"
                        ? "The recommendation catalog could not be reached. Try again later."
                        : "No new tracks were found for your listening history yet."}
                  </EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          )}
        </CardContent>
      </Card>
    </div>
  );
}
