import type {
  PairingRequest,
  ScreenControl,
  WifiRequest,
} from "../domain/display";

export interface DisplayRepository {
  read(token: string, signal: AbortSignal): Promise<string>;
  /** The live-view frame a parent is watching, or null when there is none. */
  preview(token: string, signal: AbortSignal): Promise<Blob | null>;
  control(token: string, control: ScreenControl): Promise<void>;
  /** Scans or joins Wi-Fi; resolves to the agent's JSON reply. */
  wifi(token: string, request: WifiRequest): Promise<unknown>;
  /** Asks for a setup code: the QR as an image, or the agent's refusal to check. */
  pairing(
    token: string,
    request: PairingRequest,
  ): Promise<{ image: Blob; expiresAt: number } | { refusal: unknown }>;
}
export type VisibilitySource = Pick<
  Document,
  "hidden" | "addEventListener" | "removeEventListener"
>;
