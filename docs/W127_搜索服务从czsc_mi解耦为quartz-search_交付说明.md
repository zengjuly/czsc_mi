# W127 语义搜索服务从 czsc_mi 解耦为 quartz 专属服务

> 承接 W126：zz 上那个名为 `czsc-mi-search.service` 的服务，实际 100% 是 Quartz 站点的语义搜索后端，与 czsc_mi 无关。本次把它从 czsc_mi 名下解耦，归为 quartz 专属 `quartz-search.service`，服务行为不变。

## 一、诊断：所谓"共用"其实是命名误导

| 维度 | 事实 |
|---|---|
| 服务名 | `czsc-mi-search.service`（挂在 czsc_mi 名下） |
| 实际执行 | `/home/ai/ai_runner/github/quartz/vector_tool/search_server.py`（**quartz 目录**） |
| 加载数据 | `--pack-dir /home/ai/ai_runner/quartz/public/vector-web`（**quartz 知识库**，8 packs / 12689 chunks） |
| 端口 | 8710，仅被 quartz 的 nginx（`/home/ai/ai_runner/quartz/web/nginx.conf`，18000 站点）反代 |
| czsc_mi 是否引用 | **完全没有**——czsc_mi 的 mystery/scripts/.config 里无 8710、无 `/api/search`、无 search_server 引用 |
| 其他 unit 依赖 | 无 |

结论：不存在"两家共用"。这是历史遗留的**命名错误**——一个纯 quartz 的服务被起名成 czsc-mi-search。解耦 = 改名归位，无需拆进程、无需新端口。

## 二、解耦操作

| 步骤 | 内容 |
|---|---|
| 1 | 新建 `quartz-search.service`，ExecStart（脚本/端口/packs）、`Restart=always`、5s 全部保持不变，仅改 Description 为 "Quartz semantic search server" |
| 2 | `systemctl --user stop` + `disable` 旧 `czsc-mi-search.service` |
| 3 | 旧 unit 退役备份：一份到 `decommissioned/czsc-mi-search.service.w127`，原文件改名 `.retired-w127` |
| 4 | `daemon-reload` → `enable --now quartz-search.service` |

> 关键点：先停旧再起新，8710 不冲突；开机关联从 `default.target.wants/czsc-mi-search.service` 换成 `quartz-search.service`。

## 三、验证结果

| 验证项 | 结果 |
|---|---|
| 新服务状态 | `quartz-search.service` active + enabled |
| 旧服务状态 | inactive，unit 已从服务清单消失 |
| 8710 监听 | 仅 1 个进程（PID 130583），无端口冲突 |
| 进程归属 | MainPID 命令行 = search_server.py（quartz 路径）✓ |
| /healthz | ok，8 packs / 12689 chunks 全加载 |
| /api/search（q=中医） | 正常返回命中（score 0.75） |
| /api/suggest | 正常返回建议词 |
| 自愈策略 | `Restart=always` 保留（沿用 W126 加固） |
| 18000 入口 | 401（BasicAuth 生效，凭据正确即反代 8710）；重启后 nginx 无新 502 |

## 四、最终服务归属

- **Quartz 站点**（18000）：`quartz-web.service`（nginx）+ `quartz-search.service`（语义搜索）——成对、归属清晰。
- **czsc_mi**：zz 本地的 `czsc-mi-web.service` 仍是 inactive dead（分离部署后 Web 已迁至 O1，见 W123）；zz 上不再有任何 czsc-mi-search 服务。

## 五、运维速查

```bash
ssh -p 10022 ai_runner@o1
systemctl --user status quartz-search.service          # 新服务状态
journalctl --user -u quartz-search.service -n 50       # 日志
systemctl --user restart quartz-search.service         # 重启（一般无需）
curl -s http://127.0.0.1:8710/healthz                  # 健康检查
# 退役的旧 unit 备份在：
#   ~/.config/systemd/user/decommissioned/czsc-mi-search.service.w127
```

回滚：停 `quartz-search.service`、把 `.retired-w127` 改回原名、`daemon-reload`、重新 enable 旧服务即可。
