'use strict';
const one = s => document.querySelector(s);
const all = s => [...document.querySelectorAll(s)];
const reduce = matchMedia('(prefers-reduced-motion: reduce)');
const compact = matchMedia('(max-width:790px)');
const hero = one('.hero'), how = one('#how'), scene = one('.demo'), emblem = one('.emblem');
const nav = one('nav'), menu = one('.menu');
function setMenu(open) {
  menu.setAttribute('aria-expanded', String(open));
  nav.classList.toggle('open', open);
}
menu.onclick = () => setMenu(!nav.classList.contains('open'));
document.addEventListener('click',e => {if(!menu.contains(e.target)) setMenu(false)});
document.addEventListener('keydown',e => {
  if(e.key === 'Escape' && nav.classList.contains('open')) {setMenu(false);menu.focus()}
});
compact.addEventListener('change', () => setMenu(false));

// Layers of the shoreline, based on the invitation in the film.
const clamp = v => Math.min(1,Math.max(0,v));
one('.sea').innerHTML = '<svg viewBox="0 0 640 320" preserveAspectRatio="none">' +
  Array.from({length:31},(_,i) => {
    const y = 45 + 9.8*i, a = 37*Math.sin(i/6);
    return '<path d="M-2 '+y+' Q80 '+(y+a-42)+' 180 '+(y+9)+' T405 '+(y+4)+' T665 '+(y-14)+' V333H-2Z" fill="#faf9f5" stroke="#242421" stroke-width="1.4"/>';
  }).join('') + '</svg>';
one('.halos').innerHTML = Array.from({length:13},(_,i) => '<i style="--i:'+i+'"></i>').join('');
const canvas = one('#ripple'), ctx = canvas.getContext('2d');
let cw=0,ch=0,ratio=1,prev=-1;
function measure(){
  ratio = Math.min(devicePixelRatio||1,2);
  cw=canvas.clientWidth; ch=canvas.clientHeight;
  canvas.width=Math.round(cw*ratio); canvas.height=Math.round(ch*ratio);
  ctx.setTransform(ratio,0,0,ratio,0,0);
  prev=-1; schedule();
}
function shoreline(p){
  if(Math.abs(prev-p)<.003)return;
  prev=p;
  ctx.clearRect(0,0,cw,ch);
  const mobile=compact.matches, n=mobile?16:27;
  ctx.lineWidth=mobile ? .92 : 1.1; ctx.strokeStyle='#23231f';
  for(let i=0;i<n;i++){
    const t=i/(n-1), ox=(mobile?-.22:.155)-p*.11, w=1-ox;
    const point=(x,y)=>[(ox+x*w)*cw,(y-p*.08)*ch];
    ctx.beginPath();
    ctx.moveTo(...point(-.02,1.22));
    ctx.bezierCurveTo(...point(.16,1.19-t*.62),...point(.29,.36+t*.83),...point(.5,.69+t*.22));
    ctx.bezierCurveTo(...point(.69,.989-.33*t),...point(.76,1.09-t*.75),...point(.94,.32+t*.5));
    ctx.bezierCurveTo(...point(1.06,-.193+t*1.047),...point(1.16,.04+t*.66),...point(1.24,.16+t*.33));
    ctx.stroke();
  }
}
let queued=false;
function schedule(){ if(!queued){queued=true;requestAnimationFrame(scrollFrame)} }
function scrollFrame(){
  queued=false;
  const h = innerHeight, top=hero.getBoundingClientRect(), box=how.getBoundingClientRect(),
        sun=scene.getBoundingClientRect(), mark=emblem.getBoundingClientRect();
  const shift=reduce.matches?0:clamp(scrollY/top.height);
  document.querySelectorAll('.key img').forEach(img=>{const state=top.bottom>=0?'running':'paused';if(img.style.animationPlayState!==state)img.style.animationPlayState=state});
  if(top.bottom>=0){
    hero.style.setProperty('--shift',shift.toFixed(3));
    shoreline(shift);
  }
  if(box.top<h && box.bottom>0){
    const fraction=compact.matches?(h-sun.top)/(sun.height*.84):
      (.44*h-box.top)/(.44*h+Math.max(0,box.height-h)*.76);
    const p=reduce.matches?1:clamp(fraction);
    scene.style.setProperty('--reveal',p.toFixed(3));
    if(!running && !played) updateSample(p>.75 || reduce.matches, p);
  }
  if(mark.top<h && mark.bottom>0){
    const p=reduce.matches ? .5 : clamp((h-mark.top)/(h+mark.height));
    emblem.style.setProperty('--spin',p.toFixed(4));
  }
}
hero.addEventListener('pointermove',e => {
  if(e.pointerType!=='mouse'||reduce.matches)return;
  hero.style.setProperty('--mx',e.clientX/innerWidth*2-1);
  hero.style.setProperty('--my',e.clientY/innerHeight*2-1);
});
hero.addEventListener('pointerleave', () => {
  hero.style.setProperty('--mx',0);hero.style.setProperty('--my',0);
});
addEventListener('scroll',schedule,{passive:true});
addEventListener('resize',measure);
reduce.addEventListener('change',measure);

// The sample is local audio from the Agam film. No microphone permissions.
const voice = one('#voice'), sample = one('#sample'), statusText = one('#sample-status');
const sentence=one('.sentence'), listen=one('.listen span');
const levels = [0.187,0.145,0.158,0.166,0.128,0.184,0.171,0.16,0.17,0.162,0.169,0.166,0.164,0.155,0.129,0.15,0.143,0.14,0.84,1,1,1,1,1,1,1,0.377,0.148,0.105,0.137,0.165,0.149,0.197,0.26,0.335,1,1,1,1,1,1,1,1,1,1,1,1,0.428,0.164,0.104,0.113,0.1,0.141,0.129,0.549,1,1,1,1,1,1,1,0.888,0.705,0.467,1,1,1,1,0.319,0.202,0.188,0.18,0.176,0.175,0.166,0.19,0.289,1,1,1,1,1,1,1,1,1,1,1,1,1,1,0.974,0.939,0.878,0.616,0.35,0.206,0.223,0.168,0.132,0.14,0.183,0.158,0.13,0.18,0.129,0.166,0.151,0.159,0.194,0.177,0.198,0.213,0.186,0.193,0.19,0.184,0.204,0.223,0.227,0.167,0.169,0.218,0.164,0.139,0.174,0.19,0.188,0.155,0.197,0.221,0.194,0.21,0.193,0.186,0.156,0.167,0.164,0.147,0.526,1,1,1,1,0.71,0.184,0.122,0.104,0.142,0.215,0.128,0.158,0.157,0.188,0.19,0.175,0.208,0.223,1,1,1,0.965,0.66,0.685,0.484,0.254,0.18,0.123,0.103,0.222,0.15,0.136,0.431,0.486,0.259,0.193,0.148,0.135,0.128,0.144,0.127,0.145,0.113,0.111,0.113,0.116,0.111,0.098,0.073,0.14,0.143,0.139,0.111,0.169,0.146,0.177,0.179,0.201,0.2,0.176,0.166,0.195,0.163,0.152];
let running=false, played=false, audioFrame;
one('.bars').innerHTML='<i></i>'.repeat(9);
const bars=all('.bars i');
function updateSample(done,t){
  scene.classList.toggle('done',done);
  sentence.hidden=!done;
  listen.textContent=done?'Inserted':'Listening';
  if(!done) bars.forEach((bar,i) => {
    const lvl = levels[(Math.floor(t*(levels.length-1))+i*2)%levels.length] || .08;
    bar.style.height=(4+lvl*(18-Math.abs(i-4)*1.55))+'px';
  });
}
function showSample(){
  if(!running)return;
  updateSample(false,reduce.matches ? .33 : voice.currentTime/(voice.duration||3.4));
  if(!reduce.matches)audioFrame=requestAnimationFrame(showSample);
}
function endSample(message){
  cancelAnimationFrame(audioFrame);
  running=false;played=true;
  voice.pause();sample.classList.remove('playing');
  one('#sample span').textContent='Play again';
  updateSample(true,1);statusText.textContent=message || sentence.textContent;
}
sample.onclick = () => {
  if(running){endSample('Playback stopped.');return}
  voice.currentTime=0;running=true;sample.classList.add('playing');
  one('#sample span').textContent='Stop example';
  statusText.textContent='Playing sample dictation.';
  showSample();
  voice.play().catch(()=>endSample('Audio unavailable. '+sentence.textContent));
};
voice.onended=()=>endSample();
voice.onerror=()=>endSample('Audio unavailable. '+sentence.textContent);

// Native disclosures retain reading order with keyboard navigation.
const features=all('[data-mode]');
features.forEach(d => d.addEventListener('toggle',() => {
  if(!d.open)return;
  features.forEach(other => {if(other!==d)other.open=false});
  one('.examples').dataset.active=d.dataset.mode;
  all('.example').forEach((el,i)=>el.classList.toggle('current',String(i)===d.dataset.mode));
}));
function openPrivacy(){ one('#privacy').open=true }
all('a[href="#privacy"]').forEach(a=>a.addEventListener('click',openPrivacy));
if(location.hash==='#privacy')openPrivacy();
addEventListener('hashchange',()=>{if(location.hash==='#privacy')openPrivacy()});
const film=one('#video'), player=one('video'), get=one('#get');
function openPanel(d){
  if(running)endSample('Playback stopped.');
  d.showModal();
}
all('[data-download]').forEach(b=>b.onclick=()=>openPanel(get));
all('[data-film]').forEach(b=>b.onclick=()=>{
  const url=matchMedia('(orientation: portrait)').matches?'assets/vertical.mp4':'assets/agam.mp4';
  one('.fallback').hidden=true;
  one('.fallback a').href=url;
  openPanel(film);
  if(player.getAttribute('src')!==url)player.src=url;
  player.currentTime=0;
  player.play().catch(err=>{if(err.name!=='AbortError'&&film.open)one('.fallback').hidden=false});
});
player.onerror=()=>{one('.fallback').hidden=false};
film.addEventListener('close',()=>{player.pause()});
all('[data-close]').forEach(b=>b.onclick=()=>b.closest('dialog').close());
if (!('closedBy' in HTMLDialogElement.prototype)) {
  all('dialog').forEach(d=>d.addEventListener('click',e=>{
    if(e.target!==d)return;
    const r=d.getBoundingClientRect();
    if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)d.close();
  }));
}
measure();
document.fonts.ready.then(measure);
