import { describe, expect, it } from "vitest";
import { classifyNavigate, parseKlink, sameDocument } from "./navigation";

const B = "chm://localhost/" + "a".repeat(64) + "/TOKEN_A/";
const W = "http://chm.localhost/" + "a".repeat(64) + "/TOKEN_A/";
const OTHER = "chm://localhost/" + "b".repeat(64) + "/TOKEN_B/";

describe("classifyNavigate（授权规则 1–6）", () => {
  it("规则 1：open-book 原样传完整地址，且先于普通同源规则", () => {
    const href = B + "_chimera/open-book?file=other.chm&path=%2Fx%25E4.htm&fragment=a";
    expect(classifyNavigate(href, B)).toEqual({ kind: "open-book", href });
    const win = W + "_chimera/open-book?file=b.chm&path=%2Fi.htm";
    expect(classifyNavigate(win, W)).toEqual({ kind: "open-book", href: win });
  });

  it("规则 1：其他会话前缀下的 open-book 不放行", () => {
    expect(classifyNavigate(OTHER + "_chimera/open-book?file=x.chm&path=%2Fi.htm", B).kind).toBe("reject");
  });

  it("规则 2：klink 只取 keywords 与 type", () => {
    expect(classifyNavigate(B + "_chimera/klink?type=klink&keywords=a%3B%20b%3B&file=evil.chm&path=x", B)).toEqual({ kind: "klink", type: "klink", keywords: ["a", "b"] });
    expect(classifyNavigate(B + "_chimera/klink?type=alink&keywords=x", B)).toEqual({ kind: "klink", type: "alink", keywords: ["x"] });
    expect(classifyNavigate(B + "_chimera/klink?type=open&keywords=x", B)).toEqual({ kind: "reject", reason: "klink-params" });
    expect(classifyNavigate(B + "_chimera/klink?type=klink&keywords=" + "k".repeat(1025), B).kind).toBe("reject");
    expect(classifyNavigate(B + "_chimera/klink?type=klink&keywords=" + Array.from({ length: 33 }, (_, i) => "k" + i).join(";"), B).kind).toBe("reject");
    expect(parseKlink("?type=klink&keywords=%3B%3B")).toBeNull();
  });

  it("规则 3：其他保留地址（含编码与大小写变体）一律拒绝", () => {
    for (const rest of ["_chimera/bridge.js", "_chimera/open-book", "_chimera/smoke", "%5Fchimera/open-book?file=x", "_CHIMERA/open-book?file=x", "_chimera/klink", "_Chimera/x.htm"]) {
      expect(classifyNavigate(B + rest, B), rest).toMatchObject({ kind: "reject" });
    }
  });

  it("规则 4：同一会话前缀内的页面交给 Rust 解析；前端只附带过渡用的解码结果", () => {
    expect(classifyNavigate(B + "dir/%E6%B3%95%E6%9C%AF.htm#fire%20ball", B)).toEqual({
      kind: "page",
      url: B + "dir/%E6%B3%95%E6%9C%AF.htm#fire%20ball",
      legacy: { path: "/dir/法术.htm", fragment: "fire ball" },
    });
    // 点段在 URL 解析时规范化，仍须落在前缀内。
    expect(classifyNavigate(B + "a/../b.htm", B)).toMatchObject({ kind: "page", legacy: { path: "/b.htm" } });
    expect(classifyNavigate(B + "../" + "b".repeat(64) + "/TOKEN_B/x.htm", B).kind).toBe("reject");
  });

  it("规则 4：前端不再拒绝无法自行规范化的写法（字面 %、GBK 原始转义、反斜杠），交给 Rust 判断", () => {
    for (const rest of ["a%2fb.htm", "a%5Cb.htm", "a\\b.htm", "a//b.htm", "a%2523b.htm", "dir/", "%B7%A8%CA%F5.htm"]) {
      const d = classifyNavigate(B + rest, B);
      expect(d.kind, rest).toBe("page");
      expect(d.kind === "page" && d.legacy, rest).toBeNull();
    }
    // 特殊 scheme 下浏览器把反斜杠当分隔符，落到 _chimera/ 时仍在前端拒绝
    expect(classifyNavigate(W + "a\\..\\_chimera\\bridge.js", W).kind).toBe("reject");
  });

  it("规则 4：共享 origin 上其他书或其他会话拒绝，不会被当作外链", () => {
    expect(classifyNavigate(OTHER + "x.htm", B)).toEqual({ kind: "reject", reason: "other-session" });
    expect(classifyNavigate("http://chm.localhost/" + "b".repeat(64) + "/T/x.htm", W)).toEqual({ kind: "reject", reason: "other-session" });
    expect(classifyNavigate("http://chm.localhost/" + "a".repeat(64) + "/OTHER_TOKEN/x.htm", W)).toEqual({ kind: "reject", reason: "other-session" });
  });

  it("规则 5：http、https、mailto 交给外链确认", () => {
    expect(classifyNavigate("https://example.com/a?b#c", B)).toEqual({ kind: "external", url: "https://example.com/a?b#c" });
    expect(classifyNavigate("http://example.com", B)).toEqual({ kind: "external", url: "http://example.com/" });
    expect(classifyNavigate("mailto:a@example.com", B)).toEqual({ kind: "external", url: "mailto:a@example.com" });
  });

  it("规则 5：本机与带凭证的外链拒绝", () => {
    for (const href of ["http://localhost/x", "http://ipc.localhost/cmd", "http://tauri.localhost/", "http://127.0.0.1:8080/", "https://user:pw@example.com/"]) {
      expect(classifyNavigate(href, B).kind, href).toBe("reject");
    }
  });

  it("规则 6：其他 scheme 与畸形地址拒绝", () => {
    for (const href of ["javascript:alert(1)", "file:///etc/passwd", "chimera://open?loc=x", "data:text/html,x", "ms-its:x.chm::/a.htm", "not a url", "tauri://localhost/index.html", "ipc://localhost/x"]) {
      expect(classifyNavigate(href, B).kind, href).toBe("reject");
    }
  });

  it("前缀本身不导航；超长地址拒绝", () => {
    expect(classifyNavigate(B, B).kind).toBe("reject");
    expect(classifyNavigate(B + "a/".repeat(9000) + "x.htm", B).kind).toBe("reject");
  });

  it("sameDocument 只比较锚点之前的部分", () => {
    expect(sameDocument(B + "a.htm#x", B + "a.htm#y")).toBe(true);
    expect(sameDocument(B + "a.htm", B + "b.htm")).toBe(false);
  });
});
