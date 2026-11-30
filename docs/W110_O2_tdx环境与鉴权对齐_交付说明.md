# W110 · O2 tdx 数据环境落地 + 网站鉴权与 zz 对齐（v0.10.65）

日期：2026-11-20　提交：O1 `c39a070`（已推送，O2 已同步）

## 一、网站鉴权：无法登录的原因与修复

**根因**：O2 是双层鉴权——外层 nginx Basic Auth（账号 `czscmi`）+ 内层应用登录门（账号 `zeng`）。你用 zz 的习惯（zeng + 密码）登录时先被 nginx 弹窗拦住，凭据对不上导致"无法登录"。

**修复**：去掉 O2 的 nginx Basic Auth 层，nginx 仅做纯反代；鉴权完全交给应用登录门（`web_auth.json` 已从 zz 拷贝到 O2，与 zz 同一份凭据）。现在 O2 登录体验与 zz **完全一致**：打开 `http://o2.zzhappyxiaowu.dpdns.org:18601` → 直接进入应用登录页 → 用 **zz 相同的 zeng 账号密码**登录。

验证：公网首页 200（无弹窗）、health ok、凭据 hash 与 zz 一致（`ce2593ce…`）。

## 二、O2 tdx 数据环境（已就绪）

关键调研结论：tdx-api 是纯 Go 实现的通达信协议客户端，**数据从通达信公共服务器在线拉取，无需本地 vipdoc 数据**。采用**二进制裸跑**方案（不装 docker，省 100MB+ 内存）：

1. 从 zz 的 `tdx-api-stock-web` 镜像导出 `stock-web` 二进制（12MB）+ static，部署到 O2 `/home/ubuntu/stock/tdx-api/`
2. 新建 systemd user 服务 `czsc-mi-tdxapi.service`（Restart=always，已 enable）
3. 停用并移除 ctl 默认列表中的 `tdx-tunnel.service`（隧道与本地 8080 冲突，已由本地服务取代）
4. `.stockrc` 的 `TDX_API_URL=http://127.0.0.1:8080/api` 直接命中本地服务

**端到端验证**：`/api/health` healthy；czsc_mi 适配器 `get_daily("SH600519")` 拉到茅台日 K 至 2026-11-20、`get_index("SH000001")` 上证指数正常；czsc_mi 所用 4 个端点（kline/kline-all/kline-history/index）全部兼容。

> 注意：tdx-api **首次启动需 2-3 分钟**初始化（下载全市场 52970 条代码缓存），期间 8080 未监听属正常；常驻内存约 120MB。

## 三、一键安装脚本补齐 tdx 环境

`install_czsc_mi.sh` 步骤 6 新增 `TDX_MODE` 部署模式：

| 模式 | 依赖 | 说明 |
|---|---|---|
| `auto`（默认） | — | 有 docker 走 docker，否则 binary |
| `binary` | 无 | 二进制裸跑 + czsc-mi-tdxapi systemd 服务（O2 同款，小内存机器推荐） |
| `docker` | docker | compose 构建运行（原行为） |
| `tunnel` | ssh | 不本地部署，走隧道转发 |

- binary 二进制来源 `TDX_BINARY_SRC`（URL/路径），留空时逐级回退：源码仓库缓存 → 本地 docker 镜像导出
- `install.env.example` 新增 `TDX_MODE` / `TDX_BINARY_SRC`；`INSTALL.md` 新增「tdx 数据环境」章节
- `czsc_mi_ctl.sh` 服务清单加入 `czsc-mi-tdxapi.service`；dry-run 与 `bash -n` 验证通过

## 四、O2 全栈现状

| 组件 | 状态 |
|---|---|
| czsc-mi-web | active，127.0.0.1:18602，公网经 nginx 18601 |
| czsc-mi-tdxapi | active，127.0.0.1:8080，内存 ~120MB |
| tdx-tunnel | 已禁用（被本地 tdx-api 取代） |
| 定时任务 | 4 条全部启用（17:30 同步 / 18:00 日报 / 周日自选 / 盘中 MACD） |
| ctl 全栈启停 | `scripts/czsc_mi_ctl.sh status` 识别完整 |

zz 维持全部停止状态；O2 现在是**完全自给**的节点（TDX 数据本地拉取，不再依赖 zz）。
