/**
 * Signs the files of a release and writes `latest.json`, which installed apps read.
 *   node scripts/release.ts <folder with the files> <version>
 * Needs TAURI_SIGNING_PRIVATE_KEY (or _PATH) and TAURI_SIGNING_PRIVATE_KEY_PASSWORD.
 */
import { execFileSync } from 'node:child_process'
import { readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const [dir, version] = process.argv.slice(2)
if (!dir || !version) throw new Error('node scripts/release.ts <folder> <version>')
const root = join(import.meta.dirname, '..')
const from = `https://github.com/airlinklabs/desktop-app/releases/download/v${version}`
/** What the updaters ask for, and the end of the file that fits. A `.dmg` is only for the first install. */
const systems: [RegExp, string[]][] = [
  [/_x64-setup\.exe$/, ['windows-x86_64']],
  [/_amd64\.AppImage$/, ['linux-x86_64']],
  [/_amd64\.deb$/, ['linux-x86_64-deb']],
  [/\.x86_64\.rpm$/, ['linux-x86_64-rpm']],
  [/_universal\.app\.tar\.gz$/, ['darwin-x86_64', 'darwin-aarch64']],
  [/_arm64\.apk$/, ['android-aarch64']],
]
const part = readFileSync(join(root, 'CHANGELOG.md'), 'utf8').split(/^## /m)
const notes = part
  .find((x) => x.startsWith(`[${version}]`))
  ?.split('\n')
  .slice(1)
  .join('\n')
  .trim()
if (!notes) throw new Error(`CHANGELOG.md has no section [${version}]`)

const platforms: Record<string, { url: string; signature: string }> = {}
for (const f of readdirSync(dir)) {
  const names = systems.find(([end]) => end.test(f))?.[1]
  if (!names) continue
  if (!f.includes(version)) throw new Error(`${f} is not version ${version}`)
  const file = join(dir, f)
  execFileSync('pnpm', ['exec', 'tauri', 'signer', 'sign', '--app-version', version, file], {
    cwd: root,
    stdio: ['ignore', 'ignore', 'inherit'],
  })
  const signature = readFileSync(`${file}.sig`, 'utf8').trim()
  rmSync(`${file}.sig`)
  for (const n of names) platforms[n] = { url: `${from}/${f}`, signature }
}
const missing = systems.flatMap(([, n]) => n).filter((n) => !platforms[n])
if (missing.length) console.warn(`No file for: ${missing.join(', ')}`)
// A Mac may come later, see the workflow.
if (missing.some((n) => !n.startsWith('darwin')) && process.env.CI) process.exit(1)
const list = { version, notes, pub_date: new Date().toISOString(), platforms }
writeFileSync(join(dir, 'latest.json'), `${JSON.stringify(list, null, 1)}\n`)
writeFileSync(join(dir, '..', 'notes.md'), `${notes}\n`)
console.log(Object.keys(platforms).join('\n'))
