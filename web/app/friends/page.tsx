"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { sharedArtistsSummary, type TasteComparison } from "@/lib/compatibility";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import Link from "next/link";
import { IconRss, IconUser } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { Avatar, AvatarFallback } from "@/components/ui/avatar";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

function initials(name: string) {
  return name.slice(0, 2).toUpperCase();
}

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
  const following = useApi<{ items: { username: string }[] }>(
    session ? `${base}/following` : null,
  );
  const feed = useApi<{ items: FeedItem[] }>(session ? `${base}/feed?limit=50` : null);
  const notes = useApi<{ items: { id: string; kind: string; text: string; read: boolean }[] }>(
    session ? `${base}/notifications` : null,
  );
  const [compareWith, setCompareWith] = useState<string | null>(null);
  const [compareData, setCompareData] = useState<TasteComparison | null>(null);
  const [compareLoading, setCompareLoading] = useState(false);

  useEffect(() => {
    if (!compareWith || !session || !base) return;
    let live = true;
    setCompareLoading(true);
    api<TasteComparison>(`${base}/compare?with=${encodeURIComponent(compareWith)}`, session.token)
      .then((d) => live && setCompareData(d))
      .catch(() => live && setCompareData(null))
      .finally(() => live && setCompareLoading(false));
    return () => {
      live = false;
    };
  }, [compareWith, session, base]);

  if (!session) return null;

  function reloadSocial() {
    friends.reload();
    followers.reload();
    following.reload();
  }

  async function follow(username: string) {
    await api("/api/v1/follow", session!.token, {
      method: "POST",
      body: JSON.stringify({ username }),
    });
    reloadSocial();
    setName("");
  }

  async function unfollow(username: string) {
    await api("/api/v1/unfollow", session!.token, {
      method: "POST",
      body: JSON.stringify({ username }),
    });
    reloadSocial();
  }

  async function markRead() {
    await api(`${base}/notifications`, session!.token, { method: "POST" });
    notes.reload();
  }

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Social</p>
        <h1 className="font-heading text-2xl font-bold">Friends</h1>
      </div>
      <div className="flex flex-col gap-2 sm:flex-row">
        <Input
          placeholder="Follow by username…"
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && name.trim() && follow(name.trim())}
          aria-label="Username to follow"
        />
        <Button onClick={() => name.trim() && follow(name.trim())}>Follow</Button>
      </div>

      {(compareWith || compareData) && (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">
              {compareLoading
                ? `Comparing taste with ${compareWith}…`
                : compareData
                  ? (
                      <>
                        Your compatibility estimate with {compareWith} is{" "}
                        <Badge
                          variant="outline"
                          className="border-primary/50 bg-primary/10 text-primary"
                        >
                          {compareData.rating}
                        </Badge>
                      </>
                    )
                  : `Could not compare taste with ${compareWith}.`}
            </CardTitle>
            <CardDescription>
              {compareLoading
                ? "Comparing your listening histories…"
                : compareData
                  ? `${compareData.rating === "Not enough data" ? "Listen to at least five artists each to estimate a match" : `Smaller-library artist coverage ${formatNumber(compareData.coverage_score)}% · top-50 artist match ${formatNumber(compareData.compatibility_score)}%`} · ${formatNumber(compareData.shared_count)} shared artists overall · you ${formatNumber(compareData.artists_user)}, them ${formatNumber(compareData.artists_other)}`
                  : "Could not compare."}
            </CardDescription>
          </CardHeader>
          <CardContent>
            {compareLoading ? (
              <div className="flex flex-col gap-2">
                <Skeleton className="h-6 w-full" />
                <Skeleton className="h-6 w-full" />
              </div>
            ) : (
              <>
                {compareData && (
                  <p className="mb-3 text-sm text-muted-foreground">
                    {sharedArtistsSummary(compareData)}
                  </p>
                )}
                <ol className="flex flex-col gap-1 text-sm">
                  {compareData?.shared_artists.map((s) => (
                    <li key={s.artist} className="flex justify-between gap-2">
                      <span className="truncate">{s.artist}</span>
                      <span className="shrink-0 font-mono tabular-nums text-muted-foreground">
                        {formatNumber(s.plays_user)} / {formatNumber(s.plays_other)}
                      </span>
                    </li>
                  ))}
                </ol>
              </>
            )}
          </CardContent>
        </Card>
      )}

      <Tabs defaultValue="feed">
        <TabsList>
          <TabsTrigger value="feed">Feed</TabsTrigger>
          <TabsTrigger value="friends">Friends ({formatNumber(friends.data?.items.length ?? 0)})</TabsTrigger>
          <TabsTrigger value="following">
            Following ({formatNumber(following.data?.items.length ?? 0)})
          </TabsTrigger>
          <TabsTrigger value="followers">Followers ({formatNumber(followers.data?.items.length ?? 0)})</TabsTrigger>
          <TabsTrigger value="notes">
            Notifications ({notes.data?.items.filter((n) => !n.read).length ?? 0})
          </TabsTrigger>
        </TabsList>
        <TabsContent value="feed">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {feed.data?.items.length ? (
                feed.data.items.map((f, i) => (
                  <div key={i} className="flex items-center gap-2">
                    <Avatar className="size-6 rounded-md">
                      <AvatarFallback className="rounded-md text-[10px]">{initials(f.user)}</AvatarFallback>
                    </Avatar>
                    <Link className="font-medium underline-offset-4 hover:underline" href={`/user/${f.user}`}>
                      {f.user}
                    </Link>
                    {f.type === "love" ? (
                      <span className="truncate">
                        loved <span className="font-medium">{f.track}</span>
                        <span className="text-muted-foreground"> — {f.artist}</span>
                      </span>
                    ) : (
                      <span className="truncate">
                        scrobbled <span className="font-medium">{f.track}</span>
                        <span className="text-muted-foreground"> — {f.artist}</span>
                      </span>
                    )}
                  </div>
                ))
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <IconRss />
                    </EmptyMedia>
                    <EmptyTitle>Quiet here</EmptyTitle>
                    <EmptyDescription>Follow someone who scrobbles.</EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="friends">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {friends.data?.items.length ? (
                friends.data.items.map((f) => (
                  <div key={f.username} className="flex flex-wrap items-center justify-between gap-2 py-1">
                    <span className="flex min-w-0 items-center gap-2">
                      <Avatar className="size-6 rounded-md">
                        <AvatarFallback className="rounded-md text-[10px]">{initials(f.username)}</AvatarFallback>
                      </Avatar>
                      <Link className="underline-offset-4 hover:underline" href={`/user/${f.username}`}>
                        {f.username}
                      </Link>
                    </span>
                    <span className="flex shrink-0 gap-1">
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => {
                          setCompareData(null);
                          setCompareWith(f.username);
                        }}
                      >
                        Compare
                      </Button>
                      <Button variant="ghost" size="sm" onClick={() => unfollow(f.username)}>
                        Unfollow
                      </Button>
                    </span>
                  </div>
                ))
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <IconUser />
                    </EmptyMedia>
                    <EmptyTitle>No friends yet</EmptyTitle>
                    <EmptyDescription>
                      Mutual follows only — one-way follows live under Following / Followers.
                    </EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="following">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {following.data?.items.length ? (
                following.data.items.map((f) => {
                  const isMutual = friends.data?.items.some((m) => m.username === f.username);
                  return (
                    <div
                      key={f.username}
                      className="flex flex-wrap items-center justify-between gap-2 py-1"
                    >
                      <span className="flex min-w-0 items-center gap-2">
                        <Avatar className="size-6 rounded-md">
                          <AvatarFallback className="rounded-md text-[10px]">
                            {initials(f.username)}
                          </AvatarFallback>
                        </Avatar>
                        <Link
                          className="underline-offset-4 hover:underline"
                          href={`/user/${f.username}`}
                        >
                          {f.username}
                        </Link>
                        {isMutual ? (
                          <Badge variant="outline" className="text-[11px]">
                            Mutual
                          </Badge>
                        ) : (
                          <Badge variant="secondary" className="text-[11px]">
                            Awaiting follow back
                          </Badge>
                        )}
                      </span>
                      <span className="flex shrink-0 gap-1">
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => {
                            setCompareData(null);
                            setCompareWith(f.username);
                          }}
                        >
                          Compare
                        </Button>
                        <Button variant="ghost" size="sm" onClick={() => unfollow(f.username)}>
                          Unfollow
                        </Button>
                      </span>
                    </div>
                  );
                })
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <IconUser />
                    </EmptyMedia>
                    <EmptyTitle>Not following anyone yet</EmptyTitle>
                    <EmptyDescription>Use the box above to follow someone.</EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="followers">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {followers.data?.items.length ? (
                followers.data.items.map((f) => {
                  const alreadyFollowing = following.data?.items.some(
                    (m) => m.username === f.username,
                  );
                  return (
                    <div
                      key={f.username}
                      className="flex flex-wrap items-center justify-between gap-2 py-1"
                    >
                      <span className="flex min-w-0 items-center gap-2">
                        <Avatar className="size-6 rounded-md">
                          <AvatarFallback className="rounded-md text-[10px]">
                            {initials(f.username)}
                          </AvatarFallback>
                        </Avatar>
                        <Link
                          className="underline-offset-4 hover:underline"
                          href={`/user/${f.username}`}
                        >
                          {f.username}
                        </Link>
                        {alreadyFollowing ? (
                          <Badge variant="outline" className="text-[11px]">
                            Mutual
                          </Badge>
                        ) : null}
                      </span>
                      {!alreadyFollowing && (
                        <Button variant="ghost" size="sm" onClick={() => follow(f.username)}>
                          Follow back
                        </Button>
                      )}
                    </div>
                  );
                })
              ) : (
                <Empty>
                  <EmptyHeader>
                    <EmptyMedia variant="icon">
                      <IconUser />
                    </EmptyMedia>
                    <EmptyTitle>No followers yet</EmptyTitle>
                    <EmptyDescription>People who follow you show up here.</EmptyDescription>
                  </EmptyHeader>
                </Empty>
              )}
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
