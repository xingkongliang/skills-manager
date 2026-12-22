import { expect, it } from "vitest";
import { singleFlight } from "./singleFlight";

it("gives everyone who asked during a run one more run, started after it", async () => {
  const finish: (() => void)[] = [];
  const load = singleFlight(() => new Promise((resolve) => finish.push(resolve)));
  const settled: string[] = [];
  const ask = (name: string) => load().then(() => settled.push(name));
  const tick = () => new Promise((resolve) => setTimeout(resolve));

  void ask("first");
  void ask("second");
  void ask("third");
  expect(finish).toHaveLength(1);

  finish[0]();
  await tick();
  expect(settled).toEqual(["first"]);
  expect(finish).toHaveLength(2);

  finish[1]();
  await tick();
  expect(settled).toEqual(["first", "second", "third"]);

  void ask("later");
  expect(finish).toHaveLength(3);
});

it("goes on after a run that failed", async () => {
  let runs = 0;
  const load = singleFlight(async () => {
    if (++runs === 1) throw new Error("failed");
  });
  const first = load();
  const second = load();
  await expect(first).rejects.toThrow("failed");
  await second;
  expect(runs).toBe(2);
});
