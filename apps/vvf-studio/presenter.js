"use strict";
const $=id=>document.getElementById(id);
const token=document.querySelector('meta[name="studio-session"]').content;
const scene=$('scene');
let collection,state,view,tick=0,assetId=null,choice=null,track=1,playing=false,
    pending=false,notice="",browserRun=0,browserJob="",lastPreview="",previewURL=null,exportName="Master-N0.vvf";
const fetchJSON=async(path,options={})=>{
  const res=await fetch(path,options);
  const json=await res.json();
  if(!res.ok)throw Error(json.error||("HTTP "+res.status));
  return json;
};
const post=(path,value)=>fetchJSON(path,{method:"POST",headers:{"X-Studio-Token":token,"Content-Type":"application/json"},body:JSON.stringify(value)});
const nodeText=(id,text)=>{const e=$(id);if(e)e.textContent=text;};
const tell=(s)=>{notice=s;nodeText("notice",s);$('alert').textContent=s;};
const label=(id)=>state.assets.find(a=>a.id===id)?.label||"Offline source";
const idempotency=()=>Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,"0")).join("");
const sourceStates=new Map();
let sourcePaint=0,lastSourceKey="",sourceURL=null;
let movie=null, movieRevision=null, previewPoll=0;
function sourceState(){
 if(!assetId)return null;
 if(!sourceStates.has(assetId))sourceStates.set(assetId,{tick:0,in:null,out:null});
 return sourceStates.get(assetId);
}
function baseLength(){return state.graph.clips.reduce((n,c)=>n+c.out-c.in,0);}
const pageNames={library:"Library",edit:"Edit",deliver:"Deliver",operations:"Operations"};
function ratio(){return state.format?state.format[3]/state.format[2]:24;}
function clock(n){
  const base=Math.ceil(ratio());
  const sec=Math.floor(n/base), ff=n%base;
  return [Math.floor(sec/3600),Math.floor(sec/60)%60,sec%60,ff].map(x=>String(x).padStart(2,"0")).join(":");
}
function ranges(){
  let where=0;
  const bases=state.graph.clips.map((a,i)=>{const b={...a,track:0,at:where,index:i,group:"base"};where+=a.out-a.in;return b;});
  return bases.concat((state.graph.layers||[]).map((c,i)=>({...c,index:i,group:"layer"})));
}
const selected=()=>ranges().find(a=>a.group===choice?.group&&a.index===choice?.index);
function clamp(v){return Math.max(0,Math.min(state.frames,v));}
function guardedInt(v){if(!/^\d{1,9}$/.test(String(v)))throw Error("Enter a non-negative frame number.");return Number(v);}
function select(c, seek=true){choice=c?{group:c.group,index:c.index}:null;if(c&&seek)tick=clamp(c.at);}
function selectAt(n){
  const list=ranges().filter(c=>n>=c.at&&n<c.at+c.out-c.in).sort((a,b)=>b.track-a.track);
  select(list[0],false);
}
async function refresh(){
 const s=await fetchJSON("/state");
 if(state&&state.revision!==s.revision){choice=null;pause();previewPoll++;}
 state=s; tick=clamp(tick);
 if(!state.assets.some(x=>x.id===assetId))assetId=state.assets[0]?.id||null;
 if(choice&&!selected())choice=null;
}
function resize(){
 if(!collection)return;
 const scale=Math.min(1.18,Math.max(.76,innerWidth/collection.width));
 scene.style.width=collection.width+"px";
 scene.style.height=collection.height+"px";
 scene.style.zoom=scale;
 $('viewport').style.minHeight=collection.height*scale+"px";
}
window.addEventListener("resize",resize);
function build(){
  lastPreview=""; lastSourceKey=""; sourcePaint++;
  if(sourceURL){URL.revokeObjectURL(sourceURL);sourceURL=null;}
  scene.replaceChildren(); scene.setAttribute("aria-label",pageNames[view]+" workspace");
  for(const n of collection.nodes[view]){
    const e=document.createElement(n.kind==="button"?"button":n.kind==="input"?"input":"div");
    e.id=n.id;e.className="node "+n.kind;
    Object.assign(e.style,{left:n.x+"px",top:n.y+"px",width:n.w+"px",height:n.h+"px",fontSize:n.size+"px"});
    if(n.stroke)e.style.border="1px solid "+n.stroke;
    if(n.kind==="button"){
      e.type="button";e.textContent=n.text;e.style.backgroundColor=n.fill||"#22384c";
      if(n.fill==="#54e2c0"||n.fill==="#54E2C0")e.style.color="#071b1d";
      if(n.id.startsWith("nav_")&&n.id.slice(4)===view)e.setAttribute("aria-current","page");
      e.addEventListener("click",()=>act(n.id));
    }else if(n.kind==="input"){
      e.style.backgroundColor=n.fill||"#101c28";
      e.placeholder=n.text;
      e.setAttribute("aria-label",({seek_value:"Seek to program frame",source_seek_value:"Seek to source frame",export_path:"Output filename"})[n.id]||n.id);
      if(n.id==="seek_value"){
        e.inputMode="numeric";
        e.addEventListener("keydown",event=>{if(event.key==="Enter"){event.preventDefault();act("seek");}});
      }
      if(n.id==="source_seek_value"){
        e.inputMode="numeric";
        e.addEventListener("keydown",event=>{if(event.key==="Enter"){event.preventDefault();act("source_seek");}});
      }
      if(n.id==="export_path"){
        e.value=exportName;
        e.addEventListener("input",()=>{exportName=e.value;});
      }
    }else{
      if(n.text){
        e.textContent=n.text;e.classList.add("label");e.style.color=n.ink||n.fill||"#dce7f2";
        if(n.align==="middle"||n.align==="center")e.style.justifyContent="center";
        if(n.align==="end")e.style.justifyContent="flex-end";
      }else if(n.fill)e.style.backgroundColor=n.fill;
    }
    scene.append(e);
  }
  for(const id of ["project_name","revision","notice","asset_name","asset_info","clip_info","track_info",
                   "playhead","duration","source_playhead","source_range","export_status","export_receipt","audit_status","audit_details"]){
    $(id)?.classList.add("label");
  }
  resize(); draw();
}
function drawAssets(){
 const box=$("asset_list");if(!box)return;
 box.classList.add("asset-list");
 const key=JSON.stringify([assetId,state.assets]);
 if(key===box.dataset.assetKey)return;
 box.dataset.assetKey=key;
 box.replaceChildren();
 if(!state.assets.length){const p=document.createElement("div");p.className="asset-empty";p.textContent="No media imported. Choose a local source to start.";box.append(p);}
 for(const a of state.assets){
   const b=document.createElement("button"),name=document.createElement("strong"),meta=document.createElement("small");
   b.title=a.label;name.textContent=a.label;
   meta.textContent=(a.representation==="RGBV"&&/\.(mp4|m4v|mov|mkv|webm)$/i.test(a.label)?"NORMALIZED RGBV":a.representation)+" · "+a.video.width+" × "+a.video.height+" · "+a.video.count+" frames";
   b.className="asset-item";b.setAttribute("type","button");b.setAttribute("aria-pressed",a.id===assetId);
   b.append(name,meta);b.onclick=()=>{assetId=a.id;draw();box.querySelector('[aria-pressed="true"]')?.focus();};
   box.append(b);
 }
}
function drawTimeline(){
 const host=$("timeline_surface");if(!host)return;
 host.classList.add("timeline");host.setAttribute("aria-label","Picture and linked audio timeline");
 const clips=ranges(), total=Math.max(1,state.frames), scroll=host.scrollTop;
 const key=JSON.stringify([state.revision,tick,choice,track,total]);
 if(host.dataset.trackKey===key)return;
 host.dataset.trackKey=key;
 const oldFocus=host.contains(document.activeElement)?document.activeElement.dataset.trackFocus:null;
 host.replaceChildren();
 const h=(tag,klass,label)=>{const a=document.createElement(tag);a.className=klass;if(label)a.textContent=label;return a;};
 function line(row,isRuler=false){
   const bar=h("div",isRuler?"track ruler":"track");
   const name=h(isRuler||!row?"div":"button","track-name",isRuler?"FRAME":"V"+(row+1));
   if(!isRuler&&row>0){
     name.type="button";name.setAttribute("aria-pressed",track===row);
     name.dataset.trackFocus="track-"+row;
     name.onclick=()=>{track=row;draw();};
   }
   const lane=h("div","track-stage");
   lane.addEventListener("click",event=>{
     const rect=lane.getBoundingClientRect();
     tick=clamp(Math.floor((event.clientX-rect.left)/rect.width*total));
     pause();selectAt(tick);draw();
   });
   if(isRuler&&state.frames){
     const marks=Math.min(5,total);
     for(let i=0;i<marks;i++){
       const t=Math.floor(i*total/marks),tag=h("span","ticklabel",String(t).padStart(3,"0"));
       tag.style.left=100*t/total+"%";lane.append(tag);
     }
   }
   for(const c of isRuler?[]:clips.filter(q=>q.track===row)){
     const b=h("button","clip"+(row?" layer":""),label(c.asset));
     b.type="button";b.style.left=100*c.at/total+"%";b.style.width=100*(c.out-c.in)/total+"%";
     b.setAttribute("aria-label",label(c.asset)+", frames "+c.at+" to "+(c.at+c.out-c.in));
     b.setAttribute("aria-pressed",choice?.group===c.group&&choice?.index===c.index);
     b.dataset.trackFocus=c.group+"-"+c.index;
     b.title=label(c.asset)+" · source "+c.in+"–"+c.out+" (exclusive)";
     b.onclick=event=>{event.stopPropagation();pause();select(c);draw();};
     lane.append(b);
   }
   if(state.frames){const p=h("div","play-line");p.style.left=100*tick/total+"%";lane.append(p);}
   bar.append(name,lane);host.append(bar);
 }
 line(0,true);
 for(const row of [...new Set([0,track,...clips.map(c=>c.track)])].sort((a,b)=>b-a))line(row);
 const audioRow=h("div","track audio-row");
 const audioName=h("div","track-name","A1");
 audioName.title="Audio follows the base picture track. Upper video tracks do not replace it.";
 const audioLane=h("div","track-stage");
 for(const c of clips.filter(q=>q.track===0)){
   const asset=state.assets.find(a=>a.id===c.asset);
   const block=h("span","audio-block"+(asset?.audio?"":" silent"),asset?.audio?"Linked PCM":"Silence");
   block.style.left=100*c.at/total+"%";block.style.width=100*(c.out-c.in)/total+"%";
   block.title=label(c.asset)+(asset?.audio?" · linked source audio":" · no source audio");
   audioLane.append(block);
 }
 audioRow.append(audioName,audioLane);host.append(audioRow);
 host.scrollTop=scroll;
 if(oldFocus)for(const b of host.querySelectorAll("button"))if(b.dataset.trackFocus===oldFocus){b.focus({preventScroll:true});break;}
}
async function requestMonitor(){
 const m=$("monitor_surface");
 if(!m)return;
 m.classList.add("monitor");m.setAttribute("aria-label","Program monitor");
 if(movie&&movieRevision===state.revision&&movie.parentNode===m)return;
 const tag=state.revision+":"+tick;
 if(tag===lastPreview)return;
 lastPreview=tag;
 if(!state.frames||tick===state.frames){
   browserRun++;m.replaceChildren();m.removeAttribute("aria-busy");
   const blank=document.createElement("span");blank.textContent=state.frames?"End of sequence":"Append media to see the program frame.";m.append(blank);return;
 }
 const run=++browserRun;

 const previous=m.querySelector("img");
 const loading=document.createElement("span");
 loading.className="frame-loading";
 loading.textContent="Reading frame "+tick+"…";
 m.querySelector(".frame-loading")?.remove();
 if(previous) m.append(loading); else m.replaceChildren(loading);


 m.setAttribute("aria-busy","true");
 try{
   const r=await fetch("/frame?revision="+state.revision+"&tick="+tick);
   if(!r.ok)throw Error((await r.json()).error);
   const blob=await r.blob();
   if(run!==browserRun||$("monitor_surface")!==m)return;
   const next=URL.createObjectURL(blob), im=document.createElement("img");
   im.alt="Program frame "+tick;im.src=next;
   try{await im.decode();}catch(e){URL.revokeObjectURL(next);throw e;}
   if(run!==browserRun||$("monitor_surface")!==m){URL.revokeObjectURL(next);return;}
   m.replaceChildren(im);
   if(previewURL)URL.revokeObjectURL(previewURL);
   previewURL=next;
 }catch(e){
   if(run!==browserRun||$("monitor_surface")!==m)return;
   if(playing)pause();
   m.replaceChildren();const blank=document.createElement("span");blank.textContent=e.message;m.append(blank);
   if(e.message.includes("busy"))lastPreview="";
 }finally{
   if(run===browserRun)m.removeAttribute("aria-busy");
 }
}
async function renderSource(a,ss){
 const m=$("source_monitor_surface");
 if(!m)return;
 m.classList.add("monitor");m.setAttribute("aria-label","Source monitor");
 const key=a?.id+":"+ss?.tick;
 if(key===lastSourceKey)return;
 lastSourceKey=key;
 const generation=++sourcePaint;
 const stale=()=>generation!==sourcePaint||$("source_monitor_surface")!==m;
 const label=document.createElement("span");
 label.textContent=a?"Reading source frame "+ss.tick+"…":"Select a source in Media.";
 m.replaceChildren(label);
 if(!a)return;
 m.setAttribute("aria-busy","true");
 try{
   let response;
   for(let attempts=0;attempts<5;attempts++){
     if(stale())return;
     response=await fetch("/source-frame?asset="+encodeURIComponent(a.id)+"&tick="+ss.tick);
     if(response.status!==409)break;
     await new Promise(resolve=>setTimeout(resolve,90));
   }
   if(!response.ok)throw Error((await response.json()).error);
   const blob=await response.blob();
   if(stale())return;
   const url=URL.createObjectURL(blob),img=document.createElement("img");
   img.alt="Source frame "+ss.tick;img.src=url;
   try{await img.decode();}catch(err){URL.revokeObjectURL(url);throw err;}
   if(stale()){URL.revokeObjectURL(url);return;}
   if(sourceURL)URL.revokeObjectURL(sourceURL);
   sourceURL=url;m.replaceChildren(img);
 }catch(e){if(!stale())label.textContent=e.message;}
 finally{if(!stale())m.removeAttribute("aria-busy");}
}
function receiptLine(r){
 if(!r)return "";
 if(r.format==="MP4"){
   const delta=Number(r.verification?.sync_end_delta_ms||0);
   return "H.264 picture + AAC audio · end timing Δ "+delta.toFixed(2)+" ms · lossy";
 }
 if(r.format==="VVF+PCM ZIP")return "Verified N0 picture · exact edited PCM · member hashes checked";
 return r.verification||"Verified local output";
}
function draw(){
 const a=state.assets.find(x=>x.id===assetId), c=selected(), t=c?c.in+tick-c.at:-1;
 const layer=c?.group==="layer", inClip=!!c&&t>=c.in&&t<c.out, inside=inClip&&t>c.in;
 const ss=sourceState(), job=state.jobs.at(-1);
 const marked=!!a&&ss.in!==null&&ss.out!==null&&ss.in<=ss.out;
 const range=ss ? "In "+(ss.in??"—")+" · Out "+(ss.out??"—")+(marked?" · "+(ss.out-ss.in+1)+" frames":"") : "No source range";
 const canEdit=marked&&tick<=baseLength();
 const binding={
   project_name:state.project, revision:"REV "+String(state.revision).padStart(3,"0"),
   asset_audio_info:a?(a.audio?"Stereo PCM 48 kHz · follows V1":"Picture only · silence on V1"):"No source",
   monitor_mode:movie?"PROXY":"FRAME",
   preview_audio:"Audio follows V1 · upper tracks are picture only",
   preview_status:state.proxy?.status==="ready"?"Ready · playback proxy · "+state.proxy.prepare_seconds.toFixed(2)+" s to build":
      state.proxy?.status==="running"?"Building audible proxy…":state.proxy?.status==="failed"?state.proxy.error:"No proxy for this revision",
   asset_name:a?a.label:"No media selected",asset_info:a? a.representation+" / "+a.video.width+" × "+a.video.height+" / "+a.video.count+" F":"No source",
   clip_info:c?label(c.asset)+" · source "+c.in+"–"+c.out+" · "+(c.out-c.in)+" frames":"Select a timeline clip.",
   track_info:"TARGET V"+(track+1)+(c?" / SELECTED V"+(c.track+1):""),
   playhead:clock(tick),duration:state.frames+" frames",
   source_playhead:ss?"F "+String(ss.tick).padStart(5,"0"):"No source",source_range:range,
   destination_detail:tick<=baseLength()?"V1 destination · frame "+tick:"Outside V1 · seek to V1",
   notice:notice||"Local project · no cloud delivery",
   export_status:job?(job.revision!==state.revision?"EARLIER EXPORT · ":"")+job.status.toUpperCase()+"  /  REV "+job.revision:"READY TO QUEUE",
   export_receipt:job?.receipt?"SHA-256  "+job.receipt.output_sha256+"\n"+job.receipt.frames+" frames  ·  "+job.receipt.bytes.toLocaleString()+" bytes\n"+receiptLine(job.receipt):
     job?.error|| (job?"Checking reconstruction before publication.":"No verified output in this session."),
   audit_status:"Project readable  ·  "+state.assets.length+" assets  ·  "+state.frames+" frames",
   audit_details:state.recent.length?state.recent.join("\n"):"No operations in this session."
 };
 for(const [id,text] of Object.entries(binding))nodeText(id,text);
 if(view==="edit")nodeText("clip_title",layer?"Selected layer":"Base clip");
 const receipt=$("export_receipt");
 if(receipt&&!$("download_export")){
   const completed=state.jobs.filter(x=>x.status==="verified").slice(-3).reverse();
   if(completed.length){
      const links=document.createElement("span");links.className="delivery-links";
      completed.forEach((row,n)=>{
        const link=document.createElement("a");
        link.href="/download?job="+encodeURIComponent(row.id);link.textContent="Download "+row.name;
        link.title="Verified export · revision "+row.revision;
        if(n===0)link.id="receipt_download";
        links.append(link);
      });
      receipt.replaceChildren(document.createTextNode(binding.export_receipt+"\n"),links);
   }
 }

 if($("seek_value")&&document.activeElement!==$("seek_value"))$("seek_value").value=String(tick);
 if($("source_seek_value")&&document.activeElement!==$("source_seek_value"))$("source_seek_value").value=ss?String(ss.tick):"";
 if($("play_toggle"))$("play_toggle").textContent=playing?"Pause":(state.proxy?.status==="ready"?"Play preview":"Step playback");
 if($("preview_timeline"))$("preview_timeline").textContent=state.proxy?.status==="ready"?(playing?"Pause audible preview":"Play with audio"):
       state.proxy?.status==="running"?"Building…":"Build audible preview";
 const controls={asset_previous:state.assets.length>1,asset_next:state.assets.length>1,append:!!a,
   clip_previous:state.graph.clips.length>1,clip_next:state.graph.clips.length>1,previous:tick>0,next:state.frames>0&&tick<state.frames,
   source_previous:!!a&&ss.tick>0,source_next:!!a&&ss.tick<a.video.count-1,
   source_seek:!!a,source_mark_in:!!a,source_mark_out:!!a,source_clear_marks:!!ss&&(ss.in!==null||ss.out!==null),
   insert_range:canEdit,overwrite_range:canEdit,
   seek:state.frames>0,play_toggle:state.frames>0,split:inside&&!layer,trim_begin:inClip&&!layer,trim_end:inClip&&!layer,delete:!!c&&!layer,
   undo:state.undo,redo:state.redo,layer_next:ranges().some(c=>c.group==="layer"),place_layer:!!a,
   move_layer:!!layer,split_layer:inside&&layer,delete_layer:!!layer,
   render:!!state.codec&&state.frames>0&&job?.status!=="running",
   export_master:!!state.codec&&state.frames>0&&job?.status!=="running",
   export_mp4:state.frames>0&&job?.status!=="running",
   preview_timeline:state.frames>0&&!state.proxy_running,
   download_export:!!job&&job.status==="verified",import_local:!state.ingesting};
 for(const [id,enabled] of Object.entries(controls))if($(id))$(id).disabled=pending||!enabled;
 drawAssets();drawTimeline();void renderSource(a,ss);return requestMonitor();
}
function pause(){
 playing=false;
 if(movie){movie.pause();movie.removeAttribute("src");movie.load();movie=null;movieRevision=null;
    lastPreview="";browserRun++;}
}
async function audible(){
 if(movie&&movieRevision===state.revision){
   if(movie.paused){try{await movie.play();}catch(e){tell(e.message);}}
   else movie.pause();
   return;
 }
 const monitor=$("monitor_surface");
 if(!monitor||state.proxy?.status!=="ready")return;
 browserRun++;lastPreview="";
 const v=document.createElement("video");movie=v;movieRevision=state.revision;
 v.controls=true;v.playsInline=true;v.preload="auto";v.setAttribute("aria-label","Audible program preview proxy");
 v.addEventListener("loadedmetadata",()=>{if(movie===v&&tick>0&&tick<state.frames)v.currentTime=tick/ratio();});
 v.addEventListener("play",()=>{if(movie===v){playing=true;nodeText("play_toggle","Pause");nodeText("preview_timeline","Pause audible preview");}});
 v.addEventListener("pause",()=>{if(movie===v){playing=false;nodeText("play_toggle","Play preview");nodeText("preview_timeline","Play with audio");}});
 v.addEventListener("timeupdate",()=>{
    if(movie!==v)return;
    tick=clamp(Math.floor(v.currentTime*ratio()));nodeText("playhead",clock(tick));
    if($("seek_value")&&document.activeElement!==$("seek_value"))$("seek_value").value=String(tick);
    nodeText("destination_detail","V1 destination · frame "+tick);drawTimeline();
 });
 v.addEventListener("error",()=>{if(movie===v)tell("Browser could not play the proxy.");});
 v.src="/proxy-media?revision="+encodeURIComponent(state.revision);
 monitor.removeAttribute("aria-busy");monitor.replaceChildren(v);nodeText("monitor_mode","PROXY");
 try{await v.play();}catch(e){if(movie===v)tell("Preview loaded. Press Play on the video to enable sound.");}
}
async function watchPreview(revision,serial){
 while(view==="edit"&&serial===previewPoll&&state.revision===revision){
   await new Promise(r=>setTimeout(r,350));
   if(view!=="edit"||serial!==previewPoll)break;
   try{
     await refresh();draw();
     if(state.revision!==revision||state.proxy?.status!=="running"){
       if(state.revision===revision&&state.proxy?.status==="ready")tell("Audible preview ready. Press Play with audio.");
       else if(state.proxy?.status==="failed")tell(state.proxy.error);
       break;
     }
   }catch(e){tell(e.message);break;}
 }
}
async function play(){
 if(state.proxy?.status==="ready")return audible();
 if(playing){pause();draw();return;}
 if(tick>=state.frames-1)tick=0;
 playing=true;await draw();
 // Sequential preview: never promise real-time; no overlapping reconstruction.
 while(playing&&tick<state.frames-1&&view==="edit"){
   const start=performance.now();await new Promise(r=>setTimeout(r,Math.max(32,1000/ratio()-(performance.now()-start))));
   if(!playing||view!=="edit")break;
   tick++;await draw();
 }
 pause();draw();
}
async function act(id){
 if(id.startsWith("nav_")){
   pause();browserRun++;const next=id.slice(4);if(!collection.nodes[next])return;
   view=next;build();$("nav_"+view)?.focus({preventScroll:true});
   if(view==="edit")void refresh().then(()=>{
     if(view!=="edit")return;
     draw();if(state.proxy?.status==="running")void watchPreview(state.revision,++previewPoll);
   }).catch(e=>tell(e.message));
   return;
 }
 if(pending||$(id)?.disabled)return;
 const c=selected(),t=c?c.in+tick-c.at:0, a=state.assets.find(a=>a.id===assetId);
 const ss=sourceState();
 const boundary=c?{[c.group==="layer"?"layer":"clip"]:c.index}:{};
 let command=null;
 try{
   if(id!=="play_toggle"&&id!=="preview_timeline")pause();
   switch(id){
     case "asset_previous":case "asset_next":{
       const i=state.assets.indexOf(a);assetId=state.assets[(i+(id==="asset_next"?1:-1)+state.assets.length)%state.assets.length].id;break;
     }
     case "clip_previous":case "clip_next":{
       const list=ranges().filter(c=>c.group==="base");
       const i=list.findIndex(q=>c?.group===q.group&&c.index===q.index);
       const n=i<0?0:(i+(id==="clip_next"?1:-1)+list.length)%list.length;
       select(list[n]);break;
     }
     case "previous":case "next": tick=clamp(tick+(id==="next"?1:-1));if(!c)selectAt(tick);break;
     case "seek":{
       const desired=guardedInt($("seek_value")?.value);
       if(desired>state.frames)throw Error("Choose a program frame from 0 to "+state.frames+".");
       tick=desired;if(!c)selectAt(tick);tell("Program position "+tick+" · "+clock(tick));break;
     }
     case "source_previous":case "source_next":
       if(!a||!ss)return;
       ss.tick=Math.max(0,Math.min(a.video.count-1,ss.tick+(id==="source_next"?1:-1)));break;
     case "source_seek":{
       if(!a||!ss)return;
       const frame=guardedInt($("source_seek_value")?.value);
       if(frame>=a.video.count)throw Error("Source frame must be from 0 to "+(a.video.count-1)+".");
       ss.tick=frame;break;
     }
     case "source_mark_in":case "source_mark_out":
       if(!ss)return;
       if(id==="source_mark_in"){
         if(ss.out!==null&&ss.tick>ss.out)throw Error("Source In cannot be after Out. Clear marks to start again.");
         ss.in=ss.tick;
       }else{
         if(ss.in!==null&&ss.tick<ss.in)throw Error("Source Out cannot be before In. Clear marks to start again.");
         ss.out=ss.tick;
       }
       tell("Source "+(id==="source_mark_in"?"In":"Out (inclusive)")+" · frame "+ss.tick+".");
       break;
     case "source_clear_marks":
       if(!ss)return;ss.in=null;ss.out=null;tell("Source marks cleared.");break;
     case "insert_range":case "overwrite_range":
       if(!a||ss.in===null||ss.out===null||ss.in>ss.out)throw Error("Mark a valid source In and Out first.");
       if(tick>baseLength())throw Error("Choose a V1 frame or the end of V1.");
       command={op:id==="insert_range"?"insert-range":"overwrite-range",asset:a.id,in:ss.in,out:ss.out+1,at:tick};break;
     case "play_toggle":return play();
     case "preview_timeline":{
       if(state.proxy?.status==="ready")return audible();
       await post("/proxy",{revision:state.revision});await refresh();draw();
       void watchPreview(state.revision,++previewPoll);break;
     }
     case "track_next":track=track%31+1;break;
     case "layer_next":{
       const list=ranges().filter(q=>q.group==="layer");
       const i=list.findIndex(q=>c?.group===q.group&&q.index===c.index);
       select(list[(i+1)%list.length]);break;
     }
     case "append":command={op:"append",asset:a.id,in:0,out:a.video.count};break;
     case "place_layer":command={op:"place",track,at:tick,asset:a.id,in:0,out:a.video.count};break;
     case "split":case "split_layer":
       if(!c||t<=c.in||t>=c.out)throw Error("Place the playhead inside the selected clip.");
       command={op:c.group==="layer"?"split-layer":"split",...boundary,at:t};break;
     case "trim_begin":case "trim_end":
       command={op:c.group==="layer"?"trim-layer":"trim",...boundary,
                in:id==="trim_begin"?t:c.in,out:id==="trim_end"?t+1:c.out};break;
     case "delete":case "delete_layer":command={op:c.group==="layer"?"delete-layer":"delete",...boundary};break;
     case "move_layer":command={op:"move-layer",layer:c.index,track,at:tick};break;
     case "undo":case "redo":command={op:id};break;
     case "ops_refresh":await refresh();tell("Project status refreshed.");break;
     case "export_mp4":case "export_master":case "render":{
       pending=true;draw();
       const suffix={export_mp4:".mp4",export_master:".zip",render:".vvf"}[id];
       const name=exportName.replace(/\.(?:vvf|mp4|zip)$/i,"")+suffix;
       const result=await post("/export",{name,revision:state.revision});
       browserJob=result.job;await refresh();
       tell("Export queued against revision "+state.revision+".");
       monitorJob();break;
     }
     case "download_export":location.href="/download?job="+encodeURIComponent(state.jobs.at(-1).id);break;
     case "import_local":$("file").click();break;
     default:throw Error("This control has no bound action.");
   }
   if(command){
     pending=true;draw();
     const expected=state.revision;
     await post("/edit",{command,revision:expected,id:idempotency()});
     await refresh();
     selectAt(tick);
     tell("Committed "+command.op.replaceAll("-"," ")+" · revision "+state.revision+".");
   }
 }catch(e){
   if(e.message.includes("stale"))await refresh();
   tell(e.message);
 }finally{
   pending=false;draw();
   const e=$(id);
   if(e?.disabled&&document.activeElement===document.body)$("nav_"+view)?.focus({preventScroll:true});
 }
}
async function monitorJob(){
 const job=browserJob;
 while(job===browserJob){
   await new Promise(r=>setTimeout(r,550));
   try{
     await refresh();draw();
     const j=state.jobs.find(x=>x.id===job);
     if(!j||j.status!=="running"){if(j)tell(j.status==="verified"?"Export checked · "+receiptLine(j.receipt):j.error);break;}
   }catch(e){tell(e.message);break;}
 }
}
let inputFile=null;
$("file").addEventListener("change",()=>{
 inputFile=$("file").files[0];if(!inputFile)return;
 $("import_name").textContent=inputFile.name;$("discard_audio").checked=false;$("import_dialog").showModal();
});
$("import_dialog").addEventListener("close",async()=>{
 const f=inputFile;
 inputFile=null;$("file").value="";
 if($("import_dialog").returnValue!=="import"||!f)return;
 pending=true;tell("Importing "+f.name+"…");draw();
 try{
   const res=await fetchJSON("/import",{method:"POST",headers:{"X-Studio-Token":token,"X-File-Name":encodeURIComponent(f.name),
     "X-Frame-Rate":$("import_fps").value,"X-Discard-Audio":$("discard_audio").checked?"yes":"no"},body:f});
   assetId=res.asset;await refresh();tell("Imported "+f.name+(state.assets.find(a=>a.id===res.asset)?.audio?" with stereo audio.":" (picture only)."));
 }catch(e){tell(e.message);}
 finally{pending=false;draw();}
});
document.addEventListener("keydown",event=>{
 if($("import_dialog").open||["INPUT","TEXTAREA","SELECT"].includes(event.target.tagName))return;
 const commandKey=event.ctrlKey||event.metaKey;
 if(commandKey&&event.key.toLowerCase()==="z"&&view==="edit"){
   event.preventDefault();act(event.shiftKey?"redo":"undo");return;
 }
 if(view!=="edit"||commandKey||event.altKey||event.repeat)return;
 if(event.shiftKey&&["i","o"].includes(event.key.toLowerCase())){
   event.preventDefault();act(event.key.toLowerCase()==="i"?"source_mark_in":"source_mark_out");return;
 }
 const keys={",":"insert_range",".":"overwrite_range",ArrowLeft:"previous",ArrowRight:"next",i:"trim_begin",o:"trim_end",s:selected()?.group==="layer"?"split_layer":"split"," ":"play_toggle"};
 if(event.key===" "&&event.target.tagName==="BUTTON")return;
 if(keys[event.key]){event.preventDefault();act(keys[event.key]);}
});
(async()=>{
 try{collection=await fetchJSON("/collection");view=collection.start;await refresh();build();document.body.dataset.ready="true";}
 catch(e){scene.textContent="Studio could not open the project: "+e.message;}
})();
