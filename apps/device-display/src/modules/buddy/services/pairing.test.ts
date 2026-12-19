import { describe, expect, it } from "vitest";
import { parseRefusal, refusalMessage } from "./pairing";
import { setupRefusals } from "../domain/display";

describe("the Buddy's refusal to show a setup code", () => {
  it("accepts exactly the reasons the agent can send", () => {
    for (const reason of setupRefusals)
      expect(parseRefusal({ reason })).toBe(reason);
  });

  it("refuses anything else, rather than showing a code that is not there", () => {
    for (const value of [
      null,
      undefined,
      "pin",
      42,
      ["pin"],
      {},
      { reason: "pin", extra: 1 },
      { reason: "nonsense" },
      { reason: 7 },
      { Reason: "pin" },
    ])
      expect(() => parseRefusal(value)).toThrow();
  });

  it("says one thing per reason, and what to do about it", () => {
    const said = setupRefusals.map(refusalMessage);
    expect(new Set(said).size).toBeGreaterThan(3);
    expect(refusalMessage("pin")).toContain("not right");
    expect(refusalMessage("locked")).toContain("few minutes");
    expect(refusalMessage("clock")).toContain("not ready");
    expect(refusalMessage("unavailable")).toContain("cannot");
    expect(refusalMessage("payload")).toBe(refusalMessage("failed"));
    for (const message of said) expect(message).not.toContain("vfp_");
  });
});
