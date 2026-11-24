"use client";

import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { IconSparkles } from "@tabler/icons-react";

import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";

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

  if (!session) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle>For you</CardTitle>
        {recs.data && (
          <CardDescription>
            {recs.data.engine} · {recs.data.phase} phase
          </CardDescription>
        )}
      </CardHeader>
      <CardContent>
        {recs.data?.items.length ? (
          <ol className="flex flex-col gap-1 text-sm">
            {recs.data.items.map((r) => (
              <li key={`${r.artist}-${r.track}`} className="flex justify-between gap-2">
                <span className="truncate">
                  {r.artist} — {r.track}
                </span>
                <span className="shrink-0 font-mono tabular-nums text-muted-foreground">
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
  );
}
