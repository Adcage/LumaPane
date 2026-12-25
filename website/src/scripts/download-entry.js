import { initChrome, readPageData } from './shared.js';
import { initDownloadPage } from './releases.js';

const pageData = readPageData();
initChrome(pageData);
initDownloadPage(pageData);
