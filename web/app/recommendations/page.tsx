"use client";

import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";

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
        <CardTitle>
          For you{" "}
          {recs.data && (
            <span className="text-sm font-normal text-muted-foreground">
              ({recs.data.engine}, {recs.data.phase} phase)
            </span>
          )}
        </CardTitle>
      </CardHeader>
      <CardContent>
        <ol className="flex flex-col gap-1 text-sm">
          {recs.data?.items.map((r) => (
            <li key={`${r.artist}-${r.track}`} className="flex justify-between gap-2">
              <span className="truncate">
                {r.artist} — {r.track}
              </span>
              <span className="shrink-0 text-muted-foreground">{r.score.toFixed(3)}</span>
            </li>
          ))}
        </ol>
      </CardContent>
    </Card>
  );
}
