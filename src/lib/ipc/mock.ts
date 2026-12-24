import {
  CURRENT_SCHEMA_VERSION,
  DEFAULT_APP_CONFIG,
  HOTKEY_ACTIONS,
  LumaPaneIpcError,
  TOOLBAR_BUTTON_IDS,
  cloneAppConfig,
  type AppConfig,
  type AppConfigPatch,
  type BatchMacroAction,
  type GpuAdapterInfo,
  type HotkeyAction,
  type HotkeyBindState,
  type HotkeyConflictCandidate,
  type HotkeyOwnerCaptureResult,
  type HotkeyProbeResult,
  type HotkeysConfig,
  type MockIpcCallRecord,
  type NormalizedCropRect,
  type PatchConfigResult,
  type RestoreWindowsResult,
  type RunningAppInfo,
  type RuntimeStatus,
  type SavedAppProfile,
  type ToolbarButtonItem,
} from './types';

const HOTKEY_LABELS_ZH: Record<HotkeyAction, string> = {
  toggleTopmost: '切换窗口置顶',
  toggleOpacity: '切换窗口透明度',
  toggleClickThrough: '切换点击穿透',
  togglePip: '切换画中画',
  togglePipInteract: '切换画中画交互模式',
  startPipCrop: '启动画中画区域裁剪',
  toggleDark: '切换智能暗黑模式',
  toggleGlass: '切换毛玻璃滤镜',
  toggleAnchor: '切换窗口悬浮锚点',
  batchShrinkAll: '一键收缩全部窗口',
  batchMinimizeAllPip: '一键最小化全部画中画',
  batchExitAllPip: '一键退出全部画中画',
  batchUntopAll: '一键解除全部置顶',
  batchToggleAnchors: '一键显隐全部悬浮锚点',
};

const KEY_ALIASES: Record<string, string> = {
  space: 'Space',
  spacebar: 'Space',
  tab: 'Tab',
  enter: 'Enter',
  return: 'Enter',
  escape: 'Escape',
  esc: 'Escape',
  backspace: 'Backspace',
  bksp: 'Backspace',
  insert: 'Insert',
  ins: 'Insert',
  delete: 'Delete',
  del: 'Delete',
  home: 'Home',
  end: 'End',
  pageup: 'PageUp',
  pgup: 'PageUp',
  pagedown: 'PageDown',
  pgdn: 'PageDown',
  up: 'Up',
  arrowup: 'Up',
  down: 'Down',
  arrowdown: 'Down',
  left: 'Left',
  arrowleft: 'Left',
  right: 'Right',
  arrowright: 'Right',
  minus: 'Minus',
  '-': 'Minus',
  equal: 'Equal',
  equals: 'Equal',
  '=': 'Equal',
  plus: 'Plus',
  '+': 'Plus',
  bracketleft: 'BracketLeft',
  '[': 'BracketLeft',
  bracketright: 'BracketRight',
  ']': 'BracketRight',
  backslash: 'Backslash',
  '\\': 'Backslash',
  semicolon: 'Semicolon',
  ';': 'Semicolon',
  quote: 'Quote',
  "'": 'Quote',
  backquote: 'Backquote',
  '`': 'Backquote',
  comma: 'Comma',
  ',': 'Comma',
  period: 'Period',
  '.': 'Period',
  slash: 'Slash',
  '/': 'Slash',
};

let mockTraceSeq = 1;

function nextMockTraceId(): string {
  const seq = mockTraceSeq++;
  return `lp-mock-${Date.now().toString(16)}-${seq.toString(16).padStart(4, '0')}`;
}

function makeValidationError(field: string, message: string): LumaPaneIpcError {
  return new LumaPaneIpcError({
    code: 'VALIDATION_ERROR',
    message,
    traceId: nextMockTraceId(),
    details: { field },
  });
}

function clampNumber(value: number, defaultVal: number, min: number, max: number): number {
  const num = Number.isFinite(value) ? value : defaultVal;
  return Math.min(max, Math.max(min, num));
}

function clampInteger(value: number, defaultVal: number, min: number, max: number): number {
  return Math.round(clampNumber(value, defaultVal, min, max));
}

function clampCropRect(rect: NormalizedCropRect): NormalizedCropRect {
  const x = clampNumber(rect.x, 0, 0, 0.95);
  const y = clampNumber(rect.y, 0, 0, 0.95);
  const width = clampNumber(rect.width, 1 - x, 0.05, 1 - x);
  const height = clampNumber(rect.height, 1 - y, 0.05, 1 - y);
  return { x, y, width, height };
}

function normalizeHexRgb(hex: string): string {
  if (!/^#[0-9a-fA-F]{6}$/.test(hex)) {
    throw makeValidationError(
      'topmost.borderColor',
      `边框颜色 "${hex}" 格式无效，必须为 #RRGGBB 六位十六进制颜色值（例如 #3B82F6）`,
    );
  }
  return hex.toUpperCase();
}

function normalizeToolbarButtons(buttons: ToolbarButtonItem[]): ToolbarButtonItem[] {
  const seen = new Set<string>();
  const normalized: ToolbarButtonItem[] = [];

  for (const item of buttons) {
    if (
      item &&
      TOOLBAR_BUTTON_IDS.includes(item.id) &&
      !seen.has(item.id)
    ) {
      seen.add(item.id);
      normalized.push({ id: item.id, visible: Boolean(item.visible) });
    }
  }

  for (const id of TOOLBAR_BUTTON_IDS) {
    if (!seen.has(id)) {
      normalized.push({ id, visible: true });
    }
  }

  return normalized;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function deepMergeJson(base: unknown, patch: unknown): unknown {
  if (isPlainObject(base) && isPlainObject(patch)) {
    const out: Record<string, unknown> = { ...base };
    for (const [key, val] of Object.entries(patch)) {
      if (val === undefined) continue;
      out[key] = key in out ? deepMergeJson(out[key], val) : JSON.parse(JSON.stringify(val));
    }
    return out;
  }
  return JSON.parse(JSON.stringify(patch));
}

function isFunctionKey(key: string): boolean {
  const match = /^F(\d+)$/.exec(key);
  if (!match) return false;
  const num = Number(match[1]);
  return num >= 1 && num <= 24;
}

function normalizePrimaryKey(token: string): string | null {
  if (token.length === 1) {
    if (/^[a-zA-Z]$/.test(token)) {
      return token.toUpperCase();
    }
    if (/^[0-9]$/.test(token)) {
      return token;
    }
  }

  const lower = token.toLowerCase();
  if (/^f[1-9]\d?$/.test(lower)) {
    const num = Number(lower.slice(1));
    if (num >= 1 && num <= 24) {
      return `F${num}`;
    }
  }

  return KEY_ALIASES[lower] ?? null;
}

function splitHotkeyTokens(trimmed: string): string[] {
  if (trimmed === '+') {
    return ['Plus'];
  }

  if (trimmed.endsWith('+')) {
    const withoutLast = trimmed.slice(0, -1).trimEnd();
    if (withoutLast.endsWith('+')) {
      const prefix = withoutLast.slice(0, -1);
      if (prefix.trim().length === 0) {
        throw new Error(`快捷键 "${trimmed}" 格式无效，存在多余的 '+' 分隔符`);
      }
      const tokens = splitPlainSegments(prefix, trimmed);
      tokens.push('Plus');
      return tokens;
    }
    throw new Error(`快捷键 "${trimmed}" 格式无效，不能以 '+' 结尾`);
  }

  return splitPlainSegments(trimmed, trimmed);
}

function splitPlainSegments(input: string, original: string): string[] {
  const tokens: string[] = [];
  for (const part of input.split('+')) {
    const seg = part.trim();
    if (seg.length === 0) {
      throw new Error(`快捷键 "${original}" 格式无效，存在空的按键片段`);
    }
    tokens.push(seg);
  }
  return tokens;
}

export function parseAndNormalizeHotkey(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0) {
    return null;
  }

  const tokens = splitHotkeyTokens(trimmed);
  let ctrl = false;
  let alt = false;
  let shift = false;
  let win = false;
  let primaryKey: string | null = null;

  for (const token of tokens) {
    const lower = token.toLowerCase();
    if (lower === 'ctrl' || lower === 'control') {
      if (ctrl) throw new Error(`快捷键 "${trimmed}" 包含重复的 Ctrl 修饰键`);
      ctrl = true;
    } else if (lower === 'alt' || lower === 'menu') {
      if (alt) throw new Error(`快捷键 "${trimmed}" 包含重复的 Alt 修饰键`);
      alt = true;
    } else if (lower === 'shift') {
      if (shift) throw new Error(`快捷键 "${trimmed}" 包含重复的 Shift 修饰键`);
      shift = true;
    } else if (
      lower === 'win' ||
      lower === 'super' ||
      lower === 'meta' ||
      lower === 'cmd' ||
      lower === 'command'
    ) {
      if (win) throw new Error(`快捷键 "${trimmed}" 包含重复的 Win 修饰键`);
      win = true;
    } else {
      const normalized = normalizePrimaryKey(token);
      if (!normalized) {
        throw new Error(`快捷键 "${trimmed}" 包含不支持的按键 "${token}"`);
      }
      if (primaryKey !== null) {
        throw new Error(`快捷键 "${trimmed}" 不能同时包含多个主键`);
      }
      primaryKey = normalized;
    }
  }

  if (primaryKey === null) {
    throw new Error(`快捷键 "${trimmed}" 缺少主键，仅包含修饰键`);
  }

  if (!ctrl && !alt && !shift && !win && !isFunctionKey(primaryKey)) {
    throw new Error(
      `快捷键 "${trimmed}" 必须至少包含一个修饰键（Ctrl/Alt/Shift/Win），或使用 F1–F24 功能键，避免拦截正常输入`,
    );
  }

  const parts: string[] = [];
  if (ctrl) parts.push('Ctrl');
  if (alt) parts.push('Alt');
  if (shift) parts.push('Shift');
  if (win) parts.push('Win');
  parts.push(primaryKey);
  return parts.join('+');
}

export function analyzeHotkeysConfig(
  hotkeys: HotkeysConfig,
): Record<HotkeyAction, HotkeyBindState> {
  const parsedEntries: Array<{ action: HotkeyAction; canonical: string }> = [];
  const canonicalGroups = new Map<string, HotkeyAction[]>();
  const result = {} as Record<HotkeyAction, HotkeyBindState>;

  for (const action of HOTKEY_ACTIONS) {
    const raw = hotkeys[action] ?? '';
    try {
      const canonical = parseAndNormalizeHotkey(raw);
      if (canonical === null) {
        result[action] = { status: 'disabled' };
      } else {
        const group = canonicalGroups.get(canonical) ?? [];
        group.push(action);
        canonicalGroups.set(canonical, group);
        parsedEntries.push({ action, canonical });
      }
    } catch (err) {
      result[action] = {
        status: 'invalid',
        raw,
        message: err instanceof Error ? err.message : String(err),
      };
    }
  }

  for (const { action, canonical } of parsedEntries) {
    const group = canonicalGroups.get(canonical) ?? [];
    if (group.length > 1) {
      const conflictsWith = group.filter((other) => other !== action);
      const otherLabels = conflictsWith.map((other) => HOTKEY_LABELS_ZH[other]);
      result[action] = {
        status: 'internalConflict',
        canonical,
        conflictsWith,
        message: `快捷键 ${canonical} 与「${otherLabels.join('、')}」冲突`,
      };
    } else {
      result[action] = {
        status: 'bound',
        canonical,
      };
    }
  }

  return result;
}

function normalizeAndValidateProfile(rawProfile: unknown, index?: number): SavedAppProfile {
  const fieldPrefix =
    index !== undefined ? `appRules.savedProfiles[${index}]` : 'appRules.savedProfiles';
  if (!isPlainObject(rawProfile)) {
    throw makeValidationError(fieldPrefix, '应用配置规则项必须是 JSON 对象');
  }

  const profile = rawProfile as unknown as SavedAppProfile;
  const rawId = typeof profile.id === 'string' ? profile.id.trim() : '';
  const rawExe = typeof profile.exeName === 'string' ? profile.exeName.trim() : '';
  if (
    profile.titleRegex !== null &&
    profile.titleRegex !== undefined &&
    typeof profile.titleRegex !== 'string'
  ) {
    throw makeValidationError(`${fieldPrefix}.titleRegex`, '标题正则表达式必须是字符串或 null');
  }
  if (
    profile.pipCropNorm !== null &&
    profile.pipCropNorm !== undefined &&
    !isPlainObject(profile.pipCropNorm)
  ) {
    throw makeValidationError(`${fieldPrefix}.pipCropNorm`, '画中画裁剪区域必须是 JSON 对象或 null');
  }

  const next: SavedAppProfile = {
    ...profile,
    id: rawId || `profile-${Date.now().toString(36)}`,
    enabled: profile.enabled === undefined ? true : Boolean(profile.enabled),
    exeName: rawExe,
    classPattern: typeof profile.classPattern === 'string' ? profile.classPattern : null,
    titleRegex: profile.titleRegex ?? null,
    topmost: typeof profile.topmost === 'boolean' ? profile.topmost : null,
    opacityPercent:
      profile.opacityPercent === null || profile.opacityPercent === undefined
        ? null
        : clampInteger(profile.opacityPercent, 75, 10, 100),
    clickThrough: typeof profile.clickThrough === 'boolean' ? profile.clickThrough : null,
    darkMode: typeof profile.darkMode === 'boolean' ? profile.darkMode : null,
    glassMode: typeof profile.glassMode === 'boolean' ? profile.glassMode : null,
    pipCropNorm: profile.pipCropNorm ? clampCropRect(profile.pipCropNorm) : null,
  };

  if (next.titleRegex && next.titleRegex.length > 0) {
    try {
      new RegExp(next.titleRegex);
    } catch (err) {
      throw makeValidationError(
        'appRules.savedProfiles.titleRegex',
        `标题正则表达式 "${next.titleRegex}" 无效：${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }

  return next;
}

const REQUIRED_CONFIG_SECTIONS = [
  'general',
  'hoverToolbar',
  'topmost',
  'opacity',
  'pip',
  'anchors',
  'filters',
  'hotkeys',
  'appRules',
] as const;

function assertValidConfigStructure(raw: unknown): asserts raw is AppConfig {
  if (!isPlainObject(raw)) {
    throw makeValidationError('config', '配置根节点必须是 JSON 对象');
  }

  for (const section of REQUIRED_CONFIG_SECTIONS) {
    if (!isPlainObject(raw[section])) {
      throw makeValidationError(section, `配置分区 "${section}" 必须是 JSON 对象`);
    }
  }

  const hoverToolbar = raw.hoverToolbar as Record<string, unknown>;
  if (!Array.isArray(hoverToolbar.buttons)) {
    throw makeValidationError('hoverToolbar.buttons', '悬浮工具栏按钮列表必须是数组');
  }

  const topmost = raw.topmost as Record<string, unknown>;
  if (typeof topmost.borderColor !== 'string') {
    throw makeValidationError(
      'topmost.borderColor',
      '边框颜色格式无效，必须为 #RRGGBB 六位十六进制颜色值（例如 #3B82F6）',
    );
  }

  const appRules = raw.appRules as Record<string, unknown>;
  if (!Array.isArray(appRules.blacklist)) {
    throw makeValidationError('appRules.blacklist', '黑名单必须是字符串数组');
  }
  if (!Array.isArray(appRules.whitelist)) {
    throw makeValidationError('appRules.whitelist', '白名单必须是字符串数组');
  }
  if (!Array.isArray(appRules.savedProfiles)) {
    throw makeValidationError('appRules.savedProfiles', '已保存应用配置列表必须是数组');
  }
}

function validateAndClampConfig(rawConfig: unknown): AppConfig {
  assertValidConfigStructure(rawConfig);
  const next = cloneAppConfig(rawConfig);

  if (!next.schemaVersion || next.schemaVersion <= 0) {
    next.schemaVersion = CURRENT_SCHEMA_VERSION;
  }

  if (typeof next.general.language !== 'string' || next.general.language.trim().length === 0) {
    next.general.language = 'zh-CN';
  }

  next.hoverToolbar.hoverDelayMs = clampInteger(next.hoverToolbar.hoverDelayMs, 180, 0, 2000);
  next.hoverToolbar.buttons = normalizeToolbarButtons(next.hoverToolbar.buttons);

  next.topmost.borderColor = normalizeHexRgb(next.topmost.borderColor);
  next.topmost.borderWidth = clampInteger(next.topmost.borderWidth, 2, 1, 8);
  next.topmost.borderOpacity = clampNumber(next.topmost.borderOpacity, 0.9, 0.1, 1.0);

  next.opacity.defaultOpacityPercent = clampInteger(
    next.opacity.defaultOpacityPercent,
    75,
    10,
    100,
  );
  next.opacity.hoverFadeDurationMs = clampInteger(
    next.opacity.hoverFadeDurationMs,
    150,
    0,
    1000,
  );

  next.pip.hoverZoomScale = clampNumber(next.pip.hoverZoomScale, 1.5, 1.0, 3.0);
  next.pip.magnifierSizePx = clampInteger(next.pip.magnifierSizePx, 180, 100, 400);
  next.pip.magnifierZoom = clampNumber(next.pip.magnifierZoom, 2.5, 1.5, 5.0);

  next.anchors.maxCount = clampInteger(next.anchors.maxCount, 6, 1, 20);

  next.filters.glassBlurRadius = clampNumber(next.filters.glassBlurRadius, 18.0, 2.0, 48.0);
  next.filters.glassBgOpacity = clampNumber(next.filters.glassBgOpacity, 0.45, 0.05, 1.0);
  next.filters.glassTextOpacity = clampNumber(next.filters.glassTextOpacity, 1.0, 0.2, 1.0);
  next.filters.glassImageOpacity = clampNumber(next.filters.glassImageOpacity, 0.95, 0.1, 1.0);

  next.appRules.savedProfiles = next.appRules.savedProfiles.map((profile, idx) =>
    normalizeAndValidateProfile(profile, idx),
  );

  for (const action of HOTKEY_ACTIONS) {
    const rawVal = next.hotkeys[action];
    const raw = typeof rawVal === 'string' ? rawVal : '';
    try {
      const canonical = parseAndNormalizeHotkey(raw);
      next.hotkeys[action] = canonical ?? '';
    } catch {
      next.hotkeys[action] = raw;
    }
  }

  return next;
}

function makeSvgIconDataUrl(bgHex: string, label: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32"><rect width="32" height="32" rx="8" fill="${bgHex}"/><text x="16" y="21" text-anchor="middle" font-family="Segoe UI,sans-serif" font-size="13" font-weight="700" fill="#ffffff">${label}</text></svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

const DEFAULT_MOCK_RUNNING_APPS: RunningAppInfo[] = [
  {
    hwnd: 0x001204a0,
    pid: 4120,
    exeName: 'notepad.exe',
    className: 'Notepad',
    title: '无标题 - 记事本',
    iconDataUrl: makeSvgIconDataUrl('#3B82F6', 'NP'),
  },
  {
    hwnd: 0x001809c4,
    pid: 8424,
    exeName: 'code.exe',
    className: 'Chrome_WidgetWin_1',
    title: 'LumaPane - Visual Studio Code',
    iconDataUrl: makeSvgIconDataUrl('#007ACC', 'VS'),
  },
  {
    hwnd: 0x002401b8,
    pid: 9312,
    exeName: 'msedge.exe',
    className: 'Chrome_WidgetWin_1',
    title: 'LumaPane 文档 - Microsoft Edge',
    iconDataUrl: makeSvgIconDataUrl('#0EA5E9', 'ED'),
  },
  {
    hwnd: 0x000903f0,
    pid: 2216,
    exeName: 'explorer.exe',
    className: 'CabinetWClass',
    title: '文件资源管理器',
    iconDataUrl: makeSvgIconDataUrl('#F59E0B', 'EX'),
  },
];

const DEFAULT_MOCK_GPU: GpuAdapterInfo = {
  name: 'Mock Direct3D 11 Hardware Adapter',
  vendorId: 0x10de,
  deviceId: 0x2684,
  dedicatedVideoMemoryMb: 8192,
  wgcSupported: true,
  d3d11Supported: true,
};

interface ConfigListenerToken {
  handler: (config: AppConfig) => void;
}

interface SectionListenerToken {
  handler: (section: string) => void;
}

export class BrowserMockIpcBackend {
  private config: AppConfig;
  private calls: MockIpcCallRecord[] = [];
  private listeners = new Set<ConfigListenerToken>();
  private sectionListeners = new Set<SectionListenerToken>();
  private hotkeysSuspended = false;
  private systemOccupiedHotkeys = new Set<string>();
  private simulatedRunningExes: string[] = ['WeChat.exe', 'NVIDIA Overlay.exe', 'notepad.exe'];
  private simulatedCapturedOwner: HotkeyOwnerCaptureResult | null = null;
  private runtimeCounters = {
    isElevated: false,
    isPortable: true,
    managedWindowCount: 2,
    topmostWindowCount: 1,
    pipWindowCount: 0,
    anchorCount: 1,
    filterOverlayCount: 0,
  };

  constructor(initialConfig: AppConfig = DEFAULT_APP_CONFIG) {
    this.config = validateAndClampConfig(initialConfig);
    this.syncWindowState();
  }

  reset(): void {
    this.config = validateAndClampConfig(DEFAULT_APP_CONFIG);
    this.calls = [];
    this.listeners.clear();
    this.sectionListeners.clear();
    this.hotkeysSuspended = false;
    this.systemOccupiedHotkeys.clear();
    this.simulatedRunningExes = ['WeChat.exe', 'NVIDIA Overlay.exe', 'notepad.exe'];
    this.simulatedCapturedOwner = null;
    this.runtimeCounters = {
      isElevated: false,
      isPortable: true,
      managedWindowCount: 2,
      topmostWindowCount: 1,
      pipWindowCount: 0,
      anchorCount: 1,
      filterOverlayCount: 0,
    };
    this.syncWindowState();
  }

  private recordCall(command: string, args?: Record<string, unknown>): void {
    this.calls.push({
      command,
      args: args ? (JSON.parse(JSON.stringify(args)) as Record<string, unknown>) : undefined,
      timestamp: new Date().toISOString(),
    });
    this.syncWindowState();
  }

  private emitConfigUpdated(): void {
    this.syncWindowState();
    const snapshot = cloneAppConfig(this.config);
    const activeListeners = [...this.listeners];
    for (const token of activeListeners) {
      token.handler(cloneAppConfig(snapshot));
    }
  }

  setSystemOccupiedHotkeys(combos: string[]): void {
    this.systemOccupiedHotkeys.clear();
    for (const raw of combos) {
      try {
        const canonical = parseAndNormalizeHotkey(raw);
        if (canonical) {
          this.systemOccupiedHotkeys.add(canonical.toUpperCase());
        }
      } catch {
        if (raw.trim().length > 0) {
          this.systemOccupiedHotkeys.add(raw.trim().toUpperCase());
        }
      }
    }
    this.syncWindowState();
  }

  setSimulatedRunningExes(exes: string[]): void {
    this.simulatedRunningExes = exes.map((item) => item.trim()).filter(Boolean);
    this.syncWindowState();
  }

  setSimulatedCapturedOwner(result: HotkeyOwnerCaptureResult | null): void {
    this.simulatedCapturedOwner = result;
    this.syncWindowState();
  }

  private buildHotkeyStatuses(): Record<HotkeyAction, HotkeyBindState> {
    const analyzed = analyzeHotkeysConfig(this.config.hotkeys);
    for (const action of HOTKEY_ACTIONS) {
      const state = analyzed[action];
      if (
        state.status === 'bound' &&
        this.systemOccupiedHotkeys.has(state.canonical.toUpperCase())
      ) {
        analyzed[action] = {
          status: 'systemConflict',
          canonical: state.canonical,
          message: `快捷键 ${state.canonical} 已被其他程序或系统占用`,
        };
      }
    }
    return analyzed;
  }

  private buildRuntimeStatus(): RuntimeStatus {
    return {
      ...this.runtimeCounters,
      hotkeyStatuses: this.buildHotkeyStatuses(),
      gpu: { ...DEFAULT_MOCK_GPU },
    };
  }

  private syncWindowState(): void {
    if (typeof window === 'undefined') {
      return;
    }
    window.__LUMAPANE_MOCK_STATE__ = {
      calls: [...this.calls],
      config: cloneAppConfig(this.config),
      runtimeStatus: this.buildRuntimeStatus(),
      reset: () => this.reset(),
      setSystemOccupiedHotkeys: (combos: string[]) => this.setSystemOccupiedHotkeys(combos),
      setSimulatedRunningExes: (exes: string[]) => this.setSimulatedRunningExes(exes),
      setSimulatedCapturedOwner: (result: HotkeyOwnerCaptureResult | null) =>
        this.setSimulatedCapturedOwner(result),
    };
  }

  async getConfig(): Promise<AppConfig> {
    this.recordCall('get_config');
    return cloneAppConfig(this.config);
  }

  async patchConfig(patch: AppConfigPatch): Promise<PatchConfigResult> {
    this.recordCall('patch_config', { patch });
    if (!isPlainObject(patch)) {
      throw makeValidationError('patch', '配置更新补丁必须是 JSON 对象');
    }

    const previousGeneral = this.config.general;
    const merged = deepMergeJson(this.config, patch) as AppConfig;
    const validated = validateAndClampConfig(merged);
    this.config = validated;
    const hotkeyStatuses = this.buildHotkeyStatuses();
    const warnings: string[] = [];
    const autostartChanged =
      previousGeneral.launchAtStartup !== this.config.general.launchAtStartup ||
      previousGeneral.runAsAdmin !== this.config.general.runAsAdmin;
    if (autostartChanged && this.config.general.runAsAdmin && !this.runtimeCounters.isElevated) {
      warnings.push(
        this.config.general.launchAtStartup
          ? '当前进程未以管理员身份运行，开机自启已暂时降级为普通模式；点击「立即提权重启」后将自动注册管理员计划任务。'
          : '已开启「以管理员权限常驻」，但当前进程尚未提权；请点击「立即提权重启」以立即操控管理员窗口。',
      );
    }
    this.emitConfigUpdated();

    return {
      config: cloneAppConfig(this.config),
      hotkeyStatuses,
      warnings,
    };
  }

  async resetConfig(): Promise<PatchConfigResult> {
    this.recordCall('reset_config');
    this.config = validateAndClampConfig(DEFAULT_APP_CONFIG);
    const hotkeyStatuses = this.buildHotkeyStatuses();
    this.emitConfigUpdated();

    return {
      config: cloneAppConfig(this.config),
      hotkeyStatuses,
    };
  }

  async exportConfigJson(): Promise<string> {
    this.recordCall('export_config_json');
    return JSON.stringify(this.config, null, 2);
  }

  async importConfigJson(rawJson: string): Promise<PatchConfigResult> {
    this.recordCall('import_config_json', { rawJsonLength: rawJson.length });
    let parsed: unknown;
    try {
      parsed = JSON.parse(rawJson);
    } catch (err) {
      throw new LumaPaneIpcError({
        code: 'JSON_ERROR',
        message: `JSON 配置解析失败：${err instanceof Error ? err.message : String(err)}`,
        traceId: nextMockTraceId(),
      });
    }

    if (!isPlainObject(parsed)) {
      throw makeValidationError('rawJson', '导入的配置内容必须是 JSON 对象');
    }

    const merged = deepMergeJson(DEFAULT_APP_CONFIG, parsed) as AppConfig;
    this.config = validateAndClampConfig(merged);
    const hotkeyStatuses = this.buildHotkeyStatuses();
    this.emitConfigUpdated();

    return {
      config: cloneAppConfig(this.config),
      hotkeyStatuses,
    };
  }

  async getRuntimeStatus(): Promise<RuntimeStatus> {
    this.recordCall('get_runtime_status');
    return this.buildRuntimeStatus();
  }

  async listRunningApps(): Promise<RunningAppInfo[]> {
    this.recordCall('list_running_apps');
    return DEFAULT_MOCK_RUNNING_APPS.map((app) => ({ ...app }));
  }

  async saveAppProfile(profile: SavedAppProfile): Promise<AppConfig> {
    this.recordCall('save_app_profile', { profile });
    const normalized = normalizeAndValidateProfile(profile);
    const existingIndex = this.config.appRules.savedProfiles.findIndex(
      (item) => item.id === normalized.id,
    );

    if (existingIndex >= 0) {
      this.config.appRules.savedProfiles[existingIndex] = normalized;
    } else {
      this.config.appRules.savedProfiles.push(normalized);
    }

    this.emitConfigUpdated();
    return cloneAppConfig(this.config);
  }

  async deleteAppProfile(profileId: string): Promise<AppConfig> {
    this.recordCall('delete_app_profile', { profileId });
    this.config.appRules.savedProfiles = this.config.appRules.savedProfiles.filter(
      (item) => item.id !== profileId,
    );
    this.emitConfigUpdated();
    return cloneAppConfig(this.config);
  }

  async requestAdminRestart(): Promise<void> {
    this.recordCall('request_admin_restart');
    this.runtimeCounters.isElevated = true;
    this.syncWindowState();
  }

  async restoreAllWindows(): Promise<RestoreWindowsResult> {
    this.recordCall('restore_all_windows');
    const restoredCount = this.runtimeCounters.managedWindowCount;
    this.runtimeCounters.managedWindowCount = 0;
    this.runtimeCounters.topmostWindowCount = 0;
    this.runtimeCounters.pipWindowCount = 0;
    this.runtimeCounters.anchorCount = 0;
    this.runtimeCounters.filterOverlayCount = 0;
    this.syncWindowState();
    return { restoredCount };
  }

  async triggerBatchMacro(action: BatchMacroAction): Promise<void> {
    this.recordCall('trigger_batch_macro', { action });
    if (action === 'untopAll') {
      this.runtimeCounters.topmostWindowCount = 0;
    } else if (action === 'exitAllPip') {
      this.runtimeCounters.pipWindowCount = 0;
    }
    this.syncWindowState();
  }

  async setHotkeysSuspended(suspended: boolean): Promise<void> {
    this.hotkeysSuspended = Boolean(suspended);
    this.recordCall('set_hotkeys_suspended', { suspended: this.hotkeysSuspended });
  }

  async probeHotkeyAvailability(combo: string): Promise<HotkeyProbeResult> {
    this.recordCall('probe_hotkey_availability', { combo });
    const trimmed = combo.trim();
    if (trimmed.length === 0) {
      return { canonical: '', available: true };
    }
    let canonical: string | null;
    try {
      canonical = parseAndNormalizeHotkey(trimmed);
    } catch (err) {
      return {
        canonical: trimmed,
        available: false,
        reason: err instanceof Error ? err.message : String(err),
      };
    }
    if (!canonical) {
      return { canonical: '', available: true };
    }
    if (!this.systemOccupiedHotkeys.has(canonical.toUpperCase())) {
      return { canonical, available: true };
    }

    const occupiedUpper = new Set<string>([
      canonical.toUpperCase(),
      ...this.systemOccupiedHotkeys,
    ]);
    for (const action of HOTKEY_ACTIONS) {
      try {
        const existing = parseAndNormalizeHotkey(this.config.hotkeys[action]);
        if (existing) {
          occupiedUpper.add(existing.toUpperCase());
        }
      } catch {
        // Ignore invalid existing slots while generating fallback suggestions.
      }
    }

    const keyPart = canonical.split('+').pop() ?? 'Z';
    const candidates = [
      `Ctrl+Alt+${keyPart}`,
      `Ctrl+Alt+Shift+${keyPart}`,
      'Ctrl+Alt+6',
      'Ctrl+Alt+7',
      'Ctrl+Alt+8',
      'Ctrl+Alt+9',
      'Ctrl+Alt+0',
      'Ctrl+Alt+T',
      'Ctrl+Alt+O',
      'Ctrl+Alt+K',
    ];
    let suggestedAlternative: string | undefined;
    for (const cand of candidates) {
      try {
        const parsedCand = parseAndNormalizeHotkey(cand);
        if (parsedCand && !occupiedUpper.has(parsedCand.toUpperCase())) {
          suggestedAlternative = parsedCand;
          break;
        }
      } catch {
        // Skip invalid candidate.
      }
    }

    return {
      canonical,
      available: false,
      reason: `快捷键 ${canonical} 已被其他程序或系统占用`,
      suggestedAlternative,
      likelyOwners: this.matchMockLikelyOwners(canonical),
    };
  }

  private matchMockLikelyOwners(canonical: string): HotkeyConflictCandidate[] {
    const upper = canonical.toUpperCase();
    const runningMap = new Map<string, string>();
    for (const exe of this.simulatedRunningExes) {
      const lower = exe.toLowerCase();
      if (!runningMap.has(lower)) {
        runningMap.set(lower, exe);
      }
    }

    const rules: Array<{
      combo: string;
      exes: string[];
      displayName: string;
      displayNameEn: string;
      guidance: string;
      guidanceEn: string;
      isSystemReserved?: boolean;
    }> = [
      {
        combo: 'ALT+A',
        exes: ['wechat.exe', 'weixin.exe', 'wechatappex.exe'],
        displayName: '微信',
        displayNameEn: 'WeChat',
        guidance: '默认「截取屏幕」快捷键；可在 微信 → 设置 → 快捷键 中修改或关闭',
        guidanceEn: 'Default screenshot hotkey; change in WeChat → Settings → Shortcuts',
      },
      {
        combo: 'CTRL+ALT+A',
        exes: ['qq.exe', 'qqnt.exe'],
        displayName: 'QQ',
        displayNameEn: 'QQ',
        guidance: '默认「QQ 截图」快捷键；可在 QQ → 设置 → 热键 中修改或取消',
        guidanceEn: 'Default screenshot hotkey; change in QQ → Settings → Hotkeys',
      },
      {
        combo: 'ALT+Z',
        exes: ['nvidia overlay.exe', 'nvidia share.exe', 'nvidia app.exe', 'nvcontainer.exe'],
        displayName: 'NVIDIA App / GeForce Experience',
        displayNameEn: 'NVIDIA App / GeForce Experience',
        guidance: '默认游戏内浮层快捷键；按 Alt+Z 打开浮层 → 设置 → 快捷键 修改或关闭',
        guidanceEn: 'Default in-game overlay shortcut; open overlay (Alt+Z) → Settings → Shortcuts',
      },
      {
        combo: 'ALT+Z',
        exes: ['radeonsoftware.exe', 'amdrsserv.exe', 'amdow.exe'],
        displayName: 'AMD Software: Adrenalin Edition',
        displayNameEn: 'AMD Software: Adrenalin Edition',
        guidance: '默认侧边栏覆盖层快捷键；可在 AMD Software → 设置 → 热键 中修改',
        guidanceEn: 'Default sidebar overlay shortcut; change in AMD Software → Settings → Hotkeys',
      },
      {
        combo: 'ALT+SPACE',
        exes: ['powertoys.exe', 'powertoys.powerlauncher.exe'],
        displayName: 'Microsoft PowerToys',
        displayNameEn: 'Microsoft PowerToys',
        guidance: 'PowerToys Run 默认唤起键；可在 PowerToys → PowerToys Run 中修改',
        guidanceEn: 'Default PowerToys Run shortcut; change in PowerToys → PowerToys Run',
      },
      {
        combo: 'SHIFT+WIN+S',
        exes: [],
        displayName: 'Windows 系统截图工具',
        displayNameEn: 'Windows Snipping Tool',
        guidance: 'Windows 系统保留热键，建议改用其他组合键',
        guidanceEn: 'Reserved by Windows OS; choose a different shortcut',
        isSystemReserved: true,
      },
    ];

    const matched: HotkeyConflictCandidate[] = [];
    for (const rule of rules) {
      if (rule.combo !== upper) continue;
      if (rule.isSystemReserved) {
        matched.push({
          displayName: rule.displayName,
          displayNameEn: rule.displayNameEn,
          guidance: rule.guidance,
          guidanceEn: rule.guidanceEn,
          isSystemReserved: true,
        });
        continue;
      }
      for (const expectedExe of rule.exes) {
        const liveExe = runningMap.get(expectedExe);
        if (liveExe) {
          matched.push({
            displayName: rule.displayName,
            displayNameEn: rule.displayNameEn,
            exeName: liveExe,
            guidance: rule.guidance,
            guidanceEn: rule.guidanceEn,
            isSystemReserved: false,
          });
          break;
        }
      }
    }
    return matched;
  }

  async captureHotkeyConflictOwner(timeoutMs = 5000): Promise<HotkeyOwnerCaptureResult> {
    this.recordCall('capture_hotkey_conflict_owner', { timeoutMs });
    if (this.simulatedCapturedOwner) {
      return { ...this.simulatedCapturedOwner };
    }
    return {
      detected: false,
      message:
        '在等待时间内未检测到外部窗口弹出或前台焦点切换。占用该热键的软件可能在后台静默响应（如切歌、静音或后台录屏），请结合上方进程线索或排查系统托盘程序。',
    };
  }

  async onConfigUpdated(handler: (config: AppConfig) => void): Promise<() => void> {
    const token: ConfigListenerToken = { handler };
    this.listeners.add(token);
    return () => {
      this.listeners.delete(token);
    };
  }

  async onNavigateSection(handler: (section: string) => void): Promise<() => void> {
    const token: SectionListenerToken = { handler };
    this.sectionListeners.add(token);
    return () => {
      this.sectionListeners.delete(token);
    };
  }
}

let sharedMockBackend: BrowserMockIpcBackend | null = null;

export function getBrowserMockBackend(): BrowserMockIpcBackend {
  if (!sharedMockBackend) {
    sharedMockBackend = new BrowserMockIpcBackend();
  }
  return sharedMockBackend;
}

export function resetBrowserMockBackend(): void {
  if (sharedMockBackend) {
    sharedMockBackend.reset();
  } else {
    sharedMockBackend = new BrowserMockIpcBackend();
  }
}
