import deDE from '@/locales/de-DE.json';
import enUS from '@/locales/en-US.json';
import koKR from '@/locales/ko-KR.json';
import zhCN from '@/locales/zh-CN.json';
import zhTW from '@/locales/zh-TW.json';

export type SupportedLocale = 'zh-CN' | 'zh-TW' | 'en-US' | 'ko-KR' | 'de-DE';

export type I18nKey = keyof typeof zhCN;

export function resolveLocale(language: string | null | undefined): SupportedLocale {
  if (typeof language !== 'string') {
    return 'zh-CN';
  }
  const lower = language.trim().toLowerCase();
  if (
    lower === 'zh-tw' ||
    lower === 'zh-hk' ||
    lower === 'zh-mo' ||
    lower.startsWith('zh-hant')
  ) {
    return 'zh-TW';
  }
  if (lower.startsWith('ko')) {
    return 'ko-KR';
  }
  if (lower.startsWith('de')) {
    return 'de-DE';
  }
  if (lower.startsWith('en')) {
    return 'en-US';
  }
  return 'zh-CN';
}

export const I18N_DICTIONARIES: Record<SupportedLocale, Record<I18nKey, string>> = {
  'zh-CN': zhCN,
  'zh-TW': zhTW,
  'en-US': enUS,
  'ko-KR': koKR,
  'de-DE': deDE,
};

export function translate(
  locale: SupportedLocale,
  key: I18nKey,
  params?: Record<string, string | number>,
): string {
  const dict = I18N_DICTIONARIES[locale] ?? zhCN;
  let template = dict[key] ?? zhCN[key];
  if (params) {
    for (const [paramKey, paramVal] of Object.entries(params)) {
      template = template.replace(new RegExp(`\\{${paramKey}\\}`, 'g'), String(paramVal));
    }
  }
  return template;
}
