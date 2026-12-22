import type { PluginOption } from 'vite';

export interface DesignDemosPluginOptions {
  demosDir?: string;
  mountPrefix?: string;
}

export function designDemosPlugin(options?: DesignDemosPluginOptions): PluginOption;
export default designDemosPlugin;
