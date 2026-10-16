# 品牌标志

已定稿：**方案 B「句」字外框 + 居中声波**。外框是「句」字的撇和横折钩，框里是以中线对称的四段声波。中文用户看到「句」，其他语言的用户看到一个框住一段声音的选框。

设计稿（含结构、各平台预览）：https://claude.ai/artifact/77oSdJ4smS6eDAKEV9GGEA ，在画布最上方「新方向：句框加声音」中的 B。

## 使用规则

- 开发时直接使用本目录的文件，不要重画、另做标志或改比例。
- 只修改 `svg/` 里的源文件，然后运行 `python -I brand/export-icons.py` 重新导出（需要 Pillow 和 Edge 或 Chrome）。不要直接改 PNG 或 ICO。
- 不要拉伸、旋转、加描边、渐变或阴影（macOS 图标自带的投影除外）。
- 四周留白至少为标志高度的 1/4。最小使用尺寸 16 px；32 px 及以下用 `favicon.svg`，它的标志放大到了 90%。
- 英文产品名尚未确定，暂不制作文字标志。中文名为「逐句」。

## 颜色

| 名称 | 色值 | 用途 |
| --- | --- | --- |
| 深青 Teal | `#1C6A55` | 图标底色、浅色背景上的外框 |
| 蜂蜜 Honey | `#F0AA2C` | 声波 |
| 纸白 Paper | `#F4FAF7` | 深色背景上的外框 |
| 墨 Ink | `#13201B` | 单色版本、深色背景 |
| 深色模式底 | `#0D1613` | 深色图标底色 |
| 薄荷 Mint | `#8FDCC2` | 深色图标的外框 |

## 文件与平台

路径相对 `listening_app/`。格式要求以 Xcode、Android Studio 等官方工具的当前规范为准。

| 平台 | 使用文件 | 放到 |
| --- | --- | --- |
| iOS / iPadOS | `png/app-icon-1024.png`（不透明，无 alpha 通道）；深色 `png/app-icon-dark-1024.png`；着色 `png/app-icon-tinted-1024.png` | `ios/Runner/Assets.xcassets/AppIcon.appiconset/`，其余尺寸由 1024 缩放 |
| macOS | `png/macos/app_icon_16.png` 至 `app_icon_1024.png`（已含圆角底板和投影） | `macos/Runner/Assets.xcassets/AppIcon.appiconset/`，文件名与现有的一致 |
| Android | 自适应图标：前景 `png/android-foreground-432.png`，背景色 `#1C6A55`，单色层 `png/android-monochrome-432.png`（432 px 对应 108 dp 的 xxxhdpi）；矢量版本见 `svg/android-*.svg`；Google Play `png/play-store-512.png` | `android/app/src/main/res/mipmap-*/`，以及 `mipmap-anydpi-v26/` 中的自适应图标 XML |
| Windows | `windows/app_icon.ico`（16、24、32、48、64、128、256） | `windows/runner/resources/app_icon.ico` |
| Linux | `png/app-icon-rounded-1024.png` 或 `png/pwa-512.png` | 按打包方式（.desktop 图标） |
| Web | `svg/favicon.svg`、`png/favicon-32.png`；`png/apple-touch-icon-180.png`；PWA：`png/pwa-192.png`、`png/pwa-512.png`（purpose any），`png/pwa-maskable-192.png`、`png/pwa-maskable-512.png`（purpose maskable） | `web/favicon.png`、`web/icons/Icon-192.png`、`Icon-512.png`、`Icon-maskable-192.png`、`Icon-maskable-512.png`，并检查 `web/manifest.json` |
| 应用内 | `svg/logo-mark.svg`（浅色背景）、`svg/logo-mark-reverse.svg`（深色或品牌色背景）、`svg/logo-mark-mono.svg`（单色） | 顶栏品牌位置、启动页、关于页等 |

## 源文件

| 文件 | 内容 |
| --- | --- |
| `svg/logo-mark*.svg` | 标志本身，透明背景，正方形视框 |
| `svg/app-icon.svg` | 全出血方形图标：iOS、Google Play、PWA maskable |
| `svg/app-icon-rounded.svg` | 圆角方形图标：网页、PWA any、Windows 大尺寸、Linux |
| `svg/app-icon-dark.svg`、`svg/app-icon-tinted.svg` | 深色与着色模式 |
| `svg/app-icon-macos.svg` | macOS：1024 画布、824 圆角底板、投影 |
| `svg/android-foreground.svg`、`android-background.svg`、`android-monochrome.svg` | Android 自适应图标三层，108 dp，标志在 66 dp 安全区内 |
| `svg/favicon.svg` | 16–32 px 小尺寸专用 |
