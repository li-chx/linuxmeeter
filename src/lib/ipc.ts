/** The ONLY file that talks to the backend. Everything else imports `ipc`.
 *
 * In a browser (no Tauri runtime) or with VITE_MOCK=1 the mock backend is
 * used, so `pnpm dev` gives a fully animated console for design iteration.
 */
import type {
  AppState, BusId, CompParams, EqParams, GateParams, LimiterParams, MeterFrame,
  RecorderStatus, BusKind, StripKind,
} from "./types";
import { mockIpc } from "./mock";
import { FADER_MIN_DB } from "./utils/db";

export type Target = { strip: number } | { bus: BusId };

export interface Ipc {
  getState(): Promise<AppState>;
  addStrip(kind: StripKind, label: string, hwKey?: string): Promise<void>;
  renameStrip(stripId: number, label: string): Promise<void>;
  removeStrip(stripId: number): Promise<void>;
  addBus(kind: BusKind, label: string, hwKey?: string): Promise<void>;
  renameBus(bus: BusId, label: string): Promise<void>;
  removeBus(bus: BusId): Promise<void>;
  getRecordingDirectory(): Promise<string>;
  setRecordingDirectory(directory: string): Promise<string>;
  chooseRecordingDirectory(): Promise<string | null>;
  startRecording(buses: BusId[]): Promise<RecorderStatus>;
  stopRecording(): Promise<RecorderStatus>;
  setMediaRoutes(buses: BusId[]): Promise<RecorderStatus>;
  openPlaybackFile(): Promise<RecorderStatus | null>;
  useLastRecording(): Promise<RecorderStatus>;
  startPlayback(buses: BusId[]): Promise<RecorderStatus>;
  stopPlayback(): Promise<RecorderStatus>;
  recorderStatus(): Promise<RecorderStatus>;
  setGain(target: Target, db: number): Promise<void>;
  setMute(target: Target, mute: boolean): Promise<void>;
  setSolo(stripId: number, solo: boolean): Promise<void>;
  setRoute(stripId: number, bus: BusId, on: boolean): Promise<void>;
  setGateParams(stripId: number, params: GateParams): Promise<void>;
  setCompParams(stripId: number, params: CompParams): Promise<void>;
  setEqParams(stripId: number, params: EqParams): Promise<void>;
  setLimiterParams(bus: BusId, params: LimiterParams): Promise<void>;
  setStripDevice(stripId: number, hwKey: string): Promise<void>;
  setBusTarget(bus: BusId, hwKey: string): Promise<void>;
  setDefaultOutput(on: boolean): Promise<void>;
  getAutostart(): Promise<boolean>;
  setAutostart(on: boolean): Promise<void>;
  /** Subscribe to meter frames; returns unsubscribe. */
  onMeters(cb: (frame: MeterFrame) => void): () => void;
  /** Backend-initiated state changes (device hotplug, external volume change…). */
  onStateChanged(cb: (state: AppState) => void): () => void;
}

export const IS_TAURI = "__TAURI_INTERNALS__" in window;
export const IS_MOCK = !!import.meta.env.VITE_MOCK || !IS_TAURI;

function tauriIpc(): Ipc {
  // Dynamic import keeps @tauri-apps/api out of the browser mock path.
  const core = import("@tauri-apps/api/core");
  const event = import("@tauri-apps/api/event");
  const invoke = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> =>
    (await core).invoke<T>(cmd, args);

  return {
    getState: () => invoke("get_state"),
    addStrip: (kind, label, hwKey) => invoke("add_strip", { kind, label, hwKey }),
    renameStrip: (stripId, label) => invoke("rename_strip", { stripId, label }),
    removeStrip: (stripId) => invoke("remove_strip", { stripId }),
    addBus: (kind, label, hwKey) => invoke("add_bus", { kind, label, hwKey }),
    renameBus: (bus, label) => invoke("rename_bus", { bus, label }),
    removeBus: (bus) => invoke("remove_bus", { bus }),
    getRecordingDirectory: () => invoke("get_recording_directory"),
    setRecordingDirectory: (directory) => invoke("set_recording_directory", { directory }),
    chooseRecordingDirectory: () => invoke("choose_recording_directory"),
    startRecording: (buses) => invoke("start_recording", { buses }),
    stopRecording: () => invoke("stop_recording"),
    setMediaRoutes: (buses) => invoke("set_media_routes", { buses }),
    openPlaybackFile: () => invoke("open_playback_file"),
    useLastRecording: () => invoke("use_last_recording"),
    startPlayback: (buses) => invoke("start_playback", { buses }),
    stopPlayback: () => invoke("stop_playback"),
    recorderStatus: () => invoke("recorder_status"),
    // JSON turns -Infinity into null. Send the engine's silent fader value
    // so the recorded mix and the UI agree when a fader hits the floor.
    setGain: (target, db) => invoke("set_gain", { target, db: db === -Infinity ? FADER_MIN_DB : db }),
    setMute: (target, mute) => invoke("set_mute", { target, mute }),
    setSolo: (stripId, solo) => invoke("set_solo", { stripId, solo }),
    setRoute: (stripId, bus, on) => invoke("set_route", { stripId, bus, on }),
    setGateParams: (stripId, params) => invoke("set_gate_params", { stripId, params }),
    setCompParams: (stripId, params) => invoke("set_comp_params", { stripId, params }),
    setEqParams: (stripId, params) => invoke("set_eq_params", { stripId, params }),
    setLimiterParams: (bus, params) => invoke("set_limiter_params", { bus, params }),
    setStripDevice: (stripId, hwKey) => invoke("set_strip_device", { stripId, hwKey }),
    setBusTarget: (bus, hwKey) => invoke("set_bus_target", { bus, hwKey }),
    setDefaultOutput: (on) => invoke("set_default_output", { on }),
    getAutostart: () => invoke("get_autostart"),
    setAutostart: (on) => invoke("set_autostart", { on }),
    onMeters: (cb) => {
      const un = event.then((e) => e.listen<MeterFrame>("meters", (ev) => cb(ev.payload)));
      return () => void un.then((f) => f());
    },
    onStateChanged: (cb) => {
      const un = event.then((e) => e.listen<AppState>("state_changed", (ev) => cb(ev.payload)));
      return () => void un.then((f) => f());
    },
  };
}

export const ipc: Ipc = IS_MOCK ? mockIpc : tauriIpc();
