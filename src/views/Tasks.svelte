<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { ask } from '@tauri-apps/plugin-dialog'
  import {
    api,
    errorText,
    type NewTask,
    type Overview,
    type Task,
    type TaskBoard,
    type TaskColumn,
    type TaskLink,
    type TaskPatch,
    type TaskPriority,
  } from '../lib/api'
  import { tasksCache } from '../lib/tasksCache.svelte'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'
  import { paneFocus } from '../lib/panes.svelte'
  import { nav } from '../lib/nav.svelte'
  import type { MenuItem } from '../lib/menu'
  import {
    DEFAULT_COLUMNS,
    DEFAULT_TAGS,
    TASK_PRIORITIES,
    columnDotTone,
    columnTitle,
    compareByPriority,
    compareVersions,
    deferSuggestions,
    doneColumnId,
    firstOpenColumnId,
    formatRelativeTime,
    initialsOf,
    isDoneColumn,
    isEarlierVersion,
    isHighPriority,
    matchesVersionFilter,
    normalizeVersion,
    orderBetween,
    parseTagsInput,
    personTone,
    priorityMeta,
    shortTarget,
    slugifyColumnId,
  } from '../lib/taskHelpers'
  import Notice from '../components/Notice.svelte'
  import ContextMenu from '../components/ContextMenu.svelte'
  import PackLinkPicker from '../components/PackLinkPicker.svelte'
  import TagInput from '../components/TagInput.svelte'
  import Twisty from '../components/Twisty.svelte'

  let {
    pack,
    overview,
    onchange,
    onfiles,
    onmods,
  }: {
    pack: string | null
    overview: Overview | null
    onchange: () => void
    onfiles: (path: string) => void
    onmods: () => void
  } = $props()

  type LayoutMode = 'board' | 'list'
  type GroupBy = 'version' | 'column' | 'priority' | 'assignee'
  type FilterKind = 'all' | 'version' | 'mine' | 'high'

  const LAYOUT_KEY = 'packraven.tasksLayout'
  const GROUP_BY_KEY = 'packraven.tasksGroupBy'
  const SHOW_ARCHIVED_KEY = 'packraven.tasksShowArchived'
  const DIALOG_KEY = 'packraven.tasksOpenInDialog'
  const WORKSPACE_GAP = 16
  const COLUMN_GAP = 12
  // Narrower than this, card titles wrap to a word or two per line.
  const DOCKED_COLUMN_MIN = 170
  const DOCKED_LIST_MIN = 480
  const SYNC_POLL_MS = 45_000
  const COMPACT_WIDTH = 640
  const CARD_DRAG_THRESHOLD = 5

  untrack(() => {
    if (tasksCache.pack === pack) return
    tasksCache.pack = pack
    tasksCache.board = null
  })

  function storedLayout(): LayoutMode {
    try {
      return localStorage.getItem(LAYOUT_KEY) === 'list' ? 'list' : 'board'
    } catch {
      return 'board'
    }
  }

  function storedGroupBy(): GroupBy {
    try {
      const value = localStorage.getItem(GROUP_BY_KEY)
      return value === 'column' || value === 'priority' || value === 'assignee' ? value : 'version'
    } catch {
      return 'version'
    }
  }

  function storedShowArchived(): boolean {
    try {
      return localStorage.getItem(SHOW_ARCHIVED_KEY) === '1'
    } catch {
      return false
    }
  }

  function storedPrefersDialog(): boolean {
    try {
      return localStorage.getItem(DIALOG_KEY) === '1'
    } catch {
      return false
    }
  }

  let board = $state<TaskBoard | null>(tasksCache.board)
  let prefersDialog = $state(storedPrefersDialog())
  let layoutMode = $state<LayoutMode>(storedLayout())
  let groupBy = $state<GroupBy>(storedGroupBy())
  let showArchived = $state<boolean>(storedShowArchived())
  let filter = $state<FilterKind>('all')
  let tagFilter = $state<string>('')
  let versionFilter = $state<string | null>(null)
  let search = $state('')
  let compactFiltersOpen = $state(false)
  let selectedId = $state<string | null>(null)
  let inspectorOpen = $state(false)
  let compactEditOpen = $state(false)
  let lastTriggerEl: HTMLElement | null = null

  // Quick-add bar state.
  let quickAddOpen = $state(false)
  let quickAddStatus = $state<string>('todo')
  let quickTitle = $state('')
  let quickPriority = $state<TaskPriority>('normal')
  let quickTags = $state('')
  let quickTarget = $state('')
  let quickAssignee = $state('')
  let quickInputEl = $state<HTMLInputElement>()
  let newTaskBtnEl = $state<HTMLButtonElement>()

  // Custom column add & rename state.
  let addingColumn = $state(false)
  let newColumnTitle = $state('')
  let newColumnInputEl = $state<HTMLInputElement>()
  let addColumnBtnEl = $state<HTMLButtonElement>()
  let renamingColId = $state<string | null>(null)
  let renameColTitle = $state('')
  let renameColInputEl = $state<HTMLInputElement>()

  // Context menu state (cards, rows, column headers).
  let menu = $state<{ x: number; y: number; label: string; items: MenuItem[]; scroller: EventTarget | null } | null>(null)

  // Undo banner for batch Archive done.
  let archiveUndo = $state<{ ids: string[]; count: number } | null>(null)
  let undoTimer: ReturnType<typeof setTimeout> | null = null

  let loading = $state(!tasksCache.board)
  let syncing = $state(false)
  let error = $state<string | null>(null)
  let changelogToast = $state<string | null>(null)
  let savedToast = $state<string | null>(null)
  let savedTimer: ReturnType<typeof setTimeout> | null = null
  let statusAnnouncement = $state('')
  let now = $state(Date.now())
  let workWidth = $state(0)

  // Inspector draft fields for the selected task so typing never fires a git commit per keystroke.
  let draftTaskId = $state<string | null>(null)
  let draftTitle = $state('')
  let draftNotes = $state('')
  let draftTarget = $state('')
  // The task's own text when we filled in the drafts, which tells your edits apart from a collaborator's.
  let draftBase = { title: '', notes: '', target: '' }
  let targetFocused = false
  let newTagText = $state('')
  let newSubtaskText = $state('')
  let linkAddOpen = $state(false)
  let linkTriggerEl = $state<HTMLButtonElement>()

  // Pointer-based drag-and-drop state for Board view (avoids Tauri's native OS drag interception in WKWebView).
  let boardEl = $state<HTMLDivElement>()
  let cardPress: {
    task: Task
    startX: number
    startY: number
    offsetX: number
    offsetY: number
    width: number
    pointerId: number
    target: HTMLElement
  } | null = null
  let cardGhost = $state<{ task: Task; x: number; y: number; offsetX: number; offsetY: number; width: number } | null>(null)
  let dragOverCol = $state<string | null>(null)
  let dragOverCardId = $state<string | null>(null)
  let suppressCardClick = false
  let edgeScrollRaf = 0
  let edgeScrollDelta = 0
  let dragMoveRaf = 0
  let pendingPointer: { x: number; y: number } | null = null
  let cachedCols: { id: string; left: number; right: number; cards: { id: string; midY: number }[] }[] = []

  const inFocusedPane = paneFocus()
  const currentVersion = $derived(normalizeVersion(overview?.version))
  const compact = $derived(workWidth > 0 && workWidth < COMPACT_WIDTH)
  const effectiveMode = $derived<LayoutMode>(compact ? 'list' : layoutMode)
  const nextVersions = $derived(deferSuggestions(currentVersion))

  function announce(text: string) {
    statusAnnouncement = ''
    tick().then(() => (statusAnnouncement = text))
  }

  function restoreFocus(fallback?: HTMLElement | null) {
    tick().then(() => {
      if (fallback && fallback.isConnected) {
        fallback.focus({ preventScroll: true })
        return
      }
      if (selectedId) {
        const selector = effectiveMode === 'board' ? `[data-board-card="${selectedId}"]` : `[data-list-task="${selectedId}"]`
        const found = document.querySelector<HTMLElement>(selector)
        if (found) {
          found.focus({ preventScroll: true })
          return
        }
      }
      if (lastTriggerEl && lastTriggerEl.isConnected) {
        lastTriggerEl.focus({ preventScroll: true })
      }
    })
  }

  function setLayoutMode(next: LayoutMode) {
    layoutMode = next
    try {
      localStorage.setItem(LAYOUT_KEY, next)
    } catch {}
  }

  function setGroupBy(next: GroupBy) {
    groupBy = next
    try {
      localStorage.setItem(GROUP_BY_KEY, next)
    } catch {}
  }

  function setShowArchived(next: boolean) {
    showArchived = next
    try {
      localStorage.setItem(SHOW_ARCHIVED_KEY, next ? '1' : '0')
    } catch {}
  }

  // ContextMenu registers its own BACK_PRIORITY.overlay handler with focus restoration.
  useBack(BACK_PRIORITY.overlay, () => {
    if (!inFocusedPane()) return false
    if (cardGhost) {
      cancelCardDrag()
      return true
    }
    return false
  })

  useBack(BACK_PRIORITY.prompt, () => {
    if (!inFocusedPane()) return false
    if (linkAddOpen) {
      linkAddOpen = false
      restoreFocus(linkTriggerEl)
      return true
    }
    if (quickAddOpen) {
      quickAddOpen = false
      restoreFocus(newTaskBtnEl)
      return true
    }
    if (addingColumn) {
      addingColumn = false
      restoreFocus(addColumnBtnEl)
      return true
    }
    if (renamingColId) {
      renamingColId = null
      return true
    }
    return false
  })

  useBack(BACK_PRIORITY.detail, () => {
    if (!inFocusedPane()) return false
    if (compactEditOpen) {
      commitInspectorDrafts()
      compactEditOpen = false
      restoreFocus()
      return true
    }
    if (inspectorOpen) {
      closeTask()
      return true
    }
    if (compactFiltersOpen) {
      compactFiltersOpen = false
      return true
    }
    return false
  })

  useBack(BACK_PRIORITY.filter, () => {
    if (!inFocusedPane()) return false
    if (search.trim()) {
      search = ''
      return true
    }
    if (filter !== 'all' || versionFilter || tagFilter) {
      clearFilters()
      return true
    }
    return false
  })

  function clearFilters() {
    filter = 'all'
    versionFilter = null
    tagFilter = ''
    search = ''
  }

  function applyBoard(next: TaskBoard) {
    board = next
    if (tasksCache.pack === pack) tasksCache.board = next
    loading = false
    if (selectedId && !next.tasks.some((t) => t.id === selectedId)) {
      if (inspectorOpen && draftTaskId === selectedId) {
        const edited = draftTitle !== draftBase.title || draftNotes !== draftBase.notes
        error = `A collaborator deleted "${draftBase.title}", so packraven closed it.${edited ? " Your unsaved changes to it weren't kept." : ''}`
      }
      selectedId = null
      inspectorOpen = false
      compactEditOpen = false
    }
  }

  async function loadLocal(keepError = false) {
    if (inFlightMutations > 0) return
    const seqAtStart = mutationSeq
    try {
      const next = await api.tasksLoad()
      if (!mounted || tasksCache.pack !== pack) return
      if (inFlightMutations > 0 || seqAtStart !== mutationSeq) return
      if (!keepError) error = null
      applyBoard(next)
    } catch (e) {
      if (mounted && tasksCache.pack === pack) {
        loading = false
        error = errorText(e)
      }
    }
  }

  let mounted = true
  let syncInFlight = false
  let syncQueuedPush = false
  let syncDebounceTimer: ReturnType<typeof setTimeout> | null = null
  let mutationSeq = 0
  let inFlightMutations = 0
  let mutationChain: Promise<void> = Promise.resolve()

  function schedulePush() {
    if (syncDebounceTimer) clearTimeout(syncDebounceTimer)
    syncDebounceTimer = setTimeout(() => {
      syncDebounceTimer = null
      if (mounted && board?.sync.hasRemote) void sync(true)
    }, 400)
  }

  async function sync(push: boolean) {
    if (!mounted) return
    if (inFlightMutations > 0) {
      if (push) syncQueuedPush = true
      return
    }
    if (syncInFlight) {
      if (push) syncQueuedPush = true
      return
    }
    syncInFlight = true
    syncing = true
    if (push) syncQueuedPush = false
    const seqAtStart = mutationSeq
    try {
      const next = await api.tasksSync(push)
      if (!mounted || tasksCache.pack !== pack) return
      if (inFlightMutations > 0 || seqAtStart !== mutationSeq) {
        syncQueuedPush = true
        return
      }
      applyBoard(next)
      onchange()
    } catch (e) {
      if (mounted && tasksCache.pack === pack) error = errorText(e)
    } finally {
      syncInFlight = false
      syncing = false
      if (mounted && syncQueuedPush && inFlightMutations === 0) {
        syncQueuedPush = false
        void sync(true)
      }
    }
  }

  async function runMutation(action: () => Promise<TaskBoard>, optimistic?: (current: TaskBoard) => TaskBoard) {
    const seq = ++mutationSeq
    inFlightMutations++
    if (syncDebounceTimer) {
      clearTimeout(syncDebounceTimer)
      syncDebounceTimer = null
    }
    if (optimistic && board) {
      const nextOptimistic = optimistic(structuredClone($state.snapshot(board)))
      applyBoard(nextOptimistic)
    }
    // Serialize IPC writes so rapid consecutive drags commit in exact FIFO order without racing.
    const run = mutationChain.then(async () => {
      try {
        error = null
        const next = await action()
        inFlightMutations--
        if (seq === mutationSeq && inFlightMutations === 0 && tasksCache.pack === pack) {
          applyBoard(next)
          onchange()
          if (next.sync.hasRemote) {
            if (syncInFlight) syncQueuedPush = true
            else schedulePush()
          }
        }
      } catch (e) {
        inFlightMutations--
        if (tasksCache.pack === pack) {
          error = errorText(e)
          // This puts back what the failed save had already changed on screen, and the error has to outlive it.
          if (inFlightMutations === 0) void loadLocal(true)
        }
      }
    })
    mutationChain = run.catch(() => {})
    await run
  }

  // Consume deep-link filter from Publish ("Open Tasks").
  $effect(() => {
    const target = nav.tasksTarget
    if (!target) return
    nav.tasksTarget = null
    const norm = normalizeVersion(target)
    if (norm && norm === currentVersion) {
      filter = 'version'
      versionFilter = null
    } else if (norm) {
      filter = 'version'
      versionFilter = norm
    }
  })

  onMount(() => {
    mounted = true
    loadLocal().then(() => {
      if (mounted && board?.sync.hasRemote) void sync(board.sync.unpushed > 0)
    })
    const syncTimer = setInterval(() => {
      if (mounted && !document.hidden && board?.sync.hasRemote) void sync(board.sync.unpushed > 0)
    }, SYNC_POLL_MS)
    const clockTimer = setInterval(() => {
      if (mounted && !document.hidden && board?.sync.syncedAt) now = Date.now()
    }, 15_000)
    const onFocus = () => {
      if (mounted && !document.hidden && board?.sync.hasRemote) void sync(board.sync.unpushed > 0)
    }
    window.addEventListener('focus', onFocus)
    const unlisten = listen('tasks-changed', () => {
      if (mounted && !syncInFlight && inFlightMutations === 0) void loadLocal()
    })
    return () => {
      mounted = false
      commitInspectorDrafts()
      cancelCardDrag()
      if (syncDebounceTimer) {
        clearTimeout(syncDebounceTimer)
        syncDebounceTimer = null
        if (board?.sync.hasRemote) void api.tasksSync(true).catch(() => {})
      }
      if (undoTimer) clearTimeout(undoTimer)
      if (savedTimer) clearTimeout(savedTimer)
      clearInterval(syncTimer)
      clearInterval(clockTimer)
      window.removeEventListener('focus', onFocus)
      unlisten.then((stop) => stop())
    }
  })

  let columns = $derived(board?.columns?.length ? board.columns : DEFAULT_COLUMNS)
  let columnIdSet = $derived(new Set(columns.map((c) => c.id)))
  let firstOpenCol = $derived(firstOpenColumnId(columns))
  let doneCol = $derived(doneColumnId(columns))
  let tasks = $derived(board?.tasks ?? [])
  let selectedTask = $derived(selectedId ? tasks.find((t) => t.id === selectedId) ?? null : null)

  // Matches the panel's width in .workspace.
  let panelWidth = $derived(Math.min(380, Math.max(300, workWidth * 0.34)))
  let panelFits = $derived(
    workWidth - panelWidth - WORKSPACE_GAP >=
      (effectiveMode === 'board' ? columns.length * DOCKED_COLUMN_MIN + (columns.length - 1) * COLUMN_GAP : DOCKED_LIST_MIN),
  )
  // A hidden pane measures 0 wide, and a dialog opened from one would block the app without showing.
  let taskOpen = $derived(inspectorOpen && !!selectedTask && workWidth > 0 && !compact)
  let inDialog = $derived(taskOpen && (prefersDialog || !panelFits))
  let docked = $derived(taskOpen && !inDialog)

  // A card expanded in the compact list would otherwise turn into a dialog when you widen the window.
  let wasCompact = false
  $effect.pre(() => {
    if (workWidth === 0) return
    if (wasCompact && !compact && !compactEditOpen && (prefersDialog || !panelFits)) inspectorOpen = false
    wasCompact = compact
  })

  // Resizing can swap the panel and the dialog while you type, so we put the cursor back in the new copy of the field.
  let lastShell: 'panel' | 'dialog' | null = null
  $effect.pre(() => {
    const shell = docked ? 'panel' : inDialog ? 'dialog' : null
    const field = document.activeElement
    if (shell && lastShell && shell !== lastShell && (field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement) && field.closest('.inspector, .task-dialog')) {
      const selector = field.id ? `#${field.id}` : `[aria-label="${field.getAttribute('aria-label')}"]`
      const { selectionStart, selectionEnd } = field
      tick().then(() => {
        const next = document.querySelector<HTMLTextAreaElement | HTMLInputElement>(`:is(.inspector, .task-dialog) ${selector}`)
        next?.focus()
        if (selectionStart !== null) next?.setSelectionRange(selectionStart, selectionEnd)
      })
    }
    lastShell = shell
  })

  function closeTask() {
    commitInspectorDrafts()
    inspectorOpen = false
    restoreFocus()
  }

  function setPrefersDialog(next: boolean) {
    commitInspectorDrafts()
    prefersDialog = next
    try {
      localStorage.setItem(DIALOG_KEY, next ? '1' : '0')
    } catch {}
    if (!next) restoreFocus()
  }

  function showAsModal(dialog: HTMLDialogElement) {
    dialog.showModal()
    dialog.focus()
  }

  // Dragging a text selection out of the dialog ends with a click on the backdrop, so the press has to start there too.
  let pressedBackdrop = false

  function onDialogClick(event: MouseEvent) {
    if (pressedBackdrop && event.target === event.currentTarget) closeTask()
    pressedBackdrop = false
  }

  function onDialogCancel(event: Event) {
    event.preventDefault()
    if (linkAddOpen) {
      linkAddOpen = false
      restoreFocus(linkTriggerEl)
      return
    }
    closeTask()
  }

  // Keep draft text synchronized when selecting a different task without clobbering active typing.
  $effect(() => {
    const t = selectedTask
    if (!t) {
      draftTaskId = null
      return
    }
    const current = { title: t.title, notes: t.notes, target: t.targetVersion ?? '' }
    if (draftTaskId !== t.id) {
      draftTaskId = t.id
      draftTitle = current.title
      draftNotes = current.notes
      draftTarget = current.target
      draftBase = current
      changelogToast = null
      savedToast = null
      linkAddOpen = false
      newSubtaskText = ''
      newTagText = ''
    } else {
      untrack(() => followTask(current))
    }
  })

  // Shows a collaborator's change in the fields you haven't edited. While a save is on its way the task
  // only looks saved, so we wait for it before we stop treating your text as an edit.
  function followTask(current: typeof draftBase) {
    const settled = inFlightMutations === 0
    if (draftTitle === draftBase.title) draftTitle = draftBase.title = current.title
    else if (settled && draftTitle.trim() === current.title) draftBase.title = current.title
    if (draftNotes === draftBase.notes) draftNotes = draftBase.notes = current.notes
    else if (settled && draftNotes === current.notes) draftBase.notes = current.notes
    if (targetFocused) return
    if (draftTarget === draftBase.target) draftTarget = draftBase.target = current.target
    else if (settled && normalizeVersion(draftTarget) === normalizeVersion(current.target)) draftTarget = draftBase.target = current.target
  }

  let activeVersionTarget = $derived(versionFilter ?? currentVersion)
  let archivedCount = $derived(tasks.filter((t) => t.archived).length)
  let activeTasks = $derived(tasks.filter((t) => !t.archived))
  let visiblePool = $derived(showArchived ? tasks : activeTasks)
  let hasActiveFilter = $derived(filter !== 'all' || !!tagFilter || !!search.trim())
  let activeCompactFilterCount = $derived(Number(!!tagFilter) + Number(showArchived) + Number(groupBy !== 'version'))

  let allTagOptions = $derived.by(() => {
    const set = new Set<string>(DEFAULT_TAGS)
    for (const t of tasks) for (const tag of t.tags) set.add(tag)
    return [...set]
  })

  let usedTags = $derived.by(() => {
    const set = new Set<string>()
    for (const t of visiblePool) for (const tag of t.tags) set.add(tag)
    return [...set].sort()
  })

  let filteredTasks = $derived.by(() => {
    const q = search.trim().toLowerCase()
    const me = board?.me?.toLowerCase() ?? null
    return visiblePool.filter((t) => {
      if (filter === 'version' && activeVersionTarget) {
        if (!matchesVersionFilter(t.targetVersion, activeVersionTarget, isDoneColumn(columns, t.status))) return false
      } else if (filter === 'mine') {
        if (!me || t.assignee?.toLowerCase() !== me) return false
      } else if (filter === 'high') {
        if (!isHighPriority(t.priority)) return false
      }
      if (tagFilter && !t.tags.includes(tagFilter)) return false
      if (q) {
        const hay = [
          t.code,
          t.title,
          t.notes,
          t.priority,
          ...t.tags,
          t.targetVersion ?? '',
          t.assignee ?? '',
          ...t.links.map((l) => l.target),
        ]
          .join(' ')
          .toLowerCase()
        if (!hay.includes(q)) return false
      }
      return true
    })
  })

  function normalizedColumnId(status: string): string {
    return columnIdSet.has(status) ? status : firstOpenCol
  }

  let tasksByColumn = $derived.by(() => {
    const map = new Map<string, Task[]>()
    for (const col of columns) map.set(col.id, [])
    for (const task of filteredTasks) {
      const colId = normalizedColumnId(task.status)
      map.get(colId)?.push(task)
    }
    return map
  })

  let openCount = $derived(activeTasks.filter((t) => !isDoneColumn(columns, t.status)).length)
  let targetVersionCount = $derived(
    currentVersion
      ? activeTasks.filter((t) => !isDoneColumn(columns, t.status) && matchesVersionFilter(t.targetVersion, currentVersion, false)).length
      : 0,
  )
  let highPriorityCount = $derived(
    activeTasks.filter((t) => !isDoneColumn(columns, t.status) && isHighPriority(t.priority)).length,
  )
  let unarchivedDoneTasks = $derived(activeTasks.filter((t) => isDoneColumn(columns, t.status)))

  let allTargetVersions = $derived.by(() => {
    const set = new Set<string>()
    if (currentVersion) set.add(currentVersion)
    for (const v of nextVersions) set.add(v)
    for (const t of tasks) if (t.targetVersion) set.add(t.targetVersion)
    return [...set]
  })

  let listGroups = $derived.by(() => {
    const list = filteredTasks
    const groups: { id: string; title: string; subtitle: string; doneGroup?: boolean; items: Task[] }[] = []

    if (groupBy === 'column') {
      for (const col of columns) {
        const items = [...(tasksByColumn.get(col.id) ?? [])].sort(compareByPriority)
        if (items.length) {
          groups.push({
            id: `col-${col.id}`,
            title: col.title,
            subtitle: col.done ? 'Completed tasks' : 'Board column',
            doneGroup: col.done,
            items,
          })
        }
      }
      return groups
    }

    const open = list.filter((t) => !isDoneColumn(columns, t.status))
    const done = list.filter((t) => isDoneColumn(columns, t.status)).sort(compareByPriority)

    if (groupBy === 'priority') {
      for (const p of TASK_PRIORITIES) {
        const items = open.filter((t) => t.priority === p.id).sort(compareByPriority)
        if (items.length) groups.push({ id: `pri-${p.id}`, title: `${p.label} priority`, subtitle: '', items })
      }
      if (done.length) groups.push({ id: 'done', title: 'Completed', subtitle: 'Ready for release notes', doneGroup: true, items: done })
      return groups
    }

    if (groupBy === 'assignee') {
      const names = [...new Set(open.map((t) => t.assignee).filter((a): a is string => !!a))].sort((a, b) => a.localeCompare(b))
      for (const name of names) {
        const items = open.filter((t) => t.assignee === name).sort(compareByPriority)
        if (items.length) groups.push({ id: `who-${name}`, title: name, subtitle: '', items })
      }
      const unassigned = open.filter((t) => !t.assignee).sort(compareByPriority)
      if (unassigned.length) groups.push({ id: 'who-none', title: 'Unassigned', subtitle: '', items: unassigned })
      if (done.length) groups.push({ id: 'done', title: 'Completed', subtitle: 'Ready for release notes', doneGroup: true, items: done })
      return groups
    }

    // Default: group by target version.
    const cur = currentVersion
    if (cur) {
      const forCur = open.filter((t) => normalizeVersion(t.targetVersion) === cur).sort(compareByPriority)
      const earlierVersionMap = new Map<string, Task[]>()
      const upcomingVersionMap = new Map<string, Task[]>()
      const unversioned: Task[] = []
      for (const t of open) {
        const tv = normalizeVersion(t.targetVersion)
        if (tv === cur) continue
        if (tv) {
          const targetMap = isEarlierVersion(tv, cur) ? earlierVersionMap : upcomingVersionMap
          const arr = targetMap.get(tv) ?? []
          arr.push(t)
          targetMap.set(tv, arr)
        } else {
          unversioned.push(t)
        }
      }
      const sortVerEntries = (entries: [string, Task[]][]) =>
        entries.sort((a, b) => compareVersions(a[0], b[0]) ?? a[0].localeCompare(b[0]))
      if (forCur.length) groups.push({ id: 'ver-current', title: `For ${cur}`, subtitle: 'Current release', items: forCur })
      for (const [ver, items] of sortVerEntries([...earlierVersionMap.entries()])) {
        groups.push({ id: `ver-${ver}`, title: `For ${ver}`, subtitle: 'Carried over from earlier version', items: items.sort(compareByPriority) })
      }
      for (const [ver, items] of sortVerEntries([...upcomingVersionMap.entries()])) {
        groups.push({ id: `ver-${ver}`, title: `For ${ver}`, subtitle: 'Upcoming release', items: items.sort(compareByPriority) })
      }
      if (unversioned.length) groups.push({ id: 'backlog', title: 'Backlog', subtitle: 'No target version', items: unversioned.sort(compareByPriority) })
    } else {
      const sorted = [...open].sort(compareByPriority)
      if (sorted.length) groups.push({ id: 'active', title: 'Open tasks', subtitle: 'Active work', items: sorted })
    }
    if (done.length) groups.push({ id: 'done', title: 'Completed', subtitle: 'Ready for release notes', doneGroup: true, items: done })
    return groups
  })

  let shownOrder = $derived(effectiveMode === 'board' ? columns.flatMap((col) => tasksByColumn.get(col.id) ?? []) : listGroups.flatMap((group) => group.items))
  let shownIndex = $derived(shownOrder.findIndex((t) => t.id === selectedId))

  function stepTask(by: 1 | -1) {
    const next = shownIndex < 0 ? undefined : shownOrder[shownIndex + by]
    if (!next) return
    selectTask(next)
    revealTask(next.id)
  }

  function revealTask(id: string, focus = false) {
    tick().then(() => {
      const shown = document.querySelector<HTMLElement>(`[data-board-card="${id}"], [data-list-task="${id}"]`)
      shown?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
      if (focus) shown?.focus({ preventScroll: true })
    })
  }

  function openQuickAdd(status?: string) {
    quickAddStatus = status && columnIdSet.has(status) ? status : firstOpenCol
    quickTarget = filter === 'version' && activeVersionTarget ? activeVersionTarget : currentVersion ?? ''
    quickAssignee = filter === 'mine' ? board?.me ?? '' : ''
    quickPriority = filter === 'high' ? 'high' : 'normal'
    quickTags = tagFilter ? tagFilter : ''
    quickTitle = ''
    quickAddOpen = true
    tick().then(() => quickInputEl?.focus())
  }

  async function submitQuickAdd(event: SubmitEvent) {
    event.preventDefault()
    const title = quickTitle.trim()
    if (!title) return
    const input: NewTask = {
      title,
      status: quickAddStatus,
      priority: quickPriority,
      tags: parseTagsInput(quickTags),
      targetVersion: normalizeVersion(quickTarget),
      assignee: quickAssignee.trim() || null,
    }
    try {
      error = null
      const created = await api.taskCreate(input)
      applyBoard(created.board)
      onchange()
      quickTitle = ''
      quickAddOpen = false
      selectedId = created.task.id
      // A dialog would cover the board right after you add a task, so we only open the panel by itself.
      if (!compact && !prefersDialog && panelFits) inspectorOpen = true
      else revealTask(created.task.id, true)
      announce(`Added task ${created.task.title}`)
      if (created.board.sync.hasRemote) void sync(true)
    } catch (e) {
      error = errorText(e)
    }
  }

  function selectTask(task: Task, cardEl?: HTMLElement | null) {
    if (suppressCardClick) return
    if (selectedId && selectedId !== task.id) commitInspectorDrafts()
    if (cardEl) lastTriggerEl = cardEl
    const opening = !inspectorOpen
    selectedId = task.id
    inspectorOpen = true
    if (opening && effectiveMode === 'board' && cardEl) {
      tick().then(() => cardEl.closest('.column')?.scrollIntoView({ inline: 'nearest', block: 'nearest' }))
    }
  }

  function openCompactEditor(task: Task, trigger?: HTMLElement | null) {
    if (trigger) lastTriggerEl = trigger
    selectedId = task.id
    inspectorOpen = true
    compactEditOpen = true
  }

  function applyOptimisticPatch(current: TaskBoard, id: string, patch: TaskPatch): TaskBoard {
    const task = current.tasks.find((t) => t.id === id)
    if (!task) return current
    if (patch.title !== undefined) task.title = patch.title.trim()
    if (patch.notes !== undefined) task.notes = patch.notes
    if (patch.status !== undefined) task.status = patch.status
    if (patch.priority !== undefined) task.priority = patch.priority
    if (patch.tags !== undefined) task.tags = patch.tags
    if ('targetVersion' in patch) task.targetVersion = normalizeVersion(patch.targetVersion ?? null)
    if ('assignee' in patch) task.assignee = patch.assignee?.trim() || null
    if (patch.order !== undefined) task.order = patch.order
    if (patch.links !== undefined) task.links = patch.links
    if (patch.subtasks !== undefined) {
      task.subtasks = patch.subtasks
        .filter((s) => s.text.trim())
        .map((s, idx) => ({ id: s.id || `tmp-${idx}`, text: s.text.trim(), done: s.done }))
    }
    if (patch.changelogged !== undefined) task.changelogged = patch.changelogged
    if (patch.archived !== undefined) task.archived = patch.archived
    current.tasks.sort((a, b) => a.order.localeCompare(b.order) || a.createdAt - b.createdAt)
    return current
  }

  function patchTask(id: string, patch: TaskPatch, feedback?: string) {
    return runMutation(
      () => api.taskUpdate(id, patch),
      (cur) => applyOptimisticPatch(cur, id, patch),
    ).then(() => {
      if (feedback) {
        savedToast = feedback
        if (savedTimer) clearTimeout(savedTimer)
        savedTimer = setTimeout(() => (savedToast = null), 2000)
      }
    })
  }

  function toggleTaskDone(task: Task) {
    const currentlyDone = isDoneColumn(columns, normalizedColumnId(task.status))
    const nextStatus = currentlyDone ? firstOpenCol : doneCol
    void patchTask(task.id, { status: nextStatus })
    announce(`${task.title} moved to ${columnTitle(columns, nextStatus)}`)
  }

  function commitInspectorDrafts(announceSave = false) {
    const t = selectedTask
    if (!t || draftTaskId !== t.id) return
    const patch: TaskPatch = {}
    const cleanTitle = draftTitle.trim()
    if (!cleanTitle) {
      draftTitle = t.title
    } else if (cleanTitle !== draftBase.title && cleanTitle !== t.title) {
      patch.title = cleanTitle
    }
    if (draftNotes !== draftBase.notes && draftNotes !== t.notes) patch.notes = draftNotes
    const cleanTarget = normalizeVersion(draftTarget)
    if (cleanTarget !== normalizeVersion(draftBase.target) && cleanTarget !== normalizeVersion(t.targetVersion)) patch.targetVersion = cleanTarget
    if (Object.keys(patch).length) {
      void patchTask(t.id, patch, 'Saved')
    } else if (announceSave) {
      savedToast = 'Saved'
      if (savedTimer) clearTimeout(savedTimer)
      savedTimer = setTimeout(() => (savedToast = null), 1800)
    }
  }

  function addTagsToTask(task: Task, raw: string) {
    const incoming = parseTagsInput(raw)
    if (!incoming.length) return
    const next = [...new Set([...task.tags, ...incoming])]
    newTagText = ''
    void patchTask(task.id, { tags: next })
  }

  function removeTagFromTask(task: Task, tag: string) {
    void patchTask(task.id, { tags: task.tags.filter((t) => t !== tag) })
  }

  function toggleSubtask(task: Task, subId: string, done: boolean) {
    const subtasks = task.subtasks.map((s) => ({ id: s.id, text: s.text, done: s.id === subId ? done : s.done }))
    void patchTask(task.id, { subtasks })
  }

  function addSubtask(task: Task) {
    const text = newSubtaskText.trim()
    if (!text) return
    const subtasks = [...task.subtasks.map((s) => ({ id: s.id, text: s.text, done: s.done })), { id: null, text, done: false }]
    newSubtaskText = ''
    void patchTask(task.id, { subtasks })
  }

  function removeSubtask(task: Task, subId: string) {
    const subtasks = task.subtasks.filter((s) => s.id !== subId).map((s) => ({ id: s.id, text: s.text, done: s.done }))
    void patchTask(task.id, { subtasks })
  }

  function addLink(task: Task, link: TaskLink) {
    const target = link.target.trim()
    if (!target) return
    if (task.links.some((l) => l.kind === link.kind && l.target.toLowerCase() === target.toLowerCase())) {
      linkAddOpen = false
      return
    }
    const links: TaskLink[] = [...task.links, { kind: link.kind, target }]
    linkAddOpen = false
    void patchTask(task.id, { links })
  }

  function removeLink(task: Task, index: number) {
    const links = task.links.filter((_, i) => i !== index)
    void patchTask(task.id, { links })
  }

  function openLink(link: TaskLink) {
    if (inDialog) closeTask()
    if (link.kind === 'file') {
      onfiles(link.target)
    } else {
      nav.modFilter = link.target
      onmods()
    }
  }

  async function addToChangelog(task: Task) {
    try {
      error = null
      const next = await api.taskAddToChangelog(task.id)
      applyBoard(next)
      onchange()
      changelogToast = 'Added to changelog.md'
      announce(`Added ${task.title} to changelog`)
      if (next.sync.hasRemote) void sync(true)
    } catch (e) {
      error = errorText(e)
    }
  }

  function setArchived(ids: string[], archived: boolean, allowUndo = false) {
    if (!ids.length) return
    if (archived && selectedId && ids.includes(selectedId) && !showArchived) {
      inspectorOpen = false
      compactEditOpen = false
      selectedId = null
    }
    if (allowUndo && archived) {
      archiveUndo = { ids: [...ids], count: ids.length }
      if (undoTimer) clearTimeout(undoTimer)
      undoTimer = setTimeout(() => (archiveUndo = null), 8000)
    } else if (!archived) {
      archiveUndo = null
    }
    void runMutation(
      () => api.tasksArchive(ids, archived),
      (cur) => {
        for (const t of cur.tasks) if (ids.includes(t.id)) t.archived = archived
        return cur
      },
    )
    announce(archived ? `Archived ${ids.length} ${ids.length === 1 ? 'task' : 'tasks'}` : `Restored ${ids.length} ${ids.length === 1 ? 'task' : 'tasks'}`)
  }

  function archiveAllDone() {
    const ids = unarchivedDoneTasks.map((t) => t.id)
    setArchived(ids, true, true)
  }

  async function removeTask(task: Task) {
    const confirmed = await ask(`Delete "${task.title}"? Collaborators will lose this task after the next sync.`, {
      title: 'Delete task',
      kind: 'warning',
      okLabel: 'Delete',
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    inspectorOpen = false
    compactEditOpen = false
    selectedId = null
    await runMutation(
      () => api.taskDelete(task.id),
      (cur) => {
        cur.tasks = cur.tasks.filter((t) => t.id !== task.id)
        return cur
      },
    )
    restoreFocus(newTaskBtnEl)
    announce(`Deleted ${task.title}`)
  }

  // Keyboard / menu reordering within and across columns.
  function reorderTaskInColumn(task: Task, delta: -1 | 1) {
    const colId = normalizedColumnId(task.status)
    const siblings = [...(tasksByColumn.get(colId) ?? [])].sort((a, b) => a.order.localeCompare(b.order) || a.createdAt - b.createdAt)
    const idx = siblings.findIndex((t) => t.id === task.id)
    const target = idx + delta
    if (idx < 0 || target < 0 || target >= siblings.length) return
    const without = siblings.filter((t) => t.id !== task.id)
    const prev = target > 0 ? without[target - 1].order : null
    const next = target < without.length ? without[target].order : null
    const order = orderBetween(prev, next)
    void patchTask(task.id, { status: colId, order })
    announce(`Moved ${task.title} ${delta < 0 ? 'up' : 'down'}`)
  }

  function moveTaskAcrossColumns(task: Task, delta: -1 | 1) {
    const colId = normalizedColumnId(task.status)
    const idx = columns.findIndex((c) => c.id === colId)
    const target = idx + delta
    if (idx < 0 || target < 0 || target >= columns.length) return
    const nextCol = columns[target]
    const siblings = tasks.filter((t) => normalizedColumnId(t.status) === nextCol.id && t.id !== task.id).sort((a, b) => a.order.localeCompare(b.order))
    const order = orderBetween(siblings.length ? siblings[siblings.length - 1].order : null, null)
    void patchTask(task.id, { status: nextCol.id, order })
    announce(`Moved ${task.title} to ${nextCol.title}`)
  }

  function onCardKeyDown(event: KeyboardEvent, task: Task) {
    if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    if (event.key === 'ArrowUp') {
      event.preventDefault()
      reorderTaskInColumn(task, -1)
    } else if (event.key === 'ArrowDown') {
      event.preventDefault()
      reorderTaskInColumn(task, 1)
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault()
      moveTaskAcrossColumns(task, -1)
    } else if (event.key === 'ArrowRight') {
      event.preventDefault()
      moveTaskAcrossColumns(task, 1)
    }
  }

  // Custom column operations.
  function startAddColumn() {
    newColumnTitle = ''
    addingColumn = true
    tick().then(() => {
      newColumnInputEl?.focus()
      boardEl && (boardEl.scrollLeft = boardEl.scrollWidth)
    })
  }

  function submitAddColumn(event: SubmitEvent) {
    event.preventDefault()
    const title = newColumnTitle.trim()
    if (!title) return
    const id = slugifyColumnId(title, new Set(columns.map((c) => c.id)))
    const next = columns.map((c) => ({ id: c.id, title: c.title, done: c.done }))
    const doneIdx = next.findIndex((c) => c.done)
    const insertAt = doneIdx >= 0 ? doneIdx : next.length
    next.splice(insertAt, 0, { id, title, done: false })
    addingColumn = false
    newColumnTitle = ''
    void runMutation(
      () => api.tasksSetColumns(next),
      (cur) => ({ ...cur, columns: next }),
    )
  }

  function startRenameColumn(col: TaskColumn) {
    renamingColId = col.id
    renameColTitle = col.title
    tick().then(() => {
      renameColInputEl?.focus()
      renameColInputEl?.select()
    })
  }

  function commitRenameColumn(col: TaskColumn) {
    const title = renameColTitle.trim()
    renamingColId = null
    if (!title || title === col.title) return
    const next = columns.map((c) => ({ id: c.id, title: c.id === col.id ? title : c.title, done: c.done }))
    void runMutation(
      () => api.tasksSetColumns(next),
      (cur) => ({ ...cur, columns: next }),
    )
  }

  function moveColumn(colId: string, delta: -1 | 1) {
    const idx = columns.findIndex((c) => c.id === colId)
    const target = idx + delta
    if (idx < 0 || target < 0 || target >= columns.length) return
    const next = columns.map((c) => ({ id: c.id, title: c.title, done: c.done }))
    const [col] = next.splice(idx, 1)
    next.splice(target, 0, col)
    void runMutation(
      () => api.tasksSetColumns(next),
      (cur) => ({ ...cur, columns: next }),
    )
  }

  async function removeColumn(col: TaskColumn) {
    const openCols = columns.filter((c) => !c.done)
    if (col.done || openCols.length <= 1) return
    const count = tasks.filter((t) => normalizedColumnId(t.status) === col.id).length
    if (count > 0) {
      const fallback = openCols.find((c) => c.id !== col.id)?.title ?? 'To do'
      const confirmed = await ask(`Remove column "${col.title}"? Its ${count === 1 ? 'task' : `${count} tasks`} will move to ${fallback}.`, {
        title: 'Remove column',
        kind: 'warning',
        okLabel: 'Remove',
        cancelLabel: 'Cancel',
      })
      if (!confirmed) return
    }
    const next = columns.filter((c) => c.id !== col.id).map((c) => ({ id: c.id, title: c.title, done: c.done }))
    void runMutation(
      () => api.tasksSetColumns(next),
      (cur) => {
        const fallbackId = next.find((c) => !c.done)?.id ?? next[0].id
        for (const t of cur.tasks) if (t.status === col.id) t.status = fallbackId
        return { ...cur, columns: next }
      },
    )
  }

  // Context menus.
  function openTaskMenu(event: MouseEvent, task: Task) {
    event.preventDefault()
    event.stopPropagation()
    const currentCol = normalizedColumnId(task.status)
    const siblings = [...(tasksByColumn.get(currentCol) ?? [])].sort((a, b) => a.order.localeCompare(b.order) || a.createdAt - b.createdAt)
    const idx = siblings.findIndex((t) => t.id === task.id)
    const me = board?.me ?? null
    const items: MenuItem[] = [
      ...(compact ? [{ label: 'Edit details', run: () => openCompactEditor(task) }, 'separator' as const] : []),
      {
        label: 'Move to',
        items: columns.map((col) => ({
          label: col.title,
          disabled: col.id === currentCol,
          run: () => void patchTask(task.id, { status: col.id }),
        })),
      },
      ...(effectiveMode === 'board'
        ? [
            { label: 'Move up', disabled: idx <= 0, run: () => reorderTaskInColumn(task, -1) },
            { label: 'Move down', disabled: idx < 0 || idx >= siblings.length - 1, run: () => reorderTaskInColumn(task, 1) },
          ]
        : []),
      {
        label: 'Priority',
        items: TASK_PRIORITIES.map((p) => ({
          label: p.label,
          disabled: p.id === task.priority,
          run: () => void patchTask(task.id, { priority: p.id }),
        })),
      },
      ...(me && task.assignee !== me ? [{ label: 'Claim', run: () => void patchTask(task.id, { assignee: me }) }] : []),
      ...(task.assignee ? [{ label: 'Unassign', run: () => void patchTask(task.id, { assignee: null }) }] : []),
      'separator',
      {
        label: task.changelogged ? 'Add to changelog again' : 'Add to changelog',
        run: () => void addToChangelog(task),
      },
      {
        label: task.archived ? 'Unarchive' : 'Archive',
        run: () => setArchived([task.id], !task.archived),
      },
      'separator',
      {
        label: 'Delete',
        danger: true,
        run: () => void removeTask(task),
      },
    ]
    menu = { x: event.clientX, y: event.clientY, label: `Actions for ${task.title}`, items, scroller: boardEl ?? null }
  }

  function openColumnMenu(event: MouseEvent, col: TaskColumn) {
    event.preventDefault()
    event.stopPropagation()
    const idx = columns.findIndex((c) => c.id === col.id)
    const openCols = columns.filter((c) => !c.done)
    const items: MenuItem[] = [
      { label: 'Rename column', run: () => startRenameColumn(col) },
      { label: 'Move left', disabled: idx <= 0, run: () => moveColumn(col.id, -1) },
      { label: 'Move right', disabled: idx >= columns.length - 1, run: () => moveColumn(col.id, 1) },
      ...(col.done && unarchivedDoneTasks.length > 0
        ? ['separator' as const, { label: `Archive ${unarchivedDoneTasks.length} done`, run: archiveAllDone }]
        : []),
      ...(!col.done
        ? [
            'separator' as const,
            {
              label: 'Remove column',
              danger: true,
              disabled: openCols.length <= 1,
              run: () => void removeColumn(col),
            },
          ]
        : []),
    ]
    menu = { x: event.clientX, y: event.clientY, label: `Actions for ${col.title}`, items, scroller: boardEl ?? null }
  }

  // Pointer-event drag-and-drop handlers for Board view (compositor-only ghost + cached hit geometry).
  function snapshotBoardGeometry() {
    cachedCols = []
    if (!boardEl || !cardGhost) return
    const dragId = cardGhost.task.id
    for (const el of boardEl.querySelectorAll<HTMLElement>('[data-board-col]')) {
      const r = el.getBoundingClientRect()
      const cards: { id: string; midY: number }[] = []
      for (const card of el.querySelectorAll<HTMLElement>('[data-board-card]')) {
        const id = card.dataset.boardCard
        if (!id || id === dragId) continue
        const cr = card.getBoundingClientRect()
        cards.push({ id, midY: cr.top + cr.height / 2 })
      }
      cachedCols.push({ id: el.dataset.boardCol!, left: r.left, right: r.right, cards })
    }
  }

  function stopEdgeScroll() {
    edgeScrollDelta = 0
    if (edgeScrollRaf) {
      cancelAnimationFrame(edgeScrollRaf)
      edgeScrollRaf = 0
    }
  }

  function tickEdgeScroll() {
    if (!cardGhost || !boardEl || edgeScrollDelta === 0) {
      edgeScrollRaf = 0
      return
    }
    boardEl.scrollLeft += edgeScrollDelta
    snapshotBoardGeometry()
    updateDropTarget(cardGhost.x, cardGhost.y)
    edgeScrollRaf = requestAnimationFrame(tickEdgeScroll)
  }

  function updateEdgeScroll(clientX: number, boardRect: DOMRect) {
    if (!boardEl || !cardGhost) {
      stopEdgeScroll()
      return
    }
    const edge = 60
    if (clientX < boardRect.left + edge && boardEl.scrollLeft > 0) {
      edgeScrollDelta = -10
    } else if (clientX > boardRect.right - edge && boardEl.scrollLeft + boardEl.clientWidth < boardEl.scrollWidth) {
      edgeScrollDelta = 10
    } else {
      stopEdgeScroll()
      return
    }
    if (!edgeScrollRaf) edgeScrollRaf = requestAnimationFrame(tickEdgeScroll)
  }

  function updateDropTarget(clientX: number, clientY: number) {
    if (!boardEl || !cardGhost) {
      dragOverCol = null
      dragOverCardId = null
      return
    }
    const boardRect = boardEl.getBoundingClientRect()
    if (clientX < boardRect.left || clientX > boardRect.right || clientY < boardRect.top || clientY > boardRect.bottom) {
      dragOverCol = null
      dragOverCardId = null
      stopEdgeScroll()
      return
    }
    const foundCol = cachedCols.find((col) => clientX >= col.left && clientX <= col.right)
    if (!foundCol) {
      dragOverCol = null
      dragOverCardId = null
      updateEdgeScroll(clientX, boardRect)
      return
    }
    dragOverCol = foundCol.id
    let beforeId: string | null = null
    for (const card of foundCol.cards) {
      if (clientY < card.midY) {
        beforeId = card.id
        break
      }
    }
    dragOverCardId = beforeId
    updateEdgeScroll(clientX, boardRect)
  }

  function onCardPointerDown(event: PointerEvent, task: Task) {
    if (event.button !== 0 || effectiveMode !== 'board') return
    const target = event.currentTarget as HTMLElement
    const rect = target.getBoundingClientRect()
    cardPress = {
      task,
      startX: event.clientX,
      startY: event.clientY,
      offsetX: event.clientX - rect.left,
      offsetY: event.clientY - rect.top,
      width: rect.width,
      pointerId: event.pointerId,
      target,
    }
  }

  function flushPointerMove() {
    dragMoveRaf = 0
    if (!pendingPointer || !cardPress || !cardGhost) return
    const { x, y } = pendingPointer
    pendingPointer = null
    cardGhost = { ...cardGhost, x, y }
    updateDropTarget(x, y)
  }

  function onWindowPointerMove(event: PointerEvent) {
    if (!cardPress || event.pointerId !== cardPress.pointerId) return
    if (!cardGhost) {
      if (Math.hypot(event.clientX - cardPress.startX, event.clientY - cardPress.startY) < CARD_DRAG_THRESHOLD) return
      try {
        cardPress.target.setPointerCapture(cardPress.pointerId)
      } catch {}
      cardGhost = {
        task: cardPress.task,
        x: event.clientX,
        y: event.clientY,
        offsetX: cardPress.offsetX,
        offsetY: cardPress.offsetY,
        width: cardPress.width,
      }
      snapshotBoardGeometry()
      updateDropTarget(event.clientX, event.clientY)
      return
    }
    pendingPointer = { x: event.clientX, y: event.clientY }
    if (!dragMoveRaf) dragMoveRaf = requestAnimationFrame(flushPointerMove)
  }

  function onWindowPointerUp(event: PointerEvent) {
    if (!cardPress || event.pointerId !== cardPress.pointerId) return
    if (dragMoveRaf) {
      cancelAnimationFrame(dragMoveRaf)
      dragMoveRaf = 0
    }
    if (pendingPointer && cardGhost) {
      updateDropTarget(pendingPointer.x, pendingPointer.y)
      pendingPointer = null
    }
    const press = cardPress
    const ghost = cardGhost
    const targetCol = dragOverCol
    const beforeId = dragOverCardId
    cardPress = null
    cardGhost = null
    dragOverCol = null
    dragOverCardId = null
    cachedCols = []
    stopEdgeScroll()
    if (!ghost) return
    if (press.target.hasPointerCapture(press.pointerId)) {
      try {
        press.target.releasePointerCapture(press.pointerId)
      } catch {}
    }
    suppressCardClick = true
    setTimeout(() => (suppressCardClick = false))
    if (!targetCol) return
    const moved = tasks.find((t) => t.id === ghost.task.id)
    if (!moved) return
    const siblings = tasks
      .filter((t) => normalizedColumnId(t.status) === targetCol && t.id !== moved.id)
      .sort((a, b) => a.order.localeCompare(b.order) || a.createdAt - b.createdAt)
    let order: string
    if (beforeId) {
      const idx = siblings.findIndex((t) => t.id === beforeId)
      const prev = idx > 0 ? siblings[idx - 1].order : null
      const next = idx >= 0 ? siblings[idx].order : null
      order = orderBetween(prev, next)
    } else {
      const prev = siblings.length ? siblings[siblings.length - 1].order : null
      order = orderBetween(prev, null)
    }
    if (normalizedColumnId(moved.status) === targetCol && moved.order === order) return
    void patchTask(moved.id, { status: targetCol, order })
    announce(`Moved ${moved.title} to ${columnTitle(columns, targetCol)}`)
  }

  function cancelCardDrag() {
    if (dragMoveRaf) {
      cancelAnimationFrame(dragMoveRaf)
      dragMoveRaf = 0
    }
    pendingPointer = null
    cachedCols = []
    const press = cardPress
    const wasDragging = !!cardGhost
    cardPress = null
    cardGhost = null
    dragOverCol = null
    dragOverCardId = null
    stopEdgeScroll()
    if (wasDragging) {
      suppressCardClick = true
      setTimeout(() => (suppressCardClick = false))
      if (press?.target.hasPointerCapture(press.pointerId)) {
        try {
          press.target.releasePointerCapture(press.pointerId)
        } catch {}
      }
    }
  }

  function onViewKey(event: KeyboardEvent) {
    if (!inFocusedPane()) return
    const target = event.target as HTMLElement | null
    const typing = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT' || target.isContentEditable)
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's' && (inspectorOpen || compactEditOpen)) {
      event.preventDefault()
      commitInspectorDrafts(true)
      return
    }
    if (!typing && !inDialog && !event.ctrlKey && !event.metaKey && !event.altKey && event.key.toLowerCase() === 'n') {
      event.preventDefault()
      openQuickAdd()
    }
  }

  let syncSummary = $derived.by(() => {
    const s = board?.sync
    if (!s) return { tone: 'idle' as const, text: 'Loading tasks' }
    if (!s.hasGit) return { tone: 'warn' as const, text: 'No Git repository' }
    if (syncing) return { tone: 'busy' as const, text: 'Syncing' }
    if (!s.hasRemote) return { tone: 'idle' as const, text: 'Local only · no remote' }
    if (s.offline) return { tone: 'warn' as const, text: s.unpushed ? `Offline · ${s.unpushed} unpushed` : 'Offline · saved locally' }
    if (s.error) return { tone: 'fail' as const, text: 'Sync failed · retry' }
    if (s.unpushed > 0) return { tone: 'warn' as const, text: `${s.unpushed} unpushed · Sync now` }
    if (s.syncedAt) return { tone: 'ok' as const, text: `Synced · ${formatRelativeTime(s.syncedAt, now)}` }
    return { tone: 'idle' as const, text: 'Sync with remote' }
  })

  function syncTooltip(): string {
    const s = board?.sync
    if (!s?.hasGit) return 'Tasks sync through your pack Git repository.'
    if (s.error) return `${s.error} Click to retry.`
    if (!s.hasRemote) return 'Tasks are saved locally in this pack. Add a Git remote to sync them with collaborators.'
    return `Synced through ${s.remoteName ?? 'origin'} without adding commits or files to your pack. Click to sync now.`
  }
</script>

<svelte:window onkeydown={onViewKey} onpointermove={onWindowPointerMove} onpointerup={onWindowPointerUp} onpointercancel={cancelCardDrag} onblur={cancelCardDrag} />

<div class="tasks-view" bind:clientWidth={workWidth}>
  {#if compact && compactEditOpen && selectedTask}
    <div class="compact-editor-shell">
      <div class="compact-editor-head">
        <button
          type="button"
          class="ghost back-btn"
          onclick={() => {
            commitInspectorDrafts()
            compactEditOpen = false
            restoreFocus()
          }}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M10 3.5L5.5 8l4.5 4.5" /></svg>
          <span>Back to Tasks</span>
        </button>
        <span class="insp-id">
          {selectedTask.code}{#if selectedTask.archived}{' · archived'}{/if}
        </span>
      </div>
      {@render inspectorContent(selectedTask)}
    </div>
  {:else}
    <header class="head" class:compact>
      <div class="head-top">
        <div class="head-title">
          <h2>Tasks</h2>
          <div class="head-sub">
            <span class="muted">
              {#if loading}
                Loading tasks
              {:else if hasActiveFilter}
                Showing {filteredTasks.length} of {visiblePool.length}
              {:else if openCount === 0}
                No open tasks
              {:else}
                {openCount} open{#if currentVersion && targetVersionCount > 0}{' · '}{targetVersionCount} for {currentVersion}{/if}{#if highPriorityCount > 0}{' · '}{highPriorityCount} high priority{/if}
              {/if}
            </span>
            {#if board?.sync.hasGit}
              {#if board.sync.hasRemote}
                <button
                  type="button"
                  class="sync-pill tone-{syncSummary.tone}"
                  class:busy={syncing}
                  disabled={syncing}
                  title={syncTooltip()}
                  onclick={() => sync(true)}
                >
                  {#if !syncing}<span class="sync-dot" aria-hidden="true"></span>{/if}
                  <span>{syncSummary.text}</span>
                </button>
              {:else}
                <span class="sync-pill tone-{syncSummary.tone} static" title={syncTooltip()}>
                  <span class="sync-dot" aria-hidden="true"></span>
                  <span>{syncSummary.text}</span>
                </span>
              {/if}
            {/if}
          </div>
        </div>

        {#if tasks.length > 0 || archivedCount > 0}
          <div class="head-actions">
            {#if !compact}
              <div class="modes" role="group" aria-label="Task layout">
                <button type="button" class="mode" aria-pressed={layoutMode === 'board'} onclick={() => setLayoutMode('board')}>Board</button>
                <button type="button" class="mode" aria-pressed={layoutMode === 'list'} onclick={() => setLayoutMode('list')}>List</button>
              </div>
            {/if}
            <button
              bind:this={newTaskBtnEl}
              type="button"
              class="primary new-task-btn"
              aria-keyshortcuts="n"
              disabled={!board?.sync.hasGit}
              onclick={() => openQuickAdd()}
            >
              <span>New task</span>{#if !compact}<kbd aria-hidden="true">N</kbd>{/if}
            </button>
          </div>
        {/if}
      </div>

      {#if board?.sync.hasGit && (tasks.length > 0 || archivedCount > 0)}
        <div class="toolbar">
          <div class="toolbar-left">
            <div class="filter-pills" role="group" aria-label="Filter tasks">
              <button
                type="button"
                class="filter-pill"
                aria-pressed={filter === 'all'}
                onclick={() => {
                  filter = 'all'
                  versionFilter = null
                }}
              >All</button>
              {#if activeVersionTarget}
                <button
                  type="button"
                  class="filter-pill"
                  aria-pressed={filter === 'version'}
                  onclick={() => {
                    if (filter === 'version') {
                      filter = 'all'
                      versionFilter = null
                    } else {
                      filter = 'version'
                    }
                  }}
                >For {activeVersionTarget}</button>
              {/if}
              {#if board.me}
                <button
                  type="button"
                  class="filter-pill"
                  aria-pressed={filter === 'mine'}
                  onclick={() => (filter = filter === 'mine' ? 'all' : 'mine')}
                >Assigned to me</button>
              {/if}
              <button
                type="button"
                class="filter-pill"
                aria-pressed={filter === 'high'}
                onclick={() => (filter = filter === 'high' ? 'all' : 'high')}
              >High priority</button>
            </div>

            {#if !compact}
              {#if usedTags.length > 0}
                <select class="toolbar-select" aria-label="Filter by tag" bind:value={tagFilter}>
                  <option value="">All tags</option>
                  {#each usedTags as tag (tag)}
                    <option value={tag}>{tag}</option>
                  {/each}
                </select>
              {/if}

              {#if effectiveMode === 'list'}
                <select
                  class="toolbar-select"
                  aria-label="Group tasks by"
                  value={groupBy}
                  onchange={(e) => setGroupBy(e.currentTarget.value as GroupBy)}
                >
                  <option value="version">Group: Version</option>
                  <option value="column">Group: Column</option>
                  <option value="priority">Group: Priority</option>
                  <option value="assignee">Group: Assignee</option>
                </select>
              {/if}
            {/if}
          </div>

          <div class="toolbar-right">
            {#if compact}
              <button
                type="button"
                class="filter-pill compact-more-btn"
                aria-expanded={compactFiltersOpen}
                onclick={() => (compactFiltersOpen = !compactFiltersOpen)}
              >
                Options{#if activeCompactFilterCount > 0}{' '}({activeCompactFilterCount}){/if}
              </button>
            {:else if archivedCount > 0 || showArchived}
              <label class="archived-toggle">
                <input
                  type="checkbox"
                  checked={showArchived}
                  onchange={(e) => setShowArchived(e.currentTarget.checked)}
                />
                <span>Show archived{#if archivedCount > 0}{' '}({archivedCount}){/if}</span>
              </label>
            {/if}

            <input
              type="search"
              class="search"
              placeholder="Filter tasks, tags, or files"
              aria-label="Filter tasks"
              bind:value={search}
            />
          </div>
        </div>

        {#if compact && compactFiltersOpen}
          <div class="compact-options-bar">
            {#if usedTags.length > 0}
              <select class="toolbar-select" aria-label="Filter by tag" bind:value={tagFilter}>
                <option value="">All tags</option>
                {#each usedTags as tag (tag)}
                  <option value={tag}>{tag}</option>
                {/each}
              </select>
            {/if}
            <select
              class="toolbar-select"
              aria-label="Group tasks by"
              value={groupBy}
              onchange={(e) => setGroupBy(e.currentTarget.value as GroupBy)}
            >
              <option value="version">Group: Version</option>
              <option value="column">Group: Column</option>
              <option value="priority">Group: Priority</option>
              <option value="assignee">Group: Assignee</option>
            </select>
            {#if archivedCount > 0 || showArchived}
              <label class="archived-toggle">
                <input
                  type="checkbox"
                  checked={showArchived}
                  onchange={(e) => setShowArchived(e.currentTarget.checked)}
                />
                <span>Show archived{#if archivedCount > 0}{' '}({archivedCount}){/if}</span>
              </label>
            {/if}
          </div>
        {/if}
      {/if}
    </header>

    {#if error}
      <div class="banner-wrap">
        <Notice tone="error">
          <p>{error}</p>
        </Notice>
      </div>
    {/if}

    {#if archiveUndo}
      <div class="banner-wrap">
        <Notice tone="ok" live={false}>
          <div class="sync-err-row">
            <p role="status">Archived {archiveUndo.count} completed {archiveUndo.count === 1 ? 'task' : 'tasks'}.</p>
            <div class="undo-actions">
              <button
                type="button"
                onclick={() => {
                  const ids = archiveUndo?.ids ?? []
                  archiveUndo = null
                  setArchived(ids, false)
                }}
              >Undo</button>
              <button type="button" class="quiet" onclick={() => (archiveUndo = null)}>Dismiss</button>
            </div>
          </div>
        </Notice>
      </div>
    {/if}

    {#if board?.sync.error && !board.sync.offline}
      <div class="banner-wrap">
        <Notice tone="warn">
          <div class="sync-err-row">
            <p>Tasks couldn't sync with {board.sync.remoteName ?? 'the remote'}: {board.sync.error}</p>
            <button type="button" onclick={() => sync(true)}>Retry</button>
          </div>
        </Notice>
      </div>
    {/if}

    {#if quickAddOpen}
      <form class="quick-add" onsubmit={submitQuickAdd}>
        <input
          bind:this={quickInputEl}
          bind:value={quickTitle}
          class="quick-title"
          placeholder="Task title (e.g. Fix deadlock when exploring)"
          aria-label="New task title"
          required
        />
        <select bind:value={quickAddStatus} aria-label="Column">
          {#each columns as col (col.id)}
            <option value={col.id}>{col.title}</option>
          {/each}
        </select>
        <select bind:value={quickPriority} aria-label="Priority">
          {#each TASK_PRIORITIES as p (p.id)}
            <option value={p.id}>{p.label}</option>
          {/each}
        </select>
        <TagInput
          bind:value={quickTags}
          options={allTagOptions}
          class="quick-tags"
          placeholder="Tags (comma separated)"
          ariaLabel="Tags"
        />
        <input
          bind:value={quickTarget}
          list="task-version-suggestions"
          class="quick-version"
          placeholder="Target version"
          aria-label="Target version"
        />
        <select bind:value={quickAssignee} aria-label="Assignee">
          <option value="">Unassigned</option>
          {#each board?.collaborators ?? [] as person (person)}
            <option value={person}>{person}</option>
          {/each}
        </select>
        <button type="submit" class="primary">Add</button>
        <button
          type="button"
          class="quiet"
          onclick={() => {
            quickAddOpen = false
            restoreFocus(newTaskBtnEl)
          }}
        >Cancel</button>
      </form>
    {/if}

    <datalist id="task-version-suggestions">
      {#each allTargetVersions as ver (ver)}
        <option value={ver}></option>
      {/each}
    </datalist>

    {#if !loading && board && !board.sync.hasGit}
      <div class="empty-state">
        <h3>Git isn't set up for this pack</h3>
        <p class="muted">packraven syncs collaborator tasks through your pack's Git repository without adding commits or files to your pack. Initialize Git in the Git view to start tracking tasks.</p>
      </div>
    {:else if !loading && tasks.length === 0}
      <div class="empty-state">
        <h3>No tasks yet</h3>
        <p class="muted">Track bugs, features, and release checklists for your team. Syncing is handled using your pack's Git repository.</p>
        <div class="empty-actions">
          <button type="button" class="primary" onclick={() => openQuickAdd()}>Add your first task</button>
          {#if board?.sync.hasRemote}
            <button type="button" onclick={() => sync(false)}>Check remote for tasks</button>
          {/if}
        </div>
      </div>
    {:else if !loading && visiblePool.length === 0 && archivedCount > 0}
      <div class="empty-state">
        <h3>All {archivedCount} {archivedCount === 1 ? 'task is' : 'tasks are'} archived</h3>
        <p class="muted">Completed tasks from earlier work are hidden so the board stays focused on active changes.</p>
        <div class="empty-actions">
          <button type="button" class="primary" onclick={() => openQuickAdd()}>Add a task</button>
          <button type="button" onclick={() => setShowArchived(true)}>Show archived ({archivedCount})</button>
        </div>
      </div>
    {:else if !loading && filteredTasks.length === 0 && hasActiveFilter}
      <div class="empty-state">
        <h3>No tasks match these filters</h3>
        <p class="muted">Try widening your filter or clearing the search box.</p>
        <div class="empty-actions">
          <button type="button" onclick={clearFilters}>Clear filters</button>
        </div>
      </div>
    {:else if !loading}
      <div class="workspace" class:docked style:--panel-width="{panelWidth}px">
        {#if effectiveMode === 'board'}
          <div class="board" class:is-dragging={!!cardGhost} bind:this={boardEl} role="region" aria-label="Task board">
            {#each columns as col (col.id)}
              {@const items = tasksByColumn.get(col.id) ?? []}
              {@const dotTone = columnDotTone(columns, col)}
              <section
                class="column"
                class:drag-target={dragOverCol === col.id}
                data-board-col={col.id}
                aria-label={col.title}
              >
                <div class="col-head" role="group" aria-label={`${col.title} column header`} oncontextmenu={(e) => openColumnMenu(e, col)}>
                  <div class="col-title">
                    <span class="col-dot tone-{dotTone}" aria-hidden="true"></span>
                    {#if renamingColId === col.id}
                      <input
                        bind:this={renameColInputEl}
                        bind:value={renameColTitle}
                        class="col-rename-input"
                        aria-label="Column name"
                        onblur={() => commitRenameColumn(col)}
                        onkeydown={(e) => {
                          if (e.key === 'Enter') e.currentTarget.blur()
                        }}
                      />
                    {:else}
                      <h3>{col.title}</h3>
                    {/if}
                  </div>
                  <div class="col-head-right">
                    {#if col.done && unarchivedDoneTasks.length > 0}
                      <button type="button" class="ghost col-archive-btn" onclick={archiveAllDone} title="Archive all completed tasks">
                        Archive done
                      </button>
                    {/if}
                    <span class="col-count">{items.length}</span>
                    <button
                      type="button"
                      class="icon-btn subtle"
                      aria-label={`Column options for ${col.title}`}
                      onclick={(e) => openColumnMenu(e, col)}
                    >
                      <svg viewBox="0 0 16 16" aria-hidden="true">
                        <circle cx="3.5" cy="8" r="1.1" class="fill" />
                        <circle cx="8" cy="8" r="1.1" class="fill" />
                        <circle cx="12.5" cy="8" r="1.1" class="fill" />
                      </svg>
                    </button>
                  </div>
                </div>

                <div class="col-cards">
                  {#each items as task (task.id)}
                    {@const pri = priorityMeta(task.priority)}
                    {@const doneSubs = task.subtasks.filter((s) => s.done).length}
                    <button
                      type="button"
                      class="card"
                      class:is-done={col.done}
                      class:is-archived={task.archived}
                      class:selected={selectedId === task.id && inspectorOpen}
                      class:dragging={cardGhost?.task.id === task.id}
                      class:drop-before={dragOverCol === col.id && dragOverCardId === task.id}
                      aria-current={selectedId === task.id && inspectorOpen ? 'true' : undefined}
                      data-board-card={task.id}
                      onpointerdown={(e) => onCardPointerDown(e, task)}
                      onlostpointercapture={cancelCardDrag}
                      oncontextmenu={(e) => openTaskMenu(e, task)}
                      onkeydown={(e) => onCardKeyDown(e, task)}
                      onclick={(e) => selectTask(task, e.currentTarget)}
                    >
                      <span class="card-title">{task.title}</span>
                      {#if task.links.length}
                        <span class="card-link" title={task.links[0].target}>
                          {task.links[0].kind === 'file' ? 'File' : 'Mod'}: {shortTarget(task.links[0].target)}
                        </span>
                      {/if}
                      <span class="card-foot">
                        <span class="card-meta">
                          {#if pri.tone !== 'none'}
                            <span class="chip {pri.tone}">{pri.label}</span>
                          {/if}
                          {#if task.archived}
                            <span class="chip low">Archived</span>
                          {/if}
                          {#each task.tags.slice(0, 2) as tag (tag)}
                            <span class="chip tag">{tag}</span>
                          {/each}
                          {#if task.tags.length > 2}
                            <span class="sub-prog">+{task.tags.length - 2}<span class="visually-hidden"> more tags</span></span>
                          {/if}
                          {#if task.targetVersion && task.targetVersion !== currentVersion}
                            <span class="chip mono">{task.targetVersion}</span>
                          {:else if currentVersion && !task.targetVersion}
                            <span class="chip mono">Later</span>
                          {/if}
                          {#if task.subtasks.length}
                            <span class="sub-prog">{doneSubs}/{task.subtasks.length}<span class="visually-hidden"> steps complete</span></span>
                          {/if}
                        </span>
                        {#if task.assignee}
                          <span class="avatar tone-{personTone(task.assignee)}" title={task.assignee} aria-hidden="true">
                            {initialsOf(task.assignee)}
                          </span>
                          <span class="visually-hidden">, assigned to {task.assignee}</span>
                        {/if}
                      </span>
                    </button>
                  {/each}
                  {#if dragOverCol === col.id && dragOverCardId === null && cardGhost}
                    <div class="drop-slot" aria-hidden="true"></div>
                  {/if}
                </div>

                {#if !col.done}
                  <div class="col-foot">
                    <button type="button" class="col-add" onclick={() => openQuickAdd(col.id)}>+ Add task</button>
                  </div>
                {/if}
              </section>
            {/each}

            <div class="add-col-slot">
              {#if addingColumn}
                <form class="add-col-form" onsubmit={submitAddColumn}>
                  <input
                    bind:this={newColumnInputEl}
                    bind:value={newColumnTitle}
                    placeholder="Column name"
                    aria-label="New column name"
                    required
                  />
                  <div class="add-col-actions">
                    <button type="submit" class="primary">Add</button>
                    <button
                      type="button"
                      class="quiet"
                      onclick={() => {
                        addingColumn = false
                        restoreFocus(addColumnBtnEl)
                      }}
                    >Cancel</button>
                  </div>
                </form>
              {:else}
                <button bind:this={addColumnBtnEl} type="button" class="add-col-btn" onclick={startAddColumn}>+ Add column</button>
              {/if}
            </div>
          </div>
        {:else}
          <div class="list-pane" class:compact role="region" aria-label="Task list">
            <div class="list-inner">
              {#each listGroups as group (group.id)}
                <section class="list-group">
                  <div class="group-head">
                    <div class="group-head-left">
                      <h3>{group.title}</h3>
                      <span class="col-count">{group.items.length}</span>
                    </div>
                    <div class="group-head-right">
                      {#if group.doneGroup && unarchivedDoneTasks.length > 0}
                        <button type="button" class="ghost" onclick={archiveAllDone}>Archive done</button>
                      {:else if !compact && group.subtitle}
                        <span class="muted group-sub">{group.subtitle}</span>
                      {/if}
                    </div>
                  </div>
                  <div class="task-rows" role="list">
                    {#each group.items as task (task.id)}
                      {@const pri = priorityMeta(task.priority)}
                      {@const doneSubs = task.subtasks.filter((s) => s.done).length}
                      {@const colId = normalizedColumnId(task.status)}
                      {@const done = isDoneColumn(columns, colId)}
                      {@const dotTone = columnDotTone(columns, columns.find((c) => c.id === colId) ?? columns[0])}
                      {@const expanded = compact && selectedId === task.id && inspectorOpen}
                      <div
                        role="listitem"
                        class="task-row-wrap"
                        class:compact
                        class:selected={selectedId === task.id && inspectorOpen}
                        class:is-done={done}
                        class:is-archived={task.archived}
                        oncontextmenu={(e) => openTaskMenu(e, task)}
                      >
                        <div class="task-row">
                          <button
                            type="button"
                            class="status-btn tone-{dotTone}"
                            aria-pressed={done}
                            title={done ? `Mark ${task.title} not done` : `Mark ${task.title} done`}
                            aria-label={done ? `Mark ${task.title} not done` : `Mark ${task.title} done`}
                            onclick={(e) => {
                              e.stopPropagation()
                              toggleTaskDone(task)
                            }}
                          >
                            <span class="status-box" aria-hidden="true">{@render statusGlyph(dotTone)}</span>
                          </button>

                          <button
                            type="button"
                            class="row-select"
                            data-list-task={task.id}
                            aria-expanded={compact ? expanded : undefined}
                            aria-current={!compact && selectedId === task.id && inspectorOpen ? 'true' : undefined}
                            onclick={(e) => {
                              if (compact && selectedId === task.id && inspectorOpen) {
                                inspectorOpen = false
                              } else {
                                selectTask(task, e.currentTarget)
                              }
                            }}
                          >
                            <span class="row-title-line">
                              {#if compact}<Twisty open={expanded} />{/if}
                              <span class="row-title">{task.title}</span>
                            </span>
                            {#if compact}
                              <span class="compact-row-meta">
                                {#if pri.tone !== 'none'}<span class="chip {pri.tone}">{pri.label}</span>{/if}
                                <span class="status-text inline tone-{dotTone}">{columnTitle(columns, colId)}</span>
                                {#if task.subtasks.length}<span class="sub-prog">{doneSubs}/{task.subtasks.length}</span>{/if}
                              </span>
                            {:else if task.links.length || task.subtasks.length || (task.targetVersion && task.targetVersion !== currentVersion)}
                              <span class="row-sub">
                                {#if task.links[0]}<span>{task.links[0].target}</span>{/if}
                                {#if task.subtasks.length}<span>{doneSubs}/{task.subtasks.length} steps</span>{/if}
                                {#if task.targetVersion && task.targetVersion !== currentVersion}<span>for {task.targetVersion}</span>{/if}
                              </span>
                            {/if}
                          </button>

                          {#if !compact}
                            <div class="row-chips">
                              {#if pri.tone !== 'none'}
                                <span class="chip {pri.tone}">{pri.label}</span>
                              {/if}
                              {#if task.archived}
                                <span class="chip low">Archived</span>
                              {/if}
                              {#each task.tags.slice(0, 2) as tag (tag)}
                                <span class="chip tag">{tag}</span>
                              {/each}
                            </div>
                            <button
                              type="button"
                              class="ghost status-pill-btn tone-{dotTone}"
                              title={`Column: ${columnTitle(columns, colId)}. Click for options.`}
                              onclick={(e) => openTaskMenu(e, task)}
                            >{columnTitle(columns, colId)}</button>
                          {/if}
                          {#if task.assignee}
                            <span class="avatar tone-{personTone(task.assignee)}" title={task.assignee} aria-hidden="true">
                              {initialsOf(task.assignee)}
                            </span>
                            <span class="visually-hidden">Assigned to {task.assignee}</span>
                          {:else}
                            <span class="avatar-spacer" aria-hidden="true"></span>
                          {/if}
                        </div>

                        {#if expanded}
                          <div class="compact-detail">
                            {#if task.tags.length || task.targetVersion || task.archived}
                              <div class="compact-chips">
                                {#if task.archived}<span class="chip low">Archived</span>{/if}
                                {#each task.tags as tag (tag)}
                                  <span class="chip tag">{tag}</span>
                                {/each}
                                {#if task.targetVersion}<span class="chip mono">{task.targetVersion}</span>{/if}
                              </div>
                            {/if}
                            {#if task.notes}
                              <p class="compact-notes muted">{task.notes}</p>
                            {/if}
                            {#if task.subtasks.length}
                              <div class="subtask-list">
                                {#each task.subtasks as sub (sub.id)}
                                  <label class="subtask-item" class:checked={sub.done}>
                                    <input
                                      type="checkbox"
                                      checked={sub.done}
                                      onchange={(e) => toggleSubtask(task, sub.id, e.currentTarget.checked)}
                                    />
                                    <span>{sub.text}</span>
                                  </label>
                                {/each}
                              </div>
                            {/if}
                            {#if task.links.length}
                              <div class="compact-links">
                                {#each task.links as link, i (i)}
                                  <button type="button" class="link compact-link" onclick={() => openLink(link)}>
                                    Open {shortTarget(link.target)} in {link.kind === 'file' ? 'Files' : 'Mods'}
                                  </button>
                                {/each}
                              </div>
                            {/if}
                            <div class="compact-actions">
                              <button type="button" class="ghost" onclick={(e) => openCompactEditor(task, e.currentTarget)}>Edit</button>
                              <button type="button" class="ghost" onclick={() => addToChangelog(task)}>
                                {task.changelogged ? 'Add to changelog again' : 'Add to changelog'}
                              </button>
                              <button type="button" class="ghost" onclick={() => setArchived([task.id], !task.archived)}>
                                {task.archived ? 'Unarchive' : 'Archive'}
                              </button>
                              <button type="button" class="ghost danger-text" onclick={() => removeTask(task)}>Delete</button>
                            </div>
                          </div>
                        {/if}
                      </div>
                    {/each}
                  </div>
                </section>
              {/each}
            </div>
          </div>
        {/if}

        {#if docked && selectedTask}
          <aside class="inspector" aria-label="Task details">
            {@render taskHead(selectedTask)}
            {@render inspectorContent(selectedTask)}
          </aside>
        {/if}
      </div>
    {/if}
  {/if}
</div>

{#if inDialog && selectedTask}
  {@const task = selectedTask}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events (Escape and the close button do the same by keyboard) -->
  <dialog
    class="task-dialog"
    aria-label="Task details"
    tabindex="-1"
    use:showAsModal
    oncancel={onDialogCancel}
    onpointerdown={(e) => (pressedBackdrop = e.button === 0 && e.target === e.currentTarget)}
    onclick={onDialogClick}
  >
    <div class="dialog-shell">
      {@render taskHead(task)}
      {#if error}<p class="failed dialog-error" role="alert">{error}</p>{/if}
      <div class="insp-body wide">
        <div class="dialog-main">
          {@render taskTitle()}
          {@render taskNotes()}
          {@render taskChecklist(task)}
          {@render taskLinks(task)}
        </div>
        <div class="dialog-side">
          {@render taskFields(task)}
          {@render taskTags(task)}
        </div>
      </div>
      {@render taskFoot(task)}
    </div>
  </dialog>
{/if}

{#snippet taskHead(task: Task)}
  <div class="insp-head">
    <div class="insp-head-meta">
      <span class="insp-id">
        {task.code}{#if task.archived}{' · archived'}{/if}
      </span>
      <span class="saved-state" role="status">{savedToast ?? ''}</span>
    </div>
    <div class="insp-head-actions">
      <button type="button" class="icon-btn" aria-label="Previous task" title="Previous task" aria-disabled={shownIndex <= 0} onclick={() => stepTask(-1)}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 10l4-4 4 4" /></svg>
      </button>
      <button type="button" class="icon-btn" aria-label="Next task" title="Next task" aria-disabled={shownIndex < 0 || shownIndex >= shownOrder.length - 1} onclick={() => stepTask(1)}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 6l4 4 4-4" /></svg>
      </button>
      {#if !inDialog}
        <button type="button" class="icon-btn" aria-label="Open tasks in a dialog" title="Open tasks in a dialog" onclick={() => setPrefersDialog(true)}>
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 3H13v3.5M13 3L9 7M6.5 13H3V9.5M3 13l4-4" /></svg>
        </button>
      {:else if panelFits}
        <button type="button" class="icon-btn" aria-label="Open tasks beside the board" title="Open tasks beside the {effectiveMode}" onclick={() => setPrefersDialog(false)}>
          <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 3.5h11v9h-11zM9.5 3.5v9" /></svg>
        </button>
      {/if}
      <button type="button" class="icon-btn" aria-label="Close task details" title="Close details (Esc)" onclick={closeTask}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
      </button>
    </div>
  </div>
{/snippet}

{#snippet inspectorContent(task: Task)}
  <div class="insp-body">
    {@render taskTitle()}
    {@render taskFields(task)}
    {@render taskNotes()}
    {@render taskChecklist(task)}
    {@render taskTags(task)}
    {@render taskLinks(task)}
  </div>
  {@render taskFoot(task)}
{/snippet}

{#snippet taskTitle()}
  <div class="grow title-grow" data-text={draftTitle}>
    <textarea
      class="insp-title-input"
      aria-label="Task title"
      rows="1"
      bind:value={() => draftTitle, (text) => (draftTitle = text.replace(/\s*\n\s*/g, ' '))}
      onblur={() => commitInspectorDrafts()}
      onkeydown={(e) => {
        if (e.key !== 'Enter' || e.isComposing) return
        e.preventDefault()
        e.currentTarget.blur()
      }}
    ></textarea>
  </div>
{/snippet}

{#snippet taskNotes()}
  <div class="insp-section">
    <label class="section-lbl" for="task-notes-area">Notes</label>
    <div class="grow notes-grow" data-text={draftNotes}>
      <textarea
        id="task-notes-area"
        placeholder="Context, crash details, or reproduction steps"
        bind:value={draftNotes}
        onblur={() => commitInspectorDrafts()}
      ></textarea>
    </div>
  </div>
{/snippet}

{#snippet taskFields(task: Task)}
  <div class="insp-grid">
    <div class="insp-row">
      <label class="lbl" for="task-column-select">Column</label>
      <select
        id="task-column-select"
        value={normalizedColumnId(task.status)}
        onchange={(e) => patchTask(task.id, { status: e.currentTarget.value })}
      >
        {#each columns as col (col.id)}
          <option value={col.id}>{col.title}</option>
        {/each}
      </select>
    </div>

    <div class="insp-row">
      <label class="lbl" for="task-priority-select">Priority</label>
      <select
        id="task-priority-select"
        value={task.priority}
        onchange={(e) => patchTask(task.id, { priority: e.currentTarget.value as TaskPriority })}
      >
        {#each TASK_PRIORITIES as p (p.id)}
          <option value={p.id}>{p.label}</option>
        {/each}
      </select>
    </div>

    <div class="insp-row">
      <div class="lbl-row">
        <label class="lbl" for="task-assignee-select">Assignee</label>
        {#if board?.me && task.assignee !== board.me}
          <button type="button" class="link" onclick={() => patchTask(task.id, { assignee: board?.me ?? null })}>Claim</button>
        {/if}
      </div>
      <div class="assignee-field">
        <select
          id="task-assignee-select"
          value={task.assignee ?? ''}
          onchange={(e) => patchTask(task.id, { assignee: e.currentTarget.value || null })}
        >
          <option value="">Unassigned</option>
          {#each board?.collaborators ?? [] as person (person)}
            <option value={person}>{person}</option>
          {/each}
        </select>
      </div>
    </div>

    <div class="insp-row">
      <label class="lbl" for="task-target-input">Target</label>
      <div class="target-field">
        <input
          id="task-target-input"
          bind:value={draftTarget}
          list="task-version-suggestions"
          placeholder="Later (unversioned)"
          onfocus={() => (targetFocused = true)}
          onblur={() => {
            targetFocused = false
            commitInspectorDrafts()
          }}
          onkeydown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        />
      </div>
    </div>

    {#if currentVersion || nextVersions.length}
      <div class="target-chips">
        {#if currentVersion && draftTarget !== currentVersion}
          <button
            type="button"
            class="mini-chip"
            onclick={() => {
              draftTarget = currentVersion
              void patchTask(task.id, { targetVersion: currentVersion })
            }}
          >{currentVersion}</button>
        {/if}
        {#each nextVersions as ver (ver)}
          {#if draftTarget !== ver}
            <button
              type="button"
              class="mini-chip"
              onclick={() => {
                draftTarget = ver
                void patchTask(task.id, { targetVersion: ver })
              }}
            >{ver}</button>
          {/if}
        {/each}
        {#if draftTarget}
          <button
            type="button"
            class="mini-chip"
            onclick={() => {
              draftTarget = ''
              void patchTask(task.id, { targetVersion: null })
            }}
          >Later</button>
        {/if}
      </div>
    {/if}
  </div>
{/snippet}

{#snippet taskTags(task: Task)}
  <div class="insp-section">
    <label class="section-lbl" for="task-tag-input">Tags</label>
    {#if task.tags.length}
      <div class="tag-pills">
        {#each task.tags as tag (tag)}
          <span class="tag-removable">
            <span>{tag}</span>
            <button
              type="button"
              class="tag-remove-btn"
              aria-label={`Remove tag ${tag}`}
              onclick={() => removeTagFromTask(task, tag)}
            >
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6" /></svg>
            </button>
          </span>
        {/each}
      </div>
    {/if}
    <form
      class="inline-add"
      onsubmit={(e) => {
        e.preventDefault()
        addTagsToTask(task, newTagText)
      }}
    >
      <TagInput
        id="task-tag-input"
        bind:value={newTagText}
        options={allTagOptions}
        exclude={task.tags}
        class="insp-tag-input"
        placeholder="Add tags"
        commitOnPick={true}
        oncommit={(raw) => addTagsToTask(task, raw)}
      />
      <button type="submit" class="ghost" disabled={!newTagText.trim()}>Add</button>
    </form>
    {#if DEFAULT_TAGS.some((t) => !task.tags.includes(t))}
      <div class="tag-presets">
        {#each DEFAULT_TAGS.filter((t) => !task.tags.includes(t)) as preset (preset)}
          <button type="button" class="tag-preset-btn" onclick={() => addTagsToTask(task, preset)}>+ {preset}</button>
        {/each}
      </div>
    {/if}
  </div>
{/snippet}

{#snippet taskChecklist(task: Task)}
  <div class="insp-section">
    <div class="section-head-row">
      <span class="section-lbl">
        Checklist{#if task.subtasks.length}{' '}({task.subtasks.filter((s) => s.done).length}/{task.subtasks.length}){/if}
      </span>
    </div>
    {#if task.subtasks.length}
      <div class="subtask-list">
        {#each task.subtasks as sub (sub.id)}
          <div class="subtask-row">
            <label class="subtask-item" class:checked={sub.done}>
              <input
                type="checkbox"
                checked={sub.done}
                onchange={(e) => toggleSubtask(task, sub.id, e.currentTarget.checked)}
              />
              <span>{sub.text}</span>
            </label>
            <button
              type="button"
              class="icon-btn subtle"
              aria-label={`Remove step ${sub.text}`}
              onclick={() => removeSubtask(task, sub.id)}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
            </button>
          </div>
        {/each}
      </div>
    {/if}
    <form
      class="inline-add"
      onsubmit={(e) => {
        e.preventDefault()
        addSubtask(task)
      }}
    >
      <input
        bind:value={newSubtaskText}
        placeholder="Add a step"
        aria-label="Add checklist step"
      />
      <button type="submit" class="ghost" disabled={!newSubtaskText.trim()}>Add</button>
    </form>
  </div>
{/snippet}

{#snippet taskLinks(task: Task)}
  <div class="insp-section">
    <div class="section-head-row">
      <span class="section-lbl">Linked in pack</span>
      <button bind:this={linkTriggerEl} type="button" class="ghost" onclick={() => (linkAddOpen = !linkAddOpen)}>
        {linkAddOpen ? 'Cancel' : '+ Link'}
      </button>
    </div>
    {#if linkAddOpen}
      <PackLinkPicker {pack} existingLinks={task.links} onadd={(link) => addLink(task, link)} />
    {/if}
    {#if task.links.length}
      <div class="links-list">
        {#each task.links as link, i (i)}
          <div class="link-card">
            <span class="file link-path" title={link.target}>{link.target}</span>
            <span class="link-actions">
              <button type="button" class="link" onclick={() => openLink(link)}>
                Open in {link.kind === 'file' ? 'Files' : 'Mods'}
              </button>
              <button
                type="button"
                class="icon-btn subtle"
                aria-label={`Remove link ${link.target}`}
                onclick={() => removeLink(task, i)}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
              </button>
            </span>
          </div>
        {/each}
      </div>
    {:else if !linkAddOpen}
      <p class="muted small">Link a file or mod to click+jump to from this card.</p>
    {/if}
  </div>
{/snippet}

{#snippet taskFoot(task: Task)}
  <div class="insp-foot">
    <div class="insp-foot-left">
      <button type="button" class="ghost" onclick={() => setArchived([task.id], !task.archived)}>
        {task.archived ? 'Unarchive' : 'Archive'}
      </button>
      <button type="button" class="ghost danger-text" onclick={() => removeTask(task)}>Delete</button>
    </div>
    <div class="insp-foot-right">
      <span class="changelog-state" role="status">{changelogToast ?? (task.changelogged ? 'In changelog.md' : '')}</span>
      <button
        type="button"
        onclick={() => addToChangelog(task)}
        title={`Append "- ${task.title}" to changelog.md`}
      >
        {task.changelogged ? 'Add again' : 'Add to changelog'}
      </button>
    </div>
  </div>
{/snippet}

{#if cardGhost}
  {@const pri = priorityMeta(cardGhost.task.priority)}
  <div
    class="drag-ghost"
    style:transform="translate3d({cardGhost.x - cardGhost.offsetX}px, {cardGhost.y - cardGhost.offsetY}px, 0)"
    style:width="{cardGhost.width}px"
    aria-hidden="true"
  >
    <span class="card-title">{cardGhost.task.title}</span>
    {#if pri.tone !== 'none' || cardGhost.task.tags.length}
      <span class="card-meta">
        {#if pri.tone !== 'none'}<span class="chip {pri.tone}">{pri.label}</span>{/if}
        {#each cardGhost.task.tags.slice(0, 2) as tag (tag)}
          <span class="chip tag">{tag}</span>
        {/each}
      </span>
    {/if}
  </div>
{/if}

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} label={menu.label} items={menu.items} scroller={menu.scroller} onclose={() => (menu = null)} />
{/if}

<p class="visually-hidden" role="status" aria-live="polite">{statusAnnouncement}</p>

{#snippet statusGlyph(tone: 'todo' | 'active' | 'done')}
  {#if tone === 'done'}
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8.5l3 3 6-6.5" /></svg>
  {:else if tone === 'active'}
    <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="4.5" /><path d="M8 3.5a4.5 4.5 0 0 1 0 9Z" class="fill" /></svg>
  {/if}
{/snippet}

<style>
  .tasks-view {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 440px;
    min-width: 0;
  }

  .head {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 0 0 14px;
    border-bottom: 1px solid var(--line);
  }

  .head.compact {
    padding: 0 0 12px;
    gap: 10px;
  }

  .head-top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .head-title {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .head-sub {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    font-size: var(--step--1);
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .new-task-btn {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .sync-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 10px 2px 8px;
    border-radius: 999px;
    border: 1px solid var(--line-strong);
    background: var(--surface);
    color: var(--muted);
    font-size: var(--step--2);
    font-weight: 600;
  }

  .sync-pill.static {
    border-color: var(--line);
    cursor: default;
  }

  .sync-pill:hover:not(:disabled, .static) {
    color: var(--text);
    border-color: var(--edge);
    background: var(--control);
  }

  .sync-pill:disabled {
    cursor: default;
    border-color: var(--line);
    background: var(--surface);
  }

  .sync-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--edge);
    flex: none;
  }

  .sync-pill.tone-ok .sync-dot {
    background: var(--sage);
  }

  .sync-pill.tone-warn .sync-dot {
    background: var(--warn-icon);
  }

  .sync-pill.tone-fail .sync-dot {
    background: var(--fail-icon);
  }

  .toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    flex-wrap: wrap;
  }

  .toolbar-left,
  .toolbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .head.compact .toolbar-right {
    width: 100%;
  }

  .head.compact .search {
    flex: 1 1 160px;
    width: auto;
  }

  .compact-options-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 4px;
  }

  .filter-pills {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .filter-pill {
    padding: 4px 10px;
    border-radius: 999px;
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--muted);
    background: transparent;
    border: 1px solid var(--line-strong);
  }

  .filter-pill:hover {
    color: var(--text);
    background: var(--surface);
  }

  .filter-pill[aria-pressed='true'],
  .compact-more-btn[aria-expanded='true'] {
    color: var(--ochre-ink);
    background: var(--here);
    border-color: var(--here-border);
  }

  .toolbar-select {
    padding: 4px 8px;
    font-size: var(--step--2);
    color: var(--text);
  }

  .archived-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--step--2);
    color: var(--muted);
    cursor: pointer;
    white-space: nowrap;
  }

  .archived-toggle input {
    margin: 0;
  }

  .search {
    width: 220px;
    max-width: 100%;
    padding: 5px 10px;
    font-size: var(--step--1);
  }

  .banner-wrap {
    flex: none;
    padding: 12px 0 0;
  }

  .sync-err-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .undo-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .quick-add {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 12px;
    padding: 10px 12px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
  }

  .quick-title {
    flex: 1 1 220px;
  }

  .quick-add :global(.quick-tags) {
    width: 175px;
  }

  .quick-version {
    width: 124px;
  }

  .empty-state {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: flex-start;
    gap: 10px;
    padding: 36px 0;
    max-width: 60ch;
  }

  .empty-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 6px;
  }

  .workspace {
    position: relative;
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    padding-top: 16px;
    overflow: hidden;
  }

  .workspace.docked {
    grid-template-columns: minmax(0, 1fr) var(--panel-width);
  }

  .workspace.docked .column {
    flex: 1 1 0;
    min-width: 170px;
  }

  /* The columns need this room, and the column menu still has Archive done. */
  .workspace.docked .col-archive-btn,
  .workspace.docked .add-col-slot {
    display: none;
  }

  /* Board mode */
  .board {
    min-width: 0;
    min-height: 0;
    overflow-x: auto;
    overflow-y: hidden;
    padding: 2px 4px 6px;
    margin: -2px -4px 0;
    display: flex;
    align-items: stretch;
    gap: 12px;
    scrollbar-gutter: stable;
  }

  .board.is-dragging {
    user-select: none;
    cursor: grabbing;
  }

  .board.is-dragging .card {
    cursor: grabbing;
  }

  .column {
    flex: 1 0 256px;
    min-width: 256px;
    max-width: 420px;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    overflow: hidden;
  }

  .column.drag-target {
    border-color: var(--forest);
    box-shadow: inset 0 0 0 1px var(--forest);
    background: color-mix(in srgb, var(--forest) 12%, var(--surface));
  }

  .col-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 9px 10px 8px 12px;
    border-bottom: 1px solid var(--line);
  }

  .col-title {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .col-title h3 {
    font-size: var(--step--1);
    font-weight: 800;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .col-rename-input {
    width: 124px;
    padding: 2px 6px;
    font-size: var(--step--1);
    font-weight: 700;
  }

  .col-head-right {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .col-archive-btn {
    padding: 3px 8px;
    font-size: var(--step--2);
    color: var(--muted);
  }

  .col-archive-btn:hover {
    color: var(--text);
  }

  .col-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
  }

  .col-dot.tone-todo {
    background: var(--edge);
  }

  .col-dot.tone-active {
    background: var(--ochre);
  }

  .col-dot.tone-done {
    background: var(--sage);
  }

  .col-count {
    font-family: var(--font-log);
    font-size: var(--step--2);
    font-variant-numeric: tabular-nums;
    color: var(--muted);
    background: var(--paper);
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 0 7px;
  }

  .col-cards {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .card {
    width: 100%;
    text-align: left;
    font-weight: 400;
    background: var(--field);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    padding: 10px 11px;
    display: flex;
    flex-direction: column;
    gap: 7px;
    cursor: grab;
    touch-action: pan-y;
  }

  .card:hover {
    background: var(--field);
    border-color: var(--edge);
  }

  .card.selected {
    border-color: var(--here-border);
    background: color-mix(in srgb, var(--here) 40%, var(--field));
  }

  .card.is-archived {
    background: var(--paper);
    border-style: dashed;
    border-color: var(--line-strong);
  }

  .card.dragging {
    opacity: 0.45;
  }

  .card.drop-before {
    border-top: 2px solid var(--forest);
  }

  .drop-slot {
    height: 3px;
    border-radius: 2px;
    background: var(--forest);
    flex: none;
  }

  .drag-ghost {
    position: fixed;
    top: 0;
    left: 0;
    z-index: 40;
    pointer-events: none;
    background: var(--field);
    border: 1px solid var(--forest);
    border-radius: var(--radius-control);
    padding: 10px 11px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    box-shadow: 0 12px 28px var(--shadow);
  }

  .card-title {
    font-size: var(--step--1);
    font-weight: 700;
    line-height: 1.3;
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .card.is-done .card-title {
    color: var(--muted);
    text-decoration: line-through;
  }

  .card-link {
    display: block;
    font-family: var(--font-log);
    font-size: 12px;
    color: var(--muted);
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-small);
    padding: 1px 6px;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card-foot {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 6px;
    margin-top: 2px;
  }

  .card-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .sub-prog {
    font-family: var(--font-log);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }

  .col-foot {
    flex: none;
    padding: 8px 10px 10px;
    border-top: 1px solid var(--line);
  }

  .col-add {
    width: 100%;
    padding: 6px 8px;
    border-radius: var(--radius-control);
    border: 1px dashed var(--line-strong);
    background: transparent;
    color: var(--muted);
    font-size: var(--step--2);
    font-weight: 600;
    text-align: left;
  }

  .col-add:hover {
    color: var(--text);
    border-color: var(--edge);
    background: var(--paper);
  }

  .add-col-slot {
    flex: 0 0 auto;
    display: flex;
    align-items: flex-start;
  }

  .add-col-btn {
    padding: 9px 14px;
    border-radius: var(--radius-panel);
    border: 1px dashed var(--line-strong);
    background: transparent;
    color: var(--muted);
    font-size: var(--step--1);
    font-weight: 600;
    white-space: nowrap;
  }

  .add-col-btn:hover {
    color: var(--text);
    border-color: var(--edge);
    background: var(--surface);
  }

  .add-col-form {
    width: 210px;
    padding: 10px;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .add-col-actions {
    display: flex;
    gap: 6px;
  }

  /* List mode */
  .list-pane {
    min-width: 0;
    min-height: 0;
    overflow-y: auto;
    padding-bottom: 12px;
  }

  .list-inner {
    max-width: 1080px;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .list-pane.compact .list-inner {
    gap: 14px;
  }

  .group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--line);
    margin-bottom: 6px;
  }

  .group-head-left,
  .group-head-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .group-head h3 {
    font-size: var(--step--1);
    font-weight: 800;
  }

  .group-sub {
    font-size: var(--step--2);
  }

  .task-rows {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .task-row-wrap {
    border-radius: var(--radius-control);
    border: 1px solid transparent;
  }

  .task-row-wrap:hover {
    background: var(--surface);
  }

  .task-row-wrap.selected {
    background: color-mix(in srgb, var(--here) 42%, var(--paper));
    border-color: var(--here-border);
  }

  .task-row-wrap.is-archived {
    background: var(--surface);
    border-style: dashed;
    border-color: var(--line-strong);
  }

  .task-row-wrap.compact {
    background: var(--field);
    border-color: var(--line);
    margin-bottom: 4px;
  }

  .task-row-wrap.compact.selected {
    border-color: var(--here-border);
    background: color-mix(in srgb, var(--here) 34%, var(--field));
  }

  .task-row {
    display: grid;
    grid-template-columns: 26px minmax(0, 1fr) auto auto auto;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
  }

  .task-row-wrap.compact .task-row {
    grid-template-columns: 26px minmax(0, 1fr) auto;
    align-items: start;
    padding: 8px 10px;
  }

  .status-btn {
    width: 26px;
    height: 26px;
    padding: 4px;
    border: 0;
    background: transparent;
    display: grid;
    place-items: center;
  }

  .status-btn:hover {
    background: var(--control);
  }

  .status-box {
    width: 18px;
    height: 18px;
    border-radius: var(--radius-small);
    border: 1.5px solid var(--edge);
    background: var(--field);
    color: var(--paper);
    display: grid;
    place-items: center;
  }

  .status-btn svg {
    width: 13px;
    height: 13px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .status-btn svg .fill {
    fill: currentColor;
    stroke: none;
  }

  .status-btn.tone-active .status-box {
    border-color: var(--here-border);
    background: var(--here);
    color: var(--ochre-ink);
  }

  .status-btn.tone-done .status-box {
    border-color: var(--forest);
    background: var(--forest);
    color: var(--paper);
  }

  .row-select {
    min-width: 0;
    padding: 2px 0;
    border: 0;
    background: transparent;
    text-align: left;
    font-weight: 400;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .row-select:hover {
    background: transparent;
  }

  .row-title-line {
    display: flex;
    align-items: baseline;
    gap: 4px;
    min-width: 0;
  }

  .row-title {
    font-size: var(--step--1);
    font-weight: 700;
    line-height: 1.3;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .task-row-wrap.compact .row-title {
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .task-row-wrap.is-done .row-title {
    color: var(--muted);
    text-decoration: line-through;
  }

  .compact-row-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-top: 2px;
  }

  .row-sub {
    display: flex;
    align-items: center;
    gap: 8px;
    font-family: var(--font-log);
    font-size: 12px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-chips {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: nowrap;
  }

  .status-pill-btn {
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--muted);
    min-height: 26px;
    white-space: nowrap;
  }

  .status-pill-btn.tone-active,
  .status-text.tone-active {
    color: var(--ochre-ink);
  }

  .status-pill-btn.tone-done,
  .status-text.tone-done {
    color: var(--forest);
  }

  .status-text.inline {
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--muted);
  }

  .compact-detail {
    padding: 0 10px 10px 42px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .compact-chips {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .compact-notes {
    font-size: var(--step--2);
    overflow-wrap: anywhere;
  }

  .compact-links {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .compact-link {
    font-size: var(--step--2);
    min-height: 26px;
    display: inline-flex;
    align-items: center;
  }

  .compact-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .danger-text {
    color: var(--fail);
  }

  /* Avatar & chips */
  .avatar {
    display: inline-grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    font-size: 12px;
    font-weight: 800;
    letter-spacing: -0.02em;
    border: 1px solid var(--line-strong);
    background: var(--surface);
    color: var(--text);
    flex: none;
  }

  .avatar-spacer {
    width: 24px;
    height: 24px;
    flex: none;
  }

  .avatar.tone-a {
    background: var(--ok-fill);
    border-color: var(--ok-border);
    color: var(--forest-hi);
  }

  .avatar.tone-b {
    background: var(--here);
    border-color: var(--here-border);
    color: var(--ochre-ink);
  }

  .avatar.tone-c {
    background: var(--warn-fill);
    border-color: var(--warn-border);
    color: var(--warn);
  }

  .chip.mono {
    font-family: var(--font-log);
    font-size: 12px;
    font-weight: 400;
    border-radius: var(--radius-small);
    padding: 1px 6px;
  }

  /* Inspector & Compact Editor */
  .inspector,
  .compact-editor-shell {
    min-height: 0;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .compact-editor-shell {
    flex: 1;
  }

  .compact-editor-head,
  .insp-head {
    flex: none;
    padding: 10px 12px 10px 14px;
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .insp-head-meta {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .back-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-weight: 700;
    color: var(--text);
  }

  .back-btn svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .insp-id {
    font-family: var(--font-log);
    font-size: var(--step--2);
    color: var(--muted);
  }

  .saved-state {
    font-size: var(--step--2);
    font-weight: 700;
    color: var(--forest);
  }

  .icon-btn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border-color: transparent;
    background: transparent;
    color: var(--muted);
  }

  .icon-btn:hover {
    color: var(--text);
    background: var(--control);
  }

  .icon-btn[aria-disabled='true'] {
    opacity: 0.4;
    cursor: default;
  }

  .icon-btn.subtle {
    width: 26px;
    height: 26px;
  }

  .icon-btn svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .icon-btn svg .fill {
    fill: currentColor;
    stroke: none;
  }

  .insp-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  /* The hidden copy of the text sets the height, so a field is always as tall as what you typed. */
  .grow {
    display: grid;
    min-width: 0;
  }

  .grow::after {
    content: attr(data-text) ' ';
    visibility: hidden;
    box-sizing: border-box;
    border: 1px solid transparent;
  }

  .grow::after,
  .grow textarea {
    grid-area: 1 / 1;
    min-width: 0;
    width: 100%;
    font-family: inherit;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .grow textarea {
    resize: none;
    overflow: hidden;
  }

  .title-grow::after,
  .title-grow textarea {
    padding: 5px 8px;
    font-size: var(--step-1);
    font-weight: 800;
    line-height: 1.25;
  }

  .title-grow textarea:not(:hover, :focus) {
    background: transparent;
    border-color: transparent;
  }

  .title-grow {
    margin-inline: -8px;
  }

  .notes-grow {
    min-height: 130px;
  }

  .notes-grow::after,
  .notes-grow textarea {
    padding: 8px 10px;
    font-size: var(--step--1);
    line-height: 1.5;
  }

  .insp-head-actions {
    display: flex;
    gap: 2px;
  }

  .task-dialog {
    width: min(860px, calc(100vw - 64px));
    max-width: none;
    height: min(680px, calc(100vh - 64px));
    max-height: none;
    padding: 0;
    overflow: hidden;
    color: var(--text);
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-panel);
    box-shadow: 0 12px 32px var(--shadow);
  }

  .task-dialog::backdrop {
    background: var(--shadow);
  }

  .task-dialog:focus {
    outline: none;
  }

  .dialog-shell {
    height: 100%;
    display: flex;
    flex-direction: column;
  }

  .dialog-error {
    margin: 0;
    padding: 10px 22px 0;
  }

  .insp-body.wide {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 220px;
    align-content: start;
    gap: 28px;
    padding: 16px 22px 24px;
  }

  .dialog-main,
  .dialog-side {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .wide .title-grow::after,
  .wide .title-grow textarea {
    font-size: 21px;
  }

  .wide .notes-grow {
    min-height: 200px;
  }

  .wide .notes-grow::after,
  .wide .notes-grow textarea {
    font-size: var(--step-0);
    line-height: 1.6;
  }

  .insp-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px 8px;
  }

  .wide .insp-grid {
    grid-template-columns: minmax(0, 1fr);
  }

  .insp-row {
    display: grid;
    align-content: start;
    gap: 4px;
    min-width: 0;
    font-size: var(--step--1);
  }

  .insp-row .lbl {
    color: var(--muted);
    font-size: var(--step--2);
    font-weight: 600;
  }

  .insp-row select,
  .insp-row input {
    width: 100%;
    min-width: 0;
    padding: 5px 8px;
    font-size: var(--step--1);
  }

  .assignee-field {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .target-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .target-chips {
    grid-column: 1 / -1;
    justify-content: end;
    margin-top: -4px;
  }

  .wide .target-chips {
    justify-content: start;
  }

  .lbl-row {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .lbl-row .link {
    font-size: var(--step--2);
  }

  .target-chips,
  .tag-presets {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .mini-chip {
    min-height: 24px;
    padding: 2px 8px;
    font-family: var(--font-log);
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
    background: var(--paper);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-small);
  }

  .mini-chip:hover {
    color: var(--text);
    border-color: var(--edge);
  }

  .tag-preset-btn {
    min-height: 24px;
    padding: 2px 9px;
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--muted);
    background: transparent;
    border: 1px dashed var(--line-strong);
    border-radius: 999px;
  }

  .tag-preset-btn:hover {
    color: var(--text);
    border-color: var(--edge);
    background: var(--paper);
  }

  .insp-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .section-head-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .section-lbl {
    font-size: var(--step--2);
    font-weight: 800;
    color: var(--muted);
  }

  .tag-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .tag-removable {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px 3px 1px 9px;
    border-radius: 999px;
    background: var(--control);
    border: 1px solid var(--line-strong);
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--text);
  }

  .tag-remove-btn {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--muted);
  }

  .tag-remove-btn:hover {
    color: var(--text);
    background: var(--control-hi);
  }

  .tag-remove-btn svg {
    width: 10px;
    height: 10px;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
  }

  .subtask-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .subtask-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 6px;
  }

  .subtask-item {
    flex: 1;
    display: flex;
    align-items: flex-start;
    gap: 8px;
    font-size: var(--step--1);
    color: var(--text);
    padding: 3px 4px;
    border-radius: var(--radius-small);
    cursor: pointer;
  }

  .subtask-item:hover {
    background: var(--paper);
  }

  .subtask-item input {
    flex: none;
    margin-top: 3px;
  }

  .subtask-item.checked span {
    color: var(--muted);
    text-decoration: line-through;
  }

  .inline-add {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .inline-add input,
  .inline-add :global(.insp-tag-input) {
    flex: 1;
    min-width: 0;
  }

  .inline-add input {
    padding: 5px 8px;
    font-size: var(--step--1);
  }

  .links-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .link-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 9px;
    background: var(--field);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
  }

  .link-path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }

  .link-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
    font-size: var(--step--2);
  }

  .small {
    font-size: var(--step--2);
  }

  .insp-foot {
    flex: none;
    padding: 10px 14px;
    border-top: 1px solid var(--line);
    background: var(--paper);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .insp-foot button {
    padding: 5px 10px;
    font-size: var(--step--2);
  }

  .insp-foot-left,
  .insp-foot-right {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .changelog-state {
    font-size: var(--step--2);
    font-weight: 700;
    color: var(--forest);
  }

  .changelog-state:empty {
    display: none;
  }
</style>
