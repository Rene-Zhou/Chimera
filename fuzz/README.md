# CHM 容器模糊测试

从仓库根目录运行。只用入库的 A 层合成样本做种子，变异输入只交给 Rust 容器读取器。每次打开后逐条读取随机区间和完整内容，检查长度、截断和字节一致性。为限制单次执行的成本，驱动另设条目数、展开长度和重叠条目总量预算。

有 nightly 和 cargo-fuzz 时运行

```sh
mkdir -p fuzz/corpus/container
cp fixtures/chm-built/chmcmd/*.chm fuzz/corpus/container/
cargo +nightly fuzz run container -- -max_total_time=3600
```

只有 stable 时运行同一套读取与比对逻辑，使用固定随机种子做截断和字节变异。默认运行 3600 秒。

```sh
CHIMERA_FUZZ_SECONDS=3600 cargo test --release -p chimera-chm --test container_mutate timed_mutations -- --ignored --nocapture
```
