<script lang="ts">
  import Notice from '../components/Notice.svelte'
  import { onMount, tick } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { ask } from '@tauri-apps/plugin-dialog'
  import { openUrl, revealItemInDir } from '@tauri-apps/plugin-opener'
  import { api, changelogFitNote, errorText, type AbortReleaseResult, type FileState, type OverrideFileView, type Overview, type PackConfig, type PackFile, type PublishedTo, type ServerPackUpload, type Task, type TaskColumn, type UnfinishedRelease, type Untested, type UpdateCheckerSetup, type UpdateType, type UploadNames } from '../lib/api'
  import { DEFAULT_COLUMNS, columnTitle, deferSuggestions, isEarlierVersion, normalizeVersion, priorityMeta } from '../lib/taskHelpers'
  import { tasksCache } from '../lib/tasksCache.svelte'
  import { job, onJobEnd, testState } from '../lib/jobs.svelte'
  import RenderedChangelog from '../components/RenderedChangelog.svelte'
  import AnnouncementImages from '../components/AnnouncementImages.svelte'
  import AnnouncementPreview from '../components/AnnouncementPreview.svelte'
  import JobLog from '../components/JobLog.svelte'
  import LinkedText from '../components/LinkedText.svelte'
  import Twisty from '../components/Twisty.svelte'
  import OverrideDecisions from '../components/OverrideDecisions.svelte'
  import ServerPackSteps from '../components/ServerPackSteps.svelte'
  import ServerPackTagDialog from '../components/ServerPackTagDialog.svelte'
  import ServerPackTagStep from '../components/ServerPackTagStep.svelte'
  import { appSettingsView, nav, packSettingsView, serverView, showInFiles } from '../lib/nav.svelte'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'
  import { paneFocus } from '../lib/panes.svelte'
  import { abortReleaseConfirmation, asReleaseType, asUpdateType, curseforgeProblem, isGoneOnCurseforge, releaseTag, repoName, UPDATE_TYPES, updateTypeEffect } from '../lib/format'

  let {
    overview,
    onchange,
    onchanges,
    ontasks,
    onsettings,
    onreleases,
    onrun,
    onappsettings,
    onserver,
  }: {
    overview: Overview | null
    onchange: () => void
    onchanges: () => void
    ontasks: () => void
    onsettings: () => void
    onreleases: () => void
    onrun: () => void
    onappsettings: () => void
    onserver: () => void
  } = $props()

  let push = $state(true)
  // Which collapsed groups of files you opened in What we'll ship.
  let groupsOpen = $state<Record<string, boolean>>({})

  const inFocusedPane = paneFocus()

  useBack(BACK_PRIORITY.detail, () => {
    if (!inFocusedPane()) return false
    if (discordPreviewOpen) {
      const panel = document.getElementById('discord-preview')
      const restore = !!(panel && document.activeElement && panel.contains(document.activeElement))
      discordPreviewOpen = false
      if (restore) document.querySelector<HTMLElement>('button[aria-controls="discord-preview"]')?.focus({ preventScroll: true })
      return true
    }
    if (versionTasksExpanded) {
      versionTasksExpanded = false
      return true
    }
    const openGroups = Object.keys(groupsOpen).filter((k) => groupsOpen[k])
    if (openGroups.length) {
      for (const k of openGroups) groupsOpen[k] = false
      return true
    }
    return false
  })

  // We keep the authors, licenses and other versions of only the files that need a decision, so we
  // look them up as they appear.
  let lookedUp = ''
  let lookingUp = $state(false)
  $effect(() => {
    const unknown = [...(overview?.notOnCurseforge ?? []), ...(overview?.notOnModrinth ?? [])].filter((file) => !file.known || !file.versionsKnown).map((file) => file.path)
    const key = unknown.join('\n')
    if (!unknown.length || key === lookedUp) return
    lookedUp = key
    lookingUp = true
    api
      .lookUpOverrideCandidates()
      .then(onchange, () => {})
      .finally(() => (lookingUp = false))
  })

  let retrying = $state(false)

  async function retryModrinth() {
    retrying = true
    try {
      await api.resyncModList(true)
      onchange()
    } finally {
      retrying = false
    }
  }

  function settingsAt(anchor: string, tab?: 'publishing' | 'test' | 'discord') {
    packSettingsView.tab = tab ?? (anchor.startsWith('discord') ? 'discord' : 'publishing')
    nav.anchor = anchor
    onsettings()
  }
  let problems: string[] = $state([])
  let exportWarnings: string[] = $state([])
  let untested = $state<Untested | null>(null)
  let versionTasks = $state<Task[]>([])
  let taskColumns = $state<TaskColumn[]>(DEFAULT_COLUMNS)
  let versionTasksExpanded = $state(false)
  let deferTarget = $state('')
  let deferringTasks = $state(false)
  let taskActionError = $state<string | null>(null)
  let checking = $state(true)
  // The first check fills in most of the view, so until it lands we say what's happening at the top.
  let checkedOnce = $state(false)
  let config = $state<PackConfig | null>(null)
  let changelog = $state<string | null>(null)
  let changelogError: string | null = $state(null)
  let hasWebhook = $state(false)
  let announcementImages = $state<string[]>([])
  let announcementFitNote = $state<string | null>(null)
  let discordPreviewOpen = $state(false)
  let updateChecker = $state<UpdateCheckerSetup | null>(null)
  let updateType = $state<UpdateType | 'none'>('none')
  let checkerRepo = $derived(updateChecker?.kind === 'github' ? updateChecker.repo : null)
  let chosenUpdateType = $derived(checkerRepo && updateType !== 'none' ? updateType : null)
  // What GitHub says would stop packraven adding the release, checked whenever you choose to add one.
  let checkerProblem = $state<string | null>(null)
  $effect(() => {
    checkerProblem = null
    if (!chosenUpdateType) return
    let current = true
    api.updateCheckerProblem().then(
      (problem) => current && (checkerProblem = problem),
      () => {},
    )
    return () => {
      current = false
    }
  })
  let previewing = $state(false)
  let previewError = $state<string | null>(null)
  let error: string | null = $state(null)
  let published: { version: string; pushed: boolean; clientName: string } | null = $state(null)
  let commitMessage = $state('')
  const packs = [
    { side: 'client', title: 'Client pack' },
    { side: 'server', title: 'Server pack' },
  ] as const
  type Side = (typeof packs)[number]['side']
  const noOverrides = () => ({ client: { displayName: '', fileName: '' }, server: { displayName: '', fileName: '' } })
  let names = $state<{ client: UploadNames; server: UploadNames }>(noOverrides())
  let renaming = $state({ client: false, server: false })
  let defaultNames = $state<{ client: UploadNames; server: UploadNames } | null>(null)
  let identity = $state<string | null>(null)

  let toCurseforge = $derived(!!overview?.projectId)
  let toModrinth = $derived(!!overview?.modrinthProjectId)
  let platforms = $derived([toCurseforge && 'CurseForge', toModrinth && 'Modrinth'].filter(Boolean).join(' and ') || 'CurseForge')
  // Modrinth gets one mrpack, so the client and server pack names only apply on CurseForge.
  let shownPacks = $derived(toCurseforge || !toModrinth ? packs : [])
  let modrinthFile = $state('')
  let modrinthShipped = $state<OverrideFileView[]>([])
  let modrinthLeftOut = $state<OverrideFileView[]>([])
  let curseforgeShipped = $state<OverrideFileView[]>([])
  let curseforgeLeftOut = $state<OverrideFileView[]>([])
  let shippedByAuthor = $derived(
    [...new Set(modrinthShipped.flatMap((file) => (file.author ? [file.author] : [])))].map((author) => ({ author, files: modrinthShipped.filter((file) => file.author === author) })),
  )
  let shippedOpenLicense = $derived(modrinthShipped.filter((file) => !file.author && file.openLicense))
  let shippedOnYourWord = $derived(modrinthShipped.filter((file) => !file.author && !file.openLicense))
  // Which platforms the last publish reached, read back from what packraven recorded, so the notice
  // never names a platform packraven hasn't confirmed.
  let landed = $state<PublishedTo | 'pending' | 'unknown'>('pending')
  let landedOn = $derived(typeof landed === 'object' ? [landed.curseforge && 'CurseForge', landed.modrinth && 'Modrinth'].filter(Boolean).join(' and ') : '')

  // Releases that went out without their server pack or Modrinth pack, so you can finish them on any later visit.
  let unfinished = $state<UnfinishedRelease[]>([])
  // CurseForge status for unfinished releases, so we don't tell you a rejected client pack is "out".
  let unfinishedAttention = $state<Record<string, { file: PackFile; state: FileState } | null>>({})
  $effect(() => {
    const versions = unfinished.map((r) => r.version)
    if (!versions.length) {
      unfinishedAttention = {}
      return
    }
    let current = true
    Promise.all(versions.map((v) => api.releaseAttention(v).then((found) => [v, found] as const, () => [v, null] as const))).then((entries) => {
      if (current) unfinishedAttention = Object.fromEntries(entries)
    })
    return () => {
      current = false
    }
  })

  function clientAttention(version: string): FileState | null {
    const found = unfinishedAttention[version]
    return found?.file === 'client' ? found.state : null
  }

  // A retried server pack upload reports its own failure inline, so the job's failed notice would repeat it.
  let retriedServerPack = $state(false)
  // Once we know where a publish landed, its notice covers that release, even while you retry its server pack.
  let reported = $derived.by(() => (published && typeof landed === 'object' ? published.version : null))
  let earlierUnfinished = $derived(unfinished.filter((release) => release.version !== reported))
  // Only you can upload a server pack too large for CurseForge's upload API, or check whether CurseForge kept one it
  // never confirmed, so when that's all a release still needs, packraven has nothing left to finish.
  function serverPackLeftToYou(upload: ServerPackUpload | null) {
    return !!upload && (upload.tooLarge || upload.unconfirmed)
  }

  function packravenCanFinish(release: UnfinishedRelease) {
    const needsServerPack = !!release.serverPackMissing && !clientAttention(release.version)
    return (needsServerPack && !serverPackLeftToYou(release.serverPackMissing)) || !!release.modrinthMissing || release.pending.length > 0
  }
  // When the version you're on is a release packraven didn't finish, Publish finishes it instead of publishing it again.
  let resumable = $derived(unfinished.find((release) => release.version === trimmed && packravenCanFinish(release)) ?? null)
  let waitingOnYou = $derived(
    unfinished.find((release) => release.version === trimmed && !!release.serverPackMissing && !clientAttention(release.version) && !packravenCanFinish(release)) ?? null,
  )
  // The version whose server pack you said you uploaded, which only your word confirms until CurseForge links it.
  let uploadedByYou = $state<{ version: string; tracked: boolean } | null>(null)
  let aborting = $state<string | null>(null)
  let aborted = $state<AbortReleaseResult | null>(null)
  let abortedNotice = $state<HTMLElement>()
  let preflightNonce = $state(0)
  let skipPreflightDelay = false

  async function abortRelease(version: string, clientState: FileState | null = null) {
    const publishedInfo = await api.publishedTo(version).catch(() => null)
    const cfLive = publishedInfo ? publishedInfo.curseforge && !isGoneOnCurseforge(clientState) : !isGoneOnCurseforge(clientState)
    const mrLive = publishedInfo ? publishedInfo.modrinth : toModrinth
    const liveSites = [cfLive && 'CurseForge', mrLive && 'Modrinth'].filter((s): s is string => !!s)
    const dialog = abortReleaseConfirmation(version, liveSites)
    const confirmed = await ask(dialog.message, {
      title: dialog.title,
      kind: 'warning',
      okLabel: dialog.okLabel,
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    aborting = version
    aborted = null
    error = ''
    try {
      aborted = await api.abortRelease(version)
      if (published?.version === version) {
        published = null
        landed = 'pending'
      }
      if (version === trimmed) {
        tagTaken = false
        attention = null
      }
      onchange()
      loadUnfinished()
      loadChangelog()
      api.getPendingAnnouncementImages().then((images) => (announcementImages = images), () => {})
      skipPreflightDelay = true
      preflightNonce++
      await tick()
      abortedNotice?.focus()
    } catch (e) {
      error = errorText(e)
    } finally {
      aborting = null
    }
  }

  function leftToYouStep(upload: ServerPackUpload) {
    const reason = upload.error?.trim().replace(/[.!]+$/, '')
    if (upload.unconfirmed) return `${reason ? `${reason}. ` : ''}Check the client pack on CurseForge before you upload the server pack again.`
    return `${reason ? `${reason}, so upload it` : 'Upload the server pack'} yourself on CurseForge's website, where CurseForge accepts modpack files up to about 5 GB.`
  }

  function focusServerPackSteps(version: string) {
    ;(document.getElementById('server-pack-notice') ?? document.getElementById(`unfinished-${version}`))?.focus()
  }
  // The release a Finish button is finishing, so its result gets a notice of its own.
  let finishing = $state<string | null>(null)
  let finishingServerPack = $state(false)
  let finishedServerPackPage = $state<string | null>(null)
  let tagModalPage = $state<string | null>(null)
  let manualOpen = $state<Record<string, boolean>>({})

  function loadUnfinished() {
    return api.unfinishedReleases().then(
      (list) => (unfinished = list),
      () => (unfinished = []),
    )
  }

  let lastTag = $derived(overview?.lastTag ?? null)
  let lastVersion = $derived(overview?.lastVersion ?? null)

  let lastConfigJson: string | null = null
  let configRevision = $state(0)

  function loadPackSettings() {
    api.getPackConfig().then(
      (c) => {
        const json = JSON.stringify(c)
        if (json === lastConfigJson) return
        const prev = config
        lastConfigJson = json
        config = c
        if (!prev) {
          resetUpdateType()
        } else {
          configRevision++
          if (
            prev.update_checker.add_releases !== c.update_checker.add_releases ||
            prev.update_checker.update_type !== c.update_checker.update_type
          ) {
            resetUpdateType()
          }
        }
      },
      () => {
        if (config !== null) configRevision++
        lastConfigJson = null
        config = null
      },
    )
    api.getWebhook().then((w) => (hasWebhook = !!w), () => (hasWebhook = false))
  }

  onMount(() => {
    let active = true
    loadChangelog()
    loadUnfinished()
    loadPackSettings()
    if (tasksCache.board?.sync.hasRemote !== false) {
      api.tasksSync(false).then(
        (b) => {
          if (!active) return
          taskColumns = b.columns
          loadVersionTasks()
        },
        () => {},
      )
    }
    const unlistenTasks = listen('tasks-changed', () => {
      if (active) loadVersionTasks()
    })
    api.updateCheckerSetup().then(
      (setup) => active && (updateChecker = setup),
      () => active && (updateChecker = null),
    )
    api.getPendingAnnouncementImages().then((images) => active && (announcementImages = images), () => {})
    api.getSettings().then(
      (s) => active && (identity = [s.gitName.trim(), s.gitEmail.trim() && `<${s.gitEmail.trim()}>`].filter(Boolean).join(' ') || null),
      () => active && (identity = null),
    )
    return () => {
      active = false
      unlistenTasks.then((stop) => stop())
    }
  })

  // Keep config and webhook fresh when Pack settings saves in an adjacent split pane.
  let firstOverview = true
  $effect(() => {
    void overview
    if (firstOverview) {
      firstOverview = false
      return
    }
    loadPackSettings()
  })

  function resetUpdateType() {
    updateType = config?.update_checker.add_releases ? config.update_checker.update_type : 'none'
  }

  onJobEnd('publish', (phase) => {
    loadUnfinished()
    if (phase !== 'done') return
    commitMessage = ''
    announcementImages = []
    resetUpdateType()
    names = noOverrides()
    renaming = { client: false, server: false }
    loadChangelog()
    if (published) {
      api.publishedTo(published.version).then(
        (to) => {
          landed = to ?? 'unknown'
          if (to && !to.serverPackMissing && to.serverPackPage) tagModalPage = to.serverPackPage
          // We disable the Publish button once it's done, which drops focus, so we move focus to what's left for you.
          if (to?.serverPackMissing) tick().then(() => document.getElementById('server-pack-notice')?.focus())
        },
        () => (landed = 'unknown'),
      )
    }
    if (finishing && finishingServerPack) {
      api.publishedTo(finishing).then(
        (to) => {
          finishedServerPackPage = to?.serverPackPage ?? null
          if (to?.serverPackPage) tagModalPage = to.serverPackPage
        },
        () => (finishedServerPackPage = null),
      )
    }
  })

  async function previewInDiscohook() {
    previewing = true
    try {
      openUrl(await api.discohookPreview(trimmed || 'next'))
      previewError = null
    } catch (e) {
      previewError = `Couldn't open Discohook: ${errorText(e)}`
    } finally {
      previewing = false
    }
  }

  async function loadChangelog() {
    try {
      changelog = (await api.changelogPreview()).markdown
      changelogError = null
    } catch (e) {
      changelogError = `Couldn't build the changelog preview: ${errorText(e)}`
    }
  }

  $effect(() => {
    if (!hasWebhook || changelog === null) {
      announcementFitNote = null
      return
    }
    void config?.discord
    let stale = false
    api.composeDraftAnnouncement(trimmed || 'next', []).then(
      (composed) => {
        if (!stale) announcementFitNote = changelogFitNote(composed)
      },
      () => {
        if (!stale) announcementFitNote = null
      },
    )
    return () => (stale = true)
  })

  let trimmed = $derived(overview?.version?.trim() ?? '')
  let defaultMessage = $derived(`Release ${trimmed}`)
  let uncommitted = $derived(overview?.changed ?? [])
  let deferChoices = $derived(deferSuggestions(trimmed))
  let normalizedDeferTarget = $derived(normalizeVersion(deferTarget))
  let deferTargetsCurrent = $derived(
    !!trimmed &&
      !!normalizedDeferTarget &&
      (normalizedDeferTarget === normalizeVersion(trimmed) || isEarlierVersion(normalizedDeferTarget, trimmed)),
  )
  let versionCriticalCount = $derived(versionTasks.filter((t) => t.priority === 'critical').length)
  let versionHighCount = $derived(versionTasks.filter((t) => t.priority === 'high').length)
  let versionEarlierCount = $derived(versionTasks.filter((t) => isEarlierVersion(t.targetVersion, trimmed)).length)
  let versionPrioritySummary = $derived.by(() => {
    const parts: string[] = []
    if (versionCriticalCount > 0) parts.push(`${versionCriticalCount} critical`)
    if (versionHighCount > 0) parts.push(`${versionHighCount} high`)
    if (versionEarlierCount > 0) parts.push(`${versionEarlierCount} from earlier`)
    return parts.join(', ')
  })

  function loadVersionTasks(version = trimmed) {
    if (!version) {
      versionTasks = []
      return
    }
    if (tasksCache.board?.columns.length) {
      taskColumns = tasksCache.board.columns
    } else {
      api.tasksLoad().then((b) => (taskColumns = b.columns), () => {})
    }
    api.tasksForVersion(version).then(
      (list) => {
        if (version === trimmed) versionTasks = list
      },
      () => {
        if (version === trimmed) versionTasks = []
      },
    )
  }

  let seededDeferFor = ''
  $effect(() => {
    const ver = trimmed
    loadVersionTasks(ver)
    if (ver && ver !== seededDeferFor) {
      seededDeferFor = ver
      deferTarget = deferSuggestions(ver)[0] ?? ''
    }
  })

  async function restoreTaskNoticeFocus() {
    await tick()
    const target = document.getElementById('version-tasks-title') ?? document.getElementById('checks-title')
    target?.focus({ preventScroll: true })
  }

  async function deferVersionTasks(ids: string[], target: string | null) {
    if (!ids.length || deferTargetsCurrent) return
    deferringTasks = true
    taskActionError = null
    try {
      const board = await api.tasksDefer(ids, normalizeVersion(target))
      taskColumns = board.columns
      versionTasks = versionTasks.filter((t) => !ids.includes(t.id))
      onchange()
      await restoreTaskNoticeFocus()
      if (board.sync.hasRemote) void api.tasksSync(true).catch(() => {})
    } catch (e) {
      taskActionError = errorText(e)
    } finally {
      deferringTasks = false
    }
  }

  async function markVersionTaskDone(id: string) {
    deferringTasks = true
    taskActionError = null
    try {
      const doneCol = taskColumns.find((c) => c.done)?.id ?? 'done'
      const board = await api.taskUpdate(id, { status: doneCol })
      taskColumns = board.columns
      versionTasks = versionTasks.filter((t) => t.id !== id)
      onchange()
      await restoreTaskNoticeFocus()
      if (board.sync.hasRemote) void api.tasksSync(true).catch(() => {})
    } catch (e) {
      taskActionError = errorText(e)
    } finally {
      deferringTasks = false
    }
  }

  function openVersionTasks() {
    nav.tasksTarget = trimmed || null
    ontasks()
  }

  // Derive a primitive key so background overview refreshes with unchanged inputs don't re-run preflight.
  let preflightKey = $derived(
    [
      trimmed,
      overview?.unhosted.length ?? 0,
      overview?.notOnCurseforge.length ?? 0,
      overview?.notOnModrinth.length ?? 0,
      overview?.modrinthError ?? '',
      overview?.projectId ?? 0,
      overview?.modrinthProjectId ?? '',
      overview?.lockCount ?? 0,
      overview?.lastTag ?? '',
      configRevision,
      job('publish').finishedRuns,
      preflightNonce,
      // A join records the mods the test ran with, so it can clear the untested warning.
      testState.players.length,
    ].join('\0'),
  )

  $effect(() => {
    void preflightKey
    const wanted = trimmed
    let current = true
    checking = true
    const delay = skipPreflightDelay ? 0 : 300
    skipPreflightDelay = false
    const timer = setTimeout(() => {
      api.publishPreflight(wanted).then(
        (result) => {
          if (!current) return
          checkedOnce = true
          problems = result.problems
          exportWarnings = result.warnings
          untested = result.untested
          tagTaken = result.tagTaken
          defaultNames = { client: result.client, server: result.server }
          modrinthFile = result.modrinthFile
          modrinthShipped = result.modrinthShipped
          modrinthLeftOut = result.modrinthLeftOut
          curseforgeShipped = result.curseforgeShipped
          curseforgeLeftOut = result.curseforgeLeftOut
        },
        (e) => {
          if (!current) return
          checkedOnce = true
          problems = [`Couldn't run the pre-publish checks: ${errorText(e)}`]
        },
      ).finally(() => current && (checking = false))
    }, delay)
    return () => {
      current = false
      clearTimeout(timer)
    }
  })

  const nameOf = (file: OverrideFileView) => file.name ?? file.path
  let unlisted = $derived(curseforgeShipped.filter((file) => !file.allowlisted))

  function describe(file: OverrideFileView): string {
    const name = file.name ?? file.path
    if (file.author) return `${name} (${file.author}'s permission)`
    if (file.allowlisted) return `${name} (on CurseForge's list)`
    return file.license ? `${name} (${file.license})` : name
  }

  function trimmedNames(side: Side): UploadNames {
    return { displayName: names[side].displayName.trim(), fileName: names[side].fileName.trim() }
  }

  function withVersion(template: string) {
    return trimmed ? template.replaceAll('{version}', trimmed) : template
  }

  function placeholder(side: Side, field: keyof UploadNames) {
    return withVersion(defaultNames?.[side][field] ?? '')
  }

  function resolvedNames(side: Side): UploadNames {
    const fileName = withVersion(names[side].fileName.trim() || (defaultNames?.[side].fileName ?? ''))
    return {
      displayName: withVersion(names[side].displayName.trim() || (defaultNames?.[side].displayName ?? '')),
      fileName: /\.zip$/i.test(fileName) ? fileName : `${fileName}.zip`,
    }
  }

  // The backend applies the same rules in upload_names; we repeat them so the field can show what's wrong as you type.
  function fileNameError(side: Side, title: string) {
    const name = names[side].fileName.trim()
    if (/[\\/:*?"<>|]/.test(name)) return `The ${title.toLowerCase()} file name can't contain any of / \\ : * ? " < > |.`
    if (/^\.zip$/i.test(name)) return `The ${title.toLowerCase()} file name needs a name before .zip.`
    return null
  }

  let fileNameErrors = $derived(Object.fromEntries(packs.map(({ side, title }) => [side, fileNameError(side, title)])) as Record<Side, string | null>)

  let staleVersionWarnings = $derived(
    lastVersion && lastVersion !== trimmed
      ? packs.flatMap(({ side, title }) =>
          (['displayName', 'fileName'] as const)
            .filter((field) => names[side][field].includes(lastVersion))
            .map(
              (field) =>
                `The ${title.toLowerCase()} ${field === 'displayName' ? 'display name' : 'file name'} still says ${lastVersion}. Write {version} instead so it follows the version you publish.`,
            ),
        )
      : [],
  )

  // You can't take back an upload, so we block a push that would fail after it.
  let blockers = $derived(
    [...problems, ...Object.values(fileNameErrors), overview?.behind && push ? `This branch is ${overview.behind} ${overview.behind === 1 ? 'commit' : 'commits'} behind its remote, so the push would fail after the upload. Pull first, or untick the push.` : null].filter(
      (p): p is string => !!p,
    ),
  )
  let tagTaken = $state(false)
  // A released version's file that waits on you on CurseForge, which Releases can fix. We look it up after the
  // checks load, and a slow or failed lookup just leaves the note out.
  let attention = $state<{ version: string; file: PackFile; state: FileState; text: string } | null>(null)
  $effect(() => {
    const version = trimmed
    attention = null
    if (!tagTaken || !version) return
    if (version in unfinishedAttention) {
      const found = unfinishedAttention[version]
      const text = found && curseforgeProblem(found.state, version, found.file)
      if (found && text) attention = { version, file: found.file, state: found.state, text }
      return
    }
    let current = true
    api.releaseAttention(version).then(
      (found) => {
        const text = found && curseforgeProblem(found.state, version, found.file)
        if (current && found && text) attention = { version, file: found.file, state: found.state, text }
      },
      () => {},
    )
    return () => {
      current = false
    }
  })
  let untestedText = $derived.by(() => {
    if (!untested) return null
    if (untested.kind === 'never') return "You haven't joined a test server with this pack yet."
    const changes = [
      untested.mods ? `${untested.mods} ${untested.mods === 1 ? 'mod' : 'mods'}` : null,
      untested.minecraft ? 'the Minecraft version' : null,
      untested.loader ? 'the loader version' : null,
    ].filter((change): change is string => !!change)
    const listed = changes.length > 1 ? `${changes.slice(0, -1).join(', ')} and ${changes.at(-1)}` : changes[0]
    return `${listed[0].toUpperCase()}${listed.slice(1)} changed since you last joined a test server.`
  })
  let emptyNotes = $derived(changelog !== null && !changelog.trim())
  let warnings = $derived(
    [
      emptyNotes ? `No release notes and no mod changes, so the changelog on ${platforms} will be empty.` : null,
      ...staleVersionWarnings,
      ...exportWarnings,
    ].filter((w): w is string => !!w),
  )

  let rolePing = $derived(!!config?.discord.role_id.trim())
  let announces = $derived(hasWebhook && !!config?.discord.announce_on_approval)
  let serverPackMods = $derived(config?.server.bundle_mods ? 'with its mods in the zip' : "with its mods downloaded on the server's first start")
  let approvalWait = $derived(toCurseforge ? 'CurseForge approves it' : "it's on Modrinth")
  let attachedImages = $derived(announcementImages.length === 0 ? '' : announcementImages.length === 1 ? 'the image you attached' : `the ${announcementImages.length} images you attached`)

  async function publish() {
    const client = resolvedNames('client')
    const server = resolvedNames('server')
    const asType = asReleaseType(config?.curseforge.release_type ?? 'release')
    const consequences = [
      toCurseforge
        ? `Upload "${client.displayName}" (${client.fileName}) and its server pack "${server.displayName}" (${server.fileName}) to CurseForge as ${asType}${config?.curseforge.manual_release ? ', held until you release it' : ''}.`
        : null,
      toCurseforge
        ? config?.server.bundle_mods
          ? "We'll put the mods in the server pack. If it's over about 1 GB, packraven can't upload it, so you'll upload it yourself on CurseForge's website after we upload the client pack."
          : "Our run scripts will download the server pack's mods when a host first starts the server."
        : null,
      toCurseforge && curseforgeShipped.length
        ? `Include ${curseforgeShipped.length === 1 ? 'a jar' : `${curseforgeShipped.length} jars`} CurseForge doesn't host inside the client pack: ${curseforgeShipped.map(describe).join(', ')}.`
        : null,
      toCurseforge && unlisted.length
        ? `We checked CurseForge's list of allowed mods and didn't find ${unlisted.length < curseforgeShipped.length ? unlisted.map(nameOf).join(', ') : curseforgeShipped.length === 1 ? 'it' : 'any of them'}, so CurseForge will reject the pack unless you have permission for ${unlisted.length === 1 ? 'it' : 'them'}.`
        : null,
      toModrinth ? `Upload "${client.displayName}" (${withVersion(modrinthFile)}) to Modrinth as ${asType}, listed right away.` : null,
      toModrinth && modrinthShipped.length
        ? `Include ${modrinthShipped.length === 1 ? 'a file' : `${modrinthShipped.length} files`} Modrinth doesn't host inside the Modrinth pack, on your word that you may share ${modrinthShipped.length === 1 ? 'it' : 'them'}: ${modrinthShipped.map(describe).join(', ')}.`
        : null,
      `Commit ${uncommitted.length ? `your ${uncommitted.length} uncommitted ${uncommitted.length === 1 ? 'file' : 'files'} and ` : ''}the release as "${commitMessage.trim() || defaultMessage}", tag it ${releaseTag(trimmed)}${push ? ', then push' : ''}.`,
      'Archive the release notes and clear changelog.md for the next release.',
      announces ? `Post to Discord once ${approvalWait}${rolePing ? ', pinging the role' : ''}${attachedImages ? `, with ${attachedImages}` : ''}.` : null,
      checkerRepo && chosenUpdateType ? `Add it to ${repoName(checkerRepo)} on GitHub${updateChecker?.kind === 'github' && updateChecker.usesUpdateTypes ? ` as ${asUpdateType(chosenUpdateType)}` : ''} once ${approvalWait}, so players see it in game.` : null,
      checkerRepo && !chosenUpdateType ? `Leave it out of ${repoName(checkerRepo)}, so players won't be told about it in game.` : null,
      versionTasks.length
        ? `${versionTasks.length === 1 ? '1 task is' : `${versionTasks.length} tasks are`} still open for ${trimmed}${versionPrioritySummary ? ` (${versionPrioritySummary})` : ''}.`
        : null,
      emptyNotes ? `The changelog on ${platforms} will be empty.` : null,
    ].filter(Boolean)
    const confirmed = await ask(`${consequences.join('\n')}\n\nThis can't be undone.`, {
      title: `Publish ${trimmed}`,
      kind: 'warning',
      okLabel: `Publish ${trimmed}`,
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    try {
      error = null
      retriedServerPack = false
      uploadedByYou = null
      finishing = null
      finishingServerPack = false
      finishedServerPackPage = null
      tagModalPage = null
      landed = 'pending'
      published = { version: trimmed, pushed: push, clientName: client.displayName }
      await api.publish({
        version: trimmed,
        message: commitMessage.trim(),
        push,
        client: trimmedNames('client'),
        server: trimmedNames('server'),
        updateChecker: chosenUpdateType,
        announcementImages: hasWebhook ? announcementImages : [],
      })
      onchange()
    } catch (e) {
      error = errorText(e)
    }
  }

  // Recording a manual upload removes the control you used, so we move focus to what's left of that release, or to
  // the view's title once nothing is.
  async function markedUploaded(version: string) {
    await loadUnfinished()
    await tick()
    const target = document.getElementById(`unfinished-${version}`) ?? document.getElementById('publish-title')
    target?.focus()
  }

  async function markedPublishedUploaded(version: string, fileId: number | null) {
    uploadedByYou = { version, tracked: fileId !== null }
    loadUnfinished()
    const to = await api.publishedTo(version).catch(() => null)
    landed = to ?? 'unknown'
    await tick()
    const target = document.getElementById('published-notice') ?? document.getElementById('publish-title')
    target?.focus()
  }

  function closeTagModal() {
    tagModalPage = null
    tick().then(() => {
      const target = document.getElementById('published-notice') ?? document.getElementById('finished-notice') ?? document.getElementById('publish-title')
      target?.focus()
    })
  }

  async function finish(release: UnfinishedRelease) {
    const tagging = release.pending.find((step) => step.step === 'tag')
    const uploadsServerPack = !!release.serverPackMissing && !serverPackLeftToYou(release.serverPackMissing)
    const rebuild = uploadsServerPack && !!release.serverPackMissing?.rebuild
    const steps = [
      uploadsServerPack
        ? rebuild
          ? `Build the server pack again from the pack as it is now, ${serverPackMods}, and upload it to CurseForge.${config?.server.bundle_mods ? " If it's over about 1 GB, more than packraven can upload, you'll upload it yourself." : ''}`
          : 'Upload the server pack to CurseForge.'
        : null,
      release.modrinthMissing ? `Upload ${release.modrinthMissing} to Modrinth.` : null,
      tagging
        ? `Commit ${uncommitted.length ? `your ${uncommitted.length} uncommitted ${uncommitted.length === 1 ? 'file' : 'files'} and ` : ''}the release as "${tagging.message}", and tag it ${releaseTag(release.version)}.`
        : null,
      release.pending.some((step) => step.step === 'push') ? 'Push the release commit and tag.' : null,
    ].filter(Boolean)
    const mismatched = [tagging ? `its tag` : null, rebuild ? 'the rebuilt server pack' : null].filter(Boolean).join(' and ')
    const changed = release.packChanged && mismatched ? `\n\nYour mods changed since ${release.version} shipped, so ${mismatched} won't match what's already on CurseForge.` : ''
    const checked = rebuild && problems.length ? `\n\nPublish's checks found ${problems.length === 1 ? 'a problem' : `${problems.length} problems`} with the pack as it is now, and we build the server pack from it: ${problems.join(' ')}` : ''
    const confirmed = await ask(`${steps.join('\n')}${changed}${checked}`, {
      title: `Finish publishing ${release.version}`,
      kind: 'warning',
      okLabel: (release.packChanged && mismatched) || checked ? 'Finish anyway' : `Finish ${release.version}`,
      cancelLabel: 'Cancel',
    })
    if (!confirmed) return
    try {
      error = null
      published = null
      retriedServerPack = false
      finishing = release.version
      finishingServerPack = uploadsServerPack
      finishedServerPackPage = null
      tagModalPage = null
      await api.finishRelease(release.version)
      onchange()
    } catch (e) {
      finishing = null
      finishingServerPack = false
      error = `Couldn't finish ${release.version}: ${errorText(e)}`
    }
  }

  async function build(action: () => Promise<void>, what: string) {
    try {
      error = null
      await action()
    } catch (e) {
      error = `Couldn't start the ${what}: ${errorText(e)}`
    }
  }

  function reveal(path: string) {
    revealItemInDir(path).catch((e) => (error = `Couldn't open the folder: ${errorText(e)}`))
  }

  let publishJob = $derived(job('publish'))
  let publishing = $derived(publishJob.phase === 'running')
  // Screen readers can skip a status region that arrives with its text, so we keep the headline's region mounted.
  let serverPackHeadline = $derived.by(() =>
    published && (publishJob.phase === 'done' || reported) && typeof landed === 'object' && landed.serverPackMissing
      ? landed.serverPackMissing.unconfirmed
        ? `${overview?.name} ${published.version} is on ${landedOn}, but CurseForge never confirmed its server pack.`
        : `${overview?.name} ${published.version} is on ${landedOn}, but its server pack isn't.`
      : '',
  )
  let serverJob = $derived(job('server-pack'))
  let clientJob = $derived(job('client-export'))
  let modrinthJob = $derived(job('modrinth-export'))
  let builds = $derived([serverJob, clientJob, modrinthJob])
  let logLines = $derived(publishJob.lines.concat(...builds.map((b) => b.lines)).sort((a, b) => a.id - b.id))
  let showLog = $derived(publishing || builds.some((b) => b.phase === 'running') || logLines.length > 0)
  let projectUrl = $derived(overview?.projectId ? `https://www.curseforge.com/projects/${overview.projectId}` : null)
  let modrinthUrl = $derived(overview?.modrinthProjectId ? `https://modrinth.com/project/${encodeURIComponent(overview.modrinthProjectId)}` : null)
  let releaseType = $derived(
    config ? ({ release: 'Release', beta: 'Beta', alpha: 'Alpha' } as Record<string, string>)[config.curseforge.release_type] ?? config.curseforge.release_type : null,
  )
  let canPublish = $derived(!publishing && !checking && !blockers.length && !!trimmed)
</script>

<div class="publish">
  <header class="head">
    <div>
      <h2 id="publish-title" tabindex="-1">Publish</h2>
      <p class="muted">Review what you'll ship, then publish at the bottom. Publishing can't be undone.</p>
    </div>
    <div class="builds">
      <span class="muted small">Build without publishing</span>
      <span class="row-start">
        <button class:busy={serverJob.phase === 'running'} disabled={serverJob.phase === 'running'} onclick={() => build(api.buildServerPack, 'server pack build')}>
          {serverJob.phase === 'running' ? 'Building' : 'Server pack'}
        </button>
        <button class:busy={clientJob.phase === 'running'} disabled={clientJob.phase === 'running'} onclick={() => build(api.buildClientExport, 'client pack build')}>
          {clientJob.phase === 'running' ? 'Building' : 'Client pack'}
        </button>
        {#if toModrinth}
          <button class:busy={modrinthJob.phase === 'running'} disabled={modrinthJob.phase === 'running'} onclick={() => build(api.buildModrinthExport, 'Modrinth pack build')}>
            {modrinthJob.phase === 'running' ? 'Building' : 'Modrinth pack'}
          </button>
        {/if}
      </span>
      {#if builds.some((b) => b.phase === 'done' && b.message)}
        <span class="reveal">
          {#if serverJob.phase === 'done' && serverJob.message}<button class="link" onclick={() => reveal(serverJob.message!)}>Show server pack</button>{/if}
          {#if clientJob.phase === 'done' && clientJob.message}<button class="link" onclick={() => reveal(clientJob.message!)}>Show client pack</button>{/if}
          {#if modrinthJob.phase === 'done' && modrinthJob.message}<button class="link" onclick={() => reveal(modrinthJob.message!)}>Show Modrinth pack</button>{/if}
        </span>
      {/if}
    </div>
  </header>

  {#if checking && !checkedOnce}
    <p class="loading muted" role="status"><span class="spinner" aria-hidden="true"></span>Checking the pack before you publish</p>
  {/if}
  <!-- The server pack notice holds controls, so only its headline is announced. -->
  <p class="visually-hidden" role="status">{serverPackHeadline}</p>
  {#if published && (publishJob.phase === 'done' || reported)}
    {@const tagged = `packraven tagged the release commit ${releaseTag(published.version)}${published.pushed ? ' and pushed it' : " but hasn't pushed it yet"}`}
    {#if landed === 'pending'}
      <p class="muted" role="status">Confirming where {published.version} landed.</p>
    {:else if landed === 'unknown'}
      <Notice tone="warn">
        <p><strong>{overview?.name} {published.version} is published, but packraven couldn't read back where it landed.</strong> {tagged}.</p>
        <p><button onclick={onreleases}>Check it in Releases</button></p>
      </Notice>
    {:else}
      {@const modrinthFailed = toModrinth && landed.curseforge && !landed.modrinth}
      {#if landed.serverPackMissing}
        <div id="server-pack-notice" tabindex="-1">
          <Notice tone="warn" live={false}>
            <p><strong>{serverPackHeadline}</strong> {tagged}, and archived its notes to <span class="file">changelogs/{published.version}.md</span>.</p>
            <ServerPackSteps
              upload={landed.serverPackMissing}
              version={published.version}
              clientName={published.clientName}
              onretry={() => {
                retriedServerPack = true
                finishing = null
                finishingServerPack = false
                finishedServerPackPage = null
                tagModalPage = null
              }}
              onmarked={(fileId) => published && markedPublishedUploaded(published.version, fileId)}
            />
            {#if announces}<p class="muted small">packraven holds the Discord announcement until CurseForge has the server pack.</p>{/if}
          </Notice>
        </div>
      {/if}
      {#if modrinthFailed}
        {@const modrinthHeadline = `${overview?.name} ${published.version} is on CurseForge, but the Modrinth upload failed.`}
        {@const showTagStep = !landed.serverPackMissing && landed.serverPackPage && !tagModalPage && uploadedByYou?.version !== published.version}
        <div id="published-notice" tabindex="-1">
          <Notice tone="warn" live={false}>
            <p role="status">
              <strong>{modrinthHeadline}</strong>
              {landed.serverPackMissing ? 'packraven' : `${tagged}, and`} kept the Modrinth pack it built.
            </p>
            {#if landed.modrinthError}<p class="muted"><LinkedText text={landed.modrinthError} /></p>{/if}
            <p><button onclick={onreleases}>Upload it from Releases</button></p>
            {#if showTagStep}<ServerPackTagStep page={landed.serverPackPage!} />{/if}
          </Notice>
        </div>
      {:else if !landed.serverPackMissing}
        {@const okHeadline = `${overview?.name} ${published.version} is on ${landedOn}.`}
        {@const jobSummary = publishJob.message && !publishJob.message.includes('without its server pack') ? `${publishJob.message.replace(/\.$/, '')}.` : ''}
        {@const showTagStep = landed.serverPackPage && !tagModalPage && uploadedByYou?.version !== published.version}
        <div id="published-notice" tabindex="-1">
          <Notice tone="ok" live={!showTagStep}>
            <p role={showTagStep ? 'status' : undefined}><strong>{okHeadline}</strong> {tagged}.</p>
            <p class="muted">
              packraven archived its notes to <span class="file">changelogs/{published.version}.md</span> and cleared changelog.md for the next release.{jobSummary ? ` ${jobSummary}` : ''}
              {#if uploadedByYou?.version === published.version}
                {uploadedByYou.tracked
                  ? 'packraven is tracking its server pack too.'
                  : "You uploaded its server pack yourself, so you'll see it in Releases once CurseForge approves the client pack."}
              {/if}
              <button class="link" onclick={onreleases}>Follow its review in Releases</button>.
            </p>
            {#if showTagStep}<ServerPackTagStep page={landed.serverPackPage!} />{/if}
          </Notice>
        </div>
      {/if}
    {/if}
  {/if}
  {#each earlierUnfinished as release (release.version)}
    {@const name = release.displayName ?? `${overview?.name} ${release.version}`}
    {@const tag = releaseTag(release.version)}
    {@const tagging = release.pending.some((step) => step.step === 'tag')}
    {@const pushing = release.pending.some((step) => step.step === 'push')}
    {@const clientState = clientAttention(release.version)}
    {@const showServerPack = !!release.serverPackMissing && !clientState}
    {@const leftToYou = showServerPack && serverPackLeftToYou(release.serverPackMissing)}
    {@const rebuilding = showServerPack && !leftToYou && !!release.serverPackMissing?.rebuild}
    {@const canFinish = packravenCanFinish(release)}
    <!-- The notice holds controls, so it isn't a live region; its heading lets you jump between unfinished releases. -->
    <Notice tone="warn" live={false}>
      {#if clientState && !canFinish}
        <h3 class="notice-title" id="unfinished-{release.version}" tabindex="-1">{curseforgeProblem(clientState, release.version, 'client')}</h3>
        <p class="muted">You can replace the file in Releases (keeping tag <span class="file">{tag}</span>), or abort {release.version} to delete the tag and publish fresh.</p>
        <div class="notice-actions">
          <button class="danger" class:busy={aborting === release.version} aria-busy={aborting === release.version} disabled={aborting !== null || publishing} onclick={() => abortRelease(release.version, clientState)}>
            {aborting === release.version ? 'Aborting' : `Abort ${release.version} and start over`}
          </button>
          <button class="link" onclick={onreleases}>See it in Releases</button>
        </div>
      {:else}
        <h3 class="notice-title" id="unfinished-{release.version}" tabindex="-1">
          {#if canFinish}
            {name} is out, but we didn't finish publishing it
          {:else if release.serverPackMissing?.unconfirmed}
            {name} is out, but CurseForge never confirmed its server pack
          {:else}
            {name} is out, but its server pack isn't on CurseForge yet
          {/if}
        </h3>
        {#if clientState}
          <p class="muted">{curseforgeProblem(clientState, release.version, 'client')}. <button class="link" onclick={onreleases}>See it in Releases</button></p>
        {/if}
        <!-- When only you can upload the server pack and nothing else is left, we skip the list, since the steps cover it. -->
        {#if canFinish}
          <ul class="remaining" aria-label="Left to do for {release.version}">
            {#if showServerPack && release.serverPackMissing && leftToYou}
              <li><LinkedText text={leftToYouStep(release.serverPackMissing)} /></li>
            {:else if showServerPack && release.serverPackMissing}
              <li>
                Upload the server pack to CurseForge{rebuilding ? ', after building it again' : ''}.
                {#if release.serverPackMissing.error}<span class="muted"><LinkedText text={`${release.serverPackMissing.error.trim().replace(/[.!]+$/, '')}.`} /></span>{/if}
              </li>
            {/if}
            {#if release.modrinthMissing}
              <li>
                Upload <span class="file">{release.modrinthMissing}</span> to Modrinth.
                {#if release.modrinthError}<span class="muted">The last try failed: <LinkedText text={`${release.modrinthError.trim().replace(/[.!]+$/, '')}.`} /></span>{/if}
              </li>
            {/if}
            {#if tagging}<li>Commit the release and tag it <span class="file">{tag}</span>{pushing ? ', then push' : ''}.</li>{:else if pushing}<li>Push <span class="file">{tag}</span>.</li>{/if}
          </ul>
        {/if}
        {#if release.packChanged && (tagging || rebuilding)}
          <p class="muted">
            Your mods changed since {release.version} shipped. If you finish now, {[tagging ? 'the tag' : null, rebuilding ? 'the rebuilt server pack' : null].filter(Boolean).join(' and ')}
            will record the pack as it is now, not the one on CurseForge.
          </p>
        {/if}
        <!-- When you're on this version, the button at the bottom of Publish finishes it, so we don't offer a second one. -->
        {#if canFinish && release.version === trimmed}
          <p class="muted">Finish it with the button at the bottom of Publish.</p>
        {:else if canFinish}
          <p><button class="primary" class:busy={publishing && finishing === release.version} disabled={publishing} onclick={() => finish(release)}>Finish publishing {release.version}</button></p>
        {/if}
        {#if showServerPack && release.serverPackMissing && leftToYou}
          <!-- With other steps left, we give the reason in the list above, so we leave it out of the steps. -->
          <ServerPackSteps upload={release.serverPackMissing} version={release.version} clientName={name} retry={!canFinish} tagged={!tagging} onmarked={() => markedUploaded(release.version)} />
        {:else if showServerPack && release.serverPackMissing}
          <details class="manual" bind:open={manualOpen[release.version]}>
            <summary class="muted small"><Twisty open={!!manualOpen[release.version]} />Upload the server pack yourself</summary>
            <ServerPackSteps upload={release.serverPackMissing} version={release.version} clientName={name} retry={false} tagged={!tagging} onmarked={() => markedUploaded(release.version)} />
          </details>
        {/if}
        <p class="muted small">
          <button class="link danger-link" aria-busy={aborting === release.version} disabled={aborting !== null || publishing} onclick={() => abortRelease(release.version, clientState)}>
            {aborting === release.version ? 'Aborting' : `Abort ${release.version} and start over`}
          </button>
        </p>
      {/if}
    </Notice>
  {/each}
  {#if aborted}
    <div class="aborted" tabindex="-1" bind:this={abortedNotice}>
      <Notice tone={aborted.remoteTagWarning ? 'warn' : 'ok'}>
        <p>
          Aborted {aborted.version}{#if aborted.localTagDeleted}{' '}(deleted tag <span class="file">{aborted.tag}</span>{aborted.remoteTagDeleted ? ' locally and on the remote' : ''}){/if}{#if aborted.notesRestored}{' '}and restored its changelog notes{/if}. You can publish {aborted.version} fresh now.
        </p>
        {#if aborted.remoteTagWarning}<p class="muted">{aborted.remoteTagWarning}</p>{/if}
      </Notice>
    </div>
  {/if}
  {#if publishJob.phase === 'done' && finishing && publishJob.message}
    <div id="finished-notice" tabindex="-1">
      <Notice tone="ok" live={!finishedServerPackPage}>
        <p role={finishedServerPackPage ? 'status' : undefined}>{publishJob.message}.</p>
        {#if finishedServerPackPage && !tagModalPage}<ServerPackTagStep page={finishedServerPackPage} />{/if}
      </Notice>
    </div>
  {/if}
  {#each [publishJob, ...builds] as failed, index (index)}
    {#if failed.phase === 'failed' && !(index === 0 && retriedServerPack)}<Notice tone="error"><p><LinkedText text={failed.message ?? ''} /></p></Notice>{/if}
  {/each}
  {#if error}<Notice tone="error"><p><LinkedText text={error} /></p></Notice>{/if}

  <section class="step" aria-labelledby="version-title">
    <h3 id="version-title">Version</h3>
    <div class="version-row">
      <span class="version" class:taken={tagTaken}>{trimmed || 'Not set'}</span>
      {#if trimmed}
        <button class="link" aria-label="Change the version" onclick={() => (nav.editVersion = true)}>Change</button>
      {:else}
        <button class="link" onclick={onchanges}>Set up Better Compatibility Checker in Changes</button>
      {/if}
    </div>
    <p class="muted small">
      {#if lastTag}
        The last release is <span class="file">{lastTag}</span>.
      {:else}
        This is the first release.
      {/if}
    </p>
  </section>

  <section class="step" aria-labelledby="checks-title" aria-busy={checking}>
    <div class="checks-head">
      <h3 id="checks-title">Checks</h3>
      {#if checking}<span class="loading muted small" role="status"><span class="spinner" aria-hidden="true"></span>Checking</span>{/if}
    </div>
    <!-- We keep the last results in view while a recheck runs, dimmed so they don't read as current. -->
    <ul class="checks" id="publish-checks" class:stale={checking && checkedOnce}>
      {#each blockers as problem (problem)}
        <li class="bad">
          <svg viewBox="0 0 16 16" role="img" aria-label="Blocks publishing"><path d="M4 4l8 8M12 4l-8 8" /></svg>
          <span><LinkedText text={problem} /></span>
        </li>
      {/each}
      {#if tagTaken && trimmed && !earlierUnfinished.some((r) => r.version === trimmed && clientAttention(r.version))}
        <li class="warn">
          <svg viewBox="0 0 16 16" role="img" aria-label="Warning"><path d="M8 3v6M8 12v1" /></svg>
          <span>
            {#if attention && attention.version === trimmed}
              {attention.text}. <button class="link" onclick={onreleases}>See it in Releases</button>, or{' '}
            {:else}
              Need to republish {trimmed}?{' '}
            {/if}
            <button class="link danger-link" aria-busy={aborting === trimmed} disabled={aborting !== null || publishing} onclick={() => abortRelease(trimmed, attention?.version === trimmed && attention.file === 'client' ? attention.state : null)}>
              {aborting === trimmed ? 'Aborting' : `Abort ${trimmed} and start over`}
            </button>.
          </span>
        </li>
      {/if}
      {#each warnings as warning (warning)}
        <li class="warn">
          <svg viewBox="0 0 16 16" role="img" aria-label="Warning"><path d="M8 3v6M8 12v1" /></svg>
          {warning}
        </li>
      {/each}
      {#if checkerProblem}
        <li class="warn">
          <svg viewBox="0 0 16 16" role="img" aria-label="Warning"><path d="M8 3v6M8 12v1" /></svg>
          <span>packraven won't be able to add {trimmed || 'this release'} to {checkerRepo ? repoName(checkerRepo) : 'the update checker'}. {checkerProblem} <button class="link" onclick={() => { appSettingsView.tab = 'accounts'; nav.anchor = 'github-access-title'; onappsettings() }}>Open App settings</button></span>
        </li>
      {/if}
      {#if untestedText}
        <li class="warn">
          <svg viewBox="0 0 16 16" role="img" aria-label="Warning"><path d="M8 3v6M8 12v1" /></svg>
          <span>{untestedText} <button class="link" onclick={onrun}>Run a Quick test</button> before you publish.</span>
        </li>
      {/if}
      {#if checkedOnce && !blockers.length && !warnings.length && !checkerProblem}
        <li class={versionCriticalCount > 0 ? 'warn' : 'ok'}>
          {#if versionCriticalCount > 0}
            <svg viewBox="0 0 16 16" role="img" aria-label="Warning"><path d="M8 3v6M8 12v1" /></svg>
            Ready to publish ({versionCriticalCount} critical {versionCriticalCount === 1 ? 'task' : 'tasks'} still open for {trimmed})
          {:else}
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" /></svg>
            Ready to publish
          {/if}
        </li>
      {/if}
    </ul>
    {#if versionTasks.length}
      {@const nextLabel = normalizedDeferTarget ?? 'Later'}
      {@const visibleTasks = versionTasksExpanded ? versionTasks : versionTasks.slice(0, 4)}
      {@const hiddenTasks = versionTasks.length - visibleTasks.length}
      <Notice tone="warn" live={false}>
        <div class="version-tasks">
          <div class="version-tasks-head">
            <h4 class="notice-title" id="version-tasks-title" tabindex="-1">
              {versionTasks.length === 1 ? '1 task is' : `${versionTasks.length} tasks are`} still open for {trimmed}{#if versionPrioritySummary}{' '}({versionPrioritySummary}){/if}
            </h4>
            <button type="button" class="link" onclick={openVersionTasks}>Open Tasks</button>
          </div>
          <ul class="version-task-list" aria-label="Open tasks for {trimmed}">
            {#each visibleTasks as task (task.id)}
              {@const pri = priorityMeta(task.priority)}
              <li>
                <span class="vt-main">
                  {#if pri.tone !== 'none'}<span class="chip {pri.tone}">{pri.label}</span>{/if}
                  <span class="vt-title">{task.title}</span>
                  {#if task.targetVersion && isEarlierVersion(task.targetVersion, trimmed)}
                    <span class="chip mono" title={`Carried over from ${task.targetVersion}`}>{task.targetVersion}</span>
                  {/if}
                  {#each task.tags.slice(0, 2) as tag (tag)}
                    <span class="chip tag">{tag}</span>
                  {/each}
                  <span class="muted small">{columnTitle(taskColumns, task.status)}</span>
                </span>
                <span class="vt-actions">
                  <button type="button" class="ghost" disabled={deferringTasks} onclick={() => markVersionTaskDone(task.id)}>
                    Mark done<span class="visually-hidden"> {task.title}</span>
                  </button>
                  <button type="button" class="ghost" disabled={deferringTasks || deferTargetsCurrent} onclick={() => deferVersionTasks([task.id], deferTarget)}>
                    Defer to {nextLabel}<span class="visually-hidden"> {task.title}</span>
                  </button>
                </span>
              </li>
            {/each}
          </ul>
          {#if hiddenTasks > 0 || (versionTasksExpanded && versionTasks.length > 4)}
            <div>
              <button type="button" class="link small" aria-expanded={versionTasksExpanded} onclick={() => (versionTasksExpanded = !versionTasksExpanded)}>
                {versionTasksExpanded ? 'Show fewer' : `Show ${hiddenTasks} more`}
              </button>
            </div>
          {/if}
          <div class="defer-bar">
            <label class="defer-field">
              <span>Defer target</span>
              <input
                bind:value={deferTarget}
                list="publish-defer-versions"
                placeholder="Later (unversioned)"
                disabled={deferringTasks}
              />
            </label>
            <datalist id="publish-defer-versions">
              {#each deferChoices as choice (choice)}
                <option value={choice}></option>
              {/each}
            </datalist>
            <div class="defer-quick" role="group" aria-label="Suggested defer targets">
              {#each deferChoices as choice (choice)}
                <button
                  type="button"
                  class="defer-pill"
                  aria-pressed={normalizedDeferTarget === choice}
                  disabled={deferringTasks}
                  onclick={() => (deferTarget = choice)}
                >
                  {choice}
                </button>
              {/each}
              <button
                type="button"
                class="defer-pill"
                aria-pressed={!normalizedDeferTarget}
                disabled={deferringTasks}
                onclick={() => (deferTarget = '')}
              >
                Later
              </button>
            </div>
            <button
              type="button"
              disabled={deferringTasks || deferTargetsCurrent}
              onclick={() => deferVersionTasks(versionTasks.map((t) => t.id), deferTarget)}
            >
              Defer {versionTasks.length === 1 ? 'task' : `all ${versionTasks.length}`} to {nextLabel}
            </button>
          </div>
          {#if deferTargetsCurrent}
            <p class="muted small">Pick a version other than {trimmed}, or choose Later.</p>
          {/if}
          {#if taskActionError}<p class="failed small" role="alert">{taskActionError}</p>{/if}
        </div>
      </Notice>
    {/if}
    {#if overview?.modrinthError}
      <Notice tone="warn">
        <p>
          Couldn't check which files Modrinth hosts, so you can't publish to Modrinth until packraven can. <LinkedText text={overview.modrinthError} />
        </p>
        <p><button class:busy={retrying} disabled={retrying} onclick={retryModrinth}>{retrying ? 'Checking' : 'Check again'}</button></p>
      </Notice>
    {/if}
    {#if overview}
      {@const dual = overview.projectId > 0 && !!overview.modrinthProjectId}
      <OverrideDecisions platform="curseforge" candidates={overview.notOnCurseforge} {dual} checking={lookingUp} {onchange} onsettings={() => settingsAt('curseforge-choices-title')} />
      <OverrideDecisions platform="modrinth" candidates={overview.notOnModrinth} {dual} checking={lookingUp} {onchange} onsettings={() => settingsAt('modrinth-choices-title')} />
    {/if}
    {#if overview?.devJars.length}
      <Notice tone="warn">
        <p>Local dev builds are in the mods folder and won't be part of the release: <span class="file">{overview.devJars.join(', ')}</span></p>
      </Notice>
    {/if}
  </section>

  <section class="step" aria-labelledby="ships-title">
    <h3 id="ships-title">What we'll ship</h3>
    <dl class="ships">
      {#each shownPacks as { side, title } (side)}
        {@const resolved = resolvedNames(side)}
        {@const typed = trimmedNames(side)}
        {@const fileError = fileNameErrors[side]}
        {@const open = renaming[side] || !!fileError}
        <div>
          <dt>{title}</dt>
          <dd class="pack-names">
            <button type="button" class="summary" aria-expanded={open} aria-controls="{side}-rename" onclick={() => (renaming[side] = !open)}>
              <span class="resolved">
                {#if defaultNames}
                  <span>{resolved.displayName}</span>
                  <span class="file muted">{resolved.fileName}</span>
                {:else}
                  <span class="muted">Checking</span>
                {/if}
              </span>
              <span class="rename"><Twisty {open} />Rename<span class="visually-hidden"> the {title.toLowerCase()}</span></span>
            </button>
            {#if side === 'server'}
              <span class="small">
                {config?.server.bundle_mods ? 'Server mods are bundled in the zip.' : "Mods are downloaded on the server's first start."}
                <button type="button" class="link" onclick={() => ((serverView.tab = 'startup'), onserver())}>Change<span class="visually-hidden"> how the server pack gets its mods</span></button>
              </span>
              <span class="muted small">
                We upload it as an additional file of the client pack; it's not currently possible to tag it as a server pack automatically, so you'll tag it on CurseForge afterwards.
              </span>
            {/if}
            {#if open}
              <div class="names" id="{side}-rename">
                <label for="{side}-display-name"><span class="visually-hidden">{title} </span>Display name</label>
                <input
                  id="{side}-display-name"
                  bind:value={names[side].displayName}
                  placeholder={placeholder(side, 'displayName')}
                  aria-describedby="{side}-display-name-note {side}-names-hint"
                />
                {#if typed.displayName}
                  <span class="field-note muted small" id="{side}-display-name-note">
                    {#if trimmed && resolved.displayName !== typed.displayName}Shows on CurseForge as {resolved.displayName}.{/if}
                    <button type="button" class="link" onclick={() => (names[side].displayName = '')}>Use the default</button>
                  </span>
                {/if}
                <label for="{side}-file-name"><span class="visually-hidden">{title} </span>File name</label>
                <input
                  id="{side}-file-name"
                  class="mono"
                  bind:value={names[side].fileName}
                  placeholder={placeholder(side, 'fileName')}
                  spellcheck="false"
                  aria-invalid={!!fileError}
                  aria-describedby="{side}-file-name-note {side}-names-hint"
                />
                {#if fileError}
                  <span class="field-note failed small" id="{side}-file-name-note">{fileError}</span>
                {:else if typed.fileName}
                  <span class="field-note muted small" id="{side}-file-name-note">
                    {#if trimmed && resolved.fileName !== typed.fileName}Uploads as <span class="file">{resolved.fileName}</span>.{/if}
                    <button type="button" class="link" onclick={() => (names[side].fileName = '')}>Use the default</button>
                  </span>
                {/if}
                <span class="note muted small" id="{side}-names-hint">
                  Leave a field empty to use the default shown. <span class="file">{'{version}'}</span> becomes the version you publish, and we add .zip to file names that
                  don't end in it.
                </span>
              </div>
            {/if}
          </dd>
        </div>
      {/each}
      {#if toCurseforge && (curseforgeShipped.length || curseforgeLeftOut.length)}
        <div>
          <dt>Jars CurseForge doesn't host</dt>
          <dd class="pack-names">
            {#if curseforgeShipped.length}
              {@const one = curseforgeShipped.length === 1}
              {@render fileGroup(
                'curseforge-included',
                one ? "We'll include the jar itself in the client pack" : "We'll include the jars themselves in the client pack",
                curseforgeShipped,
                describe,
                unlisted.length
                  ? `We checked CurseForge's list of allowed mods and didn't find ${one ? 'this one' : unlisted.length === curseforgeShipped.length ? 'these' : `${unlisted.length} of these`}, so CurseForge will reject the pack unless you have permission for ${unlisted.length === 1 ? 'it' : 'them'}.`
                  : null,
              )}
            {/if}
            {#if curseforgeLeftOut.length}
              {@render fileGroup('curseforge-left-out', `Left out of the CurseForge pack${toModrinth ? ', but still in the Modrinth pack' : ''}`, curseforgeLeftOut, nameOf)}
            {/if}
            <button class="link small" onclick={() => settingsAt('curseforge-choices-title', 'publishing')}>Change in Pack settings</button>
          </dd>
        </div>
      {/if}
      {#if toModrinth}
        <div>
          <dt>Modrinth pack</dt>
          <dd class="pack-names">
            <span class="resolved">
              {#if defaultNames}
                <span>{resolvedNames('client').displayName}</span>
                <span class="file muted">{withVersion(modrinthFile)}</span>
              {:else}
                <span class="muted">Checking</span>
              {/if}
            </span>
            <span class="muted small">
              One shared file for clients and servers.
            </span>
            <!-- Without the "We'll include" summary above it, a lone reason has to say the files are included. -->
            {#snippet modrinthIncludes(alone: boolean)}
              {#each shippedByAuthor as group (group.author)}
                {@render fileGroup(`modrinth-author-${group.author}`, `${alone ? 'Included, on' : 'On'} ${group.author}'s permission`, group.files, nameOf)}
              {/each}
              {#if shippedOpenLicense.length}
                {@render fileGroup('modrinth-open-license', alone ? 'Included, under an open license' : 'Under an open license', shippedOpenLicense, describe)}
              {/if}
              {#if shippedOnYourWord.length}
                {@render fileGroup('modrinth-word', alone ? 'Included, on your word that you may share' : 'On your word that you may share', shippedOnYourWord, describe)}
              {/if}
            {/snippet}
            <!-- Several reasons fold under one line; a single reason is its own group. -->
            {#if shippedByAuthor.length + (shippedOpenLicense.length ? 1 : 0) + (shippedOnYourWord.length ? 1 : 0) > 1}
              <details class="file-group" bind:open={groupsOpen['modrinth-included']}>
                <summary class="muted small">
                  <Twisty open={!!groupsOpen['modrinth-included']} />We'll include files Modrinth doesn't host ({modrinthShipped.length} files)
                </summary>
                <div class="group-body">{@render modrinthIncludes(false)}</div>
              </details>
            {:else if modrinthShipped.length}
              {@render modrinthIncludes(true)}
            {/if}
            {#if modrinthLeftOut.length}
              {@render fileGroup('modrinth-left-out', 'Left out, but still in the CurseForge pack', modrinthLeftOut, nameOf)}
            {/if}
            {#if modrinthShipped.length || modrinthLeftOut.length}<button class="link small" onclick={() => settingsAt('modrinth-choices-title', 'publishing')}>Change in Pack settings</button>{/if}
          </dd>
        </div>
      {/if}
      <div>
        <dt>Release type</dt>
        <dd>
          {releaseType ?? 'Unknown'}{config?.curseforge.manual_release ? ', held until you release it' : ''}
          <button class="link" onclick={() => settingsAt('publishing-title', 'publishing')}>Change</button>
        </dd>
      </div>
      <div>
        <dt>{toCurseforge && toModrinth ? 'Projects' : 'Project'}</dt>
        <dd class="projects">
          {#if projectUrl}<span>CurseForge <a href={projectUrl} onclick={(e) => { e.preventDefault(); openUrl(projectUrl!) }}>{overview?.projectId}</a></span>{/if}
          {#if modrinthUrl}<span>Modrinth <a href={modrinthUrl} onclick={(e) => { e.preventDefault(); openUrl(modrinthUrl!) }}>{overview?.modrinthProjectId}</a></span>{/if}
          {#if !projectUrl && !modrinthUrl}Not set{/if}
        </dd>
      </div>
      <div>
        <dt>Git</dt>
        <dd>{#if trimmed}Commit and tag <span class="file">{releaseTag(trimmed)}</span>{push ? ', then push' : ''}{:else}<span class="muted">Set a version first</span>{/if}</dd>
      </div>
      <div>
        <dt>Notes</dt>
        <dd>
          {#if trimmed}We'll archive them to <span class="file">changelogs/{trimmed}.md</span>, then clear changelog.md{:else}<span class="muted">Set a version first</span>{/if}
        </dd>
      </div>
    </dl>
  </section>

  <section class="step" aria-labelledby="commit-title">
    <h3 id="commit-title">Release commit</h3>
    <label class="commit-field">
      <span class="muted small">Commit message</span>
      <input bind:value={commitMessage} placeholder={defaultMessage} aria-describedby="commit-hint" />
    </label>
    <p class="muted small" id="commit-hint">
      Leave it empty to use "{defaultMessage}". We'll commit any remaining changes along with the new version
      and archived notes. The commit author will be {identity ?? 'the name and email in your git config'}.
      <button class="link" onclick={() => { appSettingsView.tab = 'general'; nav.anchor = 'commits-title'; onappsettings() }}>Change in App settings</button>
    </p>
    {#if uncommitted.length}
      <details>
        <summary>{uncommitted.length === 1 ? '1 uncommitted file' : `${uncommitted.length} uncommitted files`} will go into the release commit</summary>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <ul class="uncommitted" tabindex="0" aria-label="Uncommitted files">
          {#each uncommitted as path (path)}<li class="file">{path}</li>{/each}
        </ul>
      </details>
    {/if}
  </section>

  <section class="step" aria-labelledby="changelog-title">
    <div class="row">
      <h3 id="changelog-title">Changelog on {platforms}</h3>
      <span class="row-start">
        <button class="ghost" onclick={onchanges}>Edit notes in Changes</button>
        <button class="ghost" onclick={loadChangelog}>Refresh</button>
      </span>
    </div>
    {#if changelogError}
      <Notice tone="error"><p>{changelogError}</p></Notice>
    {:else if changelog === null}
      <p class="muted">Building the preview.</p>
    {:else if !changelog.trim()}
      <div class="empty-changelog">
        <p>No release notes and no mod changes yet, so the changelog would be empty.</p>
        <p><button onclick={onchanges}>Write notes in Changes</button></p>
      </div>
    {:else}
      <RenderedChangelog markdown={changelog} label="Changelog preview" />
    {/if}
  </section>

  <section class="step" aria-labelledby="discord-title">
    <h3 id="discord-title">Discord</h3>
    <p class="muted">
      {#if !hasWebhook}
        No webhook set, so packraven won't announce this release.
      {:else if announces}
        packraven posts to Discord once {toCurseforge ? `CurseForge approves ${trimmed || 'the release'}` : `${trimmed || 'the release'} is on Modrinth`}{rolePing ? ', and pings the role' : ''}.
      {:else}
        Automatic announcements are off. You can announce it from Releases.
      {/if}
      <button class="link" onclick={() => settingsAt('discord-title', 'discord')}>{hasWebhook ? 'Change Discord settings' : 'Set up a webhook'}</button>
    </p>
    {#if announcementFitNote}<p class="muted" role="status">{announcementFitNote}</p>{/if}
    {#if hasWebhook}
      <AnnouncementImages images={announcementImages} onchange={async (images) => { announcementImages = await api.setPendingAnnouncementImages(images) }} />
    {/if}
    <div class="discord-preview">
      <button type="button" class="ghost disclosure" aria-expanded={discordPreviewOpen} aria-controls="discord-preview" onclick={() => (discordPreviewOpen = !discordPreviewOpen)}>
        <Twisty open={discordPreviewOpen} />Preview the Discord post
      </button>
      <div id="discord-preview">
        {#if discordPreviewOpen}
          <AnnouncementPreview
            compose={() => api.composeDraftAnnouncement(trimmed || 'next', announcementImages)}
            inputs={[trimmed, announcementImages, config?.discord, changelog]}
            label="Preview of the Discord post for {trimmed || 'this release'}"
          />
        {/if}
      </div>
    </div>
    <div class="row-start">
      <button type="button" class="ghost" onclick={() => settingsAt('discord-footer', 'discord')}>{(config?.discord.header.trim() || config?.discord.footer.trim()) ? 'Edit header & footer' : 'Add a footer'}</button>
      <button type="button" class="link small" class:busy={previewing} disabled={previewing} onclick={previewInDiscohook}>{previewing ? 'Opening' : 'Open in Discohook'}</button>
      {#if announcementImages.length}<span class="muted small">Discohook can't take the images, so the preview leaves them out.</span>{/if}
    </div>
    {#if previewError}<p class="failed">{previewError}</p>{/if}
  </section>

  {#if updateChecker}
    <section class="step" aria-labelledby="update-checker-title">
      <h3 id="update-checker-title">{updateChecker.modName}</h3>
      {#if updateChecker.kind === 'github'}
        {@const repo = updateChecker.repo}
        <label class="update-type">
          <span class="muted small">{updateChecker.usesUpdateTypes ? 'Update type' : 'In-game changelog'} for {trimmed || 'this release'}</span>
          <select bind:value={updateType} aria-describedby="update-checker-hint">
            {#if updateChecker.usesUpdateTypes}
              {#each UPDATE_TYPES as { type, label } (type)}<option value={type}>{label} update</option>{/each}
            {:else}
              <option value={config?.update_checker.update_type ?? 'minor_breaking'}>Add it</option>
            {/if}
            <option value="none">Don't add it</option>
          </select>
        </label>
        <div class="muted small" id="update-checker-hint">
          {#if chosenUpdateType}
            <p>{updateChecker.usesUpdateTypes ? updateTypeEffect(chosenUpdateType, updateChecker.forceCompatible) : 'Modpack Changelogs shows players your release notes the next time they start the game.'}</p>
            <p>We'll only add it to {repoName(repo)} once {approvalWait}.</p>
          {:else}
            <p>packraven leaves it out of {repoName(repo)}, so players won't be told about it in game. You can still add it from Releases.</p>
          {/if}
          <p><button class="link" onclick={() => settingsAt('update-checker-title')}>Change the default in Pack settings</button></p>
        </div>
      {:else}
        {@const configPath = updateChecker.configPath}
        <p class="muted">{updateChecker.reason} Until then, add this release to its repository yourself.</p>
        <p><button class="link" onclick={() => showInFiles(configPath)}>Open the config in Files</button></p>
      {/if}
    </section>
  {/if}

  {#if showLog}
    <section class="step log-block" aria-labelledby="log-title">
      <h3 id="log-title">Build log</h3>
      <JobLog lines={logLines} label="Build and publish log" />
    </section>
  {/if}

  <div class="go">
    {#if resumable}
      {@const release = resumable}
      <button class="primary" class:busy={publishing} disabled={publishing} onclick={() => finish(release)}>
        {publishing ? 'Finishing' : `Finish publishing ${trimmed}`}
      </button>
    {:else if waitingOnYou}
      {@const version = waitingOnYou.version}
      <p class="check">{version} is out, but you still need to upload its server pack.</p>
      <button class="primary" onclick={() => focusServerPackSteps(version)}>Go to the server pack steps</button>
    {:else}
      <label class="check"><input type="checkbox" bind:checked={push} /> Push the release commit and tag</label>
      <button class="primary" class:busy={publishing} disabled={!canPublish} aria-describedby="publish-checks" onclick={publish}>
        {publishing ? 'Publishing' : `Publish ${trimmed || 'release'}`}
      </button>
    {/if}
  </div>
  <ServerPackTagDialog page={tagModalPage} onclose={closeTagModal} />
</div>

<!-- A group of more than one file collapses to a line with its count, so a long list doesn't push the
     rest of What we'll ship out of view. -->
{#snippet fileGroup(id: string, label: string, files: OverrideFileView[], describeFile: (file: OverrideFileView) => string, note: string | null = null)}
  {#if files.length === 1}
    <span class="muted small">{label}: <span class="file">{describeFile(files[0])}</span>{note ? `. ${note}` : ''}</span>
  {:else}
    <details class="file-group" bind:open={groupsOpen[id]}>
      <summary class="muted small"><Twisty open={!!groupsOpen[id]} />{label} ({files.length} files)</summary>
      <div class="group-body">
        {#if note}<span class="muted small">{note}</span>{/if}
        <ul class="small">
          {#each files as file (file.path)}<li>{describeFile(file)}</li>{/each}
        </ul>
      </div>
    </details>
  {/if}
{/snippet}

<style>
  .file-group {
    display: grid;
    justify-items: end;
  }

  .file-group summary {
    display: flex;
    align-items: center;
    gap: 4px;
    list-style: none;
    cursor: pointer;
  }

  .file-group summary::-webkit-details-marker {
    display: none;
  }

  .file-group summary:hover {
    color: var(--text);
  }

  .group-body {
    display: grid;
    justify-items: end;
    gap: 4px;
    margin-top: 4px;
  }

  .group-body ul {
    margin: 0;
    padding: 0;
    list-style: none;
    text-align: right;
  }

  /* Wide enough for a file decision's text and its buttons to share a row. Prose keeps its own measure. */
  .publish {
    display: grid;
    gap: 28px;
    max-width: 1240px;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: end;
    gap: 16px 24px;
  }

  .head p {
    margin-top: 4px;
  }

  .builds {
    display: grid;
    justify-items: end;
    gap: 6px;
    margin-left: auto;
  }

  .small {
    font-size: var(--step--1);
  }

  .step {
    display: grid;
    gap: 12px;
    align-content: start;
  }

  .version-row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 10px 16px;
  }

  .version {
    font-family: var(--font-log);
    font-size: var(--step-1);
  }

  .version.taken {
    color: var(--fail);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .step {
    --preview-max-height: 60vh;
  }

  .commit-field,
  .update-type {
    display: grid;
    gap: 4px;
    max-width: 480px;
  }

  #update-checker-hint {
    display: grid;
    gap: 4px;
    max-width: 60ch;
  }

  #commit-hint {
    max-width: 52ch;
  }

  summary {
    cursor: pointer;
  }

  .uncommitted li {
    overflow-wrap: anywhere;
  }

  .uncommitted {
    display: grid;
    gap: 2px;
    max-height: 200px;
    overflow: auto;
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--step--1);
  }

  .empty-changelog {
    display: grid;
    gap: 12px;
    padding: 18px 22px;
    color: var(--muted);
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
  }

  .ships {
    display: grid;
    margin: 0;
    border-top: 1px solid var(--line);
  }

  .ships > div {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: 4px 16px;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
  }

  .ships dt {
    color: var(--muted);
    font-size: var(--step--1);
  }

  .ships dd {
    margin: 0;
    text-align: right;
  }

  .ships .projects {
    display: grid;
    justify-items: end;
    gap: 2px;
  }

  /* A fixed basis keeps both rows' columns aligned once they wrap below their labels. */
  .ships .names {
    flex: 0 1 480px;
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: center;
    gap: 6px 10px;
    text-align: left;
  }

  .ships .pack-names {
    flex: 0 1 480px;
    display: grid;
    justify-items: end;
    gap: 4px;
  }

  /* The negative margin lines the names up with the other rows while the hover area extends past them. */
  .pack-names .summary {
    display: flex;
    flex-wrap: wrap;
    justify-content: end;
    align-items: baseline;
    gap: 4px 12px;
    margin: -4px -8px;
    padding: 4px 8px;
    font-weight: 400;
    text-align: right;
    background: transparent;
    border-color: transparent;
  }

  .pack-names .summary:hover {
    background: var(--control);
  }

  .pack-names .summary:hover .rename {
    color: var(--forest-hi);
  }

  .pack-names .resolved {
    display: grid;
    justify-items: end;
    gap: 2px;
  }

  .pack-names .rename {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--forest);
    font-size: var(--step--1);
    text-decoration: underline;
    text-underline-offset: 0.18em;
  }

  .pack-names .names {
    justify-self: stretch;
    margin-top: 6px;
  }

  .names label {
    justify-self: end;
  }

  .names .mono {
    font-family: var(--font-log);
  }

  .names input[aria-invalid='true'] {
    border-color: var(--fail-border);
  }

  .names .field-note {
    grid-column: 2;
  }

  .names .field-note .link {
    margin-left: 0;
  }

  .names .note {
    grid-column: 1 / -1;
  }

  .ships .link {
    margin-left: 8px;
    font-size: var(--step--1);
  }

  .loading {
    display: flex;
    align-items: center;
    margin: 0;
  }

  .checks-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }

  .checks.stale {
    opacity: 0.6;
  }

  .checks {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .checks li {
    display: grid;
    grid-template-columns: 16px 1fr;
    gap: 10px;
    align-items: start;
  }

  .checks svg {
    width: 16px;
    height: 16px;
    margin-top: 3px;
    fill: none;
    stroke-width: 2.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .checks .bad svg {
    stroke: var(--fail-icon);
  }

  .checks .warn svg {
    stroke: var(--warn-icon);
  }

  .checks .ok svg {
    stroke: var(--forest);
  }

  .log-block {
    grid-template-rows: auto minmax(240px, 40vh);
  }

  .row-start {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .discord-preview {
    display: grid;
    gap: 6px;
  }

  .discord-preview > .disclosure {
    justify-self: start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-left: -8px;
    color: var(--forest);
  }

  .reveal {
    display: flex;
    gap: 16px;
    font-size: var(--step--1);
  }

  /* We keep the button in reach while you read the review above it. */
  .go {
    position: sticky;
    bottom: -28px;
    display: flex;
    flex-wrap: wrap;
    justify-content: end;
    align-items: center;
    gap: 12px 20px;
    margin-bottom: -28px;
    padding: 16px 0 28px;
    background: var(--paper);
    border-top: 1px solid var(--line-strong);
  }

  .go .primary {
    padding: 10px 22px;
    font-size: var(--step-1);
  }

  .go .check {
    color: var(--muted);
    font-size: var(--step--1);
  }
  /* An unfinished release's notice: what's left as a short list, then one way to finish it. */
  .notice-title {
    font-size: var(--step-0);
    font-weight: 700;
  }

  .notice-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
  }

  .danger-link {
    color: var(--fail);
  }

  .danger-link:hover:not(:disabled) {
    color: var(--fail);
  }

  .aborted:focus {
    outline: none;
  }

  .remaining {
    display: grid;
    gap: 6px;
    margin: 0;
    padding-left: 20px;
    max-width: 72ch;
  }

  .remaining .muted {
    display: block;
    font-size: var(--step--1);
  }

  .manual summary {
    display: flex;
    align-items: center;
    gap: 4px;
    width: fit-content;
    list-style: none;
    cursor: pointer;
  }

  .manual summary::-webkit-details-marker {
    display: none;
  }

  .manual summary:hover {
    color: var(--text);
  }

  .manual[open] summary {
    margin-bottom: 8px;
  }

  #published-notice,
  #server-pack-notice,
  #finished-notice {
    border-radius: var(--radius-panel);
  }

  .version-tasks {
    display: grid;
    gap: 10px;
  }

  .version-tasks-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .version-tasks-head h4 {
    margin: 0;
  }

  .version-tasks ul.version-task-list {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: none;
    overflow: visible;
    display: grid;
    gap: 6px;
  }

  .version-task-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 6px 8px;
    border-radius: var(--radius-control);
    background: color-mix(in srgb, var(--paper) 65%, transparent);
    border: 1px solid color-mix(in srgb, var(--warn-border) 55%, transparent);
  }

  .vt-main {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1 1 260px;
    flex-wrap: wrap;
  }

  .vt-title {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .vt-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .defer-bar {
    display: flex;
    align-items: center;
    gap: 8px 10px;
    flex-wrap: wrap;
    padding-top: 4px;
  }

  .defer-field {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: var(--step--1);
  }

  .defer-field input {
    width: 150px;
    padding: 5px 8px;
    font-size: var(--step--1);
  }

  .defer-quick {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .defer-pill {
    padding: 4px 10px;
    font-size: var(--step--2);
    font-weight: 600;
    border-radius: 999px;
    color: var(--muted);
    background: transparent;
    border: 1px solid var(--line-strong);
  }

  .defer-pill:hover:not(:disabled) {
    color: var(--text);
    background: var(--surface);
  }

  .defer-pill[aria-pressed='true'] {
    color: var(--ochre-ink);
    background: var(--here);
    border-color: var(--here-border);
  }
</style>
