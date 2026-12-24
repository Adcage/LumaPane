import {
  AlignHorizontalJustifyEnd,
  AlignHorizontalJustifyStart,
  Anchor,
  Compass,
  Eye,
  Hash,
  Layers,
  MousePointer2,
  MousePointerClick,
  Sparkles,
  Tag,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useI18n, type I18nKey } from '@/lib/i18n';
import type {
  AnchorDockPreference,
  AnchorMouseAction,
  AnchorTitleDisplayMode,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const DOCK_OPTIONS: ReadonlyArray<{
  value: AnchorDockPreference;
  titleKey: I18nKey;
  descriptionKey: I18nKey;
  icon: typeof AlignHorizontalJustifyStart;
}> = [
  {
    value: 'left',
    titleKey: 'anchors.dockLeftTitle',
    descriptionKey: 'anchors.dockLeftDesc',
    icon: AlignHorizontalJustifyStart,
  },
  {
    value: 'right',
    titleKey: 'anchors.dockRightTitle',
    descriptionKey: 'anchors.dockRightDesc',
    icon: AlignHorizontalJustifyEnd,
  },
  {
    value: 'minMovement',
    titleKey: 'anchors.dockMinTitle',
    descriptionKey: 'anchors.dockMinDesc',
    icon: Compass,
  },
];

export function AnchorsPage() {
  const { t } = useI18n();
  const anchors = useConfigStore((s) => s.config.anchors);
  const updateAnchors = useConfigStore((s) => s.updateAnchors);

  return (
    <div data-testid="page-anchors" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('anchors.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('anchors.subtitle')}</p>
      </header>

      <SettingSection
        title={t('anchors.secAutoTitle')}
        subtitle={t('anchors.secAutoSub')}
        icon={<Anchor className="h-4 w-4" />}
      >
        <SettingCard
          title={t('anchors.autoEnableTitle')}
          description={t('anchors.autoEnableDesc')}
          icon={<Anchor className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.autoEnabled}
              aria-label={t('anchors.autoEnableTitle')}
              data-testid="anchors-auto-enabled"
              onCheckedChange={(autoEnabled) => updateAnchors({ autoEnabled })}
            />
          }
        />

        <SettingCard title={t('anchors.dockTitle')} description={t('anchors.dockDesc')}>
          <div
            className="grid grid-cols-1 gap-2.5 sm:grid-cols-3"
            role="radiogroup"
            aria-label={t('anchors.dockTitle')}
          >
            {DOCK_OPTIONS.map((option) => {
              const Icon = option.icon;
              const selected = anchors.dockPreference === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  data-testid={`anchors-dock-${option.value}`}
                  onClick={() => updateAnchors({ dockPreference: option.value })}
                  className={cn(
                    'flex cursor-pointer flex-col gap-2 rounded-[var(--radius-control)] border p-3 text-left transition-all duration-[var(--motion-fast)]',
                    'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                    selected
                      ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                      : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-sm font-medium text-[var(--text-primary)]">
                      <Icon className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
                      <span>{t(option.titleKey)}</span>
                    </span>
                    {selected && <Badge variant="default">{t('toolbar.selectedBadge')}</Badge>}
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
          title={t('anchors.maxCountTitle')}
          description={t('anchors.maxCountDesc')}
          icon={<Hash className="h-4 w-4" />}
          badge={<Badge variant="secondary">{anchors.maxCount}</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={1}
                max={20}
                step={1}
                value={[anchors.maxCount]}
                aria-label={t('anchors.maxCountTitle')}
                data-testid="anchors-max-count-slider"
                onValueChange={([maxCount]) => {
                  if (typeof maxCount === 'number') {
                    updateAnchors({ maxCount });
                  }
                }}
              />
            </div>
          }
        />
      </SettingSection>

      <SettingSection
        title={t('anchors.secVisualTitle')}
        subtitle={t('anchors.secVisualSub')}
        icon={<Layers className="h-4 w-4" />}
      >
        <SettingCard
          title={t('anchors.scaleZTitle')}
          description={t('anchors.scaleZDesc')}
          icon={<Layers className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.scaleByZOrder}
              aria-label={t('anchors.scaleZTitle')}
              data-testid="anchors-scale-zorder"
              onCheckedChange={(scaleByZOrder) => updateAnchors({ scaleByZOrder })}
            />
          }
        />

        <SettingCard
          title={t('anchors.mruRingTitle')}
          description={t('anchors.mruRingDesc')}
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.highlightRingMru}
              aria-label={t('anchors.mruRingTitle')}
              data-testid="anchors-highlight-mru"
              onCheckedChange={(highlightRingMru) => updateAnchors({ highlightRingMru })}
            />
          }
        />

        <SettingCard
          title={t('anchors.fadeZTitle')}
          description={t('anchors.fadeZDesc')}
          icon={<Eye className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.fadeByZOrder}
              aria-label={t('anchors.fadeZTitle')}
              data-testid="anchors-fade-zorder"
              onCheckedChange={(fadeByZOrder) => updateAnchors({ fadeByZOrder })}
            />
          }
        />

        <SettingCard
          title={t('anchors.titleModeTitle')}
          description={t('anchors.titleModeDesc')}
          icon={<Tag className="h-4 w-4" />}
          control={
            <Select
              value={anchors.titleDisplayMode}
              onValueChange={(value) =>
                updateAnchors({ titleDisplayMode: value as AnchorTitleDisplayMode })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label={t('anchors.titleModeTitle')}
                data-testid="anchors-title-mode-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="multiWindowOnly">{t('anchors.titleModeMulti')}</SelectItem>
                <SelectItem value="always">{t('anchors.titleModeAlways')}</SelectItem>
                <SelectItem value="never">{t('anchors.titleModeNever')}</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title={t('anchors.rightClickTitle')}
          description={t('anchors.rightClickDesc')}
          icon={<MousePointerClick className="h-4 w-4" />}
          control={
            <Select
              value={anchors.rightClickAction}
              onValueChange={(value) =>
                updateAnchors({ rightClickAction: value as AnchorMouseAction })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label={t('anchors.rightClickTitle')}
                data-testid="anchors-right-click-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="menu">{t('anchors.actionMenu')}</SelectItem>
                <SelectItem value="minimize">{t('anchors.actionMinimize')}</SelectItem>
                <SelectItem value="close">{t('anchors.actionClose')}</SelectItem>
                <SelectItem value="none">{t('anchors.actionNone')}</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title={t('anchors.middleClickTitle')}
          description={t('anchors.middleClickDesc')}
          icon={<MousePointer2 className="h-4 w-4" />}
          control={
            <Select
              value={anchors.middleClickAction}
              onValueChange={(value) =>
                updateAnchors({ middleClickAction: value as AnchorMouseAction })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label={t('anchors.middleClickTitle')}
                data-testid="anchors-middle-click-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="close">{t('anchors.actionClose')}</SelectItem>
                <SelectItem value="minimize">{t('anchors.actionMinimize')}</SelectItem>
                <SelectItem value="menu">{t('anchors.actionMenu')}</SelectItem>
                <SelectItem value="none">{t('anchors.actionNone')}</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title={t('anchors.autoMoveTitle')}
          description={t('anchors.autoMoveDesc')}
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.autoMoveAvoidContent}
              aria-label={t('anchors.autoMoveTitle')}
              data-testid="anchors-auto-move"
              onCheckedChange={(autoMoveAvoidContent) =>
                updateAnchors({ autoMoveAvoidContent })
              }
            />
          }
        />
      </SettingSection>
    </div>
  );
}
