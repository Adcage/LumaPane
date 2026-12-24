import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  TOOLBAR_BUTTON_IDS,
  ipcClient,
  type RunningAppInfo,
  type ToolbarButtonItem,
} from '@/lib/ipc';
import { AdminStatusBadge } from './AdminStatusBadge';
import { ColorSwatchPicker } from './ColorSwatchPicker';
import { ConfirmDialog } from './ConfirmDialog';
import { HotkeyRecorder } from './HotkeyRecorder';
import { RunningAppPicker } from './RunningAppPicker';
import { ToolbarPreviewMock } from './ToolbarPreviewMock';

afterEach(() => {
  cleanup();
});

describe('HotkeyRecorder', () => {
  it('enters recording mode, captures canonical combo, supports Esc cancel and clear', () => {
    const onChange = vi.fn();

    render(
      <HotkeyRecorder
        action="toggleTopmost"
        label="切换窗口置顶"
        description="将当前前台窗口固定在最前端"
        value="Alt+Z"
        onChange={onChange}
        testId="hotkey-toggleTopmost"
      />,
    );

    const recordBtn = screen.getByTestId('hotkey-toggleTopmost-button');
    expect(recordBtn.textContent).toContain('Alt+Z');

    // Start recording and press Esc -> cancels without calling onChange
    fireEvent.click(recordBtn);
    expect(recordBtn.textContent).toContain('请按下组合键');
    fireEvent.keyDown(recordBtn, { key: 'Escape', code: 'Escape' });
    expect(onChange).not.toHaveBeenCalled();
    expect(recordBtn.textContent).toContain('Alt+Z');

    // Start recording and press bare letter -> stays recording with gentle hint
    fireEvent.click(recordBtn);
    fireEvent.keyDown(recordBtn, { key: 'k', code: 'KeyK' });
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByText(/修饰键/)).toBeTruthy();

    // Press Ctrl+Shift+K -> formats canonical Ctrl+Shift+K
    fireEvent.keyDown(recordBtn, {
      key: 'K',
      code: 'KeyK',
      ctrlKey: true,
      shiftKey: true,
    });
    expect(onChange).toHaveBeenCalledWith('Ctrl+Shift+K');

    // Click clear button -> emits empty string
    fireEvent.click(screen.getByTestId('hotkey-toggleTopmost-clear'));
    expect(onChange).toHaveBeenCalledWith('');
  });

  it('exits recording state cleanly when disabled becomes true', () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <HotkeyRecorder
        action="toggleTopmost"
        label="切换窗口置顶"
        value="Alt+Z"
        onChange={onChange}
        testId="hotkey-disable-test"
      />,
    );

    const recordBtn = screen.getByTestId('hotkey-disable-test-button');
    fireEvent.click(recordBtn);
    expect(recordBtn.getAttribute('aria-pressed')).toBe('true');

    rerender(
      <HotkeyRecorder
        action="toggleTopmost"
        label="切换窗口置顶"
        value="Alt+Z"
        disabled
        onChange={onChange}
        testId="hotkey-disable-test"
      />,
    );

    expect(recordBtn.getAttribute('aria-pressed')).toBe('false');
    expect(recordBtn.textContent).toContain('Alt+Z');

    rerender(
      <HotkeyRecorder
        action="toggleTopmost"
        label="切换窗口置顶"
        value="Alt+Z"
        disabled={false}
        onChange={onChange}
        testId="hotkey-disable-test"
      />,
    );
    expect(recordBtn.getAttribute('aria-pressed')).toBe('false');
  });

  it('displays prominent red conflict badge for internalConflict and systemConflict', () => {
    const { rerender } = render(
      <HotkeyRecorder
        action="toggleOpacity"
        label="切换窗口透明度"
        value="Alt+Z"
        bindState={{
          status: 'internalConflict',
          canonical: 'Alt+Z',
          conflictsWith: ['toggleTopmost'],
          message: '快捷键 Alt+Z 与「切换窗口置顶」冲突',
        }}
        onChange={vi.fn()}
        testId="hotkey-toggleOpacity"
      />,
    );

    const conflictBadge = screen.getByTestId('hotkey-toggleOpacity-conflict');
    expect(conflictBadge.textContent).toContain('切换窗口置顶');

    rerender(
      <HotkeyRecorder
        action="toggleOpacity"
        label="切换窗口透明度"
        value="Ctrl+Alt+P"
        bindState={{
          status: 'systemConflict',
          canonical: 'Ctrl+Alt+P',
          message: '快捷键 Ctrl+Alt+P 已被系统占用',
        }}
        onChange={vi.fn()}
        testId="hotkey-toggleOpacity"
      />,
    );

    expect(screen.getByTestId('hotkey-toggleOpacity-conflict').textContent).toContain('已被系统占用');
  });

  it('suspends global hotkeys while recording and resumes on cancel, capture, blur, and unmount', () => {
    const spy = vi.spyOn(ipcClient, 'setHotkeysSuspended').mockResolvedValue();
    const onChange = vi.fn();

    const { unmount } = render(
      <HotkeyRecorder
        action="toggleTopmost"
        label="切换窗口置顶"
        value="Alt+Z"
        onChange={onChange}
        testId="hotkey-suspend-test"
      />,
    );

    const recordBtn = screen.getByTestId('hotkey-suspend-test-button');
    expect(spy).not.toHaveBeenCalled();

    // Start recording -> suspend(true), press Esc -> suspend(false)
    fireEvent.click(recordBtn);
    expect(spy).toHaveBeenLastCalledWith(true);
    fireEvent.keyDown(recordBtn, { key: 'Escape', code: 'Escape' });
    expect(spy).toHaveBeenLastCalledWith(false);

    // Start recording -> capture combo -> suspend(false)
    fireEvent.click(recordBtn);
    expect(spy).toHaveBeenLastCalledWith(true);
    fireEvent.keyDown(recordBtn, { key: 'K', code: 'KeyK', ctrlKey: true, altKey: true });
    expect(onChange).toHaveBeenCalledWith('Ctrl+Alt+K');
    expect(spy).toHaveBeenLastCalledWith(false);

    // Start recording -> blur -> suspend(false)
    fireEvent.click(recordBtn);
    expect(spy).toHaveBeenLastCalledWith(true);
    fireEvent.blur(recordBtn);
    expect(spy).toHaveBeenLastCalledWith(false);

    // Start recording -> unmount -> suspend(false)
    fireEvent.click(recordBtn);
    expect(spy).toHaveBeenLastCalledWith(true);
    unmount();
    expect(spy).toHaveBeenLastCalledWith(false);

    spy.mockRestore();
  });
});

describe('ConfirmDialog', () => {
  it('renders modal content when open and triggers onConfirm / onOpenChange', () => {
    const onConfirm = vi.fn();
    const onOpenChange = vi.fn();

    render(
      <ConfirmDialog
        open
        onOpenChange={onOpenChange}
        title="重置全部配置"
        description="所有窗口置顶、快捷键与应用规则将恢复为默认值，此操作不可撤销。"
        confirmLabel="确认重置"
        cancelLabel="取消"
        variant="destructive"
        onConfirm={onConfirm}
        testId="confirm-reset"
      />,
    );

    expect(screen.getByText('重置全部配置')).toBeTruthy();
    expect(screen.getByText(/此操作不可撤销/)).toBeTruthy();

    fireEvent.click(screen.getByTestId('confirm-reset-confirm'));
    expect(onConfirm).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId('confirm-reset-cancel'));
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });
});

describe('ColorSwatchPicker', () => {
  it('selects preset swatches and validates hex input live', () => {
    const onChange = vi.fn();

    render(<ColorSwatchPicker value="#3B82F6" onChange={onChange} testId="border-color" />);

    fireEvent.click(screen.getByTestId('color-swatch-10b981'));
    expect(onChange).toHaveBeenCalledWith('#10B981');

    const hexInput = screen.getByTestId('border-color-hex-input') as HTMLInputElement;
    fireEvent.change(hexInput, { target: { value: '#ZZZZZZ' } });
    expect(screen.getByText(/格式无效/)).toBeTruthy();

    fireEvent.change(hexInput, { target: { value: '#ef4444' } });
    expect(onChange).toHaveBeenCalledWith('#EF4444');
  });
});

describe('ToolbarPreviewMock', () => {
  it('toggles visibility and reorders toolbar buttons via accessible controls', () => {
    const buttons: ToolbarButtonItem[] = TOOLBAR_BUTTON_IDS.map((id) => ({ id, visible: true }));
    const onButtonsChange = vi.fn();

    render(
      <ToolbarPreviewMock
        triggerMode="topEdgeClick"
        theme="dark"
        buttons={buttons}
        onButtonsChange={onButtonsChange}
      />,
    );

    expect(screen.getByTestId('toolbar-preview-mock-top-edge-trigger')).toBeTruthy();
    expect(screen.getByTestId('toolbar-drag-pip')).toBeTruthy();
    fireEvent.click(screen.getByTestId('toolbar-switch-pip'));
    expect(onButtonsChange).toHaveBeenCalledWith(
      expect.arrayContaining([expect.objectContaining({ id: 'pip', visible: false })]),
    );

    fireEvent.click(screen.getByTestId('toolbar-move-down-pip'));
    const reordered = onButtonsChange.mock.calls[1][0] as ToolbarButtonItem[];
    expect(reordered[0].id).toBe('dark');
    expect(reordered[1].id).toBe('pip');
  });
});

describe('RunningAppPicker & AdminStatusBadge', () => {
  it('filters running apps, marks existing entries, and picks new apps', () => {
    const apps: RunningAppInfo[] = [
      {
        hwnd: 1,
        pid: 1001,
        exeName: 'Code.exe',
        className: 'Chrome_WidgetWin_1',
        title: 'Visual Studio Code',
        iconDataUrl: null,
      },
      {
        hwnd: 2,
        pid: 1002,
        exeName: 'cs2.exe',
        className: 'SDL_app',
        title: 'Counter-Strike 2',
        iconDataUrl: null,
      },
    ];
    const onPick = vi.fn();
    const onRefresh = vi.fn();

    render(
      <RunningAppPicker
        apps={apps}
        existingExeNames={['cs2.exe']}
        onPick={onPick}
        onRefresh={onRefresh}
      />,
    );

    const existingBtn = screen.getByTestId('pick-app-cs2.exe') as HTMLButtonElement;
    expect(existingBtn.disabled).toBe(true);

    const newBtn = screen.getByTestId('pick-app-code.exe') as HTMLButtonElement;
    expect(newBtn.disabled).toBe(false);
    fireEvent.click(newBtn);
    expect(onPick).toHaveBeenCalledWith(apps[0]);
  });

  it('shows elevated and standard UIPI states with optional admin restart button', () => {
    const onRestart = vi.fn();
    const { rerender } = render(
      <AdminStatusBadge isElevated={false} onRequestAdminRestart={onRestart} />,
    );

    expect(screen.getByText(/标准用户权限/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /立即以管理员重启/ }));
    expect(onRestart).toHaveBeenCalledTimes(1);

    rerender(<AdminStatusBadge isElevated />);
    expect(screen.getByText(/管理员权限运行中/)).toBeTruthy();
  });
});
