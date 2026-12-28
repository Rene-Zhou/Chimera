//! HTML → 纯文本提取，供检索（`chimera-index`）与 AI 工具使用。
//!
//! **实现归属：WP1.4**（本目录归 WP1.4 独占，`chimera-content` 的其余部分归 WP1.3）。
//! 移植 v1 的 `CHMTextExtractor`（`Sources/ChimeraCore/CHMSearchIndex.swift` 中的 `title`、
//! `headings`、`plainText`，含单趟 script/style 剥离与实体解码）及其测试。

mod references;

use std::cell::RefCell;
use std::rc::Rc;

use lol_html::html_content::TextType;
use lol_html::{HtmlRewriter, MemorySettings, Settings, doc_text, element, end_tag};

/// 一个页面提取出的文本。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageText {
    /// `<title>` 的文本（去空白；缺失为 `None`）。
    pub title: Option<String>,
    /// `<h1>`～`<h6>` 的文本，按出现顺序。
    pub headings: Vec<String>,
    /// 正文纯文本：去掉标签、script/style、注释，实体已解码，连续空白折叠为一个空格。
    /// 块级元素边界处保证有空白（避免相邻段落粘连成一个词）。
    pub text: String,
}

const MAX_HTML: usize = 16 * 1024 * 1024;
const MAX_HEADINGS: usize = 8192;

/// 从已解码为 UTF-8 的 HTML 中提取文本。对任意输入都不得 panic。
/// 只扫描前 16 MiB（截到字符边界），解析预算耗尽时返回已取得的文本，最多保留 8192 条小标题。
pub fn extract_text(html: &str) -> PageText {
    extract_text_at(html, None).0
}

/// 与 `extract_text` 共用一次解析，另返回指定可见 id 或旧式 a[name] 后首个正文字符的位置。
/// 位置以 Unicode 标量计，页尾锚点返回全文长度。未指定锚点或找不到时位置为空。
pub fn extract_text_at(html: &str, fragment: Option<&str>) -> (PageText, Option<usize>) {
    extract(
        [&html.as_bytes()[..html.floor_char_boundary(MAX_HTML)]],
        fragment,
    )
}

#[cfg(test)]
fn extract_chunks<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> PageText {
    extract(chunks, None).0
}

fn extract<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
    fragment: Option<&str>,
) -> (PageText, Option<usize>) {
    let state = Rc::new(RefCell::new(Extractor::default()));
    let settings = Settings::new()
        .with_strict(false)
        .with_memory_settings(MemorySettings::new().with_max_allowed_memory_usage(2 * 1024 * 1024))
        .append_element_content_handler(element!("*", |el| {
            let name = el.tag_name();
            let hidden = el.has_attribute("hidden")
                || el
                    .get_attribute("style")
                    .is_some_and(|style| hidden_style(&style))
                || matches!(
                    name.as_str(),
                    "template"
                        | "script"
                        | "style"
                        | "iframe"
                        | "noembed"
                        | "noframes"
                        | "noscript"
                );
            let heading = matches!(name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
            let block = heading
                || matches!(
                    name.as_str(),
                    "address"
                        | "article"
                        | "aside"
                        | "blockquote"
                        | "body"
                        | "br"
                        | "caption"
                        | "center"
                        | "dd"
                        | "details"
                        | "dialog"
                        | "div"
                        | "dl"
                        | "dt"
                        | "fieldset"
                        | "figcaption"
                        | "figure"
                        | "footer"
                        | "form"
                        | "header"
                        | "hr"
                        | "li"
                        | "listing"
                        | "xmp"
                        | "plaintext"
                        | "main"
                        | "nav"
                        | "ol"
                        | "p"
                        | "pre"
                        | "section"
                        | "summary"
                        | "table"
                        | "td"
                        | "th"
                        | "tr"
                        | "ul"
                );
            let title = name == "title";
            let mut s = state.borrow_mut();
            if s.hidden || hidden {
                if !s.hidden && el.can_have_content() {
                    s.hidden = true;
                    let state = Rc::clone(&state);
                    el.on_end_tag(end_tag!(move |_| {
                        state.borrow_mut().hidden = false;
                        Ok(())
                    }))?;
                }
                return Ok(());
            }
            if let Some(target) = fragment
                && s.anchor.is_none()
                && !s.in_title
                && !title
            {
                let matches = |attr: &str| {
                    el.get_attribute(attr)
                        .is_some_and(|v| html_escape::decode_html_entities(&v) == target)
                };
                if matches("id") || (name == "a" && matches("name")) {
                    s.anchor = Some(s.body.value.len());
                }
            }
            if block {
                s.body.space();
            }
            if heading {
                s.finish_heading();
                if !el.is_self_closing() && s.page.headings.len() < MAX_HEADINGS {
                    s.heading = Some(Words::default());
                }
            } else if let Some(h) = &mut s.heading {
                h.space();
            }
            if title {
                s.in_title = true;
            }
            if el.can_have_content() && (block || title || s.heading.is_some()) {
                let state = Rc::clone(&state);
                el.on_end_tag(end_tag!(move |_| {
                    let mut s = state.borrow_mut();
                    if block {
                        s.body.space();
                    }
                    if heading {
                        s.finish_heading();
                    } else if let Some(h) = &mut s.heading {
                        h.space();
                    }
                    if title {
                        s.finish_title();
                    }
                    Ok(())
                }))?;
            }
            Ok(())
        }))
        .append_document_content_handler(doc_text!(|chunk| {
            let mut s = state.borrow_mut();
            if s.hidden || chunk.text_type() == TextType::ScriptData {
                return Ok(());
            }
            if chunk.text_type().allows_html_entities() {
                s.decoded(chunk.as_str(), chunk.last_in_text_node());
            } else {
                s.push(chunk.as_str());
            }
            Ok(())
        }));
    let mut rewriter = HtmlRewriter::new(settings, |_: &[u8]| {});
    if chunks
        .into_iter()
        .all(|input| rewriter.write(input).is_ok())
    {
        let _ = rewriter.end();
    }
    let mut s = state.borrow_mut();
    s.finish_heading();
    s.finish_title();
    s.page.text = std::mem::take(&mut s.body.value);
    let position = s.anchor.map(|byte| {
        let text = &s.page.text;
        text[..byte].chars().count() + usize::from(text[byte..].starts_with(' '))
    });
    (std::mem::take(&mut s.page), position)
}

// 只识别内联的显式隐藏声明，不运行脚本、不加载样式表。
fn hidden_style(style: &str) -> bool {
    style
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .any(|(key, value)| {
            let value = value.split('!').next().unwrap_or_default().trim();
            (key.trim().eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none"))
                || (key.trim().eq_ignore_ascii_case("visibility")
                    && value.eq_ignore_ascii_case("hidden"))
        })
}

#[derive(Default)]
struct Extractor {
    anchor: Option<usize>,
    page: PageText,
    body: Words,
    title: Words,
    heading: Option<Words>,
    in_title: bool,
    hidden: bool,
    reference: references::Reference,
}

impl Extractor {
    fn push(&mut self, text: &str) {
        if self.in_title {
            self.title.push(text);
        } else {
            self.body.push(text);
            if let Some(h) = &mut self.heading {
                h.push(text);
            }
        }
    }

    fn finish_title(&mut self) {
        self.in_title = false;
        let title = std::mem::take(&mut self.title).value;
        if self.page.title.is_none() && !title.is_empty() {
            self.page.title = Some(title);
        }
    }

    fn finish_heading(&mut self) {
        if let Some(heading) = self.heading.take()
            && !heading.value.is_empty()
        {
            self.page.headings.push(heading.value);
        }
    }
}

#[derive(Default)]
struct Words {
    value: String,
    pending_space: bool,
}

impl Words {
    fn space(&mut self) {
        self.pending_space = !self.value.is_empty();
    }

    fn push(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.space();
            } else {
                if self.pending_space {
                    self.value.push(' ');
                    self.pending_space = false;
                }
                self.value.push(c);
            }
        }
    }
}

#[cfg(test)]
mod tests;
