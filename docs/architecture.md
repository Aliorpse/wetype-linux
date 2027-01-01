# 架构设计

`wetype-linux` 是一个面向 Linux x86-64 的微信输入法兼容层。

## 1. 整体架构：双进程隔离模型

微信输入法的 Windows 核心引擎（`libwxhld.dll`）是专有 x86-64 Windows DLL，无法直接链接进 Linux 原生输入法框架进程。因此系统拆分为两个通过本地 `AF_UNIX` 套接字通信的进程：

```mermaid
flowchart LR
    subgraph Frontend["Linux 原生前端进程 (ibus-engine-wetype / ...)"]
        direction TB
        FFI_FE["框架 FFI 适配层 (ibus / ...)"]
        Common["frontend/common (状态机 / 配置热重载 / 标点)"]
        Runtime["BackendRuntime (子进程监管 / IPC 客户端)"]
        FFI_FE --> Common --> Runtime
    end

    subgraph Backend["Wine 托管 Windows 后端进程 (wetype-backend.exe)"]
        direction TB
        IPC["单线程阻塞 IPC Server"]
        Disp["Dispatcher (多逻辑会话)"]
        Sess["Session / DictCatalog"]
        FFI_BE["C ABI FFI 封装"]
        DLL["libwxhld.dll (WeType 引擎)"]
        IPC --> Disp --> Sess --> FFI_BE --> DLL
    end

    Runtime <== "AF_UNIX (postcard framing)" ==> IPC
```

采用双进程隔离的主要考量：
- **生命周期解耦**：整个前端进程只维护一个常驻 Wine 后端实例，所有输入上下文共享同一份词库内存，避免多窗口重复启动 Wine。
- **故障可恢复**：即便 `libwxhld.dll` 在 Wine 下发生异常崩溃或卡死，前端可自动清理旧子进程、重新拉起后端并重建会话，不影响桌面或宿主应用。
- **框架无关**：协议层和前端状态机完全独立于 IBus / Fcitx5，后续接入新框架只需编写薄 FFI 适配层。

## 2. Workspace 模块划分

| Crate / 目录 | 目标平台 | 职责 |
| --- | --- | --- |
| `src/common` (`wetype-common`) | Linux + Windows | 双端共享协议类型（`Request`/`Response`/`SessionAction`/`SessionSnapshot`）、配置类型（`SessionConfig` 等）及 `FrameCodec` 长度前缀编解码 |
| `src/backend` (`wetype-backend`) | `x86_64-pc-windows-gnu` | 动态加载 `libwxhld.dll`、C ABI 封装、词库管理、会话状态管理与 `AF_UNIX` 服务端 |
| `src/frontend/common` (`wetype-frontend-common`) | `x86_64-unknown-linux-gnu` | 跨框架公共核心：`InputController` 状态机、`BackendRuntime` 进程监管与 IPC 客户端、`config.toml` 热重载、路径解析、中英文标点状态机 |
| `src/frontend/ibus` (`wetype-frontend-ibus`) | `x86_64-unknown-linux-gnu` | 极薄的 IBus 前端：纯 Rust 直接 `extern "C"` 绑定 `libibus-1.0`，仅负责事件转换与 UI 渲染 |
| `src/frontend/fcitx5` | 预留 | 占位目录（`.gitkeep`），未来同样作为 `frontend/common` 的薄适配层实现 |
| `xtask` | Linux | 工作区与引擎维护 CLI：`cargo xtask lint` / `test`（统一调度双端检查与测试）、`install-wetype`（安装与 SHA256 复用）、`update-wetype`（拉取新版并做 Wine 启动验证） |

## 3. IPC 协议与进程生命周期

### 3.1 帧格式与握手

- 编码定义于 `src/common/src/framing.rs` 与 `src/common/src/protocol.rs`：
  - 线格式为 `[4-byte big-endian u32 length][postcard payload]`，单帧上限 `MAX_FRAME_LEN`（64 KiB）。
  - 同步请求-响应模型，每条 `ClientMessage` 携带递增 `request_id`，服务端在 `ServerMessage` 中原样回显，防止帧错位。
- 建立连接后前端立即发送 `Request::Ping`（3 秒握手超时），校验 `PROTOCOL_VERSION` 一致后再切回正常读写超时（通过 `FrameCodec::stream()` 直接调整底层 `UnixStream` 超时，避免多余 fd 复制）。

### 3.2 单连接多会话

- 后端服务端（`src/backend/src/server/`）使用 `std::os::windows::net::UnixListener` 单线程阻塞服务单个前端连接，内部由 `Dispatcher` 管理多个逻辑会话（上限 `MAX_SESSIONS = 64`）。
- 客户端连接断开时，后端自动销毁全部逻辑会话并等待重连；收到 `Request::Shutdown` 时跳出主循环并优雅退出。

### 3.3 后端拉起、预热与退出保障

前端由 `BackendRuntime`（`src/frontend/common/src/client.rs`）统一托管后端生命周期：

1. **外部附着优先**：启动时若目标 `socket_path` 已有存活后端（如前后端分离调试），直接握手附着，不再重复拉起 Wine。
2. **异步预热与关闭竞态防护**：IBus 前端注册 D-Bus 组件后在后台 `backend-warmup` 线程异步预热 Wine，避免阻塞 `ibus-daemon`。`BackendRuntime` 通过 `shutting_down: AtomicBool` 协调退出，确保 `shutdown()` 不会被最长 20 秒的启动轮询阻塞，也不会在退出瞬间遗留孤儿进程。
3. **孤儿 / 僵尸清理**：
   - 前端启动 Wine 时设置 `WETYPE_EXIT_ON_STDIN_EOF=1` 并持有子进程 `stdin` 管道。前端崩溃或被强杀时，后端的 `stdin-watch` 线程会立即读到 EOF，通过自连接 `AF_UNIX` 套接字唤醒阻塞中的 `accept()` 并优雅退出。
   - 若 IPC 断开而旧后端进程仍卡死存活，重连前会先执行 `stop_child()` 终止并回收旧进程，防止多个 Wine 进程同时读写 `work_dir` 里的用户词库。
4. **Wine 环境细节**：
   - Wine 的 `DeleteFileW` 无法删除 Linux `S_IFSOCK` inode，因此每次拉起后端前由 Linux 侧前端先清理残留的 socket 文件。
   - 固定使用独立 `WINEPREFIX`、`WINEARCH=win64`、`WINEDLLOVERRIDES="mscoree,mshtml="`（屏蔽首次初始化时的 Mono/Gecko 交互弹窗）、`WINEDEBUG=-all`、`EGL_LOG_LEVEL=fatal`。

## 4. 后端引擎封装（`src/backend`）

### 4.1 离线化策略

为保证离线可用与代码简洁，后端刻意裁剪了云端与非核心路径：
- 不暴露云候选、云同步、账号登录、`ask_ai`、V 模式等能力；
- `_wxime_session_config` 中的云/网络保留区域与 `ask_ai` 位固定置零；
- 保留离线可用的全拼、双拼、五笔、智能纠错、模糊音、简繁切换、禁用用户词库、日期英文别名、本地表情与颜文字。

> 项目仅通过符号导出调用 `libwxhld.dll`，这使得本项目可以频繁跟进微信输入法引擎版本来更新词库，而无需在线功能。

### 4.2 C ABI 安全边界

- **动态加载与防死锁（`ffi/mod.rs`）**：通过 `libloading` 以 `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` 加载 `libwxhld.dll`。`Library` 句柄包装在 `ManuallyDrop` 中，避免 `FreeLibrary` 触发 Windows loader lock 死锁；引擎清理完全依赖 `WetypeEngine::drop` 中调用 `wxime_finalize`（Rust 借用检查保证此时所有 `SessionHandle<'e>` 均已析构）。
- **`bool` 返回值解码**：MSVC C++ `bool` 仅保证 `AL` 有效，所有返回 `bool` 的 FFI 函数指针统一声明为 `u8` 并以 `!= 0` 转换。
- **结构体布局校验**：所有 `#[repr(C)]` 结构体（`RawInitConfig`、`RawSessionConfig`、`RawDictConfig`、`RawCandidate` 等）均通过编译期 `const _: () = { assert!(size_of/offset_of...) };` 断言锁死布局，并在启动时调用 `wxime_size_check` 与 DLL 运行期交叉验证。
- **同步回调锁不变量（`session.rs`）**：`wxime_process_input` / `wxime_select_candidate` / `wxime_drop_last` 会在当前线程同步触发监听器回调。`Session` 严格遵守“调用 `SessionHandle` 期间绝不持有 `state` 互斥锁”的约定，杜绝自死锁。
- **五笔词库动态切换（`setup.rs`）**：`BuildIn/index.json` 中 86 / 98 / 新世纪三份五笔词库共用同一个 `type`（`WUBI_DICT_TYPE`），同时传入会相互覆盖。`DictCatalog` 将三份五笔词库与公共词库分离，仅在会话切换五笔方案时重新执行 `wxime_config_dict` 并重注册 cell dicts，无需重启后端进程。

## 5. 前端抽象与 IBus 实现

### 5.1 公共前端层（`src/frontend/common`）

设计目标是让具体框架前端只剩下几十到几百行纯 FFI 映射代码：

- **统一配置模型（`config.rs`）**：直接复用 `wetype-common` 的配置结构体（无冗余镜像类型），通过扁平化的 TOML 组织用户配置（切换 `input_method` 时不会丢失已配好的模糊音或双拼方案）。`ConfigStore` 采用 1 秒节流的 `(mtime, len)` 指纹检测热重载，版本号未变时 `config_if_newer()` 返回 `None`，按键热路径零克隆。
- **框架无关控制器（`controller.rs`）**：
  - 将框架事件归一化为 `KeyEvent` 与生命周期调用（`focus_in`、`focus_out`、`reset`、`page_up`、`page_down`、`select_candidate_in_page` 等）。
  - 每次操作返回声明式差分更新 `UiUpdate`（`commits`、`preedit`、`panel_preedit`、`candidates`、`status`），其中面板状态使用 `PanelUpdate<T> { Unchanged, Hide, Show(T) }` 表达。
  - **三种预编辑位置（`PreeditMode`）**：
    - `inline`：原输入框显示编码，面板预编辑隐藏；
    - `panel`：原输入框隐藏，输入法面板（auxiliary bar）显示编码；
    - `both`：输入法面板显示编码，原输入框显示 `已选前缀 + 当前高亮候选词`（无候选时回退编码；翻页或移动高亮时同步更新）。
  - **交互细节**：上下方向键直接翻页（配合数字键选词）；`Shift`/`Ctrl` 单击切换中英文支持左右键区分；中文标点状态机支持配对引号与小数点上下文识别（跨窗口 `focus_out` 自动重置引号配对状态）；`Ctrl+.` 仅在中文模式且未按 Shift 时生效；失焦固定清空组合态（与 IBus `IBUS_ENGINE_PREEDIT_CLEAR` 保持一致，避免 Wayland/GTK 客户端异步失焦丢字或重复上屏）。

### 5.2 IBus 前端（`src/frontend/ibus`）

- **纯 Rust 零外部构建器**：`build.rs` 调用 `pkg-config --libs ibus-1.0` 链接系统库；`ffi.rs` 用最小 opaque ZST 类型声明所需 `libibus-1.0` / `gobject-2.0` / `glib-2.0` 函数，并以 `OwnedGObject<T>` 封装引用计数。
- **两种运行模式**：
  - `--ibus`：由 `ibus-daemon` 拉起，以 `ALLOW_REPLACEMENT | REPLACE_EXISTING` 申请 D-Bus 总线名（方便本地开发热接管）。
  - 无参数（Standalone）：主动向 `ibus-daemon` 动态注册组件，适合免安装调试。
- **渲染细节**：原输入框预编辑仅给未选编码段加单下划线；面板预编辑通过 `ibus_engine_update_auxiliary_text` 渲染，因该 API 无原生光标参数，仅在光标移入编码中间时插入 `|` 提示位置。

## 6. 运行期目录与路径解析

由 `WetypePaths::resolve()`（`src/frontend/common/src/paths.rs`）按以下优先级解析，均支持环境变量覆盖：

| 用途 | 解析优先级（高 → 低） |
| --- | --- |
| 配置文件 | `$WETYPE_CONFIG` → `$XDG_CONFIG_HOME/wetype-linux/config.toml`（默认 `~/.config/wetype-linux/config.toml`） |
| 用户词库 (`work_dir`) | `$WETYPE_WORK_DIR` → `$XDG_DATA_HOME/wetype-linux/data` |
| Wine prefix | `$WETYPE_WINEPREFIX` → `$XDG_DATA_HOME/wetype-linux/wine` |
| IPC Socket | `$WETYPE_SOCKET` → `$XDG_RUNTIME_DIR/wetype-linux/wetype.sock` → `/tmp/wetype-linux-<uid>/wetype.sock` |
| 微信引擎目录 | `$WETYPE_ENGINE_DIR` → 开发目录（`<exe_dir>/engine` → `<repo>/bin/engine`）→ `$XDG_DATA_HOME/wetype-linux/engine` → `<prefix>/share/wetype-linux/engine` → `/usr/share/wetype-linux/engine` → `/usr/lib/wetype-linux/engine` → `<cwd>/bin/engine` |
| 后端可执行文件 | `$WETYPE_BACKEND_EXE` → `<exe_dir>/wetype-backend.exe` → 开发目录（`target/x86_64-pc-windows-gnu/<同profile>/wetype-backend.exe`）→ `$XDG_DATA_HOME/wetype-linux/wetype-backend.exe` → `/usr/lib/wetype-linux/wetype-backend.exe` → `/usr/libexec/wetype-linux/wetype-backend.exe` → `<cwd>/target/x86_64-pc-windows-gnu/...` |
| Wine 命令 | `$WETYPE_WINE` → `wine` |

后端接收的 `WETYPE_ENGINE_DIR`、`WETYPE_WORK_DIR`、`WETYPE_SOCKET` 均由 `linux_path_to_wine()` 规范化为 Wine 的 `Z:\...` 路径。
