import { describe, expect, it } from "vitest";
import { mockIpc } from "./mock";
import { busSummary, emptyRecorder, nextSelection, recordingMix, recordingTime, transportControls } from "./recording";
import type { BusId } from "./types";

describe("recording", () => {
  it("records without routes and requires a loaded file only for playback", () => {
    const s = emptyRecorder();
    expect(transportControls(s, false)).toEqual({ record: true, play: false, open: true, last: false, folder: true });
    s.recording = true;
    expect(transportControls(s, false)).toMatchObject({ record: true, folder: false, open: true });
    s.recording = false;
    s.lastRecordingPath = "/music/take.wav";
    expect(transportControls(s, false)).toMatchObject({ last: true, play: false });
    s.playbackPath = s.lastRecordingPath;
    expect(transportControls(s, false).play).toBe(true);
    s.playing = true;
    expect(transportControls(s, false)).toMatchObject({ record: true, play: true, open: false, last: false });
    s.recording = true;
    expect(transportControls(s, false)).toEqual({ record: true, play: true, open: false, last: false, folder: false });
    expect(Object.values(transportControls(s, true)).every((v) => !v)).toBe(true);
  });

  it("allows clearing the last shared route", () => {
    expect(nextSelection(["A2"], "A2", false)).toEqual([]);
  });

  it("combines A and B, removes a route, and can replace the whole selection at once", () => {
    const start: BusId[] = ["B1"];
    const both = nextSelection(start, "A3", false);
    expect(both).toEqual(["B1", "A3"]);
    expect(nextSelection(both, "B1", false)).toEqual(["A3"]);
    expect(nextSelection(both, "B12", true)).toEqual(["B12"]);
    expect(nextSelection(both, "A3", true)).toEqual(["A3"]);
    expect(start).toEqual(["B1"]);
  });

  it("shows direct playback even if no input strips feed the selected bus", async () => {
    const { strips, buses } = await mockIpc.getState();
    const empty = buses.find((bus) => bus.id === "B2")!;
    expect(busSummary(empty, strips, false)).toBe("No active inputs");
    expect(busSummary(empty, strips, true)).toBe("Player");
    empty.mute = true;
    expect(busSummary(empty, strips, true)).toBe("Muted");
    const a1 = buses.find((bus) => bus.id === "A1")!;
    expect(busSummary(a1, strips, true)).toContain("Music");
    expect(busSummary(a1, strips, true)).toContain("Player");
  });

  it("lists only inputs heard on the selected bus, including the effect of solo and mute", async () => {
    const { strips, buses } = await mockIpc.getState();
    const b1 = buses.find((b) => b.id === "B1");
    const mix = () => recordingMix("B1", b1, strips);
    expect(mix().inputs.map((s) => s.label)).toEqual(["Mic", "Music", "Chat"]);
    strips[0]!.mute = true;
    strips[3]!.solo = true;
    expect(mix().inputs.map((s) => s.label)).toEqual(["Music"]);
    strips[3]!.gainDb = -Infinity;
    expect(mix().warning).toContain("No active inputs");
    strips[3]!.gainDb = 0;
    strips[3]!.online = false;
    expect(mix().inputs).toHaveLength(0);
  });

  it("explains an empty, muted, silent or unavailable bus", async () => {
    const { strips, buses } = await mockIpc.getState();
    const b2 = buses.find((b) => b.id === "B2")!;
    const mix = () => recordingMix("B2", b2, strips);
    expect(mix().warning).toContain("Turn on B2");
    strips[2]!.routes.B2 = true;
    expect(mix().warning).toBe("");
    b2.mute = true;
    expect(mix().warning).toContain("Unmute B2");
    b2.mute = false;
    b2.gainDb = -72;
    expect(mix().warning).toContain("fader");
    b2.online = false;
    expect(mix().warning).toContain("unavailable");
  });

  it("shows hours for longer takes without wrapping at an hour", () => {
    expect(recordingTime(0)).toBe("00:00");
    expect(recordingTime(3599999)).toBe("59:59");
    expect(recordingTime(3601000)).toBe("01:00:01");
  });
});
