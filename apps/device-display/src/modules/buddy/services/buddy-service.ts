import type {
  BuddyViewModel,
  JoinResult,
  ScreenControl,
  SetupKind,
  SetupResult,
  Snapshot,
  Theme,
  WifiNetwork,
} from "../domain/display";
import { parseJoin, parseNetworks } from "./wifi";
import { parseRefusal } from "./pairing";
import type {
  DisplayRepository,
  VisibilitySource,
} from "../ports/display-repository";
import { parseSnapshot } from "./snapshot";
import { offlineView, viewModel } from "./view-model";

type Timer = ReturnType<typeof setTimeout>;
export type ObjectUrls = Pick<
  typeof URL,
  "createObjectURL" | "revokeObjectURL"
>;

export class BuddyService {
  private model = offlineView();
  private listeners = new Set<(model: BuddyViewModel) => void>();
  private running = false;
  private pending = false;
  private epoch = 0;
  private controller: AbortController | null = null;
  private pollTimer: Timer | undefined;
  private deadline: Timer | undefined;
  private staleTimer: Timer | undefined;
  private snapshot: Snapshot | null = null;
  private previewUrl = "";
  private previewing = false;
  /** The QR being shown, held only so it can be revoked when it goes away. */
  private setupUrl = "";

  constructor(
    private readonly repository: DisplayRepository,
    private readonly token: string,
    private readonly visibility: VisibilitySource = document,
    private readonly urls: ObjectUrls = URL,
  ) {}

  /** Mutes listening from the screen. */
  mute(): Promise<void> {
    return this.control({ action: "mute" });
  }

  /** Undoes a mute made at the screen; a parent's mute stays. */
  unmute(): Promise<void> {
    return this.control({ action: "unmute" });
  }

  setTheme(theme: Theme): Promise<void> {
    return this.control({ action: "theme", theme });
  }

  async scanWifi(): Promise<WifiNetwork[]> {
    this.requireToken();
    return parseNetworks(
      await this.repository.wifi(this.token, { action: "wifi_scan" }),
    );
  }

  /** Joins a network once the hub accepts the PIN; the password is never kept. */
  async joinWifi(
    ssid: string,
    password: string | null,
    pin: string,
  ): Promise<JoinResult> {
    this.requireToken();
    return parseJoin(
      await this.repository.wifi(this.token, {
        action: "wifi_join",
        ssid,
        password,
        pin,
      }),
    );
  }

  /**
   * Asks the Buddy for a setup code and hands back the QR to show.
   *
   * The code itself never arrives here: the agent renders it and sends an image, so
   * nothing in the screen's own memory holds the secret.
   */
  async setupCode(kind: SetupKind, pin: string): Promise<SetupResult> {
    this.requireToken();
    const reply = await this.repository.pairing(this.token, {
      action: "setup_code",
      kind,
      pin,
    });
    if ("refusal" in reply)
      return { ok: false, reason: parseRefusal(reply.refusal) };
    this.clearSetupCode();
    this.setupUrl = this.urls.createObjectURL(reply.image);
    return { ok: true, url: this.setupUrl, expiresAt: reply.expiresAt };
  }

  /** Forgets the QR, so a code stops being on the screen when the panel closes. */
  clearSetupCode(): void {
    if (!this.setupUrl) return;
    this.urls.revokeObjectURL(this.setupUrl);
    this.setupUrl = "";
  }

  private requireToken(): void {
    if (!/^[a-f0-9]{64}$/i.test(this.token))
      throw new Error("Display unavailable");
  }

  setVolume(level: number): Promise<void> {
    const rounded = Math.round(level);
    if (!Number.isFinite(rounded) || rounded < 0 || rounded > 100)
      return Promise.reject(new Error("Volume must be 0 to 100"));
    return this.control({ action: "volume", level: rounded });
  }

  private async control(control: ScreenControl): Promise<void> {
    this.requireToken();
    await this.repository.control(this.token, control);
  }

  subscribe(listener: (model: BuddyViewModel) => void): () => void {
    this.listeners.add(listener);
    listener(this.model);
    return () => {
      this.listeners.delete(listener);
    };
  }

  start(): void {
    if (this.running) return;
    this.running = true;
    this.visibility.addEventListener(
      "visibilitychange",
      this.visibilityChanged,
    );
    this.visibilityChanged();
  }

  stop(): void {
    this.running = false;
    this.clearSetupCode();
    this.visibility.removeEventListener(
      "visibilitychange",
      this.visibilityChanged,
    );
    this.invalidate();
  }

  private publish(model: BuddyViewModel): void {
    if (JSON.stringify(model) === JSON.stringify(this.model)) return;
    this.model = model;
    for (const listener of this.listeners) listener(model);
  }

  private invalidate(): void {
    this.epoch += 1;
    this.controller?.abort();
    clearTimeout(this.pollTimer);
    clearTimeout(this.deadline);
    clearTimeout(this.staleTimer);
    const theme = this.snapshot?.theme ?? this.model.theme;
    this.snapshot = null;
    this.setPreview("");
    this.publish(offlineView(theme));
  }

  private setPreview(url: string): void {
    if (this.previewUrl) this.urls.revokeObjectURL(this.previewUrl);
    this.previewUrl = url;
  }

  /** Fetches the frame a parent is watching, one request at a time. */
  private async refreshPreview(epoch: number): Promise<void> {
    if (this.previewing) return;
    this.previewing = true;
    const controller = new AbortController();
    const deadline = setTimeout(() => controller.abort(), 1000);
    try {
      const frame = await this.repository.preview(
        this.token,
        controller.signal,
      );
      if (epoch !== this.epoch || !this.snapshot) return;
      this.setPreview(frame ? this.urls.createObjectURL(frame) : "");
      this.publish(viewModel(this.snapshot, this.previewUrl));
    } catch {
      // A missed frame keeps the last one until the next poll.
    } finally {
      clearTimeout(deadline);
      this.previewing = false;
    }
  }

  private visibilityChanged = (): void => {
    if (this.visibility.hidden) this.invalidate();
    else void this.poll();
  };

  private async poll(): Promise<void> {
    if (
      !this.running ||
      this.pending ||
      this.visibility.hidden ||
      !/^[a-f0-9]{64}$/i.test(this.token)
    )
      return;
    this.pending = true;
    const epoch = this.epoch;
    const controller = new AbortController();
    this.controller = controller;
    this.deadline = setTimeout(() => this.invalidate(), 1000);
    try {
      const body = await this.repository.read(this.token, controller.signal);
      if (!this.running || this.visibility.hidden || epoch !== this.epoch)
        return;
      const snapshot = parseSnapshot(body);
      this.snapshot = snapshot;
      if (snapshot.camera !== "watching" || !snapshot.preview)
        this.setPreview("");
      this.publish(viewModel(snapshot, this.previewUrl));
      if (snapshot.camera === "watching" && snapshot.preview)
        void this.refreshPreview(epoch);
      clearTimeout(this.staleTimer);
      this.staleTimer = setTimeout(() => this.invalidate(), 1500);
    } catch {
      if (epoch === this.epoch) this.invalidate();
    } finally {
      clearTimeout(this.deadline);
      this.controller = null;
      this.pending = false;
      if (this.running && !this.visibility.hidden)
        this.pollTimer = setTimeout(() => {
          void this.poll();
        }, 500);
    }
  }
}
