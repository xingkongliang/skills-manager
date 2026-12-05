import { useTranslation } from "react-i18next";
import { FolderTree } from "lucide-react";
import { channelLabel } from "../lib/skillChannels";
import type { SkillSourceCandidate } from "../lib/skillSource";
import { FilterMenu, FilterMenuEmpty, FilterMenuOption, FilterMenuSection } from "./FilterMenu";

/** Past this many locations the menu gets a search field. */
const SEARCHABLE_AT = 8;

interface Props {
  /** Channels to offer, already in display order — see channelsForSkills. */
  channels: string[];
  selectedChannels: ReadonlySet<string>;
  onToggleChannel: (channel: string) => void;
  /**
   * The locations on offer for the list being filtered — see `sourceCandidates`,
   * which must be computed before the location filter itself is applied.
   */
  candidates: SkillSourceCandidate[];
  selected: ReadonlySet<string>;
  onChange: (next: Set<string>) => void;
  /** Clears both the channel and the location filter. */
  onClear: () => void;
  className?: string;
}

/**
 * The Source filter: one menu for where a skill came from. "Type" is the
 * channel it was installed through (`source_type`); "Location" is the
 * repository, site or folder, of which a library can hold dozens. My Skills and
 * the drawer that adds skills to an Agent or a project both render this, so
 * picking a Source works the same in both.
 *
 * A channel this build does not name is shown as its raw `source_type` rather
 * than dropped, which would look like the filter cannot reach those skills.
 */
export function SourcePicker({
  channels,
  selectedChannels,
  onToggleChannel,
  candidates,
  selected,
  onChange,
  onClear,
  className,
}: Props) {
  const { t } = useTranslation();

  const toggle = (key: string) => {
    const next = new Set(selected);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    onChange(next);
  };

  return (
    <FilterMenu
      label={t("mySkills.sourcePicker.label")}
      icon={FolderTree}
      count={selectedChannels.size + selected.size}
      disabled={channels.length === 0 && candidates.length === 0}
      onClear={onClear}
      clearLabel={t("mySkills.sourcePicker.clear")}
      searchable={candidates.length > SEARCHABLE_AT}
      className={className}
    >
      {({ query }) => {
        const matches = (label: string) => !query || label.toLowerCase().includes(query);
        const shownChannels = channels
          .map((channel) => ({ channel, label: channelLabel(t, channel) }))
          .filter(({ label }) => matches(label));
        const shownCandidates = candidates
          .map((candidate) => ({
            ...candidate,
            label: candidate.label || t("mySkills.sourcePicker.unknownSource"),
          }))
          .filter(({ label }) => matches(label));

        if (shownChannels.length === 0 && shownCandidates.length === 0) {
          return <FilterMenuEmpty>{t("mySkills.filterMenu.noMatches")}</FilterMenuEmpty>;
        }
        return (
          <>
            {shownChannels.length > 0 && (
              <FilterMenuSection title={t("mySkills.sourcePicker.type")}>
                {shownChannels.map(({ channel, label }) => (
                  <FilterMenuOption
                    key={channel}
                    label={label}
                    checked={selectedChannels.has(channel)}
                    onToggle={() => onToggleChannel(channel)}
                  />
                ))}
              </FilterMenuSection>
            )}
            {shownCandidates.length > 0 && (
              <FilterMenuSection title={t("mySkills.sourcePicker.location")}>
                {shownCandidates.map((candidate) => (
                  <FilterMenuOption
                    key={candidate.key}
                    label={candidate.label}
                    count={candidate.count}
                    checked={selected.has(candidate.key)}
                    onToggle={() => toggle(candidate.key)}
                  />
                ))}
              </FilterMenuSection>
            )}
          </>
        );
      }}
    </FilterMenu>
  );
}
