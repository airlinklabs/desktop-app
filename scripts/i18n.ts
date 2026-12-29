/** Collects every text of the interface. `--check` changes nothing and fails when a language or an error code misses one. */
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const root = join(import.meta.dirname, '..')
const locales = join(root, 'ui/locales')
const check = process.argv.includes('--check')
const walk = (d: string, ok: RegExp): string[] =>
  readdirSync(join(root, d), { recursive: true, withFileTypes: true })
    .filter((f) => f.isFile() && ok.test(f.name))
    .map((f) => readFileSync(join(f.parentPath, f.name), 'utf8'))
const problems: string[] = []

const code = walk('ui/src', /\.tsx?$/).join('\n')
const texts = new Set<string>()
for (const m of code.matchAll(
  /(?<![\w.$])(?:t|msg)\(\s*(?:'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`([^`$]*)`)/g,
))
  texts.add((m[1] ?? m[2] ?? m[3])!.replace(/\\(.)/g, (_, c) => (c === 'n' ? '\n' : c)))
for (const m of code.matchAll(/(?<![\w.$])t\(\s*[\w.!]+\s*\?\s*'[^']*'/g))
  problems.push(`write "cond ? t('a') : t('b')" instead of ${m[0]}…`)

const order = (o: Record<string, string>) =>
  Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)))
const read = (l: string): Record<string, string> => JSON.parse(readFileSync(join(locales, l), 'utf8'))
const save = (l: string, v: Record<string, string>) =>
  writeFileSync(join(locales, l), `${JSON.stringify(order(v), null, 1)}\n`)
const en = order(Object.fromEntries([...texts].map((x) => [x, x])))
if (!check) save('en.json', en)
else if (JSON.stringify(read('en.json')) !== JSON.stringify(en))
  problems.push('en.json is old. Run: pnpm i18n')

/** Placeholders, without the names of plural cases. */
const holes = (s: string) =>
  [
    ...new Set(
      [
        ...s
          .replace(/(?:\b(?:zero|one|two|few|many|other)|=\d+)\s*\{/g, '')
          .matchAll(/\{\s*(\w+)\s*(?=[,}])/g),
      ].map((m) => m[1]!),
    ),
  ]
    .sort()
    .join()
for (const l of readdirSync(locales).filter((f) => f !== 'en.json')) {
  const all = read(l)
  const missing = Object.keys(en).filter((k) => !all[k])
  const old = Object.keys(all).filter((k) => !(k in en))
  if (missing.length) problems.push(`${l}: not translated:\n    ${missing.join('\n    ')}`)
  for (const [k, v] of Object.entries(all))
    if (k in en && holes(k) !== holes(v)) problems.push(`${l}: placeholders differ: ${k}`)
  if (!check) save(l, Object.fromEntries(Object.entries(all).filter(([k]) => k in en)))
  else if (old.length) problems.push(`${l}: ${old.length} texts are no longer used. Run: pnpm i18n`)
}

// Codes that the core sends need words.
const rust = [...walk('core/src', /\.rs$/), ...walk('app/src', /\.rs$/)]
  .map((s) => s.split('#[cfg(test)]')[0])
  .join('\n')
const codes = new Set([...rust.matchAll(/\bfail\(\s*"([a-z][a-z0-9_]+)"/g)].map((m) => m[1]!))
const words = walk('ui/src', /^errors\.ts$/).join('\n')
const mute = [...codes].filter((c) => !new RegExp(`\\b${c}:`).test(words)).sort()
if (mute.length) problems.push(`error codes without a text:\n    ${mute.join(' ')}`)

console.log(`${texts.size} texts, ${codes.size} error codes`)
if (problems.length) {
  console.error(problems.map((p) => `- ${p}`).join('\n'))
  process.exit(1)
}
