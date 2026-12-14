"""macOS 阶段三走查。只运行本次构建的裸调试程序，只读写本次创建的测试状态。"""

import argparse
from contextlib import closing
from hashlib import sha256
import json
import mmap
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[2]
FIXTURES = REPO / "fixtures/chm-built/chmcmd"
GUARD = "dev.phase3.guard"
STATUS = "dev.phase3.status"


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def check_idle():
    # 单实例插件即使没收到文件参数也会聚焦已有窗口。只检查进程名，不发探测请求。
    names = subprocess.check_output(["/bin/ps", "-axo", "comm="], text=True).splitlines()
    require(names, "无法检查已有实例")
    for name in names:
        require(Path(name.strip()).name.lower() not in {"chimera-app", "chimera", "chimeraapp"},
                "检测到已有 Chimera 实例，未启动测试宿主")


def build(root):
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("CHIMERA_", "VITE_CHIMERA_", "TAURI_"))}
    # build.rs 要求常规 dist 已存在。走查资源和嵌入它的二进制均在临时目录中。
    subprocess.run(["pnpm", "build"], cwd=REPO, env=dict(env, VITE_CHIMERA_WALKTHROUGH="0"), check=True)
    dist = root / "ui"
    subprocess.run(["pnpm", "--filter", "@chimera/ui", "exec", "vite", "build", "--outDir", str(dist)],
                   cwd=REPO, check=True, env=dict(env, VITE_CHIMERA_WALKTHROUGH="1",
                                                  VITE_CHIMERA_PHASE3_DIR=str(root)))
    for directory, enabled in [(REPO / "app/ui/dist", False), (dist, True)]:
        scripts = list(directory.rglob("*.js"))
        require(scripts and any(GUARD in f.read_text() for f in scripts) == enabled,
                "走查资源与普通构建未隔离")
    config = json.dumps({"build": {"frontendDist": str(dist)}})
    target = root / "target"
    subprocess.run(["cargo", "build", "--locked", "-p", "chimera-app", "--target-dir", str(target)],
                   cwd=REPO, env=dict(env, TAURI_CONFIG=config), check=True)
    binary = target / "debug/chimera-app"
    require(binary.is_file(), "未找到本次构建的宿主")
    # 确认 build.rs 没有回退到普通界面或占位页。
    with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as image:
        require(any(image.find(p.name.encode()) >= 0 for p in dist.rglob("phase3-*.js")),
                "调试宿主未嵌入阶段三走查")
    return binary


def settings(db):
    row = db.execute("SELECT data FROM settings WHERE id=1").fetchone()
    return json.loads(row[0]) if row else {}


def poll(path, root, initialize):
    if not path.is_file():
        return None
    mode = "rw" if initialize else "ro"
    with closing(sqlite3.connect(path.as_uri() + "?mode=" + mode, uri=True)) as db:
        if not db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='settings'").fetchone():
            return None
        # 宿主负责建库与迁移。走查写入之前须经 settings_get 读到本次临时库的标记。
        if initialize and GUARD not in settings(db):
            with db:
                db.execute("BEGIN IMMEDIATE")
                data = settings(db)
                data[GUARD] = str(root)
                db.execute("INSERT OR REPLACE INTO settings(id,data) VALUES(1,?)", (json.dumps(data),))
        data = settings(db)
        require(data.get(GUARD) == str(root), "测试库标记不匹配")
        return data.get(STATUS)


def require_running(child):
    code = child.poll()
    require(code is None, f"测试宿主提前退出，退出码 {code}")


def stop_at_checkpoint(child):
    # SQLite 读取期间宿主也可能退出。只有本轮主动发送 SIGTERM 并收到对应退出码才算成功。
    require_running(child)
    child.terminate()
    # Popen.terminate 内部还会 poll，发现进程已退出时可能直接返回而未发信号。
    require(child.returncode is None, f"测试宿主提前退出，退出码 {child.returncode}")
    try:
        code = child.wait(timeout=5)
    except subprocess.TimeoutExpired as error:
        raise RuntimeError("测试宿主收到 SIGTERM 后退出超时") from error
    require(code == -signal.SIGTERM, f"测试宿主未按 SIGTERM 退出，退出码 {code}")


def launch(binary, root, expected):
    home = str(root / "home")
    env = {"HOME": home, "CFFIXED_USER_HOME": home, "TMPDIR": str(root / "tmp"),
           "PATH": "/usr/bin:/bin", "CHIMERA_STATE_DIR": str(root / "state"),
           "CHIMERA_CACHE_DIR": str(root / "cache")}
    check_idle()
    child = subprocess.Popen([binary], cwd=root, env=env, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
    try:
        deadline = time.monotonic() + 120
        last = None
        while time.monotonic() < deadline:
            require_running(child)
            status = poll(root / "state/store.sqlite", root, expected == "prepared" and last is None)
            if time.monotonic() >= deadline:
                break
            if status == expected:
                stop_at_checkpoint(child)
                return
            if status and status != last:
                require(not status.startswith("FAIL"), status)
                print(status, flush=True)
                last = status
            time.sleep(0.1)
        raise RuntimeError(f"等待 {expected} 超时，最后阶段 {last}")
    except BaseException:
        # 包括中断、SQLite 异常和终止超时。强杀只用于失败清理，不能改变验收结果。
        try:
            try:
                if child.poll() is None:
                    child.kill()
            finally:
                child.wait()
        except Exception as error:
            print(f"回收测试宿主失败，{error}", file=sys.stderr)
        raise


def verify(root, book, control, restored):
    uri = (root / "state/store.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        rows = db.execute("SELECT id, CAST(path AS TEXT), in_library FROM books").fetchall()
        require(sorted(rows) == sorted([(book, str(root / "copy.chm"), int(restored)),
                                        (control, str(root / "basic-utf8.chm"), 1)]), "登记路径或可见性错误")
        if not restored:
            tabs = settings(db)["session.tabs"]["tabs"]
            require([t["book"] for t in tabs] == [control], "快照应只留下对照书")
        marks = db.execute("SELECT locator,note FROM bookmarks WHERE book_id=?", (book,)).fetchall()
        require(len(marks) == 1 and marks[0][1] == "phase3", "书签备注未持久化")
        mark = json.loads(marks[0][0])
        require(mark["path"] == "/noise.htm" and mark["quote"]["prefix"].endswith("20"), "书签定位错误")
        position = db.execute("SELECT locator FROM positions WHERE book_id=?", (book,)).fetchone()
        require(position and json.loads(position[0])["path"] == "/noise.htm", "阅读位置未持久化")
        row = db.execute("SELECT expanded FROM toc_expansion WHERE book_id=?", (book,)).fetchone()
        require(row and json.loads(row[0]) == [0, 3], "目录展开状态未持久化")
        times = db.execute("SELECT added_at,last_opened_at FROM books WHERE id=?", (book,)).fetchone()
        require(times[1] is not None, "最近打开时间丢失")
        return times, mark, json.loads(position[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-only", action="store_true", help="仅构建，不启动桌面应用")
    args = parser.parse_args()
    require(sys.platform == "darwin", "仅适用于 macOS")
    if not args.build_only:
        check_idle()
    with tempfile.TemporaryDirectory(prefix="chimera-phase3-", dir="/private/tmp") as temp:
        root = Path(temp)
        for directory in ("home", "tmp", "state", "cache"):
            (root / directory).mkdir()
        for name in ("p3-search.chm", "basic-utf8.chm"):
            source = FIXTURES / name
            require(source.resolve() == source and source.is_file(), "需要仓库中的 A 层常规文件")
            (root / name).write_bytes(source.read_bytes())
        content = (root / "p3-search.chm").read_bytes()
        (root / "copy.chm").write_bytes(content)
        book = sha256(content).hexdigest()
        control = sha256((root / "basic-utf8.chm").read_bytes()).hexdigest()
        binary = build(root)
        if args.build_only:
            print("仅构建成功，未运行桌面走查")
            return
        launch(binary, root, "prepared")
        before = verify(root, book, control, False)
        require((root / "cache/indexes" / control).is_dir(), "未使用隔离的索引目录")
        print("PASS 1/2 书库、检索、定位、带标签移出及 SQLite 快照", flush=True)
        launch(binary, root, "passed")
        require(verify(root, book, control, True) == before, "重新添加改变了时间戳、书签或阅读位置")
        print("PASS 2/2 重启、隐藏书、重新添加与阅读数据")


if __name__ == "__main__":
    try:
        main()
    except RuntimeError as error:
        sys.exit(f"走查失败，{error}")
