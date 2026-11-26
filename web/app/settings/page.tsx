"use client";

import { useRouter } from "next/navigation";
import { useEffect, useRef, useState } from "react";

import { API_BASE, api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { fileToAvatarDataUrl } from "@/lib/avatar";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { UserAvatar } from "@/components/user-avatar";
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

interface ApiKey {
  id: string;
  label: string;
  prefix: string;
  scopes: string;
  created_at: number;
  last_used_at: number | null;
}

interface MetadataProvider {
  id: string;
  enabled: boolean;
  internal_only: boolean;
}

const PROVIDER_LABELS: Record<string, string> = {
  musicbrainz: "MusicBrainz",
  tidal: "TIDAL",
  qobuz: "Qobuz",
  apple: "Apple Music",
  itunes: "iTunes",
  deezer: "Deezer",
};

const DEFAULT_PROVIDER_ORDER = ["musicbrainz", "tidal", "qobuz", "apple", "itunes", "deezer"];

export default function SettingsPage() {
  const { session, updateSession } = useAuth();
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
  const [displayDraft, setDisplayDraft] = useState("");
  const [avatarDraft, setAvatarDraft] = useState<string | null>(null);
  const [avatarError, setAvatarError] = useState<string | null>(null);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [profileNote, setProfileNote] = useState<string | null>(null);
  const [profileBusy, setProfileBusy] = useState(false);
  const [apiKeyLabel, setApiKeyLabel] = useState("");
  const [newApiKey, setNewApiKey] = useState<string | null>(null);
  const [apiKeyNote, setApiKeyNote] = useState<string | null>(null);
  const [providerOrder, setProviderOrder] = useState<MetadataProvider[]>([]);
  const [providerBusy, setProviderBusy] = useState(false);
  const [providerNote, setProviderNote] = useState<string | null>(null);
  const [providerError, setProviderError] = useState<string | null>(null);
  const avatarInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (session?.displayName != null) setDisplayDraft(session.displayName);
  }, [session?.displayName]);

  useEffect(() => {
    setAvatarDraft(session?.avatar ?? null);
  }, [session?.avatar]);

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
  const apiKeys = useApi<{ items: ApiKey[] }>(session ? `${base}/api-keys` : null);
  const metadataProviders = useApi<{ providers: MetadataProvider[] }>(
    session ? "/api/v1/metadata/providers" : null,
  );

  useEffect(() => {
    if (metadataProviders.data?.providers) {
      setProviderOrder(metadataProviders.data.providers);
    }
  }, [metadataProviders.data]);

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

  async function createApiKey() {
    if (!session || !apiKeyLabel.trim()) return;
    setApiKeyNote(null);
    try {
      const res = await api<{ key: string }>(`${base}/api-keys`, session.token, {
        method: "POST",
        body: JSON.stringify({ label: apiKeyLabel.trim(), scopes: "*" }),
      });
      setNewApiKey(res.key);
      setApiKeyLabel("");
      apiKeys.reload();
    } catch (err) {
      setApiKeyNote(err instanceof Error ? err.message : "Could not create API key.");
    }
  }

  async function revokeApiKey(id: string) {
    if (!session) return;
    setApiKeyNote(null);
    try {
      await api(`${base}/api-keys/${id}`, session.token, { method: "DELETE" });
      apiKeys.reload();
    } catch (err) {
      setApiKeyNote(err instanceof Error ? err.message : "Could not revoke API key.");
    }
  }

  async function copyApiKey() {
    if (!newApiKey) return;
    try {
      await navigator.clipboard.writeText(newApiKey);
      setApiKeyNote("Copied to clipboard.");
    } catch {
      setApiKeyNote("Copy failed — select the key manually.");
    }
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

  async function pickProfileAvatar(file: File | undefined) {
    if (!file) return;
    setAvatarBusy(true);
    setAvatarError(null);
    setProfileNote(null);
    try {
      setAvatarDraft(await fileToAvatarDataUrl(file));
    } catch (err) {
      setAvatarError(err instanceof Error ? err.message : "Could not read that image.");
    } finally {
      setAvatarBusy(false);
    }
  }

  async function saveProfile() {
    if (!session) return;
    setProfileBusy(true);
    setProfileNote(null);
    try {
      const body: { display_name: string; avatar?: string } = {
        display_name: displayDraft.trim(),
      };
      // Only send the picture when it changed (data URLs are sizeable).
      if (avatarDraft !== session.avatar) body.avatar = avatarDraft ?? "";
      const updated = await api<{ display_name: string; avatar: string | null }>(
        `/api/v1/users/${session.username}/profile`,
        session.token,
        { method: "PATCH", body: JSON.stringify(body) },
      );
      updateSession({ displayName: updated.display_name, avatar: updated.avatar });
      setProfileNote("Profile updated.");
    } catch (err) {
      setProfileNote(err instanceof Error ? err.message : "Could not update profile.");
    } finally {
      setProfileBusy(false);
    }
  }

  function moveProvider(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= providerOrder.length) return;
    const next = [...providerOrder];
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    setProviderOrder(next);
    setProviderNote(null);
    setProviderError(null);
  }

  async function saveProviderOrder(order: string[]) {
    if (!session) return;
    setProviderBusy(true);
    setProviderNote(null);
    setProviderError(null);
    try {
      await api("/api/v1/metadata/providers/priority", session.token, {
        method: "PUT",
        body: JSON.stringify({ order }),
      });
      setProviderNote("Metadata priority saved.");
      metadataProviders.reload();
    } catch (err) {
      setProviderError(err instanceof Error ? err.message : "Could not save metadata priority.");
    } finally {
      setProviderBusy(false);
    }
  }

  function resetProviderOrder() {
    const byId = new Map(providerOrder.map((p) => [p.id, p]));
    const next = DEFAULT_PROVIDER_ORDER.map(
      (id) => byId.get(id) ?? { id, enabled: false, internal_only: true },
    );
    setProviderOrder(next);
    void saveProviderOrder(next.map((p) => p.id));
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
          <CardTitle>Profile</CardTitle>
          <CardDescription>
            How you appear in the rail, on your dashboard and to friends.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          <div className="flex items-center gap-4">
            <UserAvatar
              name={displayDraft.trim() || session.username}
              avatar={avatarDraft}
              className="size-16"
              fallbackClassName="text-xl font-bold"
            />
            <div className="flex min-w-0 flex-col gap-1">
              <div className="flex flex-wrap gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={avatarBusy}
                  onClick={() => avatarInput.current?.click()}
                >
                  {avatarBusy ? "Reading…" : avatarDraft ? "Change picture" : "Add picture"}
                </Button>
                {avatarDraft && (
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setAvatarDraft(null);
                      setAvatarError(null);
                      setProfileNote(null);
                    }}
                  >
                    Remove
                  </Button>
                )}
              </div>
              <p className="text-xs text-muted-foreground">
                Optional. Cropped square and shrunk before it leaves this browser.
              </p>
              {avatarError && <p className="text-xs text-destructive">{avatarError}</p>}
            </div>
            <input
              ref={avatarInput}
              type="file"
              accept="image/*"
              className="sr-only"
              onChange={(e) => {
                pickProfileAvatar(e.target.files?.[0]);
                e.target.value = "";
              }}
            />
          </div>
          <Field>
            <FieldLabel htmlFor="profile-display-name">Display name</FieldLabel>
            <Input
              id="profile-display-name"
              value={displayDraft}
              maxLength={60}
              placeholder={session.username}
              onChange={(e) => {
                setDisplayDraft(e.target.value);
                setProfileNote(null);
              }}
            />
          </Field>
          <div className="flex flex-wrap items-center gap-3">
            <Button onClick={saveProfile} disabled={profileBusy || avatarBusy}>
              {profileBusy ? "Saving…" : "Save profile"}
            </Button>
            {profileNote && <p className="text-sm text-muted-foreground">{profileNote}</p>}
          </div>
        </CardContent>
      </Card>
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
          <CardTitle>Metadata priority</CardTitle>
          <CardDescription>
            Order in which metadata providers are queried and preferred when resolving tracks.
            Higher-ranked providers win ties.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          <div className="flex flex-col gap-1.5">
            {providerOrder.map((p, index) => (
              <div
                key={p.id}
                className="flex items-center justify-between gap-3 rounded-md border border-border px-3 py-2"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <span className="w-5 text-xs font-mono text-muted-foreground">{index + 1}.</span>
                  <span className="font-medium">{PROVIDER_LABELS[p.id] ?? p.id}</span>
                  <span className="font-mono text-xs text-muted-foreground">({p.id})</span>
                  <span className="text-xs text-muted-foreground">
                    · {p.enabled ? "enabled" : "disabled"}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={index === 0 || providerBusy}
                    onClick={() => moveProvider(index, -1)}
                    aria-label={`Move ${PROVIDER_LABELS[p.id] ?? p.id} up`}
                  >
                    Up
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={index === providerOrder.length - 1 || providerBusy}
                    onClick={() => moveProvider(index, 1)}
                    aria-label={`Move ${PROVIDER_LABELS[p.id] ?? p.id} down`}
                  >
                    Down
                  </Button>
                </div>
              </div>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              disabled={providerBusy || providerOrder.length === 0}
              onClick={() => void saveProviderOrder(providerOrder.map((p) => p.id))}
            >
              {providerBusy ? "Saving…" : "Save priority"}
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={providerBusy || providerOrder.length === 0}
              onClick={resetProviderOrder}
            >
              Reset default
            </Button>
          </div>
          {providerError && (
            <p role="alert" className="text-xs text-destructive">
              {providerError}
            </p>
          )}
          {providerNote && (
            <p role="status" className="text-xs text-muted-foreground">
              {providerNote}
            </p>
          )}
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

      <Card>
        <CardHeader>
          <CardTitle>API keys</CardTitle>
          <CardDescription>
            Per-account credentials for scripts and API clients. Send them as{" "}
            <code className="font-mono text-xs">Authorization: Bearer …</code> or{" "}
            <code className="font-mono text-xs">X-API-Key: …</code>.{" "}
            <a className="underline" href={`${API_BASE}/docs`} target="_blank" rel="noreferrer">
              Open API reference
            </a>
            .
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          {apiKeys.data?.items.length ? (
            <div className="flex flex-col gap-1">
              {apiKeys.data.items.map((k) => (
                <div key={k.id} className="flex items-center justify-between gap-3">
                  <span className="min-w-0 truncate font-mono text-xs">
                    {k.label} · {k.prefix}… · {k.scopes}
                  </span>
                  <Button variant="ghost" size="sm" onClick={() => revokeApiKey(k.id)}>
                    Revoke
                  </Button>
                </div>
              ))}
            </div>
          ) : (
            <p className="text-muted-foreground">No API keys yet.</p>
          )}
          <Field orientation="horizontal">
            <Input
              placeholder="Label, e.g. laptop"
              value={apiKeyLabel}
              onChange={(e) => setApiKeyLabel(e.target.value)}
              aria-label="API key label"
            />
            <Button onClick={createApiKey} disabled={!apiKeyLabel.trim()}>
              Create
            </Button>
          </Field>
          {newApiKey && (
            <div className="flex flex-col gap-2 rounded-md border border-border p-3">
              <p className="text-xs text-muted-foreground">
                Copy this key now — it is shown only once.
              </p>
              <div className="flex items-center gap-2">
                <code className="min-w-0 flex-1 truncate font-mono text-xs">{newApiKey}</code>
                <Button variant="outline" size="sm" onClick={copyApiKey}>
                  Copy
                </Button>
              </div>
            </div>
          )}
          {apiKeyNote && <p className="text-xs text-muted-foreground">{apiKeyNote}</p>}
        </CardContent>
      </Card>
    </div>
  );
}
