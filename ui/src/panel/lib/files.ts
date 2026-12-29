const ext = (n: string) => /\.([^.]+)$/.exec(n.toLowerCase())?.[1] ?? ''
export type Kind = 'image' | 'audio' | 'video' | 'archive' | 'markdown' | 'binary' | 'text'
export function kindOf(name: string): Kind {
  const e = ext(name)
  if (/^(png|jpe?g|gif|webp|avif|ico|bmp)$/.test(e)) return 'image'
  if (/^(mp3|ogg|oga|wav|flac|m4a)$/.test(e)) return 'audio'
  if (/^(mp4|webm)$/.test(e)) return 'video'
  if (/^(zip|jar|tar|gz|tgz|zst|xz|bz2|7z|mcpack|mrpack|war)$/.test(e)) return 'archive'
  if (/^(md|markdown)$/.test(e)) return 'markdown'
  if (
    /^(exe|dll|so|dat|mca|mcr|class|db|sqlite|ldb|bin|nbt|schem|schematic|pak|bsp|vpk|wld|ttf|otf|woff2?|pdf|dylib|o|a|dat_old|lock)$/.test(
      e,
    )
  )
    return 'binary'
  return 'text'
}
export const canExtract = (n: string) =>
  /\.(zip|jar|tar|tgz|tbz2|txz|tzst|7z|mrpack|mcpack|mcworld|gz|zst|xz|bz2)$/i.test(n)
