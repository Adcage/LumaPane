# Changelog

All notable changes to **LumaPane** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-25

### Added
- **Zero-WebView2 Daemon Architecture & Tray Settings Hub**: Native Win32 kernel + Direct2D/D3D11 overlay engine with on-demand Tauri v2 + React 19 settings window (`destroy()` on close, zero idle WebView2 memory overhead) and 5-locale JSON i18n (`zh-CN`, `zh-TW`, `en-US`, `ko-KR`, `de-DE`).
- **Topmost, Stepless Opacity & Click-Through**: Always-on-top pinning with rounded Direct2D highlight border and maximized-window smart yield, stepless opacity control with hover fade-in, click-through toggle, and one-click clear macro.
- **Native Hover Toolbar & Desktop Anchors**: Zero-focus (`WS_EX_NOACTIVATE`) dual-mode top toolbar (centered arrow & caption-integrated minimize button) and Z-order tiered desktop anchors supporting file drag-hover wake.
- **PiP, Smart Crop, Interact Mode & Spotlight**: High-FPS WGC/DWM picture-in-picture mini windows, intelligent region cropping, cross-window inverse-transform interact mode, reading spotlight magnifier, and smart drag.
- **GPU Eye-Care Filters, True Acrylic & Auto-Move**: Composite D3D11 HLSL shaders (smart dark / paper / grayscale / tint / invert), True Acrylic backdrop glass, and automatic obstacle avoidance for PiP & anchors.
- **Per-App Profiles & Safety Recovery**: Per-executable rule persistence with window picker/blacklist matching, single-instance guard, and WAL crash-recovery ledger (`WindowStateRegistry` + `recovery_ledger.json`) preventing zombie topmost/hidden/transparent windows.
- **Distribution Packages**: Windows NSIS installer (`*-setup.exe`), MSI package (`*.msi`), and portable ZIP bundle (`LumaPane_<version>_x64-portable.zip` with `portable.flag`).
