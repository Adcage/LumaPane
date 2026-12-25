import * as React from 'react';
import {
  AlertTriangle,
  ArrowLeftRight,
  CheckCircle2,
  Crosshair,
  Keyboard,
  Loader2,
  Mouse,
  Play,
  RefreshCw,
  Search,
  Sparkles,
  Zap,
} from 'lucide-react';

import { HotkeyRecorder } from '@/components/business/HotkeyRecorder';
import { SettingSection } from '@/components/business/SettingSection';
import type { SettingsNavKey } from '@/components/business/SettingsSidebar';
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
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n, type I18nKey } from '@/lib/i18n';
import {
  HOTKEY_ACTIONS,
  WHEEL_ADJUST_TARGETS,
  WHEEL_TOGGLE_IDLE_MAX_MS,
  WHEEL_TOGGLE_IDLE_MIN_MS,
  ipcClient,
  isWheelHotkeyAction,
  parseAndNormalizeHotkey,
  type BatchMacroAction,
  type HotkeyAction,
  type HotkeyBindState,
  type HotkeyConflictCandidate,
  type HotkeyOwnerCaptureResult,
  type HotkeysConfig,
  type WheelAdjustItemConfig,
  type WheelAdjustTarget,
  type WheelTriggerMode,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';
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

function normalizeComboForCompare(
  raw: string | undefined,
  allowModifierOnly = false,
): string {
  if (!raw || raw.trim().length === 0) return '';
  try {
    return parseAndNormalizeHotkey(raw, allowModifierOnly) ?? raw.trim();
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
    const existing = normalizeComboForCompare(
      hotkeys[candidateAction],
      isWheelHotkeyAction(candidateAction),
    );
    if (existing.toUpperCase() === targetUpper) {
      return candidateAction;
    }
  }
  return null;
}

const RECOMMENDED_HOTKEY_CANDIDATES: Record<HotkeyAction, readonly string[]> = {
  toggleTopmost: ['Ctrl+Alt+Z', 'Ctrl+Alt+T', 'Ctrl+Shift+Alt+Z'],
  toggleOpacity: ['Ctrl+Alt+A', 'Ctrl+Alt+O', 'Ctrl+Shift+Alt+A'],
  opacityCoarseUp: ['Ctrl+Alt+Up', 'Ctrl+Shift+Alt+Equal'],
  opacityCoarseDown: ['Ctrl+Alt+Down', 'Ctrl+Shift+Alt+Minus'],
  opacityFineUp: ['Ctrl+Shift+Alt+Up', 'Ctrl+Alt+Period'],
  opacityFineDown: ['Ctrl+Shift+Alt+Down', 'Ctrl+Alt+Comma'],
  opacityReset: ['Ctrl+Alt+0', 'Ctrl+Shift+Alt+0'],
  toggleClickThrough: ['Ctrl+Alt+X', 'Ctrl+Alt+K', 'Ctrl+Shift+Alt+X'],
  togglePip: ['Ctrl+Alt+P', 'Ctrl+Alt+V', 'Ctrl+Shift+Alt+P'],
  togglePipInteract: ['Ctrl+Alt+I', 'Ctrl+Alt+E', 'Ctrl+Shift+Alt+I'],
  startPipCrop: ['Ctrl+Alt+C', 'Ctrl+Alt+R', 'Ctrl+Shift+Alt+C'],
  toggleDark: ['Ctrl+Alt+D', 'Ctrl+Alt+N', 'Ctrl+Shift+Alt+D'],
  togglePaper: ['Ctrl+Alt+G', 'Ctrl+Alt+B', 'Ctrl+Shift+Alt+G'],
  toggleMonochrome: ['Ctrl+Alt+K', 'Ctrl+Shift+Alt+K'],
  toggleDimmer: ['Ctrl+Alt+J', 'Ctrl+Shift+Alt+J'],
  toggleAcrylic: ['Ctrl+Alt+Y', 'Ctrl+Shift+Alt+Y'],
  toggleSpotlight: ['Ctrl+Alt+F', 'Ctrl+Alt+L', 'Ctrl+Shift+Alt+F'],
  toggleDesktopSpotlight: ['Ctrl+Alt+Shift+G', 'Ctrl+Alt+Shift+L', 'Ctrl+Alt+Y'],
  triggerSpotlightPulse: ['Ctrl+Alt+Space', 'Ctrl+Alt+U', 'Ctrl+Alt+Shift+U'],
  toggleAutoDimInactive: ['Ctrl+Shift+Alt+F', 'Ctrl+Alt+H'],
  toggleAnchor: ['Ctrl+Alt+M', 'Ctrl+Alt+H', 'Ctrl+Shift+Alt+M'],
  applyRememberedState: ['Ctrl+Alt+R', 'Ctrl+Shift+Alt+R'],
  wheelOpacityCoarse: ['Ctrl+Alt+W', 'Alt+Shift+O'],
  wheelOpacityFine: ['Ctrl+Shift+Alt+W', 'Ctrl+Alt+O'],
  wheelSpotlightSizeCoarse: ['Ctrl+Alt+F1', 'Ctrl+Shift+Alt+F1'],
  wheelSpotlightSizeFine: ['Ctrl+Alt+F2', 'Ctrl+Shift+Alt+F2'],
  wheelSpotlightDimCoarse: ['Ctrl+Alt+F3', 'Ctrl+Shift+Alt+F3'],
  wheelSpotlightDimFine: ['Ctrl+Alt+F4', 'Ctrl+Shift+Alt+F4'],
  wheelPaperWarmthCoarse: ['Ctrl+Alt+F5', 'Ctrl+Shift+Alt+F5'],
  wheelPaperWarmthFine: ['Ctrl+Alt+F6', 'Ctrl+Shift+Alt+F6'],
  wheelDimmerLevelCoarse: ['Ctrl+Alt+F7', 'Ctrl+Shift+Alt+F7'],
  wheelDimmerLevelFine: ['Ctrl+Alt+F8', 'Ctrl+Shift+Alt+F8'],
  wheelAcrylicOpacityCoarse: ['Ctrl+Alt+F9', 'Ctrl+Shift+Alt+F9'],
  wheelAcrylicOpacityFine: ['Ctrl+Alt+F10', 'Ctrl+Shift+Alt+F10'],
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

type HotkeyGroupKey = 'all' | 'topmost' | 'pip' | 'anchors' | 'filters' | 'batch';

interface WheelStepBindingMeta {
  target: WheelAdjustTarget;
  precision: 'coarse' | 'fine';
  unit: '%' | 'px';
  stepOptions: readonly number[];
}

const OPACITY_COARSE_STEP_OPTIONS = [5, 10, 15, 20, 25] as const;
const OPACITY_FINE_STEP_OPTIONS = [1, 2, 3, 5] as const;

const WHEEL_ACTION_STEP_META: Partial<Record<HotkeyAction, WheelStepBindingMeta>> = {
  wheelOpacityCoarse: { target: 'opacity', precision: 'coarse', unit: '%', stepOptions: [5, 8, 10, 15, 20, 25] },
  wheelOpacityFine: { target: 'opacity', precision: 'fine', unit: '%', stepOptions: [1, 2, 3, 5] },
  wheelSpotlightSizeCoarse: { target: 'spotlightSize', precision: 'coarse', unit: 'px', stepOptions: [12, 16, 24, 32, 48] },
  wheelSpotlightSizeFine: { target: 'spotlightSize', precision: 'fine', unit: 'px', stepOptions: [2, 4, 6, 8, 12] },
  wheelSpotlightDimCoarse: { target: 'spotlightDim', precision: 'coarse', unit: '%', stepOptions: [5, 8, 10, 15, 20] },
  wheelSpotlightDimFine: { target: 'spotlightDim', precision: 'fine', unit: '%', stepOptions: [1, 2, 3, 5] },
  wheelPaperWarmthCoarse: { target: 'paperWarmth', precision: 'coarse', unit: '%', stepOptions: [5, 8, 10, 15, 20] },
  wheelPaperWarmthFine: { target: 'paperWarmth', precision: 'fine', unit: '%', stepOptions: [1, 2, 3, 5] },
  wheelDimmerLevelCoarse: { target: 'dimmerLevel', precision: 'coarse', unit: '%', stepOptions: [4, 6, 8, 10, 15] },
  wheelDimmerLevelFine: { target: 'dimmerLevel', precision: 'fine', unit: '%', stepOptions: [1, 2, 3, 5] },
  wheelAcrylicOpacityCoarse: { target: 'acrylicOpacity', precision: 'coarse', unit: '%', stepOptions: [4, 6, 8, 10, 15] },
  wheelAcrylicOpacityFine: { target: 'acrylicOpacity', precision: 'fine', unit: '%', stepOptions: [1, 2, 3, 5] },
};

const VALID_HOTKEY_GROUPS: readonly HotkeyGroupKey[] = [
  'all',
  'topmost',
  'pip',
  'anchors',
  'filters',
  'batch',
];

interface HotkeyEntryMeta {
  action: HotkeyAction;
  group: Exclude<HotkeyGroupKey, 'all'>;
  labelKey: I18nKey;
  descriptionKey: I18nKey;
  stepKind?: 'coarse' | 'fine';
  macroAction?: BatchMacroAction;
}

const HOTKEY_ENTRIES: readonly HotkeyEntryMeta[] = [
  // Topmost & Opacity
  {
    action: 'toggleTopmost',
    group: 'topmost',
    labelKey: 'hotkeys.action.toggleTopmost.label',
    descriptionKey: 'hotkeys.action.toggleTopmost.desc',
  },
  {
    action: 'toggleOpacity',
    group: 'topmost',
    labelKey: 'hotkeys.action.toggleOpacity.label',
    descriptionKey: 'hotkeys.action.toggleOpacity.desc',
  },
  {
    action: 'wheelOpacityCoarse',
    group: 'topmost',
    labelKey: 'hotkeys.action.wheelOpacityCoarse.label',
    descriptionKey: 'hotkeys.action.wheelOpacityCoarse.desc',
  },
  {
    action: 'wheelOpacityFine',
    group: 'topmost',
    labelKey: 'hotkeys.action.wheelOpacityFine.label',
    descriptionKey: 'hotkeys.action.wheelOpacityFine.desc',
  },
  {
    action: 'opacityCoarseUp',
    group: 'topmost',
    labelKey: 'hotkeys.action.opacityCoarseUp.label',
    descriptionKey: 'hotkeys.action.opacityCoarseUp.desc',
    stepKind: 'coarse',
  },
  {
    action: 'opacityCoarseDown',
    group: 'topmost',
    labelKey: 'hotkeys.action.opacityCoarseDown.label',
    descriptionKey: 'hotkeys.action.opacityCoarseDown.desc',
    stepKind: 'coarse',
  },
  {
    action: 'opacityFineUp',
    group: 'topmost',
    labelKey: 'hotkeys.action.opacityFineUp.label',
    descriptionKey: 'hotkeys.action.opacityFineUp.desc',
    stepKind: 'fine',
  },
  {
    action: 'opacityFineDown',
    group: 'topmost',
    labelKey: 'hotkeys.action.opacityFineDown.label',
    descriptionKey: 'hotkeys.action.opacityFineDown.desc',
    stepKind: 'fine',
  },
  {
    action: 'opacityReset',
    group: 'topmost',
    labelKey: 'hotkeys.action.opacityReset.label',
    descriptionKey: 'hotkeys.action.opacityReset.desc',
  },
  {
    action: 'toggleClickThrough',
    group: 'topmost',
    labelKey: 'hotkeys.action.toggleClickThrough.label',
    descriptionKey: 'hotkeys.action.toggleClickThrough.desc',
  },
  // PiP & Crop
  {
    action: 'togglePip',
    group: 'pip',
    labelKey: 'hotkeys.action.togglePip.label',
    descriptionKey: 'hotkeys.action.togglePip.desc',
  },
  {
    action: 'togglePipInteract',
    group: 'pip',
    labelKey: 'hotkeys.action.togglePipInteract.label',
    descriptionKey: 'hotkeys.action.togglePipInteract.desc',
  },
  {
    action: 'startPipCrop',
    group: 'pip',
    labelKey: 'hotkeys.action.startPipCrop.label',
    descriptionKey: 'hotkeys.action.startPipCrop.desc',
  },
  // Floating Anchors
  {
    action: 'toggleAnchor',
    group: 'anchors',
    labelKey: 'hotkeys.action.toggleAnchor.label',
    descriptionKey: 'hotkeys.action.toggleAnchor.desc',
  },
  // Eye-Care Filters & Focus Spotlight
  {
    action: 'toggleDark',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleDark.label',
    descriptionKey: 'hotkeys.action.toggleDark.desc',
  },
  {
    action: 'togglePaper',
    group: 'filters',
    labelKey: 'hotkeys.action.togglePaper.label',
    descriptionKey: 'hotkeys.action.togglePaper.desc',
  },
  {
    action: 'wheelPaperWarmthCoarse',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelPaperWarmthCoarse.label',
    descriptionKey: 'hotkeys.action.wheelPaperWarmthCoarse.desc',
  },
  {
    action: 'wheelPaperWarmthFine',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelPaperWarmthFine.label',
    descriptionKey: 'hotkeys.action.wheelPaperWarmthFine.desc',
  },
  {
    action: 'toggleMonochrome',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleMonochrome.label',
    descriptionKey: 'hotkeys.action.toggleMonochrome.desc',
  },
  {
    action: 'toggleDimmer',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleDimmer.label',
    descriptionKey: 'hotkeys.action.toggleDimmer.desc',
  },
  {
    action: 'wheelDimmerLevelCoarse',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelDimmerLevelCoarse.label',
    descriptionKey: 'hotkeys.action.wheelDimmerLevelCoarse.desc',
  },
  {
    action: 'wheelDimmerLevelFine',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelDimmerLevelFine.label',
    descriptionKey: 'hotkeys.action.wheelDimmerLevelFine.desc',
  },
  {
    action: 'toggleAcrylic',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleAcrylic.label',
    descriptionKey: 'hotkeys.action.toggleAcrylic.desc',
  },
  {
    action: 'wheelAcrylicOpacityCoarse',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelAcrylicOpacityCoarse.label',
    descriptionKey: 'hotkeys.action.wheelAcrylicOpacityCoarse.desc',
  },
  {
    action: 'wheelAcrylicOpacityFine',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelAcrylicOpacityFine.label',
    descriptionKey: 'hotkeys.action.wheelAcrylicOpacityFine.desc',
  },
  {
    action: 'toggleSpotlight',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleSpotlight.label',
    descriptionKey: 'hotkeys.action.toggleSpotlight.desc',
  },
  {
    action: 'wheelSpotlightSizeCoarse',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelSpotlightSizeCoarse.label',
    descriptionKey: 'hotkeys.action.wheelSpotlightSizeCoarse.desc',
  },
  {
    action: 'wheelSpotlightSizeFine',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelSpotlightSizeFine.label',
    descriptionKey: 'hotkeys.action.wheelSpotlightSizeFine.desc',
  },
  {
    action: 'wheelSpotlightDimCoarse',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelSpotlightDimCoarse.label',
    descriptionKey: 'hotkeys.action.wheelSpotlightDimCoarse.desc',
  },
  {
    action: 'wheelSpotlightDimFine',
    group: 'filters',
    labelKey: 'hotkeys.action.wheelSpotlightDimFine.label',
    descriptionKey: 'hotkeys.action.wheelSpotlightDimFine.desc',
  },
  {
    action: 'toggleDesktopSpotlight',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleDesktopSpotlight.label',
    descriptionKey: 'hotkeys.action.toggleDesktopSpotlight.desc',
    macroAction: 'toggleDesktopSpotlight',
  },
  {
    action: 'triggerSpotlightPulse',
    group: 'filters',
    labelKey: 'hotkeys.action.triggerSpotlightPulse.label',
    descriptionKey: 'hotkeys.action.triggerSpotlightPulse.desc',
    macroAction: 'triggerSpotlightPulse',
  },
  {
    action: 'toggleAutoDimInactive',
    group: 'filters',
    labelKey: 'hotkeys.action.toggleAutoDimInactive.label',
    descriptionKey: 'hotkeys.action.toggleAutoDimInactive.desc',
    macroAction: 'toggleAutoDimInactive',
  },
  // Batch Macros & App Memory
  {
    action: 'applyRememberedState',
    group: 'batch',
    labelKey: 'hotkeys.action.applyRememberedState.label',
    descriptionKey: 'hotkeys.action.applyRememberedState.desc',
  },
  {
    action: 'batchShrinkAll',
    group: 'batch',
    labelKey: 'hotkeys.action.batchShrinkAll.label',
    descriptionKey: 'hotkeys.action.batchShrinkAll.desc',
    macroAction: 'shrinkAll',
  },
  {
    action: 'batchMinimizeAllPip',
    group: 'batch',
    labelKey: 'hotkeys.action.batchMinimizeAllPip.label',
    descriptionKey: 'hotkeys.action.batchMinimizeAllPip.desc',
    macroAction: 'minimizeAllPip',
  },
  {
    action: 'batchExitAllPip',
    group: 'batch',
    labelKey: 'hotkeys.action.batchExitAllPip.label',
    descriptionKey: 'hotkeys.action.batchExitAllPip.desc',
    macroAction: 'exitAllPip',
  },
  {
    action: 'batchUntopAll',
    group: 'batch',
    labelKey: 'hotkeys.action.batchUntopAll.label',
    descriptionKey: 'hotkeys.action.batchUntopAll.desc',
    macroAction: 'untopAll',
  },
  {
    action: 'batchToggleAnchors',
    group: 'batch',
    labelKey: 'hotkeys.action.batchToggleAnchors.label',
    descriptionKey: 'hotkeys.action.batchToggleAnchors.desc',
    macroAction: 'toggleAnchors',
  },
] as const;

const HOTKEY_GROUP_TABS: ReadonlyArray<{ key: HotkeyGroupKey; labelKey: I18nKey }> = [
  { key: 'all', labelKey: 'hotkeys.groupAll' },
  { key: 'topmost', labelKey: 'hotkeys.groupTopmost' },
  { key: 'pip', labelKey: 'hotkeys.groupPip' },
  { key: 'anchors', labelKey: 'hotkeys.groupAnchors' },
  { key: 'filters', labelKey: 'hotkeys.groupFilters' },
  { key: 'batch', labelKey: 'hotkeys.groupBatch' },
];

export interface HotkeysMacrosPageProps {
  requestedTab?: string;
  onNavigateSection?: (key: SettingsNavKey, tab?: string) => void;
}

export function HotkeysMacrosPage({ requestedTab }: HotkeysMacrosPageProps) {
  const { t, isEn } = useI18n();
  const hotkeys = useConfigStore((s) => s.config.hotkeys);
  const opacity = useConfigStore((s) => s.config.opacity);
  const wheelAdjust = useConfigStore((s) => s.config.wheelAdjust);
  const hotkeyStatuses = useConfigStore((s) => s.hotkeyStatuses);
  const updateHotkeys = useConfigStore((s) => s.updateHotkeys);
  const updateOpacity = useConfigStore((s) => s.updateOpacity);
  const updateWheelAdjust = useConfigStore((s) => s.updateWheelAdjust);
  const flushPendingPatch = useConfigStore((s) => s.flushPendingPatch);
  const triggerBatchMacro = useConfigStore((s) => s.triggerBatchMacro);

  const [activeGroup, setActiveGroup] = React.useState<HotkeyGroupKey>(() =>
    requestedTab && VALID_HOTKEY_GROUPS.includes(requestedTab as HotkeyGroupKey)
      ? (requestedTab as HotkeyGroupKey)
      : 'all',
  );
  const [searchQuery, setSearchQuery] = React.useState('');
  const [onlyConflicts, setOnlyConflicts] = React.useState(false);

  React.useEffect(() => {
    if (requestedTab && VALID_HOTKEY_GROUPS.includes(requestedTab as HotkeyGroupKey)) {
      setActiveGroup(requestedTab as HotkeyGroupKey);
    }
  }, [requestedTab]);

  const updateWheelItem = React.useCallback(
    (target: WheelAdjustTarget, patch: Partial<WheelAdjustItemConfig>) => {
      const nextItems = WHEEL_ADJUST_TARGETS.map((itemTarget) => {
        const existing = wheelAdjust.items.find((i) => i.target === itemTarget) ?? {
          target: itemTarget,
          enabled: true,
          coarseStep: 10,
          fineStep: 2,
        };
        return itemTarget === target ? { ...existing, ...patch } : existing;
      });
      updateWheelAdjust({ enabled: true, items: nextItems });
    },
    [wheelAdjust.items, updateWheelAdjust],
  );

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

  const entryByAction = React.useMemo(() => {
    const map: Partial<Record<HotkeyAction, HotkeyEntryMeta>> = {};
    for (const item of HOTKEY_ENTRIES) {
      map[item.action] = item;
    }
    return map;
  }, []);

  const formatEntryLabel = React.useCallback(
    (entry: HotkeyEntryMeta) => {
      if (entry.stepKind === 'coarse') {
        return t(entry.labelKey, { step: opacity.coarseStepPercent });
      }
      if (entry.stepKind === 'fine') {
        return t(entry.labelKey, { step: opacity.fineStepPercent });
      }
      return t(entry.labelKey);
    },
    [opacity.coarseStepPercent, opacity.fineStepPercent, t],
  );

  const getActionLabel = React.useCallback(
    (action: HotkeyAction) => {
      const entry = entryByAction[action];
      return entry ? formatEntryLabel(entry) : action;
    },
    [entryByAction, formatEntryLabel],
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
        const probe = await ipcClient.probeHotkeyAvailability(nextCanonical, action);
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

      const allowModifierOnly = isWheelHotkeyAction(action);
      const nextCanonical = normalizeComboForCompare(trimmed, allowModifierOnly);
      const currentCanonical = normalizeComboForCompare(hotkeys[action], allowModifierOnly);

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

  const canSwapInternalConflict = React.useMemo(() => {
    if (!pendingInternalConflict) return false;
    const prev = pendingInternalConflict.currentActionPreviousCombo;
    if (prev.length === 0) return false;
    if (isWheelHotkeyAction(pendingInternalConflict.conflictAction)) {
      return true;
    }
    try {
      return parseAndNormalizeHotkey(prev, false) !== null;
    } catch {
      return false;
    }
  }, [pendingInternalConflict]);

  const handleConfirmInternalSwap = async () => {
    const pending = pendingInternalConflict;
    if (!pending || !canSwapInternalConflict) return;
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
    const suggested = normalizeComboForCompare(
      pending.suggestedAlternative,
      isWheelHotkeyAction(pending.action),
    );
    setPendingExternalConflict(null);

    const conflictAction = findInternalConflictAction(hotkeys, pending.action, suggested);
    if (conflictAction && conflictAction !== pending.clearInternalConflictAction) {
      setPendingInternalConflict({
        action: pending.action,
        conflictAction,
        combo: suggested,
        currentActionPreviousCombo: normalizeComboForCompare(
          hotkeys[pending.action],
          isWheelHotkeyAction(pending.action),
        ),
      });
      return;
    }

    if (pending.clearInternalConflictAction) {
      updateHotkeys({
        [pending.clearInternalConflictAction]: '',
        [pending.action]: suggested,
      });
    } else {
      updateHotkeys({ [pending.action]: suggested });
    }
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
          const probe = await ipcClient.probeHotkeyAvailability(candidate, action);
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
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
            {t('hotkeys.title')}
          </h2>
          <p className="text-sm text-[var(--text-secondary)]">{t('hotkeys.subtitle')}</p>
        </div>

        <Popover>
          <PopoverTrigger asChild>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="wheel-prefs-trigger"
              className="shrink-0 gap-1.5"
            >
              <Mouse className="h-3.5 w-3.5 text-[var(--accent-primary)]" aria-hidden="true" />
              <span>{t('hotkeys.wheel.sectionTitle')}</span>
            </Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-80 space-y-4 p-4" data-testid="wheel-prefs-popover">
            <div className="space-y-0.5">
              <p className="text-sm font-medium text-[var(--text-primary)]">
                {t('hotkeys.wheel.sectionTitle')}
              </p>
              <p className="text-xs text-[var(--text-secondary)]">
                {t('hotkeys.wheel.sectionDesc')}
              </p>
            </div>

            <div className="flex items-start justify-between gap-3">
              <div className="space-y-0.5">
                <p className="text-xs font-medium text-[var(--text-primary)]">
                  {t('hotkeys.wheel.showBubbleTitle')}
                </p>
                <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                  {t('hotkeys.wheel.showBubbleDesc')}
                </p>
              </div>
              <Switch
                checked={wheelAdjust.showBubble}
                aria-label={t('hotkeys.wheel.showBubbleTitle')}
                data-testid="wheel-show-bubble-switch"
                onCheckedChange={(showBubble) => updateWheelAdjust({ showBubble })}
              />
            </div>

            <div className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
              <p className="text-xs font-medium text-[var(--text-primary)]">
                {t('hotkeys.wheel.triggerModeTitle')}
              </p>
              <div
                className="space-y-1.5"
                role="radiogroup"
                aria-label={t('hotkeys.wheel.triggerModeTitle')}
              >
                {(
                  [
                    {
                      value: 'hold' as WheelTriggerMode,
                      titleKey: 'hotkeys.wheel.modeHold' as I18nKey,
                      descKey: 'hotkeys.wheel.modeHoldDesc' as I18nKey,
                    },
                    {
                      value: 'toggle' as WheelTriggerMode,
                      titleKey: 'hotkeys.wheel.modeToggle' as I18nKey,
                      descKey: 'hotkeys.wheel.modeToggleDesc' as I18nKey,
                    },
                  ] as const
                ).map((opt) => {
                  const selected = wheelAdjust.triggerMode === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      data-testid={`wheel-trigger-mode-${opt.value}`}
                      onClick={() => updateWheelAdjust({ triggerMode: opt.value })}
                      className={cn(
                        'flex w-full cursor-pointer flex-col gap-0.5 rounded-[var(--radius-control)] border p-2.5 text-left transition-colors',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)]',
                      )}
                    >
                      <span className="text-xs font-medium text-[var(--text-primary)]">
                        {t(opt.titleKey)}
                      </span>
                      <span className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                        {t(opt.descKey)}
                      </span>
                    </button>
                  );
                })}
              </div>

              {wheelAdjust.triggerMode === 'toggle' && (
                <div className="space-y-1.5 pt-1">
                  <div className="flex items-center justify-between text-[11px]">
                    <span className="text-[var(--text-secondary)]">
                      {t('hotkeys.wheel.idleTimeoutTitle')}
                    </span>
                    <Badge variant="secondary">{wheelAdjust.toggleIdleTimeoutMs} ms</Badge>
                  </div>
                  <Slider
                    min={WHEEL_TOGGLE_IDLE_MIN_MS}
                    max={WHEEL_TOGGLE_IDLE_MAX_MS}
                    step={250}
                    value={[wheelAdjust.toggleIdleTimeoutMs]}
                    aria-label={t('hotkeys.wheel.idleTimeoutTitle')}
                    data-testid="wheel-idle-timeout-slider"
                    onValueChange={([toggleIdleTimeoutMs]) => {
                      if (typeof toggleIdleTimeoutMs === 'number') {
                        updateWheelAdjust({ toggleIdleTimeoutMs });
                      }
                    }}
                  />
                </div>
              )}
            </div>

            <div className="flex items-start justify-between gap-3 border-t border-[var(--border-subtle)] pt-3">
              <div className="space-y-0.5">
                <p className="text-xs font-medium text-[var(--text-primary)]">
                  {t('hotkeys.wheel.topEdgeCueTitle')}
                </p>
                <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                  {t('hotkeys.wheel.topEdgeCueDesc')}
                </p>
              </div>
              <Switch
                checked={wheelAdjust.topEdgeCueWheelOpacity}
                aria-label={t('hotkeys.wheel.topEdgeCueTitle')}
                data-testid="wheel-top-edge-cue-switch"
                onCheckedChange={(topEdgeCueWheelOpacity) =>
                  updateWheelAdjust({ topEdgeCueWheelOpacity })
                }
              />
            </div>
          </PopoverContent>
        </Popover>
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
                    ? t('hotkeys.conflictDetailInternal', { count: conflictSummary.internal })
                    : null,
                  conflictSummary.system > 0
                    ? t('hotkeys.conflictDetailSystem', { count: conflictSummary.system })
                    : null,
                  conflictSummary.invalid > 0
                    ? t('hotkeys.conflictDetailInvalid', { count: conflictSummary.invalid })
                    : null,
                ]
                  .filter(Boolean)
                  .join(' · ')}
                {t('hotkeys.conflictHighlightHint')}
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

      {/* Search & Functional Group Tabs */}
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="relative min-w-[220px] flex-1">
            <Search
              className="pointer-events-none absolute top-1/2 left-3 h-4 w-4 -translate-y-1/2 text-[var(--text-muted)]"
              aria-hidden="true"
            />
            <Input
              value={searchQuery}
              onChange={(event) => setSearchQuery(event.target.value)}
              placeholder={t('hotkeys.searchPlaceholder')}
              data-testid="hotkeys-search-input"
              className="pl-9"
            />
          </div>
          <Button
            type="button"
            size="sm"
            variant={onlyConflicts ? 'default' : 'outline'}
            data-testid="hotkeys-filter-conflicts"
            onClick={() => setOnlyConflicts((prev) => !prev)}
          >
            {t('hotkeys.onlyConflictBtn', { count: conflictSummary.total })}
          </Button>
        </div>

        <Tabs
          value={activeGroup}
          onValueChange={(next) => {
            if (VALID_HOTKEY_GROUPS.includes(next as HotkeyGroupKey)) {
              setActiveGroup(next as HotkeyGroupKey);
            }
          }}
        >
          <TabsList className="flex h-auto flex-wrap justify-start gap-1">
            {HOTKEY_GROUP_TABS.map((group) => {
              const count =
                group.key === 'all'
                  ? HOTKEY_ENTRIES.length
                  : HOTKEY_ENTRIES.filter((entry) => entry.group === group.key).length;
              return (
                <TabsTrigger
                  key={group.key}
                  value={group.key}
                  data-testid={`tab-hotkeys-${group.key}`}
                >
                  <span>{t(group.labelKey)}</span>
                  <Badge variant="secondary" className="ml-1.5 px-1.5 py-0 text-[10px]">
                    {count}
                  </Badge>
                </TabsTrigger>
              );
            })}
          </TabsList>
        </Tabs>
      </div>

      {(() => {
        const trimmed = searchQuery.trim().toLowerCase();
        const visibleGroups =
          activeGroup === 'all'
            ? (['topmost', 'pip', 'anchors', 'filters', 'batch'] as const)
            : ([activeGroup] as const);

        const sections = visibleGroups
          .map((groupKey) => {
            const items = HOTKEY_ENTRIES.filter((entry) => {
              if (entry.group !== groupKey) return false;
              const bindState = hotkeyStatuses[entry.action];
              const isConflict =
                bindState &&
                (bindState.status === 'internalConflict' ||
                  bindState.status === 'systemConflict' ||
                  bindState.status === 'invalid');
              if (onlyConflicts && !isConflict) return false;
              if (!trimmed) return true;
              const label = formatEntryLabel(entry).toLowerCase();
              const desc = t(entry.descriptionKey).toLowerCase();
              const combo = (hotkeys[entry.action] ?? '').toLowerCase();
              return label.includes(trimmed) || desc.includes(trimmed) || combo.includes(trimmed);
            });
            return { groupKey, items };
          })
          .filter((sec) => sec.items.length > 0);

        if (sections.length === 0) {
          return (
            <div className="rounded-[var(--radius-card)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-card)] px-6 py-10 text-center text-sm text-[var(--text-muted)]">
              {t('hotkeys.emptySearch')}
            </div>
          );
        }

        const groupLabelMap: Record<Exclude<HotkeyGroupKey, 'all'>, I18nKey> = {
          topmost: 'hotkeys.groupTopmost',
          pip: 'hotkeys.groupPip',
          anchors: 'hotkeys.groupAnchors',
          filters: 'hotkeys.groupFilters',
          batch: 'hotkeys.groupBatch',
        };

        return sections.map(({ groupKey, items }) => (
          <SettingSection
            key={groupKey}
            title={t(groupLabelMap[groupKey])}
            icon={groupKey === 'batch' ? <Zap className="h-4 w-4" /> : <Keyboard className="h-4 w-4" />}
          >
            {items.map((item) => {
              const label = formatEntryLabel(item);
              const desc = t(item.descriptionKey);
              const wheelMeta = WHEEL_ACTION_STEP_META[item.action];

              if (item.stepKind) {
                const isCoarse = item.stepKind === 'coarse';
                const curStep = isCoarse ? opacity.coarseStepPercent : opacity.fineStepPercent;
                const baseOptions: readonly number[] = isCoarse
                  ? OPACITY_COARSE_STEP_OPTIONS
                  : OPACITY_FINE_STEP_OPTIONS;
                const stepOptions = baseOptions.includes(curStep)
                  ? baseOptions
                  : [...baseOptions, curStep].sort((a, b) => a - b);

                return (
                  <HotkeyRecorder
                    key={item.action}
                    action={item.action}
                    label={label}
                    description={desc}
                    value={hotkeys[item.action]}
                    bindState={hotkeyStatuses[item.action]}
                    testId={`hotkey-${item.action}`}
                    extraControl={
                      <Select
                        value={String(curStep)}
                        onValueChange={(nextVal) => {
                          const parsed = Number(nextVal);
                          if (!Number.isNaN(parsed)) {
                            updateOpacity(
                              isCoarse
                                ? { coarseStepPercent: parsed }
                                : { fineStepPercent: parsed },
                            );
                          }
                        }}
                      >
                        <SelectTrigger
                          data-testid={`opacity-step-${item.action}`}
                          aria-label={
                            isCoarse ? t('topmost.coarseStepTitle') : t('topmost.fineStepTitle')
                          }
                          className="h-8 w-[104px] text-xs"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {stepOptions.map((stepVal) => (
                            <SelectItem key={stepVal} value={String(stepVal)}>
                              {t('topmost.stepOptionLabel', { percent: stepVal })}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    }
                    onChange={(nextShortcut) => {
                      void handleHotkeyRecorded(item.action, nextShortcut);
                    }}
                  />
                );
              }

              if (wheelMeta) {
                const itemCfg = wheelAdjust.items.find((i) => i.target === wheelMeta.target);
                const curStep =
                  wheelMeta.precision === 'coarse'
                    ? (itemCfg?.coarseStep ?? wheelMeta.stepOptions[0])
                    : (itemCfg?.fineStep ?? wheelMeta.stepOptions[0]);
                const stepOptions = wheelMeta.stepOptions.includes(curStep)
                  ? wheelMeta.stepOptions
                  : [...wheelMeta.stepOptions, curStep].sort((a, b) => a - b);

                return (
                  <HotkeyRecorder
                    key={item.action}
                    action={item.action}
                    label={label}
                    description={desc}
                    value={hotkeys[item.action]}
                    bindState={hotkeyStatuses[item.action]}
                    testId={`hotkey-${item.action}`}
                    allowModifierOnly
                    extraControl={
                      <Select
                        value={String(curStep)}
                        onValueChange={(nextVal) => {
                          const parsed = Number(nextVal);
                          if (!Number.isNaN(parsed)) {
                            updateWheelItem(
                              wheelMeta.target,
                              wheelMeta.precision === 'coarse'
                                ? { coarseStep: parsed }
                                : { fineStep: parsed },
                            );
                          }
                        }}
                      >
                        <SelectTrigger
                          data-testid={`wheel-step-${item.action}`}
                          aria-label={`${label} ${t('hotkeys.wheel.coarseStep')}`}
                          className="h-8 w-[104px] text-xs"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {stepOptions.map((stepVal) => (
                            <SelectItem key={stepVal} value={String(stepVal)}>
                              {t('hotkeys.wheel.coarseStep')} ±{stepVal}
                              {wheelMeta.unit}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    }
                    onChange={(nextShortcut) => {
                      if (nextShortcut.trim().length > 0) {
                        updateWheelItem(wheelMeta.target, { enabled: true });
                      }
                      void handleHotkeyRecorded(item.action, nextShortcut);
                    }}
                  />
                );
              }

              if (item.macroAction) {
                const macroAction = item.macroAction;
                return (
                  <div
                    key={item.action}
                    className="flex flex-col gap-2 sm:flex-row sm:items-center"
                  >
                    <HotkeyRecorder
                      action={item.action}
                      label={label}
                      description={desc}
                      value={hotkeys[item.action]}
                      bindState={hotkeyStatuses[item.action]}
                      testId={`hotkey-${item.action}`}
                      className="flex-1"
                      onChange={(nextShortcut) => {
                        void handleHotkeyRecorded(item.action, nextShortcut);
                      }}
                    />
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={runningMacro === macroAction}
                      aria-label={t('hotkeys.runMacroAria', { label })}
                      data-testid={`macro-run-${macroAction}`}
                      onClick={() => {
                        void handleTriggerMacro(macroAction);
                      }}
                      className="shrink-0 sm:h-10 sm:px-3.5"
                    >
                      <Play className="h-3.5 w-3.5" aria-hidden="true" />
                      <span>
                        {runningMacro === macroAction ? t('hotkeys.running') : t('hotkeys.runNow')}
                      </span>
                    </Button>
                  </div>
                );
              }

              return (
                <HotkeyRecorder
                  key={item.action}
                  action={item.action}
                  label={label}
                  description={desc}
                  value={hotkeys[item.action]}
                  bindState={hotkeyStatuses[item.action]}
                  testId={`hotkey-${item.action}`}
                  onChange={(nextShortcut) => {
                    void handleHotkeyRecorded(item.action, nextShortcut);
                  }}
                />
              );
            })}
          </SettingSection>
        ));
      })()}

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
            {canSwapInternalConflict && (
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
