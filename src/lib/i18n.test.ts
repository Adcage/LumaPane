import { describe, expect, it } from 'vitest';

import { I18N_DICTIONARIES, resolveLocale, translate, type I18nKey } from './i18n';

describe('i18n dictionaries', () => {
  it('keeps zh-CN and en-US dictionary keys 100% symmetric with non-empty translations', () => {
    const zhKeys = Object.keys(I18N_DICTIONARIES['zh-CN']).sort();
    const enKeys = Object.keys(I18N_DICTIONARIES['en-US']).sort();

    expect(enKeys).toEqual(zhKeys);
    expect(zhKeys.length).toBeGreaterThan(80);

    for (const key of zhKeys as I18nKey[]) {
      expect(I18N_DICTIONARIES['zh-CN'][key].trim().length).toBeGreaterThan(0);
      expect(I18N_DICTIONARIES['en-US'][key].trim().length).toBeGreaterThan(0);
    }
  });

  it('resolves locales and interpolates parameters accurately', () => {
    expect(resolveLocale('zh-CN')).toBe('zh-CN');
    expect(resolveLocale('en-US')).toBe('en-US');
    expect(resolveLocale('en')).toBe('en-US');
    expect(resolveLocale(undefined)).toBe('zh-CN');

    expect(translate('zh-CN', 'hotkeys.conflictTitle', { count: 3 })).toContain('3');
    expect(translate('en-US', 'hotkeys.conflictTitle', { count: 3 })).toBe(
      '3 hotkey conflict(s) or invalid bindings detected',
    );
  });
});
