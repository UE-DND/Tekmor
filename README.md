<div align="center">

<img src=".github/assets/tekmor-icon.svg" width="108" />

# Tekmor

由 CubeCLI 驱动的 STM32 工作台，macOS 原生

![mockup](.github/assets/mockup.png)

</div>

Tekmor 的核心功能仅为串口监控、构建与烧录 STM32 固件。

---

> [!NOTE]
> 1. Tekmor 仅面向 Apple Silicon（`arm64`）架构的 Mac，最低系统要求为 **macOS 15**。
> 2. 使用构建或烧录功能前，需在应用内手动下载并安装相关工具链。

## 从源码构建

- 搭载 Apple Silicon 的 Mac，系统版本为 macOS 15 或更高
- Xcode（支持 Swift 6）

使用 `xcodebuild` 构建 `Tekmor` 应用：

```bash
xcodebuild -project Tekmor.xcodeproj -scheme Tekmor -configuration Debug \
  -destination 'platform=macOS,arch=arm64' -derivedDataPath .build/xcode build
```

## 隐私政策

检查或下载更新时，Tekmor 会向 GitHub 请求发布信息或更新包。应用更新请求不会包含系统资料、项目源码、串口内容或工具链配置。可在「设置 → 关于」关闭自动检查。
