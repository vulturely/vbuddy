import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BuddyViewModel } from "../domain/display";
import type { DisplayRepository } from "../ports/display-repository";
import { BuddyService } from "./buddy-service";

const token = "a".repeat(64);
const body = JSON.stringify({
  version: 2,
  state: "listening",
  messages: [{ id: "1", role: "user", text: "A private question" }],
  wake_word: "hey buddy",
  volume: 40,
  mute: "none",
  camera: "off",
  preview: false,
  network: { ssid: "", internet: "unknown", pin_set: false },
  theme: "light",
});
const services: BuddyService[] = [];
let hidden = false;

function setup(
  read = vi.fn<DisplayRepository["read"]>().mockResolvedValue(body),
  capability = token,
) {
  const service = new BuddyService(
    {
      read,
      preview: vi.fn(),
      control: vi.fn(),
      wifi: vi.fn(),
      pairing: vi.fn(),
    },
    capability,
  );
  services.push(service);
  const updates: BuddyViewModel[] = [];
  const unsubscribe = service.subscribe((model) => updates.push(model));
  return { service, read, updates, unsubscribe };
}
function visibility(value: boolean) {
  hidden = value;
  document.dispatchEvent(new Event("visibilitychange"));
}
async function settle() {
  await Promise.resolve();
  await Promise.resolve();
}

beforeEach(() => {
  vi.useFakeTimers();
  hidden = false;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
});
afterEach(() => {
  services.splice(0).forEach((service) => service.stop());
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("private display polling lifecycle", () => {
  it("publishes validated state, skips identical updates and never overlaps requests", async () => {
    const { service, read, updates, unsubscribe } = setup();
    service.start();
    service.start();
    await settle();
    expect(updates.at(-1)?.messages[0].text).toBe("A private question");
    expect(read).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(500);
    expect(read).toHaveBeenCalledTimes(2);
    expect(updates).toHaveLength(2);
    unsubscribe();
    service.stop();
    expect(updates).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(3000);
    expect(read).toHaveBeenCalledTimes(2);
  });

  it.each(["", "invalid"])(
    "never fetches without a valid capability %s",
    async (capability) => {
      const { service, read, updates } = setup(undefined, capability);
      service.start();
      await vi.advanceTimersByTimeAsync(5000);
      expect(read).not.toHaveBeenCalled();
      expect(updates.at(-1)?.state).toBe("offline");
    },
  );

  it("clears chat immediately on hidden and ignores late responses before reconnecting", async () => {
    let resolve!: (value: string) => void;
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockResolvedValueOnce(body)
      .mockImplementationOnce(
        () =>
          new Promise((done) => {
            resolve = done;
          }),
      )
      .mockResolvedValue(body);
    const { service, updates } = setup(read);
    service.start();
    await settle();
    await vi.advanceTimersByTimeAsync(500);
    const signal = read.mock.calls[1][1];
    visibility(true);
    expect(signal.aborted).toBe(true);
    expect(updates.at(-1)?.messages).toEqual([]);
    resolve(body);
    await settle();
    await vi.advanceTimersByTimeAsync(2000);
    expect(read).toHaveBeenCalledTimes(2);
    visibility(false);
    await settle();
    expect(read).toHaveBeenCalledTimes(3);
    expect(updates.at(-1)?.state).toBe("listening");
  });

  it("starts hidden without reading private state, then polls when visible", async () => {
    hidden = true;
    const { service, read } = setup();
    service.start();
    expect(read).not.toHaveBeenCalled();
    visibility(false);
    await settle();
    expect(read).toHaveBeenCalledOnce();
  });

  it("aborts timed-out fetches, clears prior chat and retries after settlement", async () => {
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockResolvedValueOnce(body)
      .mockImplementationOnce(
        (_token, signal) =>
          new Promise((_resolve, reject) => {
            signal.addEventListener("abort", () =>
              reject(new Error("aborted")),
            );
          }),
      )
      .mockResolvedValue(body);
    const { service, updates } = setup(read);
    service.start();
    await settle();
    await vi.advanceTimersByTimeAsync(1500);
    expect(read.mock.calls[1][1].aborted).toBe(true);
    expect(updates.at(-1)?.messages).toEqual([]);
    await vi.advanceTimersByTimeAsync(500);
    expect(read).toHaveBeenCalledTimes(3);
    expect(updates.at(-1)?.state).toBe("listening");
  });

  it("never starts another request when an aborted transport has not settled", async () => {
    let resolve!: (value: string) => void;
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockImplementationOnce(
        () =>
          new Promise((done) => {
            resolve = done;
          }),
      )
      .mockResolvedValue(body);
    const { service, updates } = setup(read);
    service.start();
    await vi.advanceTimersByTimeAsync(5000);
    expect(read).toHaveBeenCalledOnce();
    expect(updates.at(-1)?.messages).toEqual([]);
    resolve(body);
    await settle();
    expect(updates.at(-1)?.state).toBe("offline");
    await vi.advanceTimersByTimeAsync(500);
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("invalid snapshots and network failures clear chat without stopping retries", async () => {
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockResolvedValueOnce(body)
      .mockResolvedValueOnce("bad JSON")
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValue(body);
    const { service, updates } = setup(read);
    service.start();
    await settle();
    await vi.advanceTimersByTimeAsync(500);
    expect(updates.at(-1)?.messages).toEqual([]);
    await vi.advanceTimersByTimeAsync(500);
    expect(updates.at(-1)?.state).toBe("offline");
    await vi.advanceTimersByTimeAsync(500);
    expect(updates.at(-1)?.state).toBe("listening");
  });

  it("stopping an active request clears chat and blocks late repaint", async () => {
    let resolve!: (value: string) => void;
    const read = vi.fn<DisplayRepository["read"]>().mockImplementation(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    );
    const { service, updates } = setup(read);
    service.start();
    service.stop();
    resolve(body);
    await settle();
    expect(read.mock.calls[0][1].aborted).toBe(true);
    expect(updates.at(-1)?.state).toBe("offline");
    await vi.advanceTimersByTimeAsync(2000);
    expect(read).toHaveBeenCalledOnce();
  });
});

describe("screen controls and the watched picture", () => {
  const watching = JSON.stringify({
    ...JSON.parse(body),
    camera: "watching",
    preview: true,
  });

  it("sends the three controls and refuses bad volumes or a missing capability", async () => {
    const control = vi.fn<DisplayRepository["control"]>().mockResolvedValue();
    const service = new BuddyService(
      {
        read: vi.fn(),
        preview: vi.fn(),
        control,
        wifi: vi.fn(),
        pairing: vi.fn(),
      },
      token,
    );
    await service.mute();
    await service.unmute();
    await service.setVolume(42.4);
    expect(control.mock.calls.map(([, value]) => value)).toEqual([
      { action: "mute" },
      { action: "unmute" },
      { action: "volume", level: 42 },
    ]);
    await expect(service.setVolume(101)).rejects.toThrow();
    await expect(service.setVolume(Number.NaN)).rejects.toThrow();
    const anonymous = new BuddyService(
      {
        read: vi.fn(),
        preview: vi.fn(),
        control,
        wifi: vi.fn(),
        pairing: vi.fn(),
      },
      "",
    );
    await expect(anonymous.mute()).rejects.toThrow();
    expect(control).toHaveBeenCalledTimes(3);
  });

  it("shows the watched frame while a grown-up watches and releases it afterwards", async () => {
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockResolvedValueOnce(watching)
      .mockResolvedValueOnce(watching)
      .mockResolvedValue(body);
    const frame = new Blob(["frame"], { type: "image/jpeg" });
    const preview = vi
      .fn<DisplayRepository["preview"]>()
      .mockResolvedValueOnce(frame)
      .mockRejectedValueOnce(new Error("missed"))
      .mockResolvedValue(null);
    const urls = {
      createObjectURL: vi.fn(() => "blob:frame"),
      revokeObjectURL: vi.fn(),
    };
    const service = new BuddyService(
      { read, preview, control: vi.fn(), wifi: vi.fn(), pairing: vi.fn() },
      token,
      document,
      urls,
    );
    services.push(service);
    const updates: BuddyViewModel[] = [];
    service.subscribe((model) => updates.push(model));
    service.start();
    await settle();
    await settle();
    expect(updates.at(-1)?.preview).toBe("blob:frame");
    expect(updates.at(-1)?.camera).toBe("watching");
    await vi.advanceTimersByTimeAsync(500);
    await settle();
    expect(updates.at(-1)?.preview).toBe("blob:frame");
    await vi.advanceTimersByTimeAsync(500);
    await settle();
    expect(updates.at(-1)?.preview).toBe("");
    expect(urls.revokeObjectURL).toHaveBeenCalledWith("blob:frame");
  });

  it("drops a frame that arrives after the screen went offline", async () => {
    let deliver!: (frame: Blob | null) => void;
    const preview = vi.fn<DisplayRepository["preview"]>(
      () => new Promise((resolve) => (deliver = resolve)),
    );
    const urls = {
      createObjectURL: vi.fn(() => "blob:late"),
      revokeObjectURL: vi.fn(),
    };
    const service = new BuddyService(
      {
        read: vi.fn().mockResolvedValue(watching),
        preview,
        control: vi.fn(),
        wifi: vi.fn(),
        pairing: vi.fn(),
      },
      token,
      document,
      urls,
    );
    services.push(service);
    service.start();
    await settle();
    expect(preview).toHaveBeenCalledOnce();
    service.stop();
    deliver(new Blob(["late"], { type: "image/jpeg" }));
    await settle();
    expect(urls.createObjectURL).not.toHaveBeenCalled();
  });
});

describe("Wi-Fi and theme from the screen", () => {
  it("scans, joins and switches theme through the repository", async () => {
    const wifi = vi
      .fn<DisplayRepository["wifi"]>()
      .mockResolvedValueOnce({
        networks: [{ ssid: "Home", signal: 80, secure: true, active: true }],
      })
      .mockResolvedValueOnce({ ok: false, reason: "pin" });
    const control = vi.fn<DisplayRepository["control"]>().mockResolvedValue();
    const service = new BuddyService(
      { read: vi.fn(), preview: vi.fn(), control, wifi, pairing: vi.fn() },
      token,
    );
    expect((await service.scanWifi())[0].ssid).toBe("Home");
    expect(await service.joinWifi("Home", "correct horse", "1234")).toEqual({
      ok: false,
      reason: "pin",
    });
    expect(wifi.mock.calls.map(([, request]) => request)).toEqual([
      { action: "wifi_scan" },
      {
        action: "wifi_join",
        ssid: "Home",
        password: "correct horse",
        pin: "1234",
      },
    ]);
    await service.setTheme("dark");
    expect(control).toHaveBeenCalledWith(token, {
      action: "theme",
      theme: "dark",
    });
    const anonymous = new BuddyService(
      { read: vi.fn(), preview: vi.fn(), control, wifi, pairing: vi.fn() },
      "",
    );
    await expect(anonymous.scanWifi()).rejects.toThrow();
    await expect(anonymous.joinWifi("Home", null, "1234")).rejects.toThrow();
  });

  it("keeps the dark theme while offline", async () => {
    const dark = JSON.stringify({ ...JSON.parse(body), theme: "dark" });
    const read = vi
      .fn<DisplayRepository["read"]>()
      .mockResolvedValueOnce(dark)
      .mockRejectedValue(new Error("down"));
    const { service, updates } = setup(read);
    service.start();
    await settle();
    expect(updates.at(-1)?.theme).toBe("dark");
    await vi.advanceTimersByTimeAsync(500);
    await settle();
    expect(updates.at(-1)?.state).toBe("offline");
    expect(updates.at(-1)?.theme).toBe("dark");
  });
});

describe("a setup code shown at the screen", () => {
  const image = () => new Blob([new Uint8Array([0x89, 0x50, 0x4e, 0x47])]);
  function pairing(
    reply: { image: Blob; expiresAt: number } | { refusal: unknown },
    capability = token,
  ) {
    const urls = {
      createObjectURL: vi.fn(() => "blob:qr"),
      revokeObjectURL: vi.fn(),
    };
    const ask = vi.fn<DisplayRepository["pairing"]>().mockResolvedValue(reply);
    const service = new BuddyService(
      {
        read: vi.fn<DisplayRepository["read"]>().mockResolvedValue(body),
        preview: vi.fn(),
        control: vi.fn(),
        wifi: vi.fn(),
        pairing: ask,
      },
      capability,
      {
        hidden: false,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      },
      urls,
    );
    services.push(service);
    return { service, ask, urls };
  }

  it("asks the agent and hands back a URL for the image, not the code", async () => {
    const { service, ask, urls } = pairing({
      image: image(),
      expiresAt: 1_700_000_000_000,
    });
    expect(await service.setupCode("lan", "482913")).toEqual({
      ok: true,
      url: "blob:qr",
      expiresAt: 1_700_000_000_000,
    });
    expect(ask).toHaveBeenCalledWith(token, {
      action: "setup_code",
      kind: "lan",
      pin: "482913",
    });
    expect(urls.createObjectURL).toHaveBeenCalledTimes(1);
  });

  it("keeps only the newest code, and keeps none once the panel closes", async () => {
    const { service, urls } = pairing({ image: image(), expiresAt: 1 });
    await service.setupCode("lan", "482913");
    await service.setupCode("relay", "482913");
    expect(urls.revokeObjectURL).toHaveBeenCalledWith("blob:qr");
    expect(urls.revokeObjectURL).toHaveBeenCalledTimes(1);
    service.clearSetupCode();
    expect(urls.revokeObjectURL).toHaveBeenCalledTimes(2);
    // Nothing left to forget.
    service.clearSetupCode();
    expect(urls.revokeObjectURL).toHaveBeenCalledTimes(2);
  });

  it("forgets the code when the screen stops", async () => {
    const { service, urls } = pairing({ image: image(), expiresAt: 1 });
    await service.setupCode("lan", "482913");
    service.stop();
    expect(urls.revokeObjectURL).toHaveBeenCalledWith("blob:qr");
  });

  it("passes a refusal through its own check", async () => {
    const { service, urls } = pairing({ refusal: { reason: "locked" } });
    expect(await service.setupCode("lan", "482913")).toEqual({
      ok: false,
      reason: "locked",
    });
    expect(urls.createObjectURL).not.toHaveBeenCalled();
    const { service: nonsense } = pairing({ refusal: { reason: "nope" } });
    await expect(nonsense.setupCode("lan", "482913")).rejects.toThrow();
  });

  it("asks for nothing without a display capability", async () => {
    const { service, ask } = pairing({ image: image(), expiresAt: 1 }, "");
    await expect(service.setupCode("lan", "482913")).rejects.toThrow();
    expect(ask).not.toHaveBeenCalled();
  });
});
