import * as React from 'react';
import { AlertTriangle, Keyboard, Play, Zap } from 'lucide-react';

import { HotkeyRecorder } from '@/components/business/HotkeyRecorder';
import { SettingSection } from '@/components/business/SettingSection';
import { Button } from '@/components/ui/button';
import {
  HOTKEY_ACTIONS,
  type BatchMacroAction,
  type HotkeyAction,
} from '@/lib/ipc';
import { useConfigStore } from '@/stores/useConfigStore';

interface SingleWindowHotkeyMeta {
  action: HotkeyAction;
  label: string;
  description: string;
}

const SINGLE_WINDOW_HOTKEYS: readonly SingleWindowHotkeyMeta[] = [
  {
    action: 'toggleTopmost',
    label: '切换窗口置顶',
    description: '将当前前台焦点窗口固定在所有窗口最前端，并同步渲染抗锯齿外扩描边。',
  },
  {
    action: 'toggleOpacity',
    label: '切换窗口半透明',
    description: '在 100% 不透明与设定的默认半透明比例之间一键切换当前窗口。',
  },
  {
    action: 'toggleClickThrough',
    label: '切换点击穿透',
    description: '开启或关闭当前窗口的鼠标点击穿透（WS_EX_TRANSPARENT），可隔窗操作底层应用。',
  },
  {
    action: 'togglePip',
    label: '切换画中画 (PiP)',
    description: '将当前窗口转为可缩放的零拷贝实时画中画浮窗，再次按下还原原窗。',
  },
  {
    action: 'togglePipInteract',
    label: '切换画中画穿透交互',
    description: '在画中画只读观察态与穿透交互态（点击/滚轮/键入/智能拖拽）之间切换。',
  },
  {
    action: 'startPipCrop',
    label: '启动画中画区域裁剪',
    description: '唤起全屏智能磁吸区块裁剪器，框选当前窗口的局部区域生成专属小窗。',
  },
  {
    action: 'toggleDark',
    label: '切换智能暗黑模式',
    description: '为当前浅色窗口实时叠加 D3D11 智能暗黑反转护眼滤镜。',
  },
  {
    action: 'toggleGlass',
    label: '切换毛玻璃滤镜',
    description: '为当前窗口启用三层语义分割实时毛玻璃透视效果。',
  },
  {
    action: 'toggleAnchor',
    label: '切换窗口悬浮锚点',
    description: '将当前窗口收起为桌面侧边悬浮锚点气泡，或立即取消锚点固定。',
  },
] as const;

interface BatchMacroMeta {
  slot: HotkeyAction;
  macroAction: BatchMacroAction;
  label: string;
  description: string;
}

const BATCH_MACRO_HOTKEYS: readonly BatchMacroMeta[] = [
  {
    slot: 'batchShrinkAll',
    macroAction: 'shrinkAll',
    label: '一键收缩全部窗口为画中画',
    description: '批量将当前桌面活跃工作窗口折叠为整齐排列的画中画缩略图。',
  },
  {
    slot: 'batchMinimizeAllPip',
    macroAction: 'minimizeAllPip',
    label: '一键最小化全部画中画',
    description: '临时折叠隐藏所有正在显示的画中画浮窗，保持任务态随时可唤回。',
  },
  {
    slot: 'batchExitAllPip',
    macroAction: 'exitAllPip',
    label: '一键退出全部画中画',
    description: '关闭所有画中画缩略图，并将所有被保活隐藏的原窗口安全还原至原位。',
  },
  {
    slot: 'batchUntopAll',
    macroAction: 'untopAll',
    label: '一键解除全部置顶',
    description: '瞬间清除桌面上所有由 LumaPane 锁定的窗口置顶状态与高亮边框。',
  },
  {
    slot: 'batchToggleAnchors',
    macroAction: 'toggleAnchors',
    label: '一键显隐全部悬浮锚点',
    description: '快速隐藏或重新显示当前桌面侧边栏的所有悬浮锚点气泡。',
  },
] as const;

export function HotkeysMacrosPage() {
  const hotkeys = useConfigStore((s) => s.config.hotkeys);
  const hotkeyStatuses = useConfigStore((s) => s.hotkeyStatuses);
  const updateHotkeys = useConfigStore((s) => s.updateHotkeys);
  const triggerBatchMacro = useConfigStore((s) => s.triggerBatchMacro);

  const [runningMacro, setRunningMacro] = React.useState<BatchMacroAction | null>(null);

  const conflictSummary = React.useMemo(() => {
    let internal = 0;
    let system = 0;
    let invalid = 0;

    for (const action of HOTKEY_ACTIONS) {
      const state = hotkeyStatuses[action];
      if (!state) continue;
      if (state.status === 'internalConflict') internal += 1;
      else if (state.status === 'systemConflict') system += 1;
      else if (state.status === 'invalid') invalid += 1;
    }

    return {
      total: internal + system + invalid,
      internal,
      system,
      invalid,
    };
  }, [hotkeyStatuses]);

  const handleTriggerMacro = async (macroAction: BatchMacroAction) => {
    setRunningMacro(macroAction);
    try {
      await triggerBatchMacro(macroAction);
    } finally {
      setRunningMacro((current) => (current === macroAction ? null : current));
    }
  };

  return (
    <div data-testid="page-hotkeys-macros" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          快捷键与批量宏
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          点击任意捕获框直接按下目标组合键即可录制，按 Esc 取消录制，支持一键清空解绑与冲突实时预警。
        </p>
      </header>

      {conflictSummary.total > 0 && (
        <div
          role="alert"
          data-testid="hotkeys-conflict-banner"
          className="flex items-start gap-3 rounded-[var(--radius-card)] border border-[var(--status-danger)] bg-[var(--status-danger-subtle)] px-4 py-3 text-sm text-[var(--status-danger)]"
        >
          <AlertTriangle className="mt-0.5 h-4.5 w-4.5 shrink-0" aria-hidden="true" />
          <div className="space-y-0.5">
            <div className="font-semibold">
              检测到 {conflictSummary.total} 项快捷键异常或冲突，请重新录制或清空冲突项
            </div>
            <p className="text-xs leading-relaxed opacity-90">
              {[
                conflictSummary.internal > 0
                  ? `内部重复绑定 ${conflictSummary.internal} 项`
                  : null,
                conflictSummary.system > 0
                  ? `已被系统或其他软件占用 ${conflictSummary.system} 项`
                  : null,
                conflictSummary.invalid > 0
                  ? `组合键格式无效 ${conflictSummary.invalid} 项`
                  : null,
              ]
                .filter(Boolean)
                .join(' · ')}
              。下方已用红色边框标出受影响动作。
            </p>
          </div>
        </div>
      )}

      <SettingSection
        title="当前焦点窗口快捷动作（9 项）"
        subtitle="无需移动鼠标触碰顶部悬浮条，全局热键直接驱动当前活动窗口"
        icon={<Keyboard className="h-4 w-4" />}
      >
        {SINGLE_WINDOW_HOTKEYS.map((item) => (
          <HotkeyRecorder
            key={item.action}
            action={item.action}
            label={item.label}
            description={item.description}
            value={hotkeys[item.action]}
            bindState={hotkeyStatuses[item.action]}
            testId={`hotkey-${item.action}`}
            onChange={(nextShortcut) => updateHotkeys({ [item.action]: nextShortcut })}
          />
        ))}
      </SettingSection>

      <SettingSection
        title="全桌面多窗口批量整理宏（5 项）"
        subtitle="支持一键清场或还原整屏受管窗口，亦可直接点击右侧按钮立即触发测试"
        icon={<Zap className="h-4 w-4" />}
      >
        {BATCH_MACRO_HOTKEYS.map((item) => (
          <div
            key={item.slot}
            className="flex flex-col gap-2 sm:flex-row sm:items-center"
          >
            <HotkeyRecorder
              action={item.slot}
              label={item.label}
              description={item.description}
              value={hotkeys[item.slot]}
              bindState={hotkeyStatuses[item.slot]}
              testId={`hotkey-${item.slot}`}
              className="flex-1"
              onChange={(nextShortcut) => updateHotkeys({ [item.slot]: nextShortcut })}
            />
            <Button
              variant="secondary"
              size="sm"
              disabled={runningMacro === item.macroAction}
              aria-label={`立即执行${item.label}`}
              data-testid={`macro-run-${item.macroAction}`}
              onClick={() => {
                void handleTriggerMacro(item.macroAction);
              }}
              className="shrink-0 sm:h-10 sm:px-3.5"
            >
              <Play className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{runningMacro === item.macroAction ? '执行中...' : '立即执行'}</span>
            </Button>
          </div>
        ))}
      </SettingSection>
    </div>
  );
}
