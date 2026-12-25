import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  DEFAULT_APP_CONFIG,
  LumaPaneIpcError,
  cloneAppConfig,
  ipcClient,
  resetBrowserMockBackend,
  type AppConfig,
  type PatchConfigResult,
  type SavedAppProfile,
} from '@/lib/ipc';
import { resetStoreForTests, useConfigStore } from './useConfigStore';

describe('useConfigStore', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    resetBrowserMockBackend();
    resetStoreForTests();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    resetStoreForTests();
    vi.useRealTimers();
  });

  it('applies 0ms optimistic updates and coalesces 10 rapid updates into 1 IPC call after 50ms', async () => {
    const patchSpy = vi.spyOn(ipcClient, 'patchConfig');

    const widths = [1, 2, 3, 4, 5, 6, 7, 8, 7, 8];
    for (let i = 0; i < widths.length; i += 1) {
      useConfigStore.getState().updateTopmost({ borderWidth: widths[i] });
      if (i < widths.length - 1) {
        await vi.advanceTimersByTimeAsync(2);
      }
    }

    // Immediate 0ms state reflects the latest optimistic value (18ms elapsed across 10 calls)
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(8);
    expect(patchSpy).toHaveBeenCalledTimes(0);

    await vi.advanceTimersByTimeAsync(49);
    expect(patchSpy).toHaveBeenCalledTimes(0);

    await vi.advanceTimersByTimeAsync(1);
    expect(patchSpy).toHaveBeenCalledTimes(1);
    expect(patchSpy).toHaveBeenCalledWith({
      topmost: { borderWidth: 8 },
    });
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(8);
  });

  it('coalesces cross-section patches within 50ms and supports immediate flushPendingPatch', async () => {
    const patchSpy = vi.spyOn(ipcClient, 'patchConfig');

    useConfigStore.getState().updateTopmost({ borderWidth: 4, borderColor: '#0EA5E9' });
    useConfigStore.getState().updateOpacity({ defaultOpacityPercent: 80 });

    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(4);
    expect(useConfigStore.getState().config.topmost.borderColor).toBe('#0EA5E9');
    expect(useConfigStore.getState().config.opacity.defaultOpacityPercent).toBe(80);
    expect(patchSpy).toHaveBeenCalledTimes(0);

    await useConfigStore.getState().flushPendingPatch();

    expect(patchSpy).toHaveBeenCalledTimes(1);
    expect(patchSpy).toHaveBeenCalledWith({
      topmost: { borderWidth: 4, borderColor: '#0EA5E9' },
      opacity: { defaultOpacityPercent: 80 },
    });

    // Advancing timers afterwards does not re-send already flushed patch
    await vi.advanceTimersByTimeAsync(100);
    expect(patchSpy).toHaveBeenCalledTimes(1);
  });

  it('preserves newer optimistic edits when an older in-flight patch resolves later', async () => {
    let resolveFirst!: (result: PatchConfigResult) => void;
    const firstResultPromise = new Promise<PatchConfigResult>((resolve) => {
      resolveFirst = resolve;
    });

    const originalPatch = ipcClient.patchConfig.bind(ipcClient);
    let callIndex = 0;
    const patchSpy = vi.spyOn(ipcClient, 'patchConfig').mockImplementation(async (patch) => {
      callIndex += 1;
      if (callIndex === 1) {
        return firstResultPromise;
      }
      return originalPatch(patch);
    });

    useConfigStore.getState().updateTopmost({ borderWidth: 3 });
    await vi.advanceTimersByTimeAsync(50);
    expect(patchSpy).toHaveBeenCalledTimes(1);

    // User continues dragging slider before the first IPC roundtrip finishes
    useConfigStore.getState().updateTopmost({ borderWidth: 7 });
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(7);

    // Older first IPC response returns with stale borderWidth=3
    resolveFirst(await originalPatch({ topmost: { borderWidth: 3 } }));
    await Promise.resolve();

    // Must NOT roll back the UI to 3
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(7);

    await vi.advanceTimersByTimeAsync(50);
    expect(patchSpy).toHaveBeenCalledTimes(2);
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(7);
  });

  it('propagates internalConflict and systemConflict hotkey statuses from patchConfig', async () => {
    useConfigStore.getState().updateHotkeys({ toggleOpacity: 'Alt+Z' });
    await vi.advanceTimersByTimeAsync(50);

    const statuses = useConfigStore.getState().hotkeyStatuses;
    expect(statuses.toggleTopmost.status).toBe('internalConflict');
    expect(statuses.toggleOpacity.status).toBe('internalConflict');

    if (statuses.toggleOpacity.status === 'internalConflict') {
      expect(statuses.toggleOpacity.conflictsWith).toContain('toggleTopmost');
      expect(statuses.toggleOpacity.message).toContain('切换窗口置顶');
    }

    // Verify backend-reported systemConflict status is also reflected
    vi.spyOn(ipcClient, 'patchConfig').mockResolvedValueOnce({
      config: {
        ...useConfigStore.getState().config,
        hotkeys: {
          ...useConfigStore.getState().config.hotkeys,
          toggleOpacity: 'Ctrl+Alt+P',
        },
      },
      hotkeyStatuses: {
        ...useConfigStore.getState().hotkeyStatuses,
        toggleOpacity: {
          status: 'systemConflict',
          canonical: 'Ctrl+Alt+P',
          message: '快捷键 Ctrl+Alt+P 已被其他系统程序占用',
        },
      },
    });

    useConfigStore.getState().updateHotkeys({ toggleOpacity: 'Ctrl+Alt+P' });
    await vi.advanceTimersByTimeAsync(50);

    const updated = useConfigStore.getState().hotkeyStatuses.toggleOpacity;
    expect(updated.status).toBe('systemConflict');
    if (updated.status === 'systemConflict') {
      expect(updated.message).toContain('已被其他系统程序占用');
    }
  });

  it('records readable Chinese lastError and toast on invalid JSON import and UAC_CANCELLED', async () => {
    const imported = await useConfigStore.getState().importConfigJson('{ invalid json');
    expect(imported).toBe(false);

    const jsonErr = useConfigStore.getState().lastError;
    expect(jsonErr).not.toBeNull();
    expect(jsonErr?.code).toBe('JSON_ERROR');
    expect(jsonErr?.message).toContain('JSON');
    expect(useConfigStore.getState().toast?.variant).toBe('error');

    useConfigStore.getState().clearError();
    useConfigStore.getState().dismissToast();
    expect(useConfigStore.getState().lastError).toBeNull();
    expect(useConfigStore.getState().toast).toBeNull();

    vi.spyOn(ipcClient, 'requestAdminRestart').mockRejectedValueOnce(
      new LumaPaneIpcError({
        code: 'UAC_CANCELLED',
        message: '已取消管理员权限提升请求',
        traceId: 'trace-uac-1',
      }),
    );

    const restarted = await useConfigStore.getState().requestAdminRestart();
    expect(restarted).toBe(false);

    const uacErr = useConfigStore.getState().lastError;
    expect(uacErr).toEqual({
      code: 'UAC_CANCELLED',
      message: '已取消管理员权限提升请求',
      traceId: 'trace-uac-1',
    });
    expect(useConfigStore.getState().toast?.message).toContain('已取消管理员权限提升请求');
  });

  it('initializes runtime status, manages app profiles, resets config, and runs actions', async () => {
    await useConfigStore.getState().initialize();
    expect(useConfigStore.getState().initialized).toBe(true);
    expect(useConfigStore.getState().runtimeStatus).not.toBeNull();

    await useConfigStore.getState().refreshRunningApps();
    expect(useConfigStore.getState().runningApps.length).toBeGreaterThan(0);

    const profile: SavedAppProfile = {
      id: 'prof-code',
      enabled: true,
      exeName: 'Code.exe',
      classPattern: 'Chrome_WidgetWin_1',
      titleRegex: null,
      topmost: true,
      opacityPercent: 90,
      clickThrough: false,
      shaderEffects: {
        smartDark: false,
        monochrome: false,
        paperTint: true,
        dimmer: false,
      },
      acrylicMode: null,
      spotlightEnabled: true,
      pipCropNorm: null,
    };

    await useConfigStore.getState().saveAppProfile(profile);
    expect(useConfigStore.getState().config.appRules.savedProfiles).toHaveLength(1);

    await useConfigStore.getState().deleteAppProfile('prof-code');
    expect(useConfigStore.getState().config.appRules.savedProfiles).toHaveLength(0);

    useConfigStore.getState().updateGeneral({ pauseInFullscreen: false, allowScreenCapture: false });
    await useConfigStore.getState().flushPendingPatch();
    expect(useConfigStore.getState().config.general.pauseInFullscreen).toBe(false);
    expect(useConfigStore.getState().config.general.allowScreenCapture).toBe(false);

    const exported = await useConfigStore.getState().exportConfigJson();
    expect(exported).toContain('"pauseInFullscreen": false');
    expect(exported).toContain('"allowScreenCapture": false');

    await useConfigStore.getState().resetConfig();
    expect(useConfigStore.getState().config.general.pauseInFullscreen).toBe(true);
    expect(useConfigStore.getState().config.general.allowScreenCapture).toBe(true);

    const restored = await useConfigStore.getState().restoreAllWindows();
    expect(restored?.restoredCount).toBeGreaterThanOrEqual(0);

    await useConfigStore.getState().triggerBatchMacro('untopAll');
    expect(useConfigStore.getState().toast?.variant).toBe('success');

    useConfigStore.getState().updateSpotlight({
      defaultScope: 'desktop',
      circleRadiusPx: 210,
      laserRingEnabled: false,
    });
    expect(useConfigStore.getState().config.spotlight.defaultScope).toBe('desktop');
    expect(useConfigStore.getState().config.spotlight.circleRadiusPx).toBe(210);
    await useConfigStore.getState().flushPendingPatch();

    await useConfigStore.getState().triggerBatchMacro('toggleAutoDimInactive');
    expect(useConfigStore.getState().config.spotlight.autoDimInactiveEnabled).toBe(true);
    expect(useConfigStore.getState().toast?.variant).toBe('success');
  });

  it('prevents duplicate onConfigUpdated listeners under concurrent StrictMode initialize() calls', async () => {
    const activeHandlers = new Set<(config: AppConfig) => void>();
    const unsubSpies: Array<ReturnType<typeof vi.fn>> = [];
    const deferredUnsubs: Array<(unsub: () => void) => void> = [];

    vi.spyOn(ipcClient, 'onConfigUpdated').mockImplementation((handler) => {
      activeHandlers.add(handler);
      const unsub = vi.fn(() => {
        activeHandlers.delete(handler);
      });
      unsubSpies.push(unsub);
      return new Promise<() => void>((resolve) => {
        deferredUnsubs.push(() => resolve(unsub));
      });
    });

    const firstInit = useConfigStore.getState().initialize();
    const secondInit = useConfigStore.getState().initialize();

    // Wait for Promise.all([getConfig, getRuntimeStatus]) microtasks to reach onConfigUpdated
    await vi.waitFor(() => {
      expect(deferredUnsubs.length).toBeGreaterThanOrEqual(1);
    });

    // Resolve all queued onConfigUpdated registrations (even if both entered onConfigUpdated)
    for (const resolveUnsub of deferredUnsubs) {
      resolveUnsub(() => {});
    }

    await Promise.all([firstInit, secondInit]);

    // At most 1 active listener remains subscribed
    expect(activeHandlers.size).toBe(1);

    // Emitting a config update invokes the sole active listener cleanly
    const updated = cloneAppConfig(DEFAULT_APP_CONFIG);
    updated.topmost.borderWidth = 6;
    for (const handler of activeHandlers) {
      handler(updated);
    }
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(6);

    // Also verify out-of-order listener leak cleanup when an earlier initialize() finishes onConfigUpdated AFTER a newer one
    resetStoreForTests();
    activeHandlers.clear();
    unsubSpies.length = 0;

    let resolveFirstListen!: (unsub: () => void) => void;
    let resolveSecondListen!: (unsub: () => void) => void;
    let callCount = 0;

    vi.spyOn(ipcClient, 'onConfigUpdated').mockImplementation((handler) => {
      callCount += 1;
      activeHandlers.add(handler);
      const unsub = vi.fn(() => {
        activeHandlers.delete(handler);
      });
      unsubSpies.push(unsub);
      return new Promise<() => void>((resolve) => {
        if (callCount === 1) {
          resolveFirstListen = () => resolve(unsub);
        } else {
          resolveSecondListen = () => resolve(unsub);
        }
      });
    });

    const staleInit = useConfigStore.getState().initialize();
    // Allow staleInit to pass Promise.all and suspend on onConfigUpdated
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();

    const freshInit = useConfigStore.getState().initialize();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();

    resolveSecondListen(() => {});
    await freshInit;
    resolveFirstListen(() => {});
    await staleInit;

    expect(unsubSpies[0]).toHaveBeenCalledTimes(1);
    expect(unsubSpies[1]).toHaveBeenCalledTimes(0);
    expect(activeHandlers.size).toBe(1);
  });

  it('flushes pending 50ms patch before saveAppProfile and deleteAppProfile instead of discarding it', async () => {
    const callOrder: string[] = [];
    const originalPatch = ipcClient.patchConfig.bind(ipcClient);
    const originalSave = ipcClient.saveAppProfile.bind(ipcClient);

    const patchSpy = vi.spyOn(ipcClient, 'patchConfig').mockImplementation(async (patch) => {
      callOrder.push('patchConfig');
      return originalPatch(patch);
    });
    const saveSpy = vi.spyOn(ipcClient, 'saveAppProfile').mockImplementation(async (profile) => {
      callOrder.push('saveAppProfile');
      return originalSave(profile);
    });

    useConfigStore.getState().updateAppRules({ filterMode: 'whitelist' });
    await vi.advanceTimersByTimeAsync(10);
    expect(patchSpy).toHaveBeenCalledTimes(0);

    const profile: SavedAppProfile = {
      id: 'prof-whitelist',
      enabled: true,
      exeName: 'Notion.exe',
      classPattern: null,
      titleRegex: null,
      topmost: true,
      opacityPercent: 85,
      clickThrough: false,
      shaderEffects: {
        smartDark: false,
        monochrome: false,
        paperTint: false,
        dimmer: false,
      },
      acrylicMode: null,
      spotlightEnabled: null,
      pipCropNorm: null,
    };

    const ok = await useConfigStore.getState().saveAppProfile(profile);
    expect(ok).toBe(true);
    expect(patchSpy).toHaveBeenCalledTimes(1);
    expect(saveSpy).toHaveBeenCalledTimes(1);
    expect(callOrder).toEqual(['patchConfig', 'saveAppProfile']);
    expect(useConfigStore.getState().config.appRules.filterMode).toBe('whitelist');
    expect(useConfigStore.getState().config.appRules.savedProfiles).toHaveLength(1);
  });

  it('preserves OS systemConflict hotkey statuses when onConfigUpdated echoes the matching config', async () => {
    let configUpdatedHandler: ((config: AppConfig) => void) | null = null;
    vi.spyOn(ipcClient, 'onConfigUpdated').mockImplementation(async (handler) => {
      configUpdatedHandler = handler;
      return () => {
        configUpdatedHandler = null;
      };
    });

    await useConfigStore.getState().initialize();
    expect(configUpdatedHandler).not.toBeNull();

    const conflictedConfig = cloneAppConfig(useConfigStore.getState().config);
    conflictedConfig.hotkeys.toggleOpacity = 'Ctrl+Alt+P';

    vi.spyOn(ipcClient, 'patchConfig').mockResolvedValueOnce({
      config: conflictedConfig,
      hotkeyStatuses: {
        ...useConfigStore.getState().hotkeyStatuses,
        toggleOpacity: {
          status: 'systemConflict',
          canonical: 'Ctrl+Alt+P',
          message: '快捷键 Ctrl+Alt+P 已被其他系统程序占用',
        },
      },
    });

    useConfigStore.getState().updateHotkeys({ toggleOpacity: 'Ctrl+Alt+P' });
    await vi.advanceTimersByTimeAsync(50);

    expect(useConfigStore.getState().hotkeyStatuses.toggleOpacity.status).toBe('systemConflict');

    // Simulate backend broadcasting "config-updated" with the exact same Ctrl+Alt+P shortcut
    configUpdatedHandler!(cloneAppConfig(conflictedConfig));

    const afterEcho = useConfigStore.getState().hotkeyStatuses.toggleOpacity;
    expect(afterEcho.status).toBe('systemConflict');
    if (afterEcho.status === 'systemConflict') {
      expect(afterEcho.canonical).toBe('Ctrl+Alt+P');
      expect(afterEcho.message).toContain('已被其他系统程序占用');
    }

    // If a subsequent external update changes the shortcut to a different valid binding, it transitions to bound
    const changedConfig = cloneAppConfig(conflictedConfig);
    changedConfig.hotkeys.toggleOpacity = 'Ctrl+Alt+O';
    configUpdatedHandler!(changedConfig);
    expect(useConfigStore.getState().hotkeyStatuses.toggleOpacity).toEqual({
      status: 'bound',
      canonical: 'Ctrl+Alt+O',
    });
  });

  it('guards in-flight resetConfig/saveAppProfile against overwriting newer optimistic edits', async () => {
    let resolveReset!: (result: PatchConfigResult) => void;
    const resetPromise = new Promise<PatchConfigResult>((resolve) => {
      resolveReset = resolve;
    });
    vi.spyOn(ipcClient, 'resetConfig').mockReturnValueOnce(resetPromise);

    const resetTask = useConfigStore.getState().resetConfig();
    expect(useConfigStore.getState().saving).toBe(true);

    // User makes a newer optimistic edit while resetConfig is still in flight
    useConfigStore.getState().updateTopmost({ borderWidth: 6 });
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(6);

    resolveReset({
      config: cloneAppConfig(DEFAULT_APP_CONFIG),
      hotkeyStatuses: useConfigStore.getState().hotkeyStatuses,
    });
    await resetTask;

    // Must preserve the newer optimistic edit and keep saving=true because the new 50ms patch is pending
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(6);
    expect(useConfigStore.getState().saving).toBe(true);

    await vi.advanceTimersByTimeAsync(50);
    expect(useConfigStore.getState().config.topmost.borderWidth).toBe(6);
    expect(useConfigStore.getState().saving).toBe(false);
  });

  it('auto-dismisses success/info toasts after 3200ms, resets timer on new toast, and keeps error toasts sticky', async () => {
    // 1. Success toast auto-dismisses at 3200ms
    await useConfigStore.getState().exportConfigJson();
    expect(useConfigStore.getState().toast?.variant).toBe('success');

    await vi.advanceTimersByTimeAsync(3199);
    expect(useConfigStore.getState().toast).not.toBeNull();

    await vi.advanceTimersByTimeAsync(1);
    expect(useConfigStore.getState().toast).toBeNull();

    // 2. New toast resets auto-dismiss timer cleanly
    await useConfigStore.getState().exportConfigJson();
    await vi.advanceTimersByTimeAsync(2000);
    expect(useConfigStore.getState().toast).not.toBeNull();

    await useConfigStore.getState().exportConfigJson();
    await vi.advanceTimersByTimeAsync(2000);
    expect(useConfigStore.getState().toast).not.toBeNull();

    await vi.advanceTimersByTimeAsync(1200);
    expect(useConfigStore.getState().toast).toBeNull();

    // 3. Error toast stays open until manually dismissed
    await useConfigStore.getState().importConfigJson('{ invalid');
    expect(useConfigStore.getState().toast?.variant).toBe('error');
    await vi.advanceTimersByTimeAsync(10000);
    expect(useConfigStore.getState().toast?.variant).toBe('error');

    useConfigStore.getState().dismissToast();
    expect(useConfigStore.getState().toast).toBeNull();
  });

  it('refreshRuntimeStatus({ silent: true }) suppresses toast and lastError on transient failure', async () => {
    await useConfigStore.getState().exportConfigJson();
    const activeToastBefore = useConfigStore.getState().toast;
    expect(activeToastBefore?.variant).toBe('success');

    const spy = vi
      .spyOn(ipcClient, 'getRuntimeStatus')
      .mockRejectedValueOnce(new Error('transient kernel timeout'));

    const res = await useConfigStore.getState().refreshRuntimeStatus({ silent: true });
    expect(res).toBeNull();
    expect(useConfigStore.getState().toast).toEqual(activeToastBefore);
    expect(useConfigStore.getState().lastError).toBeNull();
    spy.mockRestore();
  });
});
