//! The first lines of a skill's `SKILL.md`, for the details popup. Read-only:
//! this is the one place the TUI opens a file itself, and it never writes
//! one — deployments go through the library (M4).

use std::path::Path;

/// How many lines of `SKILL.md` the popup shows; the rest is cut off.
pub const DOC_LINES: usize = 40;

/// `central_path/SKILL.md`, or the message saying why it could not be read.
pub fn read(central_path: &Path) -> Result<String, String> {
    let path = central_path.join("SKILL.md");
    std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))
}

/// The first `lines` lines of `text`, with line endings, trailing blanks and
/// tabs (four columns each) taken care of for a terminal cell buffer.
pub fn head(text: &str, lines: usize) -> Vec<String> {
    text.lines()
        .take(lines)
        .map(|line| line.replace('\t', "    ").trim_end().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_keeps_the_first_lines_and_normalises_them_for_the_buffer() {
        let text = "  one\t\r\ntwo  \nthree\r\nfour";

        assert_eq!(
            head(text, 3),
            vec!["  one", "two", "three"],
            "no line endings, no trailing blanks, tabs as four columns"
        );
        assert_eq!(head(text, 40).len(), 4);
        assert!(head("", 40).is_empty());
    }

    /// The popup reads `SKILL.md` under the library path, and nothing else.
    #[test]
    fn read_opens_skill_md_under_the_library_path() {
        let tmp = tempfile::tempdir().unwrap();
        let central = tmp.path().join("skills/demo");
        std::fs::create_dir_all(&central).unwrap();
        std::fs::write(central.join("SKILL.md"), "# demo\n").unwrap();

        assert_eq!(read(&central).as_deref(), Ok("# demo\n"));
        assert_eq!(
            read(&central).map(|text| head(&text, DOC_LINES)).unwrap(),
            ["# demo"]
        );

        let missing = tmp.path().join("skills/gone");
        let err = read(&missing).unwrap_err();
        assert!(err.contains("SKILL.md"), "{err}");
    }
}
