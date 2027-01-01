const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');

function setup(type, config={}, options={}) {
  const listeners={}, prepared=[],localWrites=[],windowCalls=[],nativeCalls=[],cookieReads=[];const openWindows=[];
  let pauseTab=false,releaseTab;
  const storage={get:async key=>key===null?{}:{...key,backend:'next',...config},set:async value=>localWrites.push(value),remove:async()=>{}};
  const session=options.session && {setAccessLevel:async value=>{options.session.access=value.accessLevel;},get:async key=>{await options.restoreGate;return structuredClone({[key]:options.session[key]});},set:async value=>{options.session.writes=(options.session.writes || 0)+1;Object.assign(options.session,structuredClone(value));}};
  const chrome={
    storage:{local:storage,session}, downloads:{onCreated:{addListener(){}},download:options.download},
    cookies:{getAll:async query=>{cookieReads.push(query);return typeof options.cookies === 'function' ? options.cookies(query) : (options.cookies || []);}},
    webRequest:{onBeforeSendHeaders:{addListener:f=>listeners.headers=f},onHeadersReceived:{addListener:f=>listeners.media=f}},
    tabs:{sendMessage:options.sendMessage,onUpdated:{addListener:fn=>listeners.navigation=fn},onRemoved:{addListener:fn=>listeners.removed=fn},get:async id=>{if(pauseTab)await new Promise(resolve=>releaseTab=resolve);return {url:options.tabUrl || `https://page.test/${id}`,incognito:options.incognito === true};}},
    windows:{getAll:async()=>openWindows,create:async options=>{windowCalls.push(options);const window={id:10,tabs:[{url:options.url}]};openWindows.push(window);return window;},update:async(id,options)=>windowCalls.push({id,...options})},
    runtime:{id:'extension',getURL:path=>'chrome-extension://extension/'+path,onInstalled:{addListener(){}},onMessage:{addListener:f=>listeners.message=f},sendNativeMessage:async (_host,msg)=>{
      nativeCalls.push(msg);
      if (msg.type==='browser_context' && options.context) return options.context;
      if(msg.type==='prepare') prepared.push(msg.task);
      return {ok:true,state:msg.type==='prepare'?'prepared':'queued'};
    }}, alarms:{create(){},onAlarm:{addListener(){}}},
  };
  const ctx={chrome,URL,navigator:{userAgent:'Browser fixture'},Date:options.now ? class extends Date {static now(){return options.now();}} : Date,crypto:{randomUUID:()=> '00000000-0000-4000-8000-000000000001'},setTimeout,clearTimeout,console,
    importScripts(...files){for(const file of files)vm.runInContext(fs.readFileSync('extension/'+file,'utf8'),ctx)}};
  vm.createContext(ctx); vm.runInContext(fs.readFileSync('extension/background.js','utf8'),ctx);
  const send=(message,sender={id:'extension',url:'chrome-extension://extension/popup.html'})=>new Promise(resolve=>listeners.message(message,sender,resolve));
  return {prepared,localWrites,windowCalls,nativeCalls,cookieReads,send,pauseTab:()=>pauseTab=true,releaseTab:()=>releaseTab(),navigate:()=>listeners.navigation(1,{status:'loading'}),remove:()=>listeners.removed(1),observe:async (tabId,requestId,cookie,extra={})=>{
    await vm.runInContext('captureReady',ctx);
    const url=extra.url || 'https://video.test/playlist?id=42';
    listeners.headers({requestId,tabId,url,frameId:extra.frameId??0,documentId:extra.requestDocumentId??extra.documentId,method:'GET',requestHeaders:[{name:'Cookie',value:cookie},...(extra.requestHeaders||[])]});
    await listeners.media({requestId,tabId,url,frameId:extra.frameId??0,documentId:extra.documentId,method:'GET',statusCode:extra.statusCode??200,responseHeaders:[{name:'Content-Type',value:extra.type || type},{name:'Content-Length',value:'512'},...(extra.responseHeaders||[])]});
  }};
}

test('DOM media discovery reads declared players and playlists, skipping blobs, fragments and duplicate links',()=>{
  const ctx = {URL};
  vm.createContext(ctx);
  vm.runInContext(fs.readFileSync('extension/rules.js','utf8'),ctx);
  const nodes = [
    {currentSrc:'blob:https://site.test/play',src:'blob:https://site.test/play'},
    {src:'manifest', type:'application/mpegurl; charset=utf-8'},
    {href:'a.mpd'}, {currentSrc:'https://media.test/track.mp4',src:'track.mp4'},
    {'data-src':'song.m4a'}, {content:'clip.webm'}, {src:'1.m4s'}, {src:'init.mp4'},
    {src:'movie.mp4?range=0-200'}, {src:'file:///tmp/file.mp4'}, {src:'not-a-video.jpg'},
    {src:'https://user@host.test/a.mp4'}, {src:'track.mp4'}
  ].map(n=>({...n,getAttribute:key=>n[key] ?? null}));
  const links = ctx.pageMediaSources({baseURI:'https://media.test/',querySelectorAll:()=>nodes});
  assert.deepEqual(Array.from(links,l=>ctx.mediaKind(l)),['hls','dash','video','audio','video']);
});

test('declared media needs a current page, an explicit extension action and no plugin or captured account headers',async()=>{
  const downloads=[];
  const sources=[{url:'https://media.test/playlist',type:'audio/vnd.apple.mpegurl'},
    {url:'https://media.test/clip.mp4',type:'video/mp4'}];
  let page='https://page.test/1';
  const t=setup('',{}, {sendMessage:async(tabId,message,options)=>{
    assert.equal(tabId,1);
    assert.equal(options.frameId,0);
    assert.equal(message.action,'pageMediaSources');
    return {page,sources};
  },download:async request=>{downloads.push(request);return 1;}});
  const sender={id:'extension',tab:{id:1},url:page};
  assert.equal((await t.send({action:'media',tabId:1,scanPage:true},sender)).items.length,0);
  const {items}=await t.send({action:'media',tabId:1,scanPage:true});
  assert.equal(items.length,2);
  assert.equal(t.nativeCalls.length,0);
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id},sender)).ok,false);
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,true);
  assert.equal(t.prepared[0].media_type,'application/vnd.apple.mpegurl');
  assert.equal(t.prepared[0].url,sources[0].url);
  assert.equal(t.prepared[0].plugin,undefined);
  assert.equal(t.prepared[0].headers,undefined);
  assert.equal((await t.send({action:'browserSave',tabId:1,id:items[1].id})).ok,true);
  assert.equal(downloads[0].url,sources[1].url);
  assert.equal(downloads[0].headers,undefined);
  page='https://page.test/navigated';
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,false);
  assert.equal(t.prepared.length,1);
});

test('page suggestions respect excluded hosts, capture settings and authoritative network events',async()=>{
  const url='https://media.test/file.mp4';
  const options={sendMessage:async()=>({page:'https://page.test/1',sources:[{url}]})};
  const scan={action:'media',tabId:1,scanPage:true};
  for(const config of [{media:false},{blockedDomains:['page.test']},{blockedDomains:['media.test']}]){
    assert.equal((await setup('',config,options).send(scan)).items.length,0);
  }
  const t=setup('video/mp4',{},options);
  const [declared]=(await t.send(scan)).items;
  await t.observe(1,'request','fixture',{url});
  const {items}=await t.send(scan);
  assert.equal(items.length,1);
  assert.notEqual(items[0].id,declared.id);
  assert.equal((await t.send({action:'send',tabId:1,id:declared.id})).ok,false);
});

test('manual merge queues a single ordered task from same-document observed IDs without sharing headers', async()=>{
  const t=setup('application/octet-stream',{}, {context:{ok:true,media_merge:true}});
  for (const number of [11,12,10]) {
    await t.observe(1,String(number),'fixture',{url:'https://media.test/frag'+number+'.ts?part='+number,documentId:'movie'});
  }
  const {items}=await t.send({action:'media',tabId:1});
  const message={action:'merge',tabId:1,ids:items.map(i=>i.id),url:'https://ignored.test/a.ts',headers:{cookie:'ignored'}};
  const content={id:'extension',tab:{id:1},url:'https://page.test/1'};
  assert.equal((await t.send(message,content)).error,'invalid_sender');
  assert.equal((await t.send({...message,ids:[items[0].id,items[1].id]})).error,'mergeInvalid');
  assert.equal((await t.send({...message,ids:[items[0].id,items[0].id]})).ok,false);
  assert.equal((await t.send(message)).ok,true);
  assert.equal(t.prepared.length,1);
  assert.deepEqual(structuredClone(t.prepared[0]),{
    url:'https://media.test/frag10.ts?part=10',source_url:'https://page.test/1',suggested_filename:'video.mp4',
    browser_tracks:{video:[10,11,12].map(n=>'https://media.test/frag'+n+'.ts?part='+n),audio:[],transport_stream:true}
  });
  t.navigate();
  assert.equal((await t.send(message)).ok,false);
  assert.equal(t.prepared.length,1);
});

test('manual merge checks host capability, tab lifecycle and the document of both tracks',async()=>{
  for(const mode of ['legacy','mixed','navigated','pair']) {
    const t=setup('video/mp4',{}, {context:{ok:true,media_merge:mode!=='legacy'}});
    await t.observe(1,'v','fixture',{url:'https://media.test/video.mp4',documentId:'movie'});
    await t.observe(1,'a','fixture',{url:'https://media.test/audio.m4a',type:'audio/mp4',documentId:mode==='mixed'?'other':'movie'});
    const {items}=await t.send({action:'media',tabId:1});
    if(mode==='navigated') t.navigate();
    const result=await t.send({action:'merge',tabId:1,ids:items.map(i=>i.id)});
    assert.equal(result.ok,mode==='pair',mode);
    if(mode==='legacy')assert.equal(result.error,'mergeUpdate');
    assert.equal(t.prepared.length,Number(mode==='pair'));
    if(mode==='pair') {
      assert.equal(t.prepared[0].browser_tracks.audio[0],'https://media.test/audio.m4a');
      assert.equal(t.prepared[0].url,'https://media.test/video.mp4');
    }
  }
});

test('a complete WebM audio track can accompany MP4 without admitting byte ranges or guessing WebM video is audio',async()=>{
  const {mergeSelection}=require('../extension/rules.js');
  const video={url:'https://cdn.test/picture.mp4', type:'video/mp4'};
  const audio={url:'https://cdn.test/sound.webm', type:'audio/webm; codecs="opus"'};
  for(const track of [audio, {url:'https://cdn.test/sound.weba',type:'application/octet-stream'}]) {
    assert.deepEqual(mergeSelection([track,video]), {video:[video.url],audio:[track.url],transport_stream:false});
  }
  assert.equal(mergeSelection([video,{...audio,url:audio.url+'?range=0-50'}]),null);
  assert.equal(mergeSelection([video,{...audio,type:'video/webm'}]),null);
  const t=setup('video/mp4',{}, {context:{ok:true,media_merge:true}});
  await t.observe(1,'v','fixture',video);
  await t.observe(1,'a','fixture',audio);
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal((await t.send({action:'merge',tabId:1,ids:items.map(i=>i.id)})).ok,true);
  assert.equal(t.prepared[0].browser_tracks.audio[0],audio.url);
  assert.equal(t.prepared[0].url,video.url);
  assert.equal(t.prepared[0].headers,undefined);
});

test('browser save requires trusted UI, a current complete resource and only the observed URL',async()=>{
  const downloads=[];
  const t=setup('video/mp4',{}, {download:async options=>{downloads.push(structuredClone(options));return 67;}});
  const url='https://cdn.test/movie.mp4';
  await t.observe(1,'file','fixture',{url});
  const {items}=await t.send({action:'media',tabId:1});
  const message={action:'browserSave',id:items[0].id,tabId:1,url:'https://ignored.test/file'};
  assert.equal((await t.send(message,{id:'extension',tab:{id:1},url:'https://page.test/1'})).error,'invalid_sender');
  assert.equal((await t.send(message)).ok,true);
  for (const path of ['chunk1.m4s','movie.mp4?range=0-49','movie.mpd']) {
    await t.observe(1,path,'fixture',{url:'https://cdn.test/'+path});
    const {items}=await t.send({action:'media',tabId:1});
    assert.equal((await t.send({...message,id:items.find(item=>item.url.endsWith(path)).id})).ok,false);
  }
  t.navigate();
  assert.equal((await t.send(message)).ok,false);
  assert.deepEqual(downloads,[{url,saveAs:false,conflictAction:'uniquify'}]);
  assert.equal(t.prepared.length,0);
});

test('fMP4 requires the matching initialization file and consecutive segments for each track',()=>{
  const {mergeSelection}=require('../extension/rules.js');
  const init={url:'https://cdn.test/init-stream0.m4s',type:'video/mp4'};
  const first={url:'https://cdn.test/chunk-stream0-00001.m4s',type:'video/iso.segment'};
  const second={url:'https://cdn.test/chunk-stream0-00002.m4s',type:'video/iso.segment'};
  const audio={url:'https://cdn.test/audio.m4a',type:'audio/mp4'};
  assert.deepEqual(mergeSelection([second,audio,init,first]),{
    video:[init.url,first.url,second.url],audio:[audio.url],transport_stream:false
  });
  assert.equal(mergeSelection([second,first]),null);
  assert.equal(mergeSelection([init,first,{...second,url:'https://cdn.test/chunk-stream0-00003.m4s'}]),null);
  assert.equal(mergeSelection([{...init,url:'https://cdn.test/init-stream2.m4s'},first,second]),null);
  assert.equal(mergeSelection([first,audio]),null);
  assert.equal(mergeSelection([init,first,{...second,frameId:2}]),null);
});

test('small images show up independently of the takeover threshold and stream capacity',async()=>{
  const t=setup('image/webp');
  await t.observe(1,'stream','media=1',{url:'https://video.test/watch.m3u8',type:'application/vnd.apple.mpegurl'});
  for(let index=0;index<84;index++){
    await t.observe(1,'image-'+index,'image=1',{url:'https://video.test/'+index+'.webp'});
  }
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal(items.filter(item=>item.type==='image/webp').length,80);
  assert(items.some(item=>item.url.endsWith('.m3u8')));
  const image=items.find(item=>item.type==='image/webp');
  assert.equal((await t.send({action:'send',tabId:1,id:image.id})).ok,true);
  assert.equal(t.prepared[0].expected_size,512);
});

test('media detection can find and send a resource while browser download takeover is disabled',async()=>{
  const t=setup('video/mp4',{enabled:false,media:true});
  await t.observe(1,'media-only','media=1',{url:'https://video.test/video.mp4'});
  const {items,detecting}=await t.send({action:'media',tabId:1});
  assert.equal(detecting,true);
  assert.equal(items.length,1);
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,true);
  assert.equal(t.prepared[0].headers.cookie,'media=1');
});

test('desktop capabilities offer a page action scoped to its original tab',async()=>{
  const t=setup('video/mp4',{},{
    cookies:[{name:'session',value:'fixture',domain:'.page.test',path:'/'},{name:'media',value:'private',domain:'.page.test',path:'/1'}],
    context:{ok:true,desktop_version:'0.4.3',plugins:[
      {id:'yt-dlp',version:'0.2.0',name:{en:'Media Downloader'},page:true},
      {id:'bittorrent',version:'0.1.1',name:{en:'BitTorrent'},page:false},
    ]},
  });
  const data=await t.send({action:'context',tabId:1,page_url:'https://unrelated.test/'});
  assert.equal(data.plugins.length,2);
  assert.equal(data.pages.length,1);
  assert.equal(data.pages[0].version,'0.2.0');
  assert.equal(t.nativeCalls[0].page_url,'https://page.test/1');
  const {id}=data.pages[0];
  const sender={id:'extension',tab:{id:1},frameId:0,url:'https://page.test/1'};
  assert.equal((await t.send({action:'send',id},sender)).error,'invalid_sender');
  assert.equal((await t.send({action:'send',id,tabId:2})).ok,false);
  assert.equal((await t.send({action:'send',id,tabId:1})).ok,true);
  assert.equal(t.prepared[0].url,'https://page.test/1');
  assert.equal(t.prepared[0].plugin,'yt-dlp');
  assert.equal(t.prepared[0].headers.cookie,undefined);
  assert.equal(t.prepared[0].headers['user-agent'],'Browser fixture');
  assert.deepEqual(Array.from(t.prepared[0].cookies,cookie=>cookie.name),['session','media']);
  assert.equal(t.cookieReads.length,2);
  assert.equal(t.cookieReads[0].url,'https://page.test/1');
  assert.equal(t.cookieReads[1].domain,'page.test');
  assert.equal(JSON.stringify(t.localWrites).includes('media=private'),false);
  t.navigate();
  assert.equal((await t.send({action:'send',id,tabId:1})).ok,false);
});

test('page authentication stays out of other engines and private tabs',async()=>{
  for (const [plugin,incognito] of [['other',false],['yt-dlp',true]]) {
    const t=setup('video/mp4',{}, {incognito,cookies:[{name:'session',value:'fixture'}],
      context:{ok:true,plugins:[{id:plugin,page:true}]}});
    const {pages}=await t.send({action:'context',tabId:1});
    const result=await t.send({action:'send',id:pages[0].id,tabId:1});
    assert.equal(result.ok,!incognito);
    assert.equal(t.cookieReads.length,0);
    if (!incognito) assert.equal(t.prepared[0].headers,undefined);
  }
});

test('oversized page cookies are not sent to the native host',async()=>{
  const t=setup('video/mp4',{}, {cookies:[{name:'session',value:'x'.repeat(60001),domain:'.page.test',path:'/'}],
    context:{ok:true,plugins:[{id:'yt-dlp',page:true}]}});
  const {pages}=await t.send({action:'context',tabId:1});
  assert.equal((await t.send({action:'send',id:pages[0].id,tabId:1})).ok,false);
  assert.equal(t.prepared.length,0);
});

test('YouTube page sends scoped YouTube and Google cookies without forwarding unrelated accounts',async()=>{
  const cookies=query=>query.domain === 'google.com'
    ? [{name:'google',value:'fixture',domain:'.google.com',path:'/',httpOnly:true}]
    : query.domain === 'youtube.com'
      ? [{name:'youtube',value:'fixture',domain:'.youtube.com',path:'/'}]
      : [];
  const t=setup('video/mp4',{}, {cookies,tabUrl:'https://www.youtube.com/watch?v=fixture',
    context:{ok:true,plugins:[{id:'yt-dlp',page:true}]}});
  const {pages}=await t.send({action:'context',tabId:1});
  assert.equal((await t.send({action:'send',id:pages[0].id,tabId:1})).ok,true);
  assert.deepEqual(t.cookieReads.map(query=>query.domain || 'page'),['page','youtube.com','google.com']);
  assert.deepEqual(Array.from(t.prepared[0].cookies,cookie=>cookie.domain),['.youtube.com','.google.com']);
  assert.equal(t.prepared[0].cookies[1].http_only,true);
  assert.equal(t.prepared[0].headers.cookie,undefined);
});

for (const type of ['application/vnd.apple.mpegurl','application/dash+xml']) test(`small ${type} manifests remain selectable and use the latest capture from the correct tab`,async()=>{
  const t=setup(type); await new Promise(resolve=>setTimeout(resolve,0));
  await t.observe(1,'1','first=1');
  await t.observe(2,'2','other=2');
  await t.observe(1,'3','latest=3');
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal(items.length,1);
  assert.equal(JSON.stringify(items).includes('latest=3'),false);
  assert.equal((await t.send({action:'send',tabId:1,item:items[0]})).ok,true);
  assert.equal(t.prepared[0].headers.cookie,'latest=3');
  assert.equal(t.prepared[0].expected_size,null);
  assert.equal(t.prepared[0].media_type,type);
  const other=await t.send({action:'media',tabId:2});
  assert.equal((await t.send({action:'send',tabId:2,item:other.items[0]})).ok,true);
  assert.equal(t.prepared[1].headers.cookie,'other=2');
});

test('generic playlist MIME hints reach the native manifest parser',async()=>{
  for (const [path, mime] of [['playlist.m3u8','application/vnd.apple.mpegurl'],['video.mpd','application/dash+xml']]) {
    const t=setup('text/plain');
    await t.observe(1,'file','fixture',{url:'https://media.test/'+path});
    const {items}=await t.send({action:'media',tabId:1});
    assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,true);
    assert.equal(t.prepared[0].media_type,mime);
    assert.equal(t.prepared[0].expected_size,null);
  }
});

test('known video and audio extensions are detected when servers use generic MIME types',async()=>{
  for(const extension of ['webm','mkv','mov','flv','mp3','m4a','ogg','opus','flac','wav']) {
    const t=setup('application/octet-stream',{minBytes:0});
    await t.observe(1,'file','session=1',{url:`https://video.test/file.${extension}?token=1`});
    assert.equal((await t.send({action:'media',tabId:1})).items.length,1,extension);
  }
});

test('resource windows stay bound to their source tab and focus an existing window',async()=>{
  const t=setup('video/mp4',{minBytes:0});
  await t.observe(1,'first','session=1',{frameId:2});await t.observe(2,'other','session=2');
  assert.equal((await t.send({action:'openMediaWindow',tabId:1})).ok,true);
  assert.equal(t.windowCalls[0].url,'chrome-extension://extension/media.html?tab=1');
  assert.equal(t.windowCalls[0].focused,true);
  assert.equal((await t.send({action:'openMediaWindow',tabId:1})).ok,true);
  assert.equal(t.windowCalls.length,2);assert.equal(t.windowCalls[1].id,10);
  const sender={id:'extension',url:'chrome-extension://extension/media.html?tab=1',tab:{id:99}};
  const result=await t.send({action:'media',tabId:1},sender);
  assert.equal(result.items.length,1);assert.equal(result.items[0].frameId,2);
  assert.equal((await t.send({action:'send',tabId:1,id:result.items[0].id},sender)).ok,true);
  assert.equal(t.prepared[0].headers.cookie,'session=1');
  for(const invalid of [{...sender,url:'https://evil.test/media.html?tab=1'},{...sender,url:'chrome-extension://extension/media.html?tab=2'},{...sender,id:'other'}]) {
    assert.equal((await t.send({action:'media',tabId:1},invalid)).ok,false);
  }
  assert.equal((await t.send({action:'openMediaWindow',tabId:1},{id:'extension',url:'https://page.test/1',tab:{id:1}})).ok,false);
  t.navigate();assert.equal((await t.send({action:'media',tabId:1},sender)).items.length,0);
});

test('HTML and arbitrary binary files are not mistaken for media by their suffix',async()=>{
  for(const [type,url] of [['text/html','https://video.test/movie.mp4'],['application/octet-stream','https://video.test/data.bin']]) {
    const t=setup(type,{minBytes:0});await t.observe(1,'file','', {url});
    assert.equal((await t.send({action:'media',tabId:1})).items.length,0);
  }
});

test('range media sends a full GET using its observed credentials and complete length',async()=>{
  const t=setup('video/mp4');
  await t.observe(1,'range','session=1',{requestHeaders:[{name:'Range',value:'bytes=100-611'},{name:'If-Range',value:'"tag"'}],statusCode:206,responseHeaders:[{name:'Content-Range',value:'bytes 100-611/2097152'}]});
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal(items.length,1);
  assert.equal(items[0].size,2097152);
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,true);
  assert.equal(t.prepared[0].expected_size,2097152);
  assert.equal(t.prepared[0].headers.cookie,'session=1');
  assert.equal(t.prepared[0].headers.range,undefined);
});

test('partial and encoded responses never advertise fragment length as complete media size',async()=>{
  for(const extra of [{statusCode:206},{statusCode:206,responseHeaders:[{name:'Content-Range',value:'bytes 0-511/*'}]},{statusCode:206,responseHeaders:[{name:'Content-Range',value:'bytes 0-511/200'}]},{responseHeaders:[{name:'Content-Encoding',value:'gzip'}]}]) {
    const t=setup('video/mp4'); await t.observe(1,'x','a=1',extra);
    const {items}=await t.send({action:'media',tabId:1}); assert.equal(items.length,1); assert.equal(items[0].size,undefined);
  }
});

test('content scripts can only list and send media from their own tab and frame',async()=>{
  const t=setup('video/mp4',{minBytes:0}); await t.observe(1,'x','a=1');
  const sender={id:'extension',tab:{id:1},frameId:0,url:'https://page.test/1'};
  const {items}=await t.send({action:'media'},sender); assert.equal(items.length,1);
  assert.equal((await t.send({action:'send',tabId:2,id:items[0].id},sender)).ok,false);
  assert.equal((await t.send({action:'send',id:items[0].id},{...sender,tab:{id:2}})).ok,false);
  assert.equal((await t.send({action:'send',id:items[0].id},{...sender,frameId:1})).ok,false);
  assert.equal((await t.send({action:'send',id:items[0].id},{...sender,id:'other-extension'})).ok,false);
  assert.equal((await t.send({action:'send',id:items[0].id,item:{url:'https://evil.test',headers:{cookie:'evil'}}},sender)).ok,true);
  assert.equal(t.prepared[0].url,items[0].url);
  assert.equal((await t.send({action:'media',tabId:1},{id:'extension',url:'https://evil.test'})).ok,false);
});

test('unsafe media explains why sending fails and disabled media is removed',async()=>{
  const t=setup('video/mp4',{minBytes:0}); await t.observe(1,'x','a=1',{requestHeaders:[{name:'X-Custom',value:'private'}]});
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).error,'unsupported_request');
  const disabled=setup('video/mp4',{media:false}); await disabled.observe(1,'x','a=1');
  assert.equal((await disabled.send({action:'media',tabId:1})).items.length,0);
});

test('navigation cannot repopulate media with a response still resolving its tab',async()=>{
  const t=setup('video/mp4',{minBytes:0});t.pauseTab();
  const pending=t.observe(1,'x','secret=1');
  await new Promise(resolve=>setImmediate(resolve));
  t.navigate();t.releaseTab();await pending;
  assert.equal((await t.send({action:'media',tabId:1})).items.length,0);
});

test('same media URL in separate frames retains independent captures and stable IDs',async()=>{
  const t=setup('video/mp4',{minBytes:0});
  await t.observe(1,'x','frame=0');
  const original=(await t.send({action:'media',tabId:1})).items[0];
  await t.observe(1,'y','frame=1',{frameId:1});
  await t.observe(1,'z','frame=0-new');
  const {items}=await t.send({action:'media',tabId:1});assert.equal(items.length,2);
  assert.equal(items.find(item=>item.frameId===0).id,original.id);
  const sender={id:'extension',tab:{id:1},frameId:1,url:'https://page.test/frame'};
  const frame=(await t.send({action:'media'},sender)).items;
  assert.equal(frame.length,1);assert.equal((await t.send({action:'send',id:frame[0].id},sender)).ok,true);
  assert.equal(t.prepared[0].headers.cookie,'frame=1');
});

test('extension-based manifests are detected and stream fragments do not replace them',async()=>{
  const t=setup('application/octet-stream');
  await t.observe(1,'hls','a=1',{url:'https://video.test/movie.m3u8'});
  await t.observe(1,'dash','a=1',{url:'https://video.test/movie.mpd'});
  const {items}=await t.send({action:'media',tabId:1});assert.equal(items.length,2);assert(items.every(item=>item.size===undefined));
  const stream=setup('video/mp2t');
  await stream.observe(1,'hls','a=1',{url:'https://video.test/movie.m3u8'});
  for(let i=0;i<55;i++)await stream.observe(1,String(i),'a=1',{url:`https://video.test/${i}.ts`});
  const result=await stream.send({action:'media',tabId:1});assert.equal(result.items.length,1);assert.match(result.items[0].url,/m3u8$/);
});

test('media detection hands an extensionless mobile playlist to OnesDM with its request headers',async()=>{
  const t=setup('application/vnd.apple.mpegurl',{enabled:false,media:true});
  await t.observe(1,'mobile','fixture=1',{requestHeaders:[
    {name:'User-Agent',value:'Mobile Safari fixture'},
    {name:'Referer',value:'https://page.test/1'},
    {name:'Accept-Language',value:'zh-CN,zh;q=0.9'},
  ]});
  const {items}=await t.send({action:'media',tabId:1});
  assert.equal(items.length,1);
  assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,true);
  assert.equal(t.prepared[0].media_type,'application/vnd.apple.mpegurl');
  assert.equal(t.prepared[0].headers['user-agent'],'Mobile Safari fixture');
  assert.equal(t.prepared[0].headers.referer,'https://page.test/1');
  assert.equal(t.prepared[0].headers['accept-language'],'zh-CN,zh;q=0.9');
});

test('blocking the site or turning off media detection hides resources and prevents sending',async()=>{
  const config={minBytes:0};const t=setup('video/mp4',config);await t.observe(1,'x','private=1');
  const {items}=await t.send({action:'media',tabId:1});assert.equal(items.length,1);
  for(const change of [{blockedDomains:['page.test']},{media:false}]) {
    Object.assign(config,{blockedDomains:[],enabled:true,media:true},change);
    assert.equal((await t.send({action:'media',tabId:1})).items.length,0);
    assert.equal((await t.send({action:'send',tabId:1,id:items[0].id})).ok,false);
  }
  assert.equal(t.prepared.length,0);
});

test('iframe document navigation cannot list or send captures from the reused frame ID',async()=>{
  const t=setup('video/mp4',{minBytes:0});
  await t.observe(1,'old','secret=old',{frameId:3,documentId:'old-document'});
  const oldSender={id:'extension',tab:{id:1},frameId:3,documentId:'old-document',url:'https://frame.test/old'};
  const {items}=await t.send({action:'media'},oldSender);assert.equal(items.length,1);
  const newSender={...oldSender,documentId:'new-document',url:'https://frame.test/new'};
  assert.equal((await t.send({action:'media'},newSender)).items.length,0);
  assert.equal((await t.send({action:'send',id:items[0].id,documentId:'old-document'},newSender)).ok,false);
  await t.observe(1,'new','secret=new',{frameId:3,documentId:'new-document'});
  const latest=(await t.send({action:'media'},newSender)).items;
  assert.equal(latest.length,1);assert.equal((await t.send({action:'send',id:latest[0].id},newSender)).ok,true);
  assert.equal(t.prepared[0].headers.cookie,'secret=new');
  assert.equal((await t.send({action:'send',id:latest[0].id},oldSender)).ok,false);
});

test('document IDs captured with request headers scope media even if response metadata omits them',async()=>{
  const t=setup('video/mp4',{minBytes:0});
  await t.observe(1,'old','secret=old',{frameId:3,requestDocumentId:'old-document'});
  const sender={id:'extension',tab:{id:1},frameId:3,documentId:'new-document',url:'https://frame.test/new'};
  assert.equal((await t.send({action:'media'},sender)).items.length,0);
  // Older Chromium builds omit documentId from both APIs; frame checks remain usable.
  const legacy=setup('video/mp4',{minBytes:0});await legacy.observe(1,'x','secret=legacy',{frameId:3});
  assert.equal((await legacy.send({action:'media'},sender)).items.length,1);
});

test('request and response from different known documents cannot share captured credentials',async()=>{
  const t=setup('video/mp4',{minBytes:0});
  await t.observe(1,'x','secret=old',{frameId:3,documentId:'new-document',requestDocumentId:'old-document'});
  const sender={id:'extension',tab:{id:1},frameId:3,documentId:'new-document',url:'https://frame.test/new'};
  const {items}=await t.send({action:'media'},sender);assert.equal(items.length,1);
  assert.equal((await t.send({action:'send',id:items[0].id},sender)).error,'unsupported_request');
  assert.equal(t.prepared.length,0);
});

test('session restores a media ID and its observed credentials after a worker restart',async()=>{
  const session={};const options={session};
  const first=setup('video/mp4',{minBytes:0},options);
  await first.observe(1,'old','private=restart',{frameId:3,documentId:'player'});
  const sender={id:'extension',tab:{id:1},frameId:3,documentId:'player',url:'https://frame.test/player'};
  const {items}=await first.send({action:'media'},sender);
  const restarted=setup('video/mp4',{minBytes:0},options);
  assert.equal((await restarted.send({action:'send',id:items[0].id},sender)).ok,true);
  assert.equal(restarted.prepared[0].headers.cookie,'private=restart');
  assert.equal(session.access,'TRUSTED_CONTEXTS');
  assert.equal(JSON.stringify([...first.localWrites,...restarted.localWrites]).includes('private=restart'),false);
  assert.equal((await restarted.send({action:'send',id:items[0].id},{...sender,documentId:'new-document'})).ok,false);
  await restarted.observe(1,'refreshed','private=refreshed',{frameId:3,documentId:'player'});
  assert.equal((await restarted.send({action:'media'},sender)).items[0].id,items[0].id);
  assert.equal((await restarted.send({action:'send',id:items[0].id},sender)).ok,true);
  assert.equal(restarted.prepared[1].headers.cookie,'private=refreshed');
  await restarted.observe(1,'new','private=new',{url:'https://video.test/new.mp4'});
  const all=await restarted.send({action:'media',tabId:1});
  assert.equal(new Set(all.items.map(item=>item.id)).size,2);
});

test('expired, navigated and removed media are never restored after a worker restart',async()=>{
  for(const change of ['expire','navigate','remove']) {
    const session={};let now=Date.now();const options={session,now:()=>now};
    const first=setup('video/mp4',{minBytes:0},options);
    await first.observe(1,'old','private=stale');
    const {items}=await first.send({action:'media',tabId:1});
    if(change==='expire')now+=1800001;else first[change]();
    // Wait for the event's session mutation, as Chrome does before suspending.
    await first.send({action:'media',tabId:1});
    const restarted=setup('video/mp4',{minBytes:0},options);
    assert.equal((await restarted.send({action:'media',tabId:1})).items.length,0,change);
    assert.equal((await restarted.send({action:'send',tabId:1,id:items[0].id})).ok,false,change);
  }
});

test('navigation or removal while session restoration is pending cannot resurrect old captures',async()=>{
  for(const action of ['navigate','remove']) {
    const session={};const first=setup('video/mp4',{minBytes:0},{session});
    await first.observe(1,'old','private=old');
    await first.send({action:'media',tabId:1});
    let release;const restoreGate=new Promise(resolve=>release=resolve);
    const restarted=setup('video/mp4',{minBytes:0},{session,restoreGate});
    restarted[action]();release();
    assert.equal((await restarted.send({action:'media',tabId:1})).items.length,0,action);
    const again=setup('video/mp4',{minBytes:0},{session});
    assert.equal((await again.send({action:'media',tabId:1})).items.length,0,action);
  }
});

test('session snapshots retain the50-per-tab bound and coalesce burst updates and ignored segments',async()=>{
  const session={};const first=setup('video/mp4',{minBytes:0},{session});
  for(let i=0;i<60;i++)await first.observe(1,String(i),'private=bounded',{url:`https://video.test/${i}.mp4`});
  await new Promise(resolve=>setTimeout(resolve,180));
  assert.equal(session.writes,1);
  const restarted=setup('video/mp4',{minBytes:0},{session});
  assert.equal((await restarted.send({action:'media',tabId:1})).items.length,50);
  const streamSession={};const stream=setup('video/mp2t',{minBytes:0},{session:streamSession});
  await stream.observe(1,'manifest','private=stream',{url:'https://video.test/movie.m3u8'});
  await new Promise(resolve=>setTimeout(resolve,180));
  assert.equal(streamSession.writes,1);
  for(let i=0;i<60;i++)await stream.observe(1,String(i),'private=stream',{url:`https://video.test/${i}.ts`});
  await new Promise(resolve=>setTimeout(resolve,180));
  assert.equal(streamSession.writes,1);
});
