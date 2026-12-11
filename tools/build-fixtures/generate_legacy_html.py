#!/usr/bin/env python3
"""重新生成 GBK 和 Big5 样本的 HTML 字节。"""

from pathlib import Path

SOURCE = Path(__file__).resolve().parents[2] / "fixtures" / "chm-src"


def generate(case: str, codec: str, heading: str, body: str) -> None:
    name = {"gbk": "GBK", "big5": "Big5"}[codec]
    for filename, charset, bom, label in [
        ("index.htm", codec, False, name),
        ("undeclared.htm", None, False, "Missing declaration"),
        ("conflict.htm", "utf-8", False, "Conflicting declaration"),
        ("bom.htm", codec, True, "UTF-8 BOM"),
    ]:
        meta = f'<meta charset="{charset}">' if charset else ""
        html = (
            f'<!doctype html>\n<html><head>{meta}<title>{label}</title></head>\n'
            f'<body><h1>{heading}</h1><p>{body}</p></body></html>\n'
        )
        (SOURCE / case / filename).write_bytes(html.encode("utf-8-sig" if bom else codec))


generate("enc-gbk", "gbk", "星图", "夜班观测员用星图核对北方的坐标。")
generate("enc-big5", "big5", "潮汐圖", "值班員用潮汐圖記錄港灣的水位。")
