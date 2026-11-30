# W195 交付说明：czsc_mi 全栈 Rust 重构 M1（严格 Leptos WASM / 方案 C）

> 执行时间：2026-11-28 · 分支：`rust_main`（基线 main @ 541104b）
> 开发主阵地：**O3 隔离工作区** `/home/ubuntu/czsc_rust_dev`（不再在 O2 开发）
> 最终 Web 部署目标：O2（本轮 M1 仅完成构建验证骨架，尚未切流）

## 一、关键纠偏（与 gemmi 分析不同）

| 项 | gemmi 假设 | 实测 |
|---|---|---|
| 架构 | ARM + 1GB | **O2 为 x86_64 / 951Mi**，O3 为 x86_64 / 11Gi |
| 构建机 | GitHub Actions 交叉编译 | 本地/O2 不编译；**O3 用户级 Rust 工具链隔离构建**（本轮），CI 已备 |
| Web 方案 C | Leptos/Dioxus WASM | 按用户选择：**严格 Leptos WASM**（CSR）+ Axum 后端 |

## 二、前置：GitHub SSH 打通

- O2 原"已配置 SSH"实测 `Permission denied`。用仓库 PAT 通过 GitHub API 添加 deploy key（可写）解决：O2 用 `id_ed25519_alta`。
- 开发迁 O3 后，为 O3 生成专用 key `id_ed25519_github`（指纹 `SHA256:5xHWG6…`）并注册为第二个 deploy key（可写），O3 现可直接推送。
- 用户后补的 `SHA256:QiJ2…6mU` 为其本地机器 key，与 O2/O3 私钥均不匹配，不影响推送。

## 三、M1 交付内容（rust/ 子目录，不污染 Python 部署）

```
rust/
  Cargo.toml / rust-toolchain.toml / .gitignore / README_RUST.md
  crates/mystery-core    纯计算核心（SMA/EMA/MACD + 3 单测），native+wasm 双端
  crates/mystery-server  Axum 后端：/api/health、/api/series + 静态托管前端
  crates/mystery-web     Leptos CSR 前端（Ping 后端 + 路线展示），trunk→wasm
.github/workflows/rust-build.yml   CI：x86_64 + wasm 构建、单测、打包 artifact
```

技术栈：Leptos 0.8.23（csr）· Axum 0.8.9 · Trunk 0.22.2 · tokio · tower-http · Rust 1.100.1。

## 四、构建验证（O3 隔离，不影响现有服务）

- 工具链装用户级 `~/.cargo`/`~/.rustup`；源码在独立目录，未接入 `/home/ubuntu/stock/czsc_mi`。
- 编译用 `nice -n 19` + `CARGO_BUILD_JOBS=2` 低优先级。
- 结果：
  - `mystery-core`：3/3 单测通过
  - `mystery-server`：编译通过
  - `mystery-web`：wasm 编译通过（wasm 234K + js 30K + css 960B）
  - 端到端（systemd-run 隔离端口 18620）：首页 200、wasm 资源 200（238987B）、`/api/health` 正常
- 验证服务已停止；O3 现有 Streamlit Web 仍 HTTPS 200，未受影响。

### 修复的 4 个编译/运行问题
1. `leptos_meta` 无 0.8.23 版本 → 去掉该依赖（M1 用不到）。
2. Leptos `view!` match 分支类型不一致 → 用 `.into_any()` 统一为 `AnyView`。
3. `wasm-opt -Oz` 与 bulk-memory 冲突 → index.html 设 `data-wasm-opt="0"` 跳过优化。
4. 静态资源 404（trunk 产物在 dist 根）→ server 改用 `ServeDir(web_dir)` 作 fallback_service。

## 五、Git 提交（均从 O3 推送至 rust_main）

| commit | 内容 |
|---|---|
| `f3506d0` | 创建 rust_main 分支 |
| `46f157b` | M1 骨架置于 rust/ 子目录 |
| `f9a3290` | O3 编译验证修正 |
| `8e017af` | 补 .gitignore，移除误提交编译产物 |

每次修改均已推送 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main`。

## 六、后续（M2/M3）

- **M2**：迁 core 计算模块（MA 5/10/20/55/233/610、VAP-ATR、三振共振、三浪），用金标 `gold_*.json` 保 0 分差。
- **M3**：迁 services（扫描/同步/日报）+ Web 全功能，Web 在 O2 部署切流，下线 Streamlit。

## 七、常用命令

```bash
# O3 开发工作区
cd /home/ubuntu/czsc_rust_dev && source ~/.cargo/env
cd rust && cargo test -p mystery-core --release
cd crates/mystery-web && ~/.cargo/bin/trunk build --release
# 隔离运行验证
systemd-run --user --unit=rust-m1-test --collect \
  --setenv=MYSTERY_RUST_PORT=18620 \
  --setenv=MYSTERY_WEB_DIR=/home/ubuntu/czsc_rust_dev/rust/crates/mystery-web/dist \
  /home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server
# 推送
cd /home/ubuntu/czsc_rust_dev && git add -A && git commit -m "..." && git push origin rust_main
```
