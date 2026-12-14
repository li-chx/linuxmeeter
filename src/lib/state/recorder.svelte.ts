import { ipc, IS_MOCK } from "../ipc";
import { emptyRecorder, nextSelection, transportControls } from "../recording";
import type { BusId, RecorderStatus } from "../types";
import { mixer } from "./mixer.svelte";

export function message(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

class RecorderStore {
  status = $state(emptyRecorder());
  pending = $state("");
  error = $state("");
  active = $derived(this.status.recording || this.status.playing);
  controls = $derived(transportControls(this.status, IS_MOCK || !!this.pending));
  // Bus IDs are never recycled. A deleted idle route cannot be sent on the next start.
  #selection = $state<BusId[]>([]);
  buses = $derived(this.#selection.filter((id) => mixer.bus(id)));
  #version = 0;

  #apply(result: RecorderStatus) {
    this.status = result;
    if (result.recording || result.playing) this.#selection = result.buses;
  }

  async refresh() {
    if (this.pending) return;
    const current = ++this.#version;
    try {
      const latest = await ipc.recorderStatus();
      if (current === this.#version) this.#apply(latest);
    } catch (cause) {
      if (current === this.#version) this.error = message(cause);
    }
  }

  // Serialize transport controls and discard any older polling result.
  async run(name: string, operation: () => Promise<RecorderStatus | null>) {
    if (this.pending) return;
    this.pending = name;
    this.#version++;
    this.error = "";
    try {
      const result = await operation();
      if (result) this.#apply(result);
    } catch (cause) {
      this.error = message(cause);
    } finally {
      this.pending = "";
    }
  }

  route(id: BusId, exclusive: boolean) {
    if (this.pending) return;
    const next = nextSelection(this.buses, id, exclusive);
    if (this.active) return this.run("route", () => ipc.setMediaRoutes(next));
    this.#selection = next;
  }

  stopRecording() {
    return this.run("save", ipc.stopRecording);
  }

  play() {
    if (this.status.playing) return this.run("stop", ipc.stopPlayback);
    return this.run("play", () => ipc.startPlayback(this.buses));
  }
}

export const recorder = new RecorderStore();
