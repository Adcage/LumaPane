import { defineBrowserCase, expect, test } from '../../fixtures/live';

export const caseMeta = defineBrowserCase({
  id: 'website-fusion',
  page: 'website',
  feature: 'fusion',
  suite: 'live',
  write: false,
  devices: ['desktop', 'mobile'],
  description: '融合官网：分栏双主题、画中画、滚动滤镜、穿透实验与下载视图',
});

test(caseMeta.id, async ({ page, evidence }) => {
  const base = '/demo/website-fusion/';
  await page.goto(base);
  await expect(page.locator('.hero h1')).toBeVisible({ timeout: 3000 });
  const original = page.viewportSize()!;
  const capture = async (name: string) => {
    await page.evaluate(() => Promise.all(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished.catch(() => null))));
    await evidence.screenshot(name);
  };
  for (const width of [320, 390, 768, 1024, 1366, original.width]) {
    await page.setViewportSize({ width, height: width === 1366 ? 768 : original.height });
    expect(await page.evaluate(() => document.documentElement.scrollWidth), `width ${width}`).toBeLessThanOrEqual(width);
    if (width === 1366 && original.width > 1000) await capture('laptop');
  }
  if (original.width > 1000) {
    await page.setViewportSize({ width: 1280, height: 640 });
    await expect(page.locator('.hero .sequence')).toBeInViewport({ratio: 1});
    await capture('compact');
    await page.setViewportSize(original);
  }
  await capture('light');
  await page.locator('#theme').click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await capture('dark');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.locator('#theme').click();
  await expect(page.locator('.hero .editor')).toBeVisible({timeout:1200});
  if (original.width > 1000) {
    const title = (await page.locator('.hero h1').boundingBox())!;
    expect((await page.locator('.editor').boundingBox())!.x).toBeGreaterThan(title.x + title.width - 10);
  }
  await page.locator('[data-chapter="1"]').click();
  await expect(page.locator('.pip')).toHaveCSS('opacity','0.48');
  await page.locator('[data-chapter="2"]').click();
  await expect(page.locator('#cut')).toHaveClass(/focus/);
  await page.locator('.hero [data-reset]').click();
  await page.locator('.hero input[type=range]').fill('51');
  await expect(page.locator('.pip')).toHaveCSS('opacity','0.51');
  await page.locator('.hero [data-reset]').click();
  await page.locator('.studio .handle').dragTo(page.locator('.timeline'));
  await expect.poll(() => page.evaluate(() => document.querySelector('.pip')!.getBoundingClientRect().bottom <= document.querySelector('.timeline')!.getBoundingClientRect().top)).toBe(true);
  await page.locator('.hero a[href="#features"]').click();
  await expect(page.locator('#features')).toBeInViewport();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','paper');
  await capture('paper');
  await page.locator('#original').click();
  await expect(page.locator('#compare')).toBeHidden();
  await page.locator('#original').click();
  await expect(page.locator('#compare')).toBeVisible();
  // 验证逐层从左到右 0%→100% 依次扫过：纸感先从 50% 扫到 100%，随后暗色从左侧 0% 扫入
  const stepSpan = await page.evaluate(() => (document.querySelector('#features')!.clientHeight - document.querySelector('.sticky-stage')!.clientHeight) * 0.88 / 3);
  await page.evaluate(dy => window.scrollBy(0, dy), stepSpan * 0.25);
  await expect.poll(async () => page.evaluate(() => {
    const paper = parseFloat(getComputedStyle(document.querySelector('[data-layer="paper"]')!).getPropertyValue('--wipe'));
    const dark = parseFloat(getComputedStyle(document.querySelector('[data-layer="dark"]')!).getPropertyValue('--wipe'));
    return paper > 68 && paper < 82 && dark === 0;
  })).toBe(true);
  await page.evaluate(dy => window.scrollBy(0, dy), stepSpan * 0.5);
  await expect.poll(async () => page.evaluate(() => {
    const paper = parseFloat(getComputedStyle(document.querySelector('[data-layer="paper"]')!).getPropertyValue('--wipe'));
    const dark = parseFloat(getComputedStyle(document.querySelector('[data-layer="dark"]')!).getPropertyValue('--wipe'));
    return paper === 100 && dark > 18 && dark < 32;
  })).toBe(true);
  await capture('dark-wipe-in');
  await page.evaluate(dy => window.scrollBy(0, dy), stepSpan * 0.25);
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','dark');
  await capture('night-filter');
  await page.locator('#compare').fill('63');
  await expect(page.locator('#compare')).toHaveValue('63');
  // 从用户手动拖到的 63% 向下滚，应继续单调向右推进至 100% 而绝不向左折返
  await page.evaluate(dy => window.scrollBy(0, dy), stepSpan * 0.25);
  await expect.poll(async () => page.evaluate(() => {
    const split = parseFloat(getComputedStyle(document.querySelector('.reader')!).getPropertyValue('--split'));
    return split > 75 && split < 90;
  })).toBe(true);
  await page.locator('[data-filter="mono"]').click();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','mono');
  await capture('mono');
  await page.locator('[data-filter="spot"]').click();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','spot');
  await page.locator('.reader').press('ArrowRight');
  await capture('spot');
  const spotY = await page.evaluate(() => scrollY);
  await page.locator('#theme').click();
  await capture('spot-night');
  expect(await page.evaluate(() => scrollY)).toBe(spotY);
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','spot');
  await page.locator('#theme').click();
  await page.locator('#features a[href="#lab"]').click();
  await expect(page.locator('#lab')).toBeVisible();
  await capture('lab');
  await expect(page.locator('#pass-demo')).toBeInViewport();
  await page.locator('#lab input[type=range]').fill('44');
  await expect(page.locator('.note')).toHaveCSS('opacity', '0.44');
  await page.locator('#lab [data-reset]').click();
  await page.locator('.note input').last().check();
  await page.getByRole('button', { name: '鼠标穿透' }).click();
  await expect(page.locator('.note')).toHaveCSS('opacity','0.35');
  const photo = page.getByRole('button', {name:'湖边木屋'});
  await expect.poll(async () => {
    const target = (await photo.boundingBox())!;
    const cover = (await page.locator('.note').boundingBox())!;
    const x = target.x + target.width / 2;
    const y = target.y + target.height / 2;
    return x > cover.x && y > cover.y && x < cover.x + cover.width && y < cover.y + cover.height;
  }).toBe(true);
  await photo.click({timeout: 2500});
  await expect(photo).toHaveAttribute('aria-pressed','true');
  await page.locator('#lab [data-reset]').click();
  await page.goto(base + '#help');
  await page.locator('summary').nth(1).click();
  await capture('help');
  await page.locator('.endcap a[href="#download"]').click();
  await expect(page.locator('#download')).toBeVisible();
  await capture('download');
  await page.locator('[data-package="portable"]').click();
  await expect(page.locator('#command')).toContainText('portable.zip');
  await page.locator('#preview').click();
  await expect(page.getByRole('dialog')).toContainText('演示');
  await page.getByRole('dialog').getByRole('button',{name:'关闭'}).click();
  await page.locator('#download a[href="#changes"]').click();
  await expect(page.locator('#changes')).toBeVisible();
  await capture('changes');
  await page.goBack();
  await expect(page.locator('#download')).toBeVisible();
  await page.locator('.brand').click();
  await expect(page.locator('.hero')).toBeVisible();
  await page.evaluate(() => scrollTo(0, (document.querySelector('#features')!.getBoundingClientRect().top - document.querySelector('header')!.offsetHeight) * .55));
  await expect(page.locator('.hero')).toHaveAttribute('inert', '');
  await capture('handoff');
  await page.evaluate(() => scrollTo(0,0));
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.locator('.hero a[href="#features"]').click();
  await page.locator('[data-filter="mono"]').click();
  await expect(page.locator('.reader')).toHaveAttribute('data-effect','mono');
  await expect.poll(() => page.evaluate(() => [...document.images].every(img => img.naturalWidth > 0))).toBe(true);
});
