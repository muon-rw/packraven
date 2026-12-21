<script lang="ts">
  import { onMount, tick } from 'svelte'
  import type { TaskLink, TaskLinkKind } from '../lib/api'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'
  import { loadFileIndex, loadModIndex, peekFileIndex, peekModIndex, type IndexedFile, type IndexedMod } from '../lib/tasksCache.svelte'
  import { fs } from '../lib/workspace.svelte'

  let {
    pack,
    existingLinks = [],
    onadd,
  }: {
    pack: string | null
    existingLinks?: TaskLink[]
    onadd: (link: TaskLink) => void
  } = $props()

  const MAX_FILE_SUGGESTIONS = 60

  interface Suggestion {
    value: string
    label: string
    detail: string
    isDir?: boolean
  }

  let kind = $state<TaskLinkKind>('file')
  let query = $state('')
  let open = $state(false)
  let activeIndex = $state(0)
  let loading = $state(false)
  let files = $state<IndexedFile[]>([])
  let mods = $state<IndexedMod[]>([])
  let inputEl = $state<HTMLInputElement | null>(null)
  let listEl = $state<HTMLUListElement | null>(null)

  const listboxId = `pack-link-listbox-${Math.random().toString(36).slice(2, 8)}`

  useBack(BACK_PRIORITY.overlay, () => {
    if (!open) return false
    open = false
    return true
  })

  async function ensureIndex(targetKind: TaskLinkKind) {
    if (!pack) return
    if (targetKind === 'file') {
      const cached = peekFileIndex(pack, fs.seq)
      if (cached) {
        files = cached
        loading = false
        return
      }
      loading = true
      try {
        const loaded = await loadFileIndex(pack, fs.seq)
        if (kind === 'file') files = loaded
      } catch {
        if (kind === 'file') files = []
      } finally {
        if (kind === 'file') loading = false
      }
    } else {
      const cached = peekModIndex(pack)
      if (cached) {
        mods = cached
        loading = false
        return
      }
      loading = true
      try {
        const loaded = await loadModIndex(pack)
        if (kind === 'mod') mods = loaded
      } catch {
        if (kind === 'mod') mods = []
      } finally {
        if (kind === 'mod') loading = false
      }
    }
  }

  onMount(() => {
    void ensureIndex(kind)
    tick().then(() => inputEl?.focus())
  })

  $effect(() => {
    void pack
    void fs.seq
    void ensureIndex(kind)
  })

  let existingSet = $derived(
    new Set(existingLinks.filter((l) => l.kind === kind).map((l) => l.target.toLowerCase())),
  )

  function pushTop(
    top: { rank: number; item: Suggestion }[],
    limit: number,
    rank: number,
    make: () => Suggestion,
  ) {
    if (top.length === limit && rank >= top[limit - 1].rank) return
    const entry = { rank, item: make() }
    let i = top.length
    while (i > 0 && top[i - 1].rank > rank) i--
    top.splice(i, 0, entry)
    if (top.length > limit) top.pop()
  }

  // Files use a single-pass top-K scan over pre-lowercased paths (fast on 50k+ files).
  // Mods populate the entire matching list so you can browse every installed mod directly.
  let result = $derived.by((): { items: Suggestion[]; total: number } => {
    const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean)
    const excluded = existingSet

    if (kind === 'file') {
      if (!tokens.length) {
        const items: Suggestion[] = []
        let total = 0
        for (const f of files) {
          if (excluded.has(f.lowerPath)) continue
          total++
          if (items.length < MAX_FILE_SUGGESTIONS) {
            items.push({ value: f.path, label: f.isDir ? `${f.name}/` : f.name, detail: f.dir, isDir: f.isDir })
          }
        }
        return { items, total }
      }
      const top: { rank: number; item: Suggestion }[] = []
      let total = 0
      for (const f of files) {
        if (excluded.has(f.lowerPath)) continue
        let score = 0
        for (const tok of tokens) {
          if (!f.lowerPath.includes(tok)) {
            score = -1
            break
          }
          score += f.lowerName === tok ? 0 : f.lowerName.startsWith(tok) ? 1 : f.lowerName.includes(tok) ? 2 : 4
        }
        if (score < 0) continue
        total++
        const rank = score * 100_000 + f.priority * 10_000 + (f.isDir ? 2_000 : 0) + f.path.length
        pushTop(top, MAX_FILE_SUGGESTIONS, rank, () => ({
          value: f.path,
          label: f.isDir ? `${f.name}/` : f.name,
          detail: f.dir,
          isDir: f.isDir,
        }))
      }
      return { items: top.map((t) => t.item), total }
    }

    if (!tokens.length) {
      const items: Suggestion[] = []
      for (const m of mods) {
        if (excluded.has(m.lowerName)) continue
        items.push({ value: m.name, label: m.name, detail: m.detail })
      }
      return { items, total: items.length }
    }
    const matched: { rank: number; item: Suggestion }[] = []
    for (const m of mods) {
      if (excluded.has(m.lowerName)) continue
      let score = 0
      for (const tok of tokens) {
        if (m.lowerName === tok) {
          score += 0
        } else if (m.lowerName.startsWith(tok)) {
          score += 1
        } else if (m.lowerName.includes(tok)) {
          score += 2
        } else if (m.lowerDetail.includes(tok)) {
          score += 4
        } else {
          score = -1
          break
        }
      }
      if (score < 0) continue
      matched.push({ rank: score * 100_000 + m.name.length, item: { value: m.name, label: m.name, detail: m.detail } })
    }
    matched.sort((a, b) => a.rank - b.rank)
    return { items: matched.map((t) => t.item), total: matched.length }
  })

  let suggestions = $derived(result.items)

  $effect(() => {
    void suggestions
    activeIndex = 0
    if (listEl) listEl.scrollTop = 0
  })

  function pick(value: string) {
    const clean = value.trim()
    if (!clean) return
    onadd({ kind, target: clean })
    query = ''
    open = false
  }

  function onSubmit(event: SubmitEvent) {
    event.preventDefault()
    if (open && suggestions.length > 0 && activeIndex >= 0 && activeIndex < suggestions.length) {
      pick(suggestions[activeIndex].value)
      return
    }
    pick(query)
  }

  function onInputKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') {
      if (!suggestions.length) return
      event.preventDefault()
      open = true
      activeIndex = (activeIndex + 1) % suggestions.length
      tick().then(() => listEl?.querySelector(`#${listboxId}-${activeIndex}`)?.scrollIntoView({ block: 'nearest' }))
    } else if (event.key === 'ArrowUp') {
      if (!suggestions.length) return
      event.preventDefault()
      open = true
      activeIndex = (activeIndex - 1 + suggestions.length) % suggestions.length
      tick().then(() => listEl?.querySelector(`#${listboxId}-${activeIndex}`)?.scrollIntoView({ block: 'nearest' }))
    }
  }

  function onKindChange() {
    query = ''
    activeIndex = 0
    open = true
    void ensureIndex(kind)
    tick().then(() => inputEl?.focus())
  }
</script>

<form class="link-picker" onsubmit={onSubmit}>
  <select bind:value={kind} aria-label="Link type" onchange={onKindChange}>
    <option value="file">File</option>
    <option value="mod">Mod</option>
  </select>
  <input
    bind:this={inputEl}
    bind:value={query}
    class="combo-input"
    role="combobox"
    aria-label="Link target"
    aria-autocomplete="list"
    aria-expanded={open}
    aria-controls={listboxId}
    aria-activedescendant={open && suggestions.length ? `${listboxId}-${activeIndex}` : undefined}
    placeholder={kind === 'file' ? 'Search pack files…' : 'Search installed mods…'}
    autocomplete="off"
    spellcheck="false"
    onfocus={() => (open = true)}
    oninput={() => (open = true)}
    onblur={() => (open = false)}
    onkeydown={onInputKeyDown}
  />
  <button type="submit" class="ghost" disabled={!query.trim()}>Add</button>

  {#if open}
    <div class="combo-pop" role="presentation" onmousedown={(e) => e.preventDefault()}>
      {#if loading}
        <div class="combo-empty muted">Loading {kind === 'file' ? 'files' : 'mods'}…</div>
      {:else if suggestions.length}
        <ul id={listboxId} class="combo-list" role="listbox" aria-label={kind === 'file' ? 'Pack files' : 'Installed mods'} bind:this={listEl}>
          {#each suggestions as item, idx (item.value)}
            <li
              id="{listboxId}-{idx}"
              role="option"
              aria-selected={idx === activeIndex}
              class="combo-opt"
              class:active={idx === activeIndex}
              onmousedown={(e) => {
                e.preventDefault()
                pick(item.value)
              }}
              onmouseenter={() => (activeIndex = idx)}
            >
              <span class="opt-label" class:file={kind === 'file'} title={item.value}>{item.label}</span>
              {#if item.detail}
                <span class="opt-detail muted file" title={item.detail}>{item.detail}</span>
              {/if}
            </li>
          {/each}
        </ul>
        {#if result.total > suggestions.length}
          <div class="combo-foot muted">
            Showing {suggestions.length.toLocaleString()} of {result.total.toLocaleString()} files. Type to narrow.
          </div>
        {/if}
      {:else if query.trim()}
        <div class="combo-empty muted">No matching {kind === 'file' ? 'files' : 'mods'}. Press Add to link anyway.</div>
      {:else}
        <div class="combo-empty muted">No {kind === 'file' ? 'files' : 'installed mods'} found in this pack.</div>
      {/if}
    </div>
  {/if}
</form>

<style>
  .link-picker {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .link-picker select,
  .combo-input,
  .link-picker button {
    min-height: 30px;
    font-size: var(--step--2);
  }

  .link-picker select {
    flex: none;
    padding: 4px 8px;
  }

  .combo-input {
    flex: 1;
    min-width: 0;
    padding: 4px 8px;
  }

  .link-picker button {
    flex: none;
    padding: 4px 10px;
  }

  .combo-pop {
    position: absolute;
    left: 0;
    right: 0;
    bottom: calc(100% + 6px);
    z-index: 30;
    background: var(--field);
    border: 1px solid var(--edge);
    border-radius: var(--radius-control);
    box-shadow: var(--shadow-pop, 0 10px 28px rgba(0, 0, 0, 0.28));
    overflow: hidden;
  }

  .combo-list {
    list-style: none;
    margin: 0;
    padding: 4px;
    max-height: 264px;
    overflow-y: auto;
    display: block;
  }

  .combo-opt {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 9px;
    border-radius: var(--radius-small);
    cursor: pointer;
    contain: content;
  }

  .combo-opt + .combo-opt {
    margin-top: 2px;
  }

  .combo-opt.active {
    background: var(--here);
    color: var(--text);
  }

  .opt-label {
    font-size: var(--step--1);
    line-height: 1.3;
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .opt-detail {
    font-size: 12px;
    line-height: 1.3;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .combo-opt.active .opt-detail {
    color: var(--text);
    opacity: 0.8;
  }

  .combo-foot {
    padding: 5px 10px;
    border-top: 1px solid var(--line);
    background: var(--surface);
    font-size: 12px;
    line-height: 1.3;
  }

  .combo-empty {
    padding: 10px;
    font-size: var(--step--2);
    line-height: 1.35;
  }
</style>
