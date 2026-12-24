import * as React from 'react';
import {
  Anchor,
  AppWindow,
  Keyboard,
  MoonStar,
  PanelTop,
  PictureInPicture2,
  Pin,
  Settings2,
} from 'lucide-react';

import lumaPaneLogo from '@/assets/lumapane-logo.png';
import { AdminStatusBadge } from '@/components/business/AdminStatusBadge';
import { Badge } from '@/components/ui/badge';
import { useI18n, type I18nKey } from '@/lib/i18n';
import {
  HOTKEY_ACTIONS,
  type HotkeyAction,
  type HotkeyBindState,
  type RuntimeStatus,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';

export type SettingsNavKey =
  | 'general'
  | 'hover-toolbar'
  | 'topmost-opacity'
  | 'pip-crop'
  | 'anchors'
  | 'dark-glass'
  | 'hotkeys-macros'
  | 'app-rules';

export interface SettingsNavItem {
  key: SettingsNavKey;
  labelKey: I18nKey;
  label: string;
  shortDesc: string;
  icon: React.ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;
}

export const SETTINGS_NAV_ITEMS: readonly SettingsNavItem[] = [
  {
    key: 'general',
    labelKey: 'nav.general',
    label: '常规与系统',
    shortDesc: '自启、提权与配置备份',
    icon: Settings2,
  },
  {
    key: 'hover-toolbar',
    labelKey: 'nav.hoverToolbar',
    label: '顶部工具栏',
    shortDesc: '触发形态、主题与排序',
    icon: PanelTop,
  },
  {
    key: 'topmost-opacity',
    labelKey: 'nav.topmostOpacity',
    label: '置顶与透明度',
    shortDesc: '高亮外框与悬停渐显',
    icon: Pin,
  },
  {
    key: 'pip-crop',
    labelKey: 'nav.pipCrop',
    label: '画中画与裁剪',
    shortDesc: '保活缩放与交互放大镜',
    icon: PictureInPicture2,
  },
  {
    key: 'anchors',
    labelKey: 'nav.anchors',
    label: '悬浮锚点',
    shortDesc: '边缘停靠与层级分级',
    icon: Anchor,
  },
  {
    key: 'dark-glass',
    labelKey: 'nav.darkGlass',
    label: '暗黑与毛玻璃',
    shortDesc: 'D3D11 滤镜与显存诊断',
    icon: MoonStar,
  },
  {
    key: 'hotkeys-macros',
    labelKey: 'nav.hotkeysMacros',
    label: '快捷键与批量宏',
    shortDesc: '全局热键与批量清场',
    icon: Keyboard,
  },
  {
    key: 'app-rules',
    labelKey: 'nav.appRules',
    label: '应用规则与黑白名单',
    shortDesc: '记忆预设与运行窗拾取',
    icon: AppWindow,
  },
] as const;

export interface SettingsSidebarProps {
  activeKey: SettingsNavKey;
  onSelect: (key: SettingsNavKey) => void;
  saving: boolean;
  runtimeStatus: RuntimeStatus | null;
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>;
  className?: string;
}

function countHotkeyConflicts(statuses: Record<HotkeyAction, HotkeyBindState>): number {
  let count = 0;
  for (const action of HOTKEY_ACTIONS) {
    const state = statuses[action];
    if (
      state &&
      (state.status === 'internalConflict' ||
        state.status === 'systemConflict' ||
        state.status === 'invalid')
    ) {
      count += 1;
    }
  }
  return count;
}

export function SettingsSidebar({
  activeKey,
  onSelect,
  saving,
  runtimeStatus,
  hotkeyStatuses,
  className,
}: SettingsSidebarProps) {
  const { t } = useI18n();
  const conflictCount = React.useMemo(
    () => countHotkeyConflicts(hotkeyStatuses),
    [hotkeyStatuses],
  );

  return (
    <aside
      aria-label={t('sidebar.navAria')}
      className={cn(
        'flex h-full w-60 shrink-0 flex-col border-r border-[var(--border-subtle)] bg-[var(--surface-mica)] backdrop-blur-xl lg:w-[248px]',
        className,
      )}
    >
      {/* Top Brand Header */}
      <div className="border-b border-[var(--border-subtle)] px-4 pt-5 pb-4">
        <div className="flex items-center gap-2.5">
          <img
            src={lumaPaneLogo}
            alt="LumaPane"
            width={36}
            height={36}
            draggable={false}
            className="h-9 w-9 shrink-0 select-none object-contain"
          />
          <div className="min-w-0 flex-1">
            <h1 className="truncate text-sm font-semibold tracking-tight text-[var(--text-primary)]">
              LumaPane
            </h1>
            <p className="truncate text-[11px] text-[var(--text-muted)]">
              {t('sidebar.subtitle')}
            </p>
          </div>
        </div>

        <div
          data-testid="sidebar-sync-status"
          className="mt-3 flex items-center gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-2.5 py-1.5 text-[11px] text-[var(--text-secondary)]"
        >
          <span
            aria-hidden="true"
            className={cn(
              'h-2 w-2 shrink-0 rounded-full transition-colors',
              saving
                ? 'animate-pulse bg-[var(--status-warning)]'
                : 'bg-[var(--status-success)]',
            )}
          />
          <span className="truncate">{saving ? t('sidebar.syncing') : t('sidebar.synced')}</span>
        </div>
      </div>

      {/* Navigation List */}
      <nav className="flex-1 space-y-1 overflow-y-auto px-2.5 py-3">
        {SETTINGS_NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const isActive = item.key === activeKey;
          const showConflicts = item.key === 'hotkeys-macros' && conflictCount > 0;

          return (
            <button
              key={item.key}
              type="button"
              data-testid={`nav-${item.key}`}
              aria-current={isActive ? 'page' : undefined}
              onClick={() => onSelect(item.key)}
              className={cn(
                'group relative flex w-full cursor-pointer items-center gap-2.5 rounded-[var(--radius-control)] px-3 py-2 text-left text-sm transition-colors duration-[var(--motion-fast)]',
                'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)] focus-visible:ring-offset-1',
                isActive
                  ? 'bg-[var(--surface-card)] font-medium text-[var(--text-primary)] shadow-[var(--shadow-card)]'
                  : 'text-[var(--text-secondary)] hover:bg-[var(--surface-card)] hover:text-[var(--text-primary)]',
              )}
            >
              {isActive && (
                <span
                  aria-hidden="true"
                  className="absolute top-2 bottom-2 left-0.5 w-[3px] rounded-full bg-[var(--accent-primary)]"
                />
              )}
              <Icon
                aria-hidden
                className={cn(
                  'h-4 w-4 shrink-0 transition-colors',
                  isActive
                    ? 'text-[var(--accent-primary)]'
                    : 'text-[var(--text-muted)] group-hover:text-[var(--text-secondary)]',
                )}
              />
              <span className="min-w-0 flex-1 truncate">{t(item.labelKey)}</span>
              {showConflicts && (
                <Badge
                  variant="danger"
                  data-testid="nav-hotkeys-conflict-badge"
                  className="px-1.5 py-0 text-[10px]"
                >
                  {conflictCount}
                </Badge>
              )}
            </button>
          );
        })}
      </nav>

      {/* Bottom Runtime Summary Footer */}
      <div className="border-t border-[var(--border-subtle)] p-3">
        <div
          data-testid="sidebar-runtime-summary"
          className="space-y-2.5 rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-3 shadow-[var(--shadow-card)]"
        >
          <div className="grid grid-cols-3 gap-1.5 text-center">
            <div className="rounded-[var(--radius-control)] bg-[var(--surface-control)] px-1.5 py-1.5">
              <div className="text-xs font-semibold text-[var(--text-primary)]">
                {runtimeStatus?.managedWindowCount ?? 0}
              </div>
              <div className="text-[10px] text-[var(--text-muted)]">
                {t('sidebar.metricManaged')}
              </div>
            </div>
            <div className="rounded-[var(--radius-control)] bg-[var(--surface-control)] px-1.5 py-1.5">
              <div className="text-xs font-semibold text-[var(--text-primary)]">
                {runtimeStatus?.pipWindowCount ?? 0}
              </div>
              <div className="text-[10px] text-[var(--text-muted)]">{t('sidebar.metricPip')}</div>
            </div>
            <div className="rounded-[var(--radius-control)] bg-[var(--surface-control)] px-1.5 py-1.5">
              <div className="text-xs font-semibold text-[var(--text-primary)]">
                {runtimeStatus?.topmostWindowCount ?? 0}
              </div>
              <div className="text-[10px] text-[var(--text-muted)]">
                {t('sidebar.metricTopmost')}
              </div>
            </div>
          </div>

          <AdminStatusBadge
            isElevated={runtimeStatus?.isElevated ?? false}
            showAction={false}
            testId="sidebar-admin-badge"
            className="w-full [&>span]:w-full [&>span]:justify-start [&>span]:truncate [&>span]:text-[11px]"
          />

          {runtimeStatus?.isPortable && (
            <Badge
              variant="default"
              data-testid="sidebar-portable-badge"
              className="w-full justify-center text-[10px]"
            >
              {t('sidebar.portableBadge')}
            </Badge>
          )}
        </div>
      </div>
    </aside>
  );
}
