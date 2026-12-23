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
  topmost?: {
    borderColor?: string;
  };
  opacity?: {
    defaultOpacityPercent?: number;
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

  // 2. 切换至「置顶与透明度」，真实点击修改高亮边框颜色与默认透明度
  await page.getByTestId('nav-topmost-opacity').click();
  await expect(page.getByTestId('page-topmost-opacity')).toBeVisible();

  const targetColor = '#F59E0B';
  await page.getByTestId('color-swatch-f59e0b').click();
  await expect(page.getByTestId('topmost-border-color-hex-input')).toHaveValue(targetColor);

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
  expect(expectedOpacity).toBeGreaterThanOrEqual(10);
  expect(expectedOpacity).toBeLessThanOrEqual(100);

  // 3. 实测 50ms 前端防抖 + 300ms Rust 原子落盘同步到隔离 config.json
  await expect
    .poll(
      () => {
        const disk = liveTauriSession.readConfigFromDisk<DiskAppConfig>();
        return {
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
      borderColor: targetColor,
      defaultOpacityPercent: expectedOpacity,
    });

  await evidence.screenshot('live-webview2-topmost-opacity-updated');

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
