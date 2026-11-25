"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { IconSparkles } from "@tabler/icons-react";

import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { useArtworks } from "@/lib/use-artwork";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";

interface Recs {
  engine: string;
  phase: string;
  items: { artist: string; track: string; score: number }[];
}

export default function RecommendationsPage() {
  const { session } = useAuth();
  const router = useRouter();

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const recs = useApi<Recs>(
    session ? `/api/v1/users/${session.username}/recommendations?limit=20` : null,
  );
  const art = useArtworks(
    (recs.data?.items ?? []).map((r) => ({ artist: r.artist, track: r.track })),
  );
  const artKey = (artist: string, track?: string | null) => `${artist}|||${track ?? ""}|||`;
  const maxScore = Math.max(0.001, ...(recs.data?.items.map((r) => r.score) ?? [0]));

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
          {recs.data && (
            <CardDescription>
              {recs.data.engine} · {recs.data.phase} phase ·{" "}
              <Link className="underline underline-offset-4" href="/friends">
                compare taste with a friend
              </Link>
            </CardDescription>
          )}
        </CardHeader>
        <CardContent>
          {recs.loading ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          ) : recs.data?.items.length ? (
            <ol className="flex flex-col">
              {recs.data.items.map((r, i) => (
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
            recs.data && (
              <Empty>
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <IconSparkles />
                  </EmptyMedia>
                  <EmptyTitle>Nothing to suggest yet</EmptyTitle>
                  <EmptyDescription>Scrobble a little first.</EmptyDescription>
                </EmptyHeader>
              </Empty>
            )
          )}
        </CardContent>
      </Card>
    </div>
  );
}
