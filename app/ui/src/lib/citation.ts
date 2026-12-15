/** 引用链接（与 CLI 相同的 `chimera://open?loc=<base64url(JSON)>`），两套外壳共用。 */
export function citationLink(locator: object): string {
  const bytes = new TextEncoder().encode(JSON.stringify(locator));
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return "chimera://open?loc=" + btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
