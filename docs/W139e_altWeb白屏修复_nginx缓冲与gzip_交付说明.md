# W139e — alt Web（25825）白屏修复：nginx 缓冲 + gzip

## 一、问题现象

`https://se-sto04.tryaltare.ai:25825/` 页面加载后显示**空白页**。

## 二、诊断结论

服务端本身正常：容器内 streamlit（18601）和 nginx（25825）都在跑，首页 HTML 正常返回 200（7863 字节）。白屏是**前端主 JS 加载不完整**导致的。

排查链路：

| 检查项 | 结果 | 说明 |
|---|---|---|
| 容器内直连后端 18601 取主 JS | ✅ 完整 479929 字节 | 后端正常 |
| 容器内经 nginx 取主 JS | ✅ 完整 | nginx 本地正常 |
| 公网取主 JS | ❌ 断在 32KB / 65KB（漂移） | 响应被截断 |
| Range 分段请求（每次 64KB） | ✅ 完整 | 链路本身能传数据 |
| nginx error.log | `mkdir() "/var/lib/nginx/proxy/6" failed (No such file or directory) while reading upstream` | **根因线索** |

**根因链条**（由两次人为改动叠加造成）：

1. nginx 的代理临时目录 `/var/lib/nginx/proxy/` 在 proot 容器里缺失。主 JS 有 480KB，超过内存缓冲后 nginx 需写临时文件，目录不存在 → 响应被截断 → 浏览器拿不到完整 JS → 白屏。
2. 排查中曾把 `proxy_buffering off`（流式转发），反而使 gzip 失效、公网上大响应传输更慢更易超时（21 秒 / 22KB/s）。
3. HUP reload 不足以让 nginx worker 刷新目录状态，必须彻底重启进程。

## 三、修复措施

在 alt 的 `/etc/nginx/sites-available/alt-web` 上：

1. **恢复 `proxy_buffering on`**（删除误加的 `proxy_buffering off`），让大响应缓冲到磁盘后完整下发。
2. **创建代理临时目录**：`mkdir -p /var/lib/nginx/proxy/{0..9}`，`chmod -R 777`（nginx worker 以 `container` 用户运行，需写权限）。
3. **启用 gzip 压缩**（这是加载提速的关键）：
   ```nginx
   gzip on;
   gzip_vary on;
   gzip_proxied any;        # 关键：proxy 响应默认不压缩，必须加
   gzip_comp_level 6;
   gzip_min_length 1024;
   gzip_types application/javascript text/javascript application/json text/css application/wasm image/svg+xml;
   ```
4. **彻底重启 nginx**（`pkill -9 -x nginx` 后 `setsid nginx` 手动启动，新 master PID 9367）。

> 注：排查中曾加过 `location /static/` 直服段，经确认未生效（ETag 仍是 Python 后端格式），已移除，保持配置精简。

原配置备份：`/etc/nginx/sites-available/alt-web.bak.20261123185349`

## 四、验证结果

| 检查项 | 修复前 | 修复后 |
|---|---|---|
| 公网主 JS 完整下载 | ❌ 断在 32KB | ✅ 完整 479929 字节 |
| gzip 压缩 | ❌ 不生效 | ✅ `Content-Encoding: gzip`，480KB → 147KB |
| 传输耗时 | ~21 秒 / 易超时 | 1.5～13 秒（链路波动），4 轮全部完整 |
| 首页 | 白屏 | ✅ HTTP 200，Streamlit 页面 |
| 进程 | — | nginx master 9367 / supervisor 5993 / streamlit 6644 |

4 轮连续下载，每轮 gzip 解压后均为完整 479929 字节。

## 五、待办 / 提醒

1. **临时目录持久化（已加固 ✅）**：已修改 `/usr/local/bin/alt-supervisor.sh` 的 `start_nginx()`，在拉起 nginx 前自动执行 `mkdir -p /var/lib/nginx/proxy/{0..9}` + `chmod -R 777`，容器重建后不会再因目录缺失复发。脚本已备份为 `alt-supervisor.sh.bak.*`。
2. **证书续签**：此前 VMess+TLS 节点用的证书副本在 `/etc/xray/certs/`，acme.sh 续签时不会自动同步，需补续签 hook（见 W139d 文档）。
3. 访问地址仍为 `https://se-sto04.tryaltare.ai:25825/`，证书是签给 `alt.zzhappyxiaowu.dpdns.org` 的，浏览器会报证书不匹配警告，点"继续访问"即可（见 W139c）。
