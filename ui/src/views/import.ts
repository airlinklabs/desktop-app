import { change } from '../lib/core.ts'
import { t } from '../panel/lib/i18n.ts'
import { toast } from '../panel/ui/core.tsx'

export async function importSsh() {
  const n = await change<number>('openssh_import', {})
  toast(
    n ? t('{n, plural, one {# host} other {# hosts}} imported', { n }) : t('There is nothing new to import.'),
  )
}
