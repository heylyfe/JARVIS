// Original drawings: one set, same front light, one rose part, the frames of a loop each.
const g=v=>`rgb(${v},${v},${v})`,P=(p,f)=>`<polygon points="${p}" fill="${f}"/>`,R=(x,y,w,h,f)=>`<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${f}"/>`;
const L=(id,x1,y1,x2,y2,a,b)=>`<linearGradient id="${id}" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}"><stop offset="0" stop-color="${g(a)}"/><stop offset="1" stop-color="${g(b)}"/></linearGradient>`;
const envelope=up=>{const y=158-up;const front=f=>P('56,150 220,262 56,330',f?'#000':g(120))+P('384,150 220,262 384,330',f?'#000':g(75))+P('56,336 220,222 384,336','#000')+(f?'':P('74,336 220,238 366,336','url(#p)'));
 const cut='<clipPath id="k"><rect x="0" y="0" width="440" height="300"/></clipPath>';
 return{ink:cut+L('p',0,0,1,0,235,150)+P('56,146 220,34 384,146',g(45))+`<g clip-path="url(#k)">`+R(82,y-10,276,300,'#000')+R(94,y,252,300,'#fff')+R(116,y+26,104,13,'#000')+R(116,y+58,132,13,'#000')+R(272,y+12,60,58,'#000')+'</g>'+front(false),rose:cut+`<g clip-path="url(#k)">`+R(280,y+18,44,45,'#fff')+'</g>'+front(true)}};
const picture=y=>{const hill='70,282 190,120 214,108 238,120 370,282';return{
 ink:`<rect x="38" y="30" width="364" height="286" fill="none" stroke="${g(225)}" stroke-width="22"/>`+P('70,282 214,104 214,282',g(140))+P('214,104 370,282 214,282',g(70))+P('176,152 214,104 254,150 236,142 222,160 206,142 192,162','#fff')+R(52,272,336,30,g(35)),
 rose:`<circle cx="282" cy="${y}" r="42" fill="#eee"/>`+P('70,282 214,96 380,290',"#000")+R(0,272,440,80,'#000')}};
const record=a=>{const w=(s,o)=>{const q=t=>`${190+136*Math.cos(t)},${180+136*Math.sin(t)}`;return`<path d="M190 180L${q(s-.3)}A136 136 0 0 1 ${q(s+.3)}Z" fill="#fff" opacity="${o}"/>`};const t=a*Math.PI/180;
 return{ink:`<circle cx="190" cy="180" r="140" fill="${g(75)}"/>`+w(t,.8)+w(t+Math.PI,.8)+[118,92,66].map(r=>`<circle cx="190" cy="180" r="${r}" fill="none" stroke="#000" stroke-width="7"/>`).join('')+`<circle cx="190" cy="180" r="52" fill="#000"/><path d="M392 66L392 196L306 250" stroke="#000" stroke-width="42" fill="none"/><path d="M392 60L392 196L312 246" stroke="${g(225)}" stroke-width="16" fill="none"/><circle cx="392" cy="56" r="26" fill="#fff"/><path d="M322 226L292 252L306 270L336 246Z" fill="#fff"/>`,
 rose:`<circle cx="190" cy="180" r="44" fill="#eee"/><circle cx="190" cy="180" r="9" fill="#000"/><circle cx="${190+27*Math.cos(t)}" cy="${180+27*Math.sin(t)}" r="8" fill="#000"/>`}};
// A beckoning cat (maneki-neko), on its own view box. p folds the raised paw: 0 up, 1 down.
const cat=(p,shut)=>{const px=452-26*p,py=88+50*p,line=(d,w)=>`<path d="${d}" stroke="#000" stroke-width="${w}" fill="none"/>`;
 const eye=x=>shut?line(`M${x-24} 150H${x+24}`,13):`<ellipse cx="${x}" cy="148" rx="14" ry="22" fill="#000"/>`;
 const arm=`M356 336C424 306 ${468-10*p} 200 ${px} ${py}`;
 return{ink:`<radialGradient id="h" gradientUnits="userSpaceOnUse" cx="225" cy="110" r="190"><stop offset="0" stop-color="#fff"/><stop offset=".6" stop-color="${g(215)}"/><stop offset="1" stop-color="${g(140)}"/></radialGradient>`+L('b',0,0,1,.6,190,80)
 +`<path d="${arm}" stroke="${g(150)}" stroke-width="42" stroke-linecap="round" fill="none"/><ellipse cx="${px}" cy="${py}" rx="38" ry="34" fill="#fff"/>`
 +'<path d="M172 226C136 270 124 330 130 388C132 404 400 404 402 388C408 330 396 270 360 226Z" fill="url(#b)" stroke="#000" stroke-width="12"/>'
 +P('146,130 146,20 232,76','#fff')+P('386,130 386,20 300,76',g(215))+P('168,86 168,60 196,78','#000')+P('364,86 364,60 336,78','#000')
 +`<ellipse cx="266" cy="150" rx="137" ry="98" fill="#000"/><ellipse cx="266" cy="150" rx="128" ry="90" fill="url(#h)"/>`+P('150,112 150,30 226,80','#fff')+P('382,112 382,30 306,80',g(215))+P('168,86 168,58 196,78','#000')+P('364,86 364,58 336,78','#000')
 +eye(212)+eye(320)+line('M224 200Q245 228 266 202Q287 228 308 200',15)+line('M138 158H170M144 190L172 182M394 158H362M388 190L360 182',9)+line('M266 396V344M192 396C186 350 222 330 228 396M340 396C346 350 310 330 304 396',10),
 rose:`<path d="M172 238Q266 284 360 238" stroke="${g(205)}" stroke-width="20" fill="none"/><circle cx="${274-16*p}" cy="286" r="24" fill="#fff"/>`+P('252,176 280,176 266,194','#fff')}};
const steps=(n,from,to)=>[...Array(n).keys()].map(i=>from+(to-from)*i/(n-1));
module.exports={envelope:steps(9,0,112).map(envelope),picture:steps(10,232,114).map(picture),record:steps(12,0,330).map(record),cat:[...steps(5,0,1).map(p=>cat(p)),cat(0,true)],
 // [width, height, view box] of the PNGs.
 size:name=>name=='cat'?[614,464,'0 0 540 408']:[538,432,'0 0 440 352']};
