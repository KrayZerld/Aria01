# Aria01

> 极简、克制的桌面端网易云音乐播放器 — **Obsidian Darkroom × Swiss Editorial Gallery**。  
> 基于 **Tauri V2 + Rust + React 18 + TypeScript + Tailwind CSS** 构建，零侧边栏干扰，专注聆听与排版质感。

[![Version](https://img.shields.io/badge/version-v0.2.0-ff3b1f?style=flat-square)](https://github.com/KrayZerld/Aria01/releases)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8D8?style=flat-square)](https://v2.tauri.app/)

---

## 功能亮点

- **瑞士画廊式极简界面**：顶部 48px 导航条（Daily / FM / Library / Recent）+ 100% 全宽主画布 + 底部 68px 精密控制栏，无左侧冗余导航栏。
- **暗房沉浸播放页**：支持封面主色微光氛围（≤10% 透明度）、滚动同步原词、点击歌词跳转、沉浸纯封面 / 歌词双视图切换。
- **无损 / Hi-Res 渐进式流媒体与本地 LRU 缓存**：
  - 通过 Tauri V2 自定义异步协议 `aria://` 代理封面与音频流，支持有界 HTTP Range 分片拉取、渐进式边播边存、秒级 Seek 及直链过期无缝续播恢复；
  - 后台异步缓存完整音频与封面至本地磁盘 LRU（上限可配置、一键清理、封面并发单飞去重）。
- **官方无痕网页登录与完整私人曲库**：
  - 支持独立无痕官方网页登录窗口（规避第三方扫码风控，自适应高 DPI 与多屏居中）及 Cookie 手动导入；
  - 支持每日推荐、私人 FM（连续自动补货与“不喜欢”移出）、红心喜欢、自建/收藏歌单、收藏专辑、最近播放、单曲/歌手/歌单/专辑聚合分页搜索、歌手主页及听歌打卡（Scrobble）；
  - 支持「自动跳过 VIP 30 秒试听」与「默认直连 / 跟随系统代理」切换。
- **播放队列与调音引擎**：
  - 支持「下一首播放」「加入队列」、拖拽调序与大队列窗口化虚拟滚动；
  - 内置 Web Audio API 淡入淡出防爆音与 4 档均衡器预设（原声 Flat / 人声清晰 Vocal / 低频增强 Bass / 深夜柔声 Late Night）。
- **桌面原生集成**：
  - 接入 Windows SMTC / macOS Now Playing / Linux MPRIS，单线程顺序同步曲目信息、本地缓存封面与播放进度；
  - 支持系统托盘最小化与托盘右键播放控制、单实例唤起、退出自动记忆正常态窗口几何与播放会话快照。

---

## 技术栈

| 层级 | 技术选型 |
| :--- | :--- |
| 桌面框架 | [Tauri V2](https://v2.tauri.app/)（自定义异步 `aria://` 协议、系统托盘、单实例插件、最小权限 ACL Capabilities） |
| 后端核心 | Rust（`tokio`、`reqwest` + `rustls`、`souvlaki`、`keyring`、`thiserror`、`tracing`） |
| 前端界面 | React 18、TypeScript 5、Tailwind CSS 3、Zustand 5、Lucide Icons |
| 构建与测试 | Vite 6、pnpm、Vitest、`cargo test` + `cargo clippy` |

---

## 快捷键一览

| 快捷键 | 功能 |
| :--- | :--- |
| `Space` | 播放 / 暂停（非输入框焦点时） |
| `Ctrl / Cmd + K` | 展开并聚焦顶部内联搜索框 |
| `←` / `→` | 快退 / 快进 5 秒 |
| `↑` / `↓` | 音量 ±5% |
| `Ctrl / Cmd + ←` / `→` | 上一曲 / 下一曲 |
| `Esc` | 依次关闭登录弹窗 → 暗房播放页 → 播放队列抽屉，或失焦输入框 |
| 硬件媒体键 | 播放 / 暂停 / 上一曲 / 下一曲 / 停止（经由系统 SMTC / MPRIS） |

---

## 安全与隐私说明

- **原生系统密钥链存储**：登录凭证仅通过系统原生密钥链（Windows 凭据管理器 / macOS Keychain / Linux Secret Service）安全保存，**绝不以明文或伪加密文件落盘**；若系统密钥链不可用，将降级为仅当前会话有效的内存态并提示用户。
- **严格协议隔离与 SSRF 防护**：自定义 `aria://` 封面代理限定官方图片 CDN 域名白名单；音频流代理校验协议、禁止凭据/原始 IP/内网域名与非标端口，限制重定向目标并强制单文件 256 MiB 缓存上限；CSP 与 Capabilities 均按最小权限原则收紧。
- **全本地直连**：所有请求直接由本地 Rust 客户端与网易云官方接口通信，不经过任何第三方中转服务器，不收集任何遥测数据。

---

## 快速使用（Windows 绿色便携版）

1. 前往 [Releases](https://github.com/KrayZerld/Aria01/releases) 页面下载 `Aria01-v0.2.0-windows-x64-portable.zip`；
2. 解压至任意目录，双击运行 `Aria01.exe` 即可使用（无需安装，卸载直接删除目录即可）；
3. **系统要求**：Windows 10 / 11 (x64)，需具备系统自带的 Microsoft Edge WebView2 Runtime。

> 可通过同批次发布的 `SHA256SUMS.txt` 校验压缩包完整性：
> ```powershell
> Get-FileHash .\Aria01-v0.2.0-windows-x64-portable.zip -Algorithm SHA256
> ```

---

## 本地开发与构建

### 环境前置

- [Node.js](https://nodejs.org/) >= 18 & [pnpm](https://pnpm.io/) >= 9
- [Rust](https://www.rust-lang.org/)（stable toolchain）
- Windows 需安装 **Visual Studio 2022 Build Tools**（勾选「使用 C++ 的桌面开发」）与 WebView2

### 常用命令

```bash
# 安装前端依赖
pnpm install

# 启动开发环境（前端热更新 + Rust 后端）
pnpm tauri dev

# 前端类型检查与单元测试
pnpm typecheck
pnpm test

# Rust 单元测试与严格静态检查
cd src-tauri
cargo test
cargo clippy --all-targets -- -D warnings

# 构建 Windows 绿色便携版（输出位于 src-tauri/target/release/aria01.exe）
pnpm tauri build --no-bundle
```

---

## 免责声明

- 本项目仅供个人学习交流与桌面端技术实践（Tauri V2 + Rust），**不提供任何版权破解、VIP 绕过或音源盗链功能**。
- 所有音乐数据、歌词与音频流均直接来自网易云音乐官方接口，曲目播放权限完全遵循您本人账号的官方权益；版权受限或未授权曲目将保持不可播状态或按官方规则仅返回试听片段。
- 请尊重音乐版权与创作者劳动成果，支持正版音乐服务。
