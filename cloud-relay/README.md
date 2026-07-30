# 方桥公网中继

这是方桥 v0.2 的 Cloudflare Workers + Durable Objects 公网中继。它实现与桌面端相同的
`/control` 和 `/stream` WebSocket 协议，只保存房间在线状态并转发端到端加密后的数据帧。

## 本地验证

```bash
npm ci
npm run relay:cloud:test
```

开发模式：

```bash
npm run relay:cloud:dev
```

## 部署

部署需要你自己的 Cloudflare 账号：

```bash
npx wrangler login
npm run relay:cloud:deploy
```

命令成功后会显示一个 `https://fangqiao-relay.<你的子域>.workers.dev` 地址。将开头改为
`wss://`，填入方桥的“远程联机”模式，例如：

```text
wss://fangqiao-relay.example.workers.dev
```

不要在地址末尾手动追加 `/control` 或 `/stream`，方桥会自动添加。

## 安全边界

- Minecraft 数据在桌面端完成 X25519 密钥协商和 AES-256-GCM 加密。
- 中继能看到连接时间、房间码和数据量，但不能解密游戏内容。
- 房主仍必须在方桥中批准每位加入者。
- 这是个人/小范围 MVP 中继。公开运营前还应增加速率限制、身份认证、滥用防护与监控。
