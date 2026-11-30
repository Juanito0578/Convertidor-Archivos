use crate::{Error, Format, Result};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

pub(crate) fn convert(input: &[u8], from: Format, to: Format) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(input).map_err(|e| Error::decode(from, e))?;
    let out = match (from, to) {
        (Format::Markdown, Format::Html) => markdown_to_html(text),
        (Format::Markdown, Format::Txt) => markdown_to_text(text),
        (Format::Html, Format::Txt) => html_to_text(text),
        (Format::Txt, Format::Html) => text_to_html(text),
        (Format::Txt, Format::Markdown) => text.to_string(),
        _ => return Err(Error::Unsupported { from, to }),
    };
    Ok(out.into_bytes())
}

fn markdown_to_html(md: &str) -> String {
    let mut html = String::new();
    pulldown_cmark::html::push_html(
        &mut html,
        Parser::new_ext(md, pulldown_cmark::Options::all()),
    );
    html
}

fn markdown_to_text(md: &str) -> String {
    let mut out = String::new();
    for ev in Parser::new_ext(md, pulldown_cmark::Options::all()) {
        match ev {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::Start(Tag::Item) => out.push_str("- "),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock) => {
                out.push_str("\n\n")
            }
            Event::End(TagEnd::Item) => out.push('\n'),
            Event::Rule => out.push_str("\n---\n\n"),
            _ => {}
        }
    }
    out.trim_end().to_string() + "\n"
}

fn text_to_html(text: &str) -> String {
    let mut out = String::new();
    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        out.push_str("<p>");
        out.push_str(&escape(para).replace('\n', "<br>\n"));
        out.push_str("</p>\n");
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn html_to_text(html: &str) -> String {
    const BLOCK: &[&str] = &[
        "p",
        "div",
        "br",
        "li",
        "tr",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "pre",
        "blockquote",
        "hr",
        "ul",
        "ol",
        "table",
    ];
    let mut out = String::new();
    let mut rest = html;
    let mut skip_until: Option<&str> = None;

    while let Some(start) = rest.find('<') {
        if skip_until.is_none() {
            out.push_str(&decode_entities(&rest[..start]));
        }
        rest = &rest[start..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];

        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let closing = tag.starts_with('/');

        match skip_until {
            Some(n) if closing && name == n => skip_until = None,
            Some(_) => {}
            None if !closing && (name == "script" || name == "style") => {
                skip_until = Some(if name == "script" { "script" } else { "style" })
            }
            None if BLOCK.contains(&name.as_str()) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                if closing && matches!(name.as_str(), "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
                {
                    out.push('\n');
                }
            }
            None => {}
        }
    }
    if skip_until.is_none() {
        out.push_str(&decode_entities(rest));
    }
    out.trim().to_string() + "\n"
}

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}
