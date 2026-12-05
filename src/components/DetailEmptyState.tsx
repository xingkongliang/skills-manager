import type { LucideIcon } from "lucide-react";

export function DetailEmptyState({
  icon: Icon,
  text,
}: {
  icon?: LucideIcon;
  text: string;
}) {
  return (
    <div className="flex flex-col items-center gap-2 px-4 py-12 text-center">
      {Icon && <Icon className="h-5 w-5 text-faint" />}
      <p className="text-[13px] text-muted">{text}</p>
    </div>
  );
}

/** Blank space held while a document loads, so it appears without a flash of text. */
export function DetailLoadingState() {
  return <div aria-busy="true" className="flex-1" />;
}
