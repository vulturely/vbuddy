import type { BuddyViewModel, DisplayState, Snapshot } from "../domain/display";

const copy: Record<DisplayState, readonly [string, string, string]> = {
  idle: [
    "Hi, I’m Buddy.",
    "A little company. A world of questions.",
    "Ready when you are",
  ],
  listening: ["I’m listening.", "Take your time. I’m right here.", "Listening"],
  speaking: [
    "A little answer, for you.",
    "Let’s make sense of things together.",
    "Buddy is speaking",
  ],
  waiting: [
    "Waiting for an answer",
    "One little question at a time.",
    "Waiting for an answer",
  ],
  muted: ["A little quiet time.", "Listening is paused.", "Microphone muted"],
  offline: [
    "Still here, little friend.",
    "Waiting for a secure connection.",
    "Offline",
  ],
  live: [
    "A familiar voice is here.",
    "Your live conversation is connected.",
    "Live conversation",
  ],
};

export function viewModel(snapshot: Snapshot, preview = ""): BuddyViewModel {
  const [title, caption, status] = copy[snapshot.state];
  return {
    state: snapshot.state,
    title,
    caption:
      snapshot.state === "muted" && snapshot.mute === "parent"
        ? "A grown-up paused listening."
        : caption,
    status,
    messages:
      snapshot.state === "muted" || snapshot.state === "offline"
        ? []
        : snapshot.messages,
    wakeWord: snapshot.state === "offline" ? "" : snapshot.wake_word,
    volume: snapshot.volume,
    mute: snapshot.mute,
    camera: snapshot.state === "offline" ? "off" : snapshot.camera,
    preview: snapshot.camera === "watching" && snapshot.preview ? preview : "",
    network: {
      ssid: snapshot.network.ssid,
      internet: snapshot.network.internet,
      pinSet: snapshot.network.pin_set,
    },
    theme: snapshot.theme,
  };
}
export function emptySnapshot(state: Snapshot["state"]): Snapshot {
  return {
    version: 2,
    state,
    messages: [],
    wake_word: "",
    volume: 0,
    mute: "none",
    camera: "off",
    preview: false,
    network: { ssid: "", internet: "unknown", pin_set: false },
    theme: "light",
  };
}
/** Offline keeps the chosen theme so the screen does not flash light. */
export function offlineView(
  theme: Snapshot["theme"] = "light",
): BuddyViewModel {
  return viewModel({ ...emptySnapshot("offline"), theme });
}
