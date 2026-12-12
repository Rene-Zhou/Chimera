//! HHCtrl 的参数在开始标签之后才可知。按嵌套层次收集，到结束标签时输出降级内容。
use html_escape::{encode_double_quoted_attribute as attr, encode_text};
use lol_html::{
    HandlerResult,
    html_content::{ContentType, Element},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use super::{
    rewrite::attribute,
    urls::{Links, Usage, component},
};

const HHCTRL: &str = "adb880a6-d8ff-11cf-9377-00aa003b7a11";

#[derive(Default)]
pub(super) struct Controls(Rc<RefCell<Vec<Option<Control>>>>);

impl Controls {
    pub fn start(&self, el: &mut Element<'_, '_>, links: &Rc<Links>) -> HandlerResult {
        if !el.can_have_content() {
            return Ok(());
        }
        let hhctrl = attribute(el, "classid").is_some_and(|id| {
            let id = id.trim().to_ascii_lowercase();
            id.strip_prefix("clsid:")
                .unwrap_or(&id)
                .trim_matches(['{', '}'])
                == HHCTRL
        });
        if self.0.borrow().len() >= 128 {
            return Err("OBJECT 嵌套过深".into());
        }
        self.0.borrow_mut().push(hhctrl.then(Control::default));
        if hhctrl {
            el.remove();
        }
        let stack = Rc::clone(&self.0);
        let links = Rc::clone(links);
        el.on_end_tag(Box::new(move |end| {
            if let Some(Some(control)) = stack.borrow_mut().pop() {
                let rendered = control.render(&links)?;
                links.budget.charge(rendered.len())?;
                end.after(&rendered, ContentType::Html);
            }
            Ok(())
        }))
    }

    pub fn param(&self, el: &Element<'_, '_>, links: &Links) -> HandlerResult {
        if let Some(Some(control)) = self.0.borrow_mut().last_mut()
            && let (Some(name), Some(value)) = (attribute(el, "name"), attribute(el, "value"))
        {
            links.budget.charge(name.len() + value.len())?;
            let key = name.trim().to_ascii_lowercase();
            match key.as_str() {
                "command" => control.command = value,
                "button" => control.button = value,
                _ => {
                    if let Some(n) = key.strip_prefix("item").and_then(|s| s.parse::<u32>().ok()) {
                        if control.items.len() >= 1024 {
                            return Err("HHCtrl 参数过多".into());
                        }
                        control.items.insert(n, value);
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Control {
    command: String,
    button: String,
    items: BTreeMap<u32, String>,
}

impl Control {
    fn render(&self, links: &Links) -> Result<String, &'static str> {
        let cmd = self.command.split(',').next().unwrap_or_default().trim();
        let title = self
            .button
            .split_once(':')
            .map(|(_, s)| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(if cmd.is_empty() { "HTML Help" } else { cmd });
        let label = encode_text(title);
        let first = self.items.get(&1).map_or("", |s| s.trim());
        let kind = cmd.to_ascii_lowercase();
        let mut details = String::new();
        match kind.as_str() {
            "related topics" | "relatedtopics" => {
                details.push_str("<ul>");
                for value in self.items.values() {
                    let mut fields = value.split(';').map(str::trim);
                    let name = fields.next().unwrap_or_default();
                    let href = fields.next().unwrap_or(name);
                    if let Some(url) = links.url(href, Usage::Control, None) {
                        let text = if name.is_empty() { href } else { name };
                        let item = format!(
                            r#"<li><a href="{}">{}</a></li>"#,
                            attr(&url),
                            encode_text(text)
                        );
                        if item.len() > 2 * 1024 * 1024 - details.len() {
                            return Err("HHCtrl 输出超过上限");
                        }
                        links.budget.charge(item.len())?;
                        details.push_str(&item);
                    }
                }
                details.push_str("</ul>");
            }
            "alink" | "klink" => {
                // Item1 是书名，DefaultTopic 是后备导航，都不能进入查询。
                let keywords = bounded_keywords(self.items.get(&2).map_or("", String::as_str));
                let url = format!(
                    "{}?type={kind}&keywords={}",
                    links.opts.reserved_url("klink"),
                    component(&keywords)
                );
                return Ok(format!(r#"<a href="{}">{label}</a>"#, attr(&url)));
            }
            "splash" => {
                if !first.is_empty()
                    && let Some(url) = links.url(first, Usage::LocalOnly, None)
                {
                    details = format!(
                        r#"<a href="{0}"><img src="{0}" alt="{1}"></a>"#,
                        attr(&url),
                        attr(title)
                    );
                }
            }
            "close" => details.push_str("请使用阅读器的关闭标签页命令。"),
            "winhelp" => {
                details = format!(
                    "WinHelp · {} · {}",
                    encode_text(first),
                    encode_text(self.items.get(&2).map_or("", String::as_str))
                )
            }
            _ => details.push_str("此 HTML Help 控件不可用。"),
        }
        Ok(format!(
            "<details><summary>{label}</summary>{details}</details>"
        ))
    }
}

// 按主界面 JS 的 UTF-16 长度限制，不截断代理对，分隔符也占一个单位。
fn bounded_keywords(input: &str) -> String {
    let mut words = String::new();
    let mut remaining = 1024;
    for word in input
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(32)
    {
        if !words.is_empty() {
            if remaining <= 1 {
                break;
            }
            remaining -= 1;
            words.push(';');
        }
        for c in word.chars() {
            if remaining < c.len_utf16() {
                if words.ends_with(';') {
                    words.pop();
                }
                return words;
            }
            words.push(c);
            remaining -= c.len_utf16();
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::{ServeOptions, rewrite::Budget};
    use chimera_locator::BookId;

    #[test]
    fn related_topics_share_a_single_request_budget() {
        let origin = "chm://book/";
        let links = Links {
            opts: ServeOptions {
                book: BookId::from_content(b"book"),
                book_encoding: encoding_rs::UTF_8,
                path_encoding: encoding_rs::UTF_8,
                origin_base: origin.into(),
                inject_theme: false,
                frame_ancestors: vec![],
            },
            origin: url::Url::parse(origin).unwrap(),
            base: "/a.htm".into(),
            budget: Budget::new(64),
        };
        let control = Control {
            command: "Related Topics".into(),
            items: [(1, "label;target.htm".into())].into(),
            ..Control::default()
        };
        assert!(control.render(&links).is_ok());
        assert!(control.render(&links).is_err());
    }
}
