import type { ActiveFilter } from "../components/ActiveFilterChips";
import { channelLabel } from "./skillChannels";
import { UNTAGGED_FILTER } from "./skillTags";

interface Args {
  t: (key: string) => string;
  channels: ReadonlySet<string>;
  onRemoveChannel: (channel: string) => void;
  sources: ReadonlySet<string>;
  /**
   * Label per location key. Build it from the whole library, not from the menu's
   * candidates: a picked location can drop out of the menu once a Type filter
   * excludes it, and its chip still needs a name.
   */
  sourceLabels: ReadonlyMap<string, string | null>;
  onRemoveSource: (key: string) => void;
  tags: ReadonlySet<string>;
  onRemoveTag: (tag: string) => void;
}

/**
 * The chips for every Source and Tags filter in force, in the order the menus
 * list them: Type, then Location, then Tags.
 */
export function activeFilterList({
  t,
  channels,
  onRemoveChannel,
  sources,
  sourceLabels,
  onRemoveSource,
  tags,
  onRemoveTag,
}: Args): ActiveFilter[] {
  return [
    ...[...channels].map((channel) => ({
      key: `channel:${channel}`,
      label: channelLabel(t, channel),
      onRemove: () => onRemoveChannel(channel),
    })),
    ...[...sources].map((key) => ({
      key: `source:${key}`,
      label: sourceLabels.get(key) || t("mySkills.sourcePicker.unknownSource"),
      onRemove: () => onRemoveSource(key),
    })),
    ...[...tags].map((tag) => ({
      key: `tag:${tag}`,
      label: tag === UNTAGGED_FILTER ? t("mySkills.tags.untagged") : tag,
      onRemove: () => onRemoveTag(tag),
    })),
  ];
}

/** How many skills carry each tag. */
export function countTags(skills: { tags: string[] }[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const skill of skills) {
    for (const tag of skill.tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
  }
  return counts;
}
