use chimera_chm::sitemap::parse_sitemap;
use encoding_rs::{GB18030, UTF_8};

#[test]
fn parses_synthetic_toc_nesting_with_omitted_end_tags() {
    let sitemap = parse_sitemap(
        r#"
        <UL><LI><OBJECT type="text/sitemap">
        <param name="Name" value="第一章"><param name="Local" value="ch1.htm">
        <UL><LI><OBJECT type="text/sitemap">
        <param name="Name" value="第一节"><param name="Local" value="ch1s1.htm">
        <LI><OBJECT type="text/sitemap">
        <param name="Name" value="第二节"><param name="Local" value="ch1s2.htm#section">
        </UL>
        <LI><OBJECT type="text/sitemap">
        <param name="Name" value="第二章"><param name="Local" value="ch2.htm">
        "#
        .as_bytes(),
        UTF_8,
    );
    assert_eq!(sitemap.items.len(), 2);
    assert_eq!(sitemap.items[0].name, "第一章");
    assert_eq!(sitemap.items[0].local.as_deref(), Some("ch1.htm"));
    assert_eq!(sitemap.items[0].children.len(), 2);
    assert_eq!(sitemap.items[0].children[1].name, "第二节");
    assert_eq!(
        sitemap.items[0].children[1].local.as_deref(),
        Some("ch1s2.htm#section")
    );
    assert_eq!(sitemap.items[1].name, "第二章");
    assert!(sitemap.items[1].children.is_empty());
}

#[test]
fn retains_site_properties_and_merge_without_a_local_target() {
    let sitemap = parse_sitemap(
        br#"
        </UL><OBJECT type="text/site properties">
        <param name=Font value=",13,134"><param name=FrameName value=right>
        </OBJECT><!-- <OBJECT><param name=Name value=ignored></OBJECT> -->
        <UL><LI><OBJECT type="text/sitemap">
        <PARAM name="Name" value="Appendix &amp; &#x4e00; > &#50;">
        <PARAM name="Merge" value="appendix.hhc">
        </OBJECT></UL>
        "#,
        UTF_8,
    );
    assert_eq!(
        sitemap.properties,
        [
            ("Font".into(), ",13,134".into()),
            ("FrameName".into(), "right".into())
        ]
    );
    assert_eq!(sitemap.items.len(), 1);
    let item = &sitemap.items[0];
    assert_eq!(item.name, "Appendix & 一 > 2");
    assert_eq!(item.merge.as_deref(), Some("appendix.hhc"));
    assert_eq!(item.local, None);
}

#[test]
fn parses_hhk_keywords_multiple_targets_and_double_names() {
    let sitemap = parse_sitemap(
        br#"
        <UL><LI><OBJECT type="text/sitemap">
        <param name="Keyword" value="Check">
        <param name="Name" value="Check details">
        <param name="Local" value="check.htm">
        <param name="Local" value="check2.htm">
        </OBJECT>
        <LI><OBJECT type="text/sitemap">
        <param name="Name" value="Book\Chapter\Term">
        <param name="Name" value="Term">
        <param name="Local" value="term.htm">
        <param name="URL" value="its:other.chm::/term.htm">
        <param name="See Also" value="Other">
        <param name="ImageNumber" value="42">
        <param name="Custom" value="entry">
        </OBJECT></UL>
        "#,
        UTF_8,
    );
    assert_eq!(sitemap.items.len(), 2);
    let keyword = &sitemap.items[0];
    assert_eq!(keyword.name, "Check");
    assert_eq!(keyword.local.as_deref(), Some("check.htm"));
    assert_eq!(keyword.params, [("Local".into(), "check2.htm".into())]);
    let term = &sitemap.items[1];
    assert_eq!(term.name, "Term");
    assert_eq!(term.names, [r"Book\Chapter\Term", "Term"]);
    assert_eq!(term.local.as_deref(), Some("term.htm"));
    assert_eq!(term.url.as_deref(), Some("its:other.chm::/term.htm"));
    assert_eq!(term.see_also.as_deref(), Some("Other"));
    assert_eq!(term.image_number, Some(42));
    assert_eq!(term.params, [("Custom".into(), "entry".into())]);
}

#[test]
fn decodes_legacy_sitemap_with_a_different_declared_encoding() {
    let mut hhc = br"<META CharSet=Big5><UL><LI><OBJECT><param name=Name value='".to_vec();
    hhc.extend(b"\xaa\x6b\xb3\x4e");
    hhc.extend(b"'></OBJECT></UL>");
    assert_eq!(parse_sitemap(&hhc, GB18030).items[0].name, "法術");
}

#[test]
fn decorative_entries_do_not_take_children_from_their_own_list() {
    let sitemap = parse_sitemap(
        br#"
        <UL>
        <LI><OBJECT><param name=Name value=First></OBJECT>
        <LI><OBJECT><param name=ImageNumber value=1></OBJECT>
        <UL><LI><OBJECT><param name=Name value=Second></OBJECT></UL>
        <LI><OBJECT><param name=Name value=Third></OBJECT>
        </UL>
        "#,
        UTF_8,
    );
    assert_eq!(
        sitemap
            .items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["First", "Second", "Third"]
    );
    assert!(sitemap.items.iter().all(|item| item.children.is_empty()));
}

#[test]
fn parses_four_nested_levels_in_order() {
    let sitemap = parse_sitemap(
        br#"
        <UL><LI><OBJECT><param name=Name value=Chapter></OBJECT>
        <UL><LI><OBJECT><param name=Name value=Section></OBJECT>
        <UL><LI><OBJECT><param name=Name value=Topic></OBJECT>
        <UL><LI><OBJECT><param name=Name value=Detail><param name=Local value=detail.htm></OBJECT>
        <LI><OBJECT><param name=Name value=Next></OBJECT></UL></UL></UL></UL>
        "#,
        UTF_8,
    );
    let mut level = sitemap.items.as_slice();
    for name in ["Chapter", "Section", "Topic"] {
        assert_eq!(level.len(), 1);
        assert_eq!(level[0].name, name);
        level = level[0].children.as_slice();
    }
    assert_eq!(level.len(), 2);
    assert_eq!(level[0].name, "Detail");
    assert_eq!(level[0].local.as_deref(), Some("detail.htm"));
    assert_eq!(level[1].name, "Next");
}
