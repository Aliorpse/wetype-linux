# wetype-linux

轻量 Linux x86-64 微信输入法兼容层，其 Windows 引擎通过 Wine 加载。

## 功能

- [x] **多输入方案**：全拼、双拼、五笔
- [x] **拼音增强**：智能纠错、模糊音、简繁切换、本地表情
- [x] **本地词库学习**：自动持久化用户词库
- [x] **配置热重载**：修改配置文件后自动生效
- [x] **IBus 前端**：基本功能实现完成
- [ ] **Fcitx5 前端**：待实现
- [ ] ~~**云端功能**~~：不计划支持
- [ ] ~~**V 模式**~~：不计划支持
- [ ] ~~**GUI 配置界面**~~：不计划支持

## 安装

见 [docs/installation/main.md](docs/installation/main.md)

## 实现细节

见 [docs/architecture.md](docs/architecture.md)

## 贡献

见 [docs/contributing.md](docs/contributing.md)

## 免责声明

本项目与腾讯公司无关。微信输入法是腾讯的专有软件及商标，本项目不包含、不分发微信输入法的任何二进制文件或受版权保护的资源。

在 Wine 环境下运行专有 Windows 输入法可能存在崩溃及兼容性风险。此外，本项目可能涉及微信输入法官方服务的遥测数据。您使用本项目的风险完全由您自行承担。
