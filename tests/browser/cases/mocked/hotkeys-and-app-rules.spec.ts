import { defineBrowserCase, expect, test } from '../../fixtures/mocked';

export const caseMeta = defineBrowserCase({
  id: 'hotkeys-and-app-rules-mocked',
  page: 'settings',
  feature: 'conflict-picker-confirm',
  suite: 'mocked',
  write: false,
  devices: ['desktop'],
  description: '验证快捷键冲突红色气泡告警、运行中窗口一键拾取加入黑白名单及恢复默认二次确认弹窗',
});

test('hotkeys-and-app-rules-mocked', async ({ page, evidence, diagnostics }) => {
  await page.goto('/');
  await expect(page.getByTestId('page-general')).toBeVisible();

  // 1. 快捷键冲突红色气泡告警与侧栏徽标验证
  await page.getByTestId('nav-hotkeys-macros').click();
  await expect(page.getByTestId('page-hotkeys-macros')).toBeVisible();

  const toggleOpacityBtn = page.getByTestId('hotkey-toggleOpacity-button');
  await expect(toggleOpacityBtn).toContainText('Alt+A');
  await toggleOpacityBtn.click();
  await expect(toggleOpacityBtn).toHaveAttribute('aria-pressed', 'true');

  // 录制与 toggleTopmost 默认值相同的 Alt+Z，触发内部重复冲突
  await page.keyboard.press('Alt+KeyZ');

  const conflictBanner = page.getByTestId('hotkeys-conflict-banner');
  await expect(conflictBanner).toBeVisible();
  await expect(conflictBanner).toHaveAttribute('role', 'alert');
  await expect(conflictBanner).toContainText('内部重复绑定');

  const opacityConflictBubble = page.getByTestId('hotkey-toggleOpacity-conflict');
  await expect(opacityConflictBubble).toBeVisible();
  await expect(opacityConflictBubble).toHaveAttribute('role', 'alert');
  await expect(opacityConflictBubble).toContainText('冲突');

  const sidebarConflictBadge = page.getByTestId('nav-hotkeys-conflict-badge');
  await expect(sidebarConflictBadge).toBeVisible();
  await expect(sidebarConflictBadge).toHaveText('2');

  await evidence.screenshot('hotkey-conflict-alert');

  // 清空冲突项后红色告警与侧栏徽标立即解除
  await page.getByTestId('hotkey-toggleOpacity-clear').click();
  await expect(toggleOpacityBtn).toContainText('点击录制快捷键');
  await expect(conflictBanner).toBeHidden();
  await expect(sidebarConflictBadge).toBeHidden();

  // 2. 运行中窗口一键拾取器加入与移除黑名单
  await page.getByTestId('nav-app-rules').click();
  await expect(page.getByTestId('page-app-rules')).toBeVisible();
  await page.getByTestId('tab-exclusions').click();
  await expect(page.getByTestId('running-app-picker')).toBeVisible();

  const pickNotepadBtn = page.getByTestId('pick-app-notepad.exe');
  await expect(pickNotepadBtn).toBeVisible();
  await expect(pickNotepadBtn).toBeEnabled();
  await pickNotepadBtn.click();

  const notepadExclusionItem = page.getByTestId('exclusion-item-notepad.exe');
  await expect(notepadExclusionItem).toBeVisible();
  await expect(pickNotepadBtn).toBeDisabled();

  await evidence.screenshot('app-rules-blacklist-picked');

  await page.getByTestId('exclusion-remove-notepad.exe').click();
  await expect(notepadExclusionItem).toBeHidden();
  await expect(pickNotepadBtn).toBeEnabled();

  // 3. 恢复出厂默认二次确认弹窗（ConfirmDialog）与全量配置重置
  await page.getByTestId('nav-general').click();
  await expect(page.getByTestId('page-general')).toBeVisible();

  await page.getByTestId('general-reset-config-btn').click();
  const confirmDialog = page.getByTestId('confirm-reset-config');
  await expect(confirmDialog).toBeVisible();
  await expect(confirmDialog).toHaveAttribute('role', 'dialog');
  await expect(confirmDialog).toContainText('确认恢复出厂默认配置');
  await expect(confirmDialog).toContainText('无法撤销');

  await evidence.screenshot('factory-reset-confirm-dialog');

  await page.getByTestId('confirm-reset-config-confirm').click();
  await expect(confirmDialog).toBeHidden();

  await page.getByTestId('nav-hotkeys-macros').click();
  await expect(page.getByTestId('hotkey-toggleOpacity-button')).toContainText('Alt+A');
  await expect(page.getByTestId('hotkeys-conflict-banner')).toBeHidden();

  diagnostics.assertClean();
});
