// Updates for the desktop app (ADR 0055). The Tauri updater reads
// releases/latest/download/latest.json from GitHub, checks the installer's
// Ed25519 signature against the public key in tauri.conf.json, and runs it.
//
// The app checks once, quietly, after it starts, and when asked in Settings →
// About. A found update downloads in the background; installing it waits for
// the person to press "Restart to update", and never happens while a turn is
// running: the installer closes the app, and with it the engines.

import { check, type Update } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';

export type UpdateState =
  | { phase: 'idle' }
  | { phase: 'store' }
  | { phase: 'checking' }
  | { phase: 'current' }
  | { phase: 'downloading'; version: string; got: number; total: number | null }
  | { phase: 'ready'; version: string; notes: string }
  | { phase: 'installing'; version: string }
  | { phase: 'error'; message: string; manual: boolean };

/** What the updater needs from Tauri; tests pass fakes. */
export interface UpdaterDeps {
  check: () => Promise<Pick<Update, 'version' | 'body' | 'download' | 'install'> | null>;
  relaunch: () => Promise<void>;
}

const tauriDeps: UpdaterDeps = { check, relaunch };

export class Updater {
  state: UpdateState = { phase: 'idle' };
  private found: Awaited<ReturnType<UpdaterDeps['check']>> = null;

  constructor(
    private readonly changed: () => void,
    private readonly deps: UpdaterDeps = tauriDeps,
  ) {}

  /** The Microsoft Store updates this copy; it must not update itself. */
  leaveToStore(): void {
    this.set({ phase: 'store' });
  }

  private set(state: UpdateState): void {
    this.state = state;
    this.changed();
  }

  /**
   * Looks for a newer release and downloads it. `manual` is a press of
   * "Check for updates": only then are "up to date" and errors worth showing.
   */
  async check(manual: boolean): Promise<void> {
    const phase = this.state.phase;
    if (phase === 'store' || phase === 'checking' || phase === 'downloading' || phase === 'installing') return;
    if (phase === 'ready') {
      if (manual) this.changed();
      return;
    }
    this.set({ phase: 'checking' });
    try {
      const update = await this.deps.check();
      if (!update) {
        this.set({ phase: 'current' });
        return;
      }
      this.found = update;
      let got = 0;
      let total: number | null = null;
      this.set({ phase: 'downloading', version: update.version, got, total });
      await update.download((event) => {
        if (event.event === 'Started') total = event.data.contentLength ?? null;
        else if (event.event === 'Progress') got += event.data.chunkLength;
        else return;
        this.set({ phase: 'downloading', version: update.version, got, total });
      });
      this.set({ phase: 'ready', version: update.version, notes: update.body ?? '' });
    } catch (error) {
      this.found = null;
      this.set({ phase: 'error', message: error instanceof Error ? error.message : String(error), manual });
    }
  }

  /**
   * Installs the downloaded update and restarts. Refuses while `busy` (a turn
   * is running), so the person is never cut off mid-turn. Returns whether it
   * went ahead.
   */
  async restart(busy: boolean): Promise<boolean> {
    if (busy || this.state.phase !== 'ready' || !this.found) return false;
    const version = this.state.version;
    this.set({ phase: 'installing', version });
    try {
      // On Windows the installer closes the app itself; relaunch covers the rest.
      await this.found.install();
      await this.deps.relaunch();
      return true;
    } catch (error) {
      this.set({ phase: 'error', message: error instanceof Error ? error.message : String(error), manual: true });
      return false;
    }
  }
}
