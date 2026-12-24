import * as React from 'react';
import {
  ChevronDown,
  Contrast,
  Droplets,
  Minus,
  MousePointerClick,
  Palette,
  PanelTop,
  Timer,
} from 'lucide-react';

import { ColorSwatchPicker } from '@/components/business/ColorSwatchPicker';
import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { StickyPreviewStage } from '@/components/business/StickyPreviewStage';
import {
  ToolbarButtonsSortableList,
  ToolbarPreviewStage,
} from '@/components/business/ToolbarPreviewMock';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n, type I18nKey } from '@/lib/i18n';
import type { ToolbarTheme, ToolbarTriggerMode } from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const TRIGGER_MODE_OPTIONS: ReadonlyArray<{
  value: ToolbarTriggerMode;
  titleKey: I18nKey;
  descriptionKey: I18nKey;
}> = [
  {
    value: 'topEdgeClick',
    titleKey: 'toolbar.modeTopEdgeClickTitle',
    descriptionKey: 'toolbar.modeTopEdgeClickDesc',
  },
  {
    value: 'centerArrow',
    titleKey: 'toolbar.modeCenterTitle',
    descriptionKey: 'toolbar.modeCenterDesc',
  },
  {
    value: 'minimizeButton',
    titleKey: 'toolbar.modeMinimizeTitle',
    descriptionKey: 'toolbar.modeMinimizeDesc',
  },
];

const THEME_OPTIONS: ReadonlyArray<{
  value: ToolbarTheme;
  titleKey: I18nKey;
  descriptionKey: I18nKey;
  previewClass: string;
}> = [
  {
    value: 'system',
    titleKey: 'toolbar.themeSystemTitle',
    descriptionKey: 'toolbar.themeSystemDesc',
    previewClass:
      'bg-gradient-to-r from-[var(--surface-toolbar-dark)] via-[var(--surface-toolbar-dark)] to-[var(--surface-toolbar-light)] text-[var(--text-toolbar-dark)] border-[var(--border-strong)]',
  },
  {
    value: 'dark',
    titleKey: 'toolbar.themeDarkTitle',
    descriptionKey: 'toolbar.themeDarkDesc',
    previewClass:
      'bg-[var(--surface-toolbar-dark)] text-[var(--text-toolbar-dark)] border-[var(--border-strong)]',
  },
  {
    value: 'light',
    titleKey: 'toolbar.themeLightTitle',
    descriptionKey: 'toolbar.themeLightDesc',
    previewClass:
      'bg-[var(--surface-toolbar-light)] text-[var(--text-toolbar-light)] border-[var(--border-strong)]',
  },
  {
    value: 'accent',
    titleKey: 'toolbar.themeAccentTitle',
    descriptionKey: 'toolbar.themeAccentDesc',
    previewClass:
      'bg-[var(--accent-primary)] text-[var(--text-on-accent)] border-transparent',
  },
];

const DEFAULT_CUSTOM_CUE_ICON_COLOR = '#3B82F6';

export interface HoverToolbarPageProps {
  requestedTab?: string;
}

export function HoverToolbarPage({ requestedTab }: HoverToolbarPageProps) {
  const { t } = useI18n();
  const hoverToolbar = useConfigStore((s) => s.config.hoverToolbar);
  const updateHoverToolbar = useConfigStore((s) => s.updateHoverToolbar);
  const [activeTab, setActiveTab] = React.useState<'appearance' | 'buttons'>(() =>
    requestedTab === 'buttons' ? 'buttons' : 'appearance',
  );
  const [lastCustomIconColor, setLastCustomIconColor] = React.useState(
    hoverToolbar.cueIconColor ?? DEFAULT_CUSTOM_CUE_ICON_COLOR,
  );

  React.useEffect(() => {
    if (requestedTab === 'appearance' || requestedTab === 'buttons') {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);

  React.useEffect(() => {
    if (hoverToolbar.cueIconColor) {
      setLastCustomIconColor(hoverToolbar.cueIconColor);
    }
  }, [hoverToolbar.cueIconColor]);

  const usesCueTab = hoverToolbar.triggerMode !== 'minimizeButton';
  const cueControlsDisabled = !hoverToolbar.enabled || !usesCueTab;
  const customCueColorEnabled = hoverToolbar.cueIconColor !== null;
  const visibleCount = hoverToolbar.buttons.filter((b) => b.visible).length;

  return (
    <div data-testid="page-hover-toolbar" className="space-y-5">
      <header className="flex flex-wrap items-start justify-between gap-4">
        <div className="space-y-1">
          <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
            {t('toolbar.title')}
          </h2>
          <p className="text-sm text-[var(--text-secondary)]">{t('toolbar.subtitle')}</p>
        </div>
        <div className="flex items-center gap-2.5 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-3 py-1.5">
          <span className="text-xs font-medium text-[var(--text-secondary)]">
            {t('toolbar.enableTitle')}
          </span>
          <Switch
            checked={hoverToolbar.enabled}
            aria-label={t('toolbar.enableTitle')}
            data-testid="toolbar-enabled-switch"
            onCheckedChange={(enabled) => updateHoverToolbar({ enabled })}
          />
        </div>
      </header>

      {/* Sticky Live Preview: always visible while tuning trigger mode, theme, cue or button order */}
      <StickyPreviewStage
        title={t('preview.stickyHint')}
        disabled={!hoverToolbar.enabled}
        testId="toolbar-sticky-preview"
        badge={
          <Badge variant="secondary" className="text-[11px]">
            {hoverToolbar.hoverDelayMs} ms
          </Badge>
        }
      >
        <ToolbarPreviewStage
          triggerMode={hoverToolbar.triggerMode}
          theme={hoverToolbar.theme}
          cueBgOpacity={hoverToolbar.cueBgOpacity}
          cueIconColor={hoverToolbar.cueIconColor}
          buttons={hoverToolbar.buttons}
          testId="toolbar-preview-mock"
        />
      </StickyPreviewStage>

      <Tabs
        value={activeTab}
        onValueChange={(next) => {
          if (next === 'appearance' || next === 'buttons') {
            setActiveTab(next);
          }
        }}
      >
        <TabsList>
          <TabsTrigger value="appearance" data-testid="tab-toolbar-appearance">
            {t('toolbar.tabAppearance')}
          </TabsTrigger>
          <TabsTrigger value="buttons" data-testid="tab-toolbar-buttons">
            <span>{t('toolbar.tabButtons')}</span>
            <Badge variant="secondary" className="ml-1.5 px-1.5 py-0 text-[10px]">
              {visibleCount}/{hoverToolbar.buttons.length}
            </Badge>
          </TabsTrigger>
        </TabsList>

        <TabsContent value="appearance" className="space-y-4">
          <SettingSection
            title={t('toolbar.secAppearanceTitle')}
            subtitle={t('toolbar.secAppearanceSub')}
            icon={<Palette className="h-4 w-4" />}
          >
            <SettingCard
              title={t('toolbar.triggerModeTitle')}
              description={t('toolbar.triggerModeDesc')}
              disabled={!hoverToolbar.enabled}
            >
              <div
                className="grid grid-cols-1 gap-2.5 sm:grid-cols-3"
                role="radiogroup"
                aria-label={t('toolbar.triggerModeTitle')}
              >
                {TRIGGER_MODE_OPTIONS.map((option) => {
                  const selected = hoverToolbar.triggerMode === option.value;
                  return (
                    <button
                      key={option.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      disabled={!hoverToolbar.enabled}
                      data-testid={`toolbar-trigger-${option.value}`}
                      onClick={() => updateHoverToolbar({ triggerMode: option.value })}
                      className={cn(
                        'flex cursor-pointer flex-col gap-2 rounded-[var(--radius-control)] border p-3.5 text-left transition-all duration-[var(--motion-fast)]',
                        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                        'disabled:cursor-not-allowed disabled:opacity-50',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="inline-flex items-center gap-2 text-sm font-medium text-[var(--text-primary)]">
                          {option.value === 'topEdgeClick' ? (
                            <MousePointerClick
                              className="h-4 w-4 shrink-0 text-[var(--accent-primary)]"
                              aria-hidden="true"
                            />
                          ) : option.value === 'centerArrow' ? (
                            <ChevronDown
                              className="h-4 w-4 shrink-0 text-[var(--accent-primary)]"
                              aria-hidden="true"
                            />
                          ) : (
                            <Minus
                              className="h-4 w-4 shrink-0 text-[var(--accent-primary)]"
                              aria-hidden="true"
                            />
                          )}
                          <span>{t(option.titleKey)}</span>
                        </span>
                        {selected && <Badge variant="default">{t('toolbar.currentBadge')}</Badge>}
                      </div>
                      <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                        {t(option.descriptionKey)}
                      </p>
                    </button>
                  );
                })}
              </div>
            </SettingCard>

            <SettingCard
              title={t('toolbar.themeTitle')}
              description={t('toolbar.themeDesc')}
              disabled={!hoverToolbar.enabled}
            >
              <div
                className="grid grid-cols-1 gap-2.5 sm:grid-cols-2"
                role="radiogroup"
                aria-label={t('toolbar.themeTitle')}
              >
                {THEME_OPTIONS.map((option) => {
                  const selected = hoverToolbar.theme === option.value;
                  return (
                    <button
                      key={option.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      disabled={!hoverToolbar.enabled}
                      data-testid={`toolbar-theme-${option.value}`}
                      onClick={() => updateHoverToolbar({ theme: option.value })}
                      className={cn(
                        'flex cursor-pointer flex-col gap-2.5 rounded-[var(--radius-control)] border p-3 text-left transition-all duration-[var(--motion-fast)]',
                        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                        'disabled:cursor-not-allowed disabled:opacity-50',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                      )}
                    >
                      <div
                        className={cn(
                          'inline-flex w-fit items-center gap-1 rounded-[var(--radius-pill)] border px-2.5 py-1 text-[11px] font-medium',
                          option.previewClass,
                        )}
                      >
                        <span>{t('toolbar.previewTopmost')}</span>
                        <span>·</span>
                        <span>PiP</span>
                        <span>·</span>
                        <span>{t('toolbar.previewDark')}</span>
                      </div>
                      <div className="space-y-0.5">
                        <div className="flex items-center justify-between gap-1">
                          <span className="text-sm font-medium text-[var(--text-primary)]">
                            {t(option.titleKey)}
                          </span>
                          {selected && <Badge variant="default">{t('toolbar.selectedBadge')}</Badge>}
                        </div>
                        <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                          {t(option.descriptionKey)}
                        </p>
                      </div>
                    </button>
                  );
                })}
              </div>
            </SettingCard>

            <SettingCard
              title={t('toolbar.cueBgOpacityTitle')}
              description={
                usesCueTab
                  ? t('toolbar.cueBgOpacityDesc')
                  : `${t('toolbar.cueBgOpacityDesc')} ${t('toolbar.cueAppearanceMinimizeHint')}`
              }
              icon={<Droplets className="h-4 w-4" />}
              badge={<Badge variant="secondary">{hoverToolbar.cueBgOpacity}%</Badge>}
              disabled={cueControlsDisabled}
              control={
                <div className="w-48 space-y-1">
                  <Slider
                    min={0}
                    max={100}
                    step={1}
                    disabled={cueControlsDisabled}
                    value={[hoverToolbar.cueBgOpacity]}
                    aria-label={t('toolbar.cueBgOpacityTitle')}
                    data-testid="toolbar-cue-bg-opacity-slider"
                    onValueChange={([cueBgOpacity]) => {
                      if (typeof cueBgOpacity === 'number') {
                        updateHoverToolbar({ cueBgOpacity });
                      }
                    }}
                  />
                  <div className="flex justify-between text-[10px] text-[var(--text-muted)]">
                    <span>{t('toolbar.cueScaleZero')}</span>
                    <span>{t('toolbar.cueScaleFull')}</span>
                  </div>
                </div>
              }
            />

            <SettingCard
              title={t('toolbar.cueIconColorTitle')}
              description={
                usesCueTab
                  ? t('toolbar.cueIconColorDesc')
                  : `${t('toolbar.cueIconColorDesc')} ${t('toolbar.cueAppearanceMinimizeHint')}`
              }
              icon={<Contrast className="h-4 w-4" />}
              badge={
                <Badge variant={customCueColorEnabled ? 'default' : 'secondary'}>
                  {customCueColorEnabled
                    ? hoverToolbar.cueIconColor
                    : t('toolbar.cueIconColorFollowTheme')}
                </Badge>
              }
              disabled={cueControlsDisabled}
              control={
                <div className="flex items-center gap-2.5">
                  <span className="text-xs text-[var(--text-secondary)]">
                    {t('toolbar.cueIconColorCustom')}
                  </span>
                  <Switch
                    checked={customCueColorEnabled}
                    disabled={cueControlsDisabled}
                    aria-label={t('toolbar.cueIconColorCustom')}
                    data-testid="toolbar-cue-icon-color-custom-switch"
                    onCheckedChange={(enabled) => {
                      updateHoverToolbar({
                        cueIconColor: enabled ? lastCustomIconColor : null,
                      });
                    }}
                  />
                </div>
              }
            >
              {customCueColorEnabled && (
                <div className="flex items-center justify-between gap-3 pt-1">
                  <ColorSwatchPicker
                    value={hoverToolbar.cueIconColor ?? lastCustomIconColor}
                    disabled={cueControlsDisabled}
                    testId="toolbar-cue-icon-color"
                    onChange={(hex) => {
                      setLastCustomIconColor(hex);
                      updateHoverToolbar({ cueIconColor: hex });
                    }}
                  />
                </div>
              )}
            </SettingCard>

            <SettingCard
              title={t('toolbar.delayTitle')}
              description={t('toolbar.delayDesc')}
              icon={<Timer className="h-4 w-4" />}
              badge={<Badge variant="secondary">{hoverToolbar.hoverDelayMs} ms</Badge>}
              disabled={!hoverToolbar.enabled}
              control={
                <div className="w-48 space-y-1">
                  <Slider
                    min={50}
                    max={1000}
                    step={10}
                    disabled={!hoverToolbar.enabled}
                    value={[hoverToolbar.hoverDelayMs]}
                    aria-label={t('toolbar.delayTitle')}
                    data-testid="toolbar-hover-delay-slider"
                    onValueChange={([hoverDelayMs]) => {
                      if (typeof hoverDelayMs === 'number') {
                        updateHoverToolbar({ hoverDelayMs });
                      }
                    }}
                  />
                  <div className="flex justify-between text-[10px] text-[var(--text-muted)]">
                    <span>{t('toolbar.delayScaleFast')}</span>
                    <span>{t('toolbar.delayScaleSteady')}</span>
                  </div>
                </div>
              }
            />
          </SettingSection>
        </TabsContent>

        <TabsContent value="buttons" className="space-y-4">
          <SettingSection
            title={t('toolbar.tabButtons')}
            subtitle={t('toolbar.secPreviewSub')}
            icon={<PanelTop className="h-4 w-4" />}
          >
            <div className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]">
              <ToolbarButtonsSortableList
                buttons={hoverToolbar.buttons}
                disabled={!hoverToolbar.enabled}
                onButtonsChange={(buttons) => updateHoverToolbar({ buttons })}
              />
            </div>
          </SettingSection>
        </TabsContent>
      </Tabs>
    </div>
  );
}
