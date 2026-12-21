<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { ask } from '@tauri-apps/plugin-dialog'
  import { api, errorText, type BranchList } from '../lib/api'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'
  import { gitCache, gitDiffCache } from '../lib/gitCache.svelte'
  import { job } from '../lib/jobs.svelte'
  import type { MenuItem } from '../lib/menu'
  import { nav } from '../lib/nav.svelte'
  import { dirtyCount, refreshOpenTabs } from '../lib/workspace.svelte'

  type BranchMenuRequest = { x: number; y: number; label: string; items: MenuItem[]; scroller: EventTarget | null; onclose: () => void }

  let {
    pack,
    branch,
    ahead,
    behind,
    incomingSummary,
    changedCount = 0,
    testRunning = false,
    inGit = false,
    onchange,
    onopenGit,
    onannounce,
    onmenu,
  }: {
    pack: string | null
    branch: string | null
    ahead: number
    behind: number
    incomingSummary: string | null
    changedCount?: number
    testRunning?: boolean
    inGit?: boolean
    onchange: () => Promise<unknown> | unknown
    onopenGit: () => void
    onannounce: (text: string) => void
    onmenu: (menu: BranchMenuRequest) => void
  } = $props()

  let open = $state(false)
  let branches = $state<BranchList | null>(null)
  let loading = $state(false)
  let loadError = $state<string | null>(null)
  let switching = $state<string | null>(null)
  let switchingMode = $state<'stash' | 'switch' | null>(null)
  let actionError = $state<string | null>(null)
  let dirtySwitchTarget = $state<{ branch: string; remote: boolean } | null>(null)
  let pendingSwitch = $state<{ branch: string; remote: boolean } | null>(null)
  let postSwitchNote = $state<string | null>(null)
  let creating = $state(false)
  let draft = $state('')
  let draftBlurred = $state(false)
  let draftSubmitted = $state(false)
  let renaming = $state<string | null>(null)
  let renameDraft = $state('')
  let renameBlurred = $state(false)
  let renameSubmitted = $state(false)
  let filter = $state('')
  let menuTarget = $state<string | null>(null)

  let rowEl = $state<HTMLDivElement>()
  let triggerEl = $state<HTMLButtonElement>()
  let listBoxEl = $state<HTMLDivElement>()
  let filterInputEl = $state<HTMLInputElement>()
  let newButtonEl = $state<HTMLButtonElement>()
  let newInputEl = $state<HTMLInputElement>()
  let renameInputEl = $state<HTMLInputElement>()
  let promptEl = $state<HTMLDivElement>()
  let stashChoiceEl = $state<HTMLButtonElement>()

  let fetchSeq = 0
  let noteTimer: ReturnType<typeof setTimeout> | null = null

  const CORE_BUSY_JOBS = [
    ['publish', 'publish'],
    ['mods', 'mod change'],
    ['git', 'Git sync'],
    ['restore', 'mod restore'],
  ] as const

  const SWITCH_BUSY_JOBS = [
    ...CORE_BUSY_JOBS,
    ['test', 'test run'],
    ['server-pack', 'server pack build'],
    ['client-export', 'client export'],
    ['modrinth-export', 'Modrinth export'],
  ] as const

  let createBusyJob = $derived(CORE_BUSY_JOBS.find(([name]) => job(name).phase === 'running')?.[1] ?? null)
  let switchBusyJob = $derived(SWITCH_BUSY_JOBS.find(([name]) => job(name).phase === 'running')?.[1] ?? null)
  let switchBlockReason = $derived(
    switchBusyJob
      ? `Wait for the current ${switchBusyJob} to finish before switching branches.`
      : testRunning
        ? 'Stop the test server and client before switching branches.'
        : null,
  )

  let currentName = $derived(branches?.current ?? (branch && branch !== 'HEAD' ? branch : null))
  let isDetached = $derived(branches ? branches.detached : branch === 'HEAD')
  let summaryLabel = $derived(isDetached ? 'Detached HEAD' : (branch ?? 'No branch'))

  let totalBranches = $derived((branches?.local.length ?? 0) + (branches?.remote.length ?? 0))
  let showFilter = $derived(totalBranches > 8)
  let needle = $derived(filter.trim().toLowerCase())
  let visibleLocal = $derived((branches?.local ?? []).filter((name) => !needle || name.toLowerCase().includes(needle)))
  let visibleRemote = $derived(
    (branches?.remote ?? []).filter((item) => !needle || item.name.toLowerCase().includes(needle) || item.full.toLowerCase().includes(needle)),
  )
  let visibleTotal = $derived(visibleLocal.length + visibleRemote.length)

  type ValidationResult = { message: string; deferred: boolean } | null

  function validateName(raw: string, allowExisting?: string | null): ValidationResult {
    const name = raw.trim()
    if (!name) return null
    if (name === 'HEAD') return { message: 'HEAD is reserved by git. Choose another name.', deferred: false }
    if (/\s/.test(name)) return { message: "Branch names can't contain spaces.", deferred: false }
    if (name.startsWith('-')) return { message: "Branch names can't start with '-'.", deferred: false }
    if (name.startsWith('/')) return { message: "Branch names can't start with '/'.", deferred: false }
    if (name.includes('..')) return { message: "Branch names can't contain '..'.", deferred: false }
    if (name.includes('//')) return { message: "Branch names can't contain '//'.", deferred: false }
    if (name.includes('@{')) return { message: "Branch names can't contain '@{'.", deferred: false }
    if (/[~^:?*[\]\\]/.test(name)) return { message: "Branch names can't contain ~, ^, :, ?, *, [, ], or \\.", deferred: false }
    if (name.includes('/.')) return { message: "Branch names can't have a segment starting with '.'.", deferred: false }
    if (name.endsWith('.lock')) return { message: "Branch names can't end with '.lock'.", deferred: false }
    if (name.endsWith('/')) return { message: "Branch names can't end with '/'.", deferred: true }
    if (name.endsWith('.')) return { message: "Branch names can't end with '.'.", deferred: true }
    const lower = name.toLowerCase()
    if (allowExisting && allowExisting.toLowerCase() === lower) return null
    const duplicate = branches?.local.find((existing) => existing.toLowerCase() === lower)
    if (duplicate) return { message: `A branch named "${duplicate}" already exists.`, deferred: false }
    return null
  }

  let draftValidation = $derived(validateName(draft))
  // Incomplete prefixes like "feature/" disable Create without flashing a red error mid-word.
  let shownDraftProblem = $derived(draftValidation && (!draftValidation.deferred || draftBlurred || draftSubmitted) ? draftValidation.message : null)
  let matchingRemote = $derived.by(() => {
    const name = draft.trim().toLowerCase()
    if (!name || draftValidation) return null
    return branches?.remote.find((item) => item.name.toLowerCase() === name) ?? null
  })
  let canSubmitCreate = $derived(!switching && !createBusyJob && draft.trim().length > 0 && !draftValidation)

  let renameValidation = $derived(renaming ? validateName(renameDraft, renaming) : null)
  let shownRenameProblem = $derived(renameValidation && (!renameValidation.deferred || renameBlurred || renameSubmitted) ? renameValidation.message : null)
  let canSubmitRename = $derived(!!renaming && !switching && !createBusyJob && renameDraft.trim().length > 0 && renameDraft.trim() !== renaming && !renameValidation)

  let errorMentionsGit = $derived(!!actionError && actionError.includes('in Git'))

  // Reset the disclosure when you switch to another pack so the previous pack's branches never linger.
  $effect(() => {
    void pack
    fetchSeq++
    if (noteTimer) clearTimeout(noteTimer)
    noteTimer = null
    open = false
    branches = null
    loading = false
    loadError = null
    switching = null
    switchingMode = null
    actionError = null
    dirtySwitchTarget = null
    pendingSwitch = null
    postSwitchNote = null
    creating = false
    draft = ''
    draftBlurred = false
    draftSubmitted = false
    renaming = null
    renameDraft = ''
    renameBlurred = false
    renameSubmitted = false
    menuTarget = null
    filter = ''
  })

  // Git view's header links here through nav, matching VersionEditor's rail hook.
  $effect(() => {
    if (!nav.openBranches) return
    nav.openBranches = false
    untrack(() => {
      openPanel(true)
      tick().then(() => rowEl?.scrollIntoView({ block: 'nearest' }))
    })
  })

  // Refresh the list if HEAD or git refs change while the panel is already open.
  let lastBranch: string | null = null
  let lastRevision = gitCache.revision
  $effect(() => {
    const current = branch
    const rev = gitCache.revision
    if (current === lastBranch && rev === lastRevision) return
    lastBranch = current
    lastRevision = rev
    untrack(() => {
      if (open && !switching) loadBranches()
    })
  })

  // Dismiss a stale dirty-switch prompt if switching becomes blocked, the working tree is cleaned,
  // or HEAD moves to the target branch externally.
  $effect(() => {
    const choice = pendingSwitch
    if (!choice || switching) return
    const stale = !!switchBlockReason || changedCount <= 0 || (!choice.remote && choice.branch === currentName)
    if (!stale) return
    const hadPromptFocus = !!promptEl && !!document.activeElement && promptEl.contains(document.activeElement)
    pendingSwitch = null
    if (hadPromptFocus) {
      tick().then(() => focusBranchButton(choice.branch))
    }
  })

  async function loadBranches() {
    const seq = ++fetchSeq
    if (!branches) loading = true
    loadError = null
    try {
      const result = await api.gitBranches()
      if (seq === fetchSeq) branches = result
    } catch (e) {
      if (seq === fetchSeq) loadError = errorText(e)
    } finally {
      if (seq === fetchSeq) loading = false
    }
  }

  async function openPanel(focusList = false) {
    open = true
    actionError = null
    dirtySwitchTarget = null
    pendingSwitch = null
    postSwitchNote = null
    await loadBranches()
    if (!open) return
    await tick()
    if (showFilter) filterInputEl?.focus()
    else if (focusList) optionButtons()[0]?.focus()
  }

  function toggle() {
    if (switching) return
    if (open) close(false)
    else openPanel(false)
  }

  function close(refocus: boolean) {
    if (switching) return
    open = false
    creating = false
    draft = ''
    draftBlurred = false
    draftSubmitted = false
    renaming = null
    renameDraft = ''
    renameBlurred = false
    renameSubmitted = false
    menuTarget = null
    filter = ''
    actionError = null
    dirtySwitchTarget = null
    pendingSwitch = null
    if (refocus) tick().then(() => triggerEl?.focus())
  }

  function startCreate() {
    if (switching || createBusyJob) return
    renaming = null
    pendingSwitch = null
    creating = true
    draft = ''
    draftBlurred = false
    draftSubmitted = false
    actionError = null
    dirtySwitchTarget = null
    tick().then(() => newInputEl?.focus())
  }

  function cancelCreate(refocus: boolean) {
    creating = false
    draft = ''
    draftBlurred = false
    draftSubmitted = false
    actionError = null
    if (refocus) tick().then(() => newButtonEl?.focus())
  }

  function startRename(name: string) {
    if (switching || createBusyJob) return
    creating = false
    pendingSwitch = null
    renaming = name
    renameDraft = name
    renameBlurred = false
    renameSubmitted = false
    actionError = null
    dirtySwitchTarget = null
    tick().then(() => renameInputEl?.select())
  }

  function cancelRename(refocus: boolean) {
    const target = renaming
    renaming = null
    renameDraft = ''
    renameBlurred = false
    renameSubmitted = false
    actionError = null
    if (refocus) tick().then(() => focusBranchButton(target))
  }

  function focusBranchButton(name: string | null) {
    if (name && listBoxEl) {
      const match = listBoxEl.querySelector<HTMLButtonElement>(`button.branch-option[data-branch="${CSS.escape(name)}"]`)
      if (match && !match.disabled) {
        match.focus()
        return
      }
    }
    const first = optionButtons()[0]
    if (first) first.focus()
    else triggerEl?.focus()
  }

  function focusInside() {
    return !!rowEl && !!document.activeElement && rowEl.contains(document.activeElement)
  }

  function optionButtons(): HTMLButtonElement[] {
    return Array.from(listBoxEl?.querySelectorAll<HTMLButtonElement>('button.branch-option:not(:disabled)') ?? [])
  }

  function onTriggerKey(event: KeyboardEvent) {
    if (event.key !== 'ArrowDown') return
    event.preventDefault()
    if (!open) openPanel(true)
    else if (showFilter) filterInputEl?.focus()
    else optionButtons()[0]?.focus()
  }

  function onFilterKey(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') {
      const first = optionButtons()[0]
      if (first) {
        event.preventDefault()
        first.focus()
      }
    } else if (event.key === 'Enter' && visibleTotal === 1) {
      event.preventDefault()
      if (visibleLocal.length === 1) requestSwitch(visibleLocal[0], false)
      else if (visibleRemote.length === 1) requestSwitch(visibleRemote[0].full, true)
    }
  }

  function onListKey(event: KeyboardEvent) {
    const items = optionButtons()
    if (!items.length) return
    const current = document.activeElement as HTMLButtonElement
    const index = items.indexOf(current)
    if (index < 0) return
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      items[(index + 1) % items.length]?.focus()
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      if (index === 0 && showFilter) filterInputEl?.focus()
      else items[(index - 1 + items.length) % items.length]?.focus()
    } else if (event.key === 'Home') {
      event.preventDefault()
      items[0]?.focus()
    } else if (event.key === 'End') {
      event.preventDefault()
      items[items.length - 1]?.focus()
    } else if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      const target = current.dataset.branch
      if (!target) return
      event.preventDefault()
      const isRemote = current.dataset.remote === 'true'
      const rect = current.getBoundingClientRect()
      menuTarget = target
      onmenu({
        x: rect.right,
        y: rect.bottom,
        label: `Actions for ${target}`,
        items: isRemote ? remoteMenuItems(target) : localMenuItems(target),
        scroller: listBoxEl ?? current,
        onclose: () => {
          if (menuTarget === target) menuTarget = null
        },
      })
    }
  }

  function cancelPendingSwitch(refocus: boolean) {
    const target = pendingSwitch?.branch ?? null
    pendingSwitch = null
    if (refocus) tick().then(() => focusBranchButton(target))
  }

  function unwind(): boolean {
    if (!open || switching) return false
    const refocus = focusInside()
    if (pendingSwitch) {
      cancelPendingSwitch(refocus)
      return true
    }
    if (renaming) {
      cancelRename(refocus)
      return true
    }
    if (creating) {
      cancelCreate(refocus)
      return true
    }
    if (filter) {
      filter = ''
      return true
    }
    close(refocus)
    return true
  }

  // Sit above pane-level prompts so an actively focused rail form always unwinds first.
  useBack(BACK_PRIORITY.prompt + 1, () => {
    if (!open || !focusInside()) return false
    return unwind()
  })

  useBack(BACK_PRIORITY.mode - 1, () => {
    if (!open) return false
    return unwind()
  })

  function onWindowPointerDown(event: PointerEvent) {
    if (!open || switching || menuTarget || event.button === 3 || event.button === 4) return
    if ((creating && draft.trim()) || renaming || pendingSwitch) return
    if (!rowEl?.contains(event.target as Node)) close(false)
  }

  function showPostSwitchNote(text: string) {
    if (noteTimer) clearTimeout(noteTimer)
    postSwitchNote = text
    noteTimer = setTimeout(() => {
      postSwitchNote = null
      noteTimer = null
    }, 8000)
  }

  async function confirmUnsaved() {
    const unsaved = dirtyCount()
    if (!unsaved) return true
    return ask(
      `${unsaved === 1 ? 'A file has' : `${unsaved} files have`} unsaved changes in Files. If you switch branches, your unsaved edits may be overwritten or stay out of sync.`,
      { title: 'Unsaved changes', kind: 'warning', okLabel: 'Switch anyway', cancelLabel: 'Keep editing' },
    )
  }

  function requestSwitch(target: string, remote: boolean) {
    if (switching || switchBlockReason) return
    if (!remote && target === currentName) {
      if (pendingSwitch) {
        pendingSwitch = null
        if (focusInside()) tick().then(() => focusBranchButton(target))
        return
      }
      close(focusInside())
      return
    }
    if (changedCount > 0) {
      creating = false
      renaming = null
      actionError = null
      dirtySwitchTarget = null
      pendingSwitch = { branch: target, remote }
      const files = `${changedCount} uncommitted ${changedCount === 1 ? 'file' : 'files'}`
      onannounce(
        `${remote ? 'Check out' : 'Switch to'} ${target}. Stash your ${files} for later, or bring ${changedCount === 1 ? 'it' : 'them'} along.`,
      )
      tick().then(() => {
        stashChoiceEl?.focus({ preventScroll: true })
        promptEl?.scrollIntoView({ block: 'nearest' })
      })
      return
    }
    selectBranch(target, remote, false)
  }

  async function selectBranch(target: string, remote: boolean, stash = false) {
    if (switching || switchBlockReason) return
    if (!remote && target === currentName) {
      close(focusInside())
      return
    }
    if (!(await confirmUnsaved())) return
    const hadFocus = focusInside()
    switching = target
    switchingMode = stash ? 'stash' : 'switch'
    actionError = null
    dirtySwitchTarget = null
    onannounce(stash ? `Stashing changes and switching to ${target}…` : `Switching to ${target}…`)
    try {
      const result = await api.gitSwitchBranch(target, remote, stash)
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([onchange(), refreshOpenTabs()])
      switching = null
      switchingMode = null
      close(hadFocus)
      const message = result.stashed
        ? `Stashed your changes and switched to ${result.branch}. Pop them in Git when you want them back.`
        : result.restoredMods
          ? `Switched to ${result.branch} and restored its mods.`
          : `Switched to ${result.branch}.`
      onannounce(message)
      if (result.stashed || result.restoredMods) showPostSwitchNote(message)
    } catch (e) {
      const text = errorText(e)
      // Refresh even on failure: checkout may have moved HEAD before mod restore failed.
      gitDiffCache.clear()
      gitCache.revision++
      await Promise.all([onchange(), refreshOpenTabs()])
      pendingSwitch = null
      actionError = text
      dirtySwitchTarget = !stash && text.includes('uncommitted changes that would be overwritten') ? { branch: target, remote } : null
      switching = null
      switchingMode = null
      open = true
      loadBranches()
    }
  }

  async function submitCreate(event: SubmitEvent) {
    event.preventDefault()
    if (switching || createBusyJob) return
    draftSubmitted = true
    const name = draft.trim()
    if (!name || draftValidation) {
      newInputEl?.focus()
      return
    }
    const hadFocus = focusInside()
    switching = '__create__'
    actionError = null
    dirtySwitchTarget = null
    onannounce(`Creating branch ${name}…`)
    try {
      const created = await api.gitCreateBranch(name)
      gitDiffCache.clear()
      gitCache.revision++
      await onchange()
      switching = null
      close(hadFocus)
      onannounce(`Created and switched to ${created}.`)
    } catch (e) {
      actionError = errorText(e)
      switching = null
      open = true
    }
  }

  async function submitRename(event: SubmitEvent) {
    event.preventDefault()
    if (!renaming || switching || createBusyJob) return
    renameSubmitted = true
    const oldName = renaming
    const next = renameDraft.trim()
    if (!next || next === oldName || renameValidation) {
      renameInputEl?.focus()
      return
    }
    switching = '__rename__'
    actionError = null
    try {
      const renamed = await api.gitRenameBranch(oldName, next)
      gitDiffCache.clear()
      gitCache.revision++
      renaming = null
      renameDraft = ''
      await Promise.all([onchange(), loadBranches()])
      onannounce(`Renamed ${oldName} to ${renamed}.`)
      switching = null
      await tick()
      focusBranchButton(renamed)
    } catch (e) {
      actionError = errorText(e)
      switching = null
    }
  }

  async function deleteBranch(name: string, deleteRemote: boolean) {
    if (switching || createBusyJob) return
    const upstream = branches?.upstreams[name]
    const prompt =
      deleteRemote && upstream
        ? `Delete branch "${name}" locally and on the remote (${upstream})?`
        : `Delete local branch "${name}"?`
    const confirmed = await ask(prompt, {
      title: 'Delete branch',
      kind: 'warning',
      okLabel: deleteRemote ? 'Delete both' : 'Delete',
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    switching = name
    actionError = null
    dirtySwitchTarget = null
    try {
      let result = await api.gitDeleteBranch(name, false, deleteRemote)
      if (!result.deleted && result.unmerged) {
        const forceConfirmed = await ask(
          `"${name}" has commits that aren't merged into ${currentName ?? 'the current branch'}. Delete it anyway?`,
          {
            title: 'Branch has unmerged commits',
            kind: 'warning',
            okLabel: 'Delete anyway',
            cancelLabel: 'Cancel',
          },
        )
        if (!forceConfirmed) return
        result = await api.gitDeleteBranch(name, true, deleteRemote)
      }
      gitCache.revision++
      await Promise.all([onchange(), loadBranches()])
      if (result.remoteWarning) {
        actionError = result.remoteWarning
      } else {
        onannounce(result.remoteDeleted ? `Deleted ${name} locally and on the remote.` : `Deleted branch ${name}.`)
      }
    } catch (e) {
      actionError = errorText(e)
    } finally {
      switching = null
    }
  }

  function requestMerge(source: string) {
    nav.mergeBranch = source
    close(false)
    onopenGit()
  }

  function localMenuItems(name: string): MenuItem[] {
    const active = name === currentName
    const upstream = branches?.upstreams[name]
    return [
      ...(!active ? [{ label: 'Switch to branch', disabled: !!switchBlockReason, run: () => requestSwitch(name, false) }] : []),
      ...(!active && !isDetached && currentName ? [{ label: `Merge into ${currentName}…`, disabled: !!switchBlockReason, run: () => requestMerge(name) }] : []),
      'separator',
      { label: 'Rename…', disabled: !!createBusyJob, run: () => startRename(name) },
      ...(!active
        ? [
            { label: 'Delete', danger: true, disabled: !!createBusyJob, run: () => deleteBranch(name, false) },
            ...(upstream ? [{ label: 'Delete local and remote', danger: true, disabled: !!createBusyJob, run: () => deleteBranch(name, true) }] : []),
          ]
        : []),
    ]
  }

  function remoteMenuItems(full: string): MenuItem[] {
    return [
      { label: 'Check out & track', disabled: !!switchBlockReason, run: () => requestSwitch(full, true) },
      ...(!isDetached && currentName ? [{ label: `Merge into ${currentName}…`, disabled: !!switchBlockReason, run: () => requestMerge(full) }] : []),
    ]
  }

  function openBranchMenu(event: MouseEvent, target: string, items: MenuItem[]) {
    event.preventDefault()
    event.stopPropagation()
    if (switching) return
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
    const fromKeyboard = !event.clientX && !event.clientY
    menuTarget = target
    onmenu({
      x: fromKeyboard ? rect.right : event.clientX,
      y: fromKeyboard ? rect.bottom : event.clientY,
      label: `Actions for ${target}`,
      items,
      scroller: listBoxEl ?? event.currentTarget,
      onclose: () => {
        if (menuTarget === target) menuTarget = null
      },
    })
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} />

<div class="branch-row clickable" class:open bind:this={rowEl}>
  <dt>
    <button
      bind:this={triggerEl}
      type="button"
      class="expand"
      aria-expanded={open}
      aria-controls={open ? 'branch-picker' : undefined}
      aria-describedby="branch-summary"
      title="Switch or create a branch"
      onclick={toggle}
      onkeydown={onTriggerKey}
    >
      Branch
      <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4 2.5 7.5 6 4 9.5" /></svg>
    </button>
  </dt>
  <dd class="summary" id="branch-summary">
    <span class="file" class:muted-branch={!branch || isDetached} title={branch ?? undefined}>{summaryLabel}</span>
    {#if ahead}<span class="pending">{ahead} to push</span>{/if}
    {#if behind}<span class="pending">{behind} to pull</span>{/if}
    {#if incomingSummary}<span class="pending">{incomingSummary}</span>{/if}
  </dd>

  {#if postSwitchNote && !open}
    <dd class="post-note" role="status">{postSwitchNote}</dd>
  {/if}

  {#if open}
    <dd class="branch-panel" id="branch-picker">
      {#if loading && !branches}
        <p class="note" role="status">Loading branches…</p>
      {:else if loadError}
        <div class="error-block" role="alert">
          <p class="note problem">{loadError}</p>
          <button type="button" class="link-btn" onclick={loadBranches}>Try again</button>
        </div>
      {:else if branches && !branches.hasGit}
        <p class="note">This pack isn't a Git repository yet.</p>
      {:else if branches && !branches.hasCommits}
        <p class="note">Make a first commit in Git before switching or creating branches.</p>
        <button type="button" class="link-btn" onclick={() => { close(false); onopenGit() }}>Open Git</button>
      {:else if branches}
        {#if switching && switching !== '__create__' && switching !== '__rename__'}
          <p class="note" role="status">
            {switchingMode === 'stash' ? 'Stashing & switching to' : switchingMode === 'switch' ? 'Switching to' : 'Working on'}
            <span class="file">{switching}</span>…
          </p>
        {:else if switchBlockReason}
          <p class="note">{switchBlockReason}</p>
        {:else if isDetached}
          <p class="note">Detached HEAD. Pick a branch or create one from here.</p>
        {:else if changedCount > 0 && !creating && !renaming && !pendingSwitch}
          <p class="note">{changedCount} uncommitted {changedCount === 1 ? 'file' : 'files'}.</p>
        {/if}

        {#if showFilter}
          <input
            bind:this={filterInputEl}
            type="search"
            class="field"
            bind:value={filter}
            onkeydown={onFilterKey}
            placeholder="Filter branches"
            aria-label="Filter branches"
            spellcheck="false"
            disabled={!!switching}
          />
        {/if}

        <!-- svelte-ignore a11y_no_static_element_interactions (keyboard navigation between nested branch buttons) -->
        <div class="branch-lists" bind:this={listBoxEl} onkeydown={onListKey}>
          {#if visibleLocal.length}
            {#if visibleRemote.length || showFilter}
              <div class="subhead" aria-hidden="true">Local ({visibleLocal.length})</div>
            {/if}
            <ul aria-label="Local branches">
              {#each visibleLocal as name (name)}
                {@const active = name === currentName}
                {@const busy = switching === name}
                {@const menuOpen = menuTarget === name}
                <li class:menu-open={menuOpen}>
                  <button
                    type="button"
                    class="branch-option"
                    class:current={active}
                    class:pending={pendingSwitch?.branch === name}
                    data-branch={name}
                    aria-current={active ? 'true' : undefined}
                    aria-busy={busy}
                    disabled={!!switching || (!active && !!switchBlockReason)}
                    title={name}
                    onclick={() => requestSwitch(name, false)}
                    oncontextmenu={(e) => openBranchMenu(e, name, localMenuItems(name))}
                  >
                    <span class="name">{name}</span>
                    {#if busy}
                      <span class="working" aria-hidden="true"></span>
                    {:else if active}
                      <svg class="check" viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.2 5 8.7 9.5 3.5" /></svg>
                    {/if}
                  </button>
                  <button
                    type="button"
                    class="row-menu"
                    class:on-current={active}
                    aria-label="Actions for {name}"
                    aria-haspopup="menu"
                    aria-expanded={menuOpen}
                    title="Branch actions"
                    disabled={!!switching || (active ? !!createBusyJob : !!switchBlockReason && !!createBusyJob)}
                    onclick={(e) => openBranchMenu(e, name, localMenuItems(name))}
                  >
                    <svg viewBox="0 0 12 12" aria-hidden="true"><circle cx="2.5" cy="6" r="1" /><circle cx="6" cy="6" r="1" /><circle cx="9.5" cy="6" r="1" /></svg>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}

          {#if visibleRemote.length}
            <div class="subhead" aria-hidden="true">Remote ({visibleRemote.length})</div>
            <ul aria-label="Remote branches">
              {#each visibleRemote as item (item.full)}
                {@const busy = switching === item.full}
                {@const menuOpen = menuTarget === item.full}
                <li class:menu-open={menuOpen}>
                  <button
                    type="button"
                    class="branch-option remote"
                    class:pending={pendingSwitch?.branch === item.full}
                    data-branch={item.full}
                    data-short={item.name}
                    data-remote="true"
                    aria-label="Check out remote branch {item.full}"
                    aria-busy={busy}
                    disabled={!!switching || !!switchBlockReason}
                    title={`Check out and track ${item.full}`}
                    onclick={() => requestSwitch(item.full, true)}
                    oncontextmenu={(e) => openBranchMenu(e, item.full, remoteMenuItems(item.full))}
                  >
                    <span class="name"><span class="remote-prefix">{item.remote}/</span>{item.name}</span>
                    {#if busy}
                      <span class="working" aria-hidden="true"></span>
                    {/if}
                  </button>
                  <button
                    type="button"
                    class="row-menu"
                    aria-label="Actions for {item.full}"
                    aria-haspopup="menu"
                    aria-expanded={menuOpen}
                    title="Branch actions"
                    disabled={!!switching || !!switchBlockReason}
                    onclick={(e) => openBranchMenu(e, item.full, remoteMenuItems(item.full))}
                  >
                    <svg viewBox="0 0 12 12" aria-hidden="true"><circle cx="2.5" cy="6" r="1" /><circle cx="6" cy="6" r="1" /><circle cx="9.5" cy="6" r="1" /></svg>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}

          {#if !visibleLocal.length && !visibleRemote.length}
            <p class="note" role="status">{needle ? `No branches match "${filter.trim()}".` : 'No branches found.'}</p>
          {/if}
        </div>

        <div class="create-area">
          {#if pendingSwitch}
            {@const choice = pendingSwitch}
            <div
              bind:this={promptEl}
              class="switch-prompt"
              role="group"
              aria-label="Uncommitted changes on {currentName ?? 'this branch'}"
              aria-describedby="branch-switch-prompt-note"
            >
              <div class="prompt-copy" id="branch-switch-prompt-note">
                <p class="note prompt-target" title={choice.branch}>
                  {choice.remote ? 'Check out' : 'Switch to'} <span class="file">{choice.branch}</span>
                </p>
                <p class="note">
                  Stash your {changedCount} uncommitted {changedCount === 1 ? 'file' : 'files'} for later, or bring {changedCount === 1 ? 'it' : 'them'} along.
                </p>
              </div>
              <div class="prompt-actions">
                <button
                  bind:this={stashChoiceEl}
                  type="button"
                  class="create-btn"
                  class:busy={switchingMode === 'stash'}
                  aria-describedby="branch-switch-prompt-note"
                  disabled={!!switching || !!switchBlockReason}
                  onclick={() => selectBranch(choice.branch, choice.remote, true)}
                >
                  {switchingMode === 'stash' ? 'Stashing & switching' : 'Stash & switch'}
                </button>
                <button
                  type="button"
                  class="secondary-btn"
                  disabled={!!switching || !!switchBlockReason}
                  onclick={() => selectBranch(choice.branch, choice.remote, false)}
                >
                  {switchingMode === 'switch' ? 'Switching' : 'Bring changes'}
                </button>
                <button type="button" class="cancel-btn" disabled={!!switching} onclick={() => cancelPendingSwitch(true)}>Cancel</button>
              </div>
            </div>
          {:else if renaming}
            <form class="new-form" onsubmit={submitRename}>
              <input
                bind:this={renameInputEl}
                bind:value={renameDraft}
                oninput={() => { renameSubmitted = false }}
                onblur={() => { if (renameDraft.trim()) renameBlurred = true }}
                type="text"
                class="field"
                placeholder="New name"
                spellcheck="false"
                autocomplete="off"
                aria-label="Rename branch {renaming}"
                aria-invalid={!!shownRenameProblem}
                aria-describedby={shownRenameProblem ? 'branch-rename-problem' : 'branch-rename-hint'}
                disabled={!!switching}
              />
              <div class="feedback-slot" aria-live="polite" aria-atomic="true">
                {#if shownRenameProblem}
                  <p class="note problem" id="branch-rename-problem">{shownRenameProblem}</p>
                {:else}
                  <p class="note" id="branch-rename-hint">Rename <span class="file">{renaming}</span></p>
                {/if}
              </div>
              <div class="form-actions">
                <button
                  type="submit"
                  class="create-btn"
                  class:busy={switching === '__rename__'}
                  disabled={!canSubmitRename}
                >
                  {switching === '__rename__' ? 'Renaming' : 'Rename'}
                </button>
                <button type="button" class="cancel-btn" disabled={!!switching} onclick={() => cancelRename(true)}>Cancel</button>
              </div>
            </form>
          {:else if creating}
            <form class="new-form" onsubmit={submitCreate}>
              <input
                bind:this={newInputEl}
                bind:value={draft}
                oninput={() => { draftSubmitted = false }}
                onblur={() => { if (draft.trim()) draftBlurred = true }}
                type="text"
                class="field"
                placeholder="Branch name"
                spellcheck="false"
                autocomplete="off"
                aria-label="New branch name"
                aria-invalid={!!shownDraftProblem}
                aria-describedby={shownDraftProblem ? 'branch-create-problem' : 'branch-create-hint'}
                disabled={!!switching}
              />
              <div class="feedback-slot" aria-live="polite" aria-atomic="true">
                {#if shownDraftProblem}
                  <p class="note problem" id="branch-create-problem">{shownDraftProblem}</p>
                {:else if matchingRemote}
                  <p class="note" id="branch-create-hint">Remote <span class="file">{matchingRemote.full}</span> exists; check it out above to track it.</p>
                {:else}
                  <p class="note" id="branch-create-hint">
                    From <span class="file">{currentName ?? 'HEAD'}</span>{#if changedCount > 0}, keeps uncommitted changes{/if}
                  </p>
                {/if}
              </div>
              <div class="form-actions">
                <button
                  type="submit"
                  class="create-btn"
                  class:busy={switching === '__create__'}
                  disabled={!canSubmitCreate}
                >
                  {switching === '__create__' ? 'Creating' : 'Create'}
                </button>
                <button type="button" class="cancel-btn" disabled={!!switching} onclick={() => cancelCreate(true)}>Cancel</button>
              </div>
            </form>
          {:else}
            <button
              bind:this={newButtonEl}
              type="button"
              class="new-trigger"
              disabled={!!switching || !!createBusyJob}
              onclick={startCreate}
            >
              <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2.25v7.5M2.25 6h7.5" /></svg>
              <span>New branch</span>
            </button>
          {/if}
        </div>
      {/if}

      {#if actionError}
        <div class="error-block" role="alert">
          <p class="note problem">{actionError}</p>
          <div class="error-actions">
            {#if dirtySwitchTarget}
              {@const target = dirtySwitchTarget}
              <button
                type="button"
                class="create-btn"
                disabled={!!switching || !!switchBlockReason}
                onclick={() => selectBranch(target.branch, target.remote, true)}
              >
                Stash &amp; switch
              </button>
            {/if}
            {#if errorMentionsGit && !inGit}
              <button type="button" class="link-btn" onclick={() => { close(false); onopenGit() }}>Open Git</button>
            {/if}
          </div>
        </div>
      {/if}
    </dd>
  {/if}
</div>

<style>
  .branch-row {
    position: relative;
    isolation: isolate;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: baseline;
    column-gap: 12px;
    min-width: 0;
    border-bottom: 1px solid var(--rail-edge);
  }

  /* Placed in grid-row 1 so hover and focus visuals stay strictly on the header row, never
     bleeding alongside or wrapping the expanded panel in row 2. */
  .branch-row::before {
    content: '';
    grid-column: 1 / -1;
    grid-row: 1;
    z-index: -1;
    margin: 2px -6px;
    border-radius: var(--radius-control);
    pointer-events: none;
  }

  .branch-row:not(.open):hover::before,
  .branch-row.open:not(:has(.branch-panel:hover)):hover::before {
    background: var(--rail-hi);
  }

  .branch-row:has(.expand:focus-visible)::before {
    outline: 2px solid var(--rail-strong);
    outline-offset: -2px;
  }

  dt {
    grid-column: 1;
    grid-row: 1;
    padding: 7px 0;
    color: var(--rail-muted);
    font-size: var(--step--1);
  }

  .summary {
    grid-column: 2;
    grid-row: 1;
    margin: 0;
    padding: 7px 0;
    display: flex;
    flex-wrap: wrap;
    justify-content: end;
    gap: 2px 8px;
    min-width: 0;
    max-width: 100%;
    font-variant-numeric: tabular-nums;
  }

  .summary .file {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }

  .muted-branch {
    color: var(--rail-muted);
  }

  .pending {
    color: var(--rail-warn);
    white-space: nowrap;
  }

  .post-note {
    grid-column: 1 / -1;
    margin: -2px 0 6px;
    font-size: var(--step--2);
    line-height: 1.35;
    color: var(--rail-muted);
  }

  .expand {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 0;
    font: inherit;
    color: inherit;
    background: transparent;
    border: 0;
  }

  .expand::after {
    content: '';
    position: absolute;
    inset: 0;
  }

  .expand:hover:not(:disabled) {
    background: transparent;
  }

  .expand:focus-visible {
    outline: none;
  }

  .expand svg {
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
    transition: transform 0.15s ease;
  }

  .open .expand svg {
    transform: rotate(90deg);
  }

  /* Spans the full bleed width in grid-row 2, covering .expand::after below the header cleanly. */
  .branch-panel {
    position: relative;
    z-index: 1;
    grid-column: 1 / -1;
    grid-row: 2;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
    min-width: 0;
    margin: 0 -6px;
    padding: 8px 6px 8px;
    background: var(--rail-pack);
    border-top: 1px solid var(--rail-edge);
  }

  .branch-lists {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 4px;
    min-width: 0;
    max-height: 176px;
    overflow-y: auto;
    overflow-x: hidden;
    margin-inline: -2px;
    padding-inline: 2px;
    scrollbar-color: auto;
  }

  .branch-lists::-webkit-scrollbar {
    width: 5px;
  }

  .branch-lists::-webkit-scrollbar-thumb {
    background: var(--rail-edge);
    border-radius: 3px;
  }

  .branch-lists::-webkit-scrollbar-track {
    background: transparent;
  }

  .branch-lists ul {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1px;
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .branch-lists li {
    position: relative;
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .subhead {
    padding: 4px 6px 1px;
    font-size: var(--step--2);
    font-weight: 700;
    color: var(--rail-muted);
  }

  .branch-option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex: 1 1 auto;
    width: 100%;
    min-width: 0;
    padding: 4px 6px;
    font-family: var(--font-log);
    font-size: var(--step--2);
    font-weight: 400;
    line-height: 1.35;
    text-align: left;
    color: var(--rail-text);
    background: transparent;
    border-color: transparent;
  }

  .branch-lists li:is(:hover, :focus-within, .menu-open) .branch-option {
    padding-right: 28px;
  }

  .branch-option .remote-prefix {
    color: var(--rail-muted);
  }

  .branch-option:hover:not(:disabled),
  .branch-option:focus-visible:not(:disabled),
  .branch-lists li:is(:hover, .menu-open) .branch-option:not(.current):not(:disabled) {
    color: var(--rail-text);
    background: var(--rail-hi);
  }

  .branch-option.current,
  .branch-option.current:hover:not(:disabled),
  .branch-option.current:focus-visible:not(:disabled) {
    font-weight: 700;
    color: var(--rail-strong);
    background: var(--rail-current);
  }

  .branch-option.pending {
    font-weight: 600;
    color: var(--rail-text);
    background: var(--rail-hi);
    border-color: color-mix(in srgb, var(--rail-muted) 55%, var(--rail-pack));
  }

  .branch-option:disabled:not([aria-busy='true']) {
    opacity: 0.5;
  }

  .branch-option:focus-visible {
    outline-offset: -2px;
  }

  .branch-option .name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-menu {
    position: absolute;
    right: 2px;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    color: var(--rail-muted);
    background: transparent;
    border-color: transparent;
    opacity: 0;
    pointer-events: none;
  }

  .branch-lists li:is(:hover, :focus-within, .menu-open) .row-menu:not(:disabled) {
    opacity: 1;
    pointer-events: auto;
  }

  .row-menu:hover:not(:disabled),
  .row-menu:focus-visible:not(:disabled) {
    color: var(--rail-text);
    background: var(--rail-pack);
  }

  .row-menu.on-current {
    color: var(--rail-strong);
  }

  .row-menu.on-current:hover:not(:disabled),
  .row-menu.on-current:focus-visible:not(:disabled) {
    background: color-mix(in srgb, var(--rail-strong) 18%, transparent);
  }

  .row-menu:focus-visible {
    outline-offset: -2px;
  }

  .row-menu svg {
    width: 12px;
    height: 12px;
    fill: currentColor;
  }

  .check {
    flex: none;
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .working {
    flex: none;
    width: 11px;
    height: 11px;
    border: 2px solid var(--rail-muted);
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }

  @media (prefers-reduced-motion: reduce) {
    .working {
      border-right-color: var(--rail-muted);
      background: var(--rail-muted);
      opacity: 0.7;
    }
  }

  .create-area {
    padding-top: 6px;
    border-top: 1px solid var(--rail-edge);
  }

  .new-trigger {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 4px 6px;
    font-size: var(--step--1);
    font-weight: 600;
    text-align: left;
    color: var(--rail-muted);
    background: transparent;
    border-color: transparent;
  }

  .new-trigger:hover:not(:disabled),
  .new-trigger:focus-visible:not(:disabled) {
    color: var(--rail-text);
    background: var(--rail-hi);
  }

  .new-trigger:disabled {
    opacity: 0.5;
  }

  .new-trigger:focus-visible {
    outline-offset: -2px;
  }

  .new-trigger svg {
    flex: none;
    width: 12px;
    height: 12px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
  }

  .new-form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
  }

  .field {
    width: 100%;
    padding: 4px 8px;
    font-family: var(--font-log);
    font-size: var(--step--2);
    color: var(--text);
    background: var(--field);
    border: 1px solid color-mix(in srgb, var(--rail-muted) 72%, var(--rail-pack));
    border-radius: var(--radius-control);
  }

  .field[aria-invalid='true'] {
    border-color: var(--rail-fail);
  }

  .feedback-slot {
    min-width: 0;
  }

  .form-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .switch-prompt {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
  }

  .prompt-copy {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2px;
    min-width: 0;
  }

  .prompt-target {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .prompt-actions {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 5px;
  }

  .prompt-actions .create-btn,
  .prompt-actions .secondary-btn {
    width: 100%;
    text-align: center;
  }

  .prompt-actions .cancel-btn {
    justify-self: start;
  }

  .secondary-btn {
    padding: 4px 10px;
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--rail-text);
    background: transparent;
    border: 1px solid color-mix(in srgb, var(--rail-muted) 72%, var(--rail-pack));
  }

  .secondary-btn:hover:not(:disabled) {
    background: var(--rail-hi);
    border-color: var(--rail-muted);
  }

  .secondary-btn:disabled,
  .cancel-btn:disabled {
    opacity: 0.5;
  }

  .create-btn {
    padding: 4px 10px;
    font-size: var(--step--2);
    color: var(--paper);
    background: var(--forest);
    border-color: var(--forest);
  }

  .create-btn:hover:not(:disabled) {
    background: var(--forest-hi);
    border-color: var(--forest-hi);
  }

  .create-btn:disabled:not(.busy) {
    color: var(--rail-muted);
    background: transparent;
    border-color: var(--rail-edge);
    opacity: 0.62;
  }

  .create-btn.busy:disabled {
    color: var(--rail-text);
    background: transparent;
    border-color: var(--busy);
  }

  .cancel-btn {
    padding: 4px 8px;
    font-size: var(--step--2);
    font-weight: 600;
    color: var(--rail-muted);
    background: transparent;
    border-color: transparent;
  }

  .cancel-btn:hover:not(:disabled) {
    color: var(--rail-text);
    background: var(--rail-hi);
  }

  .note {
    margin: 0;
    padding-inline: 2px;
    font-size: var(--step--2);
    line-height: 1.4;
    color: var(--rail-muted);
    overflow-wrap: anywhere;
  }

  .note .file {
    font-size: inherit;
    color: var(--rail-text);
  }

  .note.problem {
    color: var(--rail-fail);
  }

  .error-block {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
    justify-items: start;
    padding-top: 2px;
  }

  .error-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .link-btn {
    justify-self: start;
    min-height: 24px;
    padding: 3px 2px;
    font-size: var(--step--2);
    font-weight: 700;
    color: var(--rail-strong);
    text-decoration: underline;
    text-underline-offset: 0.18em;
    background: transparent;
    border: 0;
  }

  .link-btn:hover:not(:disabled) {
    color: var(--rail-text);
    background: transparent;
  }

  @media (max-height: 720px) {
    dt,
    .summary {
      padding-block: 4px;
    }

    .branch-lists {
      max-height: 116px;
    }
  }
</style>
