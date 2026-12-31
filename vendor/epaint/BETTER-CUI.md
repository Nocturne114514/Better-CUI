# 文字整形实验副本

这个目录用于比较跨帧复用字形和原版排版的耗时。项目发行版和默认测试都使用 Cargo.lock 中来自 crates.io 的 epaint 0.38.1。这里的代码没有加入依赖或工作区。

副本源自 epaint 0.38.1，发布包 SHA-256 为 `7e3c896059bf64a121101c8f6c2f45d067f95a8856e197f31a1b362c3e7380ba`，对应上游提交 `4c9460b644b27168d16fdadf646f4390aab2250f`。授权见 [LICENSE-MIT](LICENSE-MIT)。

实验改动仅涉及 `src/text/galley_cache.rs`、`src/text/text_layout.rs` 和 `src/text/text_layout/reflow.rs`。它保留整形后的字形位置，按新宽度重新折行。在本机三次交错测试中，主图 11 的帧间隔 P99 中位数从 18.64 降至 15.72 毫秒，主图 17 从 9.15 升至 10.79 毫秒。受系统负载影响，无法确定这个额外缓存能带来稳定收益。正式实现使用[只读预览字号分档](../../docs/show-zoom.md)，没有启用这个缓存。

