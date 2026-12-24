import { create } from 'zustand';

import {
  DEFAULT_APP_CONFIG,
  HOTKEY_ACTIONS,
  LumaPaneIpcError,
  analyzeHotkeysConfig,
  cloneAppConfig,
  ipcClient,
  normalizeIpcError,
  type AnchorsConfig,
  type AppConfig,
  type AppConfigPatch,
  type AppRulesConfig,
  type BatchMacroAction,
  type FiltersConfig,
  type GeneralConfig,
  type HotkeyAction,
  type HotkeyBindState,
  type HotkeysConfig,
  type HoverToolbarConfig,
  type OpacityConfig,
  type PipConfig,
  type RestoreWindowsResult,
  type RunningAppInfo,
  type RuntimeStatus,
  type SavedAppProfile,
  type SpotlightConfig,
  type TopmostConfig,
  type WheelAdjustConfig,
} from '@/lib/ipc';
import { resolveLocale, translate, type I18nKey } from '@/lib/i18n-dictionaries';
import { createLogger } from '@/lib/logger';

const PATCH_DEBOUNCE_MS = 50;
const TOAST_SUCCESS_INFO_AUTO_DISMISS_MS = 3200;
const TOAST_WARNING_AUTO_DISMISS_MS = 5500;
const storeLogger = createLogger('config-store');

export interface StoreErrorState {
  code: string;
  message: string;
  traceId: string;
}

export type StoreToastVariant = 'info' | 'success' | 'warning' | 'error';

export interface StoreToast {
  id: number;
  variant: StoreToastVariant;
  title: string;
  message: string;
  traceId?: string;
}

type ConfigSectionKey = Exclude<keyof AppConfig, 'schemaVersion'>;

const BATCH_MACRO_LABEL_KEYS: Record<BatchMacroAction, I18nKey> = {
  shrinkAll: 'hotkeys.action.batchShrinkAll.label',
  minimizeAllPip: 'hotkeys.action.batchMinimizeAllPip.label',
  exitAllPip: 'hotkeys.action.batchExitAllPip.label',
  untopAll: 'hotkeys.action.batchUntopAll.label',
  toggleAnchors: 'hotkeys.action.batchToggleAnchors.label',
  toggleDesktopSpotlight: 'hotkeys.action.toggleDesktopSpotlight.label',
  triggerSpotlightPulse: 'hotkeys.action.triggerSpotlightPulse.label',
  toggleAutoDimInactive: 'hotkeys.macro.toggleAutoDimInactive.label',
};

let pendingPatch: AppConfigPatch | null = null;
let debounceTimer: ReturnType<typeof setTimeout> | null = null;
let mutationGeneration = 0;
let inFlightCount = 0;
let initSequence = 0;
let toastSequence = 1;
let toastAutoDismissTimer: ReturnType<typeof setTimeout> | null = null;
let unsubscribeConfigUpdated: (() => void) | null = null;

function clearToastAutoDismissTimer(): void {
  if (toastAutoDismissTimer !== null) {
    clearTimeout(toastAutoDismissTimer);
    toastAutoDismissTimer = null;
  }
}

function mergeIncomingHotkeyStatuses(
  incomingHotkeys: HotkeysConfig,
  previousStatuses: Record<HotkeyAction, HotkeyBindState>,
): Record<HotkeyAction, HotkeyBindState> {
  const analyzed = analyzeHotkeysConfig(incomingHotkeys);
  for (const action of HOTKEY_ACTIONS) {
    const prev = previousStatuses[action];
    const next = analyzed[action];
    if (
      prev?.status === 'systemConflict' &&
      next.status === 'bound' &&
      next.canonical === prev.canonical
    ) {
      analyzed[action] = prev;
    }
  }
  return analyzed;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function mergePatchObjects(
  base: Record<string, unknown>,
  incoming: Record<string, unknown>,
): Record<string, unknown> {
  const result: Record<string, unknown> = { ...base };
  for (const [key, val] of Object.entries(incoming)) {
    if (val === undefined) {
      continue;
    }
    const existing = result[key];
    if (isPlainRecord(existing) && isPlainRecord(val)) {
      result[key] = mergePatchObjects(existing, val);
    } else if (Array.isArray(val)) {
      result[key] = JSON.parse(JSON.stringify(val));
    } else if (isPlainRecord(val)) {
      result[key] = JSON.parse(JSON.stringify(val));
    } else {
      result[key] = val;
    }
  }
  return result;
}

function clearPendingDebounce(): void {
  if (debounceTimer !== null) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
  pendingPatch = null;
}

function createInitialState() {
  const initialConfig = cloneAppConfig(DEFAULT_APP_CONFIG);
  return {
    config: initialConfig,
    hotkeyStatuses: analyzeHotkeysConfig(initialConfig.hotkeys),
    runtimeStatus: null as RuntimeStatus | null,
    runningApps: [] as RunningAppInfo[],
    initialized: false,
    loading: false,
    saving: false,
    refreshingApps: false,
    lastError: null as StoreErrorState | null,
    toast: null as StoreToast | null,
  };
}

export interface ConfigStoreState {
  config: AppConfig;
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>;
  runtimeStatus: RuntimeStatus | null;
  runningApps: RunningAppInfo[];
  initialized: boolean;
  loading: boolean;
  saving: boolean;
  refreshingApps: boolean;
  lastError: StoreErrorState | null;
  toast: StoreToast | null;

  initialize: () => Promise<void>;
  flushPendingPatch: () => Promise<void>;

  updateGeneral: (patch: Partial<GeneralConfig>) => void;
  updateHoverToolbar: (patch: Partial<HoverToolbarConfig>) => void;
  updateTopmost: (patch: Partial<TopmostConfig>) => void;
  updateOpacity: (patch: Partial<OpacityConfig>) => void;
  updatePip: (patch: Partial<PipConfig>) => void;
  updateAnchors: (patch: Partial<AnchorsConfig>) => void;
  updateFilters: (patch: Partial<FiltersConfig>) => void;
  updateSpotlight: (patch: Partial<SpotlightConfig>) => void;
  updateWheelAdjust: (patch: Partial<WheelAdjustConfig>) => void;
  updateHotkeys: (patch: Partial<HotkeysConfig>) => void;
  updateAppRules: (patch: Partial<AppRulesConfig>) => void;

  resetConfig: () => Promise<boolean>;
  exportConfigJson: () => Promise<string | null>;
  importConfigJson: (rawJson: string) => Promise<boolean>;
  refreshRuntimeStatus: (options?: { silent?: boolean }) => Promise<RuntimeStatus | null>;
  refreshRunningApps: () => Promise<RunningAppInfo[]>;
  saveAppProfile: (profile: SavedAppProfile) => Promise<boolean>;
  deleteAppProfile: (profileId: string) => Promise<boolean>;
  requestAdminRestart: () => Promise<boolean>;
  restoreAllWindows: () => Promise<RestoreWindowsResult | null>;
  triggerBatchMacro: (action: BatchMacroAction) => Promise<boolean>;

  clearError: () => void;
  dismissToast: () => void;
}

export const useConfigStore = create<ConfigStoreState>((set, get) => {
  const tStore = (key: I18nKey, params?: Record<string, string | number>): string =>
    translate(resolveLocale(get().config.general.language), key, params);

  const recordIpcError = (action: string, title: string, err: unknown): StoreErrorState => {
    clearToastAutoDismissTimer();
    const normalized = normalizeIpcError(err);
    const errorState: StoreErrorState = {
      code: normalized.code,
      message: normalized.message,
      traceId: normalized.traceId,
    };
    if (!(err instanceof LumaPaneIpcError)) {
      storeLogger.error(action, normalized, {
        code: normalized.code,
        traceId: normalized.traceId,
      });
    }
    set({
      lastError: errorState,
      toast: {
        id: toastSequence++,
        variant: 'error',
        title,
        message: normalized.message,
        traceId: normalized.traceId,
      },
    });
    return errorState;
  };

  const pushToast = (variant: StoreToastVariant, title: string, message: string): void => {
    clearToastAutoDismissTimer();
    const nextId = toastSequence++;
    set({
      toast: {
        id: nextId,
        variant,
        title,
        message,
      },
    });

    const autoDismissMs =
      variant === 'success' || variant === 'info'
        ? TOAST_SUCCESS_INFO_AUTO_DISMISS_MS
        : variant === 'warning'
          ? TOAST_WARNING_AUTO_DISMISS_MS
          : null;

    if (autoDismissMs !== null) {
      toastAutoDismissTimer = setTimeout(() => {
        toastAutoDismissTimer = null;
        if (get().toast?.id === nextId) {
          set({ toast: null });
        }
      }, autoDismissMs);
    }
  };

  const flushPendingPatch = async (): Promise<void> => {
    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
      debounceTimer = null;
    }

    if (pendingPatch === null) {
      return;
    }

    const patchToSend = pendingPatch;
    pendingPatch = null;
    const sentGeneration = mutationGeneration;
    inFlightCount += 1;
    set({ saving: true });

    try {
      const result = await ipcClient.patchConfig(patchToSend);
      if (mutationGeneration === sentGeneration) {
        set((state) => ({
          config: result.config,
          hotkeyStatuses: result.hotkeyStatuses,
          runtimeStatus: state.runtimeStatus
            ? { ...state.runtimeStatus, hotkeyStatuses: result.hotkeyStatuses }
            : state.runtimeStatus,
        }));
      }
      if (result.warnings && result.warnings.length > 0) {
        pushToast('warning', tStore('toast.privilegeWarningTitle'), result.warnings.join(' '));
      }
    } catch (err) {
      recordIpcError('patch_config', tStore('toast.patchFailed'), err);
    } finally {
      inFlightCount = Math.max(0, inFlightCount - 1);
      set({ saving: inFlightCount > 0 || pendingPatch !== null });
    }
  };

  const scheduleSectionPatch = <K extends ConfigSectionKey>(
    section: K,
    partial: Partial<AppConfig[K]>,
  ): void => {
    mutationGeneration += 1;

    set((state) => {
      const nextSection = {
        ...state.config[section],
        ...partial,
      } as AppConfig[K];

      const nextConfig: AppConfig = {
        ...state.config,
        [section]: nextSection,
      };

      const nextHotkeyStatuses =
        section === 'hotkeys'
          ? mergeIncomingHotkeyStatuses(nextConfig.hotkeys, state.hotkeyStatuses)
          : state.hotkeyStatuses;

      return {
        config: nextConfig,
        hotkeyStatuses: nextHotkeyStatuses,
        lastError: null,
      };
    });

    const sectionPatch = { [section]: partial } as Record<string, unknown>;
    pendingPatch = mergePatchObjects(
      (pendingPatch ?? {}) as Record<string, unknown>,
      sectionPatch,
    ) as AppConfigPatch;

    if (debounceTimer !== null) {
      clearTimeout(debounceTimer);
    }
    debounceTimer = setTimeout(() => {
      debounceTimer = null;
      void flushPendingPatch();
    }, PATCH_DEBOUNCE_MS);
  };

  return {
    ...createInitialState(),

    initialize: async () => {
      const token = ++initSequence;
      set({ loading: true, lastError: null });
      try {
        const [config, runtimeStatus] = await Promise.all([
          ipcClient.getConfig(),
          ipcClient.getRuntimeStatus(),
        ]);

        if (token !== initSequence) {
          return;
        }

        const unsub = await ipcClient.onConfigUpdated((incomingConfig) => {
          // Ignore backend echoes while a newer local optimistic edit is pending or in flight
          if (pendingPatch !== null || inFlightCount > 0) {
            return;
          }
          set((state) => {
            const nextHotkeyStatuses = mergeIncomingHotkeyStatuses(
              incomingConfig.hotkeys,
              state.hotkeyStatuses,
            );
            return {
              config: incomingConfig,
              hotkeyStatuses: nextHotkeyStatuses,
              runtimeStatus: state.runtimeStatus
                ? { ...state.runtimeStatus, hotkeyStatuses: nextHotkeyStatuses }
                : state.runtimeStatus,
            };
          });
        });

        if (token !== initSequence) {
          unsub();
          return;
        }

        if (unsubscribeConfigUpdated) {
          unsubscribeConfigUpdated();
        }
        unsubscribeConfigUpdated = unsub;

        set({
          config,
          runtimeStatus,
          hotkeyStatuses: runtimeStatus.hotkeyStatuses,
          initialized: true,
          loading: false,
        });
      } catch (err) {
        if (token !== initSequence) {
          return;
        }
        set({ loading: false });
        recordIpcError('initialize', tStore('toast.initFailed'), err);
      }
    },

    flushPendingPatch,

    updateGeneral: (patch) => scheduleSectionPatch('general', patch),
    updateHoverToolbar: (patch) => scheduleSectionPatch('hoverToolbar', patch),
    updateTopmost: (patch) => scheduleSectionPatch('topmost', patch),
    updateOpacity: (patch) => scheduleSectionPatch('opacity', patch),
    updatePip: (patch) => scheduleSectionPatch('pip', patch),
    updateAnchors: (patch) => scheduleSectionPatch('anchors', patch),
    updateFilters: (patch) => scheduleSectionPatch('filters', patch),
    updateSpotlight: (patch) => scheduleSectionPatch('spotlight', patch),
    updateWheelAdjust: (patch) => scheduleSectionPatch('wheelAdjust', patch),
    updateHotkeys: (patch) => scheduleSectionPatch('hotkeys', patch),
    updateAppRules: (patch) => scheduleSectionPatch('appRules', patch),

    resetConfig: async () => {
      clearPendingDebounce();
      const sentGeneration = ++mutationGeneration;
      inFlightCount += 1;
      set({ saving: true, lastError: null });
      try {
        const result = await ipcClient.resetConfig();
        if (mutationGeneration === sentGeneration) {
          set((state) => ({
            config: result.config,
            hotkeyStatuses: result.hotkeyStatuses,
            runtimeStatus: state.runtimeStatus
              ? { ...state.runtimeStatus, hotkeyStatuses: result.hotkeyStatuses }
              : state.runtimeStatus,
          }));
        }
        pushToast('success', tStore('toast.resetTitle'), tStore('toast.resetDesc'));
        return true;
      } catch (err) {
        recordIpcError('reset_config', tStore('toast.resetFailed'), err);
        return false;
      } finally {
        inFlightCount = Math.max(0, inFlightCount - 1);
        set({ saving: inFlightCount > 0 || pendingPatch !== null });
      }
    },

    exportConfigJson: async () => {
      await flushPendingPatch();
      try {
        const json = await ipcClient.exportConfigJson();
        pushToast('success', tStore('toast.exportTitle'), tStore('toast.exportDesc'));
        return json;
      } catch (err) {
        recordIpcError('export_config_json', tStore('toast.exportFailed'), err);
        return null;
      }
    },

    importConfigJson: async (rawJson: string) => {
      clearPendingDebounce();
      const sentGeneration = ++mutationGeneration;
      inFlightCount += 1;
      set({ saving: true, lastError: null });
      try {
        const result = await ipcClient.importConfigJson(rawJson);
        if (mutationGeneration === sentGeneration) {
          set((state) => ({
            config: result.config,
            hotkeyStatuses: result.hotkeyStatuses,
            runtimeStatus: state.runtimeStatus
              ? { ...state.runtimeStatus, hotkeyStatuses: result.hotkeyStatuses }
              : state.runtimeStatus,
          }));
        }
        if (result.warnings && result.warnings.length > 0) {
          pushToast('warning', tStore('toast.importWarningTitle'), result.warnings.join(' '));
        } else {
          pushToast('success', tStore('toast.importTitle'), tStore('toast.importDesc'));
        }
        return true;
      } catch (err) {
        recordIpcError('import_config_json', tStore('toast.importFailed'), err);
        return false;
      } finally {
        inFlightCount = Math.max(0, inFlightCount - 1);
        set({ saving: inFlightCount > 0 || pendingPatch !== null });
      }
    },

    refreshRuntimeStatus: async (options?: { silent?: boolean }) => {
      try {
        const status = await ipcClient.getRuntimeStatus();
        set({
          runtimeStatus: status,
          hotkeyStatuses: status.hotkeyStatuses,
        });
        return status;
      } catch (err) {
        if (!options?.silent) {
          recordIpcError('get_runtime_status', tStore('toast.statusFailed'), err);
        }
        return null;
      }
    },

    refreshRunningApps: async () => {
      set({ refreshingApps: true });
      try {
        const apps = await ipcClient.listRunningApps();
        set({ runningApps: apps, refreshingApps: false });
        return apps;
      } catch (err) {
        set({ refreshingApps: false });
        recordIpcError('list_running_apps', tStore('toast.runningAppsFailed'), err);
        return get().runningApps;
      }
    },

    saveAppProfile: async (profile: SavedAppProfile) => {
      await get().flushPendingPatch();
      const sentGeneration = ++mutationGeneration;
      inFlightCount += 1;
      set({ saving: true, lastError: null });
      try {
        const updatedConfig = await ipcClient.saveAppProfile(profile);
        if (mutationGeneration === sentGeneration) {
          set({ config: updatedConfig });
        }
        pushToast(
          'success',
          tStore('toast.profileSavedTitle'),
          tStore('toast.profileSavedDesc', { exe: profile.exeName }),
        );
        return true;
      } catch (err) {
        recordIpcError('save_app_profile', tStore('toast.profileSaveFailed'), err);
        return false;
      } finally {
        inFlightCount = Math.max(0, inFlightCount - 1);
        set({ saving: inFlightCount > 0 || pendingPatch !== null });
      }
    },

    deleteAppProfile: async (profileId: string) => {
      await get().flushPendingPatch();
      const sentGeneration = ++mutationGeneration;
      inFlightCount += 1;
      set({ saving: true, lastError: null });
      try {
        const updatedConfig = await ipcClient.deleteAppProfile(profileId);
        if (mutationGeneration === sentGeneration) {
          set({ config: updatedConfig });
        }
        pushToast('info', tStore('toast.profileDeletedTitle'), tStore('toast.profileDeletedDesc'));
        return true;
      } catch (err) {
        recordIpcError('delete_app_profile', tStore('toast.profileDeleteFailed'), err);
        return false;
      } finally {
        inFlightCount = Math.max(0, inFlightCount - 1);
        set({ saving: inFlightCount > 0 || pendingPatch !== null });
      }
    },

    requestAdminRestart: async () => {
      set({ lastError: null });
      try {
        await ipcClient.requestAdminRestart();
        pushToast('info', tStore('toast.adminRestartTitle'), tStore('toast.adminRestartDesc'));
        await get().refreshRuntimeStatus();
        return true;
      } catch (err) {
        recordIpcError('request_admin_restart', tStore('toast.adminRestartFailed'), err);
        return false;
      }
    },

    restoreAllWindows: async () => {
      set({ lastError: null });
      try {
        const result = await ipcClient.restoreAllWindows();
        pushToast(
          'success',
          tStore('toast.restoreWindowsTitle'),
          tStore('toast.restoreWindowsDesc', { count: result.restoredCount }),
        );
        await get().refreshRuntimeStatus();
        return result;
      } catch (err) {
        recordIpcError('restore_all_windows', tStore('toast.restoreWindowsFailed'), err);
        return null;
      }
    },

    triggerBatchMacro: async (action: BatchMacroAction) => {
      set({ lastError: null });
      try {
        await ipcClient.triggerBatchMacro(action);
        pushToast(
          'success',
          tStore('toast.batchMacroTitle'),
          tStore('toast.batchMacroDesc', { label: tStore(BATCH_MACRO_LABEL_KEYS[action]) }),
        );
        await get().refreshRuntimeStatus();
        return true;
      } catch (err) {
        recordIpcError('trigger_batch_macro', tStore('toast.batchMacroFailed'), err);
        return false;
      }
    },

    clearError: () => {
      clearToastAutoDismissTimer();
      set({ lastError: null });
    },
    dismissToast: () => {
      clearToastAutoDismissTimer();
      set({ toast: null });
    },
  };
});

export function resetStoreForTests(): void {
  clearPendingDebounce();
  clearToastAutoDismissTimer();
  mutationGeneration = 0;
  inFlightCount = 0;
  initSequence = 0;
  toastSequence = 1;
  if (unsubscribeConfigUpdated) {
    unsubscribeConfigUpdated();
    unsubscribeConfigUpdated = null;
  }
  useConfigStore.setState(createInitialState());
}
