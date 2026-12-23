import * as React from 'react';
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from '@dnd-kit/core';
import {
  SortableContext,
  arrayMove,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import {
  Anchor,
  ArrowDown,
  ArrowUp,
  ChevronDown,
  Droplets,
  GripVertical,
  Minus,
  Moon,
  PictureInPicture2,
  Pin,
  Sparkles,
  Square,
  X,
} from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import type {
  ToolbarButtonId,
  ToolbarButtonItem,
  ToolbarTheme,
  ToolbarTriggerMode,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';

interface ToolbarButtonMeta {
  label: string;
  shortLabel: string;
  description: string;
  icon: React.ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;
}

const TOOLBAR_BUTTON_META: Record<ToolbarButtonId, ToolbarButtonMeta> = {
  pip: {
    label: '画中画 (PiP)',
    shortLabel: '画中画',
    description: '将窗口缩略图浮置于顶层或执行区域裁剪',
    icon: PictureInPicture2,
  },
  dark: {
    label: '智能暗黑',
    shortLabel: '暗黑',
    description: '为浅色旧版应用实时叠加智能反转护眼滤镜',
    icon: Moon,
  },
  topmost: {
    label: '窗口置顶',
    shortLabel: '置顶',
    description: '固定当前窗口在最前端并绘制外扩描边',
    icon: Pin,
  },
  anchor: {
    label: '悬浮锚点',
    shortLabel: '锚点',
    description: '在桌面侧边生成窗口快速切换与拖放唤醒气泡',
    icon: Anchor,
  },
  glass: {
    label: '毛玻璃滤镜',
    shortLabel: '毛玻璃',
    description: '对窗口启用实时 D3D11 高斯模糊透视效果',
    icon: Sparkles,
  },
  opacity: {
    label: '透明度与穿透',
    shortLabel: '透明度',
    description: '无级调节窗口不透明度与鼠标点击穿透状态',
    icon: Droplets,
  },
};

function capsuleThemeClasses(theme: ToolbarTheme): string {
  switch (theme) {
    case 'light':
      return 'bg-[var(--surface-toolbar-light)] text-[var(--text-toolbar-light)] border-[var(--border-strong)]';
    case 'accent':
      return 'bg-[var(--accent-primary)] text-[var(--text-on-accent)] border-transparent';
    case 'dark':
    default:
      return 'bg-[var(--surface-toolbar-dark)] text-[var(--text-toolbar-dark)] border-[var(--border-strong)]';
  }
}

interface SortableToolbarRowProps {
  item: ToolbarButtonItem;
  index: number;
  total: number;
  disabled: boolean;
  onToggleVisible: (id: ToolbarButtonId, visible: boolean) => void;
  onMove: (index: number, delta: -1 | 1) => void;
}

function SortableToolbarRow({
  item,
  index,
  total,
  disabled,
  onToggleVisible,
  onMove,
}: SortableToolbarRowProps) {
  const meta = TOOLBAR_BUTTON_META[item.id];
  const Icon = meta.icon;
  const {
    attributes,
    listeners,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: item.id, disabled });

  const style: React.CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition,
  };

  return (
    <div
      ref={setNodeRef}
      style={style}
      data-testid={`toolbar-item-${item.id}`}
      className={cn(
        'flex items-center justify-between gap-3 rounded-[var(--radius-control)] border px-3 py-2',
        'border-[var(--border-subtle)] bg-[var(--surface-card)] transition-colors duration-[var(--motion-fast)]',
        isDragging && 'z-10 border-[var(--accent-primary)] shadow-[var(--shadow-popover)]',
        !item.visible && 'opacity-65',
      )}
    >
      <div className="flex min-w-0 flex-1 items-center gap-2.5">
        <button
          type="button"
          disabled={disabled}
          data-testid={`toolbar-drag-${item.id}`}
          aria-label={`拖拽排序 ${meta.label}`}
          className={cn(
            'inline-flex h-7 w-7 shrink-0 cursor-grab items-center justify-center rounded-[var(--radius-control)]',
            'text-[var(--text-muted)] hover:bg-[var(--surface-control)] hover:text-[var(--text-primary)] active:cursor-grabbing',
            'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
            'disabled:cursor-not-allowed disabled:opacity-40',
          )}
          {...attributes}
          {...listeners}
        >
          <GripVertical className="h-4 w-4" aria-hidden="true" />
        </button>

        <span
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-control)] text-[var(--text-secondary)]"
          aria-hidden="true"
        >
          <Icon className="h-3.5 w-3.5" />
        </span>

        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium text-[var(--text-primary)]">
            {meta.label}
          </div>
          <div className="truncate text-xs text-[var(--text-muted)]">{meta.description}</div>
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        <Button
          variant="ghost"
          size="icon"
          disabled={disabled || index === 0}
          aria-label={`上移${meta.label}`}
          data-testid={`toolbar-move-up-${item.id}`}
          onClick={() => onMove(index, -1)}
        >
          <ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          disabled={disabled || index === total - 1}
          aria-label={`下移${meta.label}`}
          data-testid={`toolbar-move-down-${item.id}`}
          onClick={() => onMove(index, 1)}
        >
          <ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
        <Switch
          checked={item.visible}
          disabled={disabled}
          aria-label={`显示${meta.label}按钮`}
          data-testid={`toolbar-switch-${item.id}`}
          onCheckedChange={(checked) => onToggleVisible(item.id, checked)}
        />
      </div>
    </div>
  );
}

export interface ToolbarPreviewMockProps {
  triggerMode: ToolbarTriggerMode;
  theme: ToolbarTheme;
  buttons: ToolbarButtonItem[];
  onButtonsChange: (nextButtons: ToolbarButtonItem[]) => void;
  disabled?: boolean;
  className?: string;
  testId?: string;
}

export function ToolbarPreviewMock({
  triggerMode,
  theme,
  buttons,
  onButtonsChange,
  disabled = false,
  className,
  testId = 'toolbar-preview-mock',
}: ToolbarPreviewMockProps) {
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const visibleButtons = buttons.filter((item) => item.visible);

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) {
      return;
    }
    const oldIndex = buttons.findIndex((item) => item.id === active.id);
    const newIndex = buttons.findIndex((item) => item.id === over.id);
    if (oldIndex < 0 || newIndex < 0) {
      return;
    }
    onButtonsChange(arrayMove(buttons, oldIndex, newIndex));
  };

  const handleToggleVisible = (id: ToolbarButtonId, visible: boolean) => {
    onButtonsChange(
      buttons.map((item) => (item.id === id ? { ...item, visible } : item)),
    );
  };

  const handleMove = (index: number, delta: -1 | 1) => {
    const targetIndex = index + delta;
    if (targetIndex < 0 || targetIndex >= buttons.length) {
      return;
    }
    onButtonsChange(arrayMove(buttons, index, targetIndex));
  };

  return (
    <div data-testid={testId} className={cn('space-y-4', className)}>
      {/* Simulated Mini Desktop Window Preview */}
      <div
        data-testid={`${testId}-stage`}
        data-trigger-mode={triggerMode}
        data-theme={theme}
        className="overflow-hidden rounded-[var(--radius-card)] border border-[var(--border-strong)] bg-[var(--surface-canvas)] shadow-[var(--shadow-card)]"
      >
        {/* Simulated Win11 Titlebar */}
        <div className="relative flex h-9 items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-mica)] px-3">
          <div className="flex items-center gap-2">
            <span className="h-2.5 w-2.5 rounded-full bg-[var(--accent-primary)]" aria-hidden="true" />
            <span className="text-xs font-medium text-[var(--text-secondary)]">
              LumaPane 预览窗口
            </span>
          </div>

          {triggerMode === 'centerArrow' && (
            <div
              data-testid={`${testId}-center-trigger`}
              className="pointer-events-none absolute top-0 left-1/2 -translate-x-1/2 rounded-b-md border border-t-0 border-[var(--accent-primary)] bg-[var(--accent-subtle)] px-2.5 py-0.5 text-[var(--accent-primary)]"
            >
              <ChevronDown className="h-3 w-3" aria-hidden="true" />
            </div>
          )}

          <div className="flex items-center gap-1 text-[var(--text-muted)]">
            <span
              data-testid={`${testId}-minimize-trigger`}
              className={cn(
                'inline-flex h-6 w-7 items-center justify-center rounded-[4px]',
                triggerMode === 'minimizeButton' &&
                  'bg-[var(--accent-subtle)] text-[var(--accent-primary)] ring-1 ring-[var(--accent-primary)]',
              )}
            >
              <Minus className="h-3 w-3" aria-hidden="true" />
            </span>
            <span className="inline-flex h-6 w-7 items-center justify-center rounded-[4px]">
              <Square className="h-2.5 w-2.5" aria-hidden="true" />
            </span>
            <span className="inline-flex h-6 w-7 items-center justify-center rounded-[4px]">
              <X className="h-3 w-3" aria-hidden="true" />
            </span>
          </div>
        </div>

        {/* Simulated Window Canvas with Floating Capsule */}
        <div className="relative flex min-h-[104px] flex-col justify-between p-3">
          <div
            className={cn(
              'flex w-full',
              triggerMode === 'minimizeButton' ? 'justify-end' : 'justify-center',
            )}
          >
            <div
              data-testid={`${testId}-capsule`}
              className={cn(
                'inline-flex items-center gap-1 rounded-[var(--radius-pill)] border px-2 py-1 shadow-[var(--shadow-popover)] transition-all duration-[var(--motion-normal)]',
                capsuleThemeClasses(theme),
              )}
            >
              {visibleButtons.length === 0 ? (
                <span className="px-2 py-0.5 text-xs opacity-75">已隐藏全部按钮</span>
              ) : (
                visibleButtons.map((item) => {
                  const meta = TOOLBAR_BUTTON_META[item.id];
                  const Icon = meta.icon;
                  return (
                    <span
                      key={item.id}
                      title={meta.label}
                      data-testid={`${testId}-capsule-${item.id}`}
                      className="inline-flex h-7 items-center gap-1 rounded-full px-2 text-[11px] font-medium opacity-95"
                    >
                      <Icon className="h-3.5 w-3.5 shrink-0" aria-hidden />
                      <span className="hidden sm:inline">{meta.shortLabel}</span>
                    </span>
                  );
                })
              )}
            </div>
          </div>

          <div className="mt-3 flex items-center justify-between text-[11px] text-[var(--text-muted)]">
            <span>
              触发模式：
              {triggerMode === 'centerArrow' ? '顶边居中下拉感应' : '最小化按钮融合触发'}
            </span>
            <Badge variant="secondary" className="text-[10px]">
              已显示 {visibleButtons.length} / {buttons.length}
            </Badge>
          </div>
        </div>
      </div>

      {/* Drag-and-Drop Sortable Button List */}
      <div className="space-y-1.5">
        <div className="flex items-center justify-between px-0.5">
          <span className="text-xs font-medium text-[var(--text-secondary)]">
            拖拽手柄或点击上下箭头调整悬浮栏按钮顺序与显隐
          </span>
        </div>
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragEnd={handleDragEnd}
        >
          <SortableContext
            items={buttons.map((item) => item.id)}
            strategy={verticalListSortingStrategy}
          >
            <div className="space-y-1.5">
              {buttons.map((item, index) => (
                <SortableToolbarRow
                  key={item.id}
                  item={item}
                  index={index}
                  total={buttons.length}
                  disabled={disabled}
                  onToggleVisible={handleToggleVisible}
                  onMove={handleMove}
                />
              ))}
            </div>
          </SortableContext>
        </DndContext>
      </div>
    </div>
  );
}
