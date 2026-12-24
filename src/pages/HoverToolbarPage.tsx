import { ChevronDown, Minus, MousePointerClick, Palette, PanelTop, Timer } from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { ToolbarPreviewMock } from '@/components/business/ToolbarPreviewMock';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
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

export function HoverToolbarPage() {
  const { t } = useI18n();
  const hoverToolbar = useConfigStore((s) => s.config.hoverToolbar);
  const updateHoverToolbar = useConfigStore((s) => s.updateHoverToolbar);

  return (
    <div data-testid="page-hover-toolbar" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('toolbar.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('toolbar.subtitle')}</p>
      </header>

      <SettingSection
        title={t('toolbar.secPreviewTitle')}
        subtitle={t('toolbar.secPreviewSub')}
        icon={<PanelTop className="h-4 w-4" />}
      >
        <SettingCard
          title={t('toolbar.enableTitle')}
          description={t('toolbar.enableDesc')}
          icon={<PanelTop className="h-4 w-4" />}
          control={
            <Switch
              checked={hoverToolbar.enabled}
              aria-label={t('toolbar.enableTitle')}
              data-testid="toolbar-enabled-switch"
              onCheckedChange={(enabled) => updateHoverToolbar({ enabled })}
            />
          }
        />

        <div className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]">
          <ToolbarPreviewMock
            triggerMode={hoverToolbar.triggerMode}
            theme={hoverToolbar.theme}
            buttons={hoverToolbar.buttons}
            disabled={!hoverToolbar.enabled}
            onButtonsChange={(buttons) => updateHoverToolbar({ buttons })}
          />
        </div>
      </SettingSection>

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
            className="grid grid-cols-1 gap-2.5 sm:grid-cols-3"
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
          title={t('toolbar.delayTitle')}
          description={t('toolbar.delayDesc')}
          icon={<Timer className="h-4 w-4" />}
          badge={<Badge variant="secondary">{hoverToolbar.hoverDelayMs} ms</Badge>}
          disabled={!hoverToolbar.enabled}
          control={
            <div className="w-44">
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
            </div>
          }
        />
      </SettingSection>
    </div>
  );
}
