//! HHCtrl 的参数在开始标签之后才可知。按嵌套层次收集，到结束标签时输出降级内容。
use html_escape::{encode_double_quoted_attribute as attr, encode_text};
use lol_html::{
    HandlerResult,
    html_content::{ContentType, Element},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use super::rewrite::{Links, attribute, component};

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
                end.after(&control.render(&links)?, ContentType::Html);
            }
            Ok(())
        }))
    }

    pub fn param(&self, el: &Element<'_, '_>) -> HandlerResult {
        if let Some(Some(control)) = self.0.borrow_mut().last_mut()
            && let (Some(name), Some(value)) = (attribute(el, "name"), attribute(el, "value"))
        {
            let key = name.trim().to_ascii_lowercase();
            match key.as_str() {
                "command" => control.command = value,
                "button" => control.button = value,
                "defaulttopic" => control.default = value,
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
    default: String,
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
                    if let Some(url) = links.local_url(href) {
                        let text = if name.is_empty() { href } else { name };
                        details.push_str(&format!(
                            r#"<li><a href="{}">{}</a></li>"#,
                            attr(&url),
                            encode_text(text)
                        ));
                        if details.len() > 2 * 1024 * 1024 {
                            return Err("HHCtrl 输出超过上限");
                        }
                    }
                }
                details.push_str("</ul>");
            }
            "alink" | "klink" => {
                let mut url = format!(
                    "{}?type={kind}&file={}&keyword={}",
                    links.opts.reserved_url("klink"),
                    component(first),
                    component(self.items.get(&2).map_or("", String::as_str))
                );
                if !self.default.is_empty()
                    && let Some(default) = links.local_url(&self.default)
                {
                    url.push_str("&default=");
                    url.push_str(&component(&default));
                }
                return Ok(format!(r#"<a href="{}">{label}</a>"#, attr(&url)));
            }
            "splash" => {
                if !first.is_empty()
                    && let Some(url) = links.local_url(first)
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
