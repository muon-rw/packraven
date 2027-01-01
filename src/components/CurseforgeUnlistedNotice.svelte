<script lang="ts">
  import Notice from './Notice.svelte'

  let { pack, onchangefolder }: { pack: string; onchangefolder: () => void } = $props()

  const STORE_KEY = 'packraven.unlistedPacksAccepted'

  function acceptedPacks(): string[] {
    try {
      const stored = JSON.parse(localStorage.getItem(STORE_KEY) ?? '[]')
      return Array.isArray(stored) ? stored : []
    } catch {
      return []
    }
  }

  let hidden = $state<string | null>(null)
  let accepted = $state(acceptedPacks())

  function accept() {
    accepted = [...acceptedPacks().filter((path) => path !== pack), pack]
    localStorage.setItem(STORE_KEY, JSON.stringify(accepted))
  }
</script>

{#if hidden !== pack && !accepted.includes(pack)}
  <div class="banner">
    <Notice tone="warn">
      <div class="row">
        <p title={pack}>This modpack folder doesn't seem to be connected to any CurseForge instance. Ensure packraven uses the same folder as the CurseForge app.</p>
        <span class="actions">
          <button class="primary" title="Choose the folder this pack is in" onclick={onchangefolder}>Update folder</button>
          <button class="quiet" onclick={() => (hidden = pack)}>Not now</button>
          <button class="quiet" title="Stop warning about this pack" onclick={accept}>Don't ask again</button>
        </span>
      </div>
    </Notice>
  </div>
{/if}

<style>
  .banner {
    margin-bottom: 18px;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 6px 16px;
  }

  /* We let the text shrink beside the buttons, so the notice takes less height from the view below it. */
  p {
    flex: 1 1 18rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .actions button {
    padding-block: 4px;
  }
</style>
