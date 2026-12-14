<script lang="ts">
  import DeviceSelect from "./DeviceSelect.svelte";

  interface Option {
    value: string;
    label: string;
  }
  interface Props {
    label: string;
    onedit?: () => void;
    busBadge?: string;
    deviceValue: string | null;
    deviceDisplay: string;
    deviceOptions: Option[];
    ondevicechange?: (value: string) => void;
    deviceDisabled?: boolean;
  }
  let { label, onedit, busBadge, deviceValue, deviceDisplay, deviceOptions, ondevicechange, deviceDisabled }: Props = $props();
  let fullName = $derived(busBadge ? `${busBadge} ${label}` : label);
</script>

<div class="head">
  <div class="nrow" class:bus={!!busBadge}>
    {#if busBadge}<span class="busid">{busBadge}</span>{/if}
    {#if onedit}
      <button class="edit" data-edit aria-label={`Edit ${fullName}`} title={`Edit ${fullName}`} onclick={onedit}>
        <span class="name">{label}</span>
        <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="m9.8 3.5 2.7 2.7M3 13l.7-3.4 7.9-7.9a1 1 0 0 1 1.4 0L14.3 3a1 1 0 0 1 0 1.4l-7.9 7.9L3 13Z"
            stroke="currentColor" stroke-linejoin="round" stroke-linecap="round" stroke-width="1.3" />
        </svg>
      </button>
    {:else}
      <div class="name" title={label}>{label}</div>
    {/if}
  </div>
  <DeviceSelect
    label={`Device for ${fullName}`}
    value={deviceValue}
    display={deviceDisplay}
    options={deviceOptions}
    onchange={ondevicechange}
    disabled={deviceDisabled}
  />
</div>

<style>
  .head {
    container-type: inline-size;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .nrow {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
  }
  .edit {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    width: 100%;
    min-width: 0;
    text-align: left;
    color: var(--text-2);
  }
  .edit svg { flex: none; }
  .edit:hover, .edit:focus-visible { color: var(--accent); }
  .busid {
    font: 600 10px var(--mono);
    letter-spacing: 0.08em;
    color: var(--accent);
  }
  .name {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* On narrow buses the ID and pencil get their own line, leaving the
     entire strip width for labels such as Headphones or Stream Mic. */
  @container (max-width: 105px) {
    .bus { position: relative; }
    .bus .busid { position: absolute; top: 0; left: 0; pointer-events: none; }
    .bus .edit { flex-direction: column-reverse; align-items: flex-end; gap: 3px; }
    .bus .name { width: 100%; font-size: 11px; }
  }
</style>
