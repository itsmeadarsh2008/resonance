"use client";

import { useRouter } from "next/navigation";
import { useCallback, useEffect, useState } from "react";
import { Heart, Trash2 } from "lucide-react";

import { api, type ListenItem } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";

export default function HistoryPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [items, setItems] = useState<ListenItem[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [done, setDone] = useState(false);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const load = useCallback(
    async (next?: string | null) => {
      if (!session) return;
      const q = next ? `?limit=50&cursor=${next}` : "?limit=50";
      const data = await api<{ items: ListenItem[]; next_cursor: string | null }>(
        `/api/v1/users/${session.username}/listens${q}`,
        session.token,
      );
      setItems((prev) => (next ? [...prev, ...data.items] : data.items));
      setCursor(data.next_cursor);
      if (!data.next_cursor) setDone(true);
    },
    [session],
  );

  useEffect(() => {
    load(null);
  }, [load]);

  async function love(item: ListenItem, loved: boolean) {
    if (!session) return;
    await api(`/api/v1/users/${session.username}/loves`, session.token, {
      method: "POST",
      body: JSON.stringify({ artist: item.artist, track: item.track, loved }),
    });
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
    <Card>
      <CardHeader>
        <CardTitle>Listening history</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-1">
        {items.map((l) => (
          <div key={l.id} className="flex items-center gap-2 text-sm">
            <span className="min-w-0 flex-1 truncate">
              {l.artist} — {l.track}
              {l.album && <span className="text-muted-foreground"> · {l.album}</span>}
            </span>
            <span className="hidden shrink-0 text-muted-foreground sm:inline">
              {new Date(l.listened_at).toLocaleString()}
            </span>
            <Button variant="ghost" size="icon" title="Love" onClick={() => love(l, true)}>
              <Heart className="h-4 w-4" />
            </Button>
            <Button variant="ghost" size="icon" title="Delete" onClick={() => remove(l)}>
              <Trash2 className="h-4 w-4" />
            </Button>
          </div>
        ))}
        {!done && (
          <Button variant="outline" className="mt-2" onClick={() => load(cursor)}>
            Load more
          </Button>
        )}
      </CardContent>
    </Card>
  );
}
