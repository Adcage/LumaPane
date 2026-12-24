import * as React from 'react';
import {
  Anchor,
  AppWindow,
  Keyboard,
  MoonStar,
  PanelTop,
  PictureInPicture2,
  Pin,
  Search,
  Settings2,
  X,
} from 'lucide-react';

import lumaPaneLogo from '@/assets/lumapane-logo.png';
import { AdminStatusBadge } from '@/components/business/AdminStatusBadge';
import { Badge } from '@/components/ui/badge';
import { Input } from '@/components/ui/input';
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
  | 'filters-focus'
  | 'hotkeys-macros'
  | 'app-rules';

export interface SettingsNavItem {
  key: SettingsNavKey;
  labelKey: I18nKey;
  icon: React.ComponentType<{ className?: string; 'aria-hidden'?: boolean }>;
}

export const SETTINGS_NAV_ITEMS: readonly SettingsNavItem[] = [
  {
    key: 'general',
    labelKey: 'nav.general',
    icon: Settings2,
  },
  {
    key: 'hover-toolbar',
    labelKey: 'nav.hoverToolbar',
    icon: PanelTop,
  },
  {
    key: 'topmost-opacity',
    labelKey: 'nav.topmostOpacity',
    icon: Pin,
  },
  {
    key: 'pip-crop',
    labelKey: 'nav.pipCrop',
    icon: PictureInPicture2,
  },
  {
    key: 'anchors',
    labelKey: 'nav.anchors',
    icon: Anchor,
  },
  {
    key: 'filters-focus',
    labelKey: 'nav.filtersFocus',
    icon: MoonStar,
  },
  {
    key: 'hotkeys-macros',
    labelKey: 'nav.hotkeysMacros',
    icon: Keyboard,
  },
  {
    key: 'app-rules',
    labelKey: 'nav.appRules',
    icon: AppWindow,
  },
] as const;

export interface SettingsSidebarProps {
  activeKey: SettingsNavKey;
  onSelect: (key: SettingsNavKey, tab?: string) => void;
  saving: boolean;
  runtimeStatus: RuntimeStatus | null;
  hotkeyStatuses: Record<HotkeyAction, HotkeyBindState>;
  rememberedAppCount?: number;
  className?: string;
}

interface GlobalSearchEntry {
  titleKey: I18nKey;
  navKey: SettingsNavKey;
  tab?: string;
  keywords: string;
}

const GLOBAL_SEARCH_ENTRIES: readonly GlobalSearchEntry[] = [
  {
    titleKey: 'general.launchAtStartupTitle',
    navKey: 'general',
    tab: 'startup',
    keywords: 'startup admin launch uac 开机 自启 管理员 权限',
  },
  {
    titleKey: 'hotkeys.wheel.sectionTitle',
    navKey: 'hotkeys-macros',
    tab: 'topmost',
    keywords: 'wheel mouse scroll bubble windowtop 滚轮 鼠标 气泡 细调 粗调 组合',
  },
  {
    titleKey: 'general.restoreAllTitle',
    navKey: 'general',
    tab: 'appearance',
    keywords: 'restore reset backup export import json theme accent 还原 备份 外观 主题',
  },
  {
    titleKey: 'toolbar.tabAppearance',
    navKey: 'hover-toolbar',
    tab: 'appearance',
    keywords: 'toolbar trigger theme cue hover delay 工具栏 唤出 主题 下拉 延迟 预览',
  },
  {
    titleKey: 'toolbar.tabButtons',
    navKey: 'hover-toolbar',
    tab: 'buttons',
    keywords: 'toolbar buttons sort reorder 按钮 排序 显隐',
  },
  {
    titleKey: 'topmost.tabBorder',
    navKey: 'topmost-opacity',
    tab: 'border',
    keywords: 'topmost pin border color width rounded 置顶 边框 颜色 圆角',
  },
  {
    titleKey: 'topmost.tabOpacity',
    navKey: 'topmost-opacity',
    tab: 'opacity',
    keywords: 'opacity transparent 3% step coarse fine hover fade 透明 不透明度 步长 粗调 细调 渐显',
  },
  {
    titleKey: 'pip.tabBasic',
    navKey: 'pip-crop',
    tab: 'basic',
    keywords: 'pip picture in picture zoom hide 画中画 悬停 放大 隐藏',
  },
  {
    titleKey: 'pip.tabInteract',
    navKey: 'pip-crop',
    tab: 'interact',
    keywords: 'pip interact magnifier drag avoid 穿透 放大镜 拖拽 避让',
  },
  {
    titleKey: 'anchors.tabVisual',
    navKey: 'anchors',
    tab: 'visual',
    keywords: 'anchor zorder mru scale fade ring click 锚点 缩放 呼吸 光圈 右键 中键',
  },
  {
    titleKey: 'anchors.tabDock',
    navKey: 'anchors',
    tab: 'dock',
    keywords: 'anchor dock left right count limit 锚点 停靠 左侧 右侧 数量',
  },
  {
    titleKey: 'filters.tabColor',
    navKey: 'filters-focus',
    tab: 'color',
    keywords: 'dark paper monochrome eink dimmer filter 护眼 暗黑 纸感 墨水屏 降亮 滤镜',
  },
  {
    titleKey: 'filters.tabAcrylic',
    navKey: 'filters-focus',
    tab: 'acrylic',
    keywords: 'acrylic frosted glass backdrop 亚克力 磨砂 毛玻璃 半透',
  },
  {
    titleKey: 'filters.tabSpotlight',
    navKey: 'filters-focus',
    tab: 'spotlight',
    keywords: 'spotlight focus circle ruler laser dim 聚光灯 聚焦 光圈 阅读尺 压暗',
  },
  {
    titleKey: 'hotkeys.groupTopmost',
    navKey: 'hotkeys-macros',
    tab: 'topmost',
    keywords: 'hotkey shortcut opacity step reset topmost 快捷键 透明 粗调 细调 置顶',
  },
  {
    titleKey: 'hotkeys.groupFilters',
    navKey: 'hotkeys-macros',
    tab: 'filters',
    keywords: 'hotkey dark paper spotlight acrylic 快捷键 暗黑 纸感 聚光灯 冲突',
  },
  {
    titleKey: 'rules.autoRememberTitle',
    navKey: 'app-rules',
    tab: 'memory',
    keywords: 'remember memory persist auto launch app 记住 上次 配置 持久化 自动启用 记忆',
  },
  {
    titleKey: 'rules.secProfilesTitle',
    navKey: 'app-rules',
    tab: 'profiles',
    keywords: 'profile rule exe regex class 固定 规则 应用',
  },
  {
    titleKey: 'rules.secFilterModeTitle',
    navKey: 'app-rules',
    tab: 'exclusions',
    keywords: 'blacklist whitelist ignore game 黑名单 白名单 忽略 游戏',
  },
];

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
  rememberedAppCount = 0,
  className,
}: SettingsSidebarProps) {
  const { t } = useI18n();
  const [searchQuery, setSearchQuery] = React.useState('');
  const [searchFocused, setSearchFocused] = React.useState(false);
  const searchWrapRef = React.useRef<HTMLDivElement>(null);

  const conflictCount = React.useMemo(
    () => countHotkeyConflicts(hotkeyStatuses),
    [hotkeyStatuses],
  );

  React.useEffect(() => {
    const handleOutsideClick = (event: MouseEvent) => {
      if (searchWrapRef.current && !searchWrapRef.current.contains(event.target as Node)) {
        setSearchFocused(false);
      }
    };
    document.addEventListener('mousedown', handleOutsideClick);
    return () => document.removeEventListener('mousedown', handleOutsideClick);
  }, []);

  const searchResults = React.useMemo(() => {
    const trimmed = searchQuery.trim().toLowerCase();
    if (!trimmed) return [];
    return GLOBAL_SEARCH_ENTRIES.filter((entry) => {
      const title = t(entry.titleKey).toLowerCase();
      const navItem = SETTINGS_NAV_ITEMS.find((n) => n.key === entry.navKey);
      const navLabel = navItem ? t(navItem.labelKey).toLowerCase() : '';
      return (
        title.includes(trimmed) ||
        navLabel.includes(trimmed) ||
        entry.keywords.toLowerCase().includes(trimmed)
      );
    }).slice(0, 7);
  }, [searchQuery, t]);

  const showSearchDropdown = searchFocused && searchQuery.trim().length > 0;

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

        {/* Global Quick Settings Search */}
        <div ref={searchWrapRef} className="relative mt-2.5">
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]"
            aria-hidden="true"
          />
          <Input
            value={searchQuery}
            onFocus={() => setSearchFocused(true)}
            onChange={(event) => {
              setSearchQuery(event.target.value);
              setSearchFocused(true);
            }}
            placeholder={t('sidebar.searchPlaceholder')}
            aria-label={t('sidebar.searchAria')}
            data-testid="sidebar-global-search"
            className="h-8 pr-7 pl-8 text-xs"
          />
          {searchQuery.length > 0 && (
            <button
              type="button"
              aria-label={t('app.toastDismiss')}
              onClick={() => setSearchQuery('')}
              className="absolute top-1/2 right-2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          )}

          {showSearchDropdown && (
            <div
              data-testid="sidebar-search-results"
              className="absolute right-0 left-0 top-9 z-40 max-h-64 overflow-y-auto rounded-[var(--radius-card)] border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-1 shadow-[var(--shadow-popover)]"
            >
              {searchResults.length === 0 ? (
                <div className="px-2.5 py-3 text-center text-xs text-[var(--text-muted)]">
                  {t('sidebar.searchEmpty')}
                </div>
              ) : (
                searchResults.map((entry) => {
                  const navItem = SETTINGS_NAV_ITEMS.find((n) => n.key === entry.navKey);
                  return (
                    <button
                      key={`${entry.navKey}-${entry.tab ?? 'default'}-${entry.titleKey}`}
                      type="button"
                      onClick={() => {
                        onSelect(entry.navKey, entry.tab);
                        setSearchQuery('');
                        setSearchFocused(false);
                      }}
                      className="flex w-full cursor-pointer flex-col gap-0.5 rounded-[var(--radius-control)] px-2.5 py-2 text-left transition-colors hover:bg-[var(--accent-subtle)]"
                    >
                      <span className="truncate text-xs font-medium text-[var(--text-primary)]">
                        {t(entry.titleKey)}
                      </span>
                      {navItem && (
                        <span className="truncate text-[10px] text-[var(--text-muted)]">
                          {t(navItem.labelKey)}
                        </span>
                      )}
                    </button>
                  );
                })
              )}
            </div>
          )}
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
              {item.key === 'app-rules' && rememberedAppCount > 0 && (
                <Badge
                  variant="default"
                  data-testid="nav-app-rules-memory-badge"
                  className="px-1.5 py-0 text-[10px]"
                >
                  {t('sidebar.memoryBadge', { count: rememberedAppCount })}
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
            compact
            testId="sidebar-admin-badge"
            className="w-full"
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
