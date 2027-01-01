<script lang="ts">
  import { hostsOf, notOnHostsSummary } from '../lib/modsync'
  import Notice from '../components/Notice.svelte'
  import { onMount, untrack } from 'svelte'
  import { listen } from '@tauri-apps/api/event'
  import { open } from '@tauri-apps/plugin-dialog'
  import { api, errorText, type Overview, type PackConfig } from '../lib/api'
  import { changedParts } from '../lib/fileNames'
  import { changesCache } from '../lib/changesCache.svelte'
  import { gitCache } from '../lib/gitCache.svelte'
  import { shortcut } from '../lib/platform'
  import { appSettingsView, nav, packSettingsView } from '../lib/nav.svelte'
  import AnnouncementPreview from '../components/AnnouncementPreview.svelte'
  import RenderedChangelog from '../components/RenderedChangelog.svelte'
  import LinkedText from '../components/LinkedText.svelte'
  import { job, onJobEnd } from '../lib/jobs.svelte'
  import { paneFocus } from '../lib/panes.svelte'

  let { pack, overview, onchange }: { pack: string | null; overview: Overview | null; onchange: () => void } = $props()

  untrack(() => {
    if (changesCache.pack === pack) return
    changesCache.pack = pack
    changesCache.notes = ''
    changesCache.savedNotes = ''
    changesCache.diff = null
    changesCache.modChanges = ''
    changesCache.keys = null
  })

  let notes = $state(changesCache.notes)
  let savedNotes = $state(changesCache.savedNotes)
  let diff = $derived(changesCache.diff)
  let diffError: string | null = $state(null)
  let loadingDiff = $state(false)
  let notesError: string | null = $state(null)
  let keys = $derived(changesCache.keys)

  $effect(() => {
    if (changesCache.pack === pack) changesCache.notes = notes
  })

  let config = $state<PackConfig | null>(null)
  let hasWebhook = $state<boolean | null>(null)
  let announcementImages = $state<string[]>([])
  let condenseError = $state<string | null>(null)

  function loadDiscordSettings() {
    api.getPackConfig().then((fresh) => (config = fresh), () => (config = null))
    api.getWebhook().then((webhook) => (hasWebhook = !!webhook), () => (hasWebhook = false))
    api.getPendingAnnouncementImages().then((images) => (announcementImages = images), () => (announcementImages = []))
  }

  async function saveCondense(event: Event) {
    const condense = (event.currentTarget as HTMLInputElement).checked
    if (!pack || !config) return
    condenseError = null
    config.discord.condense_mod_updates = condense
    try {
      await api.setCondenseModUpdates(pack, condense)
    } catch (error) {
      if (config) config.discord.condense_mod_updates = !condense
      condenseError = `Couldn't save that: ${errorText(error)}`
    }
  }

  function loadNotes() {
    api
      .getNotes()
      .catch(() => null)
      .then((fresh) => {
        if (fresh === null || changesCache.pack !== pack) return
        // Keep unsaved typing if you already edited notes before this background read finished.
        if (notes === savedNotes) notes = fresh
        savedNotes = fresh
        changesCache.savedNotes = fresh
      })
  }

  onMount(() => {
    api.credentialsStatus().then(
      (c) => {
        if (changesCache.pack === pack) changesCache.keys = { upload: c.upload.present, modrinth: c.modrinth.present }
      },
      () => {},
    )
    loadNotes()
    loadDiff()
    loadDiscordSettings()
    const unlistenFs = listen<{ paths: string[] }>('fs-change', ({ payload }) => {
      if (payload.paths.includes('changelog.md')) loadNotes()
      if (payload.paths.includes('packraven.toml')) loadDiscordSettings()
    })
    const unlistenGit = listen('git-change', () => {
      loadNotes()
      loadDiff()
      loadDiscordSettings()
    })
    const unlistenMods = listen('mod-list-changed', () => loadDiff())
    return () => {
      unlistenMods.then((stop) => stop())
      unlistenFs.then((stop) => stop())
      unlistenGit.then((stop) => stop())
    }
  })

  // Reload notes and mod diff immediately when you switch, merge, or stash branches in packraven.
  let seenRevision = gitCache.revision
  $effect(() => {
    const rev = gitCache.revision
    if (rev === seenRevision) return
    seenRevision = rev
    untrack(() => {
      loadNotes()
      loadDiff()
    })
  })

  // Before the first release we list what publishing needs here, where the work starts, rather
  // than only in Publish's checks at the end.
  // We only ask for the tokens of the platforms you publish to.
  let firstRelease = $derived.by(() => {
    if (!overview || overview.lastTag || !keys) return null
    const curseforge = overview.projectId > 0
    const modrinth = !!overview.modrinthProjectId
    return [
      { done: curseforge || modrinth, text: 'Set a CurseForge or Modrinth project', page: 'pack' as const, anchor: 'publishing-title', where: 'Pack settings' },
      curseforge ? { done: keys.upload, text: 'Add a CurseForge upload token', page: 'settings' as const, anchor: 'curseforge-access-title', where: 'App settings' } : null,
      modrinth ? { done: keys.modrinth, text: 'Add a Modrinth token', page: 'settings' as const, anchor: 'modrinth-access-title', where: 'App settings' } : null,
    ].filter((item) => item !== null)
  })

  function go(page: 'pack' | 'settings', anchor: string, tab: 'publishing' | 'discord' = 'publishing') {
    if (page === 'pack') packSettingsView.tab = tab
    if (page === 'settings') appSettingsView.tab = 'accounts'
    nav.anchor = anchor
    nav.view = page
  }

  let savedVersion = $derived(overview?.version ?? null)
  let lastVersion = $derived(overview?.lastVersion ?? null)
  let installingBcc = $state(false)
  let bccError: string | null = $state(null)
  let bccBusy = $derived(installingBcc && job('mods').phase === 'running')

  let bccSetUp = $state<'installed' | 'configured' | null>(null)

  onJobEnd('mods', (phase) => {
    if (!installingBcc) return
    installingBcc = false
    bccError = phase === 'failed' ? `Couldn't install Better Compatibility Checker: ${job('mods').message ?? 'the install failed'}` : null
    if (phase === 'done') bccSetUp = 'installed'
    onchange()
  })

  async function setUpBcc() {
    bccError = null
    try {
      installingBcc = !overview?.bccInstalled
      await api.setUpVersionChecker(lastVersion ?? '1.0.0')
      if (!installingBcc) {
        bccSetUp = 'configured'
        onchange()
      }
    } catch (error) {
      installingBcc = false
      bccError = `Couldn't set up Better Compatibility Checker: ${errorText(error)}`
    }
  }

  async function loadDiff() {
    loadingDiff = true
    try {
      const { diff: fresh, modChanges } = await api.changelogPreview()
      if (changesCache.pack !== pack) return
      if (!changesCache.diff || JSON.stringify(changesCache.diff) !== JSON.stringify(fresh)) changesCache.diff = fresh
      changesCache.modChanges = modChanges
      diffError = null
    } catch (error) {
      if (changesCache.pack === pack) diffError = errorText(error)
    } finally {
      if (changesCache.pack === pack) loadingDiff = false
    }
  }

  async function compareWithZip() {
    const zip = await open({ title: 'Choose an older CurseForge export', filters: [{ name: 'CurseForge modpack', extensions: ['zip'] }] })
    if (typeof zip !== 'string') return
    try {
      await api.setCompareBaseline(zip)
      await loadDiff()
    } catch (error) {
      diffError = errorText(error)
    }
  }

  let unknownBusy = $state<'track' | 'trash' | null>(null)
  let unknownResult = $state<{ ok: boolean; text: string } | null>(null)

  async function resolveUnknown(action: 'track' | 'trash') {
    if (!overview) return
    const paths = overview.unhosted
    unknownBusy = action
    try {
      if (action === 'track') {
        await api.trackDirectly(paths)
        unknownResult = { ok: true, text: `Added ${paths.length === 1 ? 'it' : 'them'} to Git. Your next commit includes ${paths.length === 1 ? 'it' : 'them'}.` }
      } else {
        await api.trashPaths(paths)
        unknownResult = { ok: true, text: `Moved ${paths.length === 1 ? 'it' : 'them'} to the trash.` }
      }
      onchange()
      loadDiff()
    } catch (error) {
      unknownResult = { ok: false, text: errorText(error) }
    } finally {
      unknownBusy = null
    }
  }

  async function stopComparing() {
    await api.clearCompareBaseline().catch((error) => (diffError = errorText(error)))
    await loadDiff()
  }

  async function saveNotes() {
    if (notes === savedNotes) return
    const text = notes
    try {
      await api.saveNotes(text)
      savedNotes = text
      if (changesCache.pack === pack) changesCache.savedNotes = text
      notesError = null
    } catch (error) {
      notesError = `Couldn't save the notes: ${errorText(error)}`
    }
  }

  type PreviewTab = 'discord' | 'changelog'

  const PREVIEW_TABS: { id: PreviewTab; label: string }[] = [
    { id: 'discord', label: 'Discord' },
    { id: 'changelog', label: 'Changelog' },
  ]
  const PREVIEW_TAB_KEY = 'packraven.changesPreview'

  let chosenTab = $state<PreviewTab | null>(storedPreviewTab())
  let previewTab = $derived<PreviewTab>(chosenTab ?? (hasWebhook === false ? 'changelog' : 'discord'))

  function storedPreviewTab(): PreviewTab | null {
    try {
      return PREVIEW_TABS.find((tab) => tab.id === localStorage.getItem(PREVIEW_TAB_KEY))?.id ?? null
    } catch {
      return null
    }
  }

  function setPreviewTab(tab: PreviewTab) {
    chosenTab = tab
    try {
      localStorage.setItem(PREVIEW_TAB_KEY, tab)
    } catch {}
  }

  const inFocusedPane = paneFocus()

  function onKey(event: KeyboardEvent) {
    if (!inFocusedPane()) return
    if (!(event.ctrlKey || event.metaKey)) return
    const key = event.key.toLowerCase()
    if (key === 's' && !event.shiftKey) {
      event.preventDefault()
      saveNotes()
    } else if (key === 'v' && event.shiftKey) {
      event.preventDefault()
      setPreviewTab(previewTab === 'discord' ? 'changelog' : 'discord')
    }
  }

  // Publishing puts the two parts together the same way (render in changelog.rs).
  let fullChangelog = $derived([notes.trimEnd(), changesCache.modChanges].filter((part) => part.trim()).join('\n\n'))
  let condensable = $derived(!!config && (!!hasWebhook || previewTab === 'discord'))
  let changeCount = $derived(diff ? diff.added.length + diff.updated.length + diff.removed.length : 0)
  let archivedNote = $derived(
    overview?.lastTag ? `packraven archived the notes for ${overview.lastTag} to changelogs/${overview.lastVersion}.md when you published it.` : null,
  )
  let readiness = $derived(diff?.since ? `${changeCount || 'No'} mod ${changeCount === 1 ? 'change' : 'changes'} since ${diff.since}.` : '')
</script>

<svelte:window onkeydown={onKey} />

<div class="view-changes">
  <header class="head">
    <div>
      <h2>Changes</h2>
      <p class="muted">{readiness || 'Checking the mods folder.'}</p>
    </div>
    <div class="released">
      <span class="muted small">Last release</span>
      <span class="file tag">{overview?.lastTag ?? 'None yet'}</span>
      {#if savedVersion !== null}<button class="link small" onclick={() => (nav.editVersion = true)}>Change the version</button>{/if}
    </div>
  </header>

  {#if overview && savedVersion === null}
    <Notice tone="warn">
      <div class="bcc-notice">
        <p>
          <strong>{overview.bccInstalled ? 'Better Compatibility Checker has no config yet.' : "This pack doesn't have Better Compatibility Checker."}</strong>
          packraven keeps the pack version in its config, so you need it to set a version and publish.
          {overview.bccInstalled
            ? 'Better Compatibility Checker writes its config the first time the game loads, or packraven can write it now.'
            : 'packraven can install it from CurseForge and write its config.'}
        </p>
        <div class="actions">
          <button class:busy={bccBusy} disabled={bccBusy} onclick={setUpBcc}>
            {bccBusy ? 'Installing' : overview.bccInstalled ? 'Write the config' : 'Install Better Compatibility Checker'}
          </button>
        </div>
        {#if bccError}<p class="failed"><LinkedText text={bccError} /></p>{/if}
      </div>
    </Notice>
  {:else if bccSetUp && savedVersion !== null}
    <Notice tone="ok">
      <p class="bcc-done" role="status">
        packraven {bccSetUp === 'installed' ? 'installed Better Compatibility Checker and set' : 'wrote the Better Compatibility Checker config and set'} the version to
        <span class="file">{savedVersion}</span>.
        <button class="link" onclick={() => (nav.editVersion = true)}>Change the version</button>
      </p>
    </Notice>
  {/if}

  {#if firstRelease && firstRelease.some((item) => !item.done)}
    <section class="first-release" aria-labelledby="first-release-title">
      <h3 id="first-release-title">Before your first release</h3>
      <ul>
        {#each firstRelease as item (item.text)}
          <li class:done={item.done}>
            <span class="mark" aria-hidden="true">{item.done ? '✓' : ''}</span>
            <span>
              {item.text}{item.done ? '' : ' in '}{#if !item.done}<button class="link" onclick={() => go(item.page, item.anchor)}>{item.where}</button>{/if}<span class="visually-hidden">{item.done ? ', done' : ', not done yet'}</span>
            </span>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if overview?.unhosted.length}
    {@const paths = overview.unhosted}
    {@const hosts = hostsOf(overview)}
    <Notice tone="warn">
      <div class="mod-list-notice">
        <p>
          <strong>{notOnHostsSummary(paths, hosts)}.</strong> packraven only downloads mods from {hosts}, so releases and collaborators won't get
          {paths.length === 1 ? 'this file' : 'these files'} unless you commit {paths.length === 1 ? 'it' : 'them'} directly. You can't publish until you add
          {paths.length === 1 ? 'it' : 'them'} to Git or remove {paths.length === 1 ? 'it' : 'them'}.
        </p>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <ul class="folder-files" tabindex="0" aria-label="Files not on {hosts}">
          {#each paths as path (path)}<li class="file">{path}</li>{/each}
        </ul>
        <div class="actions">
          <button class:busy={unknownBusy === 'track'} disabled={!!unknownBusy} onclick={() => resolveUnknown('track')}>
            {unknownBusy === 'track' ? 'Adding' : 'Add to Git'}
          </button>
          <button class="quiet" class:busy={unknownBusy === 'trash'} disabled={!!unknownBusy} onclick={() => resolveUnknown('trash')}>
            {unknownBusy === 'trash' ? 'Moving' : 'Move to trash'}
          </button>
        </div>
      </div>
    </Notice>
  {/if}
  {#if overview?.modListError}
    <Notice tone="error"><p>Couldn't update the mod list: <LinkedText text={overview.modListError} /></p></Notice>
  {/if}
  {#if overview?.watchError}
    <Notice tone="warn">
      <p>
        packraven can't watch this pack's folder, so the mod list only catches up when you switch back to packraven, pull or publish. Restart packraven to
        try again. <LinkedText text={overview.watchError} />
      </p>
    </Notice>
  {/if}
  {#if unknownResult}
    <p class:muted={unknownResult.ok} class:failed={!unknownResult.ok} role="status">
      <LinkedText text={unknownResult.text} />
    </p>
  {/if}

  <div class="columns">
    <div class="column notes">
      <label class="title" for="release-notes">Release notes <span class="file">changelog.md</span></label>
      <textarea
        id="release-notes"
        bind:value={notes}
        onblur={saveNotes}
        rows="16"
        placeholder="What's new? Don't worry about mod changes, we'll add those automatically."
        aria-describedby="notes-status"
      ></textarea>
      <div class="row">
        <button onclick={saveNotes} disabled={notes === savedNotes}>Save notes <kbd aria-hidden="true">{shortcut('Ctrl+S')}</kbd></button>
        <span id="notes-status" class:muted={!notesError} class:failed={!!notesError} role="status">
          {notesError ?? (notes !== savedNotes ? 'Unsaved changes' : !notes && archivedNote ? archivedNote : '')}
        </span>
      </div>
    </div>

    <div class="column changes">
      <div class="title-row">
        <h3 class="title">{diff?.since ? `Changes since ${diff.since}` : 'Changes since the last release'}</h3>
        <button class="refresh" onclick={loadDiff} disabled={loadingDiff}>{loadingDiff ? 'Checking' : 'Refresh'}</button>
      </div>
      <p class="muted">
        {#if diff?.baseline}
          Compared with the export you chose. <button class="link" onclick={stopComparing}>Compare with the last release instead</button>
        {:else if diff?.since}
          packraven will add these automatically to your changelog. <button class="link" onclick={compareWithZip}>Compare with an older export</button>
        {:else}
          packraven will add these automatically to your changelog.
        {/if}
      </p>
      {#if diffError}
        <Notice tone="error"><p>{diffError}</p></Notice>
      {:else if diff && !diff.since}
        <p class="muted">
          No release yet, so there's nothing to compare with. To list changes for the first release, you can
          <button class="link" onclick={compareWithZip}>compare with an older export</button>.
        </p>
      {:else if diff && !changeCount}
        <p class="muted">No mods changed since {diff.since}.</p>
      {:else if diff}
        {#each [['Added', diff.added, 'ok'], ['Updated', diff.updated, 'change'], ['Removed', diff.removed, 'fail']] as const as [title, list, tone] (title)}
          {#if list.length}
            <section class="change-group" aria-label="{title} mods">
              <h4>{title} <span class="chip {tone}">{list.length}</span></h4>
              {#if title === 'Updated' && condensable}{@render condenseSetting()}{/if}
              <ul class="release-changes">
                {#each list as change (change.name)}
                  <li>
                    {change.name}
                    {#if change.from}<span class="muted file" title="{change.from} to {change.to}">{changedParts(change.from, change.to ?? '?').join(' to ')}</span>{/if}
                  </li>
                {/each}
              </ul>
            </section>
          {/if}
        {/each}
      {/if}
    </div>

    <div class="column preview">
      <div class="title-row">
        <h3 class="title">Preview</h3>
        <span class="modes" role="group" aria-label="Preview">
          {#each PREVIEW_TABS as tab (tab.id)}
            <button class="mode" aria-pressed={previewTab === tab.id} title="{tab.label} ({shortcut('Ctrl+Shift+V')} switches)" onclick={() => setPreviewTab(tab.id)}>
              {tab.label}
            </button>
          {/each}
        </span>
      </div>
      {#if previewTab === 'changelog'}
        {#if diffError}<p class="muted small">This leaves out the mod changes, since packraven couldn't check them.</p>{/if}
        {#if fullChangelog}
          <RenderedChangelog markdown={fullChangelog} label="Changelog preview" />
        {:else}
          <p class="muted empty-preview">Your changelog shows here as you write it.</p>
        {/if}
      {:else}
        {#if hasWebhook === false}
          <p class="muted small">
            No webhook set, so packraven won't post this.
            <button class="link" onclick={() => go('pack', 'discord-title', 'discord')}>Set up a webhook</button>
          </p>
        {/if}
        <AnnouncementPreview
          compose={() => api.composeDraftAnnouncement(savedVersion?.trim() || 'next', announcementImages, notes)}
          inputs={[savedVersion, announcementImages, config, notes, changesCache.modChanges]}
          label="Preview of the Discord post"
          showFitNote
        />
      {/if}
      <!-- Right after a release nothing has been updated yet, so the setting has no list to sit above. -->
      {#if condensable && diff && !diff.updated.length}<div class="condense-alone">{@render condenseSetting()}</div>{/if}
    </div>
  </div>
</div>

{#snippet condenseSetting()}
  {@const count = diff?.updated.length ?? 0}
  <label class="check condense">
    <input id="condense-updates" type="checkbox" checked={config?.discord.condense_mod_updates} onchange={saveCondense} aria-describedby="condense-hint" />
    Only post the count on Discord
  </label>
  <p class="muted small condense-hint" id="condense-hint">
    {config?.discord.condense_mod_updates
      ? `Discord announcements will read ${count ? `"Updated ${count} ${count === 1 ? 'mod' : 'mods'}"` : 'how many mods you updated'}. Everywhere else will show the full list.`
      : 'Discord announcements will show each mod update. If a post is too long, we\'ll remove the mod links and cut it short.'}
  </p>
  {#if condenseError}<p class="failed small" role="alert">{condenseError}</p>{/if}
{/snippet}

<style>
  .view-changes {
    display: grid;
    gap: 18px;
  }

  .head {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: end;
    gap: 16px 24px;
  }

  .head p {
    margin-top: 4px;
  }

  .notes textarea {
    width: 100%;
    min-height: 200px;
    font-size: var(--step-0);
    line-height: 1.6;
  }

  .columns {
    --preview-max-height: max(320px, calc(100vh - 290px));
    display: grid;
    grid-template-columns: minmax(0, 1.1fr) minmax(0, 0.9fr) minmax(0, 1.25fr);
    gap: 28px;
    align-items: start;
    margin-top: 8px;
  }

  /* A long list of changes scrolls the page, so the preview stays in view beside it. */
  .preview {
    position: sticky;
    top: 0;
  }

  @container pane (max-width: 1140px) {
    .columns {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      /* The second row takes the preview's extra height, so the changes stay right below the notes. */
      grid-template-rows: auto 1fr;
      grid-template-areas: 'notes preview' 'changes preview';
    }

    .notes {
      grid-area: notes;
    }

    .changes {
      grid-area: changes;
    }

    .preview {
      grid-area: preview;
    }

    .notes textarea {
      height: 300px;
    }
  }

  @container pane (max-width: 600px) {
    .columns {
      --preview-max-height: 60vh;
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: none;
      grid-template-areas: 'notes' 'preview' 'changes';
    }

    .preview {
      position: static;
    }
  }

  .title-row {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 6px 12px;
    min-height: 32px;
  }

  .title {
    color: var(--text);
    font-size: var(--step-0);
    font-weight: 700;
  }

  .refresh {
    padding: 2px 10px;
    font-size: var(--step--1);
  }

  label.title {
    display: flex;
    gap: 8px;
    align-items: center;
    min-height: 32px;
  }

  .title .file {
    font-weight: 400;
    color: var(--muted);
  }

  .condense {
    font-size: var(--step--1);
  }

  .condense-hint {
    margin-bottom: 6px;
  }

  .empty-preview {
    padding: 18px 22px;
    border: 1px dashed var(--line-strong);
    border-radius: var(--radius-panel);
  }

  .column {
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .released {
    display: grid;
    justify-items: end;
    gap: 2px;
  }

  .released .tag {
    font-size: var(--step-1);
  }

  .bcc-notice {
    display: grid;
    gap: 10px;
  }

  .bcc-notice p,
  .bcc-done {
    max-width: 65ch;
  }

  .small {
    font-size: var(--step--1);
  }

  .first-release {
    display: grid;
    gap: 8px;
    padding: 14px 18px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
  }

  .first-release h3 {
    font-size: var(--step-0);
  }

  .first-release ul {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .first-release li {
    display: flex;
    gap: 10px;
    align-items: baseline;
  }

  .first-release li.done {
    color: var(--muted);
  }

  .mark {
    flex: none;
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    font-size: var(--step--2);
    color: var(--forest);
    border: 1.5px solid var(--control-edge);
    border-radius: var(--radius-small);
    transform: translateY(2px);
  }

  .done .mark {
    border-color: var(--forest);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .change-group {
    display: grid;
    gap: 4px;
  }

  h4 {
    margin: 0;
    font-size: var(--step-0);
  }

  ul {
    margin: 4px 0 0;
    padding-left: 18px;
  }

  .change-group ul {
    margin: 0;
  }

  .release-changes li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 2px 0;
  }

  .mod-list-notice {
    display: grid;
    gap: 10px;
  }

  .mod-list-notice > p {
    max-width: 52ch;
  }

  .mod-list-notice .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .folder-files {
    display: grid;
    gap: 2px;
    max-height: 220px;
    overflow: auto;
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }

</style>
