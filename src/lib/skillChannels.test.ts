import { describe, expect, it } from "vitest";
import { CHANNEL_ORDER, channelCandidates, channelLabel, isKnownChannel } from "./skillChannels";

const skill = (source_type: string) => ({ source_type });

describe("channelCandidates", () => {
  const keys = (...types: string[]) => channelCandidates(types.map(skill)).map(({ key }) => key);

  it("lists what the skills hold, in the documented order", () => {
    expect(keys()).toEqual([]);
    expect(keys("skillssh", "local", "git", "import")).toEqual(["local", "import", "git", "skillssh"]);
  });

  it("appends channels outside that order, sorted, also one this build does not name", () => {
    expect(keys("zz-legacy", "well-known", "git")).toEqual(["git", "well-known", "zz-legacy"]);
  });

  it("counts the skills of each and ignores an empty source_type", () => {
    expect(channelCandidates(["git", "", "git"].map(skill))).toEqual([{ key: "git", count: 2 }]);
  });
});

describe("isKnownChannel", () => {
  it("knows the four channels the library can hold", () => {
    expect(CHANNEL_ORDER.every(isKnownChannel)).toBe(true);
  });

  it("does not claim the site channel is known", () => {
    expect(isKnownChannel("well-known")).toBe(false);
  });
});

describe("channelLabel", () => {
  const t = (key: string) => key;

  it("translates the channels this build knows", () => {
    expect(channelLabel(t, "git")).toBe("mySkills.sourceFilter.git");
    expect(channelLabel(t, "skillssh")).toBe("mySkills.sourceFilter.skillssh");
  });

  it("names the site channel instead of showing its source_type", () => {
    expect(channelLabel(t, "well-known")).toBe("mySkills.sourceFilter.website");
  });

  it("falls back to the raw value so an unknown channel still gets a row", () => {
    expect(channelLabel(t, "zz-legacy")).toBe("zz-legacy");
  });
});
