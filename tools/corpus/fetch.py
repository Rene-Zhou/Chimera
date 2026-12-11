#!/usr/bin/env python3
"""下载 B 层 CHM。用法：python3 -I tools/corpus/fetch.py [--list] [--only ID]。"""

import argparse
import hashlib
import http.client
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from time import monotonic
import tomllib
from urllib.error import URLError
from urllib.request import urlopen
import zipfile


FIXTURES = Path(__file__).resolve().parents[2] / "fixtures"
MANIFEST = FIXTURES / "corpus-b.toml"
TIMEOUT = 60


def load_books():
    """读取清单并检查会影响下载和输出路径的字段。"""
    with MANIFEST.open("rb") as source:
        entries = tomllib.load(source)["book"]

    books = {}
    for book in entries:
        book_id = book["id"]
        if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", book_id) or book_id in books:
            raise ValueError(f"无效或重复的书目 ID {book_id!r}")
        if not re.fullmatch(r"[0-9a-f]{64}", book["sha256"]) or book["size"] <= 0:
            raise ValueError(f"{book_id} 的 SHA256 或大小无效")
        archive = book["archive"]
        member = book["member"]
        if archive not in ("none", "zip", "7z") or bool(member) != (archive != "none"):
            raise ValueError(f"{book_id} 的压缩格式或成员无效")
        books[book_id] = book
    return books


def file_hash(path):
    """计算磁盘文件的 SHA256。"""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def download(url, path):
    """将来源文件流式下载到临时路径。"""
    try:
        with urlopen(url, timeout=TIMEOUT) as response, path.open("wb") as output:
            shutil.copyfileobj(response, output)
    except (URLError, TimeoutError, http.client.HTTPException, ConnectionError) as error:
        raise ValueError(f"下载失败（{url}） {error}") from error


def extract(book, archive, output, seven_zip):
    """只将指定成员的内容写入临时文件。"""
    member = book["member"]
    if book["archive"] == "zip":
        with zipfile.ZipFile(archive) as zipped:
            info = zipped.getinfo(member)
            if info.file_size != book["size"]:
                raise ValueError(f"ZIP 成员 {member!r} 大小不符")
            with zipped.open(info) as source, output.open("wb") as destination:
                shutil.copyfileobj(source, destination)
    else:
        with output.open("wb") as destination:
            subprocess.run(
                [seven_zip, "x", "-so", "-spd", "-y", "--", str(archive), member],
                stdin=subprocess.DEVNULL,
                stdout=destination,
                check=True,
                timeout=TIMEOUT,
            )


def fetch_book(book, cache, seven_zip):
    """复用已验证的 CHM，或校验新下载后原子替换缓存。"""
    started = monotonic()
    book_id = book["id"]
    target = cache / f"{book_id}.chm"
    if target.is_file():
        try:
            cached_hash = file_hash(target)
        except FileNotFoundError:
            pass
        else:
            if cached_hash == book["sha256"]:
                print(f"{book_id} 跳过（SHA256 已验证，{book['size']:,} 字节）", flush=True)
                return
            target.unlink(missing_ok=True)
            print(f"{book_id} 缓存的 SHA256 不符，已删除", file=sys.stderr)

    if book["archive"] == "7z" and seven_zip is None:
        print(f"警告：未找到 7zz，跳过 {book_id}", file=sys.stderr)
        return

    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f".{book_id}-", dir=cache) as temp:
        output = Path(temp) / "book.chm"
        if book["archive"] == "none":
            download(book["url"], output)
        else:
            archive = Path(temp) / f"source.{book['archive']}"
            download(book["url"], archive)
            extract(book, archive, output, seven_zip)

        digest = file_hash(output)
        if digest != book["sha256"]:
            raise ValueError(f"SHA256 不符（预期 {book['sha256']}，实际 {digest}）")
        size = output.stat().st_size
        if size != book["size"]:
            raise ValueError(f"大小不符（预期 {book['size']} 字节，实际 {size} 字节）")
        output.replace(target)
    print(f"{book_id} 下载完成（{size:,} 字节，{monotonic() - started:.2f} 秒）", flush=True)


def main():
    """处理命令行参数，下载所选书目并汇总退出状态。"""
    parser = argparse.ArgumentParser(description="下载 Chimera 的 B 层 CHM 测试集。")
    parser.add_argument("--list", action="store_true", help="列出书目和大小")
    parser.add_argument("--only", metavar="ID", help="只处理指定书目")
    args = parser.parse_args()
    if not sys.flags.isolated:
        parser.error("请用 python3 -I tools/corpus/fetch.py 运行")

    try:
        books = load_books()
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(f"清单 {MANIFEST} 无法读取：{error}")
    if args.only is not None:
        if args.only not in books:
            parser.error(f"未知书目 ID {args.only!r}，可用 --list 查看")
        books = {args.only: books[args.only]}
    if args.list:
        for book in books.values():
            print(f"{book['id']}\t{book['size']:,} 字节\t{book['license']}")
        return 0

    cache = Path(os.environ.get("CHIMERA_CORPUS_B") or FIXTURES / "corpus-b").expanduser()
    seven_zip = shutil.which("7zz")
    failed = False
    for book in books.values():
        try:
            fetch_book(book, cache, seven_zip)
        except (OSError, ValueError, KeyError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
            print(f"错误：{book['id']}：{error}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
