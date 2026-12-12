//! 静态 CSS。按 CSS token 的原始区间替换 URL，注释、普通字符串和其余语法不重新序列化。
use super::{ContentService, MAX_BODY, policy::Usage, urls::Links};
use chimera_chm::encoding::Encoding;
use cssparser::{ParseError, Parser, ParserInput, Token, serialize_string};
use encoding_rs::{UTF_8, UTF_16BE, UTF_16LE};

const MAX_DEPTH: usize = 64;

// CSS 编码声明必须是文件开头的 @charset "...";，并且在前 1024 字节内结束。
fn charset(bytes: &[u8]) -> Option<(&[u8], usize)> {
    let prefix = b"@charset \"";
    let head = &bytes[..bytes.len().min(1024)];
    let rest = head.strip_prefix(prefix)?;
    let n = rest.iter().position(|&b| b == b'"')?;
    rest[n..]
        .starts_with(b"\";")
        .then_some((&rest[..n], prefix.len() + n + 2))
}

pub(super) fn stylesheet(service: &ContentService, path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let links = Links::new(&service.opts, path)?;
    // CHM 没有 HTTP charset。BOM 优先，声明和书的默认编码依次兜底。
    let enc = Encoding::for_bom(bytes)
        .map(|(enc, _)| enc)
        .or_else(|| {
            let (label, _) = charset(bytes)?;
            let declared = Encoding::for_label(label)?;
            // CSS Syntax：无 BOM 的 UTF-16 声明按 UTF-8 处理。
            Some(if declared == UTF_16LE || declared == UTF_16BE {
                UTF_8
            } else {
                declared
            })
        })
        .unwrap_or(service.opts.book_encoding);
    let (text, _) = enc.decode_with_bom_removal(bytes);
    links.budget.charge(bytes.len() + text.len()).ok()?;
    let start = charset(text.as_bytes()).map_or(0, |(_, n)| n);
    Some(
        rewrite(&text[start..], &links, service, MAX_BODY)
            .ok()?
            .into_bytes(),
    )
}

pub(super) fn rewrite(
    css: &str,
    links: &Links,
    service: &ContentService,
    limit: usize,
) -> Result<String, &'static str> {
    let mut scan = Scan {
        css,
        links,
        service,
        limit,
        copied: 0,
        output: String::new(),
    };
    let mut input = ParserInput::new(css);
    scan.tokens(&mut Parser::new(&mut input), 0, Strings::None)
        .map_err(|_| "CSS 嵌套或改写超过上限")?;
    scan.push(&css[scan.copied..])?;
    Ok(scan.output)
}

#[derive(Clone, Copy, PartialEq)]
enum Strings {
    None,
    ImageSource,
    All,
}

struct Scan<'a> {
    css: &'a str,
    links: &'a Links,
    service: &'a ContentService,
    limit: usize,
    copied: usize,
    output: String,
}

impl Scan<'_> {
    fn push(&mut self, s: &str) -> Result<(), &'static str> {
        if s.len() > self.limit - self.output.len() {
            return Err("CSS 输出超过上限");
        }
        self.links.budget.charge(s.len())?;
        self.output.push_str(s);
        Ok(())
    }

    fn replace(
        &mut self,
        start: usize,
        end: usize,
        href: &str,
        wrap: bool,
    ) -> Result<(), &'static str> {
        // 本地片段（例如 SVG 滤镜）仍相对于引用样式的文档。
        if href.trim().is_empty() || href.starts_with('#') {
            return Ok(());
        }
        // 即使展开后超长而被删除，相对地址也已消耗基准目录的解析工作量。
        if !href.trim_start().starts_with(['/', '\\']) {
            self.links.budget.charge(self.links.css_base_cost)?;
        }
        let url = self
            .links
            .url(href, Usage::Css, Some(self.service))
            .unwrap_or_default();
        if !url.is_empty() && url == href {
            return Ok(());
        }
        self.push(&self.css[self.copied..start])?;
        if wrap {
            self.push("url(")?;
        }
        let mut quoted = String::new();
        serialize_string(&url, &mut quoted).map_err(|_| "CSS 字符串转义失败")?;
        // HTML 的 style 是原始文本，不能让 CSS 转义还原出的 < 组成结束标签。
        self.push(&quoted.replace('<', "\\3C "))?;
        if wrap {
            self.push(")")?;
        }
        self.copied = end;
        Ok(())
    }

    fn tokens<'i>(
        &mut self,
        input: &mut Parser<'i, '_>,
        depth: usize,
        mut strings: Strings,
    ) -> Result<(), ParseError<'i, ()>> {
        if depth >= MAX_DEPTH {
            return Err(input.new_custom_error(()));
        }
        let mut import = false;
        let mut namespace = false;
        loop {
            let start = input.position().byte_index();
            let Ok(token) = input.next_including_whitespace_and_comments() else {
                return Ok(());
            };
            // 分词器已经按 CSS 语法还原函数名、@ 关键字和 URL 中的转义。
            match token {
                Token::WhiteSpace(_) | Token::Comment(_) => continue,
                Token::Semicolon => namespace = false,
                _ if namespace => continue,
                Token::AtKeyword(name) => {
                    namespace = name.eq_ignore_ascii_case("namespace");
                    import = name.eq_ignore_ascii_case("import");
                    continue;
                }
                Token::Ident(name)
                    if strings == Strings::ImageSource
                        && (name.eq_ignore_ascii_case("rtl")
                            || name.eq_ignore_ascii_case("ltr")) =>
                {
                    continue;
                }
                Token::UnquotedUrl(href) | Token::QuotedString(href) => {
                    let href = href.clone();
                    let wrap = matches!(token, Token::UnquotedUrl(_));
                    if wrap || import || strings != Strings::None {
                        self.replace(start, input.position().byte_index(), &href, wrap)
                            .map_err(|_| input.new_custom_error(()))?;
                    }
                }
                Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock => {
                    let strings = match token {
                        Token::Function(name) if name.eq_ignore_ascii_case("image") => {
                            Strings::ImageSource
                        }
                        Token::Function(name)
                            if ["url", "image-set", "-webkit-image-set"]
                                .iter()
                                .any(|s| name.eq_ignore_ascii_case(s)) =>
                        {
                            Strings::All
                        }
                        _ => Strings::None,
                    };
                    input.parse_nested_block(|inner| self.tokens(inner, depth + 1, strings))?;
                }
                _ => {}
            }
            import = false;
            if strings == Strings::ImageSource {
                strings = Strings::None;
            }
        }
    }
}
