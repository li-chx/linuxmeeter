<script lang="ts">
  import { tick } from "svelte";
  import { mixer } from "../lib/state/mixer.svelte";
  import type { BusKind, BusState, StripKind, StripState } from "../lib/types";
  import Recorder from "./Recorder.svelte";
  import InputStrip from "./InputStrip.svelte";
  import BusStrip from "./BusStrip.svelte";
  import StripEditor from "./StripEditor.svelte";
  import BusEditor from "./BusEditor.svelte";

  const kinds = ["hardware", "virtual"] as const;
  type Editor =
    | { target: "strip"; kind: StripKind; strip?: StripState }
    | { target: "bus"; kind: BusKind; bus?: BusState };

  let rack: HTMLElement;
  let editor = $state<Editor | null>(null);
  let focusNew = $state<{ target: "strip" | "bus"; label: string } | null>(null);

  async function closeEditor(removed: boolean, added?: string) {
    if (!editor) return;
    const { target, kind } = editor;
    editor = null;
    if (added) focusNew = { target, label: added };
    if (removed) {
      await tick();
      const add = target === "bus" ? `bus-${kind}` : kind;
      rack.querySelector<HTMLButtonElement>(`[data-add="${add}"]`)?.focus();
    }
  }

  $effect(() => {
    if (!focusNew) return;
    const { target, label } = focusNew;
    const channels = target === "bus" ? mixer.buses : mixer.strips;
    const channel = channels.find((c) => c.label === label);
    if (!channel) return;
    const frame = requestAnimationFrame(() => {
      rack.querySelector<HTMLButtonElement>(`[data-${target}-id="${channel.id}"] [data-edit]`)?.focus();
      focusNew = null;
    });
    return () => cancelAnimationFrame(frame);
  });
</script>

<main class="rack" bind:this={rack}>
  {#each kinds as kind}
    {@const strips = mixer.strips.filter((s) => s.kind === kind)}
    <section class="group" class:empty={!strips.length} style:--columns={Math.max(1, strips.length)} aria-label={`${kind} inputs`}>
      <div class="grouphead">
        <h2>{kind}</h2>
        <button
          class="add"
          data-add={kind}
          aria-label={`Add ${kind} input`}
          title={`Add ${kind} input`}
          onclick={() => (editor = { target: "strip", kind })}
        >
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M6 2v8M2 6h8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
        </button>
      </div>
      <div class="striprow">
        {#each strips as strip (strip.id)}
          <InputStrip {strip} onedit={() => (editor = { target: "strip", kind, strip })} />
        {/each}
      </div>
    </section>
  {/each}

  <section class="group busgroup" class:empty={!mixer.buses.length} style:--columns={Math.max(1, mixer.buses.length)} aria-label="Output buses">
    <div class="grouphead">
      <h2>Buses</h2>
      {#each kinds as kind}
        <button class="add bus-add" data-add={`bus-${kind}`}
          title={`Add ${kind} bus`} aria-label={`Add ${kind} bus`}
          onclick={() => (editor = { target: "bus", kind })}>
          +{kind === "hardware" ? "A" : "B"}
        </button>
      {/each}
    </div>
    <Recorder />
    <div class="striprow">
      {#each mixer.buses as bus (bus.id)}
        <BusStrip {bus} onedit={() => (editor = { target: "bus", kind: bus.id.startsWith("A") ? "hardware" : "virtual", bus })} />
      {/each}
    </div>
  </section>
</main>

{#if editor?.target === "bus"}
  <BusEditor kind={editor.kind} bus={editor.bus} onclose={closeEditor} />
{:else if editor}
  <StripEditor kind={editor.kind} strip={editor.strip} onclose={closeEditor} />
{/if}

<style>
  .rack {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    align-items: stretch;
    align-content: stretch;
    gap: 10px;
    padding: 10px;
    min-width: 0;
    min-height: 0;
    background: var(--bg-1);
    overflow: auto;
  }
  .group {
    display: flex;
    flex-direction: column;
    gap: 8px;
    --channel-min: 118px;
    --column-gap: 6px;
    flex: var(--columns) 1 calc(var(--columns) * var(--channel-min) + (var(--columns) - 1) * var(--column-gap));
    min-width: 0;
    max-width: 100%;
    contain: layout style;
  }
  .busgroup { --channel-min: 90px; min-width: min(100%, 328px); }
  .group.empty { flex: 0 1 auto; align-self: flex-start; }
  .group.empty .striprow { display: none; }
  .bus-add { width: 27px; font: 500 10px var(--mono); }
  .grouphead {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 22px;
    padding-left: 2px;
  }
  h2 {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-2);
  }
  .add {
    display: grid;
    place-items: center;
    width: 24px;
    height: 22px;
    color: var(--text-2);
    background: var(--bg-2);
    border: 1px solid var(--border-1);
    border-radius: 3px;
  }
  .add:hover, .add:focus-visible {
    color: var(--accent);
    background: var(--accent-glow);
  }
  .striprow {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, var(--channel-min)), 1fr));
    align-items: stretch;
    gap: var(--column-gap);
    flex: 1;
  }
</style>
