import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const invokeMock = vi.fn();
const listenMock = vi.fn();

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import {
  clearRecentLogs,
  createLogger,
  getRecentLogs,
  installGlobalErrorHandlers,
  sanitizeForLog,
} from '../logger';
import {
  DEFAULT_APP_CONFIG,
  LumaPaneIpcError,
  ipcClient,
  isTauriRuntime,
  resetBrowserMockBackend,
  type SavedAppProfile,
} from './index';

describe('src/lib/logger', () => {
  beforeEach(() => {
    clearRecentLogs();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('masks sensitive object keys deeply to [REDACTED] and truncates strings > 512 chars', () => {
    const longPayload = 'x'.repeat(600);
    const input = {
      module: 'settings',
      password: 'plain-password',
      apiKey: 'ak-123456',
      api_key: 'ak-underscore',
      secretToken: 'st-999',
      authorization: 'Bearer jwt-token',
      cookie: 'session=abc',
      sentryDsn: 'https://pub@dsn.local/1',
      private_key: '-----BEGIN KEY-----',
      nested: {
        token: 'nested-token',
        safe: 'hello',
      },
      blob: longPayload,
    };

    const sanitized = sanitizeForLog(input) as Record<string, unknown>;
    expect(sanitized.module).toBe('settings');
    expect(sanitized.password).toBe('[REDACTED]');
    expect(sanitized.apiKey).toBe('[REDACTED]');
    expect(sanitized.api_key).toBe('[REDACTED]');
    expect(sanitized.secretToken).toBe('[REDACTED]');
    expect(sanitized.authorization).toBe('[REDACTED]');
    expect(sanitized.cookie).toBe('[REDACTED]');
    expect(sanitized.sentryDsn).toBe('[REDACTED]');
    expect(sanitized.private_key).toBe('[REDACTED]');
    expect((sanitized.nested as Record<string, unknown>).token).toBe('[REDACTED]');
    expect((sanitized.nested as Record<string, unknown>).safe).toBe('hello');
    expect(sanitized.blob).toBe(`${'x'.repeat(512)}...[truncated 88 chars]`);
  });

  it('emits structured log entries and installs global error handlers idempotently', () => {
    const infoSpy = vi.spyOn(console, 'info').mockImplementation(() => {});
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const addListenerSpy = vi.spyOn(window, 'addEventListener');

    const logger = createLogger('settings');
    logger.info('save_clicked', { traceId: 'tr-1', password: 'secret', count: 2 });
    logger.error('save_failed', new Error('disk full'), { traceId: 'tr-2', token: 'tok-1' });

    const recent = getRecentLogs();
    expect(recent).toHaveLength(2);
    expect(recent[0]).toMatchObject({
      level: 'info',
      module: 'settings',
      action: 'save_clicked',
      traceId: 'tr-1',
      data: { password: '[REDACTED]', count: 2 },
    });
    expect(recent[1]).toMatchObject({
      level: 'error',
      module: 'settings',
      action: 'save_failed',
      traceId: 'tr-2',
    });
    expect(JSON.stringify(recent[1])).not.toContain('tok-1');
    expect(infoSpy).toHaveBeenCalledTimes(1);
    expect(errorSpy).toHaveBeenCalledTimes(1);

    installGlobalErrorHandlers();
    installGlobalErrorHandlers();

    const errorRegistrations = addListenerSpy.mock.calls.filter(([evt]) => evt === 'error');
    const rejectionRegistrations = addListenerSpy.mock.calls.filter(
      ([evt]) => evt === 'unhandledrejection',
    );
    expect(errorRegistrations.length).toBeLessThanOrEqual(1);
    expect(rejectionRegistrations.length).toBeLessThanOrEqual(1);
  });

  it('handles circular plain objects, self-referential Error objects, shared DAG refs, and hyphenated sensitive keys', () => {
    const circularObj: Record<string, unknown> = {
      name: 'root',
      'x-api-key': 'secret-header-key',
      'private-key': 'pem-body',
    };
    circularObj.self = circularObj;

    const sanitizedCircular = sanitizeForLog(circularObj) as Record<string, unknown>;
    expect(sanitizedCircular.name).toBe('root');
    expect(sanitizedCircular['x-api-key']).toBe('[REDACTED]');
    expect(sanitizedCircular['private-key']).toBe('[REDACTED]');
    expect(sanitizedCircular.self).toBe('[Circular]');

    const selfErr = new LumaPaneIpcError({
      code: 'SELF_REF',
      message: '自引用错误',
      traceId: 'tr-self-1',
    });
    (selfErr as { details?: unknown }).details = selfErr;

    const sanitizedErr = sanitizeForLog(selfErr) as Record<string, unknown>;
    expect(sanitizedErr.name).toBe('LumaPaneIpcError');
    expect(sanitizedErr.code).toBe('SELF_REF');
    expect(sanitizedErr.details).toBe('[Circular]');

    const shared = { count: 42, secret: 'should-mask' };
    const dag = { first: shared, second: shared };
    const sanitizedDag = sanitizeForLog(dag) as Record<string, unknown>;
    expect(sanitizedDag.first).toEqual({ count: 42, secret: '[REDACTED]' });
    expect(sanitizedDag.second).toEqual({ count: 42, secret: '[REDACTED]' });
  });
});

describe('src/lib/ipc (Tauri runtime mode)', () => {
  beforeEach(() => {
    invokeMock.mockReset();
    listenMock.mockReset();
    clearRecentLogs();
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: { invoke: invokeMock },
      configurable: true,
      writable: true,
    });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    delete (window as unknown as Record<string, unknown>).__TAURI__;
    delete (window as unknown as Record<string, unknown>).__LUMAPANE_IPC_BRIDGE__;
    vi.restoreAllMocks();
  });

  it('detects Tauri runtime and forwards exact command names and payloads to invoke', async () => {
    expect(isTauriRuntime()).toBe(true);

    const mockPatchResult = {
      config: {
        ...DEFAULT_APP_CONFIG,
        opacity: { ...DEFAULT_APP_CONFIG.opacity, defaultOpacityPercent: 65 },
      },
      hotkeyStatuses: {},
    };
    invokeMock.mockResolvedValueOnce(DEFAULT_APP_CONFIG);
    invokeMock.mockResolvedValueOnce(mockPatchResult);
    invokeMock.mockResolvedValueOnce({ restoredCount: 3 });
    invokeMock.mockResolvedValueOnce(undefined);

    const cfg = await ipcClient.getConfig();
    expect(cfg).toEqual(DEFAULT_APP_CONFIG);
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'get_config');

    const patch = { opacity: { defaultOpacityPercent: 65 } };
    const patched = await ipcClient.patchConfig(patch);
    expect(patched).toEqual(mockPatchResult);
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'patch_config', { patch });

    const restored = await ipcClient.restoreAllWindows();
    expect(restored).toEqual({ restoredCount: 3 });
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'restore_all_windows');

    await ipcClient.triggerBatchMacro('untopAll');
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'trigger_batch_macro', { action: 'untopAll' });
  });

  it('normalizes structured Rust IpcErrorPayload into LumaPaneIpcError and logs once', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    invokeMock.mockRejectedValueOnce({
      code: 'UAC_CANCELLED',
      message: '用户取消了管理员权限提升请求',
      traceId: 'lp-trace-uac-001',
      details: { reason: 'ERROR_CANCELLED' },
    });

    await expect(ipcClient.requestAdminRestart()).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(LumaPaneIpcError);
      const ipcErr = err as LumaPaneIpcError;
      expect(ipcErr.code).toBe('UAC_CANCELLED');
      expect(ipcErr.traceId).toBe('lp-trace-uac-001');
      expect(ipcErr.message).toBe('用户取消了管理员权限提升请求');
      expect(ipcErr.details).toEqual({ reason: 'ERROR_CANCELLED' });
      return true;
    });

    expect(errorSpy).toHaveBeenCalledTimes(1);
    const logs = getRecentLogs();
    expect(logs.some((entry) => entry.module === 'ipc' && entry.traceId === 'lp-trace-uac-001')).toBe(
      true,
    );
  });

  it('normalizes JSON-stringified IpcErrorPayload from invoke rejection', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    invokeMock.mockRejectedValueOnce(
      JSON.stringify({
        code: 'VALIDATION_ERROR',
        message: '边框颜色格式无效',
        traceId: 'lp-trace-val-002',
      }),
    );

    await expect(
      ipcClient.patchConfig({ topmost: { borderColor: 'invalid' } }),
    ).rejects.toMatchObject({
      name: 'LumaPaneIpcError',
      code: 'VALIDATION_ERROR',
      traceId: 'lp-trace-val-002',
      message: '边框颜色格式无效',
    });
  });

  it('subscribes to config-updated events via @tauri-apps/api/event listen', async () => {
    const unlisten = vi.fn();
    let capturedCallback: ((event: { payload: typeof DEFAULT_APP_CONFIG }) => void) | undefined;
    listenMock.mockImplementationOnce(
      async (
        _eventName: string,
        cb: (event: { payload: typeof DEFAULT_APP_CONFIG }) => void,
      ) => {
        capturedCallback = cb;
        return unlisten;
      },
    );

    const handler = vi.fn();
    const stop = await ipcClient.onConfigUpdated(handler);
    expect(listenMock).toHaveBeenCalledWith('config-updated', expect.any(Function));

    capturedCallback?.({ payload: DEFAULT_APP_CONFIG });
    expect(handler).toHaveBeenCalledWith(DEFAULT_APP_CONFIG);

    stop();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});

describe('src/lib/ipc (Browser mock fallback mode)', () => {
  beforeEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    delete (window as unknown as Record<string, unknown>).__TAURI__;
    delete (window as unknown as Record<string, unknown>).__LUMAPANE_IPC_BRIDGE__;
    resetBrowserMockBackend();
    clearRecentLogs();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('returns DEFAULT_APP_CONFIG, applies deep patches with clamping, and notifies listeners', async () => {
    expect(isTauriRuntime()).toBe(false);

    const initial = await ipcClient.getConfig();
    expect(initial).toEqual(DEFAULT_APP_CONFIG);

    const updates: number[] = [];
    const unsubscribe = await ipcClient.onConfigUpdated((cfg) => {
      updates.push(cfg.opacity.defaultOpacityPercent);
    });

    const result = await ipcClient.patchConfig({
      opacity: { defaultOpacityPercent: 1 },
      topmost: { borderWidth: 99, borderColor: '#3b82f6' },
      general: { pauseInFullscreen: false },
    });

    expect(result.config.opacity.defaultOpacityPercent).toBe(3);
    expect(result.config.topmost.borderWidth).toBe(8);
    expect(result.config.topmost.borderColor).toBe('#3B82F6');
    expect(result.config.general.pauseInFullscreen).toBe(false);
    expect(result.config.general.language).toBe('zh-CN');
    expect(result.hotkeyStatuses.toggleTopmost).toEqual({
      status: 'bound',
      canonical: 'Alt+Z',
    });
    expect(updates).toEqual([3]);

    unsubscribe();
  });

  it('detects duplicate hotkeys as internalConflict matching Rust analyze_hotkeys_config', async () => {
    const result = await ipcClient.patchConfig({
      hotkeys: {
        toggleTopmost: 'alt + shift + k',
        toggleOpacity: 'Shift+Alt+K',
        toggleDark: '   ',
      },
    });

    expect(result.config.hotkeys.toggleTopmost).toBe('Alt+Shift+K');
    expect(result.config.hotkeys.toggleOpacity).toBe('Alt+Shift+K');
    expect(result.config.hotkeys.toggleDark).toBe('');
    expect(result.hotkeyStatuses.toggleDark).toEqual({ status: 'disabled' });
    expect(result.hotkeyStatuses.toggleTopmost).toMatchObject({
      status: 'internalConflict',
      canonical: 'Alt+Shift+K',
      conflictsWith: ['toggleOpacity'],
    });
    expect(result.hotkeyStatuses.toggleOpacity).toMatchObject({
      status: 'internalConflict',
      canonical: 'Alt+Shift+K',
      conflictsWith: ['toggleTopmost'],
    });

    const status = await ipcClient.getRuntimeStatus();
    expect(status.hotkeyStatuses.toggleTopmost.status).toBe('internalConflict');
    expect(status.gpu?.d3d11Supported).toBe(true);
  });

  it('rejects invalid hex border color with LumaPaneIpcError without mutating stored config', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});

    await expect(
      ipcClient.patchConfig({ topmost: { borderColor: 'not-a-color' } }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(LumaPaneIpcError);
      const ipcErr = err as LumaPaneIpcError;
      expect(ipcErr.code).toBe('VALIDATION_ERROR');
      expect(ipcErr.traceId).toBeTruthy();
      expect(ipcErr.message).toContain('#RRGGBB');
      return true;
    });

    const after = await ipcClient.getConfig();
    expect(after.topmost.borderColor).toBe('#3B82F6');
  });

  it('lists realistic mock running apps, manages saved profiles, supports export/import/reset, and records mock history', async () => {
    const apps = await ipcClient.listRunningApps();
    const exeNames = apps.map((app) => app.exeName);
    expect(exeNames).toEqual(
      expect.arrayContaining(['notepad.exe', 'code.exe', 'msedge.exe', 'explorer.exe']),
    );
    for (const app of apps) {
      expect(app.iconDataUrl).toMatch(/^data:image\//);
    }

    const profile: SavedAppProfile = {
      id: 'prof-notepad',
      enabled: true,
      exeName: 'notepad.exe',
      classPattern: 'Notepad',
      titleRegex: null,
      topmost: true,
      opacityPercent: 85,
      clickThrough: false,
      shaderEffects: {
        smartDark: true,
        monochrome: false,
        paperTint: true,
        dimmer: false,
      },
      acrylicMode: null,
      spotlightEnabled: true,
      pipCropNorm: null,
    };

    const withProfile = await ipcClient.saveAppProfile(profile);
    expect(withProfile.appRules.savedProfiles).toHaveLength(1);
    expect(withProfile.appRules.savedProfiles[0]?.exeName).toBe('notepad.exe');
    expect(withProfile.appRules.savedProfiles[0]?.shaderEffects.paperTint).toBe(true);
    expect(withProfile.appRules.savedProfiles[0]?.spotlightEnabled).toBe(true);

    const exported = await ipcClient.exportConfigJson();
    expect(JSON.parse(exported).appRules.savedProfiles).toHaveLength(1);

    const resetResult = await ipcClient.resetConfig();
    expect(resetResult.config.appRules.savedProfiles).toHaveLength(0);

    const imported = await ipcClient.importConfigJson(exported);
    expect(imported.config.appRules.savedProfiles).toHaveLength(1);

    const afterDelete = await ipcClient.deleteAppProfile('prof-notepad');
    expect(afterDelete.appRules.savedProfiles).toHaveLength(0);

    const restored = await ipcClient.restoreAllWindows();
    expect(typeof restored.restoredCount).toBe('number');

    await ipcClient.triggerBatchMacro('shrinkAll');
    await ipcClient.requestAdminRestart();

    expect(window.__LUMAPANE_MOCK_STATE__?.calls.map((c) => c.command)).toEqual(
      expect.arrayContaining([
        'list_running_apps',
        'save_app_profile',
        'export_config_json',
        'reset_config',
        'import_config_json',
        'delete_app_profile',
        'restore_all_windows',
        'trigger_batch_macro',
        'request_admin_restart',
      ]),
    );
  });

  it('rejects malformed JSON on importConfigJson and supports injected window.__LUMAPANE_IPC_BRIDGE__', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});

    await expect(ipcClient.importConfigJson('{not-valid-json')).rejects.toMatchObject({
      name: 'LumaPaneIpcError',
      code: 'JSON_ERROR',
    });

    const bridgeInvoke = vi.fn().mockResolvedValueOnce({ restoredCount: 7 });
    window.__LUMAPANE_IPC_BRIDGE__ = { invoke: bridgeInvoke };

    const res = await ipcClient.restoreAllWindows();
    expect(res).toEqual({ restoredCount: 7 });
    expect(bridgeInvoke).toHaveBeenCalledWith('restore_all_windows');

    delete window.__LUMAPANE_IPC_BRIDGE__;
  });

  it('clears listeners on reset, supports duplicate callback independent unsubscribe, and rejects malformed config sections', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});

    const received: number[] = [];
    const sharedHandler = (cfg: typeof DEFAULT_APP_CONFIG) => {
      received.push(cfg.opacity.defaultOpacityPercent);
      expect(window.__LUMAPANE_MOCK_STATE__?.config.opacity.defaultOpacityPercent).toBe(
        cfg.opacity.defaultOpacityPercent,
      );
    };

    const unsub1 = await ipcClient.onConfigUpdated(sharedHandler);
    const unsub2 = await ipcClient.onConfigUpdated(sharedHandler);

    await ipcClient.patchConfig({ opacity: { defaultOpacityPercent: 60 } });
    expect(received).toEqual([60, 60]);

    unsub1();
    await ipcClient.patchConfig({ opacity: { defaultOpacityPercent: 55 } });
    expect(received).toEqual([60, 60, 55]);

    resetBrowserMockBackend();
    await ipcClient.patchConfig({ opacity: { defaultOpacityPercent: 50 } });
    expect(received).toEqual([60, 60, 55]);
    unsub2();

    await expect(ipcClient.importConfigJson('{"general": null}')).rejects.toSatisfy(
      (err: unknown) => {
        expect(err).toBeInstanceOf(LumaPaneIpcError);
        const ipcErr = err as LumaPaneIpcError;
        expect(ipcErr.code).toBe('VALIDATION_ERROR');
        expect(ipcErr.message).toContain('general');
        return true;
      },
    );

    await expect(
      ipcClient.patchConfig({ general: null as unknown as typeof DEFAULT_APP_CONFIG.general }),
    ).rejects.toMatchObject({
      name: 'LumaPaneIpcError',
      code: 'VALIDATION_ERROR',
    });
  });

  it('clamps FiltersConfig and SpotlightConfig, normalizes legacy glass/toggleGlass, and handles spotlight batch macros', async () => {
    const clamped = await ipcClient.patchConfig({
      filters: {
        paperWarmth: 200,
        paperDimWhite: 90,
        paperSoftContrast: 80,
        einkContrast: 50,
        dimmerLevel: 99,
        acrylicOpacityPercent: 10,
      },
      spotlight: {
        defaultScope: 'desktop',
        defaultShape: 'readingRuler',
        dimOpacityPercent: 99,
        circleRadiusPx: 500,
        featherPx: 1,
        bandHeightPx: 999,
      },
    });

    expect(clamped.config.filters.paperWarmth).toBe(100);
    expect(clamped.config.filters.paperDimWhite).toBe(50);
    expect(clamped.config.filters.paperSoftContrast).toBe(40);
    expect(clamped.config.filters.einkContrast).toBe(90);
    expect(clamped.config.filters.dimmerLevel).toBe(65);
    expect(clamped.config.filters.acrylicOpacityPercent).toBe(35);

    expect(clamped.config.spotlight.defaultScope).toBe('desktop');
    expect(clamped.config.spotlight.defaultShape).toBe('readingRuler');
    expect(clamped.config.spotlight.dimOpacityPercent).toBe(88);
    expect(clamped.config.spotlight.circleRadiusPx).toBe(320);
    expect(clamped.config.spotlight.featherPx).toBe(8);
    expect(clamped.config.spotlight.bandHeightPx).toBe(240);

    // Legacy "glass" toolbar button & "toggleGlass" hotkey normalize cleanly
    const legacyImported = await ipcClient.importConfigJson(
      JSON.stringify({
        hoverToolbar: {
          buttons: [
            { id: 'pip', visible: true },
            { id: 'glass', visible: false },
          ],
        },
        hotkeys: {
          toggleGlass: 'Ctrl+Alt+G',
        },
      }),
    );
    expect(
      legacyImported.config.hoverToolbar.buttons.find((b) => b.id === 'spotlight')?.visible,
    ).toBe(false);
    expect(legacyImported.config.hotkeys.togglePaper).toBe('Ctrl+Alt+G');

    // Exclusive acrylicMode clears shaderEffects on saveAppProfile
    const afterAcrylicProfile = await ipcClient.saveAppProfile({
      id: 'prof-acrylic',
      enabled: true,
      exeName: 'terminal.exe',
      classPattern: null,
      titleRegex: null,
      topmost: null,
      opacityPercent: null,
      clickThrough: null,
      shaderEffects: { smartDark: true, monochrome: true, paperTint: false, dimmer: false },
      acrylicMode: true,
      spotlightEnabled: true,
      pipCropNorm: null,
    });
    expect(afterAcrylicProfile.appRules.savedProfiles[0]?.shaderEffects).toEqual({
      smartDark: false,
      monochrome: false,
      paperTint: false,
      dimmer: false,
    });

    // Spotlight batch macros work in mock backend
    await ipcClient.triggerBatchMacro('toggleDesktopSpotlight');
    await ipcClient.triggerBatchMacro('triggerSpotlightPulse');
    expect(window.__LUMAPANE_MOCK_STATE__?.config.spotlight.autoDimInactiveEnabled).toBe(false);
    await ipcClient.triggerBatchMacro('toggleAutoDimInactive');
    expect(window.__LUMAPANE_MOCK_STATE__?.config.spotlight.autoDimInactiveEnabled).toBe(true);

    // Action-scoped hotkey probe rejects modifier-only chords for standard actions while allowing them for wheel actions
    const stdModProbe = await ipcClient.probeHotkeyAvailability('Shift+Alt', 'toggleTopmost');
    expect(stdModProbe.available).toBe(false);

    const wheelModProbe = await ipcClient.probeHotkeyAvailability('Shift+Alt', 'wheelOpacityCoarse');
    expect(wheelModProbe.available).toBe(true);
    expect(wheelModProbe.canonical).toBe('Alt+Shift');
  });
});
