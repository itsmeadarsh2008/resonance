"use client";

import { useRouter } from "next/navigation";
import { useCallback, useEffect, useState } from "react";
import { IconHeart, IconHistory, IconTrash } from "@tabler/icons-react";

import { api, type ListenItem } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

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
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Library</p>
        <h1 className="font-heading text-2xl font-bold">Listening history</h1>
      </div>
    <Card>
      <CardHeader>
        <CardTitle className="text-base">Latest first</CardTitle>
        <CardDescription>Deleting here is permanent.</CardDescription>
      </CardHeader>
      <CardContent>
        {loading && items.length === 0 ? (
          <div className="flex flex-col gap-2">
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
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
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Track</TableHead>
                <TableHead>Played</TableHead>
                <TableHead className="w-24 text-right">Actions</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {items.map((l) => (
                <TableRow key={l.id}>
                  <TableCell>
                    {l.artist} — {l.track}
                    {l.album && <span className="text-muted-foreground"> · {l.album}</span>}
                  </TableCell>
                  <TableCell className="whitespace-nowrap text-muted-foreground">
                    {new Date(l.listened_at).toLocaleString()}
                  </TableCell>
                  <TableCell className="text-right">
                    <Button variant="ghost" size="icon" title="Love" onClick={() => love(l, true)}>
                      <IconHeart data-icon="inline-start" />
                    </Button>
                    <Button variant="ghost" size="icon" title="Delete" onClick={() => remove(l)}>
                      <IconTrash data-icon="inline-start" />
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
        {!done && items.length > 0 && (
          <Button variant="outline" className="mt-2" onClick={() => load(cursor)}>
            Load more
          </Button>
        )}
      </CardContent>
    </Card>
    </div>
  );
}
