//! 临时实现，WP1.7 将替换为 `chimera_content::path` 与 `chimera_chm::sitemap`。

use lol_html::element;

use crate::html::{HtmlError, attribute, rewrite};

pub(crate) fn locals(html: &str) -> Result<Vec<String>, HtmlError> {
    let mut locals = Vec::new();
    rewrite(
        html,
        vec![element!("param[name=Local i][value]", |element| {
            if let Some(local) = attribute(element, "value") {
                locals.push(local);
            }
            Ok(())
        })],
    )?;
    Ok(locals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_local_parameters_even_without_balanced_objects() {
        let html = r#"<ul><li><OBJECT><param name=Name value="Title">
            <param Name=LoCaL value="a&amp;b.htm"><li><param name="Local" value='x.htm#y'>
            <!-- <param name=Local value=ignored.htm> -->"#;
        assert_eq!(locals(html).unwrap(), ["a&b.htm", "x.htm#y"]);
    }
}
