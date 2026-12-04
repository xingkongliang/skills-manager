// WebKit before Safari 16.4 rejects the lookbehind regex in remark-gfm (#613).
export const SUPPORTS_LOOKBEHIND = (() => {
  try {
    new RegExp("(?<=a)b");
    return true;
  } catch {
    return false;
  }
})();

export interface TextCodec {
  bom: boolean;
  eol: "\n" | "\r\n";
}

const BOM = String.fromCharCode(0xfeff);

export function decodeText(raw: string): { text: string; codec: TextCodec } {
  const bom = raw.startsWith(BOM);
  const body = bom ? raw.slice(1) : raw;
  const crlf = (body.match(/\r\n/g) ?? []).length;
  const lf = (body.match(/\n/g) ?? []).length - crlf;
  return {
    text: body.replace(/\r\n/g, "\n"),
    codec: { bom, eol: crlf > 0 && crlf >= lf ? "\r\n" : "\n" },
  };
}

export function encodeText(text: string, codec: TextCodec): string {
  const body = codec.eol === "\r\n" ? text.replace(/\r?\n/g, "\r\n") : text;
  return codec.bom ? `${BOM}${body}` : body;
}

/** Returns the length of the leading YAML block, including its delimiters. */
export function frontmatterLength(content: string): number {
  const opening = /^---\r?\n/.exec(content);
  if (!opening) return 0;
  const rest = content.slice(opening[0].length);
  const closing = /(?:^|\n)---(?:\r?\n|$)/.exec(rest);
  if (!closing) return 0;
  return opening[0].length + closing.index + closing[0].length;
}

export function splitFrontmatter(content: string): { frontmatter: string; body: string } {
  const length = frontmatterLength(content);
  return { frontmatter: content.slice(0, length), body: content.slice(length) };
}

export interface FrontmatterField {
  key: string;
  value: string;
}

export interface EditableFrontmatterField {
  index: number;
  key: string;
  /** Decoded scalar value for editable fields, or raw YAML text for complex fields. */
  value: string;
  complex: boolean;
  /** 0-based inclusive line range within the frontmatter inner lines. */
  startLine: number;
  endLine: number;
  inlineComment: string;
}

export interface ParsedFrontmatter {
  hasFrontmatter: boolean;
  fields: EditableFrontmatterField[];
}

interface RawLine {
  text: string;
  eol: string;
}

function splitLinesWithEol(text: string): RawLine[] {
  const lines: RawLine[] = [];
  let i = 0;
  while (i < text.length) {
    const lf = text.indexOf("\n", i);
    if (lf === -1) {
      lines.push({ text: text.slice(i), eol: "" });
      break;
    }
    if (lf > i && text[lf - 1] === "\r") {
      lines.push({ text: text.slice(i, lf - 1), eol: "\r\n" });
    } else {
      lines.push({ text: text.slice(i, lf), eol: "\n" });
    }
    i = lf + 1;
  }
  return lines;
}

function detectEol(text: string): "\r\n" | "\n" {
  const crlf = (text.match(/\r\n/g) ?? []).length;
  const lf = (text.match(/\n/g) ?? []).length - crlf;
  return crlf > 0 && crlf >= lf ? "\r\n" : "\n";
}

function splitDocumentFrontmatter(doc: string): {
  bom: string;
  eol: "\r\n" | "\n";
  hasFrontmatter: boolean;
  openLine: RawLine | null;
  innerLines: RawLine[];
  closeLine: RawLine | null;
  body: string;
} {
  const bom = doc.startsWith(BOM) ? BOM : "";
  const content = bom ? doc.slice(1) : doc;
  const eol = detectEol(content);
  const fmLen = frontmatterLength(content);
  if (fmLen === 0) {
    return { bom, eol, hasFrontmatter: false, openLine: null, innerLines: [], closeLine: null, body: content };
  }
  const fmLines = splitLinesWithEol(content.slice(0, fmLen));
  return {
    bom,
    eol: fmLines[0]?.eol === "\r\n" ? "\r\n" : eol,
    hasFrontmatter: true,
    openLine: fmLines[0],
    innerLines: fmLines.slice(1, fmLines.length - 1),
    closeLine: fmLines[fmLines.length - 1],
    body: content.slice(fmLen),
  };
}

function reassembleDocument(parts: {
  bom: string;
  openLine: RawLine;
  innerLines: RawLine[];
  closeLine: RawLine;
  body: string;
}): string {
  const fm = [parts.openLine, ...parts.innerLines, parts.closeLine].map((line) => line.text + line.eol).join("");
  return parts.bom + fm + parts.body;
}

function unescapeDoubleQuotedYaml(raw: string): string {
  let out = "";
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i];
    if (ch !== "\\" || i + 1 >= raw.length) {
      out += ch;
      continue;
    }
    const next = raw[i + 1];
    i += 1;
    switch (next) {
      case "0": out += "\0"; break;
      case "a": out += "\u0007"; break;
      case "b": out += "\b"; break;
      case "t":
      case "\t": out += "\t"; break;
      case "n": out += "\n"; break;
      case "v": out += "\v"; break;
      case "f": out += "\f"; break;
      case "r": out += "\r"; break;
      case "e": out += "\u001b"; break;
      case " ": out += " "; break;
      case '"': out += '"'; break;
      case "/": out += "/"; break;
      case "\\": out += "\\"; break;
      case "x": {
        const hex = raw.slice(i + 1, i + 3);
        if (/^[0-9a-fA-F]{2}$/.test(hex)) {
          out += String.fromCharCode(parseInt(hex, 16));
          i += 2;
        } else {
          out += `\\x`;
        }
        break;
      }
      case "u": {
        const hex = raw.slice(i + 1, i + 5);
        if (/^[0-9a-fA-F]{4}$/.test(hex)) {
          out += String.fromCharCode(parseInt(hex, 16));
          i += 4;
        } else {
          out += `\\u`;
        }
        break;
      }
      case "U": {
        const hex = raw.slice(i + 1, i + 9);
        if (/^[0-9a-fA-F]{8}$/.test(hex)) {
          out += String.fromCodePoint(parseInt(hex, 16));
          i += 8;
        } else {
          out += `\\U`;
        }
        break;
      }
      default:
        out += next;
        break;
    }
  }
  return out;
}

function parseSingleLineYamlScalar(rawRest: string): { complex: boolean; value: string; inlineComment: string } {
  const trimmed = rawRest.trim();
  if (trimmed === "") return { complex: false, value: "", inlineComment: "" };
  if (trimmed.startsWith("#")) return { complex: false, value: "", inlineComment: ` ${trimmed}` };

  if (trimmed.startsWith('"')) {
    let closeIdx = -1;
    for (let i = 1; i < trimmed.length; i += 1) {
      if (trimmed[i] === "\\") {
        i += 1;
        continue;
      }
      if (trimmed[i] === '"') {
        closeIdx = i;
        break;
      }
    }
    if (closeIdx === -1) return { complex: true, value: trimmed, inlineComment: "" };
    const after = trimmed.slice(closeIdx + 1);
    if (!/^[ \t]*(?:#.*)?$/.test(after)) return { complex: true, value: trimmed, inlineComment: "" };
    return { complex: false, value: unescapeDoubleQuotedYaml(trimmed.slice(1, closeIdx)), inlineComment: after };
  }

  if (trimmed.startsWith("'")) {
    let closeIdx = -1;
    for (let i = 1; i < trimmed.length; i += 1) {
      if (trimmed[i] === "'") {
        if (trimmed[i + 1] === "'") {
          i += 1;
          continue;
        }
        closeIdx = i;
        break;
      }
    }
    if (closeIdx === -1) return { complex: true, value: trimmed, inlineComment: "" };
    const after = trimmed.slice(closeIdx + 1);
    if (!/^[ \t]*(?:#.*)?$/.test(after)) return { complex: true, value: trimmed, inlineComment: "" };
    return { complex: false, value: trimmed.slice(1, closeIdx).replace(/''/g, "'"), inlineComment: after };
  }

  if (/^[[{&*!|>]/.test(trimmed)) {
    return { complex: true, value: trimmed, inlineComment: "" };
  }

  const commentMatch = /[ \t]+#.*$/.exec(rawRest);
  if (commentMatch) {
    return {
      complex: false,
      value: rawRest.slice(0, commentMatch.index).trim(),
      inlineComment: commentMatch[0],
    };
  }
  return { complex: false, value: trimmed, inlineComment: "" };
}

const TOP_LEVEL_KEY_RE = /^([A-Za-z0-9_.-][^:#\r\n]*?)[ \t]*:(?:[ \t]+(.*)|[ \t]*)$/;

function parseInnerLines(innerLines: RawLine[]): EditableFrontmatterField[] {
  const fields: EditableFrontmatterField[] = [];
  let i = 0;
  while (i < innerLines.length) {
    const line = innerLines[i].text;
    if (/^[ \t]*$/.test(line) || /^[ \t]*#/.test(line) || /^[ \t]/.test(line)) {
      i += 1;
      continue;
    }
    const match = TOP_LEVEL_KEY_RE.exec(line);
    if (!match) {
      i += 1;
      continue;
    }
    const key = match[1].trimEnd();
    const rawRest = match[2] ?? "";
    const emptyOrCommentRest = rawRest.trim() === "" || rawRest.trim().startsWith("#");

    let j = i + 1;
    let lastContentLine = i;
    let hasZeroIndentList = false;
    while (j < innerLines.length) {
      const next = innerLines[j].text;
      if (/^[ \t]*$/.test(next)) {
        j += 1;
        continue;
      }
      if (/^[ \t]/.test(next)) {
        lastContentLine = j;
        j += 1;
        continue;
      }
      if (emptyOrCommentRest && /^-(?:[ \t]|$)/.test(next)) {
        hasZeroIndentList = true;
        lastContentLine = j;
        j += 1;
        continue;
      }
      break;
    }

    const endLine = lastContentLine;
    if (endLine > i || hasZeroIndentList) {
      const rawParts: string[] = [];
      if (rawRest.trim() !== "") rawParts.push(rawRest);
      for (let k = i + 1; k <= endLine; k += 1) rawParts.push(innerLines[k].text);
      fields.push({
        index: fields.length,
        key,
        value: rawParts.join("\n"),
        complex: true,
        startLine: i,
        endLine,
        inlineComment: "",
      });
    } else {
      const parsed = parseSingleLineYamlScalar(rawRest);
      fields.push({
        index: fields.length,
        key,
        value: parsed.value,
        complex: parsed.complex,
        startLine: i,
        endLine: i,
        inlineComment: parsed.inlineComment,
      });
    }
    i = endLine + 1;
  }
  return fields;
}

const YAML_BOOL_OR_NULL = /^(?:true|false|null|yes|no|on|off|y|n|~)$/i;
const YAML_NUMBER =
  /^[+-]?(?:0x[0-9a-fA-F_]+|0o[0-7_]+|0b[01_]+|\d[\d_]*(?:\.[\d_]*)?(?:[eE][+-]?\d+)?|\.\d[\d_]*(?:[eE][+-]?\d+)?|\.inf|\.nan)$/i;
const NEEDS_QUOTING_START = /^[-?:,[\]{}#&*!|>'"%@`]/;

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
}

export function needsYamlQuoting(value: string): boolean {
  if (value.length === 0) return true;
  if (/^\s|\s$/.test(value)) return true;
  if (hasControlChar(value)) return true;
  if (NEEDS_QUOTING_START.test(value)) return true;
  if (/:\s|:$/.test(value)) return true;
  if (/\s#/.test(value)) return true;
  if (/^\.\.\.(?:\s|$)/.test(value)) return true;
  if (YAML_BOOL_OR_NULL.test(value) || YAML_NUMBER.test(value)) return true;
  return false;
}

export function formatYamlScalarValue(value: string): string {
  if (!needsYamlQuoting(value)) return value;
  let out = '"';
  for (let i = 0; i < value.length; i += 1) {
    const ch = value[i];
    if (ch === "\\") out += "\\\\";
    else if (ch === '"') out += '\\"';
    else if (ch === "\n") out += "\\n";
    else if (ch === "\r") out += "\\r";
    else if (ch === "\t") out += "\\t";
    else if (ch === "\0") out += "\\0";
    else {
      const code = ch.charCodeAt(0);
      if (code < 0x20 || code === 0x7f) {
        out += `\\x${code.toString(16).padStart(2, "0")}`;
      } else {
        out += ch;
      }
    }
  }
  out += '"';
  return out;
}

export function isValidFrontmatterKey(raw: string): boolean {
  const key = raw.trim();
  if (!key) return false;
  if (/[\r\n:#]/.test(key)) return false;
  if (/^[-?,[\]{}&*!|>'"%@`]/.test(key)) return false;
  return true;
}

/** Parses YAML frontmatter fields for editing while preserving complex values as read-only. */
export function parseEditableFrontmatter(doc: string): ParsedFrontmatter {
  const parts = splitDocumentFrontmatter(doc);
  if (!parts.hasFrontmatter) return { hasFrontmatter: false, fields: [] };
  return { hasFrontmatter: true, fields: parseInnerLines(parts.innerLines) };
}

/** Rewrites only the target scalar field's line; every other line stays byte-for-byte identical. */
export function updateFrontmatterFieldValue(doc: string, fieldIndex: number, newValue: string): string {
  const parts = splitDocumentFrontmatter(doc);
  if (!parts.hasFrontmatter || !parts.openLine || !parts.closeLine) return doc;
  const fields = parseInnerLines(parts.innerLines);
  const target = fields[fieldIndex];
  if (!target || target.complex) return doc;

  const nextInner = [...parts.innerLines];
  const oldLine = nextInner[target.startLine];
  const comment = target.inlineComment;
  const formatted = formatYamlScalarValue(newValue);
  nextInner[target.startLine] = {
    text: `${target.key}: ${formatted}${comment}`,
    eol: oldLine.eol || parts.eol,
  };
  return reassembleDocument({
    bom: parts.bom,
    openLine: parts.openLine,
    innerLines: nextInner,
    closeLine: parts.closeLine,
    body: parts.body,
  });
}

/** Renames only the key portion of the target scalar field, preserving its raw value and all other lines. */
export function renameFrontmatterFieldKey(doc: string, fieldIndex: number, newKeyRaw: string): string {
  const newKey = newKeyRaw.trim();
  if (!isValidFrontmatterKey(newKey)) return doc;
  const parts = splitDocumentFrontmatter(doc);
  if (!parts.hasFrontmatter || !parts.openLine || !parts.closeLine) return doc;
  const fields = parseInnerLines(parts.innerLines);
  const target = fields[fieldIndex];
  if (!target || target.complex || target.key === newKey) return doc;

  const nextInner = [...parts.innerLines];
  const oldLine = nextInner[target.startLine];
  const colonIdx = oldLine.text.indexOf(":");
  if (colonIdx === -1) return doc;
  nextInner[target.startLine] = {
    text: `${newKey}${oldLine.text.slice(colonIdx)}`,
    eol: oldLine.eol,
  };
  return reassembleDocument({
    bom: parts.bom,
    openLine: parts.openLine,
    innerLines: nextInner,
    closeLine: parts.closeLine,
    body: parts.body,
  });
}

/** Removes only the lines belonging to the target field, leaving all other lines intact. */
export function removeFrontmatterField(doc: string, fieldIndex: number): string {
  const parts = splitDocumentFrontmatter(doc);
  if (!parts.hasFrontmatter || !parts.openLine || !parts.closeLine) return doc;
  const fields = parseInnerLines(parts.innerLines);
  const target = fields[fieldIndex];
  if (!target || target.complex) return doc;

  const nextInner = [
    ...parts.innerLines.slice(0, target.startLine),
    ...parts.innerLines.slice(target.endLine + 1),
  ];
  return reassembleDocument({
    bom: parts.bom,
    openLine: parts.openLine,
    innerLines: nextInner,
    closeLine: parts.closeLine,
    body: parts.body,
  });
}

/** Appends a new field to frontmatter, creating a leading YAML block when none exists. */
export function addFrontmatterField(doc: string, keyRaw: string, value: string): string {
  const key = keyRaw.trim();
  if (!isValidFrontmatterKey(key)) return doc;
  const parts = splitDocumentFrontmatter(doc);
  const lineText = `${key}: ${formatYamlScalarValue(value)}`;

  if (!parts.hasFrontmatter || !parts.openLine || !parts.closeLine) {
    const eol = parts.eol;
    return `${parts.bom}---${eol}${lineText}${eol}---${eol}${parts.body}`;
  }

  const nextInner = [...parts.innerLines, { text: lineText, eol: parts.eol }];
  return reassembleDocument({
    bom: parts.bom,
    openLine: parts.openLine,
    innerLines: nextInner,
    closeLine: parts.closeLine,
    body: parts.body,
  });
}

/** Reads simple YAML properties for display. */
export function parseFrontmatterFields(frontmatter: string): FrontmatterField[] {
  const lines = frontmatter.replace(/\r\n/g, "\n").split("\n");
  const inner = lines.slice(1, lines.lastIndexOf("---") > 0 ? lines.lastIndexOf("---") : lines.length);
  const fields: FrontmatterField[] = [];
  for (const line of inner) {
    const match = /^([A-Za-z0-9_-][^:]*):(?:\s+(.*)|\s*)$/.exec(line);
    if (match && !line.startsWith(" ") && !line.startsWith("\t")) {
      let value = (match[2] ?? "").trim();
      if (value === "|" || value === ">" || value === "|-" || value === ">-") value = "";
      if (/^(["']).*\1$/.test(value)) value = value.slice(1, -1);
      fields.push({ key: match[1].trim(), value });
    } else if (fields.length > 0 && line.trim()) {
      const last = fields[fields.length - 1];
      last.value = last.value ? `${last.value} ${line.trim()}` : line.trim();
    }
  }
  return fields;
}

/** Generates GitHub-style heading IDs with a suffix for duplicates. */
export function createSlugger() {
  const seen = new Map<string, number>();
  return (text: string) => {
    const base =
      text
        .toLowerCase()
        .trim()
        .replace(/[^\p{L}\p{N}\s_-]/gu, "")
        .replace(/\s/g, "-") || "section";
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return count === 0 ? base : `${base}-${count}`;
  };
}

export const HEADING_ID_PREFIX = "md-";

export function isMarkdownPath(path: string | undefined | null): boolean {
  return !path || /\.(md|markdown|mdx)$/i.test(path);
}
