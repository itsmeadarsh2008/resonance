"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { useAppearance, type Align, type FontProvider } from "@/components/appearance";

interface Rule {
  id: string;
  name: string;
  field: string;
  pattern: string;
  replacement: string;
  position: number;
  enabled: boolean;
}

export default function SettingsPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [ruleName, setRuleName] = useState("strip-remaster");
  const [pattern, setPattern] = useState("(?i)\\s*remaster.*$");
  const [replacement, setReplacement] = useState("");
  const [appLabel, setAppLabel] = useState("");
  const [newSecret, setNewSecret] = useState<string | null>(null);
  const appearance = useAppearance();
  const [fontDraft, setFontDraft] = useState(appearance.settings.font);
  const [fontNote, setFontNote] = useState<string | null>(null);
  const [fontBusy, setFontBusy] = useState(false);
  const [bgDraft, setBgDraft] = useState("");
  const [bgNote, setBgNote] = useState<string | null>(null);
  const [bgBusy, setBgBusy] = useState(false);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const base = session ? `/api/v1/users/${session.username}` : null;
  const rules = useApi<{ items: Rule[] }>(session ? `${base}/rules` : null);
  const appPws = useApi<{ items: { id: string; label: string }[] }>(
    session ? `${base}/app-passwords` : null,
  );
  const tokens = useApi<{ items: { id: string; label: string; scopes: string }[] }>(
    session ? `${base}/tokens` : null,
  );

  if (!session) return null;

  async function addRule() {
    await api(`${base}/rules`, session!.token, {
      method: "POST",
      body: JSON.stringify({
        name: ruleName,
        field: "track",
        pattern,
        replacement,
        position: rules.data?.items.length ?? 0,
      }),
    });
    rules.reload();
  }

  async function deleteRule(id: string) {
    await api(`${base}/rules/${id}`, session!.token, { method: "DELETE" });
    rules.reload();
  }

  async function createAppPassword() {
    if (!appLabel.trim()) return;
    const res = await api<{ app_password: string }>(
      `${base}/app-passwords`,
      session!.token,
      { method: "POST", body: JSON.stringify({ label: appLabel }) },
    );
    setNewSecret(res.app_password);
    setAppLabel("");
    appPws.reload();
  }

  async function revokeToken(id: string) {
    await api(`${base}/tokens/${id}`, session!.token, { method: "DELETE" });
    tokens.reload();
  }

  async function submitFont() {
    if (fontBusy) return;
    setFontBusy(true);
    setFontNote("Loading…");
    try {
      const err = await appearance.applyFontName(fontDraft, appearance.settings.fontProvider);
      setFontNote(err ?? `“${fontDraft.trim()}” applied to the whole app.`);
    } finally {
      setFontBusy(false);
    }
  }

  async function switchFontProvider(p: FontProvider) {
    if (fontBusy || p === appearance.settings.fontProvider) return;
    if (!appearance.settings.font) {
      appearance.setFontProvider(p);
      return;
    }
    setFontBusy(true);
    setFontNote("Reloading typeface from the new source…");
    try {
      // Re-validate through the new host; the old setup stays on failure.
      const err = await appearance.applyFontName(appearance.settings.font, p);
      setFontNote(err ?? `“${appearance.settings.font}” now loads from ${p === "coollabs" ? "the Coollabs proxy" : "Google Fonts"}.`);
    } finally {
      setFontBusy(false);
    }
  }

  function applyBackgroundUrl() {
    const err = appearance.setBackgroundUrl(bgDraft);
    setBgNote(err ?? "Backdrop updated.");
    if (!err) setBgDraft("");
  }

  async function uploadBackground(file: File | undefined) {
    if (!file || bgBusy) return;
    setBgBusy(true);
    setBgNote(
      file.type.startsWith("video/")
        ? "Storing video…"
        : "Resizing photo to fit browser storage…",
    );
    try {
      const err = await appearance.setBackgroundFile(file);
      setBgNote(
        err ??
          (file.type.startsWith("video/") ? "Video backdrop updated." : "Backdrop updated."),
      );
    } finally {
      setBgBusy(false);
    }
  }

  const hasBackdrop =
    appearance.settings.backgroundUrl != null ||
    appearance.settings.backgroundVideoId != null;

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Customize</p>
        <h1 className="font-heading text-2xl font-bold">Settings</h1>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Appearance</CardTitle>
          <CardDescription>
            Layout, typeface and backdrop. Stored in this browser only.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-6">
          <Field>
            <FieldLabel id="align-label">Content position on large screens</FieldLabel>
            <ToggleGroup
              value={[appearance.settings.align]}
              onValueChange={(v) => {
                if (v[0]) appearance.setAlign(v[0] as Align);
              }}
              aria-labelledby="align-label"
            >
              {(["left", "center", "right"] as const).map((a) => (
                <ToggleGroupItem key={a} value={a} aria-label={`Align ${a}`}>
                  {a[0].toUpperCase() + a.slice(1)}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
          </Field>

          <Field>
            <FieldLabel htmlFor="font-name">Typeface</FieldLabel>
            <ToggleGroup
              value={[appearance.settings.fontProvider]}
              onValueChange={(v) => {
                if (v[0]) void switchFontProvider(v[0] as FontProvider);
              }}
              aria-label="Font provider"
            >
              <ToggleGroupItem value="coollabs" aria-label="Font provider Coollabs">
                Coollabs
              </ToggleGroupItem>
              <ToggleGroupItem value="google" aria-label="Font provider Google">
                Google
              </ToggleGroupItem>
            </ToggleGroup>
            <p className="text-sm text-muted-foreground">
              Coollabs is a privacy-friendly Google Fonts proxy and the default. Pick Google
              directly if a typeface fails to load.
            </p>
            <div className="flex flex-col gap-2 sm:flex-row">
              <Input
                id="font-name"
                placeholder="e.g. Fraunces, Inter, JetBrains Mono"
                value={fontDraft}
                onChange={(e) => {
                  setFontDraft(e.target.value);
                  setFontNote(null);
                }}
                onKeyDown={(e) => e.key === "Enter" && void submitFont()}
              />
              <div className="flex gap-2">
                <Button onClick={() => void submitFont()} disabled={fontBusy}>
                  {fontBusy ? "Loading…" : "Apply"}
                </Button>
                <Button
                  variant="outline"
                  disabled={fontBusy}
                  onClick={() => {
                    appearance.clearFont();
                    setFontDraft("");
                    setFontNote("Back to the theme default.");
                  }}
                >
                  Default
                </Button>
              </div>
            </div>
            {appearance.settings.font && (
              <p className="text-2xl" style={{ fontFamily: `"${appearance.settings.font}", sans-serif` }}>
                {appearance.settings.font} — the quick brown fox
              </p>
            )}
            {fontNote && <p className="text-sm text-muted-foreground">{fontNote}</p>}
          </Field>

          <Field>
            <FieldLabel htmlFor="bg-url">Backdrop image or video</FieldLabel>
            {appearance.settings.backgroundKind === "video" && hasBackdrop && (
              <p className="text-sm text-muted-foreground">
                Video backdrop active — it crossfades seamlessly on loop behind the glow.
              </p>
            )}
            <div className="flex flex-col gap-2 sm:flex-row">
              <Input
                id="bg-url"
                placeholder="https://… image/video URL, or pick a file below"
                value={bgDraft}
                onChange={(e) => {
                  setBgDraft(e.target.value);
                  setBgNote(null);
                }}
                onKeyDown={(e) => e.key === "Enter" && applyBackgroundUrl()}
              />
              <div className="flex gap-2">
                <Button onClick={applyBackgroundUrl}>Set URL</Button>
                <Button
                  variant="outline"
                  onClick={() => document.getElementById("bg-upload")?.click()}
                >
                  Upload
                </Button>
                <input
                  id="bg-upload"
                  type="file"
                  accept="image/*,video/*"
                  className="sr-only"
                  disabled={bgBusy}
                  onChange={(e) => {
                    uploadBackground(e.target.files?.[0]);
                    e.target.value = "";
                  }}
                />
                {hasBackdrop && (
                  <Button variant="ghost" onClick={() => {
                    appearance.clearBackground();
                    setBgNote("Backdrop removed.");
                  }}>
                    Clear
                  </Button>
                )}
              </div>
            </div>
            <div className="flex items-center gap-3">
              <label htmlFor="bg-dim" className="text-sm text-muted-foreground">
                Dim
              </label>
              <input
                id="bg-dim"
                type="range"
                min={0}
                max={90}
                step={5}
                value={appearance.settings.backgroundDim}
                onChange={(e) => appearance.setBackgroundDim(Number(e.target.value))}
                className="w-full max-w-xs accent-primary"
              />
              <span className="font-mono text-sm tabular-nums">
                {appearance.settings.backgroundDim}%
              </span>
            </div>
            {bgNote && <p className="text-sm text-muted-foreground">{bgNote}</p>}
          </Field>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Normalization rules</CardTitle>
          <CardDescription>Regex rewrites applied at ingest, in position order.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {rules.data?.items.map((r) => (
            <div key={r.id} className="flex items-center justify-between font-mono text-xs">
              <span className="truncate">
                {r.name} · {r.field} · /{r.pattern}/ → “{r.replacement}”
              </span>
              <Button variant="ghost" size="sm" onClick={() => deleteRule(r.id)}>
                Delete
              </Button>
            </div>
          ))}
          <FieldGroup className="mt-2 grid gap-2 md:grid-cols-4">
            <Field>
              <FieldLabel htmlFor="rule-name">Name</FieldLabel>
              <Input id="rule-name" value={ruleName} onChange={(e) => setRuleName(e.target.value)} />
            </Field>
            <Field className="md:col-span-2">
              <FieldLabel htmlFor="rule-pattern">Pattern (regex)</FieldLabel>
              <Input id="rule-pattern" value={pattern} onChange={(e) => setPattern(e.target.value)} />
            </Field>
            <Field>
              <FieldLabel htmlFor="rule-replacement">Replacement</FieldLabel>
              <Input
                id="rule-replacement"
                value={replacement}
                onChange={(e) => setReplacement(e.target.value)}
              />
            </Field>
          </FieldGroup>
          <Button className="w-fit" onClick={addRule}>
            Add track rule
          </Button>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>App passwords</CardTitle>
          <CardDescription>
            For old-school scrobblers (AS 1.2 handshake) and mobile auth. Shown once, never stored.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {newSecret && (
            <p className="rounded bg-muted p-2 font-mono text-xs break-all">
              {newSecret}
            </p>
          )}
          {appPws.data?.items.map((p) => (
            <div key={p.id} className="text-sm">
              {p.label}
            </div>
          ))}
          <Field orientation="horizontal">
            <Input
              placeholder="Label, e.g. vlc"
              value={appLabel}
              onChange={(e) => setAppLabel(e.target.value)}
              aria-label="App password label"
            />
            <Button onClick={createAppPassword}>Create</Button>
          </Field>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Sessions & tokens</CardTitle>
          <CardDescription>Personal access tokens, most recent first.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-1 text-sm">
          {tokens.data?.items.map((t) => (
            <div key={t.id} className="flex items-center justify-between">
              <span className="font-mono text-xs">
                {t.label} · {t.scopes} · {t.id}…
              </span>
              <Button variant="ghost" size="sm" onClick={() => revokeToken(t.id)}>
                Revoke
              </Button>
            </div>
          ))}
        </CardContent>
      </Card>
    </div>
  );
}
