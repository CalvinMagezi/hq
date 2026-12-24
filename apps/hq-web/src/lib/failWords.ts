import { t } from '~/strings'

/** Why a call to HQ failed, in words for the page: HQ's own reason when it gave one, never the browser's "Failed to fetch". */
export function failWords(err: unknown, fallback: string = t('fail_no_answer')): string {
  if (err instanceof TypeError) return t('fail_no_answer')
  return err instanceof Error && err.message ? err.message : fallback
}
