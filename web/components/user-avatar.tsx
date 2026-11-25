"use client";

import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { cn } from "@/lib/utils";

export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (parts.length === 0) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return `${parts[0][0]}${parts[1][0]}`.toUpperCase();
}

/** Profile picture with an initials fallback, shared by the rail, dashboard,
 * profile page and settings. */
export function UserAvatar({
  name,
  avatar,
  className,
  fallbackClassName,
}: {
  name: string;
  avatar?: string | null;
  className?: string;
  fallbackClassName?: string;
}) {
  return (
    <Avatar className={cn("rounded-md after:rounded-md", className)}>
      {avatar ? <AvatarImage src={avatar} alt="" className="rounded-md" /> : null}
      <AvatarFallback className={cn("rounded-md font-semibold", fallbackClassName)}>
        {initials(name)}
      </AvatarFallback>
    </Avatar>
  );
}
