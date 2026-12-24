import * as React from 'react';

import { useConfigStore } from '@/stores/useConfigStore';
import {
  I18N_DICTIONARIES,
  resolveLocale,
  translate,
  type I18nKey,
  type SupportedLocale,
} from './i18n-dictionaries';

export {
  I18N_DICTIONARIES,
  resolveLocale,
  translate,
  type I18nKey,
  type SupportedLocale,
};

export function getActiveLocale(): SupportedLocale {
  return resolveLocale(useConfigStore.getState().config.general.language);
}

export function useI18n() {
  const language = useConfigStore((s) => s.config.general.language);
  const locale = resolveLocale(language);

  const t = React.useCallback(
    (key: I18nKey, params?: Record<string, string | number>) => translate(locale, key, params),
    [locale],
  );

  return {
    locale,
    isEn: locale === 'en-US',
    t,
  };
}
