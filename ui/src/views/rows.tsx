import { Switch } from '@base-ui/react/switch'
import { type ReactNode, useId } from 'react'

/** Settings as in a system: a title, and a row for each with its control at the end. */
export const Section = ({ title, children }: { title: string; children: ReactNode }) => (
  <section>
    <h2 className="mb-2.5 font-medium">{title}</h2>
    <div className="panel rows">{children}</div>
  </section>
)
const Words = ({ id, label, hint }: { id?: string; label: string; hint?: string | undefined }) => (
  <div className="min-w-0 flex-1 basis-56">
    <span id={id}>{label}</span>
    {hint && <p className="text-sm text-dim">{hint}</p>}
  </div>
)
export const Row = ({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) => (
  <div className="flex min-h-15 flex-wrap items-center gap-x-6 gap-y-2.5 px-5 py-3">
    <Words label={label} hint={hint} />
    <div className="flex max-w-full flex-wrap gap-2 [&>.control]:w-56">{children}</div>
  </div>
)
export function SwitchRow({
  label,
  hint,
  checked,
  onChange,
}: {
  label: string
  hint?: string
  checked: boolean
  onChange: (on: boolean) => void
}) {
  const id = useId()
  return (
    <div className="flex min-h-15 items-center gap-6 px-5 py-3">
      <Words id={id} label={label} hint={hint} />
      <Switch.Root
        checked={checked}
        onCheckedChange={onChange}
        aria-labelledby={id}
        className="h-5 w-9 flex-none rounded-full border border-ctl bg-raise p-px transition-colors data-checked:border-ink data-checked:bg-ink"
      >
        <Switch.Thumb className="block size-4 rounded-full bg-ctl transition-transform data-checked:translate-x-4 data-checked:bg-bg rtl:data-checked:-translate-x-4" />
      </Switch.Root>
    </div>
  )
}
