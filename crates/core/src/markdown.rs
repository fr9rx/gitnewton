//! Reads the Markdown that people write on GitHub into simple blocks that any UI can draw.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};

/// One piece of text that is drawn on its own, from top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    /// How deep it is inside lists and quotes. 0 is not inside any.
    pub depth: u32,
    pub quoted: bool,
    /// `•`, `3.`, `☐` or `☑` in front of the first block of a list item.
    pub mark: Option<String>,
    pub text: String,
    /// Styled parts of `text`, in order, not overlapping, in bytes.
    pub spans: Vec<Span>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Text,
    /// 1 to 6
    Heading(u8),
    /// Shown as it is, in the code font.
    Code,
    /// One row of a table, its cells separated by ` │ `.
    TableRow,
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub code: bool,
    /// Only `http` and `https` addresses.
    pub link: Option<String>,
}

/// Splits `text` into the blocks to draw, the way GitHub shows a comment.
pub fn parse(text: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut reader = Reader::default();
    for event in TextMergeStream::new(Parser::new_ext(text, options)) {
        reader.read(event);
    }
    reader.flush();
    reader.blocks
}

/// What has been read so far.
#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    /// The block being filled.
    open: Option<Block>,
    /// One entry per list we are in: the next number, or `None` for bullets.
    lists: Vec<Option<u64>>,
    quotes: u32,
    /// The mark of a list item that no block has taken yet.
    mark: Option<String>,
    bold: u32,
    italic: u32,
    struck: u32,
    /// One entry per link we are in; `None` when its address is not allowed.
    links: Vec<Option<String>>,
    /// The address and the description of the image being read.
    image: Option<(String, String)>,
    /// The raw text of the HTML block being read.
    html: Option<String>,
    cell: usize,
}

impl Reader {
    fn read(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(code) => self.inline_code(&code),
            Event::Html(html) => match &mut self.html {
                Some(all) => all.push_str(&html),
                None => self.html(&html),
            },
            Event::InlineHtml(html) => self.html(&html),
            Event::SoftBreak | Event::HardBreak => self.text("\n"),
            Event::Rule => self.rule(),
            Event::TaskListMarker(done) => {
                self.mark = Some(if done { "☑" } else { "☐" }.to_string());
            }
            Event::FootnoteReference(name) => self.text(&name),
            Event::InlineMath(math) | Event::DisplayMath(math) => self.text(&math),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.begin(BlockKind::Text),
            Tag::Heading { level, .. } => self.begin(BlockKind::Heading(level as u8)),
            Tag::CodeBlock(_) => self.begin(BlockKind::Code),
            Tag::HtmlBlock => {
                self.flush();
                self.html = Some(String::new());
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::List(first) => {
                self.flush();
                self.bare_mark();
                self.lists.push(first);
            }
            Tag::Item => self.item(),
            Tag::TableHead => self.row(true),
            Tag::TableRow => self.row(false),
            Tag::TableCell => self.next_cell(),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link { dest_url, .. } => self.links.push(web_address(&dest_url)),
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.to_string(), String::new()));
            }
            _ => self.flush(),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock => self.flush(),
            TagEnd::HtmlBlock => {
                let html = self.html.take().unwrap_or_default();
                self.html(&html);
                self.flush();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush();
                self.bare_mark();
            }
            TagEnd::TableHead => {
                self.bold = self.bold.saturating_sub(1);
                self.flush();
            }
            TagEnd::TableRow => self.flush(),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.struck = self.struck.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                if let Some((address, alt)) = self.image.take() {
                    self.image_link(&address, &alt);
                }
            }
            _ => {}
        }
    }

    /// Finishes the open block and starts an empty one.
    fn begin(&mut self, kind: BlockKind) {
        self.flush();
        self.open = Some(self.empty(kind));
    }

    /// An empty block at the place we are now.
    fn empty(&self, kind: BlockKind) -> Block {
        Block {
            kind,
            depth: self.lists.len() as u32 + self.quotes,
            quoted: self.quotes > 0,
            mark: None,
            text: String::new(),
            spans: Vec::new(),
        }
    }

    /// The open block, starting a plain one if there is none.
    fn block(&mut self) -> &mut Block {
        let plain = self.empty(BlockKind::Text);
        self.open.get_or_insert(plain)
    }

    /// Adds the open block to the list, unless there is nothing to show in it.
    fn flush(&mut self) {
        let Some(mut block) = self.open.take() else {
            return;
        };
        match block.kind {
            BlockKind::Code => tidy_code(&mut block.text),
            BlockKind::TableRow => {}
            _ => trim(&mut block),
        }
        let keep =
            !block.text.is_empty() || matches!(block.kind, BlockKind::Code | BlockKind::TableRow);
        if keep {
            block.mark = self.mark.take();
            self.blocks.push(block);
        }
    }

    /// Shows the mark of an item that has no text of its own.
    fn bare_mark(&mut self) {
        if let Some(mark) = self.mark.take() {
            let mut block = self.empty(BlockKind::Text);
            block.mark = Some(mark);
            self.blocks.push(block);
        }
    }

    fn item(&mut self) {
        self.flush();
        self.mark = Some(match self.lists.last_mut() {
            Some(Some(number)) => {
                let mark = format!("{number}.");
                *number += 1;
                mark
            }
            _ => "•".to_string(),
        });
    }

    fn rule(&mut self) {
        self.flush();
        let mut block = self.empty(BlockKind::Rule);
        block.mark = self.mark.take();
        self.blocks.push(block);
    }

    fn row(&mut self, head: bool) {
        self.begin(BlockKind::TableRow);
        self.cell = 0;
        if head {
            self.bold += 1;
        }
    }

    fn next_cell(&mut self) {
        if self.cell > 0 {
            self.block().text.push_str(" │ ");
        }
        self.cell += 1;
    }

    /// The style that text read now gets.
    fn style(&self) -> Span {
        Span {
            bold: self.bold > 0,
            italic: self.italic > 0,
            struck: self.struck > 0,
            link: self.links.iter().rev().find_map(Clone::clone),
            ..Span::default()
        }
    }

    /// Adds ordinary text, finding bare addresses and `@name`s in it.
    fn text(&mut self, text: &str) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let style = self.style();
        let block = self.block();
        if block.kind == BlockKind::Code {
            block.text.push_str(text);
        } else if !self.links.is_empty() {
            push(self.block(), text, style);
        } else {
            push_marked_up(self.block(), text, &style);
        }
    }

    fn inline_code(&mut self, code: &str) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(code);
            return;
        }
        let style = Span {
            code: true,
            ..self.style()
        };
        push(self.block(), code, style);
    }

    /// Shows an image as a link to it. A link around the image wins.
    fn image_link(&mut self, address: &str, alt: &str) {
        let mut style = self.style();
        style.link = style.link.or_else(|| web_address(address));
        let label = if alt.is_empty() {
            "Image".to_string()
        } else {
            format!("Image: {alt}")
        };
        push(self.block(), &label, style);
    }

    /// Drops comments and tags from `html` and keeps the text between them.
    fn html(&mut self, html: &str) {
        if self.image.is_some() {
            return;
        }
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            self.html_text(&rest[..at]);
            rest = &rest[at..];
            if let Some(comment) = rest.strip_prefix("<!--") {
                rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            } else if let Some(length) = tag_length(rest) {
                self.tag(&rest[1..length - 1]);
                rest = &rest[length..];
            } else {
                self.html_text("<");
                rest = &rest[1..];
            }
        }
        self.html_text(rest);
    }

    /// Text found between HTML tags. Blank space alone does not start a block.
    fn html_text(&mut self, text: &str) {
        if text.is_empty() || (self.open.is_none() && text.trim().is_empty()) {
            return;
        }
        let mut text = decode_entities(text);
        if self.open.as_ref().is_none_or(|b| b.text.ends_with('\n')) {
            text = text.trim_start().to_string();
        }
        let style = self.style();
        push_marked_up(self.block(), &text, &style);
    }

    /// Acts on one tag, given without its `<` and `>`.
    fn tag(&mut self, inside: &str) {
        let closing = inside.starts_with('/');
        let name: String = inside
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        match name.as_str() {
            "br" => self.new_line(true),
            "details" | "summary" | "p" | "div" | "li" | "tr" => self.new_line(false),
            "img" if !closing => {
                let address = attribute(inside, "src").unwrap_or_default();
                let alt = attribute(inside, "alt").unwrap_or_default();
                self.image_link(&address, &alt);
            }
            _ => {}
        }
    }

    /// Starts a new line. Unless `always`, only when the line has text on it.
    fn new_line(&mut self, always: bool) {
        if let Some(block) = &mut self.open
            && (always || !block.text.ends_with('\n'))
        {
            block.text.push('\n');
        }
    }
}

/// Adds `text` with the style of `style`, joining it to an equal span before it.
fn push(block: &mut Block, text: &str, style: Span) {
    let start = block.text.len();
    block.text.push_str(text);
    let end = block.text.len();
    if start == end || style == Span::default() {
        return;
    }
    let span = Span {
        start,
        end,
        ..style
    };
    match block.spans.last_mut() {
        Some(last) if last.end == start && same_style(last, &span) => last.end = end,
        _ => block.spans.push(span),
    }
}

fn same_style(a: &Span, b: &Span) -> bool {
    let at_start = |span: &Span| Span {
        start: 0,
        end: 0,
        ..span.clone()
    };
    at_start(a) == at_start(b)
}

/// Adds text outside links: bare addresses become links and `@name`s bold.
fn push_marked_up(block: &mut Block, text: &str, style: &Span) {
    if style.link.is_some() {
        push(block, text, style.clone());
        return;
    }
    let mut done = 0;
    let mut before = block.text.chars().next_back();
    for (at, character) in text.char_indices() {
        let previous = before.replace(character);
        if at < done || previous.is_some_and(|p| p.is_alphanumeric() || "_/.@".contains(p)) {
            continue;
        }
        let rest = &text[at..];
        let (length, marked) = if let Some(length) = address_length(rest) {
            let link = Some(rest[..length].to_string());
            (
                length,
                Span {
                    link,
                    ..style.clone()
                },
            )
        } else if let Some(length) = name_length(rest) {
            (
                length,
                Span {
                    bold: true,
                    ..style.clone()
                },
            )
        } else {
            continue;
        };
        push(block, &text[done..at], style.clone());
        push(block, &rest[..length], marked);
        done = at + length;
    }
    push(block, &text[done..], style.clone());
}

/// The length of the bare web address that `text` starts with.
fn address_length(text: &str) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| text.starts_with(scheme))?;
    let end = text
        .find(|c: char| c.is_whitespace() || c == '<' || c == '>')
        .unwrap_or(text.len());
    let mut address = &text[..end];
    while let Some(last) = address.chars().next_back() {
        let unopened = last == ')' && address.matches('(').count() < address.matches(')').count();
        if !unopened && !".,:;!?'\"*_~".contains(last) {
            break;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    (address.len() > scheme.len()).then_some(address.len())
}

/// The length of the `@name` or `@org/team` that `text` starts with.
fn name_length(text: &str) -> Option<usize> {
    let name = text.strip_prefix('@')?;
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let end = name
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '/'))
        .unwrap_or(name.len());
    // GitHub names are plain ASCII, so `@zoë` is not one.
    if name[end..].starts_with(char::is_alphanumeric) {
        return None;
    }
    Some(1 + name[..end].trim_end_matches(['-', '/']).len())
}

/// The address, if it is one that may be opened.
fn web_address(address: &str) -> Option<String> {
    let lower = address.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then(|| address.to_string())
}

/// The length of the HTML tag that `text` starts with, if it starts with one.
fn tag_length(text: &str) -> Option<usize> {
    let second = text.chars().nth(1)?;
    if !(second.is_ascii_alphabetic() || "/!?".contains(second)) {
        return None;
    }
    let mut quote = None;
    for (at, character) in text.char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if character == '"' || character == '\'' => quote = Some(character),
            None if character == '>' => return Some(at + 1),
            None => {}
        }
    }
    None
}

/// The value of an attribute inside a tag, such as `src`.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let (at, _) = lower.match_indices(name).find(|(at, _)| {
        lower[..*at].ends_with(char::is_whitespace)
            && lower[at + name.len()..].trim_start().starts_with('=')
    })?;
    let value = tag[at + name.len()..].trim_start();
    let value = value.strip_prefix('=')?.trim_start();
    let value = match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next()?,
        _ => value
            .split(char::is_whitespace)
            .next()?
            .trim_end_matches('/'),
    };
    Some(decode_entities(value))
}

/// Turns the few entities that people write by hand back into characters.
fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Drops the last newline of a code block and widens its tabs.
fn tidy_code(text: &mut String) {
    if text.ends_with('\n') {
        text.pop();
    }
    if text.contains('\t') {
        *text = text.replace('\t', "    ");
    }
}

/// Cuts blank space off both ends of a block, moving its spans along.
fn trim(block: &mut Block) {
    let start = block.text.len() - block.text.trim_start().len();
    let length = block.text.trim().len();
    block.text = block.text[start..start + length].to_string();
    for span in &mut block.spans {
        span.start = span.start.saturating_sub(start).min(length);
        span.end = span.end.saturating_sub(start).min(length);
    }
    block.spans.retain(|span| span.start < span.end);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(blocks: &[Block]) -> Vec<&str> {
        blocks.iter().map(|b| b.text.as_str()).collect()
    }

    fn marks(blocks: &[Block]) -> Vec<&str> {
        blocks
            .iter()
            .map(|b| b.mark.as_deref().unwrap_or(""))
            .collect()
    }

    /// The pieces of the block's text that have a span matching `wanted`.
    fn styled(block: &Block, wanted: impl Fn(&Span) -> bool) -> Vec<&str> {
        block
            .spans
            .iter()
            .filter(|s| wanted(s))
            .map(|s| &block.text[s.start..s.end])
            .collect()
    }

    fn links(block: &Block) -> Vec<&str> {
        block
            .spans
            .iter()
            .filter_map(|s| s.link.as_deref())
            .collect()
    }

    #[test]
    fn empty_text_has_no_blocks() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\n<!-- only\n\na comment -->\n").is_empty());
    }

    #[test]
    fn headings_rules_and_line_breaks() {
        let blocks = parse("## Title\n\none\ntwo\n\n---");
        assert_eq!(blocks[0].kind, BlockKind::Heading(2));
        assert_eq!(blocks[1].text, "one\ntwo");
        assert_eq!(blocks[2].kind, BlockKind::Rule);
    }

    #[test]
    fn nested_lists_keep_depth_and_marks() {
        let blocks = parse("- a\n\n  3. b\n  4. c\n\n     more\n- d");
        assert_eq!(texts(&blocks), ["a", "b", "c", "more", "d"]);
        assert_eq!(marks(&blocks), ["•", "3.", "4.", "", "•"]);
        let depths: Vec<_> = blocks.iter().map(|b| b.depth).collect();
        assert_eq!(depths, [1, 2, 2, 2, 1]);
    }

    #[test]
    fn a_quote_in_a_list() {
        let blocks = parse("- a\n\n  > said\n\nafter");
        assert_eq!((blocks[1].depth, blocks[1].quoted), (2, true));
        assert_eq!(blocks[1].mark, None);
        assert_eq!((blocks[2].depth, blocks[2].quoted), (0, false));
    }

    #[test]
    fn task_lists() {
        let blocks = parse("- [ ] open\n- [x] done\n\n- [ ] loose");
        assert_eq!(marks(&blocks), ["☐", "☑", "☐"]);
        assert_eq!(texts(&blocks), ["open", "done", "loose"]);
    }

    #[test]
    fn tables() {
        let blocks = parse("| a | b |\n|---|---|\n| 1 | **2** |\n|  |  |");
        assert_eq!(texts(&blocks), ["a │ b", "1 │ 2", " │ "]);
        assert!(blocks.iter().all(|b| b.kind == BlockKind::TableRow));
        assert_eq!(styled(&blocks[0], |s| s.bold), ["a", "b"]);
        assert_eq!(styled(&blocks[1], |s| s.bold), ["2"]);
    }

    #[test]
    fn spans_are_in_order_and_on_char_boundaries() {
        let text = "é **grün** *ß* ~~ö~~ `ü` @zoë https://ex.com/ä, 日本 [ль](http://a.b)";
        let block = &parse(text)[0];
        let mut last = 0;
        for span in &block.spans {
            assert!(span.start >= last && span.end > span.start);
            assert!(block.text.is_char_boundary(span.start));
            assert!(block.text.is_char_boundary(span.end));
            last = span.end;
        }
        assert_eq!(styled(block, |s| s.bold), ["grün"]);
        assert_eq!(styled(block, |s| s.italic), ["ß"]);
        assert_eq!(styled(block, |s| s.struck), ["ö"]);
        assert_eq!(styled(block, |s| s.code), ["ü"]);
        assert_eq!(links(block), ["https://ex.com/ä", "http://a.b"]);
    }

    #[test]
    fn code_blocks_and_an_unclosed_fence() {
        let blocks = parse("```rs\n\tlet a = \"<b> @me\";\n```\n\n```\nopen\n");
        assert_eq!(texts(&blocks), ["    let a = \"<b> @me\";", "open"]);
        assert!(blocks.iter().all(|b| b.kind == BlockKind::Code));
        assert!(blocks[0].spans.is_empty());
    }

    #[test]
    fn unsafe_and_relative_links_stay_text() {
        let block = &parse("[bad](javascript:alert(1)) [rel](docs/a.md) <mailto:a@b.co>")[0];
        assert_eq!(block.text, "bad rel mailto:a@b.co");
        assert!(links(block).is_empty());
    }

    #[test]
    fn bare_addresses_and_names() {
        let block = &parse("see (https://a.com/x_y_(z)). ping @octo-cat, not me@host.com")[0];
        assert_eq!(links(block), ["https://a.com/x_y_(z)"]);
        assert_eq!(styled(block, |s| s.bold), ["@octo-cat"]);
    }

    #[test]
    fn html_is_dropped_but_its_text_stays() {
        let html = "<details>\n<summary>More</summary>\nhidden<br>next <!-- no -->\n</details>";
        assert_eq!(texts(&parse(html)), ["More\nhidden\nnext"]);
        assert_eq!(
            texts(&parse("a <sub>b</sub><!-- c --> d<br/>e")),
            ["a b d\ne"]
        );
    }

    #[test]
    fn images_become_links() {
        let block = &parse("![cat](https://a.com/c.png)")[0];
        assert_eq!(block.text, "Image: cat");
        assert_eq!(links(block), ["https://a.com/c.png"]);
        let block = &parse("<img width=\"9\" alt=\"dog\" src=\"https://a.com/d.png\">")[0];
        assert_eq!(block.text, "Image: dog");
        assert_eq!(links(block), ["https://a.com/d.png"]);
        let block = &parse("[![ci](https://a.com/b.svg)](https://a.com/ci)")[0];
        assert_eq!(links(block), ["https://a.com/ci"]);
    }
}
