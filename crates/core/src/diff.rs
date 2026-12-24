//! Lines of a diff.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Added,
    Removed,
    /// Where the next lines are, or something about the whole file.
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Line number in the new file, or in the old one for removed lines. 0 for notes.
    pub number: u32,
    pub kind: LineKind,
    pub text: Box<str>,
}

impl Line {
    pub fn note(text: impl Into<Box<str>>) -> Self {
        Self {
            number: 0,
            kind: LineKind::Note,
            text: text.into(),
        }
    }
}

/// Reads the unified diff of one file, as `git diff` prints it.
pub fn parse(text: &[u8]) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    // Lines still to come in this hunk. Only inside a hunk does the first character have
    // a meaning: a removed line may well look like a header.
    let (mut old_left, mut new_left) = (0u32, 0u32);
    let text = String::from_utf8_lossy(text);
    for line in text.split_terminator('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if old_left > 0 || new_left > 0 {
            let (kind, number) = match line.as_bytes().first() {
                Some(b'+') => {
                    new += 1;
                    new_left = new_left.saturating_sub(1);
                    (LineKind::Added, new - 1)
                }
                Some(b'-') => {
                    old += 1;
                    old_left = old_left.saturating_sub(1);
                    (LineKind::Removed, old - 1)
                }
                Some(b'\\') => {
                    lines.push(Line::note("No newline at the end of the file"));
                    continue;
                }
                _ => {
                    old += 1;
                    new += 1;
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    (LineKind::Same, new - 1)
                }
            };
            lines.push(Line {
                number,
                kind,
                text: line.get(1..).unwrap_or("").replace('\t', "    ").into(),
            });
        } else if let Some(hunk) = hunk(line) {
            (old, old_left, new, new_left) = hunk;
            lines.push(Line::note(line));
        } else if line.starts_with('\\') {
            lines.push(Line::note("No newline at the end of the file"));
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            lines.push(Line::note(
                "This is not a text file, so there are no lines to show",
            ));
        } else if line.starts_with("new file mode") {
            lines.push(Line::note("New file"));
        } else if line.starts_with("deleted file mode") {
            lines.push(Line::note("Deleted file"));
        } else if let Some(old) = line.strip_prefix("rename from ") {
            lines.push(Line::note(format!("Renamed from {old}")));
        } else if let Some(mode) = line.strip_prefix("new mode ") {
            lines.push(Line::note(match mode {
                "100755" => "Can be run as a program now",
                _ => "Can't be run as a program any more",
            }));
        }
    }
    lines
}

/// `@@ -old,count +new,count @@`
fn hunk(line: &str) -> Option<(u32, u32, u32, u32)> {
    let mut words = line.strip_prefix("@@ ")?.split(' ');
    let mut range = |mark: char| {
        let word = words.next()?.strip_prefix(mark)?;
        let (start, count) = word.split_once(',').unwrap_or((word, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    let (old, old_count) = range('-')?;
    let (new, new_count) = range('+')?;
    Some((old, old_count, new, new_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_kinds_follow_the_hunks() {
        let text = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -3,3 +3,3 @@ fn main() {\n same\n--- not a header\n+new\r\n last\n\\ No newline at end of file\n@@ -20 +20,2 @@\n \n+\tend\n";
        let lines = parse(text);
        let short: Vec<_> = lines.iter().map(|l| (l.kind, l.number, &*l.text)).collect();
        assert_eq!(
            short,
            [
                (LineKind::Note, 0, "@@ -3,3 +3,3 @@ fn main() {"),
                (LineKind::Same, 3, "same"),
                (LineKind::Removed, 4, "-- not a header"),
                (LineKind::Added, 4, "new"),
                (LineKind::Same, 5, "last"),
                (LineKind::Note, 0, "No newline at the end of the file"),
                (LineKind::Note, 0, "@@ -20 +20,2 @@"),
                (LineKind::Same, 20, ""),
                (LineKind::Added, 21, "    end"),
            ]
        );
    }

    #[test]
    fn a_binary_file_says_so() {
        let lines = parse(b"diff --git a/x b/x\nBinary files a/x and b/x differ\n");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].kind, LineKind::Note);
    }
}
