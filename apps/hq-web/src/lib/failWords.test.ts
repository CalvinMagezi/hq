import { expect, test } from 'bun:test'
import { t } from '~/strings'
import { failWords } from './failWords'
import { HqHttpError } from './hqAuth'

test("HQ's own reason is shown, the browser's is not", () => {
  expect(failWords(new HqHttpError('That name is taken.', 409))).toBe('That name is taken.')
  expect(failWords(new TypeError('Failed to fetch'))).toBe(t('fail_no_answer'))
  expect(failWords('odd', 'Could not save')).toBe('Could not save')
  expect(failWords(new Error(''))).toBe(t('fail_no_answer'))
})
