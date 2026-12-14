# Aria01

> 极简、克制的桌面端网易云音乐播放器 — **Obsidian Darkroom × Swiss Editorial Gallery**。
>
> 基于 **Tauri V2 + Rust + React 19 + TypeScript + Tailwind CSS v4** 构建，零侧边栏干扰，专注聆听体验、排版质感与本地原生性能。

[![Version](https://img.shields.io/badge/version-v0.3.0-ff3b1f?style=flat-square)](https://github.com/KrayZerld/Aria01/tree/v0.3.0)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8D8?style=flat-square)](https://v2.tauri.app/)
[![License](https://img.shields.io/badge/license-Apache--2.0-3f3f46?style=flat-square)](./LICENSE)

---

## 核心特性

### 1. 瑞士暗房美学与沉浸播放体验

* **零侧边栏画廊布局**：顶部 48px 刊头导航（`01 DAILY` / `02 FM` / `03 LIBRARY` / `04 RECENT`）+ 100% 全宽阅读画布 + 底部 68px 精密控制栏，支持 WebView 原生无损缩放（`100%` / `110%` / `120%`）适配 4K 与高分屏。
* **暗房沉浸播放页与双轨示波器**：封面主色微光氛围（≤10% 低透明度）、光学景深滚动歌词与纯封面双视图切换；内置 4K DPR 自适应 **Swiss Dual-Trace Oscilloscope** 实时波形带（支持自动增益控制、瞬态红光峰值辉光，暂停/静音/隐藏窗口自动停帧 0% 空闲 CPU）。
* **定制暗房交互体系**：自研 `CustomSelect` 下拉控件替代 Windows WebView2 原生 `<select>`，配合零包裹全局 `TooltipLayer`、瑞士极简页面骨架屏（含私人 FM / 歌单 / 账号卡片骨架）与高频时间轴/浮层状态解耦。

### 2. 无损 / Hi-Res 流媒体与本地 LRU 缓存引擎

* **自定义异步协议 `aria://`**：由 Rust 侧异步代理封面与音频流，支持 2 MiB 有界 HTTP Range 分片拉取、渐进式边播边存、0 字节损坏缓存自愈、秒级 Seek 及音频直链过期无缝续播恢复。
* **本地磁盘 LRU 缓存与并发控制**：音频与封面分命名空间独立管理（音频上限 64 MB–16 GB、封面上限 32 MB–2 GB），支持封面并发单飞去重（Singleflight）、最多 2 路活跃后台音频下载窗口及响应头 20s / 分片 25s 取消联动超时。
* **Web Audio 调音链路**：内置切歌平滑淡入淡出（180ms 淡出 / 320ms 淡入，与音源解析并行且支持连切抢占）、可选响度归一化（动态压缩 + 增益补偿零爆音直通切换）与底栏快速切换的 4 档均衡器预设（原声 Flat / 人声清晰 Vocal / 低频增强 Bass / 深夜柔声 Late Night）。

### 3. 完整网易云曲库与本地 AI DJ 桥接（MCP）

* **官方无痕网页登录与本地优先曲库**：独立无痕 `music.163.com` 登录窗口（自适应混合 DPI 多屏居中，规避第三方扫码风控）与手动 Cookie 导入双通道；完整支持每日推荐、私人 FM（自动补货、历史裁剪与“不喜欢”）、红心喜欢（直连云端）、本地优先自建歌单与专辑收藏（支持手动全量推送至云端及从云端导入）、纯本地最近播放记录（按曲目去重置顶、保留最近 100 首且免登录查看）、单曲/歌手/歌单/专辑分页聚合搜索及歌手主页。
* **确定性队列引擎**：支持「下一首播放」「加入队列」、拖拽重排与大队列虚拟滚动；随机模式采用确定性 Fisher-Yates `ShuffleDeck`，单轮不重复且支持精确上一曲回溯与一致的紧邻插队语义。
* **本地回环 MCP 桥接（可选开启）**：默认关闭，开启后仅绑定 `127.0.0.1` 随机端口并签发 256-bit 随机 Bearer Token（支持随时吊销重置），供本机 Antigravity 等 MCP 客户端查询当前播放/曲库、执行 DJ 选曲插队（附选曲理由徽章）与播控，且支持休眠状态下静默唤醒播放。

### 4. 桌面原生集成与空闲休眠

* **空闲休眠释放内存**：开启最小化至托盘后，隐藏窗口且暂停超过 60 秒自动销毁主 WebView 释放内存；点击托盘图标、托盘右键切歌或接收本地 MCP 播控指令时按需重建并无缝恢复播放进度、导航栈与浮层状态。
* **单实例、几何记忆与自适应托盘**：接入 `tauri-plugin-single-instance` 防止多开，自动记忆并恢复正常态窗口尺寸、位置与多显示器可见性校验；Windows 端实时监听系统任务栏亮/暗色主题并自适应切换托盘图标。

---

## 技术栈

| 层级 | 组件 / 工具 | 核心用途 |
| :--- | :--- | :--- |
| **桌面框架** | **Tauri V2** | 基于系统原生 WebView 的轻量级桌面框架，负责前后端 IPC 通信、异步自定义协议 `aria://`、系统托盘、单实例插件与最小权限安全隔离。 |
| **后端核心** | **Rust** | 高性能、内存安全的系统级后端，承担网易云接口加解密、流媒体代理、本地 LRU 缓存、空闲休眠与本地 MCP 桥接服务。 |
| | **`tokio` / `reqwest` (`rustls`)** | 异步运行时与全直连/可切换系统代理的 HTTP 客户端池，驱动流式分片代理与并发控制。 |
| | **`keyring`** | 接入 Windows 凭据管理器 / macOS Keychain / Linux Secret Service，安全存取账号 Cookie。 |
| | **`thiserror` / `tracing`** | 结构化可序列化 IPC 错误码封装与分级诊断日志输出。 |
| **前端界面** | **React 19** | 组件化前端 UI 框架，负责构建响应式暗房画廊视图与动画浮层。 |
| | **TypeScript 5** | 强类型静态检查，保障前后端 IPC 参数、领域模型与状态机类型一致。 |
| | **Tailwind CSS 4** | 基于 `@tailwindcss/vite` 与 CSS `@theme` 的原子化暗房设计 Token，统一排版、微圆角与 1px 细线美学。 |
| | **Zustand 5** | 细粒度状态管理，将播放控制、高频时间轴、浮层开关、导航历史与账号设置彻底解耦。 |
| | **Web Audio API / Canvas 2D / `fast-average-color` / Lucide** | 4 档 EQ 滤波器链、响度归一化与切歌淡入淡出、4K 示波器实时绘制、封面主色提取与极简线性图标。 |
| **构建与测试** | **Vite 6** | 毫秒级开发热更新与生产前端资源打包。 |
| | **pnpm** | 高效前端包管理与脚本调度。 |
| | **Vitest 3** | 前端状态机、私人 FM、本地曲库/历史追踪、导航恢复、音频引擎、虚拟列表与 IPC 契约单元测试（94 项用例）。 |
| | **`cargo test` / `cargo clippy` / `cargo fmt`** | Rust 后端单元测试（101 项用例）、零警告严格静态检查与格式校验。 |

---

## 目录结构

```text
Aria01/
├── index.html
├── package.json
├── vite.config.ts
├── tsconfig.json
├── src/                                  # React 19 + TypeScript 前端源码
│   ├── App.tsx                           # 主框架、启动生命周期与全局快捷键
│   ├── app.meta.ts                       # 应用品牌元数据定义（NAME / 01）
│   ├── index.css                         # 全局样式、Tailwind v4 Token 与动效
│   ├── shell/                            # 无业务耦合壳层（BrandLockup / WindowControls / ModalShell / ToastViewport / TooltipLayer / overlayStack）
│   ├── features/local-library/           # 本地歌单管理与手动云端同步垂直业务切片
│   ├── components/                       # 核心交互组件（Masthead / ConsoleBar / HeroPlayerOverlay / QueueDrawer / TrackTable / CustomSelect / SwissOscilloscope / LoginModal / PageSkeletons）
│   ├── pages/                            # 频道与详情页（Daily / FM / Library / CollectionDetail / Artist / Search / Settings / About）
│   ├── services/                         # 强类型 Tauri IPC（tauriApi.ts）与 Web Audio 引擎（audioEngine.ts）
│   ├── stores/                           # Zustand 状态分片（usePlayerStore / usePlaybackProgressStore / useLocalLibraryStore / useLocalHistoryStore / useOverlayStore / useAuthStore / useNavStore / useSettingsStore / player/*）
│   ├── hooks/                            # 自定义 Hooks（useCoverColor / useAnimatedPresence）
│   ├── types/                            # 前后端共享领域模型定义
│   └── utils/                            # 格式化、队列纯逻辑与虚拟窗口计算
└── src-tauri/                            # Rust 原生后端目录
    ├── Cargo.toml
    ├── tauri.conf.json                   # 应用元数据、无边框窗口与严格 CSP 策略
    ├── tauri.macos.conf.json             # macOS Overlay 标题栏配置覆盖
    ├── capabilities/default.json         # Tauri V2 最小权限白名单（仅限 main 窗口）
    └── src/
        ├── main.rs / lib.rs              # 应用入口、aria:// 协议注册与窗口生命周期
        ├── shell/                        # 桌面壳层模块（taskbar_theme / window_geometry）
        ├── commands/                     # 异步 Tauri IPC 命令入口（含本地曲库与本地历史命令）
        ├── domain/                       # 本地领域模型与持久化（local_library / listening_history）
        ├── error.rs                      # 结构化 AppError 与 ErrorCode 映射
        ├── infra/                        # 基础设施层
        │   ├── atomic_json.rs            # 通用原子 JSON 落盘工具（tmp + sync_all + rename）
        │   ├── auth_store.rs             # 系统原生密钥链凭证读写
        │   ├── cache/                    # 分命名空间 LRU 磁盘缓存与并发单飞追踪
        │   ├── hibernate.rs              # 空闲休眠销毁与原子静默唤醒控制器
        │   ├── login_window.rs           # 无痕官方网页登录窗口与混合 DPI 定位
        │   ├── mcp_bridge/               # 本地回环 MCP HTTP/RPC 桥接与令牌管理
        │   ├── protocol/                 # aria:// 封面/音频代理、Range 解析与 SSRF 校验
        │   ├── state_store.rs            # 应用设置、窗口几何与播放快照原子持久化
        │   └── tray.rs                   # 系统托盘菜单与显隐切换
        └── netease/                      # 网易云官方协议与解析层
            ├── client/                   # WEAPI / EAPI 客户端、曲库与搜索目录接口
            ├── crypto.rs                 # WEAPI / EAPI 加解密实现
            ├── lyric.rs                  # LRC 多时间戳歌词解析器
            ├── models.rs / parser.rs     # 响应校验与领域模型清洗
            └── resolver.rs               # 可扩展音源解析抽象与音质回退
```

---

## 快速使用（Windows 绿色便携版）

1. 在 [Releases](https://github.com/KrayZerld/Aria01/releases) 查找 `Aria01-v0.3.0-windows-x64-portable.zip`。如该版本仅提供[源码标签](https://github.com/KrayZerld/Aria01/tree/v0.3.0)，可按下方「本地开发与构建」步骤生成可执行文件。
2. 解压后双击 `Aria01.exe` 即可运行。程序无需安装，播放设置和缓存仍会写入当前用户的数据目录（v0.3.0 起应用标识升级为 `com.kray7erld.aria01`，不继承旧版凭据与数据目录，首次启动需重新登录）。
3. 运行环境为 Windows 10 / 11（x64），需安装 Microsoft Edge WebView2 Runtime。

> 可通过同批次发布的 `SHA256SUMS.txt` 校验压缩包完整性：
>
> ```powershell
> Get-FileHash .\Aria01-v0.3.0-windows-x64-portable.zip -Algorithm SHA256
> ```

---

## 快捷键一览

| **快捷键 / 操作** | **功能说明** |
| :--- | :--- |
| `Space` | 播放 / 暂停（非输入框与表单下拉/开关焦点时） |
| `Ctrl / Cmd + K` | 展开并聚焦顶部内联搜索框 |
| `←` / `→` | 快退 / 快进 5 秒 |
| `↑` / `↓` | 音量 ±5%（聚焦自定义下拉框时自动避让） |
| `Ctrl / Cmd + ←` / `→` | 上一曲 / 下一曲 |
| `Esc` | 依次关闭登录弹窗 → 队列抽屉 → 暗房播放页，或失焦输入框 |
| 拖拽播放队列条目 | 实时调整播放队列顺序（大队列自动窗口化滚动） |

---

## 本地开发与构建

### 环境前置

* [Node.js](https://nodejs.org/) >= 18 & [pnpm](https://pnpm.io/) >= 9
* [Rust](https://www.rust-lang.org/)（stable toolchain >= 1.78）
* Windows 需安装 **Visual Studio 2022 Build Tools**（勾选「使用 C++ 的桌面开发」）与 WebView2 Runtime

### 常用命令

```bash
# 1. 安装前端依赖
pnpm install

# 2. 启动开发环境（前端热更新 + Rust 后端）
pnpm tauri dev

# 3. 前端类型检查与单元测试
pnpm typecheck
pnpm test

# 4. Rust 格式检查、严格静态检查与单元测试
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# 5. 构建 Windows 绿色便携版（必须经由 Tauri CLI 启用 custom-protocol，输出位于 src-tauri/target/release/aria01.exe）
cd ..
pnpm tauri build --no-bundle
```

### 明确的非目标边界

为保证极简专注的聆听体验与合规安全边界，本项目刻意不做以下特性：

* 不提供评论区、动态社区、直播、播客或视频流等社交娱乐模块；
* 不提供任何版权破解、VIP 绕过、第三方灰歌解锁或本地下载导出功能；
* 不提供远程公网 MCP 暴露，本地 AI 桥接严格限制在本机回环地址且默认关闭。

---

## 安全与隐私说明

* **原生系统密钥链存储**：账号 Cookie 仅通过系统原生密钥链（Windows 凭据管理器 / macOS Keychain / Linux Secret Service）保存，**绝不以明文或伪加密文件落盘**；密钥链不可用时仅保留当前会话内存态并向用户发出提示。
* **最小权限与协议隔离**：`capabilities/default.json` 仅授予 `main` 窗口最小白名单权限（事件监听与基础窗口控制），独立无痕登录窗（`netease-login`）不具备任何 Tauri IPC 能力；`tauri.conf.json` 强制执行严格 CSP（`script-src 'self'`）；`aria://` 封面代理限定网易云 CDN 白名单，音频代理禁止凭据、原始 IP、内网域名与非标端口并校验重定向目标及 256 MiB 单文件上限。
* **云端镜像同步安全守卫**：手动推送至云端会按本地状态镜像更新（包含移出云端额外曲目与取消未收藏专辑）；预览阶段生成 SHA-256 `planHash`，执行时在独占锁内复算核验并校验账号归属（`cloudOwnerUid` / `albumSyncOwnerUid`）及云端分页完整性，若预览后数据变化、跨账号或分页截断则立即中止，防止误删。
* **本地 MCP 桥接纵深防御**：默认关闭；开启时仅绑定 `127.0.0.1` 随机端口，强制校验回环来源、`Host` 防 DNS Rebinding、无条件拒绝带 `Origin` 的跨站浏览器请求、使用恒定时间比对 256-bit Bearer Token，并在 Unix 平台将运行时令牌文件权限限定为 `0600`；桥接接口绝不暴露任何账号 Cookie。
* **全本地直连与零遥测**：所有请求直接由本机 Rust 客户端与网易云官方接口通信，不经过任何第三方中转服务器，不收集任何遥测数据。

---

## 免责声明

* 本项目仅供个人学习交流与桌面端技术实践（Tauri V2 + Rust），**不提供任何版权破解、VIP 绕过或音源盗链功能**。
* 所有音乐数据、歌词与音频流均直接来自网易云音乐官方接口，曲目播放权限完全遵循您本人账号的官方权益；版权受限或未授权曲目将保持不可播状态或按官方规则仅返回试听片段。
* 请尊重音乐版权与创作者劳动成果，支持正版音乐服务。

---

## 版本演进

* **v0.3.0**
  * **标准模板底盘迁移（破坏性升级）**：升级至 React 19、Tailwind CSS v4、Vitest 3 与 `@tauri-apps/api ^2.13.0`；统一应用标识为 `com.kray7erld.aria01`（不兼容旧版凭据与数据目录），收敛 `capabilities/default.json` 为最小权限白名单，接入前后端无业务耦合 `shell/` 壳层（含 Windows 任务栏主题自适应托盘图标与多屏几何记忆）。
  * **切歌平滑淡入淡出与响度归一化**：新增可配置的 180ms 切歌淡出 / 320ms 柔和淡入（与音源解析并行并隔离旧音源事件），以及基于 Web Audio `DynamicsCompressorNode` 的零爆音响度归一化开关；修复缓冲期静音/音量竞态。
  * **云端同步安全加固与视觉精修**：镜像推送接入 SHA-256 `planHash` 预览复算防误删、歌单/专辑跨账号归属绑定与分页完整性守卫；均衡器预设迁至底栏快速切换，补齐底栏音量填充轨、设置页 `SwissSwitch` 与缓存用量微轨、本地歌单导航去重/休眠恢复及 ARIA 表单方向键隔离；测试覆盖扩充至 Rust 101 + 前端 94 项用例。

* **v0.2.4**
  * **本地优先曲库与显式云端同步**：新增本地歌单与本地专辑收藏（独立持久化至 `local_library.json`），所有新建、编辑、加减曲目与收藏删除操作均仅在本地即时生效；红心（「我喜欢的音乐」）保持直连云端。新增手动「云端同步」弹窗，支持差异预览后的全量镜像推送至网易云，以及从当前账号导入云端自建歌单与已收藏专辑。
  * **纯本地听歌历史与接口精简**：`RECENT` 频道改为纯本地存储（`listening_history.json`，按曲目去重置顶、保留最近 100 首），有效播放满 10 秒或短歌播完 ≥ 5 秒自动记录，解除登录限制并同步对接本地 MCP `get_recent_tracks`；彻底精简移除云端打卡（`startplay` / `scrobble`）与云端历史请求接口。
  * **曲库交互与模块化整理**：重构曲库页布局（标签切换移至分区标题栏，右上角精简为新建歌单与云端同步）；引入无业务耦合的 `shell/` 弹窗层（`ModalShell`、`overlayStack`）与 `infra/atomic_json.rs` 通用原子写入，并完善前后端回归测试（Rust 83 + 前端 87）。
