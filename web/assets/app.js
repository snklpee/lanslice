(function () {
  'use strict';

  var LIST_PAGE = 150;
  var QUEUE_PAGE = 60;
  var FETCH_TIMEOUT = 15000;

  var state = {
    info: null,
    infoStatus: 'idle',
    infoError: null,
    infoSeq: 0,
    path: '',
    listStatus: 'idle',
    listError: null,
    listSeq: 0,
    entries: [],
    listMeta: null,
    filter: '',
    entryLimit: LIST_PAGE,
    uploads: [],
    activeUpload: null,
    uploadSeq: 0,
    queueLimit: QUEUE_PAGE,
    skipped: [],
    batch: { done: 0, bytes: 0, dests: [] },
    quick: {
      enabled: false,
      loaded: false,
      status: 'idle',
      error: null,
      available: true,
      discovering: false,
      qrUrl: null,
      qrShownUrl: null,
      qrStamp: 0,
      qrSrc: '',
      devices: [],
      transfer: null,
      selectedId: null,
      staged: [],
      busy: false,
      action: '',
      gen: 0,
      pollTimer: 0,
      pollInFlight: false
    }
  };

  var els = {};
  var transferView = null;
  var refreshTimer = 0;
  var refreshInFlight = false;
  var refreshAgain = false;
  var dragDepth = 0;
  var scanCount = 0;
  var announceTimer = 0;
  var filterTimer = 0;

  var fmtDateSame = null;
  var fmtDateOther = null;
  var fmtTime = null;
  var fmtNumber = null;

  var TYPE_MAP = buildTypeMap();

  /* ---------- tiny DOM helpers ---------- */

  function el(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = text;
    return node;
  }

  function svgIcon(name, extraClass) {
    var svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('class', 'icon' + (extraClass ? ' ' + extraClass : ''));
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('focusable', 'false');
    var use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    use.setAttribute('href', '#i-' + name);
    use.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#i-' + name);
    svg.appendChild(use);
    return svg;
  }

  function applyIcon(useNode, name) {
    if (!useNode) return;
    useNode.setAttribute('href', '#i-' + name);
    useNode.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#i-' + name);
  }

  function clearNode(node) {
    while (node.firstChild) node.removeChild(node.firstChild);
  }

  function closestEl(node, selector) {
    var cur = node;
    while (cur && cur.nodeType === 1) {
      if (cur.matches && cur.matches(selector)) return cur;
      cur = cur.parentElement;
    }
    return null;
  }

  function focusEl(node) {
    if (!node || typeof node.focus !== 'function') return;
    try {
      node.focus({ preventScroll: true });
    } catch (err) {
      try { node.focus(); } catch (err2) { /* ignore */ }
    }
  }

  function hasFiles(event) {
    var dt = event && event.dataTransfer;
    if (!dt) return false;
    var types = dt.types;
    if (!types) return false;
    if (types.contains && types.contains('Files')) return true;
    for (var i = 0; i < types.length; i++) {
      if (types[i] === 'Files') return true;
    }
    return false;
  }

  function prefersReducedMotion() {
    try {
      return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
    } catch (err) {
      return false;
    }
  }

  function nowMs() {
    return Date.now();
  }

  /* ---------- formatting ---------- */

  function initFormatters() {
    try {
      fmtDateSame = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' });
      fmtDateOther = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', year: 'numeric' });
      fmtTime = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
      fmtNumber = new Intl.NumberFormat(undefined);
    } catch (err) {
      fmtDateSame = null;
      fmtDateOther = null;
      fmtTime = null;
      fmtNumber = null;
    }
  }

  function formatCount(value) {
    var n = typeof value === 'number' && isFinite(value) ? value : 0;
    if (fmtNumber) {
      try { return fmtNumber.format(n); } catch (err) { /* fall through */ }
    }
    return String(n);
  }

  function formatBytes(bytes) {
    if (typeof bytes !== 'number' || !isFinite(bytes) || bytes < 0) return '—';
    if (bytes < 1024) return Math.round(bytes) + ' B';
    var units = ['KB', 'MB', 'GB', 'TB'];
    var value = bytes / 1024;
    var i = 0;
    while (value >= 1024 && i < units.length - 1) {
      value /= 1024;
      i += 1;
    }
    var digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
    var text = value.toFixed(digits);
    if (text.indexOf('.') !== -1) {
      text = text.replace(/0+$/, '').replace(/\.$/, '');
    }
    return text + ' ' + units[i];
  }

  function formatSpeed(bytesPerSecond) {
    if (typeof bytesPerSecond !== 'number' || !isFinite(bytesPerSecond) || bytesPerSecond <= 0) return '';
    return formatBytes(bytesPerSecond) + '/s';
  }

  function formatModified(ms) {
    if (typeof ms !== 'number' || !isFinite(ms) || ms <= 0) return null;
    var date = new Date(ms);
    if (isNaN(date.getTime())) return null;
    var time = document.createElement('time');
    time.dateTime = date.toISOString();
    var text = '';
    if (fmtDateSame && fmtDateOther && fmtTime) {
      try {
        var sameYear = date.getFullYear() === new Date().getFullYear();
        text = sameYear ? fmtDateSame.format(date) : fmtDateOther.format(date);
        if (sameYear) text += ', ' + fmtTime.format(date);
      } catch (err) {
        text = '';
      }
    }
    if (!text) {
      try { text = date.toLocaleString(); } catch (err2) { text = date.toDateString(); }
    }
    time.textContent = text;
    try { time.title = date.toLocaleString(); } catch (err3) { /* ignore */ }
    return time;
  }

  function formatPlatform(platform) {
    if (!platform) return '';
    var key = String(platform).toLowerCase();
    if (key === 'macos' || key === 'mac') return 'macOS';
    if (key === 'windows' || key === 'win') return 'Windows';
    if (key === 'linux') return 'Linux';
    return String(platform);
  }

  /* ---------- paths and URLs ---------- */

  function splitPath(path) {
    var raw = typeof path === 'string' ? path : '';
    var parts = raw.split('/');
    var out = [];
    for (var i = 0; i < parts.length; i++) {
      if (parts[i].length > 0) out.push(parts[i]);
    }
    return out;
  }

  function normalizePathInput(path) {
    return splitPath(path).join('/');
  }

  function joinRel(base, rel) {
    if (!base) return rel;
    if (!rel) return base;
    return base + '/' + rel;
  }

  function encodePath(path) {
    var parts = splitPath(path);
    var out = [];
    for (var i = 0; i < parts.length; i++) out.push(encodeURIComponent(parts[i]));
    return out.join('/');
  }

  function pathToUrl(path) {
    if (!path) return location.pathname;
    return '?path=' + encodeURIComponent(path);
  }

  function readPathFromUrl() {
    var raw = '';
    try {
      raw = new URLSearchParams(location.search).get('path') || '';
    } catch (err) {
      raw = '';
    }
    return normalizePathInput(raw);
  }

  function rootLabel() {
    if (state.info && state.info.folder) return state.info.folder;
    if (state.listMeta && state.listMeta.folder) return state.listMeta.folder;
    return 'Shared folder';
  }

  function destDisplay(path) {
    return path ? path : rootLabel();
  }

  function isReservedName(name) {
    return typeof name === 'string' && name.toLowerCase().indexOf('.lanslice-') === 0;
  }

  function isDotName(name) {
    return typeof name === 'string' && name.charAt(0) === '.';
  }

  function canUpload() {
    return !!(state.info && state.infoStatus === 'ready' && !state.info.readOnly);
  }

  /* ---------- API ---------- */

  function makeError(message, status) {
    var err = new Error(message);
    err.status = typeof status === 'number' ? status : 0;
    return err;
  }

  function httpErrorMessage(status) {
    if (status === 400) return 'The host rejected that request.';
    if (status === 403) return 'The host denied that request.';
    if (status === 404) return 'That item isn’t on the host anymore.';
    if (status === 413) return 'That file is larger than the host allows.';
    if (status === 429) return 'The host is busy. Wait a moment and try again.';
    if (status >= 500) return 'The host hit an error (HTTP ' + status + ').';
    return 'The host returned an error (HTTP ' + status + ').';
  }

  async function fetchJSON(url, timeoutMs, init) {
    init = init || {};
    var controller = typeof AbortController === 'function' ? new AbortController() : null;
    var timer = 0;
    var headers = { 'Accept': 'application/json' };
    var options = {
      method: init.method || 'GET',
      cache: 'no-store',
      credentials: 'same-origin',
      headers: headers
    };
    if (init.body !== undefined && init.body !== null) {
      headers['Content-Type'] = 'application/json';
      options.body = JSON.stringify(init.body);
    }
    if (controller) {
      options.signal = controller.signal;
      timer = window.setTimeout(function () { controller.abort(); }, timeoutMs || FETCH_TIMEOUT);
    }
    var response;
    try {
      response = await fetch(url, options);
    } catch (err) {
      if (err && err.name === 'AbortError') {
        throw makeError('The host didn’t respond in time. Check that lanslice is still running.');
      }
      throw makeError('Can’t reach the host. Check that lanslice is still running and you’re on the same network.');
    } finally {
      if (timer) clearTimeout(timer);
    }
    var text = '';
    try { text = await response.text(); } catch (err) { text = ''; }
    var data = null;
    if (text) {
      try { data = JSON.parse(text); } catch (err) { data = null; }
    }
    if (!response.ok) {
      var message = data && typeof data.error === 'string' && data.error ? data.error : httpErrorMessage(response.status);
      throw makeError(message, response.status);
    }
    if (!data || typeof data !== 'object') {
      throw makeError('The host sent an unexpected response. Try refreshing.');
    }
    return data;
  }

  function normalizeError(err) {
    if (err && typeof err.message === 'string' && err.message) {
      return { message: err.message, status: typeof err.status === 'number' ? err.status : 0 };
    }
    return { message: 'Something went wrong. Try again.', status: 0 };
  }

  function normalizeInfo(raw) {
    var r = raw && typeof raw === 'object' ? raw : {};
    var maxUpload = null;
    if (typeof r.maxUpload === 'number' && isFinite(r.maxUpload) && r.maxUpload >= 0) {
      maxUpload = r.maxUpload;
    } else if (typeof r.maxUpload === 'string' && r.maxUpload) {
      var parsed = Number(r.maxUpload);
      if (isFinite(parsed) && parsed >= 0) maxUpload = parsed;
    }
    return {
      version: typeof r.version === 'string' ? r.version : '',
      folder: typeof r.folder === 'string' ? r.folder : '',
      readOnly: r.readOnly === true,
      maxUpload: maxUpload,
      includeHidden: r.includeHidden === true,
      quickShare: r.quickShare === true,
      deviceName: typeof r.deviceName === 'string' ? r.deviceName : '',
      platform: typeof r.platform === 'string' ? r.platform : ''
    };
  }

  function normalizeEntry(raw) {
    if (!raw || typeof raw !== 'object') return null;
    var name = typeof raw.name === 'string' ? raw.name : '';
    if (!name) return null;
    var kind = raw.kind === 'dir' ? 'dir' : 'file';
    var size = typeof raw.size === 'number' && isFinite(raw.size) && raw.size >= 0 ? raw.size : 0;
    var modified = typeof raw.modified === 'number' && isFinite(raw.modified) && raw.modified > 0 ? raw.modified : null;
    return { name: name, kind: kind, size: size, modified: modified };
  }

  function countEntries(entries, kind) {
    var n = 0;
    for (var i = 0; i < entries.length; i++) if (entries[i].kind === kind) n += 1;
    return n;
  }

  function totalEntrySize(entries) {
    var n = 0;
    for (var i = 0; i < entries.length; i++) if (entries[i].kind === 'file') n += entries[i].size;
    return n;
  }

  async function loadInfo(opts) {
    opts = opts || {};
    var seq = ++state.infoSeq;
    if (!state.info) {
      state.infoStatus = 'loading';
      state.infoError = null;
      renderHero();
      renderUploadCard();
    }
    try {
      var data = await fetchJSON('api/info', 12000);
      if (seq !== state.infoSeq) return false;
      state.info = normalizeInfo(data);
      state.infoStatus = 'ready';
      state.infoError = null;
      renderHero();
      renderUploadCard();
      syncQuickCard();
      updateUploadTarget();
      renderCrumbs();
      renderList();
      return true;
    } catch (err) {
      if (seq !== state.infoSeq) return false;
      if (state.info && opts.keepExisting) {
        if (opts.notify) toast('Couldn’t refresh share details. Using the last known settings.', 'error');
        return false;
      }
      state.infoStatus = 'error';
      state.infoError = normalizeError(err);
      renderHero();
      renderUploadCard();
      renderCrumbs();
      renderList();
      return false;
    }
  }

  async function loadList(path, opts) {
    opts = opts || {};
    var silent = !!opts.silent && state.listStatus === 'ready';
    var seq = ++state.listSeq;
    if (!silent) {
      state.listStatus = 'loading';
      state.listError = null;
      state.entries = [];
      state.listMeta = null;
      renderList();
    }
    var reqPath = typeof path === 'string' ? path : state.path;
    try {
      var data = await fetchJSON('api/list?path=' + encodePath(reqPath), FETCH_TIMEOUT);
      if (seq !== state.listSeq) return false;
      var entries = [];
      if (Array.isArray(data.entries)) {
        for (var i = 0; i < data.entries.length; i++) {
          var entry = normalizeEntry(data.entries[i]);
          if (entry) entries.push(entry);
        }
      }
      var prevRoot = rootLabel();
      state.entries = entries;
      state.listMeta = {
        folder: typeof data.folder === 'string' ? data.folder : null,
        fileCount: typeof data.fileCount === 'number' && isFinite(data.fileCount) && data.fileCount >= 0 ? data.fileCount : countEntries(entries, 'file'),
        dirCount: typeof data.dirCount === 'number' && isFinite(data.dirCount) && data.dirCount >= 0 ? data.dirCount : countEntries(entries, 'dir'),
        totalSize: typeof data.totalSize === 'number' && isFinite(data.totalSize) && data.totalSize >= 0 ? data.totalSize : totalEntrySize(entries),
        truncated: data.truncated === true,
        path: typeof data.path === 'string' ? data.path : reqPath
      };
      state.listStatus = 'ready';
      state.listError = null;
      if (!silent) state.entryLimit = LIST_PAGE;
      renderHero();
      if (rootLabel() !== prevRoot) renderCrumbs();
      renderList();
      if (!silent) announceFolder();
      if (refreshAgain) {
        refreshAgain = false;
        scheduleListRefresh();
      }
      return true;
    } catch (err) {
      if (seq !== state.listSeq) return false;
      refreshAgain = false;
      if (silent) {
        toast('Couldn’t refresh the listing. Still showing the previous files.', 'error');
        return false;
      }
      state.listStatus = 'error';
      state.listError = normalizeError(err);
      renderList();
      renderHero();
      return false;
    }
  }

  function announceFolder() {
    var total = state.entries.length;
    var message = 'Opened ' + destDisplay(state.path) + '. ' + formatCount(total) + (total === 1 ? ' item' : ' items') + '.';
    if (state.listMeta && state.listMeta.truncated) message += ' The host capped this listing.';
    announce(message);
  }

  function filteredEntries() {
    var query = state.filter.trim().toLowerCase();
    if (!query) return state.entries;
    var out = [];
    for (var i = 0; i < state.entries.length; i++) {
      var entry = state.entries[i];
      if (entry.name.toLowerCase().indexOf(query) !== -1) out.push(entry);
    }
    return out;
  }

  /* ---------- rendering: hero ---------- */

  function renderHero() {
    var info = state.info;
    var meta = state.listMeta;
    var folder = '';
    if (info && info.folder) folder = info.folder;
    else if (meta && meta.folder) folder = meta.folder;
    if (!folder) folder = 'Shared folder';
    els.heroFolder.textContent = folder;
    els.heroTitle.classList.toggle('is-placeholder', !info && !(state.listStatus === 'ready' && meta && meta.folder));
    document.title = folder === 'Shared folder' ? 'lanslice — local file share' : folder + ' — lanslice';

    var listReady = state.listStatus === 'ready' && !!meta;
    els.heroStats.classList.toggle('is-loading', !listReady);
    if (listReady) {
      els.statFiles.textContent = formatCount(meta.fileCount);
      els.statFilesLabel.textContent = meta.fileCount === 1 ? 'File' : 'Files';
      els.statFolders.textContent = formatCount(meta.dirCount);
      els.statFoldersLabel.textContent = meta.dirCount === 1 ? 'Folder' : 'Folders';
      els.statSize.textContent = formatBytes(meta.totalSize);
    } else {
      els.statFiles.textContent = '—';
      els.statFilesLabel.textContent = 'Files';
      els.statFolders.textContent = '—';
      els.statFoldersLabel.textContent = 'Folders';
      els.statSize.textContent = '—';
    }

    var showQuick = !!(info && info.quickShare);
    els.badgeQuickshare.hidden = !showQuick;

    var hostText = '';
    if (info) {
      var device = info.deviceName || '';
      var platform = formatPlatform(info.platform);
      if (device && platform) hostText = 'Hosted by ' + device + ' on ' + platform;
      else if (device) hostText = 'Hosted by ' + device;
      else if (platform) hostText = 'Hosted on ' + platform;
    }
    els.heroHost.textContent = hostText;
    els.heroHost.hidden = !hostText;
    els.heroRow.hidden = !showQuick && !hostText;

    els.heroReadonly.hidden = !(info && info.readOnly);

    var infoFailed = state.infoStatus === 'error' && !info;
    els.heroAlert.hidden = !infoFailed;
    if (infoFailed) {
      els.heroAlertText.textContent = state.infoError && state.infoError.message
        ? state.infoError.message
        : 'Can’t reach the host. Check that lanslice is still running and you’re on the same network.';
    }

    var version = info && info.version ? String(info.version).replace(/^v/i, '') : '';
    els.footerVersion.textContent = version ? 'lanslice v' + version : '';
    els.footerVersion.hidden = !version;
  }

  /* ---------- rendering: breadcrumbs ---------- */

  function renderCrumbs() {
    var nav = els.crumbs;
    clearNode(nav);
    var segments = splitPath(state.path);
    var list = el('ol', 'crumb-list');

    function addItem(child, showSep) {
      var li = el('li', 'crumb-item');
      if (showSep) {
        var sep = el('span', 'crumb-sep');
        sep.setAttribute('aria-hidden', 'true');
        sep.appendChild(svgIcon('chevron-right', 'icon-xs'));
        li.appendChild(sep);
      }
      li.appendChild(child);
      list.appendChild(li);
    }

    if (segments.length === 0) {
      var currentRoot = el('span', 'crumb crumb-current');
      currentRoot.setAttribute('aria-current', 'page');
      currentRoot.appendChild(svgIcon('folder', 'icon-sm'));
      currentRoot.appendChild(el('span', 'crumb-text', rootLabel()));
      addItem(currentRoot, false);
    } else {
      var rootLink = el('a', 'crumb crumb-link');
      rootLink.href = pathToUrl('');
      rootLink.setAttribute('data-path', '');
      rootLink.appendChild(svgIcon('folder', 'icon-sm'));
      rootLink.appendChild(el('span', 'crumb-text', rootLabel()));
      addItem(rootLink, false);

      for (var i = 0; i < segments.length; i++) {
        var partial = segments.slice(0, i + 1).join('/');
        var isLast = i === segments.length - 1;
        var crumb;
        if (isLast) {
          crumb = el('span', 'crumb crumb-current');
          crumb.setAttribute('aria-current', 'page');
          crumb.appendChild(el('span', 'crumb-text', segments[i]));
        } else {
          crumb = el('a', 'crumb crumb-link');
          crumb.href = pathToUrl(partial);
          crumb.setAttribute('data-path', partial);
          crumb.appendChild(el('span', 'crumb-text', segments[i]));
        }
        addItem(crumb, true);
      }
    }

    nav.appendChild(list);
  }

  /* ---------- rendering: browse list ---------- */

  function captureRegionFocus(region) {
    var active = document.activeElement;
    if (!active || !region.contains(active)) return null;
    if (active.classList && active.classList.contains('row')) {
      var path = active.getAttribute('data-path');
      if (path !== null) return { kind: 'row', value: path };
    }
    if (active.classList && active.classList.contains('show-more')) return { kind: 'more' };
    if (active.hasAttribute && active.hasAttribute('data-send-path')) {
      return { kind: 'send', value: active.getAttribute('data-send-path') };
    }
    return null;
  }

  function restoreRegionFocus(region, token) {
    if (!token) return;
    var target = null;
    var i;
    if (token.kind === 'row') {
      var rows = region.querySelectorAll('.row[data-path]');
      for (i = 0; i < rows.length; i++) {
        if (rows[i].getAttribute('data-path') === token.value) { target = rows[i]; break; }
      }
    } else if (token.kind === 'more') {
      target = region.querySelector('.show-more');
    } else if (token.kind === 'send') {
      var sends = region.querySelectorAll('button[data-send-path]');
      for (i = 0; i < sends.length; i++) {
        if (sends[i].getAttribute('data-send-path') === token.value) { target = sends[i]; break; }
      }
    }
    if (target) focusEl(target);
  }

  function updateBrowseCount(total, shown) {
    var chip = els.browseCount;
    if (total === null || total === undefined) {
      chip.hidden = true;
      chip.textContent = '';
      return;
    }
    chip.hidden = false;
    if (state.filter.trim()) {
      chip.textContent = formatCount(shown) + ' of ' + formatCount(total);
    } else {
      chip.textContent = formatCount(total) + (total === 1 ? ' item' : ' items');
    }
  }

  function renderList() {
    var region = els.listRegion;
    var focusToken = captureRegionFocus(region);
    clearNode(region);
    region.removeAttribute('aria-busy');

    if (state.listStatus === 'loading' || state.listStatus === 'idle') {
      region.setAttribute('aria-busy', 'true');
      region.appendChild(buildSkeleton());
      var loadingText = el('p', 'visually-hidden', 'Loading folder…');
      region.appendChild(loadingText);
      updateBrowseCount(null);
      return;
    }

    if (state.listStatus === 'error') {
      region.appendChild(buildListError());
      updateBrowseCount(null);
      return;
    }

    var all = state.entries;
    var filtered = filteredEntries();
    updateBrowseCount(all.length, filtered.length);

    if (all.length === 0) {
      region.appendChild(buildEmptyState());
      restoreRegionFocus(region, focusToken);
      return;
    }

    if (filtered.length === 0) {
      region.appendChild(buildNoMatchState());
      restoreRegionFocus(region, focusToken);
      return;
    }

    var visibleCount = Math.min(state.entryLimit, filtered.length);
    var list = el('ul', 'entries');
    var frag = document.createDocumentFragment();
    for (var i = 0; i < visibleCount; i++) frag.appendChild(buildEntryRow(filtered[i]));
    list.appendChild(frag);
    region.appendChild(list);

    if (filtered.length > visibleCount) {
      var remaining = filtered.length - visibleCount;
      var more = el('button', 'btn btn-ghost show-more');
      more.type = 'button';
      more.textContent = 'Show ' + formatCount(Math.min(LIST_PAGE, remaining)) + ' more · ' + formatCount(remaining) + ' remaining';
      more.addEventListener('click', function () {
        var previouslyVisible = visibleCount;
        state.entryLimit += LIST_PAGE;
        renderList();
        var rows = els.listRegion.querySelectorAll('.row');
        var next = rows[previouslyVisible];
        if (next) focusEl(next);
      });
      region.appendChild(more);
    }

    if (state.listMeta && state.listMeta.truncated) region.appendChild(buildTruncNote());
    restoreRegionFocus(region, focusToken);
  }

  function buildSkeleton() {
    var wrap = el('div', 'skeleton-list');
    wrap.setAttribute('aria-hidden', 'true');
    for (var i = 0; i < 6; i++) {
      var row = el('div', 'skeleton-row');
      row.appendChild(el('span', 'sk sk-icon'));
      var main = el('span', 'sk-main');
      var titleClass = 'sk sk-line sk-line-title';
      if (i % 3 === 1) titleClass += ' sk-w-70';
      else if (i % 3 === 2) titleClass += ' sk-w-85';
      main.appendChild(el('span', titleClass));
      main.appendChild(el('span', 'sk sk-line sk-line-meta'));
      row.appendChild(main);
      row.appendChild(el('span', 'sk sk-round'));
      wrap.appendChild(row);
    }
    return wrap;
  }

  function buildListError() {
    var err = state.listError || { message: 'Something went wrong while loading this folder.', status: 0 };
    var wrap = el('div', 'state state--error');
    var iconWrap = el('div', 'state-icon state-icon--error');
    iconWrap.appendChild(svgIcon('alert'));
    var title = 'Can’t load this folder';
    if (err.status === 404) title = 'This folder isn’t on the host';
    else if (err.status === 400 || err.status === 403) title = 'Can’t open this folder';
    var heading = el('h3', 'state-title', title);
    var text = el('p', 'state-text', err.message || 'Something went wrong while loading this folder.');
    var actions = el('div', 'state-actions');

    var retry = el('button', 'btn btn-primary');
    retry.type = 'button';
    retry.id = 'retry-list-btn';
    retry.appendChild(svgIcon('refresh'));
    retry.appendChild(document.createTextNode('Try again'));
    retry.addEventListener('click', function () {
      if (!state.info) loadInfo();
      loadList(state.path);
    });
    actions.appendChild(retry);

    if (state.path) {
      var rootBtn = el('button', 'btn btn-secondary', 'Go to shared folder');
      rootBtn.type = 'button';
      rootBtn.addEventListener('click', function () { navigateTo('', { scroll: true }); });
      actions.appendChild(rootBtn);
    }

    wrap.appendChild(iconWrap);
    wrap.appendChild(heading);
    wrap.appendChild(text);
    wrap.appendChild(actions);
    return wrap;
  }

  function buildEmptyState() {
    var wrap = el('div', 'state state--empty');
    var iconWrap = el('div', 'state-icon state-icon--calm');
    iconWrap.appendChild(svgIcon('folder'));
    var heading = el('h3', 'state-title', 'This folder is empty');
    var message = 'The host hasn’t placed anything in this folder yet.';
    if (state.info && state.info.readOnly) message = 'This share is read-only, and there are no files in this folder yet.';
    else if (canUpload()) message = 'Nothing here yet. Drop files into the upload card and they’ll show up right away.';
    var text = el('p', 'state-text', message);
    wrap.appendChild(iconWrap);
    wrap.appendChild(heading);
    wrap.appendChild(text);

    if (canUpload()) {
      var actions = el('div', 'state-actions');
      var add = el('button', 'btn btn-primary');
      add.type = 'button';
      add.appendChild(svgIcon('file-plus'));
      add.appendChild(document.createTextNode('Add files'));
      add.addEventListener('click', openFilePicker);
      actions.appendChild(add);
      wrap.appendChild(actions);
    }
    return wrap;
  }

  function buildNoMatchState() {
    var wrap = el('div', 'state state--nomatch');
    var iconWrap = el('div', 'state-icon state-icon--calm');
    iconWrap.appendChild(svgIcon('search'));
    var query = state.filter.trim();
    var heading = el('h3', 'state-title', 'No matches for “' + query + '”');
    var message = 'Try a shorter word, or clear the filter to see everything in this folder.';
    if (state.listMeta && state.listMeta.truncated) {
      message = 'Nothing in the listed items matches. The host capped this folder’s listing.';
    }
    var text = el('p', 'state-text', message);
    var actions = el('div', 'state-actions');
    var clear = el('button', 'btn btn-secondary', 'Clear filter');
    clear.type = 'button';
    clear.addEventListener('click', function () { clearFilter(true); });
    actions.appendChild(clear);
    wrap.appendChild(iconWrap);
    wrap.appendChild(heading);
    wrap.appendChild(text);
    wrap.appendChild(actions);
    return wrap;
  }

  function buildTruncNote() {
    var note = el('div', 'trunc-note');
    note.appendChild(svgIcon('alert', 'icon-sm'));
    var p = el('p');
    p.textContent = 'Only the first ' + formatCount(state.entries.length) + ' items are shown. The host capped this folder’s listing.';
    note.appendChild(p);
    return note;
  }

  function buildTypeMap() {
    var defs = {
      image: { tone: 'image', icon: 'image', exts: 'jpg jpeg png gif webp heic heif avif svg bmp tif tiff raw dng cr2 nef arw' },
      video: { tone: 'video', icon: 'video', exts: 'mp4 mov m4v mkv webm avi wmv flv mpg mpeg 3gp' },
      audio: { tone: 'audio', icon: 'audio', exts: 'mp3 m4a wav flac aac ogg oga opus wma aiff' },
      archive: { tone: 'archive', icon: 'archive', exts: 'zip rar 7z tar gz bz2 xz tgz tbz2 iso dmg zst' },
      code: { tone: 'code', icon: 'code', exts: 'js mjs cjs ts tsx jsx json html htm css scss less rs py rb go java c h cc cpp hpp cs php sh bash zsh fish yml yaml toml xml sql kt swift vue svelte' },
      text: { tone: 'text', icon: 'text', exts: 'txt md markdown rtf log doc docx odt pages tex' },
      sheet: { tone: 'sheet', icon: 'sheet', exts: 'xls xlsx csv tsv ods numbers' },
      pdf: { tone: 'pdf', icon: 'file', exts: 'pdf' }
    };
    var map = {};
    var keys = Object.keys(defs);
    for (var i = 0; i < keys.length; i++) {
      var def = defs[keys[i]];
      var exts = def.exts.split(' ');
      for (var j = 0; j < exts.length; j++) {
        map[exts[j]] = { tone: def.tone, icon: def.icon };
      }
    }
    return map;
  }

  function fileType(name) {
    var dot = name.lastIndexOf('.');
    var ext = dot >= 0 ? name.slice(dot + 1).toLowerCase() : '';
    var found = TYPE_MAP[ext];
    return found || { tone: 'file', icon: 'file' };
  }

  function buildEntryRow(entry) {
    var isDir = entry.kind === 'dir';
    var fullRel = joinRel(state.path, entry.name);
    var link = el('a', 'row ' + (isDir ? 'row--dir' : 'row--file'));
    if (isDir) {
      link.href = pathToUrl(fullRel);
      link.setAttribute('data-path', fullRel);
      link.title = 'Open ' + entry.name;
    } else {
      link.href = 'api/download?path=' + encodePath(fullRel);
      link.setAttribute('download', entry.name);
      link.title = 'Download ' + entry.name;
    }

    var type = isDir ? { tone: 'folder', icon: 'folder' } : fileType(entry.name);
    var tile = el('span', 'row-icon tone-' + type.tone);
    tile.appendChild(svgIcon(type.icon));

    var main = el('span', 'row-main');
    var name = el('span', 'row-name', entry.name);
    name.title = entry.name;
    var meta = el('span', 'row-meta');
    if (isDir) {
      meta.appendChild(el('span', 'meta-kind', 'Folder'));
    } else {
      meta.appendChild(el('span', 'meta-size', formatBytes(entry.size)));
    }
    var modified = formatModified(entry.modified);
    if (modified) {
      var dot = el('span', 'meta-dot', '·');
      dot.setAttribute('aria-hidden', 'true');
      meta.appendChild(dot);
      meta.appendChild(modified);
    }
    main.appendChild(name);
    main.appendChild(meta);

    var action = el('span', 'row-action');
    action.setAttribute('aria-hidden', 'true');
    action.appendChild(svgIcon(isDir ? 'chevron-right' : 'download'));

    link.appendChild(tile);
    link.appendChild(main);
    link.appendChild(action);

    var li = el('li', 'entry');
    li.appendChild(link);

    if (!isDir && state.quick.enabled) {
      var staged = stagedIndex(fullRel) >= 0;
      var send = el('button', 'icon-btn row-send' + (staged ? ' is-staged' : ''));
      send.type = 'button';
      send.setAttribute('data-send-path', fullRel);
      send.setAttribute('data-send-name', entry.name);
      send.setAttribute('data-send-size', String(entry.size));
      send.setAttribute('aria-pressed', staged ? 'true' : 'false');
      send.setAttribute('aria-label', 'Send ' + entry.name + ' via Quick Share');
      send.title = staged ? 'In the Quick Share outbox' : 'Send via Quick Share';
      send.appendChild(svgIcon(staged ? 'check' : 'send', 'icon-sm'));
      li.appendChild(send);
    }

    return li;
  }

  /* ---------- navigation ---------- */

  function navigateTo(path, opts) {
    opts = opts || {};
    var clean = normalizePathInput(typeof path === 'string' ? path : '');
    if (clean === state.path && state.listStatus === 'ready' && !opts.force) {
      if (opts.scroll) scrollBrowseToTop();
      return;
    }
    if (!opts.fromPop) {
      var url = pathToUrl(clean);
      var current = location.pathname + location.search;
      if (url !== current) {
        try { history.pushState({ path: clean }, '', url); } catch (err) { /* ignore */ }
      }
    }
    if (refreshTimer) {
      clearTimeout(refreshTimer);
      refreshTimer = 0;
    }
    refreshAgain = false;
    state.path = clean;
    state.filter = '';
    els.filter.value = '';
    updateFilterClear();
    state.entryLimit = LIST_PAGE;
    state.listStatus = 'loading';
    state.listError = null;
    state.entries = [];
    state.listMeta = null;
    state.listSeq += 1;
    renderCrumbs();
    renderHero();
    renderList();
    updateUploadTarget();
    renderQueue();
    loadList(clean);
    if (opts.scroll !== false) scrollBrowseToTop();
  }

  function scrollBrowseToTop() {
    if (!els.browseCard) return;
    var rect = els.browseCard.getBoundingClientRect();
    if (rect.top < 0) {
      var top = Math.max(0, rect.top + window.pageYOffset - 10);
      try {
        window.scrollTo({ top: top, behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
      } catch (err) {
        window.scrollTo(0, top);
      }
    }
  }

  function clearFilter(focus) {
    state.filter = '';
    els.filter.value = '';
    state.entryLimit = LIST_PAGE;
    updateFilterClear();
    renderList();
    if (focus) focusEl(els.filter);
    announce('Filter cleared.');
  }

  function updateFilterClear() {
    els.filterClear.hidden = els.filter.value.length === 0;
  }

  function onFilterInput() {
    state.filter = els.filter.value;
    state.entryLimit = LIST_PAGE;
    updateFilterClear();
    renderList();
    clearTimeout(filterTimer);
    filterTimer = window.setTimeout(announceFilter, 450);
  }

  function announceFilter() {
    if (state.listStatus !== 'ready') return;
    var query = state.filter.trim();
    if (!query) {
      announce('Filter cleared. Showing ' + formatCount(state.entries.length) + ' items.');
      return;
    }
    var count = filteredEntries().length;
    announce(formatCount(count) + (count === 1 ? ' item matches ' : ' items match ') + '“' + query + '”.');
  }

  /* ---------- upload card ---------- */

  function uploadHintText() {
    var info = state.info;
    if (!info) {
      if (state.infoStatus === 'error') return 'Uploads are unavailable until the host can be reached.';
      return 'Checking whether uploads are allowed…';
    }
    if (info.readOnly) return 'This share is read-only — uploads are disabled by the host.';
    var parts = [];
    parts.push(info.maxUpload !== null ? 'Up to ' + formatBytes(info.maxUpload) + ' per file' : 'No per-file size limit');
    parts.push(info.includeHidden ? 'Dotfiles included' : 'Hidden files skipped');
    parts.push('One file at a time');
    return parts.join(' · ');
  }

  function updateUploadTarget() {
    var label = destDisplay(state.path);
    els.uploadTargetText.textContent = label;
    els.uploadTarget.title = state.path
      ? 'Uploads are sent to ' + state.path + ' inside the shared folder'
      : 'Uploads are sent to the top level of the shared folder';
  }

  function renderUploadCard() {
    var info = state.info;
    var enabled = canUpload();
    var readonly = !!(info && info.readOnly);
    var pending = !info && state.infoStatus !== 'error';
    var failed = !info && state.infoStatus === 'error';

    els.uploadCard.classList.toggle('is-readonly', readonly);
    els.uploadCard.classList.toggle('is-pending', pending);
    els.uploadCard.classList.toggle('is-disabled', !enabled);
    els.dropzone.setAttribute('aria-disabled', enabled ? 'false' : 'true');

    var iconName = 'upload';
    if (!enabled) iconName = readonly ? 'lock' : failed ? 'alert' : 'upload';
    applyIcon(els.dropzoneIconUse, iconName);

    var title = 'Drop files or folders here';
    var sub = 'or tap to choose files';
    if (!enabled) {
      if (readonly) {
        title = 'Uploads are off';
        sub = 'This share is read-only';
      } else if (pending) {
        title = 'Checking share…';
        sub = 'One moment';
      } else {
        title = 'Uploads unavailable';
        sub = 'Waiting for the host';
      }
    }
    els.dropzoneTitle.textContent = title;
    els.dropzoneSub.textContent = sub;
    els.addFilesBtn.disabled = !enabled;
    els.addFolderBtn.disabled = !enabled;
    els.uploadHint.textContent = uploadHintText();
    updateUploadTarget();
  }

  function explainUploadsOff() {
    if (!state.info) {
      if (state.infoStatus === 'error') {
        toast('Uploads are unavailable until the page can reach the host.', 'error');
      } else {
        toast('Share details are still loading. Try again in a moment.', 'info');
      }
      return;
    }
    if (state.info.readOnly) {
      toast('This share is read-only — uploads are disabled by the host.', 'info');
      return;
    }
    toast('Uploads aren’t available right now.', 'error');
  }

  function openFilePicker() {
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    try {
      els.fileInput.click();
    } catch (err) {
      toast('Couldn’t open the file picker. Try dragging files instead.', 'error');
    }
  }

  function openFolderPicker() {
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    try {
      els.folderInput.click();
    } catch (err) {
      toast('Couldn’t open the folder picker. Try dragging a folder instead.', 'error');
    }
  }

  function enqueueInputFiles(useRelative) {
    var input = useRelative ? els.folderInput : els.fileInput;
    var raw = input.files;
    var files = [];
    if (raw) {
      for (var i = 0; i < raw.length; i++) files.push(raw[i]);
    }
    try { input.value = ''; } catch (err) { /* ignore */ }
    if (!files.length) return;
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    var list = [];
    for (var j = 0; j < files.length; j++) {
      var file = files[j];
      var relPath = useRelative ? (file.webkitRelativePath || file.name) : file.name;
      list.push({ file: file, relPath: relPath });
    }
    enqueueFiles(list, {});
  }

  function enqueueFiles(files, opts) {
    opts = opts || {};
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    var info = state.info;
    var includeHidden = !!info.includeHidden;
    var limit = info.maxUpload;
    var dest = state.path;
    var skipped = opts.skipped ? opts.skipped.slice() : [];
    var added = 0;
    var tooLarge = 0;

    for (var i = 0; i < files.length; i++) {
      var item = files[i];
      var file = item && item.file;
      if (!file) continue;
      var rawRel = typeof item.relPath === 'string' && item.relPath ? item.relPath : (file.name || '');
      var segments = rawRel.split('/').filter(function (seg) {
        return seg.length > 0 && seg !== '.';
      });
      if (segments.length === 0 || segments.some(function (seg) { return seg === '..'; })) {
        skipped.push(rawRel || file.name || 'unknown');
        continue;
      }
      var blocked = segments.some(function (seg) {
        return isReservedName(seg) || (!includeHidden && isDotName(seg));
      });
      if (blocked) {
        skipped.push(segments.join('/'));
        continue;
      }
      var relPath = segments.join('/');
      var baseName = segments[segments.length - 1];
      var size = typeof file.size === 'number' && isFinite(file.size) && file.size >= 0 ? file.size : 0;
      var queueItem = {
        id: ++state.uploadSeq,
        file: file,
        relPath: relPath,
        baseName: baseName,
        destPath: dest,
        size: size,
        status: 'queued',
        loaded: 0,
        total: size,
        progress: 0,
        speed: 0,
        error: null,
        result: null,
        xhr: null,
        cancelRequested: false,
        nodes: null,
        raf: 0,
        lastT: 0,
        lastLoaded: 0
      };
      if (typeof limit === 'number' && isFinite(limit) && limit >= 0 && size > limit) {
        queueItem.status = 'error';
        queueItem.error = {
          message: 'Too large — ' + formatBytes(size) + ' is over the ' + formatBytes(limit) + ' per-file limit.',
          retryable: false
        };
        tooLarge += 1;
      }
      state.uploads.push(queueItem);
      added += 1;
    }

    if (skipped.length) {
      setSkipNote(skipped);
      toast('Skipped ' + formatCount(skipped.length) + (skipped.length === 1 ? ' hidden or reserved item' : ' hidden or reserved items') + '.', 'info');
    }

    if (added === 0) {
      if (!skipped.length) toast('No uploadable files were found.', 'info');
      renderQueue();
      return;
    }

    renderQueue();
    var destLabel = destDisplay(dest);
    var message = formatCount(added) + (added === 1 ? ' file' : ' files') + ' added to the upload queue for ' + destLabel + '.';
    if (tooLarge) {
      message += ' ' + formatCount(tooLarge) + (tooLarge === 1 ? ' file is' : ' files are') + ' over the ' + formatBytes(limit) + ' limit.';
    }
    announce(message);
    if (tooLarge) {
      toast(formatCount(tooLarge) + (tooLarge === 1 ? ' file is' : ' files are') + ' over the ' + formatBytes(limit) + ' per-file limit and won’t be uploaded.', 'error');
    }
    pumpQueue();
  }

  function setSkipNote(names) {
    state.skipped = names.slice();
    els.skipNote.hidden = false;
    var shown = names.slice(0, 4);
    var text = 'Skipped ' + formatCount(names.length) + (names.length === 1 ? ' hidden or reserved item: ' : ' hidden or reserved items: ') + shown.join(', ');
    if (names.length > shown.length) text += ' and ' + formatCount(names.length - shown.length) + ' more';
    els.skipNoteText.textContent = text;
  }

  /* ---------- upload queue rendering ---------- */

  function queueSummaryText(uploads) {
    var counts = { uploading: 0, queued: 0, done: 0, error: 0, canceled: 0 };
    for (var i = 0; i < uploads.length; i++) {
      var status = uploads[i].status;
      if (Object.prototype.hasOwnProperty.call(counts, status)) counts[status] += 1;
    }
    var parts = [];
    if (counts.uploading) parts.push(counts.uploading + ' uploading');
    if (counts.queued) parts.push(counts.queued + ' waiting');
    if (counts.done) parts.push(counts.done + ' done');
    if (counts.error) parts.push(counts.error + ' failed');
    if (counts.canceled) parts.push(counts.canceled + ' canceled');
    return parts.join(' · ');
  }

  function captureQueueFocus() {
    var active = document.activeElement;
    if (!active || !els.queue.contains(active)) return null;
    var action = active.getAttribute ? active.getAttribute('data-action') : '';
    if (!action) return null;
    var li = closestEl(active, '.qitem');
    return { id: li ? li.getAttribute('data-id') : '', action: action };
  }

  function restoreQueueFocus(token) {
    if (!token) return;
    var target = null;
    if (token.id) {
      var li = els.queue.querySelector('.qitem[data-id="' + token.id + '"]');
      if (li) target = li.querySelector('button[data-action="' + token.action + '"]');
      if (!target && li) target = li.querySelector('.qitem-actions button');
    } else if (token.action === 'more') {
      target = els.queue.querySelector('.queue-more');
    }
    if (target) focusEl(target);
  }

  function renderQueue() {
    var uploads = state.uploads;
    els.queueHead.hidden = uploads.length === 0;
    var finished = 0;
    for (var i = 0; i < uploads.length; i++) {
      if (uploads[i].status === 'done' || uploads[i].status === 'canceled') finished += 1;
    }
    els.clearCompletedBtn.hidden = finished === 0;
    els.clearCompletedBtn.disabled = finished === 0;
    els.queueSummary.textContent = queueSummaryText(uploads);

    var focusToken = captureQueueFocus();
    clearNode(els.queue);
    var visible = uploads.slice(0, state.queueLimit);
    var frag = document.createDocumentFragment();
    for (var j = 0; j < visible.length; j++) frag.appendChild(buildQueueItem(visible[j]));

    if (uploads.length > visible.length) {
      var remaining = uploads.length - visible.length;
      var li = el('li', 'queue-more-li');
      var more = el('button', 'btn btn-quiet queue-more');
      more.type = 'button';
      more.setAttribute('data-action', 'more');
      more.textContent = 'Show ' + formatCount(Math.min(QUEUE_PAGE, remaining)) + ' more · ' + formatCount(remaining) + ' remaining';
      more.addEventListener('click', function () {
        state.queueLimit += QUEUE_PAGE;
        renderQueue();
        var next = els.queue.querySelector('.queue-more');
        if (next) focusEl(next);
      });
      li.appendChild(more);
      frag.appendChild(li);
    }

    els.queue.appendChild(frag);
    for (var k = 0; k < uploads.length; k++) {
      if (uploads[k].status === 'uploading' && uploads[k].nodes) updateProgressUI(uploads[k]);
    }
    restoreQueueFocus(focusToken);
  }

  function queueActionButton(action, iconName, label) {
    var button = el('button', 'icon-btn icon-btn-sm');
    button.type = 'button';
    button.setAttribute('data-action', action);
    button.setAttribute('aria-label', label);
    button.title = label;
    button.appendChild(svgIcon(iconName, 'icon-sm'));
    return button;
  }

  function buildQueueItem(item) {
    var li = el('li', 'qitem qitem--' + item.status);
    li.setAttribute('data-id', String(item.id));

    var top = el('div', 'qitem-top');
    var type = fileType(item.baseName);
    var tile = el('span', 'qitem-icon tone-' + type.tone);
    tile.appendChild(svgIcon(type.icon));

    var main = el('div', 'qitem-main');
    var name = el('div', 'qitem-name', item.relPath);
    name.title = item.relPath;
    var meta = el('div', 'qitem-meta');
    meta.appendChild(el('span', 'qitem-size', formatBytes(item.size)));
    if (item.destPath !== state.path) {
      var dot = el('span', 'meta-dot', '·');
      dot.setAttribute('aria-hidden', 'true');
      meta.appendChild(dot);
      var dest = el('span', 'qitem-dest');
      dest.appendChild(svgIcon('arrow-right', 'icon-xs'));
      dest.appendChild(document.createTextNode(destDisplay(item.destPath)));
      dest.title = 'Uploading to ' + destDisplay(item.destPath) + ' (chosen when this file was added)';
      meta.appendChild(dest);
    }
    main.appendChild(name);
    main.appendChild(meta);

    var actions = el('div', 'qitem-actions');
    if (item.status === 'uploading' || item.status === 'queued') {
      actions.appendChild(queueActionButton('cancel', 'x', 'Cancel upload of ' + item.relPath));
    } else if (item.status === 'error') {
      if (item.error && item.error.retryable) {
        actions.appendChild(queueActionButton('retry', 'retry', 'Retry upload of ' + item.relPath));
      }
      actions.appendChild(queueActionButton('remove', 'trash', 'Remove ' + item.relPath + ' from the queue'));
    } else if (item.status === 'canceled') {
      actions.appendChild(queueActionButton('retry', 'retry', 'Retry upload of ' + item.relPath));
      actions.appendChild(queueActionButton('remove', 'trash', 'Remove ' + item.relPath + ' from the queue'));
    } else if (item.status === 'done') {
      actions.appendChild(queueActionButton('remove', 'trash', 'Remove ' + item.relPath + ' from the upload list'));
    }
    top.appendChild(tile);
    top.appendChild(main);
    top.appendChild(actions);
    li.appendChild(top);

    var bar = null;
    var statusText = null;
    if (item.status === 'uploading' || item.status === 'queued') {
      bar = document.createElement('progress');
      bar.className = 'qbar';
      bar.max = 100;
      bar.value = item.status === 'uploading' ? Math.max(0, Math.min(100, item.progress || 0)) : 0;
      bar.setAttribute('aria-hidden', 'true');
      li.appendChild(bar);
    }

    var status = el('div', 'qitem-status');
    if (item.status === 'uploading') {
      status.classList.add('is-uploading');
      statusText = el('span', 'qitem-status-text', progressText(item));
      status.appendChild(statusText);
    } else if (item.status === 'queued') {
      status.classList.add('is-queued');
      status.appendChild(el('span', 'qitem-status-text', 'Waiting to upload'));
    } else if (item.status === 'done') {
      status.classList.add('is-done');
      status.appendChild(svgIcon('check', 'icon-sm'));
      var doneText = 'Uploaded';
      if (item.result && item.result.renamed) {
        doneText = 'Uploaded as “' + item.result.name + '” — the original name was taken';
      }
      status.appendChild(el('span', 'qitem-status-text', doneText));
    } else if (item.status === 'error') {
      status.classList.add('is-error');
      status.appendChild(svgIcon('alert', 'icon-sm'));
      status.appendChild(el('span', 'qitem-status-text', (item.error && item.error.message) || 'Upload failed.'));
    } else if (item.status === 'canceled') {
      status.classList.add('is-canceled');
      status.appendChild(el('span', 'qitem-status-text', 'Upload canceled'));
    }
    li.appendChild(status);

    item.nodes = { bar: bar, statusText: statusText };
    return li;
  }

  function progressText(item) {
    var total = item.total || item.size || 0;
    var progress = Math.max(0, Math.min(100, item.progress || 0));
    if (total <= 0) return 'Uploading…';
    if (item.loaded >= total) return 'Finishing…';
    var text = Math.round(progress) + '% · ' + formatBytes(item.loaded) + ' of ' + formatBytes(total);
    var speed = formatSpeed(item.speed);
    if (speed) text += ' · ' + speed;
    return text;
  }

  function updateProgressUI(item) {
    var nodes = item.nodes;
    if (!nodes) return;
    if (nodes.bar) nodes.bar.value = Math.max(0, Math.min(100, item.progress || 0));
    if (nodes.statusText) nodes.statusText.textContent = progressText(item);
  }

  function scheduleProgressUpdate(item) {
    if (item.raf) return;
    item.raf = window.requestAnimationFrame(function () {
      item.raf = 0;
      if (item.status === 'uploading') updateProgressUI(item);
    });
  }

  /* ---------- upload transport ---------- */

  function findQueued() {
    for (var i = 0; i < state.uploads.length; i++) {
      if (state.uploads[i].status === 'queued') return state.uploads[i];
    }
    return null;
  }

  function pumpQueue() {
    if (state.activeUpload) return;
    var next = findQueued();
    if (next) startUpload(next);
    else reportBatch();
  }

  function startUpload(item) {
    if (!canUpload()) {
      item.status = 'error';
      item.error = { message: 'Uploads are disabled for this share right now.', retryable: false };
      renderQueue();
      window.setTimeout(pumpQueue, 0);
      return;
    }
    var info = state.info;
    var limit = info ? info.maxUpload : null;
    if (typeof limit === 'number' && isFinite(limit) && limit >= 0 && item.size > limit) {
      item.status = 'error';
      item.error = {
        message: 'Too large — ' + formatBytes(item.size) + ' is over the ' + formatBytes(limit) + ' per-file limit.',
        retryable: false
      };
      renderQueue();
      window.setTimeout(pumpQueue, 0);
      return;
    }

    state.activeUpload = item;
    item.status = 'uploading';
    item.loaded = 0;
    item.total = item.size;
    item.progress = 0;
    item.speed = 0;
    item.error = null;
    item.result = null;
    item.cancelRequested = false;
    item.lastT = nowMs();
    item.lastLoaded = 0;
    renderQueue();

    var fullPath = joinRel(item.destPath, item.relPath);
    var url = 'api/upload?path=' + encodePath(fullPath);
    var xhr;
    try {
      xhr = new XMLHttpRequest();
    } catch (err) {
      item.status = 'error';
      item.error = { message: 'Uploads aren’t supported by this browser.', retryable: false };
      finishActive(item);
      return;
    }
    item.xhr = xhr;
    try {
      xhr.open('PUT', url, true);
    } catch (err2) {
      item.xhr = null;
      item.status = 'error';
      item.error = { message: 'Couldn’t start the upload in this browser.', retryable: false };
      finishActive(item);
      return;
    }
    try { xhr.setRequestHeader('Content-Type', 'application/octet-stream'); } catch (err3) { /* ignore */ }

    xhr.upload.addEventListener('progress', function (event) {
      if (item.xhr !== xhr) return;
      var total = event.lengthComputable && event.total > 0 ? event.total : item.size;
      item.total = total;
      item.loaded = event.loaded;
      item.progress = total > 0 ? Math.min(100, (event.loaded / total) * 100) : 0;
      var now = nowMs();
      var elapsed = now - (item.lastT || now);
      if (elapsed >= 150) {
        var instant = (event.loaded - item.lastLoaded) / (elapsed / 1000);
        if (isFinite(instant) && instant >= 0) {
          item.speed = item.speed > 0 ? item.speed * 0.65 + instant * 0.35 : instant;
        }
        item.lastT = now;
        item.lastLoaded = event.loaded;
      }
      scheduleProgressUpdate(item);
    });

    xhr.addEventListener('load', function () {
      if (item.xhr !== xhr) return;
      item.xhr = null;
      try {
        if (xhr.status >= 200 && xhr.status < 300) {
          var data = null;
          try { data = xhr.responseText ? JSON.parse(xhr.responseText) : null; } catch (err) { data = null; }
          handleUploadSuccess(item, data);
        } else {
          handleUploadFailure(item, {
            message: extractUploadError(xhr),
            retryable: xhr.status === 0 || xhr.status === 408 || xhr.status === 429 || xhr.status >= 500,
            status: xhr.status
          });
        }
      } catch (err2) {
        handleUploadFailure(item, { message: 'Something went wrong while finishing the upload.', retryable: true, status: 0 });
      } finally {
        finishActive(item);
      }
    });

    xhr.addEventListener('error', function () {
      if (item.xhr !== xhr) return;
      item.xhr = null;
      handleUploadFailure(item, {
        message: 'Network error — check that this device is still on the same network as the host.',
        retryable: true,
        status: 0
      });
      finishActive(item);
    });

    xhr.addEventListener('abort', function () {
      if (item.xhr !== xhr) return;
      item.xhr = null;
      handleUploadCanceled(item);
      finishActive(item);
    });

    try {
      xhr.send(item.file);
    } catch (err4) {
      item.xhr = null;
      handleUploadFailure(item, { message: 'Couldn’t send the file. Try again.', retryable: true, status: 0 });
      finishActive(item);
    }
  }

  function finishActive(item) {
    if (state.activeUpload !== item) return;
    state.activeUpload = null;
    item.xhr = null;
    if (item.raf) {
      try { window.cancelAnimationFrame(item.raf); } catch (err) { /* ignore */ }
      item.raf = 0;
    }
    var next = findQueued();
    if (next) {
      startUpload(next);
      return;
    }
    renderQueue();
    reportBatch();
  }

  function handleUploadSuccess(item, data) {
    var d = data && typeof data === 'object' ? data : {};
    var finalName = typeof d.name === 'string' && d.name ? d.name : item.baseName;
    var finalPath = typeof d.path === 'string' && d.path ? d.path : joinRel(item.destPath, item.relPath);
    var renamed = d.renamed === true || finalName !== item.baseName;
    var size = typeof d.size === 'number' && isFinite(d.size) && d.size >= 0 ? d.size : item.size;
    item.status = 'done';
    item.progress = 100;
    item.loaded = item.size;
    item.speed = 0;
    item.error = null;
    item.result = { name: finalName, path: finalPath, renamed: renamed, size: size };

    state.batch.done += 1;
    state.batch.bytes += size;
    if (state.batch.dests.indexOf(item.destPath) === -1) state.batch.dests.push(item.destPath);

    var destLabel = destDisplay(item.destPath);
    if (renamed) {
      toast('“' + item.baseName + '” was already taken — saved as “' + finalName + '”.', 'info');
      announce('Uploaded ' + item.relPath + ' to ' + destLabel + ' as ' + finalName + ', because that name was already taken.');
    } else {
      announce('Uploaded ' + item.relPath + ' to ' + destLabel + '.');
    }
    if (item.destPath === state.path) scheduleListRefresh();
  }

  function handleUploadFailure(item, error) {
    item.status = 'error';
    item.error = error;
    item.speed = 0;
    toast('Couldn’t upload “' + item.baseName + '”: ' + error.message, 'error');
    announce('Upload failed for ' + item.relPath + '. ' + error.message);
  }

  function handleUploadCanceled(item) {
    item.status = 'canceled';
    item.error = null;
    item.speed = 0;
    item.progress = 0;
    item.loaded = 0;
    announce('Canceled upload of ' + item.relPath + '.');
  }

  function extractUploadError(xhr) {
    var message = '';
    try {
      if (xhr.responseText) {
        var data = JSON.parse(xhr.responseText);
        if (data && typeof data.error === 'string' && data.error) message = data.error;
      }
    } catch (err) {
      message = '';
    }
    if (message) return message;
    if (xhr.status === 413) return 'The file is larger than the host’s upload limit.';
    if (xhr.status === 403) return 'The host refused the upload — this share may be read-only.';
    if (xhr.status === 404) return 'The share is no longer available on the host.';
    if (xhr.status === 400) return 'The host rejected this file name or path.';
    if (xhr.status >= 500) return 'The host couldn’t save the file (HTTP ' + xhr.status + ').';
    return 'The host returned an error (HTTP ' + xhr.status + ').';
  }

  function reportBatch() {
    if (state.activeUpload || findQueued()) return;
    var batch = state.batch;
    if (!batch || batch.done <= 0) return;
    var labels = [];
    for (var i = 0; i < batch.dests.length; i++) labels.push(destDisplay(batch.dests[i]));
    toast('Uploaded ' + formatCount(batch.done) + (batch.done === 1 ? ' file' : ' files') + ' (' + formatBytes(batch.bytes) + ') to ' + labels.join(', ') + '.', 'success');
    state.batch = { done: 0, bytes: 0, dests: [] };
  }

  function cancelUpload(item) {
    if (item.status === 'queued') {
      item.status = 'canceled';
      item.progress = 0;
      renderQueue();
      announce('Canceled upload of ' + item.relPath + '.');
      pumpQueue();
      return;
    }
    if (item.status !== 'uploading') return;
    var xhr = item.xhr;
    item.cancelRequested = true;
    item.xhr = null;
    if (xhr) {
      try { xhr.abort(); } catch (err) { /* ignore */ }
    }
    handleUploadCanceled(item);
    finishActive(item);
  }

  function retryUpload(item) {
    if (item.status !== 'error' && item.status !== 'canceled') return;
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    var limit = state.info.maxUpload;
    if (typeof limit === 'number' && isFinite(limit) && limit >= 0 && item.size > limit) {
      item.status = 'error';
      item.error = {
        message: 'Too large — ' + formatBytes(item.size) + ' is over the ' + formatBytes(limit) + ' per-file limit.',
        retryable: false
      };
      renderQueue();
      return;
    }
    item.status = 'queued';
    item.error = null;
    item.result = null;
    item.progress = 0;
    item.loaded = 0;
    item.speed = 0;
    item.cancelRequested = false;
    renderQueue();
    announce('Retrying ' + item.relPath + '.');
    pumpQueue();
  }

  function removeUpload(item) {
    if (item.status === 'uploading') return;
    var index = state.uploads.indexOf(item);
    if (index === -1) return;
    state.uploads.splice(index, 1);
    if (state.uploads.length <= QUEUE_PAGE) state.queueLimit = QUEUE_PAGE;
    renderQueue();
    pumpQueue();
  }

  function clearCompleted() {
    var hadFocus = document.activeElement === els.clearCompletedBtn;
    var remaining = [];
    var removed = 0;
    for (var i = 0; i < state.uploads.length; i++) {
      var item = state.uploads[i];
      if (item.status === 'done' || item.status === 'canceled') {
        removed += 1;
      } else {
        remaining.push(item);
      }
    }
    if (!removed) return;
    state.uploads = remaining;
    if (state.uploads.length <= QUEUE_PAGE) state.queueLimit = QUEUE_PAGE;
    renderQueue();
    announce('Cleared ' + formatCount(removed) + (removed === 1 ? ' completed upload.' : ' completed uploads.'));
    if (hadFocus) focusEl(els.dropzone);
  }

  function focusAfterQueueAction(index, action) {
    var uploads = state.uploads;
    var order = [];
    var i;
    for (i = index; i < uploads.length; i++) order.push(i);
    for (i = index - 1; i >= 0; i--) order.push(i);
    for (var k = 0; k < order.length; k++) {
      var item = uploads[order[k]];
      if (!item) continue;
      var li = els.queue.querySelector('.qitem[data-id="' + item.id + '"]');
      if (!li) continue;
      var button = li.querySelector('button[data-action="' + action + '"]');
      if (!button) button = li.querySelector('.qitem-actions button');
      if (button) {
        focusEl(button);
        return;
      }
    }
    focusEl(els.dropzone);
  }

  function onQueueClick(event) {
    var button = closestEl(event.target, 'button[data-action]');
    if (!button) return;
    var li = closestEl(button, '.qitem');
    if (!li) return;
    var id = Number(li.getAttribute('data-id'));
    var item = null;
    for (var i = 0; i < state.uploads.length; i++) {
      if (state.uploads[i].id === id) {
        item = state.uploads[i];
        break;
      }
    }
    if (!item) return;
    var action = button.getAttribute('data-action');
    var index = state.uploads.indexOf(item);
    if (action === 'cancel') {
      cancelUpload(item);
      focusAfterQueueAction(index, 'retry');
    } else if (action === 'retry') {
      retryUpload(item);
      focusAfterQueueAction(index, 'cancel');
    } else if (action === 'remove') {
      removeUpload(item);
      focusAfterQueueAction(index, 'remove');
    }
  }

  /* ---------- Quick Share send ---------- */

  var FINAL_TRANSFER_STATES = {
    finished: true,
    rejected: true,
    cancelled: true,
    disconnected: true,
    failed: true
  };

  function nonNegNumber(value) {
    return typeof value === 'number' && isFinite(value) && value >= 0 ? value : 0;
  }

  function normalizeQuickDevice(raw) {
    if (!raw || typeof raw !== 'object') return null;
    var id = typeof raw.id === 'string' ? raw.id : '';
    if (!id) return null;
    var label = typeof raw.label === 'string' ? raw.label : '';
    var name = typeof raw.name === 'string' && raw.name ? raw.name : (label || id);
    var kind = raw.kind === 'qr' || raw.kind === 'bluetooth' ? raw.kind : 'lan';
    return { id: id, name: name, label: label || name, kind: kind };
  }

  function normalizeQuickFile(raw) {
    if (!raw || typeof raw !== 'object') return null;
    var path = typeof raw.path === 'string' ? raw.path : '';
    var name = typeof raw.name === 'string' && raw.name ? raw.name : '';
    if (!name && path) {
      var parts = splitPath(path);
      name = parts.length ? parts[parts.length - 1] : path;
    }
    if (!name) return null;
    return { path: path || name, name: name, size: nonNegNumber(raw.size) };
  }

  function normalizeQuickTransfer(raw) {
    if (!raw || typeof raw !== 'object') return null;
    var stateName = typeof raw.state === 'string' && raw.state ? raw.state : 'connecting';
    var done = raw.done === true || !!FINAL_TRANSFER_STATES[stateName];
    var pin = null;
    if (raw.pin !== null && raw.pin !== undefined) {
      pin = String(raw.pin);
      if (!pin) pin = null;
    }
    var files = [];
    if (Object.prototype.toString.call(raw.files) === '[object Array]') {
      for (var i = 0; i < raw.files.length; i++) {
        var file = normalizeQuickFile(raw.files[i]);
        if (file) files.push(file);
      }
    }
    return {
      id: raw.id !== null && raw.id !== undefined ? String(raw.id) : '',
      deviceName: typeof raw.deviceName === 'string' ? raw.deviceName : '',
      label: typeof raw.label === 'string' ? raw.label : '',
      state: stateName,
      done: done,
      ok: raw.ok === true,
      pin: pin,
      files: files,
      totalBytes: nonNegNumber(raw.totalBytes),
      sentBytes: nonNegNumber(raw.sentBytes),
      error: typeof raw.error === 'string' && raw.error ? raw.error : null
    };
  }

  function normalizeQuickState(raw) {
    var r = raw && typeof raw === 'object' ? raw : {};
    var devices = [];
    if (Object.prototype.toString.call(r.devices) === '[object Array]') {
      for (var i = 0; i < r.devices.length; i++) {
        var device = normalizeQuickDevice(r.devices[i]);
        if (device) devices.push(device);
      }
    }
    return {
      available: r.available !== false,
      discovering: r.discovering === true,
      qrUrl: typeof r.qrUrl === 'string' && r.qrUrl ? r.qrUrl : null,
      devices: devices,
      transfer: normalizeQuickTransfer(r.transfer)
    };
  }

  function deviceById(id) {
    var devices = state.quick.devices;
    for (var i = 0; i < devices.length; i++) {
      if (devices[i].id === id) return devices[i];
    }
    return null;
  }

  function stagedIndex(path) {
    var staged = state.quick.staged;
    for (var i = 0; i < staged.length; i++) {
      if (staged[i].path === path) return i;
    }
    return -1;
  }

  function stagedTotal() {
    var staged = state.quick.staged;
    var total = 0;
    for (var i = 0; i < staged.length; i++) total += staged[i].size;
    return total;
  }

  function transferActive() {
    var transfer = state.quick.transfer;
    return !!(transfer && !transfer.done);
  }

  function canSend() {
    var q = state.quick;
    if (!q.enabled || !q.available) return false;
    if (!q.selectedId || !deviceById(q.selectedId)) return false;
    if (!q.staged.length) return false;
    if (transferActive()) return false;
    return true;
  }

  function syncQuickCard() {
    var q = state.quick;
    var enabled = !!(state.info && state.info.quickShare);
    var changed = enabled !== q.enabled;
    q.enabled = enabled;
    if (!els.sendCard) return;
    els.sendCard.hidden = !enabled;
    if (!enabled) {
      if (q.pollTimer) {
        clearTimeout(q.pollTimer);
        q.pollTimer = 0;
      }
      q.gen += 1;
      return;
    }
    if (changed || !q.loaded) {
      q.loaded = true;
      loadQuickState();
    }
    renderSend();
  }

  async function loadQuickState() {
    var q = state.quick;
    if (!q.enabled) return;
    q.status = 'loading';
    q.error = null;
    renderSend();
    var gen = ++q.gen;
    try {
      var data = await fetchJSON('api/quick/state', 12000);
      if (gen !== q.gen || !q.enabled) return;
      applyQuickState(data);
    } catch (err) {
      if (gen !== q.gen || !q.enabled) return;
      q.status = 'error';
      q.loaded = false;
      q.error = normalizeError(err);
      renderSend();
    }
  }

  function applyQuickState(raw) {
    var q = state.quick;
    var next = normalizeQuickState(raw);
    var prev = q.transfer;
    var hadSelection = q.selectedId;
    q.status = 'ready';
    q.available = next.available;
    q.discovering = next.discovering;
    q.qrUrl = next.qrUrl;
    if (next.qrUrl && next.qrUrl !== q.qrShownUrl) q.qrStamp += 1;
    q.qrShownUrl = next.qrUrl;
    q.devices = next.devices;
    q.transfer = next.transfer;
    if (q.selectedId && !deviceById(q.selectedId)) {
      q.selectedId = null;
      if (hadSelection) announce('The selected device is no longer nearby.');
    }
    if (prev && !prev.done && next.transfer && next.transfer.done) {
      var name = next.transfer.deviceName || next.transfer.label || 'the device';
      if (next.transfer.ok) {
        toast('Sent ' + formatCount(next.transfer.files.length) + (next.transfer.files.length === 1 ? ' file' : ' files') + ' to ' + name + '.', 'success');
      } else if (next.transfer.state === 'cancelled') {
        toast('Transfer to ' + name + ' was cancelled.', 'info');
      } else {
        toast('Transfer to ' + name + ' failed: ' + (next.transfer.error || 'the device disconnected.'), 'error');
      }
    }
    renderSend();
    scheduleQuickPoll();
  }

  function quickShouldPoll() {
    var q = state.quick;
    if (!q.enabled) return false;
    return q.discovering || transferActive();
  }

  function scheduleQuickPoll() {
    var q = state.quick;
    if (!q.enabled || q.pollTimer || q.pollInFlight || q.busy) return;
    if (!quickShouldPoll()) return;
    q.pollTimer = window.setTimeout(function () {
      q.pollTimer = 0;
      pollQuickState();
    }, 700);
  }

  async function pollQuickState() {
    var q = state.quick;
    if (!q.enabled || q.pollInFlight || q.busy || !quickShouldPoll()) return;
    q.pollInFlight = true;
    var gen = q.gen;
    try {
      var data = await fetchJSON('api/quick/state', 12000);
      if (gen === q.gen) applyQuickState(data);
    } catch (err) {
      /* keep the last known state; retry on the next poll without spamming errors */
    } finally {
      q.pollInFlight = false;
      scheduleQuickPoll();
    }
  }

  async function quickPost(action, url, body, opts) {
    var q = state.quick;
    if (q.busy) return false;
    opts = opts || {};
    q.busy = true;
    q.action = action;
    q.error = null;
    renderSend();
    var gen = ++q.gen;
    try {
      var data = await fetchJSON(url, 20000, { method: 'POST', body: body });
      if (gen !== q.gen) return false;
      if (opts.beforeApply) opts.beforeApply();
      applyQuickState(data);
      return true;
    } catch (err) {
      if (gen !== q.gen) return false;
      q.error = normalizeError(err);
      if (opts.toastError) toast(opts.toastError + ': ' + q.error.message, 'error');
      return false;
    } finally {
      if (gen === q.gen) {
        q.busy = false;
        q.action = '';
        renderSend();
        scheduleQuickPoll();
      }
    }
  }

  function quickDiscover() {
    if (state.quick.busy) return;
    announce('Looking for nearby devices…');
    quickPost('discover', 'api/quick/discover', undefined, { toastError: 'Couldn’t start discovery' });
  }

  function quickShowQr() {
    if (state.quick.busy) return;
    announce('Preparing a Quick Share QR code…');
    quickPost('qr', 'api/quick/qr', undefined, {
      toastError: 'Couldn’t create a QR code',
      beforeApply: function () {
        state.quick.qrStamp += 1;
        state.quick.qrSrc = '';
      }
    });
  }

  function quickStop() {
    if (state.quick.busy) return;
    announce('Stopping nearby device discovery.');
    quickPost('stop', 'api/quick/stop', undefined, { toastError: 'Couldn’t stop discovery' });
  }

  function quickCancel() {
    var q = state.quick;
    if (q.busy || !q.transfer || q.transfer.done) return;
    announce('Cancelling the transfer.');
    quickPost('cancel', 'api/quick/cancel', undefined, { toastError: 'Couldn’t cancel the transfer' });
  }

  async function quickSend() {
    var q = state.quick;
    if (!canSend() || q.busy) return;
    var device = deviceById(q.selectedId);
    var name = device ? device.name : 'the device';
    var paths = [];
    for (var i = 0; i < q.staged.length; i++) paths.push(q.staged[i].path);
    var count = paths.length;
    announce('Sending ' + formatCount(count) + (count === 1 ? ' file' : ' files') + ' to ' + name + '.');
    var ok = await quickPost('send', 'api/quick/send', { deviceId: q.selectedId, paths: paths }, {
      toastError: 'Couldn’t send files',
      beforeApply: function () {
        q.staged = [];
      }
    });
    if (!ok) return;
    var transfer = q.transfer;
    if (transfer && transfer.done && !transfer.ok) {
      toast('Transfer to ' + name + ' failed: ' + (transfer.error || 'the device didn’t accept it.'), 'error');
    } else if (transfer) {
      toast('Sending ' + formatCount(count) + (count === 1 ? ' file' : ' files') + ' to ' + name + '…', 'info');
    }
  }

  function runQuickAction(action) {
    if (action === 'discover') quickDiscover();
    else if (action === 'qr') quickShowQr();
    else if (action === 'stop') quickStop();
    else if (action === 'send') quickSend();
    else if (action === 'cancel') quickCancel();
  }

  function onSendClick(event) {
    var device = closestEl(event.target, 'button[data-device-id]');
    if (device) {
      selectDevice(device.getAttribute('data-device-id'));
      return;
    }
    var action = closestEl(event.target, 'button[data-quick-action]');
    if (action) {
      if (!action.disabled) runQuickAction(action.getAttribute('data-quick-action'));
      return;
    }
    var remove = closestEl(event.target, 'button[data-outbox-path]');
    if (remove) unstage(remove.getAttribute('data-outbox-path'));
  }

  function selectDevice(id) {
    var q = state.quick;
    var device = deviceById(id);
    if (!device || q.selectedId === id) return;
    q.selectedId = id;
    announce('Selected ' + device.name + ' for Quick Share.');
    renderSend();
  }

  function toggleStaged(path, name, size) {
    var q = state.quick;
    if (!q.enabled) return;
    var index = stagedIndex(path);
    if (index >= 0) {
      announce(name + ' is already in the Quick Share outbox.');
      return;
    }
    var bytes = nonNegNumber(size);
    q.staged.push({ path: path, name: name, size: bytes });
    announce('Staged ' + name + ' for Quick Share. ' + formatCount(q.staged.length) + (q.staged.length === 1 ? ' file' : ' files') + ' in the outbox.');
    toast('Added “' + name + '” to the Quick Share outbox.', 'info');
    renderList();
    renderSend();
  }

  function unstage(path) {
    var q = state.quick;
    var index = stagedIndex(path);
    if (index < 0) return;
    var name = q.staged[index].name;
    q.staged.splice(index, 1);
    announce('Removed ' + name + ' from the Quick Share outbox.');
    renderList();
    renderSend();
  }

  function captureSendFocus() {
    var active = document.activeElement;
    if (!active || !els.sendCard || !els.sendCard.contains(active)) return null;
    if (active.hasAttribute) {
      if (active.hasAttribute('data-device-id')) return { kind: 'device', value: active.getAttribute('data-device-id') };
      if (active.hasAttribute('data-quick-action')) return { kind: 'action', value: active.getAttribute('data-quick-action') };
      if (active.hasAttribute('data-outbox-path')) return { kind: 'outbox', value: active.getAttribute('data-outbox-path') };
    }
    return null;
  }

  function restoreSendFocus(token) {
    if (!token) return;
    var target = null;
    var nodes;
    var i;
    if (token.kind === 'device') {
      nodes = els.sendCard.querySelectorAll('button[data-device-id]');
      for (i = 0; i < nodes.length; i++) {
        if (nodes[i].getAttribute('data-device-id') === token.value) { target = nodes[i]; break; }
      }
    } else if (token.kind === 'action') {
      nodes = els.sendCard.querySelectorAll('button[data-quick-action]');
      for (i = 0; i < nodes.length; i++) {
        if (nodes[i].getAttribute('data-quick-action') === token.value) { target = nodes[i]; break; }
      }
    } else if (token.kind === 'outbox') {
      nodes = els.sendCard.querySelectorAll('button[data-outbox-path]');
      for (i = 0; i < nodes.length; i++) {
        if (nodes[i].getAttribute('data-outbox-path') === token.value) { target = nodes[i]; break; }
      }
      if (!target && nodes.length) target = nodes[0];
    }
    if (!target) {
      nodes = els.sendCard.querySelectorAll('button[data-quick-action]');
      if (nodes.length) target = nodes[0];
    }
    if (target) focusEl(target);
  }

  function kindLabel(kind) {
    if (kind === 'qr') return 'QR';
    if (kind === 'bluetooth') return 'Bluetooth';
    return 'Nearby';
  }

  function deviceStatusText() {
    var q = state.quick;
    if (q.busy) {
      if (q.action === 'discover') return 'Starting discovery…';
      if (q.action === 'qr') return 'Preparing QR code…';
      if (q.action === 'stop') return 'Stopping…';
      if (q.action === 'send') return 'Starting transfer…';
      if (q.action === 'cancel') return 'Cancelling…';
    }
    if (q.status === 'loading') return 'Checking Quick Share…';
    if (transferActive()) return 'Transfer in progress';
    if (q.transfer && q.transfer.done) return '';
    if (q.discovering) return 'Looking for devices on this network…';
    if (!q.available) return 'Quick Share is off';
    return '';
  }

  function deviceHintText() {
    var q = state.quick;
    if (q.status === 'error') return 'Quick Share status is unavailable right now. Try again.';
    if (q.status === 'loading') return 'Checking whether Quick Share is available…';
    if (!q.available) return 'Quick Share is off on the host. Turn it on there, then try again.';
    if (transferActive()) return '';
    if (q.transfer && q.transfer.done) return 'Transfer finished. Send more files or find another device.';
    if (q.discovering) {
      if (!q.devices.length) {
        if (q.qrUrl) return 'Scan the QR code with the phone, or pick a nearby device below.';
        return 'No devices yet. Open Quick Share on the other device, keep both devices on this network, and make sure it can be discovered.';
      }
      return 'Select a device, then send the files in your outbox.';
    }
    return 'Find nearby Android devices to send files with Quick Share.';
  }

  function sendButtonLabel() {
    var staged = state.quick.staged;
    if (!staged.length) return 'Send files';
    return 'Send ' + formatCount(staged.length) + (staged.length === 1 ? ' file' : ' files') + ' (' + formatBytes(stagedTotal()) + ')';
  }

  function sendActionButton(action, label, iconName, className, disabled) {
    var button = el('button', 'btn ' + className);
    button.type = 'button';
    button.setAttribute('data-quick-action', action);
    button.disabled = !!disabled;
    if (iconName) button.appendChild(svgIcon(iconName));
    button.appendChild(document.createTextNode(label));
    return button;
  }

  function buildDeviceRow(device) {
    var q = state.quick;
    var selected = q.selectedId === device.id;
    var button = el('button', 'device');
    button.type = 'button';
    button.setAttribute('data-device-id', device.id);
    button.setAttribute('aria-pressed', selected ? 'true' : 'false');
    button.title = device.label || device.name;

    var radio = el('span', 'device-radio');
    radio.setAttribute('aria-hidden', 'true');
    radio.appendChild(svgIcon('check', 'icon-xs'));

    var main = el('span', 'device-main');
    main.appendChild(el('span', 'device-name', device.name));

    var tag = el('span', 'device-tag device-tag--' + device.kind, kindLabel(device.kind));

    button.appendChild(radio);
    button.appendChild(main);
    button.appendChild(tag);
    return button;
  }

  function buildOutboxItem(item) {
    var li = el('li', 'outbox-item');
    var main = el('div', 'outbox-main');
    var name = el('span', 'outbox-name', item.name);
    name.title = item.path;
    var meta = el('span', 'outbox-meta', formatBytes(item.size) + ' · ' + item.path);
    main.appendChild(name);
    main.appendChild(meta);

    var remove = el('button', 'icon-btn outbox-remove');
    remove.type = 'button';
    remove.setAttribute('data-outbox-path', item.path);
    remove.setAttribute('aria-label', 'Remove ' + item.name + ' from the Quick Share outbox');
    remove.title = 'Remove from outbox';
    remove.appendChild(svgIcon('x', 'icon-sm'));

    li.appendChild(main);
    li.appendChild(remove);
    return li;
  }

  function renderOutbox() {
    var q = state.quick;
    var staged = q.staged;
    els.outboxMeta.hidden = staged.length === 0;
    els.outboxMeta.textContent = staged.length
      ? formatCount(staged.length) + (staged.length === 1 ? ' file' : ' files') + ' · ' + formatBytes(stagedTotal())
      : '';
    els.outboxEmpty.hidden = staged.length > 0;

    clearNode(els.outbox);
    if (!staged.length) return;
    var frag = document.createDocumentFragment();
    for (var i = 0; i < staged.length; i++) frag.appendChild(buildOutboxItem(staged[i]));
    els.outbox.appendChild(frag);
  }

  function renderDevices() {
    var q = state.quick;
    els.deviceStatus.textContent = deviceStatusText();

    clearNode(els.deviceList);
    var showList = q.discovering && q.devices.length > 0 && !q.transfer;
    els.deviceList.hidden = !showList;
    if (showList) {
      var frag = document.createDocumentFragment();
      for (var i = 0; i < q.devices.length; i++) frag.appendChild(buildDeviceRow(q.devices[i]));
      els.deviceList.appendChild(frag);
    }

    var hint = deviceHintText();
    els.deviceHint.textContent = hint;
    els.deviceHint.hidden = !hint;
    renderDeviceActions();
  }

  function renderDeviceActions() {
    var q = state.quick;
    clearNode(els.deviceActions);
    if (transferActive()) return;
    var busy = q.busy;
    var blocked = busy || !q.available || q.status === 'loading';
    if (q.transfer && q.transfer.done) {
      els.deviceActions.appendChild(sendActionButton('discover', 'Send more', 'radar', 'btn-primary', blocked));
      return;
    }
    if (q.discovering) {
      els.deviceActions.appendChild(sendActionButton('qr', 'Show QR code', 'qr', 'btn-secondary', busy || !q.available));
      els.deviceActions.appendChild(sendActionButton('stop', 'Stop', 'stop', 'btn-ghost', busy || !q.available));
      els.deviceActions.appendChild(sendActionButton('send', sendButtonLabel(), 'send', 'btn-primary', busy || !canSend()));
      return;
    }
    els.deviceActions.appendChild(sendActionButton('discover', 'Find nearby devices', 'radar', 'btn-primary', blocked));
  }

  function renderQr() {
    var q = state.quick;
    if (!els.qrBox || !els.qrImg) return;
    var show = !!q.qrUrl;
    els.qrBox.hidden = !show;
    if (!show) return;
    var src = 'api/quick/qr.svg?v=' + q.qrStamp;
    if (q.qrSrc !== src) {
      q.qrSrc = src;
      els.qrImg.src = src;
    }
  }

  function renderSendAlert() {
    var q = state.quick;
    var message = q.error && q.error.message ? q.error.message : '';
    els.sendAlert.hidden = !message;
    els.sendAlertText.textContent = message;
  }

  function transferStateText(transfer, name) {
    var count = transfer.files.length;
    var filesLabel = formatCount(count) + (count === 1 ? ' file' : ' files');
    if (transfer.state === 'connecting') return 'Connecting to ' + name + '…';
    if (transfer.state === 'waiting') return 'Waiting for ' + name + ' to accept…';
    if (transfer.state === 'sending') return 'Sending ' + filesLabel + ' to ' + name + '…';
    if (transfer.state === 'cancelling') return 'Cancelling…';
    if (transfer.state === 'finished') {
      if (transfer.ok) return 'Sent ' + filesLabel + ' to ' + name + '.';
      return transfer.error || 'The transfer finished but didn’t complete.';
    }
    if (transfer.state === 'rejected') return name + ' declined the transfer.';
    if (transfer.state === 'cancelled') return 'Transfer cancelled.';
    if (transfer.state === 'disconnected') return 'The connection to ' + name + ' dropped.';
    if (transfer.state === 'failed') return transfer.error || 'Transfer failed.';
    return 'Transferring to ' + name + '…';
  }

  function buildTransferView(transfer) {
    var root = el('div', 'transfer');

    var head = el('div', 'transfer-head');
    var iconWrap = el('span', 'transfer-icon');
    iconWrap.setAttribute('aria-hidden', 'true');
    var icon = svgIcon('zap');
    iconWrap.appendChild(icon);
    var main = el('div', 'transfer-main');
    var target = el('p', 'transfer-target');
    var stateText = el('p', 'transfer-state');
    stateText.setAttribute('role', 'status');
    stateText.setAttribute('aria-live', 'polite');
    main.appendChild(target);
    main.appendChild(stateText);
    head.appendChild(iconWrap);
    head.appendChild(main);
    root.appendChild(head);

    var pin = el('div', 'pin-callout');
    pin.hidden = true;
    pin.appendChild(svgIcon('lock', 'icon-sm'));
    var pinText = el('p');
    pin.appendChild(pinText);
    root.appendChild(pin);

    var bar = document.createElement('progress');
    bar.className = 'qbar transfer-bar';
    bar.max = 100;
    bar.value = 0;
    bar.setAttribute('role', 'progressbar');
    bar.setAttribute('aria-valuemin', '0');
    bar.setAttribute('aria-valuemax', '100');
    bar.setAttribute('aria-valuenow', '0');
    bar.setAttribute('aria-label', 'Transfer progress');
    root.appendChild(bar);

    var meta = el('div', 'transfer-meta');
    var pct = el('span', 'transfer-pct');
    var size = el('span', 'transfer-size');
    meta.appendChild(pct);
    meta.appendChild(size);
    root.appendChild(meta);

    var files = el('ul', 'transfer-files');
    files.setAttribute('aria-label', 'Files in this transfer');
    for (var i = 0; i < transfer.files.length; i++) {
      var file = transfer.files[i];
      var li = el('li', 'transfer-file');
      var fileName = el('span', 'transfer-file-name', file.name);
      fileName.title = file.path || file.name;
      li.appendChild(fileName);
      li.appendChild(el('span', 'transfer-file-size', formatBytes(file.size)));
      files.appendChild(li);
    }
    root.appendChild(files);

    var actions = el('div', 'transfer-actions');
    var cancel = el('button', 'btn btn-secondary');
    cancel.type = 'button';
    cancel.setAttribute('data-quick-action', 'cancel');
    cancel.appendChild(svgIcon('x'));
    var cancelText = document.createTextNode('Cancel transfer');
    cancel.appendChild(cancelText);
    actions.appendChild(cancel);
    root.appendChild(actions);

    return {
      id: transfer.id,
      root: root,
      iconUse: icon.querySelector('use'),
      target: target,
      state: stateText,
      stateValue: '',
      pin: pin,
      pinText: pinText,
      bar: bar,
      pct: pct,
      size: size,
      cancel: cancel,
      cancelText: cancelText
    };
  }

  function updateTransferView(view, transfer) {
    var name = transfer.deviceName || transfer.label || 'the device';
    view.target.textContent = name;

    var text = transferStateText(transfer, name);
    if (view.stateValue !== text) {
      view.stateValue = text;
      view.state.textContent = text;
    }
    var stateClass = 'transfer-state';
    if (transfer.done) {
      if (transfer.ok) stateClass += ' is-ok';
      else if (transfer.state === 'cancelled') stateClass += ' is-muted';
      else stateClass += ' is-error';
    }
    view.state.className = stateClass;

    if (transfer.pin) {
      view.pin.hidden = false;
      clearNode(view.pinText);
      view.pinText.appendChild(document.createTextNode('Check this PIN on the phone: '));
      view.pinText.appendChild(el('strong', null, String(transfer.pin)));
    } else {
      view.pin.hidden = true;
    }

    var total = transfer.totalBytes;
    var sent = transfer.sentBytes;
    if (total > 0 && sent > total) sent = total;
    var percent;
    if (total > 0) percent = Math.max(0, Math.min(100, Math.round((sent / total) * 100)));
    else percent = transfer.done && transfer.ok ? 100 : 0;
    if (transfer.done && transfer.ok) percent = 100;
    view.bar.value = percent;
    view.bar.setAttribute('aria-valuenow', String(percent));
    view.pct.textContent = percent + '%';
    view.size.textContent = total > 0
      ? formatBytes(sent) + ' of ' + formatBytes(total)
      : formatBytes(sent) + ' sent';

    var cancelling = transfer.state === 'cancelling';
    view.cancel.hidden = transfer.done;
    view.cancel.disabled = cancelling || state.quick.busy;
    view.cancelText.nodeValue = cancelling ? 'Cancelling…' : 'Cancel transfer';

    var iconName = transfer.done
      ? (transfer.ok ? 'check' : (transfer.state === 'cancelled' ? 'x' : 'alert'))
      : 'zap';
    applyIcon(view.iconUse, iconName);
  }

  function renderTransfer() {
    var q = state.quick;
    var transfer = q.transfer;
    if (!els.transferRegion) return;
    if (!transfer) {
      els.transferRegion.hidden = true;
      if (transferView) {
        clearNode(els.transferRegion);
        transferView = null;
      }
      return;
    }
    if (!transferView || transferView.id !== transfer.id) {
      clearNode(els.transferRegion);
      transferView = buildTransferView(transfer);
      els.transferRegion.appendChild(transferView.root);
    }
    updateTransferView(transferView, transfer);
    els.transferRegion.hidden = false;
  }

  function renderSend() {
    var q = state.quick;
    if (!els.sendCard) return;
    if (!q.enabled) {
      els.sendCard.hidden = true;
      return;
    }
    els.sendCard.hidden = false;
    var focusToken = captureSendFocus();
    renderOutbox();
    renderDevices();
    renderQr();
    renderSendAlert();
    renderTransfer();
    restoreSendFocus(focusToken);
  }

  /* ---------- drag & drop ---------- */

  function readDirectoryBatch(reader) {
    return new Promise(function (resolve) {
      try {
        reader.readEntries(function (batch) { resolve(batch || []); }, function () { resolve([]); });
      } catch (err) {
        resolve([]);
      }
    });
  }

  function fileFromEntry(entry) {
    return new Promise(function (resolve) {
      try {
        entry.file(function (file) { resolve(file || null); }, function () { resolve(null); });
      } catch (err) {
        resolve(null);
      }
    });
  }

  async function walkEntry(entry, prefix, includeHidden, files, skipped) {
    var name = '';
    try { name = entry.name || ''; } catch (err) { name = ''; }
    if (!name) return;
    var rel = prefix ? prefix + '/' + name : name;
    if (isReservedName(name) || (!includeHidden && isDotName(name))) {
      skipped.push(rel);
      return;
    }
    var isDir = false;
    var isFile = false;
    try {
      isDir = entry.isDirectory === true;
      isFile = entry.isFile === true;
    } catch (err2) { /* ignore */ }

    if (isDir) {
      var reader = null;
      try { reader = entry.createReader(); } catch (err3) { reader = null; }
      if (!reader) {
        skipped.push(rel);
        return;
      }
      while (true) {
        var batch = await readDirectoryBatch(reader);
        if (!batch || batch.length === 0) break;
        for (var i = 0; i < batch.length; i++) {
          await walkEntry(batch[i], rel, includeHidden, files, skipped);
        }
      }
      return;
    }

    if (isFile) {
      var file = await fileFromEntry(entry);
      if (file) files.push({ file: file, relPath: rel });
      else skipped.push(rel);
    }
  }

  async function collectDropSources(sources) {
    var includeHidden = !!(state.info && state.info.includeHidden);
    var files = [];
    var skipped = [];
    scanCount += 1;
    if (els.scanNote) els.scanNote.hidden = false;
    try {
      for (var i = 0; i < sources.length; i++) {
        var source = sources[i];
        if (source.file) {
          files.push({ file: source.file, relPath: source.file.name });
          continue;
        }
        if (source.entry) {
          await walkEntry(source.entry, '', includeHidden, files, skipped);
        }
      }
    } finally {
      scanCount = Math.max(0, scanCount - 1);
      if (els.scanNote && scanCount === 0) els.scanNote.hidden = true;
    }
    return { files: files, skipped: skipped };
  }

  function onDrop(event) {
    event.preventDefault();
    event.stopPropagation();
    dragDepth = 0;
    els.dropzone.classList.remove('is-dragover');
    if (!canUpload()) {
      explainUploadsOff();
      return;
    }
    var dt = event.dataTransfer;
    if (!dt) return;

    var sources = [];
    var items = dt.items;
    if (items && items.length) {
      for (var i = 0; i < items.length; i++) {
        var item = items[i];
        if (!item || item.kind !== 'file') continue;
        var entry = null;
        if (typeof item.webkitGetAsEntry === 'function') {
          try { entry = item.webkitGetAsEntry(); } catch (err) { entry = null; }
        }
        if (entry) {
          sources.push({ entry: entry });
        } else if (typeof item.getAsFile === 'function') {
          var file = item.getAsFile();
          if (file) sources.push({ file: file });
        }
      }
    }
    if (!sources.length && dt.files && dt.files.length) {
      for (var j = 0; j < dt.files.length; j++) sources.push({ file: dt.files[j] });
    }
    if (!sources.length) return;

    collectDropSources(sources).then(function (result) {
      if (!canUpload()) return;
      if (result.files.length === 0 && result.skipped.length === 0) {
        toast('No uploadable files were found in that drop.', 'info');
        return;
      }
      enqueueFiles(result.files, { skipped: result.skipped });
    }).catch(function () {
      toast('Couldn’t read the dropped files. Try the Add files button instead.', 'error');
    });
  }

  function onZoneDragEnter(event) {
    if (!hasFiles(event)) return;
    event.preventDefault();
    dragDepth += 1;
    if (canUpload()) els.dropzone.classList.add('is-dragover');
  }

  function onZoneDragOver(event) {
    if (!hasFiles(event)) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.dataTransfer) event.dataTransfer.dropEffect = canUpload() ? 'copy' : 'none';
    if (canUpload()) els.dropzone.classList.add('is-dragover');
  }

  function onZoneDragLeave(event) {
    if (!hasFiles(event)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) els.dropzone.classList.remove('is-dragover');
  }

  function onWindowDragOver(event) {
    if (!hasFiles(event)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'none';
  }

  function onWindowDrop(event) {
    if (!hasFiles(event)) return;
    event.preventDefault();
    dragDepth = 0;
    els.dropzone.classList.remove('is-dragover');
    if (canUpload()) toast('Drop files onto the upload card to send them.', 'info');
    else explainUploadsOff();
  }

  /* ---------- silent refresh after uploads ---------- */

  function scheduleListRefresh() {
    if (refreshTimer) return;
    refreshTimer = window.setTimeout(function () {
      refreshTimer = 0;
      runSilentRefresh();
    }, 220);
  }

  function runSilentRefresh() {
    if (refreshInFlight) {
      refreshAgain = true;
      return;
    }
    if (state.listStatus === 'loading') {
      refreshAgain = true;
      return;
    }
    if (state.listStatus !== 'ready') return;
    refreshInFlight = true;
    loadList(state.path, { silent: true }).then(function () {
      refreshInFlight = false;
      if (refreshAgain) {
        refreshAgain = false;
        scheduleListRefresh();
      }
    }, function () {
      refreshInFlight = false;
      if (refreshAgain) {
        refreshAgain = false;
        scheduleListRefresh();
      }
    });
  }

  /* ---------- toasts and announcements ---------- */

  function toast(message, kind) {
    var container = els.toasts;
    if (!container) return;
    while (container.children.length >= 3) container.removeChild(container.children[0]);

    var node = el('div', 'toast toast--' + (kind || 'info'));
    var iconWrap = el('span', 'toast-icon');
    iconWrap.appendChild(svgIcon(kind === 'error' ? 'alert' : kind === 'success' ? 'check' : 'info', 'icon-sm'));
    var text = el('p', 'toast-text', message);
    var close = el('button', 'toast-close');
    close.type = 'button';
    close.setAttribute('aria-label', 'Dismiss notification');
    close.appendChild(svgIcon('x', 'icon-sm'));

    var timer = 0;
    var remove = function () {
      if (node.parentNode) node.parentNode.removeChild(node);
    };
    var dismiss = function () {
      clearTimeout(timer);
      if (!node.parentNode) return;
      if (prefersReducedMotion()) {
        remove();
        return;
      }
      node.classList.add('is-leaving');
      window.setTimeout(remove, 180);
    };
    var arm = function (ms) {
      clearTimeout(timer);
      timer = window.setTimeout(dismiss, ms);
    };

    close.addEventListener('click', dismiss);
    node.addEventListener('mouseenter', function () { clearTimeout(timer); });
    node.addEventListener('mouseleave', function () { arm(3000); });
    node.addEventListener('focusin', function () { clearTimeout(timer); });
    node.addEventListener('focusout', function () { arm(3000); });

    node.appendChild(iconWrap);
    node.appendChild(text);
    node.appendChild(close);
    container.appendChild(node);
    arm(kind === 'error' ? 8000 : 5200);
  }

  function announce(message) {
    if (!els.srLive) return;
    clearTimeout(announceTimer);
    els.srLive.textContent = '';
    announceTimer = window.setTimeout(function () {
      els.srLive.textContent = message;
    }, 80);
  }

  /* ---------- events ---------- */

  function onListClick(event) {
    var send = closestEl(event.target, 'button[data-send-path]');
    if (send) {
      event.preventDefault();
      toggleStaged(
        send.getAttribute('data-send-path'),
        send.getAttribute('data-send-name') || '',
        Number(send.getAttribute('data-send-size')) || 0
      );
      return;
    }
    var link = closestEl(event.target, 'a[data-path]');
    if (!link) return;
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    var path = link.getAttribute('data-path') || '';
    if (path === state.path) {
      refreshAll();
      return;
    }
    navigateTo(path, { scroll: true });
  }

  function onCrumbsClick(event) {
    var link = closestEl(event.target, 'a[data-path]');
    if (!link) return;
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    var path = link.getAttribute('data-path') || '';
    if (path === state.path) return;
    navigateTo(path, { scroll: true });
  }

  function onBrandClick(event) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    if (state.path !== '') {
      navigateTo('', { scroll: true });
      return;
    }
    try {
      window.scrollTo({ top: 0, behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
    } catch (err) {
      window.scrollTo(0, 0);
    }
  }

  function onPopState() {
    var path = readPathFromUrl();
    if (path === state.path && state.listStatus === 'ready') return;
    navigateTo(path, { fromPop: true, force: true, scroll: false });
  }

  function onFilterKeydown(event) {
    if (event.key === 'Escape' && els.filter.value) {
      event.preventDefault();
      clearFilter(true);
    }
  }

  async function refreshAll() {
    if (els.refreshBtn.classList.contains('is-spinning')) return;
    els.refreshBtn.classList.add('is-spinning');
    els.refreshBtn.disabled = true;
    try {
      await Promise.all([
        loadInfo({ keepExisting: true }),
        loadList(state.path)
      ]);
    } finally {
      els.refreshBtn.classList.remove('is-spinning');
      els.refreshBtn.disabled = false;
    }
  }

  function bindEvents() {
    els.refreshBtn.addEventListener('click', refreshAll);

    els.heroRetry.addEventListener('click', function () {
      loadInfo();
      if (state.listStatus === 'error') loadList(state.path);
    });

    els.filter.addEventListener('input', onFilterInput);
    els.filter.addEventListener('keydown', onFilterKeydown);
    els.filterClear.addEventListener('click', function () { clearFilter(true); });

    els.listRegion.addEventListener('click', onListClick);
    els.crumbs.addEventListener('click', onCrumbsClick);
    els.brandLink.addEventListener('click', onBrandClick);

    els.dropzone.addEventListener('click', function () {
      if (!canUpload()) {
        explainUploadsOff();
        return;
      }
      openFilePicker();
    });
    els.dropzone.addEventListener('dragenter', onZoneDragEnter);
    els.dropzone.addEventListener('dragover', onZoneDragOver);
    els.dropzone.addEventListener('dragleave', onZoneDragLeave);
    els.dropzone.addEventListener('drop', onDrop);

    els.addFilesBtn.addEventListener('click', openFilePicker);
    els.addFolderBtn.addEventListener('click', openFolderPicker);
    els.fileInput.addEventListener('change', function () { enqueueInputFiles(false); });
    els.folderInput.addEventListener('change', function () { enqueueInputFiles(true); });

    els.queue.addEventListener('click', onQueueClick);
    els.clearCompletedBtn.addEventListener('click', clearCompleted);
    if (els.sendCard) els.sendCard.addEventListener('click', onSendClick);
    els.skipDismiss.addEventListener('click', function () {
      els.skipNote.hidden = true;
      state.skipped = [];
    });

    window.addEventListener('dragover', onWindowDragOver);
    window.addEventListener('drop', onWindowDrop);
    window.addEventListener('popstate', onPopState);
  }

  /* ---------- bootstrap ---------- */

  function cacheElements() {
    els.brandLink = document.getElementById('brand-link');
    els.heroTitle = document.getElementById('hero-title');
    els.heroFolder = document.getElementById('hero-folder');
    els.heroStats = document.getElementById('hero-stats');
    els.statFiles = document.getElementById('stat-files');
    els.statFilesLabel = document.getElementById('stat-files-label');
    els.statFolders = document.getElementById('stat-folders');
    els.statFoldersLabel = document.getElementById('stat-folders-label');
    els.statSize = document.getElementById('stat-size');
    els.heroRow = document.getElementById('hero-row');
    els.badgeQuickshare = document.getElementById('badge-quickshare');
    els.heroHost = document.getElementById('hero-host');
    els.heroReadonly = document.getElementById('hero-readonly');
    els.heroAlert = document.getElementById('hero-alert');
    els.heroAlertText = document.getElementById('hero-alert-text');
    els.heroRetry = document.getElementById('hero-retry');
    els.footerVersion = document.getElementById('footer-version');

    els.browseCard = document.getElementById('browse');
    els.refreshBtn = document.getElementById('refresh-btn');
    els.browseCount = document.getElementById('browse-count');
    els.crumbs = document.getElementById('crumbs');
    els.filter = document.getElementById('filter');
    els.filterClear = document.getElementById('filter-clear');
    els.listRegion = document.getElementById('list-region');

    els.uploadCard = document.getElementById('upload');
    els.uploadTarget = document.getElementById('upload-target');
    els.uploadTargetText = document.getElementById('upload-target-text');
    els.dropzone = document.getElementById('dropzone');
    els.dropzoneIconUse = document.getElementById('dropzone-icon-use');
    els.dropzoneTitle = document.getElementById('dropzone-title');
    els.dropzoneSub = document.getElementById('dropzone-sub');
    els.addFilesBtn = document.getElementById('add-files-btn');
    els.addFolderBtn = document.getElementById('add-folder-btn');
    els.uploadHint = document.getElementById('upload-hint');
    els.scanNote = document.getElementById('scan-note');
    els.skipNote = document.getElementById('skip-note');
    els.skipNoteText = document.getElementById('skip-note-text');
    els.skipDismiss = document.getElementById('skip-dismiss');
    els.queueHead = document.getElementById('queue-head');
    els.queueSummary = document.getElementById('queue-summary');
    els.clearCompletedBtn = document.getElementById('clear-completed-btn');
    els.queue = document.getElementById('queue');
    els.fileInput = document.getElementById('file-input');
    els.folderInput = document.getElementById('folder-input');

    els.sendCard = document.getElementById('send');
    els.outbox = document.getElementById('outbox');
    els.outboxMeta = document.getElementById('outbox-meta');
    els.outboxEmpty = document.getElementById('outbox-empty');
    els.deviceStatus = document.getElementById('device-status');
    els.deviceList = document.getElementById('device-list');
    els.deviceHint = document.getElementById('device-hint');
    els.qrBox = document.getElementById('qr-box');
    els.qrImg = document.getElementById('qr-img');
    els.deviceActions = document.getElementById('device-actions');
    els.sendAlert = document.getElementById('send-alert');
    els.sendAlertText = document.getElementById('send-alert-text');
    els.transferRegion = document.getElementById('transfer-region');

    els.toasts = document.getElementById('toasts');
    els.srLive = document.getElementById('sr-live');
  }

  function init() {
    cacheElements();
    if (!els.listRegion || !els.dropzone || !els.queue || !els.toasts) return;
    initFormatters();
    bindEvents();
    state.path = readPathFromUrl();
    state.infoStatus = 'loading';
    state.listStatus = 'loading';
    try {
      history.replaceState({ path: state.path }, '', location.href);
    } catch (err) {
      /* history may be unavailable in unusual embeddings */
    }
    renderCrumbs();
    renderHero();
    renderUploadCard();
    updateUploadTarget();
    updateFilterClear();
    renderQueue();
    syncQuickCard();
    loadInfo();
    loadList(state.path);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
