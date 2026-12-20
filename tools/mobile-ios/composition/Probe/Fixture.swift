import WebKit

/// 仅提供合成色块、原生表单控件和可选文本。无脚本、地址或外部资源。
enum Fixture {
    static let blockNetwork = #"[{"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}}]"#

    private static let header = """
        <!doctype html><html lang="zh-Hans"><head><meta charset="utf-8">
        <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'">
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <style>
          * { box-sizing:border-box }
          body { margin:0; font:20px/1.5 system-ui; color:#183352 }
          label { display:flex; align-items:center; gap:10px; min-height:88px; padding:12px }
          input { width:26px; height:26px; flex-shrink:0; accent-color:#135087 }
        </style></head><body>
        """

    static let shell = header + """
        <div style="position:absolute;width:30%;height:100%;background:#fce1bd">
          <label><input type="checkbox">外壳</label>
        </div>
        <label style="margin-left:30%;background:#ffd29f"><input type="checkbox">裁剪后交给外壳</label>
        </body></html>
        """

    static let reading = header + """
        <label style="position:sticky;top:0;background:#b2d9fa"><input type="checkbox">阅读视图</label>
        """ + (1...72).map { n in
            """
            <div style="padding:24px 16px;border-bottom:1px solid #9db6cc">
              \(n)　Alpha Bravo Charlie
            </div>
            """
        }.joined() + "</body></html>"
}
