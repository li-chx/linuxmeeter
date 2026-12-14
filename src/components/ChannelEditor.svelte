<script lang="ts">
  import { onMount, tick } from "svelte";
  import type { DeviceInfo, StripKind } from "../lib/types";

  interface Props {
    noun: "input" | "bus";
    kind: StripKind;
    existing?: { label: string };
    otherNames: string[];
    devices?: DeviceInfo[];
    renameHint?: string;
    removeDetail: string;
    removeNote?: string;
    onsave: (label: string, device?: string) => Promise<void>;
    onremove?: () => Promise<void>;
    onclose: (removed: boolean, added?: string) => void;
  }

  let { noun, kind, existing, otherNames, devices = [], renameHint, removeDetail, removeNote, onsave, onremove, onclose }: Props = $props();
  let dialog: HTMLDialogElement;
  let nameInput = $state<HTMLInputElement>();
  let keepButton = $state<HTMLButtonElement>();
  let label = $state("");
  let device = $state("");
  let confirming = $state(false);
  let attempted = $state(false);
  let pending = $state(false);
  let error = $state("");
  let removed = false;
  let added: string | undefined;

  let prefix = $derived(noun === "input" ? "strip" : "bus");
  let name = $derived(label.trim());
  let chooseDevice = $derived(!existing && kind === "hardware");
  let nameIssue = $derived.by(() => {
    if (!name) return `Enter a name for this ${noun}.`;
    if (/\p{Cc}/u.test(name)) return "Remove control characters from the name.";
    if (Array.from(name).length > 48) return "Use 48 characters or fewer.";
    if (name !== existing?.label && otherNames.some((other) => other.trim() === name)) {
      return noun === "bus" ? "A bus already uses this name." : "An input already uses this name.";
    }
    return "";
  });

  onMount(() => {
    label = existing?.label ?? "";
    dialog.showModal();
    nameInput?.focus();
    nameInput?.select();
  });

  async function confirmRemoval() {
    error = "";
    confirming = true;
    await tick();
    keepButton?.focus();
  }

  async function backToEdit() {
    error = "";
    confirming = false;
    await tick();
    nameInput?.focus();
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (pending) return;
    error = "";
    if (!confirming) {
      attempted = true;
      if (nameIssue) {
        nameInput?.focus();
        return;
      }
      if (chooseDevice && (device || noun === "bus") && !devices.some((d) => d.nodeName === device)) {
        error = noun === "bus" ? "Select an available output device." : "Select an available input device.";
        return;
      }
    }

    pending = true;
    try {
      if (confirming && onremove) {
        await onremove();
        removed = true;
      } else if (!existing || name !== existing.label) {
        await onsave(name, device || undefined);
        if (!existing) added = name;
      }
      dialog.close();
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      pending = false;
    }
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby={`${prefix}-editor-heading`}
  aria-describedby={confirming ? `${prefix}-remove-message` : undefined}
  onclose={() => onclose(removed, added)}
  oncancel={(e) => { if (pending) e.preventDefault(); }}
>
  <form onsubmit={submit} aria-busy={pending}>
    {#if confirming && existing}
      <h2 id={`${prefix}-editor-heading`}>Remove {noun}?</h2>
      <div id={`${prefix}-remove-message`}>
        <p>Remove <strong>{existing.label}</strong> {removeDetail}?</p>
        {#if removeNote}<p id={`${prefix}-remove-default`} class="hint">{removeNote}</p>{/if}
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <footer>
        <button type="button" class="secondary" disabled={pending} bind:this={keepButton} onclick={backToEdit}>Keep {noun}</button>
        <button type="submit" class="danger" disabled={pending}>{pending ? "Removing…" : `Remove ${noun}`}</button>
      </footer>
    {:else}
      <h2 id={`${prefix}-editor-heading`}>{existing ? "Edit" : "Add"} {kind} {noun}</h2>
      <label class="field" for={`${prefix}-name`}>{noun === "bus" ? "Bus" : "Input"} name</label>
      <input
        id={`${prefix}-name`}
        bind:this={nameInput}
        bind:value={label}
        autocomplete="off"
        spellcheck="false"
        aria-invalid={attempted && !!nameIssue}
        aria-describedby={attempted && nameIssue ? `${prefix}-name-error` : undefined}
        disabled={pending}
        oninput={() => (error = "")}
      />
      {#if attempted && nameIssue}<p id={`${prefix}-name-error`} class="error" role="alert">{nameIssue}</p>{/if}
      {#if existing && renameHint}<p class="hint">{renameHint}</p>{/if}
      {#if chooseDevice}
        <label class="field" for={`${prefix}-source`}>{noun === "bus" ? "Output" : "Input"} device</label>
        <select id={`${prefix}-source`} bind:value={device} onchange={() => (error = "")} disabled={pending}>
          <option value="" disabled={noun === "bus"}>
            {noun === "input" ? "Unassigned" : devices.length ? "Select an output…" : "No output devices available"}
          </option>
          {#each devices as d (d.nodeName)}
            <option value={d.nodeName}>{d.description || d.nodeName}</option>
          {/each}
        </select>
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <footer>
        {#if onremove}
          <button type="button" class="remove" disabled={pending} onclick={confirmRemoval}>Remove…</button>
        {/if}
        <button type="button" class="secondary" disabled={pending} onclick={() => dialog.close()}>Cancel</button>
        <button type="submit" class="primary" disabled={pending || (chooseDevice && noun === "bus" && !devices.length)}>
          {pending ? "Saving…" : existing ? "Save" : `Add ${noun}`}
        </button>
      </footer>
    {/if}
  </form>
</dialog>

<style>
  dialog {
    position: fixed;
    inset: 0;
    margin: auto;
    width: min(340px, calc(100% - 24px));
    max-height: calc(100% - 24px);
    overflow: auto;
    padding: 18px;
    border: 1px solid var(--border-1);
    border-radius: 6px;
    background: var(--bg-2);
    color: var(--text-1);
    color-scheme: dark;
    box-shadow: 0 12px 48px #0008, inset 0 1px 0 var(--hl-top);
  }
  dialog::backdrop { background: #06070aad; }
  h2 {
    font-size: 16px;
    font-weight: 600;
    margin-bottom: 16px;
  }
  .field {
    display: block;
    color: var(--text-2);
    font-size: 12px;
    margin: 12px 0 5px;
  }
  input, select {
    display: block;
    width: 100%;
    height: 34px;
    border: 1px solid var(--border-1);
    border-radius: 3px;
    background: var(--bg-0);
    color: var(--text-1);
    font: inherit;
    padding: 0 8px;
  }
  p {
    font-size: 12px;
    line-height: 1.5;
    overflow-wrap: anywhere;
    color: var(--text-2);
  }
  .hint { margin-top: 8px; }
  .error { margin-top: 7px; color: #ff8d90; }
  footer {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    flex-wrap: wrap;
    gap: 7px;
    margin-top: 20px;
  }
  button {
    min-height: 30px;
    padding: 4px 11px;
    border: 1px solid transparent;
    border-radius: 3px;
    font-size: 12px;
    font-weight: 600;
  }
  .secondary { border-color: var(--border-1); background: var(--bg-3); }
  .primary { background: var(--accent); color: var(--on-accent); }
  .danger { background: var(--mute); color: var(--bg-0); }
  .remove { color: #ff8d90; margin-right: auto; padding-left: 0; }
  button:hover { filter: brightness(1.15); }
  button:disabled, select:disabled { opacity: 0.55; cursor: default; }
</style>
