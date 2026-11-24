"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";

import { api } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { useApi } from "@/lib/use-api";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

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
      <Card>
        <CardHeader>
          <CardTitle>Normalization rules</CardTitle>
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
          <div className="mt-2 grid gap-2 md:grid-cols-4">
            <div className="grid gap-1.5">
              <Label>Name</Label>
              <Input value={ruleName} onChange={(e) => setRuleName(e.target.value)} />
            </div>
            <div className="grid gap-1.5 md:col-span-2">
              <Label>Pattern (regex)</Label>
              <Input value={pattern} onChange={(e) => setPattern(e.target.value)} />
            </div>
            <div className="grid gap-1.5">
              <Label>Replacement</Label>
              <Input value={replacement} onChange={(e) => setReplacement(e.target.value)} />
            </div>
          </div>
          <Button className="w-fit" onClick={addRule}>
            Add track rule
          </Button>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>App passwords</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          <p className="text-sm text-muted-foreground">
            For old-school scrobblers (AS 1.2 handshake) and mobile auth. Shown once, never stored.
          </p>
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
          <div className="flex gap-2">
            <Input
              placeholder="Label, e.g. vlc"
              value={appLabel}
              onChange={(e) => setAppLabel(e.target.value)}
            />
            <Button onClick={createAppPassword}>Create</Button>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Sessions & tokens</CardTitle>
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
