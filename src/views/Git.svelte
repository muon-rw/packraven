<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'
  import { ask } from '@tauri-apps/plugin-dialog'
  import { api, errorText, type CommitDetail, type ConflictChoice, type FileChange, type GitDiff, type LineAction, type ModConflict, type Prefer, type UntrackPreview } from '../lib/api'
  import { gitCache, gitCommitCache, gitDiffCache } from '../lib/gitCache.svelte'
  import { job, onJobEnd } from '../lib/jobs.svelte'
  import { nav, showInFiles } from '../lib/nav.svelte'
  import { confirmDiscard, discardChanges, ignoreItems, stopTracking, untrackItems, untrackLabel, untrackedNotice, type Feedback } from '../lib/gitActions'
  import { LOCKFILE } from '../lib/modsync'
  import { viewerFor } from '../lib/viewers'
  import { openIgnoreDialog } from '../lib/ignoreDialog.svelte'
  import { changeRows, type ChangeRow } from '../lib/changeTree'
  import { RangeSelection, isPlainClick } from '../lib/rangeSelection'
  import { commandKey, fileManager, isMac, shortcut } from '../lib/platform'
  import type { MenuItem } from '../lib/menu'
  import ContextMenu from '../components/ContextMenu.svelte'
  import Twisty from '../components/Twisty.svelte'
  import Notice from '../components/Notice.svelte'
  import LogView from '../components/LogView.svelte'
  import LinkedText from '../components/LinkedText.svelte'
  import Splitter from '../components/Splitter.svelte'
  import DiffView from '../components/DiffView.svelte'
  import ImageDiff from '../components/ImageDiff.svelte'
  import UntrackIgnoredDialog, { type UntrackResult } from '../components/UntrackIgnoredDialog.svelte'
  import { StoredSplit, clamp } from '../lib/storedSplit.svelte'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'
  import { paneFocus } from '../lib/panes.svelte'
  import { presenceContext } from '../lib/presence.svelte'
  import { refreshOpenTabs } from '../lib/workspace.svelte'

  let { pack, onchange }: { pack: string | null; onchange: () => void } = $props()

  type Group = 'staged' | 'unstaged'
  type Layout = 'list' | 'tree'
  type Selection = { path: string; staged: boolean; untracked: boolean; status: string | null; origPath: string | null }

  const LAYOUT_KEY = 'packraven.gitLayout'

  untrack(() => {
    if (gitCache.pack === pack) return
    gitCache.pack = pack
    gitCache.status = null
    gitCache.commits = []
    gitCache.stashes = []
    gitDiffCache.clear()
    gitCommitCache.clear()
  })

  let status = $derived(gitCache.status)
  let commits = $derived(gitCache.commits)
  let stashes = $derived(gitCache.stashes)
  // Selection keys are the group and path, with a trailing slash for folder rows in the tree.
  const keys = new SvelteSet<string>()
  const picker = new RangeSelection(keys)
  const inFocusedPane = paneFocus()

  useBack(BACK_PRIORITY.prompt, () => {
    if (!inFocusedPane()) return false
    if (stashing) {
      if (busy) return true
      cancelStash(true)
      return true
    }
    if (pullStashPrompt) {
      cancelPullStash(true)
      return true
    }
    if (mergeConflicts) {
      mergeConflicts = null
      return true
    }
    if (conflicts) {
      conflicts = null
      pullWithStash = false
      tick().then(() => pullButtonEl?.focus())
      return true
    }
    return false
  })

  useBack(BACK_PRIORITY.detail, () => {
    if (!inFocusedPane() || !selectedCommit) return false
    closeCommit()
    return true
  })

  useBack(BACK_PRIORITY.selection, () => {
    if (!inFocusedPane() || keys.size <= 1) return false
    picker.only(focused ?? [...keys][0])
    return true
  })
  const collapsed = new SvelteSet<string>()
  let focused = $state<string | null>(null)
  let layout = $state<Layout>(storedLayout())
  let diff = $state<GitDiff | null>(null)
  let diffLoading = $state(false)
  let diffEl = $state<HTMLElement>()
  let selectedCommit = $state<string | null>(null)
  let commitDetail = $state<CommitDetail | null>(null)
  let commitLoading = $state(false)
  let commitError = $state<string | null>(null)
  let commitSeq = 0
  let focusedCommit = $state<string | null>(null)
  let message = $state('')
  let error = $state<string | null>(null)
  let loadError = $state<string | null>(null)
  let lastAction = $state<string | null>(null)
  let notice = $state<string | null>(null)
  let menu = $state<{ x: number; y: number; items: MenuItem[]; scroller: EventTarget | null } | null>(null)
  let conflicts = $state<ModConflict[] | null>(null)
  let pullStashPrompt = $state<{ dirtyFiles: number; conflicts: ModConflict[] } | null>(null)
  let pullWithStash = $state(false)
  let pullButtonEl = $state<HTMLButtonElement>()
  let pullStashEl = $state<HTMLButtonElement>()
  let pullConflictEl = $state<HTMLButtonElement>()
  let mergeConflicts = $state<{ source: string; conflicts: ModConflict[] } | null>(null)
  let checkingPull = $state(false)
  let workingOp = $state<string | null>(null)
  let stashing = $state(false)
  let stashMessage = $state('')
  let stashInputEl = $state<HTMLInputElement>()
  let stashTriggerEl = $state<HTMLButtonElement>()
  let okNotice = $state<string | null>(null)
  let reviewingIgnored = $state<string[] | null>(null)
  let untracked = $state<string[] | null>(null)
  let untrackedNoticeEl = $state<HTMLElement>()
  let changesHeading = $state<HTMLElement>()
  let summaryUntrack = $state<UntrackPreview | null>(null)

  const statusNames: Record<string, string> = {
    M: 'Modified',
    A: 'Added',
    D: 'Deleted',
    R: 'Renamed',
    C: 'Copied',
    T: 'Type changed',
    '?': 'New',
    U: 'Conflict',
  }

  // The poll clears only its own error, so a failed stage or commit stays on screen until your next action.
  // Each reload gets a sequence number so a slower poll never overwrites a fresher post-action status.
  let loadSeq = 0
  let appliedLoadSeq = 0
  let activeLoads = 0

  async function load() {
    const seq = ++loadSeq
    activeLoads++
    try {
      const result = await api.gitOverview()
      if (seq < appliedLoadSeq || gitCache.pack !== pack) return
      appliedLoadSeq = seq
      gitCache.status = result.status
      gitCache.commits = result.commits
      gitCache.stashes = result.stashes
      if (result.status.merging && result.status.conflicted.length === 0 && !message.trim() && result.status.mergeMessage) {
        message = result.status.mergeMessage
      }
      loadError = null
      for (const key of [...keys]) if (!changesFor(key).length) keys.delete(key)
    } catch (e) {
      if (seq >= appliedLoadSeq && gitCache.pack === pack) loadError = errorText(e)
    } finally {
      activeLoads--
    }
  }

  // Each tick we also re-read the open diff, so edits on disk show up without you reselecting the file.
  function poll() {
    if (document.hidden || activeLoads > 0) return
    load().then(() => selected && loadDiff(selected, false))
  }

  const SIDE_GAP = 24
  const SIDE_MIN = 260
  const DIFF_MIN = 360
  const sideSplit = new StoredSplit('packraven.gitSideWidth')
  let workWidth = $state(0)
  let splitTotal = $derived(workWidth - SIDE_GAP)
  let sideMax = $derived(splitTotal - DIFF_MIN)
  let sideWidth = $derived(clamp(sideSplit.value ?? splitTotal * 0.34, SIDE_MIN, sideMax))
  // Below this, the diff beside the list would be too narrow to read (including 960@125% zoom),
  // so we stack the diff under the list.
  let stacked = $derived(workWidth > 0 && workWidth < SIDE_MIN + SIDE_GAP + 300)

  function storedLayout(): Layout {
    try {
      return localStorage.getItem(LAYOUT_KEY) === 'tree' ? 'tree' : 'list'
    } catch {
      return 'list'
    }
  }

  // Folder rows only exist in the tree, so we drop them from the selection when you leave it.
  function setLayout(next: Layout) {
    layout = next
    if (next === 'list') for (const key of [...keys]) if (key.endsWith('/')) keys.delete(key)
    try {
      localStorage.setItem(LAYOUT_KEY, next)
    } catch {}
  }

  function keyOf(group: Group, row: { path: string; isDir: boolean }) {
    return `${group}:${row.path}${row.isDir ? '/' : ''}`
  }

  function parseKey(key: string) {
    const at = key.indexOf(':')
    const rest = key.slice(at + 1)
    const isDir = rest.endsWith('/')
    return { group: key.slice(0, at) as Group, path: isDir ? rest.slice(0, -1) : rest, isDir }
  }

  function changesFor(key: string): FileChange[] {
    const { group, path, isDir } = parseKey(key)
    return groupChanges[group].filter((c) => (isDir ? c.path.startsWith(`${path}/`) : c.path === path))
  }

  function selectedChanges(group: Group) {
    const found = new Map<string, FileChange>()
    for (const key of keys) if (key.startsWith(`${group}:`)) for (const change of changesFor(key)) found.set(change.path, change)
    return [...found.values()]
  }

  function selectedPaths() {
    return [...new Set([...keys].map((key) => parseKey(key).path))]
  }

  onMount(() => {
    load()
    const timer = setInterval(poll, 5000)
    return () => clearInterval(timer)
  })

  // Reload right away when you switch or create a branch from the rail.
  let seenRevision = gitCache.revision
  $effect(() => {
    const rev = gitCache.revision
    if (rev === seenRevision) return
    seenRevision = rev
    load()
  })

  onJobEnd('git', (phase) => {
    if (lastAction === 'pull') {
      gitDiffCache.clear()
      refreshOpenTabs()
    }
    gitCache.revision++
    load()
    onchange()
    if (phase === 'done' && lastAction === 'commit') message = ''
  })

  // Dismiss a stale pull-stash prompt if the working tree is cleaned or a merge starts externally.
  $effect(() => {
    if (!pullStashPrompt || busy) return
    const dirtyCount = (status?.staged.length ?? 0) + (status?.unstaged.length ?? 0)
    if (status?.merging || dirtyCount === 0) {
      pullStashPrompt = null
    }
  })

  // We clear the old diff on a new selection, so the header never sits over another file's changes.
  // A poll that finds the same diff leaves it alone, so the lines you picked stay picked.
  let diffSeq = 0
  let appliedDiffSeq = 0
  // A diff from the cache may be stale, so we only apply picked lines once git confirms it.
  let diffConfirmed = $state(false)

  function diffCacheKey(current: Selection) {
    return `${current.staged ? 's' : 'u'}:${current.path}`
  }

  function applyDiff(current: Selection, next: GitDiff, seq: number) {
    if (seq < appliedDiffSeq || selected !== current) return
    appliedDiffSeq = seq
    if (gitCache.pack === pack) gitDiffCache.set(diffCacheKey(current), next)
    if (next.text !== diff?.text || next.binary !== diff.binary || next.truncated !== diff.truncated) diff = next
    diffConfirmed = true
  }

  function loadDiff(current: Selection, fresh: boolean) {
    const seq = ++diffSeq
    if (fresh) {
      diffConfirmed = false
      const cached = gitCache.pack === pack ? gitDiffCache.get(diffCacheKey(current)) : undefined
      if (cached) {
        diff = cached
        diffLoading = false
      } else {
        diff = null
        diffLoading = true
      }
    }
    return api
      .gitDiff(current.path, current.staged, current.untracked)
      .then((d) => applyDiff(current, d, seq))
      .catch((e) => seq >= appliedDiffSeq && selected === current && (error = errorText(e)))
      .finally(() => seq >= appliedDiffSeq && selected === current && (diffLoading = false))
  }

  $effect(() => {
    const current = selected
    if (!current) {
      diff = null
      return
    }
    loadDiff(current, true)
  })

  // BranchPicker's "Merge into <current>..." hands off to Git via nav.mergeBranch.
  $effect(() => {
    const source = nav.mergeBranch
    if (!source) return
    nav.mergeBranch = null
    untrack(() => startMerge(source))
  })

  function loadCommitDetail(hash: string) {
    const seq = ++commitSeq
    const cached = gitCache.pack === pack ? gitCommitCache.get(hash) : undefined
    if (cached) {
      commitDetail = cached
      commitError = null
      commitLoading = false
      return
    }
    commitDetail = null
    commitError = null
    commitLoading = true
    api
      .gitCommitDetail(hash)
      .then((detail) => {
        if (seq !== commitSeq || selectedCommit !== hash) return
        if (gitCache.pack === pack) gitCommitCache.set(hash, detail)
        commitDetail = detail
      })
      .catch((e) => {
        if (seq === commitSeq && selectedCommit === hash) commitError = errorText(e)
      })
      .finally(() => {
        if (seq === commitSeq && selectedCommit === hash) commitLoading = false
      })
  }

  $effect(() => {
    const hash = selectedCommit
    if (!hash) {
      commitDetail = null
      commitError = null
      commitLoading = false
      return
    }
    untrack(() => loadCommitDetail(hash))
  })

  function closeCommit() {
    const closing = selectedCommit
    const restore = !!diffEl?.contains(document.activeElement) || document.activeElement === document.body
    selectedCommit = null
    commitDetail = null
    commitError = null
    if (restore && closing) {
      focusedCommit = closing
      tick().then(() => document.querySelector<HTMLElement>(`ol.history [data-hash="${CSS.escape(closing)}"]`)?.focus({ preventScroll: true }))
    }
  }

  function selectCommit(hash: string) {
    keys.clear()
    focused = null
    focusedCommit = hash
    if (selectedCommit === hash) closeCommit()
    else selectedCommit = hash
  }

  function onHistoryKey(event: KeyboardEvent) {
    if (!commits.length) return
    const index = commits.findIndex((c) => c.hash === (focusedCommit ?? selectedCommit ?? commits[0].hash))
    if (index < 0) return
    const focusAt = (to: number) => {
      const target = commits[Math.max(0, Math.min(to, commits.length - 1))]
      if (!target) return
      focusedCommit = target.hash
      tick().then(() => document.querySelector<HTMLElement>(`ol.history [data-hash="${CSS.escape(target.hash)}"]`)?.focus())
    }
    if (event.key === 'ArrowDown') focusAt(index + 1)
    else if (event.key === 'ArrowUp') focusAt(index - 1)
    else if (event.key === 'Home') focusAt(0)
    else if (event.key === 'End') focusAt(commits.length - 1)
    else return
    event.preventDefault()
  }

  // The Files tree's "Show diff" sends you here with a path to select.
  $effect(() => {
    const path = nav.diffPath
    if (!path || !status) return
    nav.diffPath = null
    const group: Group | null = status.unstaged.some((c) => c.path === path) ? 'unstaged' : status.staged.some((c) => c.path === path) ? 'staged' : null
    if (!group) return
    selectedCommit = null
    for (let at = path.indexOf('/'); at > 0; at = path.indexOf('/', at + 1)) collapsed.delete(`${group}:${path.slice(0, at)}`)
    const key = keyOf(group, { path, isDir: false })
    picker.only(key)
    focused = key
    tick().then(() => rowElement(key)?.scrollIntoView({ block: 'nearest' }))
  })

  async function run(action: () => Promise<void>) {
    try {
      error = null
      notice = null
      okNotice = null
      untracked = null
      await action()
      await load()
      onchange()
    } catch (e) {
      error = errorText(e)
    }
  }

  async function discard(changes: FileChange[]) {
    if (changes.length && (await confirmDiscard(changes))) await run(() => discardChanges(changes))
  }

  function stage(changes: FileChange[]) {
    if (changes.length) run(() => api.gitStage(changes.map((c) => c.path)))
  }

  function unstage(changes: FileChange[]) {
    if (changes.length) run(() => api.gitUnstage(changes.map((c) => c.path)))
  }

  const feedback: Feedback = {
    ondone: () => (load(), onchange()),
    onerror: (text) => (error = text),
    onnotice: (text) => (notice = text),
    onuntracked: showUntracked,
  }

  // Untracking acts on the changed files you picked, not every tracked file under a folder row.
  function selectedChangePaths() {
    return [...new Set([...selectedStaged, ...selectedUnstaged].map((c) => c.path))]
  }

  // The control you used to get here may be gone after untracking, so we move focus to the result.
  function showUntracked(paths: string[]) {
    notice = null
    untracked = paths
    tick().then(() => untrackedNoticeEl?.focus())
  }

  function undoUntrack() {
    const paths = untracked
    if (paths) run(() => api.gitUnstage(paths))
  }

  function untrackedIgnored({ untracked: paths, stillIgnored }: UntrackResult) {
    reviewingIgnored = null
    if (paths.length) showUntracked(paths)
    else {
      untracked = null
      tick().then(() => changesHeading?.focus())
    }
    if (stillIgnored.length) {
      const one = stillIgnored.length === 1
      notice = `Git can't keep ${one ? stillIgnored[0] : `${stillIgnored.length} files`} tracked with an exception, because your .gitignore leaves out ${one ? 'its folder' : 'their folders'}. In .gitignore, leave out the folder's contents instead, like config/spark/* rather than config/spark/.`
    }
    load()
    onchange()
  }

  async function ignoreSelection() {
    const paths = selectedPaths()
    try {
      openIgnoreDialog({ paths, options: await api.gitIgnoreOptions(paths), chosen: 0, feedback })
    } catch (e) {
      error = errorText(e)
    }
  }

  async function attempt(action: () => Promise<void>) {
    try {
      error = null
      await action()
    } catch (e) {
      error = errorText(e)
    }
  }

  function rowElement(key: string) {
    return document.querySelector<HTMLElement>(`.changes [data-key="${CSS.escape(key)}"]`)
  }

  async function focusKey(key: string) {
    focused = key
    await tick()
    rowElement(key)?.focus()
  }

  function toggleFolder(group: Group, path: string, open = collapsed.has(`${group}:${path}`)) {
    if (open) collapsed.delete(`${group}:${path}`)
    else collapsed.add(`${group}:${path}`)
  }

  function onRowClick(event: MouseEvent, group: Group, row: ChangeRow) {
    selectedCommit = null
    const key = keyOf(group, row)
    focused = key
    picker.click(event, key, order[group])
    if (isPlainClick(event) && row.isDir) toggleFolder(group, row.path)
  }

  function onRowDoubleClick(event: MouseEvent, group: Group, row: ChangeRow) {
    if (row.isDir || !isPlainClick(event)) return
    const changes = changesFor(keyOf(group, row))
    if (group === 'staged') unstage(changes)
    else stage(changes)
  }

  // We add the focused row to the selection first, so keys act on the row you can see is focused.
  function onGroupKey(event: KeyboardEvent, group: Group) {
    const list = order[group]
    const index = list.indexOf(focused ?? '')
    const row = rowsByGroup[group][index]
    if (!row) return
    const key = list[index]
    const move = (to: number) => {
      selectedCommit = null
      const target = list[Math.max(0, Math.min(to, list.length - 1))]
      if (event.shiftKey) picker.range(list, target)
      else picker.only(target)
      focusKey(target)
    }
    const ensureSelected = () => keys.has(key) || picker.only(key)
    const folderOpen = row.isDir && !collapsed.has(`${group}:${row.path}`)
    if (commandKey(event) && event.key.toLowerCase() === 'a') {
      selectedCommit = null
      picker.replace(list)
    } else if (event.key === 'ArrowDown') {
      move(index + 1)
    } else if (event.key === 'ArrowUp') {
      move(index - 1)
    } else if (event.key === 'Home') {
      move(0)
    } else if (event.key === 'End') {
      move(list.length - 1)
    } else if (event.key === 'ArrowRight' && row.isDir) {
      if (folderOpen) move(index + 1)
      else toggleFolder(group, row.path, true)
    } else if (event.key === 'ArrowLeft' && folderOpen) {
      toggleFolder(group, row.path, false)
    } else if (event.key === 'ArrowLeft' && row.depth > 0) {
      move(rowsByGroup[group].findLastIndex((r, i) => i < index && r.depth === row.depth - 1))
    } else if (event.key === ' ') {
      selectedCommit = null
      if (commandKey(event)) picker.toggle(key)
      else if (event.shiftKey) picker.range(list, key)
      else picker.only(key)
    } else if (event.key === 'Enter') {
      ensureSelected()
      if (group === 'staged') unstage(selectedStaged)
      else stage(selectedUnstaged)
    } else if (event.key === 'Delete' || (isMac && event.metaKey && event.key === 'Backspace')) {
      ensureSelected()
      discard(selectedUnstaged)
    } else if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      ensureSelected()
      const rect = (event.target as HTMLElement).getBoundingClientRect()
      openSelectionMenu(rect.left + 24, rect.bottom, event.target)
    } else {
      return
    }
    event.preventDefault()
  }

  function onRowMenu(event: MouseEvent, group: Group, row: ChangeRow) {
    event.preventDefault()
    event.stopPropagation()
    selectedCommit = null
    const key = keyOf(group, row)
    if (!keys.has(key)) picker.only(key)
    focused = key
    // The keyboard menu key fires contextmenu without pointer coordinates.
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
    const fromKeyboard = !event.clientX && !event.clientY
    openSelectionMenu(fromKeyboard ? rect.left + 24 : event.clientX, fromKeyboard ? rect.bottom : event.clientY, event.currentTarget)
  }

  // A deleted file has nothing on disk to open or show, but you can still copy its path.
  async function openSelectionMenu(x: number, y: number, scroller: EventTarget | null) {
    const staged = selectedStaged
    const unstaged = selectedUnstaged
    const paths = selectedPaths()
    const only = keys.size === 1 ? [...keys][0] : null
    const single = only ? parseKey(only) : null
    const exists = single?.isDir || (!!only && changesFor(only)[0]?.status !== 'D')
    const mixed = staged.length > 0 && unstaged.length > 0
    const files = (n: number) => (n === 1 && !mixed ? '' : ` ${n} ${n === 1 ? 'file' : 'files'}`)
    const [ignore, untrack] = await Promise.all([ignoreItems(paths, feedback), untrackItems(selectedChangePaths(), feedback)])
    menu = {
      x,
      y,
      scroller,
      items: [
        ...(unstaged.length ? [{ label: `Stage${files(unstaged.length)}`, shortcut: 'Enter', run: () => stage(unstaged) }] : []),
        ...(staged.length ? [{ label: `Unstage${files(staged.length)}`, shortcut: unstaged.length ? undefined : 'Enter', run: () => unstage(staged) }] : []),
        'separator',
        ...(single && exists
          ? [
              { label: 'Open in Files', run: () => showInFiles(single.path) },
              ...(single.isDir ? [] : [{ label: 'Open in default app', run: () => attempt(() => api.openWithDefaultApp(single.path)) }]),
              { label: `Show in ${fileManager}`, run: () => attempt(async () => revealItemInDir(await api.absolutePath(single.path))) },
            ]
          : []),
        'separator',
        { label: paths.length > 1 ? 'Copy paths' : 'Copy path', run: () => attempt(() => api.copyPaths(paths, true)) },
        { label: paths.length > 1 ? 'Copy relative paths' : 'Copy relative path', run: () => attempt(() => api.copyPaths(paths, false)) },
        'separator',
        ...(ignore.length ? [{ label: 'Add to .gitignore', items: ignore }] : []),
        ...untrack,
        ...(unstaged.length
          ? ['separator' as const, { label: `Discard changes${unstaged.length === 1 ? '' : ` to ${unstaged.length} files`}`, shortcut: shortcut('Delete'), danger: true, run: () => discard(unstaged) }]
          : []),
      ],
    }
  }

  const DISCARD_PREVIEW_LINES = 6
  const DISCARD_PREVIEW_CHARS = 60

  function discardPreview(text: string, lines: number[]) {
    const raw = text.split('\n')
    const shown = lines.slice(0, DISCARD_PREVIEW_LINES).map((i) => {
      const line = (raw[i] ?? '').replace(/\r$/, '')
      const body = line.slice(1)
      return `${line[0] === '+' ? '+' : '−'} ${body.length > DISCARD_PREVIEW_CHARS ? `${body.slice(0, DISCARD_PREVIEW_CHARS - 1)}…` : body}`
    })
    const more = lines.length - shown.length
    return [...shown, ...(more > 0 ? [`and ${more} more`] : [])].join('\n')
  }

  // DiffView shows apply errors next to the lines, so we throw them back to it instead of
  // reporting them in this column. A false result means you cancelled.
  async function applyLines(action: LineAction, lines: number[]) {
    const current = selected
    const shown = diff
    if (!current || !shown) return false
    if (!diffConfirmed) throw 'packraven is still checking this diff against the file. Try again in a moment.'
    if (action === 'discard') {
      const count = lines.length
      const confirmed = await ask(
        `Discard ${count === 1 ? 'this line' : `these ${count} lines`} in ${current.path}?\n\n${discardPreview(shown.text, lines)}\n\npackraven deletes the added lines and puts the removed ones back. This can't be undone.`,
        { title: 'Discard lines', kind: 'warning', okLabel: 'Discard', cancelLabel: 'Cancel' },
      )
      if (!confirmed) return false
    }
    try {
      await api.gitApplyLines(current.path, shown.text, lines, action)
    } catch (e) {
      throw errorText(e)
    } finally {
      const seq = ++diffSeq
      const nextDiff = api.gitDiff(current.path, current.staged, current.untracked).then(
        (d) => ({ ok: true as const, d }),
        (e) => ({ ok: false as const, e }),
      )
      // Show remaining diff changes as soon as git diff finishes instead of waiting on status;
      // an empty diff waits for status so a fully reverted file closes without flashing "No content changes".
      nextDiff.then((res) => {
        if (res.ok && res.d.text.trim()) applyDiff(current, res.d, seq)
      })
      const [res] = await Promise.all([nextDiff, load()])
      if (res.ok) applyDiff(current, res.d, seq)
      else if (seq >= appliedDiffSeq && selected === current) error = errorText(res.e)
      onchange()
    }
    return true
  }

  async function commit() {
    if (!canCommit) return
    lastAction = 'commit'
    await run(() => api.gitCommit(message))
  }

  async function sync(action: 'fetch' | 'push') {
    lastAction = action
    await run(() => api.gitSync(action))
  }

  function cancelPullStash(refocus: boolean) {
    pullStashPrompt = null
    pullWithStash = false
    if (refocus) tick().then(() => pullButtonEl?.focus())
  }

  // We fetch and merge the mod lists first, so you choose between conflicting mods before git changes anything.
  async function pull() {
    if (status?.merging) return
    lastAction = 'pull'
    conflicts = null
    pullStashPrompt = null
    pullWithStash = false
    checkingPull = true
    try {
      error = null
      const preview = await api.gitPullPreview()
      if (preview.diverged && preview.dirtyFiles > 0) {
        pullStashPrompt = { dirtyFiles: preview.dirtyFiles, conflicts: preview.conflicts }
        tick().then(() => pullStashEl?.focus())
        return
      }
      if (preview.conflicts.length) {
        conflicts = preview.conflicts
        tick().then(() => pullConflictEl?.focus())
        return
      }
    } catch (e) {
      error = `Couldn't check the remote: ${errorText(e)}`
      return
    } finally {
      checkingPull = false
    }
    await run(() => api.gitSync('pull'))
  }

  async function confirmStashAndPull() {
    const active = pullStashPrompt
    if (!active || busy) return
    pullStashPrompt = null
    if (active.conflicts.length) {
      pullWithStash = true
      conflicts = active.conflicts
      tick().then(() => pullConflictEl?.focus())
      return
    }
    lastAction = 'pull'
    await run(() => api.gitSync('pull', null, true))
  }

  async function pullPreferring(prefer: Prefer) {
    const stash = pullWithStash
    conflicts = null
    pullWithStash = false
    lastAction = 'pull'
    await run(() => api.gitSync('pull', prefer, stash))
  }

  async function startMerge(source: string) {
    error = null
    notice = null
    okNotice = null
    mergeConflicts = null
    workingOp = `merge:${source}`
    try {
      const preview = await api.gitMergePreview(source)
      if (preview.alreadyUpToDate) {
        notice = `${preview.target} already includes everything from ${preview.source}.`
        return
      }
      if (preview.conflicts.length) {
        mergeConflicts = { source: preview.source, conflicts: preview.conflicts }
        return
      }
      await runMerge(preview.source, null)
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  async function runMerge(source: string, prefer: Prefer | null) {
    mergeConflicts = null
    workingOp = `merge:${source}`
    try {
      error = null
      notice = null
      okNotice = null
      const result = await api.gitMergeBranch(source, prefer)
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([load(), refreshOpenTabs()])
      onchange()
      if (result.outcome === 'upToDate') {
        notice = `Already up to date with ${source}.`
      } else if (result.outcome !== 'conflicts') {
        okNotice = result.restoredMods ? `Merged ${source} and restored mods.` : `Merged ${source}.`
      }
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  async function resolveConflict(path: string, choice: ConflictChoice) {
    workingOp = `resolve:${path}`
    try {
      error = null
      notice = null
      const restored = await api.gitResolveConflict(path, choice)
      gitDiffCache.clear()
      await Promise.all([load(), refreshOpenTabs()])
      onchange()
      okNotice = restored
        ? `Kept ${choice === 'ours' ? 'yours' : 'theirs'} for ${path} and restored mods.`
        : `Kept ${choice === 'ours' ? 'yours' : 'theirs'} for ${path} and marked it resolved.`
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  async function abortMerge() {
    const confirmed = await ask('Abort this merge? Any conflict resolutions you made since starting it will be discarded.', {
      title: 'Abort merge',
      kind: 'warning',
      okLabel: 'Abort merge',
      cancelLabel: 'Keep resolving',
    })
    if (!confirmed) return
    workingOp = 'abort-merge'
    try {
      error = null
      notice = null
      await api.gitAbortMerge()
      message = ''
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([load(), refreshOpenTabs()])
      onchange()
      okNotice = 'Aborted the merge.'
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  function startStash() {
    stashing = true
    stashMessage = ''
    tick().then(() => stashInputEl?.focus())
  }

  function cancelStash(refocus: boolean) {
    stashing = false
    stashMessage = ''
    if (refocus) tick().then(() => stashTriggerEl?.focus())
  }

  async function submitStash(event: SubmitEvent) {
    event.preventDefault()
    if (busy) return
    workingOp = 'stash-push'
    try {
      error = null
      notice = null
      const restored = await api.gitStashPush(stashMessage.trim() || null)
      stashing = false
      stashMessage = ''
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([load(), refreshOpenTabs()])
      onchange()
      okNotice = restored ? 'Stashed your changes and restored mods to HEAD.' : 'Stashed your changes.'
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  async function applyStash(reference: string, pop: boolean) {
    workingOp = `stash:${reference}`
    try {
      error = null
      notice = null
      const result = await api.gitStashApply(reference, pop)
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([load(), refreshOpenTabs()])
      onchange()
      if (!result.conflicts.length) {
        okNotice = result.restoredMods
          ? `${pop ? 'Popped' : 'Applied'} ${reference} and restored its mods.`
          : `${pop ? 'Popped' : 'Applied'} ${reference}.`
      }
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  async function dropStash(reference: string, label: string) {
    const confirmed = await ask(`Drop ${reference} ("${label}")? This deletes the stashed changes and can't be undone.`, {
      title: 'Drop stash',
      kind: 'warning',
      okLabel: 'Drop stash',
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    workingOp = `stash:${reference}`
    try {
      error = null
      notice = null
      await api.gitStashDrop(reference)
      await load()
      okNotice = `Dropped ${reference}.`
    } catch (e) {
      error = errorText(e)
    } finally {
      workingOp = null
    }
  }

  function split(path: string) {
    const index = path.lastIndexOf('/')
    return index < 0 ? { dir: '', name: path } : { dir: path.slice(0, index + 1), name: path.slice(index + 1) }
  }

  let busy = $derived(job('git').phase === 'running' || checkingPull || !!workingOp)
  let uncommittedCount = $derived((status?.staged.length ?? 0) + (status?.unstaged.length ?? 0))
  let hasUncommitted = $derived(uncommittedCount > 0)
  let detachedHead = $derived(status?.branch === 'HEAD')
  let readyToFinishMerge = $derived(!!status?.merging && status.conflicted.length === 0)
  let canCommit = $derived(!busy && (!!status?.staged.length || readyToFinishMerge) && !status?.conflicted.length && message.trim().length > 0)
  let commitHint = $derived(
    status?.conflicted.length
      ? 'Resolve all merge conflicts before committing.'
      : !status?.staged.length && !readyToFinishMerge
        ? status?.unstaged.length
          ? 'Stage something, then you can commit it.'
          : 'Nothing to commit.'
        : !message.trim()
          ? 'Write a message describing the change.'
          : null,
  )
  let publishBranch = $derived(!!status?.hasRemote && status.hasCommits && !status.upstream)
  let groupChanges = $derived({ staged: status?.staged ?? [], unstaged: status?.unstaged ?? [] })
  let rowsByGroup = $derived({
    staged: changeRows(groupChanges.staged, layout === 'tree', (dir) => collapsed.has(`staged:${dir}`)),
    unstaged: changeRows(groupChanges.unstaged, layout === 'tree', (dir) => collapsed.has(`unstaged:${dir}`)),
  })
  let order = $derived({ staged: rowsByGroup.staged.map((r) => keyOf('staged', r)), unstaged: rowsByGroup.unstaged.map((r) => keyOf('unstaged', r)) })
  let historyTabStop = $derived(
    focusedCommit && commits.some((c) => c.hash === focusedCommit)
      ? focusedCommit
      : selectedCommit && commits.some((c) => c.hash === selectedCommit)
        ? selectedCommit
        : commits[0]?.hash ?? null,
  )
  let selectedCommitMeta = $derived(selectedCommit ? commits.find((c) => c.hash === selectedCommit) ?? null : null)
  let tabStop = $derived({
    staged: focused && order.staged.includes(focused) ? focused : order.staged[0],
    unstaged: focused && order.unstaged.includes(focused) ? focused : order.unstaged[0],
  })
  let selectedStaged = $derived(selectedChanges('staged'))
  let selectedUnstaged = $derived(selectedChanges('unstaged'))
  // We show a diff when you select exactly one file. Each poll replaces every change, so we keep
  // the selected one's status as text and only reload the diff when that text changes, such as
  // when staging some of a new file's lines makes git track it.
  let diffKey = $derived(keys.size === 1 && ![...keys][0].endsWith('/') ? [...keys][0] : null)
  let selectedChange = $derived.by(() => {
    if (!diffKey) return null
    const { group, path } = parseKey(diffKey)
    const change = groupChanges[group].find((c) => c.path === path)
    return change ? `${change.status}\0${change.origPath ?? ''}` : null
  })
  let selected = $derived.by((): Selection | null => {
    if (!diffKey) return null
    const { group, path } = parseKey(diffKey)
    const [status, origPath] = selectedChange?.split('\0') ?? [null, null]
    return { path, staged: group === 'staged', untracked: status === '?', status, origPath: origPath || null }
  })

  // Keyed by status too, so the label catches up once untracking changes a file's status.
  let summaryKey = $derived(!selected && keys.size ? [...selectedStaged, ...selectedUnstaged].map((c) => `${c.status} ${c.path}`).join('\n') : '')

  $effect(() => {
    const key = summaryKey
    summaryUntrack = null
    if (!key) return
    let stale = false
    api
      .gitUntrackPreview(selectedChangePaths())
      .then((preview) => !stale && (summaryUntrack = preview))
      .catch(() => {})
    return () => (stale = true)
  })
  let gitJob = $derived(job('git'))

  $effect(() => {
    presenceContext.gitFile = selected?.path ?? null
    presenceContext.gitConflicts = !!conflicts || !!mergeConflicts || !!status?.conflicted.length
    return () => {
      presenceContext.gitFile = null
      presenceContext.gitConflicts = false
    }
  })
</script>

{#snippet changeRow(group: Group, row: ChangeRow)}
  {@const key = keyOf(group, row)}
  {@const code = row.change ? (row.change.status === '?' ? 'N' : row.change.status) : null}
  {@const parts = split(row.path)}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_tabindex (the group handles keys, and Svelte can't read the role) -->
  <div
    role={layout === 'tree' ? 'treeitem' : 'option'}
    aria-selected={keys.has(key)}
    aria-level={layout === 'tree' ? row.depth + 1 : undefined}
    aria-expanded={row.isDir ? !collapsed.has(`${group}:${row.path}`) : undefined}
    tabindex={key === tabStop[group] ? 0 : -1}
    data-key={key}
    class="row"
    class:selected={keys.has(key)}
    style="--depth: {row.depth}"
    title={row.isDir ? undefined : `Double-click to ${group === 'staged' ? 'unstage' : 'stage'}`}
    onclick={(e) => onRowClick(e, group, row)}
    ondblclick={(e) => onRowDoubleClick(e, group, row)}
    oncontextmenu={(e) => onRowMenu(e, group, row)}
    onfocus={() => (focused = key)}
  >
    {#if layout === 'tree'}<Twisty open={row.isDir ? !collapsed.has(`${group}:${row.path}`) : null} />{/if}
    {#if row.isDir}
      <span class="path"><span class="name folder">{row.name}</span></span>
      <span class="count">{row.count}</span>
    {:else if row.change}
      <span class="badge s{code}" title={statusNames[row.change.status] ?? row.change.status}>{code}</span>
      <span class="visually-hidden">{statusNames[row.change.status] ?? row.change.status}:</span>
      <span class="path">{#if layout === 'list'}<span class="dir">{parts.dir}</span>{/if}<span class="name">{parts.name}</span></span>
    {/if}
    <!-- Hidden from screen readers because options can't hold buttons; Enter, Delete and the menu key cover them. -->
    <!-- svelte-ignore a11y_no_static_element_interactions (only stops the row's double-click) -->
    <span class="row-actions" aria-hidden="true" ondblclick={(e) => e.stopPropagation()}>
      {#if group === 'staged'}
        <button class="icon" tabindex="-1" aria-label="Unstage {row.path}" title="Unstage" onclick={(e) => (e.stopPropagation(), unstage(changesFor(key)))}>−</button>
      {:else}
        <button class="icon" tabindex="-1" aria-label="Discard changes to {row.path}" title="Discard changes" onclick={(e) => (e.stopPropagation(), discard(changesFor(key)))}>
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M5 3 2 6l3 3M2.5 6H10a4 4 0 0 1 0 8H7" /></svg>
        </button>
        <button class="icon" tabindex="-1" aria-label="Stage {row.path}" title="Stage" onclick={(e) => (e.stopPropagation(), stage(changesFor(key)))}>+</button>
      {/if}
    </span>
  </div>
{/snippet}

{#snippet changeGroup(group: Group, heading: string)}
  <div class="changes" role={layout === 'tree' ? 'tree' : 'listbox'} aria-multiselectable="true" aria-labelledby={heading} tabindex="-1" onkeydown={(e) => onGroupKey(e, group)}>
    {#each rowsByGroup[group] as row (keyOf(group, row))}{@render changeRow(group, row)}{/each}
  </div>
{/snippet}

<div class="git">
  <header class="head">
    <div>
      <h2>Git</h2>
      <p class="muted">
        {#if detachedHead}
          <button type="button" class="branch-link file" title="Switch or create a branch" onclick={() => (nav.openBranches = true)}>Detached HEAD</button>.
        {:else}
          On
          <button type="button" class="branch-link file" title="Switch or create a branch" onclick={() => (nav.openBranches = true)}>
            {status?.branch ?? 'no branch'}
          </button>.
        {/if}
        {#if !status?.hasRemote}
          No remote set, so there's nowhere to push yet.
        {:else if !status.hasCommits}
          No commits yet.
        {:else if !status.upstream}
          Not pushed yet. Publish the branch to create it on the remote.
        {:else if status.ahead || status.behind}
          {[status.ahead && `${status.ahead} to push`, status.behind && `${status.behind} to pull`].filter(Boolean).join(', ')}.
        {:else}
          Up to date with {status.upstream}.
        {/if}
      </p>
    </div>
    <div class="sync">
      <button disabled={busy || !status?.hasRemote} onclick={() => sync('fetch')} class:busy={busy && lastAction === 'fetch'}>Fetch</button>
      <button
        bind:this={pullButtonEl}
        disabled={busy || !status?.upstream || !!status?.merging}
        title={status?.merging ? 'Finish or abort the current merge before pulling' : undefined}
        onclick={pull}
        class:busy={busy && lastAction === 'pull'}
        class:primary={!!status?.behind && !status?.merging}
      >
        Pull
      </button>
      <button
        disabled={busy || !status?.hasRemote || !status?.hasCommits || !!status?.merging}
        title={status?.merging ? 'Finish or abort the current merge before pushing' : undefined}
        onclick={() => sync('push')}
        class:busy={busy && lastAction === 'push'}
        class:primary={!status?.merging && (publishBranch || (!!status?.ahead && !status?.behind))}
      >
        {publishBranch ? 'Publish branch' : 'Push'}
      </button>
    </div>
  </header>

  {#if mergeConflicts}
    {@const activeMerge = mergeConflicts}
    <Notice tone="warn" live={false}>
      <div class="conflicts">
        <p>
          Both <span class="file">{status?.branch ?? 'this branch'}</span> and <span class="file">{activeMerge.source}</span> changed
          {activeMerge.conflicts.length === 1 ? 'this mod' : `these ${activeMerge.conflicts.length} mods`}. Choose whose versions to keep; packraven keeps every other change from both sides.
        </p>
        <ul class="conflict-list">
          {#each activeMerge.conflicts as conflict (conflict.name)}
            <li>
              <span class="file">{conflict.name}</span>
              <dl>
                <dt>Yours ({status?.branch ?? 'current'})</dt><dd class:file={!!conflict.mine}>{conflict.mine ?? 'Removed'}</dd>
                <dt>Theirs ({activeMerge.source})</dt><dd class:file={!!conflict.theirs}>{conflict.theirs ?? 'Removed'}</dd>
              </dl>
            </li>
          {/each}
        </ul>
        <div class="conflict-actions">
          <button disabled={busy} onclick={() => runMerge(activeMerge.source, 'mine')}>Merge, keeping yours</button>
          <button disabled={busy} onclick={() => runMerge(activeMerge.source, 'theirs')}>Merge, keeping theirs</button>
          <button class="quiet" onclick={() => (mergeConflicts = null)}>Cancel</button>
        </div>
      </div>
    </Notice>
  {/if}

  {#if pullStashPrompt}
    {@const activeStash = pullStashPrompt}
    <Notice tone="warn" live={false}>
      <div class="conflicts">
        <p id="pull-stash-note">
          Both <span class="file">{status?.branch ?? 'this branch'}</span> and <span class="file">{status?.upstream ?? 'the remote'}</span> have new commits,
          and you have {activeStash.dirtyFiles} uncommitted {activeStash.dirtyFiles === 1 ? 'file' : 'files'}. Stash them to pull and merge, or commit them first.
        </p>
        <div class="conflict-actions">
          <button
            bind:this={pullStashEl}
            type="button"
            aria-describedby="pull-stash-note"
            disabled={busy}
            onclick={confirmStashAndPull}
          >
            Stash &amp; pull
          </button>
          <button type="button" class="quiet" disabled={busy} onclick={() => cancelPullStash(true)}>Cancel</button>
        </div>
      </div>
    </Notice>
  {/if}

  {#if conflicts}
    <Notice tone="warn" live={false}>
      <div class="conflicts">
        <p id="pull-conflict-note">
          You and the remote both changed {conflicts.length === 1 ? 'this mod' : `these ${conflicts.length} mods`}. Choose whose versions to keep; packraven
          keeps every other change from both sides.{pullWithStash ? ' Your uncommitted changes will be stashed first.' : ''}
        </p>
        <ul class="conflict-list">
          {#each conflicts as conflict (conflict.name)}
            <li>
              <span class="file">{conflict.name}</span>
              <dl>
                <dt>Yours</dt><dd class:file={!!conflict.mine}>{conflict.mine ?? 'Removed'}</dd>
                <dt>Theirs</dt><dd class:file={!!conflict.theirs}>{conflict.theirs ?? 'Removed'}</dd>
              </dl>
            </li>
          {/each}
        </ul>
        <div class="conflict-actions">
          <button
            bind:this={pullConflictEl}
            type="button"
            aria-describedby="pull-conflict-note"
            disabled={busy}
            onclick={() => pullPreferring('mine')}
          >
            {pullWithStash ? 'Stash & pull, keeping yours' : 'Pull, keeping yours'}
          </button>
          <button type="button" aria-describedby="pull-conflict-note" disabled={busy} onclick={() => pullPreferring('theirs')}>
            {pullWithStash ? 'Stash & pull, keeping theirs' : 'Pull, keeping theirs'}
          </button>
          <button type="button" class="quiet" onclick={() => { conflicts = null; pullWithStash = false; tick().then(() => pullButtonEl?.focus()) }}>Cancel</button>
        </div>
      </div>
    </Notice>
  {/if}

  <div class="work" class:stacked bind:clientWidth={workWidth} style:grid-template-columns={workWidth && !stacked ? `${sideWidth}px ${SIDE_GAP}px minmax(0, 1fr)` : null}>
  <div class="side" id="git-side">

    <form class="commit" onsubmit={(e) => { e.preventDefault(); commit() }}>
      <label for="commit-message" class="visually-hidden">Commit message</label>
      <textarea
        id="commit-message"
        bind:value={message}
        rows="3"
        placeholder="Commit message"
        aria-describedby="commit-hint"
        onkeydown={(e) => (e.ctrlKey || e.metaKey) && e.key === 'Enter' && (e.preventDefault(), commit())}
      ></textarea>
      <div class="commit-row">
        <span id="commit-hint" class="muted small">{commitHint ?? `Press ${shortcut('Ctrl+Enter')} to commit.`}</span>
        <button type="submit" class="primary" class:busy={busy && lastAction === 'commit'} disabled={!canCommit}>
          {busy && lastAction === 'commit'
            ? 'Committing'
            : readyToFinishMerge
              ? 'Complete merge'
              : `Commit ${status?.staged.length ?? 0} ${status?.staged.length === 1 ? 'file' : 'files'}`}
        </button>
      </div>
    </form>

    {#if error}<Notice tone="error"><p>{error}</p></Notice>{/if}
    {#if loadError}<Notice tone="error"><p>Couldn't read the repository: {loadError}</p></Notice>{/if}
    {#if okNotice}<Notice tone="ok"><p>{okNotice}</p></Notice>{/if}
    {#if notice}<Notice tone="warn"><p>{notice}</p></Notice>{/if}
    {#if untracked}
      <div class="focus-target" tabindex="-1" bind:this={untrackedNoticeEl}>
        <Notice tone="ok"><p>{untrackedNotice(untracked)} <button class="link" onclick={undoUntrack}>Undo</button></p></Notice>
      </div>
    {/if}
    {#if gitJob.phase === 'failed'}
      <Notice tone="error" live={lastAction !== 'pull' || !(gitJob.message ?? '').includes('uncommitted changes that would be overwritten by pulling')}>
        <div class="conflicts">
          <p><LinkedText text={gitJob.message ?? ''} /></p>
          {#if lastAction === 'pull' && (gitJob.message ?? '').includes('uncommitted changes that would be overwritten by pulling')}
            <div class="conflict-actions">
              <button type="button" disabled={busy} onclick={() => run(() => api.gitSync('pull', null, true))}>Stash &amp; pull</button>
            </div>
          {/if}
        </div>
      </Notice>
    {/if}
    {#if status?.conflicted.length || status?.merging}
      <Notice tone="warn" live={false}>
        <div class="merge-panel">
          <p>
            {#if status.conflicted.length}
              {status.conflicted.length === 1 ? '1 file has a merge conflict.' : `${status.conflicted.length} files have merge conflicts.`}
              Resolve {status.conflicted.length === 1 ? 'it' : 'them'} in Files or pick a side below.
            {:else}
              All merge conflicts are resolved. Commit above to finish the merge.
            {/if}
          </p>
          {#if status.conflicted.length}
            <ul class="conflict-files" aria-label="Conflicted files">
              {#each status.conflicted as file (file.path)}
                <li>
                  <span class="file path-text" title={file.path}>{file.path}</span>
                  <span class="conflict-file-actions">
                    <button type="button" class="small-btn" aria-label="Open {file.path} in Files" disabled={busy} onclick={() => showInFiles(file.path)}>Open in Files</button>
                    <button type="button" class="small-btn" aria-label="Keep yours for {file.path}" disabled={busy} onclick={() => resolveConflict(file.path, 'ours')}>Keep yours</button>
                    <button type="button" class="small-btn" aria-label="Keep theirs for {file.path}" disabled={busy} onclick={() => resolveConflict(file.path, 'theirs')}>Keep theirs</button>
                    <button type="button" class="small-btn" aria-label="Mark {file.path} resolved" disabled={busy} onclick={() => stage([file])}>Mark resolved</button>
                  </span>
                </li>
              {/each}
            </ul>
          {/if}
          {#if status.merging}
            <div class="merge-foot">
              <button type="button" class="danger small-btn" disabled={busy} onclick={abortMerge}>Abort merge</button>
            </div>
          {/if}
        </div>
      </Notice>
    {/if}
    {#if status?.trackedIgnored.length}
      {@const ignoredCount = status.trackedIgnored.length}
      <Notice tone="warn">
        <p>
          Git is still tracking {ignoredCount === 1 ? '1 file' : `${ignoredCount} files`} your .gitignore leaves out.
          <button class="link" onclick={() => (reviewingIgnored = [...status!.trackedIgnored])}>Review…</button>
        </p>
      </Notice>
    {/if}

    <div class="layout-row">
      {#if hasUncommitted}
        <button
          bind:this={stashTriggerEl}
          type="button"
          class="link stash-trigger"
          aria-expanded={stashing}
          disabled={busy}
          onclick={() => (stashing ? cancelStash(false) : startStash())}
        >
          Stash changes…
        </button>
      {/if}
      <span class="modes" role="group" aria-label="Show changes as">
        <button class="mode" aria-pressed={layout === 'list'} onclick={() => setLayout('list')}>List</button>
        <button class="mode" aria-pressed={layout === 'tree'} onclick={() => setLayout('tree')}>Tree</button>
      </span>
    </div>

    {#if stashing}
      <form class="stash-form" onsubmit={submitStash}>
        <label for="stash-message">Stash all {uncommittedCount} {uncommittedCount === 1 ? 'change' : 'changes'}</label>
        <input
          id="stash-message"
          bind:this={stashInputEl}
          bind:value={stashMessage}
          type="text"
          placeholder="Optional note"
          aria-label="Stash description"
          disabled={busy}
        />
        <div class="stash-form-actions">
          <button type="submit" class="primary small-btn" class:busy={workingOp === 'stash-push'} disabled={busy}>Stash</button>
          <button type="button" class="quiet small-btn" disabled={busy} onclick={() => cancelStash(true)}>Cancel</button>
        </div>
      </form>
    {/if}

    <section class="group" aria-labelledby="staged-heading">
      <div class="group-head">
        <h3 id="staged-heading">Staged <span class="count">{status?.staged.length ?? 0}</span></h3>
        {#if status?.staged.length}
          <button class="link" onclick={() => run(() => api.gitUnstage(status!.staged.map((c) => c.path)))}>Unstage all</button>
        {/if}
      </div>
      {#if status?.staged.length}
        {@render changeGroup('staged', 'staged-heading')}
      {:else}
        <p class="muted small empty">Staged files will appear here.</p>
      {/if}
    </section>

    <section class="group" aria-labelledby="changes-heading">
      <div class="group-head">
        <h3 id="changes-heading" tabindex="-1" bind:this={changesHeading}>Changes <span class="count">{status?.unstaged.length ?? 0}</span></h3>
        {#if status?.unstaged.length}
          <button class="link" onclick={() => run(() => api.gitStage(status!.unstaged.map((c) => c.path)))}>Stage all</button>
        {/if}
      </div>
      {#if status?.unstaged.length}
        {@render changeGroup('unstaged', 'changes-heading')}
      {:else if status}
        <p class="muted small empty">No unstaged changes. Mod changes will only show here as a change to mods.lock.json.</p>
      {/if}
    </section>

    {#if gitJob.lines.length}
      <section class="group">
        <h3>Last git run</h3>
        <div class="git-log"><LogView lines={gitJob.lines} label="Git output" /></div>
      </section>
    {/if}

    {#if stashes.length}
      <section class="group" aria-labelledby="stashes-heading">
        <h3 id="stashes-heading">Stashes <span class="count">{stashes.length}</span></h3>
        <ol class="stashes">
          {#each stashes as stash (stash.ref)}
            <li>
              <div class="stash-meta">
                <span class="subject" title={stash.message}>{stash.message}</span>
                <span class="muted small"><span class="file">{stash.ref}</span> · {stash.when}</span>
              </div>
              <div class="stash-actions">
                <button
                  type="button"
                  class="small-btn"
                  aria-label="Pop {stash.ref}: {stash.message}"
                  title="Apply these changes and remove the stash"
                  disabled={busy}
                  onclick={() => applyStash(stash.ref, true)}
                >
                  Pop
                </button>
                <button
                  type="button"
                  class="small-btn"
                  aria-label="Apply {stash.ref}: {stash.message}"
                  title="Apply these changes and keep the stash"
                  disabled={busy}
                  onclick={() => applyStash(stash.ref, false)}
                >
                  Apply
                </button>
                <button
                  type="button"
                  class="small-btn danger"
                  aria-label="Drop {stash.ref}: {stash.message}"
                  title="Delete this stash"
                  disabled={busy}
                  onclick={() => dropStash(stash.ref, stash.message)}
                >
                  Drop
                </button>
              </div>
            </li>
          {/each}
        </ol>
      </section>
    {/if}

    <section class="group" aria-labelledby="history-heading">
      <h3 id="history-heading">Recent commits</h3>
      {#if commits.length}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions (roving arrow-key navigation across commit buttons) -->
        <ol class="history" onkeydown={onHistoryKey}>
          {#each commits as c (c.hash)}
            <li>
              <button
                type="button"
                class="history-row"
                class:selected={selectedCommit === c.hash}
                data-hash={c.hash}
                tabindex={c.hash === historyTabStop ? 0 : -1}
                aria-current={selectedCommit === c.hash ? 'true' : undefined}
                onfocus={() => (focusedCommit = c.hash)}
                onclick={() => selectCommit(c.hash)}
              >
                <span class="subject" title={c.subject}>{c.subject}</span>
                <span class="muted small"><span class="file">{c.short}</span> {c.author}, {c.when}</span>
              </button>
            </li>
          {/each}
        </ol>
      {:else}
        <p class="muted small empty">No commits yet.</p>
      {/if}
    </section>
  </div>

  {#if !stacked}
    <Splitter value={sideWidth} min={SIDE_MIN} max={sideMax} label="Resize the changes list" controls="git-side" onresize={(px) => sideSplit.set(px)} onreset={() => sideSplit.reset()} />
  {/if}

  <section class="diff" aria-label="Diff" bind:this={diffEl}>
    {#if selectedCommit}
      {@const headSubject = commitDetail?.subject ?? selectedCommitMeta?.subject ?? 'Commit'}
      {@const headShort = commitDetail?.short ?? selectedCommitMeta?.short ?? selectedCommit.slice(0, 7)}
      {@const headAuthor = commitDetail?.author ?? selectedCommitMeta?.author ?? ''}
      {@const headWhen = selectedCommitMeta?.when ?? commitDetail?.when ?? ''}
      <div class="diff-head commit-head">
        <div class="commit-title">
          <h3 class="commit-subject">{headSubject}</h3>
          <span class="muted small">
            <span class="file">{headShort}</span>{#if headAuthor}{' · '}{headAuthor}{/if}{#if headWhen}{', '}{headWhen}{/if}{#if commitDetail}{' · '}{commitDetail.files.length} {commitDetail.files.length === 1 ? 'file' : 'files'}{/if}
          </span>
        </div>
        <button type="button" class="quiet small-btn" aria-label="Close commit diff" onclick={closeCommit}>Close</button>
      </div>
      {#if commitLoading && !commitDetail}
        <p class="muted pad">Loading commit diff…</p>
      {:else if commitError}
        <div class="pad">
          <Notice tone="error">
            <p>Couldn't load this commit: {commitError}</p>
            <p><button type="button" class="small-btn" onclick={() => selectedCommit && loadCommitDetail(selectedCommit)}>Try again</button></p>
          </Notice>
        </div>
      {:else if commitDetail}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (scrollable diff container needs keyboard scrolling) -->
        <div class="commit-scroll" role="region" aria-label="Commit diff" tabindex="0">
          {#if commitDetail.body}
            <p class="commit-body-text">{commitDetail.body}</p>
          {/if}
          {#if commitDetail.truncated}
            <div class="pad-x">
              <Notice tone="warn"><p>This commit is large, so packraven shows the first 400 KB of changes. Every changed file is still listed below.</p></Notice>
            </div>
          {/if}
          {#if !commitDetail.files.length}
            <p class="muted pad">This commit changed no files.</p>
          {:else}
            {#each commitDetail.files as file (file.path)}
              {@const code = file.status === '?' ? 'N' : file.status}
              {@const statusWord = statusNames[file.status] ?? file.status}
              <article class="commit-file" aria-label="{statusWord}: {file.path}">
                <header class="commit-file-head">
                  <span class="badge s{code}" aria-hidden="true" title={statusWord}>{code}</span>
                  <div class="commit-file-path">
                    <h4 class="file commit-file-name">
                      <span class="visually-hidden">{statusWord}: </span>{file.path}
                    </h4>
                    {#if file.origPath}
                      <span class="muted small commit-file-orig">from <span class="file">{file.origPath}</span></span>
                    {/if}
                  </div>
                </header>
                {#if file.binary}
                  <p class="muted small commit-file-note">Binary file.</p>
                {:else if file.omitted}
                  <p class="muted small commit-file-note">Diff omitted because this commit hit the 400 KB display limit.</p>
                {:else if !file.patch.trim()}
                  <p class="muted small commit-file-note">No content changes.</p>
                {:else}
                  <DiffView text={file.patch} path={file.path} staged={false} selectable={false} canDiscard={false} inline={true} onapply={async () => false} />
                  {#if file.truncated}
                    <p class="muted small commit-file-note">Remaining lines truncated at the 400 KB display limit.</p>
                  {/if}
                {/if}
              </article>
            {/each}
          {/if}
        </div>
      {/if}
    {:else if !selected && keys.size}
      {@const total = selectedStaged.length + selectedUnstaged.length}
      <div class="diff-head">
        <span class="selection-count">{total === 1 ? '1 file selected' : `${total} files selected`}</span>
        <span class="muted small state">{[selectedStaged.length && `${selectedStaged.length} staged`, selectedUnstaged.length && `${selectedUnstaged.length} not staged`].filter(Boolean).join(', ')}</span>
      </div>
      <div class="pad summary">
        <div class="summary-actions">
          {#if selectedUnstaged.length}<button class="primary" onclick={() => stage(selectedUnstaged)}>Stage {selectedUnstaged.length === 1 ? '1 file' : `${selectedUnstaged.length} files`}</button>{/if}
          {#if selectedStaged.length}<button onclick={() => unstage(selectedStaged)}>Unstage {selectedStaged.length === 1 ? '1 file' : `${selectedStaged.length} files`}</button>{/if}
          <button onclick={ignoreSelection}>Add to .gitignore…</button>
          {#if summaryUntrack && (summaryUntrack.ignored.length || summaryUntrack.uncovered.length)}
            {@const preview = summaryUntrack}
            <button onclick={() => stopTracking(selectedChangePaths(), feedback, preview)}>{untrackLabel(preview)}</button>
          {/if}
          {#if selectedUnstaged.length}<button class="danger" onclick={() => discard(selectedUnstaged)}>Discard changes{selectedUnstaged.length === 1 ? '' : ` to ${selectedUnstaged.length} files`}</button>{/if}
        </div>
        <ul class="summary-list" aria-label="Selected files">
          {#each [...selectedStaged.map((c) => ({ c, group: 'Staged' })), ...selectedUnstaged.map((c) => ({ c, group: 'Not staged' }))] as item (`${item.group}:${item.c.path}`)}
            <li>
              <span class="badge s{item.c.status === '?' ? 'N' : item.c.status}" title={statusNames[item.c.status] ?? item.c.status}>{item.c.status === '?' ? 'N' : item.c.status}</span>
              <span class="file path-text">{item.c.path}</span>
              <span class="muted small state">{item.group}</span>
            </li>
          {/each}
        </ul>
      </div>
    {:else if !selected}
      <div class="placeholder">
        {#if hasUncommitted && commits.length}
          <p>Select a file or commit to see what changed.</p>
          <p class="small">Shift or {isMac ? '⌘' : 'Ctrl'}+click to select several files.</p>
        {:else if commits.length}
          <p>Select a commit to see what changed.</p>
        {:else}
          <p>Select a file to see what changed.</p>
          <p class="small">Shift or {isMac ? '⌘' : 'Ctrl'}+click to select several.</p>
        {/if}
      </div>
    {:else}
      <div class="diff-head">
        <span class="file path-text" title={selected.path}>{selected.path}</span>
        <span class="muted small state">{selected.staged ? 'Staged' : selected.untracked ? 'New file' : 'Not staged'}</span>
      </div>
      {#if !diff && diffLoading}
        <p class="muted pad">Loading the diff.</p>
      {:else if diff?.binary && viewerFor(selected.path) === 'image'}
        <ImageDiff path={selected.path} origPath={selected.origPath} staged={selected.staged} status={selected.status} version={diff.text} />
      {:else if diff?.binary}
        <p class="muted pad">This is a binary file, so there's no text diff to show.</p>
      {:else if diff && !diff.text.trim()}
        <p class="muted pad">No content changes. Git flagged this file over line endings or file metadata only; you can stage it to clear the flag.</p>
      {:else if diff}
        {#if diff.truncated}<div class="pad"><Notice tone="warn"><p>This diff is very large, so packraven shows only the first part, and you can only stage the whole file.</p></Notice></div>{/if}
        <DiffView text={diff.text} path={selected.path} staged={selected.staged} selectable={!diff.truncated} canDiscard={selected.path !== LOCKFILE} onapply={applyLines} />
      {/if}
    {/if}
  </section>
  </div>
</div>

<UntrackIgnoredDialog paths={reviewingIgnored} ondone={untrackedIgnored} oncancel={() => (reviewingIgnored = null)} />

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} label="Change actions" items={menu.items} scroller={menu.scroller} onclose={() => (menu = null)} />
{/if}

<style>
  .conflicts {
    display: grid;
    gap: 10px;
  }

  .conflict-list {
    display: grid;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-wrap: anywhere;
  }

  .conflict-list dl {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 0 10px;
    margin: 2px 0 0;
    font-size: var(--step--1);
  }

  .conflict-list dt {
    color: var(--muted);
  }

  .conflict-list dd {
    margin: 0;
  }

  .focus-target {
    border-radius: var(--radius-panel);
  }

  .conflict-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .git {
    display: flex;
    flex-direction: column;
    gap: 18px;
    flex: 1;
    min-height: 420px;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: end;
    gap: 12px 24px;
  }

  .head p {
    margin-top: 4px;
  }

  .branch-link {
    display: inline;
    padding: 1px 4px;
    margin: -1px -2px;
    font-weight: 600;
    color: var(--forest);
    text-decoration: underline;
    text-underline-offset: 0.18em;
    background: transparent;
    border: 0;
    border-radius: var(--radius-small);
  }

  .branch-link:hover:not(:disabled) {
    color: var(--forest-hi);
    background: var(--control);
  }

  .merge-panel {
    display: grid;
    gap: 10px;
  }

  .merge-foot {
    display: flex;
    justify-content: start;
    padding-top: 4px;
    border-top: 1px solid var(--warn-border);
  }

  .conflict-files {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .conflict-files li {
    display: grid;
    gap: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--warn-border);
    min-width: 0;
  }

  .conflict-file-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .small-btn {
    padding: 4px 10px;
    font-size: var(--step--1);
  }

  .stash-trigger {
    min-height: 24px;
    padding: 2px 0;
    font-size: var(--step--1);
  }

  .stash-form {
    display: grid;
    gap: 8px;
    padding: 10px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
  }

  .stash-form-actions {
    display: flex;
    gap: 6px;
  }

  .stashes {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .stashes li {
    display: grid;
    gap: 6px;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
  }

  .stash-meta {
    display: grid;
    min-width: 0;
  }

  .stash-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .work {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(260px, 34%) 24px minmax(0, 1fr);
    min-height: 0;
  }

  .work.stacked {
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr) minmax(0, 1fr);
    gap: 16px;
  }

  .side {
    display: flex;
    flex-direction: column;
    gap: 18px;
    min-height: 0;
    overflow-y: auto;
    padding-right: 4px;
  }

  .small {
    font-size: var(--step--1);
  }

  .sync {
    display: flex;
    gap: 4px;
  }

  .sync button {
    padding: 5px 10px;
  }

  .commit {
    display: grid;
    gap: 8px;
  }

  .commit textarea {
    width: 100%;
    min-height: 72px;
  }

  .commit-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
  }

  .commit-row button {
    flex: none;
    white-space: nowrap;
  }

  .group {
    display: grid;
    gap: 6px;
  }

  .group-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }

  h3 {
    font-size: var(--step-0);
    font-weight: 800;
  }

  .count {
    margin-left: 4px;
    color: var(--muted);
    font-weight: 400;
    font-variant-numeric: tabular-nums;
  }

  .group-head .link {
    font-size: var(--step--1);
    font-weight: 400;
  }

  .empty {
    padding: 6px 0;
  }

  .changes {
    min-width: 0;
    border-top: 1px solid var(--line);
    outline: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    min-height: 34px;
    padding: 0 0 0 calc(8px + var(--depth) * 16px);
    border-bottom: 1px solid var(--line);
    cursor: pointer;
    user-select: none;
  }

  .row:hover {
    background: var(--surface);
  }

  .row.selected {
    background: var(--here);
  }

  .row:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: -2px;
  }

  .folder {
    font-weight: 600;
  }

  .row .count {
    flex: none;
    font-size: var(--step--2);
  }

  .layout-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .layout-row .modes {
    margin-left: auto;
  }

  .badge {
    flex: none;
    width: 20px;
    text-align: center;
    font-family: var(--font-log);
    font-size: var(--step--2);
    font-weight: 700;
    border-radius: var(--radius-small);
    color: var(--muted);
    background: var(--highlight);
  }

  .badge.sA,
  .badge.sN {
    color: var(--forest-hi);
    background: var(--ok-fill);
  }

  .badge.sD {
    color: var(--fail);
    background: var(--fail-fill);
  }

  .badge.sM,
  .badge.sR {
    color: var(--warn);
    background: var(--warn-fill);
  }

  .path {
    flex: 1;
    display: flex;
    min-width: 0;
    white-space: nowrap;
    font-size: var(--step--1);
  }

  .dir {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--muted);
  }

  .name {
    flex: 0 0 auto;
    min-width: 0;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .row-actions {
    flex: none;
    display: flex;
    gap: 2px;
    padding-right: 4px;
    color: var(--muted);
  }

  .row-actions .icon {
    color: inherit;
  }

  .row:hover .row-actions,
  .row:focus-within .row-actions,
  .row.selected .row-actions {
    color: var(--text);
  }

  .icon {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    font-size: var(--step-1);
    line-height: 1;
    background: transparent;
    border-color: transparent;
  }

  .icon:hover:not(:disabled) {
    background: var(--control);
    border-color: var(--control-edge);
  }

  .icon svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .git-log {
    display: flex;
    height: 180px;
  }

  .history {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .history li {
    display: grid;
    border-bottom: 1px solid var(--line);
  }

  .history-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1px;
    min-width: 0;
    width: 100%;
    padding: 6px 8px;
    text-align: left;
    font-weight: 400;
    color: var(--text);
    background: transparent;
    border-color: transparent;
    border-radius: 0;
  }

  .history-row:hover:not(:disabled) {
    background: var(--highlight);
  }

  .history-row.selected {
    background: var(--here);
  }

  .history-row:focus-visible {
    outline: 2px solid var(--forest);
    outline-offset: -2px;
  }

  .commit-head {
    align-items: start;
  }

  .commit-title {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2px;
    min-width: 0;
  }

  .commit-subject {
    margin: 0;
    font-size: var(--step-0);
    font-weight: 700;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .commit-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 12px;
    padding: 12px 0;
    outline: none;
  }

  .commit-scroll:focus-visible {
    box-shadow: inset 0 0 0 2px var(--forest);
  }

  .commit-body-text {
    padding: 0 14px;
    white-space: pre-wrap;
    font-size: var(--step--1);
    color: var(--muted);
  }

  .pad-x {
    padding: 0 12px;
  }

  .commit-file {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
    margin-inline: 12px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    overflow: clip;
  }

  .commit-file-head {
    position: sticky;
    top: 0;
    z-index: 3;
    display: flex;
    align-items: start;
    gap: 8px;
    min-width: 0;
    padding: 7px 12px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }

  .commit-file-path {
    display: grid;
    gap: 1px;
    min-width: 0;
  }

  .commit-file-name {
    margin: 0;
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .commit-file-orig {
    overflow-wrap: anywhere;
  }

  .commit-file-note {
    padding: 8px 12px;
  }

  .subject {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .diff {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    background: var(--field);
    overflow: hidden;
  }

  .placeholder {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 4px;
    flex: 1;
    color: var(--muted);
  }

  .diff-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    min-width: 0;
    gap: 12px;
    padding: 10px 14px;
    background: var(--surface);
    border-bottom: 1px solid var(--line);
  }

  .path-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .state {
    flex: none;
  }

  .pad {
    padding: 14px;
  }

  .summary {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 14px;
    min-height: 0;
    overflow: auto;
  }

  .summary-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .summary-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .summary-list li {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 5px 0;
    font-size: var(--step--1);
    border-bottom: 1px solid var(--line);
  }

  .summary-list .path-text {
    flex: 1;
  }

  .selection-count {
    font-weight: 700;
  }
</style>
