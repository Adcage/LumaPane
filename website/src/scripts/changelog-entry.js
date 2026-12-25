import { initChrome, readPageData } from './shared.js';
import { initChangelogPage } from './releases.js';

const pageData = readPageData();
initChrome(pageData);
initChangelogPage(pageData);
