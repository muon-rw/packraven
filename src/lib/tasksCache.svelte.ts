import { api, type TaskBoard } from './api'

// We keep the last loaded task board for the active pack, so switching back to Tasks renders right
// away while refreshing in the background.
export const tasksCache = $state({
  pack: null as string | null,
  board: null as TaskBoard | null,
})

export interface IndexedFile {
  path: string
  name: string
  dir: string
  isDir: boolean
  lowerPath: string
  lowerName: string
  priority: number
}

export interface IndexedMod {
  name: string
  detail: string
  lowerName: string
  lowerDetail: string
}

let cachedFiles: { pack: string; fsSeq: number; entries: IndexedFile[] } | null = null
let filesPromise: { key: string; promise: Promise<IndexedFile[]> } | null = null

let cachedMods: { pack: string; entries: IndexedMod[] } | null = null
let modsPromise: { pack: string; promise: Promise<IndexedMod[]> } | null = null

function filePriority(lowerPath: string): number {
  if (lowerPath === 'changelog.md' || lowerPath === 'packraven.toml') return 0
  if (lowerPath.startsWith('kubejs/')) return 1
  if (lowerPath.startsWith('config/') || lowerPath.startsWith('defaultconfigs/')) return 2
  if (lowerPath.startsWith('datapacks/')) return 3
  return 4
}

export function peekFileIndex(pack: string | null, fsSeq: number): IndexedFile[] | null {
  if (!pack || !cachedFiles) return null
  return cachedFiles.pack === pack && cachedFiles.fsSeq === fsSeq ? cachedFiles.entries : null
}

export function loadFileIndex(pack: string | null, fsSeq: number): Promise<IndexedFile[]> {
  if (!pack) return Promise.resolve([])
  if (cachedFiles && cachedFiles.pack === pack && cachedFiles.fsSeq === fsSeq) {
    return Promise.resolve(cachedFiles.entries)
  }
  const key = `${pack}:${fsSeq}`
  if (filesPromise && filesPromise.key === key) return filesPromise.promise
  const promise = api
    .indexFiles()
    .then(({ paths }) => {
      const entries: IndexedFile[] = []
      for (const raw of paths) {
        const isDir = raw.endsWith('/')
        const path = isDir ? raw.slice(0, -1) : raw
        if (!path) continue
        const cut = path.lastIndexOf('/') + 1
        const name = path.slice(cut)
        const dir = cut > 1 ? path.slice(0, cut - 1) : ''
        const lowerPath = path.toLowerCase()
        entries.push({
          path,
          name,
          dir,
          isDir,
          lowerPath,
          lowerName: name.toLowerCase(),
          priority: filePriority(lowerPath),
        })
      }
      entries.sort((a, b) => a.priority - b.priority || Number(a.isDir) - Number(b.isDir) || a.path.length - b.path.length || a.path.localeCompare(b.path))
      cachedFiles = { pack, fsSeq, entries }
      return entries
    })
    .finally(() => {
      if (filesPromise?.key === key) filesPromise = null
    })
  filesPromise = { key, promise }
  return promise
}

export function peekModIndex(pack: string | null): IndexedMod[] | null {
  if (!pack || !cachedMods) return null
  return cachedMods.pack === pack ? cachedMods.entries : null
}

export function loadModIndex(pack: string | null): Promise<IndexedMod[]> {
  if (!pack) return Promise.resolve([])
  if (cachedMods && cachedMods.pack === pack) return Promise.resolve(cachedMods.entries)
  if (modsPromise && modsPromise.pack === pack) return modsPromise.promise
  const promise = api
    .installedMods()
    .then(({ mods }) => {
      const seen = new Set<string>()
      const entries: IndexedMod[] = []
      for (const mod of mods) {
        const name = mod.name.trim()
        if (!name) continue
        const lowerName = name.toLowerCase()
        if (seen.has(lowerName)) continue
        seen.add(lowerName)
        const fileName = mod.path.split('/').pop() ?? mod.path
        const detail = mod.slug && mod.slug.toLowerCase() !== lowerName ? `${mod.slug} · ${fileName}` : fileName
        entries.push({
          name,
          detail,
          lowerName,
          lowerDetail: `${mod.slug ?? ''} ${mod.path}`.toLowerCase(),
        })
      }
      entries.sort((a, b) => a.lowerName.localeCompare(b.lowerName))
      cachedMods = { pack, entries }
      return entries
    })
    .finally(() => {
      if (modsPromise?.pack === pack) modsPromise = null
    })
  modsPromise = { pack, promise }
  return promise
}
