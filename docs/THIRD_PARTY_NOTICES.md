# 第三方组件声明(THIRD_PARTY NOTICES)

> **v1 / v2 说明**:下述 chmlib 仅存在于 v1(Swift)发布物中。v2 使用纯 Rust 自研 CHM 解析器(LZX 解压基于 `lzxd`,MIT/Apache-2.0),**v2 发布物不包含 chmlib**;v2 开发期仅在测试工具 `chimera-testkit` 中编译 vendored chmlib 作差分参照,不随产品分发。v2 的第三方依赖清单将在首个发布前由 `cargo about`/前端许可扫描生成并补入本文件。

## v2 内置问答后端

直接依赖和 TLS 实现按 Cargo.lock 固定版本。发布时随附对应的许可文本及版权声明。

| 组件 | 用途 | 许可 |
| --- | --- | --- |
| reqwest 0.13.5 | HTTP 客户端 | MIT 或 Apache-2.0 |
| rustls 0.23.48 | TLS 1.2 与 1.3 | Apache-2.0、ISC 或 MIT |
| ring 0.17.14 | rustls 密码实现 | Apache-2.0 及 ISC |
| webpki-roots 1.0.10 | TLS 信任根 | CDLA-Permissive-2.0，分发数据时附上[许可全文](https://github.com/rustls/webpki-roots/blob/main/LICENSE) |
| tokio 1.54.1 | 异步任务、超时与有界队列 | MIT |
| uuid 1.29.3 | 本机标识与请求编号 | Apache-2.0 或 MIT |
| zeroize 1.9.2 | 释放时擦除密钥缓冲区 | Apache-2.0 或 MIT |
| windows-sys 0.61.2 | Windows Credential Manager 本机凭据 | MIT 或 Apache-2.0 |
| keyring 3.6.3、dbus-secret-service 4.2.1 | Linux Secret Service | MIT 或 Apache-2.0 |
| cc 1.14.0 | 编译 Apple Keychain 适配器，仅构建时使用 | MIT 或 Apache-2.0 |

## chmlib 0.40a

- 来源:上游 `chmlib-0.40a`(orig tarball,取自 Ubuntu archive pool,与 jedsoft.org 官方发布同源)
- 用途:CHM(ITSF)容器解析与 LZX 解压,vendored 于 `Sources/CChmlib/`
- 许可:**GNU LGPL 2.1**,全文见 `Sources/CChmlib/COPYING.LGPL`
- 出处:http://www.jedsoft.org/chmlib/(作者 Jed Wing)

### 本地安全补丁

上游 2009 年后无发布;以下修改相对 orig tarball,与 Debian(`0.40a-9`)/
SumatraPDF(commit `0817994`)对 CVE-2025-48172 的修复方向一致:

- `chm_lib.c` `_unmarshal_lzxc_reset_table`:拒绝 `block_len` 为 0 或超过
  2MB(LZX 窗口上限)的 reset table。原代码将其按 `(unsigned int)` 截断后
  参与定长 malloc,构造的 ≥2³² 值会使 `block_len + 6144` 回绕、缓冲区
  过小,导致 `_chm_fetch_bytes` 堆溢出(打开恶意 CHM 即触发)。
- `chm_lib.c` `_chm_decompress_block`:三处 malloc 改用 `size_t` 计算
  (纵深防御)。

Chimera 本体以 MIT 发布(见仓库根 LICENSE);vendored 的 chmlib 源码保持
LGPL-2.1 原样分发并随仓库提供源码,符合 LGPL 对源码随发的合规要求。
