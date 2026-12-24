import * as React from 'react';
import {
  AlertTriangle,
  Droplets,
  Eye,
  Frame,
  Maximize2,
  MousePointerClick,
  Pin,
  SlidersHorizontal,
  SquareRoundCorner,
  Timer,
} from 'lucide-react';

import { ColorSwatchPicker } from '@/components/business/ColorSwatchPicker';
import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import type { SettingsNavKey } from '@/components/business/SettingsSidebar';
import { StickyPreviewStage } from '@/components/business/StickyPreviewStage';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n } from '@/lib/i18n';
import { OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT } from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const COARSE_STEP_OPTIONS = [5, 10, 15, 20, 25] as const;
const FINE_STEP_OPTIONS = [1, 2, 3, 5] as const;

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

export interface TopmostOpacityPageProps {
  requestedTab?: string;
  onNavigateSection?: (key: SettingsNavKey, tab?: string) => void;
}

export function TopmostOpacityPage({
  requestedTab,
  onNavigateSection,
}: TopmostOpacityPageProps) {
  const { t } = useI18n();
  const topmost = useConfigStore((s) => s.config.topmost);
  const opacity = useConfigStore((s) => s.config.opacity);
  const updateTopmost = useConfigStore((s) => s.updateTopmost);
  const updateOpacity = useConfigStore((s) => s.updateOpacity);

  const [activeTab, setActiveTab] = React.useState<'border' | 'opacity'>(() =>
    requestedTab === 'opacity' ? 'opacity' : 'border',
  );
  const [previewOpacity, setPreviewOpacity] = React.useState(opacity.defaultOpacityPercent);
  const [hoveringOpacityWin, setHoveringOpacityWin] = React.useState(false);

  React.useEffect(() => {
    if (requestedTab === 'border' || requestedTab === 'opacity') {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);

  React.useEffect(() => {
    setPreviewOpacity(opacity.defaultOpacityPercent);
  }, [opacity.defaultOpacityPercent]);

  const borderOpacityPercent = Math.round(topmost.borderOpacity * 100);
  const previewBorderColor = topmost.borderEnabled
    ? hexToRgba(topmost.borderColor, topmost.borderOpacity)
    : 'transparent';

  const effectivePreviewOpacity =
    hoveringOpacityWin && opacity.restoreOnMouseHover ? OPACITY_MAX_PERCENT : previewOpacity;
  const showLowOpacityWarning =
    opacity.defaultOpacityPercent < 15 || previewOpacity < 15;

  const stepPreview = (delta: number) => {
    setPreviewOpacity((curr) =>
      Math.max(OPACITY_MIN_PERCENT, Math.min(OPACITY_MAX_PERCENT, curr + delta)),
    );
  };

  return (
    <div data-testid="page-topmost-opacity" className="space-y-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
            {t('topmost.title')}
          </h2>
          <p className="text-sm text-[var(--text-secondary)]">{t('topmost.subtitle')}</p>
        </div>
        {onNavigateSection && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="topmost-jump-hotkeys"
            onClick={() => onNavigateSection('hotkeys-macros', 'topmost')}
          >
            {t('common.configureHotkeys')}
          </Button>
        )}
      </header>

      <Tabs
        value={activeTab}
        onValueChange={(next) => {
          if (next === 'border' || next === 'opacity') {
            setActiveTab(next);
          }
        }}
      >
        <TabsList>
          <TabsTrigger value="border" data-testid="tab-topmost-border">
            {t('topmost.tabBorder')}
          </TabsTrigger>
          <TabsTrigger value="opacity" data-testid="tab-topmost-opacity">
            <span>{t('topmost.tabOpacity')}</span>
            <Badge variant="secondary" className="ml-1.5 px-1.5 py-0 text-[10px]">
              {opacity.defaultOpacityPercent}%
            </Badge>
          </TabsTrigger>
        </TabsList>

        <TabsContent value="border" className="space-y-4">
          <StickyPreviewStage
            title={t('topmost.previewTitle')}
            testId="topmost-border-sticky-preview"
            badge={
              <Badge variant={topmost.borderEnabled ? 'default' : 'secondary'}>
                {topmost.borderEnabled
                  ? `${topmost.borderWidth}px · ${borderOpacityPercent}%`
                  : t('topmost.borderDisabled')}
              </Badge>
            }
          >
            <div className="flex flex-col items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-canvas)] p-5">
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
                <div className="space-y-1.5 px-4 py-3.5 text-xs text-[var(--text-secondary)]">
                  <div className="h-2.5 w-3/4 rounded-full bg-[var(--surface-control)]" />
                  <div className="h-2.5 w-1/2 rounded-full bg-[var(--surface-control)]" />
                </div>
              </div>
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('topmost.secBorderTitle')}
            subtitle={t('topmost.secBorderSub')}
            icon={<Pin className="h-4 w-4" />}
          >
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
        </TabsContent>

        <TabsContent value="opacity" className="space-y-4">
          <StickyPreviewStage
            title={t('topmost.opacityPreviewTitle')}
            testId="opacity-live-preview"
            badge={
              <Badge variant={previewOpacity < 15 ? 'warning' : 'default'}>
                {effectivePreviewOpacity}%
              </Badge>
            }
          >
            <div className="space-y-2.5">
              <div
                className="relative flex min-h-[132px] items-center justify-center overflow-hidden rounded-[var(--radius-control)] border border-[var(--border-strong)] p-4"
                style={{
                  backgroundImage:
                    'linear-gradient(135deg, rgba(56,189,248,0.16), rgba(168,85,247,0.16)), repeating-conic-gradient(rgba(148,163,184,0.16) 0% 25%, transparent 0% 50%)',
                  backgroundSize: '100% 100%, 20px 20px',
                }}
              >
                <div className="pointer-events-none absolute inset-3 font-mono text-[11px] leading-relaxed text-[var(--text-secondary)]">
                  <div>{t('topmost.opacityPreviewBgCode')}</div>
                  <div className="mt-1 opacity-80">
                    const bundle = registry.captureWindowState(hwnd);
                  </div>
                  <div className="opacity-80">
                    registry.applyBundle(nextHwnd, bundle);
                  </div>
                </div>
                <div
                  data-testid="opacity-preview-foreground"
                  onMouseEnter={() => setHoveringOpacityWin(true)}
                  onMouseLeave={() => setHoveringOpacityWin(false)}
                  style={{
                    opacity: effectivePreviewOpacity / 100,
                    transitionDuration: `${opacity.hoverFadeDurationMs}ms`,
                  }}
                  className="relative z-10 w-full max-w-sm overflow-hidden rounded-[var(--radius-control)] border border-[var(--accent-primary)] bg-[var(--surface-elevated)] shadow-[var(--shadow-popover)] transition-opacity"
                >
                  <div className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-mica)] px-3 py-1.5 text-[11px] font-medium">
                    <span>{t('topmost.opacityPreviewFgTitle')}</span>
                    <span>{effectivePreviewOpacity}%</span>
                  </div>
                  <div className="px-3 py-2.5 text-xs text-[var(--text-primary)]">
                    {t('topmost.opacityPreviewFgBody')}
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => stepPreview(-opacity.coarseStepPercent)}
                  >
                    {t('topmost.simCoarseDown', { step: opacity.coarseStepPercent })}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => stepPreview(-opacity.fineStepPercent)}
                  >
                    {t('topmost.simFineDown', { step: opacity.fineStepPercent })}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => stepPreview(opacity.fineStepPercent)}
                  >
                    {t('topmost.simFineUp', { step: opacity.fineStepPercent })}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={() => stepPreview(opacity.coarseStepPercent)}
                  >
                    {t('topmost.simCoarseUp', { step: opacity.coarseStepPercent })}
                  </Button>
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={() => setPreviewOpacity(OPACITY_MIN_PERCENT)}
                  >
                    {t('topmost.simTryMin')}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="default"
                    onClick={() => setPreviewOpacity(OPACITY_MAX_PERCENT)}
                  >
                    {t('topmost.simReset100')}
                  </Button>
                </div>
              </div>

              <p className="text-[11px] text-[var(--text-muted)]">
                {opacity.restoreOnMouseHover
                  ? t('topmost.opacityPreviewHoverOn')
                  : t('topmost.opacityPreviewHoverOff')}
              </p>

              {showLowOpacityWarning && (
                <div
                  data-testid="low-opacity-warning"
                  className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--status-warning)]/40 bg-[var(--status-warning-subtle)] px-3 py-2 text-xs text-[var(--status-warning)]"
                >
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>{t('topmost.lowOpacityWarning')}</span>
                </div>
              )}
            </div>
          </StickyPreviewStage>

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
                <div className="w-48 space-y-1">
                  <Slider
                    min={OPACITY_MIN_PERCENT}
                    max={OPACITY_MAX_PERCENT}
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
                  <div className="flex justify-between text-[10px] text-[var(--text-muted)]">
                    <span>{t('topmost.opacityScaleLow')}</span>
                    <span>{t('topmost.opacityScaleFull')}</span>
                  </div>
                </div>
              }
            />

            <SettingCard
              title={t('topmost.stepsCardTitle')}
              description={t('topmost.stepsCardDesc')}
              icon={<SlidersHorizontal className="h-4 w-4" />}
            >
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="flex items-center justify-between gap-3 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <div className="text-xs font-medium text-[var(--text-primary)]">
                      {t('topmost.coarseStepTitle')}
                    </div>
                    <p className="text-[11px] text-[var(--text-muted)]">
                      {t('topmost.coarseStepDesc')}
                    </p>
                  </div>
                  <Select
                    value={String(opacity.coarseStepPercent)}
                    onValueChange={(val) => updateOpacity({ coarseStepPercent: Number(val) })}
                  >
                    <SelectTrigger
                      className="w-32 shrink-0"
                      aria-label={t('topmost.coarseStepTitle')}
                      data-testid="opacity-coarse-step-select"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {COARSE_STEP_OPTIONS.map((step) => (
                        <SelectItem key={step} value={String(step)}>
                          {t('topmost.stepOptionLabel', { percent: step })}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                <div className="flex items-center justify-between gap-3 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] px-3 py-2.5">
                  <div className="min-w-0 space-y-0.5">
                    <div className="text-xs font-medium text-[var(--text-primary)]">
                      {t('topmost.fineStepTitle')}
                    </div>
                    <p className="text-[11px] text-[var(--text-muted)]">
                      {t('topmost.fineStepDesc')}
                    </p>
                  </div>
                  <Select
                    value={String(opacity.fineStepPercent)}
                    onValueChange={(val) => updateOpacity({ fineStepPercent: Number(val) })}
                  >
                    <SelectTrigger
                      className="w-32 shrink-0"
                      aria-label={t('topmost.fineStepTitle')}
                      data-testid="opacity-fine-step-select"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {FINE_STEP_OPTIONS.map((step) => (
                        <SelectItem key={step} value={String(step)}>
                          {t('topmost.stepOptionLabel', { percent: step })}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
              </div>
            </SettingCard>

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
        </TabsContent>
      </Tabs>
    </div>
  );
}
