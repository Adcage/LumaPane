import { initChrome, readPageData } from './shared.js';
import { initDesktopSim } from './desktop-sim.js';
import { initFilterStage } from './filter-stage.js';
import { initHomeDirectDownload } from './releases.js';

const pageData = readPageData();
let desktopApi = null;

initChrome(pageData, (dark) => {
  if (desktopApi) desktopApi.syncThemeMedia(dark);
});

desktopApi = initDesktopSim(pageData);
initFilterStage(pageData);
initHomeDirectDownload(pageData);
