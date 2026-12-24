import * as React from 'react';
import {
  DndContext,
  KeyboardSensor,
  closestCenter,
  useSensor,
  useSensors,
  type Activators,
  type DragEndEvent,
  type SensorInstance,
  type SensorProps,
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
  Focus,
  GripVertical,
  Minus,
  Moon,
  PictureInPicture2,
  Pin,
  Square,
  X,
} from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Switch } from '@/components/ui/switch';
import { useI18n, type I18nKey } from '@/lib/i18n';
import type {
  ToolbarButtonId,
  ToolbarButtonItem,
  ToolbarTheme,
  ToolbarTriggerMode,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';

interface NonBlockingPointerSensorOptions {
  activationConstraint?: {
    distance?: number;
  };
}

/**
 * Custom pointer sensor for toolbar sorting that tears down listeners immediately on `pointerup`
 * without @dnd-kit's default 50ms capture-phase `document` click blocker, ensuring adjacent
 * switches (e.g. `toolbar-switch-spotlight`) respond on the very first click right after a drag.
 */
class NonBlockingPointerSensor implements SensorInstance {
  public autoScrollEnabled = true;

  private readonly props: SensorProps<NonBlockingPointerSensorOptions>;
  private readonly ownerDocument: Document;
  private readonly ownerWindow: Window;
  private readonly initialCoordinates: { x: number; y: number };
  private activated = false;

  public static activators: Activators<NonBlockingPointerSensorOptions> = [
    {
      eventName: 'onPointerDown',
      handler: (event: React.PointerEvent) => {
        if (!event.isPrimary || event.button !== 0) {
          return false;
        }
        return true;
      },
    },
  ];

  constructor(props: SensorProps<NonBlockingPointerSensorOptions>) {
    this.props = props;
    const target = props.event.target as Node | null;
    this.ownerDocument = target?.ownerDocument ?? document;
    this.ownerWindow = this.ownerDocument.defaultView ?? window;
    const pointerEvent = props.event as PointerEvent;
    this.initialCoordinates = {
      x: pointerEvent.clientX ?? 0,
      y: pointerEvent.clientY ?? 0,
    };

    this.ownerDocument.addEventListener('pointermove', this.handleMove, { passive: false });
    this.ownerDocument.addEventListener('pointerup', this.handleEnd);
    this.ownerDocument.addEventListener('pointercancel', this.handleCancel);
    this.ownerDocument.addEventListener('keydown', this.handleKeyDown);
    this.ownerWindow.addEventListener('resize', this.handleCancel);
    this.ownerWindow.addEventListener('visibilitychange', this.handleCancel);

    const minDistance = props.options.activationConstraint?.distance ?? 0;
    if (minDistance <= 0) {
      this.start();
    } else {
      props.onPending(
        props.active,
        { distance: minDistance },
        this.initialCoordinates,
        { x: 0, y: 0 },
      );
    }
  }

  private start() {
    if (this.activated) return;
    this.activated = true;
    this.ownerDocument.getSelection()?.removeAllRanges();
    this.props.onStart(this.initialCoordinates);
  }

  private detach() {
    this.ownerDocument.removeEventListener('pointermove', this.handleMove);
    this.ownerDocument.removeEventListener('pointerup', this.handleEnd);
    this.ownerDocument.removeEventListener('pointercancel', this.handleCancel);
    this.ownerDocument.removeEventListener('keydown', this.handleKeyDown);
    this.ownerWindow.removeEventListener('resize', this.handleCancel);
    this.ownerWindow.removeEventListener('visibilitychange', this.handleCancel);
  }

  private readonly handleMove = (event: PointerEvent) => {
    const coordinates = { x: event.clientX, y: event.clientY };
    if (!this.activated) {
      const dx = coordinates.x - this.initialCoordinates.x;
      const dy = coordinates.y - this.initialCoordinates.y;
      const minDistance = this.props.options.activationConstraint?.distance ?? 0;
      if (Math.hypot(dx, dy) >= minDistance) {
        this.start();
      } else {
        this.props.onPending(
          this.props.active,
          { distance: minDistance },
          this.initialCoordinates,
          { x: dx, y: dy },
        );
        return;
      }
    }
    if (event.cancelable) {
      event.preventDefault();
    }
    this.props.onMove(coordinates);
  };

  private readonly handleEnd = () => {
    this.detach();
    if (!this.activated) {
      this.props.onAbort(this.props.active);
    }
    this.props.onEnd();
  };

  private readonly handleCancel = () => {
    this.detach();
    if (!this.activated) {
      this.props.onAbort(this.props.active);
    }
    this.props.onCancel();
  };

  private readonly handleKeyDown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      this.handleCancel();
    }
  };
}

interface ToolbarButtonMeta {
  labelKey: I18nKey;
  shortLabelKey: I18nKey;
  descriptionKey: I18nKey;
  icon: React.ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;
}

const TOOLBAR_BUTTON_META: Record<ToolbarButtonId, ToolbarButtonMeta> = {
  pip: {
    labelKey: 'toolbarMock.btn.pip.label',
    shortLabelKey: 'toolbarMock.btn.pip.short',
    descriptionKey: 'toolbarMock.btn.pip.desc',
    icon: PictureInPicture2,
  },
  dark: {
    labelKey: 'toolbarMock.btn.dark.label',
    shortLabelKey: 'toolbarMock.btn.dark.short',
    descriptionKey: 'toolbarMock.btn.dark.desc',
    icon: Moon,
  },
  topmost: {
    labelKey: 'toolbarMock.btn.topmost.label',
    shortLabelKey: 'toolbarMock.btn.topmost.short',
    descriptionKey: 'toolbarMock.btn.topmost.desc',
    icon: Pin,
  },
  anchor: {
    labelKey: 'toolbarMock.btn.anchor.label',
    shortLabelKey: 'toolbarMock.btn.anchor.short',
    descriptionKey: 'toolbarMock.btn.anchor.desc',
    icon: Anchor,
  },
  spotlight: {
    labelKey: 'toolbarMock.btn.spotlight.label',
    shortLabelKey: 'toolbarMock.btn.spotlight.short',
    descriptionKey: 'toolbarMock.btn.spotlight.desc',
    icon: Focus,
  },
  opacity: {
    labelKey: 'toolbarMock.btn.opacity.label',
    shortLabelKey: 'toolbarMock.btn.opacity.short',
    descriptionKey: 'toolbarMock.btn.opacity.desc',
    icon: Droplets,
  },
};

function usePrefersDarkScheme(): boolean {
  const [prefersDark, setPrefersDark] = React.useState<boolean>(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return true;
    }
    return window.matchMedia('(prefers-color-scheme: dark)').matches;
  });

  React.useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
      return;
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (event: MediaQueryListEvent) => setPrefersDark(event.matches);
    setPrefersDark(mq.matches);
    if (typeof mq.addEventListener === 'function') {
      mq.addEventListener('change', onChange);
      return () => mq.removeEventListener('change', onChange);
    }
    return undefined;
  }, []);

  return prefersDark;
}

function resolveEffectiveTheme(
  theme: ToolbarTheme,
  prefersDark: boolean,
): Exclude<ToolbarTheme, 'system'> {
  if (theme === 'system') {
    return prefersDark ? 'dark' : 'light';
  }
  return theme;
}

function capsuleThemeClasses(theme: Exclude<ToolbarTheme, 'system'>): string {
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

function buildCuePreviewStyle(
  effectiveTheme: Exclude<ToolbarTheme, 'system'>,
  bgOpacityPercent: number,
  iconColor: string | null,
): React.CSSProperties {
  const ratio = Math.max(0, Math.min(100, bgOpacityPercent)) / 100;
  const bgRgb =
    effectiveTheme === 'light'
      ? '248, 250, 252'
      : effectiveTheme === 'accent'
        ? '29, 78, 216'
        : '24, 24, 27';
  const borderRgb =
    effectiveTheme === 'light'
      ? '203, 213, 225'
      : effectiveTheme === 'accent'
        ? '147, 197, 253'
        : '63, 63, 70';
  const fallbackFg =
    effectiveTheme === 'light' ? '#1E293B' : '#F4F4F5';

  return {
    backgroundColor: ratio === 0 ? 'transparent' : `rgba(${bgRgb}, ${(0.92 * ratio).toFixed(3)})`,
    borderColor: ratio === 0 ? 'transparent' : `rgba(${borderRgb}, ${(0.9 * ratio).toFixed(3)})`,
    color: iconColor ?? fallbackFg,
  };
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
  const { t } = useI18n();
  const meta = TOOLBAR_BUTTON_META[item.id];
  const label = t(meta.labelKey);
  const description = t(meta.descriptionKey);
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
    transform: transform ? CSS.Transform.toString(transform) : undefined,
    transition: transform && !isDragging ? transition : undefined,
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
          aria-label={t('toolbarMock.dragAria', { label })}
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
            {label}
          </div>
          <div className="truncate text-xs text-[var(--text-muted)]">{description}</div>
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        <Button
          variant="ghost"
          size="icon"
          disabled={disabled || index === 0}
          aria-label={t('toolbarMock.moveUpAria', { label })}
          data-testid={`toolbar-move-up-${item.id}`}
          onClick={() => onMove(index, -1)}
        >
          <ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          disabled={disabled || index === total - 1}
          aria-label={t('toolbarMock.moveDownAria', { label })}
          data-testid={`toolbar-move-down-${item.id}`}
          onClick={() => onMove(index, 1)}
        >
          <ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
        </Button>
        <Switch
          checked={item.visible}
          disabled={disabled}
          aria-label={t('toolbarMock.showSwitchAria', { label })}
          data-testid={`toolbar-switch-${item.id}`}
          onCheckedChange={(checked) => onToggleVisible(item.id, checked)}
        />
      </div>
    </div>
  );
}

export interface ToolbarPreviewStageProps {
  triggerMode: ToolbarTriggerMode;
  theme: ToolbarTheme;
  cueBgOpacity?: number;
  cueIconColor?: string | null;
  buttons: ToolbarButtonItem[];
  testId?: string;
  className?: string;
}

export function ToolbarPreviewStage({
  triggerMode,
  theme,
  cueBgOpacity = 88,
  cueIconColor = null,
  buttons,
  testId = 'toolbar-preview-mock',
  className,
}: ToolbarPreviewStageProps) {
  const { t } = useI18n();
  const prefersDark = usePrefersDarkScheme();
  const effectiveTheme = resolveEffectiveTheme(theme, prefersDark);
  const cuePreviewStyle = buildCuePreviewStyle(effectiveTheme, cueBgOpacity, cueIconColor);
  const visibleButtons = buttons.filter((item) => item.visible);

  return (
    <div
      data-testid={`${testId}-stage`}
      data-trigger-mode={triggerMode}
      data-theme={theme}
      data-effective-theme={effectiveTheme}
      data-cue-bg-opacity={cueBgOpacity}
      data-cue-icon-color={cueIconColor ?? 'auto'}
      className={cn(
        'overflow-hidden rounded-[var(--radius-card)] border border-[var(--border-strong)] bg-[var(--surface-canvas)] shadow-[var(--shadow-card)]',
        className,
      )}
    >
      {/* Simulated Win11 Titlebar */}
      <div className="relative flex h-9 items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-mica)] px-3">
        <div className="flex items-center gap-2">
          <span className="h-2.5 w-2.5 rounded-full bg-[var(--accent-primary)]" aria-hidden="true" />
          <span className="text-xs font-medium text-[var(--text-secondary)]">
            {t('toolbarMock.previewWindowTitle')}
          </span>
        </div>

        {triggerMode === 'topEdgeClick' && (
          <>
            <div
              aria-hidden="true"
              className="pointer-events-none absolute top-0 right-24 left-2 h-[3px] rounded-full bg-[var(--accent-primary)]/45"
            />
            <div
              data-testid={`${testId}-top-edge-trigger`}
              style={cuePreviewStyle}
              className="pointer-events-none absolute top-0 left-[32%] -translate-x-1/2 rounded-b-md border border-t-0 px-3 py-0.5 shadow-xs transition-colors"
            >
              <ChevronDown className="h-3 w-3" aria-hidden="true" />
            </div>
          </>
        )}

        {triggerMode === 'centerArrow' && (
          <>
            <div
              aria-hidden="true"
              className="pointer-events-none absolute top-0 right-[30%] left-[30%] h-[3px] rounded-full bg-[var(--accent-primary)]/50"
            />
            <div
              data-testid={`${testId}-center-trigger`}
              style={cuePreviewStyle}
              className="pointer-events-none absolute top-0 left-1/2 -translate-x-1/2 rounded-b-md border border-t-0 px-3 py-0.5 shadow-xs transition-colors"
            >
              <ChevronDown className="h-3 w-3" aria-hidden="true" />
            </div>
          </>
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
      <div className="relative flex min-h-[92px] flex-col justify-between p-3">
        <div
          className={cn(
            'flex w-full',
            triggerMode === 'minimizeButton'
              ? 'justify-end'
              : triggerMode === 'topEdgeClick'
                ? 'justify-start pl-4'
                : 'justify-center',
          )}
        >
          <div
            data-testid={`${testId}-capsule`}
            className={cn(
              'inline-flex flex-wrap items-center gap-1 rounded-[var(--radius-pill)] border px-2 py-1 shadow-[var(--shadow-popover)] transition-all duration-[var(--motion-normal)]',
              capsuleThemeClasses(effectiveTheme),
            )}
          >
            {visibleButtons.length === 0 ? (
              <span className="px-2 py-0.5 text-xs opacity-75">{t('toolbarMock.allHidden')}</span>
            ) : (
              visibleButtons.map((item) => {
                const meta = TOOLBAR_BUTTON_META[item.id];
                const Icon = meta.icon;
                return (
                  <span
                    key={item.id}
                    title={t(meta.labelKey)}
                    data-testid={`${testId}-capsule-${item.id}`}
                    className="inline-flex h-7 items-center gap-1 rounded-full px-2 text-[11px] font-medium opacity-95"
                  >
                    <Icon className="h-3.5 w-3.5 shrink-0" aria-hidden />
                    <span className="hidden sm:inline">{t(meta.shortLabelKey)}</span>
                  </span>
                );
              })
            )}
          </div>
        </div>

        <div className="mt-2.5 flex items-center justify-between gap-2 text-[11px] text-[var(--text-muted)]">
          <span className="truncate">
            {t('toolbarMock.triggerPrefix')}
            {triggerMode === 'topEdgeClick'
              ? t('toolbarMock.triggerTopEdgeClick')
              : triggerMode === 'centerArrow'
                ? t('toolbarMock.triggerCenter')
                : t('toolbarMock.triggerMinimize')}
          </span>
          <Badge variant="secondary" className="shrink-0 text-[10px]">
            {t('toolbarMock.visibleCount', {
              visible: visibleButtons.length,
              total: buttons.length,
            })}
          </Badge>
        </div>
      </div>
    </div>
  );
}

export interface ToolbarButtonsSortableListProps {
  buttons: ToolbarButtonItem[];
  onButtonsChange: (nextButtons: ToolbarButtonItem[]) => void;
  disabled?: boolean;
  className?: string;
}

export function ToolbarButtonsSortableList({
  buttons,
  onButtonsChange,
  disabled = false,
  className,
}: ToolbarButtonsSortableListProps) {
  const { t } = useI18n();
  const sensors = useSensors(
    useSensor(NonBlockingPointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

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
    onButtonsChange(buttons.map((item) => (item.id === id ? { ...item, visible } : item)));
  };

  const handleMove = (index: number, delta: -1 | 1) => {
    const targetIndex = index + delta;
    if (targetIndex < 0 || targetIndex >= buttons.length) {
      return;
    }
    onButtonsChange(arrayMove(buttons, index, targetIndex));
  };

  return (
    <div className={cn('space-y-1.5', className)}>
      <div className="flex items-center justify-between px-0.5">
        <span className="text-xs font-medium text-[var(--text-secondary)]">
          {t('toolbarMock.reorderHint')}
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
  );
}

export interface ToolbarPreviewMockProps {
  triggerMode: ToolbarTriggerMode;
  theme: ToolbarTheme;
  cueBgOpacity?: number;
  cueIconColor?: string | null;
  buttons: ToolbarButtonItem[];
  onButtonsChange: (nextButtons: ToolbarButtonItem[]) => void;
  disabled?: boolean;
  className?: string;
  testId?: string;
}

export function ToolbarPreviewMock({
  triggerMode,
  theme,
  cueBgOpacity = 88,
  cueIconColor = null,
  buttons,
  onButtonsChange,
  disabled = false,
  className,
  testId = 'toolbar-preview-mock',
}: ToolbarPreviewMockProps) {
  return (
    <div data-testid={testId} className={cn('space-y-4', className)}>
      <ToolbarPreviewStage
        triggerMode={triggerMode}
        theme={theme}
        cueBgOpacity={cueBgOpacity}
        cueIconColor={cueIconColor}
        buttons={buttons}
        testId={testId}
      />
      <ToolbarButtonsSortableList
        buttons={buttons}
        onButtonsChange={onButtonsChange}
        disabled={disabled}
      />
    </div>
  );
}
