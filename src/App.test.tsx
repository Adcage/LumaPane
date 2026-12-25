import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import { ipcClient, resetBrowserMockBackend } from '@/lib/ipc';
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
  { navId: 'nav-filters-focus', pageId: 'page-filters-focus' },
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

    const captureSwitch = screen.getByTestId('general-allow-screen-capture');
    fireEvent.click(captureSwitch);
    expect(useConfigStore.getState().config.general.allowScreenCapture).toBe(false);

    // Switch to Appearance & Backup tab for export, restore, and reset actions
    const appearanceTab = screen.getByTestId('tab-general-appearance');
    fireEvent.mouseDown(appearanceTab);
    fireEvent.click(appearanceTab);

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
      expect(useConfigStore.getState().config.general.allowScreenCapture).toBe(true);
    });
  });

  it('wires HoverToolbar, TopmostOpacity, PipCrop, Anchors, and FiltersFocus controls to store', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    // HoverToolbarPage
    fireEvent.click(screen.getByTestId('nav-hover-toolbar'));
    expect(useConfigStore.getState().config.hoverToolbar.triggerMode).toBe('topEdgeClick');
    expect(useConfigStore.getState().config.hoverToolbar.theme).toBe('system');
    expect(useConfigStore.getState().config.hoverToolbar.cueBgOpacity).toBe(88);
    expect(useConfigStore.getState().config.hoverToolbar.cueIconColor).toBeNull();
    expect(screen.getByTestId('toolbar-trigger-topEdgeClick').getAttribute('aria-checked')).toBe(
      'true',
    );
    expect(screen.getByTestId('toolbar-theme-system').getAttribute('aria-checked')).toBe('true');

    // Toggle custom cue icon color on, select a preset color, then turn back to auto follow-theme
    fireEvent.click(screen.getByTestId('toolbar-cue-icon-color-custom-switch'));
    expect(useConfigStore.getState().config.hoverToolbar.cueIconColor).toBe('#3B82F6');
    fireEvent.click(screen.getByTestId('toolbar-cue-icon-color-popover-trigger'));
    fireEvent.click(screen.getByTestId('color-swatch-f59e0b'));
    expect(useConfigStore.getState().config.hoverToolbar.cueIconColor).toBe('#F59E0B');
    fireEvent.click(screen.getByTestId('toolbar-cue-icon-color-custom-switch'));
    expect(useConfigStore.getState().config.hoverToolbar.cueIconColor).toBeNull();

    fireEvent.click(screen.getByTestId('toolbar-trigger-centerArrow'));
    expect(useConfigStore.getState().config.hoverToolbar.triggerMode).toBe('centerArrow');
    fireEvent.click(screen.getByTestId('toolbar-trigger-minimizeButton'));
    expect(useConfigStore.getState().config.hoverToolbar.triggerMode).toBe('minimizeButton');
    fireEvent.click(screen.getByTestId('toolbar-theme-accent'));
    expect(useConfigStore.getState().config.hoverToolbar.theme).toBe('accent');
    const toolbarButtonsTab = screen.getByTestId('tab-toolbar-buttons');
    fireEvent.mouseDown(toolbarButtonsTab);
    fireEvent.click(toolbarButtonsTab);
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
    const opacityTab = screen.getByTestId('tab-topmost-opacity');
    fireEvent.mouseDown(opacityTab);
    fireEvent.click(opacityTab);
    expect(screen.queryByTestId('opacity-coarse-step-select')).toBeNull();
    expect(screen.queryByTestId('opacity-fine-step-select')).toBeNull();
    fireEvent.click(screen.getByTestId('opacity-restore-on-hover'));
    expect(useConfigStore.getState().config.opacity.restoreOnMouseHover).toBe(true);

    // PipCropPage
    fireEvent.click(screen.getByTestId('nav-pip-crop'));
    const pipInteractTab = screen.getByTestId('tab-pip-interact');
    fireEvent.mouseDown(pipInteractTab);
    fireEvent.click(pipInteractTab);
    fireEvent.click(screen.getByTestId('pip-magnifier-enabled'));
    expect(useConfigStore.getState().config.pip.magnifierEnabled).toBe(true);
    fireEvent.click(screen.getByTestId('pip-auto-move'));
    expect(useConfigStore.getState().config.pip.autoMoveAvoidContent).toBe(true);

    // AnchorsPage
    fireEvent.click(screen.getByTestId('nav-anchors'));
    fireEvent.click(screen.getByTestId('anchors-auto-enabled'));
    expect(useConfigStore.getState().config.anchors.autoEnabled).toBe(true);
    const anchorsDockTab = screen.getByTestId('tab-anchors-dock');
    fireEvent.mouseDown(anchorsDockTab);
    fireEvent.click(anchorsDockTab);
    fireEvent.click(screen.getByTestId('anchors-dock-left'));
    expect(useConfigStore.getState().config.anchors.dockPreference).toBe('left');

    // FiltersFocusPage
    fireEvent.click(screen.getByTestId('nav-filters-focus'));
    expect(screen.getByTestId('page-filters-focus')).toBeTruthy();
    expect(screen.getByTestId('gpu-diagnostic-trigger')).toBeTruthy();
    fireEvent.click(screen.getByTestId('filters-quick-paper-tint'));
    expect(useConfigStore.getState().config.filters.quickShaderPreset.paperTint).toBe(true);
    fireEvent.click(screen.getByTestId('filters-dark-auto-exempt'));
    expect(useConfigStore.getState().config.filters.darkAutoExemptNativeDark).toBe(false);
    fireEvent.click(screen.getByTestId('filters-paper-preset-amber'));
    expect(useConfigStore.getState().config.filters.paperPreset).toBe('amber');
    const acrylicTab = screen.getByTestId('tab-filters-acrylic');
    fireEvent.mouseDown(acrylicTab);
    fireEvent.click(acrylicTab);
    fireEvent.click(screen.getByTestId('filters-acrylic-tone-auroraBlue'));
    expect(useConfigStore.getState().config.filters.acrylicTone).toBe('auroraBlue');
    const spotlightTab = screen.getByTestId('tab-filters-spotlight');
    fireEvent.mouseDown(spotlightTab);
    fireEvent.click(spotlightTab);
    fireEvent.click(screen.getByTestId('spotlight-scope-desktop'));
    expect(useConfigStore.getState().config.spotlight.defaultScope).toBe('desktop');
    fireEvent.click(screen.getByTestId('spotlight-shape-readingRuler'));
    expect(useConfigStore.getState().config.spotlight.defaultShape).toBe('readingRuler');
    fireEvent.click(screen.getByTestId('spotlight-laser-ring-switch'));
    expect(useConfigStore.getState().config.spotlight.laserRingEnabled).toBe(true);
    fireEvent.click(screen.getByTestId('spotlight-auto-dim-inactive-switch'));
    expect(useConfigStore.getState().config.spotlight.autoDimInactiveEnabled).toBe(true);
  });

  it('handles internal hotkey conflict dialog (cancel, swap, force overwrite), external conflict probe dialog (keep, recheck, suggested), and batch macro', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
    expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();

    // 1. Internal conflict: record Alt+Z on toggleOpacity -> duplicates toggleTopmost (Alt+Z)
    const opacityBtn = screen.getByTestId('hotkey-toggleOpacity-button');
    fireEvent.click(opacityBtn);
    fireEvent.keyDown(opacityBtn, { key: 'z', code: 'KeyZ', altKey: true });

    expect(screen.getByTestId('hotkey-internal-conflict-dialog')).toBeTruthy();
    // Cancel leaves original bindings untouched
    fireEvent.click(screen.getByTestId('hotkey-conflict-cancel'));
    expect(screen.queryByTestId('hotkey-internal-conflict-dialog')).toBeNull();
    expect(useConfigStore.getState().config.hotkeys.toggleTopmost).toBe('Alt+Z');
    expect(useConfigStore.getState().config.hotkeys.toggleOpacity).toBe('Alt+A');

    // Swap atomically exchanges toggleOpacity and toggleTopmost
    fireEvent.click(opacityBtn);
    fireEvent.keyDown(opacityBtn, { key: 'z', code: 'KeyZ', altKey: true });
    fireEvent.click(screen.getByTestId('hotkey-conflict-swap'));
    await waitFor(() => {
      expect(useConfigStore.getState().config.hotkeys.toggleOpacity).toBe('Alt+Z');
      expect(useConfigStore.getState().config.hotkeys.toggleTopmost).toBe('Alt+A');
    });
    expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();

    // Force overwrite clears previous owner and takes the shortcut
    const topmostBtn = screen.getByTestId('hotkey-toggleTopmost-button');
    fireEvent.click(topmostBtn);
    fireEvent.keyDown(topmostBtn, { key: 'z', code: 'KeyZ', altKey: true });
    expect(screen.getByTestId('hotkey-internal-conflict-dialog')).toBeTruthy();
    fireEvent.click(screen.getByTestId('hotkey-conflict-overwrite'));
    await waitFor(() => {
      expect(useConfigStore.getState().config.hotkeys.toggleTopmost).toBe('Alt+Z');
      expect(useConfigStore.getState().config.hotkeys.toggleOpacity).toBe('');
    });
    expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();

    // 2. External OS/app conflict: simulate WeChat.exe running & holding Alt+A (Scheme 1 + Scheme 2)
    window.__LUMAPANE_MOCK_STATE__?.setSimulatedRunningExes?.(['WeChat.exe', 'notepad.exe']);
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.(['Alt+A']);
    window.__LUMAPANE_MOCK_STATE__?.setSimulatedCapturedOwner?.({
      detected: true,
      exeName: 'WeChat.exe',
      windowTitle: '微信截图',
      className: 'WeChatScreenShotWnd',
      pid: 4321,
      signal: 'popup',
    });
    fireEvent.click(opacityBtn);
    fireEvent.keyDown(opacityBtn, { key: 'a', code: 'KeyA', altKey: true });

    await waitFor(() => {
      expect(screen.getByTestId('hotkey-external-conflict-dialog')).toBeTruthy();
    });
    // Scheme 1: live running process fingerprint shows WeChat.exe directly
    expect(screen.getByTestId('hotkey-ext-likely-owners').textContent).toContain('WeChat.exe');
    expect(screen.getByTestId('hotkey-ext-likely-owners').textContent).toContain('微信');
    expect(screen.getByTestId('hotkey-ext-conflict-use-suggested').textContent).toContain(
      'Ctrl+Alt+A',
    );

    // Scheme 2: user-initiated one-key-press owner locator identifies reacting app
    fireEvent.click(screen.getByTestId('hotkey-ext-locate-owner-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('hotkey-ext-captured-owner')).toBeTruthy();
    });
    expect(screen.getByTestId('hotkey-ext-captured-owner').textContent).toContain('WeChat.exe');
    expect(screen.getByTestId('hotkey-ext-captured-owner').textContent).toContain('微信截图');

    // Keep anyway -> commits binding and surfaces systemConflict banner + recheck button
    fireEvent.click(screen.getByTestId('hotkey-ext-conflict-keep'));
    await waitFor(() => {
      expect(screen.getByTestId('hotkeys-conflict-banner')).toBeTruthy();
      expect(screen.getByTestId('hotkey-toggleOpacity-conflict')).toBeTruthy();
      expect(screen.getByTestId('hotkeys-recheck-bindings')).toBeTruthy();
    });

    // External app releases Alt+A -> clicking Recheck clears the conflict banner
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.([]);
    fireEvent.click(screen.getByTestId('hotkeys-recheck-bindings'));
    await waitFor(() => {
      expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();
    });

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

    const appearanceTab = screen.getByTestId('tab-general-appearance');
    fireEvent.mouseDown(appearanceTab);
    fireEvent.click(appearanceTab);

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

    // Normalize "C:\\Windows\\NOTEPAD" -> "notepad.exe" (with at least one action enabled)
    fireEvent.change(screen.getByTestId('profile-exe-input'), {
      target: { value: 'C:\\Windows\\NOTEPAD' },
    });
    fireEvent.click(screen.getByTestId('profile-topmost-switch'));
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

  it('resets main scrollTop to 0 when switching pages and renders Toast in a floating fixed container', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    const scrollContainer = screen.getByTestId('settings-content-scroll');
    scrollContainer.scrollTop = 420;
    expect(scrollContainer.scrollTop).toBe(420);

    // Switching navigation page resets scrollTop back to 0.
    fireEvent.click(screen.getByTestId('nav-hover-toolbar'));
    expect(scrollContainer.scrollTop).toBe(0);

    // Triggering a toast renders inside a fixed non-blocking floating container.
    act(() => {
      useConfigStore.setState({
        toast: {
          id: 99,
          variant: 'success',
          title: '导出成功',
          message: '配置已导出',
        },
      });
    });

    const toastContainer = screen.getByTestId('app-toast-container');
    expect(toastContainer.className).toContain('fixed');
    expect(toastContainer.className).toContain('pointer-events-none');
  });

  it('polls runtime status silently every 2000ms while mounted and cleans up interval on unmount', async () => {
    vi.useFakeTimers();
    const statusSpy = vi.spyOn(ipcClient, 'getRuntimeStatus');
    try {
      const { unmount } = render(<App />);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(useConfigStore.getState().initialized).toBe(true);
      const callsAfterInit = statusSpy.mock.calls.length;

      await act(async () => {
        await vi.advanceTimersByTimeAsync(2000);
      });
      expect(statusSpy.mock.calls.length).toBe(callsAfterInit + 1);

      const callsBeforeUnmount = statusSpy.mock.calls.length;
      unmount();

      await act(async () => {
        await vi.advanceTimersByTimeAsync(6000);
      });
      expect(statusSpy.mock.calls.length).toBe(callsBeforeUnmount);
    } finally {
      vi.useRealTimers();
      statusSpy.mockRestore();
    }
  });

  it('enforces shader/acrylic mutual exclusion, blocks empty rules, and captures activeProfileSnapshot with pipCropNorm', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('nav-app-rules'));

    act(() => {
      useConfigStore.setState({
        runningApps: [
          {
            hwnd: 0x55aa,
            pid: 7777,
            exeName: 'obs64.exe',
            className: 'Qt5QWindowIcon',
            title: 'OBS Studio',
            iconDataUrl: null,
            activeProfileSnapshot: {
              topmost: true,
              opacityPercent: 72,
              clickThrough: false,
              shaderEffects: {
                smartDark: false,
                monochrome: false,
                paperTint: false,
                dimmer: false,
              },
              acrylicMode: true,
              spotlightEnabled: true,
              pipCropNorm: { x: 0.1, y: 0.15, width: 0.5, height: 0.4 },
            },
          },
        ],
      });
    });

    fireEvent.click(screen.getByTestId('app-rules-add-profile-btn'));

    // 1. Empty action rule is blocked with readable error
    fireEvent.change(screen.getByTestId('profile-exe-input'), {
      target: { value: 'calc.exe' },
    });
    fireEvent.click(screen.getByTestId('profile-save-btn'));
    expect(screen.getByRole('alert').textContent).toContain('至少勾选一项');

    // 2. Quick-fill from managed running app captures live state + acrylic + spotlight + PiP crop badge
    fireEvent.click(screen.getByTestId('profile-quick-fill-obs64.exe'));
    expect(screen.getByTestId('profile-topmost-switch').getAttribute('data-state')).toBe('checked');
    expect(screen.getByTestId('profile-acrylic-switch').getAttribute('data-state')).toBe('checked');
    expect(screen.getByTestId('profile-spotlight-switch').getAttribute('data-state')).toBe(
      'checked',
    );
    expect(screen.getByTestId('profile-draft-crop-badge').textContent).toContain('50%×40%');

    // 3. Toggling a shader ON automatically turns acrylicMode OFF (and multiple shaders can stack)
    fireEvent.click(screen.getByTestId('profile-shader-smart-dark-switch'));
    fireEvent.click(screen.getByTestId('profile-shader-paper-tint-switch'));
    expect(screen.getByTestId('profile-shader-smart-dark-switch').getAttribute('data-state')).toBe(
      'checked',
    );
    expect(screen.getByTestId('profile-shader-paper-tint-switch').getAttribute('data-state')).toBe(
      'checked',
    );
    expect(screen.getByTestId('profile-acrylic-switch').getAttribute('data-state')).toBe(
      'unchecked',
    );
    expect(screen.getByTestId('profile-spotlight-switch').getAttribute('data-state')).toBe(
      'checked',
    );

    // 4. Clearing the captured PiP crop removes the crop row
    fireEvent.click(screen.getByTestId('profile-clear-crop-btn'));
    expect(screen.queryByTestId('profile-draft-crop-row')).toBeNull();

    // Re-capture and save with crop intact
    fireEvent.click(screen.getByTestId('profile-quick-fill-obs64.exe'));
    fireEvent.click(screen.getByTestId('profile-save-btn'));

    await waitFor(() => {
      const saved = useConfigStore.getState().config.appRules.savedProfiles.find(
        (p) => p.exeName === 'obs64.exe',
      );
      expect(saved).toBeTruthy();
      expect(saved?.topmost).toBe(true);
      expect(saved?.opacityPercent).toBe(72);
      expect(saved?.acrylicMode).toBe(true);
      expect(saved?.spotlightEnabled).toBe(true);
      expect(saved?.shaderEffects).toEqual({
        smartDark: false,
        monochrome: false,
        paperTint: false,
        dimmer: false,
      });
      expect(saved?.pipCropNorm).toEqual({ x: 0.1, y: 0.15, width: 0.5, height: 0.4 });
    });
  });

  it('switches UI copy immediately between zh-CN and en-US when general.language changes', async () => {
    render(<App />);

    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    expect(screen.getByTestId('nav-general').textContent).toContain('常规与系统');
    expect(screen.getByTestId('nav-hover-toolbar').textContent).toContain('顶部工具栏');

    await act(async () => {
      await useConfigStore.getState().updateGeneral({ language: 'en-US' });
    });

    await waitFor(() => {
      expect(screen.getByTestId('nav-general').textContent).toContain('General & System');
      expect(screen.getByTestId('nav-hover-toolbar').textContent).toContain('Hover Toolbar');
      expect(screen.getByTestId('page-general').textContent).toContain('Startup & Privileges');
    });

    fireEvent.click(screen.getByTestId('nav-filters-focus'));
    expect(screen.getByTestId('page-filters-focus').textContent).toContain('Filters & Focus');

    await act(async () => {
      await useConfigStore.getState().updateGeneral({ language: 'zh-CN' });
    });

    await waitFor(() => {
      expect(screen.getByTestId('nav-general').textContent).toContain('常规与系统');
      expect(screen.getByTestId('page-filters-focus').textContent).toContain('护眼与专注');
    });

    await act(async () => {
      await useConfigStore.getState().updateGeneral({
        language: 'zh-TW',
        settingsTheme: 'dark',
        settingsAccent: 'emerald',
      });
    });

    await waitFor(() => {
      expect(document.documentElement.lang).toBe('zh-TW');
      expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
      expect(document.documentElement.getAttribute('data-accent')).toBe('emerald');
      expect(screen.getByTestId('nav-general').textContent).toContain('一般與系統');
    });

    await act(async () => {
      await useConfigStore.getState().updateGeneral({ language: 'ko-KR' });
    });

    await waitFor(() => {
      expect(screen.getByTestId('nav-general').textContent).toContain('일반 및 시스템');
    });

    await act(async () => {
      await useConfigStore.getState().updateGeneral({ language: 'de-DE' });
    });

    await waitFor(() => {
      expect(screen.getByTestId('nav-general').textContent).toContain('Allgemein & System');
    });
  });

  it('renders HotkeysMacrosPage and AppRulesPage without leftover Chinese text in en-US mode', async () => {
    const runningAppsSpy = vi.spyOn(ipcClient, 'listRunningApps').mockResolvedValue([
      {
        hwnd: 0x1001,
        pid: 4242,
        exeName: 'notepad.exe',
        className: 'Notepad',
        title: 'Untitled - Notepad',
        iconDataUrl: null,
      },
    ]);

    try {
      render(<App />);

      await waitFor(() => {
        expect(useConfigStore.getState().initialized).toBe(true);
      });

      await act(async () => {
        await useConfigStore.getState().updateGeneral({ language: 'en-US' });
      });

      const hanRegex = /[\u4e00-\u9fff]/;

      fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
      await waitFor(() => {
        const hotkeysText = screen.getByTestId('page-hotkeys-macros').textContent ?? '';
        expect(hotkeysText).toContain('Toggle Window TopMost');
        expect(hotkeysText).toContain('Untop All Windows');
        expect(hanRegex.test(hotkeysText)).toBe(false);
      });

      fireEvent.click(screen.getByTestId('nav-app-rules'));
      await waitFor(() => {
        const rulesText = screen.getByTestId('page-app-rules').textContent ?? '';
        expect(rulesText).toContain('No per-application rules saved yet');
        expect(hanRegex.test(rulesText)).toBe(false);
      });

      const exclusionsTab = screen.getByTestId('tab-exclusions');
      fireEvent.mouseDown(exclusionsTab);
      fireEvent.click(exclusionsTab);
      await waitFor(() => {
        const exclusionsText = screen.getByTestId('page-app-rules').textContent ?? '';
        expect(exclusionsText).toContain('Filter Engine Mode');
        expect(exclusionsText).toContain('Untitled - Notepad');
        expect(hanRegex.test(exclusionsText)).toBe(false);
      });

      const profilesTab = screen.getByTestId('tab-saved-profiles');
      fireEvent.mouseDown(profilesTab);
      fireEvent.click(profilesTab);
      fireEvent.click(screen.getByTestId('app-rules-add-profile-btn'));
      await waitFor(() => {
        const dialogText = screen.getByTestId('app-profile-dialog').textContent ?? '';
        expect(dialogText).toContain('Add App Rule');
        expect(dialogText).toContain('Auto Smart Dark (Shader)');
        expect(dialogText).toContain('Auto True Acrylic');
        expect(dialogText).toContain('Auto Focus Spotlight');
        expect(hanRegex.test(dialogText)).toBe(false);
      });
    } finally {
      runningAppsSpy.mockRestore();
    }
  });

  it('places wheel hotkeys directly under their feature hotkeys with inline step select and header prefs popover', async () => {
    render(<App />);
    await waitFor(() => {
      expect(screen.getByTestId('page-general')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
    await waitFor(() => {
      expect(screen.getByTestId('page-hotkeys-macros')).toBeTruthy();
    });

    // No standalone wheel tab and no cluttering banner box above the list
    expect(screen.queryByTestId('tab-hotkeys-wheel')).toBeNull();
    expect(screen.queryByTestId('wheel-global-controls')).toBeNull();

    const topmostTab = screen.getByTestId('tab-hotkeys-topmost');
    fireEvent.mouseDown(topmostTab);
    fireEvent.click(topmostTab);

    await waitFor(() => {
      expect(screen.queryByTestId('hotkeys-jump-opacity-steps')).toBeNull();
      expect(screen.getByTestId('hotkey-wheelOpacityCoarse-button')).toBeTruthy();
      expect(screen.getByTestId('wheel-step-wheelOpacityCoarse')).toBeTruthy();
      expect(screen.getByTestId('hotkey-wheelOpacityFine-button')).toBeTruthy();
      expect(screen.getByTestId('wheel-step-wheelOpacityFine')).toBeTruthy();
      expect(screen.getByTestId('opacity-step-opacityCoarseUp')).toBeTruthy();
      expect(screen.getByTestId('opacity-step-opacityCoarseDown')).toBeTruthy();
      expect(screen.getByTestId('opacity-step-opacityFineUp')).toBeTruthy();
      expect(screen.getByTestId('opacity-step-opacityFineDown')).toBeTruthy();
    });

    // Open compact header popover to toggle bubble visibility & trigger mode
    fireEvent.click(screen.getByTestId('wheel-prefs-trigger'));
    await waitFor(() => {
      expect(screen.getByTestId('wheel-prefs-popover')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('wheel-show-bubble-switch'));
    await waitFor(() => {
      expect(useConfigStore.getState().config.wheelAdjust.showBubble).toBe(false);
    });
    fireEvent.click(screen.getByTestId('wheel-trigger-mode-toggle'));
    await waitFor(() => {
      expect(useConfigStore.getState().config.wheelAdjust.triggerMode).toBe('toggle');
      expect(screen.getByTestId('wheel-idle-timeout-slider')).toBeTruthy();
    });

    // Filter/spotlight wheel rows sit directly under filters tab
    const filtersTab = screen.getByTestId('tab-hotkeys-filters');
    fireEvent.mouseDown(filtersTab);
    fireEvent.click(filtersTab);
    await waitFor(() => {
      expect(screen.getByTestId('hotkey-wheelPaperWarmthCoarse-button')).toBeTruthy();
      expect(screen.getByTestId('wheel-step-wheelPaperWarmthCoarse')).toBeTruthy();
      expect(screen.getByTestId('hotkey-wheelSpotlightSizeCoarse-button')).toBeTruthy();
    });
  });

  it('records modifier-only wheel shortcuts on key release while keeping standard hotkeys requiring a primary key', async () => {
    render(<App />);
    await waitFor(() => {
      expect(screen.getByTestId('page-general')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
    await waitFor(() => {
      expect(screen.getByTestId('page-hotkeys-macros')).toBeTruthy();
    });

    const topmostTab = screen.getByTestId('tab-hotkeys-topmost');
    fireEvent.mouseDown(topmostTab);
    fireEvent.click(topmostTab);

    const wheelBtn = await screen.findByTestId('hotkey-wheelOpacityCoarse-button');
    fireEvent.click(wheelBtn);
    expect(wheelBtn.getAttribute('aria-pressed')).toBe('true');

    // Hold Alt + Shift -> shows live preview, releasing commits Alt+Shift immediately
    fireEvent.keyDown(wheelBtn, { key: 'Alt', code: 'AltLeft', altKey: true });
    fireEvent.keyDown(wheelBtn, { key: 'Shift', code: 'ShiftLeft', altKey: true, shiftKey: true });
    expect(wheelBtn.textContent).toContain('Alt+Shift');

    fireEvent.keyUp(wheelBtn, { key: 'Shift', code: 'ShiftLeft', altKey: true, shiftKey: false });
    await waitFor(() => {
      expect(wheelBtn.getAttribute('aria-pressed')).toBe('false');
      expect(useConfigStore.getState().config.hotkeys.wheelOpacityCoarse).toBe('Alt+Shift');
      expect(wheelBtn.textContent).toContain('Alt+Shift');
    });

    // Standard toggle hotkey must NOT commit modifier-only on release
    const topmostBtn = screen.getByTestId('hotkey-toggleTopmost-button');
    const prevTopmost = useConfigStore.getState().config.hotkeys.toggleTopmost;
    fireEvent.click(topmostBtn);
    fireEvent.keyDown(topmostBtn, { key: 'Control', code: 'ControlLeft', ctrlKey: true });
    fireEvent.keyDown(topmostBtn, { key: 'Alt', code: 'AltLeft', ctrlKey: true, altKey: true });
    fireEvent.keyUp(topmostBtn, { key: 'Alt', code: 'AltLeft', ctrlKey: true, altKey: false });
    expect(topmostBtn.getAttribute('aria-pressed')).toBe('true');
    expect(useConfigStore.getState().config.hotkeys.toggleTopmost).toBe(prevTopmost);
    fireEvent.keyDown(topmostBtn, { key: 'Escape', code: 'Escape' });
    expect(topmostBtn.getAttribute('aria-pressed')).toBe('false');
  });

  it('clears overwritten internal owner when adopting suggested external alternative and hides invalid modifier-only swaps', async () => {
    render(<App />);
    await waitFor(() => {
      expect(useConfigStore.getState().initialized).toBe(true);
    });

    fireEvent.click(screen.getByTestId('nav-hotkeys-macros'));
    await waitFor(() => {
      expect(screen.getByTestId('page-hotkeys-macros')).toBeTruthy();
    });

    // 1. Give wheelOpacityCoarse a modifier-only chord (Alt+Shift), then collide with toggleTopmost (Alt+Z):
    //    Swap must be hidden because Alt+Shift is invalid for standard toggleTopmost.
    const wheelBtn = screen.getByTestId('hotkey-wheelOpacityCoarse-button');
    fireEvent.click(wheelBtn);
    fireEvent.keyDown(wheelBtn, { key: 'Alt', code: 'AltLeft', altKey: true });
    fireEvent.keyDown(wheelBtn, { key: 'Shift', code: 'ShiftLeft', altKey: true, shiftKey: true });
    fireEvent.keyUp(wheelBtn, { key: 'Shift', code: 'ShiftLeft', altKey: true, shiftKey: false });
    await waitFor(() => {
      expect(useConfigStore.getState().config.hotkeys.wheelOpacityCoarse).toBe('Alt+Shift');
    });

    fireEvent.click(wheelBtn);
    fireEvent.keyDown(wheelBtn, { key: 'z', code: 'KeyZ', altKey: true });
    expect(screen.getByTestId('hotkey-internal-conflict-dialog')).toBeTruthy();
    expect(screen.queryByTestId('hotkey-conflict-swap')).toBeNull();
    fireEvent.click(screen.getByTestId('hotkey-conflict-cancel'));

    // 2. Overwrite internal conflict (toggleOpacity -> Alt+Z) while Alt+Z is externally occupied,
    //    then choose "Use suggested alternative" -> must clear toggleTopmost and apply Ctrl+Alt+Z cleanly.
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.(['Alt+Z']);
    const opacityBtn = screen.getByTestId('hotkey-toggleOpacity-button');
    fireEvent.click(opacityBtn);
    fireEvent.keyDown(opacityBtn, { key: 'z', code: 'KeyZ', altKey: true });
    expect(screen.getByTestId('hotkey-internal-conflict-dialog')).toBeTruthy();
    fireEvent.click(screen.getByTestId('hotkey-conflict-overwrite'));

    await waitFor(() => {
      expect(screen.getByTestId('hotkey-external-conflict-dialog')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('hotkey-ext-conflict-use-suggested'));

    await waitFor(() => {
      expect(useConfigStore.getState().config.hotkeys.toggleTopmost).toBe('');
      expect(useConfigStore.getState().config.hotkeys.toggleOpacity).toBe('Ctrl+Alt+Z');
    });
    expect(screen.queryByTestId('hotkeys-conflict-banner')).toBeNull();
  });
});
