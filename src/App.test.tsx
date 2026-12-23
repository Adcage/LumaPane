import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { resetBrowserMockBackend } from '@/lib/ipc';
import { resetStoreForTests, useConfigStore } from '@/stores/useConfigStore';
import { App } from './App';

class ResizeObserverMock {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeAll(() => {
  if (typeof globalThis.ResizeObserver === 'undefined') {
    globalThis.ResizeObserver = ResizeObserverMock;
  }
});

beforeEach(() => {
  resetBrowserMockBackend();
  resetStoreForTests();
});

afterEach(() => {
  cleanup();
  resetStoreForTests();
  resetBrowserMockBackend();
});

const NAV_PAGES: ReadonlyArray<{ navId: string; pageId: string }> = [
  { navId: 'nav-general', pageId: 'page-general' },
  { navId: 'nav-hover-toolbar', pageId: 'page-hover-toolbar' },
  { navId: 'nav-topmost-opacity', pageId: 'page-topmost-opacity' },
  { navId: 'nav-pip-crop', pageId: 'page-pip-crop' },
  { navId: 'nav-anchors', pageId: 'page-anchors' },
  { navId: 'nav-dark-glass', pageId: 'page-dark-glass' },
  { navId: 'nav-hotkeys-macros', pageId: 'page-hotkeys-macros' },
  { navId: 'nav-app-rules', pageId: 'page-app-rules' },
];

describe('LumaPane Settings Center', () => {
  it('navigates across all 8 settings pages with active aria-current state', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    expect(screen.getByTestId('page-general')).toBeTruthy();
    expect(screen.getByTestId('nav-general').getAttribute('aria-current')).toBe('page');
    expect(screen.getByTestId('settings-content-scroll')).toBeTruthy();

    for (const { navId, pageId } of NAV_PAGES) {
      const navButton = screen.getByTestId(navId);
      fireEvent.click(navButton);
      expect(screen.getByTestId(pageId)).toBeTruthy();
      expect(navButton.getAttribute('aria-current')).toBe('page');
    }
  });

  it('updates config via GeneralPage controls and guards reset with ConfirmDialog', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    const launchSwitch = screen.getByTestId('general-launch-at-startup');
    fireEvent.click(launchSwitch);
    expect(useConfigStore.getState().config.general.launchAtStartup).toBe(true);

    const fullscreenSwitch = screen.getByTestId('general-pause-fullscreen');
    fireEvent.click(fullscreenSwitch);
    expect(useConfigStore.getState().config.general.pauseInFullscreen).toBe(false);

    // Export JSON dialog opens with serialized config
    fireEvent.click(screen.getByTestId('general-export-json-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('json-config-dialog')).toBeTruthy();
    });

    // Close export dialog via Escape
    fireEvent.keyDown(screen.getByTestId('json-config-dialog'), { key: 'Escape' });

    // Restore all windows triggers toast notification
    fireEvent.click(screen.getByTestId('general-restore-all-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('app-toast')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('toast-dismiss'));
    expect(screen.queryByTestId('app-toast')).toBeNull();

    // Reset config opens ConfirmDialog and resets launchAtStartup back to false
    fireEvent.click(screen.getByTestId('general-reset-config-btn'));
    expect(screen.getByTestId('confirm-reset-config')).toBeTruthy();
    fireEvent.click(screen.getByTestId('confirm-reset-config-confirm'));

    await waitFor(() => {
      expect(useConfigStore.getState().config.general.launchAtStartup).toBe(false);
      expect(useConfigStore.getState().config.general.pauseInFullscreen).toBe(true);
    });
  });

  it('wires HoverToolbar, TopmostOpacity, PipCrop, Anchors, and DarkGlass controls to store', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    // HoverToolbarPage
    fireEvent.click(screen.getByTestId('nav-hover-toolbar'));
    fireEvent.click(screen.getByTestId('toolbar-trigger-minimizeButton'));
    expect(useConfigStore.getState().config.hoverToolbar.triggerMode).toBe('minimizeButton');
    fireEvent.click(screen.getByTestId('toolbar-theme-accent'));
    expect(useConfigStore.getState().config.hoverToolbar.theme).toBe('accent');
    fireEvent.click(screen.getByTestId('toolbar-switch-pip'));
    expect(
      useConfigStore.getState().config.hoverToolbar.buttons.find((b) => b.id === 'pip')?.visible,
    ).toBe(false);

    // TopmostOpacityPage
    fireEvent.click(screen.getByTestId('nav-topmost-opacity'));
    expect(screen.getByTestId('topmost-border-preview')).toBeTruthy();
    fireEvent.click(screen.getByTestId('color-swatch-10b981'));
    expect(useConfigStore.getState().config.topmost.borderColor).toBe('#10B981');
    fireEvent.click(screen.getByTestId('topmost-adapt-corners'));
    expect(useConfigStore.getState().config.topmost.adaptRoundedCorners).toBe(false);
    fireEvent.click(screen.getByTestId('opacity-restore-on-hover'));
    expect(useConfigStore.getState().config.opacity.restoreOnMouseHover).toBe(true);

    // PipCropPage
    fireEvent.click(screen.getByTestId('nav-pip-crop'));
    fireEvent.click(screen.getByTestId('pip-magnifier-enabled'));
    expect(useConfigStore.getState().config.pip.magnifierEnabled).toBe(true);
    fireEvent.click(screen.getByTestId('pip-auto-move'));
    expect(useConfigStore.getState().config.pip.autoMoveAvoidContent).toBe(true);

    // AnchorsPage
    fireEvent.click(screen.getByTestId('nav-anchors'));
    fireEvent.click(screen.getByTestId('anchors-auto-enabled'));
    expect(useConfigStore.getState().config.anchors.autoEnabled).toBe(true);
    fireEvent.click(screen.getByTestId('anchors-dock-left'));
    expect(useConfigStore.getState().config.anchors.dockPreference).toBe('left');

    // DarkGlassPage
    fireEvent.click(screen.getByTestId('nav-dark-glass'));
    expect(screen.getByTestId('gpu-diagnostic-card')).toBeTruthy();
    fireEvent.click(screen.getByTestId('filters-dark-auto-exempt'));
    expect(useConfigStore.getState().config.filters.darkAutoExemptNativeDark).toBe(false);
  });

  it('detects duplicate hotkey conflict in HotkeysMacrosPage and runs batch macro', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
    expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();

    // Record Alt+Z on toggleOpacity -> duplicates toggleTopmost (Alt+Z)
    const opacityBtn = screen.getByTestId('hotkey-toggleOpacity-button');
    fireEvent.click(opacityBtn);
    fireEvent.keyDown(opacityBtn, { key: 'z', code: 'KeyZ', altKey: true });

    expect(screen.getByTestId('hotkeys-conflict-banner')).toBeTruthy();
    expect(screen.getByTestId('hotkey-toggleOpacity-conflict')).toBeTruthy();

    // Trigger batch macro button
    fireEvent.click(screen.getByTestId('macro-run-untopAll'));
    await waitFor(() => {
      expect(screen.getByTestId('app-toast')).toBeTruthy();
    });
  });

  it('adds and removes running apps in AppRulesPage blacklist and manages saved profiles', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('nav-app-rules'));

    // Add a saved app profile
    fireEvent.click(screen.getByTestId('app-rules-add-profile-btn'));
    expect(screen.getByTestId('app-profile-dialog')).toBeTruthy();
    fireEvent.change(screen.getByTestId('profile-exe-input'), {
      target: { value: 'notepad.exe' },
    });
    fireEvent.click(screen.getByTestId('profile-topmost-switch'));
    fireEvent.click(screen.getByTestId('profile-save-btn'));

    await waitFor(() => {
      expect(useConfigStore.getState().config.appRules.savedProfiles.length).toBe(1);
    });
    const createdId = useConfigStore.getState().config.appRules.savedProfiles[0].id;
    expect(screen.getByTestId(`saved-profile-row-${createdId}`)).toBeTruthy();

    // Switch to exclusions tab & use RunningAppPicker
    const exclusionsTab = screen.getByTestId('tab-exclusions');
    fireEvent.mouseDown(exclusionsTab);
    fireEvent.click(exclusionsTab);

    await waitFor(() => {
      expect(screen.getByTestId('pick-app-notepad.exe')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('pick-app-notepad.exe'));
    expect(useConfigStore.getState().config.appRules.blacklist).toContain('notepad.exe');
    expect(screen.getByTestId('exclusion-item-notepad.exe')).toBeTruthy();

    fireEvent.click(screen.getByTestId('exclusion-remove-notepad.exe'));
    expect(useConfigStore.getState().config.appRules.blacklist).not.toContain('notepad.exe');

    // Switch to whitelist mode and add manual exe
    fireEvent.click(screen.getByTestId('filter-mode-whitelist'));
    expect(useConfigStore.getState().config.appRules.filterMode).toBe('whitelist');

    fireEvent.change(screen.getByTestId('exclusion-manual-input'), {
      target: { value: 'winword.exe' },
    });
    fireEvent.click(screen.getByTestId('exclusion-manual-add-btn'));
    expect(useConfigStore.getState().config.appRules.whitelist).toContain('winword.exe');
  });

  it('shows inline json-import-error on invalid JSON and clears draft on cancel/reopen', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('general-import-json-btn'));
    expect(screen.getByTestId('json-import-dialog')).toBeTruthy();
    expect(screen.getByTestId('json-import-file-btn')).toBeTruthy();

    fireEvent.change(screen.getByTestId('json-import-textarea'), {
      target: { value: '{invalid json' },
    });
    fireEvent.click(screen.getByTestId('json-import-confirm-btn'));

    await waitFor(() => {
      const errEl = screen.getByTestId('json-import-error');
      expect(errEl.textContent).toMatch(/JSON|校验失败/);
    });

    // Cancel closes dialog and clears draft/error on reopen
    fireEvent.click(screen.getByTestId('json-import-cancel-btn'));
    expect(screen.queryByTestId('json-import-dialog')).toBeNull();

    fireEvent.click(screen.getByTestId('general-import-json-btn'));
    const textarea = screen.getByTestId('json-import-textarea') as HTMLTextAreaElement;
    expect(textarea.value).toBe('');
    expect(screen.queryByTestId('json-import-error')).toBeNull();
  });

  it('normalizes exe names, rejects bare .exe, deduplicates multi-window apps, and exposes slider accessible name', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    // Verify slider accessible name on HoverToolbarPage
    fireEvent.click(screen.getByTestId('nav-hover-toolbar'));
    expect(screen.getByRole('slider', { name: '悬停唤出延迟' })).toBeTruthy();

    // Navigate to AppRulesPage and seed duplicate-cased blacklist + multi-window same-exe apps
    fireEvent.click(screen.getByTestId('nav-app-rules'));

    act(() => {
      useConfigStore.setState((state) => ({
        runningApps: [
          {
            hwnd: 101,
            pid: 5001,
            exeName: 'Code.exe',
            className: 'Chrome_WidgetWin_1',
            title: 'Workspace A - VS Code',
            iconDataUrl: null,
          },
          {
            hwnd: 102,
            pid: 5002,
            exeName: 'code.exe',
            className: 'Chrome_WidgetWin_1',
            title: 'Workspace B - VS Code',
            iconDataUrl: null,
          },
        ],
        config: {
          ...state.config,
          appRules: {
            ...state.config.appRules,
            blacklist: ['Notepad.exe', 'notepad.exe'],
          },
        },
      }));
    });

    // Quick-fill buttons deduplicate multi-window Code.exe -> single profile-quick-fill-code.exe
    fireEvent.click(screen.getByTestId('app-rules-add-profile-btn'));
    expect(screen.getAllByTestId('profile-quick-fill-code.exe')).toHaveLength(1);

    // Reject bare ".exe"
    fireEvent.change(screen.getByTestId('profile-exe-input'), { target: { value: '.exe' } });
    fireEvent.click(screen.getByTestId('profile-save-btn'));
    expect(screen.getByTestId('profile-exe-input').getAttribute('aria-invalid')).toBe('true');

    // Normalize "C:\\Windows\\NOTEPAD" -> "notepad.exe"
    fireEvent.change(screen.getByTestId('profile-exe-input'), {
      target: { value: 'C:\\Windows\\NOTEPAD' },
    });
    fireEvent.click(screen.getByTestId('profile-save-btn'));

    await waitFor(() => {
      expect(useConfigStore.getState().config.appRules.savedProfiles).toEqual(
        expect.arrayContaining([expect.objectContaining({ exeName: 'notepad.exe' })]),
      );
    });

    // Switch to exclusions tab and verify deduped blacklist + deduped picker testids
    const exclusionsTab = screen.getByTestId('tab-exclusions');
    fireEvent.mouseDown(exclusionsTab);
    fireEvent.click(exclusionsTab);

    // Re-seed multi-window apps and duplicate-cased blacklist after saveAppProfile & tab refresh
    await waitFor(() => {
      expect(useConfigStore.getState().refreshingApps).toBe(false);
    });
    act(() => {
      useConfigStore.setState((state) => ({
        runningApps: [
          {
            hwnd: 101,
            pid: 5001,
            exeName: 'Code.exe',
            className: 'Chrome_WidgetWin_1',
            title: 'Workspace A - VS Code',
            iconDataUrl: null,
          },
          {
            hwnd: 102,
            pid: 5002,
            exeName: 'code.exe',
            className: 'Chrome_WidgetWin_1',
            title: 'Workspace B - VS Code',
            iconDataUrl: null,
          },
        ],
        config: {
          ...state.config,
          appRules: {
            ...state.config.appRules,
            blacklist: ['Notepad.exe', 'notepad.exe'],
          },
        },
      }));
    });

    expect(screen.getAllByTestId('pick-app-code.exe')).toHaveLength(1);
    expect(screen.getAllByTestId('exclusion-item-notepad.exe')).toHaveLength(1);

    // Reject bare ".exe" in manual exclusion input
    fireEvent.change(screen.getByTestId('exclusion-manual-input'), {
      target: { value: '.exe' },
    });
    fireEvent.click(screen.getByTestId('exclusion-manual-add-btn'));
    expect(useConfigStore.getState().config.appRules.blacklist).not.toContain('.exe');

    // Normalize "C:\\Program Files\\App\\WINWORD" -> "winword.exe"
    fireEvent.change(screen.getByTestId('exclusion-manual-input'), {
      target: { value: 'C:\\Program Files\\App\\WINWORD' },
    });
    fireEvent.click(screen.getByTestId('exclusion-manual-add-btn'));
    expect(useConfigStore.getState().config.appRules.blacklist).toContain('winword.exe');
    expect(screen.getByTestId('exclusion-item-winword.exe')).toBeTruthy();
  });
});
