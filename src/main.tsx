import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { isTauriRuntime } from './lib/ipc';
import './styles/globals.css';

if (isTauriRuntime()) {
  document.documentElement.setAttribute('data-tauri-mica', 'true');
}

const rootElement = document.getElementById('root');

if (!rootElement) {
  throw new Error('Failed to locate #root mount element.');
}

createRoot(rootElement).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
