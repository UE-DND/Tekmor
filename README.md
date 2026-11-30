<div align="center">

<img src=".github/assets/tekmor-icon.svg" width="108" />

# Tekmor

由 CubeCLI 驱动的 STM32 工具箱，macOS 原生

![mockup](.github/assets/mockup.png)

</div>

Tekmor 的核心功能仅为串口监控、构建与烧录 STM32 固件。

---

> [!NOTE]
> 1. Tekmor 仅面向 Apple Silicon（`arm64`）架构的 Mac，最低系统要求为 **macOS 15**。
> 2. 使用构建或烧录功能前，需在应用内手动下载并安装相关工具链。

## 应用更新

在「设置 → 关于」中检查更新。发行版默认在启动时及持续运行期间每天检查一次，也可关闭自动检查。发现新版后，点击「下载并安装」。如果在此期间构建、安装工具链或烧录固件，Tekmor 会保留已下载的更新，等任务结束后由你点击「重启并安装」。空闲时会直接安装并重启。仅含公告的更新可在这里查看说明。

首次使用应用内更新，需要先将支持此功能的 Tekmor 从 DMG 拖到「应用程序」文件夹并启动。

## 从源码构建

- 搭载 Apple Silicon 的 Mac，系统版本为 macOS 15 或更高
- Xcode（支持 Swift 6）

使用 `xcodebuild` 构建 `Tekmor` 应用：

```bash
xcodebuild -project Tekmor.xcodeproj -scheme Tekmor -configuration Debug \
  -destination 'platform=macOS,arch=arm64' -derivedDataPath .build/xcode build
```

## 发布

在 `master` 上更新应用版本后，推送对应的 `vX.Y.Z` 标签。GitHub Actions 会发布 `Tekmor-X.Y.Z-arm64.dmg`、签名更新源 `appcast.xml` 和 `SHA256SUMS.txt`。DMG 同时用于首次安装和应用内更新。

Tekmor 与 Sminthos 共用 Sparkle Ed25519 签名密钥。Tekmor 仓库的 Actions Secret `SPARKLE_ED25519_PRIVATE_KEY` 应配置为与应用内 `SUPublicEDKey` 配对的私钥，并保留离线备份。

本地执行 `Distribution/release.sh --ad-hoc X.Y.Z` 可构建与 CI 相同的 DMG。设置 `TEKMOR_SIGN_IDENTITY` 和 `TEKMOR_NOTARY_PROFILE` 后，不带参数执行脚本可构建经 Developer ID 签名和公证的 DMG。对最终 DMG 执行 `Distribution/release.sh --sign-update X.Y.Z` 会从同名环境变量读取 Sparkle 签名密钥，生成更新源、验证两份签名并更新校验和。产物位于 `.build/release/`。

## 隐私政策

检查或下载更新时，Tekmor 会向 GitHub 请求发布信息或更新包。应用更新请求不会包含系统资料、项目源码、串口内容或工具链配置。可在「设置 → 关于」关闭自动检查。
