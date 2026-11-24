"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";

import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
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
  const recent = useApi<{ items: ListenItem[] }>(
    session ? `/api/v1/users/${session.username}/listens?limit=10` : null,
  );

  if (!session) return null;

  return (
    <div className="flex flex-col gap-6">
      <h1 className="text-2xl font-bold">Good to see you, {session.username}</h1>

      <div className="grid gap-4 md:grid-cols-4">
        {[
          ["Plays (30d)", wrapped.data?.total_plays],
          ["Minutes", wrapped.data?.minutes],
          ["Day streak", wrapped.data?.streak_days],
          ["New artists", wrapped.data?.new_artists],
        ].map(([label, value]) => (
          <Card key={label as string}>
            <CardHeader className="pb-1">
              <CardTitle className="text-sm font-medium text-muted-foreground">
                {label}
              </CardTitle>
            </CardHeader>
            <CardContent className="text-2xl font-bold">
              {wrapped.loading ? <Skeleton className="h-8 w-16" /> : (value ?? 0)}
            </CardContent>
          </Card>
        ))}
      </div>

      <div className="grid gap-4 md:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Top artists</CardTitle>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-1 text-sm">
              {wrapped.data?.top_artists.map((a) => (
                <li key={a.artist} className="flex justify-between">
                  <span>{a.artist}</span>
                  <span className="text-muted-foreground">{a.plays}</span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Top tracks</CardTitle>
          </CardHeader>
          <CardContent>
            <ol className="flex flex-col gap-1 text-sm">
              {wrapped.data?.top_tracks.map((t) => (
                <li key={`${t.artist}-${t.track}`} className="flex justify-between">
                  <span>
                    {t.artist} — {t.track}
                  </span>
                  <span className="text-muted-foreground">{t.plays}</span>
                </li>
              ))}
            </ol>
          </CardContent>
        </Card>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Listening clock</CardTitle>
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
