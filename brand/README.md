# Linewise 品牌资源

本目录来源于用户提供的 OMP/brand，作为仓库内品牌资源的统一来源。

- SVG 主稿在 `svg/`；修改主稿后用 `python brand/export-icons.py` 导出 PNG/ICO。
- 再运行 `python scripts/sync-brand-icons.py` 同步 Windows、Android 与共用 Flutter 壳资源；`--check` 只检查不写入。
- Windows runner、安装程序、卸载程序共用 `windows/app_icon.ico`。安装脚本直接引用本目录，应用及卸载快捷方式引用应用 EXE 图标。
- Android 24/25 使用五档 legacy PNG；26+ 使用已有前景/背景自适应图层；33+ 额外提供主题单色图层。
- Flutter 两端侧栏使用适合深色背景的 reverse Logo PNG。
- 上述 Python/Pillow/浏览器只用于开发导出，不进入客户端运行依赖，安装包构建直接使用已提交的资源。

显示名称统一为 Linewise；保留 Android applicationId、Windows AppId、内部程序文件名及用户资料目录，确保覆盖更新兼容。
