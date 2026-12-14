<script lang="ts">
  import type { BusId, BusState, StripState } from "../lib/types";

  interface Props {
    buses: BusState[];
    routes: StripState["routes"];
    ontoggle: (bus: BusId, on: boolean) => void;
  }
  let { buses, routes, ontoggle }: Props = $props();
</script>

<div class="routes">
  {#each buses as bus (bus.id)}
    <button
      class="rbtn"
      class:active={routes[bus.id]}
      aria-pressed={!!routes[bus.id]}
      title={`Route to ${bus.id} · ${bus.label}`}
      onclick={() => ontoggle(bus.id, !routes[bus.id])}
    >
      {bus.id}
    </button>
  {/each}
</div>

<style>
  .routes {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-auto-rows: 22px;
    align-content: start;
    max-height: 100px;
    flex-shrink: 0;
    overflow-y: auto;
    overscroll-behavior-y: contain;
    gap: 4px;
  }
  .rbtn {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    height: 22px;
    font: 500 10px var(--mono);
    letter-spacing: 0.06em;
    background: var(--bg-3);
    color: var(--text-3);
    border: 1px solid var(--border-0);
    border-radius: 2px;
    box-shadow: inset 0 1px 0 var(--hl-top);
  }
  .rbtn:hover {
    background: var(--bg-4);
    color: var(--text-2);
  }
  .rbtn.active {
    background: var(--accent-glow);
    color: var(--accent);
    border-color: var(--accent);
  }
</style>
