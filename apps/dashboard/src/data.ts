import { useQuery } from "@tanstack/react-query";
export interface User {
  email: string;
  admin: boolean;
}
export interface Project {
  identityPublicKey?: string | null;
  id: string;
  name: string;
  origin: string;
}
export interface Report {
  id: string;
  email: string;
  comment: string;
  status: string;
  path: string;
  created: number;
  image: boolean;
  finalized: boolean;
}
export interface Thread {
  publication?: { title: string; summary: string } | null;
  attachments?: {id:string; message:number|null; name:string; mime:string; size:number}[];
  source?: { build: string; repository: string | null; commit: string | null } | null;
  context?: {
    width: number;
    height: number;
    app?: Record<string, unknown>;
    elements: { tag: string; note: string; bounds: number[] }[];
  } | null;
  report: Report;
  messages: { id:number; kind: string; body: string; created: number }[];
}
export class HttpError extends Error {
  constructor(public status: number, public code?: string) {
    super(
      (
        {
          401: "Sign in to continue.",
          403: "You do not have access.",
          404: "This item is unavailable.",
          409: "This draft has changed.",
          429: "Too many attempts. Try again later.",
        } as Record<number, string>
      )[status] ?? "Request failed. Check the details and try again.",
    );
  }
}
export async function api<T>(
  path: string,
  method = "GET",
  body?: unknown,
): Promise<T> {
  const response = await fetch("/team/api/" + path, {
    method,
    credentials: "same-origin",
    headers: body && !(body instanceof FormData) ? { "Content-Type": "application/json" } : {},
    body: body instanceof FormData ? body : body ? JSON.stringify(body) : undefined,
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw new HttpError(response.status, typeof body?.error === "string" ? body.error : undefined);
  }
  return response.status === 204 ? (undefined as T) : response.json();
}
export function useResource<T>(path: string, enabled = true, refresh = false) {
  return useQuery({
    queryKey: [path],
    queryFn: () => api<T>(path),
    enabled,
    retry: false,
    refetchInterval: refresh ? 3500 : false,
  });
}
export function date(timestamp: number) {
  return new Intl.DateTimeFormat("en", {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(timestamp * 1000);
}
