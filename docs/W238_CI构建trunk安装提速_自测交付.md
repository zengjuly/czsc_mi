# W238 · CI 构建 trunk 安装提速（预编译二进制替代源码编译）自测交付

日期：2026-11-30
分支：main（W236 分支归一后仅基于 main 开发）
关联：W236（CI 构建恢复）、W237

## 1. 问题

仓库改 public 后恢复 `.github/workflows/rust-build.yml`（W236），main push 触发 CI 自动 test/build/package/upload artifact。但两次 run 卡在 `Install trunk` 步骤：

| run | commit | 状态 | 卡点 |
|---|---|---|---|
| 46384486014 | 12cba82 (W236-fix) | success（耗时极长） | `cargo install trunk` |
| 46386141926 | 761a37a (W237) | in_progress > 10min | `cargo install trunk` |

GitHub Actions jobs API 逐步骤确认：`Test core`、`Build server` 均 completed success；`Install trunk` 停在 in_progress，后续 `Build web`/`Package`/`Upload artifact` 全 pending。

## 2. 根因

`cargo install trunk` 走源码编译：下载 trunk crate 及全依赖树（wasm-bindgen/clap/tokio 等）并从零编译。project 自身的 cargo cache 不与 trunk 的依赖树共享增量，CI 冷缓存时耗时 10+ 分钟，偶发逼近 Actions 超时上限。

## 3. 修复

workflow 中：

```yaml
- name: Install trunk
  run: cargo install trunk
```

替换为：

```yaml
# W238: 用 taiki-e/install-action 直接拉预编译二进制，替代 cargo install trunk
# （源码编译需 10+ 分钟且易在 CI 排队；预编译数秒完成）。
- name: Install trunk (prebuilt)
  uses: taiki-e/install-action@trunk
```

依据：
- `taiki-e/install-action` 是 CI 安装 Rust 工具的通用 Action，其 `refs/tags/trunk` 真实存在（sha `8851a7cb...`），用法 `uses: taiki-e/install-action@trunk`。
- 该 Action 从 GitHub Releases 拉 trunk 官方预编译二进制注入 PATH，数秒完成、零编译。
- trunk 官方最新稳定版 v0.22.2（published 2026-11-18），资产 `trunk-x86_64-unknown-linux-gnu.tar.gz` 9.7MB、累计下载 23280 次，与 `ubuntu-latest`（x86_64）匹配。
- 不引入新 crate 依赖；workflow 其余步骤（core test / server build / wasm build / package / upload artifact）完全不变。

## 4. 验证

| 项 | 结果 |
|---|---|
| workflow YAML 编辑 | ✅ 仅替换 Install trunk 步骤 |
| taiki-e/install-action@trunk ref 存在 | ✅ GitHub API 返回 sha 8851a7cb |
| trunk v0.22.2 x86_64 linux gnu 资产 | ✅ 9.7MB / 23280 下载 |
| 本地下载验证 | ⚠️ 沙箱网络 120s 仅下 3.5/9.7MB 超时——沙箱网络限制，非 URL 问题；CI 为 GitHub 内网高速 |
| CI 端到端 | ⏳ 本次提交 push main 触发新 run：观察 Install trunk 是否数秒完成、Package/Upload 是否产出 artifact |

## 5. 边界与后续

- 本次提交**不带** `[skip ci]`：用户 2026-11-30 明确「public 仓库使用 CI 构建」，覆盖早期 `[skip ci]` 铁律；且本提交正是为验证 CI 修复。
- 回退方案（若新 run 仍异常）：
  ```yaml
  - name: Install trunk (fallback)
    run: |
      curl -fsSL https://github.com/trunk-rs/trunk/releases/download/v0.22.2/trunk-x86_64-unknown-linux-gnu.tar.gz \
        | tar xzf - -C "$HOME/.cargo/bin" trunk
  ```
- O3 部署仍待办：CI 产出 artifact 后，下载二进制上传 O3 验证（用户已选「提交后部署到 O3 验证」）。
