import { resolveLocale, translate } from '../i18n-dictionaries';

export const CURRENT_SCHEMA_VERSION = 1;

export type ToolbarTriggerMode = 'topEdgeClick' | 'centerArrow' | 'minimizeButton';

export type ToolbarTheme = 'system' | 'dark' | 'light' | 'accent';

export type ToolbarButtonId = 'pip' | 'dark' | 'topmost' | 'anchor' | 'spotlight' | 'opacity';

export const TOOLBAR_BUTTON_IDS: readonly ToolbarButtonId[] = [
  'pip',
  'dark',
  'topmost',
  'anchor',
  'spotlight',
  'opacity',
] as const;

export interface ToolbarButtonItem {
  id: ToolbarButtonId;
  visible: boolean;
}

export type AnchorDockPreference = 'left' | 'right' | 'minMovement';

export type AnchorTitleDisplayMode = 'always' | 'never' | 'multiWindowOnly';

export type AnchorMouseAction = 'minimize' | 'close' | 'menu' | 'none';

export type RuleFilterMode = 'blacklist' | 'whitelist';

export interface NormalizedCropRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type WindowFilterToggleKind =
  | 'smartDark'
  | 'monochrome'
  | 'paperTint'
  | 'dimmer'
  | 'acrylic';

export interface WindowShaderEffects {
  smartDark: boolean;
  monochrome: boolean;
  paperTint: boolean;
  dimmer: boolean;
}

export type PaperPreset = 'kindle' | 'sage' | 'amber';

export type AcrylicTone = 'frostedLight' | 'liquidGlass' | 'auroraBlue' | 'frostedDark' | 'warmAmber';

export type SpotlightScope = 'window' | 'desktop';

export type SpotlightShape = 'circle' | 'readingRuler' | 'windowCutout' | 'autoDimInactive';

export const OPACITY_MIN_PERCENT = 3;
export const OPACITY_MAX_PERCENT = 100;
export const OPACITY_COARSE_STEP_MIN = 1;
export const OPACITY_COARSE_STEP_MAX = 50;
export const OPACITY_FINE_STEP_MIN = 1;
export const OPACITY_FINE_STEP_MAX = 25;

export const PAPER_WARMTH_MIN = 0;
export const PAPER_WARMTH_MAX = 100;
export const PAPER_DIM_WHITE_MIN = 0;
export const PAPER_DIM_WHITE_MAX = 50;
export const PAPER_SOFT_CONTRAST_MIN = 0;
export const PAPER_SOFT_CONTRAST_MAX = 40;
export const EINK_CONTRAST_MIN = 90;
export const EINK_CONTRAST_MAX = 140;
export const DIMMER_LEVEL_MIN = 5;
export const DIMMER_LEVEL_MAX = 65;
export const ACRYLIC_OPACITY_MIN_PERCENT = 35;
export const ACRYLIC_OPACITY_MAX_PERCENT = 95;
export const ACRYLIC_BLUR_RADIUS_MIN_PX = 0;
export const ACRYLIC_BLUR_RADIUS_MAX_PX = 48;

export const SPOTLIGHT_DIM_OPACITY_MIN_PERCENT = 20;
export const SPOTLIGHT_DIM_OPACITY_MAX_PERCENT = 88;
export const SPOTLIGHT_CIRCLE_RADIUS_MIN_PX = 60;
export const SPOTLIGHT_CIRCLE_RADIUS_MAX_PX = 320;
export const SPOTLIGHT_FEATHER_MIN_PX = 8;
export const SPOTLIGHT_FEATHER_MAX_PX = 140;
export const SPOTLIGHT_BAND_HEIGHT_MIN_PX = 50;
export const SPOTLIGHT_BAND_HEIGHT_MAX_PX = 240;

export const WHEEL_TOGGLE_IDLE_MIN_MS = 500;
export const WHEEL_TOGGLE_IDLE_MAX_MS = 10_000;
export const DEFAULT_WHEEL_TOGGLE_IDLE_MS = 2_000;

export type WheelTriggerMode = 'hold' | 'toggle';
export type WheelPrecision = 'coarse' | 'fine';
export type WheelAdjustTarget =
  | 'opacity'
  | 'spotlightSize'
  | 'spotlightDim'
  | 'paperWarmth'
  | 'dimmerLevel'
  | 'acrylicOpacity';

export const WHEEL_ADJUST_TARGETS: readonly WheelAdjustTarget[] = [
  'opacity',
  'spotlightSize',
  'spotlightDim',
  'paperWarmth',
  'dimmerLevel',
  'acrylicOpacity',
] as const;

export interface WheelAdjustItemConfig {
  target: WheelAdjustTarget;
  enabled: boolean;
  coarseStep: number;
  fineStep: number;
}

export interface WheelAdjustConfig {
  enabled: boolean;
  showBubble: boolean;
  triggerMode: WheelTriggerMode;
  topEdgeCueWheelOpacity: boolean;
  toggleIdleTimeoutMs: number;
  items: WheelAdjustItemConfig[];
}

export interface WindowStateBundle {
  modules: Record<string, unknown>;
}

export interface RememberedAppState {
  exeName: string;
  displayName?: string | null;
  autoApplyOnLaunch: boolean;
  updatedAtMs: number;
  state: WindowStateBundle;
}

export interface SavedAppProfile {
  id: string;
  enabled: boolean;
  exeName: string;
  classPattern: string | null;
  titleRegex: string | null;
  topmost: boolean | null;
  opacityPercent: number | null;
  clickThrough: boolean | null;
  shaderEffects: WindowShaderEffects;
  acrylicMode: boolean | null;
  spotlightEnabled: boolean | null;
  pipCropNorm: NormalizedCropRect | null;
}

export type SettingsThemeMode = 'system' | 'light' | 'dark';

export type SettingsAccentColor = 'blue' | 'cyan' | 'emerald' | 'amber' | 'coral' | 'violet';

export interface GeneralConfig {
  launchAtStartup: boolean;
  runAsAdmin: boolean;
  pauseInFullscreen: boolean;
  allowScreenCapture: boolean;
  language: string;
  settingsTheme: SettingsThemeMode;
  settingsAccent: SettingsAccentColor;
}

export interface HoverToolbarConfig {
  enabled: boolean;
  triggerMode: ToolbarTriggerMode;
  hoverDelayMs: number;
  theme: ToolbarTheme;
  cueBgOpacity: number;
  cueIconColor: string | null;
  buttons: ToolbarButtonItem[];
}

export interface TopmostConfig {
  borderEnabled: boolean;
  borderColor: string;
  borderWidth: number;
  borderOpacity: number;
  adaptRoundedCorners: boolean;
  pauseWhenMaximized: boolean;
}

export interface OpacityConfig {
  defaultOpacityPercent: number;
  coarseStepPercent: number;
  fineStepPercent: number;
  restoreOnMouseHover: boolean;
  hoverFadeDurationMs: number;
}

export interface PipConfig {
  hideOriginalWindow: boolean;
  hoverZoomScale: number;
  magnifierEnabled: boolean;
  magnifierSizePx: number;
  magnifierZoom: number;
  smartDragEnabled: boolean;
  autoMoveAvoidContent: boolean;
}

export interface AnchorsConfig {
  autoEnabled: boolean;
  dockPreference: AnchorDockPreference;
  scaleByZOrder: boolean;
  highlightRingMru: boolean;
  fadeByZOrder: boolean;
  titleDisplayMode: AnchorTitleDisplayMode;
  maxCount: number;
  rightClickAction: AnchorMouseAction;
  middleClickAction: AnchorMouseAction;
  autoMoveAvoidContent: boolean;
}

export interface FiltersConfig {
  quickShaderPreset: WindowShaderEffects;
  darkAutoExemptNativeDark: boolean;
  darkSmartPreserveImages: boolean;
  paperPreset: PaperPreset;
  paperWarmth: number;
  paperDimWhite: number;
  paperSoftContrast: number;
  einkContrast: number;
  dimmerLevel: number;
  acrylicTone: AcrylicTone;
  acrylicOpacityPercent: number;
  acrylicBlurRadius: number;
}

export interface SpotlightConfig {
  defaultScope: SpotlightScope;
  defaultShape: SpotlightShape;
  dimOpacityPercent: number;
  circleRadiusPx: number;
  featherPx: number;
  bandHeightPx: number;
  laserRingEnabled: boolean;
  autoDimInactiveEnabled: boolean;
}

export interface HotkeysConfig {
  toggleTopmost: string;
  toggleOpacity: string;
  opacityCoarseUp: string;
  opacityCoarseDown: string;
  opacityFineUp: string;
  opacityFineDown: string;
  opacityReset: string;
  toggleClickThrough: string;
  togglePip: string;
  togglePipInteract: string;
  startPipCrop: string;
  toggleDark: string;
  togglePaper: string;
  toggleMonochrome: string;
  toggleDimmer: string;
  toggleAcrylic: string;
  toggleSpotlight: string;
  toggleDesktopSpotlight: string;
  triggerSpotlightPulse: string;
  toggleAutoDimInactive: string;
  toggleAnchor: string;
  applyRememberedState: string;
  wheelOpacityCoarse: string;
  wheelOpacityFine: string;
  wheelSpotlightSizeCoarse: string;
  wheelSpotlightSizeFine: string;
  wheelSpotlightDimCoarse: string;
  wheelSpotlightDimFine: string;
  wheelPaperWarmthCoarse: string;
  wheelPaperWarmthFine: string;
  wheelDimmerLevelCoarse: string;
  wheelDimmerLevelFine: string;
  wheelAcrylicOpacityCoarse: string;
  wheelAcrylicOpacityFine: string;
  batchShrinkAll: string;
  batchMinimizeAllPip: string;
  batchExitAllPip: string;
  batchUntopAll: string;
  batchToggleAnchors: string;
}

export interface AppRulesConfig {
  filterMode: RuleFilterMode;
  blacklist: string[];
  whitelist: string[];
  autoRememberLastState: boolean;
  autoApplyRememberedOnLaunch: boolean;
  skipClickThroughOnAutoRestore: boolean;
  rememberedApps: RememberedAppState[];
  savedProfiles: SavedAppProfile[];
}

export interface AppConfig {
  schemaVersion: number;
  general: GeneralConfig;
  hoverToolbar: HoverToolbarConfig;
  topmost: TopmostConfig;
  opacity: OpacityConfig;
  pip: PipConfig;
  anchors: AnchorsConfig;
  filters: FiltersConfig;
  spotlight: SpotlightConfig;
  wheelAdjust: WheelAdjustConfig;
  hotkeys: HotkeysConfig;
  appRules: AppRulesConfig;
}

export type DeepPartial<T> = T extends Array<infer U>
  ? Array<U>
  : T extends object
    ? { [K in keyof T]?: DeepPartial<T[K]> }
    : T;

export type AppConfigPatch = DeepPartial<AppConfig> & {
  spotlight?: Partial<SpotlightConfig>;
};

export type HotkeyAction =
  | 'toggleTopmost'
  | 'toggleOpacity'
  | 'opacityCoarseUp'
  | 'opacityCoarseDown'
  | 'opacityFineUp'
  | 'opacityFineDown'
  | 'opacityReset'
  | 'toggleClickThrough'
  | 'togglePip'
  | 'togglePipInteract'
  | 'startPipCrop'
  | 'toggleDark'
  | 'togglePaper'
  | 'toggleMonochrome'
  | 'toggleDimmer'
  | 'toggleAcrylic'
  | 'toggleSpotlight'
  | 'toggleDesktopSpotlight'
  | 'triggerSpotlightPulse'
  | 'toggleAutoDimInactive'
  | 'toggleAnchor'
  | 'applyRememberedState'
  | 'wheelOpacityCoarse'
  | 'wheelOpacityFine'
  | 'wheelSpotlightSizeCoarse'
  | 'wheelSpotlightSizeFine'
  | 'wheelSpotlightDimCoarse'
  | 'wheelSpotlightDimFine'
  | 'wheelPaperWarmthCoarse'
  | 'wheelPaperWarmthFine'
  | 'wheelDimmerLevelCoarse'
  | 'wheelDimmerLevelFine'
  | 'wheelAcrylicOpacityCoarse'
  | 'wheelAcrylicOpacityFine'
  | 'batchShrinkAll'
  | 'batchMinimizeAllPip'
  | 'batchExitAllPip'
  | 'batchUntopAll'
  | 'batchToggleAnchors';

export const HOTKEY_ACTIONS: readonly HotkeyAction[] = [
  'toggleTopmost',
  'toggleOpacity',
  'opacityCoarseUp',
  'opacityCoarseDown',
  'opacityFineUp',
  'opacityFineDown',
  'opacityReset',
  'toggleClickThrough',
  'togglePip',
  'togglePipInteract',
  'startPipCrop',
  'toggleDark',
  'togglePaper',
  'toggleMonochrome',
  'toggleDimmer',
  'toggleAcrylic',
  'toggleSpotlight',
  'toggleDesktopSpotlight',
  'triggerSpotlightPulse',
  'toggleAutoDimInactive',
  'toggleAnchor',
  'applyRememberedState',
  'wheelOpacityCoarse',
  'wheelOpacityFine',
  'wheelSpotlightSizeCoarse',
  'wheelSpotlightSizeFine',
  'wheelSpotlightDimCoarse',
  'wheelSpotlightDimFine',
  'wheelPaperWarmthCoarse',
  'wheelPaperWarmthFine',
  'wheelDimmerLevelCoarse',
  'wheelDimmerLevelFine',
  'wheelAcrylicOpacityCoarse',
  'wheelAcrylicOpacityFine',
  'batchShrinkAll',
  'batchMinimizeAllPip',
  'batchExitAllPip',
  'batchUntopAll',
  'batchToggleAnchors',
] as const;

export type HotkeyBindState =
  | { status: 'bound'; canonical: string }
  | { status: 'disabled' }
  | {
      status: 'internalConflict';
      canonical: string;
      conflictsWith: HotkeyAction[];
      message: string;
    }
  | { status: 'systemConflict'; canonical: string; message: string }
  | { status: 'invalid'; raw: string; message: string };

export type BatchMacroAction =
  | 'shrinkAll'
  | 'minimizeAllPip'
  | 'exitAllPip'
  | 'untopAll'
  | 'toggleAnchors'
  | 'toggleDesktopSpotlight'
  | 'triggerSpotlightPulse'
  | 'toggleAutoDimInactive';

export interface KernelStats {
  managedWindowCount: number;
  topmostWindowCount: number;
  opaqueModifiedCount: number;
  clickThroughCount: number;
  pipWindowCount: number;
  anchorCount: number;
  filterOverlayCount: number;
  spotlightActive: boolean;
  spotlightCount: number;
}

export interface GpuAdapterInfo {
  name: string;
  vendorId: number;
  deviceId: number;
  dedicatedVideoMemoryMb: number;
  wgcSupported: boolean;
  d3d11Supported: boolean;
}

export interface ManagedWindowProfileSnapshot {
  topmost: boolean;
  opacityPercent: number | null;
  clickThrough: boolean;
  shaderEffects: WindowShaderEffects;
  acrylicMode: boolean;
  spotlightEnabled: boolean;
  pipCropNorm: NormalizedCropRect | null;
}

export interface RunningAppInfo {
  hwnd: number;
  pid: number;
  exeName: string;
  className: string;
  title: string;
  iconDataUrl: string | null;
  activeProfileSnapshot?: ManagedWindowProfileSnapshot | null;
}

export interface RuntimeStatus {
  isElevated: boolean;
  isPortable: boolean;
  managedWindowCount: number;
  topmostWindowCount: number;
  pipWindowCount: number;
  anchorCount: number;
  filterOverlayCount: number;
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>;
  gpu: GpuAdapterInfo | null;
}

export interface PatchConfigResult {
  config: AppConfig;
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>;
  warnings?: string[];
}

export interface HotkeyConflictCandidate {
  displayName: string;
  displayNameEn: string;
  exeName?: string;
  guidance: string;
  guidanceEn: string;
  isSystemReserved: boolean;
}

export interface HotkeyProbeResult {
  canonical: string;
  available: boolean;
  reason?: string;
  suggestedAlternative?: string;
  likelyOwners?: HotkeyConflictCandidate[];
}

export interface HotkeyOwnerCaptureResult {
  detected: boolean;
  exeName?: string;
  windowTitle?: string;
  className?: string;
  pid?: number;
  iconDataUrl?: string;
  signal?: 'foreground' | 'popup' | string;
  message?: string;
}

export interface RestoreWindowsResult {
  restoredCount: number;
}

export interface IpcErrorPayload {
  code: string;
  message: string;
  traceId: string;
  details?: unknown;
}

export class LumaPaneIpcError extends Error {
  readonly code: string;
  readonly traceId: string;
  readonly details?: unknown;

  constructor(payload: IpcErrorPayload) {
    const trimmed = payload.message.trim();
    const readableMessage =
      trimmed.length > 0
        ? payload.message
        : translate(
            resolveLocale(
              typeof document !== 'undefined' ? document.documentElement.lang : undefined,
            ),
            'ipc.error.EMPTY_FALLBACK',
          );
    super(readableMessage);
    this.name = 'LumaPaneIpcError';
    this.code = payload.code || 'IPC_ERROR';
    this.traceId = payload.traceId;
    this.details = payload.details;
    Object.setPrototypeOf(this, new.target.prototype);
  }
}

export const DEFAULT_APP_CONFIG: AppConfig = {
  schemaVersion: CURRENT_SCHEMA_VERSION,
  general: {
    launchAtStartup: false,
    runAsAdmin: false,
    pauseInFullscreen: true,
    allowScreenCapture: true,
    language: 'zh-CN',
    settingsTheme: 'system',
    settingsAccent: 'blue',
  },
  hoverToolbar: {
    enabled: true,
    triggerMode: 'topEdgeClick',
    hoverDelayMs: 180,
    theme: 'system',
    cueBgOpacity: 88,
    cueIconColor: null,
    buttons: TOOLBAR_BUTTON_IDS.map((id) => ({ id, visible: true })),
  },
  topmost: {
    borderEnabled: true,
    borderColor: '#3B82F6',
    borderWidth: 2,
    borderOpacity: 0.9,
    adaptRoundedCorners: true,
    pauseWhenMaximized: true,
  },
  opacity: {
    defaultOpacityPercent: 75,
    coarseStepPercent: 10,
    fineStepPercent: 2,
    restoreOnMouseHover: false,
    hoverFadeDurationMs: 150,
  },
  pip: {
    hideOriginalWindow: true,
    hoverZoomScale: 1.5,
    magnifierEnabled: false,
    magnifierSizePx: 180,
    magnifierZoom: 2.5,
    smartDragEnabled: true,
    autoMoveAvoidContent: false,
  },
  anchors: {
    autoEnabled: false,
    dockPreference: 'minMovement',
    scaleByZOrder: true,
    highlightRingMru: true,
    fadeByZOrder: true,
    titleDisplayMode: 'multiWindowOnly',
    maxCount: 6,
    rightClickAction: 'minimize',
    middleClickAction: 'close',
    autoMoveAvoidContent: false,
  },
  filters: {
    quickShaderPreset: {
      smartDark: true,
      monochrome: false,
      paperTint: false,
      dimmer: false,
    },
    darkAutoExemptNativeDark: true,
    darkSmartPreserveImages: true,
    paperPreset: 'kindle',
    paperWarmth: 40,
    paperDimWhite: 16,
    paperSoftContrast: 10,
    einkContrast: 112,
    dimmerLevel: 32,
    acrylicTone: 'frostedLight',
    acrylicOpacityPercent: 78,
    acrylicBlurRadius: 14,
  },
  spotlight: {
    defaultScope: 'window',
    defaultShape: 'circle',
    dimOpacityPercent: 60,
    circleRadiusPx: 150,
    featherPx: 48,
    bandHeightPx: 110,
    laserRingEnabled: false,
    autoDimInactiveEnabled: false,
  },
  wheelAdjust: {
    enabled: true,
    showBubble: true,
    triggerMode: 'hold',
    topEdgeCueWheelOpacity: true,
    toggleIdleTimeoutMs: DEFAULT_WHEEL_TOGGLE_IDLE_MS,
    items: [
      { target: 'opacity', enabled: true, coarseStep: 10, fineStep: 2 },
      { target: 'spotlightSize', enabled: true, coarseStep: 24, fineStep: 6 },
      { target: 'spotlightDim', enabled: true, coarseStep: 10, fineStep: 2 },
      { target: 'paperWarmth', enabled: true, coarseStep: 10, fineStep: 2 },
      { target: 'dimmerLevel', enabled: true, coarseStep: 8, fineStep: 2 },
      { target: 'acrylicOpacity', enabled: true, coarseStep: 8, fineStep: 2 },
    ],
  },
  hotkeys: {
    toggleTopmost: 'Alt+Z',
    toggleOpacity: 'Alt+A',
    opacityCoarseUp: '',
    opacityCoarseDown: '',
    opacityFineUp: '',
    opacityFineDown: '',
    opacityReset: '',
    toggleClickThrough: 'Alt+X',
    togglePip: 'Alt+Q',
    togglePipInteract: 'Alt+Shift+Q',
    startPipCrop: 'Alt+C',
    toggleDark: 'Alt+W',
    togglePaper: 'Alt+G',
    toggleMonochrome: '',
    toggleDimmer: '',
    toggleAcrylic: '',
    toggleSpotlight: 'Alt+F',
    toggleDesktopSpotlight: 'Alt+Shift+G',
    triggerSpotlightPulse: '',
    toggleAutoDimInactive: '',
    toggleAnchor: 'Alt+S',
    applyRememberedState: '',
    wheelOpacityCoarse: '',
    wheelOpacityFine: '',
    wheelSpotlightSizeCoarse: '',
    wheelSpotlightSizeFine: '',
    wheelSpotlightDimCoarse: '',
    wheelSpotlightDimFine: '',
    wheelPaperWarmthCoarse: '',
    wheelPaperWarmthFine: '',
    wheelDimmerLevelCoarse: '',
    wheelDimmerLevelFine: '',
    wheelAcrylicOpacityCoarse: '',
    wheelAcrylicOpacityFine: '',
    batchShrinkAll: 'Alt+Shift+S',
    batchMinimizeAllPip: 'Alt+Shift+M',
    batchExitAllPip: 'Alt+Shift+E',
    batchUntopAll: 'Alt+Shift+Z',
    batchToggleAnchors: 'Alt+Shift+A',
  },
  appRules: {
    filterMode: 'blacklist',
    blacklist: ['cs2.exe', 'valorant.exe', 'mstsc.exe'],
    whitelist: [],
    autoRememberLastState: true,
    autoApplyRememberedOnLaunch: true,
    skipClickThroughOnAutoRestore: true,
    rememberedApps: [],
    savedProfiles: [],
  },
};

export function cloneAppConfig(config: AppConfig): AppConfig {
  return JSON.parse(JSON.stringify(config)) as AppConfig;
}

export interface LumaPaneIpcBridge {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen?<T>(event: string, handler: (payload: T) => void): Promise<() => void>;
}

export interface MockIpcCallRecord {
  command: string;
  args?: Record<string, unknown>;
  timestamp: string;
}

export interface MockIpcWindowState {
  calls: MockIpcCallRecord[];
  config: AppConfig;
  runtimeStatus: RuntimeStatus;
  reset: () => void;
  setSystemOccupiedHotkeys?: (combos: string[]) => void;
  setSimulatedRunningExes?: (exes: string[]) => void;
  setSimulatedCapturedOwner?: (result: HotkeyOwnerCaptureResult | null) => void;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
    __TAURI__?: unknown;
    __LUMAPANE_IPC_BRIDGE__?: LumaPaneIpcBridge;
    __LUMAPANE_MOCK_STATE__?: MockIpcWindowState;
  }
}
