import { Compartment, EditorState } from '@codemirror/state'
import { EditorView, keymap } from '@codemirror/view'
import { Save } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { placeName, touch } from '../lib/core.ts'
import { call, codeOf } from '../lib/ipc.ts'
import { base } from '../lib/path.ts'
import { guards, type Pane } from '../lib/tabs.ts'
import { t } from '../panel/lib/i18n.ts'
import { modes, setup } from '../panel/ui/code.tsx'
import { Button, confirm, errorText, Load, toast } from '../panel/ui/core.tsx'

/** A text file. It is only written if nobody else changed it in the meantime. */
export function EditorPane({ pane, active, visible }: { pane: Pane; active: boolean; visible: boolean }) {
  const { place, path } = pane.content as Extract<Pane['content'], { type: 'editor' }>
  const box = useRef<HTMLDivElement>(null)
  const view = useRef<EditorView | null>(null)
  const etag = useRef('')
  const clean = useRef('')
  const save = useRef<() => Promise<boolean>>(async () => true)
  const [ready, setReady] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const [dirty, setDirty] = useState(false)
  const [busy, setBusy] = useState(false)
  const [round, setRound] = useState(0)
  const name = base(path)
  const windows = useRef(false)

  save.current = async () => {
    const v = view.current
    if (!v || busy) return false
    const text = v.state.doc.toString()
    const data = windows.current ? text.replaceAll('\n', '\r\n') : text
    const write = (tag: string | null) => call<string>('text_write', { place, path, text: data, etag: tag })
    setBusy(true)
    try {
      try {
        etag.current = await write(etag.current)
      } catch (e) {
        if (codeOf(e) !== 'file_changed_there') throw e
        const ok = await confirm({
          title: t('Replace the newer version of {name}?', { name }),
          body: t('The file was changed somewhere else since you opened it.'),
          action: t('Replace'),
          danger: true,
        })
        if (!ok) return false
        etag.current = await write(null)
      }
      clean.current = text
      setDirty(v.state.doc.toString() !== text)
      touch(place)
      return true
    } catch (e) {
      toast(errorText(e), { bad: true })
      return false
    } finally {
      setBusy(false)
    }
  }
  useEffect(() => {
    let gone = false
    setError(null)
    call<{ text: string; etag: string }>('text_read', { place, path }).then(
      (r) => {
        if (gone) return
        // The editor counts line ends as one character. Files of Windows get theirs back.
        windows.current = /\r\n/.test(r.text) && !/[^\r]\n/.test(r.text)
        etag.current = r.etag
        const [lang, wrap] = [new Compartment(), new Compartment()]
        const v = new EditorView({
          parent: box.current!,
          state: EditorState.create({
            doc: r.text,
            extensions: [
              keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => (void save.current(), true) }]),
              setup(name, false, lang, wrap),
              EditorView.updateListener.of((u) => {
                if (u.docChanged) setDirty(u.state.doc.toString() !== clean.current)
              }),
            ],
          }),
        })
        clean.current = v.state.doc.toString()
        view.current = v
        void modes
          .find(([x]) => x.test(name))?.[1]()
          .then((x) => !gone && v.dispatch({ effects: lang.reconfigure(x) }))
        setReady(true)
        v.focus()
      },
      (e) => !gone && setError(e),
    )
    return () => {
      gone = true
      view.current?.destroy()
      view.current = null
    }
  }, [round])
  useEffect(() => {
    if (visible && active) view.current?.focus()
  }, [visible, active])
  useEffect(() => {
    guards.set(pane.id, async () => {
      const v = view.current
      if (!v || v.state.doc.toString() === clean.current) return true
      return confirm({
        title: t('Close {name} without saving?', { name }),
        body: t('Your changes would be lost.'),
        action: t('Close without saving'),
        danger: true,
      })
    })
    return () => void guards.delete(pane.id)
  }, [])
  return (
    <div className="flex h-full min-h-0 flex-col bg-term">
      <div className="flex min-h-10 flex-none items-center gap-3 border-b bg-panel ps-4 pe-2">
        <span className="min-w-0 flex-1 truncate text-sm text-dim">
          {placeName(place)} · <span className="font-mono">{path}</span>
        </span>
        {dirty && <span className="text-sm text-dim">{t('Not saved')}</span>}
        <Button
          size="sm"
          variant="primary"
          disabled={!dirty}
          busy={busy}
          icon={<Save className="size-4" />}
          onClick={() => save.current()}
        >
          {t('Save')}
        </Button>
      </div>
      <div className="relative min-h-0 flex-1">
        {(!ready || !!error) && (
          <Load q={{ isLoading: !ready && !error, error, refetch: () => setRound(round + 1) }}>{null}</Load>
        )}
        <div ref={box} className="h-full" />
      </div>
    </div>
  )
}
