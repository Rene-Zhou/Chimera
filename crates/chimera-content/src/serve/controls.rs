//! HHCtrl 降级内容的 HTML 渲染。
use super::{
    objects::Control,
    urls::{Links, component},
};
use html_escape::{encode_double_quoted_attribute as attr, encode_text};

impl Control {
    pub(super) fn render(&self, links: &Links) -> Result<String, &'static str> {
        let cmd = self.command_name();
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
                for (name, href, usage) in self.targets() {
                    if let Some(url) = links.url(href, usage, None) {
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
                if let Some((_, href, usage)) = self.targets().next()
                    && let Some(url) = links.url(href, usage, None)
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
