<script lang="ts">
  interface Option {
    value: string;
    label: string;
  }
  interface Props {
    label: string;
    value: string | null;
    display: string;
    options: Option[];
    onchange?: (value: string) => void;
    disabled?: boolean;
  }
  let { label, value, display, options, onchange, disabled = false }: Props = $props();
</script>

<div class="wrap">
  <!-- The native popup escapes scrolling racks and strip stacking contexts. -->
  <select
    aria-label={label}
    title={display}
    value={value ?? ""}
    {disabled}
    onchange={(event) => onchange?.(event.currentTarget.value)}
  >
    {#if !options.some((option) => option.value === value)}
      <option value={value ?? ""} disabled>{display}</option>
    {/if}
    {#each options as option (option.value)}
      <option value={option.value}>{option.label}</option>
    {/each}
  </select>
  <svg width="10" height="10" viewBox="0 0 10 10" fill="none" aria-hidden="true">
    <path d="m2.5 4 2.5 2.5L7.5 4" stroke="currentColor" stroke-width="1.25" />
  </svg>
</div>

<style>
  .wrap { position: relative; min-width: 0; }
  select {
    display: block;
    width: 100%;
    height: 22px;
    padding: 0 18px 0 6px;
    appearance: none;
    color-scheme: dark;
    background: var(--bg-3);
    border: 1px solid var(--border-0);
    border-radius: 2px;
    box-shadow: inset 0 1px 0 var(--hl-top);
    font: 11px var(--ui);
    color: var(--text-2);
    text-overflow: ellipsis;
    cursor: pointer;
  }
  select:hover:not(:disabled) { background: var(--bg-4); color: var(--text-1); }
  select:disabled { opacity: 0.5; cursor: default; }
  svg {
    position: absolute;
    right: 6px;
    top: 6px;
    pointer-events: none;
    color: var(--text-3);
  }
</style>
