<script lang="ts">
  import { onMount } from "svelte";
  import { close, minimize, resizeFromCorner, toggleMaximize, watchMaximized } from "../lib/window";
  import { IS_TAURI } from "../lib/ipc";

  let maximized = $state(false);
  onMount(() => {
    const unlisten = watchMaximized((value) => maximized = value);
    return () => void unlisten.then((dispose) => dispose());
  });
</script>

<div class="controls">
  <button class="winbtn" title="Minimize" onclick={() => minimize()}>
    <svg width="12" height="12" viewBox="0 0 12 12"><path d="M2 6h8" stroke="currentColor" stroke-width="1.25" /></svg>
  </button>
  <button class="winbtn" title={maximized ? "Restore" : "Maximize"} onclick={toggleMaximize}>
    <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor">
      {#if maximized}
        <path d="M3.5 3.5v-2h7v7h-2" />
        <rect x="1.5" y="3.5" width="7" height="7" />
      {:else}
        <rect x="1.5" y="1.5" width="9" height="9" />
      {/if}
    </svg>
  </button>
  <button class="winbtn close" title="Close (stays in tray)" onclick={() => close()}>
    <svg width="12" height="12" viewBox="0 0 12 12"><path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" stroke-width="1.25" /></svg>
  </button>
</div>
{#if IS_TAURI && !maximized}
  <button
    class="corner"
    title="Drag to resize"
    tabindex="-1"
    onpointerdown={(e) => { if (e.button === 0) void resizeFromCorner(); }}
  >
    <svg width="12" height="12" viewBox="0 0 12 12" stroke="currentColor">
      <path d="M2 10l8-8M6 10l4-4" />
    </svg>
  </button>
{/if}

<style>
  .controls {
    display: flex;
    align-items: center;
    height: var(--topbar-h);
    flex: none;
  }
  .corner {
    position: fixed;
    right: 0;
    bottom: 0;
    width: 14px;
    height: 14px;
    z-index: 2;
    color: var(--text-3);
    cursor: se-resize;
  }
  .corner:hover { color: var(--accent); }
  .winbtn {
    width: 46px;
    height: var(--topbar-h);
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--text-2);
  }
  .winbtn:hover {
    background: var(--bg-4);
    color: var(--text-1);
  }
  .winbtn.close:hover {
    background: var(--mute);
    color: #fff;
  }
</style>
