<script lang="ts">
  import { mixer } from "../lib/state/mixer.svelte";
  import type { StripKind, StripState } from "../lib/types";
  import ChannelEditor from "./ChannelEditor.svelte";

  interface Props {
    kind: StripKind;
    strip?: StripState;
    onclose: (removed: boolean, added?: string) => void;
  }
  let { kind, strip, onclose }: Props = $props();
  let virtual = $derived(mixer.strips.filter((s) => s.kind === "virtual"));
  let removeNote = $derived.by(() => {
    if (!strip || !mixer.takeDefaultOutput || virtual[0]?.id !== strip.id) return;
    return virtual[1] ? `DEFAULT OUT will switch to ${virtual[1].label}.` : "DEFAULT OUT will turn off.";
  });
</script>

<ChannelEditor noun="input" {kind} existing={strip}
  otherNames={mixer.strips.filter((s) => s.id !== strip?.id).map((s) => s.label)}
  devices={mixer.devices.filter((d) => d.mediaClass === "Audio/Source")}
  renameHint={kind === "virtual" ? "Renaming this input may briefly interrupt its playback." : undefined}
  removeDetail="and its routing and effects from this profile" {removeNote}
  onsave={(label, device) => strip ? mixer.renameStrip(strip.id, label) : mixer.addStrip(kind, label, device)}
  onremove={strip && (() => mixer.removeStrip(strip!.id))}
  {onclose}
/>
