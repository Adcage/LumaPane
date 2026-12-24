import * as React from 'react';
import {
  AlertTriangle,
  ArrowLeftRight,
  CheckCircle2,
  Crosshair,
  Keyboard,
  Loader2,
  Play,
  RefreshCw,
  Sparkles,
  Zap,
} from 'lucide-react';

import { HotkeyRecorder } from '@/components/business/HotkeyRecorder';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { useI18n } from '@/lib/i18n';
import {
  HOTKEY_ACTIONS,
  ipcClient,
  parseAndNormalizeHotkey,
  type BatchMacroAction,
  type HotkeyAction,
  type HotkeyBindState,
  type HotkeyConflictCandidate,
  type HotkeyOwnerCaptureResult,
  type HotkeysConfig,
} from '@/lib/ipc';
import { useConfigStore } from '@/stores/useConfigStore';

interface PendingInternalConflict {
  action: HotkeyAction;
  conflictAction: HotkeyAction;
  combo: string;
  currentActionPreviousCombo: string;
}

interface PendingExternalConflict {
  action: HotkeyAction;
  combo: string;
  reason?: string;
  suggestedAlternative?: string;
  likelyOwners: HotkeyConflictCandidate[];
  clearInternalConflictAction?: HotkeyAction;
}

const OWNER_CAPTURE_TIMEOUT_MS = 5000;

function normalizeComboForCompare(raw: string | undefined): string {
  if (!raw || raw.trim().length === 0) return '';
  try {
    return parseAndNormalizeHotkey(raw) ?? raw.trim();
  } catch {
    return raw.trim();
  }
}

function findInternalConflictAction(
  hotkeys: HotkeysConfig,
  currentAction: HotkeyAction,
  nextCanonical: string,
): HotkeyAction | null {
  const targetUpper = nextCanonical.toUpperCase();
  if (!targetUpper) return null;
  for (const candidateAction of HOTKEY_ACTIONS) {
    if (candidateAction === currentAction) continue;
    const existing = normalizeComboForCompare(hotkeys[candidateAction]);
    if (existing.toUpperCase() === targetUpper) {
      return candidateAction;
    }
  }
  return null;
}

const RECOMMENDED_HOTKEY_CANDIDATES: Record<HotkeyAction, readonly string[]> = {
  toggleTopmost: ['Ctrl+Alt+Z', 'Ctrl+Alt+T', 'Ctrl+Shift+Alt+Z'],
  toggleOpacity: ['Ctrl+Alt+A', 'Ctrl+Alt+O', 'Ctrl+Shift+Alt+A'],
  toggleClickThrough: ['Ctrl+Alt+X', 'Ctrl+Alt+K', 'Ctrl+Shift+Alt+X'],
  togglePip: ['Ctrl+Alt+P', 'Ctrl+Alt+V', 'Ctrl+Shift+Alt+P'],
  togglePipInteract: ['Ctrl+Alt+I', 'Ctrl+Alt+E', 'Ctrl+Shift+Alt+I'],
  startPipCrop: ['Ctrl+Alt+C', 'Ctrl+Alt+R', 'Ctrl+Shift+Alt+C'],
  toggleDark: ['Ctrl+Alt+D', 'Ctrl+Alt+N', 'Ctrl+Shift+Alt+D'],
  toggleGlass: ['Ctrl+Alt+G', 'Ctrl+Alt+B', 'Ctrl+Shift+Alt+G'],
  toggleAnchor: ['Ctrl+Alt+M', 'Ctrl+Alt+H', 'Ctrl+Shift+Alt+M'],
  batchShrinkAll: ['Ctrl+Alt+1', 'Ctrl+Shift+Alt+1'],
  batchMinimizeAllPip: ['Ctrl+Alt+2', 'Ctrl+Shift+Alt+2'],
  batchExitAllPip: ['Ctrl+Alt+3', 'Ctrl+Shift+Alt+3'],
  batchUntopAll: ['Ctrl+Alt+4', 'Ctrl+Shift+Alt+4'],
  batchToggleAnchors: ['Ctrl+Alt+5', 'Ctrl+Shift+Alt+5'],
};

const FALLBACK_RECOMMENDED_POOL: readonly string[] = [
  'Ctrl+Alt+6',
  'Ctrl+Alt+7',
  'Ctrl+Alt+8',
  'Ctrl+Alt+9',
  'Ctrl+Alt+0',
  'Ctrl+Alt+Q',
  'Ctrl+Alt+W',
  'Ctrl+Alt+Y',
  'Ctrl+Alt+U',
  'Ctrl+Alt+J',
  'Ctrl+Alt+L',
  'Ctrl+Shift+Alt+F9',
  'Ctrl+Shift+Alt+F10',
  'Ctrl+Shift+Alt+F11',
];

export function buildRecommendedHotkeyPatch(
  hotkeys: HotkeysConfig,
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>,
): Partial<HotkeysConfig> {
  const occupied = new Set<string>();
  const problematic: HotkeyAction[] = [];

  for (const action of HOTKEY_ACTIONS) {
    const state = hotkeyStatuses[action];
    if (
      state &&
      (state.status === 'systemConflict' ||
        state.status === 'internalConflict' ||
        state.status === 'invalid')
    ) {
      problematic.push(action);
      if (state.status === 'systemConflict') {
        occupied.add(state.canonical.toUpperCase());
      }
      continue;
    }

    const activeCanonical =
      state?.status === 'bound' ? state.canonical : (hotkeys[action] ?? '').trim();
    if (activeCanonical.length > 0) {
      occupied.add(activeCanonical.toUpperCase());
    }
  }

  const patch: Partial<HotkeysConfig> = {};
  for (const action of problematic) {
    const candidates = [
      ...RECOMMENDED_HOTKEY_CANDIDATES[action],
      ...FALLBACK_RECOMMENDED_POOL,
    ];
    const picked = candidates.find((combo) => !occupied.has(combo.toUpperCase()));
    if (picked) {
      patch[action] = picked;
      occupied.add(picked.toUpperCase());
    }
  }
  return patch;
}

interface SingleWindowHotkeyMeta {
  action: HotkeyAction;
  label: string;
  description: string;
}

const SINGLE_WINDOW_HOTKEYS: readonly SingleWindowHotkeyMeta[] = [
  {
    action: 'toggleTopmost',
    label: '切换窗口置顶',
    description: '将当前前台焦点窗口固定在所有窗口最前端，并同步渲染抗锯齿外扩描边。',
  },
  {
    action: 'toggleOpacity',
    label: '切换窗口半透明',
    description: '在 100% 不透明与设定的默认半透明比例之间一键切换当前窗口。',
  },
  {
    action: 'toggleClickThrough',
    label: '切换点击穿透',
    description: '开启或关闭当前窗口的鼠标点击穿透（WS_EX_TRANSPARENT），可隔窗操作底层应用。',
  },
  {
    action: 'togglePip',
    label: '切换画中画 (PiP)',
    description: '将当前窗口转为可缩放的零拷贝实时画中画浮窗，再次按下还原原窗。',
  },
  {
    action: 'togglePipInteract',
    label: '切换画中画穿透交互',
    description: '在画中画只读观察态与穿透交互态（点击/滚轮/键入/智能拖拽）之间切换。',
  },
  {
    action: 'startPipCrop',
    label: '启动画中画区域裁剪',
    description: '唤起全屏智能磁吸区块裁剪器，框选当前窗口的局部区域生成专属小窗。',
  },
  {
    action: 'toggleDark',
    label: '切换智能暗黑模式',
    description: '为当前浅色窗口实时叠加 D3D11 智能暗黑反转护眼滤镜。',
  },
  {
    action: 'toggleGlass',
    label: '切换毛玻璃滤镜',
    description: '为当前窗口启用三层语义分割实时毛玻璃透视效果。',
  },
  {
    action: 'toggleAnchor',
    label: '切换窗口悬浮锚点',
    description: '将当前窗口收起为桌面侧边悬浮锚点气泡，或立即取消锚点固定。',
  },
] as const;

interface BatchMacroMeta {
  slot: HotkeyAction;
  macroAction: BatchMacroAction;
  label: string;
  description: string;
}

const BATCH_MACRO_HOTKEYS: readonly BatchMacroMeta[] = [
  {
    slot: 'batchShrinkAll',
    macroAction: 'shrinkAll',
    label: '一键收缩全部窗口为画中画',
    description: '批量将当前桌面活跃工作窗口折叠为整齐排列的画中画缩略图。',
  },
  {
    slot: 'batchMinimizeAllPip',
    macroAction: 'minimizeAllPip',
    label: '一键最小化全部画中画',
    description: '临时折叠隐藏所有正在显示的画中画浮窗，保持任务态随时可唤回。',
  },
  {
    slot: 'batchExitAllPip',
    macroAction: 'exitAllPip',
    label: '一键退出全部画中画',
    description: '关闭所有画中画缩略图，并将所有被保活隐藏的原窗口安全还原至原位。',
  },
  {
    slot: 'batchUntopAll',
    macroAction: 'untopAll',
    label: '一键解除全部置顶',
    description: '瞬间清除桌面上所有由 LumaPane 锁定的窗口置顶状态与高亮边框。',
  },
  {
    slot: 'batchToggleAnchors',
    macroAction: 'toggleAnchors',
    label: '一键显隐全部悬浮锚点',
    description: '快速隐藏或重新显示当前桌面侧边栏的所有悬浮锚点气泡。',
  },
] as const;

export function HotkeysMacrosPage() {
  const { t, isEn } = useI18n();
  const hotkeys = useConfigStore((s) => s.config.hotkeys);
  const hotkeyStatuses = useConfigStore((s) => s.hotkeyStatuses);
  const updateHotkeys = useConfigStore((s) => s.updateHotkeys);
  const flushPendingPatch = useConfigStore((s) => s.flushPendingPatch);
  const triggerBatchMacro = useConfigStore((s) => s.triggerBatchMacro);

  const [runningMacro, setRunningMacro] = React.useState<BatchMacroAction | null>(null);
  const [applyingRecommended, setApplyingRecommended] = React.useState(false);
  const [recheckingBindings, setRecheckingBindings] = React.useState(false);
  const [pendingInternalConflict, setPendingInternalConflict] =
    React.useState<PendingInternalConflict | null>(null);
  const [pendingExternalConflict, setPendingExternalConflict] =
    React.useState<PendingExternalConflict | null>(null);
  const [locatingOwner, setLocatingOwner] = React.useState(false);
  const [locateSecondsLeft, setLocateSecondsLeft] = React.useState(5);
  const [capturedOwnerResult, setCapturedOwnerResult] =
    React.useState<HotkeyOwnerCaptureResult | null>(null);
  const captureRequestIdRef = React.useRef(0);

  const resetExternalLocateState = React.useCallback(() => {
    captureRequestIdRef.current += 1;
    setLocatingOwner(false);
    setLocateSecondsLeft(Math.ceil(OWNER_CAPTURE_TIMEOUT_MS / 1000));
    setCapturedOwnerResult(null);
  }, []);

  React.useEffect(() => {
    if (!locatingOwner) return undefined;
    const timer = window.setInterval(() => {
      setLocateSecondsLeft((prev) => (prev > 1 ? prev - 1 : 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [locatingOwner]);

  const actionLabelMap = React.useMemo(() => {
    const map: Partial<Record<HotkeyAction, string>> = {};
    for (const item of SINGLE_WINDOW_HOTKEYS) {
      map[item.action] = item.label;
    }
    for (const item of BATCH_MACRO_HOTKEYS) {
      map[item.slot] = item.label;
    }
    return map;
  }, []);

  const getActionLabel = React.useCallback(
    (action: HotkeyAction) => actionLabelMap[action] ?? action,
    [actionLabelMap],
  );

  const conflictSummary = React.useMemo(() => {
    let internal = 0;
    let system = 0;
    let invalid = 0;

    for (const action of HOTKEY_ACTIONS) {
      const state = hotkeyStatuses[action];
      if (!state) continue;
      if (state.status === 'internalConflict') internal += 1;
      else if (state.status === 'systemConflict') system += 1;
      else if (state.status === 'invalid') invalid += 1;
    }

    return {
      total: internal + system + invalid,
      internal,
      system,
      invalid,
    };
  }, [hotkeyStatuses]);

  const probeAndApplyHotkey = React.useCallback(
    async (
      action: HotkeyAction,
      nextCanonical: string,
      clearInternalConflictAction?: HotkeyAction,
    ) => {
      try {
        const probe = await ipcClient.probeHotkeyAvailability(nextCanonical);
        if (!probe.available) {
          resetExternalLocateState();
          setPendingExternalConflict({
            action,
            combo: probe.canonical || nextCanonical,
            reason: probe.reason,
            suggestedAlternative: probe.suggestedAlternative,
            likelyOwners: probe.likelyOwners ?? [],
            clearInternalConflictAction,
          });
          return;
        }
        const resolved = probe.canonical || nextCanonical;
        if (clearInternalConflictAction) {
          updateHotkeys({ [clearInternalConflictAction]: '', [action]: resolved });
        } else {
          updateHotkeys({ [action]: resolved });
        }
        await flushPendingPatch();
      } catch {
        // Fallback to direct patch if probing fails unexpectedly; backend rebind still validates.
        if (clearInternalConflictAction) {
          updateHotkeys({ [clearInternalConflictAction]: '', [action]: nextCanonical });
        } else {
          updateHotkeys({ [action]: nextCanonical });
        }
        await flushPendingPatch();
      }
    },
    [flushPendingPatch, resetExternalLocateState, updateHotkeys],
  );

  const handleHotkeyRecorded = React.useCallback(
    async (action: HotkeyAction, nextShortcut: string) => {
      const trimmed = nextShortcut.trim();
      if (trimmed.length === 0) {
        updateHotkeys({ [action]: '' });
        return;
      }

      const nextCanonical = normalizeComboForCompare(trimmed);
      const currentCanonical = normalizeComboForCompare(hotkeys[action]);

      const conflictAction = findInternalConflictAction(hotkeys, action, nextCanonical);
      if (conflictAction) {
        setPendingInternalConflict({
          action,
          conflictAction,
          combo: nextCanonical,
          currentActionPreviousCombo: currentCanonical,
        });
        return;
      }

      await probeAndApplyHotkey(action, nextCanonical);
    },
    [hotkeys, probeAndApplyHotkey, updateHotkeys],
  );

  const handleConfirmInternalOverwrite = async () => {
    const pending = pendingInternalConflict;
    if (!pending) return;
    setPendingInternalConflict(null);
    await probeAndApplyHotkey(pending.action, pending.combo, pending.conflictAction);
  };

  const handleConfirmInternalSwap = async () => {
    const pending = pendingInternalConflict;
    if (!pending) return;
    setPendingInternalConflict(null);
    updateHotkeys({
      [pending.action]: pending.combo,
      [pending.conflictAction]: pending.currentActionPreviousCombo,
    });
    await flushPendingPatch();
  };

  const handleUseSuggestedExternal = async () => {
    const pending = pendingExternalConflict;
    if (!pending?.suggestedAlternative) return;
    setPendingExternalConflict(null);
    updateHotkeys({ [pending.action]: pending.suggestedAlternative });
    await flushPendingPatch();
  };

  const handleKeepExternalAnyway = async () => {
    const pending = pendingExternalConflict;
    if (!pending) return;
    setPendingExternalConflict(null);
    if (pending.clearInternalConflictAction) {
      updateHotkeys({
        [pending.clearInternalConflictAction]: '',
        [pending.action]: pending.combo,
      });
    } else {
      updateHotkeys({ [pending.action]: pending.combo });
    }
    await flushPendingPatch();
  };

  const handleTriggerMacro = async (macroAction: BatchMacroAction) => {
    setRunningMacro(macroAction);
    try {
      await triggerBatchMacro(macroAction);
    } finally {
      setRunningMacro((current) => (current === macroAction ? null : current));
    }
  };

  const handleApplyRecommended = async () => {
    const patch = buildRecommendedHotkeyPatch(hotkeys, hotkeyStatuses);
    const entries = Object.entries(patch) as [HotkeyAction, string][];
    if (entries.length === 0) return;
    setApplyingRecommended(true);
    try {
      const verifiedPatch: Partial<HotkeysConfig> = { ...patch };
      for (const [action, candidate] of entries) {
        try {
          const probe = await ipcClient.probeHotkeyAvailability(candidate);
          if (!probe.available && probe.suggestedAlternative) {
            verifiedPatch[action] = probe.suggestedAlternative;
          }
        } catch {
          // Keep static candidate if probe fails unexpectedly.
        }
      }
      updateHotkeys(verifiedPatch);
      await flushPendingPatch();
    } finally {
      setApplyingRecommended(false);
    }
  };

  const handleRecheckBindings = async () => {
    setRecheckingBindings(true);
    try {
      updateHotkeys({ ...hotkeys });
      await flushPendingPatch();
    } finally {
      setRecheckingBindings(false);
    }
  };

  const handleCloseExternalConflictDialog = () => {
    resetExternalLocateState();
    setPendingExternalConflict(null);
  };

  const handleLocateExternalOwner = async () => {
    if (locatingOwner) return;
    const reqId = ++captureRequestIdRef.current;
    setCapturedOwnerResult(null);
    setLocateSecondsLeft(Math.ceil(OWNER_CAPTURE_TIMEOUT_MS / 1000));
    setLocatingOwner(true);
    try {
      const result = await ipcClient.captureHotkeyConflictOwner(OWNER_CAPTURE_TIMEOUT_MS);
      if (captureRequestIdRef.current !== reqId) return;
      setCapturedOwnerResult(result);
    } catch (err) {
      if (captureRequestIdRef.current !== reqId) return;
      setCapturedOwnerResult({
        detected: false,
        message: err instanceof Error ? err.message : String(err),
      });
    } finally {
      if (captureRequestIdRef.current === reqId) {
        setLocatingOwner(false);
      }
    }
  };

  return (
    <div data-testid="page-hotkeys-macros" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('hotkeys.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('hotkeys.subtitle')}</p>
      </header>

      {conflictSummary.total > 0 && (
        <div
          role="alert"
          data-testid="hotkeys-conflict-banner"
          className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-card)] border border-[var(--status-danger)] bg-[var(--status-danger-subtle)] px-4 py-3 text-sm text-[var(--status-danger)]"
        >
          <div className="flex min-w-0 flex-1 items-start gap-3">
            <AlertTriangle className="mt-0.5 h-4.5 w-4.5 shrink-0" aria-hidden="true" />
            <div className="space-y-0.5">
              <div className="font-semibold">
                {t('hotkeys.conflictTitle', { count: conflictSummary.total })}
              </div>
              <p className="text-xs leading-relaxed opacity-90">
                {[
                  conflictSummary.internal > 0
                    ? `内部重复绑定 ${conflictSummary.internal} 项`
                    : null,
                  conflictSummary.system > 0
                    ? `已被系统或其他软件占用 ${conflictSummary.system} 项`
                    : null,
                  conflictSummary.invalid > 0
                    ? `组合键格式无效 ${conflictSummary.invalid} 项`
                    : null,
                ]
                  .filter(Boolean)
                  .join(' · ')}
                。下方已用红色边框标出受影响动作。
              </p>
            </div>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-2">
            {conflictSummary.system > 0 && (
              <Button
                size="sm"
                variant="outline"
                disabled={recheckingBindings}
                data-testid="hotkeys-recheck-bindings"
                onClick={() => {
                  void handleRecheckBindings();
                }}
                className="shrink-0 border-[var(--status-danger)] text-[var(--status-danger)] hover:bg-[var(--surface-elevated)]"
              >
                <RefreshCw
                  className={recheckingBindings ? 'h-3.5 w-3.5 animate-spin' : 'h-3.5 w-3.5'}
                  aria-hidden="true"
                />
                <span>
                  {recheckingBindings
                    ? t('hotkeys.recheckingBindings')
                    : t('hotkeys.recheckBindings')}
                </span>
              </Button>
            )}
            <Button
              size="sm"
              variant="secondary"
              disabled={applyingRecommended}
              data-testid="hotkeys-apply-recommended"
              onClick={() => {
                void handleApplyRecommended();
              }}
              className="shrink-0 border-[var(--status-danger)] text-[var(--status-danger)] hover:bg-[var(--surface-elevated)]"
            >
              <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
              <span>
                {applyingRecommended
                  ? t('hotkeys.applyingRecommended')
                  : t('hotkeys.applyRecommended')}
              </span>
            </Button>
          </div>
        </div>
      )}

      <SettingSection
        title={t('hotkeys.secSingleTitle')}
        subtitle={t('hotkeys.secSingleSub')}
        icon={<Keyboard className="h-4 w-4" />}
      >
        {SINGLE_WINDOW_HOTKEYS.map((item) => (
          <HotkeyRecorder
            key={item.action}
            action={item.action}
            label={item.label}
            description={item.description}
            value={hotkeys[item.action]}
            bindState={hotkeyStatuses[item.action]}
            testId={`hotkey-${item.action}`}
            onChange={(nextShortcut) => {
              void handleHotkeyRecorded(item.action, nextShortcut);
            }}
          />
        ))}
      </SettingSection>

      <SettingSection
        title={t('hotkeys.secBatchTitle')}
        subtitle={t('hotkeys.secBatchSub')}
        icon={<Zap className="h-4 w-4" />}
      >
        {BATCH_MACRO_HOTKEYS.map((item) => (
          <div
            key={item.slot}
            className="flex flex-col gap-2 sm:flex-row sm:items-center"
          >
            <HotkeyRecorder
              action={item.slot}
              label={item.label}
              description={item.description}
              value={hotkeys[item.slot]}
              bindState={hotkeyStatuses[item.slot]}
              testId={`hotkey-${item.slot}`}
              className="flex-1"
              onChange={(nextShortcut) => {
                void handleHotkeyRecorded(item.slot, nextShortcut);
              }}
            />
            <Button
              variant="secondary"
              size="sm"
              disabled={runningMacro === item.macroAction}
              aria-label={`立即执行${item.label}`}
              data-testid={`macro-run-${item.macroAction}`}
              onClick={() => {
                void handleTriggerMacro(item.macroAction);
              }}
              className="shrink-0 sm:h-10 sm:px-3.5"
            >
              <Play className="h-3.5 w-3.5" aria-hidden="true" />
              <span>
                {runningMacro === item.macroAction ? t('hotkeys.running') : t('hotkeys.runNow')}
              </span>
            </Button>
          </div>
        ))}
      </SettingSection>

      {/* Internal Hotkey Conflict Confirmation Dialog (Overwrite / Swap / Cancel) */}
      <Dialog
        open={pendingInternalConflict !== null}
        onOpenChange={(open) => {
          if (!open) setPendingInternalConflict(null);
        }}
      >
        <DialogContent data-testid="hotkey-internal-conflict-dialog">
          <DialogHeader>
            <div className="flex items-start gap-3">
              <span
                className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-[var(--status-warning-subtle)] text-[var(--status-warning)]"
                aria-hidden="true"
              >
                <AlertTriangle className="h-4.5 w-4.5" />
              </span>
              <div className="space-y-1">
                <DialogTitle>
                  {pendingInternalConflict
                    ? t('hotkeys.internalConflictTitle', {
                        combo: pendingInternalConflict.combo,
                      })
                    : ''}
                </DialogTitle>
                <DialogDescription>
                  {pendingInternalConflict
                    ? t('hotkeys.internalConflictDesc', {
                        combo: pendingInternalConflict.combo,
                        target: getActionLabel(pendingInternalConflict.conflictAction),
                        current: getActionLabel(pendingInternalConflict.action),
                      })
                    : ''}
                </DialogDescription>
              </div>
            </div>
          </DialogHeader>
          <DialogFooter className="mt-2 flex-wrap gap-2">
            <Button
              variant="secondary"
              data-testid="hotkey-conflict-cancel"
              onClick={() => setPendingInternalConflict(null)}
            >
              {t('hotkeys.internalConflictCancel')}
            </Button>
            {pendingInternalConflict &&
              pendingInternalConflict.currentActionPreviousCombo.length > 0 && (
                <Button
                  variant="outline"
                  data-testid="hotkey-conflict-swap"
                  onClick={() => {
                    void handleConfirmInternalSwap();
                  }}
                >
                  <ArrowLeftRight className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t('hotkeys.internalConflictSwap')}</span>
                </Button>
              )}
            <Button
              variant="destructive"
              data-testid="hotkey-conflict-overwrite"
              onClick={() => {
                void handleConfirmInternalOverwrite();
              }}
            >
              {t('hotkeys.internalConflictOverwrite')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* External OS / App Hotkey Conflict Warning Dialog (Scheme 1 + Scheme 2) */}
      <Dialog
        open={pendingExternalConflict !== null}
        onOpenChange={(open) => {
          if (!open) handleCloseExternalConflictDialog();
        }}
      >
        <DialogContent
          data-testid="hotkey-external-conflict-dialog"
          className="sm:max-w-[540px]"
        >
          <DialogHeader>
            <div className="flex items-start gap-3">
              <span
                className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-[var(--status-danger-subtle)] text-[var(--status-danger)]"
                aria-hidden="true"
              >
                <AlertTriangle className="h-4.5 w-4.5" />
              </span>
              <div className="space-y-1.5">
                <DialogTitle>
                  {pendingExternalConflict
                    ? t('hotkeys.externalConflictTitle', {
                        combo: pendingExternalConflict.combo,
                      })
                    : ''}
                </DialogTitle>
                <DialogDescription>
                  {pendingExternalConflict
                    ? t('hotkeys.externalConflictDesc', {
                        combo: pendingExternalConflict.combo,
                      })
                    : ''}
                </DialogDescription>
              </div>
            </div>
          </DialogHeader>

          {pendingExternalConflict && (
            <div className="space-y-3">
              {/* Scheme 1: Live running-process fingerprint matching */}
              <div
                data-testid="hotkey-ext-likely-owners"
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-elevated)] p-3 text-xs"
              >
                {pendingExternalConflict.likelyOwners.length > 0 ? (
                  <div className="space-y-2">
                    <div className="font-semibold text-[var(--text-primary)]">
                      {t('hotkeys.externalLikelyOwnersTitle')}
                    </div>
                    <ul className="space-y-2">
                      {pendingExternalConflict.likelyOwners.map((owner, index) => (
                        <li
                          key={`${owner.displayName}-${owner.exeName ?? 'os'}-${index}`}
                          data-testid={`hotkey-ext-owner-item-${index}`}
                          className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-2.5 py-2"
                        >
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="font-semibold text-[var(--text-primary)]">
                              {isEn ? owner.displayNameEn : owner.displayName}
                            </span>
                            {owner.exeName && (
                              <code className="rounded bg-[var(--surface-elevated)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--text-secondary)]">
                                {owner.exeName}
                              </code>
                            )}
                            <Badge
                              variant={owner.isSystemReserved ? 'warning' : 'secondary'}
                              className="ml-auto text-[10px]"
                            >
                              {owner.isSystemReserved
                                ? t('hotkeys.externalSystemReservedBadge')
                                : t('hotkeys.externalRunningBadge')}
                            </Badge>
                          </div>
                          <p className="mt-1 leading-relaxed text-[var(--text-secondary)]">
                            {isEn ? owner.guidanceEn : owner.guidance}
                          </p>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : (
                  <p className="leading-relaxed text-[var(--text-secondary)]">
                    {t('hotkeys.externalLikelyOwnersEmpty')}
                  </p>
                )}
              </div>

              {/* Scheme 2: User-initiated one-key-press owner detector */}
              <div
                data-testid="hotkey-ext-locate-section"
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-3 text-xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="font-semibold text-[var(--text-primary)]">
                      {t('hotkeys.externalLocateTitle')}
                    </div>
                    <p className="leading-relaxed text-[var(--text-secondary)]">
                      {t('hotkeys.externalLocateDesc', {
                        combo: pendingExternalConflict.combo,
                      })}
                    </p>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={locatingOwner}
                    data-testid="hotkey-ext-locate-owner-btn"
                    onClick={() => {
                      void handleLocateExternalOwner();
                    }}
                    className="shrink-0"
                  >
                    {locatingOwner ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                    ) : (
                      <Crosshair className="h-3.5 w-3.5" aria-hidden="true" />
                    )}
                    <span>
                      {locatingOwner
                        ? t('hotkeys.externalLocateListening', {
                            combo: pendingExternalConflict.combo,
                            seconds: locateSecondsLeft,
                          })
                        : capturedOwnerResult
                          ? t('hotkeys.externalLocateRetry')
                          : t('hotkeys.externalLocateButton')}
                    </span>
                  </Button>
                </div>

                {capturedOwnerResult?.detected && (
                  <div
                    data-testid="hotkey-ext-captured-owner"
                    role="status"
                    className="mt-2.5 flex items-start gap-2.5 rounded-[var(--radius-control)] border border-[var(--status-success)] bg-[var(--status-success-subtle)] px-2.5 py-2 text-[var(--status-success)]"
                  >
                    {capturedOwnerResult.iconDataUrl ? (
                      <img
                        src={capturedOwnerResult.iconDataUrl}
                        alt=""
                        className="mt-0.5 h-5 w-5 shrink-0 rounded-sm object-contain"
                      />
                    ) : (
                      <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                    )}
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex flex-wrap items-center gap-1.5 font-semibold">
                        <span>{t('hotkeys.externalLocateDetectedTitle')}</span>
                        {capturedOwnerResult.signal && (
                          <Badge variant="success" className="text-[10px]">
                            {capturedOwnerResult.signal === 'popup'
                              ? t('hotkeys.externalLocateSignalPopup')
                              : t('hotkeys.externalLocateSignalForeground')}
                          </Badge>
                        )}
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5 text-[var(--text-primary)]">
                        {capturedOwnerResult.exeName && (
                          <code className="rounded bg-[var(--surface-card)] px-1.5 py-0.5 font-mono text-[11px] font-semibold">
                            {capturedOwnerResult.exeName}
                          </code>
                        )}
                        {capturedOwnerResult.windowTitle && (
                          <span className="truncate text-[var(--text-secondary)]">
                            {capturedOwnerResult.windowTitle}
                          </span>
                        )}
                      </div>
                    </div>
                  </div>
                )}

                {capturedOwnerResult && !capturedOwnerResult.detected && (
                  <p
                    data-testid="hotkey-ext-capture-miss"
                    role="status"
                    className="mt-2.5 rounded-[var(--radius-control)] bg-[var(--surface-elevated)] px-2.5 py-2 leading-relaxed text-[var(--text-secondary)]"
                  >
                    {capturedOwnerResult.message}
                  </p>
                )}
              </div>
            </div>
          )}

          <DialogFooter className="mt-2 flex-wrap gap-2">
            <Button
              variant="secondary"
              data-testid="hotkey-ext-conflict-cancel"
              onClick={handleCloseExternalConflictDialog}
            >
              {t('hotkeys.externalConflictCancel')}
            </Button>
            <Button
              variant="outline"
              data-testid="hotkey-ext-conflict-keep"
              onClick={() => {
                resetExternalLocateState();
                void handleKeepExternalAnyway();
              }}
            >
              {t('hotkeys.externalConflictKeep')}
            </Button>
            {pendingExternalConflict?.suggestedAlternative && (
              <Button
                variant="default"
                data-testid="hotkey-ext-conflict-use-suggested"
                onClick={() => {
                  resetExternalLocateState();
                  void handleUseSuggestedExternal();
                }}
              >
                <Sparkles className="h-3.5 w-3.5" aria-hidden="true" />
                <span>
                  {t('hotkeys.externalConflictUseSuggested', {
                    combo: pendingExternalConflict.suggestedAlternative,
                  })}
                </span>
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
