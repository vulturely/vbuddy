import { afterEach, describe, expect, it, vi } from "vitest";
import { HttpDisplayRepository } from "./http-display";

const token = "a".repeat(64);
const body = '{"version":1,"state":"idle","messages":[]}';

afterEach(() => vi.unstubAllGlobals());

function repository(response: Response) {
  const request = vi.fn<typeof fetch>().mockResolvedValue(response);
  return { repository: new HttpDisplayRepository(request), request };
}

describe("loopback state repository", () => {
  it.each(["default", "injected"])(
    "preserves the browser receiver for %s fetch implementations",
    async (source) => {
      const request = vi.fn<typeof fetch>(function (this: unknown) {
        if (this !== globalThis)
          throw new TypeError(
            "Can only call Window.fetch on instances of Window",
          );
        return Promise.resolve(new Response(body));
      });
      vi.stubGlobal("fetch", request);
      const repository =
        source === "default"
          ? new HttpDisplayRepository()
          : new HttpDisplayRepository(request);
      await expect(
        repository.read(token, new AbortController().signal),
      ).resolves.toBe(body);
      expect(request.mock.contexts).toEqual([globalThis]);
    },
  );

  it("uses the capability header and forbids caching, credentials and redirects", async () => {
    const request = vi.fn<typeof fetch>().mockResolvedValue(new Response(body));
    vi.stubGlobal("fetch", request);
    const signal = new AbortController().signal;
    expect(await new HttpDisplayRepository().read(token, signal)).toBe(body);
    expect(request).toHaveBeenCalledWith("/api/state", {
      method: "GET",
      headers: { "X-Buddy-Display-Token": token },
      signal,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
  });

  it("decodes split UTF-8 chunks without changing message text", async () => {
    const bytes = new TextEncoder().encode("héllo");
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(bytes.slice(0, 2));
        controller.enqueue(bytes.slice(2));
        controller.close();
      },
    });
    const { repository: source } = repository(new Response(stream));
    expect(await source.read(token, new AbortController().signal)).toBe(
      "héllo",
    );
  });

  it.each([
    new Response("forbidden", { status: 403 }),
    new Response(null, { status: 204 }),
  ])("rejects failed responses and missing bodies", async (response) => {
    await expect(
      repository(response).repository.read(token, new AbortController().signal),
    ).rejects.toThrow("unavailable");
  });

  it("cancels oversized response streams and rejects invalid UTF-8", async () => {
    const cancel = vi.fn();
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array(128 * 1024 + 1));
      },
      cancel,
    });
    await expect(
      repository(new Response(stream)).repository.read(
        token,
        new AbortController().signal,
      ),
    ).rejects.toThrow("limit");
    expect(cancel).toHaveBeenCalledOnce();
    await expect(
      repository(new Response(new Uint8Array([0xff]))).repository.read(
        token,
        new AbortController().signal,
      ),
    ).rejects.toThrow();
  });

  it("propagates network and stream failures without retaining a snapshot", async () => {
    const request = vi
      .fn<typeof fetch>()
      .mockRejectedValue(new TypeError("offline"));
    await expect(
      new HttpDisplayRepository(request).read(
        token,
        new AbortController().signal,
      ),
    ).rejects.toThrow("offline");
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.error(new Error("stream unavailable"));
      },
    });
    await expect(
      repository(new Response(stream)).repository.read(
        token,
        new AbortController().signal,
      ),
    ).rejects.toThrow("stream unavailable");
  });
});

describe("screen frames and controls", () => {
  it("fetches the watched frame and treats no content as none", async () => {
    const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xd9]);
    const { repository: frames, request } = repository(
      new Response(jpeg, { headers: { "Content-Type": "image/jpeg" } }),
    );
    const signal = new AbortController().signal;
    expect((await frames.preview(token, signal))?.size).toBe(4);
    expect(request).toHaveBeenCalledWith("/api/preview", {
      method: "GET",
      headers: { "X-Buddy-Display-Token": token },
      signal,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    const { repository: none } = repository(
      new Response(null, { status: 204 }),
    );
    expect(await none.preview(token, signal)).toBeNull();
    const { repository: denied } = repository(
      new Response(null, { status: 403 }),
    );
    await expect(denied.preview(token, signal)).rejects.toThrow();
    const { repository: wrong } = repository(
      new Response("<svg/>", { headers: { "Content-Type": "image/svg+xml" } }),
    );
    await expect(wrong.preview(token, signal)).rejects.toThrow();
    const { repository: large } = repository(
      new Response(new Uint8Array(256 * 1024 + 1), {
        headers: { "Content-Type": "image/jpeg" },
      }),
    );
    await expect(large.preview(token, signal)).rejects.toThrow();
  });

  it("posts only JSON controls with the capability header", async () => {
    const { repository: controls, request } = repository(
      new Response(null, { status: 204 }),
    );
    await controls.control(token, { action: "volume", level: 30 });
    expect(request).toHaveBeenCalledWith("/api/control", {
      method: "POST",
      headers: {
        "X-Buddy-Display-Token": token,
        "Content-Type": "application/json",
      },
      body: '{"action":"volume","level":30}',
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    const { repository: refused } = repository(
      new Response(null, { status: 409 }),
    );
    await expect(refused.control(token, { action: "mute" })).rejects.toThrow(
      "could not do that",
    );
  });
});

describe("Wi-Fi requests", () => {
  it("posts JSON with the capability header and returns the reply", async () => {
    const { repository: wifi, request } = repository(
      new Response('{"ok":true}'),
    );
    expect(
      await wifi.wifi(token, {
        action: "wifi_join",
        ssid: "Home",
        password: null,
        pin: "1234",
      }),
    ).toEqual({ ok: true });
    expect(request).toHaveBeenCalledWith("/api/wifi", {
      method: "POST",
      headers: {
        "X-Buddy-Display-Token": token,
        "Content-Type": "application/json",
      },
      body: '{"action":"wifi_join","ssid":"Home","password":null,"pin":"1234"}',
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
    const { repository: refused } = repository(
      new Response(null, { status: 409 }),
    );
    await expect(
      refused.wifi(token, { action: "wifi_scan" }),
    ).rejects.toThrow();
    const { repository: large } = repository(
      new Response(`"${"x".repeat(17 * 1024)}"`),
    );
    await expect(large.wifi(token, { action: "wifi_scan" })).rejects.toThrow();
  });
});

describe("asking for a setup code", () => {
  const png = () =>
    new Response(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]), {
      headers: {
        "Content-Type": "image/png",
        "X-Buddy-Setup-Expires-At": "1700000000000",
      },
    });

  it("sends the request from this page and gets the image itself back", async () => {
    const { repository: source, request } = repository(png());
    const reply = await source.pairing(token, {
      action: "setup_code",
      kind: "lan",
      pin: "482913",
    });
    expect("image" in reply && reply.image.size).toBe(7);
    expect("expiresAt" in reply && reply.expiresAt).toBe(1_700_000_000_000);
    expect(request).toHaveBeenCalledWith("/api/pairing", {
      method: "POST",
      headers: {
        "X-Buddy-Display-Token": token,
        "Content-Type": "application/json",
      },
      body: '{"action":"setup_code","kind":"lan","pin":"482913"}',
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
  });

  it("hands a refusal back to be checked, and nothing else", async () => {
    const { repository: refused } = repository(
      new Response('{"reason":"locked"}', {
        status: 409,
        headers: { "Content-Type": "application/json" },
      }),
    );
    expect(
      await refused.pairing(token, {
        action: "setup_code",
        kind: "lan",
        pin: "482913",
      }),
    ).toEqual({ refusal: { reason: "locked" } });
  });

  it("refuses a reply that is not the image the screen will show", async () => {
    const ask = (source: HttpDisplayRepository) =>
      source.pairing(token, {
        action: "setup_code",
        kind: "lan",
        pin: "482913",
      });
    for (const response of [
      // Anything but an image: a page, a JSON body, or nothing at all.
      new Response("<html>", { headers: { "Content-Type": "text/html" } }),
      new Response(new Uint8Array(), {
        headers: { "Content-Type": "image/png" },
      }),
      new Response(new Uint8Array(17 * 1024), {
        headers: { "Content-Type": "image/png" },
      }),
      // A status that is not a refusal is the screen losing the agent.
      new Response("nope", { status: 403 }),
      new Response("nope", { status: 500 }),
      new Response(`{"reason":"${"x".repeat(2048)}"}`, { status: 409 }),
      new Response("not json", { status: 409 }),
    ]) {
      const { repository: source } = repository(response);
      await expect(ask(source)).rejects.toThrow();
    }
  });
});
