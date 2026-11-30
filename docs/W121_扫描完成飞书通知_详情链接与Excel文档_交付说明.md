# W121 交付说明：扫描/日报完成飞书通知（报告详情链接 + Excel 文档）

## 一、需求

- 用户要求：`czsc_mi` **后台扫描任务完成后**，飞书通知带上「报告详情链接」和「Excel 报告」。
- 用户确认：`Excel 直接发送文档`（不是链接），通知范围覆盖 **后台扫描 + 日报** 两处。

## 二、关键技术约束（必读）

飞书有两类机器人，能力差别直接决定了实现方式：

| | 群自定义机器人 webhook（现网在用） | 自建应用机器人 |
|---|---|---|
| 文本/富文本/卡片 | ✅ | ✅ |
| **发文件（Excel）** | ❌ **不支持** | ✅ 上传拿 `file_key` 后发 file 消息 |

现网 `~/.config/czsc_mi/feishu_webhook` 是**群自定义机器人**，只能发文本/卡片，**无法直接发 Excel 文件**。要把 Excel 作为「文档」发到群里，必须新增一组**飞书自建应用凭证**（`app_id` / `app_secret` / `chat_id`）。三台机器上目前都没有这组凭证。

因此本次实现采用「**凭证配置化 + 优雅降级**」：

- **凭证到位后**：扫描/日报完成 → 飞书群里出现「文本+详情链接」消息 **+ 一条可点开下载的 Excel 文件消息**（真正满足"直接发送文档"）。
- **凭证未配（当前状态）**：`send_file` 自动降级——仍发「文本+详情链接」，Excel 留在本地 `output/` 目录、可从详情页下载，**不阻塞扫描/日报主流程**。

## 三、改动内容

### 新增模块（O2 + zz 均已部署）
| 文件 | 作用 |
|---|---|
| `mystery/services/feishu_file.py` | 飞书自建应用发文件：凭证读取（环境变量/配置文件）→ `tenant_access_token`（进程内缓存）→ 上传文件拿 `file_key` → 发 file 消息。纯标准库，零第三方依赖；凭证缺失即返回 False + 日志提示 |
| `mystery/services/scan_notify.py` | 通知编排：`detail_url()`（报告详情链接，内嵌跨标签鉴权 token）、`find_job_excel()`（按 W98 命名找 job Excel）、`compose_text()`、`notify_scan_result()`（文本走 webhook + 文件走 app） |

### 修改文件
| 文件 | 改动 |
|---|---|
| `mystery/apps/cli.py` | `_cmd_scan()` 的 `done` 分支：后台扫描成功完成（rc==0 且有 job_id）后调用 `notify_scan_result` 发通知；通知异常被吞，绝不影响扫描结果 |
| `scripts/feishu_notify.py` | 日报成功消息末尾追加「🔗 报告详情」链接；`main()` 文本发送后再把最新 `每日股票分析报告_*.xlsx` 以飞书文件消息直接发送（凭证未配则降级并提示） |

### 凭证模板（O2）
`~/.config/czsc_mi/feishu_app.json.example`：
```json
{
  "app_id": "cli_替换为你的自建应用AppID",
  "app_secret": "替换为你的自建应用AppSecret",
  "chat_id": "oc_替换为要接收通知的群ChatID"
}
```
凭证来源优先级：环境变量 `FEISHU_APP_ID` / `FEISHU_APP_SECRET` / `FEISHU_CHAT_ID` > 配置文件 `~/.config/czsc_mi/feishu_app.json`。

## 四、通知效果

**后台扫描完成（凭证到位后）**：
```
📊 后台扫描完成（全市场）
任务 #125
扫描成功 5588 只（失败 2）
🔗 报告详情：https://o2.zzhappyxiaowu.dpdns.org:18601/?scan_job=125&at=<token>
📎 Excel 报告见下方文件
[随后一条飞书文件消息：扫描报告_job125_20261122.xlsx]
```

**日报**：在原摘要末尾追加详情链接，并紧接着发一份 Excel 文件消息。

详情链接形态与 W119 一致（`?scan_job=ID&sig=&at=<24h token>`），即点即开、免重复登录。

## 五、验证结果

| 项目 | 结果 |
|---|---|
| 4 个文件 Python 编译（O2） | ✅ 通过 |
| W121 单测（8 项：凭证读取/文件/降级/multipart/token缓存/URL拼装/编排） | ✅ 全通过 |
| 模块导入冒烟（O2 venv） | ✅ `ALL_IMPORT_OK` |
| 详情页链接生成（O2 实跑） | ✅ 正确产出含 at token 的完整 URL |
| 日报消息构建（O2 实跑） | ✅ 末尾含「🔗 报告详情」，DETAIL_LINK_OK |
| 后台扫描编排（O2 实跑，mock 发送） | ✅ `{'text_ok':True,'file_ok':False,'excel':''}` 降级路径正确 |
| Web 服务状态 | ✅ active（本次未改 web 进程，无需重启） |
| 代码同步 | ✅ O2 主部署 + zz 对齐（zz web 服务当前停止，未重启） |

## 六、待用户提供（唯一前置依赖）

要让 Excel **真正以文档形式发到飞书群**，需用户提供一组飞书自建应用凭证：

1. 在飞书开发者后台创建**企业自建应用**，开启「机器人」能力，申请权限 `im:message:send_as_bot`、`im:resource`（上传文件），发布版本并由管理员审核。
2. 把应用添加进目标群，获取该群的 `chat_id`（`oc_` 开头）。
3. 拿到 `app_id`（`cli_` 开头）和 `app_secret`。
4. 在 O2 执行：`cp ~/.config/czsc_mi/feishu_app.json.example ~/.config/czsc_mi/feishu_app.json`，填入三项并 `chmod 600`。

填好后**无需改代码、无需重启服务**：下次后台扫描完成 / 次日日报即自动发送 Excel 文件。也可用环境变量临时验证：
```
FEISHU_APP_ID=cli_xxx FEISHU_APP_SECRET=xxx FEISHU_CHAT_ID=oc_xxx \
  python -c "from mystery.services.feishu_file import send_file; print(send_file('/home/ubuntu/stock/output/每日股票分析报告_20261121.xlsx'))"
```

## 七、备份与说明

- 备份：O2 `cli.py.w121bak_20261122`、`feishu_notify.py.w121bak_20261122`（同目录）。
- 生产目录无 git，直接覆盖部署，未做提交。
- 详情链接的 `at` token 24h 有效，与 W119/W42 同口径；飞书消息点开时若已过期，浏览器已登录会话可正常访问。
- GitHub 日报仓库 `misteryresult` 仍为失效状态（404 / git push 失败），属既有问题；本次的文件直发方案不依赖它，故不受影响。
