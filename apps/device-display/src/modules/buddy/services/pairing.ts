import { setupRefusals, type SetupRefusal } from "../domain/display";

/** The agent's refusal, checked field by field like every other screen reply. */
export function parseRefusal(value: unknown): SetupRefusal {
  if (
    typeof value !== "object" ||
    value === null ||
    Array.isArray(value) ||
    Object.keys(value).length !== 1
  )
    throw new Error("Invalid setup reply");
  const { reason } = value as { reason?: unknown };
  if (
    typeof reason !== "string" ||
    !(setupRefusals as readonly string[]).includes(reason)
  )
    throw new Error("Invalid setup reply");
  return reason as SetupRefusal;
}

/** What the screen says about a refusal: one sentence, and what to do next. */
export function refusalMessage(reason: SetupRefusal): string {
  switch (reason) {
    case "pin":
      return "That PIN is not right.";
    case "locked":
      return "Too many wrong PINs. Try again in a few minutes.";
    case "clock":
      return "Buddy is not ready yet. Try again in a minute.";
    case "unavailable":
      return "This Buddy cannot show that code.";
    default:
      return "Could not show a code. Try again.";
  }
}
