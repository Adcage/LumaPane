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
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useConfigStore } from '@/stores/useConfigStore';

export function PipCropPage() {
  const pip = useConfigStore((s) => s.config.pip);
  const updatePip = useConfigStore((s) => s.updatePip);

  return (
    <div data-testid="page-pip-crop" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          画中画与裁剪
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          管理 DWM 零拷贝画中画（PiP）保活策略、悬停放大倍率、穿透交互放大镜及智能避让行为。
        </p>
      </header>

      <SettingSection
        title="画中画保活与悬停缩放"
        subtitle="基于原生 DwmRegisterThumbnail 零拷贝实时合成，兼顾流畅帧率与桌面整洁"
        icon={<PictureInPicture2 className="h-4 w-4" />}
      >
        <SettingCard
          title="进入画中画时隐藏原窗口"
          description="采用非 SW_HIDE 保活隐身机制维持后台硬件渲染活跃，同时消除原窗口在桌面与 Alt+Tab 中的视觉干扰。"
          icon={<EyeOff className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.hideOriginalWindow}
              aria-label="进入画中画时隐藏原窗口"
              data-testid="pip-hide-original"
              onCheckedChange={(hideOriginalWindow) => updatePip({ hideOriginalWindow })}
            />
          }
        />

        <SettingCard
          title="非交互态悬停临时放大倍率"
          description="在只读观察态下将鼠标悬停于画中画小窗时临时放大查看细节，移开即恢复原尺寸（1.00×–2.50×）。"
          icon={<ZoomIn className="h-4 w-4" />}
          badge={<Badge variant="secondary">{pip.hoverZoomScale.toFixed(2)}×</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={1.0}
                max={2.5}
                step={0.05}
                value={[pip.hoverZoomScale]}
                aria-label="非交互态悬停临时放大倍率"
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

      <SettingSection
        title="穿透交互（Interact）、局部放大镜与避让"
        subtitle="在画中画内直接点击、滚轮、划词与阅读小字，无需来回切回原窗口"
        icon={<ScanEye className="h-4 w-4" />}
      >
        <SettingCard
          title="启用光标跟随高清放大镜"
          description="穿透交互阅读密集文档或代码时，在光标旁悬浮实时局部放大视窗以清晰定位细小控件。"
          icon={<Search className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.magnifierEnabled}
              aria-label="启用光标跟随高清放大镜"
              data-testid="pip-magnifier-enabled"
              onCheckedChange={(magnifierEnabled) => updatePip({ magnifierEnabled })}
            />
          }
        />

        <SettingCard
          title="放大镜视窗尺寸"
          description="设置光标跟随放大镜浮层的直径大小（120–360 px）。"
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
                aria-label="放大镜视窗尺寸"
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
          title="放大镜倍率"
          description="控制高清局部放大镜的画面缩放倍率（1.50×–4.00×）。"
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
                aria-label="放大镜倍率"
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
          title="智能拖拽区分划词与移窗"
          description="在穿透交互态下自动识别文本编辑区与普通背景：文本处拖拽执行划词选择，非文本处拖拽平稳移动小窗。"
          icon={<Hand className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.smartDragEnabled}
              aria-label="智能拖拽区分划词与移窗"
              data-testid="pip-smart-drag"
              onCheckedChange={(smartDragEnabled) => updatePip({ smartDragEnabled })}
            />
          }
        />

        <SettingCard
          title="自动避让屏幕文字与图片"
          description="检测到当前工作区焦点输入或正文阅读区域被小窗遮挡时，自动平滑滑移至空白边缘角落。"
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.autoMoveAvoidContent}
              aria-label="自动避让屏幕文字与图片"
              data-testid="pip-auto-move"
              onCheckedChange={(autoMoveAvoidContent) => updatePip({ autoMoveAvoidContent })}
            />
          }
        />
      </SettingSection>
    </div>
  );
}
