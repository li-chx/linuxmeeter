<script lang="ts">
  import { recorder } from "../lib/state/recorder.svelte";
  import { recordingTime } from "../lib/recording";

  let status = $derived(recorder.status);

  function show() {
    const panel = document.getElementById("recorder");
    panel?.scrollIntoView({ block: "nearest" });
    panel?.focus({ preventScroll: true });
  }
</script>

<div class="shortcut">
  <button class:live={status.recording} title="Go to recorder" aria-label="Go to recorder"
    aria-controls="recorder" onclick={show}>
    {#if !recorder.active || status.recording}<span class="dot"></span>{/if}
    {#if status.recording}{recordingTime(status.elapsedMs)}{/if}
    {#if status.playing}<span class="triangle"></span>{recordingTime(status.playbackElapsedMs)}{/if}
    {#if !recorder.active}RECORDER{/if}
    {#if recorder.error || status.error || status.playbackError}<span class="error">!</span>{/if}
  </button>
  {#if status.recording}
    <button aria-label="Stop recording" title="Stop and save" disabled={!!recorder.pending} onclick={() => recorder.stopRecording()}>
      <span class="square"></span>
    </button>
  {/if}
  {#if status.playing}
    <button aria-label="Stop playback" title="Stop playback" disabled={!!recorder.pending} onclick={() => recorder.play()}>
      <span class="square player"></span>
    </button>
  {/if}
</div>

<style>
  .shortcut, button { display: flex; align-items: center; gap: 3px; }
  button {
    gap: 6px;
    height: 24px;
    padding: 0 8px;
    font: 500 10px var(--mono);
    letter-spacing: 0.06em;
    background: var(--bg-3);
    color: var(--text-1);
    border: 1px solid var(--border-1);
    border-radius: 2px;
  }
  button:enabled:hover { background-color: var(--bg-4); border-color: var(--text-3); }
  button:disabled { opacity: 0.5; cursor: default; }
  .dot, .square { width: 8px; height: 8px; background: var(--mute); border-radius: 1px; }
  .dot { border-radius: 50%; }
  .triangle { border-left: 8px solid var(--accent); border-block: 5px solid transparent; }
  .player { background: var(--accent); }
  .live, .error { color: #ff8d90; }
  .live { background: #411f25; border-color: var(--mute); }
</style>
