import { describe, expect, it } from "vitest";
import {
  addFrontmatterField,
  decodeText,
  encodeText,
  formatYamlScalarValue,
  isMarkdownPath,
  parseEditableFrontmatter,
  parseFrontmatterFields,
  removeFrontmatterField,
  renameFrontmatterFieldKey,
  splitFrontmatter,
  updateFrontmatterFieldValue,
} from "./markdownSource";

describe("decodeText / encodeText", () => {
  it.each([
    ["LF", "# a\n\nb\n"],
    ["CRLF", "# a\r\n\r\nb\r\n"],
    ["BOM + CRLF", "\uFEFF# a\r\n\r\nb\r\n"],
    ["no newline", "plain"],
  ])("round-trips %s", (_name, raw) => {
    const { text, codec } = decodeText(raw);
    expect(text).not.toContain("\r");
    expect(text.startsWith("\uFEFF")).toBe(false);
    expect(encodeText(text, codec)).toBe(raw);
  });

  it("writes new lines in the file's own line ending", () => {
    const { text, codec } = decodeText("a\r\nb\r\n");
    expect(encodeText(`${text}c\n`, codec)).toBe("a\r\nb\r\nc\r\n");
  });
});

describe("frontmatter", () => {
  const doc = "---\nname: demo\ndescription: \"Does things\"\n---\n\n# Title\n";

  it("splits at the closing delimiter", () => {
    const { frontmatter, body } = splitFrontmatter(doc);
    expect(frontmatter).toBe("---\nname: demo\ndescription: \"Does things\"\n---\n");
    expect(body).toBe("\n# Title\n");
  });

  it("reads simple fields, unquoting and folding continuation lines", () => {
    const fields = parseFrontmatterFields("---\nname: demo\ndescription: >\n  first\n  second\ntags: \"x\"\n---\n");
    expect(fields).toEqual([
      { key: "name", value: "demo" },
      { key: "description", value: "first second" },
      { key: "tags", value: "x" },
    ]);
  });
});

describe("editable frontmatter helpers", () => {
  it("edits a value while keeping comments, spacing, order, and other lines byte for byte", () => {
    const doc = [
      "---",
      "# top comment",
      "name: demo",
      "",
      'description: "Old value"  # keep me',
      "author: Alice",
      "---",
      "",
      "# Body",
      "",
    ].join("\n");

    const updated = updateFrontmatterFieldValue(doc, 1, "New value");
    expect(updated).toBe(
      [
        "---",
        "# top comment",
        "name: demo",
        "",
        "description: New value  # keep me",
        "author: Alice",
        "---",
        "",
        "# Body",
        "",
      ].join("\n"),
    );
  });

  it("adds, renames, and removes fields without disturbing other lines", () => {
    const doc = "---\n# header\nname: demo\nversion: \"1.0\"\n---\n\n# Body\n";

    const added = addFrontmatterField(doc, "license", "MIT");
    expect(added).toBe("---\n# header\nname: demo\nversion: \"1.0\"\nlicense: MIT\n---\n\n# Body\n");

    const renamed = renameFrontmatterFieldKey(added, 1, "release");
    expect(renamed).toBe("---\n# header\nname: demo\nrelease: \"1.0\"\nlicense: MIT\n---\n\n# Body\n");

    const removed = removeFrontmatterField(renamed, 0);
    expect(removed).toBe("---\n# header\nrelease: \"1.0\"\nlicense: MIT\n---\n\n# Body\n");
  });

  it("quotes values that YAML requires quoting and round-trips escapes", () => {
    const cases: Array<[string, string]> = [
      ["", '""'],
      [" leading", '" leading"'],
      ["trailing ", '"trailing "'],
      ["a: b", '"a: b"'],
      ["ends:", '"ends:"'],
      ["hello #world", '"hello #world"'],
      ["- item", '"- item"'],
      ["? query", '"? query"'],
      [":colon", '":colon"'],
      ["[a, b]", '"[a, b]"'],
      ["{a: 1}", '"{a: 1}"'],
      ["#tag", '"#tag"'],
      ["&anchor", '"&anchor"'],
      ["*alias", '"*alias"'],
      ["!bang", '"!bang"'],
      ["|pipe", '"|pipe"'],
      [">fold", '">fold"'],
      ["'single'", '"\'single\'"'],
      ['"quoted"', '"\\"quoted\\""'],
      ["%pct", '"%pct"'],
      ["@at", '"@at"'],
      ["`tick`", '"`tick`"'],
      ["line 1\nline 2", '"line 1\\nline 2"'],
      ["true", '"true"'],
      ["false", '"false"'],
      ["null", '"null"'],
      ["yes", '"yes"'],
      ["no", '"no"'],
      ["42", '"42"'],
      ["3.14", '"3.14"'],
    ];

    for (const [value, expected] of cases) {
      expect(formatYamlScalarValue(value)).toBe(expected);
      const doc = updateFrontmatterFieldValue("---\nval: plain\n---\n", 0, value);
      expect(doc).toBe(`---\nval: ${expected}\n---\n`);
      const parsed = parseEditableFrontmatter(doc);
      expect(parsed.fields[0].complex).toBe(false);
      expect(parsed.fields[0].value).toBe(value);
    }
  });

  it("creates a frontmatter block at the top when a document has none", () => {
    expect(addFrontmatterField("# Title\n\nBody\n", "name", "demo")).toBe(
      "---\nname: demo\n---\n# Title\n\nBody\n",
    );
    expect(addFrontmatterField("", "description", "a: b")).toBe('---\ndescription: "a: b"\n---\n');
  });

  it("leaves complex YAML values read-only and byte-for-byte untouched", () => {
    const doc = [
      "---",
      "name: demo",
      "metadata:",
      "  author: jane",
      "  nested:",
      "    key: val",
      "tags:",
      "  - alpha",
      "  - beta",
      "zero_list:",
      "- one",
      "- two",
      "flow: [1, 2]",
      "notes: |",
      "  first line",
      "  second line",
      "folded: >-",
      "  folded text",
      "ref: &base foo",
      "alias: *base",
      "summary: old",
      "---",
      "",
      "# Title",
      "",
    ].join("\n");

    const parsed = parseEditableFrontmatter(doc);
    expect(parsed.fields.map((f) => [f.key, f.complex])).toEqual([
      ["name", false],
      ["metadata", true],
      ["tags", true],
      ["zero_list", true],
      ["flow", true],
      ["notes", true],
      ["folded", true],
      ["ref", true],
      ["alias", true],
      ["summary", false],
    ]);

    // Attempting to mutate a complex field leaves the document unchanged.
    expect(updateFrontmatterFieldValue(doc, 1, "overwrite")).toBe(doc);
    expect(renameFrontmatterFieldKey(doc, 5, "other")).toBe(doc);
    expect(removeFrontmatterField(doc, 2)).toBe(doc);

    // Editing a scalar field preserves every complex block byte for byte.
    const edited = updateFrontmatterFieldValue(doc, 9, "new summary");
    expect(edited).toBe(doc.replace("summary: old", "summary: new summary"));
  });

  it("preserves CRLF line endings and UTF-8 BOM", () => {
    const doc = "\uFEFF---\r\nname: demo\r\ndescription: Old\r\n---\r\n\r\n# Title\r\n";
    const edited = updateFrontmatterFieldValue(doc, 1, "Updated");
    expect(edited).toBe("\uFEFF---\r\nname: demo\r\ndescription: Updated\r\n---\r\n\r\n# Title\r\n");

    const added = addFrontmatterField(edited, "license", "MIT");
    expect(added).toBe("\uFEFF---\r\nname: demo\r\ndescription: Updated\r\nlicense: MIT\r\n---\r\n\r\n# Title\r\n");

    const noFm = "\uFEFF# Title\r\n\r\nBody\r\n";
    expect(addFrontmatterField(noFm, "name", "demo")).toBe("\uFEFF---\r\nname: demo\r\n---\r\n# Title\r\n\r\nBody\r\n");
  });
});

describe("isMarkdownPath", () => {
  it("recognizes markdown extensions and defaults empty paths to markdown", () => {
    expect(isMarkdownPath(undefined)).toBe(true);
    expect(isMarkdownPath("SKILL.md")).toBe(true);
    expect(isMarkdownPath("docs/guide.markdown")).toBe(true);
    expect(isMarkdownPath("scripts/run.sh")).toBe(false);
  });
});
