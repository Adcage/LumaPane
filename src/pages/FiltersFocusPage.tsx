import * as React from 'react';
import {
  BookOpen,
  CheckCircle2,
  ChevronDown,
  CircleDot,
  Cpu,
  Crosshair,
  Eye,
  Focus,
  Image as ImageIcon,
  Layers,
  Moon,
  Palette,
  SlidersHorizontal,
  Sparkles,
  SunMedium,
  XCircle,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { StickyPreviewStage } from '@/components/business/StickyPreviewStage';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n, type I18nKey } from '@/lib/i18n';
import {
  ACRYLIC_BLUR_RADIUS_MAX_PX,
  ACRYLIC_BLUR_RADIUS_MIN_PX,
  ACRYLIC_OPACITY_MAX_PERCENT,
  ACRYLIC_OPACITY_MIN_PERCENT,
  DIMMER_LEVEL_MAX,
  DIMMER_LEVEL_MIN,
  EINK_CONTRAST_MAX,
  EINK_CONTRAST_MIN,
  PAPER_DIM_WHITE_MAX,
  PAPER_DIM_WHITE_MIN,
  PAPER_SOFT_CONTRAST_MAX,
  PAPER_SOFT_CONTRAST_MIN,
  PAPER_WARMTH_MAX,
  PAPER_WARMTH_MIN,
  SPOTLIGHT_BAND_HEIGHT_MAX_PX,
  SPOTLIGHT_BAND_HEIGHT_MIN_PX,
  SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
  SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
  SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
  SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
  SPOTLIGHT_FEATHER_MAX_PX,
  SPOTLIGHT_FEATHER_MIN_PX,
  type AcrylicTone,
  type PaperPreset,
  type SpotlightScope,
  type SpotlightShape,
  type WindowShaderEffects,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const PAPER_PRESET_OPTIONS: ReadonlyArray<{
  value: PaperPreset;
  titleKey: I18nKey;
  descKey: I18nKey;
}> = [
  {
    value: 'kindle',
    titleKey: 'filters.paperPresetKindleTitle',
    descKey: 'filters.paperPresetKindleDesc',
  },
  {
    value: 'sage',
    titleKey: 'filters.paperPresetSageTitle',
    descKey: 'filters.paperPresetSageDesc',
  },
  {
    value: 'amber',
    titleKey: 'filters.paperPresetAmberTitle',
    descKey: 'filters.paperPresetAmberDesc',
  },
];

const ACRYLIC_TONE_OPTIONS: ReadonlyArray<{
  value: AcrylicTone;
  titleKey: I18nKey;
  descKey: I18nKey;
}> = [
  {
    value: 'frostedLight',
    titleKey: 'filters.acrylicToneFrostedLightTitle',
    descKey: 'filters.acrylicToneFrostedLightDesc',
  },
  {
    value: 'liquidGlass',
    titleKey: 'filters.acrylicToneLiquidGlassTitle',
    descKey: 'filters.acrylicToneLiquidGlassDesc',
  },
  {
    value: 'auroraBlue',
    titleKey: 'filters.acrylicToneAuroraBlueTitle',
    descKey: 'filters.acrylicToneAuroraBlueDesc',
  },
  {
    value: 'frostedDark',
    titleKey: 'filters.acrylicToneFrostedDarkTitle',
    descKey: 'filters.acrylicToneFrostedDarkDesc',
  },
  {
    value: 'warmAmber',
    titleKey: 'filters.acrylicToneWarmAmberTitle',
    descKey: 'filters.acrylicToneWarmAmberDesc',
  },
];

const SPOTLIGHT_SCOPE_OPTIONS: ReadonlyArray<{
  value: SpotlightScope;
  titleKey: I18nKey;
  descKey: I18nKey;
}> = [
  {
    value: 'window',
    titleKey: 'spotlight.scopeWindowTitle',
    descKey: 'spotlight.scopeWindowDesc',
  },
  {
    value: 'desktop',
    titleKey: 'spotlight.scopeDesktopTitle',
    descKey: 'spotlight.scopeDesktopDesc',
  },
];

const SPOTLIGHT_SHAPE_OPTIONS: ReadonlyArray<{
  value: SpotlightShape;
  titleKey: I18nKey;
  descKey: I18nKey;
}> = [
  {
    value: 'circle',
    titleKey: 'spotlight.shapeCircleTitle',
    descKey: 'spotlight.shapeCircleDesc',
  },
  {
    value: 'readingRuler',
    titleKey: 'spotlight.shapeReadingRulerTitle',
    descKey: 'spotlight.shapeReadingRulerDesc',
  },
  {
    value: 'windowCutout',
    titleKey: 'spotlight.shapeWindowCutoutTitle',
    descKey: 'spotlight.shapeWindowCutoutDesc',
  },
  {
    value: 'autoDimInactive',
    titleKey: 'spotlight.shapeAutoDimInactiveTitle',
    descKey: 'spotlight.shapeAutoDimInactiveDesc',
  },
];

export interface FiltersFocusPageProps {
  requestedTab?: string;
}

export function FiltersFocusPage({ requestedTab }: FiltersFocusPageProps) {
  const { t } = useI18n();
  const filters = useConfigStore((s) => s.config.filters);
  const spotlight = useConfigStore((s) => s.config.spotlight);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const updateFilters = useConfigStore((s) => s.updateFilters);
  const updateSpotlight = useConfigStore((s) => s.updateSpotlight);

  const [activeTab, setActiveTab] = React.useState<'color' | 'acrylic' | 'spotlight'>(() =>
    requestedTab === 'acrylic' || requestedTab === 'spotlight' ? requestedTab : 'color',
  );
  const [spotCursor, setSpotCursor] = React.useState<{ x: number; y: number }>({ x: 180, y: 76 });
  const [spotActiveWin, setSpotActiveWin] = React.useState<0 | 1>(0);

  React.useEffect(() => {
    if (requestedTab === 'color' || requestedTab === 'acrylic' || requestedTab === 'spotlight') {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);

  const gpu = runtimeStatus?.gpu ?? null;
  const activeOverlays = runtimeStatus?.filterOverlayCount ?? 0;
  const hwHealthy = gpu ? gpu.d3d11Supported && gpu.wgcSupported : true;

  const toggleQuickShader = (key: keyof WindowShaderEffects, checked: boolean) => {
    updateFilters({
      quickShaderPreset: {
        ...filters.quickShaderPreset,
        [key]: checked,
      },
    });
  };

  const activeColorCount = [
    filters.quickShaderPreset.smartDark,
    filters.quickShaderPreset.paperTint,
    filters.quickShaderPreset.monochrome,
    filters.quickShaderPreset.dimmer,
  ].filter(Boolean).length;

  // Compute live CSS approximation for color filter preview
  const docFilterParts: string[] = [];
  let docBg = '#ffffff';
  let docText = '#111827';
  if (filters.quickShaderPreset.smartDark) {
    docBg = '#1a1d24';
    docText = '#e5e7eb';
  }
  if (filters.quickShaderPreset.paperTint) {
    const presetBg =
      filters.paperPreset === 'kindle'
        ? '#f6efe0'
        : filters.paperPreset === 'sage'
          ? '#e7f1e6'
          : '#f2dfc2';
    if (!filters.quickShaderPreset.smartDark) {
      docBg = presetBg;
    }
    docFilterParts.push(`sepia(${((filters.paperWarmth * 0.45) / 100).toFixed(2)})`);
    docFilterParts.push(`brightness(${(1 - (filters.paperDimWhite * 0.35) / 100).toFixed(2)})`);
    docFilterParts.push(
      `contrast(${(1 - (filters.paperSoftContrast * 0.35) / 100).toFixed(2)})`,
    );
  }
  if (filters.quickShaderPreset.monochrome) {
    docFilterParts.push('grayscale(1)');
    docFilterParts.push(`contrast(${(filters.einkContrast / 100).toFixed(2)})`);
  }
  if (filters.quickShaderPreset.dimmer) {
    docFilterParts.push(`brightness(${(1 - (filters.dimmerLevel * 0.65) / 100).toFixed(2)})`);
  }
  const photoInvertFilter =
    filters.quickShaderPreset.smartDark && !filters.darkSmartPreserveImages
      ? 'invert(0.88) hue-rotate(180deg)'
      : undefined;

  // Acrylic preview palette
  const acrylicOpacityFactor = filters.acrylicOpacityPercent / 100;
  const isLiquidGlass = filters.acrylicTone === 'liquidGlass';
  const acrylicSurface =
    filters.acrylicTone === 'frostedLight'
      ? { bg: `rgba(255,255,255,${(acrylicOpacityFactor * 0.78).toFixed(2)})`, fg: '#111827' }
      : filters.acrylicTone === 'liquidGlass'
        ? { bg: `rgba(244,250,255,${(acrylicOpacityFactor * 0.34).toFixed(2)})`, fg: '#ffffff' }
        : filters.acrylicTone === 'auroraBlue'
          ? { bg: `rgba(186,230,253,${(acrylicOpacityFactor * 0.52).toFixed(2)})`, fg: '#0c4a6e' }
          : filters.acrylicTone === 'warmAmber'
            ? { bg: `rgba(254,243,199,${(acrylicOpacityFactor * 0.56).toFixed(2)})`, fg: '#451a03' }
            : { bg: `rgba(24,24,30,${(acrylicOpacityFactor * 0.8).toFixed(2)})`, fg: '#f8fafc' };

  // Spotlight preview mask
  const dimAlpha = (spotlight.dimOpacityPercent / 100).toFixed(2);
  const scaledRadius = Math.round(32 + ((spotlight.circleRadiusPx - 60) / 260) * 62);
  const scaledFeather = Math.round(6 + ((spotlight.featherPx - 8) / 132) * 44);
  const scaledBand = Math.round(28 + ((spotlight.bandHeightPx - 50) / 190) * 64);

  let spotlightMaskBg: string | undefined;
  if (spotlight.defaultShape === 'circle') {
    spotlightMaskBg = `radial-gradient(circle at ${spotCursor.x}px ${spotCursor.y}px, transparent ${scaledRadius}px, rgba(0,0,0,${dimAlpha}) ${scaledRadius + scaledFeather}px)`;
  } else if (spotlight.defaultShape === 'readingRuler') {
    const half = scaledBand / 2;
    const topFade = Math.max(0, spotCursor.y - half - scaledFeather * 0.5);
    const topClear = Math.max(0, spotCursor.y - half);
    const botClear = spotCursor.y + half;
    const botFade = spotCursor.y + half + scaledFeather * 0.5;
    spotlightMaskBg = `linear-gradient(to bottom, rgba(0,0,0,${dimAlpha}) 0px, rgba(0,0,0,${dimAlpha}) ${topFade}px, transparent ${topClear}px, transparent ${botClear}px, rgba(0,0,0,${dimAlpha}) ${botFade}px, rgba(0,0,0,${dimAlpha}) 100%)`;
  }

  return (
    <div data-testid="page-filters-focus" className="space-y-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
            {t('filters.title')}
          </h2>
          <p className="text-sm text-[var(--text-secondary)]">{t('filters.subtitle')}</p>
        </div>

        {/* Compact GPU Hardware Acceleration Popover Badge (no longer occupies top prime screen area) */}
        <Popover>
          <PopoverTrigger asChild>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="gpu-diagnostic-trigger"
              className={cn(
                'gap-1.5 text-xs',
                hwHealthy
                  ? 'border-[var(--status-success)]/45 bg-[var(--status-success-subtle)] text-[var(--status-success)]'
                  : 'border-[var(--status-warning)]/45 bg-[var(--status-warning-subtle)] text-[var(--status-warning)]',
              )}
            >
              {hwHealthy ? (
                <CheckCircle2 className="h-3.5 w-3.5" aria-hidden="true" />
              ) : (
                <XCircle className="h-3.5 w-3.5" aria-hidden="true" />
              )}
              <span>{hwHealthy ? t('filters.hwReadyBadge') : t('filters.hwIssueBadge')}</span>
              <ChevronDown className="h-3 w-3 opacity-80" aria-hidden="true" />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            data-testid="gpu-diagnostic-card"
            className="w-80 space-y-2.5 p-3.5"
          >
            <div className="flex items-center gap-2 text-xs font-semibold text-[var(--text-primary)]">
              <Cpu className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
              <span>{t('filters.hwDetailsTitle')}</span>
            </div>
            {gpu ? (
              <div className="space-y-2">
                <div className="text-xs font-medium text-[var(--text-primary)]">{gpu.name}</div>
                <div className="text-[11px] text-[var(--text-muted)]">
                  {t('filters.gpuVramSummary', {
                    mb: gpu.dedicatedVideoMemoryMb,
                    count: activeOverlays,
                  })}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <Badge variant={gpu.d3d11Supported ? 'success' : 'danger'}>
                    {gpu.d3d11Supported ? t('filters.d3dReady') : t('filters.d3dUnavailable')}
                  </Badge>
                  <Badge variant={gpu.wgcSupported ? 'success' : 'warning'}>
                    {gpu.wgcSupported ? t('filters.wgcReady') : t('filters.wgcUnavailable')}
                  </Badge>
                </div>
              </div>
            ) : (
              <p className="text-xs text-[var(--text-secondary)]">
                {t('filters.gpuNoAdapter', { count: activeOverlays })}
              </p>
            )}
          </PopoverContent>
        </Popover>
      </header>

      <Tabs
        value={activeTab}
        onValueChange={(next) => {
          if (next === 'color' || next === 'acrylic' || next === 'spotlight') {
            setActiveTab(next);
          }
        }}
      >
        <TabsList>
          <TabsTrigger value="color" data-testid="tab-filters-color">
            <span>{t('filters.tabColor')}</span>
            <Badge variant="secondary" className="ml-1.5 px-1.5 py-0 text-[10px]">
              {activeColorCount}
            </Badge>
          </TabsTrigger>
          <TabsTrigger value="acrylic" data-testid="tab-filters-acrylic">
            {t('filters.tabAcrylic')}
          </TabsTrigger>
          <TabsTrigger value="spotlight" data-testid="tab-filters-spotlight">
            {t('filters.tabSpotlight')}
          </TabsTrigger>
        </TabsList>

        {/* Tab 1: Eye-Care Color Filters */}
        <TabsContent value="color" className="space-y-4">
          <StickyPreviewStage
            title={t('filters.colorPreviewTitle')}
            testId="filters-color-preview"
            badge={
              <Badge variant={activeColorCount > 0 ? 'default' : 'secondary'}>
                {activeColorCount === 0
                  ? t('filters.colorPreviewOriginal')
                  : t('filters.colorPreviewActiveCount', { count: activeColorCount })}
              </Badge>
            }
          >
            <div
              style={{
                backgroundColor: docBg,
                color: docText,
                filter: docFilterParts.join(' ') || 'none',
              }}
              className="grid grid-cols-1 gap-3 rounded-[var(--radius-control)] border border-[var(--border-strong)] p-3.5 transition-all duration-150 sm:grid-cols-[1.35fr_1fr]"
            >
              <div className="space-y-1">
                <div className="text-xs font-bold">{t('filters.colorPreviewDocTitle')}</div>
                <p className="text-[11px] leading-relaxed opacity-85">
                  {t('filters.colorPreviewDocBody')}
                </p>
              </div>
              <div
                style={{
                  backgroundImage: 'linear-gradient(135deg, #0ea5e9, #10b981 52%, #f59e0b)',
                  filter: photoInvertFilter,
                }}
                className="flex min-h-[76px] flex-col justify-between rounded-md p-2.5 text-white transition-all duration-150"
              >
                <span className="text-[11px] font-semibold">
                  {t('filters.colorPreviewPhotoTitle')}
                </span>
                <span className="text-[10px] opacity-95">
                  {filters.quickShaderPreset.smartDark
                    ? filters.darkSmartPreserveImages
                      ? t('filters.colorPreviewPhotoProtected')
                      : t('filters.colorPreviewPhotoInverted')
                    : t('filters.colorPreviewPhotoNormal')}
                </span>
              </div>
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('filters.secShaderTitle')}
            subtitle={t('filters.secShaderSub')}
            icon={<Moon className="h-4 w-4" />}
          >
            {/* 1. Smart Dark */}
            <SettingCard
              title={t('filters.quickSmartDarkTitle')}
              description={t('filters.quickSmartDarkDesc')}
              icon={<Moon className="h-4 w-4" />}
              control={
                <Switch
                  checked={filters.quickShaderPreset.smartDark}
                  aria-label={t('filters.quickSmartDarkTitle')}
                  data-testid="filters-quick-smart-dark"
                  onCheckedChange={(checked) => toggleQuickShader('smartDark', checked)}
                />
              }
            >
              {filters.quickShaderPreset.smartDark && (
                <div className="space-y-3">
                  <div className="flex items-center justify-between gap-3">
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--text-primary)]">
                        <Eye className="h-3.5 w-3.5 text-[var(--accent-primary)]" aria-hidden="true" />
                        <span>{t('filters.darkAutoExemptTitle')}</span>
                      </div>
                      <p className="text-[11px] text-[var(--text-muted)]">
                        {t('filters.darkAutoExemptDesc')}
                      </p>
                    </div>
                    <Switch
                      checked={filters.darkAutoExemptNativeDark}
                      aria-label={t('filters.darkAutoExemptTitle')}
                      data-testid="filters-dark-auto-exempt"
                      onCheckedChange={(darkAutoExemptNativeDark) =>
                        updateFilters({ darkAutoExemptNativeDark })
                      }
                    />
                  </div>
                  <div className="flex items-center justify-between gap-3 border-t border-[var(--border-subtle)] pt-2.5">
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--text-primary)]">
                        <ImageIcon
                          className="h-3.5 w-3.5 text-[var(--accent-primary)]"
                          aria-hidden="true"
                        />
                        <span>{t('filters.darkPreserveTitle')}</span>
                      </div>
                      <p className="text-[11px] text-[var(--text-muted)]">
                        {t('filters.darkPreserveDesc')}
                      </p>
                    </div>
                    <Switch
                      checked={filters.darkSmartPreserveImages}
                      aria-label={t('filters.darkPreserveTitle')}
                      data-testid="filters-dark-preserve-images"
                      onCheckedChange={(darkSmartPreserveImages) =>
                        updateFilters({ darkSmartPreserveImages })
                      }
                    />
                  </div>
                </div>
              )}
            </SettingCard>

            {/* 2. Paper Reading */}
            <SettingCard
              title={t('filters.quickPaperTintTitle')}
              description={t('filters.quickPaperTintDesc')}
              icon={<BookOpen className="h-4 w-4" />}
              control={
                <Switch
                  checked={filters.quickShaderPreset.paperTint}
                  aria-label={t('filters.quickPaperTintTitle')}
                  data-testid="filters-quick-paper-tint"
                  onCheckedChange={(checked) => toggleQuickShader('paperTint', checked)}
                />
              }
            >
              {filters.quickShaderPreset.paperTint && (
                <div className="space-y-3.5">
                  <div
                    className="grid grid-cols-1 gap-2 sm:grid-cols-3"
                    role="radiogroup"
                    aria-label={t('filters.paperPresetTitle')}
                  >
                    {PAPER_PRESET_OPTIONS.map((opt) => {
                      const selected = filters.paperPreset === opt.value;
                      return (
                        <button
                          key={opt.value}
                          type="button"
                          role="radio"
                          aria-checked={selected}
                          data-testid={`filters-paper-preset-${opt.value}`}
                          onClick={() => updateFilters({ paperPreset: opt.value })}
                          className={cn(
                            'flex cursor-pointer flex-col gap-1 rounded-[var(--radius-control)] border p-2.5 text-left transition-colors',
                            selected
                              ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                              : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)]',
                          )}
                        >
                          <span className="text-xs font-medium text-[var(--text-primary)]">
                            {t(opt.titleKey)}
                          </span>
                          <span className="text-[11px] text-[var(--text-secondary)]">
                            {t(opt.descKey)}
                          </span>
                        </button>
                      );
                    })}
                  </div>

                  <div className="space-y-2.5">
                    <div className="flex items-center justify-between gap-4">
                      <span className="text-xs text-[var(--text-secondary)]">
                        {t('filters.paperWarmthTitle')}{' '}
                        <Badge variant="secondary" className="ml-1">
                          {filters.paperWarmth}%
                        </Badge>
                      </span>
                      <div className="w-44">
                        <Slider
                          min={PAPER_WARMTH_MIN}
                          max={PAPER_WARMTH_MAX}
                          step={1}
                          value={[filters.paperWarmth]}
                          aria-label={t('filters.paperWarmthTitle')}
                          data-testid="filters-paper-warmth-slider"
                          onValueChange={([paperWarmth]) => {
                            if (typeof paperWarmth === 'number') updateFilters({ paperWarmth });
                          }}
                        />
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-4">
                      <span className="text-xs text-[var(--text-secondary)]">
                        {t('filters.paperDimWhiteTitle')}{' '}
                        <Badge variant="secondary" className="ml-1">
                          {filters.paperDimWhite}%
                        </Badge>
                      </span>
                      <div className="w-44">
                        <Slider
                          min={PAPER_DIM_WHITE_MIN}
                          max={PAPER_DIM_WHITE_MAX}
                          step={1}
                          value={[filters.paperDimWhite]}
                          aria-label={t('filters.paperDimWhiteTitle')}
                          data-testid="filters-paper-dim-white-slider"
                          onValueChange={([paperDimWhite]) => {
                            if (typeof paperDimWhite === 'number') updateFilters({ paperDimWhite });
                          }}
                        />
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-4">
                      <span className="text-xs text-[var(--text-secondary)]">
                        {t('filters.paperSoftContrastTitle')}{' '}
                        <Badge variant="secondary" className="ml-1">
                          {filters.paperSoftContrast}%
                        </Badge>
                      </span>
                      <div className="w-44">
                        <Slider
                          min={PAPER_SOFT_CONTRAST_MIN}
                          max={PAPER_SOFT_CONTRAST_MAX}
                          step={1}
                          value={[filters.paperSoftContrast]}
                          aria-label={t('filters.paperSoftContrastTitle')}
                          data-testid="filters-paper-soft-contrast-slider"
                          onValueChange={([paperSoftContrast]) => {
                            if (typeof paperSoftContrast === 'number')
                              updateFilters({ paperSoftContrast });
                          }}
                        />
                      </div>
                    </div>
                  </div>
                </div>
              )}
            </SettingCard>

            {/* 3. Monochrome E-Ink */}
            <SettingCard
              title={t('filters.quickMonochromeTitle')}
              description={t('filters.quickMonochromeDesc')}
              icon={<Layers className="h-4 w-4" />}
              control={
                <Switch
                  checked={filters.quickShaderPreset.monochrome}
                  aria-label={t('filters.quickMonochromeTitle')}
                  data-testid="filters-quick-monochrome"
                  onCheckedChange={(checked) => toggleQuickShader('monochrome', checked)}
                />
              }
            >
              {filters.quickShaderPreset.monochrome && (
                <div className="flex items-center justify-between gap-4">
                  <span className="text-xs text-[var(--text-secondary)]">
                    {t('filters.einkContrastTitle')}{' '}
                    <Badge variant="secondary" className="ml-1">
                      {filters.einkContrast}%
                    </Badge>
                  </span>
                  <div className="w-44">
                    <Slider
                      min={EINK_CONTRAST_MIN}
                      max={EINK_CONTRAST_MAX}
                      step={1}
                      value={[filters.einkContrast]}
                      aria-label={t('filters.einkContrastTitle')}
                      data-testid="filters-eink-contrast-slider"
                      onValueChange={([einkContrast]) => {
                        if (typeof einkContrast === 'number') updateFilters({ einkContrast });
                      }}
                    />
                  </div>
                </div>
              )}
            </SettingCard>

            {/* 4. Dimmer */}
            <SettingCard
              title={t('filters.quickDimmerTitle')}
              description={t('filters.quickDimmerDesc')}
              icon={<SunMedium className="h-4 w-4" />}
              control={
                <Switch
                  checked={filters.quickShaderPreset.dimmer}
                  aria-label={t('filters.quickDimmerTitle')}
                  data-testid="filters-quick-dimmer"
                  onCheckedChange={(checked) => toggleQuickShader('dimmer', checked)}
                />
              }
            >
              {filters.quickShaderPreset.dimmer && (
                <div className="flex items-center justify-between gap-4">
                  <span className="text-xs text-[var(--text-secondary)]">
                    {t('filters.dimmerLevelTitle')}{' '}
                    <Badge variant="secondary" className="ml-1">
                      {filters.dimmerLevel}%
                    </Badge>
                  </span>
                  <div className="w-44">
                    <Slider
                      min={DIMMER_LEVEL_MIN}
                      max={DIMMER_LEVEL_MAX}
                      step={1}
                      value={[filters.dimmerLevel]}
                      aria-label={t('filters.dimmerLevelTitle')}
                      data-testid="filters-dimmer-level-slider"
                      onValueChange={([dimmerLevel]) => {
                        if (typeof dimmerLevel === 'number') updateFilters({ dimmerLevel });
                      }}
                    />
                  </div>
                </div>
              )}
            </SettingCard>
          </SettingSection>
        </TabsContent>

        {/* Tab 2: Frosted Acrylic Background */}
        <TabsContent value="acrylic" className="space-y-4">
          <StickyPreviewStage
            title={t('filters.acrylicPreviewTitle')}
            testId="filters-acrylic-preview"
            badge={
              <div className="flex items-center gap-1.5">
                <Badge variant="secondary">{filters.acrylicBlurRadius} px</Badge>
                <Badge variant="default">{filters.acrylicOpacityPercent}%</Badge>
              </div>
            }
          >
            <div className="space-y-2.5">
              <div
                style={{
                  backgroundImage:
                    'radial-gradient(circle at 20% 30%, #38bdf8 0%, transparent 45%), radial-gradient(circle at 80% 70%, #a855f7 0%, transparent 48%), radial-gradient(circle at 55% 25%, #f59e0b 0%, transparent 40%)',
                  backgroundColor: '#0f172a',
                }}
                className="flex h-36 items-center justify-center rounded-[var(--radius-control)] border border-[var(--border-strong)] p-4"
              >
                <div
                  style={{
                    backgroundColor: acrylicSurface.bg,
                    color: acrylicSurface.fg,
                    backdropFilter: isLiquidGlass
                      ? `blur(${Math.round(filters.acrylicBlurRadius * 0.75)}px) saturate(175%) brightness(1.06)`
                      : `blur(${filters.acrylicBlurRadius}px) saturate(140%)`,
                    backgroundImage: isLiquidGlass
                      ? 'linear-gradient(135deg, rgba(255,255,255,0.34) 0%, rgba(165,232,255,0.08) 38%, rgba(255,255,255,0.02) 60%, rgba(255,196,225,0.16) 100%)'
                      : undefined,
                    boxShadow: isLiquidGlass
                      ? 'inset 1.5px 1.5px 0 rgba(255,255,255,0.88), inset -1.5px -1.5px 0 rgba(255,255,255,0.62), inset 0 0 12px rgba(186,238,255,0.28), 0 10px 28px rgba(15,23,42,0.35)'
                      : undefined,
                    borderColor: isLiquidGlass ? 'rgba(255,255,255,0.62)' : undefined,
                  }}
                  className={cn(
                    'flex h-24 w-4/5 max-w-md flex-col justify-between border p-3 shadow-lg transition-all duration-150',
                    isLiquidGlass ? 'rounded-2xl' : 'rounded-lg border-white/30',
                  )}
                >
                  <span className="text-xs font-bold">{t('filters.acrylicPreviewWinTitle')}</span>
                  <span className="text-[11px] opacity-90">
                    {t('filters.acrylicPreviewWinBody')}
                  </span>
                </div>
              </div>
              <p className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] px-3 py-2 text-xs text-[var(--text-secondary)]">
                {t('filters.acrylicExclusiveNote')}
              </p>
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('filters.secAcrylicTitle')}
            subtitle={t('filters.secAcrylicSub')}
            icon={<Palette className="h-4 w-4" />}
          >
            <SettingCard
              title={t('filters.acrylicToneTitle')}
              description={t('filters.acrylicToneDesc')}
            >
              <div
                className="grid grid-cols-1 gap-2.5 sm:grid-cols-2"
                role="radiogroup"
                aria-label={t('filters.acrylicToneTitle')}
              >
                {ACRYLIC_TONE_OPTIONS.map((opt) => {
                  const selected = filters.acrylicTone === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      data-testid={`filters-acrylic-tone-${opt.value}`}
                      onClick={() => updateFilters({ acrylicTone: opt.value })}
                      className={cn(
                        'flex cursor-pointer flex-col gap-1 rounded-[var(--radius-control)] border p-3 text-left transition-colors',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)]',
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-sm font-medium text-[var(--text-primary)]">
                          {t(opt.titleKey)}
                        </span>
                        {selected && <Badge variant="default">{t('toolbar.selectedBadge')}</Badge>}
                      </div>
                      <p className="text-xs text-[var(--text-secondary)]">{t(opt.descKey)}</p>
                    </button>
                  );
                })}
              </div>
            </SettingCard>

            <SettingCard
              title={t('filters.acrylicBlurRadiusTitle')}
              description={t('filters.acrylicBlurRadiusDesc')}
              icon={<Sparkles className="h-4 w-4" />}
              badge={<Badge variant="secondary">{filters.acrylicBlurRadius} px</Badge>}
              control={
                <div className="w-44">
                  <Slider
                    min={ACRYLIC_BLUR_RADIUS_MIN_PX}
                    max={ACRYLIC_BLUR_RADIUS_MAX_PX}
                    step={1}
                    value={[filters.acrylicBlurRadius]}
                    aria-label={t('filters.acrylicBlurRadiusTitle')}
                    data-testid="filters-acrylic-blur-slider"
                    onValueChange={([acrylicBlurRadius]) => {
                      if (typeof acrylicBlurRadius === 'number') {
                        updateFilters({ acrylicBlurRadius });
                      }
                    }}
                  />
                </div>
              }
            />

            <SettingCard
              title={t('filters.acrylicOpacityTitle')}
              description={t('filters.acrylicOpacityDesc')}
              icon={<SlidersHorizontal className="h-4 w-4" />}
              badge={<Badge variant="secondary">{filters.acrylicOpacityPercent}%</Badge>}
              control={
                <div className="w-44">
                  <Slider
                    min={ACRYLIC_OPACITY_MIN_PERCENT}
                    max={ACRYLIC_OPACITY_MAX_PERCENT}
                    step={1}
                    value={[filters.acrylicOpacityPercent]}
                    aria-label={t('filters.acrylicOpacityTitle')}
                    data-testid="filters-acrylic-opacity-slider"
                    onValueChange={([acrylicOpacityPercent]) => {
                      if (typeof acrylicOpacityPercent === 'number') {
                        updateFilters({ acrylicOpacityPercent });
                      }
                    }}
                  />
                </div>
              }
            />
          </SettingSection>
        </TabsContent>

        {/* Tab 3: Focus Spotlight */}
        <TabsContent value="spotlight" className="space-y-4">
          <StickyPreviewStage
            title={t('filters.spotlightPreviewTitle')}
            testId="filters-spotlight-preview"
            badge={
              <Badge variant="default">
                {t('filters.spotlightScopeBadge', {
                  scope:
                    spotlight.defaultScope === 'window'
                      ? t('spotlight.scopeWindowTitle')
                      : t('spotlight.scopeDesktopTitle'),
                })}
              </Badge>
            }
          >
            <div
              onMouseMove={(e) => {
                const rect = e.currentTarget.getBoundingClientRect();
                setSpotCursor({ x: e.clientX - rect.left, y: e.clientY - rect.top });
              }}
              className="relative h-40 cursor-crosshair overflow-hidden rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-canvas)] p-3.5 select-none"
            >
              <div className="grid h-full grid-cols-2 gap-3">
                <div
                  onClick={() => setSpotActiveWin(0)}
                  style={{
                    opacity:
                      spotlight.defaultShape === 'autoDimInactive' && spotActiveWin !== 0
                        ? Math.max(0.2, 1 - spotlight.dimOpacityPercent / 115)
                        : 1,
                  }}
                  className={cn(
                    'flex cursor-pointer flex-col justify-between rounded-md border bg-[var(--surface-card)] p-2.5 transition-opacity',
                    spotlight.defaultShape === 'windowCutout' ||
                      (spotlight.defaultShape === 'autoDimInactive' && spotActiveWin === 0)
                      ? 'border-[var(--accent-primary)] ring-1 ring-[var(--accent-primary)]'
                      : 'border-[var(--border-subtle)]',
                  )}
                >
                  <span className="text-xs font-semibold text-[var(--text-primary)]">
                    {t('filters.spotlightPreviewWinA')}
                  </span>
                  <span className="text-[11px] text-[var(--text-secondary)]">
                    {t('filters.spotlightPreviewWinABody')}
                  </span>
                </div>

                <div
                  onClick={() => setSpotActiveWin(1)}
                  style={{
                    opacity:
                      spotlight.defaultShape === 'windowCutout' ||
                      (spotlight.defaultShape === 'autoDimInactive' && spotActiveWin !== 1)
                        ? Math.max(0.2, 1 - spotlight.dimOpacityPercent / 115)
                        : 1,
                  }}
                  className={cn(
                    'flex cursor-pointer flex-col justify-between rounded-md border bg-[var(--surface-card)] p-2.5 transition-opacity',
                    spotlight.defaultShape === 'autoDimInactive' && spotActiveWin === 1
                      ? 'border-[var(--accent-primary)] ring-1 ring-[var(--accent-primary)]'
                      : 'border-[var(--border-subtle)]',
                  )}
                >
                  <span className="text-xs font-semibold text-[var(--text-primary)]">
                    {t('filters.spotlightPreviewWinB')}
                  </span>
                  <span className="text-[11px] text-[var(--text-secondary)]">
                    {t('filters.spotlightPreviewWinBBody')}
                  </span>
                </div>
              </div>

              {spotlightMaskBg && (
                <div
                  aria-hidden="true"
                  style={{ background: spotlightMaskBg }}
                  className="pointer-events-none absolute inset-0"
                />
              )}

              {spotlight.defaultShape === 'circle' && spotlight.laserRingEnabled && (
                <div
                  aria-hidden="true"
                  style={{
                    width: `${scaledRadius * 2}px`,
                    height: `${scaledRadius * 2}px`,
                    left: `${spotCursor.x - scaledRadius}px`,
                    top: `${spotCursor.y - scaledRadius}px`,
                  }}
                  className="pointer-events-none absolute rounded-full border-2 border-[var(--accent-primary)] shadow-[0_0_12px_var(--accent-primary)]"
                />
              )}
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('spotlight.secTitle')}
            subtitle={t('spotlight.secSub')}
            icon={<Focus className="h-4 w-4" />}
          >
            <SettingCard title={t('spotlight.scopeTitle')} description={t('spotlight.scopeDesc')}>
              <div
                className="grid grid-cols-1 gap-2.5 sm:grid-cols-2"
                role="radiogroup"
                aria-label={t('spotlight.scopeTitle')}
              >
                {SPOTLIGHT_SCOPE_OPTIONS.map((opt) => {
                  const selected = spotlight.defaultScope === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      data-testid={`spotlight-scope-${opt.value}`}
                      onClick={() => updateSpotlight({ defaultScope: opt.value })}
                      className={cn(
                        'flex cursor-pointer flex-col gap-1 rounded-[var(--radius-control)] border p-3 text-left transition-colors',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)]',
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-sm font-medium text-[var(--text-primary)]">
                          {t(opt.titleKey)}
                        </span>
                        {selected && <Badge variant="default">{t('toolbar.selectedBadge')}</Badge>}
                      </div>
                      <p className="text-xs text-[var(--text-secondary)]">{t(opt.descKey)}</p>
                    </button>
                  );
                })}
              </div>
            </SettingCard>

            <SettingCard title={t('spotlight.shapeTitle')} description={t('spotlight.shapeDesc')}>
              <div
                className="grid grid-cols-1 gap-2.5 sm:grid-cols-2"
                role="radiogroup"
                aria-label={t('spotlight.shapeTitle')}
              >
                {SPOTLIGHT_SHAPE_OPTIONS.map((opt) => {
                  const selected = spotlight.defaultShape === opt.value;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      data-testid={`spotlight-shape-${opt.value}`}
                      onClick={() => updateSpotlight({ defaultShape: opt.value })}
                      className={cn(
                        'flex cursor-pointer flex-col gap-1 rounded-[var(--radius-control)] border p-3 text-left transition-colors',
                        selected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)]',
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-sm font-medium text-[var(--text-primary)]">
                          {t(opt.titleKey)}
                        </span>
                        {selected && <Badge variant="default">{t('toolbar.selectedBadge')}</Badge>}
                      </div>
                      <p className="text-xs text-[var(--text-secondary)]">{t(opt.descKey)}</p>
                    </button>
                  );
                })}
              </div>
            </SettingCard>

            <SettingCard
              title={t('spotlight.dimOpacityTitle')}
              description={t('spotlight.dimOpacityDesc')}
              icon={<Eye className="h-4 w-4" />}
              badge={<Badge variant="secondary">{spotlight.dimOpacityPercent}%</Badge>}
              control={
                <div className="w-44">
                  <Slider
                    min={SPOTLIGHT_DIM_OPACITY_MIN_PERCENT}
                    max={SPOTLIGHT_DIM_OPACITY_MAX_PERCENT}
                    step={1}
                    value={[spotlight.dimOpacityPercent]}
                    aria-label={t('spotlight.dimOpacityTitle')}
                    data-testid="spotlight-dim-opacity-slider"
                    onValueChange={([dimOpacityPercent]) => {
                      if (typeof dimOpacityPercent === 'number') {
                        updateSpotlight({ dimOpacityPercent });
                      }
                    }}
                  />
                </div>
              }
            />

            {spotlight.defaultShape === 'circle' && (
              <SettingCard
                title={t('spotlight.circleRadiusTitle')}
                description={t('spotlight.circleRadiusDesc')}
                icon={<CircleDot className="h-4 w-4" />}
                badge={<Badge variant="secondary">{spotlight.circleRadiusPx} px</Badge>}
                control={
                  <div className="w-44">
                    <Slider
                      min={SPOTLIGHT_CIRCLE_RADIUS_MIN_PX}
                      max={SPOTLIGHT_CIRCLE_RADIUS_MAX_PX}
                      step={2}
                      value={[spotlight.circleRadiusPx]}
                      aria-label={t('spotlight.circleRadiusTitle')}
                      data-testid="spotlight-circle-radius-slider"
                      onValueChange={([circleRadiusPx]) => {
                        if (typeof circleRadiusPx === 'number') {
                          updateSpotlight({ circleRadiusPx });
                        }
                      }}
                    />
                  </div>
                }
              />
            )}

            {spotlight.defaultShape === 'readingRuler' && (
              <SettingCard
                title={t('spotlight.bandHeightTitle')}
                description={t('spotlight.bandHeightDesc')}
                icon={<SlidersHorizontal className="h-4 w-4" />}
                badge={<Badge variant="secondary">{spotlight.bandHeightPx} px</Badge>}
                control={
                  <div className="w-44">
                    <Slider
                      min={SPOTLIGHT_BAND_HEIGHT_MIN_PX}
                      max={SPOTLIGHT_BAND_HEIGHT_MAX_PX}
                      step={2}
                      value={[spotlight.bandHeightPx]}
                      aria-label={t('spotlight.bandHeightTitle')}
                      data-testid="spotlight-band-height-slider"
                      onValueChange={([bandHeightPx]) => {
                        if (typeof bandHeightPx === 'number') {
                          updateSpotlight({ bandHeightPx });
                        }
                      }}
                    />
                  </div>
                }
              />
            )}

            {(spotlight.defaultShape === 'circle' ||
              spotlight.defaultShape === 'readingRuler') && (
              <>
                <SettingCard
                  title={t('spotlight.featherTitle')}
                  description={t('spotlight.featherDesc')}
                  icon={<Sparkles className="h-4 w-4" />}
                  badge={<Badge variant="secondary">{spotlight.featherPx} px</Badge>}
                  control={
                    <div className="w-44">
                      <Slider
                        min={SPOTLIGHT_FEATHER_MIN_PX}
                        max={SPOTLIGHT_FEATHER_MAX_PX}
                        step={2}
                        value={[spotlight.featherPx]}
                        aria-label={t('spotlight.featherTitle')}
                        data-testid="spotlight-feather-slider"
                        onValueChange={([featherPx]) => {
                          if (typeof featherPx === 'number') {
                            updateSpotlight({ featherPx });
                          }
                        }}
                      />
                    </div>
                  }
                />

                <SettingCard
                  title={t('spotlight.laserRingTitle')}
                  description={t('spotlight.laserRingDesc')}
                  icon={<Crosshair className="h-4 w-4" />}
                  control={
                    <Switch
                      checked={spotlight.laserRingEnabled}
                      aria-label={t('spotlight.laserRingTitle')}
                      data-testid="spotlight-laser-ring-switch"
                      onCheckedChange={(laserRingEnabled) =>
                        updateSpotlight({ laserRingEnabled })
                      }
                    />
                  }
                />
              </>
            )}

            <SettingCard
              title={t('spotlight.autoDimInactiveTitle')}
              description={t('spotlight.autoDimInactiveDesc')}
              icon={<Focus className="h-4 w-4" />}
              control={
                <Switch
                  checked={spotlight.autoDimInactiveEnabled}
                  aria-label={t('spotlight.autoDimInactiveTitle')}
                  data-testid="spotlight-auto-dim-inactive-switch"
                  onCheckedChange={(autoDimInactiveEnabled) =>
                    updateSpotlight({ autoDimInactiveEnabled })
                  }
                />
              }
            />
          </SettingSection>
        </TabsContent>
      </Tabs>
    </div>
  );
}
