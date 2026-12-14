<script lang="ts">
  import { onMount } from "svelte";
  import { ipc, IS_MOCK } from "../lib/ipc";
  import { busSummary, recordingTime } from "../lib/recording";
  import { mixer } from "../lib/state/mixer.svelte";
  import { message, recorder } from "../lib/state/recorder.svelte";

  let status = $derived(recorder.status);
  let controls = $derived(recorder.controls);
  let pending = $derived(recorder.pending);
  let selected = $derived(recorder.buses);
  let directory = $state("");
  let savedDirectory = $state("");
  let loading = $state(true);
  let folderError = $state("");
  let failure = $derived(folderError || recorder.error || status.error || status.playbackError);
  let saving: { draft: string; done: Promise<boolean> } | undefined;

  async function initDirectory() {
    try {
      directory = savedDirectory = await ipc.getRecordingDirectory();
    } catch (cause) {
      folderError = message(cause);
    } finally {
      loading = false;
    }
  }

  // Blur and Record can happen on the same click. Await the same write before
  // starting the take, and never fall back to the old folder on an error.
  async function saveDirectory(): Promise<boolean> {
    while (saving) {
      if (saving.draft === directory) return saving.done;
      await saving.done;
    }
    if (directory === savedDirectory && savedDirectory) {
      folderError = "";
      return true;
    }
    const draft = directory;
    const done = ipc.setRecordingDirectory(draft).then((path) => {
      savedDirectory = path;
      if (directory === draft) directory = path;
      folderError = "";
      return true;
    }).catch((cause) => {
      folderError = message(cause);
      return false;
    }).finally(() => { saving = undefined; });
    saving = { draft, done };
    return done;
  }

  function browse() {
    return recorder.run("folder", async () => {
      const result = await ipc.chooseRecordingDirectory();
      if (result !== null) {
        directory = result;
        await saveDirectory();
      }
      return null;
    });
  }

  function record() {
    if (status.recording) return recorder.stopRecording();
    return recorder.run("record", async () => {
      if (!await saveDirectory()) return null;
      return ipc.startRecording(selected);
    });
  }

  onMount(() => {
    void initDirectory();
    void recorder.refresh();
    const visible = () => { if (!document.hidden) void recorder.refresh(); };
    document.addEventListener("visibilitychange", visible);
    return () => document.removeEventListener("visibilitychange", visible);
  });

  $effect(() => {
    if (!recorder.active) return;
    const interval = setInterval(() => recorder.refresh(), 500);
    return () => clearInterval(interval);
  });
</script>

<section id="recorder" tabindex="-1" aria-label="Recorder and player">
  <div class="deck">
    <div class="heading">
      <h2>Recorder</h2>
      <span class="format">WAV · 48 kHz · 16-bit</span>
    </div>
    <div class="folder">
      <input aria-label="Recording folder" title={directory || "Recording folder"}
        disabled={!controls.folder || loading} placeholder="Recording folder" spellcheck="false"
        bind:value={directory}
        onblur={() => { if (directory !== savedDirectory) void saveDirectory(); }}
        onkeydown={(e) => {
          if (e.key === "Escape") {
            directory = savedDirectory;
            folderError = "";
            e.currentTarget.blur();
          }
          if (e.key === "Enter") e.currentTarget.blur();
        }} />
      <button class="browse" aria-label="Choose recording folder" title="Choose recording folder"
        disabled={!controls.folder || loading} onclick={browse}>
        <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" aria-hidden="true">
          <path d="M1.5 13V3a.5.5 0 0 1 .5-.5h4l1.5 2h6a.5.5 0 0 1 .5.5v2M1.5 13 3 7h12l-1.5 6z"/>
        </svg>
      </button>
    </div>

    <div class="transport" class:recording={status.recording}>
      <button class="action" class:stop={status.recording}
        title={status.recording ? "Stop and save" : "Start a new stereo WAV in the recording folder"}
        aria-label={status.recording ? "Stop and save" : "Record"}
        disabled={!controls.record || loading} onclick={record}>
        <span class="led"></span>
        {pending === "save" ? "Saving" : pending === "record" ? "Starting" : status.recording ? "Stop" : "Record"}
      </button>
      <time>{recordingTime(status.elapsedMs)}</time>
      <span class="file" title={status.path ?? ""}>
        {status.path?.split("/").at(-1) ?? "Ready to record"}
      </span>
    </div>

    <div class="transport player" class:playing={status.playing}>
      <button class="action" class:stop={status.playing}
        title={status.playing ? "Stop playback" : status.playbackPath ? "Play loaded file" : "Load an audio file first"}
        aria-label={status.playing ? "Stop playback" : "Play"}
        disabled={!controls.play} onclick={() => recorder.play()}>
        <span class="led"></span>
        {pending === "play" ? "Starting" : pending === "stop" ? "Stopping" : status.playing ? "Stop" : "Play"}
      </button>
      <time>{recordingTime(status.playbackElapsedMs)}</time>
      <span class="file" title={status.playbackPath ?? ""}>
        {status.playbackPath?.split("/").at(-1) ?? "No file loaded"}
      </span>
    </div>
    <div class="files">
      <button disabled={!controls.open} onclick={() => recorder.run("open", ipc.openPlaybackFile)}>Open file…</button>
      <button disabled={!controls.last} title={status.lastRecordingPath ?? "No finished recording yet"}
        onclick={() => recorder.run("last", ipc.useLastRecording)}>Last recording</button>
    </div>
  </div>

  <div class="routing">
    <h3 title="Record from and play to the same buses">I/O</h3>
    <div class="routes" class:many={mixer.buses.length > 5}
      class:compact={mixer.buses.length === 5 || mixer.buses.length > 8}>
      {#each mixer.buses as bus (bus.id)}
        {@const on = selected.includes(bus.id)}
        {@const summary = busSummary(bus, mixer.strips, status.playing && on)}
        <button aria-pressed={on} aria-label={`Record and play through ${bus.id} · ${bus.label}`}
          title={`${bus.id} · ${bus.label}\n${summary}\nShift-click for this bus only`}
          disabled={!!pending} onclick={(e) => recorder.route(bus.id, e.shiftKey)}>
          {bus.id}
        </button>
      {:else}
        <span>—</span>
      {/each}
    </div>
  </div>

  <div class="info">
    {#if failure}
      <span role="alert" title={failure}>{failure}</span>
    {:else if IS_MOCK}
      Desktop app only
    {:else if !selected.length}
      {status.recording ? "Recording silence" : status.playing ? "Playing silently" : "No buses selected"} · {recorder.active ? "no buses selected" : "silence"}
    {:else if status.recording && status.playing}
      Recording includes playback{selected.length > 1 ? " · copies add together" : ""}
    {:else}
      <span title={selected.join(" + ")}>I/O · {selected.join(" + ")}</span>
    {/if}
  </div>
</section>

<style>
  #recorder {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 5px 9px;
    flex: none;
    padding: 8px 8px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-0);
    background: var(--bg-2);
    box-shadow: inset 0 1px 0 var(--hl-top);
    color: var(--text-2);
    font: 11px var(--ui);
  }
  .deck { display: grid; gap: 5px; grid-template-columns: minmax(0, 1fr); }
  .heading, .folder, .transport, .files { display: flex; align-items: center; min-width: 0; gap: 5px; }
  h2, h3 {
    font: 600 10px var(--ui);
    letter-spacing: 0.09em;
    text-transform: uppercase;
  }
  h2 { color: var(--text-1); }
  .format { margin-left: auto; font: 10px var(--mono); white-space: nowrap; }
  button, input {
    min-width: 0;
    height: 24px;
    padding: 0 7px;
    border-radius: 3px;
    font: 500 11px var(--ui);
    color: var(--text-1);
    border: 1px solid var(--border-1);
    background: var(--bg-3);
  }
  button {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    white-space: nowrap;
    box-shadow: inset 0 1px 0 var(--hl-top);
  }
  button:enabled:hover { background-color: var(--bg-4); border-color: var(--text-3); }
  button:disabled { opacity: 0.48; cursor: default; }
  input { flex: 1; border-color: var(--border-0); background: var(--bg-0); font-weight: 400; }
  input:disabled { color: var(--text-2); }
  .browse { padding: 0 6px; }
  .transport { --color: var(--mute); gap: 8px; }
  .action { flex: 0 0 74px; }
  .led { width: 8px; height: 8px; border-radius: 50%; background: var(--color); }
  .player { --color: var(--accent); }
  .player .led { border-radius: 0; clip-path: polygon(0 0, 100% 50%, 0 100%); }
  .stop .led { border-radius: 1px; clip-path: none; }
  .stop { border-color: var(--color); }
  .recording .stop { background: #411f25; }
  .playing .stop { background: var(--accent-glow); }
  time { font: 500 12px var(--mono); color: var(--text-1); }
  .recording time, [role="alert"] { color: #ff8d90; }
  .playing time { color: var(--accent); }
  .file, .info, .info span { white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
  .file, [role="alert"] { user-select: text; -webkit-user-select: text; }
  .files button { flex: 1; }
  .routing {
    text-align: center;
    border-left: 1px solid var(--border-0);
    padding-left: 8px;
  }
  .routes {
    margin-top: 5px;
    display: grid;
    grid-template-columns: 44px;
    gap: 4px;
    max-height: 112px;
    overflow-y: auto;
    overscroll-behavior-y: contain;
  }
  .routes.many { grid-template-columns: repeat(2, 35px); }
  .routes.compact button { height: 19px; }
  .routes button {
    height: 22px;
    display: block;
    padding: 0 2px;
    color: var(--text-2);
    font: 500 11px var(--mono);
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .routes button[aria-pressed="true"] {
    background: var(--accent-glow);
    border-color: var(--accent);
    color: var(--accent);
  }
  .info { grid-column: 1 / -1; height: 14px; font-size: 10px; line-height: 14px; }
  .info span { display: block; }
</style>
