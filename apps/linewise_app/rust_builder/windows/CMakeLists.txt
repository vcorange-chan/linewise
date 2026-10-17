# The Flutter tooling requires that developers have a version of Visual Studio
# installed that includes CMake 3.14 or later. You should not increase this
# version, as doing so will cause the plugin to fail to compile for some
# customers of the plugin.
cmake_minimum_required(VERSION 3.14)

# Project-level configuration.
set(PROJECT_NAME "linewise_ffi")
project(${PROJECT_NAME} LANGUAGES CXX)

include("../cargokit/cmake/cargokit.cmake")
# manifest_dir 相对 CMAKE_CURRENT_SOURCE_DIR：flutter windows 构建把插件源码
# 链进 <app>/windows/flutter/ephemeral/.plugin_symlinks/<pkg>/windows，
# 八级 "../" 回退到仓库根（zhuju-step）再进 crates/linewise-ffi
#（workspace 成员，manifest 即组合根 crate 本体，cargo 自动上溯 workspace）。
apply_cargokit(${PROJECT_NAME} ../../../../../../../../crates/linewise-ffi linewise_ffi "")

# List of absolute paths to libraries that should be bundled with the plugin.
# This list could contain prebuilt libraries, or libraries created by an
# external build triggered from this build file.
set(linewise_ffi_bundled_libraries
  "${${PROJECT_NAME}_cargokit_lib}"
  PARENT_SCOPE
)
