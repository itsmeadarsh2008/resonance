"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api, API_BASE } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { parseHistoryFile, rowsToCsv } from "@/lib/import-file";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { ServiceLogo, serviceLabel } from "@/components/service-logo";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";

const IMPORT_SOURCES = ["csv", "listenbrainz", "spotify", "lastfm", "librefm"] as const;
const DEST_KINDS = ["webhook", "lastfm", "listenbrainz"] as const;
const EXPORT_FORMATS = ["jsonl", "csv", "listenbrainz", "lastfm"] as const;

interface ImportJob {
  id: string;
  source: string;
  status: "pending" | "running" | "completed" | "failed";
  dry_run: boolean;
  progress: {
    page: number;
    total_pages: number;
    processed: number;
    total_tracks: number | null;
    inserted: number;
    duplicates: number;
    skipped: number;
  } | null;
  report: {
    inserted?: number;
    duplicates?: number;
    skipped?: number;
    error?: string;
  } | null;
}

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
  const [importUsername, setImportUsername] = useState("");
  const [importApiKey, setImportApiKey] = useState("");
  const [importError, setImportError] = useState<string | null>(null);
  const [startingImport, setStartingImport] = useState(false);
  const [activeImportId, setActiveImportId] = useState<string | null>(null);
  const [fileNote, setFileNote] = useState<string | null>(null);
  const [readingFile, setReadingFile] = useState(false);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const dests = useApi<{ items: { id: string; kind: string; enabled: boolean }[] }>(
    session ? `/api/v1/users/${session.username}/destinations` : null,
  );
  const {
    data: importData,
    error: importStatusError,
    reload: reloadImports,
  } = useApi<{ items: ImportJob[] }>(
    session ? `/api/v1/users/${session.username}/imports` : null,
  );
  const remoteSource = source === "lastfm" || source === "librefm";
  const canStartImport =
    !remoteSource ||
    (importUsername.trim().length > 0 &&
      (source === "librefm" || importApiKey.trim().length > 0));
  const runningImport = importData?.items.find(
    (item) => item.id === activeImportId,
  ) ?? importData?.items.find((item) => item.status === "pending" || item.status === "running");

  useEffect(() => {
    if (!importData?.items.some((item) => item.status === "pending" || item.status === "running")) {
      return;
    }
    const timer = window.setInterval(() => {
      void reloadImports();
    }, 1500);
    return () => window.clearInterval(timer);
  }, [importData, reloadImports]);

  if (!session) return null;
  const base = `/api/v1/users/${session.username}`;

  async function loadHistoryFile(file: File | undefined) {
    if (!file || readingFile) return;
    setReadingFile(true);
    setFileNote(null);
    setImportError(null);
    try {
      const text = await file.text();
      const parsed = parseHistoryFile(file.name, text);
      if (parsed.rows.length === 0) {
        setImportError(
          parsed.warnings[0] ??
            "No scrobbles found in that file — need a Last.fm CSV or JSON export.",
        );
        return;
      }
      setData(rowsToCsv(parsed.rows));
      setSource("csv");
      setReport(null);
      const bits = [`${formatNumber(parsed.rows.length)} scrobbles loaded from ${file.name}`];
      if (parsed.skipped > 0) bits.push(`${formatNumber(parsed.skipped)} rows skipped (no artist/track)`);
      if (parsed.missingTimestamp > 0) {
        bits.push(`${formatNumber(parsed.missingTimestamp)} without timestamps`);
      }
      setFileNote(`${bits.join(" · ")}. Review below, then dry-run or import.`);
    } catch {
      setImportError("Could not read that file.");
    } finally {
      setReadingFile(false);
    }
  }

  async function runImport(dryRun: boolean) {
    setImportError(null);
    setReport(null);
    if (remoteSource) {
      setStartingImport(true);
      try {
        const result = await api<{ import_id: string }>(`${base}/imports`, session!.token, {
          method: "POST",
          body: JSON.stringify({
            source,
            dry_run: dryRun,
            username: importUsername.trim(),
            api_key: source === "lastfm" ? importApiKey.trim() : undefined,
          }),
        });
        setActiveImportId(result.import_id);
        setImportApiKey("");
        await reloadImports();
      } catch (error) {
        setImportError(error instanceof Error ? error.message : "Could not start import");
      } finally {
        setStartingImport(false);
      }
      return;
    }
    try {
      const res = await api(`${base}/imports`, session!.token, {
        method: "POST",
        body: JSON.stringify({ source, dry_run: dryRun, data }),
      });
      setReport(res);
      await reloadImports();
    } catch (error) {
      setImportError(error instanceof Error ? error.message : "Import failed");
    }
  }

  async function resumeImport(item: ImportJob) {
    setImportError(null);
    setStartingImport(true);
    setSource(item.source);
    setActiveImportId(item.id);
    try {
      await api(`${base}/imports/${encodeURIComponent(item.id)}/resume`, session!.token, {
        method: "POST",
        body: JSON.stringify({
          username: importUsername.trim(),
          api_key: item.source === "lastfm" ? importApiKey.trim() : undefined,
        }),
      });
      setImportApiKey("");
      await reloadImports();
    } catch (error) {
      setImportError(error instanceof Error ? error.message : "Could not resume import");
    } finally {
      setStartingImport(false);
    }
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
              if (v[0]) {
                setSource(v[0] as typeof source);
                if (v[0] !== "lastfm") setImportApiKey("");
              }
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
          {remoteSource ? (
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="history-username">{serviceLabel(source)} username</FieldLabel>
                <Input
                  id="history-username"
                  autoComplete="username"
                  value={importUsername}
                  onChange={(e) => setImportUsername(e.target.value)}
                />
              </Field>
              {source === "lastfm" && (
                <Field>
                  <FieldLabel htmlFor="history-api-key">Last.fm API key</FieldLabel>
                  <Input
                    id="history-api-key"
                    type="password"
                    autoComplete="off"
                    value={importApiKey}
                    onChange={(e) => setImportApiKey(e.target.value)}
                  />
                </Field>
              )}
              <p className="text-xs text-muted-foreground">
                {source === "lastfm"
                  ? "Your API key is used only for this import and is not saved."
                  : "Libre.fm imports need only your public username."}{" "}
                All available history pages are fetched automatically.
              </p>
            </FieldGroup>
          ) : (
            <Field>
              <FieldLabel htmlFor="import-data">Export data</FieldLabel>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={readingFile}
                  onClick={() => document.getElementById("history-file")?.click()}
                >
                  {readingFile ? "Reading…" : "Choose export file"}
                </Button>
                <input
                  id="history-file"
                  type="file"
                  accept=".csv,.json,application/json,text/csv"
                  className="sr-only"
                  disabled={readingFile}
                  onChange={(e) => {
                    void loadHistoryFile(e.target.files?.[0]);
                    e.target.value = "";
                  }}
                />
                <span className="text-xs text-muted-foreground">
                  Last.fm CSV or JSON export — parsed in your browser, nothing leaves until
                  you import.
                </span>
              </div>
              {fileNote && <p className="text-xs text-muted-foreground">{fileNote}</p>}
              <textarea
                id="import-data"
                className="min-h-32 rounded-md border bg-background p-2 font-mono text-xs"
                value={data}
                onChange={(e) => setData(e.target.value)}
                placeholder="CSV / JSON / JSONL depending on source"
              />
            </Field>
          )}
          <div className="flex flex-col gap-2 sm:flex-row">
            <Button
              variant="outline"
              onClick={() => runImport(true)}
              disabled={startingImport || !canStartImport}
            >
              Dry run
            </Button>
            <Button
              onClick={() => runImport(false)}
              disabled={startingImport || !canStartImport}
            >
              {startingImport ? "Starting…" : "Import"}
            </Button>
          </div>
          {importError && (
            <Alert variant="destructive">
              <AlertTitle>Import failed</AlertTitle>
              <AlertDescription>{importError}</AlertDescription>
            </Alert>
          )}
          {importStatusError && (
            <Alert variant="destructive">
              <AlertTitle>Could not load import status</AlertTitle>
              <AlertDescription>{importStatusError}</AlertDescription>
            </Alert>
          )}
          {runningImport && (
            <div className="flex flex-col gap-2 rounded-md border p-3" aria-live="polite">
              <div className="flex items-center justify-between gap-3">
                <span className="text-sm font-medium">
                  {serviceLabel(runningImport.source)} {runningImport.status === "completed" ? "import complete" : "import"}
                </span>
                <span className="text-xs capitalize text-muted-foreground">{runningImport.status}</span>
              </div>
              {runningImport.progress && (
                <>
                  <Progress
                    value={
                      runningImport.progress.total_pages > 0
                        ? Math.min(100, Math.round(
                            (runningImport.progress.page / runningImport.progress.total_pages) * 100,
                          ))
                        : 0
                    }
                    aria-label={`${serviceLabel(runningImport.source)} import progress`}
                  />
                  <p className="text-xs text-muted-foreground">
                    Page {formatNumber(runningImport.progress.page)} of {formatNumber(runningImport.progress.total_pages)}
                    {" · "}
                    {formatNumber(runningImport.progress.processed)} tracks fetched
                    {runningImport.progress.total_tracks != null &&
                      ` of ${formatNumber(runningImport.progress.total_tracks)}`}
                  </p>
                </>
              )}
              {runningImport.report?.error && (
                <p className="text-sm text-destructive">{runningImport.report.error}</p>
              )}
              {runningImport.status === "failed" && runningImport.progress && (
                <p className="text-xs text-muted-foreground">
                  Stopped after {formatNumber(runningImport.progress.processed)} tracks;{" "}
                  {formatNumber(runningImport.progress.inserted)} were imported before it stopped.
                </p>
              )}
              {runningImport.status === "completed" && runningImport.report && (
                <p className="text-xs text-muted-foreground">
                  {runningImport.dry_run
                    ? `${formatNumber(runningImport.progress?.processed ?? 0)} tracks checked; no listens added`
                    : `${formatNumber(runningImport.report.inserted ?? 0)} imported · ${formatNumber(runningImport.report.duplicates ?? 0)} duplicates`}
                </p>
              )}
            </div>
          )}
          {report != null && (
            <pre className="overflow-x-auto rounded bg-muted p-2 font-mono text-xs">
              {JSON.stringify(report, null, 2)}
            </pre>
          )}
          {importData?.items.length ? (
            <div className="flex flex-col gap-2 border-t pt-3">
              <p className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
                Recent imports
              </p>
              {importData.items.slice(0, 5).map((item) => (
                <div key={item.id} className="flex items-center justify-between gap-3 text-sm">
                  <span className="flex items-center gap-2">
                    <ServiceLogo service={item.source} size={16} />
                    {serviceLabel(item.source)}
                    {item.dry_run && <span className="text-muted-foreground">(dry run)</span>}
                  </span>
                  <span className="flex items-center gap-2">
                    <span className="capitalize text-muted-foreground">{item.status}</span>
                    {item.status === "failed" &&
                      (item.source === "lastfm" || item.source === "librefm") &&
                      item.source === source && (
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => resumeImport(item)}
                          disabled={
                            startingImport ||
                            !importUsername.trim() ||
                            (item.source === "lastfm" && !importApiKey.trim())
                          }
                        >
                          Resume
                        </Button>
                      )}
                  </span>
                </div>
              ))}
            </div>
          ) : null}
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
