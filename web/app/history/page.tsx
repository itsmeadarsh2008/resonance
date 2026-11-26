"use client";

import { useRouter } from "next/navigation";
import { useCallback, useEffect, useMemo, useState } from "react";
import { IconHeart, IconHistory, IconTrash } from "@tabler/icons-react";

import { api, type ListenItem } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { TrackText } from "@/components/track-text";
import { TrackDetails } from "@/components/track-details";
import { useApi } from "@/lib/use-api";
import { useArtworks } from "@/lib/use-artwork";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";

function relativeTime(iso: string) {
  const diff = Date.now() - new Date(iso).getTime();
  const m = Math.floor(diff / 60000);
  if (m < 1) return "just now";
  if (m < 60) return `${m}m ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ago`;
  const d = Math.floor(h / 24);
  if (d < 7) return `${d}d ago`;
  return new Date(iso).toLocaleDateString();
}

function dayLabel(iso: string) {
  const date = new Date(iso);
  const today = new Date();
  const yesterday = new Date();
  yesterday.setDate(today.getDate() - 1);
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate();
  if (sameDay(date, today)) return "Today";
  if (sameDay(date, yesterday)) return "Yesterday";
  return date.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
}

export default function HistoryPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [items, setItems] = useState<ListenItem[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const load = useCallback(
    async (next?: string | null) => {
      if (!session) return;
      setLoading(true);
      try {
        const q = next ? `?limit=50&cursor=${next}` : "?limit=50";
        const data = await api<{ items: ListenItem[]; next_cursor: string | null }>(
          `/api/v1/users/${session.username}/listens${q}`,
          session.token,
        );
        setItems((prev) => (next ? [...prev, ...data.items] : data.items));
        setCursor(data.next_cursor);
        if (!data.next_cursor) setDone(true);
      } finally {
        setLoading(false);
      }
    },
    [session],
  );

  useEffect(() => {
    load(null);
  }, [load]);

  const loves = useApi<{ items: { artist: string; track: string }[] }>(
    session ? `/api/v1/users/${session.username}/loves` : null,
  );
  const lovedSet = useMemo(
    () => new Set((loves.data?.items ?? []).map((l) => `${l.artist}\n${l.track}`)),
    [loves.data],
  );

  const art = useArtworks(
    items.map((l) => ({ artist: l.artist, track: l.track, album: l.album })),
  );
  const artKey = (artist: string, track?: string | null, album?: string | null) =>
    `${artist}|||${track ?? ""}|||${album ?? ""}`;

  const groups = useMemo(() => {
    const out: { label: string; rows: ListenItem[] }[] = [];
    for (const item of items) {
      const label = dayLabel(item.listened_at);
      const last = out[out.length - 1];
      if (last && last.label === label) last.rows.push(item);
      else out.push({ label, rows: [item] });
    }
    return out;
  }, [items]);

  async function toggleLove(item: ListenItem) {
    if (!session) return;
    const key = `${item.artist}\n${item.track}`;
    const next = !lovedSet.has(key);
    try {
      await api(`/api/v1/users/${session.username}/loves`, session.token, {
        method: "POST",
        body: JSON.stringify({ artist: item.artist, track: item.track, loved: next }),
      });
      loves.reload();
    } catch {
      /* the row keeps its previous state */
    }
  }

  async function remove(item: ListenItem) {
    if (!session) return;
    await api(
      `/api/v1/users/${session.username}/listens/${item.id}`,
      session.token,
      { method: "DELETE" },
    );
    setItems((prev) => prev.filter((i) => i.id !== item.id));
  }

  if (!session) return null;

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Library</p>
        <h1 className="font-heading text-2xl font-bold">Listening history</h1>
      </div>
      {/* History floats directly on the backdrop: no glass fill, blur, ring
          or lift shadow. The inline filter overrides beat the global
          [data-slot="card"] glass rule in globals.css. */}
      <Card
        className="bg-transparent ring-0"
        style={{ backdropFilter: "none", WebkitBackdropFilter: "none", filter: "none" }}
      >
        <CardContent className="pt-4">
          {loading && items.length === 0 ? (
            <div className="flex flex-col gap-2">
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
              <Skeleton className="h-12 w-full" />
            </div>
          ) : items.length === 0 ? (
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <IconHistory />
                </EmptyMedia>
                <EmptyTitle>No scrobbles yet</EmptyTitle>
                <EmptyDescription>
                  Point a client at this server and your history lands here.
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : (
            groups.map((g) => (
              <div key={g.label} className="mb-4 last:mb-0">
                <p className="mb-1 text-xs font-medium uppercase tracking-widest text-muted-foreground">
                  {g.label}
                </p>
                <ol className="flex flex-col">
                  {g.rows.map((l) => {
                    const loved = lovedSet.has(`${l.artist}\n${l.track}`);
                    return (
                      <li
                        key={l.id}
                        className="border-b py-2.5 last:border-0"
                      >
                        <TrackDetails
                          artist={l.artist}
                          track={l.track}
                          album={l.album}
                          token={session.token}
                        >
                          {art[artKey(l.artist, l.track, l.album)]?.cover ? (
                            // eslint-disable-next-line @next/next/no-img-element
                            <img
                              src={art[artKey(l.artist, l.track, l.album)]!.cover!.url}
                              alt=""
                              className="size-11 shrink-0 rounded-md object-cover"
                              loading="lazy"
                            />
                          ) : (
                            <span className="size-11 shrink-0 rounded-md bg-muted" />
                          )}
                          <div className="min-w-0 flex-1">
                            <TrackText
                              track={l.track}
                              artist={l.artist}
                              detail={[l.album, relativeTime(l.listened_at)]
                                .filter(Boolean)
                                .join(" · ")}
                            />
                          </div>
                          <span
                            className="hidden shrink-0 text-xs text-muted-foreground sm:inline"
                            title={new Date(l.listened_at).toLocaleString()}
                          >
                            {new Date(l.listened_at).toLocaleTimeString([], {
                              hour: "2-digit",
                              minute: "2-digit",
                            })}
                          </span>
                          <span className="flex shrink-0">
                            <Button
                              variant="ghost"
                              size="icon"
                              title={loved ? "Loved" : "Love"}
                              aria-label={loved ? `Unlove ${l.track}` : `Love ${l.track}`}
                              onClick={(e) => {
                                e.stopPropagation();
                                void toggleLove(l);
                              }}
                            >
                              <IconHeart
                                data-icon="inline-start"
                                fill={loved ? "currentColor" : "none"}
                                className={loved ? "text-primary" : undefined}
                              />
                            </Button>
                            <Button
                              variant="ghost"
                              size="icon"
                              title="Delete (permanent)"
                              onClick={(e) => {
                                e.stopPropagation();
                                void remove(l);
                              }}
                            >
                              <IconTrash data-icon="inline-start" />
                            </Button>
                          </span>
                        </TrackDetails>
                      </li>
                    );
                  })}
                </ol>
              </div>
            ))
          )}
          {!done && items.length > 0 && (
            <Button variant="outline" className="mt-2" onClick={() => load(cursor)}>
              Load more
            </Button>
          )}
        </CardContent>
      </Card>
      <p className="text-xs text-muted-foreground">Deleting here is permanent.</p>
    </div>
  );
}
