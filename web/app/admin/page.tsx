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

export default function AdminPage() {
  const { session } = useAuth();
  const router = useRouter();
  const [provider, setProvider] = useState("tidal");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [user, setUser] = useState("");

  useEffect(() => {
    if (session === null) router.replace("/login");
  }, [session, router]);

  const providers = useApi<{ providers: { id: string; enabled: boolean; internal_only: boolean }[] }>(
    session ? "/api/v1/metadata/providers" : null,
  );
  const dlq = useApi<{ items: { id: string; destination_id: string; last_error: string }[] }>(
    session ? "/api/v1/dlq" : null,
  );

  if (!session) return null;

  async function saveProvider() {
    await api(`/api/v1/metadata/providers/${provider}`, session!.token, {
      method: "POST",
      body: JSON.stringify({
        enabled: true,
        config: { client_id: clientId || undefined, client_secret: clientSecret || undefined },
      }),
    });
    setClientId("");
    setClientSecret("");
    providers.reload();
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

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Operate</p>
        <h1 className="font-heading text-2xl font-bold">Admin</h1>
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Metadata providers</CardTitle>
          <CardDescription>Bring-your-own-key catalogs stay disabled until configured.</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2 text-sm">
          {providers.data?.providers.map((p) => (
            <div key={p.id} className="flex justify-between">
              <span className="font-mono">{p.id}</span>
              <span className="text-muted-foreground">
                {p.enabled ? "enabled" : "disabled"}
                {p.internal_only ? " · internal-only" : ""}
              </span>
            </div>
          ))}
          <FieldGroup className="mt-2 grid gap-2 md:grid-cols-4">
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
            <Field className="justify-end">
              <Button onClick={saveProvider}>Save credentials</Button>
            </Field>
          </FieldGroup>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div className="flex items-center justify-between">
            <div>
              <CardTitle>Dead-letter queue ({dlq.data?.items.length ?? 0})</CardTitle>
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
