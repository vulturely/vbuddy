import {
  cameraStates,
  displayStates,
  internetStates,
  muteSources,
  themes,
  type Message,
  type Snapshot,
} from "../domain/display";

function network(value: unknown): Snapshot["network"] {
  if (
    !record(value, ["ssid", "internet", "pin_set"]) ||
    typeof value.ssid !== "string" ||
    new TextEncoder().encode(value.ssid).byteLength > 32 ||
    !internetStates.includes(
      value.internet as Snapshot["network"]["internet"],
    ) ||
    typeof value.pin_set !== "boolean"
  )
    throw new Error("Invalid network status");
  return {
    ssid: value.ssid,
    internet: value.internet as Snapshot["network"]["internet"],
    pin_set: value.pin_set,
  };
}

function record(
  value: unknown,
  fields: readonly string[],
): value is Record<string, unknown> {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    Object.keys(value).length === fields.length &&
    fields.every((field) => Object.hasOwn(value, field))
  );
}

export function parseSnapshot(body: string): Snapshot {
  const value: unknown = JSON.parse(body);
  if (
    !record(value, [
      "version",
      "state",
      "messages",
      "wake_word",
      "volume",
      "mute",
      "camera",
      "preview",
      "network",
      "theme",
    ]) ||
    value.version !== 2 ||
    !displayStates.includes(value.state as Snapshot["state"]) ||
    typeof value.wake_word !== "string" ||
    new TextEncoder().encode(value.wake_word).byteLength > 64 ||
    !Number.isInteger(value.volume) ||
    (value.volume as number) < 0 ||
    (value.volume as number) > 100 ||
    !muteSources.includes(value.mute as Snapshot["mute"]) ||
    !cameraStates.includes(value.camera as Snapshot["camera"]) ||
    typeof value.preview !== "boolean" ||
    !themes.includes(value.theme as Snapshot["theme"]) ||
    !Array.isArray(value.messages) ||
    value.messages.length > 8
  )
    throw new Error("Invalid display snapshot");
  const ids = new Set<string>();
  const messages: Message[] = value.messages.map((message: unknown) => {
    if (
      !record(message, ["id", "role", "text"]) ||
      typeof message.id !== "string" ||
      message.id.length === 0 ||
      new TextEncoder().encode(message.id).byteLength > 128 ||
      ids.has(message.id) ||
      !["user", "buddy"].includes(message.role as string) ||
      typeof message.text !== "string"
    ) {
      throw new Error("Invalid display message");
    }
    ids.add(message.id);
    if (new TextEncoder().encode(message.text).byteLength > 8000)
      throw new Error("Display text exceeds limit");
    return {
      id: message.id,
      role: message.role as Message["role"],
      text: message.text,
    };
  });
  const state = value.state as Snapshot["state"];
  return {
    version: 2,
    state,
    messages: state === "muted" || state === "offline" ? [] : messages,
    wake_word: value.wake_word,
    volume: value.volume as number,
    mute: value.mute as Snapshot["mute"],
    camera: value.camera as Snapshot["camera"],
    preview: value.preview,
    network: network(value.network),
    theme: value.theme as Snapshot["theme"],
  };
}
