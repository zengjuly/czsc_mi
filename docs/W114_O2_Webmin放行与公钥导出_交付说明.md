# W114 交付说明：O2 放行 Webmin 10000 + SSH 访问 + 公钥导出

> 完成时间：2026-11-20　服务器：O2（oracle-2，`o2.zzhappyxiaowu.dpdns.org`）

## 一、已完成事项

| 事项 | 状态 | 说明 |
|---|---|---|
| 放行 10000 端口 | ✅ | iptables `-I INPUT 1` 添加 `ACCEPT tcp dpt:10000`，`netfilter-persistent save` 持久化 |
| Webmin 网页可访问 | ✅ | 外部实测 `https://域名:10000/` 返回 200 |
| SSH 密钥登录 | ✅ | 现有密钥登录通道正常，无需新增 |
| 导出 O2 现有公钥 | ✅ | 见第三节，可直接加入 GitHub |

## 二、Webmin 访问信息

> Webmin 2.670，用系统账号认证。原 root/ubuntu 密码均为锁定状态（`L`），这是"Web admin 无法访问"的根因之一。已为 `ubuntu` 设置登录密码（**仅用于 Webmin 网页；SSH 密码登录仍保持禁用 `PasswordAuthentication no`**，不影响密钥登录安全）。

- **地址**：`https://o2.zzhappyxiaowu.dpdns.org:10000/`
- **用户名**：`ubuntu`
- **密码**：`Q8EfGSbwXgejPbW3N8Ya`
- 自签名证书，浏览器会提示"不安全"，点「高级 → 继续访问」即可（属正常）。
- 已用完整登录流程实测：POST 返回 302 跳转，进入管理界面（Dashboard / Servers / Webmin Configuration 等导航齐全）。

> 安全建议：此密码只用于 Webmin 网页。若要改密码，SSH 登录后执行 `sudo passwd ubuntu`。Webmin 里建议开启两步验证（Webmin → Webmin Configuration → Two-Factor Authentication）。

## 三、O2 现有 SSH 公钥（可加入 GitHub）

以下为 O2 服务器 `~/.ssh/authorized_keys` 中现有的全部公钥。**推荐第 ② 把**——它就是当前 WorkBuddy 沙箱私钥（`id_ed25519`）对应的公钥，登录 O2 用的就是它；把它加入 GitHub 后，同一把私钥即可同时用于 SSH 登录 O2 和 Git 访问仓库。

### ① root@yellow-ponies-2.localdomain（RSA，早期遗留）
```
ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQC9foBX0NVJy64Qr8w74lvW58rU6Lq8hhIgku5BKAQpGyNisdMUinrTBh7pUtWa5QL24kEeETUzDFAUG8wUlkTygIcp0hkllIWEYHOhjS/FDn1lhShjPeI233anZt+QIPiTj5gYput/TNIT7XNsTUHPIWj7LoJ+Q9i/o0eMdgGZ37FW5O8YkvCiSussriReST6jxMAE5QbN3ykoLix4PySHnd2HtkZ4o6vT902yNqdZ980WtzaOWHD2Oxo40XPj/kBHR93ipaT+1+/SytBek+9Q9TYkGzd0gQQORG5o8q5QbnKnVnQtx3WLiM4GJTU5BC3Uln7LRUjPQEjui4mn4hwQpPv5jeLv8sYC0uIEU8eFdb0hPuZ7cG2gXeDmSEMlo29tDdE+I7lXp0E8yU9uzvHY+mj4COtBo+Dl+axZsq+osEG1s0FGyBuyo4zoz7PPBYXXmrtmZjXT5EC3ZcFSMASxxM7/jJmjN/e33+g+5+8oAneLH0of5jtk7CoKXPOmFUc= root@yellow-ponies-2.localdomain
```

### ② workbuddy-runner@20261103（ED25519，★当前在用，建议加这个）
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMHooNGyivj6t9HIGYq1bpg9gjK5p3y+2PL/TtZmoMnn workbuddy-runner@20261103
```

### ③ novel_sync
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP+1Iwh/gA7d0VhATIgumQVxcCfv4hohQTghpeegEGGe novel_sync
```

### ④ doubao@vefaas
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAICzgur+p7DObVUZ7GmfVQEgafJNBDbrKe+OsmXrfMUI2 doubao@vefaas-8fran4sa-nakfugkt7s-dbv8fto3elof3s0f60og-sandbox
```

### ⑤ qwen-go-ai_runner
```
ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIH/JpUzumVexaGHPiliOHYaGg93H1+ErqUAmhaTnFWcz qwen-go-ai_runner
```

## 四、如何加入 GitHub

1. GitHub → 右上角头像 → **Settings** → **SSH and GPG keys**
2. 点 **New SSH key**，Title 填 `o2-workbuddy`（或 `o2-server`）
3. Key type 选 **Authentication Key**
4. Key 框粘贴上面第 ② 把公钥整行（从 `ssh-ed25519` 到结尾）
5. **Add SSH key** 保存

> 若是要给某个仓库配置只读部署密钥，则改到 仓库 → Settings → Deploy keys → Add deploy key，同样粘贴第 ② 把。

## 五、防火墙规则现状（已持久化）

```
-A INPUT -p tcp -m tcp --dport 10000 -j ACCEPT   ← 本次新增（Webmin）
-A INPUT -p tcp -m tcp --dport 80 -j ACCEPT
-A INPUT -p tcp -m tcp --dport 18601 -j ACCEPT   ← czsc-mi Web
-A INPUT -p tcp -m state --state NEW -m tcp --dport 22 -j ACCEPT
-A INPUT -j REJECT --reject-with icmp-host-prohibited
```
