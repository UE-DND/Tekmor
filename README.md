<div align="center">

<img src="assets/icons/ochetos-icon.svg" width="108" />

# Ochetos

由 CubeCLI 驱动的 STM32 工作台，支持 macOS 和 Windows

![Ochetos 工作台](.github/assets/demo.png)

</div>

Ochetos 的核心功能仅为串口监控、构建与烧录 STM32 固件。

---

> [!NOTE]
> 1. Ochetos 支持搭载 Apple Silicon 的 Mac（**macOS 15** 或更高版本），以及 x64 和 ARM64 架构的 Windows 10（1903 或更高版本）和 Windows 11。
> 2. 使用构建或烧录功能前，需在应用内手动下载并安装相关工具链。

## 从源码构建

- 使用 rustup 安装 Rust，项目通过 `rust-toolchain.toml` 指定 Rust 1.100.0。
- macOS 需安装 Xcode，Windows 需安装 Visual Studio 的「使用 C++ 的桌面开发」工作负载和 Windows SDK。

在仓库根目录使用 Cargo 构建 Ochetos：

```bash
cargo build --locked --release -p ochetos-app
```

## 隐私政策

检查或下载更新时，Ochetos 会向 GitHub 请求发布信息或更新包。应用更新请求不会包含系统资料、项目源码、串口内容或工具链配置。可在「设置 → 软件更新」关闭自动检查。
