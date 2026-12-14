import type { BusId, BusState, RecorderStatus, StripState } from "./types";
import { FADER_MIN_DB } from "./utils/db";

export function emptyRecorder(): RecorderStatus {
  return {
    recording: false, buses: [], path: null, lastRecordingPath: null, elapsedMs: 0, error: null,
    playing: false, playbackPath: null, playbackElapsedMs: 0, playbackError: null,
  };
}

/** Transport readiness is independent of bus selection. A running deck can
 * always stop, including when its last route was just disconnected. */
export function transportControls(status: RecorderStatus, busy: boolean) {
  return {
    record: !busy,
    play: !busy && (status.playing || !!status.playbackPath),
    open: !busy && !status.playing,
    last: !busy && !status.playing && !!status.lastRecordingPath,
    folder: !busy && !status.recording,
  };
}

export function recordingTime(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  const parts = [Math.floor(seconds / 60) % 60, seconds % 60];
  if (seconds >= 3600) parts.unshift(Math.floor(seconds / 3600));
  return parts.map((n) => String(n).padStart(2, "0")).join(":");
}

/** Predict routing, not signal level. An idle app may still be routed correctly. */
export function recordingMix(bus: BusId, output: BusState | undefined, strips: StripState[]) {
  const routed = strips.filter((s) => s.routes[bus]);
  const solo = strips.some((s) => s.solo);
  const inputs = routed.filter((s) => s.online && !s.mute && (!solo || s.solo) && s.gainDb > FADER_MIN_DB + 1);
  let warning = "";
  if (!output?.online) warning = `${bus} is unavailable.`;
  else if (output.mute) warning = `Unmute ${bus} to record this mix.`;
  else if (output.gainDb <= FADER_MIN_DB + 1) warning = `Raise the ${bus} fader to record this mix.`;
  else if (!routed.length) warning = `Turn on ${bus} on the inputs you want to record.`;
  else if (!inputs.length) warning = "No active inputs. Check the device, mute, solo and fader settings.";
  return { inputs, warning };
}

/** One change is sent to the engine, including an exclusive live switch. */
export function nextSelection(selected: BusId[], id: BusId, exclusive: boolean): BusId[] {
  if (exclusive) return [id];
  return selected.includes(id) ? selected.filter((bus) => bus !== id) : [...selected, id];
}

/** These are routing hints, not a signal detector. Player audio bypasses input strips. */
export function busSummary(bus: BusState, strips: StripState[], playingHere: boolean): string {
  if (bus.mute) return "Muted";
  if (bus.gainDb <= FADER_MIN_DB + 1) return "Fader down";
  const names = recordingMix(bus.id, bus, strips).inputs.map((s) => s.label);
  if (playingHere) names.push("Player");
  return names.join(" · ") || "No active inputs";
}
