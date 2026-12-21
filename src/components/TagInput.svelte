<script lang="ts">
  import { tick } from 'svelte'
  import { BACK_PRIORITY, useBack } from '../lib/back.svelte'

  let {
    id,
    value = $bindable(''),
    options = [],
    exclude = [],
    placeholder = 'Add tags',
    ariaLabel,
    class: className = '',
    placement = 'down',
    commitOnPick = false,
    oncommit,
  }: {
    id?: string
    value?: string
    options?: string[]
    exclude?: string[]
    placeholder?: string
    ariaLabel?: string
    class?: string
    placement?: 'up' | 'down'
    commitOnPick?: boolean
    oncommit?: (raw: string) => void
  } = $props()

  let open = $state(false)
  let activeIndex = $state(0)
  let navigated = $state(false)
  let inputEl = $state<HTMLInputElement | null>(null)
  let listEl = $state<HTMLUListElement | null>(null)

  const listboxId = `tag-input-listbox-${Math.random().toString(36).slice(2, 8)}`

  useBack(BACK_PRIORITY.overlay, () => {
    if (!open) return false
    open = false
    return true
  })

  // Split around the last comma so autocomplete always operates on the tag currently being typed.
  let parsed = $derived.by(() => {
    const commaIdx = value.lastIndexOf(',')
    const before = commaIdx >= 0 ? value.slice(0, commaIdx) : ''
    const token = (commaIdx >= 0 ? value.slice(commaIdx + 1) : value).trim().toLowerCase()
    const committed: string[] = []
    const seen = new Set<string>(exclude.map((t) => t.trim().toLowerCase()).filter(Boolean))
    if (before) {
      for (const part of before.split(',')) {
        const clean = part.trim().toLowerCase()
        if (clean) {
          committed.push(clean)
          seen.add(clean)
        }
      }
    }
    return { committed, seen, token }
  })

  let suggestions = $derived.by(() => {
    const { seen, token } = parsed
    const prefix: string[] = []
    const contains: string[] = []
    for (const raw of options) {
      const tag = raw.trim().toLowerCase()
      if (!tag || seen.has(tag)) continue
      if (!token) {
        prefix.push(tag)
      } else if (tag.startsWith(token)) {
        prefix.push(tag)
      } else if (tag.includes(token)) {
        contains.push(tag)
      }
    }
    return [...prefix, ...contains]
  })

  let showActive = $derived(parsed.token.length > 0 || navigated)

  $effect(() => {
    void suggestions
    activeIndex = 0
    navigated = false
  })

  function pick(tag: string) {
    const joined = [...parsed.committed, tag].join(', ')
    if (commitOnPick && oncommit) {
      value = ''
      open = false
      navigated = false
      oncommit(joined)
      return
    }
    value = `${joined}, `
    activeIndex = 0
    navigated = false
    tick().then(() => {
      if (!inputEl) return
      inputEl.focus()
      const end = inputEl.value.length
      inputEl.setSelectionRange(end, end)
    })
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') {
      if (!suggestions.length) return
      event.preventDefault()
      open = true
      activeIndex = navigated ? (activeIndex + 1) % suggestions.length : 0
      navigated = true
      tick().then(() => listEl?.querySelector(`#${listboxId}-${activeIndex}`)?.scrollIntoView({ block: 'nearest' }))
    } else if (event.key === 'ArrowUp') {
      if (!suggestions.length) return
      event.preventDefault()
      open = true
      activeIndex = navigated ? (activeIndex - 1 + suggestions.length) % suggestions.length : suggestions.length - 1
      navigated = true
      tick().then(() => listEl?.querySelector(`#${listboxId}-${activeIndex}`)?.scrollIntoView({ block: 'nearest' }))
    } else if ((event.key === 'Enter' || event.key === 'Tab') && open && suggestions.length > 0 && (parsed.token.length > 0 || navigated)) {
      event.preventDefault()
      pick(suggestions[activeIndex] ?? suggestions[0])
    }
  }
</script>

<div class="tag-combo {className}">
  <input
    bind:this={inputEl}
    bind:value
    {id}
    {placeholder}
    role="combobox"
    aria-label={ariaLabel}
    aria-autocomplete="list"
    aria-expanded={open && suggestions.length > 0}
    aria-controls={listboxId}
    aria-activedescendant={open && suggestions.length && showActive ? `${listboxId}-${activeIndex}` : undefined}
    autocomplete="off"
    spellcheck="false"
    onfocus={() => (open = true)}
    oninput={() => (open = true)}
    onblur={() => (open = false)}
    onkeydown={onKeyDown}
  />
  {#if open && suggestions.length > 0}
    <div class="tag-pop" class:up={placement === 'up'} role="presentation" onmousedown={(e) => e.preventDefault()}>
      <ul id={listboxId} class="tag-list" role="listbox" aria-label="Tag suggestions" bind:this={listEl}>
        {#each suggestions as tag, idx (tag)}
          <li
            id="{listboxId}-{idx}"
            role="option"
            aria-selected={showActive && idx === activeIndex}
            class="tag-opt"
            class:active={showActive && idx === activeIndex}
            onmousedown={(e) => {
              e.preventDefault()
              pick(tag)
            }}
            onmouseenter={() => {
              activeIndex = idx
              navigated = true
            }}
          >
            {tag}
          </li>
        {/each}
      </ul>
    </div>
  {/if}
</div>

<style>
  .tag-combo {
    position: relative;
    display: flex;
    min-width: 0;
  }

  .tag-combo input {
    width: 100%;
    min-width: 0;
    padding: 5px 8px;
    font-size: var(--step--1);
  }

  .tag-pop {
    position: absolute;
    left: 0;
    right: 0;
    top: calc(100% + 4px);
    min-width: 160px;
    z-index: 30;
    background: var(--field);
    border: 1px solid var(--edge);
    border-radius: var(--radius-control);
    box-shadow: var(--shadow-pop, 0 10px 28px rgba(0, 0, 0, 0.24));
    overflow: hidden;
  }

  .tag-pop.up {
    top: auto;
    bottom: calc(100% + 4px);
  }

  .tag-list {
    list-style: none;
    margin: 0;
    padding: 4px;
    max-height: 200px;
    overflow-y: auto;
    display: block;
  }

  .tag-opt {
    padding: 6px 9px;
    border-radius: var(--radius-small);
    font-size: var(--step--1);
    line-height: 1.3;
    color: var(--text);
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tag-opt + .tag-opt {
    margin-top: 2px;
  }

  .tag-opt.active {
    background: var(--here);
    color: var(--text);
  }
</style>
