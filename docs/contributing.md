# 贡献指南

欢迎参与 `wetype-linux` 的开发。开始写代码前请先阅读以下内容。

## 1. 环境准备

依赖可参考 [manual.md](installation/manual.md)

请先安装微信输入法引擎到 `bin/engine/`：

```bash
cargo xtask install-wetype
```

> `cargo xtask install-wetype` 会依据 `wetype.lock` 的哈希校验并复用本机已有的同版本引擎；如需强制重新下载可加 `--force`。

## 2. 常用命令

```bash
# 编译，可加 `--release`
cargo build-backend
cargo build-ibus

# Clippy & 测试
cargo xtask lint
cargo xtask test

# 下载 & 更新微信输入法引擎
cargo xtask install-wetype
cargo xtask update-wetype
```

> 当前微信输入法引擎版本信息可见 [wetype.lock](../wetype.lock)。

## 3. 手动测试

不加 `--ibus` 启动前端时会自动向 `ibus-daemon` 动态注册 `wetype` 组件并在后台拉起 Wine 后端，日志直出当前终端：

```bash
# 终端 1
WETYPE_LOG_LEVEL=debug \
WETYPE_CONFIG=./config.example.toml \
WETYPE_WORK_DIR=/tmp/wetype-test/data \
./target/debug/ibus-engine-wetype

# 终端 2
ibus engine wetype
```

## 4. 工程约定

- **前端逻辑置于 `frontend/common`**：所有通用状态管理、配置解析、标点处理、后端生命周期管理均应放在 `src/frontend/common`，各框架前端仅保留最薄的 FFI 胶水层。
- **纯 Rust、无元构建系统**：不引入元构建系统。若未来实现其他语言框架前端且确需胶水代码，应保持尽量简短并通过 `build.rs` 调用编译器完成构建。
- **实用主义与简洁优先**：避免为了形式抽象引入冗余镜像类型或过度封装；`unsafe` 代码块必须附带简明准确的 `// SAFETY:` 说明。

## 6. 打包与发布

- 通用安装/卸载脚本位于 [scripts/install.sh](../scripts/install.sh) 与 [scripts/uninstall.sh](../scripts/uninstall.sh)，仅负责安装/移除已构建产物，通过 `DESTDIR`、`PREFIX`、`IBUS_COMPONENT_DIR` 供各发行版打包脚本复用。

## 7. 提交标准

- 请使用 [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/#summary) 格式写 PR 标题。
- PR 所包含的修改应当尽可能独立。不要将多个无关更改放进一个 PR。
