import type { JoinResult, WifiNetwork } from "../domain/display";

function plain(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Nearby networks from the agent, checked field by field. */
export function parseNetworks(value: unknown): WifiNetwork[] {
  if (
    !plain(value) ||
    Object.keys(value).length !== 1 ||
    !Array.isArray(value.networks) ||
    value.networks.length > 20
  )
    throw new Error("Invalid Wi-Fi list");
  return value.networks.map((network: unknown) => {
    if (
      !plain(network) ||
      Object.keys(network).length !== 4 ||
      typeof network.ssid !== "string" ||
      network.ssid.length === 0 ||
      new TextEncoder().encode(network.ssid).byteLength > 32 ||
      !Number.isInteger(network.signal) ||
      (network.signal as number) < 0 ||
      (network.signal as number) > 100 ||
      typeof network.secure !== "boolean" ||
      typeof network.active !== "boolean"
    )
      throw new Error("Invalid Wi-Fi network");
    return {
      ssid: network.ssid,
      signal: network.signal as number,
      secure: network.secure,
      active: network.active,
    };
  });
}

export function parseJoin(value: unknown): JoinResult {
  if (plain(value) && value.ok === true && Object.keys(value).length === 1)
    return { ok: true };
  if (
    plain(value) &&
    value.ok === false &&
    Object.keys(value).length === 2 &&
    (value.reason === "pin" ||
      value.reason === "locked" ||
      value.reason === "failed")
  )
    return { ok: false, reason: value.reason };
  throw new Error("Invalid Wi-Fi reply");
}

/** WPA: 8 to 63 printable characters, or a 64-digit hex key. */
export function validPassword(password: string): boolean {
  return (
    (password.length >= 8 &&
      password.length <= 63 &&
      /^[\x20-\x7e]+$/.test(password)) ||
    /^[0-9a-fA-F]{64}$/.test(password)
  );
}
