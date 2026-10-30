import { expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import App from "./App.svelte";
import { BuddyService } from "./modules/buddy/services/buddy-service";
import type { DisplayRepository } from "./modules/buddy/ports/display-repository";

it("composes the service lifecycle and removes private content on unmount", async () => {
  const read = vi.fn<DisplayRepository["read"]>().mockResolvedValue(
    JSON.stringify({
      version: 2,
      state: "idle",
      wake_word: "hey buddy",
      volume: 40,
      mute: "none",
      camera: "off",
      preview: false,
      network: { ssid: "", internet: "unknown", pin_set: false },
      theme: "light",
      messages: [{ id: "question", role: "user", text: "A little question" }],
    }),
  );
  const service = new BuddyService(
    { read, preview: vi.fn(), control: vi.fn(), wifi: vi.fn() },
    "a".repeat(64),
  );
  const { unmount, container } = render(App, { service });
  await waitFor(() =>
    expect(screen.getByText("A little question")).toBeTruthy(),
  );
  expect(read).toHaveBeenCalledOnce();
  unmount();
  expect(container.textContent).toBe("");
  const current = vi.fn();
  const unsubscribe = service.subscribe(current);
  expect(current.mock.calls[0][0].state).toBe("offline");
  expect(current.mock.calls[0][0].messages).toEqual([]);
  unsubscribe();
});

it("passes the screen's controls to the service", async () => {
  const read = vi.fn<DisplayRepository["read"]>().mockResolvedValue(
    JSON.stringify({
      version: 2,
      state: "muted",
      messages: [],
      wake_word: "hey buddy",
      volume: 40,
      mute: "screen",
      camera: "off",
      preview: false,
      network: { ssid: "", internet: "unknown", pin_set: false },
      theme: "light",
    }),
  );
  const control = vi.fn<DisplayRepository["control"]>().mockResolvedValue();
  const service = new BuddyService(
    { read, preview: vi.fn(), control, wifi: vi.fn() },
    "a".repeat(64),
  );
  render(App, { service });
  await fireEvent.click(
    await screen.findByRole("button", { name: "Turn listening on" }),
  );
  await fireEvent.change(screen.getByRole("slider", { name: "Volume" }), {
    target: { value: "55" },
  });
  read.mockResolvedValue(
    JSON.stringify({
      version: 2,
      state: "idle",
      messages: [],
      wake_word: "hey buddy",
      volume: 55,
      mute: "none",
      camera: "off",
      preview: false,
      network: { ssid: "", internet: "unknown", pin_set: false },
      theme: "light",
    }),
  );
  await fireEvent.click(
    await screen.findByRole(
      "button",
      { name: "Mute microphone" },
      { timeout: 2000 },
    ),
  );
  await waitFor(() =>
    expect(control.mock.calls.map(([, value]) => value)).toEqual([
      { action: "unmute" },
      { action: "volume", level: 55 },
      { action: "mute" },
    ]),
  );
  service.stop();
});

it("passes theme and Wi-Fi to the service", async () => {
  const read = vi.fn<DisplayRepository["read"]>().mockResolvedValue(
    JSON.stringify({
      version: 2,
      state: "idle",
      messages: [],
      wake_word: "hey buddy",
      volume: 40,
      mute: "none",
      camera: "off",
      preview: false,
      network: { ssid: "Home", internet: "none", pin_set: true },
      theme: "light",
    }),
  );
  const control = vi.fn<DisplayRepository["control"]>().mockResolvedValue();
  const wifi = vi
    .fn<DisplayRepository["wifi"]>()
    .mockResolvedValueOnce({
      networks: [{ ssid: "Cafe", signal: 40, secure: false, active: false }],
    })
    .mockResolvedValueOnce({ ok: true });
  const service = new BuddyService(
    { read, preview: vi.fn(), control, wifi },
    "a".repeat(64),
  );
  render(App, { service });
  await fireEvent.click(
    await screen.findByRole("button", { name: "Dark theme" }),
  );
  await fireEvent.click(
    screen.getByRole("button", { name: "Wi-Fi: Home · No internet" }),
  );
  await fireEvent.click(await screen.findByRole("button", { name: /^Cafe/ }));
  for (const digit of "1234")
    await fireEvent.click(screen.getByRole("button", { name: digit }));
  await fireEvent.click(screen.getByRole("button", { name: "Join" }));
  expect(await screen.findByText("Connected to Cafe.")).toBeTruthy();
  expect(control).toHaveBeenCalledWith("a".repeat(64), {
    action: "theme",
    theme: "dark",
  });
  expect(wifi.mock.calls.at(-1)?.[1]).toEqual({
    action: "wifi_join",
    ssid: "Cafe",
    password: null,
    pin: "1234",
  });
  service.stop();
});
