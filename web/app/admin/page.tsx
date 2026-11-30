"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { formatNumber } from "@/lib/format";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";

interface AdminAccount {
  id: string;
  username: string;
  display_name: string;
  role: string;
  created_at: number;
  suspended_at: number | null;
  approved_at: number | null;
  is_current: boolean;
  is_main_admin: boolean;
}

interface ServerSettings {
  registration_open: boolean;
  require_approval: boolean;
  max_users: number | null;
  user_count: number;
  instance_full: boolean;
}

interface Lockout {
  username: string;
  failures: number;
  locked_until: number;
  locked: boolean;
}

interface ProviderInfo {
  id: string;
  name: string;
  enabled: boolean;
  configured: boolean;
  internal_only: boolean;
  custom: boolean;
  manifest?: string;
}

const DEFAULT_CUSTOM_MANIFEST = `permissions:
  network:
    - api.example.invalid
endpoints:
  search_recording:
    request:
      method: GET
      url: "https://api.example.invalid/search?artist={{artist}}&track={{track}}&limit={{limit}}"
    map:
      items: "$.results[*]"
      fields:
        title: "$.title"
        artist: "$.artist.name"
        album: "$.album.title"
`;

export default function AdminPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [provider, setProvider] = useState("tidal");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [refreshToken, setRefreshToken] = useState("");
  const [savingProvider, setSavingProvider] = useState(false);
  const [providerMessage, setProviderMessage] = useState<string | null>(null);
  const [providerError, setProviderError] = useState<string | null>(null);
  const [providerBusyId, setProviderBusyId] = useState<string | null>(null);
  const [providerActionNote, setProviderActionNote] = useState<string | null>(null);
  const [providerActionError, setProviderActionError] = useState<string | null>(null);
  const [customId, setCustomId] = useState("");
  const [customName, setCustomName] = useState("");
  const [customManifest, setCustomManifest] = useState(DEFAULT_CUSTOM_MANIFEST);
  const [customBusy, setCustomBusy] = useState(false);
  const [customNote, setCustomNote] = useState<string | null>(null);
  const [customError, setCustomError] = useState<string | null>(null);
  const [user, setUser] = useState("");
  const [accountActionId, setAccountActionId] = useState<string | null>(null);
  const [accountError, setAccountError] = useState<string | null>(null);
  const [settingsBusy, setSettingsBusy] = useState(false);
  const [settingsNote, setSettingsNote] = useState<string | null>(null);
  const [settingsError, setSettingsError] = useState<string | null>(null);
  const [capDraft, setCapDraft] = useState("");
  const [lockoutBusy, setLockoutBusy] = useState<string | null>(null);
  const [lockoutError, setLockoutError] = useState<string | null>(null);

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const providers = useApi<{ providers: ProviderInfo[] }>(
    session ? "/api/v1/metadata/providers" : null,
  );
  const dlq = useApi<{ items: { id: string; destination_id: string; last_error: string }[] }>(
    session ? "/api/v1/dlq" : null,
  );
  const accounts = useApi<{ items: AdminAccount[] }>(
    session ? "/api/v1/admin/users" : null,
  );
  const serverSettings = useApi<ServerSettings>(session ? "/api/v1/admin/settings" : null);
  const lockouts = useApi<{ items: Lockout[] }>(session ? "/api/v1/admin/lockouts" : null);

  const mainAdmin = accounts.data?.items.find((a) => a.is_main_admin) ?? null;
  const iAmMainAdmin = mainAdmin?.username === session?.username;

  if (!session) return null;

  async function saveProvider() {
    setProviderMessage(null);
    setProviderError(null);
    if (provider.trim() === "tidal" && (!clientId.trim() || !clientSecret.trim())) {
      setProviderError("Client ID and Client secret are required for TIDAL.");
      return;
    }
    setSavingProvider(true);
    try {
      await api(`/api/v1/metadata/providers/${provider.trim()}`, session!.token, {
        method: "POST",
        body: JSON.stringify({
          enabled: true,
          config: {
            client_id: clientId.trim() || undefined,
            client_secret: clientSecret.trim() || undefined,
            refresh_token: refreshToken.trim() || undefined,
          },
        }),
      });
      setClientId("");
      setClientSecret("");
      setRefreshToken("");
      setProviderMessage(`Saved credentials for ${provider.trim()}.`);
      providers.reload();
    } catch (cause) {
      setProviderError(cause instanceof Error ? cause.message : "Could not save provider credentials.");
    } finally {
      setSavingProvider(false);
    }
  }

  async function toggleProvider(target: ProviderInfo) {
    setProviderActionNote(null);
    setProviderActionError(null);
    setProviderBusyId(target.id);
    try {
      await api(`/api/v1/metadata/providers/${encodeURIComponent(target.id)}`, session!.token, {
        method: "POST",
        body: JSON.stringify({ enabled: !target.enabled }),
      });
      setProviderActionNote(
        `${target.enabled ? "Disabled" : "Enabled"} ${target.name || target.id}.`,
      );
      providers.reload();
    } catch (cause) {
      setProviderActionError(
        cause instanceof Error ? cause.message : "Could not update the provider.",
      );
    } finally {
      setProviderBusyId(null);
    }
  }

  async function saveCustomProvider() {
    setCustomNote(null);
    setCustomError(null);
    const id = customId.trim();
    if (!id) {
      setCustomError("Provider ID is required.");
      return;
    }
    setCustomBusy(true);
    try {
      await api("/api/v1/metadata/providers", session!.token, {
        method: "POST",
        body: JSON.stringify({
          id,
          name: customName.trim() || undefined,
          manifest: customManifest,
        }),
      });
      setCustomNote(`Saved ${id}.`);
      setCustomId("");
      setCustomName("");
      setCustomManifest(DEFAULT_CUSTOM_MANIFEST);
      providers.reload();
    } catch (cause) {
      setCustomError(
        cause instanceof Error ? cause.message : "Could not save the custom provider.",
      );
    } finally {
      setCustomBusy(false);
    }
  }

  async function deleteCustomProvider(id: string) {
    setProviderActionNote(null);
    setProviderActionError(null);
    setProviderBusyId(id);
    try {
      await api(`/api/v1/metadata/providers/${encodeURIComponent(id)}`, session!.token, {
        method: "DELETE",
      });
      setProviderActionNote(`Deleted ${id}.`);
      providers.reload();
    } catch (cause) {
      setProviderActionError(
        cause instanceof Error ? cause.message : "Could not delete the provider.",
      );
    } finally {
      setProviderBusyId(null);
    }
  }

  function editCustomProvider(target: ProviderInfo) {
    setCustomId(target.id);
    setCustomName(target.name === target.id ? "" : target.name);
    setCustomManifest(target.manifest ?? DEFAULT_CUSTOM_MANIFEST);
    setCustomNote(null);
    setCustomError(null);
  }

  async function replay() {
    await api("/api/v1/dlq", session!.token, { method: "POST" });
    dlq.reload();
  }

  async function rebuild() {
    await api("/api/v1/admin/rebuild-stats", session!.token, {
      method: "POST",
      body: JSON.stringify(user ? { user } : {}),
    });
  }

  async function setSuspended(account: AdminAccount, suspended: boolean) {
    setAccountActionId(account.id);
    setAccountError(null);
    try {
      await api(`/api/v1/admin/users/${account.id}/suspension`, session!.token, {
        method: "PATCH",
        body: JSON.stringify({ suspended }),
      });
      await accounts.reload();
    } catch (cause) {
      setAccountError(cause instanceof Error ? cause.message : "Could not update account status.");
    } finally {
      setAccountActionId(null);
    }
  }

  function reloadAll() {
    accounts.reload();
    serverSettings.reload();
  }

  async function patchSettings(patch: Record<string, unknown>) {
    setSettingsBusy(true);
    setSettingsNote(null);
    setSettingsError(null);
    try {
      await api("/api/v1/admin/settings", session!.token, {
        method: "PATCH",
        body: JSON.stringify(patch),
      });
      setSettingsNote("Server controls saved.");
      serverSettings.reload();
    } catch (cause) {
      setSettingsError(cause instanceof Error ? cause.message : "Could not save server controls.");
    } finally {
      setSettingsBusy(false);
    }
  }

  function saveCap() {
    const raw = capDraft.trim();
    if (raw === "") {
      void patchSettings({ max_users: null }).then(() => setCapDraft(""));
      return;
    }
    const n = Number(raw);
    if (!Number.isInteger(n) || n < 1) {
      setSettingsError("User cap must be a whole number of at least 1 (or blank for unlimited).");
      return;
    }
    void patchSettings({ max_users: n }).then(() => setCapDraft(""));
  }

  async function setApproved(account: AdminAccount, approved: boolean) {
    setAccountActionId(account.id);
    setAccountError(null);
    try {
      await api(`/api/v1/admin/users/${account.id}/approval`, session!.token, {
        method: "PATCH",
        body: JSON.stringify({ approved }),
      });
      reloadAll();
    } catch (cause) {
      setAccountError(cause instanceof Error ? cause.message : "Could not update approval.");
    } finally {
      setAccountActionId(null);
    }
  }

  async function setRole(account: AdminAccount, role: string) {
    setAccountActionId(account.id);
    setAccountError(null);
    try {
      await api(`/api/v1/admin/users/${account.id}/role`, session!.token, {
        method: "PATCH",
        body: JSON.stringify({ role }),
      });
      accounts.reload();
    } catch (cause) {
      setAccountError(cause instanceof Error ? cause.message : "Could not update role.");
    } finally {
      setAccountActionId(null);
    }
  }

  async function deleteAccount(account: AdminAccount) {
    const label = account.approved_at == null ? "decline this signup" : `delete @${account.username}`;
    if (!window.confirm(`Are you sure you want to ${label}? This removes all of their data.`)) {
      return;
    }
    setAccountActionId(account.id);
    setAccountError(null);
    try {
      await api(`/api/v1/admin/users/${account.id}`, session!.token, { method: "DELETE" });
      reloadAll();
    } catch (cause) {
      setAccountError(cause instanceof Error ? cause.message : "Could not delete account.");
    } finally {
      setAccountActionId(null);
    }
  }

  async function revokeSessions(account: AdminAccount) {
    if (!window.confirm(`Sign @${account.username} out everywhere?`)) return;
    setAccountActionId(account.id);
    setAccountError(null);
    try {
      await api(`/api/v1/admin/users/${account.id}/sessions`, session!.token, {
        method: "DELETE",
      });
      setAccountError(null);
    } catch (cause) {
      setAccountError(cause instanceof Error ? cause.message : "Could not revoke sessions.");
    } finally {
      setAccountActionId(null);
    }
  }

  async function clearLockout(username: string) {
    setLockoutBusy(username);
    setLockoutError(null);
    try {
      await api(`/api/v1/admin/lockouts/${encodeURIComponent(username)}`, session!.token, {
        method: "DELETE",
      });
      lockouts.reload();
    } catch (cause) {
      setLockoutError(cause instanceof Error ? cause.message : "Could not clear lockout.");
    } finally {
      setLockoutBusy(null);
    }
  }

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Operate</p>
        <h1 className="font-heading text-2xl font-bold">Admin</h1>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Server controls</CardTitle>
          <CardDescription>
            Runtime signup and capacity controls. Changes apply immediately and survive
            restarts; the CLI flag only seeded the registration switch.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4 text-sm">
          {serverSettings.loading && (
            <p className="text-xs text-muted-foreground">Loading server controls…</p>
          )}
          {serverSettings.error && (
            <p className="text-xs text-muted-foreground">
              Server controls require an administrator account.
            </p>
          )}
          {serverSettings.data && (
            <>
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <p className="font-medium">Open registration</p>
                  <p className="text-xs text-muted-foreground">
                    {serverSettings.data.registration_open
                      ? "Anyone can sign up."
                      : "Signups are closed; only an admin can create accounts."}
                  </p>
                </div>
                <Button
                  size="sm"
                  variant={serverSettings.data.registration_open ? "outline" : "default"}
                  disabled={settingsBusy}
                  onClick={() =>
                    void patchSettings({
                      registration_open: !serverSettings.data!.registration_open,
                    })
                  }
                >
                  {settingsBusy
                    ? "Saving…"
                    : serverSettings.data.registration_open
                      ? "Close registration"
                      : "Open registration"}
                </Button>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <p className="font-medium">Require admin approval</p>
                  <p className="text-xs text-muted-foreground">
                    {serverSettings.data.require_approval
                      ? "New signups wait in the approval queue before they can sign in."
                      : "New signups can sign in immediately."}
                  </p>
                </div>
                <Button
                  size="sm"
                  variant={serverSettings.data.require_approval ? "outline" : "default"}
                  disabled={settingsBusy}
                  onClick={() =>
                    void patchSettings({
                      require_approval: !serverSettings.data!.require_approval,
                    })
                  }
                >
                  {settingsBusy
                    ? "Saving…"
                    : serverSettings.data.require_approval
                      ? "Turn off"
                      : "Turn on"}
                </Button>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="min-w-0">
                  <p className="font-medium">
                    Total user cap{" "}
                    <span className="text-xs font-normal text-muted-foreground">
                      · {formatNumber(serverSettings.data.user_count)} user
                      {serverSettings.data.user_count === 1 ? "" : "s"}
                      {serverSettings.data.max_users != null &&
                        ` of ${formatNumber(serverSettings.data.max_users)}`}
                    </span>
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {serverSettings.data.instance_full
                      ? "Instance is full — new signups are blocked."
                      : "Blank means unlimited."}
                  </p>
                </div>
                <div className="flex items-center gap-2">
                  <Input
                    className="w-28"
                    inputMode="numeric"
                    placeholder={
                      serverSettings.data.max_users != null
                        ? String(serverSettings.data.max_users)
                        : "Unlimited"
                    }
                    value={capDraft}
                    onChange={(e) => {
                      setCapDraft(e.target.value);
                      setSettingsError(null);
                    }}
                    onKeyDown={(e) => e.key === "Enter" && saveCap()}
                    aria-label="Total user cap"
                  />
                  <Button size="sm" variant="outline" disabled={settingsBusy} onClick={saveCap}>
                    Save
                  </Button>
                </div>
              </div>
            </>
          )}
          {settingsError && (
            <p role="alert" className="text-xs text-destructive">
              {settingsError}
            </p>
          )}
          {settingsNote && (
            <p role="status" className="text-xs text-muted-foreground">
              {settingsNote}
            </p>
          )}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>
            Pending approvals (
            {formatNumber(
              accounts.data?.items.filter((a) => a.approved_at == null).length ?? 0,
            )}
            )
          </CardTitle>
          <CardDescription>
            Signups waiting for review. Approved accounts can sign in; declined signups are
            removed.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          {(accounts.data?.items.filter((a) => a.approved_at == null) ?? []).map((account) => (
            <div
              key={account.id}
              className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-2 last:border-0"
            >
              <div className="min-w-0">
                <p className="truncate font-medium">
                  {account.display_name}{" "}
                  <span className="text-muted-foreground">@{account.username}</span>
                </p>
                <p className="text-xs text-muted-foreground">
                  signed up {new Date(account.created_at * 1000).toLocaleString()}
                </p>
              </div>
              <div className="flex shrink-0 gap-2">
                <Button
                  size="sm"
                  disabled={accountActionId === account.id}
                  onClick={() => void setApproved(account, true)}
                >
                  {accountActionId === account.id ? "Saving…" : "Approve"}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={accountActionId === account.id}
                  onClick={() => void deleteAccount(account)}
                >
                  Decline
                </Button>
              </div>
            </div>
          ))}
          {accounts.loading && <p className="text-xs text-muted-foreground">Loading…</p>}
          {accounts.data && !accounts.data.items.some((a) => a.approved_at == null) && (
            <p className="text-xs text-muted-foreground">No signups waiting.</p>
          )}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Accounts</CardTitle>
          <CardDescription>
            Suspend an account to revoke access, sign accounts out everywhere, or delete an
            account and all its data. Promoting, demoting, and deleting admins is reserved
            for the main admin
            {mainAdmin ? (
              <> (@{mainAdmin.username})</>
            ) : null}
            .
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-sm">
          {accounts.data?.items.map((account) => (
            <div
              key={account.id}
              className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-2 last:border-0"
            >
              <div className="min-w-0">
                <p className="truncate font-medium">
                  {account.display_name} <span className="text-muted-foreground">@{account.username}</span>
                  {account.is_current ? " · You" : ""}
                </p>
                <p className="flex flex-wrap items-center gap-1 text-xs text-muted-foreground">
                  <span>{account.role}</span>
                  <span>{account.suspended_at == null ? "· active" : "· suspended"}</span>
                  {account.is_main_admin && (
                    <Badge variant="outline" className="text-[11px]">
                      main admin
                    </Badge>
                  )}
                  {account.approved_at == null && (
                    <Badge variant="secondary" className="text-[11px]">
                      pending approval
                    </Badge>
                  )}
                </p>
              </div>
              <div className="flex shrink-0 flex-wrap gap-1">
                {account.approved_at == null && (
                  <Button
                    size="sm"
                    disabled={accountActionId === account.id}
                    onClick={() => void setApproved(account, true)}
                  >
                    Approve
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="outline"
                  disabled={
                    account.is_current || accountActionId === account.id || !iAmMainAdmin
                  }
                  onClick={() => void setRole(account, account.role === "admin" ? "user" : "admin")}
                  title={
                    iAmMainAdmin
                      ? (account.role === "admin" ? "Demote to user" : "Promote to admin")
                      : "Only the main admin can change roles"
                  }
                >
                  {account.role === "admin" ? "Demote" : "Make admin"}
                </Button>
                <Button
                  size="sm"
                  variant={account.suspended_at == null ? "outline" : "default"}
                  disabled={account.is_current || accountActionId === account.id}
                  onClick={() => void setSuspended(account, account.suspended_at == null)}
                >
                  {accountActionId === account.id
                    ? "Saving…"
                    : account.suspended_at == null
                      ? "Suspend"
                      : "Reactivate"}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={account.is_current || accountActionId === account.id}
                  onClick={() => void revokeSessions(account)}
                  title="Sign this account out everywhere"
                >
                  Sign out
                </Button>
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={
                    account.is_current ||
                    accountActionId === account.id ||
                    (account.role === "admin" && !iAmMainAdmin)
                  }
                  onClick={() => void deleteAccount(account)}
                  title={
                    account.role === "admin" && !iAmMainAdmin
                      ? "Only the main admin can delete admin accounts"
                      : "Delete account and all its data"
                  }
                >
                  Delete
                </Button>
              </div>
            </div>
          ))}
          {accounts.loading && <p className="text-xs text-muted-foreground">Loading accounts…</p>}
          {accounts.error && (
            <p className="text-xs text-muted-foreground">
              Account management requires an administrator account.
            </p>
          )}
          {accountError && (
            <p role="alert" className="text-xs text-destructive">
              {accountError}
            </p>
          )}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>
            Login lockouts ({formatNumber(lockouts.data?.items.length ?? 0)})
          </CardTitle>
          <CardDescription>
            Failed mobile-auth attempts freeze an account for 15 minutes after 5 failures.
            Clear a lockout if the owner is legitimate.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          {(lockouts.data?.items ?? []).map((lock) => (
            <div
              key={lock.username}
              className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-2 last:border-0"
            >
              <div className="min-w-0">
                <p className="truncate font-medium">@{lock.username}</p>
                <p className="text-xs text-muted-foreground">
                  {lock.failures} recent failure{lock.failures === 1 ? "" : "s"}
                  {lock.locked
                    ? ` · locked until ${new Date(lock.locked_until * 1000).toLocaleString()}`
                    : " · not currently locked"}
                </p>
              </div>
              <Button
                size="sm"
                variant="outline"
                disabled={lockoutBusy === lock.username}
                onClick={() => void clearLockout(lock.username)}
              >
                {lockoutBusy === lock.username ? "Clearing…" : "Clear"}
              </Button>
            </div>
          ))}
          {lockouts.loading && <p className="text-xs text-muted-foreground">Loading…</p>}
          {lockouts.data && lockouts.data.items.length === 0 && (
            <p className="text-xs text-muted-foreground">No recorded login failures.</p>
          )}
          {lockouts.error && (
            <p className="text-xs text-muted-foreground">
              Lockout visibility requires an administrator account.
            </p>
          )}
          {lockoutError && (
            <p role="alert" className="text-xs text-destructive">
              {lockoutError}
            </p>
          )}
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Metadata providers</CardTitle>
          <CardDescription>
            Enable or disable providers in the resolution chain. Custom providers are declarative
            YAML mappers; Resonance only fetches hosts listed in{" "}
            <code>permissions.network</code>.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-4 text-sm">
          <div className="flex flex-col gap-1.5">
            {providers.data?.providers.map((p) => (
              <div
                key={p.id}
                className="flex flex-wrap items-center justify-between gap-3 rounded-md border border-border px-3 py-2"
              >
                <div className="min-w-0">
                  <p className="flex flex-wrap items-center gap-2 font-medium">
                    <span>{p.name && p.name !== p.id ? p.name : p.id}</span>
                    <span className="font-mono text-xs text-muted-foreground">({p.id})</span>
                    {p.custom && <Badge variant="secondary">custom</Badge>}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {p.enabled ? "enabled" : p.configured ? "disabled" : "needs configuration"}
                    {p.internal_only ? " · internal-only" : ""}
                  </p>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-2">
                  {p.custom && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={providerBusyId !== null}
                      onClick={() => editCustomProvider(p)}
                    >
                      Edit
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant={p.enabled ? "outline" : "default"}
                    disabled={providerBusyId !== null}
                    onClick={() => void toggleProvider(p)}
                  >
                    {providerBusyId === p.id ? "Saving…" : p.enabled ? "Disable" : "Enable"}
                  </Button>
                  {p.custom && (
                    <Button
                      size="sm"
                      variant="destructive"
                      disabled={providerBusyId !== null}
                      onClick={() => void deleteCustomProvider(p.id)}
                    >
                      Delete
                    </Button>
                  )}
                </div>
              </div>
            ))}
            {providers.loading && <p className="text-xs text-muted-foreground">Loading providers…</p>}
            {providers.error && (
              <p className="text-xs text-muted-foreground">
                Provider management requires an administrator account.
              </p>
            )}
          </div>
          {providerActionError && (
            <p role="alert" className="text-xs text-destructive">
              {providerActionError}
            </p>
          )}
          {providerActionNote && (
            <p role="status" className="text-xs text-muted-foreground">
              {providerActionNote}
            </p>
          )}

          <div className="flex flex-col gap-3 rounded-md border border-border p-3">
            <div>
              <p className="font-medium">Add or update a custom provider</p>
              <p className="text-xs text-muted-foreground">
                Paste a declarative YAML manifest. Saving with an existing ID replaces its manifest.
              </p>
            </div>
            <FieldGroup className="grid gap-2 sm:grid-cols-2">
              <Field>
                <FieldLabel htmlFor="custom-provider-id">ID</FieldLabel>
                <Input
                  id="custom-provider-id"
                  value={customId}
                  onChange={(e) => setCustomId(e.target.value)}
                  placeholder="acme"
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="custom-provider-name">Name</FieldLabel>
                <Input
                  id="custom-provider-name"
                  value={customName}
                  onChange={(e) => setCustomName(e.target.value)}
                  placeholder="Acme Music"
                />
              </Field>
            </FieldGroup>
            <Field>
              <FieldLabel htmlFor="custom-provider-manifest">Manifest (YAML)</FieldLabel>
              <Textarea
                id="custom-provider-manifest"
                className="min-h-56 font-mono text-xs"
                spellCheck={false}
                value={customManifest}
                onChange={(e) => setCustomManifest(e.target.value)}
              />
            </Field>
            <div className="flex justify-end">
              <Button disabled={customBusy} onClick={() => void saveCustomProvider()}>
                {customBusy ? "Saving…" : "Save provider"}
              </Button>
            </div>
            {customError && (
              <p role="alert" className="text-xs text-destructive">
                {customError}
              </p>
            )}
            {customNote && (
              <p role="status" className="text-xs text-muted-foreground">
                {customNote}
              </p>
            )}
          </div>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>TIDAL API</CardTitle>
          <CardDescription>
            Add your TIDAL developer application credentials to enable ISRC lookups for tracks in
            listening history and recommendations. Get credentials from{" "}
            <a
              className="underline underline-offset-4"
              href="https://developer.tidal.com/"
              target="_blank"
              rel="noreferrer"
            >
              the TIDAL Developer Portal
            </a>
            .
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          <p className="text-muted-foreground">
            Set Provider ID to <code>tidal</code>, then enter the OAuth client ID, client secret,
            and refresh token. The refresh token is used for TIDAL&apos;s catalog routes.
            Credentials are stored in this instance&apos;s database; protect access to that file.
          </p>
          <FieldGroup className="mt-2 grid min-w-0 grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
            <Field>
              <FieldLabel htmlFor="provider">Provider</FieldLabel>
              <Input id="provider" value={provider} onChange={(e) => setProvider(e.target.value)} />
            </Field>
            <Field>
              <FieldLabel htmlFor="client-id">Client ID</FieldLabel>
              <Input id="client-id" value={clientId} onChange={(e) => setClientId(e.target.value)} />
            </Field>
            <Field>
              <FieldLabel htmlFor="client-secret">Client secret</FieldLabel>
              <Input
                id="client-secret"
                type="password"
                value={clientSecret}
                onChange={(e) => setClientSecret(e.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="refresh-token">Refresh token</FieldLabel>
              <Input
                id="refresh-token"
                type="password"
                value={refreshToken}
                onChange={(e) => setRefreshToken(e.target.value)}
              />
            </Field>
          </FieldGroup>
          <div className="flex flex-wrap justify-end gap-2">
            <Button disabled={savingProvider} onClick={() => void saveProvider()}>
              {savingProvider ? "Saving…" : "Save credentials"}
            </Button>
          </div>
          {providerError && (
            <p role="alert" className="text-xs text-destructive">
              {providerError}
            </p>
          )}
          {providerMessage && (
            <p role="status" className="text-xs text-muted-foreground">
              {providerMessage}
            </p>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div className="flex items-center justify-between">
            <div>
              <CardTitle>Dead-letter queue ({formatNumber(dlq.data?.items.length ?? 0)})</CardTitle>
              <CardDescription>Failed outbound deliveries, newest first.</CardDescription>
            </div>
            <Button variant="outline" size="sm" onClick={replay}>
              Replay all
            </Button>
          </div>
        </CardHeader>
        <CardContent className="flex flex-col gap-1 text-xs">
          {dlq.data?.items.map((d) => (
            <div key={d.id} className="font-mono break-all">
              {d.destination_id}: {d.last_error}
            </div>
          ))}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Rebuild aggregates</CardTitle>
        </CardHeader>
        <CardContent className="flex gap-2">
          <Input
            placeholder="username (blank = not supported, use CLI)"
            value={user}
            onChange={(e) => setUser(e.target.value)}
          />
          <Button onClick={rebuild}>Rebuild</Button>
        </CardContent>
      </Card>
    </div>
  );
}
