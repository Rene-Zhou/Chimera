//! 生产渲染与语料统计共用 HHCtrl 参数收集和链接选择逻辑。
use super::policy::{Usage, attribute};
use lol_html::{
    HandlerResult,
    html_content::{Element, EndTag},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const HHCTRL: &str = "adb880a6-d8ff-11cf-9377-00aa003b7a11";

#[derive(Default)]
pub(super) struct Controls(Rc<RefCell<Vec<Option<Control>>>>);

impl Controls {
    pub fn inside_removed(&self) -> bool {
        self.0.borrow().iter().any(Option::is_some)
    }

    pub fn start(
        &self,
        el: &mut Element<'_, '_>,
        finish: impl FnOnce(Control, &mut EndTag<'_>) -> HandlerResult + 'static,
    ) -> HandlerResult {
        if !el.can_have_content() {
            return Ok(());
        }
        // 已删除控件内的嵌套 OBJECT 只占栈位，隔开内外参数，不生成第二份降级内容。
        let hhctrl = !self.inside_removed()
            && attribute(el, "classid").is_some_and(|id| {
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
        el.on_end_tag(Box::new(move |end| {
            if let Some(Some(control)) = stack.borrow_mut().pop() {
                finish(control, end)?;
            }
            Ok(())
        }))
    }

    pub fn param(
        &self,
        el: &Element<'_, '_>,
        charge: impl FnOnce(usize) -> Result<(), &'static str>,
    ) -> HandlerResult {
        if let Some(Some(control)) = self.0.borrow_mut().last_mut()
            && let (Some(name), Some(value)) = (attribute(el, "name"), attribute(el, "value"))
        {
            charge(name.len() + value.len())?;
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
pub(super) struct Control {
    pub command: String,
    pub button: String,
    pub items: BTreeMap<u32, String>,
}

impl Control {
    pub fn command_name(&self) -> &str {
        self.command.split(',').next().unwrap_or_default().trim()
    }

    // 只有 Related Topics 和 Splash 会把参数渲染为直接地址。
    pub fn targets(&self) -> impl Iterator<Item = (&str, &str, Usage)> {
        let kind = self.command_name().to_ascii_lowercase();
        self.items
            .iter()
            .filter_map(move |(&n, value)| match kind.as_str() {
                "related topics" | "relatedtopics" => {
                    let mut fields = value.split(';').map(str::trim);
                    let name = fields.next().unwrap_or_default();
                    let href = fields.next().unwrap_or(name);
                    Some((name, href, Usage::Control))
                }
                "splash" if n == 1 && !value.trim().is_empty() => {
                    Some(("", value.trim(), Usage::LocalOnly))
                }
                _ => None,
            })
    }
}
