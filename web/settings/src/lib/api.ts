const token = new URLSearchParams(location.hash.slice(1)).get("token") || "";
export class ApiError extends Error {
  message_id?: string;
  message_args?: Record<string, string | number>;
  raw?: string;
  constructor(message: string, detail?: { message_id?: string; message_args?: unknown }) {
    super(message);
    this.name = "ApiError";
    this.message_id = detail?.message_id;
    if (typeof detail?.message_args === "string") {
      try { this.message_args = JSON.parse(detail.message_args); } catch { this.message_args = {}; }
    } else if (detail?.message_args && typeof detail.message_args === "object") {
      this.message_args = detail.message_args as Record<string, string | number>;
    }
    this.raw = message;
  }
}
type Transport = (path: string, body: unknown, signal?: AbortSignal) => Promise<unknown>;
let transport: Transport | undefined;
/** Hosts without the local Settings server, such as the Android app, answer requests themselves. */
export function setTransport(next?: Transport) { transport = next; }
export async function api<T>(
  path: string,
  body?: unknown,
  signal?: AbortSignal,
  keepalive = false,
): Promise<T> {
  if (transport) return await transport(path, body, signal) as T;
  const response = await fetch(path, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      "X-SmallTalkAI-Token": token,
      ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal,
    keepalive,
  });
  const data = await response.json();
  if (!response.ok) throw new ApiError(data.error || response.statusText, data);
  return data as T;
}
/** Sends a file as it is; JSON would need a third more memory. */
export async function upload<T>(path: string, body: Blob): Promise<T> {
  const response = await fetch(path, {
    method: "POST",
    headers: { "X-SmallTalkAI-Token": token, "Content-Type": "application/octet-stream" },
    body,
  });
  const data = await response.json();
  if (!response.ok) throw new ApiError(data.error || response.statusText, data);
  return data as T;
}
export async function events(
  after: number,
  signal: AbortSignal,
  pid?: number,
): Promise<{ events: import("./types").ServiceEvent[]; pid?: number }> {
  const request = new AbortController();
  const abort = () => request.abort();
  const timeout = setTimeout(abort, 10_000);
  if (signal.aborted) abort();
  signal.addEventListener("abort", abort, { once: true });
  try {
    const response = await fetch(`/api/events?after=${after}${pid === undefined ? "" : `&pid=${pid}`}`, {
      headers: { "X-SmallTalkAI-Token": token },
      signal: request.signal,
    });
    if (!response.ok) throw Error("Event connection failed");
    const line = (await response.text())
      .split("\n")
      .find((v) => v.startsWith("data: "));
    return line ? JSON.parse(line.slice(6)) : { events: [] };
  } finally {
    clearTimeout(timeout);
    signal.removeEventListener("abort", abort);
  }
}
