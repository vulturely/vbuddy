import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/svelte";
import BuddyScreen from "./BuddyScreen.svelte";
import Conversation from "./Conversation.svelte";
import Clock from "./Clock.svelte";
import { emptySnapshot, offlineView, viewModel } from "../services/view-model";
import type { DisplayState, Message, Snapshot } from "../domain/display";

const messages: Message[] = [
  { id: "1", role: "user", text: "Why do onions have layers?" },
  {
    id: "2",
    role: "buddy",
    text: "Every layer helps protect the little onion as it grows.",
  },
];

describe("the read-only onion companion screen", () => {
  it("keeps an empty conversation quiet, then scrolls newly rendered messages into view", async () => {
    const { container, rerender } = render(Conversation, { messages: [] });
    const log = screen.getByRole("log", { name: "Conversation" });
    expect(container.querySelectorAll(".message")).toHaveLength(0);
    expect(log.scrollTop).toBe(0);
    Object.defineProperty(log, "scrollHeight", { value: 640 });
    await rerender({ messages });
    await Promise.resolve();
    expect(container.querySelectorAll(".message")).toHaveLength(2);
    expect(log.scrollTop).toBe(640);
  });
  it("renders an actual onion with leaves and a friendly idle greeting", () => {
    const { container } = render(BuddyScreen, {
      model: viewModel({
        ...emptySnapshot("idle"),
        state: "idle",
        messages: [],
      }),
    });
    expect(
      screen.getByRole("img", { name: "Buddy, your friendly onion companion" }),
    ).toBeTruthy();
    expect(container.querySelectorAll(".leaves path")).toHaveLength(3);
    expect(container.querySelectorAll(".eye")).toHaveLength(2);
    expect(container.querySelector(".smile")).not.toBeNull();
    expect(
      screen.getByRole("heading", { name: "Hi, I’m Buddy." }),
    ).toBeTruthy();
    expect(screen.queryByRole("log")).toBeNull();
    // Controls only: no chat entry, microphone access or embedded media.
    expect(
      container.querySelector(
        "input:not([type=range]), textarea, iframe, audio, video",
      ),
    ).toBeNull();
  });

  it.each([
    "listening",
    "speaking",
    "waiting",
    "muted",
    "offline",
    "live",
  ] as DisplayState[])(
    "shows the service-derived %s pose and honest status",
    (state) => {
      const model = viewModel({
        ...emptySnapshot("idle"),
        state,
        messages: [],
      });
      const { container } = render(BuddyScreen, { model });
      expect(
        container.querySelector(".onion")?.getAttribute("data-state"),
      ).toBe(state);
      expect(screen.getByRole("heading", { name: model.title })).toBeTruthy();
      expect(container.querySelector(".talking-mouth") !== null).toBe(
        state === "speaking",
      );
      expect(container.querySelector(".listening-lines") !== null).toBe(
        state === "listening",
      );
    },
  );

  it("renders verified conversation text without interpreting HTML", () => {
    const text = '<img src=x onerror="alert(1)">';
    const { container } = render(BuddyScreen, {
      model: viewModel({
        ...emptySnapshot("idle"),
        state: "waiting",
        messages: [...messages, { id: "3", role: "user", text }],
      }),
    });
    expect(screen.getByRole("log", { name: "Conversation" })).toBeTruthy();
    expect(screen.getByText("Why do onions have layers?")).toBeTruthy();
    expect(
      screen.getByText(
        "Every layer helps protect the little onion as it grows.",
      ),
    ).toBeTruthy();
    expect(screen.getByText(text)).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelectorAll(".message.user")).toHaveLength(2);
    expect(
      container.querySelector("main")?.classList.contains("has-chat"),
    ).toBe(true);
    expect(container.querySelector(".messages")?.getAttribute("role")).toBe(
      "log",
    );
  });

  it("clears private DOM when the service moves to muted or offline", async () => {
    const { rerender } = render(BuddyScreen, {
      model: viewModel({
        ...emptySnapshot("idle"),
        state: "listening",
        messages,
      }),
    });
    expect(screen.getByText(messages[0].text)).toBeTruthy();
    await rerender({
      model: viewModel({ ...emptySnapshot("idle"), state: "muted", messages }),
    });
    expect(screen.queryByText(messages[0].text)).toBeNull();
    expect(screen.queryByRole("log")).toBeNull();
    await rerender({
      model: viewModel({
        ...emptySnapshot("idle"),
        state: "offline",
        messages,
      }),
    });
    expect(screen.queryByText(messages[1].text)).toBeNull();
  });
});

describe("the screen's own controls", () => {
  const ready = (overrides: Partial<Snapshot> = {}) =>
    viewModel(
      {
        ...emptySnapshot("idle"),
        wake_word: "hey buddy",
        volume: 40,
        ...overrides,
      },
      "blob:frame",
    );

  it("mutes, undoes only its own mute, and leaves a parent's mute alone", async () => {
    const onMute = vi.fn(() => Promise.resolve());
    const onUnmute = vi.fn(() => Promise.resolve());
    const { rerender } = render(BuddyScreen, {
      model: ready(),
      onMute,
      onUnmute,
    });
    expect(screen.getByText("Say “hey buddy”")).toBeTruthy();
    await fireEvent.click(
      screen.getByRole("button", { name: "Mute microphone" }),
    );
    expect(onMute).toHaveBeenCalledOnce();
    await rerender({
      model: ready({ state: "muted", mute: "screen" }),
      onMute,
      onUnmute,
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "Turn listening on" }),
    );
    expect(onUnmute).toHaveBeenCalledOnce();
    await rerender({
      model: ready({ state: "muted", mute: "parent" }),
      onMute,
      onUnmute,
    });
    const held = screen.getByRole("button", {
      name: "A grown-up paused listening",
    }) as HTMLButtonElement;
    expect(held.disabled).toBe(true);
    expect(screen.getByText("A grown-up paused listening.")).toBeTruthy();
  });

  it("sets the volume when the slider is let go and says when that fails", async () => {
    const onVolume = vi
      .fn<(level: number) => Promise<void>>()
      .mockResolvedValueOnce()
      .mockRejectedValueOnce(new Error("no mixer"));
    render(BuddyScreen, { model: ready(), onVolume });
    const slider = screen.getByRole("slider", {
      name: "Volume",
    }) as HTMLInputElement;
    expect(slider.value).toBe("40");
    await fireEvent.input(slider, { target: { value: "65" } });
    expect(screen.getByText("65%")).toBeTruthy();
    await fireEvent.change(slider, { target: { value: "65" } });
    expect(onVolume).toHaveBeenCalledWith(65);
    await fireEvent.change(slider, { target: { value: "70" } });
    expect((await screen.findByRole("alert")).textContent).toContain(
      "could not do that",
    );
  });

  it("shows camera status and the watched picture only while a grown-up watches", async () => {
    const { rerender, container } = render(BuddyScreen, {
      model: ready(),
    });
    expect(screen.getByText("Camera off")).toBeTruthy();
    await rerender({ model: ready({ camera: "on" }) });
    expect(screen.getByText("Camera on")).toBeTruthy();
    expect(container.querySelector(".camera-preview")).toBeNull();
    await rerender({ model: ready({ camera: "watching", preview: true }) });
    expect(screen.getByText("A grown-up is watching")).toBeTruthy();
    expect(
      screen
        .getByRole("img", { name: "What the camera is showing a grown-up" })
        .getAttribute("src"),
    ).toBe("blob:frame");
  });

  it("disables controls and hides the wake word while offline", () => {
    render(BuddyScreen, { model: offlineView() });
    expect(
      (
        screen.getByRole("button", {
          name: "Mute microphone",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("slider", { name: "Volume" }) as HTMLInputElement)
        .disabled,
    ).toBe(true);
    expect(screen.queryByText(/Say “/)).toBeNull();
    expect(screen.getByText("Camera off")).toBeTruthy();
  });

  it("swipes left to a clock and right back to Buddy", async () => {
    vi.useFakeTimers();
    const now = vi.fn(() => new Date(2026, 9, 29, 8, 5));
    const { container } = render(BuddyScreen, { model: ready(), now });
    const screenElement = container.querySelector(".buddy-screen")!;
    await fireEvent.pointerDown(screenElement, { clientX: 300 });
    await fireEvent.pointerUp(screenElement, { clientX: 280 });
    expect(screen.queryByRole("region", { name: "Clock" })).toBeNull();
    await fireEvent.pointerDown(screenElement, { clientX: 300 });
    await fireEvent.pointerUp(screenElement, { clientX: 200 });
    const clock = screen.getByRole("region", { name: "Clock" });
    expect(clock.textContent).toMatch(/8:05/);
    expect(clock.textContent).toMatch(/Thursday/);
    now.mockReturnValue(new Date(2026, 9, 29, 8, 6));
    await vi.advanceTimersByTimeAsync(1000);
    expect(clock.textContent).toMatch(/8:06/);
    await fireEvent.pointerUp(screenElement, { clientX: 500 });
    await fireEvent.pointerDown(screenElement, { clientX: 100 });
    await fireEvent.pointerCancel(screenElement);
    await fireEvent.pointerUp(screenElement, { clientX: 400 });
    expect(screen.getByRole("region", { name: "Clock" })).toBeTruthy();
    await fireEvent.pointerDown(screenElement, { clientX: 100 });
    await fireEvent.pointerUp(screenElement, { clientX: 300 });
    expect(screen.getByRole("region", { name: "Buddy" })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Clock" }));
    expect(screen.getByRole("region", { name: "Clock" })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Buddy" }));
    expect(screen.queryByRole("region", { name: "Clock" })).toBeNull();
    vi.useRealTimers();
  });
});

it("tells the time from the system clock by default", () => {
  render(Clock);
  expect(
    screen.getByRole("region", { name: "Clock" }).querySelector("time"),
  ).not.toBeNull();
});

describe("Wi-Fi status and theme on the screen", () => {
  const ready = (overrides: Partial<Snapshot> = {}) =>
    viewModel({ ...emptySnapshot("idle"), ...overrides });

  it("shows whether the internet works and opens the Wi-Fi panel", async () => {
    const { rerender, container } = render(BuddyScreen, {
      model: ready({
        network: { ssid: "Home", internet: "full", pin_set: false },
      }),
    });
    expect(
      screen.getByRole("button", { name: "Wi-Fi: Home · Online" }),
    ).toBeTruthy();
    await rerender({
      model: ready({
        network: { ssid: "Home", internet: "none", pin_set: false },
      }),
    });
    const down = screen.getByRole("button", {
      name: "Wi-Fi: Home · No internet",
    });
    expect(down.classList.contains("down")).toBe(true);
    await rerender({
      model: ready({
        network: { ssid: "Home", internet: "unknown", pin_set: false },
      }),
    });
    expect(screen.getByRole("button", { name: "Wi-Fi: Home" })).toBeTruthy();
    await rerender({ model: ready() });
    await fireEvent.click(
      screen.getByRole("button", { name: "Wi-Fi: No Wi-Fi" }),
    );
    const panel = screen.getByRole("dialog", { name: "Wi-Fi" });
    expect(panel).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(
      container.querySelector(".buddy-screen")?.getAttribute("data-theme"),
    ).toBe("light");
  });

  it("switches between light and dark", async () => {
    const onTheme = vi.fn(() => Promise.resolve());
    const { rerender, container } = render(BuddyScreen, {
      model: ready(),
      onTheme,
    });
    await fireEvent.click(screen.getByRole("button", { name: "Dark theme" }));
    expect(onTheme).toHaveBeenCalledWith("dark");
    await rerender({ model: ready({ theme: "dark" }), onTheme });
    expect(
      container.querySelector(".buddy-screen")?.getAttribute("data-theme"),
    ).toBe("dark");
    await fireEvent.click(screen.getByRole("button", { name: "Light theme" }));
    expect(onTheme).toHaveBeenLastCalledWith("light");
  });

  it("uses safe defaults for Wi-Fi when no handlers are given", async () => {
    render(BuddyScreen, {
      model: ready({ network: { ssid: "", internet: "none", pin_set: true } }),
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "Wi-Fi: No Wi-Fi" }),
    );
    expect(
      await screen.findByText("No Wi-Fi networks found nearby."),
    ).toBeTruthy();
  });
});

it("refuses to join when no join handler is given", async () => {
  render(BuddyScreen, {
    model: viewModel({
      ...emptySnapshot("idle"),
      network: { ssid: "", internet: "none", pin_set: true },
    }),
    onScan: () =>
      Promise.resolve([
        { ssid: "Cafe", signal: 40, secure: false, active: false },
      ]),
  });
  await fireEvent.click(
    screen.getByRole("button", { name: "Wi-Fi: No Wi-Fi" }),
  );
  await fireEvent.click(await screen.findByRole("button", { name: /^Cafe/ }));
  for (const digit of "1234")
    await fireEvent.click(screen.getByRole("button", { name: digit }));
  await fireEvent.click(screen.getByRole("button", { name: "Join" }));
  expect(await screen.findByText(/Could not join Cafe/)).toBeTruthy();
});

describe("pairing a phone from the screen", () => {
  it("opens the panel, shows the code and forgets it on close", async () => {
    const onCode = vi.fn().mockResolvedValue({
      ok: true,
      url: "blob:qr",
      expiresAt: 1_700_000_000_000,
    });
    const onCodeClosed = vi.fn();
    render(BuddyScreen, {
      model: viewModel({
        ...emptySnapshot("idle"),
        network: { ssid: "Home", internet: "full", pin_set: true },
      }),
      onCode,
      onCodeClosed,
    });
    await fireEvent.click(screen.getByRole("button", { name: "Pair a phone" }));
    const panel = screen.getByRole("dialog", { name: "Pair" });
    expect(panel).toBeTruthy();
    for (const digit of "4829")
      await fireEvent.click(screen.getByRole("button", { name: digit }));
    await fireEvent.click(
      screen.getByRole("button", { name: "Show the code" }),
    );
    expect(
      await screen.findByRole("img", { name: "Setup code to scan" }),
    ).toBeTruthy();
    expect(onCode).toHaveBeenCalledWith("lan", "4829");
    await fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Pair" })).toBeNull();
    // Closing is what tells the screen to let go of the image.
    expect(onCodeClosed).toHaveBeenCalledTimes(1);
  });

  it("shows no code when no handler is given", async () => {
    render(BuddyScreen, {
      model: viewModel({
        ...emptySnapshot("idle"),
        network: { ssid: "Home", internet: "full", pin_set: true },
      }),
    });
    await fireEvent.click(screen.getByRole("button", { name: "Pair a phone" }));
    for (const digit of "4829")
      await fireEvent.click(screen.getByRole("button", { name: digit }));
    await fireEvent.click(
      screen.getByRole("button", { name: "Show the code" }),
    );
    expect(await screen.findByText(/Could not show a code/)).toBeTruthy();
    // Closing with no handler is still allowed, and still closes.
    await fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "Pair" })).toBeNull();
  });
});
