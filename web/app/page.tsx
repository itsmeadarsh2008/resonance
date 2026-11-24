"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useEffect } from "react";
import { Disc3 } from "lucide-react";

import { useAuth } from "@/lib/auth";
import { buttonVariants } from "@/components/ui/button";

export default function Home() {
  const { session } = useAuth();
  const router = useRouter();

  useEffect(() => {
    if (session) router.replace("/dashboard");
  }, [session, router]);

  return (
    <div className="mx-auto flex max-w-2xl flex-col items-center gap-6 py-24 text-center">
      <Disc3 className="h-12 w-12" />
      <h1 className="text-4xl font-bold tracking-tight">resonance</h1>
      <p className="text-lg text-muted-foreground">
        Your last music scrobbler. A self-hostable home for everything you
        listen to — compatible with the clients you already use.
      </p>
      <div className="flex gap-2">
        <Link className={buttonVariants()} href="/register">
          Get started
        </Link>
        <Link className={buttonVariants({ variant: "outline" })} href="/login">
          Sign in
        </Link>
      </div>
      <ul className="mt-8 grid gap-2 text-left text-sm text-muted-foreground md:grid-cols-2">
        <li>Drop-in Last.fm, Libre.fm and ListenBrainz APIs</li>
        <li>Wrapped-style stats, streaks and listening clock</li>
        <li>Friends, feeds and taste compatibility</li>
        <li>Imports, exports and multi-destination forwarding</li>
      </ul>
    </div>
  );
}
