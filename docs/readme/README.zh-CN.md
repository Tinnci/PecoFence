<p align="center">
  <img src="../assets/hero-zh-CN.png" alt="PecoFence — 把桌面还给壁纸，把文件放在手边。实际演示桌面上的三个玻璃栅栏。" width="1280">
</p>

https://github.com/user-attachments/assets/6320cf28-a791-4720-9659-b4575df021a0

<p align="center">
  <strong>免费、开源的 Windows 11 桌面整理工具，Stardock Fences 的另一种选择。</strong><br>
  用玻璃栅栏收好文件，按一下快捷键，就能在任何应用前取用。
</p>

<p align="center">
  <a href="#开始使用"><strong>下载使用 →</strong></a>
  &nbsp;·&nbsp; <a href="#看看它怎么用">看看实际操作</a>
  &nbsp;·&nbsp; <a href="../README.md">项目文档</a>
</p>

<p align="center">
  <a href="../../README.md">English</a>
  &nbsp;·&nbsp; <strong>简体中文</strong>
  &nbsp;·&nbsp; <a href="README.zh-TW.md">繁體中文</a>
  &nbsp;·&nbsp; <a href="README.ja.md">日本語</a>
  &nbsp;·&nbsp; <a href="README.ko.md">한국어</a>
  &nbsp;·&nbsp; <a href="README.de.md">Deutsch</a>
  &nbsp;·&nbsp; <a href="README.fr.md">Français</a>
  &nbsp;·&nbsp; <a href="README.es.md">Español</a>
  &nbsp;·&nbsp; <a href="README.pt-BR.md">Português (Brasil)</a>
  &nbsp;·&nbsp; <a href="README.ru.md">Русский</a>
</p>

---

## 给每件事，留一个位置

正在做的项目、刚存下的截图、准备晚点看的资料——各自放进一个栅栏，
按你的习惯摆好。桌面上的东西依然顺手，也终于有了秩序。

| **按项目收好** | **把文件夹放在手边** | **随时让出空间** |
| :--- | :--- | :--- |
| 给工作、设计或常用资料各建一个栅栏，拖动、缩放、吸附对齐。 | 把真实文件夹变成桌面上的窗口；可以进入子文件夹，内容变化自动同步。 | 双击桌面空白处隐藏全部栅栏，再次双击恢复。需要文件时叫回来，想看壁纸时收起来。 |

## 看看它怎么用

### 一个窗口，几种工作状态

把相关栅栏合成标签页，点一下就能从 Work 切到 Art。
需要同时看两组文件时，把标签拖出来，就变回两个独立栅栏。

![在 Work 与 Art 标签之间切换，再拖出标签，拆成独立栅栏。](../assets/tabs.gif)

### 文件就在当前应用前面

按 **Ctrl + Alt + 空格**，所有栅栏浮现在当前应用上方。
取用需要的文件后，按 **Esc** 回去接着工作。

![用快捷键让栅栏浮现在应用上方，再按 Esc 返回应用。](../assets/peek.gif)

<sub>以上为 PecoFence 的实际操作录制，使用演示文件和 Fluent 主题。动图会自动循环。</sub>

## 日常好用，藏在这些细节里

| 体验 | 能做什么 |
| :--- | :--- |
| **少一点手动整理** | 按类型、扩展名、名称、通配符、快捷方式目标、时间和大小设置规则，新文件自动找到位置。 |
| **配得上你的壁纸** | Fluent 与 Liquid Glass 两种风格，支持深浅色、单独色调、不透明度和图标着色。 |
| **熟悉的文件操作** | 资源管理器右键菜单、拖放、复制粘贴、多选、缩略图，以及图标／列表／详细信息视图。 |
| **用时展开，闲时收好** | 把栅栏卷成标题条，鼠标悬停即可展开；也可以锁定已经摆好的位置。 |
| **喜欢的布局，留得住** | 保存布局快照、每日自动备份、导入导出配置、交换两个显示器上的栅栏。 |
| **原生设置界面** | 设置现由 Reactor 承载的原生 WinUI 3 控件提供，包含五个任务页和十三种规则条件表单。headless 测试和包含关闭/重开的合成 WinUI 测试已通过；这不代表功能对等或产品验收完成。选定发行方案自包含 Windows App SDK Runtime 2.5.1，用户无需单独安装，并排除 WebView2（最终包待核验）；运行时会增加部署和资源成本，不声称体积或启动时间有所改善。 |

自动整理只改变文件所属的栅栏，保留文件原来的位置。
你主动发起的移动、重命名和删除，则像资源管理器一样操作真实文件。

[查看完整功能清单 →](../FEATURES.md)

## 用你熟悉的语言

**简体中文 · 繁體中文 · English · 日本語 · 한국어**  
**Deutsch · Français · Español · Português (Brasil) · Русский**

界面支持的十种语言均已内置，离线可用；文件名和自定义名称保持不变。原生 Settings 的语言选择和本地化表单已实现；视觉、无障碍以及完整语言/DPI 验收仍待完成。

## 开始使用

这是在 [Tinnci/PecoFence](https://github.com/Tinnci/PecoFence) 独立维护的版本。
本版本尚未配置 Microsoft Store 和 winget 分发渠道，也尚未发布任何 Release。
请在本仓库的 [Releases](https://github.com/Tinnci/PecoFence/releases) 或
[CI 构建产物](https://github.com/Tinnci/PecoFence/actions)中查看是否有可用构建，或按下方说明从源码构建。

1. 有可用的便携构建时，从本仓库的 Releases 或 CI 构建产物下载 `pecofence-<版本>-x64.zip`。
2. **完整解压**到一个文件夹，运行 `pecofence.exe`。
3. 开始整理。需要设置或退出时，右键系统托盘里的 PecoFence 图标。

**Windows 11 x64 · 便携版 · 无需账号 · Apache 2.0 开源**

首次运行会按所选语言创建“程序”“文件夹”“文件与文档”和“桌面”四个栅栏。
退出程序时，Windows 桌面图标会恢复显示。

<details>
<summary><strong>系统要求、配置位置与使用说明</strong></summary>

- 面向 Windows 11 22H2 及以上版本，目前主要在 25H2 上完成原生验证；
  旧版本 Windows 和多显示器硬件组合的完整回归仍在进行。
- 设置现包含五个 Reactor/WinUI 3 原生任务页。headless 测试和包含关闭/重开的合成 WinUI 测试已通过；
  这不等于功能对等或发行验收。键盘、UI Automation/Narrator、高对比度、文字缩放、全部十种语言在
  100%/150%/200% DPI 以及干净系统检查仍是必需的发行验收工作。发行包、导入和进程检查还需确认
  自包含 Windows App SDK Runtime 及 WebView2 组件缺失。Full Windows CI 的 EXE 上限为
  14 MiB（14,680,064 字节）；最终发行测量待补，不声称启动或内存有所改善。
- 为便于恢复桌面图标，请将 `pecofence-watchdog.exe` 与主程序放在一起。
- 配置保存在 `%APPDATA%\PecoFence\workspace.v2.json`。
  用 `--portable` 启动，可改为保存在程序旁的 `config` 文件夹。
- 新格式不读取或自动迁移旧配置。原文件保留；请明确新建工作区或导入受支持文档。详见[升级说明](../UPGRADING.md)。
- 玻璃效果采样静态桌面壁纸，不会折射其他应用窗口或视频壁纸。
- Windows 自带对话框和第三方资源管理器菜单仍使用系统语言。
- 便携版未做代码签名。首次运行若出现 Windows SmartScreen 提示，仅在信任构建来源时点击**更多信息 → 仍要运行**。

[便携版说明](../PORTABLE.md) · [多语言说明](../LOCALIZATION.md)

</details>

## 开源，也欢迎你的想法

改进一句翻译、修好一次拖拽、让某个日常操作更顺手，都很欢迎。

[参与贡献](../../CONTRIBUTING.md) · [完善翻译](../LOCALIZATION.md) · [开发文档](../DEVELOPMENT.md)

<details>
<summary><strong>从源码构建</strong></summary>

安装 Rust stable、Visual Studio Build Tools 的 C++ 工作负载和 Windows SDK。
Windows SDK 是开发工具，与发行包自包含的 Windows App SDK Runtime 不同。
公开构建只使用本仓库和公开 registry，包含本地 `crates/spm-contracts`（0.2.0），
不需要私有 token 或 SPM checkout。可选的 `Tinnci/spm` 后端保持私有，
仅实时 SPM 数据需要它；编译或使用普通桌面围栏不需要，也不随 PecoFence 分发。
详见 [SPM 边界](../SPM_BOUNDARY.md)。运行：

```powershell
cargo build --locked --release
```

生成便携发布包：

```powershell
./scripts/packaging/make-portable.ps1
```

Rust 应用位于 `crates/`，翻译在 `locales/`，验证与打包脚本在 `scripts/`。设置采用
Reactor 承载的原生 WinUI 3，而不是浏览器界面。`extras/` 下的宣传视频工程不参与应用构建。

[发布指南](../RELEASING.md) · [源码结构](../DEVELOPMENT.md#architecture) · [验证门槛](../VERIFICATION_GATES.md)

</details>

---

**让每次回到桌面，都更舒服一点。**  
[Apache 2.0 许可证](../../LICENSE) · [第三方许可说明](../../third_party/README.md)
