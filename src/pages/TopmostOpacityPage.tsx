import {
  Droplets,
  Eye,
  Frame,
  Maximize2,
  MousePointerClick,
  Pin,
  SquareRoundCorner,
  Timer,
} from 'lucide-react';

import { ColorSwatchPicker } from '@/components/business/ColorSwatchPicker';
import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useI18n } from '@/lib/i18n';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace('#', '');
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    return 'var(--accent-primary)';
  }
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

export function TopmostOpacityPage() {
  const { t } = useI18n();
  const topmost = useConfigStore((s) => s.config.topmost);
  const opacity = useConfigStore((s) => s.config.opacity);
  const updateTopmost = useConfigStore((s) => s.updateTopmost);
  const updateOpacity = useConfigStore((s) => s.updateOpacity);

  const borderOpacityPercent = Math.round(topmost.borderOpacity * 100);
  const previewBorderColor = topmost.borderEnabled
    ? hexToRgba(topmost.borderColor, topmost.borderOpacity)
    : 'transparent';

  return (
    <div data-testid="page-topmost-opacity" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('topmost.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('topmost.subtitle')}</p>
      </header>

      <SettingSection
        title={t('topmost.secBorderTitle')}
        subtitle={t('topmost.secBorderSub')}
        icon={<Pin className="h-4 w-4" />}
      >
        {/* Live Topmost Border Preview Card */}
        <div className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]">
          <div className="flex flex-col items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-canvas)] p-6">
            <div
              data-testid="topmost-border-preview"
              data-border-enabled={topmost.borderEnabled ? 'true' : 'false'}
              data-rounded={topmost.adaptRoundedCorners ? 'true' : 'false'}
              className={cn(
                'w-full max-w-sm overflow-hidden bg-[var(--surface-elevated)] shadow-[var(--shadow-popover)] transition-all duration-[var(--motion-fast)]',
                topmost.adaptRoundedCorners ? 'rounded-xl' : 'rounded-none',
              )}
              style={{
                borderStyle: 'solid',
                borderWidth: topmost.borderEnabled ? `${topmost.borderWidth}px` : '1px',
                borderColor: topmost.borderEnabled
                  ? previewBorderColor
                  : 'var(--border-subtle)',
                boxShadow: topmost.borderEnabled
                  ? `0 0 0 1px ${previewBorderColor}`
                  : undefined,
              }}
            >
              <div className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-mica)] px-3 py-2">
                <div className="flex items-center gap-2">
                  <Pin className="h-3.5 w-3.5 text-[var(--accent-primary)]" aria-hidden="true" />
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    {t('topmost.previewTitle')}
                  </span>
                </div>
                <Badge variant={topmost.borderEnabled ? 'default' : 'secondary'}>
                  {topmost.borderEnabled
                    ? `${topmost.borderWidth}px · ${borderOpacityPercent}%`
                    : t('topmost.borderDisabled')}
                </Badge>
              </div>
              <div className="space-y-1.5 px-4 py-4 text-xs text-[var(--text-secondary)]">
                <div className="h-2.5 w-3/4 rounded-full bg-[var(--surface-control)]" />
                <div className="h-2.5 w-1/2 rounded-full bg-[var(--surface-control)]" />
              </div>
            </div>
          </div>
        </div>

        <SettingCard
          title={t('topmost.enableBorderTitle')}
          description={t('topmost.enableBorderDesc')}
          icon={<Frame className="h-4 w-4" />}
          control={
            <Switch
              checked={topmost.borderEnabled}
              aria-label={t('topmost.enableBorderTitle')}
              data-testid="topmost-border-enabled"
              onCheckedChange={(borderEnabled) => updateTopmost({ borderEnabled })}
            />
          }
        />

        <SettingCard
          title={t('topmost.borderColorTitle')}
          description={t('topmost.borderColorDesc')}
          disabled={!topmost.borderEnabled}
        >
          <ColorSwatchPicker
            value={topmost.borderColor}
            disabled={!topmost.borderEnabled}
            onChange={(borderColor) => updateTopmost({ borderColor })}
            testId="topmost-border-color"
          />
        </SettingCard>

        <SettingCard
          title={t('topmost.borderWidthTitle')}
          description={t('topmost.borderWidthDesc')}
          badge={<Badge variant="secondary">{topmost.borderWidth} px</Badge>}
          disabled={!topmost.borderEnabled}
          control={
            <div className="w-44">
              <Slider
                min={1}
                max={8}
                step={1}
                disabled={!topmost.borderEnabled}
                value={[topmost.borderWidth]}
                aria-label={t('topmost.borderWidthTitle')}
                data-testid="topmost-border-width-slider"
                onValueChange={([borderWidth]) => {
                  if (typeof borderWidth === 'number') {
                    updateTopmost({ borderWidth });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title={t('topmost.borderOpacityTitle')}
          description={t('topmost.borderOpacityDesc')}
          badge={<Badge variant="secondary">{borderOpacityPercent}%</Badge>}
          disabled={!topmost.borderEnabled}
          control={
            <div className="w-44">
              <Slider
                min={0.1}
                max={1.0}
                step={0.05}
                disabled={!topmost.borderEnabled}
                value={[topmost.borderOpacity]}
                aria-label={t('topmost.borderOpacityTitle')}
                data-testid="topmost-border-opacity-slider"
                onValueChange={([borderOpacity]) => {
                  if (typeof borderOpacity === 'number') {
                    updateTopmost({
                      borderOpacity: Math.round(borderOpacity * 100) / 100,
                    });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title={t('topmost.adaptCornersTitle')}
          description={t('topmost.adaptCornersDesc')}
          icon={<SquareRoundCorner className="h-4 w-4" />}
          disabled={!topmost.borderEnabled}
          control={
            <Switch
              checked={topmost.adaptRoundedCorners}
              disabled={!topmost.borderEnabled}
              aria-label={t('topmost.adaptCornersTitle')}
              data-testid="topmost-adapt-corners"
              onCheckedChange={(adaptRoundedCorners) =>
                updateTopmost({ adaptRoundedCorners })
              }
            />
          }
        />

        <SettingCard
          title={t('topmost.pauseMaximizedTitle')}
          description={t('topmost.pauseMaximizedDesc')}
          icon={<Maximize2 className="h-4 w-4" />}
          control={
            <Switch
              checked={topmost.pauseWhenMaximized}
              aria-label={t('topmost.pauseMaximizedTitle')}
              data-testid="topmost-pause-maximized"
              onCheckedChange={(pauseWhenMaximized) =>
                updateTopmost({ pauseWhenMaximized })
              }
            />
          }
        />
      </SettingSection>

      <SettingSection
        title={t('topmost.secOpacityTitle')}
        subtitle={t('topmost.secOpacitySub')}
        icon={<Droplets className="h-4 w-4" />}
      >
        <SettingCard
          title={t('topmost.defaultOpacityTitle')}
          description={t('topmost.defaultOpacityDesc')}
          icon={<Eye className="h-4 w-4" />}
          badge={<Badge variant="secondary">{opacity.defaultOpacityPercent}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={10}
                max={100}
                step={1}
                value={[opacity.defaultOpacityPercent]}
                aria-label={t('topmost.defaultOpacityTitle')}
                data-testid="opacity-default-slider"
                onValueChange={([defaultOpacityPercent]) => {
                  if (typeof defaultOpacityPercent === 'number') {
                    updateOpacity({ defaultOpacityPercent });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title={t('topmost.restoreHoverTitle')}
          description={t('topmost.restoreHoverDesc')}
          icon={<MousePointerClick className="h-4 w-4" />}
          control={
            <Switch
              checked={opacity.restoreOnMouseHover}
              aria-label={t('topmost.restoreHoverTitle')}
              data-testid="opacity-restore-on-hover"
              onCheckedChange={(restoreOnMouseHover) =>
                updateOpacity({ restoreOnMouseHover })
              }
            />
          }
        />

        <SettingCard
          title={t('topmost.fadeDurationTitle')}
          description={t('topmost.fadeDurationDesc')}
          icon={<Timer className="h-4 w-4" />}
          badge={<Badge variant="secondary">{opacity.hoverFadeDurationMs} ms</Badge>}
          disabled={!opacity.restoreOnMouseHover}
          control={
            <div className="w-44">
              <Slider
                min={50}
                max={600}
                step={10}
                disabled={!opacity.restoreOnMouseHover}
                value={[opacity.hoverFadeDurationMs]}
                aria-label={t('topmost.fadeDurationTitle')}
                data-testid="opacity-fade-duration-slider"
                onValueChange={([hoverFadeDurationMs]) => {
                  if (typeof hoverFadeDurationMs === 'number') {
                    updateOpacity({ hoverFadeDurationMs });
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
