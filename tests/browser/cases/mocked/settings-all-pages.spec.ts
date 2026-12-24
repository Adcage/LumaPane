import { defineBrowserCase, expect, test } from '../../fixtures/mocked';

export const caseMeta = defineBrowserCase({
  id: 'settings-all-pages-mocked',
  page: 'settings',
  feature: 'all-eight-modules',
  suite: 'mocked',
  write: false,
  devices: ['desktop'],
  description: '真实浏览器依次遍历八大设置模块，完成开关、滑块、卡片、@dnd-kit 拖拽排序及高清检查点截图取证',
});

async function dragSliderToRatio(
  page: {
    getByTestId: (testId: string) => {
      scrollIntoViewIfNeeded: () => Promise<void>;
      boundingBox: () => Promise<{ x: number; y: number; width: number; height: number } | null>;
      getByRole: (role: 'slider') => {
        getAttribute: (name: string) => Promise<string | null>;
        boundingBox: () => Promise<{ x: number; y: number; width: number; height: number } | null>;
      };
    };
    mouse: {
      move: (x: number, y: number, options?: { steps?: number }) => Promise<void>;
      down: () => Promise<void>;
      up: () => Promise<void>;
    };
  },
  sliderTestId: string,
  ratio: number,
): Promise<{ before: string | null; after: string | null }> {
  const slider = page.getByTestId(sliderTestId);
  await slider.scrollIntoViewIfNeeded();
  const thumb = slider.getByRole('slider');
  const before = await thumb.getAttribute('aria-valuenow');

  const sliderBox = await slider.boundingBox();
  const thumbBox = await thumb.boundingBox();
  expect(sliderBox).not.toBeNull();
  expect(thumbBox).not.toBeNull();

  const startX = thumbBox!.x + thumbBox!.width / 2;
  const startY = thumbBox!.y + thumbBox!.height / 2;
  const clampedRatio = Math.max(0.05, Math.min(0.95, ratio));
  const targetX = sliderBox!.x + sliderBox!.width * clampedRatio;

  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(targetX, startY, { steps: 10 });
  await page.mouse.up();

  const after = await thumb.getAttribute('aria-valuenow');
  return { before, after };
}

test('settings-all-pages-mocked', async ({ page, evidence, diagnostics }) => {
  await page.goto('/');

  // 1. 常规与系统（General）
  await expect(page.getByTestId('page-general')).toBeVisible();

  const launchSwitch = page.getByTestId('general-launch-at-startup');
  await expect(launchSwitch).toHaveAttribute('data-state', 'unchecked');
  await launchSwitch.click();
  await expect(launchSwitch).toHaveAttribute('data-state', 'checked');

  const fullscreenSwitch = page.getByTestId('general-pause-fullscreen');
  await expect(fullscreenSwitch).toHaveAttribute('data-state', 'checked');
  await fullscreenSwitch.click();
  await expect(fullscreenSwitch).toHaveAttribute('data-state', 'unchecked');

  await page.getByTestId('general-export-json-btn').click();
  const exportDialog = page.getByTestId('json-config-dialog');
  await expect(exportDialog).toBeVisible();
  const exportedRaw = await page.getByTestId('json-export-textarea').inputValue();
  const exportedJson = JSON.parse(exportedRaw) as {
    schemaVersion?: number;
    general?: { launchAtStartup?: boolean; pauseInFullscreen?: boolean };
  };
  expect(exportedJson.schemaVersion).toBe(1);
  expect(exportedJson.general?.launchAtStartup).toBe(true);
  expect(exportedJson.general?.pauseInFullscreen).toBe(false);
  await page.keyboard.press('Escape');
  await expect(exportDialog).toBeHidden();

  await evidence.screenshot('01-general-page');

  // 2. 顶部工具栏（Hover Toolbar）
  await page.getByTestId('nav-hover-toolbar').click();
  await expect(page.getByTestId('page-hover-toolbar')).toBeVisible();
  await expect(page.getByTestId('toolbar-trigger-topEdgeClick')).toHaveAttribute(
    'aria-checked',
    'true',
  );
  await expect(page.getByTestId('toolbar-preview-mock-stage')).toHaveAttribute(
    'data-trigger-mode',
    'topEdgeClick',
  );
  await expect(page.getByTestId('toolbar-preview-mock-top-edge-trigger')).toBeVisible();

  const triggerCenter = page.getByTestId('toolbar-trigger-centerArrow');
  await triggerCenter.click();
  await expect(triggerCenter).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('toolbar-preview-mock-stage')).toHaveAttribute(
    'data-trigger-mode',
    'centerArrow',
  );
  await expect(page.getByTestId('toolbar-preview-mock-center-trigger')).toBeVisible();
  await expect(page.getByTestId('toolbar-preview-mock-top-edge-trigger')).toBeHidden();
  await evidence.screenshot('02a-hover-toolbar-center-arrow');

  const triggerMinimize = page.getByTestId('toolbar-trigger-minimizeButton');
  await triggerMinimize.click();
  await expect(triggerMinimize).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('toolbar-preview-mock-stage')).toHaveAttribute(
    'data-trigger-mode',
    'minimizeButton',
  );
  await expect(page.getByTestId('toolbar-preview-mock-center-trigger')).toBeHidden();

  const themeAccent = page.getByTestId('toolbar-theme-accent');
  await themeAccent.click();
  await expect(themeAccent).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByTestId('toolbar-preview-mock-stage')).toHaveAttribute(
    'data-theme',
    'accent',
  );

  const toolbarRows = page.locator('[data-testid^="toolbar-item-"]');
  const orderBefore = await toolbarRows.evaluateAll((els) =>
    els.map((el) => el.getAttribute('data-testid')),
  );
  expect(orderBefore[0]).toBe('toolbar-item-pip');

  const dragHandle = page.getByTestId('toolbar-drag-pip');
  const dropTarget = page.getByTestId('toolbar-item-topmost');
  await dragHandle.scrollIntoViewIfNeeded();
  await dropTarget.scrollIntoViewIfNeeded();
  const handleBox = await dragHandle.boundingBox();
  const targetBox = await dropTarget.boundingBox();
  expect(handleBox).not.toBeNull();
  expect(targetBox).not.toBeNull();

  const dragStartX = handleBox!.x + handleBox!.width / 2;
  const dragStartY = handleBox!.y + handleBox!.height / 2;
  const dragEndX = dragStartX;
  const dragEndY = targetBox!.y + targetBox!.height * 0.75;

  await page.mouse.move(dragStartX, dragStartY);
  await page.mouse.down();
  await page.mouse.move(dragStartX, dragStartY + 10, { steps: 3 });
  await page.mouse.move(dragEndX, dragEndY, { steps: 14 });
  await page.mouse.up();

  await expect
    .poll(async () =>
      toolbarRows.evaluateAll((els) => els.map((el) => el.getAttribute('data-testid'))),
    )
    .not.toEqual(orderBefore);

  const glassSwitch = page.getByTestId('toolbar-switch-glass');
  await glassSwitch.click();
  await expect(glassSwitch).toHaveAttribute('data-state', 'unchecked');
  await expect(page.getByTestId('toolbar-preview-mock-capsule-glass')).toBeHidden();

  const hoverDelayChange = await dragSliderToRatio(page, 'toolbar-hover-delay-slider', 0.65);
  expect(hoverDelayChange.after).not.toBe(hoverDelayChange.before);

  await evidence.screenshot('02-hover-toolbar-page');

  // 3. 置顶与透明度（TopMost & Opacity）
  await page.getByTestId('nav-topmost-opacity').click();
  await expect(page.getByTestId('page-topmost-opacity')).toBeVisible();
  const borderPreview = page.getByTestId('topmost-border-preview');
  await expect(borderPreview).toBeVisible();

  const borderColorBefore = await borderPreview.evaluate(
    (el) => window.getComputedStyle(el).borderTopColor,
  );
  await page.getByTestId('topmost-border-color-popover-trigger').click();
  await expect(page.getByText('Win11 主题色板')).toBeVisible();
  await page.getByRole('button', { name: '琥珀金' }).click();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('topmost-border-color-hex-input')).toHaveValue('#F59E0B');

  await expect(borderPreview).toHaveCSS('border-top-color', /245,\s*158,\s*11/);
  const borderColorAfter = await borderPreview.evaluate(
    (el) => window.getComputedStyle(el).borderTopColor,
  );
  expect(borderColorAfter).not.toBe(borderColorBefore);

  const borderWidthChange = await dragSliderToRatio(page, 'topmost-border-width-slider', 0.72);
  expect(borderWidthChange.after).not.toBe(borderWidthChange.before);

  const opacityChange = await dragSliderToRatio(page, 'opacity-default-slider', 0.35);
  expect(opacityChange.after).not.toBe(opacityChange.before);

  const pauseMaxSwitch = page.getByTestId('topmost-pause-maximized');
  await expect(pauseMaxSwitch).toHaveAttribute('data-state', 'checked');
  await pauseMaxSwitch.click();
  await expect(pauseMaxSwitch).toHaveAttribute('data-state', 'unchecked');

  await evidence.screenshot('03-topmost-opacity-page');

  // 4. 画中画与裁剪（PiP & Crop）
  await page.getByTestId('nav-pip-crop').click();
  await expect(page.getByTestId('page-pip-crop')).toBeVisible();

  const smartDragSwitch = page.getByTestId('pip-smart-drag');
  await expect(smartDragSwitch).toHaveAttribute('data-state', 'checked');
  await smartDragSwitch.click();
  await expect(smartDragSwitch).toHaveAttribute('data-state', 'unchecked');

  const pipAutoMoveSwitch = page.getByTestId('pip-auto-move');
  await expect(pipAutoMoveSwitch).toHaveAttribute('data-state', 'unchecked');
  await pipAutoMoveSwitch.click();
  await expect(pipAutoMoveSwitch).toHaveAttribute('data-state', 'checked');

  const hoverZoomChange = await dragSliderToRatio(page, 'pip-hover-zoom-slider', 0.78);
  expect(hoverZoomChange.after).not.toBe(hoverZoomChange.before);

  const magnifierSwitch = page.getByTestId('pip-magnifier-enabled');
  await magnifierSwitch.click();
  await expect(magnifierSwitch).toHaveAttribute('data-state', 'checked');

  const magnifierZoomChange = await dragSliderToRatio(page, 'pip-magnifier-zoom-slider', 0.75);
  expect(magnifierZoomChange.after).not.toBe(magnifierZoomChange.before);

  await evidence.screenshot('04-pip-crop-page');

  // 5. 悬浮锚点（Anchors）
  await page.getByTestId('nav-anchors').click();
  await expect(page.getByTestId('page-anchors')).toBeVisible();

  const dockRight = page.getByTestId('anchors-dock-right');
  await dockRight.click();
  await expect(dockRight).toHaveAttribute('aria-checked', 'true');

  const scaleZOrderSwitch = page.getByTestId('anchors-scale-zorder');
  await scaleZOrderSwitch.click();
  await expect(scaleZOrderSwitch).toHaveAttribute('data-state', 'unchecked');

  const anchorsAutoMoveSwitch = page.getByTestId('anchors-auto-move');
  await anchorsAutoMoveSwitch.click();
  await expect(anchorsAutoMoveSwitch).toHaveAttribute('data-state', 'checked');

  const maxCountChange = await dragSliderToRatio(page, 'anchors-max-count-slider', 0.68);
  expect(maxCountChange.after).not.toBe(maxCountChange.before);

  const middleClickTrigger = page.getByTestId('anchors-middle-click-select');
  await middleClickTrigger.scrollIntoViewIfNeeded();
  await middleClickTrigger.click();
  await page.getByRole('option', { name: '最小化原窗口' }).click();
  await expect(middleClickTrigger).toContainText('最小化原窗口');

  await evidence.screenshot('05-anchors-page');

  // 6. 暗黑与毛玻璃（Dark & Glass）
  await page.getByTestId('nav-dark-glass').click();
  await expect(page.getByTestId('page-dark-glass')).toBeVisible();
  await expect(page.getByTestId('gpu-diagnostic-card')).toBeVisible();

  const preserveImagesSwitch = page.getByTestId('filters-dark-preserve-images');
  await preserveImagesSwitch.click();
  await expect(preserveImagesSwitch).toHaveAttribute('data-state', 'unchecked');

  const blurChange = await dragSliderToRatio(page, 'filters-glass-blur-slider', 0.7);
  expect(blurChange.after).not.toBe(blurChange.before);

  const bgChange = await dragSliderToRatio(page, 'filters-glass-bg-slider', 0.25);
  expect(bgChange.after).not.toBe(bgChange.before);

  const textChange = await dragSliderToRatio(page, 'filters-glass-text-slider', 0.6);
  expect(textChange.after).not.toBe(textChange.before);

  const imageChange = await dragSliderToRatio(page, 'filters-glass-image-slider', 0.5);
  expect(imageChange.after).not.toBe(imageChange.before);

  await evidence.screenshot('06-dark-glass-page');

  // 7. 快捷键与批量宏（Hotkeys & Macros）
  await page.getByTestId('nav-hotkeys-macros').click();
  await expect(page.getByTestId('page-hotkeys-macros')).toBeVisible();

  const expectedHotkeys = [
    'toggleTopmost',
    'toggleOpacity',
    'toggleClickThrough',
    'togglePip',
    'togglePipInteract',
    'startPipCrop',
    'toggleDark',
    'toggleGlass',
    'toggleAnchor',
    'batchShrinkAll',
    'batchMinimizeAllPip',
    'batchExitAllPip',
    'batchUntopAll',
    'batchToggleAnchors',
  ];
  for (const action of expectedHotkeys) {
    await expect(page.getByTestId(`hotkey-${action}`)).toBeVisible();
  }

  const runUntopAllBtn = page.getByTestId('macro-run-untopAll');
  await runUntopAllBtn.scrollIntoViewIfNeeded();
  await runUntopAllBtn.click();
  const toast = page.getByTestId('app-toast');
  await expect(toast).toBeVisible();
  await expect(toast).toContainText('一键解除全部置顶');
  // UX-11: 验证 Toast 容器采用右上角 fixed 悬浮定位不占位
  const toastPosition = await page
    .getByTestId('app-toast-container')
    .evaluate((el) => window.getComputedStyle(el).position);
  expect(toastPosition).toBe('fixed');

  await evidence.screenshot('07-hotkeys-macros-page');

  // 8. 应用规则与黑白名单（App Rules）+ UX-12 切页自动滚回顶部
  await page.getByTestId('nav-app-rules').click();
  await expect(page.getByTestId('page-app-rules')).toBeVisible();
  const scrollTopAfterNav = await page
    .getByTestId('settings-content-scroll')
    .evaluate((el) => el.scrollTop);
  expect(scrollTopAfterNav).toBe(0);

  await page.getByTestId('app-rules-add-profile-btn').click();
  const profileDialog = page.getByTestId('app-profile-dialog');
  await expect(profileDialog).toBeVisible();
  await page.getByTestId('profile-exe-input').fill('notepad.exe');
  const profileTopmost = page.getByTestId('profile-topmost-switch');
  await profileTopmost.click();
  await expect(profileTopmost).toHaveAttribute('data-state', 'checked');
  await page.getByTestId('profile-save-btn').click();
  await expect(profileDialog).toBeHidden();

  const savedProfileRow = page.locator('[data-testid^="saved-profile-row-"]').first();
  await expect(savedProfileRow).toBeVisible();
  await expect(savedProfileRow).toContainText('notepad.exe');
  await expect(savedProfileRow).toContainText('置顶');

  await page.getByTestId('tab-exclusions').click();
  await expect(page.getByTestId('running-app-picker')).toBeVisible();

  await evidence.screenshot('08-app-rules-page');

  diagnostics.assertClean();
});
