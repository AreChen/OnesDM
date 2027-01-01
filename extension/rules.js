const DEFAULTS = { enabled: true, minBytes: 1048576, excludedExtensions: ['data','woff','woff2','ttf','otf','eot'], blockedDomains: [], language: 'auto', media: true, inlineMedia:true, backend:'neatdm', captureMode:'automatic', transferPolicy:'immediate' };
function isHls(item) {
  const type = String(item.type || '').split(';')[0].trim().toLowerCase();
  if (['application/vnd.apple.mpegurl','application/x-mpegurl','application/mpegurl','audio/mpegurl','audio/x-mpegurl','audio/vnd.apple.mpegurl'].includes(type)) return true;
  try { return new URL(item.url).pathname.toLowerCase().endsWith('.m3u8'); } catch { return false; }
}
function isDash(item) {
  const type = String(item.type || '').split(';')[0].trim().toLowerCase();
  if (type === 'application/dash+xml') return true;
  try { return new URL(item.url).pathname.toLowerCase().endsWith('.mpd'); } catch { return false; }
}
function isMediaManifest(item) { return isHls(item) || isDash(item); }
function mediaKind(item) {
  if (isHls(item)) return 'hls';
  if (isDash(item)) return 'dash';
  const type=String(item.type || '').split(';')[0].trim().toLowerCase();
  if (type.startsWith('video/')) return 'video';
  if (type.startsWith('audio/')) return 'audio';
  if (type.startsWith('image/')) return 'image';
  // Only infer from an explicit media suffix for missing/generic MIME types.
  if (type && !['application/octet-stream','binary/octet-stream','application/ogg','application/mp4'].includes(type)) return null;
  try {
    const path=new URL(item.url).pathname;
    if (/\.(mp4|m4v|webm|mkv|mov|avi|flv|ogv|mpeg|mpg|ts|m4s|cmfv)$/i.test(path)) return 'video';
    if (/\.(mp3|m4a|aac|ogg|oga|opus|flac|wav|aiff|aif|cmfa|weba)$/i.test(path)) return 'audio';
    if (type === 'application/mp4') return 'video';
    if (/\.(png|jpe?g|webp|gif|avif|svg|bmp|ico|tiff?|heic|heif)$/i.test(path)) return 'image';
  } catch {}
  return null;
}
function isMediaSegment(item) {
  if (['video/mp2t','video/iso.segment','audio/iso.segment'].includes(String(item.type || '').split(';')[0].toLowerCase())) return true;
  try {return /\.(ts|m4s|cmfv|cmfa)$/i.test(new URL(item.url).pathname);} catch {return false;}
}
function mediaResourceUrl(item) {
  if (!['video', 'audio'].includes(mediaKind(item))) return null;
  try {
    const url = new URL(item.url);
    if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password || url.hash) return null;
    // A query may address one byte slice. Never edit it to guess a full URL.
    for (const key of url.searchParams.keys()) {
      if (/^(range|bytestart|byteend|bytes|byterange)$/i.test(key)) return null;
    }
    return url;
  } catch { return null; }
}
function isInitialization(path) {
  return /\/(?:init(?:ialization)?(?:[-_.][^/]*)?|[^/]+[-_.]init)\.(?:mp4|m4a|m4s|cmfv|cmfa)$/i.test(path);
}
function browserSaveable(item) {
  const url = mediaResourceUrl(item);
  return !!url && !isMediaSegment(item) && !isInitialization(url.pathname);
}
// Only declared media sources. Never treat an opaque player URL or a
// transport fragment as a complete file, and never read page scripts.
function declaredMedia(raw, type, base) {
  if (typeof raw !== 'string' || !raw.trim() || raw.length > 16384 || /[\0\r\n]/.test(raw)) return null;
  let url;
  try { url = new URL(raw, base); } catch { return null; }
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password ||
      url.href.length > 16384 || url.hash || url.href === base) return null;
  type = String(type || '').split(';')[0].trim().toLowerCase();
  if (type && !/^[a-z0-9.+-]{1,32}\/[a-z0-9.+-]{1,64}$/.test(type)) return null;
  const item = {url:url.href, type};
  if (isHls(item)) item.type = 'application/vnd.apple.mpegurl';
  else if (isDash(item)) item.type = 'application/dash+xml';
  else if (!browserSaveable(item)) return null;
  return item;
}
function pageMediaSources(doc) {
  const sources = new Map();
  const nodes = doc.querySelectorAll('video,audio,video source,audio source,link[as="video"],link[as="audio"],link[rel="alternate"][type],meta[property^="og:video"],meta[property^="og:audio"],meta[name="twitter:player:stream"],a[download],a[href*=".m3u8" i],a[href*=".mpd" i]');
  for (let i = 0; i < Math.min(256, nodes.length) && sources.size < 32; i++) {
    const node = nodes[i];
    for (const value of [node.currentSrc, ...['src','data-src','href','content'].map(key => node.getAttribute(key))]) {
      const item = declaredMedia(value, node.getAttribute('type'), doc.baseURI);
      if (item && !sources.has(item.url)) sources.set(item.url, item);
      if (sources.size === 32) break;
    }
  }
  return [...sources.values()];
}

// Return only explicitly selected URLs. Order by sequence number, never by
// request completion time. A playlist is always handled by the native parser.
function mergeSelection(items) {
  if (!Array.isArray(items) || items.length < 2 || items.length > 256) return null;
  const [first] = items;
  const seen = new Set();
  const tracks = {video: [], audio: []};
  for (const item of items) {
    const url = mediaResourceUrl(item);
    if (!url || seen.has(url.href) || item.frameId !== first.frameId ||
        item.documentId !== first.documentId || item.pageUrl !== first.pageUrl) return null;
    seen.add(url.href);
    tracks[mediaKind(item)].push({item, url});
  }
  if (!tracks.video.length) return null;
  const ts = !tracks.audio.length && tracks.video.every(({url}) => /\.ts$/i.test(url.pathname));
  function ordered(entries) {
    if (!entries.length) return [];
    if (entries.length === 1) {
      const [{item, url}] = entries;
      const type = String(item.type || '').split(';')[0].trim().toLowerCase();
      const mp4 = ['video/mp4','audio/mp4','audio/x-m4a'].includes(type) || /\.(mp4|m4a|m4v)$/i.test(url.pathname);
      const webmAudio = mediaKind(item) === 'audio' && (type === 'audio/webm' || /\.weba$/i.test(url.pathname));
      if (!browserSaveable(item) || !(mp4 || webmAudio)) return null;
      return [item.url];
    }
    let init, pattern;
    const parts = [];
    for (const {item, url} of entries) {
      if (!ts && isInitialization(url.pathname)) {
        if (init) return null;
        init = url;
        continue;
      }
      const match = /^(.*?)(\d+)\.(ts|m4s|cmfv|cmfa|mp4)$/i.exec(url.pathname);
      if (!match || (match[3].toLowerCase() === 'ts') !== ts || !Number.isSafeInteger(Number(match[2]))) return null;
      const key = JSON.stringify([url.origin, match[1], match[3].toLowerCase()]);
      if (pattern && pattern !== key) return null;
      pattern = key;
      parts.push({number: Number(match[2]), url: item.url});
    }
    if (!parts.length || (!ts && !init)) return null;
    parts.sort((a, b) => a.number - b.number);
    if (parts.some((part, i) => i && part.number !== parts[i - 1].number + 1)) return null;
    const ordered = parts.map(part => part.url);
    if (init) {
      const part = new URL(ordered[0]);
      if (init.origin !== part.origin ||
          init.pathname.slice(0, init.pathname.lastIndexOf('/')) !== part.pathname.slice(0, part.pathname.lastIndexOf('/'))) return null;
      const track = /\/init-(.+)\.[^.]+$/i.exec(init.pathname)?.[1];
      if (track && /\/chunk-/.test(part.pathname) && !part.pathname.includes('/chunk-' + track + '-')) return null;
      ordered.unshift(entries.find(entry => entry.url === init).item.url);
    }
    return ordered;
  }
  const video = ordered(tracks.video), audio = ordered(tracks.audio);
  return video && audio ? {video, audio, transport_stream: ts} : null;
}
function mediaPriority(item) {
  return isMediaManifest(item) ? 0 : mediaKind(item) === 'image' ? 3 : isMediaSegment(item) ? 2 : 1;
}
function normalizeDomain(value) { try { return new URL(value.includes('://') ? value : `https://${value}`).hostname.toLowerCase().replace(/\.$/, ''); } catch { return ''; } }
function domainMatches(host, blocked) { host = normalizeDomain(host); blocked = normalizeDomain(blocked); return !!host && !!blocked && (host === blocked || host.endsWith('.' + blocked)); }
function shouldSkip(item, settings = DEFAULTS) {
  return settings.enabled !== true || isExcluded(item, settings);
}
function isExcluded(item, settings) {
  let url; try { url = new URL(item.url); } catch { return true; }
  if (!['http:', 'https:'].includes(url.protocol)) return true;
  if ((settings.blockedDomains || []).some(d => domainMatches(url.hostname, d) || domainMatches(item.pageUrl || '', d))) return true;
  let path = url.pathname;
  try { path = decodeURIComponent(path); } catch {}
  const ext = path.split('/').pop().split('.').pop().toLowerCase();
  if ((settings.excludedExtensions || []).map(s => s.toLowerCase().replace(/^\./, '')).includes(ext)) return true;
  return !isMediaManifest(item) && Number.isFinite(item.size) && item.size > 0 && item.size < (settings.minBytes || 0);
}
function encodeTask(item) {
  const safe = x => { x = String(x ?? ''); if (/[\r\n]/.test(x)) throw new Error('Invalid header value'); return x; };
  let result = `1:GET\r\n2:${safe(item.url)}\r\n6:normal\r\n`;
  if (item.replayHeaders) {
    const allowed=new Set(['accept','accept-language','authorization','cookie','origin','referer','user-agent']);
    for (const [name,value] of Object.entries(item.replayHeaders)) {if (!allowed.has(name)) throw new Error('Unsupported replay header'); result+=`${name}: ${safe(value)}\r\n`;}
  } else {
    if (item.pageUrl && /^https?:/.test(item.pageUrl)) { const page = new URL(item.pageUrl); page.hash = ''; result += `Origin: ${safe(page.origin)}\r\nReferer: ${safe(page.href)}\r\n`; }
    if (item.cookie) result += `Cookie: ${safe(item.cookie)}\r\n`;
  }
  if (!isMediaManifest(item) && !isMediaSegment(item) && Number.isFinite(item.size) && item.size >= 0) result += `7:${item.size}\r\n`;
  if (item.type) result += `8:${safe(item.type)}\r\n`;
  return result;
}
if (typeof module !== 'undefined') module.exports = { DEFAULTS, normalizeDomain, domainMatches, shouldSkip, encodeTask, isHls, isDash, isMediaManifest, isMediaSegment, mediaKind, browserSaveable, mergeSelection };
