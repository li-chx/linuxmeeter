<script lang="ts">
  import { mixer } from "../lib/state/mixer.svelte";
  import type { BusKind, BusState } from "../lib/types";
  import ChannelEditor from "./ChannelEditor.svelte";

  interface Props {
    kind: BusKind;
    bus?: BusState;
    onclose: (removed: boolean, added?: string) => void;
  }
  let { kind, bus, onclose }: Props = $props();
</script>

<ChannelEditor noun="bus" {kind} existing={bus}
  otherNames={mixer.buses.filter((b) => b.id !== bus?.id).map((b) => b.label)}
  devices={mixer.devices.filter((d) => d.mediaClass === "Audio/Sink")}
  renameHint="Renaming this bus may briefly interrupt its audio."
  removeDetail="and its input routes from this profile"
  onsave={(label, device) => bus ? mixer.renameBus(bus.id, label) : mixer.addBus(kind, label, device)}
  onremove={bus && (() => mixer.removeBus(bus!.id))}
  {onclose}
/>
