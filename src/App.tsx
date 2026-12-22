import { Layers } from 'lucide-react';

export function App() {
  return (
    <div
      className="flex h-full min-h-screen w-full flex-col items-center justify-center p-8"
      style={{ backgroundColor: 'var(--surface-canvas)', color: 'var(--text-primary)' }}
    >
      <main
        className="w-full max-w-lg rounded-[var(--radius-card)] border p-6 shadow-sm"
        style={{
          backgroundColor: 'var(--surface-card)',
          borderColor: 'var(--border-subtle)',
        }}
      >
        <div className="mb-3 flex items-center gap-3">
          <span
            className="flex h-10 w-10 items-center justify-center rounded-lg"
            style={{
              backgroundColor: 'var(--accent-subtle)',
              color: 'var(--accent-primary)',
            }}
          >
            <Layers className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <h1 className="text-lg font-semibold tracking-tight">LumaPane 设置中心</h1>
            <p className="text-xs" style={{ color: 'var(--text-muted)' }}>
              Windows 原生窗口效率工具 · 按需加载设置外壳
            </p>
          </div>
        </div>
        <p className="text-sm leading-relaxed" style={{ color: 'var(--text-secondary)' }}>
          基础工作区与前端设置中心外壳已就绪。后台窗口置顶、透明度与原生 Direct2D 浮层由 Rust Win32
          常驻内核驱动，关闭本窗口后将彻底释放 WebView2 进程。
        </p>
      </main>
    </div>
  );
}

export default App;
