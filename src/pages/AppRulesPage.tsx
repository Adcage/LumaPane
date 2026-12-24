import * as React from 'react';
import {
  AppWindow,
  Edit3,
  Filter,
  Plus,
  ShieldBan,
  ShieldCheck,
  SlidersHorizontal,
  Trash2,
  X,
} from 'lucide-react';

import { ConfirmDialog } from '@/components/business/ConfirmDialog';
import { RunningAppPicker } from '@/components/business/RunningAppPicker';
import { SettingCard } from '@/components/business/SettingCard';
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
import { Input } from '@/components/ui/input';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n } from '@/lib/i18n';
import type {
  NormalizedCropRect,
  RuleFilterMode,
  RunningAppInfo,
  SavedAppProfile,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const VALID_EXE_NAME_PATTERN = /^[^\\/:*?"<>|\s]+\.exe$/i;

export function normalizeExeName(raw: string): string | null {
  const filename = (raw.trim().split(/[\\/]/).pop() ?? '').trim();
  if (filename.length === 0) {
    return null;
  }
  const lower = filename.toLowerCase();
  const candidate = lower.includes('.') ? lower : `${lower}.exe`;
  if (!VALID_EXE_NAME_PATTERN.test(candidate)) {
    return null;
  }
  return candidate;
}

interface ProfileDraft {
  id: string;
  enabled: boolean;
  exeName: string;
  classPattern: string;
  titleRegex: string;
  topmost: boolean;
  customOpacityEnabled: boolean;
  opacityPercent: number;
  clickThrough: boolean;
  darkMode: boolean;
  glassMode: boolean;
  pipCropNorm: NormalizedCropRect | null;
}

function createEmptyDraft(): ProfileDraft {
  return {
    id: `profile-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
    enabled: true,
    exeName: '',
    classPattern: '',
    titleRegex: '',
    topmost: false,
    customOpacityEnabled: false,
    opacityPercent: 80,
    clickThrough: false,
    darkMode: false,
    glassMode: false,
    pipCropNorm: null,
  };
}

function profileToDraft(profile: SavedAppProfile): ProfileDraft {
  const darkMode = Boolean(profile.darkMode);
  const glassMode = darkMode ? false : Boolean(profile.glassMode);
  return {
    id: profile.id,
    enabled: profile.enabled,
    exeName: profile.exeName,
    classPattern: profile.classPattern ?? '',
    titleRegex: profile.titleRegex ?? '',
    topmost: Boolean(profile.topmost),
    customOpacityEnabled: profile.opacityPercent !== null,
    opacityPercent: profile.opacityPercent ?? 80,
    clickThrough: Boolean(profile.clickThrough),
    darkMode,
    glassMode,
    pipCropNorm: profile.pipCropNorm ? { ...profile.pipCropNorm } : null,
  };
}

function formatCropSummary(crop: NormalizedCropRect): string {
  const wPct = Math.round(crop.width * 100);
  const hPct = Math.round(crop.height * 100);
  return `${wPct}%×${hPct}%`;
}

export function AppRulesPage() {
  const { t } = useI18n();
  const appRules = useConfigStore((s) => s.config.appRules);
  const runningApps = useConfigStore((s) => s.runningApps);
  const refreshingApps = useConfigStore((s) => s.refreshingApps);
  const updateAppRules = useConfigStore((s) => s.updateAppRules);
  const refreshRunningApps = useConfigStore((s) => s.refreshRunningApps);
  const saveAppProfile = useConfigStore((s) => s.saveAppProfile);
  const deleteAppProfile = useConfigStore((s) => s.deleteAppProfile);

  const [activeTab, setActiveTab] = React.useState<'profiles' | 'exclusions'>('profiles');

  // Saved profile add / edit dialog state
  const [profileDialogOpen, setProfileDialogOpen] = React.useState(false);
  const [editingProfileId, setEditingProfileId] = React.useState<string | null>(null);
  const [draft, setDraft] = React.useState<ProfileDraft>(createEmptyDraft);
  const [draftError, setDraftError] = React.useState<string | null>(null);
  const [draftErrorField, setDraftErrorField] = React.useState<'exe' | 'regex' | 'general' | null>(
    null,
  );
  const [savingProfile, setSavingProfile] = React.useState(false);

  // Clear all saved profiles confirmation
  const [clearConfirmOpen, setClearConfirmOpen] = React.useState(false);

  // Manual exclusion input
  const [manualExe, setManualExe] = React.useState('');
  const [manualExeError, setManualExeError] = React.useState<string | null>(null);

  React.useEffect(() => {
    void refreshRunningApps();
  }, [refreshRunningApps]);

  const handleTabChange = (value: string) => {
    const next = value === 'exclusions' ? 'exclusions' : 'profiles';
    setActiveTab(next);
    if (next === 'exclusions') {
      void refreshRunningApps();
    }
  };

  const uniqueRunningApps = React.useMemo(() => {
    const byKey = new Map<string, RunningAppInfo>();
    const order: string[] = [];
    for (const app of runningApps) {
      const key = normalizeExeName(app.exeName) ?? app.exeName.trim().toLowerCase();
      if (!key) continue;
      const existing = byKey.get(key);
      if (!existing) {
        order.push(key);
        byKey.set(key, app);
      } else if (
        (!existing.activeProfileSnapshot && app.activeProfileSnapshot) ||
        (!existing.iconDataUrl && app.iconDataUrl)
      ) {
        byKey.set(key, app);
      }
    }
    return order.map((key) => byKey.get(key)!);
  }, [runningApps]);

  const iconByExe = React.useMemo(() => {
    const map = new Map<string, string>();
    for (const app of uniqueRunningApps) {
      if (app.iconDataUrl) {
        const key = normalizeExeName(app.exeName) ?? app.exeName.trim().toLowerCase();
        map.set(key, app.iconDataUrl);
      }
    }
    return map;
  }, [uniqueRunningApps]);

  const rawActiveList =
    appRules.filterMode === 'whitelist' ? appRules.whitelist : appRules.blacklist;

  const activeList = React.useMemo(() => {
    const seen = new Set<string>();
    const deduped: string[] = [];
    for (const entry of rawActiveList) {
      const normalized = normalizeExeName(entry) ?? entry.trim().toLowerCase();
      if (!normalized || seen.has(normalized)) {
        continue;
      }
      seen.add(normalized);
      deduped.push(normalized);
    }
    return deduped;
  }, [rawActiveList]);

  const updateActiveList = (nextList: string[]) => {
    if (appRules.filterMode === 'whitelist') {
      updateAppRules({ whitelist: nextList });
    } else {
      updateAppRules({ blacklist: nextList });
    }
  };

  const handleAddExclusion = (rawExe: string): boolean => {
    if (rawExe.trim().length === 0) {
      setManualExeError('请输入进程名称，例如 notepad.exe');
      return false;
    }
    const normalized = normalizeExeName(rawExe);
    if (!normalized) {
      setManualExeError('进程名称格式无效，请输入有效文件名（如 notepad.exe 或 notepad，不能仅输入 .exe 或含空格）');
      return false;
    }
    if (activeList.includes(normalized)) {
      setManualExeError(`「${normalized}」已在当前名录中`);
      return false;
    }
    setManualExeError(null);
    updateActiveList([...activeList, normalized]);
    return true;
  };

  const handleRemoveExclusion = (exeName: string) => {
    const target = normalizeExeName(exeName) ?? exeName.trim().toLowerCase();
    updateActiveList(
      activeList.filter((item) => (normalizeExeName(item) ?? item.trim().toLowerCase()) !== target),
    );
  };

  const handleProfileDialogOpenChange = (open: boolean) => {
    if (!open && savingProfile) {
      return;
    }
    setProfileDialogOpen(open);
    if (!open) {
      setDraftError(null);
      setDraftErrorField(null);
      setEditingProfileId(null);
    }
  };

  const handleOpenAddProfile = () => {
    setEditingProfileId(null);
    setDraft(createEmptyDraft());
    setDraftError(null);
    setDraftErrorField(null);
    setProfileDialogOpen(true);
  };

  const handleOpenEditProfile = (profile: SavedAppProfile) => {
    setEditingProfileId(profile.id);
    setDraft(profileToDraft(profile));
    setDraftError(null);
    setDraftErrorField(null);
    setProfileDialogOpen(true);
  };

  const handleQuickFillFromRunningApp = (app: RunningAppInfo) => {
    const normalizedExe = normalizeExeName(app.exeName) ?? app.exeName.trim().toLowerCase();
    const snap = app.activeProfileSnapshot ?? null;
    setDraft((prev) => {
      if (!snap) {
        return {
          ...prev,
          exeName: normalizedExe,
          classPattern: app.className || prev.classPattern,
        };
      }
      const nextDark = Boolean(snap.darkMode);
      const nextGlass = nextDark ? false : Boolean(snap.glassMode);
      return {
        ...prev,
        exeName: normalizedExe,
        classPattern: app.className || prev.classPattern,
        topmost: snap.topmost,
        customOpacityEnabled: snap.opacityPercent !== null,
        opacityPercent: snap.opacityPercent ?? prev.opacityPercent,
        clickThrough: snap.clickThrough,
        darkMode: nextDark,
        glassMode: nextGlass,
        pipCropNorm: snap.pipCropNorm ? { ...snap.pipCropNorm } : null,
      };
    });
    setDraftError(null);
    setDraftErrorField(null);
  };

  const handleSaveProfile = async () => {
    const normalizedExe = normalizeExeName(draft.exeName);
    if (!normalizedExe) {
      setDraftError('请输入有效的进程名称（例如 Code.exe 或 notepad，不能仅输入 .exe 或包含非法字符）');
      setDraftErrorField('exe');
      return;
    }

    const trimmedRegex = draft.titleRegex.trim();
    if (trimmedRegex.length > 0) {
      try {
        new RegExp(trimmedRegex);
      } catch {
        setDraftError('窗口标题正则表达式语法无效，请检查括号或转义字符');
        setDraftErrorField('regex');
        return;
      }
    }

    const hasAnyAction =
      draft.topmost ||
      draft.customOpacityEnabled ||
      draft.clickThrough ||
      draft.darkMode ||
      draft.glassMode ||
      draft.pipCropNorm !== null;
    if (!hasAnyAction) {
      setDraftError('请至少勾选一项自动生效动作（置顶、不透明度、点击穿透、滤镜或画中画裁剪区）');
      setDraftErrorField('general');
      return;
    }

    const payload: SavedAppProfile = {
      id: editingProfileId ?? draft.id,
      enabled: draft.enabled,
      exeName: normalizedExe,
      classPattern: draft.classPattern.trim() || null,
      titleRegex: trimmedRegex || null,
      topmost: draft.topmost ? true : null,
      opacityPercent: draft.customOpacityEnabled ? draft.opacityPercent : null,
      clickThrough: draft.clickThrough ? true : null,
      darkMode: draft.darkMode ? true : null,
      glassMode: draft.darkMode ? null : draft.glassMode ? true : null,
      pipCropNorm: draft.pipCropNorm ? { ...draft.pipCropNorm } : null,
    };

    setSavingProfile(true);
    setDraftError(null);
    setDraftErrorField(null);
    try {
      const ok = await saveAppProfile(payload);
      if (ok) {
        setProfileDialogOpen(false);
        setEditingProfileId(null);
        setDraftError(null);
        setDraftErrorField(null);
      } else {
        setDraftError(useConfigStore.getState().lastError?.message ?? '保存应用规则失败');
        setDraftErrorField('general');
      }
    } finally {
      setSavingProfile(false);
    }
  };

  const handleClearAllProfiles = () => {
    updateAppRules({ savedProfiles: [] });
    setClearConfirmOpen(false);
  };

  return (
    <div data-testid="page-app-rules" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('rules.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('rules.subtitle')}</p>
      </header>

      <Tabs value={activeTab} onValueChange={handleTabChange}>
        <TabsList>
          <TabsTrigger value="profiles" data-testid="tab-saved-profiles">
            {t('rules.tabProfiles', { count: appRules.savedProfiles.length })}
          </TabsTrigger>
          <TabsTrigger value="exclusions" data-testid="tab-exclusions">
            {t('rules.tabExclusions', { count: activeList.length })}
          </TabsTrigger>
        </TabsList>

        {/* Tab 1: Saved App Profiles */}
        <TabsContent value="profiles" className="space-y-4">
          <SettingSection
            title={t('rules.secProfilesTitle')}
            subtitle={t('rules.secProfilesSub')}
            icon={<SlidersHorizontal className="h-4 w-4" />}
            action={
              <div className="flex items-center gap-2">
                {appRules.savedProfiles.length > 0 && (
                  <Button
                    size="sm"
                    variant="destructive"
                    data-testid="app-rules-clear-profiles-btn"
                    onClick={() => setClearConfirmOpen(true)}
                  >
                    <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>{t('rules.clearAllBtn')}</span>
                  </Button>
                )}
                <Button
                  size="sm"
                  data-testid="app-rules-add-profile-btn"
                  onClick={handleOpenAddProfile}
                >
                  <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t('rules.addProfileBtn')}</span>
                </Button>
              </div>
            }
          >
            {appRules.savedProfiles.length === 0 ? (
              <div className="rounded-[var(--radius-card)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-card)] px-6 py-10 text-center">
                <AppWindow
                  className="mx-auto mb-2.5 h-8 w-8 text-[var(--text-muted)]"
                  aria-hidden="true"
                />
                <p className="text-sm font-medium text-[var(--text-primary)]">
                  尚未保存任何单应用专属规则
                </p>
                <p className="mt-1 text-xs text-[var(--text-muted)]">
                  点击右上角「新增应用规则」为常用编辑器、浏览器或参考文档定制自动套用的窗口状态。
                </p>
              </div>
            ) : (
              <div className="space-y-2">
                {appRules.savedProfiles.map((profile) => {
                  const profileExeKey =
                    normalizeExeName(profile.exeName) ?? profile.exeName.trim().toLowerCase();
                  const iconUrl = iconByExe.get(profileExeKey);
                  return (
                    <div
                      key={profile.id}
                      data-testid={`saved-profile-row-${profile.id}`}
                      className={cn(
                        'flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-4 py-3 shadow-[var(--shadow-card)] transition-colors hover:bg-[var(--surface-card-hover)]',
                        !profile.enabled && 'opacity-65',
                      )}
                    >
                      <div className="flex min-w-0 flex-1 items-start gap-3">
                        {iconUrl ? (
                          <img
                            src={iconUrl}
                            alt=""
                            width={32}
                            height={32}
                            className="mt-0.5 h-8 w-8 shrink-0 rounded-[6px] object-contain"
                          />
                        ) : (
                          <span
                            className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-[6px] bg-[var(--surface-control)] text-[var(--text-secondary)]"
                            aria-hidden="true"
                          >
                            <AppWindow className="h-4 w-4" />
                          </span>
                        )}

                        <div className="min-w-0 flex-1 space-y-1.5">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="font-mono text-sm font-semibold text-[var(--text-primary)]">
                              {profile.exeName}
                            </span>
                            {profile.classPattern && (
                              <Badge variant="secondary" className="font-mono text-[11px]">
                                Class: {profile.classPattern}
                              </Badge>
                            )}
                            {profile.titleRegex && (
                              <Badge variant="secondary" className="font-mono text-[11px]">
                                Regex: {profile.titleRegex}
                              </Badge>
                            )}
                          </div>

                          <div className="flex flex-wrap items-center gap-1.5">
                            {profile.topmost && <Badge variant="default">置顶</Badge>}
                            {profile.opacityPercent !== null && (
                              <Badge variant="default">透明度 {profile.opacityPercent}%</Badge>
                            )}
                            {profile.clickThrough && <Badge variant="warning">点击穿透</Badge>}
                            {profile.darkMode && <Badge variant="secondary">智能暗黑</Badge>}
                            {profile.glassMode && <Badge variant="secondary">毛玻璃</Badge>}
                            {profile.pipCropNorm && (
                              <Badge
                                variant="secondary"
                                data-testid={`profile-crop-badge-${profile.id}`}
                              >
                                PiP 裁剪区 {formatCropSummary(profile.pipCropNorm)}
                              </Badge>
                            )}
                            {!profile.topmost &&
                              profile.opacityPercent === null &&
                              !profile.clickThrough &&
                              !profile.darkMode &&
                              !profile.glassMode &&
                              !profile.pipCropNorm && (
                                <span className="text-xs text-[var(--text-muted)]">
                                  未勾选自动状态动作
                                </span>
                              )}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-2">
                        <Switch
                          checked={profile.enabled}
                          aria-label={`启用 ${profile.exeName} 规则`}
                          data-testid={`toggle-profile-${profile.id}`}
                          onCheckedChange={(enabled) => {
                            void saveAppProfile({ ...profile, enabled });
                          }}
                        />
                        <Button
                          size="sm"
                          variant="secondary"
                          aria-label={`编辑 ${profile.exeName} 规则`}
                          data-testid={`edit-profile-${profile.id}`}
                          onClick={() => handleOpenEditProfile(profile)}
                        >
                          <Edit3 className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>编辑</span>
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={`删除 ${profile.exeName} 规则`}
                          data-testid={`delete-profile-${profile.id}`}
                          onClick={() => {
                            void deleteAppProfile(profile.id);
                          }}
                        >
                          <Trash2 className="h-3.5 w-3.5 text-[var(--status-danger)]" aria-hidden="true" />
                          <span>删除</span>
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </SettingSection>
        </TabsContent>

        {/* Tab 2: Blacklist / Whitelist Exclusions */}
        <TabsContent value="exclusions" className="space-y-6">
          <SettingSection
            title="过滤引擎模式"
            subtitle="在全局排除黑名单与专注白名单之间切换进程作用域"
            icon={<Filter className="h-4 w-4" />}
          >
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2" role="radiogroup" aria-label="过滤引擎模式">
              {(
                [
                  {
                    value: 'blacklist',
                    title: t('rules.blacklistTitle'),
                    description: t('rules.blacklistDesc'),
                    icon: ShieldBan,
                  },
                  {
                    value: 'whitelist',
                    title: t('rules.whitelistTitle'),
                    description: t('rules.whitelistDesc'),
                    icon: ShieldCheck,
                  },
                ] as ReadonlyArray<{
                  value: RuleFilterMode;
                  title: string;
                  description: string;
                  icon: typeof ShieldBan;
                }>
              ).map((option) => {
                const Icon = option.icon;
                const selected = appRules.filterMode === option.value;
                return (
                  <button
                    key={option.value}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    data-testid={`filter-mode-${option.value}`}
                    onClick={() => {
                      setManualExeError(null);
                      updateAppRules({ filterMode: option.value });
                    }}
                    className={cn(
                      'flex cursor-pointer flex-col gap-2 rounded-[var(--radius-card)] border p-4 text-left transition-all duration-[var(--motion-fast)]',
                      'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                      selected
                        ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                        : 'border-[var(--border-subtle)] bg-[var(--surface-card)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-card-hover)]',
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-2 text-sm font-medium text-[var(--text-primary)]">
                        <Icon className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
                        <span>{option.title}</span>
                      </span>
                      {selected && <Badge variant="default">当前启用</Badge>}
                    </div>
                    <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                      {option.description}
                    </p>
                  </button>
                );
              })}
            </div>
          </SettingSection>

          <SettingSection
            title={
              appRules.filterMode === 'whitelist'
                ? '白名单进程名录'
                : '黑名单排除进程名录'
            }
            subtitle="支持手动键入进程名（不区分大小写自动去重）或直接从下方运行中应用一键拾取"
            icon={<AppWindow className="h-4 w-4" />}
          >
            <SettingCard
              title="手动添加进程名"
              description="输入可执行文件名（如 mstsc.exe、cs2.exe），添加后立即同步过滤引擎。"
            >
              <div className="space-y-3">
                <div className="flex items-center gap-2">
                  <Input
                    value={manualExe}
                    invalid={manualExeError !== null}
                    placeholder="输入进程名，例如 winword.exe"
                    aria-label="手动输入进程名称"
                    data-testid="exclusion-manual-input"
                    onChange={(event) => {
                      setManualExe(event.target.value);
                      if (manualExeError) setManualExeError(null);
                    }}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') {
                        event.preventDefault();
                        if (handleAddExclusion(manualExe)) {
                          setManualExe('');
                        }
                      }
                    }}
                  />
                  <Button
                    size="sm"
                    data-testid="exclusion-manual-add-btn"
                    onClick={() => {
                      if (handleAddExclusion(manualExe)) {
                        setManualExe('');
                      }
                    }}
                  >
                    <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>添加</span>
                  </Button>
                </div>

                {manualExeError && (
                  <p role="alert" className="text-xs text-[var(--status-danger)]">
                    {manualExeError}
                  </p>
                )}

                {activeList.length === 0 ? (
                  <p className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] px-3 py-4 text-center text-xs text-[var(--text-muted)]">
                    当前名录为空，请手动输入或从下方运行中的应用一键加入。
                  </p>
                ) : (
                  <div className="flex flex-wrap gap-2">
                    {activeList.map((exeName) => (
                      <div
                        key={exeName}
                        data-testid={`exclusion-item-${exeName}`}
                        className="inline-flex items-center gap-1.5 rounded-[var(--radius-pill)] border border-[var(--border-strong)] bg-[var(--surface-control)] py-1 pr-1.5 pl-3 text-xs font-mono text-[var(--text-primary)]"
                      >
                        <span>{exeName}</span>
                        <button
                          type="button"
                          aria-label={`移除 ${exeName}`}
                          data-testid={`exclusion-remove-${exeName}`}
                          onClick={() => handleRemoveExclusion(exeName)}
                          className="inline-flex h-4.5 w-4.5 cursor-pointer items-center justify-center rounded-full text-[var(--text-muted)] transition-colors hover:bg-[var(--status-danger-subtle)] hover:text-[var(--status-danger)]"
                        >
                          <X className="h-3 w-3" aria-hidden="true" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </SettingCard>

            <SettingCard
              title="当前运行窗口一键拾取器"
              description="实时读取桌面正在运行的软件真实图标与进程名，点击即可一键加入当前名录。"
            >
              <RunningAppPicker
                apps={uniqueRunningApps}
                existingExeNames={activeList}
                filterMode={appRules.filterMode}
                loading={refreshingApps}
                onRefresh={() => {
                  void refreshRunningApps();
                }}
                onPick={(app) => {
                  handleAddExclusion(app.exeName);
                }}
              />
            </SettingCard>
          </SettingSection>
        </TabsContent>
      </Tabs>

      {/* Add / Edit Saved Profile Dialog */}
      <Dialog open={profileDialogOpen} onOpenChange={handleProfileDialogOpenChange}>
        <DialogContent data-testid="app-profile-dialog" className="max-w-lg">
          <DialogHeader>
            <DialogTitle>{editingProfileId ? '编辑应用规则' : '新增应用规则'}</DialogTitle>
            <DialogDescription>
              指定目标进程与可选匹配条件，窗口下次出现时将自动套用所选增强状态。
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-4">
            {uniqueRunningApps.length > 0 && (
              <div className="space-y-1.5">
                <span className="text-xs font-medium text-[var(--text-secondary)]">
                  从当前运行中的应用快速填充
                </span>
                <div className="flex flex-wrap gap-1.5">
                  {uniqueRunningApps.slice(0, 6).map((app) => {
                    const normalizedExe =
                      normalizeExeName(app.exeName) ?? app.exeName.trim().toLowerCase();
                    return (
                      <Button
                        key={normalizedExe}
                        size="sm"
                        variant="secondary"
                        data-testid={`profile-quick-fill-${normalizedExe}`}
                        onClick={() => handleQuickFillFromRunningApp(app)}
                        className="h-7 gap-1.5 px-2 font-mono text-[11px]"
                      >
                        <span>{app.exeName}</span>
                        {app.activeProfileSnapshot && (
                          <Badge variant="default" className="h-4 px-1 text-[10px]">
                            可捕获状态
                          </Badge>
                        )}
                      </Button>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="space-y-1.5">
              <label
                htmlFor="profile-exe-input"
                className="text-xs font-medium text-[var(--text-primary)]"
              >
                进程名称（必填，如 notepad.exe）
              </label>
              <Input
                id="profile-exe-input"
                value={draft.exeName}
                invalid={draftErrorField === 'exe'}
                placeholder="例如 Code.exe"
                data-testid="profile-exe-input"
                onChange={(event) => {
                  setDraft((prev) => ({ ...prev, exeName: event.target.value }));
                  if (draftError) {
                    setDraftError(null);
                    setDraftErrorField(null);
                  }
                }}
              />
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="space-y-1.5">
                <label
                  htmlFor="profile-class-input"
                  className="text-xs font-medium text-[var(--text-primary)]"
                >
                  窗口类名（可选）
                </label>
                <Input
                  id="profile-class-input"
                  value={draft.classPattern}
                  placeholder="例如 Chrome_WidgetWin_1"
                  data-testid="profile-class-input"
                  onChange={(event) => {
                    setDraft((prev) => ({ ...prev, classPattern: event.target.value }));
                    if (draftError) {
                      setDraftError(null);
                      setDraftErrorField(null);
                    }
                  }}
                />
              </div>
              <div className="space-y-1.5">
                <label
                  htmlFor="profile-title-regex-input"
                  className="text-xs font-medium text-[var(--text-primary)]"
                >
                  标题正则匹配（可选）
                </label>
                <Input
                  id="profile-title-regex-input"
                  value={draft.titleRegex}
                  invalid={draftErrorField === 'regex'}
                  placeholder="例如 .*文档.*"
                  data-testid="profile-title-regex-input"
                  onChange={(event) => {
                    setDraft((prev) => ({ ...prev, titleRegex: event.target.value }));
                    if (draftError) {
                      setDraftError(null);
                      setDraftErrorField(null);
                    }
                  }}
                />
              </div>
            </div>

            <div className="space-y-2.5 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] p-3">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[var(--text-primary)]">自动置顶</span>
                <Switch
                  checked={draft.topmost}
                  aria-label="规则自动置顶"
                  data-testid="profile-topmost-switch"
                  onCheckedChange={(topmost) => setDraft((prev) => ({ ...prev, topmost }))}
                />
              </div>

              <div className="space-y-2 border-t border-[var(--border-subtle)] pt-2.5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <span className="text-xs font-medium text-[var(--text-primary)]">
                      自定义不透明度
                    </span>
                    {draft.customOpacityEnabled && (
                      <Badge variant="secondary">{draft.opacityPercent}%</Badge>
                    )}
                  </div>
                  <Switch
                    checked={draft.customOpacityEnabled}
                    aria-label="规则自定义不透明度"
                    data-testid="profile-opacity-switch"
                    onCheckedChange={(customOpacityEnabled) =>
                      setDraft((prev) => ({ ...prev, customOpacityEnabled }))
                    }
                  />
                </div>
                {draft.customOpacityEnabled && (
                  <Slider
                    min={10}
                    max={100}
                    step={1}
                    value={[draft.opacityPercent]}
                    aria-label="规则目标不透明度"
                    data-testid="profile-opacity-slider"
                    onValueChange={([opacityPercent]) => {
                      if (typeof opacityPercent === 'number') {
                        setDraft((prev) => ({ ...prev, opacityPercent }));
                      }
                    }}
                  />
                )}
              </div>

              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5">
                <span className="text-xs font-medium text-[var(--text-primary)]">
                  自动点击穿透
                </span>
                <Switch
                  checked={draft.clickThrough}
                  aria-label="规则自动点击穿透"
                  data-testid="profile-click-through-switch"
                  onCheckedChange={(clickThrough) =>
                    setDraft((prev) => ({ ...prev, clickThrough }))
                  }
                />
              </div>

              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5">
                <div className="space-y-0.5">
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    自动智能暗黑
                  </span>
                  <p className="text-[11px] text-[var(--text-muted)]">与毛玻璃滤镜互斥，开启将自动关闭毛玻璃</p>
                </div>
                <Switch
                  checked={draft.darkMode}
                  aria-label="规则自动智能暗黑"
                  data-testid="profile-dark-switch"
                  onCheckedChange={(darkMode) =>
                    setDraft((prev) => ({
                      ...prev,
                      darkMode,
                      glassMode: darkMode ? false : prev.glassMode,
                    }))
                  }
                />
              </div>

              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5">
                <div className="space-y-0.5">
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    自动毛玻璃滤镜
                  </span>
                  <p className="text-[11px] text-[var(--text-muted)]">与智能暗黑互斥，开启将自动关闭智能暗黑</p>
                </div>
                <Switch
                  checked={draft.glassMode}
                  aria-label="规则自动毛玻璃滤镜"
                  data-testid="profile-glass-switch"
                  onCheckedChange={(glassMode) =>
                    setDraft((prev) => ({
                      ...prev,
                      glassMode,
                      darkMode: glassMode ? false : prev.darkMode,
                    }))
                  }
                />
              </div>

              {draft.pipCropNorm && (
                <div
                  data-testid="profile-draft-crop-row"
                  className="flex items-center justify-between gap-2 border-t border-[var(--border-subtle)] pt-2.5"
                >
                  <div className="flex items-center gap-2">
                    <span className="text-xs font-medium text-[var(--text-primary)]">
                      画中画裁剪区
                    </span>
                    <Badge variant="secondary" data-testid="profile-draft-crop-badge">
                      PiP 裁剪区 {formatCropSummary(draft.pipCropNorm)}
                    </Badge>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid="profile-clear-crop-btn"
                    onClick={() => setDraft((prev) => ({ ...prev, pipCropNorm: null }))}
                    className="h-7 px-2 text-xs text-[var(--status-danger)]"
                  >
                    <X className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>清除裁剪框</span>
                  </Button>
                </div>
              )}
            </div>

            {draftError && (
              <p role="alert" className="text-xs text-[var(--status-danger)]">
                {draftError}
              </p>
            )}
          </div>

          <DialogFooter>
            <Button
              variant="secondary"
              size="sm"
              disabled={savingProfile}
              data-testid="profile-cancel-btn"
              onClick={() => handleProfileDialogOpenChange(false)}
            >
              取消
            </Button>
            <Button
              size="sm"
              disabled={savingProfile}
              data-testid="profile-save-btn"
              onClick={() => {
                void handleSaveProfile();
              }}
            >
              {savingProfile ? '正在保存...' : '保存规则'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Clear All Saved Profiles Confirmation */}
      <ConfirmDialog
        open={clearConfirmOpen}
        onOpenChange={setClearConfirmOpen}
        title="确认清空全部已记忆的应用规则？"
        description="将移除所有单应用自动置顶、透明与滤镜预设配置，此操作不可撤销（不影响黑白名单）。"
        confirmLabel="确认清空"
        cancelLabel="取消"
        variant="destructive"
        onConfirm={handleClearAllProfiles}
        testId="confirm-clear-profiles"
      />
    </div>
  );
}
