# 手动安装

## 0. 环境

**构建期**：

- `rustup` & `cargo`
- `x86_64-w64-mingw32-gcc`
- `libibus-1.0`
- `pkg-config`
- `7zip`
- `curl`

**运行期**：

- `wine`
- `ibus`

## 1. 获取源码与编译安装

```bash
git clone https://github.com/Aliorpse/wetype-linux.git
cd wetype-linux

cargo install-wetype

cargo build-backend --locked
cargo build --locked --release -p wetype-frontend-ibus

sudo ./scripts/install.sh
```

### 安装脚本选项

`scripts/install.sh` 仅负责安装已编译产物，支持以下环境变量或命令行参数：

| 参数 / 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `--prefix` / `PREFIX` | `/usr/local` | 安装前缀，二进制装至 `${PREFIX}/lib/wetype-linux`，引擎装至 `${PREFIX}/share/wetype-linux/engine` |
| `--destdir` / `DESTDIR` | 空 | 打包暂存根目录（设置后跳过 `ibus write-cache`） |
| `--ibus-component-dir` / `IBUS_COMPONENT_DIR` | `/usr/share/ibus/component` | IBus 组件 XML 安装路径（`ibus-daemon` 默认仅扫描 `/usr/share/ibus/component`） |

当 `DESTDIR` 为空时，`scripts/install.sh` 会自动刷新 IBus 组件缓存（root 下调用 `ibus write-cache --system`）。

---

## 2. 卸载

```bash
sudo ./scripts/uninstall.sh
```

卸载脚本只会删除系统目录中的程序、引擎与 IBus 组件 XML，**不会删除**你的个人配置与词库数据：

- `~/.config/wetype-linux`（配置文件）
- `~/.local/share/wetype-linux`（用户词库与独立 Wine prefix）
