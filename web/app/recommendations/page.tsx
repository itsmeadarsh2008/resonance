"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { IconSparkles } from "@tabler/icons-react";

import { useAuth } from "@/lib/auth";
import { TrackText } from "@/components/track-text";
import { useApi } from "@/lib/use-api";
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
  items: { artist: string; track: string; score: number }[];
}

export default function RecommendationsPage() {
  const { session } = useAuth();
  const router = useRouter();

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const { data, error, loading, reload } = useApi<Recs>(
    session ? `/api/v1/users/${session.username}/recommendations?limit=20` : null,
  );
  const art = useArtworks(
    (data?.items ?? []).map((r) => ({ artist: r.artist, track: r.track })),
  );
  const artKey = (artist: string, track?: string | null) => `${artist}|||${track ?? ""}|||`;
  const maxScore = Math.max(0.001, ...(data?.items.map((r) => r.score) ?? [0]));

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
        <CardHeader>
          <CardTitle className="text-base">Recommendations</CardTitle>
          {data && (
            <CardDescription>
              {data.engine} · {data.phase} phase ·{" "}
              {data.source === "deezer" && <>Deezer artist-radio picks · </>}
              <Link className="underline underline-offset-4" href="/friends">
                compare taste with a friend
              </Link>
            </CardDescription>
          )}
        </CardHeader>
        <CardContent>
          {loading ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          ) : error ? (
            <Alert variant="destructive">
              <AlertTitle>Could not load recommendations</AlertTitle>
              <AlertDescription className="flex flex-col items-start gap-3">
                <span>{error}</span>
                <Button variant="outline" size="sm" onClick={reload}>
                  Try again
                </Button>
              </AlertDescription>
            </Alert>
          ) : data?.items.length ? (
            <ol className="flex flex-col">
              {data.items.map((r, i) => (
                <li
                  key={`${r.artist}-${r.track}`}
                  className="flex items-center gap-3 border-b py-2.5 text-sm last:border-0"
                >
                  <span className="w-6 shrink-0 font-mono tabular-nums text-muted-foreground">
                    {String(i + 1).padStart(2, "0")}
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
                </li>
              ))}
            </ol>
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
