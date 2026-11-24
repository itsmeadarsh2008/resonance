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

  return (
    <div className="flex flex-col gap-6">
      <div>
        <p className="text-xs font-medium uppercase tracking-widest text-muted-foreground">Customize</p>
        <h1 className="font-heading text-2xl font-bold">Settings</h1>
      </div>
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
