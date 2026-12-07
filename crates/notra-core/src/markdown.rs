//! Bidirectional Markdown <-> Notra Block Converter and Clean HTML Exporter.

use crate::model::{
    rich_text_to_plain, Block, BlockContent, NotionColor, Page, RichTextSpan, TableData,
    TextAnnotations,
};
use std::collections::HashMap;

/// Export a Page and its hierarchical Blocks into clean GitHub-Flavored Markdown.
pub fn export_page_to_markdown(page: &Page, blocks: &[Block]) -> String {
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(&page.title);
    out.push_str("\n\n");

    let mut by_parent: HashMap<Option<&str>, Vec<&Block>> = HashMap::new();
    for b in blocks.iter().filter(|b| b.deleted_at.is_none()) {
        by_parent
            .entry(b.parent_block_id.as_deref())
            .or_default()
            .push(b);
    }
    for list in by_parent.values_mut() {
        list.sort_by(|a, b| a.position.cmp(&b.position));
    }

    render_md_children(None, &by_parent, 0, &mut out);
    out
}

fn render_md_children(
    parent_id: Option<&str>,
    by_parent: &HashMap<Option<&str>, Vec<&Block>>,
    depth: usize,
    out: &mut String,
) {
    let Some(children) = by_parent.get(&parent_id) else {
        return;
    };
    let indent = "  ".repeat(depth);
    let mut numbered_counter = 0usize;

    for block in children {
        if matches!(block.content, BlockContent::NumberedList { .. }) {
            numbered_counter += 1;
        } else {
            numbered_counter = 0;
        }

        match &block.content {
            BlockContent::Paragraph { rich_text, .. } => {
                out.push_str(&indent);
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::Heading1 { rich_text, .. } => {
                out.push_str("# ");
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::Heading2 { rich_text, .. } => {
                out.push_str("## ");
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::Heading3 { rich_text, .. } => {
                out.push_str("### ");
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::BulletedList { rich_text, .. } => {
                out.push_str(&indent);
                out.push_str("- ");
                out.push_str(&spans_to_markdown(rich_text));
                out.push('\n');
            }
            BlockContent::NumberedList { rich_text, .. } => {
                out.push_str(&indent);
                out.push_str(&format!("{numbered_counter}. "));
                out.push_str(&spans_to_markdown(rich_text));
                out.push('\n');
            }
            BlockContent::Todo {
                rich_text, checked, ..
            } => {
                out.push_str(&indent);
                out.push_str(if *checked { "- [x] " } else { "- [ ] " });
                out.push_str(&spans_to_markdown(rich_text));
                out.push('\n');
            }
            BlockContent::Toggle { rich_text, .. } => {
                out.push_str(&indent);
                out.push_str("<details>\n<summary>");
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("</summary>\n\n");
                render_md_children(Some(&block.id), by_parent, depth + 1, out);
                out.push_str("\n</details>\n\n");
                continue;
            }
            BlockContent::Quote { rich_text, .. } => {
                out.push_str(&indent);
                out.push_str("> ");
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::Callout {
                rich_text, icon, ..
            } => {
                out.push_str(&indent);
                out.push_str(&format!("> {icon} "));
                out.push_str(&spans_to_markdown(rich_text));
                out.push_str("\n\n");
            }
            BlockContent::Code {
                rich_text,
                language,
                ..
            } => {
                out.push_str(&format!("```{language}\n"));
                out.push_str(&rich_text_to_plain(rich_text));
                out.push_str("\n```\n\n");
            }
            BlockContent::Divider {} => {
                out.push_str("---\n\n");
            }
            BlockContent::Image { url, caption, .. } => {
                let alt = rich_text_to_plain(caption);
                out.push_str(&format!("![{alt}]({url})\n\n"));
            }
            BlockContent::Bookmark { url, title, .. } => {
                let label = title.as_deref().unwrap_or(url.as_str());
                out.push_str(&format!("[{label}]({url})\n\n"));
            }
            BlockContent::Equation { expression } => {
                out.push_str(&format!("$$\n{expression}\n$$\n\n"));
            }
            BlockContent::Table { data } => {
                for (r_idx, row) in data.rows.iter().enumerate() {
                    out.push('|');
                    for cell in row {
                        out.push(' ');
                        out.push_str(&spans_to_markdown(cell).replace('|', "\\|"));
                        out.push_str(" |");
                    }
                    out.push('\n');
                    if r_idx == 0 {
                        out.push('|');
                        for _ in row {
                            out.push_str(" --- |");
                        }
                        out.push('\n');
                    }
                }
                out.push('\n');
            }
            BlockContent::ChildPage { title, .. } => {
                out.push_str(&format!("📄 **{title}**\n\n"));
            }
            BlockContent::ChildDatabase { title, .. } => {
                out.push_str(&format!("🗃️ **Database: {title}**\n\n"));
            }
            BlockContent::File { name, url, .. } => {
                out.push_str(&format!("📎 [{name}]({url})\n\n"));
            }
            BlockContent::Embed { url, .. } => {
                out.push_str(&format!("[Embed]({url})\n\n"));
            }
            BlockContent::ColumnList {}
            | BlockContent::Column { .. }
            | BlockContent::TableOfContents { .. }
            | BlockContent::SyncedBlock { .. } => {}
        }

        render_md_children(Some(&block.id), by_parent, depth + 1, out);
    }
}

fn spans_to_markdown(spans: &[RichTextSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        let mut text = s.text.clone();
        if s.is_equation {
            text = format!("${text}$");
        } else {
            if s.annotations.code {
                text = format!("`{text}`");
            }
            if s.annotations.bold {
                text = format!("**{text}**");
            }
            if s.annotations.italic {
                text = format!("*{text}*");
            }
            if s.annotations.strikethrough {
                text = format!("~~{text}~~");
            }
            if let Some(href) = &s.href {
                text = format!("[{text}]({href})");
            }
        }
        out.push_str(&text);
    }
    out
}

/// Export a Page and its Blocks into clean standalone HTML.
pub fn export_page_to_html(page: &Page, blocks: &[Block]) -> String {
    let mut body = String::new();
    body.push_str(&format!("<h1>{}</h1>\n", escape_html(&page.title)));

    let mut by_parent: HashMap<Option<&str>, Vec<&Block>> = HashMap::new();
    for b in blocks.iter().filter(|b| b.deleted_at.is_none()) {
        by_parent
            .entry(b.parent_block_id.as_deref())
            .or_default()
            .push(b);
    }
    for list in by_parent.values_mut() {
        list.sort_by(|a, b| a.position.cmp(&b.position));
    }

    render_html_children(None, &by_parent, &mut body);

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{}</title>
  <style>
    body {{ font-family: -apple-system, BlinkMacSystemFont, "Inter", sans-serif; color: #37352f; max-width: 760px; margin: 48px auto; padding: 0 24px; line-height: 1.65; }}
    pre {{ background: #f7f6f3; padding: 14px 16px; border-radius: 6px; overflow-x: auto; }}
    code {{ font-family: "JetBrains Mono", monospace; font-size: 0.9em; background: rgba(135,131,120,0.15); padding: 2px 5px; border-radius: 3px; }}
    pre code {{ background: none; padding: 0; }}
    blockquote {{ border-left: 3px solid #37352f; margin: 12px 0; padding: 4px 16px; color: #555; }}
    .callout {{ background: #f1f1ef; padding: 14px 16px; border-radius: 6px; display: flex; gap: 10px; margin: 12px 0; }}
    table {{ border-collapse: collapse; width: 100%; margin: 16px 0; }}
    th, td {{ border: 1px solid #e0e0dc; padding: 8px 12px; text-align: left; }}
    th {{ background: #f7f6f3; }}
  </style>
</head>
<body>
{body}
</body>
</html>"#,
        escape_html(&page.title)
    )
}

fn render_html_children(
    parent_id: Option<&str>,
    by_parent: &HashMap<Option<&str>, Vec<&Block>>,
    out: &mut String,
) {
    let Some(children) = by_parent.get(&parent_id) else {
        return;
    };
    for block in children {
        match &block.content {
            BlockContent::Paragraph { rich_text, .. } => {
                out.push_str(&format!("<p>{}</p>\n", spans_to_html(rich_text)));
            }
            BlockContent::Heading1 { rich_text, .. } => {
                out.push_str(&format!("<h1>{}</h1>\n", spans_to_html(rich_text)));
            }
            BlockContent::Heading2 { rich_text, .. } => {
                out.push_str(&format!("<h2>{}</h2>\n", spans_to_html(rich_text)));
            }
            BlockContent::Heading3 { rich_text, .. } => {
                out.push_str(&format!("<h3>{}</h3>\n", spans_to_html(rich_text)));
            }
            BlockContent::BulletedList { rich_text, .. } => {
                out.push_str(&format!("<ul><li>{}</li></ul>\n", spans_to_html(rich_text)));
            }
            BlockContent::NumberedList { rich_text, .. } => {
                out.push_str(&format!("<ol><li>{}</li></ol>\n", spans_to_html(rich_text)));
            }
            BlockContent::Todo {
                rich_text, checked, ..
            } => {
                let attr = if *checked { "checked" } else { "" };
                out.push_str(&format!(
                    "<div><input type=\"checkbox\" disabled {attr}/> {}</div>\n",
                    spans_to_html(rich_text)
                ));
            }
            BlockContent::Toggle { rich_text, .. } => {
                out.push_str(&format!(
                    "<details><summary>{}</summary>\n",
                    spans_to_html(rich_text)
                ));
                render_html_children(Some(&block.id), by_parent, out);
                out.push_str("</details>\n");
                continue;
            }
            BlockContent::Quote { rich_text, .. } => {
                out.push_str(&format!(
                    "<blockquote>{}</blockquote>\n",
                    spans_to_html(rich_text)
                ));
            }
            BlockContent::Callout {
                rich_text, icon, ..
            } => {
                out.push_str(&format!(
                    "<div class=\"callout\"><span>{}</span><div>{}</div></div>\n",
                    escape_html(icon),
                    spans_to_html(rich_text)
                ));
            }
            BlockContent::Code {
                rich_text,
                language,
                ..
            } => {
                out.push_str(&format!(
                    "<pre><code class=\"language-{}\">{}</code></pre>\n",
                    escape_html(language),
                    escape_html(&rich_text_to_plain(rich_text))
                ));
            }
            BlockContent::Divider {} => out.push_str("<hr/>\n"),
            BlockContent::Image { url, caption, .. } => {
                out.push_str(&format!(
                    "<figure><img src=\"{}\" alt=\"{}\" style=\"max-width:100%\"/><figcaption>{}</figcaption></figure>\n",
                    escape_html(url),
                    escape_html(&rich_text_to_plain(caption)),
                    spans_to_html(caption)
                ));
            }
            BlockContent::Table { data } => {
                out.push_str("<table>\n");
                for (r_idx, row) in data.rows.iter().enumerate() {
                    out.push_str("<tr>");
                    let tag = if r_idx == 0 && data.has_column_header {
                        "th"
                    } else {
                        "td"
                    };
                    for cell in row {
                        out.push_str(&format!("<{tag}>{}</{tag}>", spans_to_html(cell)));
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</table>\n");
            }
            BlockContent::Equation { expression } => {
                out.push_str(&format!(
                    "<div class=\"equation\"><code>{}</code></div>\n",
                    escape_html(expression)
                ));
            }
            BlockContent::Bookmark { url, title, .. } => {
                let label = title.as_deref().unwrap_or(url.as_str());
                out.push_str(&format!(
                    "<p><a href=\"{}\">{}</a></p>\n",
                    escape_html(url),
                    escape_html(label)
                ));
            }
            _ => {}
        }
        render_html_children(Some(&block.id), by_parent, out);
    }
}

fn spans_to_html(spans: &[RichTextSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        let mut html = escape_html(&s.text);
        if s.annotations.code {
            html = format!("<code>{html}</code>");
        }
        if s.annotations.bold {
            html = format!("<strong>{html}</strong>");
        }
        if s.annotations.italic {
            html = format!("<em>{html}</em>");
        }
        if s.annotations.underline {
            html = format!("<u>{html}</u>");
        }
        if s.annotations.strikethrough {
            html = format!("<s>{html}</s>");
        }
        if let Some(href) = &s.href {
            html = format!("<a href=\"{}\">{html}</a>", escape_html(href));
        }
        out.push_str(&html);
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Parse Markdown text into a list of Notra `BlockContent` items (plus extracted H1 title if present).
pub fn parse_markdown_to_blocks(markdown: &str) -> (Option<String>, Vec<BlockContent>) {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut title = None;
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_string();
            let lang = if lang.is_empty() {
                "plain".to_string()
            } else {
                lang
            };
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(BlockContent::Code {
                rich_text: vec![RichTextSpan::plain(code_lines.join("\n"))],
                language: lang,
                caption: Vec::new(),
            });
            continue;
        }

        // Equation block $$ ... $$
        if trimmed == "$$" {
            i += 1;
            let mut eq_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != "$$" {
                eq_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(BlockContent::Equation {
                expression: eq_lines.join("\n"),
            });
            continue;
        }

        // Divider
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            blocks.push(BlockContent::Divider {});
            i += 1;
            continue;
        }

        // Headings
        if let Some(rest) = trimmed.strip_prefix("# ") {
            if title.is_none() && blocks.is_empty() {
                title = Some(rest.trim().to_string());
            } else {
                blocks.push(BlockContent::Heading1 {
                    rich_text: parse_inline_markdown(rest.trim()),
                    color: NotionColor::Default,
                    is_toggleable: false,
                    collapsed: false,
                });
            }
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            blocks.push(BlockContent::Heading2 {
                rich_text: parse_inline_markdown(rest.trim()),
                color: NotionColor::Default,
                is_toggleable: false,
                collapsed: false,
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            blocks.push(BlockContent::Heading3 {
                rich_text: parse_inline_markdown(rest.trim()),
                color: NotionColor::Default,
                is_toggleable: false,
                collapsed: false,
            });
            i += 1;
            continue;
        }

        // Todos
        if let Some(rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            blocks.push(BlockContent::Todo {
                rich_text: parse_inline_markdown(rest),
                checked: false,
                color: NotionColor::Default,
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            blocks.push(BlockContent::Todo {
                rich_text: parse_inline_markdown(rest),
                checked: true,
                color: NotionColor::Default,
            });
            i += 1;
            continue;
        }

        // Bulleted list
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            blocks.push(BlockContent::BulletedList {
                rich_text: parse_inline_markdown(rest),
                color: NotionColor::Default,
            });
            i += 1;
            continue;
        }

        // Numbered list
        if let Some(dot_pos) = trimmed.find(". ") {
            if dot_pos > 0 && trimmed[..dot_pos].chars().all(|c| c.is_ascii_digit()) {
                blocks.push(BlockContent::NumberedList {
                    rich_text: parse_inline_markdown(&trimmed[dot_pos + 2..]),
                    color: NotionColor::Default,
                });
                i += 1;
                continue;
            }
        }

        // Quote / Callout
        if let Some(rest) = trimmed.strip_prefix("> ") {
            if let Some(note_body) = rest
                .strip_prefix("[!NOTE]")
                .or_else(|| rest.strip_prefix("[!TIP]"))
                .or_else(|| rest.strip_prefix("[!IMPORTANT]"))
            {
                blocks.push(BlockContent::Callout {
                    rich_text: parse_inline_markdown(note_body.trim()),
                    icon: "💡".into(),
                    color: NotionColor::BlueBg,
                });
            } else {
                blocks.push(BlockContent::Quote {
                    rich_text: parse_inline_markdown(rest),
                    color: NotionColor::Default,
                });
            }
            i += 1;
            continue;
        }

        // Markdown Table
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_trim = lines[i].trim();
                if !row_trim.starts_with('|') {
                    break;
                }
                let cells: Vec<&str> = row_trim
                    .trim_matches('|')
                    .split('|')
                    .map(|c| c.trim())
                    .collect();
                // Skip separator row like | --- | --- |
                let is_sep = cells
                    .iter()
                    .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '));
                if !is_sep {
                    rows.push(
                        cells
                            .into_iter()
                            .map(parse_inline_markdown)
                            .collect::<Vec<_>>(),
                    );
                }
                i += 1;
            }
            if !rows.is_empty() {
                blocks.push(BlockContent::Table {
                    data: TableData {
                        has_column_header: true,
                        has_row_header: false,
                        rows,
                    },
                });
            }
            continue;
        }

        // Default: Paragraph
        blocks.push(BlockContent::Paragraph {
            rich_text: parse_inline_markdown(trimmed),
            color: NotionColor::Default,
        });
        i += 1;
    }

    (title, blocks)
}

/// Lightweight inline Markdown parser supporting **bold**, *italic*, ~~strike~~, `code`, and [text](url).
pub fn parse_inline_markdown(text: &str) -> Vec<RichTextSpan> {
    let mut spans = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut buf = String::new();

    let flush = |buf: &mut String, spans: &mut Vec<RichTextSpan>| {
        if !buf.is_empty() {
            spans.push(RichTextSpan::plain(std::mem::take(buf)));
        }
    };

    while i < chars.len() {
        // Bold **...**
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_double(&chars, i + 2, '*') {
                flush(&mut buf, &mut spans);
                let inner: String = chars[i + 2..end].iter().collect();
                spans.push(RichTextSpan::bold(inner));
                i = end + 2;
                continue;
            }
        }
        // Strikethrough ~~...~~
        if i + 1 < chars.len() && chars[i] == '~' && chars[i + 1] == '~' {
            if let Some(end) = find_double(&chars, i + 2, '~') {
                flush(&mut buf, &mut spans);
                let inner: String = chars[i + 2..end].iter().collect();
                spans.push(RichTextSpan {
                    text: inner,
                    annotations: TextAnnotations {
                        strikethrough: true,
                        ..Default::default()
                    },
                    href: None,
                    mention: None,
                    is_equation: false,
                });
                i = end + 2;
                continue;
            }
        }
        // Inline code `...`
        if chars[i] == '`' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                flush(&mut buf, &mut spans);
                let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                spans.push(RichTextSpan::code(inner));
                i = i + 1 + end + 1;
                continue;
            }
        }
        // Italic *...*
        if chars[i] == '*' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '*') {
                flush(&mut buf, &mut spans);
                let inner: String = chars[i + 1..i + 1 + end].iter().collect();
                spans.push(RichTextSpan {
                    text: inner,
                    annotations: TextAnnotations {
                        italic: true,
                        ..Default::default()
                    },
                    href: None,
                    mention: None,
                    is_equation: false,
                });
                i = i + 1 + end + 1;
                continue;
            }
        }
        // Link [label](url)
        if chars[i] == '[' {
            if let Some(close_br) = chars[i + 1..].iter().position(|&c| c == ']') {
                let after_br = i + 1 + close_br + 1;
                if after_br < chars.len() && chars[after_br] == '(' {
                    if let Some(close_par) = chars[after_br + 1..].iter().position(|&c| c == ')') {
                        flush(&mut buf, &mut spans);
                        let label: String = chars[i + 1..i + 1 + close_br].iter().collect();
                        let href: String = chars[after_br + 1..after_br + 1 + close_par]
                            .iter()
                            .collect();
                        spans.push(RichTextSpan::link(label, href));
                        i = after_br + 1 + close_par + 1;
                        continue;
                    }
                }
            }
        }
        buf.push(chars[i]);
        i += 1;
    }

    flush(&mut buf, &mut spans);
    if spans.is_empty() {
        spans.push(RichTextSpan::plain(""));
    }
    spans
}

fn find_double(chars: &[char], start: usize, ch: char) -> Option<usize> {
    let mut j = start;
    while j + 1 < chars.len() {
        if chars[j] == ch && chars[j + 1] == ch {
            return Some(j);
        }
        j += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_markdown_import() {
        let md = "# Product Spec\n\n## Overview\n\nHello **world** with `rust` and [Neon](https://neon.tech).\n\n- [x] Offline SQLite\n- [ ] Cloud Sync\n\n```rust\nfn main() {}\n```\n";
        let (title, blocks) = parse_markdown_to_blocks(md);
        assert_eq!(title.as_deref(), Some("Product Spec"));
        assert_eq!(blocks.len(), 5);
        assert_eq!(blocks[0].block_type_name(), "heading_2");
        assert_eq!(blocks[2].block_type_name(), "todo");
        assert_eq!(blocks[4].block_type_name(), "code");
    }
}
