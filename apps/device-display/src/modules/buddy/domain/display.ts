export const displayStates = [
  "idle",
  "listening",
  "speaking",
  "waiting",
  "muted",
  "offline",
  "live",
] as const;
export type DisplayState = (typeof displayStates)[number];
/** Who turned listening off; only a screen mute can be undone at the screen. */
export const muteSources = ["none", "parent", "screen"] as const;
export type MuteSource = (typeof muteSources)[number];
export const cameraStates = ["off", "on", "watching"] as const;
export type CameraState = (typeof cameraStates)[number];
export const internetStates = ["full", "limited", "none", "unknown"] as const;
export type Internet = (typeof internetStates)[number];
export const themes = ["light", "dark"] as const;
export type Theme = (typeof themes)[number];
export interface NetworkView {
  readonly ssid: string;
  readonly internet: Internet;
  readonly pin_set: boolean;
}
export interface WifiNetwork {
  readonly ssid: string;
  readonly signal: number;
  readonly secure: boolean;
  readonly active: boolean;
}
/** Why joining did not happen: wrong (or no) PIN, too many tries, or the network refused. */
export type JoinFailure = "pin" | "locked" | "failed";
export type JoinResult =
  { readonly ok: true } | { readonly ok: false; readonly reason: JoinFailure };
/** Which code a parent asked for: redeemed at home, or through the family server. */
export type SetupKind = "lan" | "relay";
/** Why the Buddy would not show a code, as the hub refused it. */
export const setupRefusals = [
  "pin",
  "locked",
  "clock",
  "unavailable",
  "payload",
  "failed",
] as const;
export type SetupRefusal = (typeof setupRefusals)[number];
export interface PairingRequest {
  readonly action: "setup_code";
  readonly kind: SetupKind;
  readonly pin: string;
}
/** The QR to show, or the one thing a parent can do about not having one. */
export type SetupResult =
  | { readonly ok: true; readonly url: string; readonly expiresAt: number }
  | { readonly ok: false; readonly reason: SetupRefusal };
export interface Message {
  readonly id: string;
  readonly role: "user" | "buddy";
  readonly text: string;
}
export interface Snapshot {
  readonly version: 2;
  readonly state: DisplayState;
  readonly messages: readonly Message[];
  readonly wake_word: string;
  readonly volume: number;
  readonly mute: MuteSource;
  readonly camera: CameraState;
  readonly preview: boolean;
  readonly network: NetworkView;
  readonly theme: Theme;
}
export interface BuddyViewModel {
  readonly state: DisplayState;
  readonly title: string;
  readonly caption: string;
  readonly status: string;
  readonly messages: readonly Message[];
  readonly wakeWord: string;
  readonly volume: number;
  readonly mute: MuteSource;
  readonly camera: CameraState;
  /** An object URL of the frame a parent is watching, while they watch. */
  readonly preview: string;
  readonly network: {
    readonly ssid: string;
    readonly internet: Internet;
    readonly pinSet: boolean;
  };
  readonly theme: Theme;
}
/** The only requests the screen can make. */
export type ScreenControl =
  | { readonly action: "mute" }
  | { readonly action: "unmute" }
  | { readonly action: "volume"; readonly level: number }
  | { readonly action: "theme"; readonly theme: Theme };
export type WifiRequest =
  | { readonly action: "wifi_scan" }
  | {
      readonly action: "wifi_join";
      readonly ssid: string;
      readonly password: string | null;
      readonly pin: string;
    };
