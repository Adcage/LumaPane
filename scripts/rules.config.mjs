// ============================================================================
// LumaPane 项目静态门禁配置（scripts/rules.config.mjs）
// 原则：
// 1. 只开启能 100% 静态准确识别的物理红线；
// 2. 修改门禁开关、受保护范围或例外清单必须说明原因并经用户确认；
// 3. 存量兼容例外按 { rule, file, code, count, reason } 精确锁定，禁止目录级豁免；
//    存量违规修复后 RULES002 会强制要求同步移除失效例外。
// ============================================================================

export const allow = (rule, file, code, reason, count = 1) => ({
  rule,
  file,
  code,
  count,
  reason,
});

export default {
  // 全局忽略的目录名（不进入源码或环境扫描）
  ignoreDirs: [
    '.git',
    '.worktrees',
    'worktrees',
    '.tmp',
    'logs',
    'target',
    'node_modules',
    'dist',
    'dist-ssr',
    'build',
    'coverage',
    'playwright-report',
    'test-results',
  ],

  // 允许放置环境变量示例模板的相对路径模式（ENV001 放行）
  allowedEnvTemplates: [
    '.env.example',
    'configs/.env.example',
  ],

  // 规则开关
  rules: {
    // --- 基础必选与日志规范包 ---
    ENV001: true,      // 严禁子目录出现 .env* 文件（强制根目录唯一 .env）
    DOC001: true,      // 严禁 docs/ 下出现 .html/.htm 原型（一律放 design-demos/）
    DOC002: true,      // 严禁 docs/ 下出现 docs/superpowers 等平行目录或散落测试脚本
    COMMENT001: true,  // 严禁源码注释混入 Task 1.2 / Step 3 等开发流水账编号
    LOG001: true,      // 严禁业务源码绕过唯一日志底座裸写 println!/dbg! 或 console.log
    RULES001: true,    // 校验例外配置合法性（必填 reason / count）
    RULES002: true,    // 存量违规清除后强制同步清理陈旧例外

    // --- 前端模块包（React 19 + shadcn/ui + Tauri IPC 收口） ---
    FE001: true,       // 前端业务层禁止裸调 fetch / axios / EventSource / WebSocket
    FE002: true,       // 页面与业务组件禁止跨层直引 @radix-ui/* 无头原语
    FE003: true,       // 前端正式源码禁止 import design-demos/

    // --- LumaPane 核心包解耦与 Windows 系统安全边界包 ---
    ARCH001: true,     // 唯一 Tauri IPC 出口、零 WH_MOUSE_LL/WH_KEYBOARD_LL、外部窗口修改收口
    ARCH002: true,     // lumapane-core 零宿主/Win32 耦合；lumapane-win32/overlay 严禁反向依赖 tauri
    SAFETY001: true,   // OriginalWindowStyle 基线字段必须 100% 同步存在于 OriginalWindowSnapshot（防崩溃快照缺字段）
    SAFETY002: true,   // 禁止在 registry.rs / ledger.rs 之外清空或直接读写 recovery_ledger.json
    SAFETY003: true,   // RollingFileAppender::builder() 必须显式配置 .max_log_files(...) 防日志无限膨胀

    // --- Web SQL 重业务包（桌面系统工具不启用） ---
    DATA001: false,
    SEARCH001: false,
    SEARCH002: false,
  },

  // COMMENT001 & LOG001 扫描的业务源码根目录
  codeDirs: [
    'src',
    'src-tauri/src',
    'crates/lumapane-core/src',
    'crates/lumapane-win32/src',
    'crates/lumapane-overlay/src',
  ],

  // LOG001 允许直接操作底层输出流的唯一日志封装路径前缀
  trustedLoggerPaths: [
    'src/lib/logger',
    'src-tauri/src/logging',
  ],

  // 前端规则路径配置（src/ 为 React 19 设置中心根目录）
  frontend: {
    srcDir: 'src',
    businessDirs: ['src/pages', 'src/components', 'src/hooks', 'src/stores'],
    trustedApiPaths: ['src/lib/ipc/'],
    uiGuardDirs: ['src/pages', 'src/components/business'],
    uiPrimitives: ['@radix-ui/'],
  },

  // ARCH001 / ARCH002 物理边界策略
  architecture: {
    ARCH001: [
      {
        name: '前端 Tauri IPC 唯一通道收口（仅允许 src/lib/ipc/ 导入 @tauri-apps/*）',
        targetDirs: ['src/pages', 'src/components', 'src/hooks', 'src/stores'],
        dependencyFiles: [],
        forbiddenPackages: [
          '@tauri-apps/api',
          '@tauri-apps/plugin-autostart',
          '@tauri-apps/plugin-global-shortcut',
          '@tauri-apps/plugin-shell',
        ],
        forbiddenCodePatterns: [],
      },
      {
        name: '全仓禁用全局低级键鼠钩子（防系统光标卡顿与反作弊误报）',
        targetDirs: ['crates', 'src-tauri/src'],
        dependencyFiles: [],
        forbiddenPackages: [],
        forbiddenCodePatterns: [
          {
            pattern: '\\bWH_(?:MOUSE|KEYBOARD)_LL\\b',
            reason: '严禁挂载 WH_MOUSE_LL / WH_KEYBOARD_LL 全局低级输入钩子；请使用 SetWinEventHook 或按需启停的轻量坐标检查。',
          },
        ],
      },
      {
        name: 'P0 安全红线：严禁绕过 WindowStateRegistry 裸改外部窗口扩展样式或任务栏槽位',
        targetDirs: ['src-tauri/src', 'crates/lumapane-win32/src', 'crates/lumapane-overlay/src'],
        excludeFiles: [
          'crates/lumapane-win32/src/registry.rs',
          'crates/lumapane-overlay/src/layered_hwnd.rs',
          'crates/lumapane-overlay/src/pip.rs',
        ],
        dependencyFiles: [],
        forbiddenPackages: [],
        forbiddenCodePatterns: [
          {
            pattern: '\\b(?:SetWindowLongPtrW|SetWindowLongW|SetLayeredWindowAttributes)\\s*\\(',
            reason: '[P0 外部窗口状态恢复红线] 严禁在 WindowStateRegistry 之外裸改窗口样式；外部窗口属性修改必须经 lumapane-win32/src/registry.rs 先写恢复账本（WAL）再执行。',
          },
          {
            pattern: '\\bITaskbarList\\b|\\.(?:DeleteTab|AddTab)\\s*\\(',
            reason: '[P0 外部窗口状态恢复红线] 严禁在 WindowStateRegistry 之外直接操作任务栏槽位；必须经 registry.rs 先持久化恢复意图（WAL）再变更。',
          },
        ],
      },
    ],
    ARCH002: [
      {
        name: 'lumapane-core 纯业务核心包零宿主与零 Win32 耦合',
        targetDirs: ['crates/lumapane-core/src'],
        dependencyFiles: ['crates/lumapane-core/Cargo.toml'],
        forbiddenPackages: ['tauri', 'windows', 'windows-sys', 'wry', 'tao', 'lumapane-win32', 'lumapane-overlay'],
        forbiddenCodePatterns: [],
      },
      {
        name: 'lumapane-win32 与 lumapane-overlay 原生内核禁止反向依赖 Tauri UI 壳',
        targetDirs: ['crates/lumapane-win32/src', 'crates/lumapane-overlay/src'],
        dependencyFiles: ['crates/lumapane-win32/Cargo.toml', 'crates/lumapane-overlay/Cargo.toml'],
        forbiddenPackages: ['tauri', 'wry', 'tao'],
        forbiddenCodePatterns: [],
      },
    ],
  },

  // SAFETY001~003 外部窗口异常恢复与长时资源安全门禁配置
  safety: {
    baselineStruct: {
      file: 'crates/lumapane-win32/src/registry.rs',
      structName: 'OriginalWindowStyle',
    },
    snapshotStruct: {
      file: 'crates/lumapane-core/src/ledger.rs',
      structName: 'OriginalWindowSnapshot',
    },
    ledgerTrustedFiles: [
      'crates/lumapane-core/src/ledger.rs',
      'crates/lumapane-win32/src/registry.rs',
    ],
    ledgerPathTrustedFiles: [
      'crates/lumapane-core/src/store.rs',
      'crates/lumapane-core/src/ledger.rs',
      'crates/lumapane-win32/src/registry.rs',
    ],
    ledgerScanDirs: [
      'src-tauri/src',
      'crates/lumapane-core/src',
      'crates/lumapane-win32/src',
      'crates/lumapane-overlay/src',
    ],
    rollingLogFiles: [
      'src-tauri/src/logging.rs',
    ],
  },

  backend: {
    srcDirs: [],
    trustedSearchHelperPaths: [],
    protectedTables: [],
  },

  // 存量兼容例外清单（新项目保持为空数组 []）
  exceptions: [],
};
