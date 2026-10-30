import type { ScreenControl, WifiRequest } from "../domain/display";
import type { DisplayRepository } from "../ports/display-repository";

const MAX_PREVIEW_BYTES = 256 * 1024;

export class HttpDisplayRepository implements DisplayRepository {
  constructor(private readonly request: typeof fetch = fetch) {}

  async read(token: string, signal: AbortSignal): Promise<string> {
    // WebKit requires the native fetch receiver to be its owning global.
    const response = await this.request.call(globalThis, "/api/state", {
      method: "GET",
      headers: { "X-Buddy-Display-Token": token },
      signal,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    if (!response.ok || !response.body) throw new Error("Display unavailable");
    const reader = response.body.getReader();
    const decoder = new TextDecoder("utf-8", { fatal: true });
    let size = 0;
    let text = "";
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) return text + decoder.decode();
        size += value.byteLength;
        if (size > 128 * 1024)
          throw new Error("Display response exceeds limit");
        text += decoder.decode(value, { stream: true });
      }
    } finally {
      try {
        await reader.cancel();
      } finally {
        reader.releaseLock();
      }
    }
  }

  async preview(token: string, signal: AbortSignal): Promise<Blob | null> {
    const response = await this.request.call(globalThis, "/api/preview", {
      method: "GET",
      headers: { "X-Buddy-Display-Token": token },
      signal,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    if (response.status === 204) return null;
    if (!response.ok) throw new Error("Preview unavailable");
    if (response.headers.get("Content-Type") !== "image/jpeg")
      throw new Error("Invalid preview frame");
    const frame = await response.blob();
    if (frame.size > MAX_PREVIEW_BYTES)
      throw new Error("Invalid preview frame");
    return frame;
  }

  async control(token: string, control: ScreenControl): Promise<void> {
    const response = await this.request.call(globalThis, "/api/control", {
      method: "POST",
      headers: {
        "X-Buddy-Display-Token": token,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(control),
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    if (!response.ok) throw new Error("The Buddy could not do that");
  }

  async wifi(token: string, request: WifiRequest): Promise<unknown> {
    const response = await this.request.call(globalThis, "/api/wifi", {
      method: "POST",
      headers: {
        "X-Buddy-Display-Token": token,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(request),
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    if (!response.ok) throw new Error("Wi-Fi is unavailable");
    const text = await response.text();
    if (text.length > 16 * 1024) throw new Error("Wi-Fi reply exceeds limit");
    return JSON.parse(text) as unknown;
  }
}
