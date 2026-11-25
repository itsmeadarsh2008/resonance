"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api, API_BASE } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { ServiceLogo, serviceLabel } from "@/components/service-logo";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";

const IMPORT_SOURCES = ["csv", "listenbrainz", "spotify", "lastfm"] as const;
const DEST_KINDS = ["webhook", "lastfm", "listenbrainz"] as const;
const EXPORT_FORMATS = ["jsonl", "csv", "listenbrainz", "lastfm"] as const;

export default function ImportPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [source, setSource] = useState<string>("csv");
  const [data, setData] = useState("");
  const [report, setReport] = useState<unknown>(null);
  const [destKind, setDestKind] = useState<string>("webhook");
  const [destUrl, setDestUrl] = useState("");
  const [destToken, setDestToken] = useState("");
  const [destKey, setDestKey] = useState("");
  const [destSecret, setDestSecret] = useState("");
  const [destSk, setDestSk] = useState("");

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
    const config: Record<string, string> =
      destKind === "lastfm"
        ? { api_key: destKey, secret: destSecret, sk: destSk }
        : destKind === "listenbrainz"
          ? { token: destToken }
          : { url: destUrl };
    await api(`${base}/destinations`, session!.token, {
      method: "POST",
      body: JSON.stringify({ kind: destKind, config }),
    });
    setDestUrl("");
    setDestToken("");
    setDestKey("");
    setDestSecret("");
    setDestSk("");
    dests.reload();
  }

  function canAddDestination() {
    if (destKind === "lastfm") return destKey.trim() && destSecret.trim() && destSk.trim();
    if (destKind === "listenbrainz") return destToken.trim() !== "";
    return destUrl.trim() !== "";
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
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Portability</p>
        <h1 className="font-heading text-2xl font-bold">Your data</h1>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Import history</CardTitle>
          <CardDescription>Idempotent and resumable; dry-run first.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <ToggleGroup
            value={[source]}
            onValueChange={(v) => {
              if (v[0]) setSource(v[0] as typeof source);
            }}
            aria-label="Import source"
          >
            {IMPORT_SOURCES.map((s) => (
              <ToggleGroupItem key={s} value={s} aria-label={serviceLabel(s)}>
                <ServiceLogo service={s} size={16} />
                {serviceLabel(s)}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <Field>
            <FieldLabel htmlFor="import-data">Export data</FieldLabel>
            <textarea
              id="import-data"
              className="min-h-32 rounded-md border bg-background p-2 font-mono text-xs"
              value={data}
              onChange={(e) => setData(e.target.value)}
              placeholder="CSV / JSON / JSONL depending on source"
            />
          </Field>
          <div className="flex flex-col gap-2 sm:flex-row">
            <Button variant="outline" onClick={() => runImport(true)}>
              Dry run
            </Button>
            <Button onClick={() => runImport(false)}>Import</Button>
          </div>
          {report != null && (
            <pre className="overflow-x-auto rounded bg-muted p-2 font-mono text-xs">
              {JSON.stringify(report, null, 2)}
            </pre>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Destinations</CardTitle>
          <CardDescription>
            New scrobbles fan out to every enabled destination, with retries and a dead-letter queue.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {dests.data?.items.map((d) => (
            <div key={d.id} className="flex items-center justify-between text-sm">
              <span className="flex items-center gap-2">
                <ServiceLogo service={d.kind} size={18} />
                {serviceLabel(d.kind)}
                <span className="text-muted-foreground">
                  · {d.enabled ? "enabled" : "disabled"}
                </span>
              </span>
              <Button variant="outline" size="sm" onClick={() => backfill(d.id)}>
                Backfill
              </Button>
            </div>
          ))}
          <ToggleGroup
            value={[destKind]}
            onValueChange={(v) => {
              if (v[0]) setDestKind(v[0]);
            }}
            aria-label="Destination kind"
          >
            {DEST_KINDS.map((k) => (
              <ToggleGroupItem key={k} value={k} aria-label={serviceLabel(k)}>
                <ServiceLogo service={k} size={16} />
                {serviceLabel(k)}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <FieldGroup>
            {destKind === "webhook" && (
              <Field>
                <FieldLabel htmlFor="dest-url">Webhook URL</FieldLabel>
                <Input
                  id="dest-url"
                  placeholder="https://example.com/hook"
                  value={destUrl}
                  onChange={(e) => setDestUrl(e.target.value)}
                />
              </Field>
            )}
            {destKind === "listenbrainz" && (
              <Field>
                <FieldLabel htmlFor="dest-token">ListenBrainz user token</FieldLabel>
                <Input
                  id="dest-token"
                  type="password"
                  placeholder="Token from your ListenBrainz settings"
                  value={destToken}
                  onChange={(e) => setDestToken(e.target.value)}
                />
              </Field>
            )}
            {destKind === "lastfm" && (
              <>
                <Field>
                  <FieldLabel htmlFor="dest-key">API key</FieldLabel>
                  <Input
                    id="dest-key"
                    value={destKey}
                    onChange={(e) => setDestKey(e.target.value)}
                  />
                </Field>
                <Field orientation="horizontal">
                  <Field>
                    <FieldLabel htmlFor="dest-secret">Shared secret</FieldLabel>
                    <Input
                      id="dest-secret"
                      type="password"
                      value={destSecret}
                      onChange={(e) => setDestSecret(e.target.value)}
                    />
                  </Field>
                  <Field>
                    <FieldLabel htmlFor="dest-sk">Session key</FieldLabel>
                    <Input
                      id="dest-sk"
                      type="password"
                      value={destSk}
                      onChange={(e) => setDestSk(e.target.value)}
                    />
                  </Field>
                </Field>
              </>
            )}
            <Button
              className="w-fit"
              onClick={addDestination}
              disabled={!canAddDestination()}
            >
              Add {serviceLabel(destKind)}
            </Button>
          </FieldGroup>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Export</CardTitle>
          <CardDescription>Downloads use your signed-in session.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          <div className="flex flex-wrap gap-2">
            {EXPORT_FORMATS.map((f) => (
              <Button key={f} variant="outline" size="sm" onClick={() => download(f)}>
                <ServiceLogo service={f} size={16} />
                {serviceLabel(f)}
              </Button>
            ))}
          </div>
          <Alert>
            <AlertTitle>Lossless lives in JSONL</AlertTitle>
            <AlertDescription>
              Only the JSONL export keeps raw strings, resolution results and metadata. The other
              formats are shaped for the tool they target.
            </AlertDescription>
          </Alert>
        </CardContent>
      </Card>
    </div>
  );
}
