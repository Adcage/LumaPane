import * as React from 'react';
import {
  AppWindow,
  BookmarkCheck,
  Edit3,
  Filter,
  History,
  Plus,
  ShieldAlert,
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
import { useI18n, type I18nKey } from '@/lib/i18n';
import {
  OPACITY_MAX_PERCENT,
  OPACITY_MIN_PERCENT,
  type NormalizedCropRect,
  type RememberedAppState,
  type RuleFilterMode,
  type RunningAppInfo,
  type SavedAppProfile,
  type WindowShaderEffects,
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
  shaderEffects: WindowShaderEffects;
  acrylicMode: boolean;
  spotlightEnabled: boolean;
  pipCropNorm: NormalizedCropRect | null;
}

function emptyShaderEffects(): WindowShaderEffects {
  return {
    smartDark: false,
    monochrome: false,
    paperTint: false,
    dimmer: false,
  };
}

function hasAnyShaderEffect(effects: WindowShaderEffects): boolean {
  return effects.smartDark || effects.monochrome || effects.paperTint || effects.dimmer;
}

const SHADER_EFFECT_CONTROLS: ReadonlyArray<{
  key: keyof WindowShaderEffects;
  testId: string;
  labelKey: I18nKey;
  descKey: I18nKey;
  ariaKey: I18nKey;
  badgeKey: I18nKey;
}> = [
  {
    key: 'smartDark',
    testId: 'profile-shader-smart-dark-switch',
    labelKey: 'rules.autoSmartDark',
    descKey: 'rules.autoSmartDarkDesc',
    ariaKey: 'rules.autoSmartDarkAria',
    badgeKey: 'rules.badgeSmartDark',
  },
  {
    key: 'monochrome',
    testId: 'profile-shader-monochrome-switch',
    labelKey: 'rules.autoMonochrome',
    descKey: 'rules.autoMonochromeDesc',
    ariaKey: 'rules.autoMonochromeAria',
    badgeKey: 'rules.badgeMonochrome',
  },
  {
    key: 'paperTint',
    testId: 'profile-shader-paper-tint-switch',
    labelKey: 'rules.autoPaperTint',
    descKey: 'rules.autoPaperTintDesc',
    ariaKey: 'rules.autoPaperTintAria',
    badgeKey: 'rules.badgePaperTint',
  },
  {
    key: 'dimmer',
    testId: 'profile-shader-dimmer-switch',
    labelKey: 'rules.autoDimmer',
    descKey: 'rules.autoDimmerDesc',
    ariaKey: 'rules.autoDimmerAria',
    badgeKey: 'rules.badgeDimmer',
  },
];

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
    shaderEffects: emptyShaderEffects(),
    acrylicMode: false,
    spotlightEnabled: false,
    pipCropNorm: null,
  };
}

function profileToDraft(profile: SavedAppProfile): ProfileDraft {
  const acrylicMode = Boolean(profile.acrylicMode);
  const shaderEffects: WindowShaderEffects = acrylicMode
    ? emptyShaderEffects()
    : {
        smartDark: Boolean(profile.shaderEffects?.smartDark),
        monochrome: Boolean(profile.shaderEffects?.monochrome),
        paperTint: Boolean(profile.shaderEffects?.paperTint),
        dimmer: Boolean(profile.shaderEffects?.dimmer),
      };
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
    shaderEffects,
    acrylicMode,
    spotlightEnabled: Boolean(profile.spotlightEnabled),
    pipCropNorm: profile.pipCropNorm ? { ...profile.pipCropNorm } : null,
  };
}

function formatCropSummary(crop: NormalizedCropRect): string {
  const wPct = Math.round(crop.width * 100);
  const hPct = Math.round(crop.height * 100);
  return `${wPct}%×${hPct}%`;
}

export interface AppRulesPageProps {
  requestedTab?: string;
}

function bundleToSavedProfile(record: RememberedAppState): SavedAppProfile {
  const m = record.state?.modules ?? {};
  const topmost = (m.topmost as { enabled?: boolean } | undefined)?.enabled ? true : null;
  const opacityRaw = (m.opacity as { percent?: number } | undefined)?.percent;
  const opacityPercent =
    typeof opacityRaw === 'number'
      ? Math.max(OPACITY_MIN_PERCENT, Math.min(OPACITY_MAX_PERCENT, Math.round(opacityRaw)))
      : null;
  const clickThrough = (m.clickThrough as { enabled?: boolean } | undefined)?.enabled ? true : null;
  const acrylicMode = (m.acrylic as { enabled?: boolean } | undefined)?.enabled ? true : null;
  const rawShaders = (m.shaderEffects as Partial<WindowShaderEffects> | undefined) ?? {};
  const shaderEffects: WindowShaderEffects = acrylicMode
    ? emptyShaderEffects()
    : {
        smartDark: Boolean(rawShaders.smartDark),
        monochrome: Boolean(rawShaders.monochrome),
        paperTint: Boolean(rawShaders.paperTint),
        dimmer: Boolean(rawShaders.dimmer),
      };
  const spotlightEnabled = (m.spotlight as { enabled?: boolean } | undefined)?.enabled ? true : null;
  const pipCropNorm = (m.pipCrop as NormalizedCropRect | undefined) ?? null;

  return {
    id: `profile-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
    enabled: true,
    exeName: record.exeName,
    classPattern: null,
    titleRegex: null,
    topmost,
    opacityPercent,
    clickThrough,
    shaderEffects,
    acrylicMode,
    spotlightEnabled,
    pipCropNorm,
  };
}

export function AppRulesPage({ requestedTab }: AppRulesPageProps) {
  const { t } = useI18n();
  const appRules = useConfigStore((s) => s.config.appRules);
  const runningApps = useConfigStore((s) => s.runningApps);
  const refreshingApps = useConfigStore((s) => s.refreshingApps);
  const updateAppRules = useConfigStore((s) => s.updateAppRules);
  const refreshRunningApps = useConfigStore((s) => s.refreshRunningApps);
  const saveAppProfile = useConfigStore((s) => s.saveAppProfile);
  const deleteAppProfile = useConfigStore((s) => s.deleteAppProfile);

  const [activeTab, setActiveTab] = React.useState<'memory' | 'profiles' | 'exclusions'>(() =>
    requestedTab === 'exclusions' || requestedTab === 'profiles' || requestedTab === 'memory'
      ? requestedTab
      : 'profiles',
  );

  React.useEffect(() => {
    if (
      requestedTab === 'memory' ||
      requestedTab === 'profiles' ||
      requestedTab === 'exclusions'
    ) {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);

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
    const next =
      value === 'exclusions' ? 'exclusions' : value === 'memory' ? 'memory' : 'profiles';
    setActiveTab(next);
    if (next === 'exclusions') {
      void refreshRunningApps();
    }
  };

  const handleToggleRememberedAutoLaunch = (exeName: string, autoApplyOnLaunch: boolean) => {
    updateAppRules({
      rememberedApps: appRules.rememberedApps.map((item) =>
        item.exeName === exeName ? { ...item, autoApplyOnLaunch } : item,
      ),
    });
  };

  const handleRemoveRememberedApp = (exeName: string) => {
    updateAppRules({
      rememberedApps: appRules.rememberedApps.filter((item) => item.exeName !== exeName),
    });
  };

  const handlePromoteRememberedToPinned = async (record: RememberedAppState) => {
    const profile = bundleToSavedProfile(record);
    const ok = await saveAppProfile(profile);
    if (ok) {
      setActiveTab('profiles');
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
      setManualExeError(t('rules.manualExeRequired'));
      return false;
    }
    const normalized = normalizeExeName(rawExe);
    if (!normalized) {
      setManualExeError(t('rules.manualExeInvalid'));
      return false;
    }
    if (activeList.includes(normalized)) {
      setManualExeError(t('rules.manualExeDuplicate', { exe: normalized }));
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
      const nextAcrylic = Boolean(snap.acrylicMode);
      const nextShaders: WindowShaderEffects = nextAcrylic
        ? emptyShaderEffects()
        : {
            smartDark: Boolean(snap.shaderEffects?.smartDark),
            monochrome: Boolean(snap.shaderEffects?.monochrome),
            paperTint: Boolean(snap.shaderEffects?.paperTint),
            dimmer: Boolean(snap.shaderEffects?.dimmer),
          };
      return {
        ...prev,
        exeName: normalizedExe,
        classPattern: app.className || prev.classPattern,
        topmost: snap.topmost,
        customOpacityEnabled: snap.opacityPercent !== null,
        opacityPercent: snap.opacityPercent ?? prev.opacityPercent,
        clickThrough: snap.clickThrough,
        shaderEffects: nextShaders,
        acrylicMode: nextAcrylic,
        spotlightEnabled: Boolean(snap.spotlightEnabled),
        pipCropNorm: snap.pipCropNorm ? { ...snap.pipCropNorm } : null,
      };
    });
    setDraftError(null);
    setDraftErrorField(null);
  };

  const handleSaveProfile = async () => {
    const normalizedExe = normalizeExeName(draft.exeName);
    if (!normalizedExe) {
      setDraftError(t('rules.draftExeInvalid'));
      setDraftErrorField('exe');
      return;
    }

    const trimmedRegex = draft.titleRegex.trim();
    if (trimmedRegex.length > 0) {
      try {
        new RegExp(trimmedRegex);
      } catch {
        setDraftError(t('rules.draftRegexInvalid'));
        setDraftErrorField('regex');
        return;
      }
    }

    const hasAnyAction =
      draft.topmost ||
      draft.customOpacityEnabled ||
      draft.clickThrough ||
      hasAnyShaderEffect(draft.shaderEffects) ||
      draft.acrylicMode ||
      draft.spotlightEnabled ||
      draft.pipCropNorm !== null;
    if (!hasAnyAction) {
      setDraftError(t('rules.draftNoAction'));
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
      shaderEffects: draft.acrylicMode ? emptyShaderEffects() : { ...draft.shaderEffects },
      acrylicMode: draft.acrylicMode ? true : null,
      spotlightEnabled: draft.spotlightEnabled ? true : null,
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
        setDraftError(useConfigStore.getState().lastError?.message ?? t('rules.saveFailed'));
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

      {/* Global Auto-Memory Master Controls */}
      <SettingCard
        title={t('rules.autoRememberTitle')}
        description={t('rules.autoRememberDesc')}
        icon={<History className="h-4 w-4" />}
        control={
          <Switch
            checked={appRules.autoRememberLastState}
            aria-label={t('rules.autoRememberTitle')}
            data-testid="rules-auto-remember-switch"
            onCheckedChange={(autoRememberLastState) =>
              updateAppRules({ autoRememberLastState })
            }
          />
        }
      >
        <div
          className={cn(
            'space-y-3 transition-opacity',
            !appRules.autoRememberLastState && 'pointer-events-none opacity-50',
          )}
        >
          <div className="flex items-center justify-between gap-3">
            <div className="space-y-0.5">
              <div className="text-xs font-medium text-[var(--text-primary)]">
                {t('rules.autoApplyLaunchTitle')}
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">
                {t('rules.autoApplyLaunchDesc')}
              </p>
            </div>
            <Switch
              checked={appRules.autoApplyRememberedOnLaunch}
              disabled={!appRules.autoRememberLastState}
              aria-label={t('rules.autoApplyLaunchTitle')}
              data-testid="rules-auto-apply-launch-switch"
              onCheckedChange={(autoApplyRememberedOnLaunch) =>
                updateAppRules({ autoApplyRememberedOnLaunch })
              }
            />
          </div>

          <div className="flex items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-2.5">
            <div className="space-y-0.5">
              <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--text-primary)]">
                <ShieldAlert className="h-3.5 w-3.5 text-[var(--status-warning)]" aria-hidden="true" />
                <span>{t('rules.skipClickThroughTitle')}</span>
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">
                {t('rules.skipClickThroughDesc')}
              </p>
            </div>
            <Switch
              checked={appRules.skipClickThroughOnAutoRestore}
              disabled={!appRules.autoRememberLastState}
              aria-label={t('rules.skipClickThroughTitle')}
              data-testid="rules-skip-click-through-switch"
              onCheckedChange={(skipClickThroughOnAutoRestore) =>
                updateAppRules({ skipClickThroughOnAutoRestore })
              }
            />
          </div>
        </div>
      </SettingCard>

      <Tabs value={activeTab} onValueChange={handleTabChange}>
        <TabsList>
          <TabsTrigger value="memory" data-testid="tab-auto-memory">
            {t('rules.tabMemory', { count: appRules.rememberedApps.length })}
          </TabsTrigger>
          <TabsTrigger value="profiles" data-testid="tab-saved-profiles">
            {t('rules.tabPinned', { count: appRules.savedProfiles.length })}
          </TabsTrigger>
          <TabsTrigger value="exclusions" data-testid="tab-exclusions">
            {t('rules.tabExclusions', { count: activeList.length })}
          </TabsTrigger>
        </TabsList>

        {/* Tab 0: Automatically Remembered Per-App Window States */}
        <TabsContent value="memory" className="space-y-4">
          <SettingSection
            title={t('rules.autoRememberTitle')}
            subtitle={t('rules.autoApplyLaunchDesc')}
            icon={<History className="h-4 w-4" />}
            action={
              appRules.rememberedApps.length > 0 ? (
                <Button
                  size="sm"
                  variant="destructive"
                  data-testid="app-rules-clear-memory-btn"
                  onClick={() => updateAppRules({ rememberedApps: [] })}
                >
                  <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t('rules.memoryClearAllBtn')}</span>
                </Button>
              ) : undefined
            }
          >
            {appRules.rememberedApps.length === 0 ? (
              <div className="rounded-[var(--radius-card)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-card)] px-6 py-10 text-center">
                <History
                  className="mx-auto mb-2.5 h-8 w-8 text-[var(--text-muted)]"
                  aria-hidden="true"
                />
                <p className="text-sm font-medium text-[var(--text-primary)]">
                  {t('rules.memoryEmptyTitle')}
                </p>
                <p className="mt-1 text-xs text-[var(--text-muted)]">
                  {t('rules.memoryEmptyDesc')}
                </p>
              </div>
            ) : (
              <div className="space-y-2">
                {appRules.rememberedApps.map((record) => {
                  const exeKey =
                    normalizeExeName(record.exeName) ?? record.exeName.trim().toLowerCase();
                  const iconUrl = iconByExe.get(exeKey);
                  const m = record.state?.modules ?? {};
                  const topmostOn = Boolean((m.topmost as { enabled?: boolean } | undefined)?.enabled);
                  const opacityPct = (m.opacity as { percent?: number } | undefined)?.percent;
                  const clickThroughOn = Boolean(
                    (m.clickThrough as { enabled?: boolean } | undefined)?.enabled,
                  );
                  const shaders = (m.shaderEffects as Partial<WindowShaderEffects> | undefined) ?? {};
                  const acrylicOn = Boolean((m.acrylic as { enabled?: boolean } | undefined)?.enabled);
                  const spotlightOn = Boolean(
                    (m.spotlight as { enabled?: boolean } | undefined)?.enabled,
                  );

                  return (
                    <div
                      key={record.exeName}
                      data-testid={`remembered-app-${record.exeName}`}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-4 py-3 shadow-[var(--shadow-card)]"
                    >
                      <div className="flex min-w-0 flex-1 items-start gap-3">
                        <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-control)]">
                          {iconUrl ? (
                            <img src={iconUrl} alt="" className="h-5 w-5 object-contain" />
                          ) : (
                            <AppWindow className="h-4 w-4 text-[var(--text-muted)]" aria-hidden="true" />
                          )}
                        </div>
                        <div className="min-w-0 flex-1 space-y-1.5">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-sm font-medium text-[var(--text-primary)]">
                              {record.displayName || record.exeName}
                            </span>
                            <span className="font-mono text-xs text-[var(--text-muted)]">
                              {record.exeName}
                            </span>
                          </div>
                          <div className="flex flex-wrap items-center gap-1.5">
                            {topmostOn && (
                              <Badge variant="default">{t('rules.badgeTopmost')}</Badge>
                            )}
                            {typeof opacityPct === 'number' && (
                              <Badge variant={opacityPct < 15 ? 'warning' : 'secondary'}>
                                {t('rules.badgeOpacity', { percent: opacityPct })}
                              </Badge>
                            )}
                            {clickThroughOn && (
                              <Badge variant="warning">
                                {t('rules.badgeClickThrough')}
                                {appRules.skipClickThroughOnAutoRestore
                                  ? ` · ${t('rules.memorySkippedCtHint')}`
                                  : ''}
                              </Badge>
                            )}
                            {shaders.smartDark && (
                              <Badge variant="secondary">{t('rules.badgeSmartDark')}</Badge>
                            )}
                            {shaders.monochrome && (
                              <Badge variant="secondary">{t('rules.badgeMonochrome')}</Badge>
                            )}
                            {shaders.paperTint && (
                              <Badge variant="secondary">{t('rules.badgePaperTint')}</Badge>
                            )}
                            {shaders.dimmer && (
                              <Badge variant="secondary">{t('rules.badgeDimmer')}</Badge>
                            )}
                            {acrylicOn && (
                              <Badge variant="secondary">{t('rules.badgeAcrylic')}</Badge>
                            )}
                            {spotlightOn && (
                              <Badge variant="default">{t('rules.badgeSpotlight')}</Badge>
                            )}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 flex-wrap items-center gap-2">
                        <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)]">
                          <span>{t('rules.memoryAutoLaunchToggle')}</span>
                          <Switch
                            checked={record.autoApplyOnLaunch}
                            aria-label={`${record.exeName} ${t('rules.memoryAutoLaunchToggle')}`}
                            data-testid={`remembered-auto-${record.exeName}`}
                            onCheckedChange={(checked) =>
                              handleToggleRememberedAutoLaunch(record.exeName, checked)
                            }
                          />
                        </label>
                        <Button
                          size="sm"
                          variant="secondary"
                          data-testid={`remembered-pin-${record.exeName}`}
                          onClick={() => {
                            void handlePromoteRememberedToPinned(record);
                          }}
                        >
                          <BookmarkCheck className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>{t('rules.memoryPinBtn')}</span>
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={t('rules.memoryClearBtn')}
                          data-testid={`remembered-clear-${record.exeName}`}
                          onClick={() => handleRemoveRememberedApp(record.exeName)}
                        >
                          <Trash2 className="h-3.5 w-3.5 text-[var(--status-danger)]" aria-hidden="true" />
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </SettingSection>
        </TabsContent>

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
                  {t('rules.emptyProfilesTitle')}
                </p>
                <p className="mt-1 text-xs text-[var(--text-muted)]">
                  {t('rules.emptyProfilesDesc')}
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
                            {profile.topmost && (
                              <Badge variant="default">{t('rules.badgeTopmost')}</Badge>
                            )}
                            {profile.opacityPercent !== null && (
                              <Badge variant="default">
                                {t('rules.badgeOpacity', { percent: profile.opacityPercent })}
                              </Badge>
                            )}
                            {profile.clickThrough && (
                              <Badge variant="warning">{t('rules.badgeClickThrough')}</Badge>
                            )}
                            {SHADER_EFFECT_CONTROLS.map(
                              (shader) =>
                                profile.shaderEffects?.[shader.key] && (
                                  <Badge key={shader.key} variant="secondary">
                                    {t(shader.badgeKey)}
                                  </Badge>
                                ),
                            )}
                            {profile.acrylicMode && (
                              <Badge variant="secondary">{t('rules.badgeAcrylic')}</Badge>
                            )}
                            {profile.spotlightEnabled && (
                              <Badge variant="default">{t('rules.badgeSpotlight')}</Badge>
                            )}
                            {profile.pipCropNorm && (
                              <Badge
                                variant="secondary"
                                data-testid={`profile-crop-badge-${profile.id}`}
                              >
                                {t('rules.badgePipCrop', {
                                  summary: formatCropSummary(profile.pipCropNorm),
                                })}
                              </Badge>
                            )}
                            {!profile.topmost &&
                              profile.opacityPercent === null &&
                              !profile.clickThrough &&
                              !hasAnyShaderEffect(profile.shaderEffects ?? emptyShaderEffects()) &&
                              !profile.acrylicMode &&
                              !profile.spotlightEnabled &&
                              !profile.pipCropNorm && (
                                <span className="text-xs text-[var(--text-muted)]">
                                  {t('rules.noActionSelected')}
                                </span>
                              )}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-2">
                        <Switch
                          checked={profile.enabled}
                          aria-label={t('rules.toggleProfileAria', { exe: profile.exeName })}
                          data-testid={`toggle-profile-${profile.id}`}
                          onCheckedChange={(enabled) => {
                            void saveAppProfile({ ...profile, enabled });
                          }}
                        />
                        <Button
                          size="sm"
                          variant="secondary"
                          aria-label={t('rules.editProfileAria', { exe: profile.exeName })}
                          data-testid={`edit-profile-${profile.id}`}
                          onClick={() => handleOpenEditProfile(profile)}
                        >
                          <Edit3 className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>{t('rules.editBtn')}</span>
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={t('rules.deleteProfileAria', { exe: profile.exeName })}
                          data-testid={`delete-profile-${profile.id}`}
                          onClick={() => {
                            void deleteAppProfile(profile.id);
                          }}
                        >
                          <Trash2 className="h-3.5 w-3.5 text-[var(--status-danger)]" aria-hidden="true" />
                          <span>{t('rules.deleteBtn')}</span>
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
            title={t('rules.secFilterModeTitle')}
            subtitle={t('rules.secFilterModeSub')}
            icon={<Filter className="h-4 w-4" />}
          >
            <div
              className="grid grid-cols-1 gap-2.5 sm:grid-cols-2"
              role="radiogroup"
              aria-label={t('rules.secFilterModeTitle')}
            >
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
                      {selected && <Badge variant="default">{t('rules.filterModeActiveBadge')}</Badge>}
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
                ? t('rules.whitelistSectionTitle')
                : t('rules.blacklistSectionTitle')
            }
            subtitle={t('rules.listSectionSub')}
            icon={<AppWindow className="h-4 w-4" />}
          >
            <SettingCard
              title={t('rules.manualAddTitle')}
              description={t('rules.manualAddDesc')}
            >
              <div className="space-y-3">
                <div className="flex items-center gap-2">
                  <Input
                    value={manualExe}
                    invalid={manualExeError !== null}
                    placeholder={t('rules.manualInputPlaceholder')}
                    aria-label={t('rules.manualInputAria')}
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
                    <span>{t('rules.addBtn')}</span>
                  </Button>
                </div>

                {manualExeError && (
                  <p role="alert" className="text-xs text-[var(--status-danger)]">
                    {manualExeError}
                  </p>
                )}

                {activeList.length === 0 ? (
                  <p className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] px-3 py-4 text-center text-xs text-[var(--text-muted)]">
                    {t('rules.emptyListHint')}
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
                          aria-label={t('rules.removeExeAria', { exe: exeName })}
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
              title={t('rules.runningPickerTitle')}
              description={t('rules.runningPickerDesc')}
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
        <DialogContent
          data-testid="app-profile-dialog"
          className="max-h-[85vh] max-w-lg overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>
              {editingProfileId ? t('rules.dialogEditTitle') : t('rules.dialogAddTitle')}
            </DialogTitle>
            <DialogDescription>{t('rules.dialogDesc')}</DialogDescription>
          </DialogHeader>

          <div className="space-y-4">
            {uniqueRunningApps.length > 0 && (
              <div className="space-y-1.5">
                <span className="text-xs font-medium text-[var(--text-secondary)]">
                  {t('rules.quickFillLabel')}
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
                            {t('rules.capturableBadge')}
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
                {t('rules.exeInputLabel')}
              </label>
              <Input
                id="profile-exe-input"
                value={draft.exeName}
                invalid={draftErrorField === 'exe'}
                placeholder={t('rules.exeInputPlaceholder')}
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

            <details className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] px-3 py-2">
              <summary className="cursor-pointer text-xs font-medium text-[var(--text-secondary)] select-none">
                {t('rules.advancedMatchSummary')}
              </summary>
              <div className="mt-3 grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1.5">
                  <label
                    htmlFor="profile-class-input"
                    className="text-xs font-medium text-[var(--text-primary)]"
                  >
                    {t('rules.classInputLabel')}
                  </label>
                  <Input
                    id="profile-class-input"
                    value={draft.classPattern}
                    placeholder={t('rules.classInputPlaceholder')}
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
                    {t('rules.regexInputLabel')}
                  </label>
                  <Input
                    id="profile-title-regex-input"
                    value={draft.titleRegex}
                    invalid={draftErrorField === 'regex'}
                    placeholder={t('rules.regexInputPlaceholder')}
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
            </details>

            <div className="space-y-2.5 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] p-3">
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-[var(--text-primary)]">
                  {t('rules.autoTopmost')}
                </span>
                <Switch
                  checked={draft.topmost}
                  aria-label={t('rules.autoTopmostAria')}
                  data-testid="profile-topmost-switch"
                  onCheckedChange={(topmost) => setDraft((prev) => ({ ...prev, topmost }))}
                />
              </div>

              <div className="space-y-2 border-t border-[var(--border-subtle)] pt-2.5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2">
                    <span className="text-xs font-medium text-[var(--text-primary)]">
                      {t('rules.customOpacity')}
                    </span>
                    {draft.customOpacityEnabled && (
                      <Badge variant="secondary">{draft.opacityPercent}%</Badge>
                    )}
                  </div>
                  <Switch
                    checked={draft.customOpacityEnabled}
                    aria-label={t('rules.customOpacityAria')}
                    data-testid="profile-opacity-switch"
                    onCheckedChange={(customOpacityEnabled) =>
                      setDraft((prev) => ({ ...prev, customOpacityEnabled }))
                    }
                  />
                </div>
                {draft.customOpacityEnabled && (
                  <Slider
                    min={OPACITY_MIN_PERCENT}
                    max={OPACITY_MAX_PERCENT}
                    step={1}
                    value={[draft.opacityPercent]}
                    aria-label={t('rules.targetOpacityAria')}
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
                  {t('rules.autoClickThrough')}
                </span>
                <Switch
                  checked={draft.clickThrough}
                  aria-label={t('rules.autoClickThroughAria')}
                  data-testid="profile-click-through-switch"
                  onCheckedChange={(clickThrough) =>
                    setDraft((prev) => ({ ...prev, clickThrough }))
                  }
                />
              </div>

              {SHADER_EFFECT_CONTROLS.map((shader) => (
                <div
                  key={shader.key}
                  className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5"
                >
                  <div className="space-y-0.5 pr-3">
                    <span className="text-xs font-medium text-[var(--text-primary)]">
                      {t(shader.labelKey)}
                    </span>
                    <p className="text-[11px] text-[var(--text-muted)]">{t(shader.descKey)}</p>
                  </div>
                  <Switch
                    checked={draft.shaderEffects[shader.key]}
                    aria-label={t(shader.ariaKey)}
                    data-testid={shader.testId}
                    onCheckedChange={(checked) =>
                      setDraft((prev) => ({
                        ...prev,
                        shaderEffects: {
                          ...prev.shaderEffects,
                          [shader.key]: checked,
                        },
                        acrylicMode: checked ? false : prev.acrylicMode,
                      }))
                    }
                  />
                </div>
              ))}

              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5">
                <div className="space-y-0.5 pr-3">
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    {t('rules.autoAcrylicMode')}
                  </span>
                  <p className="text-[11px] text-[var(--text-muted)]">
                    {t('rules.autoAcrylicModeDesc')}
                  </p>
                </div>
                <Switch
                  checked={draft.acrylicMode}
                  aria-label={t('rules.autoAcrylicModeAria')}
                  data-testid="profile-acrylic-switch"
                  onCheckedChange={(acrylicMode) =>
                    setDraft((prev) => ({
                      ...prev,
                      acrylicMode,
                      shaderEffects: acrylicMode ? emptyShaderEffects() : prev.shaderEffects,
                    }))
                  }
                />
              </div>

              <div className="flex items-center justify-between border-t border-[var(--border-subtle)] pt-2.5">
                <div className="space-y-0.5 pr-3">
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    {t('rules.autoSpotlight')}
                  </span>
                  <p className="text-[11px] text-[var(--text-muted)]">
                    {t('rules.autoSpotlightDesc')}
                  </p>
                </div>
                <Switch
                  checked={draft.spotlightEnabled}
                  aria-label={t('rules.autoSpotlightAria')}
                  data-testid="profile-spotlight-switch"
                  onCheckedChange={(spotlightEnabled) =>
                    setDraft((prev) => ({ ...prev, spotlightEnabled }))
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
                      {t('rules.pipCropLabel')}
                    </span>
                    <Badge variant="secondary" data-testid="profile-draft-crop-badge">
                      {t('rules.badgePipCrop', {
                        summary: formatCropSummary(draft.pipCropNorm),
                      })}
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
                    <span>{t('rules.clearCropBtn')}</span>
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
              {t('rules.cancelBtn')}
            </Button>
            <Button
              size="sm"
              disabled={savingProfile}
              data-testid="profile-save-btn"
              onClick={() => {
                void handleSaveProfile();
              }}
            >
              {savingProfile ? t('rules.savingBtn') : t('rules.saveBtn')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Clear All Saved Profiles Confirmation */}
      <ConfirmDialog
        open={clearConfirmOpen}
        onOpenChange={setClearConfirmOpen}
        title={t('rules.clearConfirmTitle')}
        description={t('rules.clearConfirmDesc')}
        confirmLabel={t('rules.clearConfirmBtn')}
        cancelLabel={t('rules.cancelBtn')}
        variant="destructive"
        onConfirm={handleClearAllProfiles}
        testId="confirm-clear-profiles"
      />
    </div>
  );
}
