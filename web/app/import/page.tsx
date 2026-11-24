"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api, API_BASE } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

export default function ImportPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [source, setSource] = useState("csv");
  const [data, setData] = useState("");
  const [report, setReport] = useState<unknown>(null);
  const [destKind, setDestKind] = useState("webhook");
  const [destUrl, setDestUrl] = useState("");

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const dests = useApi<{ items: { id: string; kind: string; enabled: boolean }[] }>(
    session ? `/api/v1/users/${session.username}/destinations` : null,
  );

  if (!session) return null;
  const base = `/api/v1/users/${session.username}`;

  async function runImport(dryRun: boolean) {
    const res = await api(`${base}/imports`, session!.token, {
      method: "POST",
      body: JSON.stringify({ source, dry_run: dryRun, data }),
    });
    setReport(res);
  }

  async function addDestination() {
    await api(`${base}/destinations`, session!.token, {
      method: "POST",
      body: JSON.stringify({ kind: destKind, config: { url: destUrl } }),
    });
    setDestUrl("");
    dests.reload();
  }

  async function backfill(id: string) {
    await api(`${base}/destinations/${id}/backfill`, session!.token, {
      method: "POST",
      body: JSON.stringify({}),
    });
  }

  async function download(format: string) {
    const res = await fetch(`${API_BASE}${base}/export?format=${format}`, {
      headers: { Authorization: `Bearer ${session!.token}` },
    });
    if (!res.ok) return;
    const blob = await res.blob();
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `resonance-export.${format === "csv" ? "csv" : format === "lastfm" || format === "listenbrainz" ? "json" : "jsonl"}`;
    a.click();
    URL.revokeObjectURL(url);
  }

  return (
    <div className="flex flex-col gap-6">
      <Card>
        <CardHeader>
          <CardTitle>Import history</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <div className="flex gap-2">
            {(["csv", "listenbrainz", "spotify", "lastfm"] as const).map((s) => (
              <Button
                key={s}
                variant={source === s ? "secondary" : "outline"}
                size="sm"
                onClick={() => setSource(s)}
              >
                {s}
              </Button>
            ))}
          </div>
          <div className="grid gap-1.5">
            <Label>Paste export data (CSV / JSON / JSONL depending on source)</Label>
            <textarea
              className="min-h-32 rounded-md border bg-background p-2 font-mono text-xs"
              value={data}
              onChange={(e) => setData(e.target.value)}
            />
          </div>
          <div className="flex gap-2">
            <Button variant="outline" onClick={() => runImport(true)}>
              Dry run
            </Button>
            <Button onClick={() => runImport(false)}>Import</Button>
          </div>
          {report != null && (
            <pre className="overflow-x-auto rounded bg-muted p-2 text-xs">
              {JSON.stringify(report, null, 2)}
            </pre>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Destinations (fan-out)</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {dests.data?.items.map((d) => (
            <div key={d.id} className="flex items-center justify-between text-sm">
              <span>
                {d.kind} · {d.enabled ? "enabled" : "disabled"}
              </span>
              <Button variant="outline" size="sm" onClick={() => backfill(d.id)}>
                Backfill
              </Button>
            </div>
          ))}
          <div className="mt-2 flex gap-2">
            <Input
              placeholder="https://example.com/hook"
              value={destUrl}
              onChange={(e) => setDestUrl(e.target.value)}
            />
            <Button onClick={addDestination} disabled={!destUrl}>
              Add webhook
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            New scrobbles fan out to every enabled destination with retries and a dead-letter queue.
          </p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Export</CardTitle>
        </CardHeader>
        <CardContent className="flex gap-2">
          {(["jsonl", "csv", "listenbrainz", "lastfm"] as const).map((f) => (
            <Button key={f} variant="outline" size="sm" onClick={() => download(f)}>
              {f}
            </Button>
          ))}
        </CardContent>
      </Card>
    </div>
  );
}
