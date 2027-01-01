importScripts('rules.js', 'capture.js', 'handoff.js', 'i18n.js', 'media-ui.js');

const mediaByTab = new Map();
// DOM suggestions are short-lived and never persisted with request captures.
const pageSources = new Map();
const requests = new Map();
const pendingApprovals = new Map();
const tabEpochs = new Map();
const mediaNotices = new Map();
const mediaOpenings = new Map();
const pageContexts = new Map();
const inlineDismissedTabs = new Set();
const SETTING_KEYS = new Set(Object.keys(DEFAULTS));
const CAPTURE_KEYS = ['enabled', 'media', 'backend'];
const HOST = 'com.onesdm.host';
const RECOVERY_ALARM = 'ndm-next-recover';
let captureEnabled = false;
let mediaEnabled = false;
let captureRevision = 0;
let expiryTimer;
let recoveryTimer;
let mediaSequence = 0;
const MEDIA_SESSION_KEY = 'ndm-next-media-v1';
const MEDIA_TTL = 1800000;
const CONTEXT_TTL = 30000;
const invalidatedMediaTabs = new Set();
let mediaSessionTrusted = false;
let mediaDirty = false;
let mediaPersistTimer;
let mediaPersistTail = Promise.resolve();

async function settings() {
  const revision = captureRevision;
  try {
    const stored = await chrome.storage.local.get(DEFAULTS);
    if (!stored || typeof stored !== 'object' || Array.isArray(stored)) throw new Error('Settings unavailable');
    const config = { ...DEFAULTS, ...stored };
    if (revision === captureRevision) applyCaptureSettings(config);
    return config;
  } catch (error) {
    if (revision === captureRevision) {
      ++captureRevision;
      applyCaptureSettings(null);
    }
    throw error;
  }
}

function clearCapturedRequests() {
  requests.clear();
  clearTimeout(expiryTimer);
  expiryTimer = undefined;
}

function applyCaptureSettings(config) {
  captureEnabled = config?.backend === 'next' && config.enabled === true;
  mediaEnabled = config?.media === true;
  if (!captureEnabled && !mediaEnabled) clearCapturedRequests();
  if (!mediaEnabled) pageSources.clear();
  if (!mediaEnabled && mediaByTab.size) { mediaByTab.clear(); scheduleMediaPersist(); }
}

function refreshCaptureSettings() {
  ++captureRevision;
  return settings().catch(() => {});
}

let captureReady = refreshCaptureSettings();
const mediaReady = restoreMedia();

function currentMedia(entry, now = Date.now()) {
  return Number.isFinite(entry.when) && entry.when <= now && now-entry.when <= MEDIA_TTL
    && (!entry.capture || (entry.capture.when <= now && now-entry.capture.when <= MEDIA_TTL));
}
function pruneMedia() {
  for (const [tabId,entries] of mediaByTab) {
    const current=entries.filter(entry=>currentMedia(entry));
    if (current.length !== entries.length) {
      if (current.length) mediaByTab.set(tabId,current); else mediaByTab.delete(tabId);
      mediaDirty=true;
    }
  }
}
async function restoreMedia() {
  const session=chrome.storage.session;
  if (!session?.get || !session?.set) return;
  try {
    await captureReady;
    // session is trusted-only by default; explicitly retain that boundary on
    // browsers supporting access levels. Never expose replay headers to pages.
    await session.setAccessLevel?.({accessLevel:'TRUSTED_CONTEXTS'});
    mediaSessionTrusted=true;
    if (!mediaEnabled) { scheduleMediaPersist(); return; }
    const revision = captureRevision;
    const saved=(await session.get(MEDIA_SESSION_KEY))?.[MEDIA_SESSION_KEY];
    if (saved) scheduleMediaPersist(); // Rewrite away expired or invalid entries.
    if (!mediaEnabled || revision !== captureRevision || saved?.version !== 1 || !Array.isArray(saved.entries)) return;
    const tabs=new Map();
    for (const entry of saved.entries.slice(0,500)) {
      const {tabId,item,capture}=entry || {};
      if (!Number.isInteger(tabId) || tabId < 0 || !item || !currentMedia(entry)
        || !Number.isSafeInteger(entry.sequence) || entry.sequence < 1
        || typeof item.id !== 'string' || !Number.isInteger(item.frameId) || item.frameId < 0
        || !reliablePage(item.url) || !reliablePage(item.pageUrl) || invalidatedMediaTabs.has(tabId)) continue;
      if (!tabs.has(tabId)) tabs.set(tabId,await chrome.tabs.get(tabId).catch(()=>null));
      if (!mediaEnabled || revision !== captureRevision) return;
      if (invalidatedMediaTabs.has(tabId) || tabs.get(tabId)?.url !== item.pageUrl) continue;
      let replay=null;
      if (capture) {
        if (capture.tabId !== tabId || capture.url !== item.url || capture.frameId !== item.frameId
          || (capture.documentId && item.documentId && capture.documentId !== item.documentId) || !capture.headers) continue;
        replay=captureRequest({...capture,method:'GET',requestHeaders:Object.entries(capture.headers).map(([name,value])=>({name,value}))});
        if (!replay) continue;
        replay.when=capture.when;
      }
      const entries=mediaByTab.get(tabId) || [];
      if (limitedMedia([...entries, entry]).length === entries.length) continue;
      entries.push({...entry,capture:replay});mediaByTab.set(tabId,entries);
      mediaSequence=Math.max(mediaSequence,entry.sequence);
    }
  } catch {}
}
function scheduleMediaPersist() {
  mediaDirty=true;
  if (!mediaPersistTimer) {
    mediaPersistTimer=setTimeout(()=>{mediaPersistTimer=undefined;persistMedia().catch(()=>{});},150);
    mediaPersistTimer?.unref?.();
  }
}
function persistMedia() {
  clearTimeout(mediaPersistTimer);mediaPersistTimer=undefined;
  // Serialize writes and build the snapshot when each write starts, so a
  // navigation racing a pending write cannot restore the previous document.
  mediaPersistTail=mediaPersistTail.catch(()=>{}).then(async()=>{
    await mediaReady;
    pruneMedia();
    if (!mediaDirty || !mediaSessionTrusted) return;
    mediaDirty=false;
    const candidates=[...mediaByTab].flatMap(([tabId,entries])=>entries.map(entry=>({tabId,...entry})))
      .sort((a,b)=>b.sequence-a.sequence);
    const entries=[];let bytes=0;
    // Keep well below session's quota, including large authorization headers.
    for (const entry of candidates) {
      const size=JSON.stringify(entry).length*3;
      if (entries.length >= 500 || bytes+size > 4*1024*1024) continue;
      entries.push(entry);bytes+=size;
    }
    try { await chrome.storage.session.set({[MEDIA_SESSION_KEY]:{version:1,entries}}); } catch { mediaDirty=true; }
  });
  return mediaPersistTail;
}
chrome.storage.onChanged?.addListener((changes,area) => {
  if (area !== 'local' || !Object.keys(changes).some(key=>SETTING_KEYS.has(key))) return;
  const tabIds=[...mediaByTab.keys()];
  pageContexts.clear();
  if (changes.inlineMedia?.newValue === true) inlineDismissedTabs.clear();
  if (CAPTURE_KEYS.some(key => Object.hasOwn(changes, key))) {
    // Close the gate immediately, even if the storage read is delayed.
    captureEnabled = false;
    mediaEnabled = false;
    clearCapturedRequests();
    captureReady = refreshCaptureSettings();
  }
  for (const id of tabIds) notifyMedia(id);
});
function native(message) { return chrome.runtime.sendNativeMessage(HOST, message); }
function scheduleRecovery() {
  try { chrome.alarms?.create(RECOVERY_ALARM, {delayInMinutes:1}); } catch {}
  if (!recoveryTimer) {
    recoveryTimer = setTimeout(() => { recoveryTimer = undefined; handoff.recover().catch(scheduleRecovery); },3000);
    recoveryTimer?.unref?.();
  }
}
const handoff = new Handoff({native,storage:chrome.storage.local,downloads:chrome.downloads,uuid:()=>crypto.randomUUID(),onPending:scheduleRecovery});

// Existing installations retain the legacy backend. Brand-new installations
// default to the OnesDM desktop app.
chrome.runtime.onInstalled?.addListener(async ({reason}) => {
  const saved = await chrome.storage.local.get('backend');
  if (!saved.backend) await chrome.storage.local.set({backend:reason === 'install' ? 'next' : 'neatdm'});
});
chrome.runtime.onStartup?.addListener(() => { handoff.recover().catch(scheduleRecovery); });
chrome.alarms?.onAlarm.addListener(alarm => {
  if (alarm.name === RECOVERY_ALARM) handoff.recover().catch(scheduleRecovery);
});
handoff.recover().catch(() => {});

chrome.webRequest.onBeforeSendHeaders?.addListener(details => {
    // Store synchronously only after the settings for this worker were read.
    if ((!captureEnabled && !mediaEnabled) || details.initiator?.startsWith('chrome-extension://')) return;
    if (!captureEnabled && details.method !== 'GET') return;
    const now = Date.now();
    for (const [id,entry] of requests) if (now-entry.when > 120000) requests.delete(id);
    // Keep unsafe requests as markers so a simultaneous safe request for the
    // same URL cannot be mistaken for a POST or a request with custom headers.
    const capture = captureEnabled ? captureRequest(details) : null;
    const entry = capture || {requestId:details.requestId,url:details.url,tabId:details.tabId,frameId:details.frameId ?? 0,documentId:details.documentId,headers:null};
    requests.set(details.requestId,{...entry,mediaCapture:mediaEnabled ? captureRequest(details,{media:true}) : null,when:now});
    if (requests.size > 256) requests.delete(requests.keys().next().value);
    if (!expiryTimer) {
      expiryTimer = setTimeout(() => { requests.clear(); expiryTimer = undefined; },120000);
      expiryTimer?.unref?.();
    }
}, {urls:['http://*/*','https://*/*']}, ['requestHeaders','extraHeaders']);

function notifyMedia(tabId) {
  if (mediaNotices.has(tabId)) return;
  const timer=setTimeout(() => {
    mediaNotices.delete(tabId);
    try { chrome.tabs.sendMessage?.(tabId,{action:'mediaChanged'})?.catch(() => {}); } catch {}
    // Popup listeners are not tabs.
    try { chrome.runtime.sendMessage?.({action:'mediaChanged',tabId})?.catch(() => {}); } catch {}
  },150);
  timer?.unref?.();mediaNotices.set(tabId,timer);
}

function reliablePage(value) {
  try {
    const url = new URL(value);
    return ['http:','https:'].includes(url.protocol) && !url.username && !url.password ? url.href : null;
  } catch { return null; }
}

function extensionLanguage(config) {
  return extensionLocale(config.language, chrome.i18n?.getUILanguage?.());
}

function allowResource(item, config) {
  return config.media === true && !isExcluded({...item, size: undefined}, config)
    && (!config.blockedDomains?.length || !!reliablePage(item.pageUrl));
}

function limitedMedia(entries) {
  let images = 0;
  let media = 0;
  let segments = 0;
  return entries.filter(({item}) => {
    if (mediaKind(item) === 'image') return images++ < 80;
    if (isMediaSegment(item)) return segments++ < 256;
    return media++ < 50;
  });
}

async function browserContext(tabId, config, refresh) {
  if (config.backend !== 'next') return {connected: await legacyStatus(), plugins: [], pages: []};
  const epoch = tabEpochs.get(tabId);
  const tab = tabId === null ? null : await chrome.tabs.get(tabId).catch(() => null);
  const page = reliablePage(tab?.url);
  const cached = pageContexts.get(tabId);
  if (!refresh && cached?.url === page && Date.now() < cached.expires) return cached.context;
  const eligible = page && allowResource({url: page, pageUrl: page}, config);
  let response;
  try {
    response = await native({type: 'browser_context', page_url: eligible ? page : null});
    if (response?.error === 'invalid_request') response = await native({type: 'status'});
  } catch {}
  const plugins = response?.ok && Array.isArray(response.plugins) ? response.plugins : [];
  const pages = eligible && tabEpochs.get(tabId) === epoch
    ? plugins.filter(plugin => plugin.page === true).map(plugin => ({
      id: (cached?.url === page && cached.context.pages.find(entry => entry.plugin === plugin.id)?.id)
        || `page-${++mediaSequence}`,
      plugin: plugin.id,
      name: plugin.name,
      version: plugin.version,
    })) : [];
  const context = {connected: response?.ok === true, desktopVersion: response?.desktop_version,
    mediaMerge: response?.ok === true && response.media_merge === true, plugins, pages};
  if (tabEpochs.get(tabId) === epoch) pageContexts.set(tabId, {url: page, context, expires: Date.now() + CONTEXT_TTL});
  return context;
}

async function pageAuthentication(url) {
  const host = new URL(url).hostname.toLowerCase();
  const youtube = host === 'youtube.com' || host.endsWith('.youtube.com') || host === 'youtu.be';
  const domains = youtube ? ['youtube.com', 'google.com'] : [host];
  const queries = [{url}, ...domains.map(domain => ({domain}))];
  const cookies = new Map();
  let bytes = 0;
  for (const query of queries) {
    let entries;
    try { entries = await chrome.cookies.getAll(query); } catch { continue; }
    if (!Array.isArray(entries)) continue;
    for (const entry of entries) {
      const domain = typeof entry?.domain === 'string' ? entry.domain.toLowerCase() : '';
      const bare = domain.replace(/^\./, '');
      const sameSite = host === bare || host.endsWith(`.${bare}`);
      if (!sameSite && !(youtube && (bare === 'youtube.com' || bare === 'google.com'))) continue;
      if (!/^[a-z0-9.-]+$/.test(bare) || bare.startsWith('.') || bare.includes('..')
          || typeof entry.name !== 'string' || !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(entry.name)
          || typeof entry.value !== 'string' || /[\x00-\x1f\x7f]/.test(entry.value)) continue;
      const path = typeof entry.path === 'string' ? entry.path : '/';
      if (!path.startsWith('/') || /[\x00-\x1f\x7f]/.test(path)) continue;
      const key = `${domain}|${path}|${entry.name}`;
      if (cookies.has(key)) continue;
      const size = domain.length + path.length + entry.name.length + entry.value.length;
      bytes += size;
      if (size > 9000 || bytes > 262144 || cookies.size >= 512) return null;
      cookies.set(key, {
        name: entry.name, value: entry.value, domain, path,
        secure: entry.secure === true, host_only: entry.hostOnly === true,
        http_only: entry.httpOnly === true,
        expires: Number.isFinite(entry.expirationDate) ? Math.floor(entry.expirationDate) : null,
      });
    }
  }
  const headers = {};
  const agent = globalThis.navigator?.userAgent;
  if (typeof agent === 'string' && agent.length <= 1024 && /^[\x20-\x7e]+$/.test(agent)) {
    headers['user-agent'] = agent;
  }
  return {headers, cookies: [...cookies.values()]};
}

async function sendPage(tabId, id, config) {
  const cached = pageContexts.get(tabId);
  const selection = cached?.context.pages.find(page => page.id === id);
  if (!selection || config.backend !== 'next') return {ok: false, error: 'plugin_unavailable'};
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  const url = reliablePage(tab?.url);
  if (!url || tab.incognito || url !== cached.url || pageContexts.get(tabId) !== cached
      || !allowResource({url, pageUrl: url}, config)) return {ok: false, error: 'media_unavailable'};
  // Only the official page engine receives authentication for the page the user chose.
  const authentication = selection.plugin === 'yt-dlp'
    ? await pageAuthentication(url) : {headers: {}, cookies: []};
  if (authentication === null) return {ok: false, error: 'unsupported_request'};
  const current = await chrome.tabs.get(tabId).catch(() => null);
  if (reliablePage(current?.url) !== url || current.incognito || pageContexts.get(tabId) !== cached) {
    return {ok: false, error: 'media_unavailable'};
  }
  const task = {url, source_url: url, plugin: selection.plugin};
  if (Object.keys(authentication.headers).length) task.headers = authentication.headers;
  if (authentication.cookies.length) task.cookies = authentication.cookies;
  const ok = await handoff.send(task);
  return {ok, error: ok ? undefined : 'manager_unavailable'};
}

async function mediaPosters(tabId, entries) {
  const groups = new Map();
  for (const {item} of entries) {
    if (!['video', 'hls', 'dash'].includes(mediaKind(item))) continue;
    const key = item.documentId ?? item.frameId;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(item);
  }
  const posters = {};
  await Promise.all([...groups.values()].slice(0, 8).map(async items => {
    const {documentId, frameId} = items[0];
    try {
      const result = await chrome.tabs.sendMessage(tabId, {action: 'mediaPosters', items},
        documentId ? {documentId, frameId} : {frameId});
      for (const {id} of items) {
        const value = result?.[id];
        if (typeof value !== 'string') continue;
        const image = value.length < 48000 && /^data:image\/(?:png|webp);base64,[a-z0-9+/=]+$/i.test(value);
        const poster = image ? value : reliablePage(value);
        if (poster && (image || poster.length < 4096)) posters[id] = poster;
      }
    } catch {}
  }));
  return posters;
}

function browserTask(item, download, mediaCapture, originalUrl, config) {
  const captures = [...requests.values()];
  let capture = mediaCapture || findCapture(captures,item.url);
  // Redirect targets can lack an observable request capture. Replay the
  // original URL only when there is no target capture (including unsafe ones).
  // The desktop strips credentials on cross-origin redirects.
  const now = Date.now();
  if (!capture && !mediaCapture && originalUrl && originalUrl !== item.url && !captures.some(entry => entry.url === item.url && now >= entry.when && now-entry.when <= 120000)) {
    capture = findCapture(captures,originalUrl);
  }
  if (!capture) return null;
  const sourceUrl = reliablePage(item.pageUrl);
  if (config?.blockedDomains?.length) {
    // Chromium can omit the referrer even when webRequest knows the initiating
    // site. Use that origin for policy only, without adding a replay Referer.
    const initiatingPage = sourceUrl || reliablePage(capture.initiator);
    if (initiatingPage ? shouldSkip({...item,pageUrl:initiatingPage},config) : !capture.directNavigation) return null;
  }
  const filename = typeof download?.filename === 'string' ? download.filename.split(/[\\/]/).pop() : undefined;
  // Immediate replay can receive a different snapshot than the browser (for
  // example, a growing log). Verified takeover still checks the original size.
  const expectedSize = !download || config?.transferPolicy === 'safe' ? knownDownloadSize(item.size) : undefined;
  return {
    url:capture.url, source_url:sourceUrl, suggested_filename:filename || null,
    expected_size:isMediaManifest(item) ? null : expectedSize ?? null,
    media_type:isHls(item) && !isHls({type:item.type}) ? 'application/vnd.apple.mpegurl'
      : isDash(item) && !isDash({type:item.type}) ? 'application/dash+xml' : item.type || null,
    headers:capture.headers,
  };
}

async function legacyStatus() {
  return new Promise(resolve => {
    let done = false; const ws = new WebSocket('ws://127.0.0.1:10007/download', 'neatextension.v1');
    const finish = result => { if (done) return; done = true; clearTimeout(timer); try { ws.close(); } catch {} resolve(result); };
    const timer = setTimeout(() => finish(false), 1500); ws.onopen = () => finish(true); ws.onerror = () => finish(false); ws.onclose = () => finish(false);
  });
}
async function status(config) {
  if (config.backend !== 'next') return legacyStatus();
  try { return !!(await native({type:'status'}))?.ok; } catch { return false; }
}
async function sendLegacy(item,capture) {
  let cookie;
  if (!capture) {const store = await chrome.cookies.getAll({ url:item.url });cookie=store.map(c => `${c.name}=${c.value}`).join('; ');}
  const payload = encodeTask({ ...item, cookie, replayHeaders:capture?.headers });
  return new Promise(resolve => {
    let done = false; const ws = new WebSocket('ws://127.0.0.1:10007/download', 'neatextension.v1');
    const finish = value => { if (done) return; done = true; clearTimeout(timer); try { ws.close(); } catch {} resolve(value); };
    const timer = setTimeout(() => finish(false), 2000);
    ws.onopen = () => { try { ws.send(payload); setTimeout(() => finish(true), 100); } catch { finish(false); } };
    ws.onerror = () => finish(false); ws.onclose = () => finish(false);
  });
}

async function askToTakeOver(download, task, config) {
  if (!chrome.notifications) return;
  const id = `ndm-next-confirm:${download.id}`;
  const locale = extensionLanguage(config);
  await loadCatalog(locale);
  const pending = {downloadId:download.id,task,policy:config.transferPolicy,expires:Date.now()+300000};
  pendingApprovals.set(id,pending);
  // Session storage is memory-only and survives a service-worker restart. Never
  // persist captured authorization headers or cookies in storage.local.
  try { await chrome.storage.session?.set({[id]:pending}); } catch {}
  try {
    await chrome.notifications.create(id, {
      type:'basic',iconUrl:'icons/icon-128.png',title:'OnesDM',
      message:extensionMessage('confirmTitle', locale),
      buttons:[{title:extensionMessage('confirmAccept', locale)},{title:extensionMessage('confirmKeep', locale)}],
    });
  } catch { await forgetApproval(id); }
}
async function forgetApproval(id) {
  pendingApprovals.delete(id);
  try { await chrome.storage.session?.remove(id); } catch {}
}
chrome.notifications?.onButtonClicked.addListener((id,button) => {
  (async () => {
    let pending = pendingApprovals.get(id);
    if (!pending) { try { pending = (await chrome.storage.session?.get(id))?.[id]; } catch {} }
    await forgetApproval(id);
    chrome.notifications.clear(id).catch(() => {});
    if (pending && pending.expires >= Date.now() && button === 0) await handoff.transfer(pending.downloadId,pending.task,pending.policy);
  })().catch(() => {});
});
chrome.notifications?.onClosed.addListener(id => { forgetApproval(id).catch(() => {}); });

const FILENAME_WAIT_MS = 5000;

function knownDownloadSize(value) {
  // Chromium may expose zero before the actual length is known.
  return Number.isSafeInteger(value) && value > 0 ? value : undefined;
}

async function handleBrowserDownload(download, { signal, release } = {}) {
  try {
    if (download.byExtensionId && download.byExtensionId === chrome.runtime.id) return;
    await captureReady;
    const config = await settings();
    if (signal?.aborted || config.enabled !== true) return;
    if (config.backend !== 'next' || config.captureMode === 'confirm' || config.transferPolicy !== 'immediate') release?.();
    const [current] = await chrome.downloads.search({id:download.id});
    if (!current || current.state !== 'in_progress'
        || (current.byExtensionId && current.byExtensionId === chrome.runtime.id)) return;
    const item = {
      url:current.finalUrl || download.finalUrl || download.url,
      pageUrl:current.referrer || download.referrer,
      size:knownDownloadSize(current.totalBytes ?? download.totalBytes),
      type:current.mime || download.mime,
    };
    if (config.backend !== 'next' && (config.blockedDomains || []).length && !reliablePage(item.pageUrl)) return;
    if (shouldSkip(item,config) || shouldSkip({ ...item, url:download.url },config)) return;
    // Do not issue an extra probe for the new backend: it might consume a
    // one-time URL. Unknown size remains eligible as documented.
    if (config.backend !== 'next' && item.size === undefined && config.minBytes > 0) {
      try {
        const response = await fetch(item.url, { method:'HEAD', credentials:'include', signal:AbortSignal.timeout(1500) });
        const length = response.headers.get('content-length');
        if (response.ok && length !== null && /^\d+$/.test(length)) item.size = Number(length);
      } catch {}
      const [afterProbe] = await chrome.downloads.search({id:download.id});
      if (afterProbe?.state !== 'in_progress') return;
      item.url = afterProbe.finalUrl || item.url;
      item.pageUrl = afterProbe.referrer || item.pageUrl;
      item.size = knownDownloadSize(afterProbe.totalBytes) ?? item.size;
      item.type = afterProbe.mime || item.type;
      if (shouldSkip(item,config) || shouldSkip({ ...item, url:download.url },config)) return;
    }
    if (config.backend === 'next') {
      if (!captureEnabled) return;
      const task = browserTask(item,{...current,filename:current.filename || download.filename},undefined,download.url,config);
      if (!task) return;
      if (config.captureMode === 'confirm') await askToTakeOver(current,task,config);
      else await handoff.transfer(download.id,task,config.transferPolicy,{signal,onBrowserCanceled:release});
    } else if (await sendLegacy(item)) {
      await chrome.downloads.cancel(download.id);
      await chrome.downloads.erase({id:download.id});
    }
  } catch {
    console.warn('OnesDM: download left in browser');
  } finally {
    release?.();
  }
}

if (chrome.downloads.onDeterminingFilename) {
  chrome.downloads.onDeterminingFilename.addListener((download, suggest) => {
    // Chromium waits for this callback before opening its save dialog.
    const controller = new AbortController();
    let waiting = true;
    const timer = setTimeout(() => {
      controller.abort();
      release();
    }, FILENAME_WAIT_MS);
    function release() {
      if (!waiting) return;
      waiting = false;
      clearTimeout(timer);
      suggest();
    }
    handleBrowserDownload(download,{signal:controller.signal,release});
    return true;
  });
} else {
  chrome.downloads.onCreated.addListener(handleBrowserDownload);
}
chrome.downloads.onChanged?.addListener(delta => { if (delta.state || delta.error) handoff.recover().catch(scheduleRecovery); });

chrome.webRequest.onHeadersReceived.addListener(async details => {
  if (!mediaEnabled || details.tabId < 0 || details.method !== 'GET' || details.initiator?.startsWith('chrome-extension://')) return;
  if (details.statusCode && (details.statusCode < 200 || details.statusCode >= 300)) return;
  const headers = Object.fromEntries((details.responseHeaders || []).map(h => [h.name.toLowerCase(), h.value || '']));
  const type = (headers['content-type'] || '').split(';')[0].trim().toLowerCase();
  if (!mediaKind({url:details.url,type})) return;
  const epoch = tabEpochs.get(details.tabId);
  const revision = captureRevision;
  const captured = requests.get(details.requestId);
  const replay = captured?.mediaCapture;
  const capture = replay?.url === details.url && replay?.tabId === details.tabId && replay?.frameId === (details.frameId ?? 0)
    && (!details.documentId || !replay.documentId || details.documentId === replay.documentId)
    ? {...replay,when:captured.when} : null;
  await mediaReady;
  const sequence = ++mediaSequence;
  try {
    const config = await settings(); if (config.media !== true) return;
    const tab = await chrome.tabs.get(details.tabId);
    if (!mediaEnabled || revision !== captureRevision || tabEpochs.get(details.tabId) !== epoch) return;
    const item = {id:`media-${sequence}`,url:details.url,pageUrl:tab.url,size:mediaSize(details,headers),type,frameId:details.frameId ?? 0,documentId:details.documentId || captured?.documentId};
    if (isMediaManifest(item)) item.size = undefined; // Manifest length is not the resulting media length.
    if (isMediaSegment(item)) item.size = undefined;
    if (!allowResource(item, config)) return;
    pruneMedia();
    const previous = mediaByTab.get(details.tabId) || [];
    // A stream may request thousands of segments. Keep its manifest selectable
    // instead of letting fragments replace the actual download choice.
    const sameDocument=entry=>entry.item.frameId === item.frameId && entry.item.documentId === item.documentId;
    if (isMediaSegment(item) && previous.some(entry=>sameDocument(entry) && isMediaManifest(entry.item))) return;
    const same=entry=>entry.item.url === item.url && sameDocument(entry);
    if (previous.some(entry => same(entry) && entry.sequence > sequence)) return;
    item.id=previous.find(same)?.item.id || item.id;
    const entries = previous.filter(entry => !same(entry) && !(isMediaManifest(item) && sameDocument(entry) && isMediaSegment(entry.item)));
    entries.unshift({item,capture,sequence,when:captured?.when ?? Date.now()});
    entries.sort((a,b) => Number(isMediaManifest(b.item)) - Number(isMediaManifest(a.item)));
    mediaByTab.set(details.tabId, limitedMedia(entries));
    scheduleMediaPersist();
    notifyMedia(details.tabId);
  } catch {}
}, {urls:['http://*/*','https://*/*']}, ['responseHeaders']);
function mediaSize(details, headers) {
  if (headers['content-encoding'] && headers['content-encoding'].toLowerCase() !== 'identity') return undefined;
  if (details.statusCode === 206 || headers['content-range']) {
    const match = /^bytes (\d+)-(\d+)\/(\d+)$/i.exec(headers['content-range'] || '');
    if (!match) return undefined;
    const [start,end,total] = match.slice(1).map(Number);
    const length=headers['content-length'];
    const matchesLength=length === undefined || (/^\d+$/.test(length) && Number(length) === end-start+1);
    return matchesLength && [start,end,total].every(Number.isSafeInteger) && start <= end && end < total ? total : undefined;
  }
  const length = headers['content-length'];
  const size = /^\d+$/.test(length || '') ? Number(length) : NaN;
  return Number.isSafeInteger(size) && size > 0 ? size : undefined;
}
chrome.tabs.onUpdated.addListener((id,change) => {
  if (change.status === 'loading' || change.url) { pageContexts.delete(id);pageSources.delete(id);inlineDismissedTabs.delete(id);invalidatedMediaTabs.add(id);mediaByTab.delete(id); tabEpochs.set(id,(tabEpochs.get(id) || 0)+1);mediaDirty=true;persistMedia().catch(()=>{});notifyMedia(id); }
});
chrome.tabs.onRemoved.addListener(id => { pageContexts.delete(id);pageSources.delete(id);inlineDismissedTabs.delete(id);invalidatedMediaTabs.add(id);mediaByTab.delete(id); tabEpochs.set(id,(tabEpochs.get(id) || 0)+1);clearTimeout(mediaNotices.get(id));mediaNotices.delete(id);mediaDirty=true;persistMedia().catch(()=>{});notifyMedia(id); });
function resourceWindowTab(sender) {
  if (sender.id !== chrome.runtime.id || typeof sender.url !== 'string') return null;
  const prefix=chrome.runtime.getURL('media.html')+'?tab=';
  if (!sender.url.startsWith(prefix)) return null;
  const raw=sender.url.slice(prefix.length),id=Number(raw);
  return /^\d+$/.test(raw) && Number.isSafeInteger(id) && id >= 0 ? id : null;
}
function mediaUi(sender) {
  return sender.id === chrome.runtime.id && (sender.url === chrome.runtime.getURL('popup.html') || resourceWindowTab(sender) !== null);
}
async function readPageSources(tabId, config) {
  if (config.media !== true || config.backend !== 'next' || !chrome.tabs.sendMessage) return [];
  const epoch = tabEpochs.get(tabId), revision = captureRevision;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  const page = reliablePage(tab?.url);
  if (!page || tab.incognito || !allowResource({url:page, pageUrl:page}, config)) return [];
  let response;
  try {
    response = await chrome.tabs.sendMessage(tabId, {action:'pageMediaSources'}, {frameId:0});
  } catch { return []; }
  if (tabEpochs.get(tabId) !== epoch || captureRevision !== revision || response?.page !== page ||
      !Array.isArray(response.sources)) return [];
  const previous = pageSources.get(tabId) || [];
  const seen = new Set((mediaByTab.get(tabId) || []).map(({item}) => item.url));
  const entries = [];
  for (const candidate of response.sources.slice(0,32)) {
    const item = declaredMedia(candidate?.url, candidate?.type, page);
    if (!item || seen.has(item.url) || (page.startsWith('https:') && item.url.startsWith('http:'))) continue;
    seen.add(item.url);
    item.pageUrl = page;
    item.frameId = 0;
    if (!allowResource(item, config)) continue;
    const old = previous.find(e => e.item.pageUrl === page && e.item.url === item.url && e.item.type === item.type);
    item.id = old?.item.id || 'source-' + (++mediaSequence) + '-' + crypto.randomUUID();
    entries.push({item, declared:true, when:Date.now()});
  }
  return entries;
}
async function refreshPageSources(tabId, config) {
  const epoch = tabEpochs.get(tabId);
  const revision = captureRevision;
  const entries = await readPageSources(tabId, config);
  if (tabEpochs.get(tabId) !== epoch || revision !== captureRevision) return;
  if (entries.length) pageSources.set(tabId, entries);
  else pageSources.delete(tabId);
}
function mediaTab(message,sender) {
  if (sender.id !== chrome.runtime.id) return null;
  const source=resourceWindowTab(sender);
  if (source !== null) return message.tabId === source ? source : null;
  if (sender.url === chrome.runtime.getURL('popup.html')) return Number.isSafeInteger(message.tabId) && message.tabId >= 0 ? message.tabId : null;
  if (sender.url?.startsWith(chrome.runtime.getURL(''))) return null;
  if (sender.tab) {
    if (!Number.isInteger(sender.tab.id) || (message.tabId !== undefined && message.tabId !== sender.tab.id)) return null;
    return sender.tab.id;
  }
  return null;
}
function visibleMedia(tabId,sender,config) {
  const captured = mediaByTab.get(tabId) || [];
  let entries = captured;
  if (mediaUi(sender) && config.backend === 'next' && pageSources.has(tabId)) {
    const seen = new Set(captured.map(({item}) => item.url));
    entries = captured.concat(pageSources.get(tabId).filter(entry => currentMedia(entry) && !seen.has(entry.item.url)));
  }
  return entries.filter(({item}) => allowResource(item, config)
    && (mediaUi(sender) || !sender.tab || (mediaKind(item) !== 'image' && item.frameId === (sender.frameId ?? 0)
      && (!item.documentId || !sender.documentId || item.documentId === sender.documentId))));
}
async function saveSelection(tabId, sender, config, message) {
  if (tabId === null || !mediaUi(sender)) return {ok:false,error:'invalid_sender'};
  const merge = message.action === 'merge';
  const ids = merge ? message.ids : [message.id];
  if (!Array.isArray(ids) || !ids.length || ids.length > 256 || new Set(ids).size !== ids.length
      || ids.some(id => typeof id !== 'string')) return {ok:false,error:'media_unavailable'};
  const epoch = tabEpochs.get(tabId);
  if (merge) {
    const context = await browserContext(tabId, config, false);
    if (!context.connected) return {ok:false,error:'manager_unavailable'};
    if (!context.mediaMerge) return {ok:false,error:'mergeUpdate'};
  }
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  config = await settings();
  if (!tab || tab.incognito || !reliablePage(tab.url) || tabEpochs.get(tabId) !== epoch ||
      (merge && config.backend !== 'next')) return {ok:false,error:'media_unavailable'};
  const visible = new Map(visibleMedia(tabId, sender, config).map(entry => [entry.item.id, entry]));
  const items = [];
  for (const id of ids) {
    const entry = visible.get(id);
    if (!entry || entry.item.pageUrl !== tab.url || !currentMedia(entry)) return {ok:false,error:'capture_expired'};
    if (!entry.declared && (!entry.capture || entry.capture.url !== entry.item.url || entry.capture.tabId !== tabId))
      return {ok:false,error:'unsupported_request'};
    items.push(entry.item);
  }
  if (!merge) {
    if (!browserSaveable(items[0])) return {ok:false,error:'unsupported_request'};
    try {
      const id = await chrome.downloads.download({url:items[0].url, saveAs:false, conflictAction:'uniquify'});
      if (Number.isInteger(id)) return {ok:true};
    } catch {}
    return {ok:false,error:'browserSaveFailed'};
  }
  const selection = mergeSelection(items);
  if (!selection || JSON.stringify(selection).length > 512 * 1024) return {ok:false,error:'mergeInvalid'};
  const name = Array.from((tab.title || '').replace(/[<>:"/\\|?*\u0000-\u001f\u007f]/g, '_')
    .replace(/\.mp4$/i, '').trim()).slice(0, 120).join('') || 'video';
  // Never pool captured headers across independently requested resources.
  const ok = await handoff.send({url:selection.video[0], source_url:tab.url,
    suggested_filename:name + '.mp4', browser_tracks:selection});
  return {ok, error:ok ? undefined : 'manager_unavailable'};
}
async function openMediaWindow(tabId) {
  if (mediaOpenings.has(tabId)) return mediaOpenings.get(tabId);
  const pending=(async()=>{
    await chrome.tabs.get(tabId);
    const url=chrome.runtime.getURL('media.html')+'?tab='+tabId;
    const existing=(await chrome.windows.getAll({populate:true,windowTypes:['popup']}))
      .find(window=>window.tabs?.some(tab=>tab.url === url));
    if (existing) await chrome.windows.update(existing.id,{focused:true,state:'normal'});
    else await chrome.windows.create({url,type:'popup',width:880,height:540,focused:true});
    return {ok:true};
  })();
  mediaOpenings.set(tabId,pending);
  try {return await pending;} finally {mediaOpenings.delete(tabId);}
}
chrome.runtime.onMessage.addListener((message,sender,reply) => {
  (async () => {
    let config = await settings();
    if (message.action === 'status') return {connected:await status(config)};
    const tabId = mediaTab(message,sender);
    if (message.action === 'dismissInline') {
      if (tabId === null || !sender.tab || mediaUi(sender)) return {ok: false, error: 'invalid_sender'};
      inlineDismissedTabs.add(tabId);
      notifyMedia(tabId);
      return {ok: true};
    }
    if (message.action === 'context') {
      if (!mediaUi(sender) || (tabId === null && resourceWindowTab(sender) !== null)) return {ok:false,error:'invalid_sender'};
      return browserContext(tabId, config, message.refresh === true);
    }
    if (message.action === 'openMediaWindow') {
      if (tabId === null || !mediaUi(sender)) return {ok:false,error:'invalid_sender'};
      return openMediaWindow(tabId);
    }
    if (['media','send','merge','browserSave'].includes(message.action) && tabId !== null) {
      await mediaReady;
      await persistMedia();
      config = await settings();
      const declared = id => typeof id === 'string' && id.startsWith('source-');
      if (mediaUi(sender) && ((message.action === 'media' && message.scanPage === true) ||
          declared(message.id) || (Array.isArray(message.ids) && message.ids.some(declared)))) {
        await refreshPageSources(tabId, config);
        config = await settings();
      }
    }
    if (message.action === 'merge' || message.action === 'browserSave') {
      return saveSelection(tabId, sender, config, message);
    }
    if (message.action === 'media') {
      if (tabId === null) return {ok:false,error:'invalid_sender'};
      const source=resourceWindowTab(sender) !== null ? await chrome.tabs.get(tabId).catch(()=>null) : undefined;
      const entries = source === null ? [] : visibleMedia(tabId, sender, config);
      const epoch = tabEpochs.get(tabId);
      const posters = source && message.posters === true ? await mediaPosters(tabId, entries) : {};
      const locale = extensionLanguage(config);
      const catalog = !mediaUi(sender) && locale !== message.locale ? await loadCatalog(locale) : undefined;
      const labels = catalog && Object.fromEntries([...RESOURCE_MESSAGES].filter(key => catalog[key])
        .map(key => [key, catalog[key]]));
      const current = tabEpochs.get(tabId) === epoch;
      return {
        items: current ? entries.map(({item}) => ({...item, poster: posters[item.id]})) : [],
        inlineMedia: config.inlineMedia && !inlineDismissedTabs.has(tabId),
        detecting: config.media === true,
        language: config.language,
        labels,
        source: source && {title: source.title, url: source.url},
      };
    }
    if (message.action === 'send') {
      if (tabId === null) return {ok:false,error:'invalid_sender'};
      if (typeof message.id === 'string' && message.id.startsWith('page-')) {
        return mediaUi(sender) ? sendPage(tabId, message.id, config) : {ok:false,error:'invalid_sender'};
      }
      const entry = visibleMedia(tabId,sender,config).find(entry => message.id ? entry.item.id === message.id : entry.item.url === message.item?.url);
      if (!entry || ((config.blockedDomains || []).length && !reliablePage(entry.item.pageUrl))) return {ok:false,error:'media_unavailable'};
      if (entry.declared) {
        const item = entry.item;
        const ok = await handoff.send({url:item.url, source_url:item.pageUrl, media_type:item.type || null});
        return {ok,error:ok ? undefined : 'manager_unavailable'};
      }
      if (!entry.capture) return {ok:false,error:'unsupported_request'};
      if (!currentMedia(entry)) return {ok:false,error:'capture_expired'};
      if (config.backend !== 'next') { const ok=await sendLegacy(entry.item,entry.capture); return {ok,error:ok?undefined:'manager_unavailable'}; }
      const task = browserTask(entry.item,undefined,entry.capture);
      const ok=!!task && await handoff.send(task);
      return {ok,error:ok?undefined:'manager_unavailable'};
    }
    return {};
  })().then(reply).catch(() => reply({ok:false})); return true;
});
