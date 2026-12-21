import type { Task, TaskColumn, TaskPriority } from './api'

export const DEFAULT_COLUMNS: TaskColumn[] = [
  { id: 'todo', title: 'To do', done: false },
  { id: 'doing', title: 'In progress', done: false },
  { id: 'done', title: 'Done', done: true },
]

export const DEFAULT_TAGS = ['balance', 'bug', 'performance', 'content'] as const

export const TASK_PRIORITIES: { id: TaskPriority; label: string; rank: number; tone: 'fail' | 'warn' | 'none' | 'low' }[] = [
  { id: 'critical', label: 'Critical', rank: 0, tone: 'fail' },
  { id: 'high', label: 'High', rank: 1, tone: 'warn' },
  { id: 'normal', label: 'Normal', rank: 2, tone: 'none' },
  { id: 'low', label: 'Low', rank: 3, tone: 'low' },
]

export function priorityMeta(priority: TaskPriority) {
  return TASK_PRIORITIES.find((p) => p.id === priority) ?? TASK_PRIORITIES[2]
}

export function priorityRank(priority: TaskPriority): number {
  return priorityMeta(priority).rank
}

export function isHighPriority(priority: TaskPriority): boolean {
  return priority === 'critical' || priority === 'high'
}

export function compareByPriority(a: Task, b: Task): number {
  return priorityRank(a.priority) - priorityRank(b.priority) || a.order.localeCompare(b.order) || a.createdAt - b.createdAt
}

export function columnById(columns: TaskColumn[], id: string): TaskColumn | undefined {
  return columns.find((c) => c.id === id)
}

export function columnTitle(columns: TaskColumn[], id: string): string {
  return columnById(columns, id)?.title ?? id
}

export function isDoneColumn(columns: TaskColumn[], id: string): boolean {
  const col = columnById(columns, id)
  return col ? col.done : id === 'done'
}

export function firstOpenColumnId(columns: TaskColumn[]): string {
  return columns.find((c) => !c.done)?.id ?? columns[0]?.id ?? 'todo'
}

export function doneColumnId(columns: TaskColumn[]): string {
  return columns.find((c) => c.done)?.id ?? 'done'
}

export function nextColumnId(columns: TaskColumn[], currentId: string): string {
  if (!columns.length) return currentId
  const idx = columns.findIndex((c) => c.id === currentId)
  if (idx < 0) return columns[0].id
  return columns[(idx + 1) % columns.length].id
}

export function columnDotTone(columns: TaskColumn[], col: TaskColumn): 'todo' | 'active' | 'done' {
  if (col.done) return 'done'
  if (columns[0]?.id === col.id) return 'todo'
  return 'active'
}

export function slugifyColumnId(title: string, existingIds: Set<string>): string {
  const base =
    title
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '') || 'col'
  if (!existingIds.has(base)) return base
  let n = 2
  while (existingIds.has(`${base}-${n}`)) n++
  return `${base}-${n}`
}

export function parseTagsInput(raw: string): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const part of raw.split(',')) {
    const clean = part.trim().toLowerCase()
    if (clean && !seen.has(clean)) {
      seen.add(clean)
      out.push(clean)
    }
  }
  return out
}

export function normalizeVersion(version: string | null | undefined): string | null {
  if (!version) return null
  const cleaned = version.trim().replace(/^v/i, '').trim()
  return cleaned || null
}

function parseComparableVersion(raw: string): { nums: number[]; pre: string[] } | null {
  const withoutBuild = raw.split('+')[0]
  const match = /^(\d+(?:\.\d+)*)(?:-(.+))?$/.exec(withoutBuild)
  if (!match) return null
  const nums = match[1].split('.').map((part) => Number(part))
  const pre = match[2] ? match[2].split(/[.\-_]+/).filter(Boolean) : []
  return { nums, pre }
}

/** Compares two version strings numerically. Returns null when either isn't a numeric version. */
export function compareVersions(a: string | null | undefined, b: string | null | undefined): number | null {
  const na = normalizeVersion(a)
  const nb = normalizeVersion(b)
  if (!na || !nb) return null
  if (na === nb) return 0
  const pa = parseComparableVersion(na)
  const pb = parseComparableVersion(nb)
  if (!pa || !pb) return null

  const len = Math.max(pa.nums.length, pb.nums.length)
  for (let i = 0; i < len; i++) {
    const diff = (pa.nums[i] ?? 0) - (pb.nums[i] ?? 0)
    if (diff !== 0) return diff < 0 ? -1 : 1
  }
  if (!pa.pre.length && !pb.pre.length) return 0
  if (!pa.pre.length) return 1
  if (!pb.pre.length) return -1
  const preLen = Math.max(pa.pre.length, pb.pre.length)
  for (let i = 0; i < preLen; i++) {
    const sa = pa.pre[i]
    const sb = pb.pre[i]
    if (sa === undefined) return -1
    if (sb === undefined) return 1
    const aNum = /^\d+$/.test(sa)
    const bNum = /^\d+$/.test(sb)
    if (aNum && bNum) {
      const diff = Number(sa) - Number(sb)
      if (diff !== 0) return diff < 0 ? -1 : 1
    } else {
      const cmp = sa.toLowerCase().localeCompare(sb.toLowerCase())
      if (cmp !== 0) return cmp < 0 ? -1 : 1
    }
  }
  return 0
}

export function isEarlierVersion(candidate: string | null | undefined, reference: string | null | undefined): boolean {
  const cmp = compareVersions(candidate, reference)
  return cmp !== null && cmp < 0
}

/** Matches tasks targeting `filterVersion`, plus unfinished carry-overs from earlier versions. */
export function matchesVersionFilter(
  taskTarget: string | null | undefined,
  filterVersion: string | null | undefined,
  isDone: boolean,
): boolean {
  const nt = normalizeVersion(taskTarget)
  const nf = normalizeVersion(filterVersion)
  if (!nt || !nf) return false
  if (nt === nf) return true
  if (isDone) return false
  return isEarlierVersion(nt, nf)
}

/** Suggests sensible next version targets from the current pack version (e.g. 0.1.0 -> 0.1.1, 0.2.0). */
export function deferSuggestions(currentVersion: string | null | undefined): string[] {
  const base = normalizeVersion(currentVersion)
  if (!base) return []
  const match = /^(\d+)\.(\d+)(?:\.(\d+))?(.*)$/.exec(base)
  if (!match) return []
  const major = Number(match[1])
  const minor = Number(match[2])
  const hasPatch = match[3] !== undefined
  const patch = hasPatch ? Number(match[3]) : 0
  const nextPatch = hasPatch ? `${major}.${minor}.${patch + 1}` : `${major}.${minor}.1`
  const nextMinor = hasPatch ? `${major}.${minor + 1}.0` : `${major}.${minor + 1}`
  return [...new Set([nextPatch, nextMinor])].filter((v) => v !== base)
}

export function initialsOf(name: string | null | undefined): string {
  if (!name?.trim()) return ''
  const parts = name.trim().split(/[\s_-]+/).filter(Boolean)
  if (parts.length >= 2) return (parts[0][0] + parts[1][0]).toUpperCase()
  return name.trim().slice(0, 2).toUpperCase()
}

export function personTone(name: string | null | undefined): 'a' | 'b' | 'c' | 'none' {
  if (!name?.trim()) return 'none'
  let hash = 0
  for (const ch of name.trim().toLowerCase()) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0
  return (['a', 'b', 'c'] as const)[hash % 3]
}

export function shortTarget(target: string): string {
  const clean = target.replace(/\\/g, '/').replace(/\/+$/, '')
  const parts = clean.split('/').filter(Boolean)
  if (parts.length <= 2) return clean
  return `${parts[parts.length - 2]}/${parts[parts.length - 1]}`
}

export function formatRelativeTime(timestampMs: number | null, nowMs: number): string {
  if (!timestampMs) return ''
  const sec = Math.max(0, Math.floor((nowMs - timestampMs) / 1000))
  if (sec < 5) return 'just now'
  if (sec < 60) return `${sec}s ago`
  const min = Math.floor(sec / 60)
  if (min < 60) return `${min}m ago`
  const hr = Math.floor(min / 60)
  if (hr < 24) return `${hr}h ago`
  return `${Math.floor(hr / 24)}d ago`
}

/** Computes a lexicographic order string strictly between `before` and `after` (a-z alphabet with 0-9 lower digits). */
export function orderBetween(before: string | null, after: string | null): string {
  const ALPHABET = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz'
  const MIN = 0
  const MAX = ALPHABET.length - 1
  const MID = Math.floor(ALPHABET.length / 2)
  const indexOf = (ch: string) => {
    const idx = ALPHABET.indexOf(ch)
    return idx >= 0 ? idx : MID
  }

  const a = before ?? ''
  const b = after ?? ''
  if (!before && !after) return ALPHABET[MID]
  if (!before) {
    for (let i = 0; i < b.length; i++) {
      const cb = indexOf(b[i])
      if (cb > MIN + 1) return b.slice(0, i) + ALPHABET[Math.floor((MIN + cb) / 2)]
      if (cb > MIN) return b.slice(0, i) + ALPHABET[MIN] + ALPHABET[MID]
    }
    return ALPHABET[MIN] + b
  }
  if (!after) {
    for (let i = a.length - 1; i >= 0; i--) {
      const ca = indexOf(a[i])
      if (ca < MAX) return a.slice(0, i) + ALPHABET[Math.min(MAX, ca + 1)]
    }
    return a + ALPHABET[MID]
  }
  if (a >= b) return a + ALPHABET[MID]

  let prefix = ''
  const len = Math.max(a.length, b.length)
  for (let i = 0; i < len; i++) {
    const ca = i < a.length ? indexOf(a[i]) : MIN
    const cb = i < b.length ? indexOf(b[i]) : MAX
    if (ca === cb) {
      prefix += ALPHABET[ca]
      continue
    }
    if (cb - ca > 1) {
      return prefix + ALPHABET[Math.floor((ca + cb) / 2)]
    }
    // Adjacent characters: keep a's prefix and step above the remainder of a.
    prefix += ALPHABET[ca]
    for (let j = i + 1; j <= a.length; j++) {
      const nextA = j < a.length ? indexOf(a[j]) : MIN
      if (nextA < MAX - 1) return prefix + ALPHABET[Math.floor((nextA + MAX + 1) / 2)]
      prefix += ALPHABET[nextA]
    }
    return prefix + ALPHABET[MID]
  }
  return a + ALPHABET[MID]
}
