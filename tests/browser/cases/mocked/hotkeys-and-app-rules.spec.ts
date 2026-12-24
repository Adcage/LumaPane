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

  // 1. 快捷键内部冲突确认弹窗（互换/强制覆盖）与外部占用实时预检告警验证
  await page.getByTestId('nav-hotkeys-macros').click();
  await expect(page.getByTestId('page-hotkeys-macros')).toBeVisible();

  const toggleTopmostBtn = page.getByTestId('hotkey-toggleTopmost-button');
  const toggleOpacityBtn = page.getByTestId('hotkey-toggleOpacity-button');
  await expect(toggleTopmostBtn).toContainText('Alt+Z');
  await expect(toggleOpacityBtn).toContainText('Alt+A');
  await toggleOpacityBtn.click();
  await expect(toggleOpacityBtn).toHaveAttribute('aria-pressed', 'true');

  // 1a. 录制与 toggleTopmost 默认值相同的 Alt+Z，触发内部冲突确认弹窗
  await page.keyboard.press('Alt+KeyZ');
  const internalDialog = page.getByTestId('hotkey-internal-conflict-dialog');
  await expect(internalDialog).toBeVisible();
  await expect(internalDialog).toContainText('Alt+Z');

  await evidence.screenshot('hotkey-internal-conflict-dialog');

  // 点击“互换快捷键”验证原子互换且无冲突横幅
  await page.getByTestId('hotkey-conflict-swap').click();
  await expect(internalDialog).toBeHidden();
  await expect(toggleOpacityBtn).toContainText('Alt+Z');
  await expect(toggleTopmostBtn).toContainText('Alt+A');
  await expect(page.getByTestId('hotkeys-conflict-banner')).toBeHidden();

  // 再次对 toggleTopmost 录制 Alt+Z 并点击“强制覆盖”，清空原占有者 toggleOpacity
  await toggleTopmostBtn.click();
  await page.keyboard.press('Alt+KeyZ');
  await expect(internalDialog).toBeVisible();
  await page.getByTestId('hotkey-conflict-overwrite').click();
  await expect(internalDialog).toBeHidden();
  await expect(toggleTopmostBtn).toContainText('Alt+Z');
  await expect(toggleOpacityBtn).toContainText('点击录制快捷键');

  // 1b. 模拟外部程序（微信 WeChat.exe）运行并占用 Alt+A，验证方案1进程点名、方案2一键定位与全部决议分支
  await page.evaluate(() => {
    window.__LUMAPANE_MOCK_STATE__?.setSimulatedRunningExes?.(['WeChat.exe', 'notepad.exe']);
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.(['Alt+A']);
    window.__LUMAPANE_MOCK_STATE__?.setSimulatedCapturedOwner?.({
      detected: true,
      exeName: 'WeChat.exe',
      windowTitle: '微信截图遮罩',
      className: 'WeChatScreenShotWnd',
      pid: 4321,
      signal: 'popup',
    });
  });
  await toggleOpacityBtn.click();
  await page.keyboard.press('Alt+KeyA');

  const externalDialog = page.getByTestId('hotkey-external-conflict-dialog');
  await expect(externalDialog).toBeVisible();
  await expect(externalDialog).toContainText('Alt+A');
  await expect(page.getByTestId('hotkey-ext-likely-owners')).toContainText('WeChat.exe');
  await expect(page.getByTestId('hotkey-ext-likely-owners')).toContainText('微信');
  await expect(page.getByTestId('hotkey-ext-conflict-use-suggested')).toContainText('Ctrl+Alt+A');

  // 触发方案2“帮我定位占用软件”，验证定位成功卡片展示真实进程与弹窗标题
  await page.getByTestId('hotkey-ext-locate-owner-btn').click();
  const capturedOwnerCard = page.getByTestId('hotkey-ext-captured-owner');
  await expect(capturedOwnerCard).toBeVisible();
  await expect(capturedOwnerCard).toContainText('WeChat.exe');
  await expect(capturedOwnerCard).toContainText('微信截图遮罩');

  await evidence.screenshot('hotkey-external-conflict-dialog');

  // 路径 A：先验证“改用空闲推荐键 (Ctrl+Alt+A)”一键生效且无冲突告警
  await page.getByTestId('hotkey-ext-conflict-use-suggested').click();
  await expect(externalDialog).toBeHidden();
  await expect(toggleOpacityBtn).toContainText('Ctrl+Alt+A');
  await expect(page.getByTestId('hotkeys-conflict-banner')).toBeHidden();

  // 路径 B：再次录制被占用的 Alt+A，选择“仍然保留此绑定”后显示红色系统占用横幅、侧栏徽标与“重新检测绑定”按钮
  await toggleOpacityBtn.click();
  await page.keyboard.press('Alt+KeyA');
  await expect(externalDialog).toBeVisible();
  await page.getByTestId('hotkey-ext-conflict-keep').click();
  await expect(externalDialog).toBeHidden();

  const conflictBanner = page.getByTestId('hotkeys-conflict-banner');
  await expect(conflictBanner).toBeVisible();
  await expect(conflictBanner).toHaveAttribute('role', 'alert');
  await expect(conflictBanner).toContainText('已被系统或其他软件占用');

  const opacityConflictBubble = page.getByTestId('hotkey-toggleOpacity-conflict');
  await expect(opacityConflictBubble).toBeVisible();
  await expect(opacityConflictBubble).toHaveAttribute('role', 'alert');
  await expect(opacityConflictBubble).toContainText('占用');

  const sidebarConflictBadge = page.getByTestId('nav-hotkeys-conflict-badge');
  await expect(sidebarConflictBadge).toBeVisible();
  await expect(sidebarConflictBadge).toHaveText('1');
  const recheckBtn = page.getByTestId('hotkeys-recheck-bindings');
  await expect(recheckBtn).toBeVisible();

  await evidence.screenshot('hotkey-conflict-alert');

  // 路径 C：模拟外部程序关闭释放 Alt+A 后点击“重新检测绑定”，告警立即消失且保留 Alt+A
  await page.evaluate(() => {
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.([]);
  });
  await recheckBtn.click();
  await expect(conflictBanner).toBeHidden();
  await expect(sidebarConflictBadge).toBeHidden();
  await expect(toggleOpacityBtn).toContainText('Alt+A');

  // 路径 D：再次制造外部占用并验证“一键应用无冲突推荐方案”自动换绑为空闲键并清零告警
  await page.evaluate(() => {
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.(['Alt+A']);
  });
  await toggleOpacityBtn.click();
  await page.keyboard.press('Alt+KeyA');
  await expect(externalDialog).toBeVisible();
  await page.getByTestId('hotkey-ext-conflict-keep').click();
  await expect(conflictBanner).toBeVisible();

  const applyRecommendedBtn = page.getByTestId('hotkeys-apply-recommended');
  await expect(applyRecommendedBtn).toBeVisible();
  await applyRecommendedBtn.click();
  await expect(conflictBanner).toBeHidden();
  await expect(sidebarConflictBadge).toBeHidden();
  await expect(toggleOpacityBtn).toContainText('Ctrl+Alt+A');

  // 清理外部占用模拟并验证清空按钮仍正常可用
  await page.evaluate(() => {
    window.__LUMAPANE_MOCK_STATE__?.setSystemOccupiedHotkeys?.([]);
  });
  await page.getByTestId('hotkey-toggleOpacity-clear').click();
  await expect(toggleOpacityBtn).toContainText('点击录制快捷键');
  await expect(conflictBanner).toBeHidden();
  await expect(sidebarConflictBadge).toBeHidden();

  // 2. 运行中窗口一键拾取器加入与移除黑名单 + UX-16 规则互斥/防空校验
  await page.getByTestId('nav-app-rules').click();
  await expect(page.getByTestId('page-app-rules')).toBeVisible();

  await page.getByTestId('tab-saved-profiles').click();
  await page.getByTestId('app-rules-add-profile-btn').click();
  const profileDialog = page.getByTestId('app-profile-dialog');
  await expect(profileDialog).toBeVisible();
  await page.getByTestId('profile-exe-input').fill('code.exe');
  // 未勾选任何动作时拦截保存
  await page.getByTestId('profile-save-btn').click();
  await expect(profileDialog).toBeVisible();
  await expect(profileDialog.getByRole('alert')).toContainText('至少勾选一项');
  // 多选 Shader 滤镜与真·亚克力互斥切换，聚光灯正交叠加
  const smartDarkSwitch = page.getByTestId('profile-shader-smart-dark-switch');
  const paperTintSwitch = page.getByTestId('profile-shader-paper-tint-switch');
  const acrylicSwitch = page.getByTestId('profile-acrylic-switch');
  const spotlightSwitch = page.getByTestId('profile-spotlight-switch');
  await smartDarkSwitch.click();
  await paperTintSwitch.click();
  await expect(smartDarkSwitch).toHaveAttribute('data-state', 'checked');
  await expect(paperTintSwitch).toHaveAttribute('data-state', 'checked');
  await spotlightSwitch.click();
  await expect(spotlightSwitch).toHaveAttribute('data-state', 'checked');
  await acrylicSwitch.click();
  await expect(acrylicSwitch).toHaveAttribute('data-state', 'checked');
  await expect(smartDarkSwitch).toHaveAttribute('data-state', 'unchecked');
  await expect(paperTintSwitch).toHaveAttribute('data-state', 'unchecked');
  await expect(spotlightSwitch).toHaveAttribute('data-state', 'checked');
  await page.getByTestId('profile-cancel-btn').click();
  await expect(profileDialog).toBeHidden();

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
  await page.getByTestId('tab-general-appearance').click();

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
