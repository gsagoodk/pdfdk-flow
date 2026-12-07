import{t as B}from"./ops.worker-BW34A6MK.js";const g=new TextEncoder,y=o=>{let t="";for(let n=0;n<o.length;n+=32768)t+=String.fromCharCode(...o.subarray(n,n+32768));return t};function M(o){const t=y(o.subarray(Math.max(0,o.length-2048))),n=/startxref\s+(\d+)\s+%%EOF\s*$/.exec(t)??[...t.matchAll(/startxref\s+(\d+)/g)].pop();if(!n)throw new Error(B("sikkerhed.worker.sign.noXref"));const s=Number(n[1]),c=y(o.subarray(s,s+30));return{offset:s,stream:!/^\s*xref/.test(c)}}function k(o,t){const{offset:n,stream:s}=M(t),c=y(t.subarray(n,Math.min(t.length,n+(s?4096:t.length-n)))),j=s?c:c.slice(c.indexOf("trailer")),u=Number(/\/Size\s+(\d+)/.exec(j)?.[1]??0),i=o.context;i.largestObjectNumber=Math.max(i.largestObjectNumber,u-1)}function E(o,t,n){const s=o.context,{offset:c,stream:j}=M(t),u=new Map;for(const e of n.changed)u.set(e.tag,e);for(const[e]of s.enumerateIndirectObjects())e.objectNumber>=n.firstNew&&u.set(e.tag,e);const i=[...u.values()].sort((e,r)=>e.objectNumber-r.objectNumber),I=[];let p=t.length;const a=e=>(I.push(e),p+=e.length);t[t.length-1]!==10&&t[t.length-1]!==13&&a(g.encode(`
`));const N=new Map;for(const e of i){N.set(e.tag,p),a(g.encode(`${e.objectNumber} ${e.generationNumber} obj
`));const r=n.raw?.get(e.tag);if(r!==void 0)a(g.encode(r));else{const b=s.lookup(e),d=new Uint8Array(b.sizeInBytes());b.copyBytesInto(d,0),a(d)}a(g.encode(`
endobj
`))}const h=s.trailerInfo,O=Math.max(s.largestObjectNumber+1,...i.map(e=>e.objectNumber+1)),S=[h.Root&&`/Root ${h.Root}`,h.Info&&`/Info ${h.Info}`,h.ID&&`/ID ${h.ID}`].filter(Boolean).join(" "),x=[];for(const e of i){const r=x[x.length-1];r&&r[r.length-1].objectNumber+1===e.objectNumber?r.push(e):x.push([e])}const w=p;if(j){const e=O,r=[...i.map(f=>({n:f.objectNumber,off:N.get(f.tag),gen:f.generationNumber})),{n:e,off:w,gen:0}],b=[],d=[];let m=0;for(;m<r.length;){let f=m;for(;f+1<r.length&&r[f+1].n===r[f].n+1;)f++;b.push(r[m].n,f-m+1);for(let l=m;l<=f;l++)d.push(1,r[l].off>>>24&255,r[l].off>>>16&255,r[l].off>>>8&255,r[l].off&255,r[l].gen>>8&255,r[l].gen&255);m=f+1}const z=Uint8Array.from(d);a(g.encode(`${e} 0 obj
<< /Type /XRef /Size ${e+1} /Index [${b.join(" ")}] /W [1 4 2] /Prev ${c} ${S} /Length ${z.length} >>
stream
`)),a(z),a(g.encode(`
endstream
endobj
startxref
${w}
%%EOF
`))}else{let e=`xref
`;for(const r of x){e+=`${r[0].objectNumber} ${r.length}
`;for(const b of r)e+=`${String(N.get(b.tag)).padStart(10,"0")} ${String(b.generationNumber).padStart(5,"0")} n\r
`}e+=`trailer
<< /Size ${O} /Prev ${c} ${S} >>
startxref
${w}
%%EOF
`,a(g.encode(e))}const $=new Uint8Array(p);$.set(t,0);let v=t.length;for(const e of I)$.set(e,v),v+=e.length;return{bytes:$,offsets:N}}const A=o=>{const t=new Uint8Array(o.sizeInBytes());return o.copyBytesInto(t,0),t},U=(o,t)=>{if(o.length!==t.length)return!1;for(let n=0;n<o.length;n++)if(o[n]!==t[n])return!1;return!0};function D(o,t){k(o,t);const n=new Map;for(const[s,c]of o.context.enumerateIndirectObjects())n.set(s.tag,A(c));return{objects:n,firstNew:o.context.largestObjectNumber+1}}async function F(o,t,n){await o.flush?.();const s=[];for(const[c,j]of o.context.enumerateIndirectObjects()){if(c.objectNumber>=n.firstNew)continue;const u=n.objects.get(c.tag);(!u||!U(u,A(j)))&&s.push(c)}return E(o,t,{changed:s,firstNew:n.firstNew}).bytes}export{E as appendUpdate,M as lastXref,k as reserveNumbers,F as saveIncremental,D as snapshot};
