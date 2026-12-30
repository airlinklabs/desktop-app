import { Component, type ReactNode } from 'react'
import { t } from './panel/lib/i18n.ts'
import { Button } from './panel/ui/core.tsx'

/** An error in one part stays in that part. Without this, React takes the whole window away. */
export class Safe extends Component<{ children: ReactNode }, { error: unknown }> {
  override state: { error: unknown } = { error: null }
  static getDerivedStateFromError(error: unknown) {
    return { error: error ?? new Error() }
  }
  override render() {
    const { error } = this.state
    if (!error) return this.props.children
    return (
      <div
        role="alert"
        className="grid h-full content-center justify-items-center gap-3 bg-bg p-6 text-center"
      >
        <p className="font-medium">{t('Something went wrong here')}</p>
        <p className="selectable max-w-lg break-words font-mono text-xs text-dim">
          {String(error).slice(0, 300)}
        </p>
        <Button onClick={() => this.setState({ error: null })}>{t('Try again')}</Button>
      </div>
    )
  }
}
