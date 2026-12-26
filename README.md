# Aria01

> 极简、克制的桌面端网易云音乐播放器 — **Obsidian Darkroom × Swiss Editorial Gallery**。
>
> 基于 **Tauri V2 + Rust + React 19 + TypeScript + Tailwind CSS v4** 构建，零侧边栏干扰，专注聆听体验、排版质感与本地原生性能。

[![Version](https://img.shields.io/badge/version-v0.5.2-ff3b1f?style=flat-square)](https://github.com/KrayZerld/Aria01/tree/v0.5.2)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8D8?style=flat-square)](https://v2.tauri.app/)
[![License](https://img.shields.io/badge/license-GPL--3.0-3f3f46?style=flat-square)](./LICENSE)

---

## 核心特性

### 1. 瑞士暗房美学与沉浸播放体验

* **零侧边栏画廊布局**：顶部 48px 刊头导航（`01 DAILY` / `02 FM` / `03 LIBRARY` / `04 RECENT`）+ 100% 全宽阅读画布 + 底部 68px 精密控制栏，支持 WebView 原生无损缩放（`100%` / `110%` / `120%`）适配 4K 与高分屏。
* **暗房沉浸播放页与双轨示波器**：封面主色微光氛围（≤10% 低透明度）、光学景深滚动歌词与纯封面双视图切换；内置 4K DPR 自适应 **Swiss Dual-Trace Oscilloscope** 实时波形带（支持自动增益控制、瞬态红光峰值辉光，暂停/静音/隐藏窗口自动停帧 0% 空闲 CPU）。
* **定制暗房交互体系**：采用统一壳层 `SwissSelect`（Portal + 视口自动避障 + `overlayStack` 焦点栈）替代 Windows WebView2 原生 `<select>`，配合零包裹全局 `TooltipLayer`、瑞士极简页面骨架屏（含私人 FM / 歌单 / 账号卡片骨架）与高频时间轴/浮层状态解耦。

### 2. 纯 Rust 原生音频引擎与本地 LRU 缓存

* **原生解码、无锁实时输出与真·Gapless 无缝播放**：彻底告别 WebView2 `<audio>` 与 Web Audio，基于 **`symphonia` + `cpal` + `ringbuf` + `rubato`** 构建纯 Rust 音频管线，支持 MP3 / FLAC / M4A (AAC) / OGG / WAV 全格式无损与 Hi-Res 解码、持久输出会话 + 双 PCM 环 0ms 无缝衔接播放（支持跨采样率重采样不重建硬件流）、应用内输出设备选择与无损热切换（含设置页实时信号路径显示与拔出自动回退）。
* **本地磁盘 LRU 缓存与渐进流读取**：音频与封面分命名空间独立管理（音频上限 64 MB–16 GB、封面上限 32 MB–2 GB），支持 `ProgressiveMediaSource` 短租约边下边播、三级下载优先级保护（播放不被预加载淘汰）、版本化缓存提交、损坏缓存自愈与单实例 1 MiB 有界 Range 远距离 Seek；`aria://` 协议精简为仅代理封面。
* **纯 Rust 零分配实时 DSP 与波形探针**：内置 4 段立体声 Biquad EQ（原声 Flat / 人声清晰 Vocal / 低频增强 Bass / 深夜柔声 Late Night，18ms 交叉淡变零爆音切换）、立体声链接动态压缩响度归一化（-18 dB / 3.2:1 / 1.26x 增益补偿）、线性 PCM 增益斜坡切歌淡入淡出，以及按需启停的无锁 128 点示波器波形探针（暗房页关闭/窗口隐藏/暂停时自动停采）。

### 3. 云端网易云曲库与确定性队列引擎

* **官方无痕网页登录与纯云端曲库**：独立无痕 `music.163.com` 登录窗口（自适应混合 DPI 多屏居中，规避第三方扫码风控）与手动 Cookie 导入双通道；完整支持每日推荐、私人 FM（自动补货、历史裁剪与“不喜欢”）、红心喜欢、云端歌单与已收藏专辑拉取浏览、纯本地最近播放记录（按曲目去重置顶、保留最近 100 首且免登录查看）、单曲/歌手/歌单/专辑分页聚合搜索及歌手主页。
* **确定性队列引擎**：支持「下一首播放」「加入队列」、拖拽重排与大队列虚拟滚动；随机模式采用确定性 Fisher-Yates `ShuffleDeck`，单轮不重复且支持精确上一曲回溯与一致的紧邻插队语义。

### 4. 桌面原生集成、SMTC 与真·零 WebView 后台听歌

* **播放态休眠释放内存与后端睡眠定时**：开启最小化至托盘后，隐藏窗口超过 15 秒无论暂停还是**正在播放**均可自动销毁主 WebView2 释放内存，仅留轻量纯 Rust 进程继续后台播歌（支持后台 Gapless 连播、单曲循环 / 随机 / FM 自动补货）、执行精准后端睡眠定时（预设倒计时 3 秒温和淡出暂停 / 播完当前曲目后暂停）与记录听歌历史；点击托盘图标重开窗口时无缝热接管播放进度、定时状态与歌词，音乐全程零中断。
* **原生系统媒体控制（SMTC）与自适应托盘**：基于 `souvlaki` 与进程级独立隐藏 Win32 窗口接入 Windows SMTC，系统音量浮层与锁屏实时展示封面/歌名/歌手/专辑/进度，休眠态下实体多媒体键与托盘右键直接后台切歌/暂停而不唤醒 WebView；同时接入单实例保护、多屏混合 DPI 几何记忆与任务栏亮/暗色自适应托盘图标。

---

## 技术栈

| 层级 | 组件 / 工具 | 核心用途 |
| :--- | :--- | :--- |
| **桌面框架** | **Tauri V2** | 基于系统原生 WebView 的轻量级桌面框架，负责前后端 IPC 通信、异步自定义协议 `aria://`、系统托盘、单实例插件与最小权限安全隔离。 |
| **后端核心** | **Rust** | 高性能、内存安全的系统级后端，承担网易云接口加解密、流媒体代理、本地 LRU 缓存与空闲休眠控制。 |
| | **`symphonia` / `cpal` / `ringbuf` / `rubato` / `souvlaki`** | 纯 Rust 多格式解码、无锁实时音频输出、高质量重采样、4 段 Biquad EQ / 动态压缩 DSP、无锁波形探针与 Windows 原生 SMTC 系统媒体控制。 |
| | **`tokio` / `tokio-util` / `reqwest` (`rustls`)** | 异步运行时、两级可取消令牌与全直连/可切换系统代理的 HTTP 客户端池，驱动渐进缓存与 Range 窗口拉取。 |
| | **`keyring`** | 接入 Windows 凭据管理器 / macOS Keychain / Linux Secret Service，安全存取账号 Cookie。 |
| | **`thiserror` / `tracing`** | 结构化可序列化 IPC 错误码封装与分级诊断日志输出。 |
| **前端界面** | **React 19** | 组件化前端 UI 框架，负责构建响应式暗房画廊视图与动画浮层。 |
| | **TypeScript 5** | 强类型静态检查，保障前后端 IPC 参数、领域模型与状态机类型一致。 |
| | **Tailwind CSS 4** | 基于 `@tailwindcss/vite` 与 CSS `@theme` 的原子化暗房设计 Token，统一排版、微圆角与 1px 细线美学。 |
| | **Zustand 5** | 细粒度状态管理，将播放控制、高频时间轴、浮层开关、导航历史与账号设置彻底解耦。 |
| | **Canvas 2D / `fast-average-color` / Lucide** | 4K 双轨示波器实时绘制（消费 Rust 无锁波形探针）、封面主色提取与极简线性图标。 |
| **构建与测试** | **Vite 6** | 毫秒级开发热更新与生产前端资源打包。 |
| | **pnpm** | 高效前端包管理与脚本调度。 |
| | **Vitest 4** | 前端状态机、私人 FM、听歌历史追踪、导航恢复、音频引擎、虚拟列表与 IPC 契约单元测试。 |
| | **`cargo test` / `cargo clippy` / `cargo fmt`** | Rust 后端单元测试、零警告严格静态检查与格式校验。 |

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
│   ├── components/                       # 核心交互组件（Masthead / ConsoleBar / HeroPlayerOverlay / QueueDrawer / TrackTable / CustomSelect / SwissOscilloscope / LoginModal / PageSkeletons）
│   ├── pages/                            # 频道与详情页（Daily / FM / Library / CollectionDetail / Artist / Search / Settings / About）
│   ├── services/                         # 强类型 Tauri IPC（tauriApi.ts）与原生音频桥接（audioEngine.ts）
│   ├── stores/                           # Zustand 状态分片（usePlayerStore / usePlaybackProgressStore / useLocalHistoryStore / useOverlayStore / useAuthStore / useNavStore / useSettingsStore / player/*）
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
        ├── shell/                        # 桌面壳层模块（app_identity / taskbar_theme / window_geometry）
        ├── commands/                     # 异步 Tauri IPC 命令入口（云端拉取、播放缓存与本地听歌历史）
        ├── domain/                       # 本地领域模型与持久化（listening_history）
        ├── error.rs                      # 结构化 AppError 与 ErrorCode 映射
        ├── infra/                        # 基础设施层
        │   ├── atomic_json.rs            # 通用原子 JSON 落盘工具（tmp + sync_all + rename）
        │   ├── auth_store.rs             # 系统原生密钥链凭证读写
        │   ├── cache/                    # 分命名空间 LRU 磁盘缓存与并发单飞追踪
        │   ├── hibernate.rs              # 空闲休眠销毁与原子静默唤醒控制器
        │   ├── login_window.rs           # 无痕官方网页登录窗口与混合 DPI 定位
        │   ├── protocol/                 # aria:// 封面代理、Range 解析与 SSRF 校验
        │   ├── sleep_timer.rs            # 后端独立睡眠定时器（休眠态精准触发）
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

1. 在 [Releases](https://github.com/KrayZerld/Aria01/releases) 查找 `Aria01-v0.5.2-windows-x64-portable.zip`。如该版本仅提供[源码标签](https://github.com/KrayZerld/Aria01/tree/v0.5.2)，可按下方「本地开发与构建」步骤生成可执行文件。
2. 解压后双击 `Aria01.exe` 即可运行。程序无需安装，播放设置和缓存仍会写入当前用户的数据目录。
3. 运行环境为 Windows 10 / 11（x64），需安装 Microsoft Edge WebView2 Runtime。

> 可通过同批次发布的 `SHA256SUMS.txt` 校验压缩包完整性：
>
> ```powershell
> Get-FileHash .\Aria01-v0.5.2-windows-x64-portable.zip -Algorithm SHA256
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

* [Node.js](https://nodejs.org/) >= 20（推荐 22 LTS / 24 LTS） & [pnpm](https://pnpm.io/) >= 9
* [Rust](https://www.rust-lang.org/)（stable toolchain >= 1.85）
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
* 不提供任何版权破解、VIP 绕过、第三方灰歌解锁或本地下载导出功能。

---

## 安全与隐私说明

* **原生系统密钥链存储**：账号 Cookie 仅通过系统原生密钥链（Windows 凭据管理器 / macOS Keychain / Linux Secret Service）保存，**绝不以明文或伪加密文件落盘**；密钥链不可用时仅保留当前会话内存态并向用户发出提示。
* **最小权限与协议隔离**：`capabilities/default.json` 仅授予 `main` 窗口最小白名单权限（事件监听与基础窗口控制），独立无痕登录窗（`netease-login`）不具备任何 Tauri IPC 能力；`tauri.conf.json` 强制执行严格 CSP（`script-src 'self'`）；`aria://` 封面代理限定网易云 CDN 白名单，音频代理禁止凭据、原始 IP、内网域名与非标端口并校验重定向目标及 256 MiB 单文件上限。
* **全本地直连与零遥测**：所有请求直接由本机 Rust 客户端与网易云官方接口通信，不经过任何第三方中转服务器，不收集任何遥测数据。

---

## 免责声明

* 本项目仅供个人学习交流与桌面端技术实践（Tauri V2 + Rust），**不提供任何版权破解、VIP 绕过或音源盗链功能**。
* 所有音乐数据、歌词与音频流均直接来自网易云音乐官方接口，曲目播放权限完全遵循您本人账号的官方权益；版权受限或未授权曲目将保持不可播状态或按官方规则仅返回试听片段。
* 请尊重音乐版权与创作者劳动成果，支持正版音乐服务。

---

## 版本演进

* **v0.5.2**
  * **自建歌单曲目顺序反转**：拉取当前登录用户自建歌单（排除「我喜欢的音乐」及他人歌单）时自动反转曲目顺序，曲库快捷播放与详情页保持一致；同时修正超长歌单（>2000 首）先截断再反转的边界语义、红心歌单识别兜底与部分加载提示。
  * **全量代码审阅稳定性与安全加固**：补充 `core:app:allow-version` 主窗口权限修复运行时版本读取；修复 Gapless 切歌快照覆盖队列重排、红心刷新竞态、封面缓存清理与写入竞态及媒体控制监听重试；新增缓存索引文件名哈希白名单校验并消除原生音频生产路径残留 `.unwrap()` / `.expect()`。
  * **开源协议迭代**：项目开源协议由 Apache-2.0 迭代为 GNU GPL-3.0。

* **v0.5.1**
  * **Nordic Matte Ink 暗房设计语言对齐**：整体暗房调色板升级为暖雾哑光炭黑（`#0c0c0b` 画布 / `#121210` 工具面 / `#f0efea` 暖米白墨水）+ 朱红柔色文本选区；顶栏 `Masthead` 与主画布无框同底色融合并启用信号色激活指示线；同步升级 `SettingsPage` 为无框 12 列双栏印刷网格、统一 `PageHeader` 与无框未登录引导。
  * **壳层组件与工具收口**：引入 Portal 化 `SwissSelect` 替换旧 `CustomSelect`，并将 `uiScale`、`useAnimatedPresence`、`virtualWindow` 与暗房动效/滚动条统一收口至 `src/shell/`。
  * **手动版本更新校验**：新增 Rust 端 `check_app_update` / `open_release_url` 命令（严格 SemVer 比较、256 KB 响应上限与官方 GitHub Releases 白名单校验），在设置页提供一键手动检查更新与跳转下载入口。

* **v0.5.0**
  * **真·Gapless 无缝播放（持久输出会话 + 双 PCM 环）**：重构原生音频引擎为持久输出会话与双 PCM 环（Ring A/B）架构，支持在同一次输出回调内零锁、零分配 0 sample 间隙跨曲接力（兼容 44.1 / 48 / 96 kHz 跨采样率衔接与单曲循环），并由 Rust 统一提交跨曲快照、SMTC/托盘与听歌历史，保障前台、休眠后台与唤醒接管一致；设置页新增「无缝衔接播放（Gapless）」默认开启开关。
  * **音频输出设备选择与设置页信号路径**：基于 `cpal` 原生 `DeviceId` 新增应用内输出设备枚举、无损消费帧热切换、WASAPI 默认设备变更监听与拔出自动回退（保留用户偏好），并在设置页音频区提供极简单行等宽信号路径显示（格式 / 采样率 / 实际输出设备）。
  * **后端睡眠定时器（休眠态可用）**：新增独立于 WebView2 的 Rust 睡眠定时器（15 / 30 / 45 / 60 / 90 分钟倒计时 + 播完当前曲目后暂停），支持 3 秒可撤销温和淡出暂停与自然结束截获 `PauseAtEnd`，并在底部控制栏新增暗房定时浮层与唤醒状态同步。
