import { describe, expect, it } from 'vitest';

import {
  I18N_DICTIONARIES,
  resolveLocale,
  translate,
  type I18nKey,
  type SupportedLocale,
} from './i18n';

const ALL_LOCALES: readonly SupportedLocale[] = ['zh-CN', 'zh-TW', 'en-US', 'ko-KR', 'de-DE'];

describe('i18n dictionaries', () => {
  it('keeps all 5 supported locale dictionaries 100% symmetric with non-empty translations', () => {
    const baseKeys = Object.keys(I18N_DICTIONARIES['zh-CN']).sort();
    expect(baseKeys.length).toBeGreaterThan(80);

    for (const locale of ALL_LOCALES) {
      const localeKeys = Object.keys(I18N_DICTIONARIES[locale]).sort();
      expect(localeKeys).toEqual(baseKeys);
      for (const key of baseKeys as I18nKey[]) {
        expect(I18N_DICTIONARIES[locale][key].trim().length).toBeGreaterThan(0);
      }
    }
  });

  it('resolves locales and interpolates parameters accurately across all supported tags', () => {
    expect(resolveLocale('zh-CN')).toBe('zh-CN');
    expect(resolveLocale('zh-TW')).toBe('zh-TW');
    expect(resolveLocale('zh-HK')).toBe('zh-TW');
    expect(resolveLocale('zh-Hant')).toBe('zh-TW');
    expect(resolveLocale('en-US')).toBe('en-US');
    expect(resolveLocale('en')).toBe('en-US');
    expect(resolveLocale('ko-KR')).toBe('ko-KR');
    expect(resolveLocale('ko')).toBe('ko-KR');
    expect(resolveLocale('de-DE')).toBe('de-DE');
    expect(resolveLocale('de')).toBe('de-DE');
    expect(resolveLocale(undefined)).toBe('zh-CN');

    expect(translate('zh-CN', 'hotkeys.conflictTitle', { count: 3 })).toContain('3');
    expect(translate('zh-TW', 'hotkeys.conflictTitle', { count: 3 })).toContain('3');
    expect(translate('en-US', 'hotkeys.conflictTitle', { count: 3 })).toBe(
      '3 hotkey conflict(s) or invalid bindings detected',
    );
    expect(translate('ko-KR', 'hotkeys.conflictTitle', { count: 3 })).toContain('3건');
    expect(translate('de-DE', 'hotkeys.conflictTitle', { count: 3 })).toContain('3');

    expect(translate('zh-CN', 'nav.filtersFocus')).toBe('护眼与专注');
    expect(translate('en-US', 'nav.filtersFocus')).toBe('Filters & Focus');
    expect(translate('en-US', 'hotkeys.action.togglePaper.label')).toBe('Toggle Paper Tint Mode');
    expect(translate('en-US', 'hotkeys.action.toggleSpotlight.label')).toBe(
      'Toggle Window Spotlight',
    );
  });
});
