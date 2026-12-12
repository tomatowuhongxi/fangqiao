# 方桥

方桥是一个面向 Minecraft Java 版的跨平台联机桥接器。它让房主把“对局域网开放”的世界通过加密中继分享给朋友，无需修改路由器端口，也不要求参与者使用相同的桌面操作系统。

当前版本：`v0.5.0 可靠会话版`

## 项目介绍

### 为什么做这个

我平时使用 Mac 玩 Minecraft Java 版。和使用 Windows、Linux 的朋友联机时，
我们经常遇到局域网限制、端口映射复杂、系统不一致，以及缺少合适联机工具等问题。

传统远程联机通常需要配置路由器、公网 IP 或第三方服务器，对普通玩家并不友好。
因此，我希望开发一款真正简单的跨平台联机工具：房主只需在 Minecraft 中“对局域网开放”，
创建房间并分享邀请码，朋友就能加入世界。

这个项目最终被命名为“方桥”，寓意在不同设备、网络和操作系统之间架起一座联机桥梁。

### 想法和创意

方桥不修改 Minecraft，也不要求玩家安装游戏模组，而是在两台电脑之间建立一条
专门传输 Minecraft 数据的安全通道。它将原本需要理解网络技术的过程，简化成
“开放世界—创建房间—分享邀请码—房主批准—直接连接”。

项目的核心创意包括：

- 自动寻找 Minecraft 开放的局域网端口，减少手动配置。
- 用房间、邀请码和房主批准代替复杂的 IP 和端口操作。
- 优先通过 UDP/QUIC 进行点对点直连，降低游戏延迟。
- 直连暂时中断时保留 Minecraft 会话并切换备用通道，避免立即掉线。
- 使用 Cloudflare Quick Tunnel 传递邀请码并提供兼容回退，无需购买服务器。
- 只代理 Minecraft 连接，而不是接管整台电脑的网络，比通用虚拟局域网更轻量。
- 在软件内完成联机组件安装、版本检查和安全更新，让不懂网络技术的玩家也能使用。

### 使用的技术

方桥使用 React、TypeScript 和 Tauri 构建界面，使用 Rust 实现底层网络、加密和系统功能，
同一套代码可以适配 macOS、Windows 和 Linux。

联机方面，软件会通过 Minecraft 局域网广播和游戏日志发现世界端口。远程连接时，
双方交换网络候选地址并尝试 NAT 打洞，优先建立 UDP/QUIC 点对点通道；
如果网络不支持直连，则切换到项目已有的加密 WebSocket 通道。

为了保护数据，项目使用 TLS 1.3、X25519 密钥交换、HKDF-SHA256 密钥派生和
AES-256-GCM 认证加密。方桥还在 QUIC 和 WebSocket 之上设计了一层可靠会话协议，
通过序号、确认、去重、补发和心跳检测，使底层路径发生变化时，Minecraft 的本地 TCP 连接仍能保持。

项目还使用 GitHub Actions 自动生成 macOS 和 Windows 安装包，并通过 Tauri Updater、
Minisign 签名和 Vercel 更新清单实现安全的应用内更新。

### 克服的挑战

1. **世界端口不固定：** Minecraft 每次开放局域网时都可能使用不同端口。方桥同时分析
   局域网广播和游戏日志，并对找到的端口进行实际连接验证，避免误用已经失效的旧端口。
2. **复杂 NAT 网络：** 家庭网络中可能存在双层路由、CGNAT、校园网或热点网络。项目加入了
   候选地址交换、同步打洞、路径验证和持续心跳，只有验证成功的点对点路径才会传输游戏数据。
3. **路径黑洞和超时：** 网络可能表面上仍然连接，但已经停止传输。方桥会在连续数秒
   没有收到数据时提前识别黑洞，切换载体并补发尚未确认的数据，而不是立即断开 Minecraft。
4. **高延迟与丢包：** 早期单纯使用 WebSocket 传输容易出现队头阻塞。项目后来加入
   UDP/QUIC 直连、低延迟写入、关闭 Nagle 算法和保守 MTU，改善移动、输入指令和死亡重生等场景。
5. **兼容与发布：** 项目还克服了 Forge 模组握手错误识别、macOS 只读位置导致更新失败、
   Windows 自动构建，以及不同方桥版本之间的协议兼容等问题。

### 最终成果

目前，方桥已经实现了从发现世界、创建房间、分享邀请码、房主批准，到好友获得本地连接地址的
完整联机流程。它可以连接不同操作系统上的 Minecraft Java 版玩家，无需公网 IP，
也不需要手动设置路由器端口映射。

方桥能够优先使用低延迟的 UDP/QUIC 点对点直连，在路径短暂故障时检测黑洞、切换通道并恢复数据，
同时对传输内容进行端到端加密。它还能自动分析常见的网络、版本和模组兼容问题，
并支持 macOS 与 Windows 版本的自动构建和同步更新。

最终，方桥把原本需要理解公网 IP、端口映射、NAT 和中继服务器的复杂过程，
简化成几个清晰的操作步骤，让跨系统远程联机更容易、更安全，也更接近普通玩家熟悉的游戏房间体验。

## 已实现

- macOS、Windows、Linux 共用的 React + Tauri 代码库
- 通过 UDP 局域网广播或 Minecraft `latest.log` 自动发现 Java 版世界端口
- 对日志识别到的端口进行本机 TCP 验证，避免使用已经关闭的旧端口
- 未发现时区分“世界已关闭”“尚未对局域网开放”和“未找到日志”
- 自动发现失败时，可手动填写 Minecraft 显示的局域网端口
- 带房主中继地址的跨设备连接码、房主手动批准加入
- X25519 密钥交换、HKDF-SHA256 派生、AES-256-GCM 流量加密
- WebSocket 加密中继
- 默认地址为本机时，由桌面应用自动启动内置中继
- “同一局域网 / 远程联机”模式切换
- 应用内下载、SHA-256 校验并安装官方 `cloudflared`，无需 Homebrew、管理员权限或修改 PATH
- 基于 Cloudflare Quick Tunnel 的免费临时公网 `wss://` 地址，无需部署 Durable Objects
- Quick Tunnel 只作为好友的公网入口；房主控制与游戏流量直接连接本机中继，避免数据进入房主后再次绕行 Cloudflare
- 游戏数据优先使用 UDP/QUIC、NAT 打洞和点对点直连，避免 TCP 套 WebSocket/TCP 在丢包时产生队头阻塞
- 远程房间发布前等待公网反射/端口映射候选，并通过 QUIC 观测地址交换补充双层 NAT、CGNAT 与热点网络下的可用路径
- 只有验证为端到端 IP 路径的 UDP/QUIC 才会打开游戏流；外部 QUIC 中继不承载 Minecraft 数据
- 点对点不可用或运行中退化时，自动使用项目已有的加密 Cloudflare WebSocket 通道，不增加新的中继服务
- 在 QUIC 与 WebSocket 之上增加可靠会话层：按字节序号确认、去重和补发，切换载体时不重建 Minecraft TCP 连接
- 每秒端到端心跳，连续 4 秒无入站数据即判定黑洞；替换路径最多等待 8 秒，显著早于 Minecraft 约 30 秒的超时窗口
- WebSocket 连续稳定 90 秒后才会重新探测直连；备用通道再次异常会重置冷却，避免路径反复抖动
- 界面显示当前为点对点直连或 WebSocket 回退，并报告 QUIC 路径 RTT、切换原因和恢复结果
- 本地滚动记录不含房间码、地址、昵称和密钥的传输诊断日志，便于区分本地 Minecraft 关闭、直连黑洞和中继故障
- 等待 Cloudflare 边缘节点真正注册并自动重试公网连接，失败时关闭并清除失效临时地址
- 将“免费隧道组件已安装”和“公网中继已在线”显示为不同状态
- 可选的自定义公网 `wss://` 中继
- 远程连接码自动携带公网中继地址，加入方无需另行配置
- Minecraft TCP 与 WebSocket 两侧启用低延迟写入，取消客户端写缓冲并关闭 Nagle
- 游戏数据流配对失败时在 18 秒内自动重试三次，控制通道每 10 秒保活
- 区分“房间已获准”和“Minecraft 数据流已接通”，避免假连接状态
- 连续三次小包探针测量中继往返时间，并在连接诊断中显示中位 RTT
- 本地连接诊断、历史记录和中继地址设置
- 中继协议自动化测试、Rust 加密/解析单元测试
- 自动读取最近一次 Minecraft 日志，区分网络故障、版本不一致与 Forge/整合包握手失败
- 启动后自动检查方桥新版本，并在设置页显示版本、更新说明和下载进度
- 发现新版本时在所有页面持续显示更新提示，提醒联机双方保持版本一致
- 自动识别 macOS App Translocation 与只读磁盘位置，在下载更新前将方桥安全安装到用户“应用程序”文件夹
- 将更新过程拆分为下载、验签、安装和重启阶段；自动重启失败时提供再次重启入口
- 自动读取 macOS、Windows 与 Linux 的系统 HTTP/HTTPS 代理；代理不可用时回退直连
- 使用 Tauri Updater + Minisign 公钥验证更新包，验证失败时拒绝安装
- 更新安装完成后自动重启；房间进行中会阻止更新，避免中断朋友游戏

## 使用流程

### 1. 准备中继

直接使用桌面应用且中继地址为 `ws://127.0.0.1:8787` 时，应用会自动启动内置中继，无需再打开终端。

也可以使用 Node.js 20 或更高版本单独运行开发中继：

```bash
npm ci
npm run relay
```

默认监听 `0.0.0.0:8787`。从 v0.1.2 开始，同一局域网内创建房间时会生成类似
`ABCD-EFGH@192.168.1.20:8787` 的跨设备连接码，朋友粘贴完整连接码后会自动连接房主的中继，无需修改设置。

跨互联网使用时，切换到“远程联机 → 免费一键隧道”。首次使用时由房主阅读并同意
Cloudflare 的许可、服务条款和隐私政策，然后点击应用内安装按钮。方桥只把
`cloudflared` 保存到自己的应用数据目录。创建房间时会自动申请临时公网地址，
生成的连接码也会自动携带该地址。

### 远程联机：一键免费隧道

房主第一次使用：

1. 选择“远程联机”和“免费一键隧道”。
2. 打开界面提供的官方许可、服务条款、隐私政策和 Quick Tunnel 说明。
3. 由本人勾选同意后点击“下载并安装 cloudflared”。
4. 安装完成后点击“一键创建免费远程房间”。
5. 把完整邀请码发给朋友。

好友端不需要安装 cloudflared，也不需要 Cloudflare 账号。好友只需使用同版本方桥并
粘贴完整邀请码。

Quick Tunnel 是 Cloudflare 面向测试/开发场景提供的临时免费服务，没有 SLA，并有
200 个并发请求等限制。它适合个人临时联机，不适合作为公开、长期在线的游戏服务。
如果你已有自己的中继，可切换为“自定义中继”并填写 `wss://` 地址。

项目仍保留 `cloud-relay/` 作为可选的高级自建方案，但默认流程不再需要 Durable Objects。

可用环境变量：

```bash
FANGQIAO_RELAY_HOST=0.0.0.0 FANGQIAO_RELAY_PORT=8787 npm run relay
```

### 2. 房主创建房间

1. 第一次启动时，允许方桥访问本地网络。
2. 在 Minecraft Java 版进入单人世界。
3. 选择“对局域网开放”，记住聊天栏显示的端口。
4. 打开方桥，等待约 6 秒并选择自动发现的世界；若未发现，手动输入端口。
5. 确认界面显示“内置中继已就绪”，创建房间并把完整的“跨设备连接码”发给朋友。
6. 收到加入申请后点击“允许”。

### 3. 朋友加入

1. 双方都升级到 v0.5.0。v0.5.0 使用新的可靠会话协议，不能与 v0.4.x 混用。打开方桥并粘贴完整的跨设备连接码；免费远程码形如 `ABCD-EFGH@wss://随机名称.trycloudflare.com`。
2. 等待房主批准。
3. 方桥显示本地地址后，在 Minecraft 的“多人游戏 → 直接连接”中输入该地址，例如 `127.0.0.1:53142`。

所有人必须使用兼容的 Minecraft Java 版本；模组服还需要一致的模组与配置。

如果 Minecraft 显示“从客户端收到未知的自定义数据”，说明方桥链路已经抵达房主世界，但 Forge 拒绝了另一端的握手。返回方桥查看“Minecraft 兼容性检查”；双方应使用同一个完整启动器实例，尤其要同步 Minecraft、Forge、`mods`、`config`、`defaultconfigs` 与 `kubejs/scripts`。

如果朋友仍提示连接失败，请确认两台电脑连接同一个局域网，并在房主系统的防火墙提示中允许方桥接收入站连接（TCP 8787）。v0.1.1 的短邀请码不包含房主地址，不能用于两台电脑直接互联。

## 本地开发

```bash
npm ci
npm run tauri -- dev
```

运行全部现有检查：

```bash
npm test
cd src-tauri
cargo test
```

构建当前操作系统的桌面安装包：

```bash
npm run tauri -- build
```

Windows 与 Linux 安装包需要分别在对应系统上构建。Tauri 的系统依赖也需要按目标平台安装。

### 无 Windows 电脑时自动构建

项目包含 `.github/workflows/windows.yml` 与 `.github/workflows/macos.yml`。
它们使用 GitHub 托管环境同步构建 Windows 10/11 x64 的 NSIS 安装包和
macOS Apple Silicon 应用：

- 在 GitHub 的 Actions 页面可手动运行任一平台的测试构建。
- 推送与 `package.json` 版本一致的 `v*` 标签时，两个工作流会把产物合并到同一个 GitHub Release。
- 普通手动构建在未配置更新密钥时仍会生成可安装的 `setup.exe`。
- macOS 构建和标签发布必须配置 `TAURI_SIGNING_PRIVATE_KEY`，并会同时生成 Tauri
  v2 可直接安装和更新的 `setup.exe` 及其 `.sig` 签名。

首次配置仓库密钥：

1. 打开 GitHub 仓库的“Settings → Secrets and variables → Actions”。
2. 新建 `TAURI_SIGNING_PRIVATE_KEY`，内容是本机
   `work/updater/fangqiao-updater.key` 的完整文本。
3. 当前密钥没有密码，因此无需创建
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；未来换成有密码的密钥时再添加。

签名私钥只允许放进 GitHub Actions Secret，绝不能提交进 Git。Windows
`setup.exe` 暂未做商业 Authenticode 代码签名，因此首次运行时 SmartScreen
仍可能显示“未知发布者”；这与 Tauri 更新包签名是两套不同的签名机制。

## 发布同步更新

v0.2.3 及更早版本没有更新器，因此朋友需要手动安装 v0.3.0 一次。从 v0.3.1
开始，方桥会在启动后自动检查，并允许在“设置 → 应用更新”中下载安装。
v0.3.2 起，更新检查会自动使用系统 HTTP/HTTPS 代理，并在代理不可用时尝试直连。
v0.3.3 起，免费远程房间的房主使用本机回程，好友仍使用邀请码中的公网入口。
v0.4.0 起，Cloudflare 主要负责邀请码与兼容回退；游戏流量会优先通过 UDP/QUIC
打洞直连。双方会在点对点连接时互相看到公网 IP，这是 P2P 联机的正常属性。
v0.4.1 将 QUIC 路径保活缩短到 2 秒，并在直连路径连续 8 秒无响应时尽早切换备用
中继；同时使用保守的 1200 字节 MTU，避免 VPN、CGNAT 或校园网造成 UDP 黑洞。
v0.4.2 会在远程房间发布前等待最多 4 秒来收集公网反射或路由器端口映射地址，
并启用双方观测地址交换；Minecraft 数据转发前还会给同步打洞最多 2.5 秒的路径验证时间。
v0.4.3 修复 macOS 从“下载”文件夹直接运行时被 App Translocation 映射到只读路径、
导致更新进度到 100% 后无法替换应用的问题；新版会在下载前迁移到用户应用程序文件夹，
并分别显示下载、验签、安装与重启状态。
v0.5.0 在 QUIC/WebSocket 之上引入可跨路径恢复的可靠会话：4 秒识别黑洞、8 秒内替换
载体，并对尚未确认的数据去重补发；Minecraft 本地 TCP 不因换路而重建。未验证为端到端
直连的 QUIC 路径不会承载游戏数据，失败时只使用原有 Cloudflare WebSocket 保底；
WebSocket 稳定 90 秒后才重新尝试直连。由于线协议升级，联机双方必须一起更新。

更新清单和签名包由免费的静态 Vercel 项目托管：

```text
https://fangqiao-updates.vercel.app/latest.json
```

更新签名私钥位于本机 `work/updater/fangqiao-updater.key`，不会进入源码包或
Vercel 部署。这个文件一旦丢失，已经安装 v0.3.0 的用户将无法继续验证后续更新，
因此必须单独离线备份，且绝不能发给朋友。

发布 macOS Apple Silicon 更新：

```bash
TAURI_SIGNING_PRIVATE_KEY="$PWD/work/updater/fangqiao-updater.key" \
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
npm run tauri -- build --bundles app

# 对最终 .app 完成 macOS 签名，重新打包并签名更新归档。
npm run update:macos-package

npm run update:prepare -- \
  --target darwin-aarch64 \
  --artifact "src-tauri/target/release/bundle/macos/方桥.app.tar.gz" \
  --notes "本次更新说明"

npm run update:deploy
```

`scripts/prepare-update.mjs` 会把当前平台合并进 `latest.json`。在 Windows 或 Linux
机器完成构建后，分别使用相应的 Tauri 平台键和签名产物运行同一脚本，即可让三大
系统共用同一个更新清单。

GitHub Actions 下载 Windows 构建产物后，可将签名安装包加入更新清单：

```bash
npm run update:prepare -- \
  --target windows-x86_64 \
  --artifact "work/windows-v0.5.0/Fangqiao_0.5.0_windows_x64-setup.exe" \
  --signature "work/windows-v0.5.0/Fangqiao_0.5.0_windows_x64-setup.exe.sig" \
  --notes "本次更新说明"
```

## 架构

```text
房主 Minecraft ← TCP 本机 → 房主方桥
                              ▲
                              │ UDP/QUIC 点对点直连（首选）
                              │ 可靠会话：确认、去重、补发、换路
                              │ Cloudflare WebSocket（现有紧急通道）
                              ▼
朋友 Minecraft ← TCP 本机 → 朋友方桥

邀请码与批准信令 ── Cloudflare Quick Tunnel / 自定义中继
```

QUIC 使用 TLS 1.3 验证双方临时设备身份并加密游戏流量。WebSocket 回退仍通过
X25519 计算共享秘密，再使用房间上下文经 HKDF-SHA256 派生会话密钥；每个回退数据帧
使用独立随机 nonce 和 AES-256-GCM 认证加密。

## MVP 限制

- 当前随附的是 Apple Silicon macOS 开发构建，尚未使用 Apple Developer ID 签名或公证；macOS 对本地网络授权的身份追踪可能不如正式签名稳定。
- v0.4.0 发布流程同时生成 macOS Apple Silicon 与 Windows x64 签名更新包；Linux 和 Intel Mac 仍需在对应构建环境产出并上传。
- 免费异地联机依赖 Cloudflare Quick Tunnel，地址是临时的，结束房间或退出方桥后失效。
- 中继目前保存在内存中，服务重启会结束全部房间。
- 某些严格 NAT、校园网或封锁 UDP 的网络无法打洞，会自动回退到邀请码已有的 Cloudflare WebSocket 通道；未验证为直连的 QUIC 路径不会承载游戏数据。
- 房间码约 40 bit 随机性，并有房主批准；正式公网服务还应加入速率限制、滥用防护和可观测性。
- 不支持基岩版，也不负责跨 Minecraft 协议版本或模组转换。
- 短暂 UDP 黑洞会保留 Minecraft 会话并自动换路；睡眠、切换网络或系统防火墙若让双方所有通道中断超过恢复窗口，仍需重新连接。

## 项目结构

```text
relay/             本机 WebSocket 中继与协议测试
cloud-relay/       可选的 Cloudflare Durable Objects 自建中继
release-server/    免费静态更新清单与签名安装包
scripts/           更新发布辅助脚本
src/               React 桌面界面
src-tauri/src/     Rust 网络、发现、加密与桌面命令
src-tauri/         Tauri 配置与多平台图标
assets/            品牌源文件
```

方桥是独立社区项目，与 Minecraft、Mojang 或 Microsoft 无关联。
