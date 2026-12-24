export const CURRENT_SCHEMA_VERSION = 1;

export type ToolbarTriggerMode = 'topEdgeClick' | 'centerArrow' | 'minimizeButton';

export type ToolbarTheme = 'dark' | 'light' | 'accent';

export type ToolbarButtonId = 'pip' | 'dark' | 'topmost' | 'anchor' | 'glass' | 'opacity';

export const TOOLBAR_BUTTON_IDS: readonly ToolbarButtonId[] = [
  'pip',
  'dark',
  'topmost',
  'anchor',
  'glass',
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

export interface SavedAppProfile {
  id: string;
  enabled: boolean;
  exeName: string;
  classPattern: string | null;
  titleRegex: string | null;
  topmost: boolean | null;
  opacityPercent: number | null;
  clickThrough: boolean | null;
  darkMode: boolean | null;
  glassMode: boolean | null;
  pipCropNorm: NormalizedCropRect | null;
}

export interface GeneralConfig {
  launchAtStartup: boolean;
  runAsAdmin: boolean;
  pauseInFullscreen: boolean;
  language: string;
}

export interface HoverToolbarConfig {
  enabled: boolean;
  triggerMode: ToolbarTriggerMode;
  hoverDelayMs: number;
  theme: ToolbarTheme;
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
  darkAutoExemptNativeDark: boolean;
  darkSmartPreserveImages: boolean;
  glassBlurRadius: number;
  glassBgOpacity: number;
  glassTextOpacity: number;
  glassImageOpacity: number;
}

export interface HotkeysConfig {
  toggleTopmost: string;
  toggleOpacity: string;
  toggleClickThrough: string;
  togglePip: string;
  togglePipInteract: string;
  startPipCrop: string;
  toggleDark: string;
  toggleGlass: string;
  toggleAnchor: string;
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
  hotkeys: HotkeysConfig;
  appRules: AppRulesConfig;
}

export type DeepPartial<T> = T extends Array<infer U>
  ? Array<U>
  : T extends object
    ? { [K in keyof T]?: DeepPartial<T[K]> }
    : T;

export type AppConfigPatch = DeepPartial<AppConfig>;

export type HotkeyAction =
  | 'toggleTopmost'
  | 'toggleOpacity'
  | 'toggleClickThrough'
  | 'togglePip'
  | 'togglePipInteract'
  | 'startPipCrop'
  | 'toggleDark'
  | 'toggleGlass'
  | 'toggleAnchor'
  | 'batchShrinkAll'
  | 'batchMinimizeAllPip'
  | 'batchExitAllPip'
  | 'batchUntopAll'
  | 'batchToggleAnchors';

export const HOTKEY_ACTIONS: readonly HotkeyAction[] = [
  'toggleTopmost',
  'toggleOpacity',
  'toggleClickThrough',
  'togglePip',
  'togglePipInteract',
  'startPipCrop',
  'toggleDark',
  'toggleGlass',
  'toggleAnchor',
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
  | 'toggleAnchors';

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
  darkMode: boolean;
  glassMode: boolean;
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
    const readableMessage =
      payload.message.trim().length > 0 ? payload.message : '操作失败，请稍后重试或查看运行日志';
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
    language: 'zh-CN',
  },
  hoverToolbar: {
    enabled: true,
    triggerMode: 'topEdgeClick',
    hoverDelayMs: 180,
    theme: 'dark',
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
    darkAutoExemptNativeDark: true,
    darkSmartPreserveImages: true,
    glassBlurRadius: 18.0,
    glassBgOpacity: 0.45,
    glassTextOpacity: 1.0,
    glassImageOpacity: 0.95,
  },
  hotkeys: {
    toggleTopmost: 'Alt+Z',
    toggleOpacity: 'Alt+A',
    toggleClickThrough: 'Alt+X',
    togglePip: 'Alt+Q',
    togglePipInteract: 'Alt+Shift+Q',
    startPipCrop: 'Alt+C',
    toggleDark: 'Alt+W',
    toggleGlass: 'Alt+G',
    toggleAnchor: 'Alt+S',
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
