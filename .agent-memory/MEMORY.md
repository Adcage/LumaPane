# LumaPane Agent 历史经验与踩坑索引

本目录用于记录 LumaPane 在 Windows API、Direct2D/DWM、Tauri v2 / WebView2 生命周期与工具链实测中**真实踩过的坑**，帮助后续会话少走弯路，同时避免排障流水账污染 `.agent/` 现行规范。

> 使用原则：
> 1. **历史结论不是永久规范**：复用前必须结合当前源码与当前 Windows / Rust / Tauri 版本复核；
> 2. **只记录真实发生的现象、根因与已验证解法**，不堆砌设计讨论或任务进度流水账；
> 3. 单一主题内容变长后拆入 `.agent-memory/topics/<topic>.md`，此处仅保留索引摘要。

---

## 环境与工程踩坑记录

- **Tauri v2 与本机 `rustc 1.91.0` MSRV 锁定**：
  - **现象**：最新 `tauri 2.13.x` / `tauri-build 2.8.x` 要求 `rustc >= 1.92`，在本机 `rustc 1.91.0` 直接解析最新版会报 MSRV 不兼容。
  - **根因**：上游小版本提升了 `rust-version`。
  - **已验证解法**：仓库根 `Cargo.lock` 已通过 `cargo generate-lockfile -Z / --config resolver.incompatible-rust-versions="fallback"` 锁定兼容 `rustc 1.91.0` 的 `tauri 2.12.7` 与 `tauri-build 2.7.6`；后续添加新依赖时**严禁删除 `Cargo.lock` 或盲跑全量 `cargo update`**（如需新增依赖直接编辑 `Cargo.toml` 让 Cargo 增量解析，必要时附带 `--config resolver.incompatible-rust-versions="fallback"`）。
- **只读审查子 Agent 沙箱限制**：
  - **现象**：`access: "read"` 子 Agent 内运行 `vitest`（`esbuild` spawn）报 `EPERM`，`mcp_dsh-tools_agent` `batchMode: "sequence"` 同步等待超过 3 分钟会触发 MCP 调用超时。
  - **已验证解法**：`vitest` / `cargo test` 在写权限子 Agent 或主会话执行验证；子 Agent 调度一律使用立即异步返回的 `action: "start"`（或 `batchMode: "parallel"`），不使用同步阻塞的 `batchMode: "sequence"`。
- **Win10/11 后台常驻进程调用 `SetWindowPos(HWND_TOPMOST)` 被内核静默忽略问题**：
  - **现象**：后台非前台进程对外部窗口调用 `SetWindowPos(hwnd, HWND_TOPMOST, ..., SWP_NOACTIVATE)` 时返回 `TRUE`，但目标窗口 `GWL_EXSTYLE & WS_EX_TOPMOST` 仍为 `0`（被 `win32kfull!CheckTopmost` 前台锁静默丢弃）。
  - **已验证解法**：调用后立即复查 `GWL_EXSTYLE & WS_EX_TOPMOST`；若未生效，使用 RAII `ThreadInputAttachGuard`（按 `(current_tid, fg_tid, window_tid)` 去重无序线程对，覆盖跨 GUI 线程目标窗并避免自绑或重复绑定）短暂 `AttachThreadInput` 后带 `SWP_NOACTIVATE` 重试并在 `Drop` 中逆序解绑，可在零抢焦点前提下 100% 可靠生效。
- **Win32 消息泵同步重入与 `RefCell` 借用安全**：
  - **现象**：内核线程在执行 `SetWindowPos` / `ShowWindow` 等 API 时，操作系统可能在同一线程同步重入 `SetWinEventHook` 回调或 `WndProc`，若直接在回调内 `borrow_mut()` 线程局部 `KernelRuntime` 会触发 `BorrowMutError` panic。
  - **已验证解法**：回调入口统一包覆 `catch_unwind`，并将重入事件推入独立线程局部 FIFO 队列 `PENDING_EVENTS`；外层事件循环通过 `try_borrow_mut()` 消费队列，重入发生时仅入队立即返回，由最外层分发循环顺序排空。
- **OLE `RegisterDragDrop` 线程初始化与 `windows v0.58` `Cargo.lock` 约束**：
  - **现象**：仅调用 `CoInitializeEx(COINIT_APARTMENTTHREADED)` 而未调用 `OleInitialize(None)` 时，`RegisterDragDrop` 会返回 `CO_E_NOTINITIALIZED` / `E_OUTOFMEMORY`；且启用 `windows` 的 `#[implement]` 属性宏若未预先在 `Cargo.lock` 锁定 `windows-implement` 子依赖，会触发锁文件变更或 MSRV 解析问题。
  - **已验证解法**：在 STA 线程使用 RAII `OleStaGuard`（`OleInitialize(None)`，并严格按 `RevokeDragDrop` → `DestroyWindow` → `OleUninitialize` 顺序释放）；在不改动 `Cargo.lock` 的前提下可直接使用标准 `IDropTarget_Vtbl` 静态虚表布局实现 COM 接口。
- **D3D11 / DXGI 组合交换链 `ResizeBuffers` 延迟销毁引用与 WGC 静态窗缓存**：
  - **现象**：前序帧若在 `ClearRenderTargetView` / Draw 后因错误提前返回未执行 `Present()`，仅清空 `ID3D11RenderTargetView` 并调 `OMSetRenderTargets(None, None)` 后立即调 `ResizeBuffers` 仍可能报 `DXGI_ERROR_INVALID_CALL`；且静态窗口静止期间 WGC `TryGetNextFrame` 不再产出新帧。
  - **已验证解法**：`ResizeBuffers`（及析构）前在释放 RTV 后必须显式调用 `ID3D11DeviceContext::Flush()` 清空即时上下文延迟销毁引用；WGC 新帧到达时在显存内通过 `CopySubresourceRegion` 零 CPU 拷贝同步至常驻 `GpuTextureSurface`，确保静态窗口拖动模糊/透明度滑块时仍可 60fps 实时重绘。
- **Tauri v2 `global-hotkey` 线程归属与 `single-instance` `WM_COPYDATA` 退出重入陷阱**：
  - **现象**：在 Tokio 异步命令线程直接调用 `GlobalHotKeyManager::register` 会将热键绑定到无 Win32 消息循环的工作线程导致按键无响应；在 `tauri-plugin-single-instance` `WM_COPYDATA` 回调栈内同步调用 `tauri_plugin_single_instance::destroy(app)` 会销毁隐藏窗并立即释放正被回调持有的 `UserData` 触发 UAF。
  - **已验证解法**：`GlobalHotKeyManager` 固定驻留 Tauri 主事件循环线程（异步命令经 `app.run_on_main_thread` + 有界 `sync_channel` 调度）；退出流程严禁手动在 `WM_COPYDATA` 或后台线程调 `single_instance::destroy`，统一由 `app.exit(0)` 异步投递退出事件并在主线程 `cleanup_before_exit()` 中安全释放单实例锁。
- **冷启动空载私有工作集优化（按需懒加载 D3D11 / HLSL 着色器）**：
  - **现象**：早期 `OverlayManager::new()` 在启动阶段即调用 `D3d11Context::new()` 与 `FilterOverlayManager::new()`，即便无任何窗口开启暗黑/毛玻璃滤镜，也提前加载了 GPU 用户态 D3D11 驱动与 `d3dcompiler_47.dll`，导致 Release 冷启动 `PrivateWorkingSet` 达 `21.46 MB`。
  - **已验证解法**：将 `OverlayManager` 中 `D3d11Context` 与 `FilterOverlayManager` 改为首次触发 `FilterKind::Dark / Glass` 时按需懒初始化（`ensure_d3d_filters()`），设置中心读取硬件信息则通过轻量级 `CreateDXGIFactory1` → `EnumAdapters1(0)` → `GetDesc1()`（`probe_primary_gpu_adapter_info`）实现；优化后 Release 冷启动 `PrivateWorkingSet` 降至 **`15.82 MB`**（降低 `5.64 MB` / `-26.3%`，总工作集由 `57.40 MB` 降至 `49.59 MB`）。
- **Tauri v2 裸跑 `cargo build --release` 仍指向 `devUrl` (`127.0.0.1:5173`) 陷阱**：
  - **现象**：仅执行 `cargo build --release -p lumapane` 时未启用 `tauri/custom-protocol`，产出的 `target/release/lumapane.exe` 仍会把 WebView2 指向 `tauri.conf.json` 中的 `devUrl`（`http://127.0.0.1:5173`），导致本地其他占用 5173 端口的项目被误加载；且不会生成 NSIS/MSI 安装包。
  - **已验证解法**：在 `src-tauri/Cargo.toml` 声明 `custom-protocol = ["tauri/custom-protocol"]`，统一使用 `pnpm build:app`（`tauri build --ignore-version-mismatches`）产出内嵌 `dist/`（走 `http://tauri.localhost/`）的正式独立版 `target/release/lumapane.exe` 与 Windows 安装包（`target/release/bundle/nsis/`、`target/release/bundle/msi/`）。
