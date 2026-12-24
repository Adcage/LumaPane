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
  type TopmostConfig,
} from '@/lib/ipc';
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

const BATCH_MACRO_LABELS: Record<BatchMacroAction, string> = {
  shrinkAll: '一键收缩全部窗口',
  minimizeAllPip: '一键最小化全部画中画',
  exitAllPip: '一键退出全部画中画',
  untopAll: '一键解除全部置顶',
  toggleAnchors: '一键显隐全部悬浮锚点',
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
        pushToast('warning', '系统权限提示', result.warnings.join(' '));
      }
    } catch (err) {
      recordIpcError('patch_config', '配置同步失败', err);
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
        recordIpcError('initialize', '初始化设置中心失败', err);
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
        pushToast('success', '已重置配置', '所有设置项已恢复为默认值并即时生效');
        return true;
      } catch (err) {
        recordIpcError('reset_config', '重置配置失败', err);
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
        pushToast('success', '导出成功', '当前配置已生成 JSON 快照');
        return json;
      } catch (err) {
        recordIpcError('export_config_json', '导出配置失败', err);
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
          pushToast('warning', '导入成功（含权限提示）', result.warnings.join(' '));
        } else {
          pushToast('success', '导入成功', '配置已校验并热重载应用');
        }
        return true;
      } catch (err) {
        recordIpcError('import_config_json', '导入配置失败', err);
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
          recordIpcError('get_runtime_status', '获取运行状态失败', err);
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
        recordIpcError('list_running_apps', '读取运行中的应用失败', err);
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
        pushToast('success', '已保存应用规则', `已更新 ${profile.exeName} 的专属窗口预设`);
        return true;
      } catch (err) {
        recordIpcError('save_app_profile', '保存应用规则失败', err);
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
        pushToast('info', '已删除应用规则', '选定的单应用预设已移除');
        return true;
      } catch (err) {
        recordIpcError('delete_app_profile', '删除应用规则失败', err);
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
        pushToast('info', '正在提权重启', '已发起管理员权限重启请求');
        await get().refreshRuntimeStatus();
        return true;
      } catch (err) {
        recordIpcError('request_admin_restart', '管理员提权未完成', err);
        return false;
      }
    },

    restoreAllWindows: async () => {
      set({ lastError: null });
      try {
        const result = await ipcClient.restoreAllWindows();
        pushToast(
          'success',
          '已还原窗口状态',
          `已安全恢复 ${result.restoredCount} 个受管窗口的原始样式`,
        );
        await get().refreshRuntimeStatus();
        return result;
      } catch (err) {
        recordIpcError('restore_all_windows', '还原窗口失败', err);
        return null;
      }
    },

    triggerBatchMacro: async (action: BatchMacroAction) => {
      set({ lastError: null });
      try {
        await ipcClient.triggerBatchMacro(action);
        pushToast('success', '批量操作已执行', `已触发「${BATCH_MACRO_LABELS[action]}」`);
        await get().refreshRuntimeStatus();
        return true;
      } catch (err) {
        recordIpcError('trigger_batch_macro', '批量操作失败', err);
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
