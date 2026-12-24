import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

import { resolveLocale, translate, type I18nKey } from '../i18n-dictionaries';
import { createLogger } from '../logger';
import { getBrowserMockBackend } from './mock';
import {
  LumaPaneIpcError,
  type AppConfig,
  type AppConfigPatch,
  type BatchMacroAction,
  type HotkeyAction,
  type HotkeyOwnerCaptureResult,
  type HotkeyProbeResult,
  type IpcErrorPayload,
  type PatchConfigResult,
  type RestoreWindowsResult,
  type RunningAppInfo,
  type RuntimeStatus,
  type SavedAppProfile,
} from './types';

const CONFIG_UPDATED_EVENT = 'config-updated';
const NAVIGATE_SECTION_EVENT = 'navigate-section';

const ipcLogger = createLogger('ipc');
let clientTraceSeq = 1;

function generateClientTraceId(): string {
  const seq = clientTraceSeq++;
  return `lp-fe-${Date.now().toString(16)}-${seq.toString(16).padStart(4, '0')}`;
}

const DEFAULT_ERROR_KEYS: Record<string, I18nKey> = {
  UAC_CANCELLED: 'ipc.error.UAC_CANCELLED',
  VALIDATION_ERROR: 'ipc.error.VALIDATION_ERROR',
  IO_ERROR: 'ipc.error.IO_ERROR',
  JSON_ERROR: 'ipc.error.JSON_ERROR',
  IPC_ERROR: 'ipc.error.IPC_ERROR',
  IPC_UNKNOWN_ERROR: 'ipc.error.IPC_UNKNOWN_ERROR',
};

function defaultMessageForCode(code: string): string {
  const locale = resolveLocale(
    typeof document !== 'undefined' ? document.documentElement.lang : undefined,
  );
  return translate(locale, DEFAULT_ERROR_KEYS[code] ?? 'ipc.error.DEFAULT');
}

function extractPayloadFromRecord(
  record: Record<string, unknown>,
  fallbackTraceId: string,
): IpcErrorPayload | null {
  const rawCode = typeof record.code === 'string' && record.code.trim().length > 0
    ? record.code.trim()
    : undefined;
  const rawMessage = typeof record.message === 'string' ? record.message.trim() : undefined;
  const rawTraceId =
    typeof record.traceId === 'string' && record.traceId.trim().length > 0
      ? record.traceId.trim()
      : typeof record.trace_id === 'string' && record.trace_id.trim().length > 0
        ? record.trace_id.trim()
        : undefined;

  if (!rawCode && !rawMessage && !rawTraceId) {
    return null;
  }

  const code = rawCode ?? 'IPC_ERROR';
  const message =
    rawMessage && rawMessage.length > 0 ? rawMessage : defaultMessageForCode(code);

  return {
    code,
    message,
    traceId: rawTraceId ?? fallbackTraceId,
    details: 'details' in record ? record.details : undefined,
  };
}

export function normalizeIpcError(
  err: unknown,
  fallbackTraceId: string = generateClientTraceId(),
): LumaPaneIpcError {
  if (err instanceof LumaPaneIpcError) {
    return err;
  }

  if (typeof err === 'string') {
    const trimmed = err.trim();
    if (trimmed.startsWith('{')) {
      try {
        const parsed: unknown = JSON.parse(trimmed);
        if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
          const payload = extractPayloadFromRecord(
            parsed as Record<string, unknown>,
            fallbackTraceId,
          );
          if (payload) {
            return new LumaPaneIpcError(payload);
          }
        }
      } catch {
        // Fall through to plain string message
      }
    }

    return new LumaPaneIpcError({
      code: 'IPC_ERROR',
      message: trimmed.length > 0 ? trimmed : defaultMessageForCode('IPC_ERROR'),
      traceId: fallbackTraceId,
    });
  }

  if (err && typeof err === 'object') {
    const payload = extractPayloadFromRecord(
      err as Record<string, unknown>,
      fallbackTraceId,
    );
    if (payload) {
      return new LumaPaneIpcError(payload);
    }

    if (err instanceof Error) {
      return new LumaPaneIpcError({
        code: 'IPC_ERROR',
        message:
          err.message.trim().length > 0 ? err.message : defaultMessageForCode('IPC_ERROR'),
        traceId: fallbackTraceId,
      });
    }
  }

  return new LumaPaneIpcError({
    code: 'IPC_UNKNOWN_ERROR',
    message: defaultMessageForCode('IPC_UNKNOWN_ERROR'),
    traceId: fallbackTraceId,
  });
}

export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') {
    return false;
  }
  return '__TAURI_INTERNALS__' in window || '__TAURI__' in window;
}

function getInjectedBridge() {
  if (typeof window === 'undefined') {
    return undefined;
  }
  return window.__LUMAPANE_IPC_BRIDGE__;
}

async function callCommand<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  mockExecutor: () => Promise<T>,
): Promise<T> {
  const traceId = generateClientTraceId();

  try {
    const bridge = getInjectedBridge();
    if (bridge) {
      return args !== undefined
        ? await bridge.invoke<T>(command, args)
        : await bridge.invoke<T>(command);
    }

    if (isTauriRuntime()) {
      return args !== undefined
        ? await invoke<T>(command, args)
        : await invoke<T>(command);
    }

    return await mockExecutor();
  } catch (err) {
    const normalized = normalizeIpcError(err, traceId);
    ipcLogger.error(command, normalized, {
      traceId: normalized.traceId,
      code: normalized.code,
    });
    throw normalized;
  }
}

export interface LumaPaneIpcClient {
  getConfig(): Promise<AppConfig>;
  patchConfig(patch: AppConfigPatch): Promise<PatchConfigResult>;
  resetConfig(): Promise<PatchConfigResult>;
  exportConfigJson(): Promise<string>;
  importConfigJson(rawJson: string): Promise<PatchConfigResult>;
  getRuntimeStatus(): Promise<RuntimeStatus>;
  listRunningApps(): Promise<RunningAppInfo[]>;
  saveAppProfile(profile: SavedAppProfile): Promise<AppConfig>;
  deleteAppProfile(profileId: string): Promise<AppConfig>;
  requestAdminRestart(): Promise<void>;
  restoreAllWindows(): Promise<RestoreWindowsResult>;
  triggerBatchMacro(action: BatchMacroAction): Promise<void>;
  setHotkeysSuspended(suspended: boolean): Promise<void>;
  probeHotkeyAvailability(combo: string, action?: HotkeyAction): Promise<HotkeyProbeResult>;
  captureHotkeyConflictOwner(timeoutMs?: number): Promise<HotkeyOwnerCaptureResult>;
  onConfigUpdated(handler: (config: AppConfig) => void): Promise<() => void>;
  onNavigateSection(handler: (section: string) => void): Promise<() => void>;
}

export const ipcClient: LumaPaneIpcClient = {
  getConfig(): Promise<AppConfig> {
    return callCommand('get_config', undefined, () => getBrowserMockBackend().getConfig());
  },

  patchConfig(patch: AppConfigPatch): Promise<PatchConfigResult> {
    return callCommand('patch_config', { patch }, () =>
      getBrowserMockBackend().patchConfig(patch),
    );
  },

  resetConfig(): Promise<PatchConfigResult> {
    return callCommand('reset_config', undefined, () =>
      getBrowserMockBackend().resetConfig(),
    );
  },

  exportConfigJson(): Promise<string> {
    return callCommand('export_config_json', undefined, () =>
      getBrowserMockBackend().exportConfigJson(),
    );
  },

  importConfigJson(rawJson: string): Promise<PatchConfigResult> {
    return callCommand('import_config_json', { rawJson }, () =>
      getBrowserMockBackend().importConfigJson(rawJson),
    );
  },

  getRuntimeStatus(): Promise<RuntimeStatus> {
    return callCommand('get_runtime_status', undefined, () =>
      getBrowserMockBackend().getRuntimeStatus(),
    );
  },

  listRunningApps(): Promise<RunningAppInfo[]> {
    return callCommand('list_running_apps', undefined, () =>
      getBrowserMockBackend().listRunningApps(),
    );
  },

  saveAppProfile(profile: SavedAppProfile): Promise<AppConfig> {
    return callCommand('save_app_profile', { profile }, () =>
      getBrowserMockBackend().saveAppProfile(profile),
    );
  },

  deleteAppProfile(profileId: string): Promise<AppConfig> {
    return callCommand('delete_app_profile', { profileId }, () =>
      getBrowserMockBackend().deleteAppProfile(profileId),
    );
  },

  requestAdminRestart(): Promise<void> {
    return callCommand('request_admin_restart', undefined, () =>
      getBrowserMockBackend().requestAdminRestart(),
    );
  },

  restoreAllWindows(): Promise<RestoreWindowsResult> {
    return callCommand('restore_all_windows', undefined, () =>
      getBrowserMockBackend().restoreAllWindows(),
    );
  },

  triggerBatchMacro(action: BatchMacroAction): Promise<void> {
    return callCommand('trigger_batch_macro', { action }, () =>
      getBrowserMockBackend().triggerBatchMacro(action),
    );
  },

  setHotkeysSuspended(suspended: boolean): Promise<void> {
    return callCommand('set_hotkeys_suspended', { suspended }, () =>
      getBrowserMockBackend().setHotkeysSuspended(suspended),
    );
  },

  probeHotkeyAvailability(combo: string, action?: HotkeyAction): Promise<HotkeyProbeResult> {
    return callCommand(
      'probe_hotkey_availability',
      action === undefined ? { combo } : { combo, action },
      () => getBrowserMockBackend().probeHotkeyAvailability(combo, action),
    );
  },

  captureHotkeyConflictOwner(timeoutMs?: number): Promise<HotkeyOwnerCaptureResult> {
    return callCommand(
      'capture_hotkey_conflict_owner',
      timeoutMs === undefined ? undefined : { timeoutMs },
      () => getBrowserMockBackend().captureHotkeyConflictOwner(timeoutMs),
    );
  },

  async onConfigUpdated(handler: (config: AppConfig) => void): Promise<() => void> {
    const traceId = generateClientTraceId();
    try {
      const bridge = getInjectedBridge();
      if (bridge?.listen) {
        return await bridge.listen<AppConfig>(CONFIG_UPDATED_EVENT, handler);
      }

      if (isTauriRuntime()) {
        return await listen<AppConfig>(CONFIG_UPDATED_EVENT, (event) => {
          handler(event.payload);
        });
      }

      return await getBrowserMockBackend().onConfigUpdated(handler);
    } catch (err) {
      const normalized = normalizeIpcError(err, traceId);
      ipcLogger.error('on_config_updated', normalized, {
        traceId: normalized.traceId,
        code: normalized.code,
      });
      throw normalized;
    }
  },

  async onNavigateSection(handler: (section: string) => void): Promise<() => void> {
    const traceId = generateClientTraceId();
    try {
      const bridge = getInjectedBridge();
      if (bridge?.listen) {
        return await bridge.listen<string>(NAVIGATE_SECTION_EVENT, handler);
      }

      if (isTauriRuntime()) {
        return await listen<string>(NAVIGATE_SECTION_EVENT, (event) => {
          handler(event.payload);
        });
      }

      return await getBrowserMockBackend().onNavigateSection(handler);
    } catch (err) {
      const normalized = normalizeIpcError(err, traceId);
      ipcLogger.error('on_navigate_section', normalized, {
        traceId: normalized.traceId,
        code: normalized.code,
      });
      throw normalized;
    }
  },
};

export const getConfig = (): Promise<AppConfig> => ipcClient.getConfig();
export const patchConfig = (patch: AppConfigPatch): Promise<PatchConfigResult> =>
  ipcClient.patchConfig(patch);
export const resetConfig = (): Promise<PatchConfigResult> => ipcClient.resetConfig();
export const exportConfigJson = (): Promise<string> => ipcClient.exportConfigJson();
export const importConfigJson = (rawJson: string): Promise<PatchConfigResult> =>
  ipcClient.importConfigJson(rawJson);
export const getRuntimeStatus = (): Promise<RuntimeStatus> => ipcClient.getRuntimeStatus();
export const listRunningApps = (): Promise<RunningAppInfo[]> => ipcClient.listRunningApps();
export const saveAppProfile = (profile: SavedAppProfile): Promise<AppConfig> =>
  ipcClient.saveAppProfile(profile);
export const deleteAppProfile = (profileId: string): Promise<AppConfig> =>
  ipcClient.deleteAppProfile(profileId);
export const requestAdminRestart = (): Promise<void> => ipcClient.requestAdminRestart();
export const restoreAllWindows = (): Promise<RestoreWindowsResult> =>
  ipcClient.restoreAllWindows();
export const triggerBatchMacro = (action: BatchMacroAction): Promise<void> =>
  ipcClient.triggerBatchMacro(action);
export const setHotkeysSuspended = (suspended: boolean): Promise<void> =>
  ipcClient.setHotkeysSuspended(suspended);
export const probeHotkeyAvailability = (
  combo: string,
  action?: HotkeyAction,
): Promise<HotkeyProbeResult> => ipcClient.probeHotkeyAvailability(combo, action);
export const captureHotkeyConflictOwner = (
  timeoutMs?: number,
): Promise<HotkeyOwnerCaptureResult> => ipcClient.captureHotkeyConflictOwner(timeoutMs);
export const onConfigUpdated = (handler: (config: AppConfig) => void): Promise<() => void> =>
  ipcClient.onConfigUpdated(handler);
export const onNavigateSection = (handler: (section: string) => void): Promise<() => void> =>
  ipcClient.onNavigateSection(handler);
