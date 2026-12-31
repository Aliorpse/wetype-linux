# 安装

## Arch Linux (AUR)

可以通过 AUR 安装：

```bash
yay -S wetype-linux-ibus-git
```

安装完成后，复制示例配置到用户目录（可选，未创建时使用内置默认配置）：

```bash
install -Dm644 /usr/share/wetype-linux/config.example.toml ~/.config/wetype-linux/config.toml
```

## 其他发行版

请参阅 [manual.md](manual.md)。

欢迎提交补充各发行版的打包与安装方式。

## 启用输入法

1. 在桌面环境的输入源设置中添加 **汉语（中国）→ WeType**。
2. 首次安装后可能需要**注销并重新登录**，以便 `ibus-daemon` 加载新注册的组件。
3. 编辑 `~/.config/wetype-linux/config.toml` 可随时调整方案、翻页键、预编辑位置等选项，修改后会自动热重载。
