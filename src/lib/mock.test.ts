import { expect, it } from "vitest";
import { mockIpc } from "./mock";

it("carries output edits through the rack, routing matrix and new inputs", async () => {
  const initial = await mockIpc.getState();
  const output = initial.devices.find((device) => device.mediaClass === "Audio/Sink")!;
  await expect(mockIpc.addBus("hardware", "Stage")).rejects.toThrow("output device");
  await mockIpc.addBus("virtual", "Remote");
  await mockIpc.addBus("hardware", "Stage", output.nodeName);
  const expanded = await mockIpc.getState();
  expect(expanded.buses.map((b) => b.id)).toEqual(["A1", "A2", "A3", "B1", "B2", "B3"]);
  expect(expanded.strips.every((s) => !s.routes.A3 && !s.routes.B3)).toBe(true);

  const input = expanded.strips[0]!.id;
  await mockIpc.setRoute(input, "B3", true);
  await mockIpc.renameBus("B3", "Remote feed");
  const renamed = await mockIpc.getState();
  expect(renamed.buses.find((b) => b.id === "B3")?.label).toBe("Remote feed");
  expect(renamed.strips[0]!.routes.B3).toBe(true);
  await mockIpc.removeBus("B3");
  await mockIpc.removeBus("A1");
  await mockIpc.addBus("virtual", "New feed");
  await mockIpc.addStrip("virtual", "Browser");
  const final = await mockIpc.getState();
  expect(final.buses.map((b) => b.id)).toEqual(["A2", "A3", "B1", "B2", "B4"]);
  for (const strip of final.strips) {
    expect(Object.keys(strip.routes).sort()).toEqual(["A2", "A3", "B1", "B2", "B4"]);
  }
  expect(Object.values(final.strips.at(-1)!.routes).some(Boolean)).toBe(false);
});
