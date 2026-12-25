/**
 * Which Channels to offer as a filter, and in what order.
 *
 * The drawer that adds skills to an Agent or a project and My Skills both filter
 * the same library by Channel (`source_type`), so they share this: one order,
 * one rule for channels the list does not know about, no drift between the two.
 */

/** The channels this build knows, in the order they are shown. */
export const CHANNEL_ORDER = ["local", "import", "git", "skillssh"] as const;

export type KnownChannel = (typeof CHANNEL_ORDER)[number];

export function isKnownChannel(channel: string): channel is KnownChannel {
  return (CHANNEL_ORDER as readonly string[]).includes(channel);
}

/**
 * Channels outside the fixed order that still have a name: `well-known` is a
 * skill installed from a website.
 */
const EXTRA_CHANNEL_LABELS: Record<string, string> = {
  "well-known": "mySkills.sourceFilter.website",
};

/**
 * What to call a Channel in the UI. A channel this build does not name at all
 * is shown as its raw `source_type` rather than hidden, so the filter still
 * reaches those skills and the user can see what they are called.
 */
export function channelLabel(
  t: (key: string) => string,
  channel: string
): string {
  if (isKnownChannel(channel)) return t(`mySkills.sourceFilter.${channel}`);
  const named = EXTRA_CHANNEL_LABELS[channel];
  return named ? t(named) : channel;
}

/**
 * The channels a list of skills holds, with how many: the known ones first, in
 * their order, then any other (`well-known` today), sorted.
 */
export function channelCandidates(skills: { source_type: string }[]): { key: string; count: number }[] {
  const counts = new Map<string, number>();
  for (const { source_type } of skills) {
    if (source_type) counts.set(source_type, (counts.get(source_type) ?? 0) + 1);
  }
  const extra = [...counts.keys()].filter((channel) => !isKnownChannel(channel)).sort();
  return [...CHANNEL_ORDER, ...extra]
    .filter((channel) => counts.has(channel))
    .map((key) => ({ key, count: counts.get(key)! }));
}
