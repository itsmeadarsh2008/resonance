"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect, useRef, useState } from "react";

import { endpoints, type SetupInfo } from "@/lib/api";
import { useAuth } from "@/lib/auth";
import { fileToAvatarDataUrl } from "@/lib/avatar";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { UserAvatar } from "@/components/user-avatar";

const USERNAME_RE = /^[A-Za-z0-9._-]{1,32}$/;

export default function RegisterPage() {
  const { register } = useAuth();
  const router = useRouter();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [avatar, setAvatar] = useState<string | null>(null);
  const [genres, setGenres] = useState("");
  const [artists, setArtists] = useState("");
  const [avatarError, setAvatarError] = useState<string | null>(null);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [setup, setSetup] = useState<SetupInfo | null>(null);
  const [pendingName, setPendingName] = useState<string | null>(null);
  const avatarInput = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    let cancelled = false;
    endpoints
      .setup()
      .then((res) => (res.ok ? (res.json() as Promise<SetupInfo>) : null))
      .then((data) => {
        if (!cancelled) setSetup(data);
      })
      .catch(() => {
        /* the form still works; the server reports errors on submit */
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const cleanUsername = username.trim();
  const usernameInvalid = username.length > 0 && !USERNAME_RE.test(cleanUsername);
  const tooShort = password.length > 0 && password.length < 8;
  const mismatch = confirm.length > 0 && password !== confirm;
  const genreSeeds = [...new Set(genres.split(",").map((v) => v.trim().toLowerCase()).filter(Boolean))];
  const artistSeeds = [...new Set(artists.split(",").map((v) => v.trim()).filter(Boolean))];
  const closed = setup?.registration_open === false;
  const full = setup?.instance_full === true;
  const needsApproval = !setup?.first_user && setup?.require_approval === true;
  const canSubmit =
    !busy &&
    !avatarBusy &&
    !closed &&
    !full &&
    USERNAME_RE.test(cleanUsername) &&
    password.length >= 8 &&
    password === confirm &&
    genreSeeds.length >= 2 &&
    genreSeeds.length <= 5 &&
    artistSeeds.length <= 3;

  async function pickAvatar(file: File | undefined) {
    if (!file) return;
    setAvatarBusy(true);
    setAvatarError(null);
    try {
      setAvatar(await fileToAvatarDataUrl(file));
    } catch (err) {
      setAvatarError(err instanceof Error ? err.message : "Could not read that image.");
    } finally {
      setAvatarBusy(false);
    }
  }

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!canSubmit) return;
    setBusy(true);
    setError(null);
    try {
      const result = await register(cleanUsername, password, {
        displayName: displayName.trim() || undefined,
        avatar,
        recommendationSeeds: { genres: genreSeeds, artists: artistSeeds },
      });
      if (result.approved) {
        router.replace("/dashboard");
      } else {
        setPendingName(cleanUsername);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "registration failed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="mx-auto w-full max-w-sm px-3 py-8 sm:px-4 sm:py-16">
      <Card>
        <CardHeader>
          <CardTitle>Create your account</CardTitle>
          <CardDescription>
            {setup?.first_user
              ? "This instance is new — the first account becomes the admin."
              : needsApproval
                ? "Sign up to start scrobbling on this instance. An admin approves new accounts before they can sign in."
                : "Sign up to start scrobbling on this instance."}
          </CardDescription>
        </CardHeader>
        <CardContent>
          {pendingName ? (
            <p className="text-sm text-muted-foreground">
              Your account @{pendingName} is waiting for an admin to approve it. You will be
              able to sign in once it is approved.
            </p>
          ) : closed ? (
            <p className="text-sm text-muted-foreground">
              Registration is closed on this instance. Ask the admin for an account.
            </p>
          ) : full ? (
            <p className="text-sm text-muted-foreground">
              This instance has reached its user limit. Ask the admin for an account.
            </p>
          ) : (
            <form onSubmit={submit}>
              <FieldGroup>
                <Field data-invalid={usernameInvalid || undefined}>
                  <FieldLabel htmlFor="username">Username</FieldLabel>
                  <Input
                    id="username"
                    autoComplete="username"
                    autoFocus
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                    required
                    aria-invalid={usernameInvalid}
                  />
                  {usernameInvalid ? (
                    <FieldError>
                      Use 1–32 letters, numbers, dots, dashes or underscores.
                    </FieldError>
                  ) : (
                    <FieldDescription>This is your @handle and login name.</FieldDescription>
                  )}
                </Field>

                <Field>
                  <FieldLabel htmlFor="genres">Genres you enjoy</FieldLabel>
                  <Input
                    id="genres"
                    value={genres}
                    onChange={(e) => setGenres(e.target.value)}
                    placeholder="shoegaze, ambient, indie rock"
                    aria-describedby="genres-hint"
                    required
                  />
                  <FieldDescription id="genres-hint">
                    Enter 2–5 genres, separated by commas. This seeds your first recommendations.
                  </FieldDescription>
                </Field>

                <Field>
                  <FieldLabel htmlFor="artists">
                    Favorite artists <span className="text-muted-foreground">(optional, up to 3)</span>
                  </FieldLabel>
                  <Input
                    id="artists"
                    value={artists}
                    onChange={(e) => setArtists(e.target.value)}
                    placeholder="Slowdive, Four Tet"
                  />
                  {artistSeeds.length > 3 && <FieldError>Enter no more than 3 artists.</FieldError>}
                </Field>

                <Field>
                  <FieldLabel htmlFor="display-name">
                    Display name <span className="text-muted-foreground">(optional)</span>
                  </FieldLabel>
                  <Input
                    id="display-name"
                    autoComplete="name"
                    value={displayName}
                    onChange={(e) => setDisplayName(e.target.value)}
                    maxLength={60}
                    placeholder={cleanUsername || "How your name appears"}
                  />
                </Field>

                <Field>
                  <FieldLabel>
                    Profile picture <span className="text-muted-foreground">(optional)</span>
                  </FieldLabel>
                  <div className="flex items-center gap-3">
                    <UserAvatar
                      name={displayName || cleanUsername || "?"}
                      avatar={avatar}
                      className="size-14"
                      fallbackClassName="text-base"
                    />
                    <div className="flex min-w-0 flex-col gap-1">
                      <div className="flex flex-wrap gap-2">
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={avatarBusy}
                          onClick={() => avatarInput.current?.click()}
                        >
                          {avatarBusy
                            ? "Reading…"
                            : avatar
                              ? "Change picture"
                              : "Add picture"}
                        </Button>
                        {avatar && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            onClick={() => {
                              setAvatar(null);
                              setAvatarError(null);
                            }}
                          >
                            Remove
                          </Button>
                        )}
                      </div>
                      <p className="text-xs text-muted-foreground">
                        Cropped square and shrunk automatically.
                      </p>
                      {avatarError && <p className="text-xs text-destructive">{avatarError}</p>}
                    </div>
                  </div>
                  <input
                    ref={avatarInput}
                    type="file"
                    accept="image/*"
                    className="sr-only"
                    onChange={(e) => {
                      pickAvatar(e.target.files?.[0]);
                      e.target.value = "";
                    }}
                  />
                </Field>

                <Field data-invalid={tooShort || undefined}>
                  <FieldLabel htmlFor="password">Password</FieldLabel>
                  <Input
                    id="password"
                    type="password"
                    autoComplete="new-password"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    required
                    minLength={8}
                    aria-invalid={tooShort}
                  />
                  {tooShort ? (
                    <FieldError>Use at least 8 characters.</FieldError>
                  ) : (
                    <FieldDescription>Never reuse a password from elsewhere.</FieldDescription>
                  )}
                </Field>

                <Field data-invalid={mismatch || undefined}>
                  <FieldLabel htmlFor="confirm-password">Confirm password</FieldLabel>
                  <Input
                    id="confirm-password"
                    type="password"
                    autoComplete="new-password"
                    value={confirm}
                    onChange={(e) => setConfirm(e.target.value)}
                    required
                    minLength={8}
                    aria-invalid={mismatch}
                  />
                  {mismatch && <FieldError>Passwords do not match.</FieldError>}
                </Field>

                <Field data-invalid={!!error || undefined}>
                  {error && <FieldError>{error}</FieldError>}
                  <Button type="submit" disabled={!canSubmit}>
                    {busy ? "Creating…" : "Create account"}
                  </Button>
                  <FieldDescription>
                    Have an account? <Link className="underline" href="/login">Sign in</Link>
                  </FieldDescription>
                </Field>
              </FieldGroup>
            </form>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
