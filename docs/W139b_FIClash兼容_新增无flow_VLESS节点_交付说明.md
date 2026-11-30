# W139b FIClash 兼容：为 alt VLESS Reality 新增无 flow 节点（2026-11-23）

## 一、问题定位

用户反馈：alt 的 VLESS 节点在 **v2rayng 能连、FIClash（Mihomo 内核）完全连不上**。

诊断链条：
1. 服务端实测全正常：`se-sto04.tryaltare.ai:25745` 端到端代理成功，出口 IP `13.63.157.138`；密钥对匹配；公网 TCP/握手正常。
2. v2rayng 能连 → 服务端、网络链路、DNS 全部排除。
3. 结论：**FIClash/Mihomo 与 `flow: xtls-rprx-vision` 的兼容性问题**。Clash Meta 支持 Reality，但 vision flow 在部分 Mihomo 版本上有坑。解法 = 去掉 flow（标准 VLESS over Reality，Mihomo 兼容性最好）。

> 不能改现有节点：v2rayng 正用它（vision flow），改了会破坏。故采用**并存方案**。

## 二、改动内容

### 1. alt 服务端（xray）
- 配置：`/etc/xray/conf/VLESS-REALITY-25745.json`
- 在 `inbounds[0].settings.clients` 追加一个**无 flow** 客户端：
  ```json
  {"id": "cf71f70d-d3e6-4a93-826d-e20cf3e1a964"}
  ```
  （原 `7a37848a-...` + `flow: xtls-rprx-vision` 保持不变）
- 备份：`VLESS-REALITY-25745.json.bak.noflow.<时间戳>`
- xray 已重启（新 PID 8232），25745 正常监听。
- 端到端验证：两个 UUID 均代理成功（出口 IP `13.63.157.138`）✅

### 2. zz 订阅源
- 配置：`/home/ai/ai_runner/submerge/config.json` 的 `local_nodes` 追加节点：
  - name：`🏠 ALT- Reality(无flow)`
  - uuid：`cf71f70d-d3e6-4a93-826d-e20cf3e1a964`
  - **无 `flow` 字段**（其余参数与原节点相同）
- 备份：`config.json.bak.noflow.<时间戳>`
- 已重新生成订阅 `web/sub.yaml`，公网拉取确认新节点存在 ✅

## 三、用户操作指引

在 FIClash 里**刷新订阅**，会看到两个 ALT 节点：
- `🏠 ALT- Reality`（原，vision flow）—— v2rayng 用，FIClash 下可能仍失败
- `🏠 ALT- Reality(无flow)`（新）—— **FIClash 请用这个**

若不想等订阅刷新，可直接导入这条分享链接：

```
vless://cf71f70d-d3e6-4a93-826d-e20cf3e1a964@se-sto04.tryaltare.ai:25745?encryption=none&security=reality&fp=chrome&pbk=bCieklaEtauPisPrQyMdpNs2GH5TkFIzrS9w54hjKBo&sni=www.microsoft.com#ALT-Reality-noflow(FlClash)
```

注意：这条链接**不带 `flow=xtls-rprx-vision`**，这是与老节点唯一且关键的区别。

## 四、验证状态

| 项 | 状态 |
|---|---|
| 服务端双 client 并存 | ✅ Configuration OK |
| 原 vision UUID 端到端 | ✅ 出口 13.63.157.138 |
| 新无flow UUID 端到端 | ✅ 出口 13.63.157.138 |
| 订阅含新节点(公网实测) | ✅ |

## 五、遗留 / 注意

- 若新无 flow 节点在 FIClash 下**仍连不上**，则排除 flow 因素，多为 FIClash 版本过旧 —— 建议升级到较新版本（≥0.9.x，Mihomo 内核）。届时再考虑换协议（如 Trojan-over-TLS 需另开端口，且 altare 控制台只开了 25745/25825，需用户先开放新端口）。
- xray 由 `/usr/local/bin/alt-supervisor.sh` 守护；本次手动重启，supervisor 后续轮询不会重复拉起（pgrep 已能匹配到新进程）。
- merge.py 二次运行时因校验阶段超时退出（EXIT=124），但订阅文件首次已成功写入且内容正确，不影响使用。
