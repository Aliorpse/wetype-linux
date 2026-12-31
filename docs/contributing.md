# 贡献指南

欢迎参与 `wetype-linux` 的开发、打包和文档改进。提交代码前请先阅读以下开发环境、调试流程与工程约定。

## 1. 开发环境准备

可见 [manual.md](installation/manual.md)

安装锁定的微信输入法引擎到 `bin/engine/`：

```bash
cargo install-wetype
```

> `cargo install-wetype` 会依据 `wetype.lock` 的 `engine_sha256` 校验并复用本机已有的同版本引擎（含 `bin/engine` 与系统目录）；如需强制重新下载可加 `--force`。

## 2. 常用命令

```bash
# 编译后端（Windows GNU）与 IBus 前端（Linux）
cargo build -p wetype-backend --target x86_64-pc-windows-gnu
cargo build -p wetype-frontend-ibus

# Release 构建（后端有快捷别名）
cargo build-backend
cargo build --release -p wetype-frontend-ibus

# 格式与 Lint 检查（提交前请确保双端零警告）
cargo fmt --check
cargo clippy -p wetype-common -p wetype-frontend-common -p wetype-frontend-ibus -p xtask --all-targets -- -D warnings
cargo clippy -p wetype-backend --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```

## 3. 测试

不加 `--ibus` 启动前端时会自动向 `ibus-daemon` 动态注册 `wetype` 组件并在后台拉起 Wine 后端，日志直出当前终端：

```bash
# 终端 1（建议隔离配置与词库目录）
WETYPE_LOG_LEVEL=debug \
WETYPE_CONFIG=./config.example.toml \
WETYPE_WORK_DIR=/tmp/wetype-test/data \
./target/debug/ibus-engine-wetype

# 终端 2
ibus engine wetype
```

## 4. 更新微信输入法引擎

执行以下命令拉取官网最新版微信输入法、提取引擎并在 Wine 下运行端到端初始化校验（通过后自动更新 `bin/engine/` 与 `wetype.lock`）：

```bash
cargo update-wetype
```

## 5. 工程与代码约定

- **保持完全离线**：不引入或暴露云候选、云同步、账号登录、AI 问答等在线能力；仓库内绝不提交任何微信输入法专有二进制或词库文件。
- **前端逻辑下沉至 `frontend/common`**：所有通用状态管理、配置解析、标点处理、后端生命周期管理均应放在 `src/frontend/common`，各框架前端（`ibus`、未来的 `fcitx5` 等）仅保留最薄的 FFI 胶水层。
- **纯 Rust、无元构建系统**：不引入 Meson / Makefile / CMake。若未来实现 `fcitx5` 等 C++ 框架前端且确需少量 C++ 胶水代码，应保持尽量简短并通过 `build.rs` 调用编译器完成构建。
- **配置仅使用 `config.toml`**：不做 GUI 配置窗口；新增配置项时请同步更新 `Default` 实现与 [config.example.toml](../config.example.toml) 中的中文注释，保证示例配置与默认值一致。
- **实用主义与简洁优先**：避免为了形式抽象引入冗余镜像类型或过度封装；`unsafe` 代码块必须附带简明准确的 `// SAFETY:` 说明。

## 6. 打包与发布

- 通用安装/卸载脚本位于 [scripts/install.sh](../scripts/install.sh) 与 [scripts/uninstall.sh](../scripts/uninstall.sh)，仅负责安装/移除已构建产物，通过 `DESTDIR`、`PREFIX`、`IBUS_COMPONENT_DIR` 供各发行版打包脚本复用。

## 7. 待实现方向参考

- 接入 `src/frontend/fcitx5` 前端（复用 `wetype-frontend-common`）。
- 在核心功能稳定后补充端到端与单元测试。
