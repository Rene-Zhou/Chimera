use super::extract_text;

#[test]
fn visible_text_only_and_decode_entities_once() {
    let page = extract_text(
        r#"<head><title>  法术 &amp; 技能 </title>
            <style>.x{color:red}</style><STYLE>.b{font:2px}</STYLE></head>
            <body><h1>标题一</h1><!-- <h2>注释</h2> --><script>if(x<2){}</SCRIPT >
            <p title=">">这是&nbsp;正<b>文</b>。</p><p>&lt;script&gt; &amp;lt; &#x6CD5;&#26415;</p>
            <script>var y=2;<p>被丢弃</p></body>"#,
    );
    assert_eq!(page.title.as_deref(), Some("法术 & 技能"));
    assert_eq!(page.text, "标题一 这是 正文。 <script> &lt; 法术");
    assert_eq!(page.headings, ["标题一"]);
}

#[test]
fn headings_and_block_boundaries() {
    let page = extract_text(
        "<h1>第一章</h1><H2>火球 <b>术</b>的说明</H2><h3>未闭合<h4>第四</h4><h5>五</h5><h6>六</h6><h7>伪标题</h7>",
    );
    assert_eq!(
        page.headings,
        ["第一章", "火球 术 的说明", "未闭合", "第四", "五", "六"]
    );
    assert_eq!(
        extract_text("<h2/><p>正文</p><h3>真标题</h3>").headings,
        ["真标题"]
    );
    assert_eq!(
        extract_text("甲<p>乙</p>丙<br>丁<table><tr><td>A</td><td>B</td></tr></table>尾").text,
        "甲 乙 丙 丁 A B 尾"
    );
    assert_eq!(extract_text("<p>没有标题的正文</p>").title, None);
}

#[test]
fn malformed_and_oversized_input_is_bounded() {
    assert_eq!(
        extract_text("x < 3 && 4 > 2<!--oops").text,
        "x < 3 && 4 > 2"
    );
    assert_eq!(
        extract_text("<title> </title><p>甲<template>模板</template><span hidden>隐藏</span>乙")
            .text,
        "甲乙"
    );
    for s in [
        "<",
        "😀<p a='",
        "<script>未闭合",
        "&#999999999999999999999999999999;",
        "<h1><h2>",
    ] {
        extract_text(s);
    }
    let s = "界".repeat(6_000_000);
    assert!(extract_text(&s).text.len() <= 16 * 1024 * 1024);
}

#[test]
fn skips_inline_hidden_content_and_recovers_after_limits() {
    let page = extract_text(
        r#"<p>A<span style="color:black; DISPLAY : none !important">内部</span>B</p><div style="visibility: hidden"><h2>隐藏</h2></div><p>尾</p>"#,
    );
    assert_eq!(page.text, "AB 尾");
    assert!(page.headings.is_empty());
    let page = extract_text(&"<h1>标题</h1>".repeat(8200));
    assert_eq!(page.headings.len(), 8192);
    assert_eq!(page.text.split_whitespace().count(), 8200);
}

#[test]
fn numeric_named_and_split_references_in_text() {
    let html = "caf&#233 noir &#xE9! &#128 &#0; &#xD800 &#1114112; &amp &ltb &copycat &bogus; &#x &# &#65<b>2</b>";
    assert_eq!(
        extract_text(html).text,
        "café noir é! € � � � & <b ©cat &bogus; &#x &# A2"
    );
    let html = format!("&#{}65; &amp;lt;", "0".repeat(100_000));
    assert_eq!(extract_text(&html).text, "A &lt;");
}

#[test]
fn visible_raw_and_preformatted_text() {
    let html = "A<xmp><a>&amp;</a></xmp><listing>caf&#233</listing><style>bad</style><script>bad</script>B";
    assert_eq!(extract_text(html).text, "A <a>&amp;</a> café B");
}

#[test]
fn deep_nesting_is_bounded() {
    let html = format!(
        "start{}end{}",
        "<div>".repeat(100_000),
        "</div>".repeat(100_000)
    );
    let text = extract_text(&html).text;
    assert!(matches!(text.as_str(), "start" | "start end"));
}

#[test]
fn references_survive_every_chunk_boundary() {
    let html = "<title>&lt;X</title><p>a&#233!&#x41;&copy;&#66</p><p>&amp;lt;</p>";
    for size in 1..html.len() {
        let page = super::extract_chunks(html.as_bytes().chunks(size));
        assert_eq!(page.title.as_deref(), Some("<X"));
        assert_eq!(page.text, "aé!A©B &lt;");
    }
}

#[test]
fn excludes_browser_fallback_but_keeps_raw_visible_text() {
    let html = "<h1>A<iframe>hidden</iframe><noembed>hidden</noembed><noframes>hidden</noframes><noscript><h2>hidden</h2></noscript>B</h1><xmp>raw</xmp><listing>list</listing><plaintext>plain";
    for size in [1, 17, html.len()] {
        let page = super::extract_chunks(html.as_bytes().chunks(size));
        assert_eq!(page.text, "AB raw list plain");
        assert_eq!(page.headings, ["AB"]);
    }
}

#[test]
fn anchors_share_extraction_offsets_and_ignore_hidden_nodes() {
    let html = "<p>甲😀</p><script id='a'>secret</script><a name='a'></a> 乙 <b id='a'>丙</b>";
    let (page, position) = super::extract_text_at(html, Some("a"));
    assert_eq!(page, super::extract_text(html));
    assert_eq!(position, Some(3));
    assert_eq!(super::extract_text_at(html, Some("missing")).1, None);
}
