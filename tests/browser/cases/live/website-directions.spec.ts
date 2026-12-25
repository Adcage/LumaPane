import { defineBrowserCase, expect, test } from '../../fixtures/live';

export const caseMeta = defineBrowserCase({
  id: 'website-directions',
  page: 'website',
  feature: 'hero-preview',
  suite: 'live',
  write: false,
  devices: ['desktop', 'mobile'],
  description: '对比三种桌面窗口演示，检查布局、窗口工具栏、方案切换与下载说明',
});

for (const name of ['index', 'studio', 'paper']) {
  test(`${caseMeta.id} ${name}`, async ({ page, evidence }) => {
    const url = `/demo/website-directions/${name}.html`;
    await page.goto(url);
    await expect(page.getByRole('slider')).toBeVisible();
    await expect.poll(() => page.evaluate(() => Array.from(document.images).every(img => img.naturalWidth > 0))).toBe(true);
    await evidence.screenshot(`${name}-hero`);
    await evidence.screenshot(`${name}-full`, { fullPage: true });
    const original = page.viewportSize()!;
    if (original.width > 1000) {
      await page.setViewportSize({width:1366, height:768});
      await evidence.screenshot(`${name}-laptop`);
    }
    for (const width of [320, 375, 768, 1024, 1366, original.width]) {
      await page.setViewportSize({ width, height: original.height });
      expect(await page.evaluate(() => document.documentElement.scrollWidth), `viewport ${width}`).toBeLessThanOrEqual(width);
    }
    await page.getByRole('button', { name: '置顶', exact: true }).click();
    await expect(page.locator('.scene')).not.toHaveClass(/pinned/);
    await page.getByRole('button', { name: '聚光灯', exact: true }).first().click();
    await expect(page.locator('.scene')).toHaveClass(/focus/);
    await page.getByRole('slider').fill('44');
    await expect(page.locator('output')).toHaveText('44%');
    await expect(page.locator('.pane')).toHaveCSS('opacity','0.44');
    await page.locator('[data-reset]').click();
    if (name === 'index') {
      await page.getByRole('checkbox').last().check();
      await page.getByRole('button', { name: '湖边木屋' }).click();
      await expect(page.locator('.album > img')).toHaveAttribute('src', /huts.webp/);
    } else if (name === 'studio') {
      await page.locator('.handle').dragTo(page.locator('.timeline'));
      await expect.poll(() => page.evaluate(() => document.querySelector('.pip')!.getBoundingClientRect().bottom <= document.querySelector('.timeline')!.getBoundingClientRect().top)).toBe(true);
    } else {
      await page.getByRole('button', {name: '下一张'}).click();
      await expect(page.locator('.edition strong')).toHaveText('Drift');
    }
    await page.locator('[data-tour]').click();
    await expect(page.locator('.scene')).toHaveClass(/playing/);
    await page.locator('[data-reset]').click();
    await expect(page.locator('.scene')).not.toHaveClass(/playing/);
    await page.locator('.actions [data-download]').click();
    await expect(page.getByRole('dialog')).toContainText('原型');
    await page.getByRole('button', { name: '关闭' }).click();
    await page.locator('.switch a:not([aria-current])').first().click();
    await expect(page).not.toHaveURL(url);
  });
}
