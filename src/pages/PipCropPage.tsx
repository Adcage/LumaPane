import * as React from 'react';
import {
  EyeOff,
  Hand,
  Maximize,
  PictureInPicture2,
  ScanEye,
  Search,
  Sparkles,
  ZoomIn,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import type { SettingsNavKey } from '@/components/business/SettingsSidebar';
import { StickyPreviewStage } from '@/components/business/StickyPreviewStage';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n } from '@/lib/i18n';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

export interface PipCropPageProps {
  requestedTab?: string;
  onNavigateSection?: (key: SettingsNavKey, tab?: string) => void;
}

export function PipCropPage({ requestedTab, onNavigateSection }: PipCropPageProps) {
  const { t } = useI18n();
  const pip = useConfigStore((s) => s.config.pip);
  const updatePip = useConfigStore((s) => s.updatePip);

  const [activeTab, setActiveTab] = React.useState<'basic' | 'interact'>(() =>
    requestedTab === 'interact' ? 'interact' : 'basic',
  );
  const [hoveringPip, setHoveringPip] = React.useState(false);
  const [magCursor, setMagCursor] = React.useState<{ x: number; y: number } | null>(null);

  React.useEffect(() => {
    if (requestedTab === 'basic' || requestedTab === 'interact') {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);

  const previewScale = Math.min(1.45, Math.max(1.0, pip.hoverZoomScale));
  const lensDiameter = Math.round(52 + ((pip.magnifierSizePx - 120) / 240) * 44);

  return (
    <div data-testid="page-pip-crop" className="space-y-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
            {t('pip.title')}
          </h2>
          <p className="text-sm text-[var(--text-secondary)]">{t('pip.subtitle')}</p>
        </div>
        {onNavigateSection && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => onNavigateSection('hotkeys-macros', 'pip')}
          >
            {t('common.configureHotkeys')}
          </Button>
        )}
      </header>

      <Tabs
        value={activeTab}
        onValueChange={(next) => {
          if (next === 'basic' || next === 'interact') {
            setActiveTab(next);
          }
        }}
      >
        <TabsList>
          <TabsTrigger value="basic" data-testid="tab-pip-basic">
            {t('pip.tabBasic')}
          </TabsTrigger>
          <TabsTrigger value="interact" data-testid="tab-pip-interact">
            {t('pip.tabInteract')}
          </TabsTrigger>
        </TabsList>

        <TabsContent value="basic" className="space-y-4">
          <StickyPreviewStage
            title={t('pip.basicPreviewTitle')}
            testId="pip-basic-preview"
            badge={<Badge variant="default">{pip.hoverZoomScale.toFixed(2)}×</Badge>}
          >
            <div className="flex min-h-[126px] flex-wrap items-center justify-between gap-4 rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-canvas)] px-5 py-4">
              <div className="max-w-sm space-y-2">
                <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                  {t('pip.basicPreviewHint')}
                </p>
                <Badge variant={pip.hideOriginalWindow ? 'default' : 'secondary'}>
                  {pip.hideOriginalWindow
                    ? t('pip.basicPreviewOrigHidden')
                    : t('pip.basicPreviewOrigVisible')}
                </Badge>
              </div>

              <div
                onMouseEnter={() => setHoveringPip(true)}
                onMouseLeave={() => setHoveringPip(false)}
                style={{
                  transform: hoveringPip ? `scale(${previewScale})` : 'scale(1)',
                  transformOrigin: 'right center',
                }}
                className="flex h-20 w-36 cursor-pointer flex-col justify-between rounded-[var(--radius-control)] border border-[var(--accent-primary)] bg-[var(--accent-primary)] p-2.5 text-[var(--text-on-accent)] shadow-[var(--shadow-popover)] transition-transform duration-200"
              >
                <span className="text-[11px] font-semibold">{t('pip.basicPreviewWinTitle')}</span>
                <span className="text-[10px] opacity-90">
                  {t('pip.basicPreviewWinSub', { scale: pip.hoverZoomScale.toFixed(2) })}
                </span>
              </div>
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('pip.secCoreTitle')}
            subtitle={t('pip.secCoreSub')}
            icon={<PictureInPicture2 className="h-4 w-4" />}
          >
            <SettingCard
              title={t('pip.hideOriginalTitle')}
              description={t('pip.hideOriginalDesc')}
              icon={<EyeOff className="h-4 w-4" />}
              control={
                <Switch
                  checked={pip.hideOriginalWindow}
                  aria-label={t('pip.hideOriginalTitle')}
                  data-testid="pip-hide-original"
                  onCheckedChange={(hideOriginalWindow) => updatePip({ hideOriginalWindow })}
                />
              }
            />

            <SettingCard
              title={t('pip.hoverZoomTitle')}
              description={t('pip.hoverZoomDesc')}
              icon={<ZoomIn className="h-4 w-4" />}
              badge={<Badge variant="secondary">{pip.hoverZoomScale.toFixed(2)}×</Badge>}
              control={
                <div className="w-44">
                  <Slider
                    min={1.0}
                    max={2.5}
                    step={0.05}
                    value={[pip.hoverZoomScale]}
                    aria-label={t('pip.hoverZoomTitle')}
                    data-testid="pip-hover-zoom-slider"
                    onValueChange={([hoverZoomScale]) => {
                      if (typeof hoverZoomScale === 'number') {
                        updatePip({ hoverZoomScale: Math.round(hoverZoomScale * 100) / 100 });
                      }
                    }}
                  />
                </div>
              }
            />
          </SettingSection>
        </TabsContent>

        <TabsContent value="interact" className="space-y-4">
          <StickyPreviewStage
            title={t('pip.interactPreviewTitle')}
            testId="pip-interact-preview"
            badge={
              <Badge variant={pip.magnifierEnabled ? 'default' : 'secondary'}>
                {pip.magnifierEnabled
                  ? `${pip.magnifierSizePx}px · ${pip.magnifierZoom.toFixed(2)}×`
                  : t('pip.interactPreviewMagOff')}
              </Badge>
            }
          >
            <div className="space-y-2">
              <div
                onMouseMove={(e) => {
                  const rect = e.currentTarget.getBoundingClientRect();
                  setMagCursor({ x: e.clientX - rect.left, y: e.clientY - rect.top });
                }}
                onMouseLeave={() => setMagCursor(null)}
                className="relative flex min-h-[118px] cursor-crosshair items-center justify-between overflow-hidden rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-canvas)] p-4 select-none"
              >
                <div className="space-y-1.5 text-[11px] text-[var(--text-secondary)]">
                  <div className="font-semibold text-[var(--text-primary)]">
                    {t('pip.interactPreviewText')}
                  </div>
                  <div className="font-mono text-[10px] opacity-85">
                    01 | [Click] Toggle item · [Drag Text] Select · [Drag Edge] Move
                  </div>
                  <div className="font-mono text-[10px] opacity-85">
                    02 | Zoom: {pip.magnifierZoom.toFixed(2)}× · Lens: {pip.magnifierSizePx}px
                  </div>
                </div>

                <div
                  className={cn(
                    'rounded-[var(--radius-control)] border border-[var(--accent-primary)] bg-[var(--accent-subtle)] px-2.5 py-1.5 text-[10px] font-medium text-[var(--accent-primary)] transition-transform duration-300',
                    pip.autoMoveAvoidContent && magCursor ? '-translate-y-4 translate-x-2' : '',
                  )}
                >
                  PiP
                </div>

                {pip.magnifierEnabled && magCursor && (
                  <div
                    aria-hidden="true"
                    style={{
                      width: `${lensDiameter}px`,
                      height: `${lensDiameter}px`,
                      left: `${magCursor.x - lensDiameter / 2}px`,
                      top: `${magCursor.y - lensDiameter / 2}px`,
                    }}
                    className="pointer-events-none absolute flex items-center justify-center rounded-full border-2 border-[var(--accent-primary)] bg-[var(--surface-elevated)]/90 text-[11px] font-bold text-[var(--accent-primary)] shadow-[var(--shadow-popover)]"
                  >
                    {pip.magnifierZoom.toFixed(1)}×
                  </div>
                )}
              </div>
              <p className="text-[11px] text-[var(--text-muted)]">
                {pip.autoMoveAvoidContent
                  ? t('pip.interactPreviewAvoidOn')
                  : t('pip.interactPreviewAvoidOff')}
              </p>
            </div>
          </StickyPreviewStage>

          <SettingSection
            title={t('pip.secInteractTitle')}
            subtitle={t('pip.secInteractSub')}
            icon={<ScanEye className="h-4 w-4" />}
          >
            <SettingCard
              title={t('pip.magnifierEnableTitle')}
              description={t('pip.magnifierEnableDesc')}
              icon={<Search className="h-4 w-4" />}
              control={
                <Switch
                  checked={pip.magnifierEnabled}
                  aria-label={t('pip.magnifierEnableTitle')}
                  data-testid="pip-magnifier-enabled"
                  onCheckedChange={(magnifierEnabled) => updatePip({ magnifierEnabled })}
                />
              }
            />

            <SettingCard
              title={t('pip.magnifierSizeTitle')}
              description={t('pip.magnifierSizeDesc')}
              icon={<Maximize className="h-4 w-4" />}
              badge={<Badge variant="secondary">{pip.magnifierSizePx} px</Badge>}
              disabled={!pip.magnifierEnabled}
              control={
                <div className="w-44">
                  <Slider
                    min={120}
                    max={360}
                    step={10}
                    disabled={!pip.magnifierEnabled}
                    value={[pip.magnifierSizePx]}
                    aria-label={t('pip.magnifierSizeTitle')}
                    data-testid="pip-magnifier-size-slider"
                    onValueChange={([magnifierSizePx]) => {
                      if (typeof magnifierSizePx === 'number') {
                        updatePip({ magnifierSizePx });
                      }
                    }}
                  />
                </div>
              }
            />

            <SettingCard
              title={t('pip.magnifierZoomTitle')}
              description={t('pip.magnifierZoomDesc')}
              icon={<ZoomIn className="h-4 w-4" />}
              badge={<Badge variant="secondary">{pip.magnifierZoom.toFixed(2)}×</Badge>}
              disabled={!pip.magnifierEnabled}
              control={
                <div className="w-44">
                  <Slider
                    min={1.5}
                    max={4.0}
                    step={0.25}
                    disabled={!pip.magnifierEnabled}
                    value={[pip.magnifierZoom]}
                    aria-label={t('pip.magnifierZoomTitle')}
                    data-testid="pip-magnifier-zoom-slider"
                    onValueChange={([magnifierZoom]) => {
                      if (typeof magnifierZoom === 'number') {
                        updatePip({ magnifierZoom: Math.round(magnifierZoom * 100) / 100 });
                      }
                    }}
                  />
                </div>
              }
            />

            <SettingCard
              title={t('pip.smartDragTitle')}
              description={t('pip.smartDragDesc')}
              icon={<Hand className="h-4 w-4" />}
              control={
                <Switch
                  checked={pip.smartDragEnabled}
                  aria-label={t('pip.smartDragTitle')}
                  data-testid="pip-smart-drag"
                  onCheckedChange={(smartDragEnabled) => updatePip({ smartDragEnabled })}
                />
              }
            />

            <SettingCard
              title={t('pip.autoMoveTitle')}
              description={t('pip.autoMoveDesc')}
              icon={<Sparkles className="h-4 w-4" />}
              control={
                <Switch
                  checked={pip.autoMoveAvoidContent}
                  aria-label={t('pip.autoMoveTitle')}
                  data-testid="pip-auto-move"
                  onCheckedChange={(autoMoveAvoidContent) => updatePip({ autoMoveAvoidContent })}
                />
              }
            />
          </SettingSection>
        </TabsContent>
      </Tabs>
    </div>
  );
}
