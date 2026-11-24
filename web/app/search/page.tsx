"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

export default function SearchPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [q, setQ] = useState("");
  const [results, setResults] = useState<{ artist: string; track: string }[]>([]);
  const [meta, setMeta] = useState<unknown>(null);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  if (!session) return null;

  async function search() {
    const data = await api<{ items: { artist: string; track: string }[] }>(
      `/api/v1/search?q=${encodeURIComponent(q)}`,
      session!.token,
    );
    setResults(data.items);
    setMeta(null);
  }

  async function lookup() {
    const data = await api<unknown>(
      `/api/v1/metadata/search?q=${encodeURIComponent(q)}`,
      session!.token,
    );
    setMeta(data);
    setResults([]);
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex gap-2">
        <Input
          placeholder="Artist, track, or “artist - track”…"
          value={q}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && search()}
        />
        <Button onClick={search}>Library</Button>
        <Button variant="outline" onClick={lookup}>
          Metadata
        </Button>
      </div>
      <Tabs defaultValue="results">
        <TabsList>
          <TabsTrigger value="results">Results</TabsTrigger>
          <TabsTrigger value="meta">Metadata JSON</TabsTrigger>
        </TabsList>
        <TabsContent value="results">
          <Card>
            <CardContent className="flex flex-col gap-1 pt-4 text-sm">
              {results.map((r, i) => (
                <div key={i}>
                  {r.artist} — {r.track}
                </div>
              ))}
            </CardContent>
          </Card>
        </TabsContent>
        <TabsContent value="meta">
          <Card>
            <CardHeader>
              <CardTitle className="text-sm font-medium">Merged metadata + candidates</CardTitle>
            </CardHeader>
            <CardContent>
              <pre className="overflow-x-auto text-xs">
                {JSON.stringify(meta, null, 2)}
              </pre>
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  );
}
