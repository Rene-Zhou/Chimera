//! Shared tag scanner for charset declarations and HTML Help sitemaps.

pub(crate) struct Tag<'a> {
    pub(crate) name: &'a [u8],
    pub(crate) closing: bool,
    attributes: &'a [u8],
}

impl<'a> Tag<'a> {
    pub(crate) fn attribute(&self, name: &[u8]) -> Option<&'a [u8]> {
        let mut attributes = self.attributes;
        std::iter::from_fn(|| next_attribute(&mut attributes))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }
}

pub(crate) fn tags(mut bytes: &[u8]) -> impl Iterator<Item = Tag<'_>> {
    std::iter::from_fn(move || {
        while let Some(start) = bytes.iter().position(|&byte| byte == b'<') {
            bytes = &bytes[start + 1..];
            if let Some(comment) = bytes.strip_prefix(b"!--") {
                let end = comment.windows(3).position(|window| window == b"-->")?;
                bytes = &comment[end + 3..];
                continue;
            }
            if matches!(bytes.first(), Some(b'!' | b'?')) {
                let end = bytes.iter().position(|&byte| byte == b'>')?;
                bytes = &bytes[end + 1..];
                continue;
            }
            let closing = bytes.starts_with(b"/");
            let name_start = usize::from(closing);
            let rest = &bytes[name_start..];
            if !rest.first().is_some_and(u8::is_ascii_alphabetic) {
                continue;
            }
            let name_len = rest
                .iter()
                .position(|byte| byte.is_ascii_whitespace() || b"/><".contains(byte))
                .unwrap_or(rest.len());
            let attributes = &rest[name_len..];
            let mut end = attributes;
            while next_attribute(&mut end).is_some() {}
            bytes = end;
            if let Some(tail) = end.strip_prefix(b">") {
                bytes = tail;
                return Some(Tag {
                    name: &rest[..name_len],
                    closing,
                    attributes: &attributes[..attributes.len() - end.len()],
                });
            }
        }
        None
    })
}

type Attribute<'a> = (&'a [u8], &'a [u8]);

// A new '<' outside an attribute value lets the caller resume after a broken tag.
fn next_attribute<'a>(input: &mut &'a [u8]) -> Option<Attribute<'a>> {
    loop {
        let rest = input.trim_ascii_start();
        *input = rest;
        match rest {
            [b'/', tail @ ..] => {
                *input = tail;
                continue;
            }
            [] | [b'>' | b'<', ..] => return None,
            _ => {}
        }
        let key_end = rest
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || b"=></".contains(byte))
            .unwrap_or(rest.len());
        let key = &rest[..key_end];
        *input = rest[key_end..].trim_ascii_start();
        let mut value = &[][..];
        if let Some(tail) = input.strip_prefix(b"=") {
            let rest = tail.trim_ascii_start();
            if let [quote @ (b'"' | b'\''), raw @ ..] = rest {
                *input = &[];
                let end = raw.iter().position(|byte| byte == quote)?;
                value = &raw[..end];
                *input = &raw[end + 1..];
            } else {
                let end = rest
                    .iter()
                    .position(|byte| byte.is_ascii_whitespace() || b"><".contains(byte))
                    .unwrap_or(rest.len());
                value = &rest[..end];
                *input = &rest[end..];
            }
        }
        if !key.is_empty() {
            return Some((key, value));
        }
    }
}
