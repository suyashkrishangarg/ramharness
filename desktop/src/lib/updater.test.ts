import { describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/plugin-updater', () => ({ check: vi.fn() }));
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch: vi.fn() }));

import { Updater, type UpdaterDeps } from './updater';

function fakeUpdate(version = '0.3.3') {
  return {
    version,
    body: 'Notes',
    download: vi.fn(async (on?: (e: never) => void) => {
      on?.({ event: 'Started', data: { contentLength: 10 } } as never);
      on?.({ event: 'Progress', data: { chunkLength: 10 } } as never);
      on?.({ event: 'Finished' } as never);
    }),
    install: vi.fn(async () => undefined),
  };
}

function updater(found: ReturnType<typeof fakeUpdate> | null | Error) {
  const deps: UpdaterDeps = {
    check: vi.fn(async () => {
      if (found instanceof Error) throw found;
      return found as never;
    }),
    relaunch: vi.fn(async () => undefined),
  };
  return { u: new Updater(() => undefined, deps), deps };
}

describe('desktop updates', () => {
  it('downloads a newer release and waits to be told to restart', async () => {
    const update = fakeUpdate();
    const { u, deps } = updater(update);
    await u.check(false);
    expect(u.state).toEqual({ phase: 'ready', version: '0.3.3', notes: 'Notes' });
    expect(update.download).toHaveBeenCalledOnce();
    expect(update.install).not.toHaveBeenCalled();
    expect(deps.relaunch).not.toHaveBeenCalled();
  });

  it('never installs while a turn is running', async () => {
    const update = fakeUpdate();
    const { u, deps } = updater(update);
    await u.check(false);
    expect(await u.restart(true)).toBe(false);
    expect(update.install).not.toHaveBeenCalled();
    expect(u.state.phase).toBe('ready');
    expect(await u.restart(false)).toBe(true);
    expect(update.install).toHaveBeenCalledOnce();
    expect(deps.relaunch).toHaveBeenCalledOnce();
  });

  it('says so when it could not be installed, and can be tried again', async () => {
    const update = fakeUpdate();
    const { u, deps } = updater(update);
    await u.check(false);
    update.install.mockRejectedValueOnce(new Error('a password is required'));
    expect(await u.restart(false)).toBe(false);
    expect(u.state).toEqual({ phase: 'ready', version: '0.3.3', notes: 'Notes', failed: 'a password is required' });
    expect(deps.relaunch).not.toHaveBeenCalled();
    expect(await u.restart(false)).toBe(true);
  });

  it('says it is up to date when there is nothing newer', async () => {
    const { u } = updater(null);
    await u.check(true);
    expect(u.state).toEqual({ phase: 'current' });
    expect(await u.restart(false)).toBe(false);
  });

  it('keeps a failed quiet check quiet and shows a failed manual one', async () => {
    const quiet = updater(new Error('offline'));
    await quiet.u.check(false);
    expect(quiet.u.state).toEqual({ phase: 'error', message: 'offline', manual: false });
    const manual = updater(new Error('offline'));
    await manual.u.check(true);
    expect(manual.u.state).toEqual({ phase: 'error', message: 'offline', manual: true });
  });

  it('checks once at a time and does not download a ready update again', async () => {
    const update = fakeUpdate();
    const { u, deps } = updater(update);
    await Promise.all([u.check(false), u.check(true)]);
    await u.check(true);
    expect(deps.check).toHaveBeenCalledOnce();
    expect(update.download).toHaveBeenCalledOnce();
  });
});
