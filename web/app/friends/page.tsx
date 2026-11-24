"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface FeedItem {
  type: string;
  user: string;
  artist?: string;
  track?: string;
  listened_at?: string;
  text?: string;
}

export default function FriendsPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [name, setName] = useState("");

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const base = session ? `/api/v1/users/${session.username}` : null;
  const friends = useApi<{ items: { username: string }[] }>(session ? `${base}/friends` : null);
  const followers = useApi<{ items: { username: string }[] }>(session ? `${base}/followers` : null);
  const feed = useApi<{ items: FeedItem[] }>(session ? `${base}/feed?limit=50` : null);
  const notes = useApi<{ items: { id: string; kind: string; text: string; read: boolean }[] }>(
    session ? `${base}/notifications` : null,
  );

  if (!session) return null;

  async function follow(username: string) {
    await api("/api/v1/follow", session!.token, {
      method: "POST",
      body: JSON.stringify({ username }),
    });
    friends.reload();
    setName("");
  }

  async function unfollow(username: string) {
    await api("/api/v1/unfollow", session!.token, {
      method: "POST",
      body: JSON.stringify({ username }),
    });
    friends.reload();
  }

  async function markRead() {
    await api(`${base}/notifications`, session!.token, { method: "POST" });
    notes.reload();
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex gap-2">
        <Input
          placeholder="Follow by username…"
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && name.trim() && follow(name.trim())}
        />
        <Button onClick={() => name.trim() && follow(name.trim())}>Follow</Button>
      </div>

      <Tabs defaultValue="feed">
        <TabsList>
          <TabsTrigger value="feed">Feed</TabsTrigger>
          <TabsTrigger value="friends">Friends ({friends.data?.items.length ?? 0})</TabsTrigger>
          <TabsTrigger value="followers">Followers ({followers.data?.items.length ?? 0})</TabsTrigger>
          <TabsTrigger value="notes">
            Notifications ({notes.data?.items.filter((n) => !n.read).length ?? 0})
          </TabsTrigger>
        </TabsList>
        <TabsContent value="feed">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {feed.data?.items.map((f, i) => (
                <div key={i} className="flex gap-2">
                  <span className="font-medium">{f.user}</span>
                  {f.type === "love" ? (
                    <span>loved {f.artist} — {f.track}</span>
                  ) : (
                    <span className="truncate">
                      scrobbled {f.artist} — {f.track}
                    </span>
                  )}
                </div>
              ))}
              {!feed.data?.items.length && (
                <p className="text-muted-foreground">Nothing yet — follow someone who scrobbles.</p>
              )}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="friends">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {friends.data?.items.map((f) => (
                <div key={f.username} className="flex items-center justify-between">
                  <span>{f.username}</span>
                  <Button variant="ghost" size="sm" onClick={() => unfollow(f.username)}>
                    Unfollow
                  </Button>
                </div>
              ))}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="followers">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {followers.data?.items.map((f) => (
                <div key={f.username}>{f.username}</div>
              ))}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="notes">
          <Card>
            <CardHeader>
              <div className="flex items-center justify-between">
                <CardTitle>Notifications</CardTitle>
                <Button variant="outline" size="sm" onClick={markRead}>
                  Mark all read
                </Button>
              </div>
            </CardHeader>
            <CardContent className="flex flex-col gap-1 text-sm">
              {notes.data?.items.map((n) => (
                <div key={n.id} className={n.read ? "text-muted-foreground" : ""}>
                  [{n.kind}] {n.text}
                </div>
              ))}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  );
}
