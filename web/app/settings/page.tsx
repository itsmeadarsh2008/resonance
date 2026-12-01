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
import {
  useAppearance,
  type Align,
  type FontProvider,
  type ServerAppearance,
} from "@/components/appearance";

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

interface LoginSession {
  id: string;
  client: string;
  created_at: number;
  current: boolean;
}

interface MetadataProvider {
  id: string;
  name?: string;
  enabled: boolean;
  configured?: boolean;
  internal_only: boolean;
  custom?: boolean;
}

type Visibility = "public" | "followers" | "friends" | "private";
type DeletionCategory =
  | "listening"
  | "social"
  | "credentials"
  | "integrations"
  | "entire_account";

const DELETION_OPTIONS: { id: DeletionCategory; label: string; detail: string }[] = [
  { id: "listening", label: "Listening history", detail: "Listens, loved tracks, and listening aggregates." },
  { id: "social", label: "Social data", detail: "Follows, blocks, and notifications." },
  { id: "credentials", label: "Credentials", detail: "Sessions, tokens, API keys, and app passwords. You will be signed out." },
  { id: "integrations", label: "Integrations", detail: "Import jobs, export destinations, and OAuth clients." },
  { id: "entire_account", label: "Entire account", detail: "Permanently remove your account and all associated data." },
];

const PROVIDER_LABELS: Record<string, string> = {
  musicbrainz: "MusicBrainz",
  tidal: "TIDAL",
  itunes: "iTunes",
  deezer: "Deezer",
  reccobeats: "ReccoBeats",
};

const DEFAULT_PROVIDER_ORDER = ["musicbrainz", "tidal", "itunes", "deezer", "reccobeats"];

export default function SettingsPage() {
  const { session, updateSession, logout } = useAuth();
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
  const [usernameDraft, setUsernameDraft] = useState("");
  const [privacyProfile, setPrivacyProfile] = useState<Visibility>("public");
  const [privacyHistory, setPrivacyHistory] = useState<Visibility>("public");
  const [privacyNowPlaying, setPrivacyNowPlaying] = useState<Visibility>("public");
  const [avatarDraft, setAvatarDraft] = useState<string | null>(null);
  const [avatarError, setAvatarError] = useState<string | null>(null);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [profileNote, setProfileNote] = useState<string | null>(null);
  const [profileBusy, setProfileBusy] = useState(false);
  const [apiKeyLabel, setApiKeyLabel] = useState("");
  const [newApiKey, setNewApiKey] = useState<string | null>(null);
  const [apiKeyNote, setApiKeyNote] = useState<string | null>(null);
  const [tokenNote, setTokenNote] = useState<string | null>(null);
  const [sessionNote, setSessionNote] = useState<string | null>(null);
  const [providerOrder, setProviderOrder] = useState<MetadataProvider[]>([]);
  const [providerBusy, setProviderBusy] = useState(false);
  const [providerNote, setProviderNote] = useState<string | null>(null);
  const [providerError, setProviderError] = useState<string | null>(null);
  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirmNewPassword, setConfirmNewPassword] = useState("");
  const [passwordBusy, setPasswordBusy] = useState(false);
  const [passwordNote, setPasswordNote] = useState<string | null>(null);
  const [deletionCategories, setDeletionCategories] = useState<DeletionCategory[]>([]);
  const [deletionPassword, setDeletionPassword] = useState("");
  const [deletionConfirmation, setDeletionConfirmation] = useState("");
  const [deletionBusy, setDeletionBusy] = useState(false);
  const [deletionNote, setDeletionNote] = useState<string | null>(null);
  const avatarInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (session?.displayName != null) setDisplayDraft(session.displayName);
  }, [session?.displayName]);

  useEffect(() => {
    setAvatarDraft(session?.avatar ?? null);
  }, [session?.avatar]);

  // Pull server-persisted customization (font + URL backdrop + layout) once
  // per sign-in and merge it into the local appearance. Video uploads stay
  // local and are never overwritten by a server URL.
  const appearanceImportedFor = useRef<string | null>(null);
  useEffect(() => {
    if (!session) return;
    if (appearanceImportedFor.current === session.username) return;
    appearanceImportedFor.current = session.username;
    let live = true;
    api<ServerAppearance>(`/api/v1/users/${session.username}/appearance`, session.token)
      .then((server) => {
        if (!live) return;
        appearance.importServerAppearance(server);
        if (server.font) setFontDraft(server.font);
      })
      .catch(() => {
        /* first run or offline: keep local appearance */
      });
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session?.username]);

  useEffect(() => {
    setFontDraft((draft) => (draft === "" ? appearance.settings.font : draft));
  }, [appearance.settings.font]);

  async function persistAppearance(patch: Partial<Record<string, string | number>>) {
    if (!session) return;
    try {
      await api(`/api/v1/users/${session.username}/appearance`, session.token, {
        method: "PATCH",
        body: JSON.stringify(patch),
      });
    } catch {
      /* local appearance already updated; server sync is best-effort */
    }
  }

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
  const sessions = useApi<{ items: LoginSession[] }>(
    session ? `${base}/sessions` : null,
  );
  const apiKeys = useApi<{ items: ApiKey[] }>(session ? `${base}/api-keys` : null);
  const profile = useApi<{
    username: string;
    privacy_profile: Visibility;
    privacy_history: Visibility;
    privacy_nowplaying: Visibility;
  }>(session ? `${base}/profile` : null);
  const metadataProviders = useApi<{ providers: MetadataProvider[] }>(
    session ? "/api/v1/metadata/providers" : null,
  );

  useEffect(() => {
    if (metadataProviders.data?.providers) {
      setProviderOrder(metadataProviders.data.providers);
    }
  }, [metadataProviders.data]);

  useEffect(() => {
    if (!profile.data) return;
    setUsernameDraft(profile.data.username);
    setPrivacyProfile(profile.data.privacy_profile);
    setPrivacyHistory(profile.data.privacy_history);
    setPrivacyNowPlaying(profile.data.privacy_nowplaying);
  }, [profile.data]);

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

  async function revokeSession(id: string) {
    if (!session) return;
    setSessionNote(null);
    try {
      const result = await api<{ current: boolean }>(
        `${base}/sessions/${id}`,
        session.token,
        { method: "DELETE" },
      );
      if (result.current) {
        logout();
        router.replace("/login");
        return;
      }
      sessions.reload();
    } catch (error) {
      setSessionNote(error instanceof Error ? error.message : "Could not revoke session.");
    }
  }

  async function revokeLegacyLoginTokens() {
    if (!session) return;
    const count = tokens.data?.items.filter((token) => token.label === "login").length ?? 0;
    if (count === 0 || !window.confirm(
      `Revoke ${count} legacy login token${count === 1 ? "" : "s"}?`,
    )) {
      return;
    }
    setTokenNote(null);
    try {
      const result = await api<{ revoked: number; current: boolean }>(
        `${base}/tokens`,
        session.token,
        { method: "DELETE" },
      );
      if (result.current) {
        logout();
        router.replace("/login");
        return;
      }
      setTokenNote(`${result.revoked} legacy login token${result.revoked === 1 ? "" : "s"} revoked.`);
      tokens.reload();
    } catch (error) {
      setTokenNote(error instanceof Error ? error.message : "Could not revoke legacy login tokens.");
    }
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
      if (!err) {
        setFontNote(`“${fontDraft.trim()}” applied to the whole app.`);
        await persistAppearance({
          font: fontDraft.trim(),
          font_provider: appearance.settings.fontProvider,
        });
      } else {
        setFontNote(err);
      }
    } finally {
      setFontBusy(false);
    }
  }

  async function switchFontProvider(p: FontProvider) {
    if (fontBusy || p === appearance.settings.fontProvider) return;
    if (!appearance.settings.font) {
      appearance.setFontProvider(p);
      await persistAppearance({ font_provider: p });
      return;
    }
    setFontBusy(true);
    setFontNote("Reloading typeface from the new source…");
    try {
      // Re-validate through the new host; the old setup stays on failure.
      const err = await appearance.applyFontName(appearance.settings.font, p);
      if (!err) {
        setFontNote(`“${appearance.settings.font}” now loads from ${p === "coollabs" ? "the Coollabs proxy" : "Google Fonts"}.`);
        await persistAppearance({
          font: appearance.settings.font,
          font_provider: p,
        });
      } else {
        setFontNote(err);
      }
    } finally {
      setFontBusy(false);
    }
  }

  async function clearFontChoice() {
    appearance.clearFont();
    setFontDraft("");
    setFontNote("Back to the theme default.");
    await persistAppearance({ font: "" });
  }

  function applyBackgroundUrl() {
    const raw = bgDraft;
    const err = appearance.setBackgroundUrl(raw);
    if (err) {
      setBgNote(err);
      return;
    }
    setBgNote("Backdrop updated.");
    setBgDraft("");
    // URL backdrops persist to the account; uploads stay in this browser.
    const clean = raw.trim();
    const noQuery = clean.split(/[?#]/)[0].toLowerCase();
    const kind =
      /\.(mp4|webm|ogv|ogg|mov|m4v)$/.test(noQuery) || /^data:video\//i.test(clean)
        ? "video"
        : "image";
    void persistAppearance({ background_url: clean, background_kind: kind });
  }

  async function uploadBackground(file: File | undefined) {
    if (!file || bgBusy) return;
    const isVideo = file.type.startsWith("video/");
    setBgBusy(true);
    setBgNote(
      isVideo ? "Storing video…" : "Resizing photo to fit browser storage…",
    );
    try {
      const { dataUrl, error } = await appearance.setBackgroundFile(file);
      if (error) {
        setBgNote(error);
        return;
      }
      if (isVideo) {
        // Video uploads live in this browser's IndexedDB and are never
        // sent to the database.
        setBgNote("Video backdrop updated — kept in this browser only.");
      } else if (dataUrl) {
        // Uploaded photos sync to the account like URL backdrops; only
        // videos stay local.
        await persistAppearance({ background_url: dataUrl, background_kind: "image" });
        setBgNote("Backdrop updated and saved to your account.");
      } else {
        setBgNote("Backdrop updated.");
      }
    } finally {
      setBgBusy(false);
    }
  }

  async function clearBackdrop() {
    appearance.clearBackground();
    setBgNote("Backdrop removed.");
    await persistAppearance({ background_url: "" });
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
      const body: {
        username: string;
        display_name: string;
        privacy_profile: Visibility;
        privacy_history: Visibility;
        privacy_nowplaying: Visibility;
        avatar?: string;
      } = {
        username: usernameDraft.trim(),
        display_name: displayDraft.trim(),
        privacy_profile: privacyProfile,
        privacy_history: privacyHistory,
        privacy_nowplaying: privacyNowPlaying,
      };
      // Only send the picture when it changed (data URLs are sizeable).
      if (avatarDraft !== session.avatar) body.avatar = avatarDraft ?? "";
      const updated = await api<{
        username: string;
        display_name: string;
        avatar: string | null;
      }>(
        `/api/v1/users/${session.username}/profile`,
        session.token,
        { method: "PATCH", body: JSON.stringify(body) },
      );
      updateSession({
        username: updated.username,
        displayName: updated.display_name,
        avatar: updated.avatar,
      });
      setProfileNote("Profile updated.");
    } catch (err) {
      setProfileNote(err instanceof Error ? err.message : "Could not update profile.");
    } finally {
      setProfileBusy(false);
    }
  }

  async function changePassword() {
    if (!session) return;
    setPasswordNote(null);
    if (newPassword !== confirmNewPassword) {
      setPasswordNote("The new passwords do not match.");
      return;
    }
    setPasswordBusy(true);
    try {
      await api(`${base}/password`, session.token, {
        method: "PATCH",
        body: JSON.stringify({
          current_password: currentPassword,
          new_password: newPassword,
        }),
      });
      logout();
      router.replace("/login");
    } catch (error) {
      setPasswordNote(error instanceof Error ? error.message : "Could not change password.");
    } finally {
      setPasswordBusy(false);
    }
  }

  function toggleDeletionCategory(category: DeletionCategory) {
    setDeletionNote(null);
    setDeletionCategories((current) => {
      if (category === "entire_account") {
        return current.includes(category) ? [] : [category];
      }
      const withoutAccount = current.filter((value) => value !== "entire_account");
      return withoutAccount.includes(category)
        ? withoutAccount.filter((value) => value !== category)
        : [...withoutAccount, category];
    });
  }

  async function deleteSelectedData() {
    if (!session || deletionCategories.length === 0) return;
    setDeletionBusy(true);
    setDeletionNote(null);
    try {
      const result = await api<{ account_deleted: boolean }>(
        `${base}/data/deletion`,
        session.token,
        {
          method: "POST",
          body: JSON.stringify({
            categories: deletionCategories,
            current_password: deletionPassword,
            confirm_username: deletionCategories.includes("entire_account")
              ? deletionConfirmation
              : undefined,
            confirmation: deletionCategories.includes("entire_account")
              ? undefined
              : deletionConfirmation,
          }),
        },
      );
      if (result.account_deleted || deletionCategories.includes("credentials")) {
        logout();
        router.replace("/login");
        return;
      }
      setDeletionPassword("");
      setDeletionConfirmation("");
      setDeletionCategories([]);
      setDeletionNote("Selected data deleted.");
    } catch (error) {
      setDeletionNote(
        error instanceof Error ? error.message : "Could not delete the selected data.",
      );
    } finally {
      setDeletionBusy(false);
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

  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);

  function reorderProvider(from: number, to: number) {
    if (from === to || from < 0 || to < 0) return;
    if (from >= providerOrder.length || to >= providerOrder.length) return;
    const next = [...providerOrder];
    const [item] = next.splice(from, 1);
    next.splice(to, 0, item);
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

  async function toggleProvider(target: MetadataProvider) {
    if (!session) return;
    setProviderBusy(true);
    setProviderNote(null);
    setProviderError(null);
    try {
      await api(`/api/v1/metadata/providers/${encodeURIComponent(target.id)}`, session.token, {
        method: "POST",
        body: JSON.stringify({ enabled: !target.enabled }),
      });
      setProviderNote(
        `${target.enabled ? "Disabled" : "Enabled"} ${
          PROVIDER_LABELS[target.id] ?? target.name ?? target.id
        }.`,
      );
      metadataProviders.reload();
    } catch (err) {
      setProviderError(err instanceof Error ? err.message : "Could not update the provider.");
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
          <CardTitle>Profile & visibility</CardTitle>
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
            <FieldLabel htmlFor="profile-username">Username</FieldLabel>
            <Input
              id="profile-username"
              value={usernameDraft}
              maxLength={32}
              onChange={(e) => {
                setUsernameDraft(e.target.value);
                setProfileNote(null);
              }}
            />
          </Field>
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
          <div className="grid gap-3 md:grid-cols-3">
            {([
              ["Profile visibility", privacyProfile, setPrivacyProfile],
              ["Listening history visibility", privacyHistory, setPrivacyHistory],
              ["Now playing visibility", privacyNowPlaying, setPrivacyNowPlaying],
            ] as const).map(([label, value, setValue], index) => (
              <Field key={label}>
                <FieldLabel htmlFor={`privacy-${index}`}>{label}</FieldLabel>
                <select
                  id={`privacy-${index}`}
                  value={value}
                  onChange={(event) => {
                    setValue(event.target.value as Visibility);
                    setProfileNote(null);
                  }}
                  className="h-9 rounded-md border border-input bg-background px-3 text-sm"
                >
                  <option value="public">Everyone</option>
                  <option value="followers">Followers</option>
                  <option value="friends">Friends (mutual follows)</option>
                  <option value="private">Only me</option>
                </select>
              </Field>
            ))}
          </div>
          <p className="text-xs text-muted-foreground">
            Public profiles and listening history are visible to anyone with the link —
            including chat embeds — without signing in. Anything else needs an account.
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <Button
              onClick={saveProfile}
              disabled={profileBusy || avatarBusy || !profile.data}
            >
              {profileBusy ? "Saving…" : "Save profile"}
            </Button>
            {profileNote && <p className="text-sm text-muted-foreground">{profileNote}</p>}
            {profile.error && (
              <p role="alert" className="text-sm text-destructive">
                Could not load profile settings: {profile.error}
              </p>
            )}
          </div>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Appearance</CardTitle>
          <CardDescription>
            Layout, typeface and backdrop. Typeface and URL backdrops sync to your
            account; video uploads stay in this browser only.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-6">
          <Field>
            <FieldLabel id="align-label">Content position on large screens</FieldLabel>
            <ToggleGroup
              value={[appearance.settings.align]}
              onValueChange={(v) => {
                if (v[0]) {
                  appearance.setAlign(v[0] as Align);
                  void persistAppearance({ align: v[0] });
                }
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
                  onClick={() => void clearFontChoice()}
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
                  <Button variant="ghost" onClick={() => void clearBackdrop()}>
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
                onChange={(e) => {
                  const v = Number(e.target.value);
                  appearance.setBackgroundDim(v);
                  void persistAppearance({ background_dim: v });
                }}
                className="w-full max-w-xs accent-primary"
              />
              <span className="font-mono text-sm tabular-nums">
                {appearance.settings.backgroundDim}%
              </span>
            </div>
            <div className="flex flex-col gap-2">
              <label htmlFor="card-transparency" className="text-sm font-medium">
                Card transparency
              </label>
              <p className="text-sm text-muted-foreground">
                Adjust card surfaces across the app. Text stays opaque; 0% keeps the current glass
                surface and higher values let more of the backdrop through.
              </p>
              <div className="flex items-center gap-3">
                <input
                  id="card-transparency"
                  type="range"
                  min={0}
                  max={80}
                  step={5}
                  value={appearance.settings.cardTransparency}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    appearance.setCardTransparency(v);
                    void persistAppearance({ card_transparency: v });
                  }}
                  className="w-full max-w-xs accent-primary"
                />
                <span className="font-mono text-sm tabular-nums">
                  {appearance.settings.cardTransparency}%
                </span>
              </div>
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
            Enable or disable providers, then drag to order the ones in use (or use
            Up / Down). Higher-ranked providers win ties when resolving tracks.
            Press Save priority to persist the order.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          <div className="flex flex-col gap-1.5">
            {providerOrder.map((p, index) => (
              <div
                key={p.id}
                draggable={!providerBusy}
                onDragStart={(e) => {
                  setDragIndex(index);
                  setDropIndex(null);
                  e.dataTransfer.effectAllowed = "move";
                  e.dataTransfer.setData("text/plain", p.id);
                }}
                onDragOver={(e) => {
                  e.preventDefault();
                  e.dataTransfer.dropEffect = "move";
                  if (dropIndex !== index) setDropIndex(index);
                }}
                onDragLeave={() => {
                  if (dropIndex === index) setDropIndex(null);
                }}
                onDrop={(e) => {
                  e.preventDefault();
                  if (dragIndex !== null) reorderProvider(dragIndex, index);
                  setDragIndex(null);
                  setDropIndex(null);
                }}
                onDragEnd={() => {
                  setDragIndex(null);
                  setDropIndex(null);
                }}
                aria-grabbed={dragIndex === index}
                className={`flex items-center justify-between gap-3 rounded-md border border-border px-3 py-2 ${
                  dropIndex === index && dragIndex !== null && dragIndex !== index
                    ? "border-primary ring-1 ring-primary"
                    : ""
                } ${dragIndex === index ? "opacity-60" : ""}`}
              >
                <div className="flex min-w-0 items-center gap-2">
                  <span
                    className="cursor-grab touch-none select-none text-muted-foreground"
                    title="Drag to reorder"
                    aria-hidden="true"
                  >
                    ⠿
                  </span>
                  <span className="w-5 text-xs font-mono text-muted-foreground">{index + 1}.</span>
                  <span className="font-medium">{PROVIDER_LABELS[p.id] ?? p.name ?? p.id}</span>
                  <span className="font-mono text-xs text-muted-foreground">({p.id})</span>
                  <span className="text-xs text-muted-foreground">
                    · {p.enabled ? "enabled" : "disabled"}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    type="button"
                    variant={p.enabled ? "outline" : "default"}
                    size="sm"
                    disabled={providerBusy}
                    onClick={() => void toggleProvider(p)}
                  >
                    {p.enabled ? "Disable" : "Enable"}
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={index === 0 || providerBusy}
                    onClick={() => moveProvider(index, -1)}
                    aria-label={`Move ${PROVIDER_LABELS[p.id] ?? p.name ?? p.id} up`}
                  >
                    Up
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={index === providerOrder.length - 1 || providerBusy}
                    onClick={() => moveProvider(index, 1)}
                    aria-label={`Move ${PROVIDER_LABELS[p.id] ?? p.name ?? p.id} down`}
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
          <CardTitle>Sessions</CardTitle>
          <CardDescription>
            Each sign-in creates a revocable session. Revoke sessions you no longer use.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          {sessions.loading ? (
            <p className="text-muted-foreground">Loading sessions…</p>
          ) : sessions.error ? (
            <p role="alert" className="text-xs text-destructive">
              Could not load sessions: {sessions.error}
            </p>
          ) : sessions.data?.items.length ? (
            sessions.data.items.map((item) => (
              <div key={item.id} className="flex items-center justify-between gap-3">
                <span className="min-w-0 truncate">
                  {item.client} · {new Date(item.created_at * 1000).toLocaleString()} · {item.id}…
                  {item.current ? " · This device" : ""}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Revoke ${item.client} session ${item.id}`}
                  onClick={() => void revokeSession(item.id)}
                >
                  Revoke
                </Button>
              </div>
            ))
          ) : (
            <p className="text-muted-foreground">No active sessions.</p>
          )}
          {sessionNote && (
            <p role="alert" className="text-xs text-destructive">
              {sessionNote}
            </p>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Personal access tokens</CardTitle>
          <CardDescription>
            API tokens stay active until revoked. New sign-ins use revocable sessions instead.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          {tokens.loading ? (
            <p className="text-muted-foreground">Loading tokens…</p>
          ) : tokens.error ? (
            <p role="alert" className="text-xs text-destructive">
              Could not load tokens: {tokens.error}
            </p>
          ) : tokens.data?.items.length ? (
            tokens.data.items.map((token) => (
              <div key={token.id} className="flex items-center justify-between gap-3">
                <span className="min-w-0 truncate font-mono text-xs">
                  {token.label} · {token.scopes} · {token.id}…
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-label={`Revoke token ${token.id}`}
                  onClick={() => void revokeToken(token.id)}
                >
                  Revoke
                </Button>
              </div>
            ))
          ) : (
            <p className="text-muted-foreground">No personal access tokens.</p>
          )}
          {(tokens.data?.items.some((token) => token.label === "login") ?? false) && (
            <div className="mt-2 border-t border-border pt-3">
              <p className="mb-2 text-xs text-muted-foreground">
                These are permanent tokens left by older sign-ins. Cleanup signs out this
                browser only if its current token is one of them.
              </p>
              <Button
                variant="destructive"
                size="sm"
                onClick={() => void revokeLegacyLoginTokens()}
              >
                Revoke old login tokens
              </Button>
            </div>
          )}
          {tokenNote && (
            <p role="status" className="text-xs text-muted-foreground">
              {tokenNote}
            </p>
          )}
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

      <Card>
        <CardHeader>
          <CardTitle>Change password</CardTitle>
          <CardDescription>
            Changing your password revokes existing sessions and access tokens, including this one.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3">
          <Field>
            <FieldLabel htmlFor="current-password">Current password</FieldLabel>
            <Input
              id="current-password"
              type="password"
              autoComplete="current-password"
              value={currentPassword}
              onChange={(event) => setCurrentPassword(event.target.value)}
            />
          </Field>
          <FieldGroup className="grid gap-3 md:grid-cols-2">
            <Field>
              <FieldLabel htmlFor="new-password">New password</FieldLabel>
              <Input
                id="new-password"
                type="password"
                autoComplete="new-password"
                minLength={8}
                value={newPassword}
                onChange={(event) => setNewPassword(event.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="confirm-new-password">Confirm new password</FieldLabel>
              <Input
                id="confirm-new-password"
                type="password"
                autoComplete="new-password"
                value={confirmNewPassword}
                onChange={(event) => setConfirmNewPassword(event.target.value)}
              />
            </Field>
          </FieldGroup>
          <div className="flex flex-wrap items-center gap-3">
            <Button
              onClick={() => void changePassword()}
              disabled={
                passwordBusy ||
                !currentPassword ||
                newPassword.length < 8 ||
                newPassword !== confirmNewPassword
              }
            >
              {passwordBusy ? "Changing…" : "Change password"}
            </Button>
            {passwordNote && (
              <p role="status" className="text-sm text-muted-foreground">
                {passwordNote}
              </p>
            )}
          </div>
        </CardContent>
      </Card>

      <Card className="border-destructive/50">
        <CardHeader>
          <CardTitle>Delete account data</CardTitle>
          <CardDescription>
            Deletions are permanent. Select the data to remove and verify with your password.
            Removing credentials signs you out; deleting the entire account requires typing your username.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          <div className="flex flex-col gap-3">
            {DELETION_OPTIONS.map((option) => (
              <label key={option.id} className="flex gap-3 text-sm">
                <input
                  type="checkbox"
                  checked={deletionCategories.includes(option.id)}
                  onChange={() => toggleDeletionCategory(option.id)}
                  className="mt-1 accent-destructive"
                />
                <span>
                  <span className="font-medium">{option.label}</span>
                  <span className="block text-xs text-muted-foreground">{option.detail}</span>
                </span>
              </label>
            ))}
          </div>
          <Field>
            <FieldLabel htmlFor="deletion-current-password">Current password</FieldLabel>
            <Input
              id="deletion-current-password"
              type="password"
              autoComplete="current-password"
              value={deletionPassword}
              onChange={(event) => setDeletionPassword(event.target.value)}
            />
          </Field>
          {deletionCategories.length > 0 && (
            <Field>
              <FieldLabel htmlFor="deletion-confirmation">
                {deletionCategories.includes("entire_account")
                  ? `Type ${session.username} to confirm`
                  : "Type DELETE to confirm"}
              </FieldLabel>
              <Input
                id="deletion-confirmation"
                value={deletionConfirmation}
                onChange={(event) => setDeletionConfirmation(event.target.value)}
                autoComplete="off"
              />
            </Field>
          )}
          <div className="flex flex-wrap items-center gap-3">
            <Button
              variant="destructive"
              disabled={
                deletionBusy ||
                !deletionPassword ||
                deletionCategories.length === 0 ||
                (deletionCategories.includes("entire_account")
                  ? deletionConfirmation !== session.username
                  : deletionConfirmation !== "DELETE")
              }
              onClick={() => void deleteSelectedData()}
            >
              {deletionBusy ? "Deleting…" : "Delete selected data"}
            </Button>
            {deletionNote && (
              <p role="status" className="text-sm text-muted-foreground">
                {deletionNote}
              </p>
            )}
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
