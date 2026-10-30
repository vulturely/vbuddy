import { describe, expect, it, vi } from "vitest";
import { parseSnapshot } from "./snapshot";
import { consumeDisplayToken } from "./token";
import { emptySnapshot, offlineView, viewModel } from "./view-model";
import { displayStates } from "../domain/display";

const message = {
  id: "question-1",
  role: "user",
  text: "Why do onions have layers?",
};
const snapshot = {
  version: 2,
  state: "idle",
  messages: [message],
  wake_word: "hey buddy",
  volume: 40,
  mute: "none",
  camera: "off",
  preview: false,
  network: { ssid: "", internet: "unknown", pin_set: false },
  theme: "light",
};

describe("authenticated display snapshot validation", () => {
  it("accepts bounded plain text and never turns markup into executable content", () => {
    const text = '<img src=x onerror="alert(1)">';
    expect(
      parseSnapshot(
        JSON.stringify({ ...snapshot, messages: [{ ...message, text }] }),
      ).messages[0].text,
    ).toBe(text);
    expect(
      parseSnapshot(
        JSON.stringify({
          ...snapshot,
          messages: Array.from({ length: 8 }, (_, id) => ({
            ...message,
            id: String(id),
          })),
        }),
      ).messages,
    ).toHaveLength(8);
  });

  it.each([
    null,
    [],
    {},
    { ...snapshot, version: 1 },
    { ...snapshot, wake_word: 1 },
    { ...snapshot, wake_word: "x".repeat(65) },
    { ...snapshot, volume: 101 },
    { ...snapshot, volume: -1 },
    { ...snapshot, volume: 4.5 },
    { ...snapshot, mute: "child" },
    { ...snapshot, camera: "recording" },
    { ...snapshot, preview: "yes" },
    { ...snapshot, state: "thinking" },
    { ...snapshot, messages: null },
    { ...snapshot, extra: true },
    { ...snapshot, messages: Array(9).fill(message) },
  ])("rejects malformed envelope %j", (value) => {
    expect(() => parseSnapshot(JSON.stringify(value))).toThrow();
  });

  it.each([
    null,
    [],
    {},
    { ...message, id: "" },
    { ...message, id: 1 },
    { ...message, id: "x".repeat(129) },
    { ...message, role: "system" },
    { ...message, text: null },
    { ...message, html: "unsafe" },
  ])("rejects malformed message %j", (value) => {
    expect(() =>
      parseSnapshot(JSON.stringify({ ...snapshot, messages: [value] })),
    ).toThrow();
  });

  it("rejects reused message IDs and counts per-message UTF-8 bytes", () => {
    expect(() =>
      parseSnapshot(
        JSON.stringify({ ...snapshot, messages: [message, message] }),
      ),
    ).toThrow();
    expect(
      parseSnapshot(
        JSON.stringify({
          ...snapshot,
          messages: [{ ...message, text: "é".repeat(4000) }],
        }),
      ).messages[0].text,
    ).toHaveLength(4000);
    expect(() =>
      parseSnapshot(
        JSON.stringify({
          ...snapshot,
          messages: [{ ...message, text: "😀".repeat(2001) }],
        }),
      ),
    ).toThrow();
    expect(
      parseSnapshot(
        JSON.stringify({
          ...snapshot,
          messages: [
            { ...message, text: "a".repeat(8000) },
            { ...message, id: "second", text: "b".repeat(8000) },
          ],
        }),
      ).messages,
    ).toHaveLength(2);
    expect(() => parseSnapshot("not JSON")).toThrow();
  });

  it.each(["offline", "muted"])(
    "discards private messages for %s before presentation",
    (state) => {
      expect(
        parseSnapshot(JSON.stringify({ ...snapshot, state })).messages,
      ).toEqual([]);
    },
  );

  it("provides honest captions for every state, with no invented approval or activity", () => {
    for (const state of displayStates) {
      const model = viewModel({
        ...emptySnapshot("idle"),
        state,
        messages: [{ ...message, role: "user" }],
      });
      expect(model.title.length).toBeGreaterThan(0);
      expect(model.status.length).toBeGreaterThan(0);
      expect(model.messages).toHaveLength(
        ["offline", "muted"].includes(state) ? 0 : 1,
      );
    }
    expect(
      viewModel({ ...emptySnapshot("idle"), state: "waiting", messages: [] })
        .title,
    ).toBe("Waiting for an answer");
    expect(offlineView().messages).toEqual([]);
  });
});

describe("fragment capability consumption", () => {
  it("consumes a valid capability once and removes it without creating history", () => {
    const history = { replaceState: vi.fn() };
    const token = "ab".repeat(32);
    expect(
      consumeDisplayToken(
        { hash: "#token=" + token, pathname: "/", search: "?screen=buddy" },
        history,
      ),
    ).toBe(token);
    expect(history.replaceState).toHaveBeenCalledWith(
      null,
      "",
      "/?screen=buddy",
    );
  });

  it.each([
    "",
    "#token=short",
    "#token=" + "g".repeat(64),
    "#token=" + "a".repeat(64) + "&extra=1",
  ])("rejects malformed capabilities and strips present fragments", (hash) => {
    const history = { replaceState: vi.fn() };
    expect(
      consumeDisplayToken({ hash, pathname: "/", search: "" }, history),
    ).toBe("");
    expect(history.replaceState).toHaveBeenCalledTimes(hash ? 1 : 0);
  });
});

describe("screen status for controls", () => {
  it("names a parent's mute, hides offline details and shows a frame only while watched", () => {
    const parent = viewModel({
      ...emptySnapshot("muted"),
      mute: "parent",
      wake_word: "hey buddy",
    });
    expect(parent.caption).toBe("A grown-up paused listening.");
    expect(parent.wakeWord).toBe("hey buddy");
    const own = viewModel({ ...emptySnapshot("muted"), mute: "screen" });
    expect(own.caption).toBe("Listening is paused.");
    const offline = viewModel(
      { ...emptySnapshot("offline"), wake_word: "hey buddy", camera: "on" },
      "blob:x",
    );
    expect(offline.wakeWord).toBe("");
    expect(offline.camera).toBe("off");
    expect(offline.preview).toBe("");
    expect(
      viewModel(
        { ...emptySnapshot("idle"), camera: "on", preview: true },
        "blob:x",
      ).preview,
    ).toBe("");
    expect(
      viewModel(
        { ...emptySnapshot("idle"), camera: "watching", preview: true },
        "blob:x",
      ).preview,
    ).toBe("blob:x");
    expect(
      parseSnapshot(
        JSON.stringify({ ...snapshot, camera: "watching", preview: true }),
      ).camera,
    ).toBe("watching");
  });
});

describe("network and theme status", () => {
  it.each([
    { ...snapshot, network: null },
    { ...snapshot, network: { ssid: "Home", internet: "full" } },
    {
      ...snapshot,
      network: { ssid: "x".repeat(33), internet: "full", pin_set: true },
    },
    {
      ...snapshot,
      network: { ssid: "Home", internet: "maybe", pin_set: true },
    },
    { ...snapshot, network: { ssid: "Home", internet: "full", pin_set: 1 } },
    { ...snapshot, theme: "blue" },
  ])("rejects %j", (value) => {
    expect(() => parseSnapshot(JSON.stringify(value))).toThrow();
  });

  it("presents the network and theme", () => {
    const model = viewModel({
      ...emptySnapshot("idle"),
      network: { ssid: "Home", internet: "none", pin_set: true },
      theme: "dark",
    });
    expect(model.network).toEqual({
      ssid: "Home",
      internet: "none",
      pinSet: true,
    });
    expect(model.theme).toBe("dark");
    expect(offlineView("dark").theme).toBe("dark");
  });
});
