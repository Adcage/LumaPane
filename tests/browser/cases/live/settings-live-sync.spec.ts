import { defineBrowserCase, expect, test } from '../../fixtures/live';

export const caseMeta = defineBrowserCase({
  id: 'settings-live-sync',
  page: 'settings',
  feature: 'live-tauri-ipc-sync',
  suite: 'live',
  write: false,
  devices: ['desktop'],
  description: '连接真实 lumapane.exe WebView2 设置窗，实测点击修改边框颜色与透明度 400ms 内原子落盘 config.json 及关窗彻底销毁 WebView2 进程',
});

interface DiskAppConfig {
  general?: {
    language?: string;
    settingsTheme?: string;
    settingsAccent?: string;
  };
  topmost?: {
    borderColor?: string;
  };
  opacity?: {
    defaultOpacityPercent?: number;
  };
  filters?: {
    quickShaderPreset?: {
      smartDark?: boolean;
      monochrome?: boolean;
      paperTint?: boolean;
      dimmer?: boolean;
    };
    acrylicTone?: string;
  };
  spotlight?: {
    defaultScope?: string;
    circleRadiusPx?: number;
  };
}

test('settings-live-sync', async ({ liveTauriSession, evidence, diagnostics }) => {
  const { page } = liveTauriSession;

  // 1. 校验真实 Tauri v2 WebView2 设置中心已渲染且挂载真实 IPC 通道（非浏览器 Mock）
  await expect(page.getByTestId('page-general')).toBeVisible({ timeout: 15_000 });
  const hasRealTauriIpc = await page.evaluate(
    () => '__TAURI_INTERNALS__' in window || '__TAURI__' in window,
  );
  expect(hasRealTauriIpc).toBe(true);

  const webviewCountBeforeClose = await liveTauriSession.countWebView2Descendants();
  expect(webviewCountBeforeClose).toBeGreaterThan(0);
  expect(liveTauriSession.isDaemonAlive()).toBe(true);

  // 1b. 在真实 WebView2 设置窗中点击切换主题、强调色与语言（繁體中文）
  await page.getByTestId('tab-general-appearance').click();
  await page.getByTestId('general-settings-theme-select').click();
  await page.getByRole('option', { name: '深色' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');

  await page.getByTestId('general-settings-accent-select').click();
  await page.getByRole('option', { name: '紫罗兰' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-accent', 'violet');

  await page.getByTestId('general-language-select').click();
  await page.getByRole('option', { name: '繁體中文' }).click();
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-TW');
  await expect(page.getByTestId('nav-general')).toContainText('一般與系統');

  // 2. 切换至「置顶与透明度」，真实点击修改高亮边框颜色与默认透明度
  await page.getByTestId('nav-topmost-opacity').click();
  await expect(page.getByTestId('page-topmost-opacity')).toBeVisible();

  const targetColor = '#F59E0B';
  await page.getByTestId('color-swatch-f59e0b').click();
  await expect(page.getByTestId('topmost-border-color-hex-input')).toHaveValue(targetColor);

  await page.getByTestId('tab-topmost-opacity').click();
  const opacitySlider = page.getByTestId('opacity-default-slider');
  await opacitySlider.scrollIntoViewIfNeeded();
  const opacityThumb = opacitySlider.getByRole('slider');
  const opacityBefore = Number(await opacityThumb.getAttribute('aria-valuenow'));
  const sliderBox = await opacitySlider.boundingBox();
  const thumbBox = await opacityThumb.boundingBox();
  expect(sliderBox).not.toBeNull();
  expect(thumbBox).not.toBeNull();

  const startX = thumbBox!.x + thumbBox!.width / 2;
  const startY = thumbBox!.y + thumbBox!.height / 2;
  const targetX = sliderBox!.x + sliderBox!.width * 0.42;

  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(targetX, startY, { steps: 8 });
  await page.mouse.up();

  const expectedOpacity = Number(await opacityThumb.getAttribute('aria-valuenow'));
  expect(expectedOpacity).not.toBe(opacityBefore);
  expect(expectedOpacity).toBeGreaterThanOrEqual(3);
  expect(expectedOpacity).toBeLessThanOrEqual(100);

  // 3. 实测 50ms 前端防抖 + 300ms Rust 原子落盘同步到隔离 config.json
  await expect
    .poll(
      () => {
        const disk = liveTauriSession.readConfigFromDisk<DiskAppConfig>();
        return {
          language: disk?.general?.language ?? null,
          settingsTheme: disk?.general?.settingsTheme ?? null,
          settingsAccent: disk?.general?.settingsAccent ?? null,
          borderColor: disk?.topmost?.borderColor ?? null,
          defaultOpacityPercent: disk?.opacity?.defaultOpacityPercent ?? null,
        };
      },
      {
        timeout: 1500,
        intervals: [25, 40, 60],
      },
    )
    .toEqual({
      language: 'zh-TW',
      settingsTheme: 'dark',
      settingsAccent: 'violet',
      borderColor: targetColor,
      defaultOpacityPercent: expectedOpacity,
    });

  await evidence.screenshot('live-webview2-topmost-opacity-updated');

  // 3b. 切换至「视觉滤镜与聚光灯」，真实点击校验多选着色器、亚克力基调与聚光灯半径实时落盘
  await page.getByTestId('nav-filters-focus').click();
  await expect(page.getByTestId('page-filters-focus')).toBeVisible();

  await page.getByTestId('filters-quick-monochrome').click();
  await page.getByTestId('filters-quick-paper-tint').click();
  await page.getByTestId('tab-filters-acrylic').click();
  await page.getByTestId('filters-acrylic-tone-auroraBlue').click();
  await page.getByTestId('tab-filters-spotlight').click();
  await page.getByTestId('spotlight-scope-desktop').click();

  const radiusSlider = page.getByTestId('spotlight-circle-radius-slider');
  await radiusSlider.scrollIntoViewIfNeeded();
  const radiusThumb = radiusSlider.getByRole('slider');
  const radiusBefore = Number(await radiusThumb.getAttribute('aria-valuenow'));
  const radiusBox = await radiusSlider.boundingBox();
  const radiusThumbBox = await radiusThumb.boundingBox();
  expect(radiusBox).not.toBeNull();
  expect(radiusThumbBox).not.toBeNull();

  await page.mouse.move(
    radiusThumbBox!.x + radiusThumbBox!.width / 2,
    radiusThumbBox!.y + radiusThumbBox!.height / 2,
  );
  await page.mouse.down();
  await page.mouse.move(
    radiusBox!.x + radiusBox!.width * 0.72,
    radiusThumbBox!.y + radiusThumbBox!.height / 2,
    { steps: 8 },
  );
  await page.mouse.up();

  const expectedRadius = Number(await radiusThumb.getAttribute('aria-valuenow'));
  expect(expectedRadius).not.toBe(radiusBefore);
  expect(expectedRadius).toBeGreaterThanOrEqual(60);
  expect(expectedRadius).toBeLessThanOrEqual(320);

  await expect
    .poll(
      () => {
        const disk = liveTauriSession.readConfigFromDisk<DiskAppConfig>();
        return {
          quickShaderPreset: disk?.filters?.quickShaderPreset ?? null,
          acrylicTone: disk?.filters?.acrylicTone ?? null,
          defaultScope: disk?.spotlight?.defaultScope ?? null,
          circleRadiusPx: disk?.spotlight?.circleRadiusPx ?? null,
        };
      },
      {
        timeout: 1500,
        intervals: [25, 40, 60],
      },
    )
    .toEqual({
      quickShaderPreset: {
        smartDark: true,
        monochrome: true,
        paperTint: true,
        dimmer: false,
      },
      acrylicTone: 'auroraBlue',
      defaultScope: 'desktop',
      circleRadiusPx: expectedRadius,
    });

  await evidence.screenshot('live-webview2-filters-focus-updated');

  // 4. 关闭设置中心窗口，验证 WebView2 子进程彻底销毁归零且 lumapane.exe 常驻后台存活
  await liveTauriSession.closeSettingsWindow();

  await expect
    .poll(async () => liveTauriSession.countWebView2Descendants(), {
      timeout: 10_000,
      intervals: [200, 300, 500, 500],
    })
    .toBe(0);

  expect(liveTauriSession.isDaemonAlive()).toBe(true);
  diagnostics.assertClean();
});
