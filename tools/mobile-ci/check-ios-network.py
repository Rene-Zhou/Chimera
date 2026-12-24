"""确认回环代码和样本只进入显式验收归档。"""
import mmap
from pathlib import Path
import sys

mode, *archives = sys.argv[1:]
sample = Path("tools/mobile-reader-host/fixtures/network/network.chm").read_bytes()
if mode not in {"ordinary", "network"} or not archives or not sample.startswith(b"ITSF"):
    sys.exit("缺少归档、变体或回环样本")
for archive in archives:
    binary = Path(archive) / "Products/Applications/Chimera.app/Chimera"
    with binary.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as lib:
        for marker in (sample, b"CHIMERA_NETWORK"):
            if (lib.find(marker) >= 0) != (mode == "network"):
                sys.exit("回环样本或入口与归档变体不符")
    print(f"{mode} 归档的回环入口及样本检查通过")
