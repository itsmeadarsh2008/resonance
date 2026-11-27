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
  is_current: boolean;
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

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Operate</p>
        <h1 className="font-heading text-2xl font-bold">Admin</h1>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Accounts</CardTitle>
          <CardDescription>
            Suspend an account to revoke access, or reactivate it later. Accounts are never deleted here.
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
                <p className="text-xs text-muted-foreground">
                  {account.role}
                  {account.suspended_at == null ? " · active" : " · suspended"}
                </p>
              </div>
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
