import { describe, expect, it } from "vitest";
import { parseJoin, parseNetworks, validPassword } from "./wifi";

const home = { ssid: "Home", signal: 80, secure: true, active: true };

describe("Wi-Fi replies from the agent", () => {
  it("accepts well-formed networks and join results", () => {
    expect(parseNetworks({ networks: [home] })).toEqual([home]);
    expect(parseJoin({ ok: true })).toEqual({ ok: true });
    for (const reason of ["pin", "locked", "failed"])
      expect(parseJoin({ ok: false, reason })).toEqual({ ok: false, reason });
  });

  it.each([
    null,
    [],
    { networks: null },
    { networks: [], extra: 1 },
    { networks: Array(21).fill(home) },
    { networks: [{ ...home, ssid: "" }] },
    { networks: [{ ...home, ssid: "x".repeat(33) }] },
    { networks: [{ ...home, signal: 101 }] },
    { networks: [{ ...home, signal: -1 }] },
    { networks: [{ ...home, signal: 1.5 }] },
    { networks: [{ ...home, secure: "yes" }] },
    { networks: [{ ...home, active: 1 }] },
    { networks: [{ ...home, extra: true }] },
    { networks: [null] },
  ])("rejects a malformed list %j", (value) => {
    expect(() => parseNetworks(value)).toThrow();
  });

  it.each([
    null,
    { ok: true, extra: 1 },
    { ok: false },
    { ok: false, reason: "other" },
    { ok: "yes" },
  ])("rejects a malformed join reply %j", (value) => {
    expect(() => parseJoin(value)).toThrow();
  });

  it("checks Wi-Fi passwords the way WPA does", () => {
    expect(validPassword("correct horse")).toBe(true);
    expect(validPassword("a".repeat(64).replace(/a/g, "f"))).toBe(true);
    expect(validPassword("short")).toBe(false);
    expect(validPassword("z".repeat(64))).toBe(false);
    expect(validPassword("tab\tinside!")).toBe(false);
  });
});
