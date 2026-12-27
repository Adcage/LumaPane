import { defineBrowserCase, expect, test } from '../../fixtures/live';

export const caseMeta = defineBrowserCase({
  id: 'website-prod',
  page: 'website',
  feature: 'production-site',
  suite: 'live',
  write: false,
  devices: ['desktop', 'mobile'],
  description: '正式官网：6个多语目录路由、SEO标签、交互演示、版本清单与多中转下载校验',
});

test(`${caseMeta.id} routes-and-interactions`, async ({ page, evidence }) => {
  await page.goto('/');
  await expect(page.locator('.hero h1')).toBeVisible({ timeout: 3000 });
  const original = page.viewportSize()!;

  const capture = async (name: string) => {
    await page.evaluate(() =>
      Promise.race([
        Promise.all(
          document
            .getAnimations()
            .filter((a) => a.effect?.getTiming().iterations !== Infinity)
            .map((a) => a.finished.catch(() => null)),
        ),
        new Promise((resolve) => setTimeout(resolve, 1000)),
      ]),
    );
    await evidence.screenshot(name);
  };

  for (const width of [320, 390, 768, 1024, 1366, original.width]) {
    await page.setViewportSize({ width, height: width === 1366 ? 768 : original.height });
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
      `home width ${width}`,
    ).toBeLessThanOrEqual(width);
  }
  await page.setViewportSize(original);

  await expect
    .poll(() => page.evaluate(() => [...document.images].every((img) => img.naturalWidth > 0)))
    .toBe(true);
  await capture('home-zh-light');

  // SEO 标签与 GitHub 双露出校验（canonical + hreflang + JSON-LD + 顶栏/Hero GitHub）
  await expect(page.locator('link[rel="canonical"]')).toHaveCount(1);
  await expect(page.locator('link[rel="alternate"][hreflang="zh-CN"]')).toHaveCount(1);
  await expect(page.locator('link[rel="alternate"][hreflang="en"]')).toHaveCount(1);
  await expect(page.locator('.gh-icon-btn')).toHaveAttribute('href', /github\.com\/Adcage\/LumaPane$/);
  await expect(page.locator('.hero-gh-pill')).toHaveAttribute('href', /github\.com\/Adcage\/LumaPane$/);
  const jsonLd = await page.locator('script[type="application/ld+json"]').textContent();
  expect(jsonLd).toContain('SoftwareApplication');

  // 明暗主题切换与持久化
  await page.locator('#theme').click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await capture('home-zh-dark');
  await page.locator('#theme').click();

  // 画中画拖拽避让
  await page.locator('.studio .handle').dragTo(page.locator('.timeline'));
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          document.querySelector('.pip')!.getBoundingClientRect().bottom <=
          document.querySelector('.timeline')!.getBoundingClientRect().top,
      ),
    )
    .toBe(true);

  // 滚动滤镜与手动擦除对比
  await page.locator('.hero a[href="#features"]').click();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect', 'paper');
  await page.locator('[data-filter="spot"]').click();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect', 'spot');
  await page.locator('.reader').press('ArrowRight');

  // 鼠标穿透实验
  await page.locator('#features a[href="#lab"]').click();
  await page.locator('#pass-demo').click();
  await expect(page.locator('#travel')).toHaveClass(/ghost/);
  const cabinBtn = page.getByRole('button', { name: '湖边木屋' });
  await cabinBtn.click({ timeout: 2500 });
  await expect(cabinBtn).toHaveAttribute('aria-pressed', 'true');
  await page.locator('#lab [data-reset]').click();

  // 切换到英文首页 /en/
  await page.locator('.lang-toggle').click();
  await expect(page).toHaveURL(/\/en\/$/);
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expect(page.locator('.hero h1')).toContainText('Windows in front');
  await capture('home-en');

  // 进入英文更新日志 /en/changelog/（移动端需先点开菜单）
  if (await page.locator('.menu').isVisible()) {
    await page.locator('.menu').click();
  }
  await page.locator('nav a[href="./changelog/"]').click();
  await expect(page).toHaveURL(/\/en\/changelog\/$/);
  await expect(page.locator('#changes h1')).toHaveText('Changelog');
  await capture('changelog-en');

  // 从更新日志直达英文下载页并切回中文下载页
  await page.locator('.release a').first().click();
  await expect(page).toHaveURL(/\/en\/download\/\?version=0\.1\.0$/);
  await expect(page.locator('#download h1')).toHaveText('Download LumaPane');
  await page.locator('.lang-toggle').click();
  await expect(page).toHaveURL(/\/download\/$/);
  await expect(page.locator('#download h1')).toHaveText('下载 LumaPane');
  await capture('download-zh');

  // 验证中英文更新日志与下载页在小屏均无横向溢出
  for (const path of ['/', '/download/', '/changelog/', '/en/', '/en/download/', '/en/changelog/']) {
    await page.goto(path);
    await page.setViewportSize({ width: 390, height: 844 });
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
      `mobile overflow ${path}`,
    ).toBeLessThanOrEqual(390);
  }
  await page.setViewportSize(original);

  // 检查 sitemap.xml 与 robots.txt 可达且包含所有语言入口
  const sitemapRes = await page.request.get('/sitemap.xml');
  expect(sitemapRes.status()).toBe(200);
  const sitemapBody = await sitemapRes.text();
  expect(sitemapBody).toContain('/download/');
  expect(sitemapBody).toContain('/en/changelog/');

  const robotsRes = await page.request.get('/robots.txt');
  expect(robotsRes.status()).toBe(200);
  expect(await robotsRes.text()).toContain('sitemap.xml');
});

test(`${caseMeta.id} download-selectors-and-dialog`, async ({ page }) => {
  await page.goto('/download/?version=0.1.0');
  await expect(page.locator('#file')).toHaveText('LumaPane_0.1.0_x64-setup.exe');
  await expect(page.locator('#version-select')).toHaveValue('0.1.0');

  await page.locator('[data-package="portable"]').click();
  await expect(page.locator('#file')).toHaveText('LumaPane_0.1.0_x64-portable.zip');
  await expect(page.locator('#command')).toContainText('LumaPane_0.1.0_x64-portable.zip');

  await page.locator('[data-custom-select="channel"] .select-trigger').click();
  await page.locator('[data-custom-select="channel"] .select-option[data-value="direct"]').click();
  await expect(page.locator('#channel')).toHaveValue('direct');
  await expect(page.locator('#mirror-note')).toContainText('GitHub Releases');

  // 点击未发版状态的下载按钮应弹出诚实引导弹窗而非伪造下载
  const isDisabled = await page.locator('#download-btn').evaluate((el) => el.classList.contains('is-disabled'));
  if (isDisabled) {
    await page.locator('#download-btn').click();
    await expect(page.getByRole('dialog')).toBeVisible();
    await page.getByRole('dialog').getByRole('button', { name: '关闭' }).click();
  }
});
