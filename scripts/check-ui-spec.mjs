#!/usr/bin/env node
// Enforces the greppable parts of the UI spec ("UI 风格规范" in AGENTS.md):
// radii and font sizes off their scales, colour literals in class
// names, and palette text colours that only read well in one theme. Each
// rule's message names the fix; exceptions carry their reason here.
import fs from 'node:fs';
import path from 'node:path';

// Agent icon cells are spec'd at rounded-[4px], and their initial-letter
// fallback needs a glyph smaller than the type scale.
const AGENT_ICON_CELLS = new Set([
  'src/components/AddSkillsSheet.tsx',
  'src/components/AgentControlSetupCard.tsx',
  'src/components/AgentToggleSection.tsx',
  'src/components/BatchSyncAgentDialog.tsx',
  'src/components/ProjectAgentDots.tsx',
  'src/components/SkillProjectsSection.tsx',
  'src/components/SyncDots.tsx',
]);
const ICON_GLYPH_SIZES = ['8px', '9px', '10px'];

// The other small square cells that sit beside agent icons share their 4px
// radius: the sidebar's nav, preset and project icons, and custom checkboxes.
const FOUR_PX_CELLS = new Set([
  ...AGENT_ICON_CELLS,
  'src/components/AddProjectDialog.tsx',
  'src/components/Sidebar.tsx',
  'src/components/SkillPickerRow.tsx',
]);

const RADIUS_EXCEPTIONS = {
  // Inline code inside a rendered SKILL.md is document typography.
  'src/components/SkillMarkdown.tsx': ['rounded'],
};

// 12px is the floor; 20px and 24px are heading roles only.
const TYPE_SCALE = ['12px', '13px', '14px', '16px', '20px', '24px'];
const FONT_SIZE_EXCEPTIONS = {
  // The device-login code the user reads and types into GitHub.
  'src/views/Backup.tsx': ['26px'],
};

const COLOUR_LITERAL_EXCEPTIONS = new Set([
  // The switch knob's drop shadow: a black alpha that reads the same in both themes.
  'src/components/ToggleSwitch.tsx',
]);

const RULES = [
  {
    // Bare rounded (4px), rounded-sm, rounded-2xl/3xl and arbitrary values are off the scale.
    pattern: /(?<![\w-])rounded(?:-(?:t|r|b|l|tl|tr|br|bl|s|e|ss|se|es|ee))?(?:-(?:sm|2xl|3xl|\[[^\]\s]+\]))?(?![\w-])/g,
    allowed: (file, match) =>
      (match === 'rounded-[4px]' && FOUR_PX_CELLS.has(file)) ||
      (RADIUS_EXCEPTIONS[file] ?? []).includes(match),
    fix: 'use the radius scale: rounded-xl 8px (cards, panels, dialogs), rounded-lg 6px (buttons, inputs), '
      + 'rounded-md 4px (icon buttons, segments, menu items, tags), rounded-full (dots, switches, avatars)',
  },
  {
    pattern: /\btext-(?:\[[\d.]+px\]|(?:xs|sm|base|lg|[2-9]?xl)\b)/g,
    allowed: (file, match) => {
      const size = match.match(/\[(.+)\]/)?.[1];
      return size !== undefined && (
        TYPE_SCALE.includes(size) ||
        (FONT_SIZE_EXCEPTIONS[file] ?? []).includes(size) ||
        (AGENT_ICON_CELLS.has(file) && ICON_GLYPH_SIZES.includes(size))
      );
    },
    fix: 'use a font-size step: text-[24px] page title, text-[20px] dialog title, text-[16px] subheading, '
      + 'text-[14px] card title, text-[13px] body, text-[12px] secondary and tags',
  },
  {
    pattern: /\[[^\]\s"'`]*(?:#[0-9a-fA-F]{3,8}\b|(?:rgba?|hsla?)\()[^\]\s"'`]*\]/g,
    allowed: (file) => COLOUR_LITERAL_EXCEPTIONS.has(file),
    fix: 'use a token class (bg-surface, text-muted, border-border-subtle, text-accent, ...) '
      + 'or a palette class with a dark: variant (ring-amber-500/15, shadow-overlay, ...)',
  },
  {
    // Hierarchy comes from size and weight, not decoration. 600 stays available
    // for scarce emphasis; heavier weights do not.
    pattern: /(?<![\w-])(?:uppercase|backdrop-blur(?:-[\w[\]]+)?|bg-(?:linear|radial)-gradient|bg-gradient-to-\w+|font-(?:bold|extrabold|black))(?![\w-])/g,
    allowed: () => false,
    stringsOnly: true,
    fix: 'drop the eyebrow, blur or gradient; use font-medium (or font-semibold sparingly) for emphasis',
  },
  {
    // Theme tokens are var() colours, so Tailwind 3 emits nothing for an
    // opacity modifier on them; palette colours only have steps of 5.
    pattern: /(?<![\w-])(?:[\w-]+:)*(?:bg|text|border|ring|outline|divide|from|to|via|placeholder)-(?:(?:accent|surface|background|bg-secondary|border|primary|secondary|tertiary|muted|faint|danger|diff)(?:-[a-z]+)*\/\d+|[a-z]+-\d{2,3}\/(?:\d*[1-46-9]))(?![\w.])/g,
    allowed: () => false,
    stringsOnly: true,
    fix: 'use a token that already carries its alpha (bg-accent-bg, border-accent-border, ...) '
      + 'or a palette opacity in steps of 5 (bg-amber-500/15)',
  },
];

// Text shades outside 500/600 only read well in one theme: 50–400 vanish on
// the light background, 700–950 on the dark one. They need a dark: partner in
// the same class string.
const PALETTE = 'slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|'
  + 'cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose';
const ONE_THEME_TEXT = new RegExp(
  `(?<![\\w:-])((?:[\\w-]+:)*)(text-(?:${PALETTE})-(?:50|[1-4]00|[7-9]00|950))\\b`,
  'g',
);
const DARK_TEXT = new RegExp(`\\bdark:(?:[\\w-]+:)*text-(?:${PALETTE})-\\d`);
const ONE_THEME_FIX = 'pair it with a dark: variant, e.g. text-amber-600 dark:text-amber-400, '
  + 'or use a 500/600 shade';

const files = fs
  .readdirSync('src', { recursive: true })
  .map((entry) => path.join('src', entry).split(path.sep).join('/'))
  .filter((file) => /\.(tsx?|css)$/.test(file));

const violations = [];
for (const file of files) {
  fs.readFileSync(file, 'utf8').split('\n').forEach((line, index) => {
    const at = `${file}:${index + 1}`;
    const literals = [...line.matchAll(/"[^"]*"|'[^']*'|`[^`]*`/g)].map(([text]) => text).join(' ');
    for (const rule of RULES) {
      for (const [match] of (rule.stringsOnly ? literals : line).matchAll(rule.pattern)) {
        if (!rule.allowed(file, match)) {
          violations.push(`${at}: ${match} — ${rule.fix}`);
        }
      }
    }
    for (const [literal] of line.matchAll(/"[^"]*"|'[^']*'|`[^`]*`/g)) {
      if (DARK_TEXT.test(literal)) continue;
      for (const [, variants, colour] of literal.matchAll(ONE_THEME_TEXT)) {
        if (!variants.includes('dark:')) {
          violations.push(`${at}: ${colour} — ${ONE_THEME_FIX}`);
        }
      }
    }
  });
}

if (violations.length > 0) {
  console.error(violations.join('\n'));
  console.error(`\n${violations.length} UI spec violation(s).`);
  process.exit(1);
}
console.log(`UI spec check passed (${files.length} files).`);
