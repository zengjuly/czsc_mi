# W165 · zz submerge 改为「5 次领取 + 测延迟选优 10 + 合并固定 4」

## 需求
zz 的 submerge 不再一次拉取上游，**改为从 `0531` 连续获取 5 次节点订阅**，对所有候选节点测试延迟，**选其中最优的 10 个**，再与**固定的 4 个自建节点**合并输出订阅。

## 背景（改造前状态）
- 位置：`/home/ai/ai_runner/submerge/`（zz = `137.131.49.89:10022`，用户 `ai_runner`，私钥登录）
- `merge.py` v2：只拉 1 次 0531 订阅，`cf_only=true` 把全部 16 个 CF 节点纳入，与 4 个固定节点合并 → 共 20 节点
- `serve.py`（PID 1746）：本地 `127.0.0.1:20860` 提供 `/clash/sub.yaml?token=`，经 nginx 18443 反代对外
- cron（ai_runner）：`0 */6 * * *` 每 6 小时跑一次 `merge.py`
- 0531 订阅源：`https://0531.zzhappyxiaowu.dpdns.org/sub?token=...&clash`

## 关键发现
0531 每次返回的 16 个 CF 节点 `server:port` **都不相同**（优选 IP 轮换）。实测连续拉 5 次得到 **80 个不重复节点**（正式运行因 1 次 403 得 64 个），全部 TCP 可达，最优 10 个延迟 **51–99 ms**。这正是「取 5 次」的意义——扩大候选池、按实时延迟择优。

## 改造内容

### 1. `merge.py` → v3（W165）
处理流程：
1. **连续拉 5 次**上游（`fetch_times=5`），每次返回的 CF 节点按 `(server, port)` 去重合并成候选池；单节点遇 403/超时**自动重试最多 3 次**（`fetch_retries=3`，间隔递增 `fetch_retry_gap=5s`）；全部失败才退缓存。
2. **并发测延迟**：对候选池每个节点做 TCP 连接测速（`latency_workers=24`，超时 `latency_timeout=4s`），按延迟升序排列。
3. **选最优 10 个**（`best_count=10`）：取延迟最低的 10 个，重命名为 `CF优选01`…`CF优选10`，保留节点完整配置（server/port/uuid/ws-opts 等原样）。
4. **合并固定 4 个**：`local_nodes`（O1/O2/ALT/GCLOUD-VMess/VLESS）原样注入；清理所有 proxy-group 里的**旧 CF 引用**，写入新的 10 个 CF优选 + 4 个固定节点（本次更新了全部 8 个 group）。
5. **闸门保留**：分组引用完整性校验 + 可选 `mihomo -t` 结构校验，全部通过才原子替换 `web/sub.yaml`；失败保留旧文件、退出码 0 不打断 cron。

### 2. `config.json` 新增键
| 键 | 值 | 说明 |
|---|---|---|
| `fetch_times` | 5 | 上游拉取次数 |
| `fetch_retries` | 3 | 单次拉取失败重试次数（防 403/抖动） |
| `fetch_retry_gap` | 5 | 重试间隔基数（秒，递增） |
| `best_count` | 10 | 按延迟选最优节点数 |
| `latency_timeout` | 4 | 单节点 TCP 测速超时（秒） |
| `latency_workers` | 24 | 测速并发数 |
| `fetch_timeout` | 120 | 单次拉取超时（探测发现首拉可能 ~99s，由 60 调高） |

固定 4 节点、`serve_token`、输出路径等其余配置**未改动**。`serve.py` 与 cron 均无需改动（脚本路径不变）。

## 部署与验证（zz）
- 备份：`config.json.bak.w165.20261125225901`、`merge.py.v2.bak.20261125225901`、`web/sub.yaml.bak.w165.20261125225901`
- 分发后 md5 与源一致，`py_compile` 通过
- **手动实跑一次**（23:13 完成）：
  ```
  OK src=fetchx5 pool=64 reachable=64 best=10 local=4 total=14 groups=8
  fetch: f1:cf=16 | f2:cf=16 | f3:cf=16 | f4:ERR(403) | f5:cf=16
  latency(top4): 172.64.229.151:51ms, 104.18.47.177:71ms, 172.64.146.250:74ms, 8.35.211.209:78ms
  ```
  > 注：此次运行发生在加重试逻辑**之前**，f4 一次 403 未重试，靠其余 4 次拿到 64 节点。重试逻辑已随后加入并通过单元验证（mock 前 2 次 403、第 3 次成功，calls=3），下次定时运行 5 次将更稳。
- **输出校验**：
  - `web/sub.yaml` 节点 = 4 固定 + `CF优选01..10` = **14 个**（另 8 个 group 共 22 个 name）
  - 旧 `CF电信优选` 引用残留 = **0**
  - 每个 CF优选节点被 **8 个 group** 正确引用
  - 头部注释记录拉取明细与延迟 top4，便于排障
- **serve 鉴权校验**：带 token 返回 22 个 name；无 token 返回 `403`

## 生效方式
- 订阅内容已即时更新（手动跑已完成）；
- 之后每 6 小时 cron 自动按新逻辑重算：5 次领取 → 测延迟 → 选 10 → 合并 4；
- 对外订阅地址不变（经 nginx 18443 反代），客户端无需改配置，节点名从 `CF电信优选N` 变为 `CF优选01..10`，客户端重新拉取订阅即可看到。

## 回滚
如需恢复 v2（一次拉取、全部 16 个 CF 节点）：
```
cd /home/ai/ai_runner/submerge
cp config.json.bak.w165.20261125225901 config.json
cp merge.py.v2.bak.20261125225901 merge.py
cp web/sub.yaml.bak.w165.20261125225901 web/sub.yaml
```
