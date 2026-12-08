var Le=class extends Error{constructor(e){super(e),this.name="ModelError"}};function gt(n){return typeof n=="object"&&n!==null&&!Array.isArray(n)}function Ge(n,e,t){let i=n[e];if(typeof i!="string"||i==="")throw new Le(`${t}: "${e}" must be a non-empty string`);return i}function Lt(n,e,t,i=!1){let r=n[e];if(r===void 0&&!i)return[];if(!Array.isArray(r))throw new Le(`${t}: "${e}" must be an array`);return r}function $t(n,e){if(!Array.isArray(n)||n.some(t=>typeof t!="string"))throw new Le(`${e}: must be an array of strings`);return n}function Rt(n,e){return e===void 0?{}:{[n]:e}}function Ui(n,e){if(n!==void 0){if(!gt(n))throw new Le(`${e}: "page" must be {kb, node_id}`);return{kb:Ge(n,"kb",`${e}.page`),node_id:Ge(n,"node_id",`${e}.page`)}}}var um=["physical","lag","vlan","svi","bridge","tunnel","wireless","virtual","console","mgmt"],hm=["active","planned","disabled","in-use"],dm=["physical","logical","unspecified"],fm=["spare","template"],pm=["live","datasheet","record","provisional"],mm=["combo-both-used","patch-port-shared"],gm=["fitted","empty","unknown"];function Oi(n,e,t){if(typeof n!="string"||!e.includes(n))throw new Le(`${t}: must be one of ${e.join(", ")}`);return n}function Fi(n,e,t){return n[e]===void 0?void 0:Ge(n,e,t)}function ja(n,e){if(!gt(n))throw new Le(`${e}: must be {node, port?}`);return{node:Ge(n,"node",e),...Rt("port",Fi(n,"port",e))}}function Ch(n,e){let t={};if(n.type!==void 0&&(t.type=Oi(n.type,um,`${e}.type`)),n.status!==void 0&&(t.status=Oi(n.status,hm,`${e}.status`)),n.from!==void 0){if(n.from!=="model")throw new Le(`${e}.from: must be "model"`);t.from="model"}if(n.filled!==void 0){let i=$t(n.filled,`${e}.filled`);if(i.length===0||new Set(i).size!==i.length)throw new Le(`${e}.filled: must name each column once, at least one`);t.filled=i}for(let i of["iftype","source","member","module","combo","model_source","panel","patch_port","cable"]){let r=Fi(n,i,e);r!==void 0&&(t[i]=r)}return t}function Ph(n,e){return{...Rt("kind",n.kind===void 0?void 0:Oi(n.kind,dm,`${e}.kind`)),...Rt("sources",n.sources===void 0?void 0:$t(n.sources,`${e}.sources`))}}function Ih(n,e){return n.reason===void 0?void 0:Oi(n.reason,mm,`${e}.reason`)}function Lh(n,e){return{...Rt("use",n.use===void 0?void 0:Oi(n.use,fm,`${e}.use`)),...Rt("source",Fi(n,"source",e))}}function js(n,e,t){if(n===void 0)return{};if(!gt(n))throw new Le(`"${e}" must be an object`);let i={};for(let[r,s]of Object.entries(n))i[r]=t(s,`${e}.${r}`);return i}function Qa(n,e,t){if(!Array.isArray(n))throw new Le(`${e}: must be an array`);return n.map((i,r)=>t(i,`${e}[${r}]`))}function xm(n,e){if(!gt(n))throw new Le(`${e}: must be an object`);let t={slot:Ge(n,"slot",e)};if(n.state!==void 0&&(t.state=Oi(n.state,gm,`${e}.state`)),n.from!==void 0){if(n.from!=="model")throw new Le(`${e}.from: must be "model"`);t.from="model"}for(let i of["type","serial","parent"]){let r=Fi(n,i,e);r!==void 0&&(t[i]=r)}return t}function ym(n,e){if(!gt(n))throw new Le(`${e}: must be an object`);let t=Ui(n.page,e);if(!t)throw new Le(`${e}: "page" is required`);return{label:Ge(n,"label",e),...Rt("evidence",n.evidence===void 0?void 0:Oi(n.evidence,pm,e)),page:t}}function Dh(n){return{members:js(n.members,"members",(e,t)=>$t(e,t)),modules:js(n.modules,"modules",(e,t)=>Qa(e,t,xm)),sources:js(n.sources,"sources",ym),panels:js(n.panels,"panels",(e,t)=>Qa(e,t,(i,r)=>{if(!gt(i))throw new Le(`${r}: must be an object`);return{...Rt("patch_port",Fi(i,"patch_port",r)),a:ja(i.a,`${r}.a`),b:ja(i.b,`${r}.b`)}})),address_conflicts:Lt(n,"address_conflicts","model").map((e,t)=>{let i=`address_conflicts[${t}]`;if(!gt(e))throw new Le(`${i}: must be an object`);let r=Qa(e.rows,`${i}.rows`,ja);if(r.length<2)throw new Le(`${i}: an address conflict holds two rows or more`);return{subnet:Ge(e,"subnet",i),ip:Ge(e,"ip",i),rows:r}}),inventory_errors:Lt(n,"inventory_errors","model").map((e,t)=>{let i=`inventory_errors[${t}]`;if(!gt(e))throw new Le(`${i}: must be an object`);return{node:Ge(e,"node",i),...Rt("port",Fi(e,"port",i)),reason:Ge(e,"reason",i),...Rt("value",Fi(e,"value",i))}})}}function Nh(n,e=!0){let t=new Set(n.nodes.map(s=>s.id)),i=(s,o)=>{if(!t.has(s))throw new Le(`${o}: no map node "${s}" in the model`)},r=(s,o)=>{if(e&&s!==void 0&&!(s in n.sources))throw new Le(`${o}: the source "${s}" is not in "sources"`)};n.nodes.forEach((s,o)=>r(s.source,`nodes[${o}].source`));for(let[s,o]of Object.entries(n.ports))o.forEach((a,l)=>{let c=`ports.${s}[${l}]`;a.member!==void 0&&i(a.member,`${c}.member`),a.panel!==void 0&&i(a.panel,`${c}.panel`),r(a.source,`${c}.source`),r(a.model_source,`${c}.model_source`)});n.port_links.forEach((s,o)=>s.sources?.forEach(a=>r(a,`port_links[${o}].sources`)));for(let[s,o]of Object.entries(n.members))[s,...o].forEach(a=>i(a,`members.${s}`));for(let s of Object.keys(n.modules))i(s,`modules.${s}`);for(let[s,o]of Object.entries(n.panels))i(s,`panels.${s}`),o.forEach((a,l)=>[a.a,a.b].forEach(c=>i(c.node,`panels.${s}[${l}]`)));n.address_conflicts.forEach((s,o)=>[s.subnet,...s.rows.map(a=>a.node)].forEach(a=>i(a,`address_conflicts[${o}]`)))}var Qs="floor_model/1",_m=["planned","transitional","active","retiring","retired"];function Fh(n,e){if(n===void 0)return;if(!gt(n))throw new Le(`${e}: "state" must be an object`);let t={};for(let i of["intended","declared","observed"])if(n[i]!==void 0){if(typeof n[i]!="boolean")throw new Le(`${e}.state.${i} must be a boolean`);t[i]=n[i]}return t}function vm(n,e){let t=`floors[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);if(!Number.isInteger(n.order))throw new Le(`${t}: "order" must be an integer`);if(n.placement!==void 0&&n.placement!=="anchored"&&n.placement!=="none")throw new Le(`${t}: "placement" must be "anchored" or "none"`);return{id:Ge(n,"id",t),label:Ge(n,"label",t),order:n.order,...Rt("placement",n.placement),...Rt("page",Ui(n.page,t))}}function bm(n,e){let t=`nodes[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);let i={id:Ge(n,"id",t),kind:Ge(n,"kind",t),label:Ge(n,"label",t),floor:Ge(n,"floor",t)};if(n.kb!==void 0&&(i.kb=Ge(n,"kb",t)),n.quantity!==void 0){if(!Number.isInteger(n.quantity)||n.quantity<2)throw new Le(`${t}: "quantity" must be an integer of 2 or more`);i.quantity=n.quantity}if(n.status!==void 0){if(!_m.includes(n.status))throw new Le(`${t}: unknown "status"`);i.status=n.status}if(Object.assign(i,Rt("state",Fh(n.state,t))),n.people!==void 0&&(i.people=$t(n.people,`${t}.people`)),n.proposed!==void 0&&(i.proposed=n.proposed===!0),n.external===!0&&(i.external=!0),Object.assign(i,Rt("page",Ui(n.page,t)),Lh(n,t)),n.position!==void 0&&(i.position=Mm(n.position,`${t}.position`)),n.elevation!==void 0){let r=n.elevation;if(!gt(r)||!Number.isInteger(r.units)||r.units<1||r.units>eo)throw new Le(`${t}.elevation: "units" must be an integer from 1 to ${eo}`);i.elevation={units:r.units}}return i}var eo=100;function Oh(n,e){if(!Array.isArray(n)||n.length!==2||!n.every(t=>Number.isInteger(t)&&t>=1&&t<=eo)||n[0]>n[1])throw new Le(`${e}: a span is [low, high], whole Us from 1 to ${eo}`);return[n[0],n[1]]}function Uh(n,e){if(!Array.isArray(n)||n.length===0)throw new Le(`${e}: "u" must list spans`);let t=n.map((i,r)=>Oh(i,`${e}[${r}]`));for(let i=1;i<t.length;i++)if(t[i][0]<=t[i-1][1])throw new Le(`${e}: spans must be sorted and disjoint`);return t}function Mm(n,e){if(!gt(n))throw new Le(`${e}: must be an object`);switch(n.mount){case"u":return{mount:"u",u:Uh(n.u,`${e}.u`)};case"shelf":{if(n.u===void 0)return{mount:"shelf"};let t=Uh(n.u,`${e}.u`);if(t.length!==1)throw new Le(`${e}: a shelf takes one span`);return{mount:"shelf",u:[t[0]]}}case"free-standing":return{mount:"free-standing"};default:throw new Le(`${e}: unknown "mount"`)}}function Sm(n,e){let t=`position_conflicts[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);let i=$t(n.claims,`${t}.claims`);if(i.length<2)throw new Le(`${t}: a conflict has two or more claims`);return{in:Ge(n,"in",t),u:Oh(n.u,`${t}.u`),claims:i}}function wm(n,e){let t=`position_errors[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);return{node:Ge(n,"node",t),reason:Ge(n,"reason",t)}}function Em(n,e){let t=`tie_links[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);if(n.rel!=="covers"&&n.rel!=="links-to")throw new Le(`${t}: "rel" must be covers or links-to`);let i={src:Ge(n,"src",t),dst:Ge(n,"dst",t),rel:n.rel};return n.src_kb!==void 0&&(i.src_kb=Ge(n,"src_kb",t)),n.via!==void 0&&(i.via=$t(n.via,`${t}.via`)),i}function Am(n){if(n===void 0)return{};if(!gt(n))throw new Le('"anchors" must be an object');let e={};for(let[t,i]of Object.entries(n))e[t]=$t(i,`anchors.${t}`);return e}function Tm(n,e){if(!gt(n))throw new Le(`${e}: must be an object`);let t={port:Ge(n,"port",e),...Ch(n,e)};if(n.peer!==void 0&&(t.peer=$t(n.peer,`${e}.peer`)),n.peer_port!==void 0&&(t.peer_port=Ge(n,"peer_port",e)),n.attrs!==void 0){if(!gt(n.attrs))throw new Le(`${e}: "attrs" must be an object`);let i={};for(let[r,s]of Object.entries(n.attrs))typeof s=="string"?i[r]=s:i[r]=$t(s,`${e}.attrs.${r}`);t.attrs=i}return t}function Rm(n){if(n===void 0)return{};if(!gt(n))throw new Le('"ports" must be an object');let e={};for(let[t,i]of Object.entries(n)){if(!Array.isArray(i))throw new Le(`ports.${t}: must be an array`);e[t]=i.map((r,s)=>Tm(r,`ports.${t}[${s}]`))}return e}function Cm(n,e){let t=`port_links[${e}]`;if(!gt(n)||!gt(n.a)||!gt(n.b))throw new Le(`${t}: must be {a: {node, port}, b: {node, port?}, stated_by}`);let i={node:Ge(n.b,"node",`${t}.b`)};n.b.port!==void 0&&(i.port=Ge(n.b,"port",`${t}.b`));let r=$t(n.stated_by,`${t}.stated_by`);if(r.length===0)throw new Le(`${t}: "stated_by" names no side`);let s={node:Ge(n.a,"node",`${t}.a`),port:Ge(n.a,"port",`${t}.a`)};if(r.some(o=>o!==s.node&&o!==i.node))throw new Le(`${t}: "stated_by" names a node that is neither end`);return{a:s,b:i,stated_by:r,...Ph(n,t)}}function Pm(n,e){let t=`port_conflicts[${e}]`;if(!gt(n))throw new Le(`${t}: must be an object`);if(!Array.isArray(n.claims))throw new Le(`${t}: "claims" must be an array`);return{node:Ge(n,"node",t),port:Ge(n,"port",t),claims:n.claims,...Rt("reason",Ih(n,t))}}function Im(n,e,t){let i=new Set(n.nodes.map(s=>s.id)),r=(s,o)=>{if(!i.has(s))throw new Le(`${o}: no map node "${s}" in the model`)};for(let[s,o]of Object.entries(n.ports))r(s,`ports.${s}`),o.forEach((a,l)=>{let c=`ports.${s}[${l}]`;a.peer?.forEach(u=>r(u,c));for(let u of Object.values(a.attrs??{}))Array.isArray(u)&&u.forEach(h=>e(h,c))});n.port_links.forEach((s,o)=>{[s.a.node,s.b.node].forEach(a=>r(a,`port_links[${o}]`))}),n.port_conflicts.forEach((s,o)=>r(s.node,`port_conflicts[${o}]`)),n.position_conflicts.forEach((s,o)=>[s.in,...s.claims].forEach(a=>r(a,`position_conflicts[${o}]`))),n.position_errors.forEach((s,o)=>r(s.node,`position_errors[${o}]`)),Nh(n,t)}function Lm(n,e){let t=new Set(n.floors.map(a=>a.id)),i=new Set([...t]),r=(a,l)=>{if(i.has(a))throw new Le(`${l}: the id "${a}" is used twice`);i.add(a)};n.nodes.forEach((a,l)=>r(a.id,`nodes[${l}]`)),n.aspects.forEach((a,l)=>r(a.id,`aspects[${l}]`));let s=new Set;n.tied.forEach(a=>a.nodes.forEach((l,c)=>(r(l.id,`tied.${a.kb}[${c}]`),s.add(l.id))));let o=(a,l)=>{if(!i.has(a))throw new Le(`${l}: no node "${a}" in the model`)};n.nodes.forEach((a,l)=>{if(!t.has(a.floor))throw new Le(`nodes[${l}]: no floor "${a.floor}"`)});for(let[a,l]of Object.entries(n.anchors))[a,...l].forEach(c=>o(c,`anchors.${a}`));n.regions.forEach(a=>a.members.forEach(l=>o(l,`regions.${a.id}`))),n.columns.forEach(a=>a.members.forEach(l=>o(l,`columns.${a.id}`))),n.links.forEach((a,l)=>(o(a.from,`links[${l}]`),o(a.to,`links[${l}]`))),n.aspects.forEach(a=>a.about.forEach(l=>o(l,`aspects.${a.id}`))),n.unanchored.forEach((a,l)=>o(a.node,`unanchored[${l}]`)),n.tie_links.forEach((a,l)=>{if(!s.has(a.src))throw new Le(`tie_links[${l}]: no tied node "${a.src}"`);o(a.dst,`tie_links[${l}]`)}),Im(n,o,e)}function el(n){if(!gt(n))throw new Le("the model must be a JSON object");if(n.schema!==Qs)throw new Le(`unknown schema ${JSON.stringify(n.schema)}; this view reads ${Qs}`);let e=(i,r)=>{if(!gt(i))throw new Le(`${r}: must be an object`);return i},t={schema:Qs,kb:Ge(n,"kb","model"),floors:Lt(n,"floors","model",!0).map(vm),nodes:Lt(n,"nodes","model",!0).map(bm),anchors:Am(n.anchors),regions:Lt(n,"regions","model").map((i,r)=>{let s=e(i,`regions[${r}]`),o=`regions[${r}]`;return{id:Ge(s,"id",o),kind:Ge(s,"kind",o),label:Ge(s,"label",o),floor:Ge(s,"floor",o),members:$t(s.members,`${o}.members`)}}),columns:Lt(n,"columns","model").map((i,r)=>{let s=e(i,`columns[${r}]`),o=`columns[${r}]`,a=$t(s.members,`${o}.members`);if(a.length<2)throw new Le(`${o}: a column spans at least two nodes`);return{id:Ge(s,"id",o),label:Ge(s,"label",o),members:a}}),links:Lt(n,"links","model").map((i,r)=>{let s=e(i,`links[${r}]`),o=`links[${r}]`;return{from:Ge(s,"from",o),to:Ge(s,"to",o),rel:Ge(s,"rel",o)}}),aspects:Lt(n,"aspects","model").map((i,r)=>{let s=e(i,`aspects[${r}]`),o=`aspects[${r}]`;return{id:Ge(s,"id",o),kind:Ge(s,"kind",o),label:Ge(s,"label",o),about:$t(s.about,`${o}.about`),...Rt("state",Fh(s.state,o)),...Rt("page",Ui(s.page,o))}}),unanchored:Lt(n,"unanchored","model").map((i,r)=>{let s=e(i,`unanchored[${r}]`);return{node:Ge(s,"node",`unanchored[${r}]`),host:Ge(s,"host",`unanchored[${r}]`)}}),tied:Lt(n,"tied","model").map((i,r)=>{let s=e(i,`tied[${r}]`),o=`tied[${r}]`;return{kb:Ge(s,"kb",o),type:Ge(s,"type",o),group:Ge(s,"group",o),nodes:Lt(s,"nodes",o,!0).map((a,l)=>{let c=e(a,`${o}.nodes[${l}]`),u=`${o}.nodes[${l}]`;return{id:Ge(c,"id",u),kind:Ge(c,"kind",u),label:Ge(c,"label",u),...Rt("page",Ui(c.page,u))}})}}),tie_links:Lt(n,"tie_links","model").map(Em),some_hidden:n.some_hidden===!0,ports:Rm(n.ports),port_links:Lt(n,"port_links","model").map(Cm),port_conflicts:Lt(n,"port_conflicts","model").map(Pm),position_conflicts:Lt(n,"position_conflicts","model").map(Sm),position_errors:Lt(n,"position_errors","model").map(wm),...Dh(n)};if(t.floors.length===0)throw new Le("the model has no floors");return Lm(t,Object.keys(t.sources).length>0),t}var Dm=new Set(["physical","wireless","console","mgmt"]);function kh(n,e){if(e===void 0)return;let t=n.sources[e];return t===void 0?void 0:{id:e,...t}}function Bh(n,e,t){return n.a.node===e&&n.a.port===t||n.b.node===e&&n.b.port===t}function Nm(n){if(typeof n!="object"||n===null)return null;let e=n;return typeof e.a?.node=="string"&&typeof e.b?.node=="string"?e:null}function Um(n,e,t){return n.node===e&&n.port===t?!0:n.claims.some(i=>{let r=Nm(i);return r!==null&&Bh(r,e,t)})}function tl(n){let e=new Map;for(let[t,i]of Object.entries(n)){let r=new Map;for(let s of i)r.has(s.port)||r.set(s.port,s);e.set(t,r)}return e}function ls(n,e){return(n.port===void 0?void 0:e.get(n.node)?.get(n.port))?.member??n.node}function to(n,e){let t=tl(e);return n.map(i=>[ls(i.a,t),ls(i.b,t)])}function nl(n,e){let t=n.port_links.filter(o=>o.a.node===e||o.b.node===e),i=n.port_conflicts,r=(n.ports[e]??[]).map(o=>{let a={row:o,links:t.filter(u=>Bh(u,e,o.port)),conflicts:i.filter(u=>Um(u,e,o.port))},l=kh(n,o.source);l&&(a.source=l);let c=kh(n,o.model_source);return c&&(a.modelSource=c),a}),s=r.filter(o=>(o.row.type===void 0||Dm.has(o.row.type))&&(o.row.peer??[]).length===0&&o.links.length===0&&o.conflicts.length===0);return{rows:r,unused:s,modules:n.modules[e]??[],members:n.members[e]??[]}}function Fm(n,e,t){return n.port_links.filter(i=>i.a.node===e&&i.b.node===t||i.a.node===t&&i.b.node===e)}var rl=["conflict","disabled","confirmed","stated","model","empty"],cs=12,Om=new Set(["physical","wireless","console","mgmt"]);function Hh(n){return n.conflicts.length>0?"conflict":n.row.status==="disabled"?"disabled":n.links.some(e=>new Set(e.stated_by).size>=2)?"confirmed":n.links.length>0||(n.row.peer?.length??0)>0||n.row.status==="in-use"?"stated":n.row.from==="model"?"model":"empty"}function il(n){return n.type!==void 0?Om.has(n.type):typeof n.attrs?.parent!="string"}var zh=n=>{if(typeof n!="string"||!/^\s*\d+\s*$/.test(n))return;let e=Number(n);return e>=1?e:void 0};function no(n){let e=/(\d+)(\D*)$/.exec(n);return e?{family:n.slice(0,e.index)+e[2],n:Number(e[1])}:void 0}function km(n){let e=n.map(a=>{let l=a.inspected?.row.attrs??{},[c,u]=[zh(l.row),zh(l.col)];return c!==void 0&&u!==void 0?{row:c,col:u}:void 0}),t=new Set,i=[],r=(a,l,c)=>{let u=`${l} ${c}`;return t.has(u)?!1:(t.add(u),[a.row,a.col]=[l,c],!0)};if(n.length>0&&e.every(a=>a!==void 0))n.forEach((a,l)=>r(a,e[l].row,e[l].col)||i.push(a));else{let a=new Map;for(let c of n){let u=no(c.port);u&&a.set(u.family,[...a.get(u.family)??[],{c,n:u.n}])}let l=0;for(let c of a.values()){if(c.length<2)continue;let u=c.some(d=>d.n===0)?1:0,h=l;for(let{c:d,n:f}of c){let g=f+u-1,x=l+Math.floor(g/cs)+1;r(d,x,g%cs+1)&&(h=Math.max(h,x))}l=h}for(let c of n)c.row===0&&i.push(c)}let s=Math.max(0,...n.filter(a=>!i.includes(a)).map(a=>a.row)),o=cs;for(let a of i)do++o>cs&&([s,o]=[s+1,1]);while(!r(a,s,o));return{rows:Math.max(0,...n.map(a=>a.row)),cols:Math.max(0,...n.map(a=>a.col))}}function us(n,e){let t=nl(n,e),i=h=>({port:h.row.port,row:0,col:0,state:Hh(h),inspected:h}),r=t.rows.filter(h=>!il(h.row)).map(i),s=new Map;for(let h of t.rows.filter(d=>il(d.row))){let{member:d,module:f}=h.row,g=`${d??""}\0${f??""}`,x=s.get(g);x||(x={...d?{member:d}:{},...f?{module:f}:{},rows:0,cols:0,cells:[]},s.set(g,x)),x.cells.push(i(h))}let o=n.members[e]??[],a=(n.modules[e]??[]).map(h=>h.slot),l=(h,d)=>d===void 0?Number.MAX_SAFE_INTEGER:h.indexOf(d)<0?h.length:h.indexOf(d),c=[...s.values()].sort((h,d)=>l(o,h.member)-l(o,d.member)||l(a,h.module)-l(a,d.module)),u=Bm(n,e);u&&c.push(u);for(let h of c)Object.assign(h,km(h.cells));return{node:e,grids:c,logical:r}}function Bm(n,e){let t=n.panels[e];if(!t)return;let i=new Map;for(let s of t)s.patch_port!==void 0&&i.set(s.patch_port,[...i.get(s.patch_port)??[],s]);return i.size===0?void 0:{panel:!0,rows:0,cols:0,cells:[...i].map(([s,o])=>({port:s,row:0,col:0,state:o.length>1?"conflict":"stated",uses:o}))}}function sl(n,e,t){let i=(n.panels[e]??[]).filter(T=>T.patch_port===t);if(i.length>0&&!(n.ports[e]??[]).some(T=>T.port===t)){let T={panel:e,patch_port:t};if(i.length>1)return[T];let A=E=>({node:E.node,...E.port!==void 0?{port:E.port}:{}});return[A(i[0].a),T,A(i[0].b)]}let r=T=>n.ports[T]??[];if(!r(e).some(T=>T.port===t))return[];let s=(T,A)=>`${T}\0${A??""}`,o=(T,A)=>r(T).find(E=>E.port===A),a=new Map,l=(T,A)=>a.set(T,[...a.get(T)??[],A]),c=(T,A,E,I)=>{let[w,_]=[s(T.node,T.port),s(A.node,A.port)];l(w,{to:_,way:I?"up":"across",via:E,end:A}),l(_,{to:w,way:I?"down":"across",via:[...E].reverse(),end:T})},u=(T,A)=>typeof A=="string"&&r(T).some(E=>E.port===A)?A:void 0;for(let[T,A]of Object.entries(n.ports))for(let E of A)for(let I of[u(T,E.attrs?.parent),u(T,E.attrs?.lag)])I!==void 0&&I!==E.port&&c({node:T,port:E.port},{node:T,port:I},[],!0);for(let T of n.port_links){let[A,E]=[o(T.a.node,T.a.port),o(T.b.node,T.b.port)],I=A?.panel!==void 0?A:E?.panel!==void 0?E:void 0,w=I?[{panel:I.panel,...I.patch_port?{patch_port:I.patch_port}:{}}]:[];c({node:T.a.node,port:T.a.port},{node:T.b.node,...T.b.port!==void 0?{port:T.b.port}:{}},w,!1)}let h=s(e,t),d=new Set([h]),f=T=>{let A=(a.get(T)??[]).filter(I=>!d.has(I.to)),E=A.filter(I=>I.way==="up");return E.length===1?E[0]:A.length===1?A[0]:void 0},g=T=>{let A=[];for(let E=T;E;E=f(E.to))A.push(...E.via,E.end),d.add(E.to);return A},x=a.get(h)??[],m=T=>{let A=x.filter(E=>E.way===T);return A.length===1?A:[]},p=x.length<=2?x:[...x.filter(T=>T.way==="up"),...m("across"),...m("down")].slice(0,2),C={node:e,port:t},[S,y]=p.map(T=>d.has(T.to)?[]:g(T));return S?.length?y?.length?[...S.reverse(),C,...y]:[C,...S]:[C,...y??[]]}var Vh={en:{conflict:"in conflict",disabled:"disabled",confirmed:"confirmed by both sides",stated:"stated by one side",model:"from the model only",empty:"empty",chassis:"Chassis",logical:"Logical interfaces",path:"Path",legend:"Key",position:"position",positions:"Patch positions"},es:{conflict:"en conflicto",disabled:"deshabilitado",confirmed:"confirmado por ambos lados",stated:"declarado por un lado",model:"solo del modelo",empty:"vac\xEDo",chassis:"Chasis",logical:"Interfaces l\xF3gicas",path:"Ruta",legend:"Leyenda",position:"posici\xF3n",positions:"Posiciones de parcheo"}};function Gh(n,e={}){let t=n.trim().toLowerCase().startsWith("es")?Vh.es:Vh.en,i={...t};for(let r of Object.keys(t)){let s=e[r];typeof s=="string"&&s.trim()!==""&&(i[r]=s)}return i}var ol={conflict:"\u2715",disabled:"\u2298",confirmed:"\u25CF",stated:"\u25D0",model:"\u25CB",empty:""};function qt(n,e,t){let i=document.createElement(n);return i.className=e,t!==void 0&&(i.textContent=t),i}function zm(n){let e=no(n);return e?String(e.n):n}function al(n,e,t,i={}){let r=Gh(i.locale??document.documentElement.lang??"en",i.strings),s=us(e,t),o=i.headingLevel,a=`h${typeof o=="number"&&Number.isInteger(o)&&o>=2&&o<=6?o:3}`,l=y=>e.nodes.find(T=>T.id===y)?.label??y,c=(y,T=!1)=>`${T?`${r.position} ${y.port}`:y.port}, ${r[y.state]}`;n.replaceChildren();let u=qt("div","mae-faceplate");if(u.dataset.node=t,n.append(u),s.grids.length===0&&s.logical.length===0)return{pick:()=>{},destroy:()=>u.remove()};let h=new Map,d=[],f=(y,T)=>{let A=qt("button","mae-faceplate-cell");return A.type="button",A.dataset.port=y.port,A.dataset.state=y.state,A.setAttribute("aria-label",c(y,T)),A.setAttribute("aria-pressed","false"),A.title=c(y,T),A.append(qt("span","mae-faceplate-mark",ol[y.state]),qt("span","mae-faceplate-face",zm(y.port))),A.querySelector(".mae-faceplate-mark").setAttribute("aria-hidden","true"),A.querySelector(".mae-faceplate-face").setAttribute("aria-hidden","true"),A.addEventListener("click",()=>S.pick(p===y.port?null:y.port)),h.set(y.port,A),A},g=(y,T,A,E=!1)=>{let I=qt("div",A?"mae-faceplate-grid":"mae-faceplate-strip");I.setAttribute("role","group"),I.setAttribute("aria-label",y);let w=T.map(P=>{let B=f(P,E);return A&&(B.style.setProperty("grid-row",String(P.row)),B.style.setProperty("grid-column",String(P.col))),B.tabIndex=-1,I.append(B),{c:P,b:B}}),_=A?[...w].sort((P,B)=>P.c.row-B.c.row||P.c.col-B.c.col):w;return _[0].b.tabIndex=0,d.push(_.map(P=>P.b)),I.addEventListener("keydown",P=>{let B=_.findIndex(q=>q.b===document.activeElement);if(B<0)return;let H=_[B].c,W=q=>_.filter(ne=>q(ne.c.row)).sort((ne,$)=>Math.abs(ne.c.row-H.row)-Math.abs($.c.row-H.row)||Math.abs(ne.c.col-H.col)-Math.abs($.c.col-H.col))[0],J=P.key==="ArrowRight"?_[B+1]:P.key==="ArrowLeft"?_[B-1]:P.key==="ArrowDown"?A?W(q=>q>H.row):_[B+1]:P.key==="ArrowUp"?A?W(q=>q<H.row):_[B-1]:P.key==="Home"?_[0]:P.key==="End"?_[_.length-1]:void 0;J&&(P.preventDefault(),_[B].b.tabIndex=-1,J.b.tabIndex=0,J.b.focus())}),I};for(let y of s.grids){let T=y.module?(()=>{let _=(e.modules[t]??[]).find(P=>P.slot===y.module);return _?.type?`${y.module} (${_.type})`:y.module})():void 0,A=[y.member?l(y.member):void 0,T].filter(Boolean).join(" \xB7 "),E=y.panel?r.positions:A||r.chassis,I=qt("section","mae-faceplate-section");I.append(qt(a,"mae-faceplate-title",E));let w=g(E,y.cells,!0,y.panel===!0);w.style.setProperty("grid-template-columns",`repeat(${y.cols}, var(--faceplate-cell))`),I.append(w),u.append(I)}if(s.logical.length>0){let y=qt("section","mae-faceplate-section");y.append(qt(a,"mae-faceplate-title",r.logical)),y.append(g(r.logical,s.logical,!1)),u.append(y)}let x=qt("ul","mae-faceplate-legend");x.setAttribute("aria-label",r.legend);for(let y of rl){let T=qt("li","mae-faceplate-key");T.dataset.state=y;let A=qt("span","mae-faceplate-swatch");A.dataset.state=y,A.setAttribute("aria-hidden","true"),A.append(qt("span","mae-faceplate-mark",ol[y])),T.append(A,document.createTextNode(r[y])),x.append(T)}u.append(x);let m=qt("ol","mae-faceplate-path");m.setAttribute("aria-label",r.path),m.setAttribute("aria-live","polite"),m.hidden=!0,u.append(m);let p=null,C=y=>"node"in y?y.port!==void 0?`${l(y.node)} \xB7 ${y.port}`:l(y.node):y.patch_port!==void 0?`${l(y.panel)} \xB7 ${r.position} ${y.patch_port}`:l(y.panel),S={pick(y){let T=y!==null&&h.has(y)?y:null;p=T;let A=T===null?[]:sl(e,t,T),E=new Set(A.flatMap(_=>"node"in _&&_.node===t&&_.port?[_.port]:[]));for(let[_,P]of h)P.setAttribute("aria-pressed",String(_===T)),P.dataset.picked=String(_===T),P.dataset.onPath=String(_!==T&&E.has(_));let I=T===null?void 0:h.get(T),w=I&&d.find(_=>_.includes(I));if(I&&w)for(let _ of w)_.tabIndex=_===I?0:-1;m.replaceChildren(...A.map(_=>qt("li","mae-faceplate-step",C(_)))),m.hidden=A.length===0,i.onPick?.(T===null?null:{node:t,port:T,path:A})},destroy(){u.remove()}};return S}var di=["service","component","machine","rack","person","site"];function xr(n){switch(n){case"service":case"service-instance":case"app":case"database":case"store":return"service";case"machine":case"host":case"device":case"server":case"hypervisor":case"bare-metal-os":case"vm":return"machine";case"rack":case"switch":case"access-point":case"router":case"firewall":case"ups":case"pdu":case"network":return"rack";case"person":case"role":case"team":return"person";case"site":return"site";default:return"component"}}var hs=class extends Error{constructor(){super("WebGL is not available"),this.name="FloorsWebGLUnavailable"}};var _r={service:{solid:"cylinder",radius:.42,height:.8,sides:28},component:{solid:"cylinder",radius:.46,height:.5,sides:6},machine:{solid:"box",width:.62,depth:.62,height:.56},rack:{solid:"box",width:.44,depth:.62,height:1.25},person:{solid:"sphere",radius:.42,height:.84},site:{solid:"cone",radius:.5,height:.9,sides:4}};function Gm(n){let e=_r[n];switch(e.solid){case"box":return Math.hypot(e.width,e.depth);default:return 2*e.radius}}function ul(n,e){return _r[n].height*e}for(let n of di)if(Gm(n)>1+1e-9)throw new Error(`shape ${n} exceeds NODE_FOOTPRINT`);function ro(n){let e=new Map;for(let l of di)e.set(l,[]);let t=new Map,i=new Map,r=[],s=(l,c,u,h)=>({id:l,position:[c.x+c.w/2,u+h/2,c.z+c.d/2],size:[c.w,h,c.d]});for(let l of n.nodes){if(t.has(l.id)||i.has(l.id))continue;if(l.blocks&&l.blocks.length>0){for(let d of l.blocks)r.push(s(l.id,d,l.base[1],.3));i.set(l.id,{floor:l.floor,base:l.base,height:.3});continue}let c=l.scale,u=ul(l.shape,c),h=e.get(l.shape);t.set(l.id,{shape:l.shape,i:h.length}),h.push({id:l.id,position:[l.base[0],l.base[1]+u/2,l.base[2]],scale:c}),i.set(l.id,{floor:l.floor,base:l.base,height:u})}for(let[l,c]of n.regionEnds)i.has(l)||i.set(l,{floor:c.floor,base:c.base,height:0});let o=new Map(n.floors.map(l=>[l.id,rn(l.y)])),a={ghost:[],conflict:[]};for(let l of n.rackRows)a[l.kind].push(s(l.ids.join(" "),l,o.get(l.floor)??0,.05));return{shapes:e,index:t,ends:i,blocks:r,marks:a}}var ds=24,hl=.04;function Wm(n,e,t,i){let r=1-i;return[r*r*n[0]+2*r*i*e[0]+i*i*t[0],r*r*n[1]+2*r*i*e[1]+i*i*t[1],r*r*n[2]+2*r*i*e[2]+i*i*t[2]]}function Xm(n,e,t,i,r){let s=1-r,o=s*s*s,a=3*s*s*r,l=3*s*r*r,c=r*r*r;return[o*n[0]+a*e[0]+l*t[0]+c*i[0],o*n[1]+a*e[1]+l*t[1]+c*i[1],o*n[2]+a*e[2]+l*t[2]+c*i[2]]}var $m=.18;function qm(n,e){let t=Math.max(n[1],e[1])+hl,i=[n[0],t,n[2]],r=[e[0],t,e[2]],s=Math.hypot(e[0]-n[0],e[2]-n[2]),o=[(n[0]+e[0])/2,t+2*$m*s,(n[2]+e[2])/2],a=[];for(let l=0;l<=ds;l++)a.push(Wm(i,o,r,l/ds));return a}function Ym(n,e){let t=(n[1]-e[1])*.45,i=[n[0],n[1]-t,n[2]],r=[e[0],e[1]+t,e[2]],s=[];for(let o=0;o<=ds;o++)s.push(Xm(n,i,r,e,o/ds));return s}var Zm=7,Km=.001;function dl(n,e,t){let i=e>0&&Number.isFinite(e)?e:1;return Zm*2*n/(i*Math.max(1,t))}function Jm(n,e){for(let t=0;t+1<e.length;t++)n.push(...e[t],...e[t+1])}function jm(n,e,t){let i=[],r=0;for(let u=0;u+1<e.length;u++){let[h,d]=[e[u],e[u+1]],f=Math.hypot(d[0]-h[0],d[1]-h[1],d[2]-h[2]);i.push(f),r+=f}if(!(r>0)||!(t>0))return;let s=Math.max(1,Math.floor(r/t)),o=(r-(s-1)*t)/2,a=t*Km,l=0,c=0;for(let u=0;u<s;u++){let h=o+u*t;for(;l<i.length-1&&c+i[l]<h;)c+=i[l++];let[d,f]=[e[l],e[l+1]],g=i[l];if(!(g>0))continue;let x=Math.min(1,(h-c)/g),m=[(f[0]-d[0])/g,(f[1]-d[1])/g,(f[2]-d[2])/g],p=[d[0]+x*(f[0]-d[0]),d[1]+x*(f[1]-d[1]),d[2]+x*(f[2]-d[2])];n.push(...p,p[0]+a*m[0],p[1]+a*m[1],p[2]+a*m[2])}}function Yh(n,e){if(n.floor===e.floor)return qm(n.base,e.base);let[t,i]=n.base[1]>=e.base[1]?[n,e]:[e,n];return Ym(t.base,[i.base[0],i.base[1]+i.height,i.base[2]])}function Zh(n,e,t,i=dl(fs(n).radius,1,1e3)){let r=e.links.filter(d=>d.from!==d.to&&t.ends.has(d.from)&&t.ends.has(d.to)),s=n.regions.filter(d=>e.roles.get(d.id)==="selected"),o=new Map(n.floors.map(d=>[d.id,d.y])),a=[];for(let d of s){let f=o.get(d.floor);f!==void 0&&io(a,d,rn(f)+hl)}let l=new Map(n.nodes.map(d=>[d.id,d.floor]));for(let[d,f]of n.regionEnds)l.has(d)||l.set(d,f.floor);let c=e.focus,u=d=>d.style==="selected"?"selected":c!==null&&l.get(d.from)!==c&&l.get(d.to)!==c?"away":"rest",h={selected:[],rest:[],away:[]};for(let d of r){let f=Yh(t.ends.get(d.from),t.ends.get(d.to));d.logical===!0?jm(h[u(d)],f,i):Jm(h[u(d)],f)}return h.selected.push(...a),{selected:new Float32Array(h.selected),rest:new Float32Array(h.rest),away:new Float32Array(h.away)}}function fl(n,e){return n.roles.get(e)??"rest"}var Wh=8;function io(n,e,t){let[i,r,s,o]=[e.x,e.z,e.x+e.w,e.z+e.d];n.push(i,t,r,s,t,r,s,t,r,s,t,o),n.push(s,t,o,i,t,o,i,t,o,i,t,r)}function pl(n,e){let t=Math.max(0,Math.min(.6,n/2,e/2)),i=n/2,r=e/2,s=[[i-t,r-t,0],[-i+t,r-t,Math.PI/2],[-i+t,-r+t,Math.PI],[i-t,-r+t,3*Math.PI/2]],o=[];for(let[a,l,c]of s)for(let u=0;u<=Wh;u++){let h=c+u/Wh*(Math.PI/2);o.push([a+t*Math.cos(h),l+t*Math.sin(h)])}return o}function Qm(n,e,t){for(let i=0;i<e.length;i++){let[r,s]=e[i],[o,a]=e[(i+1)%e.length];n.push(r,t,s,o,t,a)}}function vr(n){return[n.x+n.w/2,n.z+n.d/2]}function rn(n){return n+.7/2}function Kh(n,e,t=[]){let i=[],r=pl(n.width,n.depth);Qm(i,r,n.y+.7/2);let s=rn(n.y)+hl/2;n.away&&io(i,n.away,rn(n.y));for(let o of e)o.floor===n.id&&io(i,o,s);for(let o of t){if(o.floor!==n.id)continue;let a=rn(n.y)+o.h;io(i,o,a);for(let[l,c]of[[o.x,o.z],[o.x+o.w,o.z],[o.x+o.w,o.z+o.d],[o.x,o.z+o.d]])i.push(l,s,c,l,a,c)}return new Float32Array(i)}var eg=.08,tg=.05,ng=.25;function ig(n){return n.role==="group"?"group":n.kind==="room"?"room":n.kind==="rack"?"rack":"place"}var Xh=(n,e,t=1e-9)=>n.x>=e.x-t&&n.z>=e.z-t&&n.x+n.w<=e.x+e.w+t&&n.z+n.d<=e.z+e.d+t;function so(n){let e=n.filter(i=>i.role!=="unplaced"),t=new Map;for(let i of e){let r=t.get(i.floor);r?r.push(i):t.set(i.floor,[i])}return e.map(i=>{let r=t.get(i.floor)??[],s=r.indexOf(i),o=0;r.forEach((l,c)=>{c===s||!Xh(i,l)||Xh(l,i)&&c>s||o++});let a=Math.min(ng,eg+tg*o);return{floor:i.floor,key:i.key,x:i.x,z:i.z,w:i.w,d:i.d,h:a,depth:o,tint:ig(i)}})}var rg=.78,sg=.94;function Jh(n,e){let t=Number.parseFloat(n);return Number.isFinite(t)&&t>0&&t<=1?t:e}function ll(n){let e=n.trim().toLowerCase(),t=/^#([0-9a-f]{3})$/.exec(e);if(t){let i=t[1];return[0,1,2].map(r=>parseInt(i[r]+i[r],16))}if(t=/^#([0-9a-f]{6})$/.exec(e),t){let i=t[1];return[0,2,4].map(r=>parseInt(i.slice(r,r+2),16))}if(t=/^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(e),t){let i=[t[1],t[2],t[3]].map(r=>Math.min(255,Math.max(0,Number(r))));if(i.every(r=>Number.isFinite(r)))return i}throw new Error(`floors: not a colour the renderer reads: ${JSON.stringify(n)}`)}function jh([n,e,t]){return"#"+[n,e,t].map(i=>Math.round(i).toString(16).padStart(2,"0")).join("")}function Ut(n){return jh(ll(n))}function $h(n,e,t){let i=ll(n),r=ll(e);return jh(i.map((s,o)=>s+(r[o]-s)*t))}function Qh(n,e){switch(n){case"selected":return Ut(e.accent);case"tied":return Ut(e.neighbour);case"rest":return Ut(e.ink);case"faded":return $h(e.ink,e.background,rg);case"filtered":return $h(e.ink,e.background,sg)}}var ml=Math.max(...di.map(n=>_r[n].height));function ed(n,e){let t=[];for(let i of[n-.7/2,n+.7/2+ml])for(let[r,s]of[[e.x,e.z],[e.x+e.w,e.z],[e.x+e.w,e.z+e.d],[e.x,e.z+e.d]])t.push([r,i,s]);return t}function gl(n){let e=[];for(let t of[n.y-.7/2,n.y+.7/2+ml]){for(let[r,s]of[[-1,-1],[1,-1],[1,1],[-1,1]])e.push([r*n.width/2,t,s*n.depth/2]);let i=n.away;if(i)for(let[r,s]of[[i.x,i.z],[i.x+i.w,i.z],[i.x+i.w,i.z+i.d],[i.x,i.z+i.d]])e.push([r,t,s])}return e}var og=6;function fs(n){if(n.floors.length===0)return{centre:[0,0,0],radius:og};let e=1/0,t=-1/0,i=0,r=[];for(let s of n.floors){e=Math.min(e,s.y-.7/2),t=Math.max(t,s.y+.7/2+ml);let o=gl(s);for(let[a,,l]of o)i=Math.max(i,Math.hypot(a,l));r.push(...o)}return{centre:[0,(e+t)/2,0],radius:Math.hypot(i,(t-e)/2)*1.04,hull:r}}var qh=Math.PI/180;function ki(n,e){let t=(90-Math.min(90,Math.max(0,n.tilt)))*qh,i=n.yaw*qh,r=Math.cos(t),s=Math.sin(t),o=[r*Math.sin(i),s,r*Math.cos(i)],a=[-s*Math.sin(i),r,-s*Math.cos(i)],l=[-o[0],-o[1],-o[2]],c=[l[1]*a[2]-l[2]*a[1],l[2]*a[0]-l[0]*a[2],l[0]*a[1]-l[1]*a[0]],u=3*e.radius,h=n.target??e.centre;return{position:[h[0]+o[0]*u,h[1]+o[1]*u,h[2]+o[2]*u],target:h,up:a,right:c,forward:l}}function xl(n,e,t,i){let r=e>0&&Number.isFinite(e)?e:1,s=Math.max(1,t),o=Math.max(1,i),a=s/o,l=(a>=1?n:n/a)/r;return{left:-l*a,right:l*a,top:l,bottom:-l,near:n,far:5*n}}function td(n,e,t,i,r){let s=[n[0]-e.position[0],n[1]-e.position[1],n[2]-e.position[2]],o=u=>s[0]*u[0]+s[1]*u[1]+s[2]*u[2],a=o(e.forward);if(!(a>=t.near&&a<=t.far))return null;let l=(o(e.right)-t.left)/(t.right-t.left),c=(t.top-o(e.up))/(t.top-t.bottom);return{x:l*i,y:c*r}}function nd(n,e){return Yh(n,e)[ds/2]}function ps(n,e){return n<e?`${n}\0${e}`:`${e}\0${n}`}function id(n,e){let t=[];for(let i of n){let r=i.ports??0,s=e.get(i.from),o=e.get(i.to);r<2||!s||!o||t.push({key:ps(i.from,i.to),from:i.from,to:i.to,text:`\xD7${r}`,at:nd(s,o)})}return t}function ag(n,e,t,i){let r=new Map,s=(o,a,l)=>{let c=r.get(o)??new Map,u=c.get(a)??{key:a,ids:[]};u.ids.includes(l)||u.ids.push(l),c.set(a,u),r.set(o,c)};for(let o of n.nodes){if(i.get(o.id)!==e||!o.position)continue;let a=o.position,l=a.mount==="u"?a.u:a.mount==="shelf"?a.u??[]:[];if(l.length===0||l.some(([,u])=>u>t))continue;let c=a.mount==="shelf"?`shelf:${l[0][0]}-${l[0][1]}`:`item:${o.id}`;for(let[u,h]of l)for(let d=u;d<=h;d++)s(d,c,o.id)}return r}function lg(n,e,t,i,r){let s=e?[...e.values()]:[],o=[n,n];if(s.length===0)return{kind:"free",u:o};let a=s.flatMap(u=>u.ids).sort();if(a.some(u=>t.has(u)))return{kind:"conflict",u:o,ids:a};let l=s[0],c=l.ids.filter(u=>i(u)===r).sort();if(c.length===0){let u=[...new Set(a.map(i))].sort();return{kind:"ghost",u:o,ids:a,floors:u}}return l.key.startsWith("shelf:")?{kind:"shelf",u:o,ids:c}:{kind:"item",u:o,id:c[0]}}function cg(n,e){if(n.kind!==e.kind)return!1;if(n.kind==="item"&&e.kind==="item")return n.id===e.id;if(n.kind==="free")return!0;let t=i=>"ids"in i?i.ids.join(`
`):"";return t(n)===t(e)}function yl(n,e,t,i,r){let s=new Map(n.nodes.map(g=>[g.id,g])),o=g=>s.get(g)?.floor??"",a=n.position_conflicts.filter(g=>g.in===e.id).map(g=>({u:g.u,claims:g.claims})),l=ag(n,e.id,e.elevation.units,r),c=new Set(a.flatMap(g=>g.claims));for(let g of l.values())if(g.size>1)for(let x of g.values())x.ids.forEach(m=>c.add(m));let u=[];for(let g=e.elevation.units;g>=1;g--){let x=lg(g,l.get(g),c,o,t),m=u[u.length-1];m&&cg(m,x)?m.u=[g,m.u[1]]:u.push(x)}let h={};for(let g of n.position_errors)i.includes(g.node)&&(h[g.node]=g.reason);let d={units:e.elevation.units,rows:u,conflicts:a,conflicted:[],shelf:[],freeStanding:[],unstated:[],errors:h},f=g=>g.mount==="free-standing"||(g.u??[]).every(([,x])=>x<=e.elevation.units);for(let g of i){let x=s.get(g)?.position;c.has(g)?d.conflicted.push(g):!x||!f(x)?d.unstated.push(g):x.mount==="free-standing"?d.freeStanding.push(g):x.mount==="shelf"&&!x.u&&d.shelf.push(g)}return d}function _l(n){return[...n.conflicted,...n.shelf,...n.freeStanding,...n.unstated]}var Ft=1*1.8,Bi=4,sd=4,zi=.4,bl=.6,fi=.5,Yn=1,ms=2*Ft,vl=.15,oo=.012,rd=Ft/2;function od(n){let e=Math.min(Bi,n.length),t=Math.ceil(n.length/Bi);return{w:e*Ft,d:t*Ft,place(i,r,s){n.forEach((o,a)=>{let l=i+a%Bi*Ft,c=r+Math.floor(a/Bi)*Ft;s.cells.set(o,{x:l,z:c,w:Ft,d:Ft}),s.leaves.set(o,{x:l+Ft/2,z:c+Ft/2})})}}}function ug(n){let e=sd;for(;e*e<n;)e*=2;return e}function ad(n){let e=[],t=ug(n.length);for(let s=0;s<n.length;s+=t)e.push(n.slice(s,s+t));let i=s=>s.reduce((o,a)=>o+a.w,0)+fi*(s.length-1),r=s=>Math.max(...s.map(o=>o.d));return{w:Math.max(0,...e.map(i)),d:e.reduce((s,o)=>s+r(o),0)+fi*Math.max(0,e.length-1),place(s,o,a){let l=o;for(let c of e){let u=s;for(let h of c)h.place(u,l,a),u+=h.w+fi;l+=r(c)+fi}}}}function hg(n,e){let t=e.units*vl,i=(s,o,a,l)=>({x:s+oo,z:o+oo,w:a-2*oo,d:l-2*oo}),r=(s,o,a)=>{s.blocks.set(o,[...s.blocks.get(o)??[],a]),s.leaves.has(o)||(s.cells.set(o,a),s.leaves.set(o,{x:a.x+a.w/2,z:a.z+a.d/2}))};return{w:ms,d:rd+t,place(s,o,a){let l=o+rd;a.columns.set(n,{x:s,z:l,w:ms,d:t});for(let c of e.rows){let u=l+(e.units-c.u[1])*vl,h=(c.u[1]-c.u[0]+1)*vl;switch(c.kind){case"item":r(a,c.id,i(s,u,ms,h));break;case"shelf":{let d=ms/c.ids.length;c.ids.forEach((f,g)=>r(a,f,i(s+g*d,u,d,h)));break}case"ghost":case"conflict":a.rackRows.push({region:n,kind:c.kind,u:c.u,ids:c.ids,rect:i(s,u,ms,h)});break;case"free":break}}}}}function dg(n){let e=n.filter(t=>t!==null);return e.length===0?null:{w:Math.max(...e.map(t=>t.w)),d:e.reduce((t,i)=>t+i.d,0)+fi*(e.length-1),place(t,i,r){let s=i;for(let o of e)o.place(t,s,r),s+=o.d+fi}}}function fg(n,e){let t=_l(e);return dg([hg(n,e),t.length>0?od(t):null])}function ld(n){let e=n.elevation?fg(n.key,n.elevation):n.members.length>0?od(n.members):null,t=n.children.length>0?ad(n.children.map(ld)):null,i=e&&t?fi:0,r=Math.max(e?.w??0,t?.w??0,Ft),s=Math.max((e?.d??0)+i+(t?.d??0),Ft),o=r+2*zi,a=s+2*zi+bl;return{w:o,d:a,place(l,c,u){u.regions.set(n.key,{x:l,z:c,w:o,d:a});let h=l+zi,d=c+zi+bl;e?.place(h,d,u),t?.place(h,d+(e?.d??0)+i,u)}}}function ao(n){let e={floor:n.floor,width:0,depth:0,regions:new Map,leaves:new Map,cells:new Map,blocks:new Map,columns:new Map,rackRows:[]},t=ad([...n.regions,...n.unplaced].map(ld));return t.place(Yn,Yn,e),e.width=t.w+2*Yn,e.depth=t.d+2*Yn,e}function Ml(n){return new Map(n.map(e=>[e.floor,ao(e)]))}function On(n,e){return`\0${n}\0${e}`}function Hi(n,e){return`${n}\0${e}`}var Sl=1;function wl(n){return n/2+Sl}function ud(n,e,t=wl(e)){return Math.max(Math.abs(n.x),Math.abs(n.y))>=t}function pg(n,e,t,i=wl(e)){let r=Ft;return(t<=1?[]:t<=Bi?[[r,0,0]]:[[r,0,0],[0,0,r],[r,0,r],[r,0,-r]]).every(o=>ud(n(o),e,i))}function mg(n,e,t){let i=e([n.w,0,0]),r=e([0,0,n.d]);return Math.abs(i.x)+Math.abs(r.x)>=t&&Math.abs(i.y)+Math.abs(r.y)>=t}var gg=new Set,xg=4,yg=new Set(["component","person"]);function hd(n,e,t=xg){let i=new Set,r=(s,o)=>{if(o.role==="region"&&o.elevation===void 0){let a=new Map,l=!1;for(let c of o.members){let u=e(c);if(u===void 0)continue;let h=xr(u);h==="rack"&&(l=!0),yg.has(h)&&a.set(u,(a.get(u)??0)+1)}for(let c of o.children)(c.elevation!==void 0||xr(e(c.id)??"")==="rack")&&(l=!0);!l&&[...a.values()].some(c=>c>=t)&&i.add(Hi(s,o.key))}o.children.forEach(a=>r(s,a))};for(let s of n)s.regions.forEach(o=>r(s.floor,o));return i}function dd(n,e,t,i,r,s=wl(i),o=gg){let a=new Map,l=new Map;for(let c of n){let u=new Set,h=d=>{o.has(Hi(c.floor,d.key))&&u.add(d.key),d.children.forEach(h)};for(c.regions.forEach(h);;){let d=_g(c,u,e,t,i,s),f=vg(c,d,t,s,r).filter(g=>!u.has(g));if(f.length===0){for(let[g,x]of d.regions)a.set(g,x);for(let[g,x]of d.hidden)l.set(g,x);break}for(let g of f)u.add(g)}}return{regions:a,hidden:l}}function _g(n,e,t,i,r,s){let o=new Map,a=new Map,l=m=>{let p=t(n.floor,m.key);return p!==void 0&&mg(p,i,r)},c=m=>{let p=t(n.floor,m.key);if(!(p?.x===void 0||p.z===void 0))return i([p.x,0,p.z])},u=m=>{let p=m.map(c);for(let C=0;C<p.length;C++){let S=p[C];if(!S)return!1;for(let y=C+1;y<p.length;y++){let T=p[y];if(!T||!ud({x:S.x-T.x,y:S.y-T.y},r,s))return!1}}return!0},h=m=>m.elevation!==void 0&&!l(m),d=new Map,f=m=>{let p=d.get(m.key);if(p!==void 0)return p;let C=m.children.filter(y=>y.elevation?h(y):!(f(y)||l(y))),S=!e.has(m.key)&&(m.elevation!==void 0||pg(i,r,m.members.length,s))&&u(C);return d.set(m.key,S),S},g=(m,p)=>{let C=0;for(let S of m.members)a.set(S,p),C++;for(let S of m.children)a.set(Hi(n.floor,S.key),p),a.set(S.id,p),C+=1+g(S,p);return C},x=m=>{if(m.elevation===void 0?!f(m):h(m)){let p=On(n.floor,m.key),C=g(m,p);o.set(p,{floor:n.floor,key:m.key,id:m.id,role:m.role,end:p,count:C});return}m.children.forEach(x)};return[...n.regions,...n.unplaced].forEach(x),{regions:o,hidden:a}}function vg(n,e,t,i,r){let s=i,o=new Map,a=new Set,l=(u,h)=>`${Math.floor(u/s)} ${Math.floor(h/s)}`,c=u=>{if(!e.regions.has(On(n.floor,u.key))){if(u.elevation===void 0)for(let h of u.members){let d=r(h);if(!d)continue;let{x:f,y:g}=t(d),[x,m]=[Math.floor(f/s),Math.floor(g/s)];for(let C=-1;C<=1;C++)for(let S=-1;S<=1;S++)for(let y of o.get(`${x+C} ${m+S}`)??[])Math.abs(y.x-f)<s&&Math.abs(y.y-g)<s&&(a.add(y.region),a.add(u.key));let p=l(f,g);o.set(p,[...o.get(p)??[],{x:f,y:g,region:u.key}])}u.children.forEach(c)}};return[...n.regions,...n.unplaced].forEach(c),[...a]}function El(n,e){if(n.hidden.has(e))return!0;for(let t of n.regions.values())if(t.role==="region"&&t.id===e)return!0;return!1}function fd(n,e,t){let i=!1,r=!1;for(let s of t)if(s.role!=="unplaced")if(s.key===void 0)if(n.hidden.has(e))r=!0;else return!1;else if(n.hidden.has(Hi(s.floor,s.key)))r=!0;else if(s.role==="region"&&n.regions.has(On(s.floor,s.key)))i=!0;else return!1;return i?"self":r?"inside":!1}var Al={regions:new Map,hidden:new Map};function pd(n,e){if(n.regions.size!==e.regions.size)return!1;for(let t of n.regions.keys())if(!e.regions.has(t))return!1;return!0}var bg=(n,e)=>n.floor===e.floor&&n.x-n.w/2>=e.x-e.w/2-1e-9&&n.x+n.w/2<=e.x+e.w/2+1e-9&&n.z-n.d/2>=e.z-e.d/2-1e-9&&n.z+n.d/2<=e.z+e.d/2+1e-9;function md(n,e){if(e.regions.size===0)return n;let t=a=>e.hidden.has(Hi(a.floor,a.key)),i=n.regions.filter(a=>e.regions.has(On(a.floor,a.key))),r=a=>i.some(l=>bg(a,l)),s=new Map(n.regionEnds),o=new Map(n.floors.map(a=>[a.id,a.y]));for(let a of i){let[l,c]=vr(a);s.set(On(a.floor,a.key),{floor:a.floor,base:[l,rn(o.get(a.floor)??0),c]})}return{...n,nodes:n.nodes.filter(a=>!e.hidden.has(a.id)),regions:n.regions.filter(a=>!t(a)),regionEnds:s,rackColumns:n.rackColumns.filter(a=>!r(a)),rackRows:n.rackRows.filter(a=>!r(a))}}function gd(n,e,t){if(e.regions.size===0)return[...n];let i=o=>e.hidden.get(o)??o,r=o=>e.regions.get(o)?.floor??t(o),s=new Map;for(let o of n){let[a,l]=[i(o.from),i(o.to)];if(a===l)continue;let c=ps(a,l),u=s.get(c);if(u){o.style==="selected"&&(u.style="selected"),u.ports=(u.ports??0)+(o.ports??0),u.logical=u.logical===!0&&o.logical===!0;continue}let h=r(a);s.set(c,{...o,from:a,to:l,sameFloor:h!==void 0&&h===r(l)})}return[...s.values()]}var cd={filtered:0,faded:1,rest:2,tied:3,selected:4};function xd(n,e){let t=new Map;for(let[i,r]of n.hidden){let s=e.get(i);if(s!=="selected"&&s!=="tied")continue;let o=t.get(r);(!o||cd[s]>cd[o])&&t.set(r,s)}return t}function yd(n){if(n.length!==4||n.some(r=>r===null))return[];let e=n,t=0;for(let r=1;r<4;r++)e[r].y>e[t].y&&(t=r);return[[e[t],e[(t+1)%4],t],[e[(t+3)%4],e[t],(t+3)%4]].map(([r,s,o])=>{let[a,l]=r.x<=s.x?[r,s]:[s,r],c=Math.atan2(l.y-a.y,l.x-a.x);return{x:a.x,y:a.y,angle:c,length:Math.hypot(l.x-a.x,l.y-a.y),side:o}}).filter(r=>r.length>0).sort((r,s)=>Math.abs(r.angle)-Math.abs(s.angle))}function _d(n){let e=yd(n)[0];return e===void 0?void 0:e.side%2}function Tl(n,e){return yd(n).find(t=>t.side%2===e)}function Rl(n,e,t,i,r){let[s,o]=[Math.cos(r),Math.sin(r)],a=[0,t*s,t*s-i*o,-i*o],l=[0,t*o,t*o+i*s,i*s],[c,u]=[Math.min(...a),Math.max(...a)],[h,d]=[Math.min(...l),Math.max(...l)];return{x:n+c,y:e+h,w:u-c,h:d-h}}var Sd=0,wd=90,co=.5,Ed=8,Mg=8,Gi=n=>Math.max(Ed,2*n.radius/Mg),gs=1.25,Sg=100,wg=100,Eg=.4,Ag=.3,vd=10,bd=48,Ad=4,Vi={yaw:32,tilt:66,zoom:1},lo=(n,e,t)=>Math.min(t,Math.max(e,n)),pi=(n,e,t)=>[n[0]+e[0]*t,n[1]+e[1]*t,n[2]+e[2]*t],Pl=(n,e)=>n[0]*e[0]+n[1]*e[1]+n[2]*e[2],Md=16;function mi(n,e){let t={...Vi,target:[...n.centre]},i=n.hull??[];if(!e||i.length===0)return t;let r=uo(Vi,n),s=n.centre,o=i.map(E=>Pl([E[0]-s[0],E[1]-s[1],E[2]-s[2]],r.right)),a=i.map(E=>Pl([E[0]-s[0],E[1]-s[1],E[2]-s[2]],r.up)),[l,c,u,h]=[Math.min(...o),Math.max(...o),Math.min(...a),Math.max(...a)],d=e.inset??{left:0,right:0,top:0,bottom:0},f=e.width-d.left-d.right-2*Md,g=e.height-d.top-d.bottom-2*Md;if(!(f>0&&g>0&&c>l&&h>u))return t;let x=Math.min(f/(c-l),g/(h-u)),m=lo(x/Zn(1,{...e,bounds:n}),co,Gi(n)),p=Zn(m,{...e,bounds:n}),C=(d.left-d.right)/2,S=(d.top-d.bottom)/2,y=(l+c)/2-C/p,T=(u+h)/2+S/p,A=pi(pi(s,r.right,y),r.up,T);return br({...Vi,zoom:m,target:A},n)}function Zn(n,e){return Math.min(Math.max(1,e.width),Math.max(1,e.height))*n/(2*e.bounds.radius)}function uo(n,e){return ki({yaw:n.yaw,tilt:n.tilt,zoom:1},e)}function Tg(n,e,t){let i=t.centre,r=uo(e,t).forward,s=[n[0]-i[0],n[1]-i[1],n[2]-i[2]];s=pi(s,r,-Pl(s,r));let o=Math.hypot(...s);o>t.radius&&(s=[0,1,2].map(l=>s[l]*t.radius/o));let a=pi(i,s,1);return a.every(Number.isFinite)?a:[...i]}function br(n,e){let t=(n.yaw%360+360)%360,i=lo(n.tilt,Sd,wd),r=lo(n.zoom,co,Gi(e));return{yaw:t,tilt:i,zoom:r,target:Tg(n.target,{yaw:t,tilt:i},e)}}var Cl=(n,e)=>typeof n=="number"&&Number.isFinite(n)?n:e;function Mr(n,e,t){let i=mi(e,t),r=typeof n=="object"&&n!==null?n:{},s=r.target,o=Array.isArray(s)&&s.length===3&&s.every(a=>typeof a=="number"&&isFinite(a))?[s[0],s[1],s[2]]:i.target;return br({yaw:Cl(r.yaw,i.yaw),tilt:Cl(r.tilt,i.tilt),zoom:Cl(r.zoom,i.zoom),target:o},e)}function Il(n,e,t,i){let r=Zn(n.zoom,i),s=uo(n,i.bounds),o=pi(pi(n.target,s.right,-e/r),s.up,t/r);return br({...n,target:o},i.bounds)}function Ll(n,e,t,i,r){let s=lo(n.zoom*e,co,Gi(r.bounds)),o=1/Zn(n.zoom,r)-1/Zn(s,r),a=uo(n,r.bounds),l=t-r.width/2,c=i-r.height/2,u=pi(pi(n.target,a.right,l*o),a.up,-c*o);return br({...n,zoom:s,target:u},r.bounds)}var Dl=(n,e,t)=>Ll(n,e,t.width/2,t.height/2,t);function Td(n,e,t,i){return br({...n,yaw:n.yaw+e,tilt:n.tilt+t},i)}function Rg(n,e,t,i){let s={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e];return s&&t?Il(n,-s[0]*bd,-s[1]*bd,i):s?Td(n,s[0]*vd,s[1]*vd,i.bounds):e==="+"||e==="="?Dl(n,gs,i):e==="-"||e==="_"?Dl(n,1/gs,i):e==="Home"?mi(i.bounds,i):n}function Cg(n){return Object.values(n).flatMap(t=>Array.isArray(t)?t:[t]).every(t=>typeof t!="number"||Number.isFinite(t))}function Nl(n,e,t){if(!Cg(e))return n;switch(e.kind){case"orbit":return Td(n,e.dx*Eg,e.dy*Ag,t.bounds);case"pan":return Il(n,e.dx,e.dy,t);case"wheel":return Ll(n,gs**(-e.deltaY/Sg),e.x,e.y,t);case"drag-zoom":return Dl(n,gs**(-e.dy/wg),t);case"pinch":return Il(Ll(n,e.scale>0?e.scale:1,e.x,e.y,t),e.dx,e.dy,t);case"key":return Rg(n,e.key,e.shift,t);case"centre":{let i=e.zoom!==void 0&&e.zoom>n.zoom?e.zoom:n.zoom;return br({...n,zoom:i,target:e.point},t.bounds)}case"reset":return mi(t.bounds,t)}}function Ul(n,e){return n===0?e.shift||e.ctrl?"pan":"orbit":n===1?"zoom":n===2?"pan":null}function Fl(n,e){return Math.hypot(n,e)>Ad}function Ol(n,e){return n.label!==e.label?n.label<e.label?-1:1:n.id<e.id?-1:n.id>e.id?1:0}function Pg(n,e){for(let t=0;t<Math.min(n.length,e.length);t++){let i=Ol(n[t],e[t]);if(i!==0)return i}return n.length-e.length}function Ig(n,e){let t=new Map;for(let[i,r]of Object.entries(n.anchors)){if(!e.has(i))continue;let s=new Set(n.members[i]??[]),o=[...new Set(r.filter(a=>e.has(a)&&!s.has(a)))].sort();o.length>0&&t.set(i,o)}return t}function Lg(n){let e=new Set,t=new Set;for(let i of n.keys()){let r=[],s=new Map,o=i;for(;o!==void 0&&!t.has(o)&&!s.has(o);)s.set(o,r.length),r.push(o),o=n.get(o);o!==void 0&&s.has(o)&&r.slice(s.get(o)).forEach(a=>e.add(a)),r.forEach(a=>t.add(a))}return e}function Rd(n){let e=new Map(n.nodes.map(s=>[s.id,s])),t=Ig(n,e),i=new Map,r=new Map;for(let[s,o]of t)o.length>1?r.set(s,{id:s,reason:"two-parents",parents:o}):i.set(s,o[0]);for(let s of Lg(i))r.set(s,{id:s,reason:"cycle",parents:[i.get(s)]}),i.delete(s);return Ng(n,{nodes:e,parent:i,ambiguous:r}),{nodes:e,parent:i,ambiguous:r}}function Dg(n,e,t){for(let i=e;i!==void 0;i=n.get(i))if(i===t)return!0;return!1}function Ng(n,e){let t=new Map;for(let r of Object.values(n.members))for(let s of new Set(r))t.set(s,(t.get(s)??0)+1);let i=Object.keys(n.members).sort();for(let r of i){let s=e.nodes.get(r),o=[...new Set(n.members[r])];if(!s||e.ambiguous.has(r)||o.length===0)continue;let a=h=>h!==r&&e.nodes.get(h)?.floor===s.floor&&t.get(h)===1&&!e.ambiguous.has(h);if(!o.every(a)||new Set(o.map(h=>e.parent.get(h))).size!==1)continue;let c=o.map(h=>e.parent.get(h))[0],u=e.parent.get(r);if(!(u!==void 0&&u!==c)&&!(c!==void 0&&(Dg(e.parent,c,r)||e.nodes.get(c).elevation))){for(let h of o)e.parent.set(h,r);c!==void 0&&e.parent.set(r,c)}}}function kl(n,e){let t=[],i=e;for(;i!==void 0;)t.push({id:i,label:n.nodes.get(i).label}),i=n.parent.get(i);return t.reverse()}var Ug=n=>({id:n.id,label:n.label}),Bl="ambiguous";function zl(n){return n===Bl}function Hl(n,e){let t=Rd(n),i=t.nodes.get(e);if(!i)return;if(t.ambiguous.has(e))return Bl;let r=kl(t,e).slice(0,-1);return i.position?{path:r,position:i.position}:{path:r}}function Fg(n){let e=new Map;for(let[t,i]of n.parent){if(n.nodes.get(t).floor!==n.nodes.get(i).floor)continue;let r=e.get(i)??[];r.push(t),e.set(i,r)}return e}function Vl(n,e,t,i){let r=e.map(s=>Ug(t.nodes.get(s))).sort(Ol);for(let s of r)i.has(s.id)?n.children.push(Cd(s.id,t,i)):n.members.push(s.id);return n}function Cd(n,e,t){let i=e.nodes.get(n),r={key:`r:${n}`,role:"region",id:n,label:i.label,path:kl(e,n),members:[],children:[]};return Vl(r,t.get(n)??[],e,t)}function Og(n,e,t,i){let r=n.map(s=>Cd(s,t,i));for(let[s,o]of e){let a=t.nodes.get(s),l={key:`g:${s}`,role:"group",id:s,label:a.label,path:kl(t,s),members:[],children:[]};r.push(Vl(l,o,t,i))}return r.sort((s,o)=>Pg(s.path,o.path)||(s.role<o.role?-1:1))}function kg(n,e,t,i){let r=[],s=new Map,o=new Map;for(let h of e.nodes){if(h.floor!==n)continue;let d=t.parent.get(h.id);t.ambiguous.has(h.id)||d===void 0&&!i.has(h.id)?o.set(h.kind,[...o.get(h.kind)??[],h.id]):d===void 0?r.push(h.id):t.nodes.get(d).floor!==n&&s.set(d,[...s.get(d)??[],h.id])}let a=[...o.keys()].sort().map(h=>{let d={key:`u:${h}`,role:"unplaced",id:h,label:h,path:[],members:[],children:[]};return Vl(d,o.get(h),t,i)}),l=[...t.ambiguous.values()].filter(h=>t.nodes.get(h.id).floor===n).sort((h,d)=>h.id<d.id?-1:1),c=Og(r,s,t,i),u=h=>{let d=t.nodes.get(h.id);h.role!=="unplaced"&&d?.elevation&&(h.elevation=yl(e,{...d,elevation:d.elevation},n,h.members,t.parent)),h.children.forEach(u)};return c.forEach(u),{floor:n,regions:c,unplaced:a,ambiguous:l}}function ho(n){let e=Rd(n),t=Fg(e);return[...n.floors].sort((i,r)=>i.order-r.order||(i.id<r.id?-1:1)).map(i=>kg(i.id,n,e,t))}function Bg(n){let e=new Map,t=(i,r)=>{let s=i.role==="region"?[...r,i.id]:r;for(let o of[...i.members,...i.children.map(a=>a.id)]){let a=e.get(o)??new Set;s.forEach(l=>l!==o&&a.add(l)),e.set(o,a)}i.children.forEach(o=>t(o,s))};for(let i of n)[...i.regions,...i.unplaced].forEach(r=>t(r,[]));return e}function Gl(n,e){let t=Bg(e),i=(r,s)=>t.get(r)?.has(s)===!0;return n.links.filter(r=>!i(r.from,r.to)&&!i(r.to,r.from))}var Wl="\u2026",zg=new Intl.Segmenter(void 0,{granularity:"grapheme"});function Hg(n){return[...zg.segment(n)].map(e=>e.segment)}function fo(n,e,t){if(t(n)<=e)return{shown:n,full:n,cut:!1};let i=Hg(n),r=a=>t(i.slice(0,a).join("").trimEnd()+Wl)<=e;if(!r(0))return{shown:"",full:n,cut:!0};let s=0,o=i.length;for(;o-s>1;){let a=s+o>>1;r(a)?s=a:o=a}return{shown:i.slice(0,s).join("").trimEnd()+Wl,full:n,cut:!0}}function Vg(n){let e=n.map((t,i)=>i);return e.sort((t,i)=>{let r=n[t],s=n[i],o=r.force===!0?1:0,a=s.force===!0?1:0;return o!==a?a-o:r.priority!==s.priority?s.priority-r.priority:t-i}),e}function Gg(n,e,t){return Number.isFinite(n.x)&&Number.isFinite(n.y)&&Number.isFinite(n.w)&&Number.isFinite(n.h)&&n.w>=0&&n.h>=0&&n.x>=0&&n.y>=0&&n.x+n.w<=e&&n.y+n.h<=t}function Wg(n){return{id:n.id,x:n.x+n.w/2-.5,y:n.y+n.h/2-.5,w:1,h:1}}function Xg(n,e){return n.x<e.x+e.w&&e.x<n.x+n.w&&n.y<e.y+e.h&&e.y<n.y+n.h}function $g(n){return{id:n.id,x:n.x,y:n.y,w:n.w,h:n.h}}function qg(n){let e=$g(n);return n.force===!0||!n.alts?[e]:[e,...n.alts.map((t,i)=>({id:n.id,x:t.x,y:t.y,w:t.w,h:t.h,at:i+1}))]}function Pd(n,e){let t=Math.max(1,Math.ceil(n/64)),i=Math.max(1,Math.ceil(e/64)),r=Array.from({length:t*i},()=>[]),s=[],o=[],a=0,l=(u,h,d)=>[Math.max(0,Math.min(d-1,Math.floor(u/64))),Math.max(0,Math.min(d-1,Math.floor((u+h)/64)))],c=(u,h)=>{let[d,f]=l(u.x,u.w,t),[g,x]=l(u.y,u.h,i);for(let m=g;m<=x;m++)for(let p=d;p<=f;p++)if(h(r[m*t+p])===!0)return};return{add(u){let h=s.length;s.push(u),c(u,d=>void d.push(h))},hits(u){a++;let h=!1;return c(u,d=>{for(let f of d)if(o[f]!==a&&(o[f]=a,Xg(u,s[f])))return h=!0;return!1}),h}}}var Yg=n=>[n.x,n.y,n.w,n.h].every(Number.isFinite)&&n.w>=0&&n.h>=0;function Id(n,e,t,i=[]){let r=Pd(e,t),s=Pd(e,t);for(let a of i)Yg(a)&&s.add(a);let o=[];for(let a of Vg(n)){let l=n[a],c=qg(l).filter(h=>Gg(h,e,t)),u=c.find(h=>l.force===!0||!r.hits(h)&&!(l.clickable===!0&&s.hits(h))&&!(l.clickable==="centre"&&s.hits(Wg(h))))??(l.keep===!0?c.find(h=>!r.hits(h))??c[0]:void 0);u&&(o.push(u),r.add(u))}return o}var Sr=4;function Ld(n,e){return n>0?Math.max(e,e*4*1.1/n):Number.POSITIVE_INFINITY}function Dd(n,e){let t=[2*n.x,2*n.y,2*e.x,2*e.y,-(n.x+e.x),-(n.y+e.y)];if(!t.every(Number.isFinite))return null;let i=o=>String(Math.round(o*1e3)/1e3+0),r=4*Math.abs(n.x*e.y-n.y*e.x),s=2*Math.max(Math.hypot(n.x,n.y),Math.hypot(e.x,e.y));return{transform:`matrix(${t.map(i).join(", ")})`,hx:Math.abs(n.x)+Math.abs(e.x),hy:Math.abs(n.y)+Math.abs(e.y),thickness:s>0?r/s:0}}function Xl(n,e){let t=new Set,i=[];if(e===null)return{ids:t,stairs:i};t.add(e);let r=(a,l)=>{t.add(a),i.push(l)};for(let a of n.links)a.from===e?r(a.to,{from:a.from,to:a.to,kind:"link",rel:a.rel}):a.to===e&&r(a.from,{from:a.from,to:a.to,kind:"link",rel:a.rel});let s=[e],o=new Set([e]);for(let a=0;a<n.floors.length&&s.length>0;a++){let l=[];for(let c of s)for(let u of n.anchors[c]??[])r(u,{from:c,to:u,kind:"anchor",rel:"rests-on"}),o.has(u)||(o.add(u),l.push(u));s=l}for(let[a,l]of Object.entries(n.anchors))!o.has(a)&&l.includes(e)&&r(a,{from:a,to:e,kind:"anchor",rel:"rests-on"});for(let a of n.columns)a.members.includes(e)&&a.members.forEach(l=>t.add(l));for(let a of n.regions)a.id===e&&a.members.forEach(l=>t.add(l));for(let a of n.tie_links)(a.src===e||a.dst===e)&&r(a.src===e?a.dst:a.src,{from:a.src,to:a.dst,kind:a.rel,rel:a.rel});for(let a of n.aspects)a.id===e?a.about.forEach(l=>t.add(l)):a.about.includes(e)&&t.add(a.id);return{ids:t,stairs:i}}var Zg={rest:"--floors-link-rest",selected:"--floors-link-selected"},Kg="--floors-link-rest-opacity",Ud=.1;function xs(n){let e=Number.parseFloat(n);return Number.isFinite(e)&&e>0&&e<1?e:Ud}function Nd(n,e){return n?.attrs===void 0?!1:Object.values(n.attrs).some(t=>Array.isArray(t)&&t.includes(e))}function Jg(n,e,t){if(n.a.node===e||n.b.node===e||ls(n.a,t)===e||ls(n.b,t)===e)return!0;let i=(r,s)=>s===void 0?void 0:t.get(r)?.get(s);return Nd(i(n.a.node,n.a.port),e)||Nd(i(n.b.node,n.b.port),e)}function $l(n,e,t,i){if(i===null)return{links:n.map(()=>"rest"),ports:e.map(()=>"rest")};let r=tl(t),s=o=>o?"selected":"rest";return{links:n.map(o=>s(o.from===i||o.to===i)),ports:e.map(o=>s(Jg(o,i,r)))}}function jg(n,e,t,i){let r=Xl(n,e),s=new Map;for(let o of n.nodes){let a;i.hideKinds?.has(o.kind)||o.status!==void 0&&i.hideStatuses?.has(o.status)?a="filtered":o.id===e?a="selected":r.ids.has(o.id)?a="tied":e!==null?a="faded":t===null||o.floor===t?a="rest":a="faded",s.set(o.id,a)}return s}function ql(n,e,t,i,r={}){let s=new Map(n.nodes.map(h=>[h.id,h.floor])),o=Gl(n,e),a=$l(o,n.port_links,n.ports,t),l=to(n.port_links,n.ports),c=[...o.map((h,d)=>({from:h.from,to:h.to,rel:h.rel,style:a.links[d],ports:0,logical:!1})),...n.port_links.map((h,d)=>({from:l[d][0],to:l[d][1],rel:"port",style:a.ports[d],ports:1,logical:h.kind==="logical"}))],u=new Map;for(let h of c){let d=s.get(h.from),f=s.get(h.to);if(d===void 0||f===void 0||h.from===h.to)continue;let g=ps(h.from,h.to),x=u.get(g),{ports:m,logical:p}=h;if(x){h.style==="selected"&&(x.style="selected"),x.ports=(x.ports??0)+m,x.logical=x.logical===!0&&p;continue}u.set(g,{from:h.from,to:h.to,rel:h.rel,style:h.style,sameFloor:d===f,ports:m,logical:p})}return{roles:jg(n,t,i,r),links:[...u.values()],focus:i}}function Fd(n,e){let t=l=>{let c=l.path[0]?.id??l.id;return e(c)},i=l=>l.members.length>0&&l.children.length===0&&l.members.every(e),r=n.regions.filter(l=>!t(l)),s=n.unplaced.filter(l=>!i(l)),o=n.regions.filter(t),a=n.unplaced.filter(i);return{estate:{...n,regions:r,unplaced:s},away:o.length+a.length===0?null:{floor:n.floor,regions:o,unplaced:a,ambiguous:[]}}}var Qg="vlan-subnet",Yl={from:"layer:datalink",into:"layer:network",vlans:"enclose"};function ex(n){let e=new Map(n.nodes.map(r=>[r.id,r.kind])),t=new Map,i=r=>r===void 0?[]:Array.isArray(r)?r:[r];for(let r of Object.values(n.ports))for(let s of r){let o=i(s.attrs?.vlan).filter(a=>e.get(a)==="vlan");if(o.length===1)for(let a of i(s.attrs?.subnet))e.get(a)==="subnet"&&(t.has(a)||t.set(a,new Set),t.get(a).add(o[0]))}return t}function Zl(n,e){if(!e||e.from===e.into)return n;let t=new Set(n.floors.map(o=>o.id));if(!t.has(e.from)||!t.has(e.into))return n;let i=o=>o===e.from?e.into:o,r={...n.anchors},s=[...n.links];for(let[o,a]of[...ex(n)].sort(([l],[c])=>l<c?-1:1)){let l=[...a].sort();if((e.vlans??"enclose")==="enclose"&&l.length===1&&!r[o])r[o]=[l[0]];else for(let c of l)s.push({from:c,to:o,rel:Qg})}return{...n,floors:n.floors.filter(o=>o.id!==e.from),nodes:n.nodes.map(o=>o.floor===e.from?{...o,floor:e.into}:o),regions:n.regions.map(o=>({...o,floor:i(o.floor)})),anchors:r,links:s}}function Od(n,e,t,i){let r=n.find(o=>o.floor===e&&o.id===t&&o.role!=="unplaced");if(r)return r;let s;for(let o of n){if(o.floor!==e)continue;i[0]>=o.x&&i[0]<=o.x+o.w&&i[2]>=o.z&&i[2]<=o.z+o.d&&(s===void 0||o.w*o.d<s.w*s.d)&&(s=o)}return s}var ih="170";var tx=0,kd=1,nx=2;var tp=1,ix=2,ti=3,Ei=0,sn=1,ii=2,Si=0,Vr=1,Bd=2,zd=3,Hd=4,rx=5,Ji=100,sx=101,ox=102,ax=103,lx=104,cx=200,ux=201,hx=202,dx=203,Cc=204,Pc=205,fx=206,px=207,mx=208,gx=209,xx=210,yx=211,_x=212,vx=213,bx=214,Ic=0,Lc=1,Dc=2,$r=3,Nc=4,Uc=5,Fc=6,Oc=7,np=0,Mx=1,Sx=2,wi=0,wx=1,Ex=2,Ax=3,Tx=4,Rx=5,Cx=6,Px=7;var ip=300,qr=301,Yr=302,kc=303,Bc=304,Ra=306,zc=1e3,er=1001,Hc=1002,fn=1003,Ix=1004;var po=1005;var kn=1006,Kl=1007;var tr=1008;var oi=1009,rp=1010,sp=1011,Ds=1012,rh=1013,nr=1014,Bn=1015,Xs=1016,sh=1017,oh=1018,Zr=1020,op=35902,ap=1021,lp=1022,Ln=1023,cp=1024,up=1025,Gr=1026,Kr=1027,ah=1028,lh=1029,hp=1030,ch=1031;var uh=1033,Go=33776,Wo=33777,Xo=33778,$o=33779,Vc=35840,Gc=35841,Wc=35842,Xc=35843,$c=36196,qc=37492,Yc=37496,Zc=37808,Kc=37809,Jc=37810,jc=37811,Qc=37812,eu=37813,tu=37814,nu=37815,iu=37816,ru=37817,su=37818,ou=37819,au=37820,lu=37821,qo=36492,cu=36494,uu=36495,dp=36283,hu=36284,du=36285,fu=36286;var Yo=2300,pu=2301,Jl=2302,Vd=2400,Gd=2401,Wd=2402;var Lx=3200,Dx=3201;var fp=0,Nx=1,Mi="",xn="srgb",es="srgb-linear",Ca="linear",xt="srgb";var wr=7680;var Xd=519,Ux=512,Fx=513,Ox=514,pp=515,kx=516,Bx=517,zx=518,Hx=519,mu=35044;var $d="300 es",ri=2e3,Zo=2001,Ai=class{addEventListener(e,t){this._listeners===void 0&&(this._listeners={});let i=this._listeners;i[e]===void 0&&(i[e]=[]),i[e].indexOf(t)===-1&&i[e].push(t)}hasEventListener(e,t){if(this._listeners===void 0)return!1;let i=this._listeners;return i[e]!==void 0&&i[e].indexOf(t)!==-1}removeEventListener(e,t){if(this._listeners===void 0)return;let r=this._listeners[e];if(r!==void 0){let s=r.indexOf(t);s!==-1&&r.splice(s,1)}}dispatchEvent(e){if(this._listeners===void 0)return;let i=this._listeners[e.type];if(i!==void 0){e.target=this;let r=i.slice(0);for(let s=0,o=r.length;s<o;s++)r[s].call(this,e);e.target=null}}},Ht=["00","01","02","03","04","05","06","07","08","09","0a","0b","0c","0d","0e","0f","10","11","12","13","14","15","16","17","18","19","1a","1b","1c","1d","1e","1f","20","21","22","23","24","25","26","27","28","29","2a","2b","2c","2d","2e","2f","30","31","32","33","34","35","36","37","38","39","3a","3b","3c","3d","3e","3f","40","41","42","43","44","45","46","47","48","49","4a","4b","4c","4d","4e","4f","50","51","52","53","54","55","56","57","58","59","5a","5b","5c","5d","5e","5f","60","61","62","63","64","65","66","67","68","69","6a","6b","6c","6d","6e","6f","70","71","72","73","74","75","76","77","78","79","7a","7b","7c","7d","7e","7f","80","81","82","83","84","85","86","87","88","89","8a","8b","8c","8d","8e","8f","90","91","92","93","94","95","96","97","98","99","9a","9b","9c","9d","9e","9f","a0","a1","a2","a3","a4","a5","a6","a7","a8","a9","aa","ab","ac","ad","ae","af","b0","b1","b2","b3","b4","b5","b6","b7","b8","b9","ba","bb","bc","bd","be","bf","c0","c1","c2","c3","c4","c5","c6","c7","c8","c9","ca","cb","cc","cd","ce","cf","d0","d1","d2","d3","d4","d5","d6","d7","d8","d9","da","db","dc","dd","de","df","e0","e1","e2","e3","e4","e5","e6","e7","e8","e9","ea","eb","ec","ed","ee","ef","f0","f1","f2","f3","f4","f5","f6","f7","f8","f9","fa","fb","fc","fd","fe","ff"],qd=1234567,Ts=Math.PI/180,Ns=180/Math.PI;function zn(){let n=Math.random()*4294967295|0,e=Math.random()*4294967295|0,t=Math.random()*4294967295|0,i=Math.random()*4294967295|0;return(Ht[n&255]+Ht[n>>8&255]+Ht[n>>16&255]+Ht[n>>24&255]+"-"+Ht[e&255]+Ht[e>>8&255]+"-"+Ht[e>>16&15|64]+Ht[e>>24&255]+"-"+Ht[t&63|128]+Ht[t>>8&255]+"-"+Ht[t>>16&255]+Ht[t>>24&255]+Ht[i&255]+Ht[i>>8&255]+Ht[i>>16&255]+Ht[i>>24&255]).toLowerCase()}function Nt(n,e,t){return Math.max(e,Math.min(t,n))}function hh(n,e){return(n%e+e)%e}function Vx(n,e,t,i,r){return i+(n-e)*(r-i)/(t-e)}function Gx(n,e,t){return n!==e?(t-n)/(e-n):0}function Rs(n,e,t){return(1-t)*n+t*e}function Wx(n,e,t,i){return Rs(n,e,1-Math.exp(-t*i))}function Xx(n,e=1){return e-Math.abs(hh(n,e*2)-e)}function $x(n,e,t){return n<=e?0:n>=t?1:(n=(n-e)/(t-e),n*n*(3-2*n))}function qx(n,e,t){return n<=e?0:n>=t?1:(n=(n-e)/(t-e),n*n*n*(n*(n*6-15)+10))}function Yx(n,e){return n+Math.floor(Math.random()*(e-n+1))}function Zx(n,e){return n+Math.random()*(e-n)}function Kx(n){return n*(.5-Math.random())}function Jx(n){n!==void 0&&(qd=n);let e=qd+=1831565813;return e=Math.imul(e^e>>>15,e|1),e^=e+Math.imul(e^e>>>7,e|61),((e^e>>>14)>>>0)/4294967296}function jx(n){return n*Ts}function Qx(n){return n*Ns}function ey(n){return(n&n-1)===0&&n!==0}function ty(n){return Math.pow(2,Math.ceil(Math.log(n)/Math.LN2))}function ny(n){return Math.pow(2,Math.floor(Math.log(n)/Math.LN2))}function iy(n,e,t,i,r){let s=Math.cos,o=Math.sin,a=s(t/2),l=o(t/2),c=s((e+i)/2),u=o((e+i)/2),h=s((e-i)/2),d=o((e-i)/2),f=s((i-e)/2),g=o((i-e)/2);switch(r){case"XYX":n.set(a*u,l*h,l*d,a*c);break;case"YZY":n.set(l*d,a*u,l*h,a*c);break;case"ZXZ":n.set(l*h,l*d,a*u,a*c);break;case"XZX":n.set(a*u,l*g,l*f,a*c);break;case"YXY":n.set(l*f,a*u,l*g,a*c);break;case"ZYZ":n.set(l*g,l*f,a*u,a*c);break;default:console.warn("THREE.MathUtils: .setQuaternionFromProperEuler() encountered an unknown order: "+r)}}function In(n,e){switch(e.constructor){case Float32Array:return n;case Uint32Array:return n/4294967295;case Uint16Array:return n/65535;case Uint8Array:return n/255;case Int32Array:return Math.max(n/2147483647,-1);case Int16Array:return Math.max(n/32767,-1);case Int8Array:return Math.max(n/127,-1);default:throw new Error("Invalid component type.")}}function mt(n,e){switch(e.constructor){case Float32Array:return n;case Uint32Array:return Math.round(n*4294967295);case Uint16Array:return Math.round(n*65535);case Uint8Array:return Math.round(n*255);case Int32Array:return Math.round(n*2147483647);case Int16Array:return Math.round(n*32767);case Int8Array:return Math.round(n*127);default:throw new Error("Invalid component type.")}}var mp={DEG2RAD:Ts,RAD2DEG:Ns,generateUUID:zn,clamp:Nt,euclideanModulo:hh,mapLinear:Vx,inverseLerp:Gx,lerp:Rs,damp:Wx,pingpong:Xx,smoothstep:$x,smootherstep:qx,randInt:Yx,randFloat:Zx,randFloatSpread:Kx,seededRandom:Jx,degToRad:jx,radToDeg:Qx,isPowerOfTwo:ey,ceilPowerOfTwo:ty,floorPowerOfTwo:ny,setQuaternionFromProperEuler:iy,normalize:mt,denormalize:In},Se=class n{constructor(e=0,t=0){n.prototype.isVector2=!0,this.x=e,this.y=t}get width(){return this.x}set width(e){this.x=e}get height(){return this.y}set height(e){this.y=e}set(e,t){return this.x=e,this.y=t,this}setScalar(e){return this.x=e,this.y=e,this}setX(e){return this.x=e,this}setY(e){return this.y=e,this}setComponent(e,t){switch(e){case 0:this.x=t;break;case 1:this.y=t;break;default:throw new Error("index is out of range: "+e)}return this}getComponent(e){switch(e){case 0:return this.x;case 1:return this.y;default:throw new Error("index is out of range: "+e)}}clone(){return new this.constructor(this.x,this.y)}copy(e){return this.x=e.x,this.y=e.y,this}add(e){return this.x+=e.x,this.y+=e.y,this}addScalar(e){return this.x+=e,this.y+=e,this}addVectors(e,t){return this.x=e.x+t.x,this.y=e.y+t.y,this}addScaledVector(e,t){return this.x+=e.x*t,this.y+=e.y*t,this}sub(e){return this.x-=e.x,this.y-=e.y,this}subScalar(e){return this.x-=e,this.y-=e,this}subVectors(e,t){return this.x=e.x-t.x,this.y=e.y-t.y,this}multiply(e){return this.x*=e.x,this.y*=e.y,this}multiplyScalar(e){return this.x*=e,this.y*=e,this}divide(e){return this.x/=e.x,this.y/=e.y,this}divideScalar(e){return this.multiplyScalar(1/e)}applyMatrix3(e){let t=this.x,i=this.y,r=e.elements;return this.x=r[0]*t+r[3]*i+r[6],this.y=r[1]*t+r[4]*i+r[7],this}min(e){return this.x=Math.min(this.x,e.x),this.y=Math.min(this.y,e.y),this}max(e){return this.x=Math.max(this.x,e.x),this.y=Math.max(this.y,e.y),this}clamp(e,t){return this.x=Math.max(e.x,Math.min(t.x,this.x)),this.y=Math.max(e.y,Math.min(t.y,this.y)),this}clampScalar(e,t){return this.x=Math.max(e,Math.min(t,this.x)),this.y=Math.max(e,Math.min(t,this.y)),this}clampLength(e,t){let i=this.length();return this.divideScalar(i||1).multiplyScalar(Math.max(e,Math.min(t,i)))}floor(){return this.x=Math.floor(this.x),this.y=Math.floor(this.y),this}ceil(){return this.x=Math.ceil(this.x),this.y=Math.ceil(this.y),this}round(){return this.x=Math.round(this.x),this.y=Math.round(this.y),this}roundToZero(){return this.x=Math.trunc(this.x),this.y=Math.trunc(this.y),this}negate(){return this.x=-this.x,this.y=-this.y,this}dot(e){return this.x*e.x+this.y*e.y}cross(e){return this.x*e.y-this.y*e.x}lengthSq(){return this.x*this.x+this.y*this.y}length(){return Math.sqrt(this.x*this.x+this.y*this.y)}manhattanLength(){return Math.abs(this.x)+Math.abs(this.y)}normalize(){return this.divideScalar(this.length()||1)}angle(){return Math.atan2(-this.y,-this.x)+Math.PI}angleTo(e){let t=Math.sqrt(this.lengthSq()*e.lengthSq());if(t===0)return Math.PI/2;let i=this.dot(e)/t;return Math.acos(Nt(i,-1,1))}distanceTo(e){return Math.sqrt(this.distanceToSquared(e))}distanceToSquared(e){let t=this.x-e.x,i=this.y-e.y;return t*t+i*i}manhattanDistanceTo(e){return Math.abs(this.x-e.x)+Math.abs(this.y-e.y)}setLength(e){return this.normalize().multiplyScalar(e)}lerp(e,t){return this.x+=(e.x-this.x)*t,this.y+=(e.y-this.y)*t,this}lerpVectors(e,t,i){return this.x=e.x+(t.x-e.x)*i,this.y=e.y+(t.y-e.y)*i,this}equals(e){return e.x===this.x&&e.y===this.y}fromArray(e,t=0){return this.x=e[t],this.y=e[t+1],this}toArray(e=[],t=0){return e[t]=this.x,e[t+1]=this.y,e}fromBufferAttribute(e,t){return this.x=e.getX(t),this.y=e.getY(t),this}rotateAround(e,t){let i=Math.cos(t),r=Math.sin(t),s=this.x-e.x,o=this.y-e.y;return this.x=s*i-o*r+e.x,this.y=s*r+o*i+e.y,this}random(){return this.x=Math.random(),this.y=Math.random(),this}*[Symbol.iterator](){yield this.x,yield this.y}},et=class n{constructor(e,t,i,r,s,o,a,l,c){n.prototype.isMatrix3=!0,this.elements=[1,0,0,0,1,0,0,0,1],e!==void 0&&this.set(e,t,i,r,s,o,a,l,c)}set(e,t,i,r,s,o,a,l,c){let u=this.elements;return u[0]=e,u[1]=r,u[2]=a,u[3]=t,u[4]=s,u[5]=l,u[6]=i,u[7]=o,u[8]=c,this}identity(){return this.set(1,0,0,0,1,0,0,0,1),this}copy(e){let t=this.elements,i=e.elements;return t[0]=i[0],t[1]=i[1],t[2]=i[2],t[3]=i[3],t[4]=i[4],t[5]=i[5],t[6]=i[6],t[7]=i[7],t[8]=i[8],this}extractBasis(e,t,i){return e.setFromMatrix3Column(this,0),t.setFromMatrix3Column(this,1),i.setFromMatrix3Column(this,2),this}setFromMatrix4(e){let t=e.elements;return this.set(t[0],t[4],t[8],t[1],t[5],t[9],t[2],t[6],t[10]),this}multiply(e){return this.multiplyMatrices(this,e)}premultiply(e){return this.multiplyMatrices(e,this)}multiplyMatrices(e,t){let i=e.elements,r=t.elements,s=this.elements,o=i[0],a=i[3],l=i[6],c=i[1],u=i[4],h=i[7],d=i[2],f=i[5],g=i[8],x=r[0],m=r[3],p=r[6],C=r[1],S=r[4],y=r[7],T=r[2],A=r[5],E=r[8];return s[0]=o*x+a*C+l*T,s[3]=o*m+a*S+l*A,s[6]=o*p+a*y+l*E,s[1]=c*x+u*C+h*T,s[4]=c*m+u*S+h*A,s[7]=c*p+u*y+h*E,s[2]=d*x+f*C+g*T,s[5]=d*m+f*S+g*A,s[8]=d*p+f*y+g*E,this}multiplyScalar(e){let t=this.elements;return t[0]*=e,t[3]*=e,t[6]*=e,t[1]*=e,t[4]*=e,t[7]*=e,t[2]*=e,t[5]*=e,t[8]*=e,this}determinant(){let e=this.elements,t=e[0],i=e[1],r=e[2],s=e[3],o=e[4],a=e[5],l=e[6],c=e[7],u=e[8];return t*o*u-t*a*c-i*s*u+i*a*l+r*s*c-r*o*l}invert(){let e=this.elements,t=e[0],i=e[1],r=e[2],s=e[3],o=e[4],a=e[5],l=e[6],c=e[7],u=e[8],h=u*o-a*c,d=a*l-u*s,f=c*s-o*l,g=t*h+i*d+r*f;if(g===0)return this.set(0,0,0,0,0,0,0,0,0);let x=1/g;return e[0]=h*x,e[1]=(r*c-u*i)*x,e[2]=(a*i-r*o)*x,e[3]=d*x,e[4]=(u*t-r*l)*x,e[5]=(r*s-a*t)*x,e[6]=f*x,e[7]=(i*l-c*t)*x,e[8]=(o*t-i*s)*x,this}transpose(){let e,t=this.elements;return e=t[1],t[1]=t[3],t[3]=e,e=t[2],t[2]=t[6],t[6]=e,e=t[5],t[5]=t[7],t[7]=e,this}getNormalMatrix(e){return this.setFromMatrix4(e).invert().transpose()}transposeIntoArray(e){let t=this.elements;return e[0]=t[0],e[1]=t[3],e[2]=t[6],e[3]=t[1],e[4]=t[4],e[5]=t[7],e[6]=t[2],e[7]=t[5],e[8]=t[8],this}setUvTransform(e,t,i,r,s,o,a){let l=Math.cos(s),c=Math.sin(s);return this.set(i*l,i*c,-i*(l*o+c*a)+o+e,-r*c,r*l,-r*(-c*o+l*a)+a+t,0,0,1),this}scale(e,t){return this.premultiply(jl.makeScale(e,t)),this}rotate(e){return this.premultiply(jl.makeRotation(-e)),this}translate(e,t){return this.premultiply(jl.makeTranslation(e,t)),this}makeTranslation(e,t){return e.isVector2?this.set(1,0,e.x,0,1,e.y,0,0,1):this.set(1,0,e,0,1,t,0,0,1),this}makeRotation(e){let t=Math.cos(e),i=Math.sin(e);return this.set(t,-i,0,i,t,0,0,0,1),this}makeScale(e,t){return this.set(e,0,0,0,t,0,0,0,1),this}equals(e){let t=this.elements,i=e.elements;for(let r=0;r<9;r++)if(t[r]!==i[r])return!1;return!0}fromArray(e,t=0){for(let i=0;i<9;i++)this.elements[i]=e[i+t];return this}toArray(e=[],t=0){let i=this.elements;return e[t]=i[0],e[t+1]=i[1],e[t+2]=i[2],e[t+3]=i[3],e[t+4]=i[4],e[t+5]=i[5],e[t+6]=i[6],e[t+7]=i[7],e[t+8]=i[8],e}clone(){return new this.constructor().fromArray(this.elements)}},jl=new et;function gp(n){for(let e=n.length-1;e>=0;--e)if(n[e]>=65535)return!0;return!1}function Ko(n){return document.createElementNS("http://www.w3.org/1999/xhtml",n)}function ry(){let n=Ko("canvas");return n.style.display="block",n}var Yd={};function Es(n){n in Yd||(Yd[n]=!0,console.warn(n))}function sy(n,e,t){return new Promise(function(i,r){function s(){switch(n.clientWaitSync(e,n.SYNC_FLUSH_COMMANDS_BIT,0)){case n.WAIT_FAILED:r();break;case n.TIMEOUT_EXPIRED:setTimeout(s,t);break;default:i()}}setTimeout(s,t)})}function oy(n){let e=n.elements;e[2]=.5*e[2]+.5*e[3],e[6]=.5*e[6]+.5*e[7],e[10]=.5*e[10]+.5*e[11],e[14]=.5*e[14]+.5*e[15]}function ay(n){let e=n.elements;e[11]===-1?(e[10]=-e[10]-1,e[14]=-e[14]):(e[10]=-e[10],e[14]=-e[14]+1)}var ct={enabled:!0,workingColorSpace:es,spaces:{},convert:function(n,e,t){return this.enabled===!1||e===t||!e||!t||(this.spaces[e].transfer===xt&&(n.r=si(n.r),n.g=si(n.g),n.b=si(n.b)),this.spaces[e].primaries!==this.spaces[t].primaries&&(n.applyMatrix3(this.spaces[e].toXYZ),n.applyMatrix3(this.spaces[t].fromXYZ)),this.spaces[t].transfer===xt&&(n.r=Wr(n.r),n.g=Wr(n.g),n.b=Wr(n.b))),n},fromWorkingColorSpace:function(n,e){return this.convert(n,this.workingColorSpace,e)},toWorkingColorSpace:function(n,e){return this.convert(n,e,this.workingColorSpace)},getPrimaries:function(n){return this.spaces[n].primaries},getTransfer:function(n){return n===Mi?Ca:this.spaces[n].transfer},getLuminanceCoefficients:function(n,e=this.workingColorSpace){return n.fromArray(this.spaces[e].luminanceCoefficients)},define:function(n){Object.assign(this.spaces,n)},_getMatrix:function(n,e,t){return n.copy(this.spaces[e].toXYZ).multiply(this.spaces[t].fromXYZ)},_getDrawingBufferColorSpace:function(n){return this.spaces[n].outputColorSpaceConfig.drawingBufferColorSpace},_getUnpackColorSpace:function(n=this.workingColorSpace){return this.spaces[n].workingColorSpaceConfig.unpackColorSpace}};function si(n){return n<.04045?n*.0773993808:Math.pow(n*.9478672986+.0521327014,2.4)}function Wr(n){return n<.0031308?n*12.92:1.055*Math.pow(n,.41666)-.055}var Zd=[.64,.33,.3,.6,.15,.06],Kd=[.2126,.7152,.0722],Jd=[.3127,.329],jd=new et().set(.4123908,.3575843,.1804808,.212639,.7151687,.0721923,.0193308,.1191948,.9505322),Qd=new et().set(3.2409699,-1.5373832,-.4986108,-.9692436,1.8759675,.0415551,.0556301,-.203977,1.0569715);ct.define({[es]:{primaries:Zd,whitePoint:Jd,transfer:Ca,toXYZ:jd,fromXYZ:Qd,luminanceCoefficients:Kd,workingColorSpaceConfig:{unpackColorSpace:xn},outputColorSpaceConfig:{drawingBufferColorSpace:xn}},[xn]:{primaries:Zd,whitePoint:Jd,transfer:xt,toXYZ:jd,fromXYZ:Qd,luminanceCoefficients:Kd,outputColorSpaceConfig:{drawingBufferColorSpace:xn}}});var Er,gu=class{static getDataURL(e){if(/^data:/i.test(e.src)||typeof HTMLCanvasElement>"u")return e.src;let t;if(e instanceof HTMLCanvasElement)t=e;else{Er===void 0&&(Er=Ko("canvas")),Er.width=e.width,Er.height=e.height;let i=Er.getContext("2d");e instanceof ImageData?i.putImageData(e,0,0):i.drawImage(e,0,0,e.width,e.height),t=Er}return t.width>2048||t.height>2048?(console.warn("THREE.ImageUtils.getDataURL: Image converted to jpg for performance reasons",e),t.toDataURL("image/jpeg",.6)):t.toDataURL("image/png")}static sRGBToLinear(e){if(typeof HTMLImageElement<"u"&&e instanceof HTMLImageElement||typeof HTMLCanvasElement<"u"&&e instanceof HTMLCanvasElement||typeof ImageBitmap<"u"&&e instanceof ImageBitmap){let t=Ko("canvas");t.width=e.width,t.height=e.height;let i=t.getContext("2d");i.drawImage(e,0,0,e.width,e.height);let r=i.getImageData(0,0,e.width,e.height),s=r.data;for(let o=0;o<s.length;o++)s[o]=si(s[o]/255)*255;return i.putImageData(r,0,0),t}else if(e.data){let t=e.data.slice(0);for(let i=0;i<t.length;i++)t instanceof Uint8Array||t instanceof Uint8ClampedArray?t[i]=Math.floor(si(t[i]/255)*255):t[i]=si(t[i]);return{data:t,width:e.width,height:e.height}}else return console.warn("THREE.ImageUtils.sRGBToLinear(): Unsupported image type. No color space conversion applied."),e}},ly=0,Jo=class{constructor(e=null){this.isSource=!0,Object.defineProperty(this,"id",{value:ly++}),this.uuid=zn(),this.data=e,this.dataReady=!0,this.version=0}set needsUpdate(e){e===!0&&this.version++}toJSON(e){let t=e===void 0||typeof e=="string";if(!t&&e.images[this.uuid]!==void 0)return e.images[this.uuid];let i={uuid:this.uuid,url:""},r=this.data;if(r!==null){let s;if(Array.isArray(r)){s=[];for(let o=0,a=r.length;o<a;o++)r[o].isDataTexture?s.push(Ql(r[o].image)):s.push(Ql(r[o]))}else s=Ql(r);i.url=s}return t||(e.images[this.uuid]=i),i}};function Ql(n){return typeof HTMLImageElement<"u"&&n instanceof HTMLImageElement||typeof HTMLCanvasElement<"u"&&n instanceof HTMLCanvasElement||typeof ImageBitmap<"u"&&n instanceof ImageBitmap?gu.getDataURL(n):n.data?{data:Array.from(n.data),width:n.width,height:n.height,type:n.data.constructor.name}:(console.warn("THREE.Texture: Unable to serialize Texture."),{})}var cy=0,pn=class n extends Ai{constructor(e=n.DEFAULT_IMAGE,t=n.DEFAULT_MAPPING,i=er,r=er,s=kn,o=tr,a=Ln,l=oi,c=n.DEFAULT_ANISOTROPY,u=Mi){super(),this.isTexture=!0,Object.defineProperty(this,"id",{value:cy++}),this.uuid=zn(),this.name="",this.source=new Jo(e),this.mipmaps=[],this.mapping=t,this.channel=0,this.wrapS=i,this.wrapT=r,this.magFilter=s,this.minFilter=o,this.anisotropy=c,this.format=a,this.internalFormat=null,this.type=l,this.offset=new Se(0,0),this.repeat=new Se(1,1),this.center=new Se(0,0),this.rotation=0,this.matrixAutoUpdate=!0,this.matrix=new et,this.generateMipmaps=!0,this.premultiplyAlpha=!1,this.flipY=!0,this.unpackAlignment=4,this.colorSpace=u,this.userData={},this.version=0,this.onUpdate=null,this.isRenderTargetTexture=!1,this.pmremVersion=0}get image(){return this.source.data}set image(e=null){this.source.data=e}updateMatrix(){this.matrix.setUvTransform(this.offset.x,this.offset.y,this.repeat.x,this.repeat.y,this.rotation,this.center.x,this.center.y)}clone(){return new this.constructor().copy(this)}copy(e){return this.name=e.name,this.source=e.source,this.mipmaps=e.mipmaps.slice(0),this.mapping=e.mapping,this.channel=e.channel,this.wrapS=e.wrapS,this.wrapT=e.wrapT,this.magFilter=e.magFilter,this.minFilter=e.minFilter,this.anisotropy=e.anisotropy,this.format=e.format,this.internalFormat=e.internalFormat,this.type=e.type,this.offset.copy(e.offset),this.repeat.copy(e.repeat),this.center.copy(e.center),this.rotation=e.rotation,this.matrixAutoUpdate=e.matrixAutoUpdate,this.matrix.copy(e.matrix),this.generateMipmaps=e.generateMipmaps,this.premultiplyAlpha=e.premultiplyAlpha,this.flipY=e.flipY,this.unpackAlignment=e.unpackAlignment,this.colorSpace=e.colorSpace,this.userData=JSON.parse(JSON.stringify(e.userData)),this.needsUpdate=!0,this}toJSON(e){let t=e===void 0||typeof e=="string";if(!t&&e.textures[this.uuid]!==void 0)return e.textures[this.uuid];let i={metadata:{version:4.6,type:"Texture",generator:"Texture.toJSON"},uuid:this.uuid,name:this.name,image:this.source.toJSON(e).uuid,mapping:this.mapping,channel:this.channel,repeat:[this.repeat.x,this.repeat.y],offset:[this.offset.x,this.offset.y],center:[this.center.x,this.center.y],rotation:this.rotation,wrap:[this.wrapS,this.wrapT],format:this.format,internalFormat:this.internalFormat,type:this.type,colorSpace:this.colorSpace,minFilter:this.minFilter,magFilter:this.magFilter,anisotropy:this.anisotropy,flipY:this.flipY,generateMipmaps:this.generateMipmaps,premultiplyAlpha:this.premultiplyAlpha,unpackAlignment:this.unpackAlignment};return Object.keys(this.userData).length>0&&(i.userData=this.userData),t||(e.textures[this.uuid]=i),i}dispose(){this.dispatchEvent({type:"dispose"})}transformUv(e){if(this.mapping!==ip)return e;if(e.applyMatrix3(this.matrix),e.x<0||e.x>1)switch(this.wrapS){case zc:e.x=e.x-Math.floor(e.x);break;case er:e.x=e.x<0?0:1;break;case Hc:Math.abs(Math.floor(e.x)%2)===1?e.x=Math.ceil(e.x)-e.x:e.x=e.x-Math.floor(e.x);break}if(e.y<0||e.y>1)switch(this.wrapT){case zc:e.y=e.y-Math.floor(e.y);break;case er:e.y=e.y<0?0:1;break;case Hc:Math.abs(Math.floor(e.y)%2)===1?e.y=Math.ceil(e.y)-e.y:e.y=e.y-Math.floor(e.y);break}return this.flipY&&(e.y=1-e.y),e}set needsUpdate(e){e===!0&&(this.version++,this.source.needsUpdate=!0)}set needsPMREMUpdate(e){e===!0&&this.pmremVersion++}};pn.DEFAULT_IMAGE=null;pn.DEFAULT_MAPPING=ip;pn.DEFAULT_ANISOTROPY=1;var yt=class n{constructor(e=0,t=0,i=0,r=1){n.prototype.isVector4=!0,this.x=e,this.y=t,this.z=i,this.w=r}get width(){return this.z}set width(e){this.z=e}get height(){return this.w}set height(e){this.w=e}set(e,t,i,r){return this.x=e,this.y=t,this.z=i,this.w=r,this}setScalar(e){return this.x=e,this.y=e,this.z=e,this.w=e,this}setX(e){return this.x=e,this}setY(e){return this.y=e,this}setZ(e){return this.z=e,this}setW(e){return this.w=e,this}setComponent(e,t){switch(e){case 0:this.x=t;break;case 1:this.y=t;break;case 2:this.z=t;break;case 3:this.w=t;break;default:throw new Error("index is out of range: "+e)}return this}getComponent(e){switch(e){case 0:return this.x;case 1:return this.y;case 2:return this.z;case 3:return this.w;default:throw new Error("index is out of range: "+e)}}clone(){return new this.constructor(this.x,this.y,this.z,this.w)}copy(e){return this.x=e.x,this.y=e.y,this.z=e.z,this.w=e.w!==void 0?e.w:1,this}add(e){return this.x+=e.x,this.y+=e.y,this.z+=e.z,this.w+=e.w,this}addScalar(e){return this.x+=e,this.y+=e,this.z+=e,this.w+=e,this}addVectors(e,t){return this.x=e.x+t.x,this.y=e.y+t.y,this.z=e.z+t.z,this.w=e.w+t.w,this}addScaledVector(e,t){return this.x+=e.x*t,this.y+=e.y*t,this.z+=e.z*t,this.w+=e.w*t,this}sub(e){return this.x-=e.x,this.y-=e.y,this.z-=e.z,this.w-=e.w,this}subScalar(e){return this.x-=e,this.y-=e,this.z-=e,this.w-=e,this}subVectors(e,t){return this.x=e.x-t.x,this.y=e.y-t.y,this.z=e.z-t.z,this.w=e.w-t.w,this}multiply(e){return this.x*=e.x,this.y*=e.y,this.z*=e.z,this.w*=e.w,this}multiplyScalar(e){return this.x*=e,this.y*=e,this.z*=e,this.w*=e,this}applyMatrix4(e){let t=this.x,i=this.y,r=this.z,s=this.w,o=e.elements;return this.x=o[0]*t+o[4]*i+o[8]*r+o[12]*s,this.y=o[1]*t+o[5]*i+o[9]*r+o[13]*s,this.z=o[2]*t+o[6]*i+o[10]*r+o[14]*s,this.w=o[3]*t+o[7]*i+o[11]*r+o[15]*s,this}divide(e){return this.x/=e.x,this.y/=e.y,this.z/=e.z,this.w/=e.w,this}divideScalar(e){return this.multiplyScalar(1/e)}setAxisAngleFromQuaternion(e){this.w=2*Math.acos(e.w);let t=Math.sqrt(1-e.w*e.w);return t<1e-4?(this.x=1,this.y=0,this.z=0):(this.x=e.x/t,this.y=e.y/t,this.z=e.z/t),this}setAxisAngleFromRotationMatrix(e){let t,i,r,s,l=e.elements,c=l[0],u=l[4],h=l[8],d=l[1],f=l[5],g=l[9],x=l[2],m=l[6],p=l[10];if(Math.abs(u-d)<.01&&Math.abs(h-x)<.01&&Math.abs(g-m)<.01){if(Math.abs(u+d)<.1&&Math.abs(h+x)<.1&&Math.abs(g+m)<.1&&Math.abs(c+f+p-3)<.1)return this.set(1,0,0,0),this;t=Math.PI;let S=(c+1)/2,y=(f+1)/2,T=(p+1)/2,A=(u+d)/4,E=(h+x)/4,I=(g+m)/4;return S>y&&S>T?S<.01?(i=0,r=.707106781,s=.707106781):(i=Math.sqrt(S),r=A/i,s=E/i):y>T?y<.01?(i=.707106781,r=0,s=.707106781):(r=Math.sqrt(y),i=A/r,s=I/r):T<.01?(i=.707106781,r=.707106781,s=0):(s=Math.sqrt(T),i=E/s,r=I/s),this.set(i,r,s,t),this}let C=Math.sqrt((m-g)*(m-g)+(h-x)*(h-x)+(d-u)*(d-u));return Math.abs(C)<.001&&(C=1),this.x=(m-g)/C,this.y=(h-x)/C,this.z=(d-u)/C,this.w=Math.acos((c+f+p-1)/2),this}setFromMatrixPosition(e){let t=e.elements;return this.x=t[12],this.y=t[13],this.z=t[14],this.w=t[15],this}min(e){return this.x=Math.min(this.x,e.x),this.y=Math.min(this.y,e.y),this.z=Math.min(this.z,e.z),this.w=Math.min(this.w,e.w),this}max(e){return this.x=Math.max(this.x,e.x),this.y=Math.max(this.y,e.y),this.z=Math.max(this.z,e.z),this.w=Math.max(this.w,e.w),this}clamp(e,t){return this.x=Math.max(e.x,Math.min(t.x,this.x)),this.y=Math.max(e.y,Math.min(t.y,this.y)),this.z=Math.max(e.z,Math.min(t.z,this.z)),this.w=Math.max(e.w,Math.min(t.w,this.w)),this}clampScalar(e,t){return this.x=Math.max(e,Math.min(t,this.x)),this.y=Math.max(e,Math.min(t,this.y)),this.z=Math.max(e,Math.min(t,this.z)),this.w=Math.max(e,Math.min(t,this.w)),this}clampLength(e,t){let i=this.length();return this.divideScalar(i||1).multiplyScalar(Math.max(e,Math.min(t,i)))}floor(){return this.x=Math.floor(this.x),this.y=Math.floor(this.y),this.z=Math.floor(this.z),this.w=Math.floor(this.w),this}ceil(){return this.x=Math.ceil(this.x),this.y=Math.ceil(this.y),this.z=Math.ceil(this.z),this.w=Math.ceil(this.w),this}round(){return this.x=Math.round(this.x),this.y=Math.round(this.y),this.z=Math.round(this.z),this.w=Math.round(this.w),this}roundToZero(){return this.x=Math.trunc(this.x),this.y=Math.trunc(this.y),this.z=Math.trunc(this.z),this.w=Math.trunc(this.w),this}negate(){return this.x=-this.x,this.y=-this.y,this.z=-this.z,this.w=-this.w,this}dot(e){return this.x*e.x+this.y*e.y+this.z*e.z+this.w*e.w}lengthSq(){return this.x*this.x+this.y*this.y+this.z*this.z+this.w*this.w}length(){return Math.sqrt(this.x*this.x+this.y*this.y+this.z*this.z+this.w*this.w)}manhattanLength(){return Math.abs(this.x)+Math.abs(this.y)+Math.abs(this.z)+Math.abs(this.w)}normalize(){return this.divideScalar(this.length()||1)}setLength(e){return this.normalize().multiplyScalar(e)}lerp(e,t){return this.x+=(e.x-this.x)*t,this.y+=(e.y-this.y)*t,this.z+=(e.z-this.z)*t,this.w+=(e.w-this.w)*t,this}lerpVectors(e,t,i){return this.x=e.x+(t.x-e.x)*i,this.y=e.y+(t.y-e.y)*i,this.z=e.z+(t.z-e.z)*i,this.w=e.w+(t.w-e.w)*i,this}equals(e){return e.x===this.x&&e.y===this.y&&e.z===this.z&&e.w===this.w}fromArray(e,t=0){return this.x=e[t],this.y=e[t+1],this.z=e[t+2],this.w=e[t+3],this}toArray(e=[],t=0){return e[t]=this.x,e[t+1]=this.y,e[t+2]=this.z,e[t+3]=this.w,e}fromBufferAttribute(e,t){return this.x=e.getX(t),this.y=e.getY(t),this.z=e.getZ(t),this.w=e.getW(t),this}random(){return this.x=Math.random(),this.y=Math.random(),this.z=Math.random(),this.w=Math.random(),this}*[Symbol.iterator](){yield this.x,yield this.y,yield this.z,yield this.w}},xu=class extends Ai{constructor(e=1,t=1,i={}){super(),this.isRenderTarget=!0,this.width=e,this.height=t,this.depth=1,this.scissor=new yt(0,0,e,t),this.scissorTest=!1,this.viewport=new yt(0,0,e,t);let r={width:e,height:t,depth:1};i=Object.assign({generateMipmaps:!1,internalFormat:null,minFilter:kn,depthBuffer:!0,stencilBuffer:!1,resolveDepthBuffer:!0,resolveStencilBuffer:!0,depthTexture:null,samples:0,count:1},i);let s=new pn(r,i.mapping,i.wrapS,i.wrapT,i.magFilter,i.minFilter,i.format,i.type,i.anisotropy,i.colorSpace);s.flipY=!1,s.generateMipmaps=i.generateMipmaps,s.internalFormat=i.internalFormat,this.textures=[];let o=i.count;for(let a=0;a<o;a++)this.textures[a]=s.clone(),this.textures[a].isRenderTargetTexture=!0;this.depthBuffer=i.depthBuffer,this.stencilBuffer=i.stencilBuffer,this.resolveDepthBuffer=i.resolveDepthBuffer,this.resolveStencilBuffer=i.resolveStencilBuffer,this.depthTexture=i.depthTexture,this.samples=i.samples}get texture(){return this.textures[0]}set texture(e){this.textures[0]=e}setSize(e,t,i=1){if(this.width!==e||this.height!==t||this.depth!==i){this.width=e,this.height=t,this.depth=i;for(let r=0,s=this.textures.length;r<s;r++)this.textures[r].image.width=e,this.textures[r].image.height=t,this.textures[r].image.depth=i;this.dispose()}this.viewport.set(0,0,e,t),this.scissor.set(0,0,e,t)}clone(){return new this.constructor().copy(this)}copy(e){this.width=e.width,this.height=e.height,this.depth=e.depth,this.scissor.copy(e.scissor),this.scissorTest=e.scissorTest,this.viewport.copy(e.viewport),this.textures.length=0;for(let i=0,r=e.textures.length;i<r;i++)this.textures[i]=e.textures[i].clone(),this.textures[i].isRenderTargetTexture=!0;let t=Object.assign({},e.texture.image);return this.texture.source=new Jo(t),this.depthBuffer=e.depthBuffer,this.stencilBuffer=e.stencilBuffer,this.resolveDepthBuffer=e.resolveDepthBuffer,this.resolveStencilBuffer=e.resolveStencilBuffer,e.depthTexture!==null&&(this.depthTexture=e.depthTexture.clone()),this.samples=e.samples,this}dispose(){this.dispatchEvent({type:"dispose"})}},ai=class extends xu{constructor(e=1,t=1,i={}){super(e,t,i),this.isWebGLRenderTarget=!0}},jo=class extends pn{constructor(e=null,t=1,i=1,r=1){super(null),this.isDataArrayTexture=!0,this.image={data:e,width:t,height:i,depth:r},this.magFilter=fn,this.minFilter=fn,this.wrapR=er,this.generateMipmaps=!1,this.flipY=!1,this.unpackAlignment=1,this.layerUpdates=new Set}addLayerUpdate(e){this.layerUpdates.add(e)}clearLayerUpdates(){this.layerUpdates.clear()}};var yu=class extends pn{constructor(e=null,t=1,i=1,r=1){super(null),this.isData3DTexture=!0,this.image={data:e,width:t,height:i,depth:r},this.magFilter=fn,this.minFilter=fn,this.wrapR=er,this.generateMipmaps=!1,this.flipY=!1,this.unpackAlignment=1}};var Dn=class{constructor(e=0,t=0,i=0,r=1){this.isQuaternion=!0,this._x=e,this._y=t,this._z=i,this._w=r}static slerpFlat(e,t,i,r,s,o,a){let l=i[r+0],c=i[r+1],u=i[r+2],h=i[r+3],d=s[o+0],f=s[o+1],g=s[o+2],x=s[o+3];if(a===0){e[t+0]=l,e[t+1]=c,e[t+2]=u,e[t+3]=h;return}if(a===1){e[t+0]=d,e[t+1]=f,e[t+2]=g,e[t+3]=x;return}if(h!==x||l!==d||c!==f||u!==g){let m=1-a,p=l*d+c*f+u*g+h*x,C=p>=0?1:-1,S=1-p*p;if(S>Number.EPSILON){let T=Math.sqrt(S),A=Math.atan2(T,p*C);m=Math.sin(m*A)/T,a=Math.sin(a*A)/T}let y=a*C;if(l=l*m+d*y,c=c*m+f*y,u=u*m+g*y,h=h*m+x*y,m===1-a){let T=1/Math.sqrt(l*l+c*c+u*u+h*h);l*=T,c*=T,u*=T,h*=T}}e[t]=l,e[t+1]=c,e[t+2]=u,e[t+3]=h}static multiplyQuaternionsFlat(e,t,i,r,s,o){let a=i[r],l=i[r+1],c=i[r+2],u=i[r+3],h=s[o],d=s[o+1],f=s[o+2],g=s[o+3];return e[t]=a*g+u*h+l*f-c*d,e[t+1]=l*g+u*d+c*h-a*f,e[t+2]=c*g+u*f+a*d-l*h,e[t+3]=u*g-a*h-l*d-c*f,e}get x(){return this._x}set x(e){this._x=e,this._onChangeCallback()}get y(){return this._y}set y(e){this._y=e,this._onChangeCallback()}get z(){return this._z}set z(e){this._z=e,this._onChangeCallback()}get w(){return this._w}set w(e){this._w=e,this._onChangeCallback()}set(e,t,i,r){return this._x=e,this._y=t,this._z=i,this._w=r,this._onChangeCallback(),this}clone(){return new this.constructor(this._x,this._y,this._z,this._w)}copy(e){return this._x=e.x,this._y=e.y,this._z=e.z,this._w=e.w,this._onChangeCallback(),this}setFromEuler(e,t=!0){let i=e._x,r=e._y,s=e._z,o=e._order,a=Math.cos,l=Math.sin,c=a(i/2),u=a(r/2),h=a(s/2),d=l(i/2),f=l(r/2),g=l(s/2);switch(o){case"XYZ":this._x=d*u*h+c*f*g,this._y=c*f*h-d*u*g,this._z=c*u*g+d*f*h,this._w=c*u*h-d*f*g;break;case"YXZ":this._x=d*u*h+c*f*g,this._y=c*f*h-d*u*g,this._z=c*u*g-d*f*h,this._w=c*u*h+d*f*g;break;case"ZXY":this._x=d*u*h-c*f*g,this._y=c*f*h+d*u*g,this._z=c*u*g+d*f*h,this._w=c*u*h-d*f*g;break;case"ZYX":this._x=d*u*h-c*f*g,this._y=c*f*h+d*u*g,this._z=c*u*g-d*f*h,this._w=c*u*h+d*f*g;break;case"YZX":this._x=d*u*h+c*f*g,this._y=c*f*h+d*u*g,this._z=c*u*g-d*f*h,this._w=c*u*h-d*f*g;break;case"XZY":this._x=d*u*h-c*f*g,this._y=c*f*h-d*u*g,this._z=c*u*g+d*f*h,this._w=c*u*h+d*f*g;break;default:console.warn("THREE.Quaternion: .setFromEuler() encountered an unknown order: "+o)}return t===!0&&this._onChangeCallback(),this}setFromAxisAngle(e,t){let i=t/2,r=Math.sin(i);return this._x=e.x*r,this._y=e.y*r,this._z=e.z*r,this._w=Math.cos(i),this._onChangeCallback(),this}setFromRotationMatrix(e){let t=e.elements,i=t[0],r=t[4],s=t[8],o=t[1],a=t[5],l=t[9],c=t[2],u=t[6],h=t[10],d=i+a+h;if(d>0){let f=.5/Math.sqrt(d+1);this._w=.25/f,this._x=(u-l)*f,this._y=(s-c)*f,this._z=(o-r)*f}else if(i>a&&i>h){let f=2*Math.sqrt(1+i-a-h);this._w=(u-l)/f,this._x=.25*f,this._y=(r+o)/f,this._z=(s+c)/f}else if(a>h){let f=2*Math.sqrt(1+a-i-h);this._w=(s-c)/f,this._x=(r+o)/f,this._y=.25*f,this._z=(l+u)/f}else{let f=2*Math.sqrt(1+h-i-a);this._w=(o-r)/f,this._x=(s+c)/f,this._y=(l+u)/f,this._z=.25*f}return this._onChangeCallback(),this}setFromUnitVectors(e,t){let i=e.dot(t)+1;return i<Number.EPSILON?(i=0,Math.abs(e.x)>Math.abs(e.z)?(this._x=-e.y,this._y=e.x,this._z=0,this._w=i):(this._x=0,this._y=-e.z,this._z=e.y,this._w=i)):(this._x=e.y*t.z-e.z*t.y,this._y=e.z*t.x-e.x*t.z,this._z=e.x*t.y-e.y*t.x,this._w=i),this.normalize()}angleTo(e){return 2*Math.acos(Math.abs(Nt(this.dot(e),-1,1)))}rotateTowards(e,t){let i=this.angleTo(e);if(i===0)return this;let r=Math.min(1,t/i);return this.slerp(e,r),this}identity(){return this.set(0,0,0,1)}invert(){return this.conjugate()}conjugate(){return this._x*=-1,this._y*=-1,this._z*=-1,this._onChangeCallback(),this}dot(e){return this._x*e._x+this._y*e._y+this._z*e._z+this._w*e._w}lengthSq(){return this._x*this._x+this._y*this._y+this._z*this._z+this._w*this._w}length(){return Math.sqrt(this._x*this._x+this._y*this._y+this._z*this._z+this._w*this._w)}normalize(){let e=this.length();return e===0?(this._x=0,this._y=0,this._z=0,this._w=1):(e=1/e,this._x=this._x*e,this._y=this._y*e,this._z=this._z*e,this._w=this._w*e),this._onChangeCallback(),this}multiply(e){return this.multiplyQuaternions(this,e)}premultiply(e){return this.multiplyQuaternions(e,this)}multiplyQuaternions(e,t){let i=e._x,r=e._y,s=e._z,o=e._w,a=t._x,l=t._y,c=t._z,u=t._w;return this._x=i*u+o*a+r*c-s*l,this._y=r*u+o*l+s*a-i*c,this._z=s*u+o*c+i*l-r*a,this._w=o*u-i*a-r*l-s*c,this._onChangeCallback(),this}slerp(e,t){if(t===0)return this;if(t===1)return this.copy(e);let i=this._x,r=this._y,s=this._z,o=this._w,a=o*e._w+i*e._x+r*e._y+s*e._z;if(a<0?(this._w=-e._w,this._x=-e._x,this._y=-e._y,this._z=-e._z,a=-a):this.copy(e),a>=1)return this._w=o,this._x=i,this._y=r,this._z=s,this;let l=1-a*a;if(l<=Number.EPSILON){let f=1-t;return this._w=f*o+t*this._w,this._x=f*i+t*this._x,this._y=f*r+t*this._y,this._z=f*s+t*this._z,this.normalize(),this}let c=Math.sqrt(l),u=Math.atan2(c,a),h=Math.sin((1-t)*u)/c,d=Math.sin(t*u)/c;return this._w=o*h+this._w*d,this._x=i*h+this._x*d,this._y=r*h+this._y*d,this._z=s*h+this._z*d,this._onChangeCallback(),this}slerpQuaternions(e,t,i){return this.copy(e).slerp(t,i)}random(){let e=2*Math.PI*Math.random(),t=2*Math.PI*Math.random(),i=Math.random(),r=Math.sqrt(1-i),s=Math.sqrt(i);return this.set(r*Math.sin(e),r*Math.cos(e),s*Math.sin(t),s*Math.cos(t))}equals(e){return e._x===this._x&&e._y===this._y&&e._z===this._z&&e._w===this._w}fromArray(e,t=0){return this._x=e[t],this._y=e[t+1],this._z=e[t+2],this._w=e[t+3],this._onChangeCallback(),this}toArray(e=[],t=0){return e[t]=this._x,e[t+1]=this._y,e[t+2]=this._z,e[t+3]=this._w,e}fromBufferAttribute(e,t){return this._x=e.getX(t),this._y=e.getY(t),this._z=e.getZ(t),this._w=e.getW(t),this._onChangeCallback(),this}toJSON(){return this.toArray()}_onChange(e){return this._onChangeCallback=e,this}_onChangeCallback(){}*[Symbol.iterator](){yield this._x,yield this._y,yield this._z,yield this._w}},F=class n{constructor(e=0,t=0,i=0){n.prototype.isVector3=!0,this.x=e,this.y=t,this.z=i}set(e,t,i){return i===void 0&&(i=this.z),this.x=e,this.y=t,this.z=i,this}setScalar(e){return this.x=e,this.y=e,this.z=e,this}setX(e){return this.x=e,this}setY(e){return this.y=e,this}setZ(e){return this.z=e,this}setComponent(e,t){switch(e){case 0:this.x=t;break;case 1:this.y=t;break;case 2:this.z=t;break;default:throw new Error("index is out of range: "+e)}return this}getComponent(e){switch(e){case 0:return this.x;case 1:return this.y;case 2:return this.z;default:throw new Error("index is out of range: "+e)}}clone(){return new this.constructor(this.x,this.y,this.z)}copy(e){return this.x=e.x,this.y=e.y,this.z=e.z,this}add(e){return this.x+=e.x,this.y+=e.y,this.z+=e.z,this}addScalar(e){return this.x+=e,this.y+=e,this.z+=e,this}addVectors(e,t){return this.x=e.x+t.x,this.y=e.y+t.y,this.z=e.z+t.z,this}addScaledVector(e,t){return this.x+=e.x*t,this.y+=e.y*t,this.z+=e.z*t,this}sub(e){return this.x-=e.x,this.y-=e.y,this.z-=e.z,this}subScalar(e){return this.x-=e,this.y-=e,this.z-=e,this}subVectors(e,t){return this.x=e.x-t.x,this.y=e.y-t.y,this.z=e.z-t.z,this}multiply(e){return this.x*=e.x,this.y*=e.y,this.z*=e.z,this}multiplyScalar(e){return this.x*=e,this.y*=e,this.z*=e,this}multiplyVectors(e,t){return this.x=e.x*t.x,this.y=e.y*t.y,this.z=e.z*t.z,this}applyEuler(e){return this.applyQuaternion(ef.setFromEuler(e))}applyAxisAngle(e,t){return this.applyQuaternion(ef.setFromAxisAngle(e,t))}applyMatrix3(e){let t=this.x,i=this.y,r=this.z,s=e.elements;return this.x=s[0]*t+s[3]*i+s[6]*r,this.y=s[1]*t+s[4]*i+s[7]*r,this.z=s[2]*t+s[5]*i+s[8]*r,this}applyNormalMatrix(e){return this.applyMatrix3(e).normalize()}applyMatrix4(e){let t=this.x,i=this.y,r=this.z,s=e.elements,o=1/(s[3]*t+s[7]*i+s[11]*r+s[15]);return this.x=(s[0]*t+s[4]*i+s[8]*r+s[12])*o,this.y=(s[1]*t+s[5]*i+s[9]*r+s[13])*o,this.z=(s[2]*t+s[6]*i+s[10]*r+s[14])*o,this}applyQuaternion(e){let t=this.x,i=this.y,r=this.z,s=e.x,o=e.y,a=e.z,l=e.w,c=2*(o*r-a*i),u=2*(a*t-s*r),h=2*(s*i-o*t);return this.x=t+l*c+o*h-a*u,this.y=i+l*u+a*c-s*h,this.z=r+l*h+s*u-o*c,this}project(e){return this.applyMatrix4(e.matrixWorldInverse).applyMatrix4(e.projectionMatrix)}unproject(e){return this.applyMatrix4(e.projectionMatrixInverse).applyMatrix4(e.matrixWorld)}transformDirection(e){let t=this.x,i=this.y,r=this.z,s=e.elements;return this.x=s[0]*t+s[4]*i+s[8]*r,this.y=s[1]*t+s[5]*i+s[9]*r,this.z=s[2]*t+s[6]*i+s[10]*r,this.normalize()}divide(e){return this.x/=e.x,this.y/=e.y,this.z/=e.z,this}divideScalar(e){return this.multiplyScalar(1/e)}min(e){return this.x=Math.min(this.x,e.x),this.y=Math.min(this.y,e.y),this.z=Math.min(this.z,e.z),this}max(e){return this.x=Math.max(this.x,e.x),this.y=Math.max(this.y,e.y),this.z=Math.max(this.z,e.z),this}clamp(e,t){return this.x=Math.max(e.x,Math.min(t.x,this.x)),this.y=Math.max(e.y,Math.min(t.y,this.y)),this.z=Math.max(e.z,Math.min(t.z,this.z)),this}clampScalar(e,t){return this.x=Math.max(e,Math.min(t,this.x)),this.y=Math.max(e,Math.min(t,this.y)),this.z=Math.max(e,Math.min(t,this.z)),this}clampLength(e,t){let i=this.length();return this.divideScalar(i||1).multiplyScalar(Math.max(e,Math.min(t,i)))}floor(){return this.x=Math.floor(this.x),this.y=Math.floor(this.y),this.z=Math.floor(this.z),this}ceil(){return this.x=Math.ceil(this.x),this.y=Math.ceil(this.y),this.z=Math.ceil(this.z),this}round(){return this.x=Math.round(this.x),this.y=Math.round(this.y),this.z=Math.round(this.z),this}roundToZero(){return this.x=Math.trunc(this.x),this.y=Math.trunc(this.y),this.z=Math.trunc(this.z),this}negate(){return this.x=-this.x,this.y=-this.y,this.z=-this.z,this}dot(e){return this.x*e.x+this.y*e.y+this.z*e.z}lengthSq(){return this.x*this.x+this.y*this.y+this.z*this.z}length(){return Math.sqrt(this.x*this.x+this.y*this.y+this.z*this.z)}manhattanLength(){return Math.abs(this.x)+Math.abs(this.y)+Math.abs(this.z)}normalize(){return this.divideScalar(this.length()||1)}setLength(e){return this.normalize().multiplyScalar(e)}lerp(e,t){return this.x+=(e.x-this.x)*t,this.y+=(e.y-this.y)*t,this.z+=(e.z-this.z)*t,this}lerpVectors(e,t,i){return this.x=e.x+(t.x-e.x)*i,this.y=e.y+(t.y-e.y)*i,this.z=e.z+(t.z-e.z)*i,this}cross(e){return this.crossVectors(this,e)}crossVectors(e,t){let i=e.x,r=e.y,s=e.z,o=t.x,a=t.y,l=t.z;return this.x=r*l-s*a,this.y=s*o-i*l,this.z=i*a-r*o,this}projectOnVector(e){let t=e.lengthSq();if(t===0)return this.set(0,0,0);let i=e.dot(this)/t;return this.copy(e).multiplyScalar(i)}projectOnPlane(e){return ec.copy(this).projectOnVector(e),this.sub(ec)}reflect(e){return this.sub(ec.copy(e).multiplyScalar(2*this.dot(e)))}angleTo(e){let t=Math.sqrt(this.lengthSq()*e.lengthSq());if(t===0)return Math.PI/2;let i=this.dot(e)/t;return Math.acos(Nt(i,-1,1))}distanceTo(e){return Math.sqrt(this.distanceToSquared(e))}distanceToSquared(e){let t=this.x-e.x,i=this.y-e.y,r=this.z-e.z;return t*t+i*i+r*r}manhattanDistanceTo(e){return Math.abs(this.x-e.x)+Math.abs(this.y-e.y)+Math.abs(this.z-e.z)}setFromSpherical(e){return this.setFromSphericalCoords(e.radius,e.phi,e.theta)}setFromSphericalCoords(e,t,i){let r=Math.sin(t)*e;return this.x=r*Math.sin(i),this.y=Math.cos(t)*e,this.z=r*Math.cos(i),this}setFromCylindrical(e){return this.setFromCylindricalCoords(e.radius,e.theta,e.y)}setFromCylindricalCoords(e,t,i){return this.x=e*Math.sin(t),this.y=i,this.z=e*Math.cos(t),this}setFromMatrixPosition(e){let t=e.elements;return this.x=t[12],this.y=t[13],this.z=t[14],this}setFromMatrixScale(e){let t=this.setFromMatrixColumn(e,0).length(),i=this.setFromMatrixColumn(e,1).length(),r=this.setFromMatrixColumn(e,2).length();return this.x=t,this.y=i,this.z=r,this}setFromMatrixColumn(e,t){return this.fromArray(e.elements,t*4)}setFromMatrix3Column(e,t){return this.fromArray(e.elements,t*3)}setFromEuler(e){return this.x=e._x,this.y=e._y,this.z=e._z,this}setFromColor(e){return this.x=e.r,this.y=e.g,this.z=e.b,this}equals(e){return e.x===this.x&&e.y===this.y&&e.z===this.z}fromArray(e,t=0){return this.x=e[t],this.y=e[t+1],this.z=e[t+2],this}toArray(e=[],t=0){return e[t]=this.x,e[t+1]=this.y,e[t+2]=this.z,e}fromBufferAttribute(e,t){return this.x=e.getX(t),this.y=e.getY(t),this.z=e.getZ(t),this}random(){return this.x=Math.random(),this.y=Math.random(),this.z=Math.random(),this}randomDirection(){let e=Math.random()*Math.PI*2,t=Math.random()*2-1,i=Math.sqrt(1-t*t);return this.x=i*Math.cos(e),this.y=t,this.z=i*Math.sin(e),this}*[Symbol.iterator](){yield this.x,yield this.y,yield this.z}},ec=new F,ef=new Dn,an=class{constructor(e=new F(1/0,1/0,1/0),t=new F(-1/0,-1/0,-1/0)){this.isBox3=!0,this.min=e,this.max=t}set(e,t){return this.min.copy(e),this.max.copy(t),this}setFromArray(e){this.makeEmpty();for(let t=0,i=e.length;t<i;t+=3)this.expandByPoint(Rn.fromArray(e,t));return this}setFromBufferAttribute(e){this.makeEmpty();for(let t=0,i=e.count;t<i;t++)this.expandByPoint(Rn.fromBufferAttribute(e,t));return this}setFromPoints(e){this.makeEmpty();for(let t=0,i=e.length;t<i;t++)this.expandByPoint(e[t]);return this}setFromCenterAndSize(e,t){let i=Rn.copy(t).multiplyScalar(.5);return this.min.copy(e).sub(i),this.max.copy(e).add(i),this}setFromObject(e,t=!1){return this.makeEmpty(),this.expandByObject(e,t)}clone(){return new this.constructor().copy(this)}copy(e){return this.min.copy(e.min),this.max.copy(e.max),this}makeEmpty(){return this.min.x=this.min.y=this.min.z=1/0,this.max.x=this.max.y=this.max.z=-1/0,this}isEmpty(){return this.max.x<this.min.x||this.max.y<this.min.y||this.max.z<this.min.z}getCenter(e){return this.isEmpty()?e.set(0,0,0):e.addVectors(this.min,this.max).multiplyScalar(.5)}getSize(e){return this.isEmpty()?e.set(0,0,0):e.subVectors(this.max,this.min)}expandByPoint(e){return this.min.min(e),this.max.max(e),this}expandByVector(e){return this.min.sub(e),this.max.add(e),this}expandByScalar(e){return this.min.addScalar(-e),this.max.addScalar(e),this}expandByObject(e,t=!1){e.updateWorldMatrix(!1,!1);let i=e.geometry;if(i!==void 0){let s=i.getAttribute("position");if(t===!0&&s!==void 0&&e.isInstancedMesh!==!0)for(let o=0,a=s.count;o<a;o++)e.isMesh===!0?e.getVertexPosition(o,Rn):Rn.fromBufferAttribute(s,o),Rn.applyMatrix4(e.matrixWorld),this.expandByPoint(Rn);else e.boundingBox!==void 0?(e.boundingBox===null&&e.computeBoundingBox(),mo.copy(e.boundingBox)):(i.boundingBox===null&&i.computeBoundingBox(),mo.copy(i.boundingBox)),mo.applyMatrix4(e.matrixWorld),this.union(mo)}let r=e.children;for(let s=0,o=r.length;s<o;s++)this.expandByObject(r[s],t);return this}containsPoint(e){return e.x>=this.min.x&&e.x<=this.max.x&&e.y>=this.min.y&&e.y<=this.max.y&&e.z>=this.min.z&&e.z<=this.max.z}containsBox(e){return this.min.x<=e.min.x&&e.max.x<=this.max.x&&this.min.y<=e.min.y&&e.max.y<=this.max.y&&this.min.z<=e.min.z&&e.max.z<=this.max.z}getParameter(e,t){return t.set((e.x-this.min.x)/(this.max.x-this.min.x),(e.y-this.min.y)/(this.max.y-this.min.y),(e.z-this.min.z)/(this.max.z-this.min.z))}intersectsBox(e){return e.max.x>=this.min.x&&e.min.x<=this.max.x&&e.max.y>=this.min.y&&e.min.y<=this.max.y&&e.max.z>=this.min.z&&e.min.z<=this.max.z}intersectsSphere(e){return this.clampPoint(e.center,Rn),Rn.distanceToSquared(e.center)<=e.radius*e.radius}intersectsPlane(e){let t,i;return e.normal.x>0?(t=e.normal.x*this.min.x,i=e.normal.x*this.max.x):(t=e.normal.x*this.max.x,i=e.normal.x*this.min.x),e.normal.y>0?(t+=e.normal.y*this.min.y,i+=e.normal.y*this.max.y):(t+=e.normal.y*this.max.y,i+=e.normal.y*this.min.y),e.normal.z>0?(t+=e.normal.z*this.min.z,i+=e.normal.z*this.max.z):(t+=e.normal.z*this.max.z,i+=e.normal.z*this.min.z),t<=-e.constant&&i>=-e.constant}intersectsTriangle(e){if(this.isEmpty())return!1;this.getCenter(ys),go.subVectors(this.max,ys),Ar.subVectors(e.a,ys),Tr.subVectors(e.b,ys),Rr.subVectors(e.c,ys),gi.subVectors(Tr,Ar),xi.subVectors(Rr,Tr),Wi.subVectors(Ar,Rr);let t=[0,-gi.z,gi.y,0,-xi.z,xi.y,0,-Wi.z,Wi.y,gi.z,0,-gi.x,xi.z,0,-xi.x,Wi.z,0,-Wi.x,-gi.y,gi.x,0,-xi.y,xi.x,0,-Wi.y,Wi.x,0];return!tc(t,Ar,Tr,Rr,go)||(t=[1,0,0,0,1,0,0,0,1],!tc(t,Ar,Tr,Rr,go))?!1:(xo.crossVectors(gi,xi),t=[xo.x,xo.y,xo.z],tc(t,Ar,Tr,Rr,go))}clampPoint(e,t){return t.copy(e).clamp(this.min,this.max)}distanceToPoint(e){return this.clampPoint(e,Rn).distanceTo(e)}getBoundingSphere(e){return this.isEmpty()?e.makeEmpty():(this.getCenter(e.center),e.radius=this.getSize(Rn).length()*.5),e}intersect(e){return this.min.max(e.min),this.max.min(e.max),this.isEmpty()&&this.makeEmpty(),this}union(e){return this.min.min(e.min),this.max.max(e.max),this}applyMatrix4(e){return this.isEmpty()?this:(Kn[0].set(this.min.x,this.min.y,this.min.z).applyMatrix4(e),Kn[1].set(this.min.x,this.min.y,this.max.z).applyMatrix4(e),Kn[2].set(this.min.x,this.max.y,this.min.z).applyMatrix4(e),Kn[3].set(this.min.x,this.max.y,this.max.z).applyMatrix4(e),Kn[4].set(this.max.x,this.min.y,this.min.z).applyMatrix4(e),Kn[5].set(this.max.x,this.min.y,this.max.z).applyMatrix4(e),Kn[6].set(this.max.x,this.max.y,this.min.z).applyMatrix4(e),Kn[7].set(this.max.x,this.max.y,this.max.z).applyMatrix4(e),this.setFromPoints(Kn),this)}translate(e){return this.min.add(e),this.max.add(e),this}equals(e){return e.min.equals(this.min)&&e.max.equals(this.max)}},Kn=[new F,new F,new F,new F,new F,new F,new F,new F],Rn=new F,mo=new an,Ar=new F,Tr=new F,Rr=new F,gi=new F,xi=new F,Wi=new F,ys=new F,go=new F,xo=new F,Xi=new F;function tc(n,e,t,i,r){for(let s=0,o=n.length-3;s<=o;s+=3){Xi.fromArray(n,s);let a=r.x*Math.abs(Xi.x)+r.y*Math.abs(Xi.y)+r.z*Math.abs(Xi.z),l=e.dot(Xi),c=t.dot(Xi),u=i.dot(Xi);if(Math.max(-Math.max(l,c,u),Math.min(l,c,u))>a)return!1}return!0}var uy=new an,_s=new F,nc=new F,yn=class{constructor(e=new F,t=-1){this.isSphere=!0,this.center=e,this.radius=t}set(e,t){return this.center.copy(e),this.radius=t,this}setFromPoints(e,t){let i=this.center;t!==void 0?i.copy(t):uy.setFromPoints(e).getCenter(i);let r=0;for(let s=0,o=e.length;s<o;s++)r=Math.max(r,i.distanceToSquared(e[s]));return this.radius=Math.sqrt(r),this}copy(e){return this.center.copy(e.center),this.radius=e.radius,this}isEmpty(){return this.radius<0}makeEmpty(){return this.center.set(0,0,0),this.radius=-1,this}containsPoint(e){return e.distanceToSquared(this.center)<=this.radius*this.radius}distanceToPoint(e){return e.distanceTo(this.center)-this.radius}intersectsSphere(e){let t=this.radius+e.radius;return e.center.distanceToSquared(this.center)<=t*t}intersectsBox(e){return e.intersectsSphere(this)}intersectsPlane(e){return Math.abs(e.distanceToPoint(this.center))<=this.radius}clampPoint(e,t){let i=this.center.distanceToSquared(e);return t.copy(e),i>this.radius*this.radius&&(t.sub(this.center).normalize(),t.multiplyScalar(this.radius).add(this.center)),t}getBoundingBox(e){return this.isEmpty()?(e.makeEmpty(),e):(e.set(this.center,this.center),e.expandByScalar(this.radius),e)}applyMatrix4(e){return this.center.applyMatrix4(e),this.radius=this.radius*e.getMaxScaleOnAxis(),this}translate(e){return this.center.add(e),this}expandByPoint(e){if(this.isEmpty())return this.center.copy(e),this.radius=0,this;_s.subVectors(e,this.center);let t=_s.lengthSq();if(t>this.radius*this.radius){let i=Math.sqrt(t),r=(i-this.radius)*.5;this.center.addScaledVector(_s,r/i),this.radius+=r}return this}union(e){return e.isEmpty()?this:this.isEmpty()?(this.copy(e),this):(this.center.equals(e.center)===!0?this.radius=Math.max(this.radius,e.radius):(nc.subVectors(e.center,this.center).setLength(e.radius),this.expandByPoint(_s.copy(e.center).add(nc)),this.expandByPoint(_s.copy(e.center).sub(nc))),this)}equals(e){return e.center.equals(this.center)&&e.radius===this.radius}clone(){return new this.constructor().copy(this)}},Jn=new F,ic=new F,yo=new F,yi=new F,rc=new F,_o=new F,sc=new F,Us=class{constructor(e=new F,t=new F(0,0,-1)){this.origin=e,this.direction=t}set(e,t){return this.origin.copy(e),this.direction.copy(t),this}copy(e){return this.origin.copy(e.origin),this.direction.copy(e.direction),this}at(e,t){return t.copy(this.origin).addScaledVector(this.direction,e)}lookAt(e){return this.direction.copy(e).sub(this.origin).normalize(),this}recast(e){return this.origin.copy(this.at(e,Jn)),this}closestPointToPoint(e,t){t.subVectors(e,this.origin);let i=t.dot(this.direction);return i<0?t.copy(this.origin):t.copy(this.origin).addScaledVector(this.direction,i)}distanceToPoint(e){return Math.sqrt(this.distanceSqToPoint(e))}distanceSqToPoint(e){let t=Jn.subVectors(e,this.origin).dot(this.direction);return t<0?this.origin.distanceToSquared(e):(Jn.copy(this.origin).addScaledVector(this.direction,t),Jn.distanceToSquared(e))}distanceSqToSegment(e,t,i,r){ic.copy(e).add(t).multiplyScalar(.5),yo.copy(t).sub(e).normalize(),yi.copy(this.origin).sub(ic);let s=e.distanceTo(t)*.5,o=-this.direction.dot(yo),a=yi.dot(this.direction),l=-yi.dot(yo),c=yi.lengthSq(),u=Math.abs(1-o*o),h,d,f,g;if(u>0)if(h=o*l-a,d=o*a-l,g=s*u,h>=0)if(d>=-g)if(d<=g){let x=1/u;h*=x,d*=x,f=h*(h+o*d+2*a)+d*(o*h+d+2*l)+c}else d=s,h=Math.max(0,-(o*d+a)),f=-h*h+d*(d+2*l)+c;else d=-s,h=Math.max(0,-(o*d+a)),f=-h*h+d*(d+2*l)+c;else d<=-g?(h=Math.max(0,-(-o*s+a)),d=h>0?-s:Math.min(Math.max(-s,-l),s),f=-h*h+d*(d+2*l)+c):d<=g?(h=0,d=Math.min(Math.max(-s,-l),s),f=d*(d+2*l)+c):(h=Math.max(0,-(o*s+a)),d=h>0?s:Math.min(Math.max(-s,-l),s),f=-h*h+d*(d+2*l)+c);else d=o>0?-s:s,h=Math.max(0,-(o*d+a)),f=-h*h+d*(d+2*l)+c;return i&&i.copy(this.origin).addScaledVector(this.direction,h),r&&r.copy(ic).addScaledVector(yo,d),f}intersectSphere(e,t){Jn.subVectors(e.center,this.origin);let i=Jn.dot(this.direction),r=Jn.dot(Jn)-i*i,s=e.radius*e.radius;if(r>s)return null;let o=Math.sqrt(s-r),a=i-o,l=i+o;return l<0?null:a<0?this.at(l,t):this.at(a,t)}intersectsSphere(e){return this.distanceSqToPoint(e.center)<=e.radius*e.radius}distanceToPlane(e){let t=e.normal.dot(this.direction);if(t===0)return e.distanceToPoint(this.origin)===0?0:null;let i=-(this.origin.dot(e.normal)+e.constant)/t;return i>=0?i:null}intersectPlane(e,t){let i=this.distanceToPlane(e);return i===null?null:this.at(i,t)}intersectsPlane(e){let t=e.distanceToPoint(this.origin);return t===0||e.normal.dot(this.direction)*t<0}intersectBox(e,t){let i,r,s,o,a,l,c=1/this.direction.x,u=1/this.direction.y,h=1/this.direction.z,d=this.origin;return c>=0?(i=(e.min.x-d.x)*c,r=(e.max.x-d.x)*c):(i=(e.max.x-d.x)*c,r=(e.min.x-d.x)*c),u>=0?(s=(e.min.y-d.y)*u,o=(e.max.y-d.y)*u):(s=(e.max.y-d.y)*u,o=(e.min.y-d.y)*u),i>o||s>r||((s>i||isNaN(i))&&(i=s),(o<r||isNaN(r))&&(r=o),h>=0?(a=(e.min.z-d.z)*h,l=(e.max.z-d.z)*h):(a=(e.max.z-d.z)*h,l=(e.min.z-d.z)*h),i>l||a>r)||((a>i||i!==i)&&(i=a),(l<r||r!==r)&&(r=l),r<0)?null:this.at(i>=0?i:r,t)}intersectsBox(e){return this.intersectBox(e,Jn)!==null}intersectTriangle(e,t,i,r,s){rc.subVectors(t,e),_o.subVectors(i,e),sc.crossVectors(rc,_o);let o=this.direction.dot(sc),a;if(o>0){if(r)return null;a=1}else if(o<0)a=-1,o=-o;else return null;yi.subVectors(this.origin,e);let l=a*this.direction.dot(_o.crossVectors(yi,_o));if(l<0)return null;let c=a*this.direction.dot(rc.cross(yi));if(c<0||l+c>o)return null;let u=-a*yi.dot(sc);return u<0?null:this.at(u/o,s)}applyMatrix4(e){return this.origin.applyMatrix4(e),this.direction.transformDirection(e),this}equals(e){return e.origin.equals(this.origin)&&e.direction.equals(this.direction)}clone(){return new this.constructor().copy(this)}},at=class n{constructor(e,t,i,r,s,o,a,l,c,u,h,d,f,g,x,m){n.prototype.isMatrix4=!0,this.elements=[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],e!==void 0&&this.set(e,t,i,r,s,o,a,l,c,u,h,d,f,g,x,m)}set(e,t,i,r,s,o,a,l,c,u,h,d,f,g,x,m){let p=this.elements;return p[0]=e,p[4]=t,p[8]=i,p[12]=r,p[1]=s,p[5]=o,p[9]=a,p[13]=l,p[2]=c,p[6]=u,p[10]=h,p[14]=d,p[3]=f,p[7]=g,p[11]=x,p[15]=m,this}identity(){return this.set(1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1),this}clone(){return new n().fromArray(this.elements)}copy(e){let t=this.elements,i=e.elements;return t[0]=i[0],t[1]=i[1],t[2]=i[2],t[3]=i[3],t[4]=i[4],t[5]=i[5],t[6]=i[6],t[7]=i[7],t[8]=i[8],t[9]=i[9],t[10]=i[10],t[11]=i[11],t[12]=i[12],t[13]=i[13],t[14]=i[14],t[15]=i[15],this}copyPosition(e){let t=this.elements,i=e.elements;return t[12]=i[12],t[13]=i[13],t[14]=i[14],this}setFromMatrix3(e){let t=e.elements;return this.set(t[0],t[3],t[6],0,t[1],t[4],t[7],0,t[2],t[5],t[8],0,0,0,0,1),this}extractBasis(e,t,i){return e.setFromMatrixColumn(this,0),t.setFromMatrixColumn(this,1),i.setFromMatrixColumn(this,2),this}makeBasis(e,t,i){return this.set(e.x,t.x,i.x,0,e.y,t.y,i.y,0,e.z,t.z,i.z,0,0,0,0,1),this}extractRotation(e){let t=this.elements,i=e.elements,r=1/Cr.setFromMatrixColumn(e,0).length(),s=1/Cr.setFromMatrixColumn(e,1).length(),o=1/Cr.setFromMatrixColumn(e,2).length();return t[0]=i[0]*r,t[1]=i[1]*r,t[2]=i[2]*r,t[3]=0,t[4]=i[4]*s,t[5]=i[5]*s,t[6]=i[6]*s,t[7]=0,t[8]=i[8]*o,t[9]=i[9]*o,t[10]=i[10]*o,t[11]=0,t[12]=0,t[13]=0,t[14]=0,t[15]=1,this}makeRotationFromEuler(e){let t=this.elements,i=e.x,r=e.y,s=e.z,o=Math.cos(i),a=Math.sin(i),l=Math.cos(r),c=Math.sin(r),u=Math.cos(s),h=Math.sin(s);if(e.order==="XYZ"){let d=o*u,f=o*h,g=a*u,x=a*h;t[0]=l*u,t[4]=-l*h,t[8]=c,t[1]=f+g*c,t[5]=d-x*c,t[9]=-a*l,t[2]=x-d*c,t[6]=g+f*c,t[10]=o*l}else if(e.order==="YXZ"){let d=l*u,f=l*h,g=c*u,x=c*h;t[0]=d+x*a,t[4]=g*a-f,t[8]=o*c,t[1]=o*h,t[5]=o*u,t[9]=-a,t[2]=f*a-g,t[6]=x+d*a,t[10]=o*l}else if(e.order==="ZXY"){let d=l*u,f=l*h,g=c*u,x=c*h;t[0]=d-x*a,t[4]=-o*h,t[8]=g+f*a,t[1]=f+g*a,t[5]=o*u,t[9]=x-d*a,t[2]=-o*c,t[6]=a,t[10]=o*l}else if(e.order==="ZYX"){let d=o*u,f=o*h,g=a*u,x=a*h;t[0]=l*u,t[4]=g*c-f,t[8]=d*c+x,t[1]=l*h,t[5]=x*c+d,t[9]=f*c-g,t[2]=-c,t[6]=a*l,t[10]=o*l}else if(e.order==="YZX"){let d=o*l,f=o*c,g=a*l,x=a*c;t[0]=l*u,t[4]=x-d*h,t[8]=g*h+f,t[1]=h,t[5]=o*u,t[9]=-a*u,t[2]=-c*u,t[6]=f*h+g,t[10]=d-x*h}else if(e.order==="XZY"){let d=o*l,f=o*c,g=a*l,x=a*c;t[0]=l*u,t[4]=-h,t[8]=c*u,t[1]=d*h+x,t[5]=o*u,t[9]=f*h-g,t[2]=g*h-f,t[6]=a*u,t[10]=x*h+d}return t[3]=0,t[7]=0,t[11]=0,t[12]=0,t[13]=0,t[14]=0,t[15]=1,this}makeRotationFromQuaternion(e){return this.compose(hy,e,dy)}lookAt(e,t,i){let r=this.elements;return un.subVectors(e,t),un.lengthSq()===0&&(un.z=1),un.normalize(),_i.crossVectors(i,un),_i.lengthSq()===0&&(Math.abs(i.z)===1?un.x+=1e-4:un.z+=1e-4,un.normalize(),_i.crossVectors(i,un)),_i.normalize(),vo.crossVectors(un,_i),r[0]=_i.x,r[4]=vo.x,r[8]=un.x,r[1]=_i.y,r[5]=vo.y,r[9]=un.y,r[2]=_i.z,r[6]=vo.z,r[10]=un.z,this}multiply(e){return this.multiplyMatrices(this,e)}premultiply(e){return this.multiplyMatrices(e,this)}multiplyMatrices(e,t){let i=e.elements,r=t.elements,s=this.elements,o=i[0],a=i[4],l=i[8],c=i[12],u=i[1],h=i[5],d=i[9],f=i[13],g=i[2],x=i[6],m=i[10],p=i[14],C=i[3],S=i[7],y=i[11],T=i[15],A=r[0],E=r[4],I=r[8],w=r[12],_=r[1],P=r[5],B=r[9],H=r[13],W=r[2],J=r[6],q=r[10],ne=r[14],$=r[3],fe=r[7],we=r[11],Ce=r[15];return s[0]=o*A+a*_+l*W+c*$,s[4]=o*E+a*P+l*J+c*fe,s[8]=o*I+a*B+l*q+c*we,s[12]=o*w+a*H+l*ne+c*Ce,s[1]=u*A+h*_+d*W+f*$,s[5]=u*E+h*P+d*J+f*fe,s[9]=u*I+h*B+d*q+f*we,s[13]=u*w+h*H+d*ne+f*Ce,s[2]=g*A+x*_+m*W+p*$,s[6]=g*E+x*P+m*J+p*fe,s[10]=g*I+x*B+m*q+p*we,s[14]=g*w+x*H+m*ne+p*Ce,s[3]=C*A+S*_+y*W+T*$,s[7]=C*E+S*P+y*J+T*fe,s[11]=C*I+S*B+y*q+T*we,s[15]=C*w+S*H+y*ne+T*Ce,this}multiplyScalar(e){let t=this.elements;return t[0]*=e,t[4]*=e,t[8]*=e,t[12]*=e,t[1]*=e,t[5]*=e,t[9]*=e,t[13]*=e,t[2]*=e,t[6]*=e,t[10]*=e,t[14]*=e,t[3]*=e,t[7]*=e,t[11]*=e,t[15]*=e,this}determinant(){let e=this.elements,t=e[0],i=e[4],r=e[8],s=e[12],o=e[1],a=e[5],l=e[9],c=e[13],u=e[2],h=e[6],d=e[10],f=e[14],g=e[3],x=e[7],m=e[11],p=e[15];return g*(+s*l*h-r*c*h-s*a*d+i*c*d+r*a*f-i*l*f)+x*(+t*l*f-t*c*d+s*o*d-r*o*f+r*c*u-s*l*u)+m*(+t*c*h-t*a*f-s*o*h+i*o*f+s*a*u-i*c*u)+p*(-r*a*u-t*l*h+t*a*d+r*o*h-i*o*d+i*l*u)}transpose(){let e=this.elements,t;return t=e[1],e[1]=e[4],e[4]=t,t=e[2],e[2]=e[8],e[8]=t,t=e[6],e[6]=e[9],e[9]=t,t=e[3],e[3]=e[12],e[12]=t,t=e[7],e[7]=e[13],e[13]=t,t=e[11],e[11]=e[14],e[14]=t,this}setPosition(e,t,i){let r=this.elements;return e.isVector3?(r[12]=e.x,r[13]=e.y,r[14]=e.z):(r[12]=e,r[13]=t,r[14]=i),this}invert(){let e=this.elements,t=e[0],i=e[1],r=e[2],s=e[3],o=e[4],a=e[5],l=e[6],c=e[7],u=e[8],h=e[9],d=e[10],f=e[11],g=e[12],x=e[13],m=e[14],p=e[15],C=h*m*c-x*d*c+x*l*f-a*m*f-h*l*p+a*d*p,S=g*d*c-u*m*c-g*l*f+o*m*f+u*l*p-o*d*p,y=u*x*c-g*h*c+g*a*f-o*x*f-u*a*p+o*h*p,T=g*h*l-u*x*l-g*a*d+o*x*d+u*a*m-o*h*m,A=t*C+i*S+r*y+s*T;if(A===0)return this.set(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0);let E=1/A;return e[0]=C*E,e[1]=(x*d*s-h*m*s-x*r*f+i*m*f+h*r*p-i*d*p)*E,e[2]=(a*m*s-x*l*s+x*r*c-i*m*c-a*r*p+i*l*p)*E,e[3]=(h*l*s-a*d*s-h*r*c+i*d*c+a*r*f-i*l*f)*E,e[4]=S*E,e[5]=(u*m*s-g*d*s+g*r*f-t*m*f-u*r*p+t*d*p)*E,e[6]=(g*l*s-o*m*s-g*r*c+t*m*c+o*r*p-t*l*p)*E,e[7]=(o*d*s-u*l*s+u*r*c-t*d*c-o*r*f+t*l*f)*E,e[8]=y*E,e[9]=(g*h*s-u*x*s-g*i*f+t*x*f+u*i*p-t*h*p)*E,e[10]=(o*x*s-g*a*s+g*i*c-t*x*c-o*i*p+t*a*p)*E,e[11]=(u*a*s-o*h*s-u*i*c+t*h*c+o*i*f-t*a*f)*E,e[12]=T*E,e[13]=(u*x*r-g*h*r+g*i*d-t*x*d-u*i*m+t*h*m)*E,e[14]=(g*a*r-o*x*r-g*i*l+t*x*l+o*i*m-t*a*m)*E,e[15]=(o*h*r-u*a*r+u*i*l-t*h*l-o*i*d+t*a*d)*E,this}scale(e){let t=this.elements,i=e.x,r=e.y,s=e.z;return t[0]*=i,t[4]*=r,t[8]*=s,t[1]*=i,t[5]*=r,t[9]*=s,t[2]*=i,t[6]*=r,t[10]*=s,t[3]*=i,t[7]*=r,t[11]*=s,this}getMaxScaleOnAxis(){let e=this.elements,t=e[0]*e[0]+e[1]*e[1]+e[2]*e[2],i=e[4]*e[4]+e[5]*e[5]+e[6]*e[6],r=e[8]*e[8]+e[9]*e[9]+e[10]*e[10];return Math.sqrt(Math.max(t,i,r))}makeTranslation(e,t,i){return e.isVector3?this.set(1,0,0,e.x,0,1,0,e.y,0,0,1,e.z,0,0,0,1):this.set(1,0,0,e,0,1,0,t,0,0,1,i,0,0,0,1),this}makeRotationX(e){let t=Math.cos(e),i=Math.sin(e);return this.set(1,0,0,0,0,t,-i,0,0,i,t,0,0,0,0,1),this}makeRotationY(e){let t=Math.cos(e),i=Math.sin(e);return this.set(t,0,i,0,0,1,0,0,-i,0,t,0,0,0,0,1),this}makeRotationZ(e){let t=Math.cos(e),i=Math.sin(e);return this.set(t,-i,0,0,i,t,0,0,0,0,1,0,0,0,0,1),this}makeRotationAxis(e,t){let i=Math.cos(t),r=Math.sin(t),s=1-i,o=e.x,a=e.y,l=e.z,c=s*o,u=s*a;return this.set(c*o+i,c*a-r*l,c*l+r*a,0,c*a+r*l,u*a+i,u*l-r*o,0,c*l-r*a,u*l+r*o,s*l*l+i,0,0,0,0,1),this}makeScale(e,t,i){return this.set(e,0,0,0,0,t,0,0,0,0,i,0,0,0,0,1),this}makeShear(e,t,i,r,s,o){return this.set(1,i,s,0,e,1,o,0,t,r,1,0,0,0,0,1),this}compose(e,t,i){let r=this.elements,s=t._x,o=t._y,a=t._z,l=t._w,c=s+s,u=o+o,h=a+a,d=s*c,f=s*u,g=s*h,x=o*u,m=o*h,p=a*h,C=l*c,S=l*u,y=l*h,T=i.x,A=i.y,E=i.z;return r[0]=(1-(x+p))*T,r[1]=(f+y)*T,r[2]=(g-S)*T,r[3]=0,r[4]=(f-y)*A,r[5]=(1-(d+p))*A,r[6]=(m+C)*A,r[7]=0,r[8]=(g+S)*E,r[9]=(m-C)*E,r[10]=(1-(d+x))*E,r[11]=0,r[12]=e.x,r[13]=e.y,r[14]=e.z,r[15]=1,this}decompose(e,t,i){let r=this.elements,s=Cr.set(r[0],r[1],r[2]).length(),o=Cr.set(r[4],r[5],r[6]).length(),a=Cr.set(r[8],r[9],r[10]).length();this.determinant()<0&&(s=-s),e.x=r[12],e.y=r[13],e.z=r[14],Cn.copy(this);let c=1/s,u=1/o,h=1/a;return Cn.elements[0]*=c,Cn.elements[1]*=c,Cn.elements[2]*=c,Cn.elements[4]*=u,Cn.elements[5]*=u,Cn.elements[6]*=u,Cn.elements[8]*=h,Cn.elements[9]*=h,Cn.elements[10]*=h,t.setFromRotationMatrix(Cn),i.x=s,i.y=o,i.z=a,this}makePerspective(e,t,i,r,s,o,a=ri){let l=this.elements,c=2*s/(t-e),u=2*s/(i-r),h=(t+e)/(t-e),d=(i+r)/(i-r),f,g;if(a===ri)f=-(o+s)/(o-s),g=-2*o*s/(o-s);else if(a===Zo)f=-o/(o-s),g=-o*s/(o-s);else throw new Error("THREE.Matrix4.makePerspective(): Invalid coordinate system: "+a);return l[0]=c,l[4]=0,l[8]=h,l[12]=0,l[1]=0,l[5]=u,l[9]=d,l[13]=0,l[2]=0,l[6]=0,l[10]=f,l[14]=g,l[3]=0,l[7]=0,l[11]=-1,l[15]=0,this}makeOrthographic(e,t,i,r,s,o,a=ri){let l=this.elements,c=1/(t-e),u=1/(i-r),h=1/(o-s),d=(t+e)*c,f=(i+r)*u,g,x;if(a===ri)g=(o+s)*h,x=-2*h;else if(a===Zo)g=s*h,x=-1*h;else throw new Error("THREE.Matrix4.makeOrthographic(): Invalid coordinate system: "+a);return l[0]=2*c,l[4]=0,l[8]=0,l[12]=-d,l[1]=0,l[5]=2*u,l[9]=0,l[13]=-f,l[2]=0,l[6]=0,l[10]=x,l[14]=-g,l[3]=0,l[7]=0,l[11]=0,l[15]=1,this}equals(e){let t=this.elements,i=e.elements;for(let r=0;r<16;r++)if(t[r]!==i[r])return!1;return!0}fromArray(e,t=0){for(let i=0;i<16;i++)this.elements[i]=e[i+t];return this}toArray(e=[],t=0){let i=this.elements;return e[t]=i[0],e[t+1]=i[1],e[t+2]=i[2],e[t+3]=i[3],e[t+4]=i[4],e[t+5]=i[5],e[t+6]=i[6],e[t+7]=i[7],e[t+8]=i[8],e[t+9]=i[9],e[t+10]=i[10],e[t+11]=i[11],e[t+12]=i[12],e[t+13]=i[13],e[t+14]=i[14],e[t+15]=i[15],e}},Cr=new F,Cn=new at,hy=new F(0,0,0),dy=new F(1,1,1),_i=new F,vo=new F,un=new F,tf=new at,nf=new Dn,Hn=class n{constructor(e=0,t=0,i=0,r=n.DEFAULT_ORDER){this.isEuler=!0,this._x=e,this._y=t,this._z=i,this._order=r}get x(){return this._x}set x(e){this._x=e,this._onChangeCallback()}get y(){return this._y}set y(e){this._y=e,this._onChangeCallback()}get z(){return this._z}set z(e){this._z=e,this._onChangeCallback()}get order(){return this._order}set order(e){this._order=e,this._onChangeCallback()}set(e,t,i,r=this._order){return this._x=e,this._y=t,this._z=i,this._order=r,this._onChangeCallback(),this}clone(){return new this.constructor(this._x,this._y,this._z,this._order)}copy(e){return this._x=e._x,this._y=e._y,this._z=e._z,this._order=e._order,this._onChangeCallback(),this}setFromRotationMatrix(e,t=this._order,i=!0){let r=e.elements,s=r[0],o=r[4],a=r[8],l=r[1],c=r[5],u=r[9],h=r[2],d=r[6],f=r[10];switch(t){case"XYZ":this._y=Math.asin(Nt(a,-1,1)),Math.abs(a)<.9999999?(this._x=Math.atan2(-u,f),this._z=Math.atan2(-o,s)):(this._x=Math.atan2(d,c),this._z=0);break;case"YXZ":this._x=Math.asin(-Nt(u,-1,1)),Math.abs(u)<.9999999?(this._y=Math.atan2(a,f),this._z=Math.atan2(l,c)):(this._y=Math.atan2(-h,s),this._z=0);break;case"ZXY":this._x=Math.asin(Nt(d,-1,1)),Math.abs(d)<.9999999?(this._y=Math.atan2(-h,f),this._z=Math.atan2(-o,c)):(this._y=0,this._z=Math.atan2(l,s));break;case"ZYX":this._y=Math.asin(-Nt(h,-1,1)),Math.abs(h)<.9999999?(this._x=Math.atan2(d,f),this._z=Math.atan2(l,s)):(this._x=0,this._z=Math.atan2(-o,c));break;case"YZX":this._z=Math.asin(Nt(l,-1,1)),Math.abs(l)<.9999999?(this._x=Math.atan2(-u,c),this._y=Math.atan2(-h,s)):(this._x=0,this._y=Math.atan2(a,f));break;case"XZY":this._z=Math.asin(-Nt(o,-1,1)),Math.abs(o)<.9999999?(this._x=Math.atan2(d,c),this._y=Math.atan2(a,s)):(this._x=Math.atan2(-u,f),this._y=0);break;default:console.warn("THREE.Euler: .setFromRotationMatrix() encountered an unknown order: "+t)}return this._order=t,i===!0&&this._onChangeCallback(),this}setFromQuaternion(e,t,i){return tf.makeRotationFromQuaternion(e),this.setFromRotationMatrix(tf,t,i)}setFromVector3(e,t=this._order){return this.set(e.x,e.y,e.z,t)}reorder(e){return nf.setFromEuler(this),this.setFromQuaternion(nf,e)}equals(e){return e._x===this._x&&e._y===this._y&&e._z===this._z&&e._order===this._order}fromArray(e){return this._x=e[0],this._y=e[1],this._z=e[2],e[3]!==void 0&&(this._order=e[3]),this._onChangeCallback(),this}toArray(e=[],t=0){return e[t]=this._x,e[t+1]=this._y,e[t+2]=this._z,e[t+3]=this._order,e}_onChange(e){return this._onChangeCallback=e,this}_onChangeCallback(){}*[Symbol.iterator](){yield this._x,yield this._y,yield this._z,yield this._order}};Hn.DEFAULT_ORDER="XYZ";var Fs=class{constructor(){this.mask=1}set(e){this.mask=(1<<e|0)>>>0}enable(e){this.mask|=1<<e|0}enableAll(){this.mask=-1}toggle(e){this.mask^=1<<e|0}disable(e){this.mask&=~(1<<e|0)}disableAll(){this.mask=0}test(e){return(this.mask&e.mask)!==0}isEnabled(e){return(this.mask&(1<<e|0))!==0}},fy=0,rf=new F,Pr=new Dn,jn=new at,bo=new F,vs=new F,py=new F,my=new Dn,sf=new F(1,0,0),of=new F(0,1,0),af=new F(0,0,1),lf={type:"added"},gy={type:"removed"},Ir={type:"childadded",child:null},oc={type:"childremoved",child:null},Gt=class n extends Ai{constructor(){super(),this.isObject3D=!0,Object.defineProperty(this,"id",{value:fy++}),this.uuid=zn(),this.name="",this.type="Object3D",this.parent=null,this.children=[],this.up=n.DEFAULT_UP.clone();let e=new F,t=new Hn,i=new Dn,r=new F(1,1,1);function s(){i.setFromEuler(t,!1)}function o(){t.setFromQuaternion(i,void 0,!1)}t._onChange(s),i._onChange(o),Object.defineProperties(this,{position:{configurable:!0,enumerable:!0,value:e},rotation:{configurable:!0,enumerable:!0,value:t},quaternion:{configurable:!0,enumerable:!0,value:i},scale:{configurable:!0,enumerable:!0,value:r},modelViewMatrix:{value:new at},normalMatrix:{value:new et}}),this.matrix=new at,this.matrixWorld=new at,this.matrixAutoUpdate=n.DEFAULT_MATRIX_AUTO_UPDATE,this.matrixWorldAutoUpdate=n.DEFAULT_MATRIX_WORLD_AUTO_UPDATE,this.matrixWorldNeedsUpdate=!1,this.layers=new Fs,this.visible=!0,this.castShadow=!1,this.receiveShadow=!1,this.frustumCulled=!0,this.renderOrder=0,this.animations=[],this.userData={}}onBeforeShadow(){}onAfterShadow(){}onBeforeRender(){}onAfterRender(){}applyMatrix4(e){this.matrixAutoUpdate&&this.updateMatrix(),this.matrix.premultiply(e),this.matrix.decompose(this.position,this.quaternion,this.scale)}applyQuaternion(e){return this.quaternion.premultiply(e),this}setRotationFromAxisAngle(e,t){this.quaternion.setFromAxisAngle(e,t)}setRotationFromEuler(e){this.quaternion.setFromEuler(e,!0)}setRotationFromMatrix(e){this.quaternion.setFromRotationMatrix(e)}setRotationFromQuaternion(e){this.quaternion.copy(e)}rotateOnAxis(e,t){return Pr.setFromAxisAngle(e,t),this.quaternion.multiply(Pr),this}rotateOnWorldAxis(e,t){return Pr.setFromAxisAngle(e,t),this.quaternion.premultiply(Pr),this}rotateX(e){return this.rotateOnAxis(sf,e)}rotateY(e){return this.rotateOnAxis(of,e)}rotateZ(e){return this.rotateOnAxis(af,e)}translateOnAxis(e,t){return rf.copy(e).applyQuaternion(this.quaternion),this.position.add(rf.multiplyScalar(t)),this}translateX(e){return this.translateOnAxis(sf,e)}translateY(e){return this.translateOnAxis(of,e)}translateZ(e){return this.translateOnAxis(af,e)}localToWorld(e){return this.updateWorldMatrix(!0,!1),e.applyMatrix4(this.matrixWorld)}worldToLocal(e){return this.updateWorldMatrix(!0,!1),e.applyMatrix4(jn.copy(this.matrixWorld).invert())}lookAt(e,t,i){e.isVector3?bo.copy(e):bo.set(e,t,i);let r=this.parent;this.updateWorldMatrix(!0,!1),vs.setFromMatrixPosition(this.matrixWorld),this.isCamera||this.isLight?jn.lookAt(vs,bo,this.up):jn.lookAt(bo,vs,this.up),this.quaternion.setFromRotationMatrix(jn),r&&(jn.extractRotation(r.matrixWorld),Pr.setFromRotationMatrix(jn),this.quaternion.premultiply(Pr.invert()))}add(e){if(arguments.length>1){for(let t=0;t<arguments.length;t++)this.add(arguments[t]);return this}return e===this?(console.error("THREE.Object3D.add: object can't be added as a child of itself.",e),this):(e&&e.isObject3D?(e.removeFromParent(),e.parent=this,this.children.push(e),e.dispatchEvent(lf),Ir.child=e,this.dispatchEvent(Ir),Ir.child=null):console.error("THREE.Object3D.add: object not an instance of THREE.Object3D.",e),this)}remove(e){if(arguments.length>1){for(let i=0;i<arguments.length;i++)this.remove(arguments[i]);return this}let t=this.children.indexOf(e);return t!==-1&&(e.parent=null,this.children.splice(t,1),e.dispatchEvent(gy),oc.child=e,this.dispatchEvent(oc),oc.child=null),this}removeFromParent(){let e=this.parent;return e!==null&&e.remove(this),this}clear(){return this.remove(...this.children)}attach(e){return this.updateWorldMatrix(!0,!1),jn.copy(this.matrixWorld).invert(),e.parent!==null&&(e.parent.updateWorldMatrix(!0,!1),jn.multiply(e.parent.matrixWorld)),e.applyMatrix4(jn),e.removeFromParent(),e.parent=this,this.children.push(e),e.updateWorldMatrix(!1,!0),e.dispatchEvent(lf),Ir.child=e,this.dispatchEvent(Ir),Ir.child=null,this}getObjectById(e){return this.getObjectByProperty("id",e)}getObjectByName(e){return this.getObjectByProperty("name",e)}getObjectByProperty(e,t){if(this[e]===t)return this;for(let i=0,r=this.children.length;i<r;i++){let o=this.children[i].getObjectByProperty(e,t);if(o!==void 0)return o}}getObjectsByProperty(e,t,i=[]){this[e]===t&&i.push(this);let r=this.children;for(let s=0,o=r.length;s<o;s++)r[s].getObjectsByProperty(e,t,i);return i}getWorldPosition(e){return this.updateWorldMatrix(!0,!1),e.setFromMatrixPosition(this.matrixWorld)}getWorldQuaternion(e){return this.updateWorldMatrix(!0,!1),this.matrixWorld.decompose(vs,e,py),e}getWorldScale(e){return this.updateWorldMatrix(!0,!1),this.matrixWorld.decompose(vs,my,e),e}getWorldDirection(e){this.updateWorldMatrix(!0,!1);let t=this.matrixWorld.elements;return e.set(t[8],t[9],t[10]).normalize()}raycast(){}traverse(e){e(this);let t=this.children;for(let i=0,r=t.length;i<r;i++)t[i].traverse(e)}traverseVisible(e){if(this.visible===!1)return;e(this);let t=this.children;for(let i=0,r=t.length;i<r;i++)t[i].traverseVisible(e)}traverseAncestors(e){let t=this.parent;t!==null&&(e(t),t.traverseAncestors(e))}updateMatrix(){this.matrix.compose(this.position,this.quaternion,this.scale),this.matrixWorldNeedsUpdate=!0}updateMatrixWorld(e){this.matrixAutoUpdate&&this.updateMatrix(),(this.matrixWorldNeedsUpdate||e)&&(this.matrixWorldAutoUpdate===!0&&(this.parent===null?this.matrixWorld.copy(this.matrix):this.matrixWorld.multiplyMatrices(this.parent.matrixWorld,this.matrix)),this.matrixWorldNeedsUpdate=!1,e=!0);let t=this.children;for(let i=0,r=t.length;i<r;i++)t[i].updateMatrixWorld(e)}updateWorldMatrix(e,t){let i=this.parent;if(e===!0&&i!==null&&i.updateWorldMatrix(!0,!1),this.matrixAutoUpdate&&this.updateMatrix(),this.matrixWorldAutoUpdate===!0&&(this.parent===null?this.matrixWorld.copy(this.matrix):this.matrixWorld.multiplyMatrices(this.parent.matrixWorld,this.matrix)),t===!0){let r=this.children;for(let s=0,o=r.length;s<o;s++)r[s].updateWorldMatrix(!1,!0)}}toJSON(e){let t=e===void 0||typeof e=="string",i={};t&&(e={geometries:{},materials:{},textures:{},images:{},shapes:{},skeletons:{},animations:{},nodes:{}},i.metadata={version:4.6,type:"Object",generator:"Object3D.toJSON"});let r={};r.uuid=this.uuid,r.type=this.type,this.name!==""&&(r.name=this.name),this.castShadow===!0&&(r.castShadow=!0),this.receiveShadow===!0&&(r.receiveShadow=!0),this.visible===!1&&(r.visible=!1),this.frustumCulled===!1&&(r.frustumCulled=!1),this.renderOrder!==0&&(r.renderOrder=this.renderOrder),Object.keys(this.userData).length>0&&(r.userData=this.userData),r.layers=this.layers.mask,r.matrix=this.matrix.toArray(),r.up=this.up.toArray(),this.matrixAutoUpdate===!1&&(r.matrixAutoUpdate=!1),this.isInstancedMesh&&(r.type="InstancedMesh",r.count=this.count,r.instanceMatrix=this.instanceMatrix.toJSON(),this.instanceColor!==null&&(r.instanceColor=this.instanceColor.toJSON())),this.isBatchedMesh&&(r.type="BatchedMesh",r.perObjectFrustumCulled=this.perObjectFrustumCulled,r.sortObjects=this.sortObjects,r.drawRanges=this._drawRanges,r.reservedRanges=this._reservedRanges,r.visibility=this._visibility,r.active=this._active,r.bounds=this._bounds.map(a=>({boxInitialized:a.boxInitialized,boxMin:a.box.min.toArray(),boxMax:a.box.max.toArray(),sphereInitialized:a.sphereInitialized,sphereRadius:a.sphere.radius,sphereCenter:a.sphere.center.toArray()})),r.maxInstanceCount=this._maxInstanceCount,r.maxVertexCount=this._maxVertexCount,r.maxIndexCount=this._maxIndexCount,r.geometryInitialized=this._geometryInitialized,r.geometryCount=this._geometryCount,r.matricesTexture=this._matricesTexture.toJSON(e),this._colorsTexture!==null&&(r.colorsTexture=this._colorsTexture.toJSON(e)),this.boundingSphere!==null&&(r.boundingSphere={center:r.boundingSphere.center.toArray(),radius:r.boundingSphere.radius}),this.boundingBox!==null&&(r.boundingBox={min:r.boundingBox.min.toArray(),max:r.boundingBox.max.toArray()}));function s(a,l){return a[l.uuid]===void 0&&(a[l.uuid]=l.toJSON(e)),l.uuid}if(this.isScene)this.background&&(this.background.isColor?r.background=this.background.toJSON():this.background.isTexture&&(r.background=this.background.toJSON(e).uuid)),this.environment&&this.environment.isTexture&&this.environment.isRenderTargetTexture!==!0&&(r.environment=this.environment.toJSON(e).uuid);else if(this.isMesh||this.isLine||this.isPoints){r.geometry=s(e.geometries,this.geometry);let a=this.geometry.parameters;if(a!==void 0&&a.shapes!==void 0){let l=a.shapes;if(Array.isArray(l))for(let c=0,u=l.length;c<u;c++){let h=l[c];s(e.shapes,h)}else s(e.shapes,l)}}if(this.isSkinnedMesh&&(r.bindMode=this.bindMode,r.bindMatrix=this.bindMatrix.toArray(),this.skeleton!==void 0&&(s(e.skeletons,this.skeleton),r.skeleton=this.skeleton.uuid)),this.material!==void 0)if(Array.isArray(this.material)){let a=[];for(let l=0,c=this.material.length;l<c;l++)a.push(s(e.materials,this.material[l]));r.material=a}else r.material=s(e.materials,this.material);if(this.children.length>0){r.children=[];for(let a=0;a<this.children.length;a++)r.children.push(this.children[a].toJSON(e).object)}if(this.animations.length>0){r.animations=[];for(let a=0;a<this.animations.length;a++){let l=this.animations[a];r.animations.push(s(e.animations,l))}}if(t){let a=o(e.geometries),l=o(e.materials),c=o(e.textures),u=o(e.images),h=o(e.shapes),d=o(e.skeletons),f=o(e.animations),g=o(e.nodes);a.length>0&&(i.geometries=a),l.length>0&&(i.materials=l),c.length>0&&(i.textures=c),u.length>0&&(i.images=u),h.length>0&&(i.shapes=h),d.length>0&&(i.skeletons=d),f.length>0&&(i.animations=f),g.length>0&&(i.nodes=g)}return i.object=r,i;function o(a){let l=[];for(let c in a){let u=a[c];delete u.metadata,l.push(u)}return l}}clone(e){return new this.constructor().copy(this,e)}copy(e,t=!0){if(this.name=e.name,this.up.copy(e.up),this.position.copy(e.position),this.rotation.order=e.rotation.order,this.quaternion.copy(e.quaternion),this.scale.copy(e.scale),this.matrix.copy(e.matrix),this.matrixWorld.copy(e.matrixWorld),this.matrixAutoUpdate=e.matrixAutoUpdate,this.matrixWorldAutoUpdate=e.matrixWorldAutoUpdate,this.matrixWorldNeedsUpdate=e.matrixWorldNeedsUpdate,this.layers.mask=e.layers.mask,this.visible=e.visible,this.castShadow=e.castShadow,this.receiveShadow=e.receiveShadow,this.frustumCulled=e.frustumCulled,this.renderOrder=e.renderOrder,this.animations=e.animations.slice(),this.userData=JSON.parse(JSON.stringify(e.userData)),t===!0)for(let i=0;i<e.children.length;i++){let r=e.children[i];this.add(r.clone())}return this}};Gt.DEFAULT_UP=new F(0,1,0);Gt.DEFAULT_MATRIX_AUTO_UPDATE=!0;Gt.DEFAULT_MATRIX_WORLD_AUTO_UPDATE=!0;var Pn=new F,Qn=new F,ac=new F,ei=new F,Lr=new F,Dr=new F,cf=new F,lc=new F,cc=new F,uc=new F,hc=new yt,dc=new yt,fc=new yt,ji=class n{constructor(e=new F,t=new F,i=new F){this.a=e,this.b=t,this.c=i}static getNormal(e,t,i,r){r.subVectors(i,t),Pn.subVectors(e,t),r.cross(Pn);let s=r.lengthSq();return s>0?r.multiplyScalar(1/Math.sqrt(s)):r.set(0,0,0)}static getBarycoord(e,t,i,r,s){Pn.subVectors(r,t),Qn.subVectors(i,t),ac.subVectors(e,t);let o=Pn.dot(Pn),a=Pn.dot(Qn),l=Pn.dot(ac),c=Qn.dot(Qn),u=Qn.dot(ac),h=o*c-a*a;if(h===0)return s.set(0,0,0),null;let d=1/h,f=(c*l-a*u)*d,g=(o*u-a*l)*d;return s.set(1-f-g,g,f)}static containsPoint(e,t,i,r){return this.getBarycoord(e,t,i,r,ei)===null?!1:ei.x>=0&&ei.y>=0&&ei.x+ei.y<=1}static getInterpolation(e,t,i,r,s,o,a,l){return this.getBarycoord(e,t,i,r,ei)===null?(l.x=0,l.y=0,"z"in l&&(l.z=0),"w"in l&&(l.w=0),null):(l.setScalar(0),l.addScaledVector(s,ei.x),l.addScaledVector(o,ei.y),l.addScaledVector(a,ei.z),l)}static getInterpolatedAttribute(e,t,i,r,s,o){return hc.setScalar(0),dc.setScalar(0),fc.setScalar(0),hc.fromBufferAttribute(e,t),dc.fromBufferAttribute(e,i),fc.fromBufferAttribute(e,r),o.setScalar(0),o.addScaledVector(hc,s.x),o.addScaledVector(dc,s.y),o.addScaledVector(fc,s.z),o}static isFrontFacing(e,t,i,r){return Pn.subVectors(i,t),Qn.subVectors(e,t),Pn.cross(Qn).dot(r)<0}set(e,t,i){return this.a.copy(e),this.b.copy(t),this.c.copy(i),this}setFromPointsAndIndices(e,t,i,r){return this.a.copy(e[t]),this.b.copy(e[i]),this.c.copy(e[r]),this}setFromAttributeAndIndices(e,t,i,r){return this.a.fromBufferAttribute(e,t),this.b.fromBufferAttribute(e,i),this.c.fromBufferAttribute(e,r),this}clone(){return new this.constructor().copy(this)}copy(e){return this.a.copy(e.a),this.b.copy(e.b),this.c.copy(e.c),this}getArea(){return Pn.subVectors(this.c,this.b),Qn.subVectors(this.a,this.b),Pn.cross(Qn).length()*.5}getMidpoint(e){return e.addVectors(this.a,this.b).add(this.c).multiplyScalar(1/3)}getNormal(e){return n.getNormal(this.a,this.b,this.c,e)}getPlane(e){return e.setFromCoplanarPoints(this.a,this.b,this.c)}getBarycoord(e,t){return n.getBarycoord(e,this.a,this.b,this.c,t)}getInterpolation(e,t,i,r,s){return n.getInterpolation(e,this.a,this.b,this.c,t,i,r,s)}containsPoint(e){return n.containsPoint(e,this.a,this.b,this.c)}isFrontFacing(e){return n.isFrontFacing(this.a,this.b,this.c,e)}intersectsBox(e){return e.intersectsTriangle(this)}closestPointToPoint(e,t){let i=this.a,r=this.b,s=this.c,o,a;Lr.subVectors(r,i),Dr.subVectors(s,i),lc.subVectors(e,i);let l=Lr.dot(lc),c=Dr.dot(lc);if(l<=0&&c<=0)return t.copy(i);cc.subVectors(e,r);let u=Lr.dot(cc),h=Dr.dot(cc);if(u>=0&&h<=u)return t.copy(r);let d=l*h-u*c;if(d<=0&&l>=0&&u<=0)return o=l/(l-u),t.copy(i).addScaledVector(Lr,o);uc.subVectors(e,s);let f=Lr.dot(uc),g=Dr.dot(uc);if(g>=0&&f<=g)return t.copy(s);let x=f*c-l*g;if(x<=0&&c>=0&&g<=0)return a=c/(c-g),t.copy(i).addScaledVector(Dr,a);let m=u*g-f*h;if(m<=0&&h-u>=0&&f-g>=0)return cf.subVectors(s,r),a=(h-u)/(h-u+(f-g)),t.copy(r).addScaledVector(cf,a);let p=1/(m+x+d);return o=x*p,a=d*p,t.copy(i).addScaledVector(Lr,o).addScaledVector(Dr,a)}equals(e){return e.a.equals(this.a)&&e.b.equals(this.b)&&e.c.equals(this.c)}},xp={aliceblue:15792383,antiquewhite:16444375,aqua:65535,aquamarine:8388564,azure:15794175,beige:16119260,bisque:16770244,black:0,blanchedalmond:16772045,blue:255,blueviolet:9055202,brown:10824234,burlywood:14596231,cadetblue:6266528,chartreuse:8388352,chocolate:13789470,coral:16744272,cornflowerblue:6591981,cornsilk:16775388,crimson:14423100,cyan:65535,darkblue:139,darkcyan:35723,darkgoldenrod:12092939,darkgray:11119017,darkgreen:25600,darkgrey:11119017,darkkhaki:12433259,darkmagenta:9109643,darkolivegreen:5597999,darkorange:16747520,darkorchid:10040012,darkred:9109504,darksalmon:15308410,darkseagreen:9419919,darkslateblue:4734347,darkslategray:3100495,darkslategrey:3100495,darkturquoise:52945,darkviolet:9699539,deeppink:16716947,deepskyblue:49151,dimgray:6908265,dimgrey:6908265,dodgerblue:2003199,firebrick:11674146,floralwhite:16775920,forestgreen:2263842,fuchsia:16711935,gainsboro:14474460,ghostwhite:16316671,gold:16766720,goldenrod:14329120,gray:8421504,green:32768,greenyellow:11403055,grey:8421504,honeydew:15794160,hotpink:16738740,indianred:13458524,indigo:4915330,ivory:16777200,khaki:15787660,lavender:15132410,lavenderblush:16773365,lawngreen:8190976,lemonchiffon:16775885,lightblue:11393254,lightcoral:15761536,lightcyan:14745599,lightgoldenrodyellow:16448210,lightgray:13882323,lightgreen:9498256,lightgrey:13882323,lightpink:16758465,lightsalmon:16752762,lightseagreen:2142890,lightskyblue:8900346,lightslategray:7833753,lightslategrey:7833753,lightsteelblue:11584734,lightyellow:16777184,lime:65280,limegreen:3329330,linen:16445670,magenta:16711935,maroon:8388608,mediumaquamarine:6737322,mediumblue:205,mediumorchid:12211667,mediumpurple:9662683,mediumseagreen:3978097,mediumslateblue:8087790,mediumspringgreen:64154,mediumturquoise:4772300,mediumvioletred:13047173,midnightblue:1644912,mintcream:16121850,mistyrose:16770273,moccasin:16770229,navajowhite:16768685,navy:128,oldlace:16643558,olive:8421376,olivedrab:7048739,orange:16753920,orangered:16729344,orchid:14315734,palegoldenrod:15657130,palegreen:10025880,paleturquoise:11529966,palevioletred:14381203,papayawhip:16773077,peachpuff:16767673,peru:13468991,pink:16761035,plum:14524637,powderblue:11591910,purple:8388736,rebeccapurple:6697881,red:16711680,rosybrown:12357519,royalblue:4286945,saddlebrown:9127187,salmon:16416882,sandybrown:16032864,seagreen:3050327,seashell:16774638,sienna:10506797,silver:12632256,skyblue:8900331,slateblue:6970061,slategray:7372944,slategrey:7372944,snow:16775930,springgreen:65407,steelblue:4620980,tan:13808780,teal:32896,thistle:14204888,tomato:16737095,turquoise:4251856,violet:15631086,wheat:16113331,white:16777215,whitesmoke:16119285,yellow:16776960,yellowgreen:10145074},vi={h:0,s:0,l:0},Mo={h:0,s:0,l:0};function pc(n,e,t){return t<0&&(t+=1),t>1&&(t-=1),t<1/6?n+(e-n)*6*t:t<1/2?e:t<2/3?n+(e-n)*6*(2/3-t):n}var Qe=class{constructor(e,t,i){return this.isColor=!0,this.r=1,this.g=1,this.b=1,this.set(e,t,i)}set(e,t,i){if(t===void 0&&i===void 0){let r=e;r&&r.isColor?this.copy(r):typeof r=="number"?this.setHex(r):typeof r=="string"&&this.setStyle(r)}else this.setRGB(e,t,i);return this}setScalar(e){return this.r=e,this.g=e,this.b=e,this}setHex(e,t=xn){return e=Math.floor(e),this.r=(e>>16&255)/255,this.g=(e>>8&255)/255,this.b=(e&255)/255,ct.toWorkingColorSpace(this,t),this}setRGB(e,t,i,r=ct.workingColorSpace){return this.r=e,this.g=t,this.b=i,ct.toWorkingColorSpace(this,r),this}setHSL(e,t,i,r=ct.workingColorSpace){if(e=hh(e,1),t=Nt(t,0,1),i=Nt(i,0,1),t===0)this.r=this.g=this.b=i;else{let s=i<=.5?i*(1+t):i+t-i*t,o=2*i-s;this.r=pc(o,s,e+1/3),this.g=pc(o,s,e),this.b=pc(o,s,e-1/3)}return ct.toWorkingColorSpace(this,r),this}setStyle(e,t=xn){function i(s){s!==void 0&&parseFloat(s)<1&&console.warn("THREE.Color: Alpha component of "+e+" will be ignored.")}let r;if(r=/^(\w+)\(([^\)]*)\)/.exec(e)){let s,o=r[1],a=r[2];switch(o){case"rgb":case"rgba":if(s=/^\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(?:,\s*(\d*\.?\d+)\s*)?$/.exec(a))return i(s[4]),this.setRGB(Math.min(255,parseInt(s[1],10))/255,Math.min(255,parseInt(s[2],10))/255,Math.min(255,parseInt(s[3],10))/255,t);if(s=/^\s*(\d+)\%\s*,\s*(\d+)\%\s*,\s*(\d+)\%\s*(?:,\s*(\d*\.?\d+)\s*)?$/.exec(a))return i(s[4]),this.setRGB(Math.min(100,parseInt(s[1],10))/100,Math.min(100,parseInt(s[2],10))/100,Math.min(100,parseInt(s[3],10))/100,t);break;case"hsl":case"hsla":if(s=/^\s*(\d*\.?\d+)\s*,\s*(\d*\.?\d+)\%\s*,\s*(\d*\.?\d+)\%\s*(?:,\s*(\d*\.?\d+)\s*)?$/.exec(a))return i(s[4]),this.setHSL(parseFloat(s[1])/360,parseFloat(s[2])/100,parseFloat(s[3])/100,t);break;default:console.warn("THREE.Color: Unknown color model "+e)}}else if(r=/^\#([A-Fa-f\d]+)$/.exec(e)){let s=r[1],o=s.length;if(o===3)return this.setRGB(parseInt(s.charAt(0),16)/15,parseInt(s.charAt(1),16)/15,parseInt(s.charAt(2),16)/15,t);if(o===6)return this.setHex(parseInt(s,16),t);console.warn("THREE.Color: Invalid hex color "+e)}else if(e&&e.length>0)return this.setColorName(e,t);return this}setColorName(e,t=xn){let i=xp[e.toLowerCase()];return i!==void 0?this.setHex(i,t):console.warn("THREE.Color: Unknown color "+e),this}clone(){return new this.constructor(this.r,this.g,this.b)}copy(e){return this.r=e.r,this.g=e.g,this.b=e.b,this}copySRGBToLinear(e){return this.r=si(e.r),this.g=si(e.g),this.b=si(e.b),this}copyLinearToSRGB(e){return this.r=Wr(e.r),this.g=Wr(e.g),this.b=Wr(e.b),this}convertSRGBToLinear(){return this.copySRGBToLinear(this),this}convertLinearToSRGB(){return this.copyLinearToSRGB(this),this}getHex(e=xn){return ct.fromWorkingColorSpace(Vt.copy(this),e),Math.round(Nt(Vt.r*255,0,255))*65536+Math.round(Nt(Vt.g*255,0,255))*256+Math.round(Nt(Vt.b*255,0,255))}getHexString(e=xn){return("000000"+this.getHex(e).toString(16)).slice(-6)}getHSL(e,t=ct.workingColorSpace){ct.fromWorkingColorSpace(Vt.copy(this),t);let i=Vt.r,r=Vt.g,s=Vt.b,o=Math.max(i,r,s),a=Math.min(i,r,s),l,c,u=(a+o)/2;if(a===o)l=0,c=0;else{let h=o-a;switch(c=u<=.5?h/(o+a):h/(2-o-a),o){case i:l=(r-s)/h+(r<s?6:0);break;case r:l=(s-i)/h+2;break;case s:l=(i-r)/h+4;break}l/=6}return e.h=l,e.s=c,e.l=u,e}getRGB(e,t=ct.workingColorSpace){return ct.fromWorkingColorSpace(Vt.copy(this),t),e.r=Vt.r,e.g=Vt.g,e.b=Vt.b,e}getStyle(e=xn){ct.fromWorkingColorSpace(Vt.copy(this),e);let t=Vt.r,i=Vt.g,r=Vt.b;return e!==xn?`color(${e} ${t.toFixed(3)} ${i.toFixed(3)} ${r.toFixed(3)})`:`rgb(${Math.round(t*255)},${Math.round(i*255)},${Math.round(r*255)})`}offsetHSL(e,t,i){return this.getHSL(vi),this.setHSL(vi.h+e,vi.s+t,vi.l+i)}add(e){return this.r+=e.r,this.g+=e.g,this.b+=e.b,this}addColors(e,t){return this.r=e.r+t.r,this.g=e.g+t.g,this.b=e.b+t.b,this}addScalar(e){return this.r+=e,this.g+=e,this.b+=e,this}sub(e){return this.r=Math.max(0,this.r-e.r),this.g=Math.max(0,this.g-e.g),this.b=Math.max(0,this.b-e.b),this}multiply(e){return this.r*=e.r,this.g*=e.g,this.b*=e.b,this}multiplyScalar(e){return this.r*=e,this.g*=e,this.b*=e,this}lerp(e,t){return this.r+=(e.r-this.r)*t,this.g+=(e.g-this.g)*t,this.b+=(e.b-this.b)*t,this}lerpColors(e,t,i){return this.r=e.r+(t.r-e.r)*i,this.g=e.g+(t.g-e.g)*i,this.b=e.b+(t.b-e.b)*i,this}lerpHSL(e,t){this.getHSL(vi),e.getHSL(Mo);let i=Rs(vi.h,Mo.h,t),r=Rs(vi.s,Mo.s,t),s=Rs(vi.l,Mo.l,t);return this.setHSL(i,r,s),this}setFromVector3(e){return this.r=e.x,this.g=e.y,this.b=e.z,this}applyMatrix3(e){let t=this.r,i=this.g,r=this.b,s=e.elements;return this.r=s[0]*t+s[3]*i+s[6]*r,this.g=s[1]*t+s[4]*i+s[7]*r,this.b=s[2]*t+s[5]*i+s[8]*r,this}equals(e){return e.r===this.r&&e.g===this.g&&e.b===this.b}fromArray(e,t=0){return this.r=e[t],this.g=e[t+1],this.b=e[t+2],this}toArray(e=[],t=0){return e[t]=this.r,e[t+1]=this.g,e[t+2]=this.b,e}fromBufferAttribute(e,t){return this.r=e.getX(t),this.g=e.getY(t),this.b=e.getZ(t),this}toJSON(){return this.getHex()}*[Symbol.iterator](){yield this.r,yield this.g,yield this.b}},Vt=new Qe;Qe.NAMES=xp;var xy=0,Ti=class extends Ai{static get type(){return"Material"}get type(){return this.constructor.type}set type(e){}constructor(){super(),this.isMaterial=!0,Object.defineProperty(this,"id",{value:xy++}),this.uuid=zn(),this.name="",this.blending=Vr,this.side=Ei,this.vertexColors=!1,this.opacity=1,this.transparent=!1,this.alphaHash=!1,this.blendSrc=Cc,this.blendDst=Pc,this.blendEquation=Ji,this.blendSrcAlpha=null,this.blendDstAlpha=null,this.blendEquationAlpha=null,this.blendColor=new Qe(0,0,0),this.blendAlpha=0,this.depthFunc=$r,this.depthTest=!0,this.depthWrite=!0,this.stencilWriteMask=255,this.stencilFunc=Xd,this.stencilRef=0,this.stencilFuncMask=255,this.stencilFail=wr,this.stencilZFail=wr,this.stencilZPass=wr,this.stencilWrite=!1,this.clippingPlanes=null,this.clipIntersection=!1,this.clipShadows=!1,this.shadowSide=null,this.colorWrite=!0,this.precision=null,this.polygonOffset=!1,this.polygonOffsetFactor=0,this.polygonOffsetUnits=0,this.dithering=!1,this.alphaToCoverage=!1,this.premultipliedAlpha=!1,this.forceSinglePass=!1,this.visible=!0,this.toneMapped=!0,this.userData={},this.version=0,this._alphaTest=0}get alphaTest(){return this._alphaTest}set alphaTest(e){this._alphaTest>0!=e>0&&this.version++,this._alphaTest=e}onBeforeRender(){}onBeforeCompile(){}customProgramCacheKey(){return this.onBeforeCompile.toString()}setValues(e){if(e!==void 0)for(let t in e){let i=e[t];if(i===void 0){console.warn(`THREE.Material: parameter '${t}' has value of undefined.`);continue}let r=this[t];if(r===void 0){console.warn(`THREE.Material: '${t}' is not a property of THREE.${this.type}.`);continue}r&&r.isColor?r.set(i):r&&r.isVector3&&i&&i.isVector3?r.copy(i):this[t]=i}}toJSON(e){let t=e===void 0||typeof e=="string";t&&(e={textures:{},images:{}});let i={metadata:{version:4.6,type:"Material",generator:"Material.toJSON"}};i.uuid=this.uuid,i.type=this.type,this.name!==""&&(i.name=this.name),this.color&&this.color.isColor&&(i.color=this.color.getHex()),this.roughness!==void 0&&(i.roughness=this.roughness),this.metalness!==void 0&&(i.metalness=this.metalness),this.sheen!==void 0&&(i.sheen=this.sheen),this.sheenColor&&this.sheenColor.isColor&&(i.sheenColor=this.sheenColor.getHex()),this.sheenRoughness!==void 0&&(i.sheenRoughness=this.sheenRoughness),this.emissive&&this.emissive.isColor&&(i.emissive=this.emissive.getHex()),this.emissiveIntensity!==void 0&&this.emissiveIntensity!==1&&(i.emissiveIntensity=this.emissiveIntensity),this.specular&&this.specular.isColor&&(i.specular=this.specular.getHex()),this.specularIntensity!==void 0&&(i.specularIntensity=this.specularIntensity),this.specularColor&&this.specularColor.isColor&&(i.specularColor=this.specularColor.getHex()),this.shininess!==void 0&&(i.shininess=this.shininess),this.clearcoat!==void 0&&(i.clearcoat=this.clearcoat),this.clearcoatRoughness!==void 0&&(i.clearcoatRoughness=this.clearcoatRoughness),this.clearcoatMap&&this.clearcoatMap.isTexture&&(i.clearcoatMap=this.clearcoatMap.toJSON(e).uuid),this.clearcoatRoughnessMap&&this.clearcoatRoughnessMap.isTexture&&(i.clearcoatRoughnessMap=this.clearcoatRoughnessMap.toJSON(e).uuid),this.clearcoatNormalMap&&this.clearcoatNormalMap.isTexture&&(i.clearcoatNormalMap=this.clearcoatNormalMap.toJSON(e).uuid,i.clearcoatNormalScale=this.clearcoatNormalScale.toArray()),this.dispersion!==void 0&&(i.dispersion=this.dispersion),this.iridescence!==void 0&&(i.iridescence=this.iridescence),this.iridescenceIOR!==void 0&&(i.iridescenceIOR=this.iridescenceIOR),this.iridescenceThicknessRange!==void 0&&(i.iridescenceThicknessRange=this.iridescenceThicknessRange),this.iridescenceMap&&this.iridescenceMap.isTexture&&(i.iridescenceMap=this.iridescenceMap.toJSON(e).uuid),this.iridescenceThicknessMap&&this.iridescenceThicknessMap.isTexture&&(i.iridescenceThicknessMap=this.iridescenceThicknessMap.toJSON(e).uuid),this.anisotropy!==void 0&&(i.anisotropy=this.anisotropy),this.anisotropyRotation!==void 0&&(i.anisotropyRotation=this.anisotropyRotation),this.anisotropyMap&&this.anisotropyMap.isTexture&&(i.anisotropyMap=this.anisotropyMap.toJSON(e).uuid),this.map&&this.map.isTexture&&(i.map=this.map.toJSON(e).uuid),this.matcap&&this.matcap.isTexture&&(i.matcap=this.matcap.toJSON(e).uuid),this.alphaMap&&this.alphaMap.isTexture&&(i.alphaMap=this.alphaMap.toJSON(e).uuid),this.lightMap&&this.lightMap.isTexture&&(i.lightMap=this.lightMap.toJSON(e).uuid,i.lightMapIntensity=this.lightMapIntensity),this.aoMap&&this.aoMap.isTexture&&(i.aoMap=this.aoMap.toJSON(e).uuid,i.aoMapIntensity=this.aoMapIntensity),this.bumpMap&&this.bumpMap.isTexture&&(i.bumpMap=this.bumpMap.toJSON(e).uuid,i.bumpScale=this.bumpScale),this.normalMap&&this.normalMap.isTexture&&(i.normalMap=this.normalMap.toJSON(e).uuid,i.normalMapType=this.normalMapType,i.normalScale=this.normalScale.toArray()),this.displacementMap&&this.displacementMap.isTexture&&(i.displacementMap=this.displacementMap.toJSON(e).uuid,i.displacementScale=this.displacementScale,i.displacementBias=this.displacementBias),this.roughnessMap&&this.roughnessMap.isTexture&&(i.roughnessMap=this.roughnessMap.toJSON(e).uuid),this.metalnessMap&&this.metalnessMap.isTexture&&(i.metalnessMap=this.metalnessMap.toJSON(e).uuid),this.emissiveMap&&this.emissiveMap.isTexture&&(i.emissiveMap=this.emissiveMap.toJSON(e).uuid),this.specularMap&&this.specularMap.isTexture&&(i.specularMap=this.specularMap.toJSON(e).uuid),this.specularIntensityMap&&this.specularIntensityMap.isTexture&&(i.specularIntensityMap=this.specularIntensityMap.toJSON(e).uuid),this.specularColorMap&&this.specularColorMap.isTexture&&(i.specularColorMap=this.specularColorMap.toJSON(e).uuid),this.envMap&&this.envMap.isTexture&&(i.envMap=this.envMap.toJSON(e).uuid,this.combine!==void 0&&(i.combine=this.combine)),this.envMapRotation!==void 0&&(i.envMapRotation=this.envMapRotation.toArray()),this.envMapIntensity!==void 0&&(i.envMapIntensity=this.envMapIntensity),this.reflectivity!==void 0&&(i.reflectivity=this.reflectivity),this.refractionRatio!==void 0&&(i.refractionRatio=this.refractionRatio),this.gradientMap&&this.gradientMap.isTexture&&(i.gradientMap=this.gradientMap.toJSON(e).uuid),this.transmission!==void 0&&(i.transmission=this.transmission),this.transmissionMap&&this.transmissionMap.isTexture&&(i.transmissionMap=this.transmissionMap.toJSON(e).uuid),this.thickness!==void 0&&(i.thickness=this.thickness),this.thicknessMap&&this.thicknessMap.isTexture&&(i.thicknessMap=this.thicknessMap.toJSON(e).uuid),this.attenuationDistance!==void 0&&this.attenuationDistance!==1/0&&(i.attenuationDistance=this.attenuationDistance),this.attenuationColor!==void 0&&(i.attenuationColor=this.attenuationColor.getHex()),this.size!==void 0&&(i.size=this.size),this.shadowSide!==null&&(i.shadowSide=this.shadowSide),this.sizeAttenuation!==void 0&&(i.sizeAttenuation=this.sizeAttenuation),this.blending!==Vr&&(i.blending=this.blending),this.side!==Ei&&(i.side=this.side),this.vertexColors===!0&&(i.vertexColors=!0),this.opacity<1&&(i.opacity=this.opacity),this.transparent===!0&&(i.transparent=!0),this.blendSrc!==Cc&&(i.blendSrc=this.blendSrc),this.blendDst!==Pc&&(i.blendDst=this.blendDst),this.blendEquation!==Ji&&(i.blendEquation=this.blendEquation),this.blendSrcAlpha!==null&&(i.blendSrcAlpha=this.blendSrcAlpha),this.blendDstAlpha!==null&&(i.blendDstAlpha=this.blendDstAlpha),this.blendEquationAlpha!==null&&(i.blendEquationAlpha=this.blendEquationAlpha),this.blendColor&&this.blendColor.isColor&&(i.blendColor=this.blendColor.getHex()),this.blendAlpha!==0&&(i.blendAlpha=this.blendAlpha),this.depthFunc!==$r&&(i.depthFunc=this.depthFunc),this.depthTest===!1&&(i.depthTest=this.depthTest),this.depthWrite===!1&&(i.depthWrite=this.depthWrite),this.colorWrite===!1&&(i.colorWrite=this.colorWrite),this.stencilWriteMask!==255&&(i.stencilWriteMask=this.stencilWriteMask),this.stencilFunc!==Xd&&(i.stencilFunc=this.stencilFunc),this.stencilRef!==0&&(i.stencilRef=this.stencilRef),this.stencilFuncMask!==255&&(i.stencilFuncMask=this.stencilFuncMask),this.stencilFail!==wr&&(i.stencilFail=this.stencilFail),this.stencilZFail!==wr&&(i.stencilZFail=this.stencilZFail),this.stencilZPass!==wr&&(i.stencilZPass=this.stencilZPass),this.stencilWrite===!0&&(i.stencilWrite=this.stencilWrite),this.rotation!==void 0&&this.rotation!==0&&(i.rotation=this.rotation),this.polygonOffset===!0&&(i.polygonOffset=!0),this.polygonOffsetFactor!==0&&(i.polygonOffsetFactor=this.polygonOffsetFactor),this.polygonOffsetUnits!==0&&(i.polygonOffsetUnits=this.polygonOffsetUnits),this.linewidth!==void 0&&this.linewidth!==1&&(i.linewidth=this.linewidth),this.dashSize!==void 0&&(i.dashSize=this.dashSize),this.gapSize!==void 0&&(i.gapSize=this.gapSize),this.scale!==void 0&&(i.scale=this.scale),this.dithering===!0&&(i.dithering=!0),this.alphaTest>0&&(i.alphaTest=this.alphaTest),this.alphaHash===!0&&(i.alphaHash=!0),this.alphaToCoverage===!0&&(i.alphaToCoverage=!0),this.premultipliedAlpha===!0&&(i.premultipliedAlpha=!0),this.forceSinglePass===!0&&(i.forceSinglePass=!0),this.wireframe===!0&&(i.wireframe=!0),this.wireframeLinewidth>1&&(i.wireframeLinewidth=this.wireframeLinewidth),this.wireframeLinecap!=="round"&&(i.wireframeLinecap=this.wireframeLinecap),this.wireframeLinejoin!=="round"&&(i.wireframeLinejoin=this.wireframeLinejoin),this.flatShading===!0&&(i.flatShading=!0),this.visible===!1&&(i.visible=!1),this.toneMapped===!1&&(i.toneMapped=!1),this.fog===!1&&(i.fog=!1),Object.keys(this.userData).length>0&&(i.userData=this.userData);function r(s){let o=[];for(let a in s){let l=s[a];delete l.metadata,o.push(l)}return o}if(t){let s=r(e.textures),o=r(e.images);s.length>0&&(i.textures=s),o.length>0&&(i.images=o)}return i}clone(){return new this.constructor().copy(this)}copy(e){this.name=e.name,this.blending=e.blending,this.side=e.side,this.vertexColors=e.vertexColors,this.opacity=e.opacity,this.transparent=e.transparent,this.blendSrc=e.blendSrc,this.blendDst=e.blendDst,this.blendEquation=e.blendEquation,this.blendSrcAlpha=e.blendSrcAlpha,this.blendDstAlpha=e.blendDstAlpha,this.blendEquationAlpha=e.blendEquationAlpha,this.blendColor.copy(e.blendColor),this.blendAlpha=e.blendAlpha,this.depthFunc=e.depthFunc,this.depthTest=e.depthTest,this.depthWrite=e.depthWrite,this.stencilWriteMask=e.stencilWriteMask,this.stencilFunc=e.stencilFunc,this.stencilRef=e.stencilRef,this.stencilFuncMask=e.stencilFuncMask,this.stencilFail=e.stencilFail,this.stencilZFail=e.stencilZFail,this.stencilZPass=e.stencilZPass,this.stencilWrite=e.stencilWrite;let t=e.clippingPlanes,i=null;if(t!==null){let r=t.length;i=new Array(r);for(let s=0;s!==r;++s)i[s]=t[s].clone()}return this.clippingPlanes=i,this.clipIntersection=e.clipIntersection,this.clipShadows=e.clipShadows,this.shadowSide=e.shadowSide,this.colorWrite=e.colorWrite,this.precision=e.precision,this.polygonOffset=e.polygonOffset,this.polygonOffsetFactor=e.polygonOffsetFactor,this.polygonOffsetUnits=e.polygonOffsetUnits,this.dithering=e.dithering,this.alphaTest=e.alphaTest,this.alphaHash=e.alphaHash,this.alphaToCoverage=e.alphaToCoverage,this.premultipliedAlpha=e.premultipliedAlpha,this.forceSinglePass=e.forceSinglePass,this.visible=e.visible,this.toneMapped=e.toneMapped,this.userData=JSON.parse(JSON.stringify(e.userData)),this}dispose(){this.dispatchEvent({type:"dispose"})}set needsUpdate(e){e===!0&&this.version++}onBuild(){console.warn("Material: onBuild() has been removed.")}},ir=class extends Ti{static get type(){return"MeshBasicMaterial"}constructor(e){super(),this.isMeshBasicMaterial=!0,this.color=new Qe(16777215),this.map=null,this.lightMap=null,this.lightMapIntensity=1,this.aoMap=null,this.aoMapIntensity=1,this.specularMap=null,this.alphaMap=null,this.envMap=null,this.envMapRotation=new Hn,this.combine=np,this.reflectivity=1,this.refractionRatio=.98,this.wireframe=!1,this.wireframeLinewidth=1,this.wireframeLinecap="round",this.wireframeLinejoin="round",this.fog=!0,this.setValues(e)}copy(e){return super.copy(e),this.color.copy(e.color),this.map=e.map,this.lightMap=e.lightMap,this.lightMapIntensity=e.lightMapIntensity,this.aoMap=e.aoMap,this.aoMapIntensity=e.aoMapIntensity,this.specularMap=e.specularMap,this.alphaMap=e.alphaMap,this.envMap=e.envMap,this.envMapRotation.copy(e.envMapRotation),this.combine=e.combine,this.reflectivity=e.reflectivity,this.refractionRatio=e.refractionRatio,this.wireframe=e.wireframe,this.wireframeLinewidth=e.wireframeLinewidth,this.wireframeLinecap=e.wireframeLinecap,this.wireframeLinejoin=e.wireframeLinejoin,this.fog=e.fog,this}};var At=new F,So=new Se,on=class{constructor(e,t,i=!1){if(Array.isArray(e))throw new TypeError("THREE.BufferAttribute: array should be a Typed Array.");this.isBufferAttribute=!0,this.name="",this.array=e,this.itemSize=t,this.count=e!==void 0?e.length/t:0,this.normalized=i,this.usage=mu,this.updateRanges=[],this.gpuType=Bn,this.version=0}onUploadCallback(){}set needsUpdate(e){e===!0&&this.version++}setUsage(e){return this.usage=e,this}addUpdateRange(e,t){this.updateRanges.push({start:e,count:t})}clearUpdateRanges(){this.updateRanges.length=0}copy(e){return this.name=e.name,this.array=new e.array.constructor(e.array),this.itemSize=e.itemSize,this.count=e.count,this.normalized=e.normalized,this.usage=e.usage,this.gpuType=e.gpuType,this}copyAt(e,t,i){e*=this.itemSize,i*=t.itemSize;for(let r=0,s=this.itemSize;r<s;r++)this.array[e+r]=t.array[i+r];return this}copyArray(e){return this.array.set(e),this}applyMatrix3(e){if(this.itemSize===2)for(let t=0,i=this.count;t<i;t++)So.fromBufferAttribute(this,t),So.applyMatrix3(e),this.setXY(t,So.x,So.y);else if(this.itemSize===3)for(let t=0,i=this.count;t<i;t++)At.fromBufferAttribute(this,t),At.applyMatrix3(e),this.setXYZ(t,At.x,At.y,At.z);return this}applyMatrix4(e){for(let t=0,i=this.count;t<i;t++)At.fromBufferAttribute(this,t),At.applyMatrix4(e),this.setXYZ(t,At.x,At.y,At.z);return this}applyNormalMatrix(e){for(let t=0,i=this.count;t<i;t++)At.fromBufferAttribute(this,t),At.applyNormalMatrix(e),this.setXYZ(t,At.x,At.y,At.z);return this}transformDirection(e){for(let t=0,i=this.count;t<i;t++)At.fromBufferAttribute(this,t),At.transformDirection(e),this.setXYZ(t,At.x,At.y,At.z);return this}set(e,t=0){return this.array.set(e,t),this}getComponent(e,t){let i=this.array[e*this.itemSize+t];return this.normalized&&(i=In(i,this.array)),i}setComponent(e,t,i){return this.normalized&&(i=mt(i,this.array)),this.array[e*this.itemSize+t]=i,this}getX(e){let t=this.array[e*this.itemSize];return this.normalized&&(t=In(t,this.array)),t}setX(e,t){return this.normalized&&(t=mt(t,this.array)),this.array[e*this.itemSize]=t,this}getY(e){let t=this.array[e*this.itemSize+1];return this.normalized&&(t=In(t,this.array)),t}setY(e,t){return this.normalized&&(t=mt(t,this.array)),this.array[e*this.itemSize+1]=t,this}getZ(e){let t=this.array[e*this.itemSize+2];return this.normalized&&(t=In(t,this.array)),t}setZ(e,t){return this.normalized&&(t=mt(t,this.array)),this.array[e*this.itemSize+2]=t,this}getW(e){let t=this.array[e*this.itemSize+3];return this.normalized&&(t=In(t,this.array)),t}setW(e,t){return this.normalized&&(t=mt(t,this.array)),this.array[e*this.itemSize+3]=t,this}setXY(e,t,i){return e*=this.itemSize,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array)),this.array[e+0]=t,this.array[e+1]=i,this}setXYZ(e,t,i,r){return e*=this.itemSize,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array),r=mt(r,this.array)),this.array[e+0]=t,this.array[e+1]=i,this.array[e+2]=r,this}setXYZW(e,t,i,r,s){return e*=this.itemSize,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array),r=mt(r,this.array),s=mt(s,this.array)),this.array[e+0]=t,this.array[e+1]=i,this.array[e+2]=r,this.array[e+3]=s,this}onUpload(e){return this.onUploadCallback=e,this}clone(){return new this.constructor(this.array,this.itemSize).copy(this)}toJSON(){let e={itemSize:this.itemSize,type:this.array.constructor.name,array:Array.from(this.array),normalized:this.normalized};return this.name!==""&&(e.name=this.name),this.usage!==mu&&(e.usage=this.usage),e}};var Qo=class extends on{constructor(e,t,i){super(new Uint16Array(e),t,i)}};var ea=class extends on{constructor(e,t,i){super(new Uint32Array(e),t,i)}};var _t=class extends on{constructor(e,t,i){super(new Float32Array(e),t,i)}},yy=0,gn=new at,mc=new Gt,Nr=new F,hn=new an,bs=new an,Dt=new F,Jt=class n extends Ai{constructor(){super(),this.isBufferGeometry=!0,Object.defineProperty(this,"id",{value:yy++}),this.uuid=zn(),this.name="",this.type="BufferGeometry",this.index=null,this.indirect=null,this.attributes={},this.morphAttributes={},this.morphTargetsRelative=!1,this.groups=[],this.boundingBox=null,this.boundingSphere=null,this.drawRange={start:0,count:1/0},this.userData={}}getIndex(){return this.index}setIndex(e){return Array.isArray(e)?this.index=new(gp(e)?ea:Qo)(e,1):this.index=e,this}setIndirect(e){return this.indirect=e,this}getIndirect(){return this.indirect}getAttribute(e){return this.attributes[e]}setAttribute(e,t){return this.attributes[e]=t,this}deleteAttribute(e){return delete this.attributes[e],this}hasAttribute(e){return this.attributes[e]!==void 0}addGroup(e,t,i=0){this.groups.push({start:e,count:t,materialIndex:i})}clearGroups(){this.groups=[]}setDrawRange(e,t){this.drawRange.start=e,this.drawRange.count=t}applyMatrix4(e){let t=this.attributes.position;t!==void 0&&(t.applyMatrix4(e),t.needsUpdate=!0);let i=this.attributes.normal;if(i!==void 0){let s=new et().getNormalMatrix(e);i.applyNormalMatrix(s),i.needsUpdate=!0}let r=this.attributes.tangent;return r!==void 0&&(r.transformDirection(e),r.needsUpdate=!0),this.boundingBox!==null&&this.computeBoundingBox(),this.boundingSphere!==null&&this.computeBoundingSphere(),this}applyQuaternion(e){return gn.makeRotationFromQuaternion(e),this.applyMatrix4(gn),this}rotateX(e){return gn.makeRotationX(e),this.applyMatrix4(gn),this}rotateY(e){return gn.makeRotationY(e),this.applyMatrix4(gn),this}rotateZ(e){return gn.makeRotationZ(e),this.applyMatrix4(gn),this}translate(e,t,i){return gn.makeTranslation(e,t,i),this.applyMatrix4(gn),this}scale(e,t,i){return gn.makeScale(e,t,i),this.applyMatrix4(gn),this}lookAt(e){return mc.lookAt(e),mc.updateMatrix(),this.applyMatrix4(mc.matrix),this}center(){return this.computeBoundingBox(),this.boundingBox.getCenter(Nr).negate(),this.translate(Nr.x,Nr.y,Nr.z),this}setFromPoints(e){let t=this.getAttribute("position");if(t===void 0){let i=[];for(let r=0,s=e.length;r<s;r++){let o=e[r];i.push(o.x,o.y,o.z||0)}this.setAttribute("position",new _t(i,3))}else{for(let i=0,r=t.count;i<r;i++){let s=e[i];t.setXYZ(i,s.x,s.y,s.z||0)}e.length>t.count&&console.warn("THREE.BufferGeometry: Buffer size too small for points data. Use .dispose() and create a new geometry."),t.needsUpdate=!0}return this}computeBoundingBox(){this.boundingBox===null&&(this.boundingBox=new an);let e=this.attributes.position,t=this.morphAttributes.position;if(e&&e.isGLBufferAttribute){console.error("THREE.BufferGeometry.computeBoundingBox(): GLBufferAttribute requires a manual bounding box.",this),this.boundingBox.set(new F(-1/0,-1/0,-1/0),new F(1/0,1/0,1/0));return}if(e!==void 0){if(this.boundingBox.setFromBufferAttribute(e),t)for(let i=0,r=t.length;i<r;i++){let s=t[i];hn.setFromBufferAttribute(s),this.morphTargetsRelative?(Dt.addVectors(this.boundingBox.min,hn.min),this.boundingBox.expandByPoint(Dt),Dt.addVectors(this.boundingBox.max,hn.max),this.boundingBox.expandByPoint(Dt)):(this.boundingBox.expandByPoint(hn.min),this.boundingBox.expandByPoint(hn.max))}}else this.boundingBox.makeEmpty();(isNaN(this.boundingBox.min.x)||isNaN(this.boundingBox.min.y)||isNaN(this.boundingBox.min.z))&&console.error('THREE.BufferGeometry.computeBoundingBox(): Computed min/max have NaN values. The "position" attribute is likely to have NaN values.',this)}computeBoundingSphere(){this.boundingSphere===null&&(this.boundingSphere=new yn);let e=this.attributes.position,t=this.morphAttributes.position;if(e&&e.isGLBufferAttribute){console.error("THREE.BufferGeometry.computeBoundingSphere(): GLBufferAttribute requires a manual bounding sphere.",this),this.boundingSphere.set(new F,1/0);return}if(e){let i=this.boundingSphere.center;if(hn.setFromBufferAttribute(e),t)for(let s=0,o=t.length;s<o;s++){let a=t[s];bs.setFromBufferAttribute(a),this.morphTargetsRelative?(Dt.addVectors(hn.min,bs.min),hn.expandByPoint(Dt),Dt.addVectors(hn.max,bs.max),hn.expandByPoint(Dt)):(hn.expandByPoint(bs.min),hn.expandByPoint(bs.max))}hn.getCenter(i);let r=0;for(let s=0,o=e.count;s<o;s++)Dt.fromBufferAttribute(e,s),r=Math.max(r,i.distanceToSquared(Dt));if(t)for(let s=0,o=t.length;s<o;s++){let a=t[s],l=this.morphTargetsRelative;for(let c=0,u=a.count;c<u;c++)Dt.fromBufferAttribute(a,c),l&&(Nr.fromBufferAttribute(e,c),Dt.add(Nr)),r=Math.max(r,i.distanceToSquared(Dt))}this.boundingSphere.radius=Math.sqrt(r),isNaN(this.boundingSphere.radius)&&console.error('THREE.BufferGeometry.computeBoundingSphere(): Computed radius is NaN. The "position" attribute is likely to have NaN values.',this)}}computeTangents(){let e=this.index,t=this.attributes;if(e===null||t.position===void 0||t.normal===void 0||t.uv===void 0){console.error("THREE.BufferGeometry: .computeTangents() failed. Missing required attributes (index, position, normal or uv)");return}let i=t.position,r=t.normal,s=t.uv;this.hasAttribute("tangent")===!1&&this.setAttribute("tangent",new on(new Float32Array(4*i.count),4));let o=this.getAttribute("tangent"),a=[],l=[];for(let I=0;I<i.count;I++)a[I]=new F,l[I]=new F;let c=new F,u=new F,h=new F,d=new Se,f=new Se,g=new Se,x=new F,m=new F;function p(I,w,_){c.fromBufferAttribute(i,I),u.fromBufferAttribute(i,w),h.fromBufferAttribute(i,_),d.fromBufferAttribute(s,I),f.fromBufferAttribute(s,w),g.fromBufferAttribute(s,_),u.sub(c),h.sub(c),f.sub(d),g.sub(d);let P=1/(f.x*g.y-g.x*f.y);isFinite(P)&&(x.copy(u).multiplyScalar(g.y).addScaledVector(h,-f.y).multiplyScalar(P),m.copy(h).multiplyScalar(f.x).addScaledVector(u,-g.x).multiplyScalar(P),a[I].add(x),a[w].add(x),a[_].add(x),l[I].add(m),l[w].add(m),l[_].add(m))}let C=this.groups;C.length===0&&(C=[{start:0,count:e.count}]);for(let I=0,w=C.length;I<w;++I){let _=C[I],P=_.start,B=_.count;for(let H=P,W=P+B;H<W;H+=3)p(e.getX(H+0),e.getX(H+1),e.getX(H+2))}let S=new F,y=new F,T=new F,A=new F;function E(I){T.fromBufferAttribute(r,I),A.copy(T);let w=a[I];S.copy(w),S.sub(T.multiplyScalar(T.dot(w))).normalize(),y.crossVectors(A,w);let P=y.dot(l[I])<0?-1:1;o.setXYZW(I,S.x,S.y,S.z,P)}for(let I=0,w=C.length;I<w;++I){let _=C[I],P=_.start,B=_.count;for(let H=P,W=P+B;H<W;H+=3)E(e.getX(H+0)),E(e.getX(H+1)),E(e.getX(H+2))}}computeVertexNormals(){let e=this.index,t=this.getAttribute("position");if(t!==void 0){let i=this.getAttribute("normal");if(i===void 0)i=new on(new Float32Array(t.count*3),3),this.setAttribute("normal",i);else for(let d=0,f=i.count;d<f;d++)i.setXYZ(d,0,0,0);let r=new F,s=new F,o=new F,a=new F,l=new F,c=new F,u=new F,h=new F;if(e)for(let d=0,f=e.count;d<f;d+=3){let g=e.getX(d+0),x=e.getX(d+1),m=e.getX(d+2);r.fromBufferAttribute(t,g),s.fromBufferAttribute(t,x),o.fromBufferAttribute(t,m),u.subVectors(o,s),h.subVectors(r,s),u.cross(h),a.fromBufferAttribute(i,g),l.fromBufferAttribute(i,x),c.fromBufferAttribute(i,m),a.add(u),l.add(u),c.add(u),i.setXYZ(g,a.x,a.y,a.z),i.setXYZ(x,l.x,l.y,l.z),i.setXYZ(m,c.x,c.y,c.z)}else for(let d=0,f=t.count;d<f;d+=3)r.fromBufferAttribute(t,d+0),s.fromBufferAttribute(t,d+1),o.fromBufferAttribute(t,d+2),u.subVectors(o,s),h.subVectors(r,s),u.cross(h),i.setXYZ(d+0,u.x,u.y,u.z),i.setXYZ(d+1,u.x,u.y,u.z),i.setXYZ(d+2,u.x,u.y,u.z);this.normalizeNormals(),i.needsUpdate=!0}}normalizeNormals(){let e=this.attributes.normal;for(let t=0,i=e.count;t<i;t++)Dt.fromBufferAttribute(e,t),Dt.normalize(),e.setXYZ(t,Dt.x,Dt.y,Dt.z)}toNonIndexed(){function e(a,l){let c=a.array,u=a.itemSize,h=a.normalized,d=new c.constructor(l.length*u),f=0,g=0;for(let x=0,m=l.length;x<m;x++){a.isInterleavedBufferAttribute?f=l[x]*a.data.stride+a.offset:f=l[x]*u;for(let p=0;p<u;p++)d[g++]=c[f++]}return new on(d,u,h)}if(this.index===null)return console.warn("THREE.BufferGeometry.toNonIndexed(): BufferGeometry is already non-indexed."),this;let t=new n,i=this.index.array,r=this.attributes;for(let a in r){let l=r[a],c=e(l,i);t.setAttribute(a,c)}let s=this.morphAttributes;for(let a in s){let l=[],c=s[a];for(let u=0,h=c.length;u<h;u++){let d=c[u],f=e(d,i);l.push(f)}t.morphAttributes[a]=l}t.morphTargetsRelative=this.morphTargetsRelative;let o=this.groups;for(let a=0,l=o.length;a<l;a++){let c=o[a];t.addGroup(c.start,c.count,c.materialIndex)}return t}toJSON(){let e={metadata:{version:4.6,type:"BufferGeometry",generator:"BufferGeometry.toJSON"}};if(e.uuid=this.uuid,e.type=this.type,this.name!==""&&(e.name=this.name),Object.keys(this.userData).length>0&&(e.userData=this.userData),this.parameters!==void 0){let l=this.parameters;for(let c in l)l[c]!==void 0&&(e[c]=l[c]);return e}e.data={attributes:{}};let t=this.index;t!==null&&(e.data.index={type:t.array.constructor.name,array:Array.prototype.slice.call(t.array)});let i=this.attributes;for(let l in i){let c=i[l];e.data.attributes[l]=c.toJSON(e.data)}let r={},s=!1;for(let l in this.morphAttributes){let c=this.morphAttributes[l],u=[];for(let h=0,d=c.length;h<d;h++){let f=c[h];u.push(f.toJSON(e.data))}u.length>0&&(r[l]=u,s=!0)}s&&(e.data.morphAttributes=r,e.data.morphTargetsRelative=this.morphTargetsRelative);let o=this.groups;o.length>0&&(e.data.groups=JSON.parse(JSON.stringify(o)));let a=this.boundingSphere;return a!==null&&(e.data.boundingSphere={center:a.center.toArray(),radius:a.radius}),e}clone(){return new this.constructor().copy(this)}copy(e){this.index=null,this.attributes={},this.morphAttributes={},this.groups=[],this.boundingBox=null,this.boundingSphere=null;let t={};this.name=e.name;let i=e.index;i!==null&&this.setIndex(i.clone(t));let r=e.attributes;for(let c in r){let u=r[c];this.setAttribute(c,u.clone(t))}let s=e.morphAttributes;for(let c in s){let u=[],h=s[c];for(let d=0,f=h.length;d<f;d++)u.push(h[d].clone(t));this.morphAttributes[c]=u}this.morphTargetsRelative=e.morphTargetsRelative;let o=e.groups;for(let c=0,u=o.length;c<u;c++){let h=o[c];this.addGroup(h.start,h.count,h.materialIndex)}let a=e.boundingBox;a!==null&&(this.boundingBox=a.clone());let l=e.boundingSphere;return l!==null&&(this.boundingSphere=l.clone()),this.drawRange.start=e.drawRange.start,this.drawRange.count=e.drawRange.count,this.userData=e.userData,this}dispose(){this.dispatchEvent({type:"dispose"})}},uf=new at,$i=new Us,wo=new yn,hf=new F,Eo=new F,Ao=new F,To=new F,gc=new F,Ro=new F,df=new F,Co=new F,Ot=class extends Gt{constructor(e=new Jt,t=new ir){super(),this.isMesh=!0,this.type="Mesh",this.geometry=e,this.material=t,this.updateMorphTargets()}copy(e,t){return super.copy(e,t),e.morphTargetInfluences!==void 0&&(this.morphTargetInfluences=e.morphTargetInfluences.slice()),e.morphTargetDictionary!==void 0&&(this.morphTargetDictionary=Object.assign({},e.morphTargetDictionary)),this.material=Array.isArray(e.material)?e.material.slice():e.material,this.geometry=e.geometry,this}updateMorphTargets(){let t=this.geometry.morphAttributes,i=Object.keys(t);if(i.length>0){let r=t[i[0]];if(r!==void 0){this.morphTargetInfluences=[],this.morphTargetDictionary={};for(let s=0,o=r.length;s<o;s++){let a=r[s].name||String(s);this.morphTargetInfluences.push(0),this.morphTargetDictionary[a]=s}}}}getVertexPosition(e,t){let i=this.geometry,r=i.attributes.position,s=i.morphAttributes.position,o=i.morphTargetsRelative;t.fromBufferAttribute(r,e);let a=this.morphTargetInfluences;if(s&&a){Ro.set(0,0,0);for(let l=0,c=s.length;l<c;l++){let u=a[l],h=s[l];u!==0&&(gc.fromBufferAttribute(h,e),o?Ro.addScaledVector(gc,u):Ro.addScaledVector(gc.sub(t),u))}t.add(Ro)}return t}raycast(e,t){let i=this.geometry,r=this.material,s=this.matrixWorld;r!==void 0&&(i.boundingSphere===null&&i.computeBoundingSphere(),wo.copy(i.boundingSphere),wo.applyMatrix4(s),$i.copy(e.ray).recast(e.near),!(wo.containsPoint($i.origin)===!1&&($i.intersectSphere(wo,hf)===null||$i.origin.distanceToSquared(hf)>(e.far-e.near)**2))&&(uf.copy(s).invert(),$i.copy(e.ray).applyMatrix4(uf),!(i.boundingBox!==null&&$i.intersectsBox(i.boundingBox)===!1)&&this._computeIntersections(e,t,$i)))}_computeIntersections(e,t,i){let r,s=this.geometry,o=this.material,a=s.index,l=s.attributes.position,c=s.attributes.uv,u=s.attributes.uv1,h=s.attributes.normal,d=s.groups,f=s.drawRange;if(a!==null)if(Array.isArray(o))for(let g=0,x=d.length;g<x;g++){let m=d[g],p=o[m.materialIndex],C=Math.max(m.start,f.start),S=Math.min(a.count,Math.min(m.start+m.count,f.start+f.count));for(let y=C,T=S;y<T;y+=3){let A=a.getX(y),E=a.getX(y+1),I=a.getX(y+2);r=Po(this,p,e,i,c,u,h,A,E,I),r&&(r.faceIndex=Math.floor(y/3),r.face.materialIndex=m.materialIndex,t.push(r))}}else{let g=Math.max(0,f.start),x=Math.min(a.count,f.start+f.count);for(let m=g,p=x;m<p;m+=3){let C=a.getX(m),S=a.getX(m+1),y=a.getX(m+2);r=Po(this,o,e,i,c,u,h,C,S,y),r&&(r.faceIndex=Math.floor(m/3),t.push(r))}}else if(l!==void 0)if(Array.isArray(o))for(let g=0,x=d.length;g<x;g++){let m=d[g],p=o[m.materialIndex],C=Math.max(m.start,f.start),S=Math.min(l.count,Math.min(m.start+m.count,f.start+f.count));for(let y=C,T=S;y<T;y+=3){let A=y,E=y+1,I=y+2;r=Po(this,p,e,i,c,u,h,A,E,I),r&&(r.faceIndex=Math.floor(y/3),r.face.materialIndex=m.materialIndex,t.push(r))}}else{let g=Math.max(0,f.start),x=Math.min(l.count,f.start+f.count);for(let m=g,p=x;m<p;m+=3){let C=m,S=m+1,y=m+2;r=Po(this,o,e,i,c,u,h,C,S,y),r&&(r.faceIndex=Math.floor(m/3),t.push(r))}}}};function _y(n,e,t,i,r,s,o,a){let l;if(e.side===sn?l=i.intersectTriangle(o,s,r,!0,a):l=i.intersectTriangle(r,s,o,e.side===Ei,a),l===null)return null;Co.copy(a),Co.applyMatrix4(n.matrixWorld);let c=t.ray.origin.distanceTo(Co);return c<t.near||c>t.far?null:{distance:c,point:Co.clone(),object:n}}function Po(n,e,t,i,r,s,o,a,l,c){n.getVertexPosition(a,Eo),n.getVertexPosition(l,Ao),n.getVertexPosition(c,To);let u=_y(n,e,t,i,Eo,Ao,To,df);if(u){let h=new F;ji.getBarycoord(df,Eo,Ao,To,h),r&&(u.uv=ji.getInterpolatedAttribute(r,a,l,c,h,new Se)),s&&(u.uv1=ji.getInterpolatedAttribute(s,a,l,c,h,new Se)),o&&(u.normal=ji.getInterpolatedAttribute(o,a,l,c,h,new F),u.normal.dot(i.direction)>0&&u.normal.multiplyScalar(-1));let d={a,b:l,c,normal:new F,materialIndex:0};ji.getNormal(Eo,Ao,To,d.normal),u.face=d,u.barycoord=h}return u}var Ri=class n extends Jt{constructor(e=1,t=1,i=1,r=1,s=1,o=1){super(),this.type="BoxGeometry",this.parameters={width:e,height:t,depth:i,widthSegments:r,heightSegments:s,depthSegments:o};let a=this;r=Math.floor(r),s=Math.floor(s),o=Math.floor(o);let l=[],c=[],u=[],h=[],d=0,f=0;g("z","y","x",-1,-1,i,t,e,o,s,0),g("z","y","x",1,-1,i,t,-e,o,s,1),g("x","z","y",1,1,e,i,t,r,o,2),g("x","z","y",1,-1,e,i,-t,r,o,3),g("x","y","z",1,-1,e,t,i,r,s,4),g("x","y","z",-1,-1,e,t,-i,r,s,5),this.setIndex(l),this.setAttribute("position",new _t(c,3)),this.setAttribute("normal",new _t(u,3)),this.setAttribute("uv",new _t(h,2));function g(x,m,p,C,S,y,T,A,E,I,w){let _=y/E,P=T/I,B=y/2,H=T/2,W=A/2,J=E+1,q=I+1,ne=0,$=0,fe=new F;for(let we=0;we<q;we++){let Ce=we*P-H;for(let Ue=0;Ue<J;Ue++){let ze=Ue*_-B;fe[x]=ze*C,fe[m]=Ce*S,fe[p]=W,c.push(fe.x,fe.y,fe.z),fe[x]=0,fe[m]=0,fe[p]=A>0?1:-1,u.push(fe.x,fe.y,fe.z),h.push(Ue/E),h.push(1-we/I),ne+=1}}for(let we=0;we<I;we++)for(let Ce=0;Ce<E;Ce++){let Ue=d+Ce+J*we,ze=d+Ce+J*(we+1),j=d+(Ce+1)+J*(we+1),ie=d+(Ce+1)+J*we;l.push(Ue,ze,ie),l.push(ze,j,ie),$+=6}a.addGroup(f,$,w),f+=$,d+=ne}}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}static fromJSON(e){return new n(e.width,e.height,e.depth,e.widthSegments,e.heightSegments,e.depthSegments)}};function Jr(n){let e={};for(let t in n){e[t]={};for(let i in n[t]){let r=n[t][i];r&&(r.isColor||r.isMatrix3||r.isMatrix4||r.isVector2||r.isVector3||r.isVector4||r.isTexture||r.isQuaternion)?r.isRenderTargetTexture?(console.warn("UniformsUtils: Textures of render targets cannot be cloned via cloneUniforms() or mergeUniforms()."),e[t][i]=null):e[t][i]=r.clone():Array.isArray(r)?e[t][i]=r.slice():e[t][i]=r}}return e}function Zt(n){let e={};for(let t=0;t<n.length;t++){let i=Jr(n[t]);for(let r in i)e[r]=i[r]}return e}function vy(n){let e=[];for(let t=0;t<n.length;t++)e.push(n[t].clone());return e}function yp(n){let e=n.getRenderTarget();return e===null?n.outputColorSpace:e.isXRRenderTarget===!0?e.texture.colorSpace:ct.workingColorSpace}var Pa={clone:Jr,merge:Zt},by=`void main() {
	gl_Position = projectionMatrix * modelViewMatrix * vec4( position, 1.0 );
}`,My=`void main() {
	gl_FragColor = vec4( 1.0, 0.0, 0.0, 1.0 );
}`,_n=class extends Ti{static get type(){return"ShaderMaterial"}constructor(e){super(),this.isShaderMaterial=!0,this.defines={},this.uniforms={},this.uniformsGroups=[],this.vertexShader=by,this.fragmentShader=My,this.linewidth=1,this.wireframe=!1,this.wireframeLinewidth=1,this.fog=!1,this.lights=!1,this.clipping=!1,this.forceSinglePass=!0,this.extensions={clipCullDistance:!1,multiDraw:!1},this.defaultAttributeValues={color:[1,1,1],uv:[0,0],uv1:[0,0]},this.index0AttributeName=void 0,this.uniformsNeedUpdate=!1,this.glslVersion=null,e!==void 0&&this.setValues(e)}copy(e){return super.copy(e),this.fragmentShader=e.fragmentShader,this.vertexShader=e.vertexShader,this.uniforms=Jr(e.uniforms),this.uniformsGroups=vy(e.uniformsGroups),this.defines=Object.assign({},e.defines),this.wireframe=e.wireframe,this.wireframeLinewidth=e.wireframeLinewidth,this.fog=e.fog,this.lights=e.lights,this.clipping=e.clipping,this.extensions=Object.assign({},e.extensions),this.glslVersion=e.glslVersion,this}toJSON(e){let t=super.toJSON(e);t.glslVersion=this.glslVersion,t.uniforms={};for(let r in this.uniforms){let o=this.uniforms[r].value;o&&o.isTexture?t.uniforms[r]={type:"t",value:o.toJSON(e).uuid}:o&&o.isColor?t.uniforms[r]={type:"c",value:o.getHex()}:o&&o.isVector2?t.uniforms[r]={type:"v2",value:o.toArray()}:o&&o.isVector3?t.uniforms[r]={type:"v3",value:o.toArray()}:o&&o.isVector4?t.uniforms[r]={type:"v4",value:o.toArray()}:o&&o.isMatrix3?t.uniforms[r]={type:"m3",value:o.toArray()}:o&&o.isMatrix4?t.uniforms[r]={type:"m4",value:o.toArray()}:t.uniforms[r]={value:o}}Object.keys(this.defines).length>0&&(t.defines=this.defines),t.vertexShader=this.vertexShader,t.fragmentShader=this.fragmentShader,t.lights=this.lights,t.clipping=this.clipping;let i={};for(let r in this.extensions)this.extensions[r]===!0&&(i[r]=!0);return Object.keys(i).length>0&&(t.extensions=i),t}},ta=class extends Gt{constructor(){super(),this.isCamera=!0,this.type="Camera",this.matrixWorldInverse=new at,this.projectionMatrix=new at,this.projectionMatrixInverse=new at,this.coordinateSystem=ri}copy(e,t){return super.copy(e,t),this.matrixWorldInverse.copy(e.matrixWorldInverse),this.projectionMatrix.copy(e.projectionMatrix),this.projectionMatrixInverse.copy(e.projectionMatrixInverse),this.coordinateSystem=e.coordinateSystem,this}getWorldDirection(e){return super.getWorldDirection(e).negate()}updateMatrixWorld(e){super.updateMatrixWorld(e),this.matrixWorldInverse.copy(this.matrixWorld).invert()}updateWorldMatrix(e,t){super.updateWorldMatrix(e,t),this.matrixWorldInverse.copy(this.matrixWorld).invert()}clone(){return new this.constructor().copy(this)}},bi=new F,ff=new Se,pf=new Se,dn=class extends ta{constructor(e=50,t=1,i=.1,r=2e3){super(),this.isPerspectiveCamera=!0,this.type="PerspectiveCamera",this.fov=e,this.zoom=1,this.near=i,this.far=r,this.focus=10,this.aspect=t,this.view=null,this.filmGauge=35,this.filmOffset=0,this.updateProjectionMatrix()}copy(e,t){return super.copy(e,t),this.fov=e.fov,this.zoom=e.zoom,this.near=e.near,this.far=e.far,this.focus=e.focus,this.aspect=e.aspect,this.view=e.view===null?null:Object.assign({},e.view),this.filmGauge=e.filmGauge,this.filmOffset=e.filmOffset,this}setFocalLength(e){let t=.5*this.getFilmHeight()/e;this.fov=Ns*2*Math.atan(t),this.updateProjectionMatrix()}getFocalLength(){let e=Math.tan(Ts*.5*this.fov);return .5*this.getFilmHeight()/e}getEffectiveFOV(){return Ns*2*Math.atan(Math.tan(Ts*.5*this.fov)/this.zoom)}getFilmWidth(){return this.filmGauge*Math.min(this.aspect,1)}getFilmHeight(){return this.filmGauge/Math.max(this.aspect,1)}getViewBounds(e,t,i){bi.set(-1,-1,.5).applyMatrix4(this.projectionMatrixInverse),t.set(bi.x,bi.y).multiplyScalar(-e/bi.z),bi.set(1,1,.5).applyMatrix4(this.projectionMatrixInverse),i.set(bi.x,bi.y).multiplyScalar(-e/bi.z)}getViewSize(e,t){return this.getViewBounds(e,ff,pf),t.subVectors(pf,ff)}setViewOffset(e,t,i,r,s,o){this.aspect=e/t,this.view===null&&(this.view={enabled:!0,fullWidth:1,fullHeight:1,offsetX:0,offsetY:0,width:1,height:1}),this.view.enabled=!0,this.view.fullWidth=e,this.view.fullHeight=t,this.view.offsetX=i,this.view.offsetY=r,this.view.width=s,this.view.height=o,this.updateProjectionMatrix()}clearViewOffset(){this.view!==null&&(this.view.enabled=!1),this.updateProjectionMatrix()}updateProjectionMatrix(){let e=this.near,t=e*Math.tan(Ts*.5*this.fov)/this.zoom,i=2*t,r=this.aspect*i,s=-.5*r,o=this.view;if(this.view!==null&&this.view.enabled){let l=o.fullWidth,c=o.fullHeight;s+=o.offsetX*r/l,t-=o.offsetY*i/c,r*=o.width/l,i*=o.height/c}let a=this.filmOffset;a!==0&&(s+=e*a/this.getFilmWidth()),this.projectionMatrix.makePerspective(s,s+r,t,t-i,e,this.far,this.coordinateSystem),this.projectionMatrixInverse.copy(this.projectionMatrix).invert()}toJSON(e){let t=super.toJSON(e);return t.object.fov=this.fov,t.object.zoom=this.zoom,t.object.near=this.near,t.object.far=this.far,t.object.focus=this.focus,t.object.aspect=this.aspect,this.view!==null&&(t.object.view=Object.assign({},this.view)),t.object.filmGauge=this.filmGauge,t.object.filmOffset=this.filmOffset,t}},Ur=-90,Fr=1,_u=class extends Gt{constructor(e,t,i){super(),this.type="CubeCamera",this.renderTarget=i,this.coordinateSystem=null,this.activeMipmapLevel=0;let r=new dn(Ur,Fr,e,t);r.layers=this.layers,this.add(r);let s=new dn(Ur,Fr,e,t);s.layers=this.layers,this.add(s);let o=new dn(Ur,Fr,e,t);o.layers=this.layers,this.add(o);let a=new dn(Ur,Fr,e,t);a.layers=this.layers,this.add(a);let l=new dn(Ur,Fr,e,t);l.layers=this.layers,this.add(l);let c=new dn(Ur,Fr,e,t);c.layers=this.layers,this.add(c)}updateCoordinateSystem(){let e=this.coordinateSystem,t=this.children.concat(),[i,r,s,o,a,l]=t;for(let c of t)this.remove(c);if(e===ri)i.up.set(0,1,0),i.lookAt(1,0,0),r.up.set(0,1,0),r.lookAt(-1,0,0),s.up.set(0,0,-1),s.lookAt(0,1,0),o.up.set(0,0,1),o.lookAt(0,-1,0),a.up.set(0,1,0),a.lookAt(0,0,1),l.up.set(0,1,0),l.lookAt(0,0,-1);else if(e===Zo)i.up.set(0,-1,0),i.lookAt(-1,0,0),r.up.set(0,-1,0),r.lookAt(1,0,0),s.up.set(0,0,1),s.lookAt(0,1,0),o.up.set(0,0,-1),o.lookAt(0,-1,0),a.up.set(0,-1,0),a.lookAt(0,0,1),l.up.set(0,-1,0),l.lookAt(0,0,-1);else throw new Error("THREE.CubeCamera.updateCoordinateSystem(): Invalid coordinate system: "+e);for(let c of t)this.add(c),c.updateMatrixWorld()}update(e,t){this.parent===null&&this.updateMatrixWorld();let{renderTarget:i,activeMipmapLevel:r}=this;this.coordinateSystem!==e.coordinateSystem&&(this.coordinateSystem=e.coordinateSystem,this.updateCoordinateSystem());let[s,o,a,l,c,u]=this.children,h=e.getRenderTarget(),d=e.getActiveCubeFace(),f=e.getActiveMipmapLevel(),g=e.xr.enabled;e.xr.enabled=!1;let x=i.texture.generateMipmaps;i.texture.generateMipmaps=!1,e.setRenderTarget(i,0,r),e.render(t,s),e.setRenderTarget(i,1,r),e.render(t,o),e.setRenderTarget(i,2,r),e.render(t,a),e.setRenderTarget(i,3,r),e.render(t,l),e.setRenderTarget(i,4,r),e.render(t,c),i.texture.generateMipmaps=x,e.setRenderTarget(i,5,r),e.render(t,u),e.setRenderTarget(h,d,f),e.xr.enabled=g,i.texture.needsPMREMUpdate=!0}},na=class extends pn{constructor(e,t,i,r,s,o,a,l,c,u){e=e!==void 0?e:[],t=t!==void 0?t:qr,super(e,t,i,r,s,o,a,l,c,u),this.isCubeTexture=!0,this.flipY=!1}get images(){return this.image}set images(e){this.image=e}},vu=class extends ai{constructor(e=1,t={}){super(e,e,t),this.isWebGLCubeRenderTarget=!0;let i={width:e,height:e,depth:1},r=[i,i,i,i,i,i];this.texture=new na(r,t.mapping,t.wrapS,t.wrapT,t.magFilter,t.minFilter,t.format,t.type,t.anisotropy,t.colorSpace),this.texture.isRenderTargetTexture=!0,this.texture.generateMipmaps=t.generateMipmaps!==void 0?t.generateMipmaps:!1,this.texture.minFilter=t.minFilter!==void 0?t.minFilter:kn}fromEquirectangularTexture(e,t){this.texture.type=t.type,this.texture.colorSpace=t.colorSpace,this.texture.generateMipmaps=t.generateMipmaps,this.texture.minFilter=t.minFilter,this.texture.magFilter=t.magFilter;let i={uniforms:{tEquirect:{value:null}},vertexShader:`

				varying vec3 vWorldDirection;

				vec3 transformDirection( in vec3 dir, in mat4 matrix ) {

					return normalize( ( matrix * vec4( dir, 0.0 ) ).xyz );

				}

				void main() {

					vWorldDirection = transformDirection( position, modelMatrix );

					#include <begin_vertex>
					#include <project_vertex>

				}
			`,fragmentShader:`

				uniform sampler2D tEquirect;

				varying vec3 vWorldDirection;

				#include <common>

				void main() {

					vec3 direction = normalize( vWorldDirection );

					vec2 sampleUV = equirectUv( direction );

					gl_FragColor = texture2D( tEquirect, sampleUV );

				}
			`},r=new Ri(5,5,5),s=new _n({name:"CubemapFromEquirect",uniforms:Jr(i.uniforms),vertexShader:i.vertexShader,fragmentShader:i.fragmentShader,side:sn,blending:Si});s.uniforms.tEquirect.value=t;let o=new Ot(r,s),a=t.minFilter;return t.minFilter===tr&&(t.minFilter=kn),new _u(1,10,this).update(e,o),t.minFilter=a,o.geometry.dispose(),o.material.dispose(),this}clear(e,t,i,r){let s=e.getRenderTarget();for(let o=0;o<6;o++)e.setRenderTarget(this,o),e.clear(t,i,r);e.setRenderTarget(s)}},xc=new F,Sy=new F,wy=new et,ni=class{constructor(e=new F(1,0,0),t=0){this.isPlane=!0,this.normal=e,this.constant=t}set(e,t){return this.normal.copy(e),this.constant=t,this}setComponents(e,t,i,r){return this.normal.set(e,t,i),this.constant=r,this}setFromNormalAndCoplanarPoint(e,t){return this.normal.copy(e),this.constant=-t.dot(this.normal),this}setFromCoplanarPoints(e,t,i){let r=xc.subVectors(i,t).cross(Sy.subVectors(e,t)).normalize();return this.setFromNormalAndCoplanarPoint(r,e),this}copy(e){return this.normal.copy(e.normal),this.constant=e.constant,this}normalize(){let e=1/this.normal.length();return this.normal.multiplyScalar(e),this.constant*=e,this}negate(){return this.constant*=-1,this.normal.negate(),this}distanceToPoint(e){return this.normal.dot(e)+this.constant}distanceToSphere(e){return this.distanceToPoint(e.center)-e.radius}projectPoint(e,t){return t.copy(e).addScaledVector(this.normal,-this.distanceToPoint(e))}intersectLine(e,t){let i=e.delta(xc),r=this.normal.dot(i);if(r===0)return this.distanceToPoint(e.start)===0?t.copy(e.start):null;let s=-(e.start.dot(this.normal)+this.constant)/r;return s<0||s>1?null:t.copy(e.start).addScaledVector(i,s)}intersectsLine(e){let t=this.distanceToPoint(e.start),i=this.distanceToPoint(e.end);return t<0&&i>0||i<0&&t>0}intersectsBox(e){return e.intersectsPlane(this)}intersectsSphere(e){return e.intersectsPlane(this)}coplanarPoint(e){return e.copy(this.normal).multiplyScalar(-this.constant)}applyMatrix4(e,t){let i=t||wy.getNormalMatrix(e),r=this.coplanarPoint(xc).applyMatrix4(e),s=this.normal.applyMatrix3(i).normalize();return this.constant=-r.dot(s),this}translate(e){return this.constant-=e.dot(this.normal),this}equals(e){return e.normal.equals(this.normal)&&e.constant===this.constant}clone(){return new this.constructor().copy(this)}},qi=new yn,Io=new F,Os=class{constructor(e=new ni,t=new ni,i=new ni,r=new ni,s=new ni,o=new ni){this.planes=[e,t,i,r,s,o]}set(e,t,i,r,s,o){let a=this.planes;return a[0].copy(e),a[1].copy(t),a[2].copy(i),a[3].copy(r),a[4].copy(s),a[5].copy(o),this}copy(e){let t=this.planes;for(let i=0;i<6;i++)t[i].copy(e.planes[i]);return this}setFromProjectionMatrix(e,t=ri){let i=this.planes,r=e.elements,s=r[0],o=r[1],a=r[2],l=r[3],c=r[4],u=r[5],h=r[6],d=r[7],f=r[8],g=r[9],x=r[10],m=r[11],p=r[12],C=r[13],S=r[14],y=r[15];if(i[0].setComponents(l-s,d-c,m-f,y-p).normalize(),i[1].setComponents(l+s,d+c,m+f,y+p).normalize(),i[2].setComponents(l+o,d+u,m+g,y+C).normalize(),i[3].setComponents(l-o,d-u,m-g,y-C).normalize(),i[4].setComponents(l-a,d-h,m-x,y-S).normalize(),t===ri)i[5].setComponents(l+a,d+h,m+x,y+S).normalize();else if(t===Zo)i[5].setComponents(a,h,x,S).normalize();else throw new Error("THREE.Frustum.setFromProjectionMatrix(): Invalid coordinate system: "+t);return this}intersectsObject(e){if(e.boundingSphere!==void 0)e.boundingSphere===null&&e.computeBoundingSphere(),qi.copy(e.boundingSphere).applyMatrix4(e.matrixWorld);else{let t=e.geometry;t.boundingSphere===null&&t.computeBoundingSphere(),qi.copy(t.boundingSphere).applyMatrix4(e.matrixWorld)}return this.intersectsSphere(qi)}intersectsSprite(e){return qi.center.set(0,0,0),qi.radius=.7071067811865476,qi.applyMatrix4(e.matrixWorld),this.intersectsSphere(qi)}intersectsSphere(e){let t=this.planes,i=e.center,r=-e.radius;for(let s=0;s<6;s++)if(t[s].distanceToPoint(i)<r)return!1;return!0}intersectsBox(e){let t=this.planes;for(let i=0;i<6;i++){let r=t[i];if(Io.x=r.normal.x>0?e.max.x:e.min.x,Io.y=r.normal.y>0?e.max.y:e.min.y,Io.z=r.normal.z>0?e.max.z:e.min.z,r.distanceToPoint(Io)<0)return!1}return!0}containsPoint(e){let t=this.planes;for(let i=0;i<6;i++)if(t[i].distanceToPoint(e)<0)return!1;return!0}clone(){return new this.constructor().copy(this)}};function _p(){let n=null,e=!1,t=null,i=null;function r(s,o){t(s,o),i=n.requestAnimationFrame(r)}return{start:function(){e!==!0&&t!==null&&(i=n.requestAnimationFrame(r),e=!0)},stop:function(){n.cancelAnimationFrame(i),e=!1},setAnimationLoop:function(s){t=s},setContext:function(s){n=s}}}function Ey(n){let e=new WeakMap;function t(a,l){let c=a.array,u=a.usage,h=c.byteLength,d=n.createBuffer();n.bindBuffer(l,d),n.bufferData(l,c,u),a.onUploadCallback();let f;if(c instanceof Float32Array)f=n.FLOAT;else if(c instanceof Uint16Array)a.isFloat16BufferAttribute?f=n.HALF_FLOAT:f=n.UNSIGNED_SHORT;else if(c instanceof Int16Array)f=n.SHORT;else if(c instanceof Uint32Array)f=n.UNSIGNED_INT;else if(c instanceof Int32Array)f=n.INT;else if(c instanceof Int8Array)f=n.BYTE;else if(c instanceof Uint8Array)f=n.UNSIGNED_BYTE;else if(c instanceof Uint8ClampedArray)f=n.UNSIGNED_BYTE;else throw new Error("THREE.WebGLAttributes: Unsupported buffer data format: "+c);return{buffer:d,type:f,bytesPerElement:c.BYTES_PER_ELEMENT,version:a.version,size:h}}function i(a,l,c){let u=l.array,h=l.updateRanges;if(n.bindBuffer(c,a),h.length===0)n.bufferSubData(c,0,u);else{h.sort((f,g)=>f.start-g.start);let d=0;for(let f=1;f<h.length;f++){let g=h[d],x=h[f];x.start<=g.start+g.count+1?g.count=Math.max(g.count,x.start+x.count-g.start):(++d,h[d]=x)}h.length=d+1;for(let f=0,g=h.length;f<g;f++){let x=h[f];n.bufferSubData(c,x.start*u.BYTES_PER_ELEMENT,u,x.start,x.count)}l.clearUpdateRanges()}l.onUploadCallback()}function r(a){return a.isInterleavedBufferAttribute&&(a=a.data),e.get(a)}function s(a){a.isInterleavedBufferAttribute&&(a=a.data);let l=e.get(a);l&&(n.deleteBuffer(l.buffer),e.delete(a))}function o(a,l){if(a.isInterleavedBufferAttribute&&(a=a.data),a.isGLBufferAttribute){let u=e.get(a);(!u||u.version<a.version)&&e.set(a,{buffer:a.buffer,type:a.type,bytesPerElement:a.elementSize,version:a.version});return}let c=e.get(a);if(c===void 0)e.set(a,t(a,l));else if(c.version<a.version){if(c.size!==a.array.byteLength)throw new Error("THREE.WebGLAttributes: The size of the buffer attribute's array buffer does not match the original size. Resizing buffer attributes is not supported.");i(c.buffer,a,l),c.version=a.version}}return{get:r,remove:s,update:o}}var ia=class n extends Jt{constructor(e=1,t=1,i=1,r=1){super(),this.type="PlaneGeometry",this.parameters={width:e,height:t,widthSegments:i,heightSegments:r};let s=e/2,o=t/2,a=Math.floor(i),l=Math.floor(r),c=a+1,u=l+1,h=e/a,d=t/l,f=[],g=[],x=[],m=[];for(let p=0;p<u;p++){let C=p*d-o;for(let S=0;S<c;S++){let y=S*h-s;g.push(y,-C,0),x.push(0,0,1),m.push(S/a),m.push(1-p/l)}}for(let p=0;p<l;p++)for(let C=0;C<a;C++){let S=C+c*p,y=C+c*(p+1),T=C+1+c*(p+1),A=C+1+c*p;f.push(S,y,A),f.push(y,T,A)}this.setIndex(f),this.setAttribute("position",new _t(g,3)),this.setAttribute("normal",new _t(x,3)),this.setAttribute("uv",new _t(m,2))}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}static fromJSON(e){return new n(e.width,e.height,e.widthSegments,e.heightSegments)}},Ay=`#ifdef USE_ALPHAHASH
	if ( diffuseColor.a < getAlphaHashThreshold( vPosition ) ) discard;
#endif`,Ty=`#ifdef USE_ALPHAHASH
	const float ALPHA_HASH_SCALE = 0.05;
	float hash2D( vec2 value ) {
		return fract( 1.0e4 * sin( 17.0 * value.x + 0.1 * value.y ) * ( 0.1 + abs( sin( 13.0 * value.y + value.x ) ) ) );
	}
	float hash3D( vec3 value ) {
		return hash2D( vec2( hash2D( value.xy ), value.z ) );
	}
	float getAlphaHashThreshold( vec3 position ) {
		float maxDeriv = max(
			length( dFdx( position.xyz ) ),
			length( dFdy( position.xyz ) )
		);
		float pixScale = 1.0 / ( ALPHA_HASH_SCALE * maxDeriv );
		vec2 pixScales = vec2(
			exp2( floor( log2( pixScale ) ) ),
			exp2( ceil( log2( pixScale ) ) )
		);
		vec2 alpha = vec2(
			hash3D( floor( pixScales.x * position.xyz ) ),
			hash3D( floor( pixScales.y * position.xyz ) )
		);
		float lerpFactor = fract( log2( pixScale ) );
		float x = ( 1.0 - lerpFactor ) * alpha.x + lerpFactor * alpha.y;
		float a = min( lerpFactor, 1.0 - lerpFactor );
		vec3 cases = vec3(
			x * x / ( 2.0 * a * ( 1.0 - a ) ),
			( x - 0.5 * a ) / ( 1.0 - a ),
			1.0 - ( ( 1.0 - x ) * ( 1.0 - x ) / ( 2.0 * a * ( 1.0 - a ) ) )
		);
		float threshold = ( x < ( 1.0 - a ) )
			? ( ( x < a ) ? cases.x : cases.y )
			: cases.z;
		return clamp( threshold , 1.0e-6, 1.0 );
	}
#endif`,Ry=`#ifdef USE_ALPHAMAP
	diffuseColor.a *= texture2D( alphaMap, vAlphaMapUv ).g;
#endif`,Cy=`#ifdef USE_ALPHAMAP
	uniform sampler2D alphaMap;
#endif`,Py=`#ifdef USE_ALPHATEST
	#ifdef ALPHA_TO_COVERAGE
	diffuseColor.a = smoothstep( alphaTest, alphaTest + fwidth( diffuseColor.a ), diffuseColor.a );
	if ( diffuseColor.a == 0.0 ) discard;
	#else
	if ( diffuseColor.a < alphaTest ) discard;
	#endif
#endif`,Iy=`#ifdef USE_ALPHATEST
	uniform float alphaTest;
#endif`,Ly=`#ifdef USE_AOMAP
	float ambientOcclusion = ( texture2D( aoMap, vAoMapUv ).r - 1.0 ) * aoMapIntensity + 1.0;
	reflectedLight.indirectDiffuse *= ambientOcclusion;
	#if defined( USE_CLEARCOAT ) 
		clearcoatSpecularIndirect *= ambientOcclusion;
	#endif
	#if defined( USE_SHEEN ) 
		sheenSpecularIndirect *= ambientOcclusion;
	#endif
	#if defined( USE_ENVMAP ) && defined( STANDARD )
		float dotNV = saturate( dot( geometryNormal, geometryViewDir ) );
		reflectedLight.indirectSpecular *= computeSpecularOcclusion( dotNV, ambientOcclusion, material.roughness );
	#endif
#endif`,Dy=`#ifdef USE_AOMAP
	uniform sampler2D aoMap;
	uniform float aoMapIntensity;
#endif`,Ny=`#ifdef USE_BATCHING
	#if ! defined( GL_ANGLE_multi_draw )
	#define gl_DrawID _gl_DrawID
	uniform int _gl_DrawID;
	#endif
	uniform highp sampler2D batchingTexture;
	uniform highp usampler2D batchingIdTexture;
	mat4 getBatchingMatrix( const in float i ) {
		int size = textureSize( batchingTexture, 0 ).x;
		int j = int( i ) * 4;
		int x = j % size;
		int y = j / size;
		vec4 v1 = texelFetch( batchingTexture, ivec2( x, y ), 0 );
		vec4 v2 = texelFetch( batchingTexture, ivec2( x + 1, y ), 0 );
		vec4 v3 = texelFetch( batchingTexture, ivec2( x + 2, y ), 0 );
		vec4 v4 = texelFetch( batchingTexture, ivec2( x + 3, y ), 0 );
		return mat4( v1, v2, v3, v4 );
	}
	float getIndirectIndex( const in int i ) {
		int size = textureSize( batchingIdTexture, 0 ).x;
		int x = i % size;
		int y = i / size;
		return float( texelFetch( batchingIdTexture, ivec2( x, y ), 0 ).r );
	}
#endif
#ifdef USE_BATCHING_COLOR
	uniform sampler2D batchingColorTexture;
	vec3 getBatchingColor( const in float i ) {
		int size = textureSize( batchingColorTexture, 0 ).x;
		int j = int( i );
		int x = j % size;
		int y = j / size;
		return texelFetch( batchingColorTexture, ivec2( x, y ), 0 ).rgb;
	}
#endif`,Uy=`#ifdef USE_BATCHING
	mat4 batchingMatrix = getBatchingMatrix( getIndirectIndex( gl_DrawID ) );
#endif`,Fy=`vec3 transformed = vec3( position );
#ifdef USE_ALPHAHASH
	vPosition = vec3( position );
#endif`,Oy=`vec3 objectNormal = vec3( normal );
#ifdef USE_TANGENT
	vec3 objectTangent = vec3( tangent.xyz );
#endif`,ky=`float G_BlinnPhong_Implicit( ) {
	return 0.25;
}
float D_BlinnPhong( const in float shininess, const in float dotNH ) {
	return RECIPROCAL_PI * ( shininess * 0.5 + 1.0 ) * pow( dotNH, shininess );
}
vec3 BRDF_BlinnPhong( const in vec3 lightDir, const in vec3 viewDir, const in vec3 normal, const in vec3 specularColor, const in float shininess ) {
	vec3 halfDir = normalize( lightDir + viewDir );
	float dotNH = saturate( dot( normal, halfDir ) );
	float dotVH = saturate( dot( viewDir, halfDir ) );
	vec3 F = F_Schlick( specularColor, 1.0, dotVH );
	float G = G_BlinnPhong_Implicit( );
	float D = D_BlinnPhong( shininess, dotNH );
	return F * ( G * D );
} // validated`,By=`#ifdef USE_IRIDESCENCE
	const mat3 XYZ_TO_REC709 = mat3(
		 3.2404542, -0.9692660,  0.0556434,
		-1.5371385,  1.8760108, -0.2040259,
		-0.4985314,  0.0415560,  1.0572252
	);
	vec3 Fresnel0ToIor( vec3 fresnel0 ) {
		vec3 sqrtF0 = sqrt( fresnel0 );
		return ( vec3( 1.0 ) + sqrtF0 ) / ( vec3( 1.0 ) - sqrtF0 );
	}
	vec3 IorToFresnel0( vec3 transmittedIor, float incidentIor ) {
		return pow2( ( transmittedIor - vec3( incidentIor ) ) / ( transmittedIor + vec3( incidentIor ) ) );
	}
	float IorToFresnel0( float transmittedIor, float incidentIor ) {
		return pow2( ( transmittedIor - incidentIor ) / ( transmittedIor + incidentIor ));
	}
	vec3 evalSensitivity( float OPD, vec3 shift ) {
		float phase = 2.0 * PI * OPD * 1.0e-9;
		vec3 val = vec3( 5.4856e-13, 4.4201e-13, 5.2481e-13 );
		vec3 pos = vec3( 1.6810e+06, 1.7953e+06, 2.2084e+06 );
		vec3 var = vec3( 4.3278e+09, 9.3046e+09, 6.6121e+09 );
		vec3 xyz = val * sqrt( 2.0 * PI * var ) * cos( pos * phase + shift ) * exp( - pow2( phase ) * var );
		xyz.x += 9.7470e-14 * sqrt( 2.0 * PI * 4.5282e+09 ) * cos( 2.2399e+06 * phase + shift[ 0 ] ) * exp( - 4.5282e+09 * pow2( phase ) );
		xyz /= 1.0685e-7;
		vec3 rgb = XYZ_TO_REC709 * xyz;
		return rgb;
	}
	vec3 evalIridescence( float outsideIOR, float eta2, float cosTheta1, float thinFilmThickness, vec3 baseF0 ) {
		vec3 I;
		float iridescenceIOR = mix( outsideIOR, eta2, smoothstep( 0.0, 0.03, thinFilmThickness ) );
		float sinTheta2Sq = pow2( outsideIOR / iridescenceIOR ) * ( 1.0 - pow2( cosTheta1 ) );
		float cosTheta2Sq = 1.0 - sinTheta2Sq;
		if ( cosTheta2Sq < 0.0 ) {
			return vec3( 1.0 );
		}
		float cosTheta2 = sqrt( cosTheta2Sq );
		float R0 = IorToFresnel0( iridescenceIOR, outsideIOR );
		float R12 = F_Schlick( R0, 1.0, cosTheta1 );
		float T121 = 1.0 - R12;
		float phi12 = 0.0;
		if ( iridescenceIOR < outsideIOR ) phi12 = PI;
		float phi21 = PI - phi12;
		vec3 baseIOR = Fresnel0ToIor( clamp( baseF0, 0.0, 0.9999 ) );		vec3 R1 = IorToFresnel0( baseIOR, iridescenceIOR );
		vec3 R23 = F_Schlick( R1, 1.0, cosTheta2 );
		vec3 phi23 = vec3( 0.0 );
		if ( baseIOR[ 0 ] < iridescenceIOR ) phi23[ 0 ] = PI;
		if ( baseIOR[ 1 ] < iridescenceIOR ) phi23[ 1 ] = PI;
		if ( baseIOR[ 2 ] < iridescenceIOR ) phi23[ 2 ] = PI;
		float OPD = 2.0 * iridescenceIOR * thinFilmThickness * cosTheta2;
		vec3 phi = vec3( phi21 ) + phi23;
		vec3 R123 = clamp( R12 * R23, 1e-5, 0.9999 );
		vec3 r123 = sqrt( R123 );
		vec3 Rs = pow2( T121 ) * R23 / ( vec3( 1.0 ) - R123 );
		vec3 C0 = R12 + Rs;
		I = C0;
		vec3 Cm = Rs - T121;
		for ( int m = 1; m <= 2; ++ m ) {
			Cm *= r123;
			vec3 Sm = 2.0 * evalSensitivity( float( m ) * OPD, float( m ) * phi );
			I += Cm * Sm;
		}
		return max( I, vec3( 0.0 ) );
	}
#endif`,zy=`#ifdef USE_BUMPMAP
	uniform sampler2D bumpMap;
	uniform float bumpScale;
	vec2 dHdxy_fwd() {
		vec2 dSTdx = dFdx( vBumpMapUv );
		vec2 dSTdy = dFdy( vBumpMapUv );
		float Hll = bumpScale * texture2D( bumpMap, vBumpMapUv ).x;
		float dBx = bumpScale * texture2D( bumpMap, vBumpMapUv + dSTdx ).x - Hll;
		float dBy = bumpScale * texture2D( bumpMap, vBumpMapUv + dSTdy ).x - Hll;
		return vec2( dBx, dBy );
	}
	vec3 perturbNormalArb( vec3 surf_pos, vec3 surf_norm, vec2 dHdxy, float faceDirection ) {
		vec3 vSigmaX = normalize( dFdx( surf_pos.xyz ) );
		vec3 vSigmaY = normalize( dFdy( surf_pos.xyz ) );
		vec3 vN = surf_norm;
		vec3 R1 = cross( vSigmaY, vN );
		vec3 R2 = cross( vN, vSigmaX );
		float fDet = dot( vSigmaX, R1 ) * faceDirection;
		vec3 vGrad = sign( fDet ) * ( dHdxy.x * R1 + dHdxy.y * R2 );
		return normalize( abs( fDet ) * surf_norm - vGrad );
	}
#endif`,Hy=`#if NUM_CLIPPING_PLANES > 0
	vec4 plane;
	#ifdef ALPHA_TO_COVERAGE
		float distanceToPlane, distanceGradient;
		float clipOpacity = 1.0;
		#pragma unroll_loop_start
		for ( int i = 0; i < UNION_CLIPPING_PLANES; i ++ ) {
			plane = clippingPlanes[ i ];
			distanceToPlane = - dot( vClipPosition, plane.xyz ) + plane.w;
			distanceGradient = fwidth( distanceToPlane ) / 2.0;
			clipOpacity *= smoothstep( - distanceGradient, distanceGradient, distanceToPlane );
			if ( clipOpacity == 0.0 ) discard;
		}
		#pragma unroll_loop_end
		#if UNION_CLIPPING_PLANES < NUM_CLIPPING_PLANES
			float unionClipOpacity = 1.0;
			#pragma unroll_loop_start
			for ( int i = UNION_CLIPPING_PLANES; i < NUM_CLIPPING_PLANES; i ++ ) {
				plane = clippingPlanes[ i ];
				distanceToPlane = - dot( vClipPosition, plane.xyz ) + plane.w;
				distanceGradient = fwidth( distanceToPlane ) / 2.0;
				unionClipOpacity *= 1.0 - smoothstep( - distanceGradient, distanceGradient, distanceToPlane );
			}
			#pragma unroll_loop_end
			clipOpacity *= 1.0 - unionClipOpacity;
		#endif
		diffuseColor.a *= clipOpacity;
		if ( diffuseColor.a == 0.0 ) discard;
	#else
		#pragma unroll_loop_start
		for ( int i = 0; i < UNION_CLIPPING_PLANES; i ++ ) {
			plane = clippingPlanes[ i ];
			if ( dot( vClipPosition, plane.xyz ) > plane.w ) discard;
		}
		#pragma unroll_loop_end
		#if UNION_CLIPPING_PLANES < NUM_CLIPPING_PLANES
			bool clipped = true;
			#pragma unroll_loop_start
			for ( int i = UNION_CLIPPING_PLANES; i < NUM_CLIPPING_PLANES; i ++ ) {
				plane = clippingPlanes[ i ];
				clipped = ( dot( vClipPosition, plane.xyz ) > plane.w ) && clipped;
			}
			#pragma unroll_loop_end
			if ( clipped ) discard;
		#endif
	#endif
#endif`,Vy=`#if NUM_CLIPPING_PLANES > 0
	varying vec3 vClipPosition;
	uniform vec4 clippingPlanes[ NUM_CLIPPING_PLANES ];
#endif`,Gy=`#if NUM_CLIPPING_PLANES > 0
	varying vec3 vClipPosition;
#endif`,Wy=`#if NUM_CLIPPING_PLANES > 0
	vClipPosition = - mvPosition.xyz;
#endif`,Xy=`#if defined( USE_COLOR_ALPHA )
	diffuseColor *= vColor;
#elif defined( USE_COLOR )
	diffuseColor.rgb *= vColor;
#endif`,$y=`#if defined( USE_COLOR_ALPHA )
	varying vec4 vColor;
#elif defined( USE_COLOR )
	varying vec3 vColor;
#endif`,qy=`#if defined( USE_COLOR_ALPHA )
	varying vec4 vColor;
#elif defined( USE_COLOR ) || defined( USE_INSTANCING_COLOR ) || defined( USE_BATCHING_COLOR )
	varying vec3 vColor;
#endif`,Yy=`#if defined( USE_COLOR_ALPHA )
	vColor = vec4( 1.0 );
#elif defined( USE_COLOR ) || defined( USE_INSTANCING_COLOR ) || defined( USE_BATCHING_COLOR )
	vColor = vec3( 1.0 );
#endif
#ifdef USE_COLOR
	vColor *= color;
#endif
#ifdef USE_INSTANCING_COLOR
	vColor.xyz *= instanceColor.xyz;
#endif
#ifdef USE_BATCHING_COLOR
	vec3 batchingColor = getBatchingColor( getIndirectIndex( gl_DrawID ) );
	vColor.xyz *= batchingColor.xyz;
#endif`,Zy=`#define PI 3.141592653589793
#define PI2 6.283185307179586
#define PI_HALF 1.5707963267948966
#define RECIPROCAL_PI 0.3183098861837907
#define RECIPROCAL_PI2 0.15915494309189535
#define EPSILON 1e-6
#ifndef saturate
#define saturate( a ) clamp( a, 0.0, 1.0 )
#endif
#define whiteComplement( a ) ( 1.0 - saturate( a ) )
float pow2( const in float x ) { return x*x; }
vec3 pow2( const in vec3 x ) { return x*x; }
float pow3( const in float x ) { return x*x*x; }
float pow4( const in float x ) { float x2 = x*x; return x2*x2; }
float max3( const in vec3 v ) { return max( max( v.x, v.y ), v.z ); }
float average( const in vec3 v ) { return dot( v, vec3( 0.3333333 ) ); }
highp float rand( const in vec2 uv ) {
	const highp float a = 12.9898, b = 78.233, c = 43758.5453;
	highp float dt = dot( uv.xy, vec2( a,b ) ), sn = mod( dt, PI );
	return fract( sin( sn ) * c );
}
#ifdef HIGH_PRECISION
	float precisionSafeLength( vec3 v ) { return length( v ); }
#else
	float precisionSafeLength( vec3 v ) {
		float maxComponent = max3( abs( v ) );
		return length( v / maxComponent ) * maxComponent;
	}
#endif
struct IncidentLight {
	vec3 color;
	vec3 direction;
	bool visible;
};
struct ReflectedLight {
	vec3 directDiffuse;
	vec3 directSpecular;
	vec3 indirectDiffuse;
	vec3 indirectSpecular;
};
#ifdef USE_ALPHAHASH
	varying vec3 vPosition;
#endif
vec3 transformDirection( in vec3 dir, in mat4 matrix ) {
	return normalize( ( matrix * vec4( dir, 0.0 ) ).xyz );
}
vec3 inverseTransformDirection( in vec3 dir, in mat4 matrix ) {
	return normalize( ( vec4( dir, 0.0 ) * matrix ).xyz );
}
mat3 transposeMat3( const in mat3 m ) {
	mat3 tmp;
	tmp[ 0 ] = vec3( m[ 0 ].x, m[ 1 ].x, m[ 2 ].x );
	tmp[ 1 ] = vec3( m[ 0 ].y, m[ 1 ].y, m[ 2 ].y );
	tmp[ 2 ] = vec3( m[ 0 ].z, m[ 1 ].z, m[ 2 ].z );
	return tmp;
}
bool isPerspectiveMatrix( mat4 m ) {
	return m[ 2 ][ 3 ] == - 1.0;
}
vec2 equirectUv( in vec3 dir ) {
	float u = atan( dir.z, dir.x ) * RECIPROCAL_PI2 + 0.5;
	float v = asin( clamp( dir.y, - 1.0, 1.0 ) ) * RECIPROCAL_PI + 0.5;
	return vec2( u, v );
}
vec3 BRDF_Lambert( const in vec3 diffuseColor ) {
	return RECIPROCAL_PI * diffuseColor;
}
vec3 F_Schlick( const in vec3 f0, const in float f90, const in float dotVH ) {
	float fresnel = exp2( ( - 5.55473 * dotVH - 6.98316 ) * dotVH );
	return f0 * ( 1.0 - fresnel ) + ( f90 * fresnel );
}
float F_Schlick( const in float f0, const in float f90, const in float dotVH ) {
	float fresnel = exp2( ( - 5.55473 * dotVH - 6.98316 ) * dotVH );
	return f0 * ( 1.0 - fresnel ) + ( f90 * fresnel );
} // validated`,Ky=`#ifdef ENVMAP_TYPE_CUBE_UV
	#define cubeUV_minMipLevel 4.0
	#define cubeUV_minTileSize 16.0
	float getFace( vec3 direction ) {
		vec3 absDirection = abs( direction );
		float face = - 1.0;
		if ( absDirection.x > absDirection.z ) {
			if ( absDirection.x > absDirection.y )
				face = direction.x > 0.0 ? 0.0 : 3.0;
			else
				face = direction.y > 0.0 ? 1.0 : 4.0;
		} else {
			if ( absDirection.z > absDirection.y )
				face = direction.z > 0.0 ? 2.0 : 5.0;
			else
				face = direction.y > 0.0 ? 1.0 : 4.0;
		}
		return face;
	}
	vec2 getUV( vec3 direction, float face ) {
		vec2 uv;
		if ( face == 0.0 ) {
			uv = vec2( direction.z, direction.y ) / abs( direction.x );
		} else if ( face == 1.0 ) {
			uv = vec2( - direction.x, - direction.z ) / abs( direction.y );
		} else if ( face == 2.0 ) {
			uv = vec2( - direction.x, direction.y ) / abs( direction.z );
		} else if ( face == 3.0 ) {
			uv = vec2( - direction.z, direction.y ) / abs( direction.x );
		} else if ( face == 4.0 ) {
			uv = vec2( - direction.x, direction.z ) / abs( direction.y );
		} else {
			uv = vec2( direction.x, direction.y ) / abs( direction.z );
		}
		return 0.5 * ( uv + 1.0 );
	}
	vec3 bilinearCubeUV( sampler2D envMap, vec3 direction, float mipInt ) {
		float face = getFace( direction );
		float filterInt = max( cubeUV_minMipLevel - mipInt, 0.0 );
		mipInt = max( mipInt, cubeUV_minMipLevel );
		float faceSize = exp2( mipInt );
		highp vec2 uv = getUV( direction, face ) * ( faceSize - 2.0 ) + 1.0;
		if ( face > 2.0 ) {
			uv.y += faceSize;
			face -= 3.0;
		}
		uv.x += face * faceSize;
		uv.x += filterInt * 3.0 * cubeUV_minTileSize;
		uv.y += 4.0 * ( exp2( CUBEUV_MAX_MIP ) - faceSize );
		uv.x *= CUBEUV_TEXEL_WIDTH;
		uv.y *= CUBEUV_TEXEL_HEIGHT;
		#ifdef texture2DGradEXT
			return texture2DGradEXT( envMap, uv, vec2( 0.0 ), vec2( 0.0 ) ).rgb;
		#else
			return texture2D( envMap, uv ).rgb;
		#endif
	}
	#define cubeUV_r0 1.0
	#define cubeUV_m0 - 2.0
	#define cubeUV_r1 0.8
	#define cubeUV_m1 - 1.0
	#define cubeUV_r4 0.4
	#define cubeUV_m4 2.0
	#define cubeUV_r5 0.305
	#define cubeUV_m5 3.0
	#define cubeUV_r6 0.21
	#define cubeUV_m6 4.0
	float roughnessToMip( float roughness ) {
		float mip = 0.0;
		if ( roughness >= cubeUV_r1 ) {
			mip = ( cubeUV_r0 - roughness ) * ( cubeUV_m1 - cubeUV_m0 ) / ( cubeUV_r0 - cubeUV_r1 ) + cubeUV_m0;
		} else if ( roughness >= cubeUV_r4 ) {
			mip = ( cubeUV_r1 - roughness ) * ( cubeUV_m4 - cubeUV_m1 ) / ( cubeUV_r1 - cubeUV_r4 ) + cubeUV_m1;
		} else if ( roughness >= cubeUV_r5 ) {
			mip = ( cubeUV_r4 - roughness ) * ( cubeUV_m5 - cubeUV_m4 ) / ( cubeUV_r4 - cubeUV_r5 ) + cubeUV_m4;
		} else if ( roughness >= cubeUV_r6 ) {
			mip = ( cubeUV_r5 - roughness ) * ( cubeUV_m6 - cubeUV_m5 ) / ( cubeUV_r5 - cubeUV_r6 ) + cubeUV_m5;
		} else {
			mip = - 2.0 * log2( 1.16 * roughness );		}
		return mip;
	}
	vec4 textureCubeUV( sampler2D envMap, vec3 sampleDir, float roughness ) {
		float mip = clamp( roughnessToMip( roughness ), cubeUV_m0, CUBEUV_MAX_MIP );
		float mipF = fract( mip );
		float mipInt = floor( mip );
		vec3 color0 = bilinearCubeUV( envMap, sampleDir, mipInt );
		if ( mipF == 0.0 ) {
			return vec4( color0, 1.0 );
		} else {
			vec3 color1 = bilinearCubeUV( envMap, sampleDir, mipInt + 1.0 );
			return vec4( mix( color0, color1, mipF ), 1.0 );
		}
	}
#endif`,Jy=`vec3 transformedNormal = objectNormal;
#ifdef USE_TANGENT
	vec3 transformedTangent = objectTangent;
#endif
#ifdef USE_BATCHING
	mat3 bm = mat3( batchingMatrix );
	transformedNormal /= vec3( dot( bm[ 0 ], bm[ 0 ] ), dot( bm[ 1 ], bm[ 1 ] ), dot( bm[ 2 ], bm[ 2 ] ) );
	transformedNormal = bm * transformedNormal;
	#ifdef USE_TANGENT
		transformedTangent = bm * transformedTangent;
	#endif
#endif
#ifdef USE_INSTANCING
	mat3 im = mat3( instanceMatrix );
	transformedNormal /= vec3( dot( im[ 0 ], im[ 0 ] ), dot( im[ 1 ], im[ 1 ] ), dot( im[ 2 ], im[ 2 ] ) );
	transformedNormal = im * transformedNormal;
	#ifdef USE_TANGENT
		transformedTangent = im * transformedTangent;
	#endif
#endif
transformedNormal = normalMatrix * transformedNormal;
#ifdef FLIP_SIDED
	transformedNormal = - transformedNormal;
#endif
#ifdef USE_TANGENT
	transformedTangent = ( modelViewMatrix * vec4( transformedTangent, 0.0 ) ).xyz;
	#ifdef FLIP_SIDED
		transformedTangent = - transformedTangent;
	#endif
#endif`,jy=`#ifdef USE_DISPLACEMENTMAP
	uniform sampler2D displacementMap;
	uniform float displacementScale;
	uniform float displacementBias;
#endif`,Qy=`#ifdef USE_DISPLACEMENTMAP
	transformed += normalize( objectNormal ) * ( texture2D( displacementMap, vDisplacementMapUv ).x * displacementScale + displacementBias );
#endif`,e_=`#ifdef USE_EMISSIVEMAP
	vec4 emissiveColor = texture2D( emissiveMap, vEmissiveMapUv );
	#ifdef DECODE_VIDEO_TEXTURE_EMISSIVE
		emissiveColor = sRGBTransferEOTF( emissiveColor );
	#endif
	totalEmissiveRadiance *= emissiveColor.rgb;
#endif`,t_=`#ifdef USE_EMISSIVEMAP
	uniform sampler2D emissiveMap;
#endif`,n_="gl_FragColor = linearToOutputTexel( gl_FragColor );",i_=`vec4 LinearTransferOETF( in vec4 value ) {
	return value;
}
vec4 sRGBTransferEOTF( in vec4 value ) {
	return vec4( mix( pow( value.rgb * 0.9478672986 + vec3( 0.0521327014 ), vec3( 2.4 ) ), value.rgb * 0.0773993808, vec3( lessThanEqual( value.rgb, vec3( 0.04045 ) ) ) ), value.a );
}
vec4 sRGBTransferOETF( in vec4 value ) {
	return vec4( mix( pow( value.rgb, vec3( 0.41666 ) ) * 1.055 - vec3( 0.055 ), value.rgb * 12.92, vec3( lessThanEqual( value.rgb, vec3( 0.0031308 ) ) ) ), value.a );
}`,r_=`#ifdef USE_ENVMAP
	#ifdef ENV_WORLDPOS
		vec3 cameraToFrag;
		if ( isOrthographic ) {
			cameraToFrag = normalize( vec3( - viewMatrix[ 0 ][ 2 ], - viewMatrix[ 1 ][ 2 ], - viewMatrix[ 2 ][ 2 ] ) );
		} else {
			cameraToFrag = normalize( vWorldPosition - cameraPosition );
		}
		vec3 worldNormal = inverseTransformDirection( normal, viewMatrix );
		#ifdef ENVMAP_MODE_REFLECTION
			vec3 reflectVec = reflect( cameraToFrag, worldNormal );
		#else
			vec3 reflectVec = refract( cameraToFrag, worldNormal, refractionRatio );
		#endif
	#else
		vec3 reflectVec = vReflect;
	#endif
	#ifdef ENVMAP_TYPE_CUBE
		vec4 envColor = textureCube( envMap, envMapRotation * vec3( flipEnvMap * reflectVec.x, reflectVec.yz ) );
	#else
		vec4 envColor = vec4( 0.0 );
	#endif
	#ifdef ENVMAP_BLENDING_MULTIPLY
		outgoingLight = mix( outgoingLight, outgoingLight * envColor.xyz, specularStrength * reflectivity );
	#elif defined( ENVMAP_BLENDING_MIX )
		outgoingLight = mix( outgoingLight, envColor.xyz, specularStrength * reflectivity );
	#elif defined( ENVMAP_BLENDING_ADD )
		outgoingLight += envColor.xyz * specularStrength * reflectivity;
	#endif
#endif`,s_=`#ifdef USE_ENVMAP
	uniform float envMapIntensity;
	uniform float flipEnvMap;
	uniform mat3 envMapRotation;
	#ifdef ENVMAP_TYPE_CUBE
		uniform samplerCube envMap;
	#else
		uniform sampler2D envMap;
	#endif
	
#endif`,o_=`#ifdef USE_ENVMAP
	uniform float reflectivity;
	#if defined( USE_BUMPMAP ) || defined( USE_NORMALMAP ) || defined( PHONG ) || defined( LAMBERT )
		#define ENV_WORLDPOS
	#endif
	#ifdef ENV_WORLDPOS
		varying vec3 vWorldPosition;
		uniform float refractionRatio;
	#else
		varying vec3 vReflect;
	#endif
#endif`,a_=`#ifdef USE_ENVMAP
	#if defined( USE_BUMPMAP ) || defined( USE_NORMALMAP ) || defined( PHONG ) || defined( LAMBERT )
		#define ENV_WORLDPOS
	#endif
	#ifdef ENV_WORLDPOS
		
		varying vec3 vWorldPosition;
	#else
		varying vec3 vReflect;
		uniform float refractionRatio;
	#endif
#endif`,l_=`#ifdef USE_ENVMAP
	#ifdef ENV_WORLDPOS
		vWorldPosition = worldPosition.xyz;
	#else
		vec3 cameraToVertex;
		if ( isOrthographic ) {
			cameraToVertex = normalize( vec3( - viewMatrix[ 0 ][ 2 ], - viewMatrix[ 1 ][ 2 ], - viewMatrix[ 2 ][ 2 ] ) );
		} else {
			cameraToVertex = normalize( worldPosition.xyz - cameraPosition );
		}
		vec3 worldNormal = inverseTransformDirection( transformedNormal, viewMatrix );
		#ifdef ENVMAP_MODE_REFLECTION
			vReflect = reflect( cameraToVertex, worldNormal );
		#else
			vReflect = refract( cameraToVertex, worldNormal, refractionRatio );
		#endif
	#endif
#endif`,c_=`#ifdef USE_FOG
	vFogDepth = - mvPosition.z;
#endif`,u_=`#ifdef USE_FOG
	varying float vFogDepth;
#endif`,h_=`#ifdef USE_FOG
	#ifdef FOG_EXP2
		float fogFactor = 1.0 - exp( - fogDensity * fogDensity * vFogDepth * vFogDepth );
	#else
		float fogFactor = smoothstep( fogNear, fogFar, vFogDepth );
	#endif
	gl_FragColor.rgb = mix( gl_FragColor.rgb, fogColor, fogFactor );
#endif`,d_=`#ifdef USE_FOG
	uniform vec3 fogColor;
	varying float vFogDepth;
	#ifdef FOG_EXP2
		uniform float fogDensity;
	#else
		uniform float fogNear;
		uniform float fogFar;
	#endif
#endif`,f_=`#ifdef USE_GRADIENTMAP
	uniform sampler2D gradientMap;
#endif
vec3 getGradientIrradiance( vec3 normal, vec3 lightDirection ) {
	float dotNL = dot( normal, lightDirection );
	vec2 coord = vec2( dotNL * 0.5 + 0.5, 0.0 );
	#ifdef USE_GRADIENTMAP
		return vec3( texture2D( gradientMap, coord ).r );
	#else
		vec2 fw = fwidth( coord ) * 0.5;
		return mix( vec3( 0.7 ), vec3( 1.0 ), smoothstep( 0.7 - fw.x, 0.7 + fw.x, coord.x ) );
	#endif
}`,p_=`#ifdef USE_LIGHTMAP
	uniform sampler2D lightMap;
	uniform float lightMapIntensity;
#endif`,m_=`LambertMaterial material;
material.diffuseColor = diffuseColor.rgb;
material.specularStrength = specularStrength;`,g_=`varying vec3 vViewPosition;
struct LambertMaterial {
	vec3 diffuseColor;
	float specularStrength;
};
void RE_Direct_Lambert( const in IncidentLight directLight, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in LambertMaterial material, inout ReflectedLight reflectedLight ) {
	float dotNL = saturate( dot( geometryNormal, directLight.direction ) );
	vec3 irradiance = dotNL * directLight.color;
	reflectedLight.directDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
void RE_IndirectDiffuse_Lambert( const in vec3 irradiance, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in LambertMaterial material, inout ReflectedLight reflectedLight ) {
	reflectedLight.indirectDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
#define RE_Direct				RE_Direct_Lambert
#define RE_IndirectDiffuse		RE_IndirectDiffuse_Lambert`,x_=`uniform bool receiveShadow;
uniform vec3 ambientLightColor;
#if defined( USE_LIGHT_PROBES )
	uniform vec3 lightProbe[ 9 ];
#endif
vec3 shGetIrradianceAt( in vec3 normal, in vec3 shCoefficients[ 9 ] ) {
	float x = normal.x, y = normal.y, z = normal.z;
	vec3 result = shCoefficients[ 0 ] * 0.886227;
	result += shCoefficients[ 1 ] * 2.0 * 0.511664 * y;
	result += shCoefficients[ 2 ] * 2.0 * 0.511664 * z;
	result += shCoefficients[ 3 ] * 2.0 * 0.511664 * x;
	result += shCoefficients[ 4 ] * 2.0 * 0.429043 * x * y;
	result += shCoefficients[ 5 ] * 2.0 * 0.429043 * y * z;
	result += shCoefficients[ 6 ] * ( 0.743125 * z * z - 0.247708 );
	result += shCoefficients[ 7 ] * 2.0 * 0.429043 * x * z;
	result += shCoefficients[ 8 ] * 0.429043 * ( x * x - y * y );
	return result;
}
vec3 getLightProbeIrradiance( const in vec3 lightProbe[ 9 ], const in vec3 normal ) {
	vec3 worldNormal = inverseTransformDirection( normal, viewMatrix );
	vec3 irradiance = shGetIrradianceAt( worldNormal, lightProbe );
	return irradiance;
}
vec3 getAmbientLightIrradiance( const in vec3 ambientLightColor ) {
	vec3 irradiance = ambientLightColor;
	return irradiance;
}
float getDistanceAttenuation( const in float lightDistance, const in float cutoffDistance, const in float decayExponent ) {
	float distanceFalloff = 1.0 / max( pow( lightDistance, decayExponent ), 0.01 );
	if ( cutoffDistance > 0.0 ) {
		distanceFalloff *= pow2( saturate( 1.0 - pow4( lightDistance / cutoffDistance ) ) );
	}
	return distanceFalloff;
}
float getSpotAttenuation( const in float coneCosine, const in float penumbraCosine, const in float angleCosine ) {
	return smoothstep( coneCosine, penumbraCosine, angleCosine );
}
#if NUM_DIR_LIGHTS > 0
	struct DirectionalLight {
		vec3 direction;
		vec3 color;
	};
	uniform DirectionalLight directionalLights[ NUM_DIR_LIGHTS ];
	void getDirectionalLightInfo( const in DirectionalLight directionalLight, out IncidentLight light ) {
		light.color = directionalLight.color;
		light.direction = directionalLight.direction;
		light.visible = true;
	}
#endif
#if NUM_POINT_LIGHTS > 0
	struct PointLight {
		vec3 position;
		vec3 color;
		float distance;
		float decay;
	};
	uniform PointLight pointLights[ NUM_POINT_LIGHTS ];
	void getPointLightInfo( const in PointLight pointLight, const in vec3 geometryPosition, out IncidentLight light ) {
		vec3 lVector = pointLight.position - geometryPosition;
		light.direction = normalize( lVector );
		float lightDistance = length( lVector );
		light.color = pointLight.color;
		light.color *= getDistanceAttenuation( lightDistance, pointLight.distance, pointLight.decay );
		light.visible = ( light.color != vec3( 0.0 ) );
	}
#endif
#if NUM_SPOT_LIGHTS > 0
	struct SpotLight {
		vec3 position;
		vec3 direction;
		vec3 color;
		float distance;
		float decay;
		float coneCos;
		float penumbraCos;
	};
	uniform SpotLight spotLights[ NUM_SPOT_LIGHTS ];
	void getSpotLightInfo( const in SpotLight spotLight, const in vec3 geometryPosition, out IncidentLight light ) {
		vec3 lVector = spotLight.position - geometryPosition;
		light.direction = normalize( lVector );
		float angleCos = dot( light.direction, spotLight.direction );
		float spotAttenuation = getSpotAttenuation( spotLight.coneCos, spotLight.penumbraCos, angleCos );
		if ( spotAttenuation > 0.0 ) {
			float lightDistance = length( lVector );
			light.color = spotLight.color * spotAttenuation;
			light.color *= getDistanceAttenuation( lightDistance, spotLight.distance, spotLight.decay );
			light.visible = ( light.color != vec3( 0.0 ) );
		} else {
			light.color = vec3( 0.0 );
			light.visible = false;
		}
	}
#endif
#if NUM_RECT_AREA_LIGHTS > 0
	struct RectAreaLight {
		vec3 color;
		vec3 position;
		vec3 halfWidth;
		vec3 halfHeight;
	};
	uniform sampler2D ltc_1;	uniform sampler2D ltc_2;
	uniform RectAreaLight rectAreaLights[ NUM_RECT_AREA_LIGHTS ];
#endif
#if NUM_HEMI_LIGHTS > 0
	struct HemisphereLight {
		vec3 direction;
		vec3 skyColor;
		vec3 groundColor;
	};
	uniform HemisphereLight hemisphereLights[ NUM_HEMI_LIGHTS ];
	vec3 getHemisphereLightIrradiance( const in HemisphereLight hemiLight, const in vec3 normal ) {
		float dotNL = dot( normal, hemiLight.direction );
		float hemiDiffuseWeight = 0.5 * dotNL + 0.5;
		vec3 irradiance = mix( hemiLight.groundColor, hemiLight.skyColor, hemiDiffuseWeight );
		return irradiance;
	}
#endif`,y_=`#ifdef USE_ENVMAP
	vec3 getIBLIrradiance( const in vec3 normal ) {
		#ifdef ENVMAP_TYPE_CUBE_UV
			vec3 worldNormal = inverseTransformDirection( normal, viewMatrix );
			vec4 envMapColor = textureCubeUV( envMap, envMapRotation * worldNormal, 1.0 );
			return PI * envMapColor.rgb * envMapIntensity;
		#else
			return vec3( 0.0 );
		#endif
	}
	vec3 getIBLRadiance( const in vec3 viewDir, const in vec3 normal, const in float roughness ) {
		#ifdef ENVMAP_TYPE_CUBE_UV
			vec3 reflectVec = reflect( - viewDir, normal );
			reflectVec = normalize( mix( reflectVec, normal, roughness * roughness) );
			reflectVec = inverseTransformDirection( reflectVec, viewMatrix );
			vec4 envMapColor = textureCubeUV( envMap, envMapRotation * reflectVec, roughness );
			return envMapColor.rgb * envMapIntensity;
		#else
			return vec3( 0.0 );
		#endif
	}
	#ifdef USE_ANISOTROPY
		vec3 getIBLAnisotropyRadiance( const in vec3 viewDir, const in vec3 normal, const in float roughness, const in vec3 bitangent, const in float anisotropy ) {
			#ifdef ENVMAP_TYPE_CUBE_UV
				vec3 bentNormal = cross( bitangent, viewDir );
				bentNormal = normalize( cross( bentNormal, bitangent ) );
				bentNormal = normalize( mix( bentNormal, normal, pow2( pow2( 1.0 - anisotropy * ( 1.0 - roughness ) ) ) ) );
				return getIBLRadiance( viewDir, bentNormal, roughness );
			#else
				return vec3( 0.0 );
			#endif
		}
	#endif
#endif`,__=`ToonMaterial material;
material.diffuseColor = diffuseColor.rgb;`,v_=`varying vec3 vViewPosition;
struct ToonMaterial {
	vec3 diffuseColor;
};
void RE_Direct_Toon( const in IncidentLight directLight, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in ToonMaterial material, inout ReflectedLight reflectedLight ) {
	vec3 irradiance = getGradientIrradiance( geometryNormal, directLight.direction ) * directLight.color;
	reflectedLight.directDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
void RE_IndirectDiffuse_Toon( const in vec3 irradiance, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in ToonMaterial material, inout ReflectedLight reflectedLight ) {
	reflectedLight.indirectDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
#define RE_Direct				RE_Direct_Toon
#define RE_IndirectDiffuse		RE_IndirectDiffuse_Toon`,b_=`BlinnPhongMaterial material;
material.diffuseColor = diffuseColor.rgb;
material.specularColor = specular;
material.specularShininess = shininess;
material.specularStrength = specularStrength;`,M_=`varying vec3 vViewPosition;
struct BlinnPhongMaterial {
	vec3 diffuseColor;
	vec3 specularColor;
	float specularShininess;
	float specularStrength;
};
void RE_Direct_BlinnPhong( const in IncidentLight directLight, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in BlinnPhongMaterial material, inout ReflectedLight reflectedLight ) {
	float dotNL = saturate( dot( geometryNormal, directLight.direction ) );
	vec3 irradiance = dotNL * directLight.color;
	reflectedLight.directDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
	reflectedLight.directSpecular += irradiance * BRDF_BlinnPhong( directLight.direction, geometryViewDir, geometryNormal, material.specularColor, material.specularShininess ) * material.specularStrength;
}
void RE_IndirectDiffuse_BlinnPhong( const in vec3 irradiance, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in BlinnPhongMaterial material, inout ReflectedLight reflectedLight ) {
	reflectedLight.indirectDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
#define RE_Direct				RE_Direct_BlinnPhong
#define RE_IndirectDiffuse		RE_IndirectDiffuse_BlinnPhong`,S_=`PhysicalMaterial material;
material.diffuseColor = diffuseColor.rgb * ( 1.0 - metalnessFactor );
vec3 dxy = max( abs( dFdx( nonPerturbedNormal ) ), abs( dFdy( nonPerturbedNormal ) ) );
float geometryRoughness = max( max( dxy.x, dxy.y ), dxy.z );
material.roughness = max( roughnessFactor, 0.0525 );material.roughness += geometryRoughness;
material.roughness = min( material.roughness, 1.0 );
#ifdef IOR
	material.ior = ior;
	#ifdef USE_SPECULAR
		float specularIntensityFactor = specularIntensity;
		vec3 specularColorFactor = specularColor;
		#ifdef USE_SPECULAR_COLORMAP
			specularColorFactor *= texture2D( specularColorMap, vSpecularColorMapUv ).rgb;
		#endif
		#ifdef USE_SPECULAR_INTENSITYMAP
			specularIntensityFactor *= texture2D( specularIntensityMap, vSpecularIntensityMapUv ).a;
		#endif
		material.specularF90 = mix( specularIntensityFactor, 1.0, metalnessFactor );
	#else
		float specularIntensityFactor = 1.0;
		vec3 specularColorFactor = vec3( 1.0 );
		material.specularF90 = 1.0;
	#endif
	material.specularColor = mix( min( pow2( ( material.ior - 1.0 ) / ( material.ior + 1.0 ) ) * specularColorFactor, vec3( 1.0 ) ) * specularIntensityFactor, diffuseColor.rgb, metalnessFactor );
#else
	material.specularColor = mix( vec3( 0.04 ), diffuseColor.rgb, metalnessFactor );
	material.specularF90 = 1.0;
#endif
#ifdef USE_CLEARCOAT
	material.clearcoat = clearcoat;
	material.clearcoatRoughness = clearcoatRoughness;
	material.clearcoatF0 = vec3( 0.04 );
	material.clearcoatF90 = 1.0;
	#ifdef USE_CLEARCOATMAP
		material.clearcoat *= texture2D( clearcoatMap, vClearcoatMapUv ).x;
	#endif
	#ifdef USE_CLEARCOAT_ROUGHNESSMAP
		material.clearcoatRoughness *= texture2D( clearcoatRoughnessMap, vClearcoatRoughnessMapUv ).y;
	#endif
	material.clearcoat = saturate( material.clearcoat );	material.clearcoatRoughness = max( material.clearcoatRoughness, 0.0525 );
	material.clearcoatRoughness += geometryRoughness;
	material.clearcoatRoughness = min( material.clearcoatRoughness, 1.0 );
#endif
#ifdef USE_DISPERSION
	material.dispersion = dispersion;
#endif
#ifdef USE_IRIDESCENCE
	material.iridescence = iridescence;
	material.iridescenceIOR = iridescenceIOR;
	#ifdef USE_IRIDESCENCEMAP
		material.iridescence *= texture2D( iridescenceMap, vIridescenceMapUv ).r;
	#endif
	#ifdef USE_IRIDESCENCE_THICKNESSMAP
		material.iridescenceThickness = (iridescenceThicknessMaximum - iridescenceThicknessMinimum) * texture2D( iridescenceThicknessMap, vIridescenceThicknessMapUv ).g + iridescenceThicknessMinimum;
	#else
		material.iridescenceThickness = iridescenceThicknessMaximum;
	#endif
#endif
#ifdef USE_SHEEN
	material.sheenColor = sheenColor;
	#ifdef USE_SHEEN_COLORMAP
		material.sheenColor *= texture2D( sheenColorMap, vSheenColorMapUv ).rgb;
	#endif
	material.sheenRoughness = clamp( sheenRoughness, 0.07, 1.0 );
	#ifdef USE_SHEEN_ROUGHNESSMAP
		material.sheenRoughness *= texture2D( sheenRoughnessMap, vSheenRoughnessMapUv ).a;
	#endif
#endif
#ifdef USE_ANISOTROPY
	#ifdef USE_ANISOTROPYMAP
		mat2 anisotropyMat = mat2( anisotropyVector.x, anisotropyVector.y, - anisotropyVector.y, anisotropyVector.x );
		vec3 anisotropyPolar = texture2D( anisotropyMap, vAnisotropyMapUv ).rgb;
		vec2 anisotropyV = anisotropyMat * normalize( 2.0 * anisotropyPolar.rg - vec2( 1.0 ) ) * anisotropyPolar.b;
	#else
		vec2 anisotropyV = anisotropyVector;
	#endif
	material.anisotropy = length( anisotropyV );
	if( material.anisotropy == 0.0 ) {
		anisotropyV = vec2( 1.0, 0.0 );
	} else {
		anisotropyV /= material.anisotropy;
		material.anisotropy = saturate( material.anisotropy );
	}
	material.alphaT = mix( pow2( material.roughness ), 1.0, pow2( material.anisotropy ) );
	material.anisotropyT = tbn[ 0 ] * anisotropyV.x + tbn[ 1 ] * anisotropyV.y;
	material.anisotropyB = tbn[ 1 ] * anisotropyV.x - tbn[ 0 ] * anisotropyV.y;
#endif`,w_=`struct PhysicalMaterial {
	vec3 diffuseColor;
	float roughness;
	vec3 specularColor;
	float specularF90;
	float dispersion;
	#ifdef USE_CLEARCOAT
		float clearcoat;
		float clearcoatRoughness;
		vec3 clearcoatF0;
		float clearcoatF90;
	#endif
	#ifdef USE_IRIDESCENCE
		float iridescence;
		float iridescenceIOR;
		float iridescenceThickness;
		vec3 iridescenceFresnel;
		vec3 iridescenceF0;
	#endif
	#ifdef USE_SHEEN
		vec3 sheenColor;
		float sheenRoughness;
	#endif
	#ifdef IOR
		float ior;
	#endif
	#ifdef USE_TRANSMISSION
		float transmission;
		float transmissionAlpha;
		float thickness;
		float attenuationDistance;
		vec3 attenuationColor;
	#endif
	#ifdef USE_ANISOTROPY
		float anisotropy;
		float alphaT;
		vec3 anisotropyT;
		vec3 anisotropyB;
	#endif
};
vec3 clearcoatSpecularDirect = vec3( 0.0 );
vec3 clearcoatSpecularIndirect = vec3( 0.0 );
vec3 sheenSpecularDirect = vec3( 0.0 );
vec3 sheenSpecularIndirect = vec3(0.0 );
vec3 Schlick_to_F0( const in vec3 f, const in float f90, const in float dotVH ) {
    float x = clamp( 1.0 - dotVH, 0.0, 1.0 );
    float x2 = x * x;
    float x5 = clamp( x * x2 * x2, 0.0, 0.9999 );
    return ( f - vec3( f90 ) * x5 ) / ( 1.0 - x5 );
}
float V_GGX_SmithCorrelated( const in float alpha, const in float dotNL, const in float dotNV ) {
	float a2 = pow2( alpha );
	float gv = dotNL * sqrt( a2 + ( 1.0 - a2 ) * pow2( dotNV ) );
	float gl = dotNV * sqrt( a2 + ( 1.0 - a2 ) * pow2( dotNL ) );
	return 0.5 / max( gv + gl, EPSILON );
}
float D_GGX( const in float alpha, const in float dotNH ) {
	float a2 = pow2( alpha );
	float denom = pow2( dotNH ) * ( a2 - 1.0 ) + 1.0;
	return RECIPROCAL_PI * a2 / pow2( denom );
}
#ifdef USE_ANISOTROPY
	float V_GGX_SmithCorrelated_Anisotropic( const in float alphaT, const in float alphaB, const in float dotTV, const in float dotBV, const in float dotTL, const in float dotBL, const in float dotNV, const in float dotNL ) {
		float gv = dotNL * length( vec3( alphaT * dotTV, alphaB * dotBV, dotNV ) );
		float gl = dotNV * length( vec3( alphaT * dotTL, alphaB * dotBL, dotNL ) );
		float v = 0.5 / ( gv + gl );
		return saturate(v);
	}
	float D_GGX_Anisotropic( const in float alphaT, const in float alphaB, const in float dotNH, const in float dotTH, const in float dotBH ) {
		float a2 = alphaT * alphaB;
		highp vec3 v = vec3( alphaB * dotTH, alphaT * dotBH, a2 * dotNH );
		highp float v2 = dot( v, v );
		float w2 = a2 / v2;
		return RECIPROCAL_PI * a2 * pow2 ( w2 );
	}
#endif
#ifdef USE_CLEARCOAT
	vec3 BRDF_GGX_Clearcoat( const in vec3 lightDir, const in vec3 viewDir, const in vec3 normal, const in PhysicalMaterial material) {
		vec3 f0 = material.clearcoatF0;
		float f90 = material.clearcoatF90;
		float roughness = material.clearcoatRoughness;
		float alpha = pow2( roughness );
		vec3 halfDir = normalize( lightDir + viewDir );
		float dotNL = saturate( dot( normal, lightDir ) );
		float dotNV = saturate( dot( normal, viewDir ) );
		float dotNH = saturate( dot( normal, halfDir ) );
		float dotVH = saturate( dot( viewDir, halfDir ) );
		vec3 F = F_Schlick( f0, f90, dotVH );
		float V = V_GGX_SmithCorrelated( alpha, dotNL, dotNV );
		float D = D_GGX( alpha, dotNH );
		return F * ( V * D );
	}
#endif
vec3 BRDF_GGX( const in vec3 lightDir, const in vec3 viewDir, const in vec3 normal, const in PhysicalMaterial material ) {
	vec3 f0 = material.specularColor;
	float f90 = material.specularF90;
	float roughness = material.roughness;
	float alpha = pow2( roughness );
	vec3 halfDir = normalize( lightDir + viewDir );
	float dotNL = saturate( dot( normal, lightDir ) );
	float dotNV = saturate( dot( normal, viewDir ) );
	float dotNH = saturate( dot( normal, halfDir ) );
	float dotVH = saturate( dot( viewDir, halfDir ) );
	vec3 F = F_Schlick( f0, f90, dotVH );
	#ifdef USE_IRIDESCENCE
		F = mix( F, material.iridescenceFresnel, material.iridescence );
	#endif
	#ifdef USE_ANISOTROPY
		float dotTL = dot( material.anisotropyT, lightDir );
		float dotTV = dot( material.anisotropyT, viewDir );
		float dotTH = dot( material.anisotropyT, halfDir );
		float dotBL = dot( material.anisotropyB, lightDir );
		float dotBV = dot( material.anisotropyB, viewDir );
		float dotBH = dot( material.anisotropyB, halfDir );
		float V = V_GGX_SmithCorrelated_Anisotropic( material.alphaT, alpha, dotTV, dotBV, dotTL, dotBL, dotNV, dotNL );
		float D = D_GGX_Anisotropic( material.alphaT, alpha, dotNH, dotTH, dotBH );
	#else
		float V = V_GGX_SmithCorrelated( alpha, dotNL, dotNV );
		float D = D_GGX( alpha, dotNH );
	#endif
	return F * ( V * D );
}
vec2 LTC_Uv( const in vec3 N, const in vec3 V, const in float roughness ) {
	const float LUT_SIZE = 64.0;
	const float LUT_SCALE = ( LUT_SIZE - 1.0 ) / LUT_SIZE;
	const float LUT_BIAS = 0.5 / LUT_SIZE;
	float dotNV = saturate( dot( N, V ) );
	vec2 uv = vec2( roughness, sqrt( 1.0 - dotNV ) );
	uv = uv * LUT_SCALE + LUT_BIAS;
	return uv;
}
float LTC_ClippedSphereFormFactor( const in vec3 f ) {
	float l = length( f );
	return max( ( l * l + f.z ) / ( l + 1.0 ), 0.0 );
}
vec3 LTC_EdgeVectorFormFactor( const in vec3 v1, const in vec3 v2 ) {
	float x = dot( v1, v2 );
	float y = abs( x );
	float a = 0.8543985 + ( 0.4965155 + 0.0145206 * y ) * y;
	float b = 3.4175940 + ( 4.1616724 + y ) * y;
	float v = a / b;
	float theta_sintheta = ( x > 0.0 ) ? v : 0.5 * inversesqrt( max( 1.0 - x * x, 1e-7 ) ) - v;
	return cross( v1, v2 ) * theta_sintheta;
}
vec3 LTC_Evaluate( const in vec3 N, const in vec3 V, const in vec3 P, const in mat3 mInv, const in vec3 rectCoords[ 4 ] ) {
	vec3 v1 = rectCoords[ 1 ] - rectCoords[ 0 ];
	vec3 v2 = rectCoords[ 3 ] - rectCoords[ 0 ];
	vec3 lightNormal = cross( v1, v2 );
	if( dot( lightNormal, P - rectCoords[ 0 ] ) < 0.0 ) return vec3( 0.0 );
	vec3 T1, T2;
	T1 = normalize( V - N * dot( V, N ) );
	T2 = - cross( N, T1 );
	mat3 mat = mInv * transposeMat3( mat3( T1, T2, N ) );
	vec3 coords[ 4 ];
	coords[ 0 ] = mat * ( rectCoords[ 0 ] - P );
	coords[ 1 ] = mat * ( rectCoords[ 1 ] - P );
	coords[ 2 ] = mat * ( rectCoords[ 2 ] - P );
	coords[ 3 ] = mat * ( rectCoords[ 3 ] - P );
	coords[ 0 ] = normalize( coords[ 0 ] );
	coords[ 1 ] = normalize( coords[ 1 ] );
	coords[ 2 ] = normalize( coords[ 2 ] );
	coords[ 3 ] = normalize( coords[ 3 ] );
	vec3 vectorFormFactor = vec3( 0.0 );
	vectorFormFactor += LTC_EdgeVectorFormFactor( coords[ 0 ], coords[ 1 ] );
	vectorFormFactor += LTC_EdgeVectorFormFactor( coords[ 1 ], coords[ 2 ] );
	vectorFormFactor += LTC_EdgeVectorFormFactor( coords[ 2 ], coords[ 3 ] );
	vectorFormFactor += LTC_EdgeVectorFormFactor( coords[ 3 ], coords[ 0 ] );
	float result = LTC_ClippedSphereFormFactor( vectorFormFactor );
	return vec3( result );
}
#if defined( USE_SHEEN )
float D_Charlie( float roughness, float dotNH ) {
	float alpha = pow2( roughness );
	float invAlpha = 1.0 / alpha;
	float cos2h = dotNH * dotNH;
	float sin2h = max( 1.0 - cos2h, 0.0078125 );
	return ( 2.0 + invAlpha ) * pow( sin2h, invAlpha * 0.5 ) / ( 2.0 * PI );
}
float V_Neubelt( float dotNV, float dotNL ) {
	return saturate( 1.0 / ( 4.0 * ( dotNL + dotNV - dotNL * dotNV ) ) );
}
vec3 BRDF_Sheen( const in vec3 lightDir, const in vec3 viewDir, const in vec3 normal, vec3 sheenColor, const in float sheenRoughness ) {
	vec3 halfDir = normalize( lightDir + viewDir );
	float dotNL = saturate( dot( normal, lightDir ) );
	float dotNV = saturate( dot( normal, viewDir ) );
	float dotNH = saturate( dot( normal, halfDir ) );
	float D = D_Charlie( sheenRoughness, dotNH );
	float V = V_Neubelt( dotNV, dotNL );
	return sheenColor * ( D * V );
}
#endif
float IBLSheenBRDF( const in vec3 normal, const in vec3 viewDir, const in float roughness ) {
	float dotNV = saturate( dot( normal, viewDir ) );
	float r2 = roughness * roughness;
	float a = roughness < 0.25 ? -339.2 * r2 + 161.4 * roughness - 25.9 : -8.48 * r2 + 14.3 * roughness - 9.95;
	float b = roughness < 0.25 ? 44.0 * r2 - 23.7 * roughness + 3.26 : 1.97 * r2 - 3.27 * roughness + 0.72;
	float DG = exp( a * dotNV + b ) + ( roughness < 0.25 ? 0.0 : 0.1 * ( roughness - 0.25 ) );
	return saturate( DG * RECIPROCAL_PI );
}
vec2 DFGApprox( const in vec3 normal, const in vec3 viewDir, const in float roughness ) {
	float dotNV = saturate( dot( normal, viewDir ) );
	const vec4 c0 = vec4( - 1, - 0.0275, - 0.572, 0.022 );
	const vec4 c1 = vec4( 1, 0.0425, 1.04, - 0.04 );
	vec4 r = roughness * c0 + c1;
	float a004 = min( r.x * r.x, exp2( - 9.28 * dotNV ) ) * r.x + r.y;
	vec2 fab = vec2( - 1.04, 1.04 ) * a004 + r.zw;
	return fab;
}
vec3 EnvironmentBRDF( const in vec3 normal, const in vec3 viewDir, const in vec3 specularColor, const in float specularF90, const in float roughness ) {
	vec2 fab = DFGApprox( normal, viewDir, roughness );
	return specularColor * fab.x + specularF90 * fab.y;
}
#ifdef USE_IRIDESCENCE
void computeMultiscatteringIridescence( const in vec3 normal, const in vec3 viewDir, const in vec3 specularColor, const in float specularF90, const in float iridescence, const in vec3 iridescenceF0, const in float roughness, inout vec3 singleScatter, inout vec3 multiScatter ) {
#else
void computeMultiscattering( const in vec3 normal, const in vec3 viewDir, const in vec3 specularColor, const in float specularF90, const in float roughness, inout vec3 singleScatter, inout vec3 multiScatter ) {
#endif
	vec2 fab = DFGApprox( normal, viewDir, roughness );
	#ifdef USE_IRIDESCENCE
		vec3 Fr = mix( specularColor, iridescenceF0, iridescence );
	#else
		vec3 Fr = specularColor;
	#endif
	vec3 FssEss = Fr * fab.x + specularF90 * fab.y;
	float Ess = fab.x + fab.y;
	float Ems = 1.0 - Ess;
	vec3 Favg = Fr + ( 1.0 - Fr ) * 0.047619;	vec3 Fms = FssEss * Favg / ( 1.0 - Ems * Favg );
	singleScatter += FssEss;
	multiScatter += Fms * Ems;
}
#if NUM_RECT_AREA_LIGHTS > 0
	void RE_Direct_RectArea_Physical( const in RectAreaLight rectAreaLight, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in PhysicalMaterial material, inout ReflectedLight reflectedLight ) {
		vec3 normal = geometryNormal;
		vec3 viewDir = geometryViewDir;
		vec3 position = geometryPosition;
		vec3 lightPos = rectAreaLight.position;
		vec3 halfWidth = rectAreaLight.halfWidth;
		vec3 halfHeight = rectAreaLight.halfHeight;
		vec3 lightColor = rectAreaLight.color;
		float roughness = material.roughness;
		vec3 rectCoords[ 4 ];
		rectCoords[ 0 ] = lightPos + halfWidth - halfHeight;		rectCoords[ 1 ] = lightPos - halfWidth - halfHeight;
		rectCoords[ 2 ] = lightPos - halfWidth + halfHeight;
		rectCoords[ 3 ] = lightPos + halfWidth + halfHeight;
		vec2 uv = LTC_Uv( normal, viewDir, roughness );
		vec4 t1 = texture2D( ltc_1, uv );
		vec4 t2 = texture2D( ltc_2, uv );
		mat3 mInv = mat3(
			vec3( t1.x, 0, t1.y ),
			vec3(    0, 1,    0 ),
			vec3( t1.z, 0, t1.w )
		);
		vec3 fresnel = ( material.specularColor * t2.x + ( vec3( 1.0 ) - material.specularColor ) * t2.y );
		reflectedLight.directSpecular += lightColor * fresnel * LTC_Evaluate( normal, viewDir, position, mInv, rectCoords );
		reflectedLight.directDiffuse += lightColor * material.diffuseColor * LTC_Evaluate( normal, viewDir, position, mat3( 1.0 ), rectCoords );
	}
#endif
void RE_Direct_Physical( const in IncidentLight directLight, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in PhysicalMaterial material, inout ReflectedLight reflectedLight ) {
	float dotNL = saturate( dot( geometryNormal, directLight.direction ) );
	vec3 irradiance = dotNL * directLight.color;
	#ifdef USE_CLEARCOAT
		float dotNLcc = saturate( dot( geometryClearcoatNormal, directLight.direction ) );
		vec3 ccIrradiance = dotNLcc * directLight.color;
		clearcoatSpecularDirect += ccIrradiance * BRDF_GGX_Clearcoat( directLight.direction, geometryViewDir, geometryClearcoatNormal, material );
	#endif
	#ifdef USE_SHEEN
		sheenSpecularDirect += irradiance * BRDF_Sheen( directLight.direction, geometryViewDir, geometryNormal, material.sheenColor, material.sheenRoughness );
	#endif
	reflectedLight.directSpecular += irradiance * BRDF_GGX( directLight.direction, geometryViewDir, geometryNormal, material );
	reflectedLight.directDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
void RE_IndirectDiffuse_Physical( const in vec3 irradiance, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in PhysicalMaterial material, inout ReflectedLight reflectedLight ) {
	reflectedLight.indirectDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );
}
void RE_IndirectSpecular_Physical( const in vec3 radiance, const in vec3 irradiance, const in vec3 clearcoatRadiance, const in vec3 geometryPosition, const in vec3 geometryNormal, const in vec3 geometryViewDir, const in vec3 geometryClearcoatNormal, const in PhysicalMaterial material, inout ReflectedLight reflectedLight) {
	#ifdef USE_CLEARCOAT
		clearcoatSpecularIndirect += clearcoatRadiance * EnvironmentBRDF( geometryClearcoatNormal, geometryViewDir, material.clearcoatF0, material.clearcoatF90, material.clearcoatRoughness );
	#endif
	#ifdef USE_SHEEN
		sheenSpecularIndirect += irradiance * material.sheenColor * IBLSheenBRDF( geometryNormal, geometryViewDir, material.sheenRoughness );
	#endif
	vec3 singleScattering = vec3( 0.0 );
	vec3 multiScattering = vec3( 0.0 );
	vec3 cosineWeightedIrradiance = irradiance * RECIPROCAL_PI;
	#ifdef USE_IRIDESCENCE
		computeMultiscatteringIridescence( geometryNormal, geometryViewDir, material.specularColor, material.specularF90, material.iridescence, material.iridescenceFresnel, material.roughness, singleScattering, multiScattering );
	#else
		computeMultiscattering( geometryNormal, geometryViewDir, material.specularColor, material.specularF90, material.roughness, singleScattering, multiScattering );
	#endif
	vec3 totalScattering = singleScattering + multiScattering;
	vec3 diffuse = material.diffuseColor * ( 1.0 - max( max( totalScattering.r, totalScattering.g ), totalScattering.b ) );
	reflectedLight.indirectSpecular += radiance * singleScattering;
	reflectedLight.indirectSpecular += multiScattering * cosineWeightedIrradiance;
	reflectedLight.indirectDiffuse += diffuse * cosineWeightedIrradiance;
}
#define RE_Direct				RE_Direct_Physical
#define RE_Direct_RectArea		RE_Direct_RectArea_Physical
#define RE_IndirectDiffuse		RE_IndirectDiffuse_Physical
#define RE_IndirectSpecular		RE_IndirectSpecular_Physical
float computeSpecularOcclusion( const in float dotNV, const in float ambientOcclusion, const in float roughness ) {
	return saturate( pow( dotNV + ambientOcclusion, exp2( - 16.0 * roughness - 1.0 ) ) - 1.0 + ambientOcclusion );
}`,E_=`
vec3 geometryPosition = - vViewPosition;
vec3 geometryNormal = normal;
vec3 geometryViewDir = ( isOrthographic ) ? vec3( 0, 0, 1 ) : normalize( vViewPosition );
vec3 geometryClearcoatNormal = vec3( 0.0 );
#ifdef USE_CLEARCOAT
	geometryClearcoatNormal = clearcoatNormal;
#endif
#ifdef USE_IRIDESCENCE
	float dotNVi = saturate( dot( normal, geometryViewDir ) );
	if ( material.iridescenceThickness == 0.0 ) {
		material.iridescence = 0.0;
	} else {
		material.iridescence = saturate( material.iridescence );
	}
	if ( material.iridescence > 0.0 ) {
		material.iridescenceFresnel = evalIridescence( 1.0, material.iridescenceIOR, dotNVi, material.iridescenceThickness, material.specularColor );
		material.iridescenceF0 = Schlick_to_F0( material.iridescenceFresnel, 1.0, dotNVi );
	}
#endif
IncidentLight directLight;
#if ( NUM_POINT_LIGHTS > 0 ) && defined( RE_Direct )
	PointLight pointLight;
	#if defined( USE_SHADOWMAP ) && NUM_POINT_LIGHT_SHADOWS > 0
	PointLightShadow pointLightShadow;
	#endif
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_POINT_LIGHTS; i ++ ) {
		pointLight = pointLights[ i ];
		getPointLightInfo( pointLight, geometryPosition, directLight );
		#if defined( USE_SHADOWMAP ) && ( UNROLLED_LOOP_INDEX < NUM_POINT_LIGHT_SHADOWS )
		pointLightShadow = pointLightShadows[ i ];
		directLight.color *= ( directLight.visible && receiveShadow ) ? getPointShadow( pointShadowMap[ i ], pointLightShadow.shadowMapSize, pointLightShadow.shadowIntensity, pointLightShadow.shadowBias, pointLightShadow.shadowRadius, vPointShadowCoord[ i ], pointLightShadow.shadowCameraNear, pointLightShadow.shadowCameraFar ) : 1.0;
		#endif
		RE_Direct( directLight, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
	}
	#pragma unroll_loop_end
#endif
#if ( NUM_SPOT_LIGHTS > 0 ) && defined( RE_Direct )
	SpotLight spotLight;
	vec4 spotColor;
	vec3 spotLightCoord;
	bool inSpotLightMap;
	#if defined( USE_SHADOWMAP ) && NUM_SPOT_LIGHT_SHADOWS > 0
	SpotLightShadow spotLightShadow;
	#endif
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_SPOT_LIGHTS; i ++ ) {
		spotLight = spotLights[ i ];
		getSpotLightInfo( spotLight, geometryPosition, directLight );
		#if ( UNROLLED_LOOP_INDEX < NUM_SPOT_LIGHT_SHADOWS_WITH_MAPS )
		#define SPOT_LIGHT_MAP_INDEX UNROLLED_LOOP_INDEX
		#elif ( UNROLLED_LOOP_INDEX < NUM_SPOT_LIGHT_SHADOWS )
		#define SPOT_LIGHT_MAP_INDEX NUM_SPOT_LIGHT_MAPS
		#else
		#define SPOT_LIGHT_MAP_INDEX ( UNROLLED_LOOP_INDEX - NUM_SPOT_LIGHT_SHADOWS + NUM_SPOT_LIGHT_SHADOWS_WITH_MAPS )
		#endif
		#if ( SPOT_LIGHT_MAP_INDEX < NUM_SPOT_LIGHT_MAPS )
			spotLightCoord = vSpotLightCoord[ i ].xyz / vSpotLightCoord[ i ].w;
			inSpotLightMap = all( lessThan( abs( spotLightCoord * 2. - 1. ), vec3( 1.0 ) ) );
			spotColor = texture2D( spotLightMap[ SPOT_LIGHT_MAP_INDEX ], spotLightCoord.xy );
			directLight.color = inSpotLightMap ? directLight.color * spotColor.rgb : directLight.color;
		#endif
		#undef SPOT_LIGHT_MAP_INDEX
		#if defined( USE_SHADOWMAP ) && ( UNROLLED_LOOP_INDEX < NUM_SPOT_LIGHT_SHADOWS )
		spotLightShadow = spotLightShadows[ i ];
		directLight.color *= ( directLight.visible && receiveShadow ) ? getShadow( spotShadowMap[ i ], spotLightShadow.shadowMapSize, spotLightShadow.shadowIntensity, spotLightShadow.shadowBias, spotLightShadow.shadowRadius, vSpotLightCoord[ i ] ) : 1.0;
		#endif
		RE_Direct( directLight, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
	}
	#pragma unroll_loop_end
#endif
#if ( NUM_DIR_LIGHTS > 0 ) && defined( RE_Direct )
	DirectionalLight directionalLight;
	#if defined( USE_SHADOWMAP ) && NUM_DIR_LIGHT_SHADOWS > 0
	DirectionalLightShadow directionalLightShadow;
	#endif
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_DIR_LIGHTS; i ++ ) {
		directionalLight = directionalLights[ i ];
		getDirectionalLightInfo( directionalLight, directLight );
		#if defined( USE_SHADOWMAP ) && ( UNROLLED_LOOP_INDEX < NUM_DIR_LIGHT_SHADOWS )
		directionalLightShadow = directionalLightShadows[ i ];
		directLight.color *= ( directLight.visible && receiveShadow ) ? getShadow( directionalShadowMap[ i ], directionalLightShadow.shadowMapSize, directionalLightShadow.shadowIntensity, directionalLightShadow.shadowBias, directionalLightShadow.shadowRadius, vDirectionalShadowCoord[ i ] ) : 1.0;
		#endif
		RE_Direct( directLight, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
	}
	#pragma unroll_loop_end
#endif
#if ( NUM_RECT_AREA_LIGHTS > 0 ) && defined( RE_Direct_RectArea )
	RectAreaLight rectAreaLight;
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_RECT_AREA_LIGHTS; i ++ ) {
		rectAreaLight = rectAreaLights[ i ];
		RE_Direct_RectArea( rectAreaLight, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
	}
	#pragma unroll_loop_end
#endif
#if defined( RE_IndirectDiffuse )
	vec3 iblIrradiance = vec3( 0.0 );
	vec3 irradiance = getAmbientLightIrradiance( ambientLightColor );
	#if defined( USE_LIGHT_PROBES )
		irradiance += getLightProbeIrradiance( lightProbe, geometryNormal );
	#endif
	#if ( NUM_HEMI_LIGHTS > 0 )
		#pragma unroll_loop_start
		for ( int i = 0; i < NUM_HEMI_LIGHTS; i ++ ) {
			irradiance += getHemisphereLightIrradiance( hemisphereLights[ i ], geometryNormal );
		}
		#pragma unroll_loop_end
	#endif
#endif
#if defined( RE_IndirectSpecular )
	vec3 radiance = vec3( 0.0 );
	vec3 clearcoatRadiance = vec3( 0.0 );
#endif`,A_=`#if defined( RE_IndirectDiffuse )
	#ifdef USE_LIGHTMAP
		vec4 lightMapTexel = texture2D( lightMap, vLightMapUv );
		vec3 lightMapIrradiance = lightMapTexel.rgb * lightMapIntensity;
		irradiance += lightMapIrradiance;
	#endif
	#if defined( USE_ENVMAP ) && defined( STANDARD ) && defined( ENVMAP_TYPE_CUBE_UV )
		iblIrradiance += getIBLIrradiance( geometryNormal );
	#endif
#endif
#if defined( USE_ENVMAP ) && defined( RE_IndirectSpecular )
	#ifdef USE_ANISOTROPY
		radiance += getIBLAnisotropyRadiance( geometryViewDir, geometryNormal, material.roughness, material.anisotropyB, material.anisotropy );
	#else
		radiance += getIBLRadiance( geometryViewDir, geometryNormal, material.roughness );
	#endif
	#ifdef USE_CLEARCOAT
		clearcoatRadiance += getIBLRadiance( geometryViewDir, geometryClearcoatNormal, material.clearcoatRoughness );
	#endif
#endif`,T_=`#if defined( RE_IndirectDiffuse )
	RE_IndirectDiffuse( irradiance, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
#endif
#if defined( RE_IndirectSpecular )
	RE_IndirectSpecular( radiance, iblIrradiance, clearcoatRadiance, geometryPosition, geometryNormal, geometryViewDir, geometryClearcoatNormal, material, reflectedLight );
#endif`,R_=`#if defined( USE_LOGDEPTHBUF )
	gl_FragDepth = vIsPerspective == 0.0 ? gl_FragCoord.z : log2( vFragDepth ) * logDepthBufFC * 0.5;
#endif`,C_=`#if defined( USE_LOGDEPTHBUF )
	uniform float logDepthBufFC;
	varying float vFragDepth;
	varying float vIsPerspective;
#endif`,P_=`#ifdef USE_LOGDEPTHBUF
	varying float vFragDepth;
	varying float vIsPerspective;
#endif`,I_=`#ifdef USE_LOGDEPTHBUF
	vFragDepth = 1.0 + gl_Position.w;
	vIsPerspective = float( isPerspectiveMatrix( projectionMatrix ) );
#endif`,L_=`#ifdef USE_MAP
	vec4 sampledDiffuseColor = texture2D( map, vMapUv );
	#ifdef DECODE_VIDEO_TEXTURE
		sampledDiffuseColor = sRGBTransferEOTF( sampledDiffuseColor );
	#endif
	diffuseColor *= sampledDiffuseColor;
#endif`,D_=`#ifdef USE_MAP
	uniform sampler2D map;
#endif`,N_=`#if defined( USE_MAP ) || defined( USE_ALPHAMAP )
	#if defined( USE_POINTS_UV )
		vec2 uv = vUv;
	#else
		vec2 uv = ( uvTransform * vec3( gl_PointCoord.x, 1.0 - gl_PointCoord.y, 1 ) ).xy;
	#endif
#endif
#ifdef USE_MAP
	diffuseColor *= texture2D( map, uv );
#endif
#ifdef USE_ALPHAMAP
	diffuseColor.a *= texture2D( alphaMap, uv ).g;
#endif`,U_=`#if defined( USE_POINTS_UV )
	varying vec2 vUv;
#else
	#if defined( USE_MAP ) || defined( USE_ALPHAMAP )
		uniform mat3 uvTransform;
	#endif
#endif
#ifdef USE_MAP
	uniform sampler2D map;
#endif
#ifdef USE_ALPHAMAP
	uniform sampler2D alphaMap;
#endif`,F_=`float metalnessFactor = metalness;
#ifdef USE_METALNESSMAP
	vec4 texelMetalness = texture2D( metalnessMap, vMetalnessMapUv );
	metalnessFactor *= texelMetalness.b;
#endif`,O_=`#ifdef USE_METALNESSMAP
	uniform sampler2D metalnessMap;
#endif`,k_=`#ifdef USE_INSTANCING_MORPH
	float morphTargetInfluences[ MORPHTARGETS_COUNT ];
	float morphTargetBaseInfluence = texelFetch( morphTexture, ivec2( 0, gl_InstanceID ), 0 ).r;
	for ( int i = 0; i < MORPHTARGETS_COUNT; i ++ ) {
		morphTargetInfluences[i] =  texelFetch( morphTexture, ivec2( i + 1, gl_InstanceID ), 0 ).r;
	}
#endif`,B_=`#if defined( USE_MORPHCOLORS )
	vColor *= morphTargetBaseInfluence;
	for ( int i = 0; i < MORPHTARGETS_COUNT; i ++ ) {
		#if defined( USE_COLOR_ALPHA )
			if ( morphTargetInfluences[ i ] != 0.0 ) vColor += getMorph( gl_VertexID, i, 2 ) * morphTargetInfluences[ i ];
		#elif defined( USE_COLOR )
			if ( morphTargetInfluences[ i ] != 0.0 ) vColor += getMorph( gl_VertexID, i, 2 ).rgb * morphTargetInfluences[ i ];
		#endif
	}
#endif`,z_=`#ifdef USE_MORPHNORMALS
	objectNormal *= morphTargetBaseInfluence;
	for ( int i = 0; i < MORPHTARGETS_COUNT; i ++ ) {
		if ( morphTargetInfluences[ i ] != 0.0 ) objectNormal += getMorph( gl_VertexID, i, 1 ).xyz * morphTargetInfluences[ i ];
	}
#endif`,H_=`#ifdef USE_MORPHTARGETS
	#ifndef USE_INSTANCING_MORPH
		uniform float morphTargetBaseInfluence;
		uniform float morphTargetInfluences[ MORPHTARGETS_COUNT ];
	#endif
	uniform sampler2DArray morphTargetsTexture;
	uniform ivec2 morphTargetsTextureSize;
	vec4 getMorph( const in int vertexIndex, const in int morphTargetIndex, const in int offset ) {
		int texelIndex = vertexIndex * MORPHTARGETS_TEXTURE_STRIDE + offset;
		int y = texelIndex / morphTargetsTextureSize.x;
		int x = texelIndex - y * morphTargetsTextureSize.x;
		ivec3 morphUV = ivec3( x, y, morphTargetIndex );
		return texelFetch( morphTargetsTexture, morphUV, 0 );
	}
#endif`,V_=`#ifdef USE_MORPHTARGETS
	transformed *= morphTargetBaseInfluence;
	for ( int i = 0; i < MORPHTARGETS_COUNT; i ++ ) {
		if ( morphTargetInfluences[ i ] != 0.0 ) transformed += getMorph( gl_VertexID, i, 0 ).xyz * morphTargetInfluences[ i ];
	}
#endif`,G_=`float faceDirection = gl_FrontFacing ? 1.0 : - 1.0;
#ifdef FLAT_SHADED
	vec3 fdx = dFdx( vViewPosition );
	vec3 fdy = dFdy( vViewPosition );
	vec3 normal = normalize( cross( fdx, fdy ) );
#else
	vec3 normal = normalize( vNormal );
	#ifdef DOUBLE_SIDED
		normal *= faceDirection;
	#endif
#endif
#if defined( USE_NORMALMAP_TANGENTSPACE ) || defined( USE_CLEARCOAT_NORMALMAP ) || defined( USE_ANISOTROPY )
	#ifdef USE_TANGENT
		mat3 tbn = mat3( normalize( vTangent ), normalize( vBitangent ), normal );
	#else
		mat3 tbn = getTangentFrame( - vViewPosition, normal,
		#if defined( USE_NORMALMAP )
			vNormalMapUv
		#elif defined( USE_CLEARCOAT_NORMALMAP )
			vClearcoatNormalMapUv
		#else
			vUv
		#endif
		);
	#endif
	#if defined( DOUBLE_SIDED ) && ! defined( FLAT_SHADED )
		tbn[0] *= faceDirection;
		tbn[1] *= faceDirection;
	#endif
#endif
#ifdef USE_CLEARCOAT_NORMALMAP
	#ifdef USE_TANGENT
		mat3 tbn2 = mat3( normalize( vTangent ), normalize( vBitangent ), normal );
	#else
		mat3 tbn2 = getTangentFrame( - vViewPosition, normal, vClearcoatNormalMapUv );
	#endif
	#if defined( DOUBLE_SIDED ) && ! defined( FLAT_SHADED )
		tbn2[0] *= faceDirection;
		tbn2[1] *= faceDirection;
	#endif
#endif
vec3 nonPerturbedNormal = normal;`,W_=`#ifdef USE_NORMALMAP_OBJECTSPACE
	normal = texture2D( normalMap, vNormalMapUv ).xyz * 2.0 - 1.0;
	#ifdef FLIP_SIDED
		normal = - normal;
	#endif
	#ifdef DOUBLE_SIDED
		normal = normal * faceDirection;
	#endif
	normal = normalize( normalMatrix * normal );
#elif defined( USE_NORMALMAP_TANGENTSPACE )
	vec3 mapN = texture2D( normalMap, vNormalMapUv ).xyz * 2.0 - 1.0;
	mapN.xy *= normalScale;
	normal = normalize( tbn * mapN );
#elif defined( USE_BUMPMAP )
	normal = perturbNormalArb( - vViewPosition, normal, dHdxy_fwd(), faceDirection );
#endif`,X_=`#ifndef FLAT_SHADED
	varying vec3 vNormal;
	#ifdef USE_TANGENT
		varying vec3 vTangent;
		varying vec3 vBitangent;
	#endif
#endif`,$_=`#ifndef FLAT_SHADED
	varying vec3 vNormal;
	#ifdef USE_TANGENT
		varying vec3 vTangent;
		varying vec3 vBitangent;
	#endif
#endif`,q_=`#ifndef FLAT_SHADED
	vNormal = normalize( transformedNormal );
	#ifdef USE_TANGENT
		vTangent = normalize( transformedTangent );
		vBitangent = normalize( cross( vNormal, vTangent ) * tangent.w );
	#endif
#endif`,Y_=`#ifdef USE_NORMALMAP
	uniform sampler2D normalMap;
	uniform vec2 normalScale;
#endif
#ifdef USE_NORMALMAP_OBJECTSPACE
	uniform mat3 normalMatrix;
#endif
#if ! defined ( USE_TANGENT ) && ( defined ( USE_NORMALMAP_TANGENTSPACE ) || defined ( USE_CLEARCOAT_NORMALMAP ) || defined( USE_ANISOTROPY ) )
	mat3 getTangentFrame( vec3 eye_pos, vec3 surf_norm, vec2 uv ) {
		vec3 q0 = dFdx( eye_pos.xyz );
		vec3 q1 = dFdy( eye_pos.xyz );
		vec2 st0 = dFdx( uv.st );
		vec2 st1 = dFdy( uv.st );
		vec3 N = surf_norm;
		vec3 q1perp = cross( q1, N );
		vec3 q0perp = cross( N, q0 );
		vec3 T = q1perp * st0.x + q0perp * st1.x;
		vec3 B = q1perp * st0.y + q0perp * st1.y;
		float det = max( dot( T, T ), dot( B, B ) );
		float scale = ( det == 0.0 ) ? 0.0 : inversesqrt( det );
		return mat3( T * scale, B * scale, N );
	}
#endif`,Z_=`#ifdef USE_CLEARCOAT
	vec3 clearcoatNormal = nonPerturbedNormal;
#endif`,K_=`#ifdef USE_CLEARCOAT_NORMALMAP
	vec3 clearcoatMapN = texture2D( clearcoatNormalMap, vClearcoatNormalMapUv ).xyz * 2.0 - 1.0;
	clearcoatMapN.xy *= clearcoatNormalScale;
	clearcoatNormal = normalize( tbn2 * clearcoatMapN );
#endif`,J_=`#ifdef USE_CLEARCOATMAP
	uniform sampler2D clearcoatMap;
#endif
#ifdef USE_CLEARCOAT_NORMALMAP
	uniform sampler2D clearcoatNormalMap;
	uniform vec2 clearcoatNormalScale;
#endif
#ifdef USE_CLEARCOAT_ROUGHNESSMAP
	uniform sampler2D clearcoatRoughnessMap;
#endif`,j_=`#ifdef USE_IRIDESCENCEMAP
	uniform sampler2D iridescenceMap;
#endif
#ifdef USE_IRIDESCENCE_THICKNESSMAP
	uniform sampler2D iridescenceThicknessMap;
#endif`,Q_=`#ifdef OPAQUE
diffuseColor.a = 1.0;
#endif
#ifdef USE_TRANSMISSION
diffuseColor.a *= material.transmissionAlpha;
#endif
gl_FragColor = vec4( outgoingLight, diffuseColor.a );`,e0=`vec3 packNormalToRGB( const in vec3 normal ) {
	return normalize( normal ) * 0.5 + 0.5;
}
vec3 unpackRGBToNormal( const in vec3 rgb ) {
	return 2.0 * rgb.xyz - 1.0;
}
const float PackUpscale = 256. / 255.;const float UnpackDownscale = 255. / 256.;const float ShiftRight8 = 1. / 256.;
const float Inv255 = 1. / 255.;
const vec4 PackFactors = vec4( 1.0, 256.0, 256.0 * 256.0, 256.0 * 256.0 * 256.0 );
const vec2 UnpackFactors2 = vec2( UnpackDownscale, 1.0 / PackFactors.g );
const vec3 UnpackFactors3 = vec3( UnpackDownscale / PackFactors.rg, 1.0 / PackFactors.b );
const vec4 UnpackFactors4 = vec4( UnpackDownscale / PackFactors.rgb, 1.0 / PackFactors.a );
vec4 packDepthToRGBA( const in float v ) {
	if( v <= 0.0 )
		return vec4( 0., 0., 0., 0. );
	if( v >= 1.0 )
		return vec4( 1., 1., 1., 1. );
	float vuf;
	float af = modf( v * PackFactors.a, vuf );
	float bf = modf( vuf * ShiftRight8, vuf );
	float gf = modf( vuf * ShiftRight8, vuf );
	return vec4( vuf * Inv255, gf * PackUpscale, bf * PackUpscale, af );
}
vec3 packDepthToRGB( const in float v ) {
	if( v <= 0.0 )
		return vec3( 0., 0., 0. );
	if( v >= 1.0 )
		return vec3( 1., 1., 1. );
	float vuf;
	float bf = modf( v * PackFactors.b, vuf );
	float gf = modf( vuf * ShiftRight8, vuf );
	return vec3( vuf * Inv255, gf * PackUpscale, bf );
}
vec2 packDepthToRG( const in float v ) {
	if( v <= 0.0 )
		return vec2( 0., 0. );
	if( v >= 1.0 )
		return vec2( 1., 1. );
	float vuf;
	float gf = modf( v * 256., vuf );
	return vec2( vuf * Inv255, gf );
}
float unpackRGBAToDepth( const in vec4 v ) {
	return dot( v, UnpackFactors4 );
}
float unpackRGBToDepth( const in vec3 v ) {
	return dot( v, UnpackFactors3 );
}
float unpackRGToDepth( const in vec2 v ) {
	return v.r * UnpackFactors2.r + v.g * UnpackFactors2.g;
}
vec4 pack2HalfToRGBA( const in vec2 v ) {
	vec4 r = vec4( v.x, fract( v.x * 255.0 ), v.y, fract( v.y * 255.0 ) );
	return vec4( r.x - r.y / 255.0, r.y, r.z - r.w / 255.0, r.w );
}
vec2 unpackRGBATo2Half( const in vec4 v ) {
	return vec2( v.x + ( v.y / 255.0 ), v.z + ( v.w / 255.0 ) );
}
float viewZToOrthographicDepth( const in float viewZ, const in float near, const in float far ) {
	return ( viewZ + near ) / ( near - far );
}
float orthographicDepthToViewZ( const in float depth, const in float near, const in float far ) {
	return depth * ( near - far ) - near;
}
float viewZToPerspectiveDepth( const in float viewZ, const in float near, const in float far ) {
	return ( ( near + viewZ ) * far ) / ( ( far - near ) * viewZ );
}
float perspectiveDepthToViewZ( const in float depth, const in float near, const in float far ) {
	return ( near * far ) / ( ( far - near ) * depth - far );
}`,t0=`#ifdef PREMULTIPLIED_ALPHA
	gl_FragColor.rgb *= gl_FragColor.a;
#endif`,n0=`vec4 mvPosition = vec4( transformed, 1.0 );
#ifdef USE_BATCHING
	mvPosition = batchingMatrix * mvPosition;
#endif
#ifdef USE_INSTANCING
	mvPosition = instanceMatrix * mvPosition;
#endif
mvPosition = modelViewMatrix * mvPosition;
gl_Position = projectionMatrix * mvPosition;`,i0=`#ifdef DITHERING
	gl_FragColor.rgb = dithering( gl_FragColor.rgb );
#endif`,r0=`#ifdef DITHERING
	vec3 dithering( vec3 color ) {
		float grid_position = rand( gl_FragCoord.xy );
		vec3 dither_shift_RGB = vec3( 0.25 / 255.0, -0.25 / 255.0, 0.25 / 255.0 );
		dither_shift_RGB = mix( 2.0 * dither_shift_RGB, -2.0 * dither_shift_RGB, grid_position );
		return color + dither_shift_RGB;
	}
#endif`,s0=`float roughnessFactor = roughness;
#ifdef USE_ROUGHNESSMAP
	vec4 texelRoughness = texture2D( roughnessMap, vRoughnessMapUv );
	roughnessFactor *= texelRoughness.g;
#endif`,o0=`#ifdef USE_ROUGHNESSMAP
	uniform sampler2D roughnessMap;
#endif`,a0=`#if NUM_SPOT_LIGHT_COORDS > 0
	varying vec4 vSpotLightCoord[ NUM_SPOT_LIGHT_COORDS ];
#endif
#if NUM_SPOT_LIGHT_MAPS > 0
	uniform sampler2D spotLightMap[ NUM_SPOT_LIGHT_MAPS ];
#endif
#ifdef USE_SHADOWMAP
	#if NUM_DIR_LIGHT_SHADOWS > 0
		uniform sampler2D directionalShadowMap[ NUM_DIR_LIGHT_SHADOWS ];
		varying vec4 vDirectionalShadowCoord[ NUM_DIR_LIGHT_SHADOWS ];
		struct DirectionalLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
		};
		uniform DirectionalLightShadow directionalLightShadows[ NUM_DIR_LIGHT_SHADOWS ];
	#endif
	#if NUM_SPOT_LIGHT_SHADOWS > 0
		uniform sampler2D spotShadowMap[ NUM_SPOT_LIGHT_SHADOWS ];
		struct SpotLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
		};
		uniform SpotLightShadow spotLightShadows[ NUM_SPOT_LIGHT_SHADOWS ];
	#endif
	#if NUM_POINT_LIGHT_SHADOWS > 0
		uniform sampler2D pointShadowMap[ NUM_POINT_LIGHT_SHADOWS ];
		varying vec4 vPointShadowCoord[ NUM_POINT_LIGHT_SHADOWS ];
		struct PointLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
			float shadowCameraNear;
			float shadowCameraFar;
		};
		uniform PointLightShadow pointLightShadows[ NUM_POINT_LIGHT_SHADOWS ];
	#endif
	float texture2DCompare( sampler2D depths, vec2 uv, float compare ) {
		return step( compare, unpackRGBAToDepth( texture2D( depths, uv ) ) );
	}
	vec2 texture2DDistribution( sampler2D shadow, vec2 uv ) {
		return unpackRGBATo2Half( texture2D( shadow, uv ) );
	}
	float VSMShadow (sampler2D shadow, vec2 uv, float compare ){
		float occlusion = 1.0;
		vec2 distribution = texture2DDistribution( shadow, uv );
		float hard_shadow = step( compare , distribution.x );
		if (hard_shadow != 1.0 ) {
			float distance = compare - distribution.x ;
			float variance = max( 0.00000, distribution.y * distribution.y );
			float softness_probability = variance / (variance + distance * distance );			softness_probability = clamp( ( softness_probability - 0.3 ) / ( 0.95 - 0.3 ), 0.0, 1.0 );			occlusion = clamp( max( hard_shadow, softness_probability ), 0.0, 1.0 );
		}
		return occlusion;
	}
	float getShadow( sampler2D shadowMap, vec2 shadowMapSize, float shadowIntensity, float shadowBias, float shadowRadius, vec4 shadowCoord ) {
		float shadow = 1.0;
		shadowCoord.xyz /= shadowCoord.w;
		shadowCoord.z += shadowBias;
		bool inFrustum = shadowCoord.x >= 0.0 && shadowCoord.x <= 1.0 && shadowCoord.y >= 0.0 && shadowCoord.y <= 1.0;
		bool frustumTest = inFrustum && shadowCoord.z <= 1.0;
		if ( frustumTest ) {
		#if defined( SHADOWMAP_TYPE_PCF )
			vec2 texelSize = vec2( 1.0 ) / shadowMapSize;
			float dx0 = - texelSize.x * shadowRadius;
			float dy0 = - texelSize.y * shadowRadius;
			float dx1 = + texelSize.x * shadowRadius;
			float dy1 = + texelSize.y * shadowRadius;
			float dx2 = dx0 / 2.0;
			float dy2 = dy0 / 2.0;
			float dx3 = dx1 / 2.0;
			float dy3 = dy1 / 2.0;
			shadow = (
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx0, dy0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( 0.0, dy0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx1, dy0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx2, dy2 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( 0.0, dy2 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx3, dy2 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx0, 0.0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx2, 0.0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy, shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx3, 0.0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx1, 0.0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx2, dy3 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( 0.0, dy3 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx3, dy3 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx0, dy1 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( 0.0, dy1 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, shadowCoord.xy + vec2( dx1, dy1 ), shadowCoord.z )
			) * ( 1.0 / 17.0 );
		#elif defined( SHADOWMAP_TYPE_PCF_SOFT )
			vec2 texelSize = vec2( 1.0 ) / shadowMapSize;
			float dx = texelSize.x;
			float dy = texelSize.y;
			vec2 uv = shadowCoord.xy;
			vec2 f = fract( uv * shadowMapSize + 0.5 );
			uv -= f * texelSize;
			shadow = (
				texture2DCompare( shadowMap, uv, shadowCoord.z ) +
				texture2DCompare( shadowMap, uv + vec2( dx, 0.0 ), shadowCoord.z ) +
				texture2DCompare( shadowMap, uv + vec2( 0.0, dy ), shadowCoord.z ) +
				texture2DCompare( shadowMap, uv + texelSize, shadowCoord.z ) +
				mix( texture2DCompare( shadowMap, uv + vec2( -dx, 0.0 ), shadowCoord.z ),
					 texture2DCompare( shadowMap, uv + vec2( 2.0 * dx, 0.0 ), shadowCoord.z ),
					 f.x ) +
				mix( texture2DCompare( shadowMap, uv + vec2( -dx, dy ), shadowCoord.z ),
					 texture2DCompare( shadowMap, uv + vec2( 2.0 * dx, dy ), shadowCoord.z ),
					 f.x ) +
				mix( texture2DCompare( shadowMap, uv + vec2( 0.0, -dy ), shadowCoord.z ),
					 texture2DCompare( shadowMap, uv + vec2( 0.0, 2.0 * dy ), shadowCoord.z ),
					 f.y ) +
				mix( texture2DCompare( shadowMap, uv + vec2( dx, -dy ), shadowCoord.z ),
					 texture2DCompare( shadowMap, uv + vec2( dx, 2.0 * dy ), shadowCoord.z ),
					 f.y ) +
				mix( mix( texture2DCompare( shadowMap, uv + vec2( -dx, -dy ), shadowCoord.z ),
						  texture2DCompare( shadowMap, uv + vec2( 2.0 * dx, -dy ), shadowCoord.z ),
						  f.x ),
					 mix( texture2DCompare( shadowMap, uv + vec2( -dx, 2.0 * dy ), shadowCoord.z ),
						  texture2DCompare( shadowMap, uv + vec2( 2.0 * dx, 2.0 * dy ), shadowCoord.z ),
						  f.x ),
					 f.y )
			) * ( 1.0 / 9.0 );
		#elif defined( SHADOWMAP_TYPE_VSM )
			shadow = VSMShadow( shadowMap, shadowCoord.xy, shadowCoord.z );
		#else
			shadow = texture2DCompare( shadowMap, shadowCoord.xy, shadowCoord.z );
		#endif
		}
		return mix( 1.0, shadow, shadowIntensity );
	}
	vec2 cubeToUV( vec3 v, float texelSizeY ) {
		vec3 absV = abs( v );
		float scaleToCube = 1.0 / max( absV.x, max( absV.y, absV.z ) );
		absV *= scaleToCube;
		v *= scaleToCube * ( 1.0 - 2.0 * texelSizeY );
		vec2 planar = v.xy;
		float almostATexel = 1.5 * texelSizeY;
		float almostOne = 1.0 - almostATexel;
		if ( absV.z >= almostOne ) {
			if ( v.z > 0.0 )
				planar.x = 4.0 - v.x;
		} else if ( absV.x >= almostOne ) {
			float signX = sign( v.x );
			planar.x = v.z * signX + 2.0 * signX;
		} else if ( absV.y >= almostOne ) {
			float signY = sign( v.y );
			planar.x = v.x + 2.0 * signY + 2.0;
			planar.y = v.z * signY - 2.0;
		}
		return vec2( 0.125, 0.25 ) * planar + vec2( 0.375, 0.75 );
	}
	float getPointShadow( sampler2D shadowMap, vec2 shadowMapSize, float shadowIntensity, float shadowBias, float shadowRadius, vec4 shadowCoord, float shadowCameraNear, float shadowCameraFar ) {
		float shadow = 1.0;
		vec3 lightToPosition = shadowCoord.xyz;
		
		float lightToPositionLength = length( lightToPosition );
		if ( lightToPositionLength - shadowCameraFar <= 0.0 && lightToPositionLength - shadowCameraNear >= 0.0 ) {
			float dp = ( lightToPositionLength - shadowCameraNear ) / ( shadowCameraFar - shadowCameraNear );			dp += shadowBias;
			vec3 bd3D = normalize( lightToPosition );
			vec2 texelSize = vec2( 1.0 ) / ( shadowMapSize * vec2( 4.0, 2.0 ) );
			#if defined( SHADOWMAP_TYPE_PCF ) || defined( SHADOWMAP_TYPE_PCF_SOFT ) || defined( SHADOWMAP_TYPE_VSM )
				vec2 offset = vec2( - 1, 1 ) * shadowRadius * texelSize.y;
				shadow = (
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.xyy, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.yyy, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.xyx, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.yyx, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.xxy, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.yxy, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.xxx, texelSize.y ), dp ) +
					texture2DCompare( shadowMap, cubeToUV( bd3D + offset.yxx, texelSize.y ), dp )
				) * ( 1.0 / 9.0 );
			#else
				shadow = texture2DCompare( shadowMap, cubeToUV( bd3D, texelSize.y ), dp );
			#endif
		}
		return mix( 1.0, shadow, shadowIntensity );
	}
#endif`,l0=`#if NUM_SPOT_LIGHT_COORDS > 0
	uniform mat4 spotLightMatrix[ NUM_SPOT_LIGHT_COORDS ];
	varying vec4 vSpotLightCoord[ NUM_SPOT_LIGHT_COORDS ];
#endif
#ifdef USE_SHADOWMAP
	#if NUM_DIR_LIGHT_SHADOWS > 0
		uniform mat4 directionalShadowMatrix[ NUM_DIR_LIGHT_SHADOWS ];
		varying vec4 vDirectionalShadowCoord[ NUM_DIR_LIGHT_SHADOWS ];
		struct DirectionalLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
		};
		uniform DirectionalLightShadow directionalLightShadows[ NUM_DIR_LIGHT_SHADOWS ];
	#endif
	#if NUM_SPOT_LIGHT_SHADOWS > 0
		struct SpotLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
		};
		uniform SpotLightShadow spotLightShadows[ NUM_SPOT_LIGHT_SHADOWS ];
	#endif
	#if NUM_POINT_LIGHT_SHADOWS > 0
		uniform mat4 pointShadowMatrix[ NUM_POINT_LIGHT_SHADOWS ];
		varying vec4 vPointShadowCoord[ NUM_POINT_LIGHT_SHADOWS ];
		struct PointLightShadow {
			float shadowIntensity;
			float shadowBias;
			float shadowNormalBias;
			float shadowRadius;
			vec2 shadowMapSize;
			float shadowCameraNear;
			float shadowCameraFar;
		};
		uniform PointLightShadow pointLightShadows[ NUM_POINT_LIGHT_SHADOWS ];
	#endif
#endif`,c0=`#if ( defined( USE_SHADOWMAP ) && ( NUM_DIR_LIGHT_SHADOWS > 0 || NUM_POINT_LIGHT_SHADOWS > 0 ) ) || ( NUM_SPOT_LIGHT_COORDS > 0 )
	vec3 shadowWorldNormal = inverseTransformDirection( transformedNormal, viewMatrix );
	vec4 shadowWorldPosition;
#endif
#if defined( USE_SHADOWMAP )
	#if NUM_DIR_LIGHT_SHADOWS > 0
		#pragma unroll_loop_start
		for ( int i = 0; i < NUM_DIR_LIGHT_SHADOWS; i ++ ) {
			shadowWorldPosition = worldPosition + vec4( shadowWorldNormal * directionalLightShadows[ i ].shadowNormalBias, 0 );
			vDirectionalShadowCoord[ i ] = directionalShadowMatrix[ i ] * shadowWorldPosition;
		}
		#pragma unroll_loop_end
	#endif
	#if NUM_POINT_LIGHT_SHADOWS > 0
		#pragma unroll_loop_start
		for ( int i = 0; i < NUM_POINT_LIGHT_SHADOWS; i ++ ) {
			shadowWorldPosition = worldPosition + vec4( shadowWorldNormal * pointLightShadows[ i ].shadowNormalBias, 0 );
			vPointShadowCoord[ i ] = pointShadowMatrix[ i ] * shadowWorldPosition;
		}
		#pragma unroll_loop_end
	#endif
#endif
#if NUM_SPOT_LIGHT_COORDS > 0
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_SPOT_LIGHT_COORDS; i ++ ) {
		shadowWorldPosition = worldPosition;
		#if ( defined( USE_SHADOWMAP ) && UNROLLED_LOOP_INDEX < NUM_SPOT_LIGHT_SHADOWS )
			shadowWorldPosition.xyz += shadowWorldNormal * spotLightShadows[ i ].shadowNormalBias;
		#endif
		vSpotLightCoord[ i ] = spotLightMatrix[ i ] * shadowWorldPosition;
	}
	#pragma unroll_loop_end
#endif`,u0=`float getShadowMask() {
	float shadow = 1.0;
	#ifdef USE_SHADOWMAP
	#if NUM_DIR_LIGHT_SHADOWS > 0
	DirectionalLightShadow directionalLight;
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_DIR_LIGHT_SHADOWS; i ++ ) {
		directionalLight = directionalLightShadows[ i ];
		shadow *= receiveShadow ? getShadow( directionalShadowMap[ i ], directionalLight.shadowMapSize, directionalLight.shadowIntensity, directionalLight.shadowBias, directionalLight.shadowRadius, vDirectionalShadowCoord[ i ] ) : 1.0;
	}
	#pragma unroll_loop_end
	#endif
	#if NUM_SPOT_LIGHT_SHADOWS > 0
	SpotLightShadow spotLight;
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_SPOT_LIGHT_SHADOWS; i ++ ) {
		spotLight = spotLightShadows[ i ];
		shadow *= receiveShadow ? getShadow( spotShadowMap[ i ], spotLight.shadowMapSize, spotLight.shadowIntensity, spotLight.shadowBias, spotLight.shadowRadius, vSpotLightCoord[ i ] ) : 1.0;
	}
	#pragma unroll_loop_end
	#endif
	#if NUM_POINT_LIGHT_SHADOWS > 0
	PointLightShadow pointLight;
	#pragma unroll_loop_start
	for ( int i = 0; i < NUM_POINT_LIGHT_SHADOWS; i ++ ) {
		pointLight = pointLightShadows[ i ];
		shadow *= receiveShadow ? getPointShadow( pointShadowMap[ i ], pointLight.shadowMapSize, pointLight.shadowIntensity, pointLight.shadowBias, pointLight.shadowRadius, vPointShadowCoord[ i ], pointLight.shadowCameraNear, pointLight.shadowCameraFar ) : 1.0;
	}
	#pragma unroll_loop_end
	#endif
	#endif
	return shadow;
}`,h0=`#ifdef USE_SKINNING
	mat4 boneMatX = getBoneMatrix( skinIndex.x );
	mat4 boneMatY = getBoneMatrix( skinIndex.y );
	mat4 boneMatZ = getBoneMatrix( skinIndex.z );
	mat4 boneMatW = getBoneMatrix( skinIndex.w );
#endif`,d0=`#ifdef USE_SKINNING
	uniform mat4 bindMatrix;
	uniform mat4 bindMatrixInverse;
	uniform highp sampler2D boneTexture;
	mat4 getBoneMatrix( const in float i ) {
		int size = textureSize( boneTexture, 0 ).x;
		int j = int( i ) * 4;
		int x = j % size;
		int y = j / size;
		vec4 v1 = texelFetch( boneTexture, ivec2( x, y ), 0 );
		vec4 v2 = texelFetch( boneTexture, ivec2( x + 1, y ), 0 );
		vec4 v3 = texelFetch( boneTexture, ivec2( x + 2, y ), 0 );
		vec4 v4 = texelFetch( boneTexture, ivec2( x + 3, y ), 0 );
		return mat4( v1, v2, v3, v4 );
	}
#endif`,f0=`#ifdef USE_SKINNING
	vec4 skinVertex = bindMatrix * vec4( transformed, 1.0 );
	vec4 skinned = vec4( 0.0 );
	skinned += boneMatX * skinVertex * skinWeight.x;
	skinned += boneMatY * skinVertex * skinWeight.y;
	skinned += boneMatZ * skinVertex * skinWeight.z;
	skinned += boneMatW * skinVertex * skinWeight.w;
	transformed = ( bindMatrixInverse * skinned ).xyz;
#endif`,p0=`#ifdef USE_SKINNING
	mat4 skinMatrix = mat4( 0.0 );
	skinMatrix += skinWeight.x * boneMatX;
	skinMatrix += skinWeight.y * boneMatY;
	skinMatrix += skinWeight.z * boneMatZ;
	skinMatrix += skinWeight.w * boneMatW;
	skinMatrix = bindMatrixInverse * skinMatrix * bindMatrix;
	objectNormal = vec4( skinMatrix * vec4( objectNormal, 0.0 ) ).xyz;
	#ifdef USE_TANGENT
		objectTangent = vec4( skinMatrix * vec4( objectTangent, 0.0 ) ).xyz;
	#endif
#endif`,m0=`float specularStrength;
#ifdef USE_SPECULARMAP
	vec4 texelSpecular = texture2D( specularMap, vSpecularMapUv );
	specularStrength = texelSpecular.r;
#else
	specularStrength = 1.0;
#endif`,g0=`#ifdef USE_SPECULARMAP
	uniform sampler2D specularMap;
#endif`,x0=`#if defined( TONE_MAPPING )
	gl_FragColor.rgb = toneMapping( gl_FragColor.rgb );
#endif`,y0=`#ifndef saturate
#define saturate( a ) clamp( a, 0.0, 1.0 )
#endif
uniform float toneMappingExposure;
vec3 LinearToneMapping( vec3 color ) {
	return saturate( toneMappingExposure * color );
}
vec3 ReinhardToneMapping( vec3 color ) {
	color *= toneMappingExposure;
	return saturate( color / ( vec3( 1.0 ) + color ) );
}
vec3 CineonToneMapping( vec3 color ) {
	color *= toneMappingExposure;
	color = max( vec3( 0.0 ), color - 0.004 );
	return pow( ( color * ( 6.2 * color + 0.5 ) ) / ( color * ( 6.2 * color + 1.7 ) + 0.06 ), vec3( 2.2 ) );
}
vec3 RRTAndODTFit( vec3 v ) {
	vec3 a = v * ( v + 0.0245786 ) - 0.000090537;
	vec3 b = v * ( 0.983729 * v + 0.4329510 ) + 0.238081;
	return a / b;
}
vec3 ACESFilmicToneMapping( vec3 color ) {
	const mat3 ACESInputMat = mat3(
		vec3( 0.59719, 0.07600, 0.02840 ),		vec3( 0.35458, 0.90834, 0.13383 ),
		vec3( 0.04823, 0.01566, 0.83777 )
	);
	const mat3 ACESOutputMat = mat3(
		vec3(  1.60475, -0.10208, -0.00327 ),		vec3( -0.53108,  1.10813, -0.07276 ),
		vec3( -0.07367, -0.00605,  1.07602 )
	);
	color *= toneMappingExposure / 0.6;
	color = ACESInputMat * color;
	color = RRTAndODTFit( color );
	color = ACESOutputMat * color;
	return saturate( color );
}
const mat3 LINEAR_REC2020_TO_LINEAR_SRGB = mat3(
	vec3( 1.6605, - 0.1246, - 0.0182 ),
	vec3( - 0.5876, 1.1329, - 0.1006 ),
	vec3( - 0.0728, - 0.0083, 1.1187 )
);
const mat3 LINEAR_SRGB_TO_LINEAR_REC2020 = mat3(
	vec3( 0.6274, 0.0691, 0.0164 ),
	vec3( 0.3293, 0.9195, 0.0880 ),
	vec3( 0.0433, 0.0113, 0.8956 )
);
vec3 agxDefaultContrastApprox( vec3 x ) {
	vec3 x2 = x * x;
	vec3 x4 = x2 * x2;
	return + 15.5 * x4 * x2
		- 40.14 * x4 * x
		+ 31.96 * x4
		- 6.868 * x2 * x
		+ 0.4298 * x2
		+ 0.1191 * x
		- 0.00232;
}
vec3 AgXToneMapping( vec3 color ) {
	const mat3 AgXInsetMatrix = mat3(
		vec3( 0.856627153315983, 0.137318972929847, 0.11189821299995 ),
		vec3( 0.0951212405381588, 0.761241990602591, 0.0767994186031903 ),
		vec3( 0.0482516061458583, 0.101439036467562, 0.811302368396859 )
	);
	const mat3 AgXOutsetMatrix = mat3(
		vec3( 1.1271005818144368, - 0.1413297634984383, - 0.14132976349843826 ),
		vec3( - 0.11060664309660323, 1.157823702216272, - 0.11060664309660294 ),
		vec3( - 0.016493938717834573, - 0.016493938717834257, 1.2519364065950405 )
	);
	const float AgxMinEv = - 12.47393;	const float AgxMaxEv = 4.026069;
	color *= toneMappingExposure;
	color = LINEAR_SRGB_TO_LINEAR_REC2020 * color;
	color = AgXInsetMatrix * color;
	color = max( color, 1e-10 );	color = log2( color );
	color = ( color - AgxMinEv ) / ( AgxMaxEv - AgxMinEv );
	color = clamp( color, 0.0, 1.0 );
	color = agxDefaultContrastApprox( color );
	color = AgXOutsetMatrix * color;
	color = pow( max( vec3( 0.0 ), color ), vec3( 2.2 ) );
	color = LINEAR_REC2020_TO_LINEAR_SRGB * color;
	color = clamp( color, 0.0, 1.0 );
	return color;
}
vec3 NeutralToneMapping( vec3 color ) {
	const float StartCompression = 0.8 - 0.04;
	const float Desaturation = 0.15;
	color *= toneMappingExposure;
	float x = min( color.r, min( color.g, color.b ) );
	float offset = x < 0.08 ? x - 6.25 * x * x : 0.04;
	color -= offset;
	float peak = max( color.r, max( color.g, color.b ) );
	if ( peak < StartCompression ) return color;
	float d = 1. - StartCompression;
	float newPeak = 1. - d * d / ( peak + d - StartCompression );
	color *= newPeak / peak;
	float g = 1. - 1. / ( Desaturation * ( peak - newPeak ) + 1. );
	return mix( color, vec3( newPeak ), g );
}
vec3 CustomToneMapping( vec3 color ) { return color; }`,_0=`#ifdef USE_TRANSMISSION
	material.transmission = transmission;
	material.transmissionAlpha = 1.0;
	material.thickness = thickness;
	material.attenuationDistance = attenuationDistance;
	material.attenuationColor = attenuationColor;
	#ifdef USE_TRANSMISSIONMAP
		material.transmission *= texture2D( transmissionMap, vTransmissionMapUv ).r;
	#endif
	#ifdef USE_THICKNESSMAP
		material.thickness *= texture2D( thicknessMap, vThicknessMapUv ).g;
	#endif
	vec3 pos = vWorldPosition;
	vec3 v = normalize( cameraPosition - pos );
	vec3 n = inverseTransformDirection( normal, viewMatrix );
	vec4 transmitted = getIBLVolumeRefraction(
		n, v, material.roughness, material.diffuseColor, material.specularColor, material.specularF90,
		pos, modelMatrix, viewMatrix, projectionMatrix, material.dispersion, material.ior, material.thickness,
		material.attenuationColor, material.attenuationDistance );
	material.transmissionAlpha = mix( material.transmissionAlpha, transmitted.a, material.transmission );
	totalDiffuse = mix( totalDiffuse, transmitted.rgb, material.transmission );
#endif`,v0=`#ifdef USE_TRANSMISSION
	uniform float transmission;
	uniform float thickness;
	uniform float attenuationDistance;
	uniform vec3 attenuationColor;
	#ifdef USE_TRANSMISSIONMAP
		uniform sampler2D transmissionMap;
	#endif
	#ifdef USE_THICKNESSMAP
		uniform sampler2D thicknessMap;
	#endif
	uniform vec2 transmissionSamplerSize;
	uniform sampler2D transmissionSamplerMap;
	uniform mat4 modelMatrix;
	uniform mat4 projectionMatrix;
	varying vec3 vWorldPosition;
	float w0( float a ) {
		return ( 1.0 / 6.0 ) * ( a * ( a * ( - a + 3.0 ) - 3.0 ) + 1.0 );
	}
	float w1( float a ) {
		return ( 1.0 / 6.0 ) * ( a *  a * ( 3.0 * a - 6.0 ) + 4.0 );
	}
	float w2( float a ){
		return ( 1.0 / 6.0 ) * ( a * ( a * ( - 3.0 * a + 3.0 ) + 3.0 ) + 1.0 );
	}
	float w3( float a ) {
		return ( 1.0 / 6.0 ) * ( a * a * a );
	}
	float g0( float a ) {
		return w0( a ) + w1( a );
	}
	float g1( float a ) {
		return w2( a ) + w3( a );
	}
	float h0( float a ) {
		return - 1.0 + w1( a ) / ( w0( a ) + w1( a ) );
	}
	float h1( float a ) {
		return 1.0 + w3( a ) / ( w2( a ) + w3( a ) );
	}
	vec4 bicubic( sampler2D tex, vec2 uv, vec4 texelSize, float lod ) {
		uv = uv * texelSize.zw + 0.5;
		vec2 iuv = floor( uv );
		vec2 fuv = fract( uv );
		float g0x = g0( fuv.x );
		float g1x = g1( fuv.x );
		float h0x = h0( fuv.x );
		float h1x = h1( fuv.x );
		float h0y = h0( fuv.y );
		float h1y = h1( fuv.y );
		vec2 p0 = ( vec2( iuv.x + h0x, iuv.y + h0y ) - 0.5 ) * texelSize.xy;
		vec2 p1 = ( vec2( iuv.x + h1x, iuv.y + h0y ) - 0.5 ) * texelSize.xy;
		vec2 p2 = ( vec2( iuv.x + h0x, iuv.y + h1y ) - 0.5 ) * texelSize.xy;
		vec2 p3 = ( vec2( iuv.x + h1x, iuv.y + h1y ) - 0.5 ) * texelSize.xy;
		return g0( fuv.y ) * ( g0x * textureLod( tex, p0, lod ) + g1x * textureLod( tex, p1, lod ) ) +
			g1( fuv.y ) * ( g0x * textureLod( tex, p2, lod ) + g1x * textureLod( tex, p3, lod ) );
	}
	vec4 textureBicubic( sampler2D sampler, vec2 uv, float lod ) {
		vec2 fLodSize = vec2( textureSize( sampler, int( lod ) ) );
		vec2 cLodSize = vec2( textureSize( sampler, int( lod + 1.0 ) ) );
		vec2 fLodSizeInv = 1.0 / fLodSize;
		vec2 cLodSizeInv = 1.0 / cLodSize;
		vec4 fSample = bicubic( sampler, uv, vec4( fLodSizeInv, fLodSize ), floor( lod ) );
		vec4 cSample = bicubic( sampler, uv, vec4( cLodSizeInv, cLodSize ), ceil( lod ) );
		return mix( fSample, cSample, fract( lod ) );
	}
	vec3 getVolumeTransmissionRay( const in vec3 n, const in vec3 v, const in float thickness, const in float ior, const in mat4 modelMatrix ) {
		vec3 refractionVector = refract( - v, normalize( n ), 1.0 / ior );
		vec3 modelScale;
		modelScale.x = length( vec3( modelMatrix[ 0 ].xyz ) );
		modelScale.y = length( vec3( modelMatrix[ 1 ].xyz ) );
		modelScale.z = length( vec3( modelMatrix[ 2 ].xyz ) );
		return normalize( refractionVector ) * thickness * modelScale;
	}
	float applyIorToRoughness( const in float roughness, const in float ior ) {
		return roughness * clamp( ior * 2.0 - 2.0, 0.0, 1.0 );
	}
	vec4 getTransmissionSample( const in vec2 fragCoord, const in float roughness, const in float ior ) {
		float lod = log2( transmissionSamplerSize.x ) * applyIorToRoughness( roughness, ior );
		return textureBicubic( transmissionSamplerMap, fragCoord.xy, lod );
	}
	vec3 volumeAttenuation( const in float transmissionDistance, const in vec3 attenuationColor, const in float attenuationDistance ) {
		if ( isinf( attenuationDistance ) ) {
			return vec3( 1.0 );
		} else {
			vec3 attenuationCoefficient = -log( attenuationColor ) / attenuationDistance;
			vec3 transmittance = exp( - attenuationCoefficient * transmissionDistance );			return transmittance;
		}
	}
	vec4 getIBLVolumeRefraction( const in vec3 n, const in vec3 v, const in float roughness, const in vec3 diffuseColor,
		const in vec3 specularColor, const in float specularF90, const in vec3 position, const in mat4 modelMatrix,
		const in mat4 viewMatrix, const in mat4 projMatrix, const in float dispersion, const in float ior, const in float thickness,
		const in vec3 attenuationColor, const in float attenuationDistance ) {
		vec4 transmittedLight;
		vec3 transmittance;
		#ifdef USE_DISPERSION
			float halfSpread = ( ior - 1.0 ) * 0.025 * dispersion;
			vec3 iors = vec3( ior - halfSpread, ior, ior + halfSpread );
			for ( int i = 0; i < 3; i ++ ) {
				vec3 transmissionRay = getVolumeTransmissionRay( n, v, thickness, iors[ i ], modelMatrix );
				vec3 refractedRayExit = position + transmissionRay;
		
				vec4 ndcPos = projMatrix * viewMatrix * vec4( refractedRayExit, 1.0 );
				vec2 refractionCoords = ndcPos.xy / ndcPos.w;
				refractionCoords += 1.0;
				refractionCoords /= 2.0;
		
				vec4 transmissionSample = getTransmissionSample( refractionCoords, roughness, iors[ i ] );
				transmittedLight[ i ] = transmissionSample[ i ];
				transmittedLight.a += transmissionSample.a;
				transmittance[ i ] = diffuseColor[ i ] * volumeAttenuation( length( transmissionRay ), attenuationColor, attenuationDistance )[ i ];
			}
			transmittedLight.a /= 3.0;
		
		#else
		
			vec3 transmissionRay = getVolumeTransmissionRay( n, v, thickness, ior, modelMatrix );
			vec3 refractedRayExit = position + transmissionRay;
			vec4 ndcPos = projMatrix * viewMatrix * vec4( refractedRayExit, 1.0 );
			vec2 refractionCoords = ndcPos.xy / ndcPos.w;
			refractionCoords += 1.0;
			refractionCoords /= 2.0;
			transmittedLight = getTransmissionSample( refractionCoords, roughness, ior );
			transmittance = diffuseColor * volumeAttenuation( length( transmissionRay ), attenuationColor, attenuationDistance );
		
		#endif
		vec3 attenuatedColor = transmittance * transmittedLight.rgb;
		vec3 F = EnvironmentBRDF( n, v, specularColor, specularF90, roughness );
		float transmittanceFactor = ( transmittance.r + transmittance.g + transmittance.b ) / 3.0;
		return vec4( ( 1.0 - F ) * attenuatedColor, 1.0 - ( 1.0 - transmittedLight.a ) * transmittanceFactor );
	}
#endif`,b0=`#if defined( USE_UV ) || defined( USE_ANISOTROPY )
	varying vec2 vUv;
#endif
#ifdef USE_MAP
	varying vec2 vMapUv;
#endif
#ifdef USE_ALPHAMAP
	varying vec2 vAlphaMapUv;
#endif
#ifdef USE_LIGHTMAP
	varying vec2 vLightMapUv;
#endif
#ifdef USE_AOMAP
	varying vec2 vAoMapUv;
#endif
#ifdef USE_BUMPMAP
	varying vec2 vBumpMapUv;
#endif
#ifdef USE_NORMALMAP
	varying vec2 vNormalMapUv;
#endif
#ifdef USE_EMISSIVEMAP
	varying vec2 vEmissiveMapUv;
#endif
#ifdef USE_METALNESSMAP
	varying vec2 vMetalnessMapUv;
#endif
#ifdef USE_ROUGHNESSMAP
	varying vec2 vRoughnessMapUv;
#endif
#ifdef USE_ANISOTROPYMAP
	varying vec2 vAnisotropyMapUv;
#endif
#ifdef USE_CLEARCOATMAP
	varying vec2 vClearcoatMapUv;
#endif
#ifdef USE_CLEARCOAT_NORMALMAP
	varying vec2 vClearcoatNormalMapUv;
#endif
#ifdef USE_CLEARCOAT_ROUGHNESSMAP
	varying vec2 vClearcoatRoughnessMapUv;
#endif
#ifdef USE_IRIDESCENCEMAP
	varying vec2 vIridescenceMapUv;
#endif
#ifdef USE_IRIDESCENCE_THICKNESSMAP
	varying vec2 vIridescenceThicknessMapUv;
#endif
#ifdef USE_SHEEN_COLORMAP
	varying vec2 vSheenColorMapUv;
#endif
#ifdef USE_SHEEN_ROUGHNESSMAP
	varying vec2 vSheenRoughnessMapUv;
#endif
#ifdef USE_SPECULARMAP
	varying vec2 vSpecularMapUv;
#endif
#ifdef USE_SPECULAR_COLORMAP
	varying vec2 vSpecularColorMapUv;
#endif
#ifdef USE_SPECULAR_INTENSITYMAP
	varying vec2 vSpecularIntensityMapUv;
#endif
#ifdef USE_TRANSMISSIONMAP
	uniform mat3 transmissionMapTransform;
	varying vec2 vTransmissionMapUv;
#endif
#ifdef USE_THICKNESSMAP
	uniform mat3 thicknessMapTransform;
	varying vec2 vThicknessMapUv;
#endif`,M0=`#if defined( USE_UV ) || defined( USE_ANISOTROPY )
	varying vec2 vUv;
#endif
#ifdef USE_MAP
	uniform mat3 mapTransform;
	varying vec2 vMapUv;
#endif
#ifdef USE_ALPHAMAP
	uniform mat3 alphaMapTransform;
	varying vec2 vAlphaMapUv;
#endif
#ifdef USE_LIGHTMAP
	uniform mat3 lightMapTransform;
	varying vec2 vLightMapUv;
#endif
#ifdef USE_AOMAP
	uniform mat3 aoMapTransform;
	varying vec2 vAoMapUv;
#endif
#ifdef USE_BUMPMAP
	uniform mat3 bumpMapTransform;
	varying vec2 vBumpMapUv;
#endif
#ifdef USE_NORMALMAP
	uniform mat3 normalMapTransform;
	varying vec2 vNormalMapUv;
#endif
#ifdef USE_DISPLACEMENTMAP
	uniform mat3 displacementMapTransform;
	varying vec2 vDisplacementMapUv;
#endif
#ifdef USE_EMISSIVEMAP
	uniform mat3 emissiveMapTransform;
	varying vec2 vEmissiveMapUv;
#endif
#ifdef USE_METALNESSMAP
	uniform mat3 metalnessMapTransform;
	varying vec2 vMetalnessMapUv;
#endif
#ifdef USE_ROUGHNESSMAP
	uniform mat3 roughnessMapTransform;
	varying vec2 vRoughnessMapUv;
#endif
#ifdef USE_ANISOTROPYMAP
	uniform mat3 anisotropyMapTransform;
	varying vec2 vAnisotropyMapUv;
#endif
#ifdef USE_CLEARCOATMAP
	uniform mat3 clearcoatMapTransform;
	varying vec2 vClearcoatMapUv;
#endif
#ifdef USE_CLEARCOAT_NORMALMAP
	uniform mat3 clearcoatNormalMapTransform;
	varying vec2 vClearcoatNormalMapUv;
#endif
#ifdef USE_CLEARCOAT_ROUGHNESSMAP
	uniform mat3 clearcoatRoughnessMapTransform;
	varying vec2 vClearcoatRoughnessMapUv;
#endif
#ifdef USE_SHEEN_COLORMAP
	uniform mat3 sheenColorMapTransform;
	varying vec2 vSheenColorMapUv;
#endif
#ifdef USE_SHEEN_ROUGHNESSMAP
	uniform mat3 sheenRoughnessMapTransform;
	varying vec2 vSheenRoughnessMapUv;
#endif
#ifdef USE_IRIDESCENCEMAP
	uniform mat3 iridescenceMapTransform;
	varying vec2 vIridescenceMapUv;
#endif
#ifdef USE_IRIDESCENCE_THICKNESSMAP
	uniform mat3 iridescenceThicknessMapTransform;
	varying vec2 vIridescenceThicknessMapUv;
#endif
#ifdef USE_SPECULARMAP
	uniform mat3 specularMapTransform;
	varying vec2 vSpecularMapUv;
#endif
#ifdef USE_SPECULAR_COLORMAP
	uniform mat3 specularColorMapTransform;
	varying vec2 vSpecularColorMapUv;
#endif
#ifdef USE_SPECULAR_INTENSITYMAP
	uniform mat3 specularIntensityMapTransform;
	varying vec2 vSpecularIntensityMapUv;
#endif
#ifdef USE_TRANSMISSIONMAP
	uniform mat3 transmissionMapTransform;
	varying vec2 vTransmissionMapUv;
#endif
#ifdef USE_THICKNESSMAP
	uniform mat3 thicknessMapTransform;
	varying vec2 vThicknessMapUv;
#endif`,S0=`#if defined( USE_UV ) || defined( USE_ANISOTROPY )
	vUv = vec3( uv, 1 ).xy;
#endif
#ifdef USE_MAP
	vMapUv = ( mapTransform * vec3( MAP_UV, 1 ) ).xy;
#endif
#ifdef USE_ALPHAMAP
	vAlphaMapUv = ( alphaMapTransform * vec3( ALPHAMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_LIGHTMAP
	vLightMapUv = ( lightMapTransform * vec3( LIGHTMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_AOMAP
	vAoMapUv = ( aoMapTransform * vec3( AOMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_BUMPMAP
	vBumpMapUv = ( bumpMapTransform * vec3( BUMPMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_NORMALMAP
	vNormalMapUv = ( normalMapTransform * vec3( NORMALMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_DISPLACEMENTMAP
	vDisplacementMapUv = ( displacementMapTransform * vec3( DISPLACEMENTMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_EMISSIVEMAP
	vEmissiveMapUv = ( emissiveMapTransform * vec3( EMISSIVEMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_METALNESSMAP
	vMetalnessMapUv = ( metalnessMapTransform * vec3( METALNESSMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_ROUGHNESSMAP
	vRoughnessMapUv = ( roughnessMapTransform * vec3( ROUGHNESSMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_ANISOTROPYMAP
	vAnisotropyMapUv = ( anisotropyMapTransform * vec3( ANISOTROPYMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_CLEARCOATMAP
	vClearcoatMapUv = ( clearcoatMapTransform * vec3( CLEARCOATMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_CLEARCOAT_NORMALMAP
	vClearcoatNormalMapUv = ( clearcoatNormalMapTransform * vec3( CLEARCOAT_NORMALMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_CLEARCOAT_ROUGHNESSMAP
	vClearcoatRoughnessMapUv = ( clearcoatRoughnessMapTransform * vec3( CLEARCOAT_ROUGHNESSMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_IRIDESCENCEMAP
	vIridescenceMapUv = ( iridescenceMapTransform * vec3( IRIDESCENCEMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_IRIDESCENCE_THICKNESSMAP
	vIridescenceThicknessMapUv = ( iridescenceThicknessMapTransform * vec3( IRIDESCENCE_THICKNESSMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_SHEEN_COLORMAP
	vSheenColorMapUv = ( sheenColorMapTransform * vec3( SHEEN_COLORMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_SHEEN_ROUGHNESSMAP
	vSheenRoughnessMapUv = ( sheenRoughnessMapTransform * vec3( SHEEN_ROUGHNESSMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_SPECULARMAP
	vSpecularMapUv = ( specularMapTransform * vec3( SPECULARMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_SPECULAR_COLORMAP
	vSpecularColorMapUv = ( specularColorMapTransform * vec3( SPECULAR_COLORMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_SPECULAR_INTENSITYMAP
	vSpecularIntensityMapUv = ( specularIntensityMapTransform * vec3( SPECULAR_INTENSITYMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_TRANSMISSIONMAP
	vTransmissionMapUv = ( transmissionMapTransform * vec3( TRANSMISSIONMAP_UV, 1 ) ).xy;
#endif
#ifdef USE_THICKNESSMAP
	vThicknessMapUv = ( thicknessMapTransform * vec3( THICKNESSMAP_UV, 1 ) ).xy;
#endif`,w0=`#if defined( USE_ENVMAP ) || defined( DISTANCE ) || defined ( USE_SHADOWMAP ) || defined ( USE_TRANSMISSION ) || NUM_SPOT_LIGHT_COORDS > 0
	vec4 worldPosition = vec4( transformed, 1.0 );
	#ifdef USE_BATCHING
		worldPosition = batchingMatrix * worldPosition;
	#endif
	#ifdef USE_INSTANCING
		worldPosition = instanceMatrix * worldPosition;
	#endif
	worldPosition = modelMatrix * worldPosition;
#endif`,E0=`varying vec2 vUv;
uniform mat3 uvTransform;
void main() {
	vUv = ( uvTransform * vec3( uv, 1 ) ).xy;
	gl_Position = vec4( position.xy, 1.0, 1.0 );
}`,A0=`uniform sampler2D t2D;
uniform float backgroundIntensity;
varying vec2 vUv;
void main() {
	vec4 texColor = texture2D( t2D, vUv );
	#ifdef DECODE_VIDEO_TEXTURE
		texColor = vec4( mix( pow( texColor.rgb * 0.9478672986 + vec3( 0.0521327014 ), vec3( 2.4 ) ), texColor.rgb * 0.0773993808, vec3( lessThanEqual( texColor.rgb, vec3( 0.04045 ) ) ) ), texColor.w );
	#endif
	texColor.rgb *= backgroundIntensity;
	gl_FragColor = texColor;
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
}`,T0=`varying vec3 vWorldDirection;
#include <common>
void main() {
	vWorldDirection = transformDirection( position, modelMatrix );
	#include <begin_vertex>
	#include <project_vertex>
	gl_Position.z = gl_Position.w;
}`,R0=`#ifdef ENVMAP_TYPE_CUBE
	uniform samplerCube envMap;
#elif defined( ENVMAP_TYPE_CUBE_UV )
	uniform sampler2D envMap;
#endif
uniform float flipEnvMap;
uniform float backgroundBlurriness;
uniform float backgroundIntensity;
uniform mat3 backgroundRotation;
varying vec3 vWorldDirection;
#include <cube_uv_reflection_fragment>
void main() {
	#ifdef ENVMAP_TYPE_CUBE
		vec4 texColor = textureCube( envMap, backgroundRotation * vec3( flipEnvMap * vWorldDirection.x, vWorldDirection.yz ) );
	#elif defined( ENVMAP_TYPE_CUBE_UV )
		vec4 texColor = textureCubeUV( envMap, backgroundRotation * vWorldDirection, backgroundBlurriness );
	#else
		vec4 texColor = vec4( 0.0, 0.0, 0.0, 1.0 );
	#endif
	texColor.rgb *= backgroundIntensity;
	gl_FragColor = texColor;
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
}`,C0=`varying vec3 vWorldDirection;
#include <common>
void main() {
	vWorldDirection = transformDirection( position, modelMatrix );
	#include <begin_vertex>
	#include <project_vertex>
	gl_Position.z = gl_Position.w;
}`,P0=`uniform samplerCube tCube;
uniform float tFlip;
uniform float opacity;
varying vec3 vWorldDirection;
void main() {
	vec4 texColor = textureCube( tCube, vec3( tFlip * vWorldDirection.x, vWorldDirection.yz ) );
	gl_FragColor = texColor;
	gl_FragColor.a *= opacity;
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
}`,I0=`#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
varying vec2 vHighPrecisionZW;
void main() {
	#include <uv_vertex>
	#include <batching_vertex>
	#include <skinbase_vertex>
	#include <morphinstance_vertex>
	#ifdef USE_DISPLACEMENTMAP
		#include <beginnormal_vertex>
		#include <morphnormal_vertex>
		#include <skinnormal_vertex>
	#endif
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	vHighPrecisionZW = gl_Position.zw;
}`,L0=`#if DEPTH_PACKING == 3200
	uniform float opacity;
#endif
#include <common>
#include <packing>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
varying vec2 vHighPrecisionZW;
void main() {
	vec4 diffuseColor = vec4( 1.0 );
	#include <clipping_planes_fragment>
	#if DEPTH_PACKING == 3200
		diffuseColor.a = opacity;
	#endif
	#include <map_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <logdepthbuf_fragment>
	float fragCoordZ = 0.5 * vHighPrecisionZW[0] / vHighPrecisionZW[1] + 0.5;
	#if DEPTH_PACKING == 3200
		gl_FragColor = vec4( vec3( 1.0 - fragCoordZ ), opacity );
	#elif DEPTH_PACKING == 3201
		gl_FragColor = packDepthToRGBA( fragCoordZ );
	#elif DEPTH_PACKING == 3202
		gl_FragColor = vec4( packDepthToRGB( fragCoordZ ), 1.0 );
	#elif DEPTH_PACKING == 3203
		gl_FragColor = vec4( packDepthToRG( fragCoordZ ), 0.0, 1.0 );
	#endif
}`,D0=`#define DISTANCE
varying vec3 vWorldPosition;
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <batching_vertex>
	#include <skinbase_vertex>
	#include <morphinstance_vertex>
	#ifdef USE_DISPLACEMENTMAP
		#include <beginnormal_vertex>
		#include <morphnormal_vertex>
		#include <skinnormal_vertex>
	#endif
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <worldpos_vertex>
	#include <clipping_planes_vertex>
	vWorldPosition = worldPosition.xyz;
}`,N0=`#define DISTANCE
uniform vec3 referencePosition;
uniform float nearDistance;
uniform float farDistance;
varying vec3 vWorldPosition;
#include <common>
#include <packing>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <clipping_planes_pars_fragment>
void main () {
	vec4 diffuseColor = vec4( 1.0 );
	#include <clipping_planes_fragment>
	#include <map_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	float dist = length( vWorldPosition - referencePosition );
	dist = ( dist - nearDistance ) / ( farDistance - nearDistance );
	dist = saturate( dist );
	gl_FragColor = packDepthToRGBA( dist );
}`,U0=`varying vec3 vWorldDirection;
#include <common>
void main() {
	vWorldDirection = transformDirection( position, modelMatrix );
	#include <begin_vertex>
	#include <project_vertex>
}`,F0=`uniform sampler2D tEquirect;
varying vec3 vWorldDirection;
#include <common>
void main() {
	vec3 direction = normalize( vWorldDirection );
	vec2 sampleUV = equirectUv( direction );
	gl_FragColor = texture2D( tEquirect, sampleUV );
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
}`,O0=`uniform float scale;
attribute float lineDistance;
varying float vLineDistance;
#include <common>
#include <uv_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <morphtarget_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	vLineDistance = scale * lineDistance;
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	#include <fog_vertex>
}`,k0=`uniform vec3 diffuse;
uniform float opacity;
uniform float dashSize;
uniform float totalSize;
varying float vLineDistance;
#include <common>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <fog_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	if ( mod( vLineDistance, totalSize ) > dashSize ) {
		discard;
	}
	vec3 outgoingLight = vec3( 0.0 );
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	outgoingLight = diffuseColor.rgb;
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
}`,B0=`#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <envmap_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#if defined ( USE_ENVMAP ) || defined ( USE_SKINNING )
		#include <beginnormal_vertex>
		#include <morphnormal_vertex>
		#include <skinbase_vertex>
		#include <skinnormal_vertex>
		#include <defaultnormal_vertex>
	#endif
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	#include <worldpos_vertex>
	#include <envmap_vertex>
	#include <fog_vertex>
}`,z0=`uniform vec3 diffuse;
uniform float opacity;
#ifndef FLAT_SHADED
	varying vec3 vNormal;
#endif
#include <common>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <aomap_pars_fragment>
#include <lightmap_pars_fragment>
#include <envmap_common_pars_fragment>
#include <envmap_pars_fragment>
#include <fog_pars_fragment>
#include <specularmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <specularmap_fragment>
	ReflectedLight reflectedLight = ReflectedLight( vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ) );
	#ifdef USE_LIGHTMAP
		vec4 lightMapTexel = texture2D( lightMap, vLightMapUv );
		reflectedLight.indirectDiffuse += lightMapTexel.rgb * lightMapIntensity * RECIPROCAL_PI;
	#else
		reflectedLight.indirectDiffuse += vec3( 1.0 );
	#endif
	#include <aomap_fragment>
	reflectedLight.indirectDiffuse *= diffuseColor.rgb;
	vec3 outgoingLight = reflectedLight.indirectDiffuse;
	#include <envmap_fragment>
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,H0=`#define LAMBERT
varying vec3 vViewPosition;
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <envmap_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <shadowmap_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	vViewPosition = - mvPosition.xyz;
	#include <worldpos_vertex>
	#include <envmap_vertex>
	#include <shadowmap_vertex>
	#include <fog_vertex>
}`,V0=`#define LAMBERT
uniform vec3 diffuse;
uniform vec3 emissive;
uniform float opacity;
#include <common>
#include <packing>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <aomap_pars_fragment>
#include <lightmap_pars_fragment>
#include <emissivemap_pars_fragment>
#include <envmap_common_pars_fragment>
#include <envmap_pars_fragment>
#include <fog_pars_fragment>
#include <bsdfs>
#include <lights_pars_begin>
#include <normal_pars_fragment>
#include <lights_lambert_pars_fragment>
#include <shadowmap_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <specularmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	ReflectedLight reflectedLight = ReflectedLight( vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ) );
	vec3 totalEmissiveRadiance = emissive;
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <specularmap_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	#include <emissivemap_fragment>
	#include <lights_lambert_fragment>
	#include <lights_fragment_begin>
	#include <lights_fragment_maps>
	#include <lights_fragment_end>
	#include <aomap_fragment>
	vec3 outgoingLight = reflectedLight.directDiffuse + reflectedLight.indirectDiffuse + totalEmissiveRadiance;
	#include <envmap_fragment>
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,G0=`#define MATCAP
varying vec3 vViewPosition;
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <color_pars_vertex>
#include <displacementmap_pars_vertex>
#include <fog_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	#include <fog_vertex>
	vViewPosition = - mvPosition.xyz;
}`,W0=`#define MATCAP
uniform vec3 diffuse;
uniform float opacity;
uniform sampler2D matcap;
varying vec3 vViewPosition;
#include <common>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <fog_pars_fragment>
#include <normal_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	vec3 viewDir = normalize( vViewPosition );
	vec3 x = normalize( vec3( viewDir.z, 0.0, - viewDir.x ) );
	vec3 y = cross( viewDir, x );
	vec2 uv = vec2( dot( x, normal ), dot( y, normal ) ) * 0.495 + 0.5;
	#ifdef USE_MATCAP
		vec4 matcapColor = texture2D( matcap, uv );
	#else
		vec4 matcapColor = vec4( vec3( mix( 0.2, 0.8, uv.y ) ), 1.0 );
	#endif
	vec3 outgoingLight = diffuseColor.rgb * matcapColor.rgb;
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,X0=`#define NORMAL
#if defined( FLAT_SHADED ) || defined( USE_BUMPMAP ) || defined( USE_NORMALMAP_TANGENTSPACE )
	varying vec3 vViewPosition;
#endif
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphinstance_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
#if defined( FLAT_SHADED ) || defined( USE_BUMPMAP ) || defined( USE_NORMALMAP_TANGENTSPACE )
	vViewPosition = - mvPosition.xyz;
#endif
}`,$0=`#define NORMAL
uniform float opacity;
#if defined( FLAT_SHADED ) || defined( USE_BUMPMAP ) || defined( USE_NORMALMAP_TANGENTSPACE )
	varying vec3 vViewPosition;
#endif
#include <packing>
#include <uv_pars_fragment>
#include <normal_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( 0.0, 0.0, 0.0, opacity );
	#include <clipping_planes_fragment>
	#include <logdepthbuf_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	gl_FragColor = vec4( packNormalToRGB( normal ), diffuseColor.a );
	#ifdef OPAQUE
		gl_FragColor.a = 1.0;
	#endif
}`,q0=`#define PHONG
varying vec3 vViewPosition;
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <envmap_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <shadowmap_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphinstance_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	vViewPosition = - mvPosition.xyz;
	#include <worldpos_vertex>
	#include <envmap_vertex>
	#include <shadowmap_vertex>
	#include <fog_vertex>
}`,Y0=`#define PHONG
uniform vec3 diffuse;
uniform vec3 emissive;
uniform vec3 specular;
uniform float shininess;
uniform float opacity;
#include <common>
#include <packing>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <aomap_pars_fragment>
#include <lightmap_pars_fragment>
#include <emissivemap_pars_fragment>
#include <envmap_common_pars_fragment>
#include <envmap_pars_fragment>
#include <fog_pars_fragment>
#include <bsdfs>
#include <lights_pars_begin>
#include <normal_pars_fragment>
#include <lights_phong_pars_fragment>
#include <shadowmap_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <specularmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	ReflectedLight reflectedLight = ReflectedLight( vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ) );
	vec3 totalEmissiveRadiance = emissive;
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <specularmap_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	#include <emissivemap_fragment>
	#include <lights_phong_fragment>
	#include <lights_fragment_begin>
	#include <lights_fragment_maps>
	#include <lights_fragment_end>
	#include <aomap_fragment>
	vec3 outgoingLight = reflectedLight.directDiffuse + reflectedLight.indirectDiffuse + reflectedLight.directSpecular + reflectedLight.indirectSpecular + totalEmissiveRadiance;
	#include <envmap_fragment>
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,Z0=`#define STANDARD
varying vec3 vViewPosition;
#ifdef USE_TRANSMISSION
	varying vec3 vWorldPosition;
#endif
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <shadowmap_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	vViewPosition = - mvPosition.xyz;
	#include <worldpos_vertex>
	#include <shadowmap_vertex>
	#include <fog_vertex>
#ifdef USE_TRANSMISSION
	vWorldPosition = worldPosition.xyz;
#endif
}`,K0=`#define STANDARD
#ifdef PHYSICAL
	#define IOR
	#define USE_SPECULAR
#endif
uniform vec3 diffuse;
uniform vec3 emissive;
uniform float roughness;
uniform float metalness;
uniform float opacity;
#ifdef IOR
	uniform float ior;
#endif
#ifdef USE_SPECULAR
	uniform float specularIntensity;
	uniform vec3 specularColor;
	#ifdef USE_SPECULAR_COLORMAP
		uniform sampler2D specularColorMap;
	#endif
	#ifdef USE_SPECULAR_INTENSITYMAP
		uniform sampler2D specularIntensityMap;
	#endif
#endif
#ifdef USE_CLEARCOAT
	uniform float clearcoat;
	uniform float clearcoatRoughness;
#endif
#ifdef USE_DISPERSION
	uniform float dispersion;
#endif
#ifdef USE_IRIDESCENCE
	uniform float iridescence;
	uniform float iridescenceIOR;
	uniform float iridescenceThicknessMinimum;
	uniform float iridescenceThicknessMaximum;
#endif
#ifdef USE_SHEEN
	uniform vec3 sheenColor;
	uniform float sheenRoughness;
	#ifdef USE_SHEEN_COLORMAP
		uniform sampler2D sheenColorMap;
	#endif
	#ifdef USE_SHEEN_ROUGHNESSMAP
		uniform sampler2D sheenRoughnessMap;
	#endif
#endif
#ifdef USE_ANISOTROPY
	uniform vec2 anisotropyVector;
	#ifdef USE_ANISOTROPYMAP
		uniform sampler2D anisotropyMap;
	#endif
#endif
varying vec3 vViewPosition;
#include <common>
#include <packing>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <aomap_pars_fragment>
#include <lightmap_pars_fragment>
#include <emissivemap_pars_fragment>
#include <iridescence_fragment>
#include <cube_uv_reflection_fragment>
#include <envmap_common_pars_fragment>
#include <envmap_physical_pars_fragment>
#include <fog_pars_fragment>
#include <lights_pars_begin>
#include <normal_pars_fragment>
#include <lights_physical_pars_fragment>
#include <transmission_pars_fragment>
#include <shadowmap_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <clearcoat_pars_fragment>
#include <iridescence_pars_fragment>
#include <roughnessmap_pars_fragment>
#include <metalnessmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	ReflectedLight reflectedLight = ReflectedLight( vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ) );
	vec3 totalEmissiveRadiance = emissive;
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <roughnessmap_fragment>
	#include <metalnessmap_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	#include <clearcoat_normal_fragment_begin>
	#include <clearcoat_normal_fragment_maps>
	#include <emissivemap_fragment>
	#include <lights_physical_fragment>
	#include <lights_fragment_begin>
	#include <lights_fragment_maps>
	#include <lights_fragment_end>
	#include <aomap_fragment>
	vec3 totalDiffuse = reflectedLight.directDiffuse + reflectedLight.indirectDiffuse;
	vec3 totalSpecular = reflectedLight.directSpecular + reflectedLight.indirectSpecular;
	#include <transmission_fragment>
	vec3 outgoingLight = totalDiffuse + totalSpecular + totalEmissiveRadiance;
	#ifdef USE_SHEEN
		float sheenEnergyComp = 1.0 - 0.157 * max3( material.sheenColor );
		outgoingLight = outgoingLight * sheenEnergyComp + sheenSpecularDirect + sheenSpecularIndirect;
	#endif
	#ifdef USE_CLEARCOAT
		float dotNVcc = saturate( dot( geometryClearcoatNormal, geometryViewDir ) );
		vec3 Fcc = F_Schlick( material.clearcoatF0, material.clearcoatF90, dotNVcc );
		outgoingLight = outgoingLight * ( 1.0 - material.clearcoat * Fcc ) + ( clearcoatSpecularDirect + clearcoatSpecularIndirect ) * material.clearcoat;
	#endif
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,J0=`#define TOON
varying vec3 vViewPosition;
#include <common>
#include <batching_pars_vertex>
#include <uv_pars_vertex>
#include <displacementmap_pars_vertex>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <normal_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <shadowmap_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <normal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <displacementmap_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	vViewPosition = - mvPosition.xyz;
	#include <worldpos_vertex>
	#include <shadowmap_vertex>
	#include <fog_vertex>
}`,j0=`#define TOON
uniform vec3 diffuse;
uniform vec3 emissive;
uniform float opacity;
#include <common>
#include <packing>
#include <dithering_pars_fragment>
#include <color_pars_fragment>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <aomap_pars_fragment>
#include <lightmap_pars_fragment>
#include <emissivemap_pars_fragment>
#include <gradientmap_pars_fragment>
#include <fog_pars_fragment>
#include <bsdfs>
#include <lights_pars_begin>
#include <normal_pars_fragment>
#include <lights_toon_pars_fragment>
#include <shadowmap_pars_fragment>
#include <bumpmap_pars_fragment>
#include <normalmap_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	ReflectedLight reflectedLight = ReflectedLight( vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ), vec3( 0.0 ) );
	vec3 totalEmissiveRadiance = emissive;
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <color_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	#include <normal_fragment_begin>
	#include <normal_fragment_maps>
	#include <emissivemap_fragment>
	#include <lights_toon_fragment>
	#include <lights_fragment_begin>
	#include <lights_fragment_maps>
	#include <lights_fragment_end>
	#include <aomap_fragment>
	vec3 outgoingLight = reflectedLight.directDiffuse + reflectedLight.indirectDiffuse + totalEmissiveRadiance;
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
	#include <dithering_fragment>
}`,Q0=`uniform float size;
uniform float scale;
#include <common>
#include <color_pars_vertex>
#include <fog_pars_vertex>
#include <morphtarget_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
#ifdef USE_POINTS_UV
	varying vec2 vUv;
	uniform mat3 uvTransform;
#endif
void main() {
	#ifdef USE_POINTS_UV
		vUv = ( uvTransform * vec3( uv, 1 ) ).xy;
	#endif
	#include <color_vertex>
	#include <morphinstance_vertex>
	#include <morphcolor_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <project_vertex>
	gl_PointSize = size;
	#ifdef USE_SIZEATTENUATION
		bool isPerspective = isPerspectiveMatrix( projectionMatrix );
		if ( isPerspective ) gl_PointSize *= ( scale / - mvPosition.z );
	#endif
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	#include <worldpos_vertex>
	#include <fog_vertex>
}`,ev=`uniform vec3 diffuse;
uniform float opacity;
#include <common>
#include <color_pars_fragment>
#include <map_particle_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <fog_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	vec3 outgoingLight = vec3( 0.0 );
	#include <logdepthbuf_fragment>
	#include <map_particle_fragment>
	#include <color_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	outgoingLight = diffuseColor.rgb;
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
	#include <premultiplied_alpha_fragment>
}`,tv=`#include <common>
#include <batching_pars_vertex>
#include <fog_pars_vertex>
#include <morphtarget_pars_vertex>
#include <skinning_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <shadowmap_pars_vertex>
void main() {
	#include <batching_vertex>
	#include <beginnormal_vertex>
	#include <morphinstance_vertex>
	#include <morphnormal_vertex>
	#include <skinbase_vertex>
	#include <skinnormal_vertex>
	#include <defaultnormal_vertex>
	#include <begin_vertex>
	#include <morphtarget_vertex>
	#include <skinning_vertex>
	#include <project_vertex>
	#include <logdepthbuf_vertex>
	#include <worldpos_vertex>
	#include <shadowmap_vertex>
	#include <fog_vertex>
}`,nv=`uniform vec3 color;
uniform float opacity;
#include <common>
#include <packing>
#include <fog_pars_fragment>
#include <bsdfs>
#include <lights_pars_begin>
#include <logdepthbuf_pars_fragment>
#include <shadowmap_pars_fragment>
#include <shadowmask_pars_fragment>
void main() {
	#include <logdepthbuf_fragment>
	gl_FragColor = vec4( color, opacity * ( 1.0 - getShadowMask() ) );
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
}`,iv=`uniform float rotation;
uniform vec2 center;
#include <common>
#include <uv_pars_vertex>
#include <fog_pars_vertex>
#include <logdepthbuf_pars_vertex>
#include <clipping_planes_pars_vertex>
void main() {
	#include <uv_vertex>
	vec4 mvPosition = modelViewMatrix[ 3 ];
	vec2 scale = vec2( length( modelMatrix[ 0 ].xyz ), length( modelMatrix[ 1 ].xyz ) );
	#ifndef USE_SIZEATTENUATION
		bool isPerspective = isPerspectiveMatrix( projectionMatrix );
		if ( isPerspective ) scale *= - mvPosition.z;
	#endif
	vec2 alignedPosition = ( position.xy - ( center - vec2( 0.5 ) ) ) * scale;
	vec2 rotatedPosition;
	rotatedPosition.x = cos( rotation ) * alignedPosition.x - sin( rotation ) * alignedPosition.y;
	rotatedPosition.y = sin( rotation ) * alignedPosition.x + cos( rotation ) * alignedPosition.y;
	mvPosition.xy += rotatedPosition;
	gl_Position = projectionMatrix * mvPosition;
	#include <logdepthbuf_vertex>
	#include <clipping_planes_vertex>
	#include <fog_vertex>
}`,rv=`uniform vec3 diffuse;
uniform float opacity;
#include <common>
#include <uv_pars_fragment>
#include <map_pars_fragment>
#include <alphamap_pars_fragment>
#include <alphatest_pars_fragment>
#include <alphahash_pars_fragment>
#include <fog_pars_fragment>
#include <logdepthbuf_pars_fragment>
#include <clipping_planes_pars_fragment>
void main() {
	vec4 diffuseColor = vec4( diffuse, opacity );
	#include <clipping_planes_fragment>
	vec3 outgoingLight = vec3( 0.0 );
	#include <logdepthbuf_fragment>
	#include <map_fragment>
	#include <alphamap_fragment>
	#include <alphatest_fragment>
	#include <alphahash_fragment>
	outgoingLight = diffuseColor.rgb;
	#include <opaque_fragment>
	#include <tonemapping_fragment>
	#include <colorspace_fragment>
	#include <fog_fragment>
}`,tt={alphahash_fragment:Ay,alphahash_pars_fragment:Ty,alphamap_fragment:Ry,alphamap_pars_fragment:Cy,alphatest_fragment:Py,alphatest_pars_fragment:Iy,aomap_fragment:Ly,aomap_pars_fragment:Dy,batching_pars_vertex:Ny,batching_vertex:Uy,begin_vertex:Fy,beginnormal_vertex:Oy,bsdfs:ky,iridescence_fragment:By,bumpmap_pars_fragment:zy,clipping_planes_fragment:Hy,clipping_planes_pars_fragment:Vy,clipping_planes_pars_vertex:Gy,clipping_planes_vertex:Wy,color_fragment:Xy,color_pars_fragment:$y,color_pars_vertex:qy,color_vertex:Yy,common:Zy,cube_uv_reflection_fragment:Ky,defaultnormal_vertex:Jy,displacementmap_pars_vertex:jy,displacementmap_vertex:Qy,emissivemap_fragment:e_,emissivemap_pars_fragment:t_,colorspace_fragment:n_,colorspace_pars_fragment:i_,envmap_fragment:r_,envmap_common_pars_fragment:s_,envmap_pars_fragment:o_,envmap_pars_vertex:a_,envmap_physical_pars_fragment:y_,envmap_vertex:l_,fog_vertex:c_,fog_pars_vertex:u_,fog_fragment:h_,fog_pars_fragment:d_,gradientmap_pars_fragment:f_,lightmap_pars_fragment:p_,lights_lambert_fragment:m_,lights_lambert_pars_fragment:g_,lights_pars_begin:x_,lights_toon_fragment:__,lights_toon_pars_fragment:v_,lights_phong_fragment:b_,lights_phong_pars_fragment:M_,lights_physical_fragment:S_,lights_physical_pars_fragment:w_,lights_fragment_begin:E_,lights_fragment_maps:A_,lights_fragment_end:T_,logdepthbuf_fragment:R_,logdepthbuf_pars_fragment:C_,logdepthbuf_pars_vertex:P_,logdepthbuf_vertex:I_,map_fragment:L_,map_pars_fragment:D_,map_particle_fragment:N_,map_particle_pars_fragment:U_,metalnessmap_fragment:F_,metalnessmap_pars_fragment:O_,morphinstance_vertex:k_,morphcolor_vertex:B_,morphnormal_vertex:z_,morphtarget_pars_vertex:H_,morphtarget_vertex:V_,normal_fragment_begin:G_,normal_fragment_maps:W_,normal_pars_fragment:X_,normal_pars_vertex:$_,normal_vertex:q_,normalmap_pars_fragment:Y_,clearcoat_normal_fragment_begin:Z_,clearcoat_normal_fragment_maps:K_,clearcoat_pars_fragment:J_,iridescence_pars_fragment:j_,opaque_fragment:Q_,packing:e0,premultiplied_alpha_fragment:t0,project_vertex:n0,dithering_fragment:i0,dithering_pars_fragment:r0,roughnessmap_fragment:s0,roughnessmap_pars_fragment:o0,shadowmap_pars_fragment:a0,shadowmap_pars_vertex:l0,shadowmap_vertex:c0,shadowmask_pars_fragment:u0,skinbase_vertex:h0,skinning_pars_vertex:d0,skinning_vertex:f0,skinnormal_vertex:p0,specularmap_fragment:m0,specularmap_pars_fragment:g0,tonemapping_fragment:x0,tonemapping_pars_fragment:y0,transmission_fragment:_0,transmission_pars_fragment:v0,uv_pars_fragment:b0,uv_pars_vertex:M0,uv_vertex:S0,worldpos_vertex:w0,background_vert:E0,background_frag:A0,backgroundCube_vert:T0,backgroundCube_frag:R0,cube_vert:C0,cube_frag:P0,depth_vert:I0,depth_frag:L0,distanceRGBA_vert:D0,distanceRGBA_frag:N0,equirect_vert:U0,equirect_frag:F0,linedashed_vert:O0,linedashed_frag:k0,meshbasic_vert:B0,meshbasic_frag:z0,meshlambert_vert:H0,meshlambert_frag:V0,meshmatcap_vert:G0,meshmatcap_frag:W0,meshnormal_vert:X0,meshnormal_frag:$0,meshphong_vert:q0,meshphong_frag:Y0,meshphysical_vert:Z0,meshphysical_frag:K0,meshtoon_vert:J0,meshtoon_frag:j0,points_vert:Q0,points_frag:ev,shadow_vert:tv,shadow_frag:nv,sprite_vert:iv,sprite_frag:rv},be={common:{diffuse:{value:new Qe(16777215)},opacity:{value:1},map:{value:null},mapTransform:{value:new et},alphaMap:{value:null},alphaMapTransform:{value:new et},alphaTest:{value:0}},specularmap:{specularMap:{value:null},specularMapTransform:{value:new et}},envmap:{envMap:{value:null},envMapRotation:{value:new et},flipEnvMap:{value:-1},reflectivity:{value:1},ior:{value:1.5},refractionRatio:{value:.98}},aomap:{aoMap:{value:null},aoMapIntensity:{value:1},aoMapTransform:{value:new et}},lightmap:{lightMap:{value:null},lightMapIntensity:{value:1},lightMapTransform:{value:new et}},bumpmap:{bumpMap:{value:null},bumpMapTransform:{value:new et},bumpScale:{value:1}},normalmap:{normalMap:{value:null},normalMapTransform:{value:new et},normalScale:{value:new Se(1,1)}},displacementmap:{displacementMap:{value:null},displacementMapTransform:{value:new et},displacementScale:{value:1},displacementBias:{value:0}},emissivemap:{emissiveMap:{value:null},emissiveMapTransform:{value:new et}},metalnessmap:{metalnessMap:{value:null},metalnessMapTransform:{value:new et}},roughnessmap:{roughnessMap:{value:null},roughnessMapTransform:{value:new et}},gradientmap:{gradientMap:{value:null}},fog:{fogDensity:{value:25e-5},fogNear:{value:1},fogFar:{value:2e3},fogColor:{value:new Qe(16777215)}},lights:{ambientLightColor:{value:[]},lightProbe:{value:[]},directionalLights:{value:[],properties:{direction:{},color:{}}},directionalLightShadows:{value:[],properties:{shadowIntensity:1,shadowBias:{},shadowNormalBias:{},shadowRadius:{},shadowMapSize:{}}},directionalShadowMap:{value:[]},directionalShadowMatrix:{value:[]},spotLights:{value:[],properties:{color:{},position:{},direction:{},distance:{},coneCos:{},penumbraCos:{},decay:{}}},spotLightShadows:{value:[],properties:{shadowIntensity:1,shadowBias:{},shadowNormalBias:{},shadowRadius:{},shadowMapSize:{}}},spotLightMap:{value:[]},spotShadowMap:{value:[]},spotLightMatrix:{value:[]},pointLights:{value:[],properties:{color:{},position:{},decay:{},distance:{}}},pointLightShadows:{value:[],properties:{shadowIntensity:1,shadowBias:{},shadowNormalBias:{},shadowRadius:{},shadowMapSize:{},shadowCameraNear:{},shadowCameraFar:{}}},pointShadowMap:{value:[]},pointShadowMatrix:{value:[]},hemisphereLights:{value:[],properties:{direction:{},skyColor:{},groundColor:{}}},rectAreaLights:{value:[],properties:{color:{},position:{},width:{},height:{}}},ltc_1:{value:null},ltc_2:{value:null}},points:{diffuse:{value:new Qe(16777215)},opacity:{value:1},size:{value:1},scale:{value:1},map:{value:null},alphaMap:{value:null},alphaMapTransform:{value:new et},alphaTest:{value:0},uvTransform:{value:new et}},sprite:{diffuse:{value:new Qe(16777215)},opacity:{value:1},center:{value:new Se(.5,.5)},rotation:{value:0},map:{value:null},mapTransform:{value:new et},alphaMap:{value:null},alphaMapTransform:{value:new et},alphaTest:{value:0}}},Kt={basic:{uniforms:Zt([be.common,be.specularmap,be.envmap,be.aomap,be.lightmap,be.fog]),vertexShader:tt.meshbasic_vert,fragmentShader:tt.meshbasic_frag},lambert:{uniforms:Zt([be.common,be.specularmap,be.envmap,be.aomap,be.lightmap,be.emissivemap,be.bumpmap,be.normalmap,be.displacementmap,be.fog,be.lights,{emissive:{value:new Qe(0)}}]),vertexShader:tt.meshlambert_vert,fragmentShader:tt.meshlambert_frag},phong:{uniforms:Zt([be.common,be.specularmap,be.envmap,be.aomap,be.lightmap,be.emissivemap,be.bumpmap,be.normalmap,be.displacementmap,be.fog,be.lights,{emissive:{value:new Qe(0)},specular:{value:new Qe(1118481)},shininess:{value:30}}]),vertexShader:tt.meshphong_vert,fragmentShader:tt.meshphong_frag},standard:{uniforms:Zt([be.common,be.envmap,be.aomap,be.lightmap,be.emissivemap,be.bumpmap,be.normalmap,be.displacementmap,be.roughnessmap,be.metalnessmap,be.fog,be.lights,{emissive:{value:new Qe(0)},roughness:{value:1},metalness:{value:0},envMapIntensity:{value:1}}]),vertexShader:tt.meshphysical_vert,fragmentShader:tt.meshphysical_frag},toon:{uniforms:Zt([be.common,be.aomap,be.lightmap,be.emissivemap,be.bumpmap,be.normalmap,be.displacementmap,be.gradientmap,be.fog,be.lights,{emissive:{value:new Qe(0)}}]),vertexShader:tt.meshtoon_vert,fragmentShader:tt.meshtoon_frag},matcap:{uniforms:Zt([be.common,be.bumpmap,be.normalmap,be.displacementmap,be.fog,{matcap:{value:null}}]),vertexShader:tt.meshmatcap_vert,fragmentShader:tt.meshmatcap_frag},points:{uniforms:Zt([be.points,be.fog]),vertexShader:tt.points_vert,fragmentShader:tt.points_frag},dashed:{uniforms:Zt([be.common,be.fog,{scale:{value:1},dashSize:{value:1},totalSize:{value:2}}]),vertexShader:tt.linedashed_vert,fragmentShader:tt.linedashed_frag},depth:{uniforms:Zt([be.common,be.displacementmap]),vertexShader:tt.depth_vert,fragmentShader:tt.depth_frag},normal:{uniforms:Zt([be.common,be.bumpmap,be.normalmap,be.displacementmap,{opacity:{value:1}}]),vertexShader:tt.meshnormal_vert,fragmentShader:tt.meshnormal_frag},sprite:{uniforms:Zt([be.sprite,be.fog]),vertexShader:tt.sprite_vert,fragmentShader:tt.sprite_frag},background:{uniforms:{uvTransform:{value:new et},t2D:{value:null},backgroundIntensity:{value:1}},vertexShader:tt.background_vert,fragmentShader:tt.background_frag},backgroundCube:{uniforms:{envMap:{value:null},flipEnvMap:{value:-1},backgroundBlurriness:{value:0},backgroundIntensity:{value:1},backgroundRotation:{value:new et}},vertexShader:tt.backgroundCube_vert,fragmentShader:tt.backgroundCube_frag},cube:{uniforms:{tCube:{value:null},tFlip:{value:-1},opacity:{value:1}},vertexShader:tt.cube_vert,fragmentShader:tt.cube_frag},equirect:{uniforms:{tEquirect:{value:null}},vertexShader:tt.equirect_vert,fragmentShader:tt.equirect_frag},distanceRGBA:{uniforms:Zt([be.common,be.displacementmap,{referencePosition:{value:new F},nearDistance:{value:1},farDistance:{value:1e3}}]),vertexShader:tt.distanceRGBA_vert,fragmentShader:tt.distanceRGBA_frag},shadow:{uniforms:Zt([be.lights,be.fog,{color:{value:new Qe(0)},opacity:{value:1}}]),vertexShader:tt.shadow_vert,fragmentShader:tt.shadow_frag}};Kt.physical={uniforms:Zt([Kt.standard.uniforms,{clearcoat:{value:0},clearcoatMap:{value:null},clearcoatMapTransform:{value:new et},clearcoatNormalMap:{value:null},clearcoatNormalMapTransform:{value:new et},clearcoatNormalScale:{value:new Se(1,1)},clearcoatRoughness:{value:0},clearcoatRoughnessMap:{value:null},clearcoatRoughnessMapTransform:{value:new et},dispersion:{value:0},iridescence:{value:0},iridescenceMap:{value:null},iridescenceMapTransform:{value:new et},iridescenceIOR:{value:1.3},iridescenceThicknessMinimum:{value:100},iridescenceThicknessMaximum:{value:400},iridescenceThicknessMap:{value:null},iridescenceThicknessMapTransform:{value:new et},sheen:{value:0},sheenColor:{value:new Qe(0)},sheenColorMap:{value:null},sheenColorMapTransform:{value:new et},sheenRoughness:{value:1},sheenRoughnessMap:{value:null},sheenRoughnessMapTransform:{value:new et},transmission:{value:0},transmissionMap:{value:null},transmissionMapTransform:{value:new et},transmissionSamplerSize:{value:new Se},transmissionSamplerMap:{value:null},thickness:{value:0},thicknessMap:{value:null},thicknessMapTransform:{value:new et},attenuationDistance:{value:0},attenuationColor:{value:new Qe(0)},specularColor:{value:new Qe(1,1,1)},specularColorMap:{value:null},specularColorMapTransform:{value:new et},specularIntensity:{value:1},specularIntensityMap:{value:null},specularIntensityMapTransform:{value:new et},anisotropyVector:{value:new Se},anisotropyMap:{value:null},anisotropyMapTransform:{value:new et}}]),vertexShader:tt.meshphysical_vert,fragmentShader:tt.meshphysical_frag};var Lo={r:0,b:0,g:0},Yi=new Hn,sv=new at;function ov(n,e,t,i,r,s,o){let a=new Qe(0),l=s===!0?0:1,c,u,h=null,d=0,f=null;function g(C){let S=C.isScene===!0?C.background:null;return S&&S.isTexture&&(S=(C.backgroundBlurriness>0?t:e).get(S)),S}function x(C){let S=!1,y=g(C);y===null?p(a,l):y&&y.isColor&&(p(y,1),S=!0);let T=n.xr.getEnvironmentBlendMode();T==="additive"?i.buffers.color.setClear(0,0,0,1,o):T==="alpha-blend"&&i.buffers.color.setClear(0,0,0,0,o),(n.autoClear||S)&&(i.buffers.depth.setTest(!0),i.buffers.depth.setMask(!0),i.buffers.color.setMask(!0),n.clear(n.autoClearColor,n.autoClearDepth,n.autoClearStencil))}function m(C,S){let y=g(S);y&&(y.isCubeTexture||y.mapping===Ra)?(u===void 0&&(u=new Ot(new Ri(1,1,1),new _n({name:"BackgroundCubeMaterial",uniforms:Jr(Kt.backgroundCube.uniforms),vertexShader:Kt.backgroundCube.vertexShader,fragmentShader:Kt.backgroundCube.fragmentShader,side:sn,depthTest:!1,depthWrite:!1,fog:!1})),u.geometry.deleteAttribute("normal"),u.geometry.deleteAttribute("uv"),u.onBeforeRender=function(T,A,E){this.matrixWorld.copyPosition(E.matrixWorld)},Object.defineProperty(u.material,"envMap",{get:function(){return this.uniforms.envMap.value}}),r.update(u)),Yi.copy(S.backgroundRotation),Yi.x*=-1,Yi.y*=-1,Yi.z*=-1,y.isCubeTexture&&y.isRenderTargetTexture===!1&&(Yi.y*=-1,Yi.z*=-1),u.material.uniforms.envMap.value=y,u.material.uniforms.flipEnvMap.value=y.isCubeTexture&&y.isRenderTargetTexture===!1?-1:1,u.material.uniforms.backgroundBlurriness.value=S.backgroundBlurriness,u.material.uniforms.backgroundIntensity.value=S.backgroundIntensity,u.material.uniforms.backgroundRotation.value.setFromMatrix4(sv.makeRotationFromEuler(Yi)),u.material.toneMapped=ct.getTransfer(y.colorSpace)!==xt,(h!==y||d!==y.version||f!==n.toneMapping)&&(u.material.needsUpdate=!0,h=y,d=y.version,f=n.toneMapping),u.layers.enableAll(),C.unshift(u,u.geometry,u.material,0,0,null)):y&&y.isTexture&&(c===void 0&&(c=new Ot(new ia(2,2),new _n({name:"BackgroundMaterial",uniforms:Jr(Kt.background.uniforms),vertexShader:Kt.background.vertexShader,fragmentShader:Kt.background.fragmentShader,side:Ei,depthTest:!1,depthWrite:!1,fog:!1})),c.geometry.deleteAttribute("normal"),Object.defineProperty(c.material,"map",{get:function(){return this.uniforms.t2D.value}}),r.update(c)),c.material.uniforms.t2D.value=y,c.material.uniforms.backgroundIntensity.value=S.backgroundIntensity,c.material.toneMapped=ct.getTransfer(y.colorSpace)!==xt,y.matrixAutoUpdate===!0&&y.updateMatrix(),c.material.uniforms.uvTransform.value.copy(y.matrix),(h!==y||d!==y.version||f!==n.toneMapping)&&(c.material.needsUpdate=!0,h=y,d=y.version,f=n.toneMapping),c.layers.enableAll(),C.unshift(c,c.geometry,c.material,0,0,null))}function p(C,S){C.getRGB(Lo,yp(n)),i.buffers.color.setClear(Lo.r,Lo.g,Lo.b,S,o)}return{getClearColor:function(){return a},setClearColor:function(C,S=1){a.set(C),l=S,p(a,l)},getClearAlpha:function(){return l},setClearAlpha:function(C){l=C,p(a,l)},render:x,addToRenderList:m}}function av(n,e){let t=n.getParameter(n.MAX_VERTEX_ATTRIBS),i={},r=d(null),s=r,o=!1;function a(_,P,B,H,W){let J=!1,q=h(H,B,P);s!==q&&(s=q,c(s.object)),J=f(_,H,B,W),J&&g(_,H,B,W),W!==null&&e.update(W,n.ELEMENT_ARRAY_BUFFER),(J||o)&&(o=!1,y(_,P,B,H),W!==null&&n.bindBuffer(n.ELEMENT_ARRAY_BUFFER,e.get(W).buffer))}function l(){return n.createVertexArray()}function c(_){return n.bindVertexArray(_)}function u(_){return n.deleteVertexArray(_)}function h(_,P,B){let H=B.wireframe===!0,W=i[_.id];W===void 0&&(W={},i[_.id]=W);let J=W[P.id];J===void 0&&(J={},W[P.id]=J);let q=J[H];return q===void 0&&(q=d(l()),J[H]=q),q}function d(_){let P=[],B=[],H=[];for(let W=0;W<t;W++)P[W]=0,B[W]=0,H[W]=0;return{geometry:null,program:null,wireframe:!1,newAttributes:P,enabledAttributes:B,attributeDivisors:H,object:_,attributes:{},index:null}}function f(_,P,B,H){let W=s.attributes,J=P.attributes,q=0,ne=B.getAttributes();for(let $ in ne)if(ne[$].location>=0){let we=W[$],Ce=J[$];if(Ce===void 0&&($==="instanceMatrix"&&_.instanceMatrix&&(Ce=_.instanceMatrix),$==="instanceColor"&&_.instanceColor&&(Ce=_.instanceColor)),we===void 0||we.attribute!==Ce||Ce&&we.data!==Ce.data)return!0;q++}return s.attributesNum!==q||s.index!==H}function g(_,P,B,H){let W={},J=P.attributes,q=0,ne=B.getAttributes();for(let $ in ne)if(ne[$].location>=0){let we=J[$];we===void 0&&($==="instanceMatrix"&&_.instanceMatrix&&(we=_.instanceMatrix),$==="instanceColor"&&_.instanceColor&&(we=_.instanceColor));let Ce={};Ce.attribute=we,we&&we.data&&(Ce.data=we.data),W[$]=Ce,q++}s.attributes=W,s.attributesNum=q,s.index=H}function x(){let _=s.newAttributes;for(let P=0,B=_.length;P<B;P++)_[P]=0}function m(_){p(_,0)}function p(_,P){let B=s.newAttributes,H=s.enabledAttributes,W=s.attributeDivisors;B[_]=1,H[_]===0&&(n.enableVertexAttribArray(_),H[_]=1),W[_]!==P&&(n.vertexAttribDivisor(_,P),W[_]=P)}function C(){let _=s.newAttributes,P=s.enabledAttributes;for(let B=0,H=P.length;B<H;B++)P[B]!==_[B]&&(n.disableVertexAttribArray(B),P[B]=0)}function S(_,P,B,H,W,J,q){q===!0?n.vertexAttribIPointer(_,P,B,W,J):n.vertexAttribPointer(_,P,B,H,W,J)}function y(_,P,B,H){x();let W=H.attributes,J=B.getAttributes(),q=P.defaultAttributeValues;for(let ne in J){let $=J[ne];if($.location>=0){let fe=W[ne];if(fe===void 0&&(ne==="instanceMatrix"&&_.instanceMatrix&&(fe=_.instanceMatrix),ne==="instanceColor"&&_.instanceColor&&(fe=_.instanceColor)),fe!==void 0){let we=fe.normalized,Ce=fe.itemSize,Ue=e.get(fe);if(Ue===void 0)continue;let ze=Ue.buffer,j=Ue.type,ie=Ue.bytesPerElement,Me=j===n.INT||j===n.UNSIGNED_INT||fe.gpuType===rh;if(fe.isInterleavedBufferAttribute){let se=fe.data,Pe=se.stride,ke=fe.offset;if(se.isInstancedInterleavedBuffer){for(let He=0;He<$.locationSize;He++)p($.location+He,se.meshPerAttribute);_.isInstancedMesh!==!0&&H._maxInstanceCount===void 0&&(H._maxInstanceCount=se.meshPerAttribute*se.count)}else for(let He=0;He<$.locationSize;He++)m($.location+He);n.bindBuffer(n.ARRAY_BUFFER,ze);for(let He=0;He<$.locationSize;He++)S($.location+He,Ce/$.locationSize,j,we,Pe*ie,(ke+Ce/$.locationSize*He)*ie,Me)}else{if(fe.isInstancedBufferAttribute){for(let se=0;se<$.locationSize;se++)p($.location+se,fe.meshPerAttribute);_.isInstancedMesh!==!0&&H._maxInstanceCount===void 0&&(H._maxInstanceCount=fe.meshPerAttribute*fe.count)}else for(let se=0;se<$.locationSize;se++)m($.location+se);n.bindBuffer(n.ARRAY_BUFFER,ze);for(let se=0;se<$.locationSize;se++)S($.location+se,Ce/$.locationSize,j,we,Ce*ie,Ce/$.locationSize*se*ie,Me)}}else if(q!==void 0){let we=q[ne];if(we!==void 0)switch(we.length){case 2:n.vertexAttrib2fv($.location,we);break;case 3:n.vertexAttrib3fv($.location,we);break;case 4:n.vertexAttrib4fv($.location,we);break;default:n.vertexAttrib1fv($.location,we)}}}}C()}function T(){I();for(let _ in i){let P=i[_];for(let B in P){let H=P[B];for(let W in H)u(H[W].object),delete H[W];delete P[B]}delete i[_]}}function A(_){if(i[_.id]===void 0)return;let P=i[_.id];for(let B in P){let H=P[B];for(let W in H)u(H[W].object),delete H[W];delete P[B]}delete i[_.id]}function E(_){for(let P in i){let B=i[P];if(B[_.id]===void 0)continue;let H=B[_.id];for(let W in H)u(H[W].object),delete H[W];delete B[_.id]}}function I(){w(),o=!0,s!==r&&(s=r,c(s.object))}function w(){r.geometry=null,r.program=null,r.wireframe=!1}return{setup:a,reset:I,resetDefaultState:w,dispose:T,releaseStatesOfGeometry:A,releaseStatesOfProgram:E,initAttributes:x,enableAttribute:m,disableUnusedAttributes:C}}function lv(n,e,t){let i;function r(c){i=c}function s(c,u){n.drawArrays(i,c,u),t.update(u,i,1)}function o(c,u,h){h!==0&&(n.drawArraysInstanced(i,c,u,h),t.update(u,i,h))}function a(c,u,h){if(h===0)return;e.get("WEBGL_multi_draw").multiDrawArraysWEBGL(i,c,0,u,0,h);let f=0;for(let g=0;g<h;g++)f+=u[g];t.update(f,i,1)}function l(c,u,h,d){if(h===0)return;let f=e.get("WEBGL_multi_draw");if(f===null)for(let g=0;g<c.length;g++)o(c[g],u[g],d[g]);else{f.multiDrawArraysInstancedWEBGL(i,c,0,u,0,d,0,h);let g=0;for(let x=0;x<h;x++)g+=u[x]*d[x];t.update(g,i,1)}}this.setMode=r,this.render=s,this.renderInstances=o,this.renderMultiDraw=a,this.renderMultiDrawInstances=l}function cv(n,e,t,i){let r;function s(){if(r!==void 0)return r;if(e.has("EXT_texture_filter_anisotropic")===!0){let E=e.get("EXT_texture_filter_anisotropic");r=n.getParameter(E.MAX_TEXTURE_MAX_ANISOTROPY_EXT)}else r=0;return r}function o(E){return!(E!==Ln&&i.convert(E)!==n.getParameter(n.IMPLEMENTATION_COLOR_READ_FORMAT))}function a(E){let I=E===Xs&&(e.has("EXT_color_buffer_half_float")||e.has("EXT_color_buffer_float"));return!(E!==oi&&i.convert(E)!==n.getParameter(n.IMPLEMENTATION_COLOR_READ_TYPE)&&E!==Bn&&!I)}function l(E){if(E==="highp"){if(n.getShaderPrecisionFormat(n.VERTEX_SHADER,n.HIGH_FLOAT).precision>0&&n.getShaderPrecisionFormat(n.FRAGMENT_SHADER,n.HIGH_FLOAT).precision>0)return"highp";E="mediump"}return E==="mediump"&&n.getShaderPrecisionFormat(n.VERTEX_SHADER,n.MEDIUM_FLOAT).precision>0&&n.getShaderPrecisionFormat(n.FRAGMENT_SHADER,n.MEDIUM_FLOAT).precision>0?"mediump":"lowp"}let c=t.precision!==void 0?t.precision:"highp",u=l(c);u!==c&&(console.warn("THREE.WebGLRenderer:",c,"not supported, using",u,"instead."),c=u);let h=t.logarithmicDepthBuffer===!0,d=t.reverseDepthBuffer===!0&&e.has("EXT_clip_control"),f=n.getParameter(n.MAX_TEXTURE_IMAGE_UNITS),g=n.getParameter(n.MAX_VERTEX_TEXTURE_IMAGE_UNITS),x=n.getParameter(n.MAX_TEXTURE_SIZE),m=n.getParameter(n.MAX_CUBE_MAP_TEXTURE_SIZE),p=n.getParameter(n.MAX_VERTEX_ATTRIBS),C=n.getParameter(n.MAX_VERTEX_UNIFORM_VECTORS),S=n.getParameter(n.MAX_VARYING_VECTORS),y=n.getParameter(n.MAX_FRAGMENT_UNIFORM_VECTORS),T=g>0,A=n.getParameter(n.MAX_SAMPLES);return{isWebGL2:!0,getMaxAnisotropy:s,getMaxPrecision:l,textureFormatReadable:o,textureTypeReadable:a,precision:c,logarithmicDepthBuffer:h,reverseDepthBuffer:d,maxTextures:f,maxVertexTextures:g,maxTextureSize:x,maxCubemapSize:m,maxAttributes:p,maxVertexUniforms:C,maxVaryings:S,maxFragmentUniforms:y,vertexTextures:T,maxSamples:A}}function uv(n){let e=this,t=null,i=0,r=!1,s=!1,o=new ni,a=new et,l={value:null,needsUpdate:!1};this.uniform=l,this.numPlanes=0,this.numIntersection=0,this.init=function(h,d){let f=h.length!==0||d||i!==0||r;return r=d,i=h.length,f},this.beginShadows=function(){s=!0,u(null)},this.endShadows=function(){s=!1},this.setGlobalState=function(h,d){t=u(h,d,0)},this.setState=function(h,d,f){let g=h.clippingPlanes,x=h.clipIntersection,m=h.clipShadows,p=n.get(h);if(!r||g===null||g.length===0||s&&!m)s?u(null):c();else{let C=s?0:i,S=C*4,y=p.clippingState||null;l.value=y,y=u(g,d,S,f);for(let T=0;T!==S;++T)y[T]=t[T];p.clippingState=y,this.numIntersection=x?this.numPlanes:0,this.numPlanes+=C}};function c(){l.value!==t&&(l.value=t,l.needsUpdate=i>0),e.numPlanes=i,e.numIntersection=0}function u(h,d,f,g){let x=h!==null?h.length:0,m=null;if(x!==0){if(m=l.value,g!==!0||m===null){let p=f+x*4,C=d.matrixWorldInverse;a.getNormalMatrix(C),(m===null||m.length<p)&&(m=new Float32Array(p));for(let S=0,y=f;S!==x;++S,y+=4)o.copy(h[S]).applyMatrix4(C,a),o.normal.toArray(m,y),m[y+3]=o.constant}l.value=m,l.needsUpdate=!0}return e.numPlanes=x,e.numIntersection=0,m}}function hv(n){let e=new WeakMap;function t(o,a){return a===kc?o.mapping=qr:a===Bc&&(o.mapping=Yr),o}function i(o){if(o&&o.isTexture){let a=o.mapping;if(a===kc||a===Bc)if(e.has(o)){let l=e.get(o).texture;return t(l,o.mapping)}else{let l=o.image;if(l&&l.height>0){let c=new vu(l.height);return c.fromEquirectangularTexture(n,o),e.set(o,c),o.addEventListener("dispose",r),t(c.texture,o.mapping)}else return null}}return o}function r(o){let a=o.target;a.removeEventListener("dispose",r);let l=e.get(a);l!==void 0&&(e.delete(a),l.dispose())}function s(){e=new WeakMap}return{get:i,dispose:s}}var jr=class extends ta{constructor(e=-1,t=1,i=1,r=-1,s=.1,o=2e3){super(),this.isOrthographicCamera=!0,this.type="OrthographicCamera",this.zoom=1,this.view=null,this.left=e,this.right=t,this.top=i,this.bottom=r,this.near=s,this.far=o,this.updateProjectionMatrix()}copy(e,t){return super.copy(e,t),this.left=e.left,this.right=e.right,this.top=e.top,this.bottom=e.bottom,this.near=e.near,this.far=e.far,this.zoom=e.zoom,this.view=e.view===null?null:Object.assign({},e.view),this}setViewOffset(e,t,i,r,s,o){this.view===null&&(this.view={enabled:!0,fullWidth:1,fullHeight:1,offsetX:0,offsetY:0,width:1,height:1}),this.view.enabled=!0,this.view.fullWidth=e,this.view.fullHeight=t,this.view.offsetX=i,this.view.offsetY=r,this.view.width=s,this.view.height=o,this.updateProjectionMatrix()}clearViewOffset(){this.view!==null&&(this.view.enabled=!1),this.updateProjectionMatrix()}updateProjectionMatrix(){let e=(this.right-this.left)/(2*this.zoom),t=(this.top-this.bottom)/(2*this.zoom),i=(this.right+this.left)/2,r=(this.top+this.bottom)/2,s=i-e,o=i+e,a=r+t,l=r-t;if(this.view!==null&&this.view.enabled){let c=(this.right-this.left)/this.view.fullWidth/this.zoom,u=(this.top-this.bottom)/this.view.fullHeight/this.zoom;s+=c*this.view.offsetX,o=s+c*this.view.width,a-=u*this.view.offsetY,l=a-u*this.view.height}this.projectionMatrix.makeOrthographic(s,o,a,l,this.near,this.far,this.coordinateSystem),this.projectionMatrixInverse.copy(this.projectionMatrix).invert()}toJSON(e){let t=super.toJSON(e);return t.object.zoom=this.zoom,t.object.left=this.left,t.object.right=this.right,t.object.top=this.top,t.object.bottom=this.bottom,t.object.near=this.near,t.object.far=this.far,this.view!==null&&(t.object.view=Object.assign({},this.view)),t}},Br=4,mf=[.125,.215,.35,.446,.526,.582],Qi=20,yc=new jr,gf=new Qe,_c=null,vc=0,bc=0,Mc=!1,Ki=(1+Math.sqrt(5))/2,Or=1/Ki,xf=[new F(-Ki,Or,0),new F(Ki,Or,0),new F(-Or,0,Ki),new F(Or,0,Ki),new F(0,Ki,-Or),new F(0,Ki,Or),new F(-1,1,-1),new F(1,1,-1),new F(-1,1,1),new F(1,1,1)],ra=class{constructor(e){this._renderer=e,this._pingPongRenderTarget=null,this._lodMax=0,this._cubeSize=0,this._lodPlanes=[],this._sizeLods=[],this._sigmas=[],this._blurMaterial=null,this._cubemapMaterial=null,this._equirectMaterial=null,this._compileMaterial(this._blurMaterial)}fromScene(e,t=0,i=.1,r=100){_c=this._renderer.getRenderTarget(),vc=this._renderer.getActiveCubeFace(),bc=this._renderer.getActiveMipmapLevel(),Mc=this._renderer.xr.enabled,this._renderer.xr.enabled=!1,this._setSize(256);let s=this._allocateTargets();return s.depthBuffer=!0,this._sceneToCubeUV(e,i,r,s),t>0&&this._blur(s,0,0,t),this._applyPMREM(s),this._cleanup(s),s}fromEquirectangular(e,t=null){return this._fromTexture(e,t)}fromCubemap(e,t=null){return this._fromTexture(e,t)}compileCubemapShader(){this._cubemapMaterial===null&&(this._cubemapMaterial=vf(),this._compileMaterial(this._cubemapMaterial))}compileEquirectangularShader(){this._equirectMaterial===null&&(this._equirectMaterial=_f(),this._compileMaterial(this._equirectMaterial))}dispose(){this._dispose(),this._cubemapMaterial!==null&&this._cubemapMaterial.dispose(),this._equirectMaterial!==null&&this._equirectMaterial.dispose()}_setSize(e){this._lodMax=Math.floor(Math.log2(e)),this._cubeSize=Math.pow(2,this._lodMax)}_dispose(){this._blurMaterial!==null&&this._blurMaterial.dispose(),this._pingPongRenderTarget!==null&&this._pingPongRenderTarget.dispose();for(let e=0;e<this._lodPlanes.length;e++)this._lodPlanes[e].dispose()}_cleanup(e){this._renderer.setRenderTarget(_c,vc,bc),this._renderer.xr.enabled=Mc,e.scissorTest=!1,Do(e,0,0,e.width,e.height)}_fromTexture(e,t){e.mapping===qr||e.mapping===Yr?this._setSize(e.image.length===0?16:e.image[0].width||e.image[0].image.width):this._setSize(e.image.width/4),_c=this._renderer.getRenderTarget(),vc=this._renderer.getActiveCubeFace(),bc=this._renderer.getActiveMipmapLevel(),Mc=this._renderer.xr.enabled,this._renderer.xr.enabled=!1;let i=t||this._allocateTargets();return this._textureToCubeUV(e,i),this._applyPMREM(i),this._cleanup(i),i}_allocateTargets(){let e=3*Math.max(this._cubeSize,112),t=4*this._cubeSize,i={magFilter:kn,minFilter:kn,generateMipmaps:!1,type:Xs,format:Ln,colorSpace:es,depthBuffer:!1},r=yf(e,t,i);if(this._pingPongRenderTarget===null||this._pingPongRenderTarget.width!==e||this._pingPongRenderTarget.height!==t){this._pingPongRenderTarget!==null&&this._dispose(),this._pingPongRenderTarget=yf(e,t,i);let{_lodMax:s}=this;({sizeLods:this._sizeLods,lodPlanes:this._lodPlanes,sigmas:this._sigmas}=dv(s)),this._blurMaterial=fv(s,e,t)}return r}_compileMaterial(e){let t=new Ot(this._lodPlanes[0],e);this._renderer.compile(t,yc)}_sceneToCubeUV(e,t,i,r){let a=new dn(90,1,t,i),l=[1,-1,1,1,1,1],c=[1,1,1,-1,-1,-1],u=this._renderer,h=u.autoClear,d=u.toneMapping;u.getClearColor(gf),u.toneMapping=wi,u.autoClear=!1;let f=new ir({name:"PMREM.Background",side:sn,depthWrite:!1,depthTest:!1}),g=new Ot(new Ri,f),x=!1,m=e.background;m?m.isColor&&(f.color.copy(m),e.background=null,x=!0):(f.color.copy(gf),x=!0);for(let p=0;p<6;p++){let C=p%3;C===0?(a.up.set(0,l[p],0),a.lookAt(c[p],0,0)):C===1?(a.up.set(0,0,l[p]),a.lookAt(0,c[p],0)):(a.up.set(0,l[p],0),a.lookAt(0,0,c[p]));let S=this._cubeSize;Do(r,C*S,p>2?S:0,S,S),u.setRenderTarget(r),x&&u.render(g,a),u.render(e,a)}g.geometry.dispose(),g.material.dispose(),u.toneMapping=d,u.autoClear=h,e.background=m}_textureToCubeUV(e,t){let i=this._renderer,r=e.mapping===qr||e.mapping===Yr;r?(this._cubemapMaterial===null&&(this._cubemapMaterial=vf()),this._cubemapMaterial.uniforms.flipEnvMap.value=e.isRenderTargetTexture===!1?-1:1):this._equirectMaterial===null&&(this._equirectMaterial=_f());let s=r?this._cubemapMaterial:this._equirectMaterial,o=new Ot(this._lodPlanes[0],s),a=s.uniforms;a.envMap.value=e;let l=this._cubeSize;Do(t,0,0,3*l,2*l),i.setRenderTarget(t),i.render(o,yc)}_applyPMREM(e){let t=this._renderer,i=t.autoClear;t.autoClear=!1;let r=this._lodPlanes.length;for(let s=1;s<r;s++){let o=Math.sqrt(this._sigmas[s]*this._sigmas[s]-this._sigmas[s-1]*this._sigmas[s-1]),a=xf[(r-s-1)%xf.length];this._blur(e,s-1,s,o,a)}t.autoClear=i}_blur(e,t,i,r,s){let o=this._pingPongRenderTarget;this._halfBlur(e,o,t,i,r,"latitudinal",s),this._halfBlur(o,e,i,i,r,"longitudinal",s)}_halfBlur(e,t,i,r,s,o,a){let l=this._renderer,c=this._blurMaterial;o!=="latitudinal"&&o!=="longitudinal"&&console.error("blur direction must be either latitudinal or longitudinal!");let u=3,h=new Ot(this._lodPlanes[r],c),d=c.uniforms,f=this._sizeLods[i]-1,g=isFinite(s)?Math.PI/(2*f):2*Math.PI/(2*Qi-1),x=s/g,m=isFinite(s)?1+Math.floor(u*x):Qi;m>Qi&&console.warn(`sigmaRadians, ${s}, is too large and will clip, as it requested ${m} samples when the maximum is set to ${Qi}`);let p=[],C=0;for(let E=0;E<Qi;++E){let I=E/x,w=Math.exp(-I*I/2);p.push(w),E===0?C+=w:E<m&&(C+=2*w)}for(let E=0;E<p.length;E++)p[E]=p[E]/C;d.envMap.value=e.texture,d.samples.value=m,d.weights.value=p,d.latitudinal.value=o==="latitudinal",a&&(d.poleAxis.value=a);let{_lodMax:S}=this;d.dTheta.value=g,d.mipInt.value=S-i;let y=this._sizeLods[r],T=3*y*(r>S-Br?r-S+Br:0),A=4*(this._cubeSize-y);Do(t,T,A,3*y,2*y),l.setRenderTarget(t),l.render(h,yc)}};function dv(n){let e=[],t=[],i=[],r=n,s=n-Br+1+mf.length;for(let o=0;o<s;o++){let a=Math.pow(2,r);t.push(a);let l=1/a;o>n-Br?l=mf[o-n+Br-1]:o===0&&(l=0),i.push(l);let c=1/(a-2),u=-c,h=1+c,d=[u,u,h,u,h,h,u,u,h,h,u,h],f=6,g=6,x=3,m=2,p=1,C=new Float32Array(x*g*f),S=new Float32Array(m*g*f),y=new Float32Array(p*g*f);for(let A=0;A<f;A++){let E=A%3*2/3-1,I=A>2?0:-1,w=[E,I,0,E+2/3,I,0,E+2/3,I+1,0,E,I,0,E+2/3,I+1,0,E,I+1,0];C.set(w,x*g*A),S.set(d,m*g*A);let _=[A,A,A,A,A,A];y.set(_,p*g*A)}let T=new Jt;T.setAttribute("position",new on(C,x)),T.setAttribute("uv",new on(S,m)),T.setAttribute("faceIndex",new on(y,p)),e.push(T),r>Br&&r--}return{lodPlanes:e,sizeLods:t,sigmas:i}}function yf(n,e,t){let i=new ai(n,e,t);return i.texture.mapping=Ra,i.texture.name="PMREM.cubeUv",i.scissorTest=!0,i}function Do(n,e,t,i,r){n.viewport.set(e,t,i,r),n.scissor.set(e,t,i,r)}function fv(n,e,t){let i=new Float32Array(Qi),r=new F(0,1,0);return new _n({name:"SphericalGaussianBlur",defines:{n:Qi,CUBEUV_TEXEL_WIDTH:1/e,CUBEUV_TEXEL_HEIGHT:1/t,CUBEUV_MAX_MIP:`${n}.0`},uniforms:{envMap:{value:null},samples:{value:1},weights:{value:i},latitudinal:{value:!1},dTheta:{value:0},mipInt:{value:0},poleAxis:{value:r}},vertexShader:dh(),fragmentShader:`

			precision mediump float;
			precision mediump int;

			varying vec3 vOutputDirection;

			uniform sampler2D envMap;
			uniform int samples;
			uniform float weights[ n ];
			uniform bool latitudinal;
			uniform float dTheta;
			uniform float mipInt;
			uniform vec3 poleAxis;

			#define ENVMAP_TYPE_CUBE_UV
			#include <cube_uv_reflection_fragment>

			vec3 getSample( float theta, vec3 axis ) {

				float cosTheta = cos( theta );
				// Rodrigues' axis-angle rotation
				vec3 sampleDirection = vOutputDirection * cosTheta
					+ cross( axis, vOutputDirection ) * sin( theta )
					+ axis * dot( axis, vOutputDirection ) * ( 1.0 - cosTheta );

				return bilinearCubeUV( envMap, sampleDirection, mipInt );

			}

			void main() {

				vec3 axis = latitudinal ? poleAxis : cross( poleAxis, vOutputDirection );

				if ( all( equal( axis, vec3( 0.0 ) ) ) ) {

					axis = vec3( vOutputDirection.z, 0.0, - vOutputDirection.x );

				}

				axis = normalize( axis );

				gl_FragColor = vec4( 0.0, 0.0, 0.0, 1.0 );
				gl_FragColor.rgb += weights[ 0 ] * getSample( 0.0, axis );

				for ( int i = 1; i < n; i++ ) {

					if ( i >= samples ) {

						break;

					}

					float theta = dTheta * float( i );
					gl_FragColor.rgb += weights[ i ] * getSample( -1.0 * theta, axis );
					gl_FragColor.rgb += weights[ i ] * getSample( theta, axis );

				}

			}
		`,blending:Si,depthTest:!1,depthWrite:!1})}function _f(){return new _n({name:"EquirectangularToCubeUV",uniforms:{envMap:{value:null}},vertexShader:dh(),fragmentShader:`

			precision mediump float;
			precision mediump int;

			varying vec3 vOutputDirection;

			uniform sampler2D envMap;

			#include <common>

			void main() {

				vec3 outputDirection = normalize( vOutputDirection );
				vec2 uv = equirectUv( outputDirection );

				gl_FragColor = vec4( texture2D ( envMap, uv ).rgb, 1.0 );

			}
		`,blending:Si,depthTest:!1,depthWrite:!1})}function vf(){return new _n({name:"CubemapToCubeUV",uniforms:{envMap:{value:null},flipEnvMap:{value:-1}},vertexShader:dh(),fragmentShader:`

			precision mediump float;
			precision mediump int;

			uniform float flipEnvMap;

			varying vec3 vOutputDirection;

			uniform samplerCube envMap;

			void main() {

				gl_FragColor = textureCube( envMap, vec3( flipEnvMap * vOutputDirection.x, vOutputDirection.yz ) );

			}
		`,blending:Si,depthTest:!1,depthWrite:!1})}function dh(){return`

		precision mediump float;
		precision mediump int;

		attribute float faceIndex;

		varying vec3 vOutputDirection;

		// RH coordinate system; PMREM face-indexing convention
		vec3 getDirection( vec2 uv, float face ) {

			uv = 2.0 * uv - 1.0;

			vec3 direction = vec3( uv, 1.0 );

			if ( face == 0.0 ) {

				direction = direction.zyx; // ( 1, v, u ) pos x

			} else if ( face == 1.0 ) {

				direction = direction.xzy;
				direction.xz *= -1.0; // ( -u, 1, -v ) pos y

			} else if ( face == 2.0 ) {

				direction.x *= -1.0; // ( -u, v, 1 ) pos z

			} else if ( face == 3.0 ) {

				direction = direction.zyx;
				direction.xz *= -1.0; // ( -1, v, -u ) neg x

			} else if ( face == 4.0 ) {

				direction = direction.xzy;
				direction.xy *= -1.0; // ( -u, -1, v ) neg y

			} else if ( face == 5.0 ) {

				direction.z *= -1.0; // ( u, v, -1 ) neg z

			}

			return direction;

		}

		void main() {

			vOutputDirection = getDirection( uv, faceIndex );
			gl_Position = vec4( position, 1.0 );

		}
	`}function pv(n){let e=new WeakMap,t=null;function i(a){if(a&&a.isTexture){let l=a.mapping,c=l===kc||l===Bc,u=l===qr||l===Yr;if(c||u){let h=e.get(a),d=h!==void 0?h.texture.pmremVersion:0;if(a.isRenderTargetTexture&&a.pmremVersion!==d)return t===null&&(t=new ra(n)),h=c?t.fromEquirectangular(a,h):t.fromCubemap(a,h),h.texture.pmremVersion=a.pmremVersion,e.set(a,h),h.texture;if(h!==void 0)return h.texture;{let f=a.image;return c&&f&&f.height>0||u&&f&&r(f)?(t===null&&(t=new ra(n)),h=c?t.fromEquirectangular(a):t.fromCubemap(a),h.texture.pmremVersion=a.pmremVersion,e.set(a,h),a.addEventListener("dispose",s),h.texture):null}}}return a}function r(a){let l=0,c=6;for(let u=0;u<c;u++)a[u]!==void 0&&l++;return l===c}function s(a){let l=a.target;l.removeEventListener("dispose",s);let c=e.get(l);c!==void 0&&(e.delete(l),c.dispose())}function o(){e=new WeakMap,t!==null&&(t.dispose(),t=null)}return{get:i,dispose:o}}function mv(n){let e={};function t(i){if(e[i]!==void 0)return e[i];let r;switch(i){case"WEBGL_depth_texture":r=n.getExtension("WEBGL_depth_texture")||n.getExtension("MOZ_WEBGL_depth_texture")||n.getExtension("WEBKIT_WEBGL_depth_texture");break;case"EXT_texture_filter_anisotropic":r=n.getExtension("EXT_texture_filter_anisotropic")||n.getExtension("MOZ_EXT_texture_filter_anisotropic")||n.getExtension("WEBKIT_EXT_texture_filter_anisotropic");break;case"WEBGL_compressed_texture_s3tc":r=n.getExtension("WEBGL_compressed_texture_s3tc")||n.getExtension("MOZ_WEBGL_compressed_texture_s3tc")||n.getExtension("WEBKIT_WEBGL_compressed_texture_s3tc");break;case"WEBGL_compressed_texture_pvrtc":r=n.getExtension("WEBGL_compressed_texture_pvrtc")||n.getExtension("WEBKIT_WEBGL_compressed_texture_pvrtc");break;default:r=n.getExtension(i)}return e[i]=r,r}return{has:function(i){return t(i)!==null},init:function(){t("EXT_color_buffer_float"),t("WEBGL_clip_cull_distance"),t("OES_texture_float_linear"),t("EXT_color_buffer_half_float"),t("WEBGL_multisampled_render_to_texture"),t("WEBGL_render_shared_exponent")},get:function(i){let r=t(i);return r===null&&Es("THREE.WebGLRenderer: "+i+" extension not supported."),r}}}function gv(n,e,t,i){let r={},s=new WeakMap;function o(h){let d=h.target;d.index!==null&&e.remove(d.index);for(let g in d.attributes)e.remove(d.attributes[g]);for(let g in d.morphAttributes){let x=d.morphAttributes[g];for(let m=0,p=x.length;m<p;m++)e.remove(x[m])}d.removeEventListener("dispose",o),delete r[d.id];let f=s.get(d);f&&(e.remove(f),s.delete(d)),i.releaseStatesOfGeometry(d),d.isInstancedBufferGeometry===!0&&delete d._maxInstanceCount,t.memory.geometries--}function a(h,d){return r[d.id]===!0||(d.addEventListener("dispose",o),r[d.id]=!0,t.memory.geometries++),d}function l(h){let d=h.attributes;for(let g in d)e.update(d[g],n.ARRAY_BUFFER);let f=h.morphAttributes;for(let g in f){let x=f[g];for(let m=0,p=x.length;m<p;m++)e.update(x[m],n.ARRAY_BUFFER)}}function c(h){let d=[],f=h.index,g=h.attributes.position,x=0;if(f!==null){let C=f.array;x=f.version;for(let S=0,y=C.length;S<y;S+=3){let T=C[S+0],A=C[S+1],E=C[S+2];d.push(T,A,A,E,E,T)}}else if(g!==void 0){let C=g.array;x=g.version;for(let S=0,y=C.length/3-1;S<y;S+=3){let T=S+0,A=S+1,E=S+2;d.push(T,A,A,E,E,T)}}else return;let m=new(gp(d)?ea:Qo)(d,1);m.version=x;let p=s.get(h);p&&e.remove(p),s.set(h,m)}function u(h){let d=s.get(h);if(d){let f=h.index;f!==null&&d.version<f.version&&c(h)}else c(h);return s.get(h)}return{get:a,update:l,getWireframeAttribute:u}}function xv(n,e,t){let i;function r(d){i=d}let s,o;function a(d){s=d.type,o=d.bytesPerElement}function l(d,f){n.drawElements(i,f,s,d*o),t.update(f,i,1)}function c(d,f,g){g!==0&&(n.drawElementsInstanced(i,f,s,d*o,g),t.update(f,i,g))}function u(d,f,g){if(g===0)return;e.get("WEBGL_multi_draw").multiDrawElementsWEBGL(i,f,0,s,d,0,g);let m=0;for(let p=0;p<g;p++)m+=f[p];t.update(m,i,1)}function h(d,f,g,x){if(g===0)return;let m=e.get("WEBGL_multi_draw");if(m===null)for(let p=0;p<d.length;p++)c(d[p]/o,f[p],x[p]);else{m.multiDrawElementsInstancedWEBGL(i,f,0,s,d,0,x,0,g);let p=0;for(let C=0;C<g;C++)p+=f[C]*x[C];t.update(p,i,1)}}this.setMode=r,this.setIndex=a,this.render=l,this.renderInstances=c,this.renderMultiDraw=u,this.renderMultiDrawInstances=h}function yv(n){let e={geometries:0,textures:0},t={frame:0,calls:0,triangles:0,points:0,lines:0};function i(s,o,a){switch(t.calls++,o){case n.TRIANGLES:t.triangles+=a*(s/3);break;case n.LINES:t.lines+=a*(s/2);break;case n.LINE_STRIP:t.lines+=a*(s-1);break;case n.LINE_LOOP:t.lines+=a*s;break;case n.POINTS:t.points+=a*s;break;default:console.error("THREE.WebGLInfo: Unknown draw mode:",o);break}}function r(){t.calls=0,t.triangles=0,t.points=0,t.lines=0}return{memory:e,render:t,programs:null,autoReset:!0,reset:r,update:i}}function _v(n,e,t){let i=new WeakMap,r=new yt;function s(o,a,l){let c=o.morphTargetInfluences,u=a.morphAttributes.position||a.morphAttributes.normal||a.morphAttributes.color,h=u!==void 0?u.length:0,d=i.get(a);if(d===void 0||d.count!==h){let w=function(){E.dispose(),i.delete(a),a.removeEventListener("dispose",w)};d!==void 0&&d.texture.dispose();let f=a.morphAttributes.position!==void 0,g=a.morphAttributes.normal!==void 0,x=a.morphAttributes.color!==void 0,m=a.morphAttributes.position||[],p=a.morphAttributes.normal||[],C=a.morphAttributes.color||[],S=0;f===!0&&(S=1),g===!0&&(S=2),x===!0&&(S=3);let y=a.attributes.position.count*S,T=1;y>e.maxTextureSize&&(T=Math.ceil(y/e.maxTextureSize),y=e.maxTextureSize);let A=new Float32Array(y*T*4*h),E=new jo(A,y,T,h);E.type=Bn,E.needsUpdate=!0;let I=S*4;for(let _=0;_<h;_++){let P=m[_],B=p[_],H=C[_],W=y*T*4*_;for(let J=0;J<P.count;J++){let q=J*I;f===!0&&(r.fromBufferAttribute(P,J),A[W+q+0]=r.x,A[W+q+1]=r.y,A[W+q+2]=r.z,A[W+q+3]=0),g===!0&&(r.fromBufferAttribute(B,J),A[W+q+4]=r.x,A[W+q+5]=r.y,A[W+q+6]=r.z,A[W+q+7]=0),x===!0&&(r.fromBufferAttribute(H,J),A[W+q+8]=r.x,A[W+q+9]=r.y,A[W+q+10]=r.z,A[W+q+11]=H.itemSize===4?r.w:1)}}d={count:h,texture:E,size:new Se(y,T)},i.set(a,d),a.addEventListener("dispose",w)}if(o.isInstancedMesh===!0&&o.morphTexture!==null)l.getUniforms().setValue(n,"morphTexture",o.morphTexture,t);else{let f=0;for(let x=0;x<c.length;x++)f+=c[x];let g=a.morphTargetsRelative?1:1-f;l.getUniforms().setValue(n,"morphTargetBaseInfluence",g),l.getUniforms().setValue(n,"morphTargetInfluences",c)}l.getUniforms().setValue(n,"morphTargetsTexture",d.texture,t),l.getUniforms().setValue(n,"morphTargetsTextureSize",d.size)}return{update:s}}function vv(n,e,t,i){let r=new WeakMap;function s(l){let c=i.render.frame,u=l.geometry,h=e.get(l,u);if(r.get(h)!==c&&(e.update(h),r.set(h,c)),l.isInstancedMesh&&(l.hasEventListener("dispose",a)===!1&&l.addEventListener("dispose",a),r.get(l)!==c&&(t.update(l.instanceMatrix,n.ARRAY_BUFFER),l.instanceColor!==null&&t.update(l.instanceColor,n.ARRAY_BUFFER),r.set(l,c))),l.isSkinnedMesh){let d=l.skeleton;r.get(d)!==c&&(d.update(),r.set(d,c))}return h}function o(){r=new WeakMap}function a(l){let c=l.target;c.removeEventListener("dispose",a),t.remove(c.instanceMatrix),c.instanceColor!==null&&t.remove(c.instanceColor)}return{update:s,dispose:o}}var sa=class extends pn{constructor(e,t,i,r,s,o,a,l,c,u=Gr){if(u!==Gr&&u!==Kr)throw new Error("DepthTexture format must be either THREE.DepthFormat or THREE.DepthStencilFormat");i===void 0&&u===Gr&&(i=nr),i===void 0&&u===Kr&&(i=Zr),super(null,r,s,o,a,l,u,i,c),this.isDepthTexture=!0,this.image={width:e,height:t},this.magFilter=a!==void 0?a:fn,this.minFilter=l!==void 0?l:fn,this.flipY=!1,this.generateMipmaps=!1,this.compareFunction=null}copy(e){return super.copy(e),this.compareFunction=e.compareFunction,this}toJSON(e){let t=super.toJSON(e);return this.compareFunction!==null&&(t.compareFunction=this.compareFunction),t}},vp=new pn,bf=new sa(1,1),bp=new jo,Mp=new yu,Sp=new na,Mf=[],Sf=[],wf=new Float32Array(16),Ef=new Float32Array(9),Af=new Float32Array(4);function ts(n,e,t){let i=n[0];if(i<=0||i>0)return n;let r=e*t,s=Mf[r];if(s===void 0&&(s=new Float32Array(r),Mf[r]=s),e!==0){i.toArray(s,0);for(let o=1,a=0;o!==e;++o)a+=t,n[o].toArray(s,a)}return s}function Ct(n,e){if(n.length!==e.length)return!1;for(let t=0,i=n.length;t<i;t++)if(n[t]!==e[t])return!1;return!0}function Pt(n,e){for(let t=0,i=e.length;t<i;t++)n[t]=e[t]}function Ia(n,e){let t=Sf[e];t===void 0&&(t=new Int32Array(e),Sf[e]=t);for(let i=0;i!==e;++i)t[i]=n.allocateTextureUnit();return t}function bv(n,e){let t=this.cache;t[0]!==e&&(n.uniform1f(this.addr,e),t[0]=e)}function Mv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y)&&(n.uniform2f(this.addr,e.x,e.y),t[0]=e.x,t[1]=e.y);else{if(Ct(t,e))return;n.uniform2fv(this.addr,e),Pt(t,e)}}function Sv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z)&&(n.uniform3f(this.addr,e.x,e.y,e.z),t[0]=e.x,t[1]=e.y,t[2]=e.z);else if(e.r!==void 0)(t[0]!==e.r||t[1]!==e.g||t[2]!==e.b)&&(n.uniform3f(this.addr,e.r,e.g,e.b),t[0]=e.r,t[1]=e.g,t[2]=e.b);else{if(Ct(t,e))return;n.uniform3fv(this.addr,e),Pt(t,e)}}function wv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z||t[3]!==e.w)&&(n.uniform4f(this.addr,e.x,e.y,e.z,e.w),t[0]=e.x,t[1]=e.y,t[2]=e.z,t[3]=e.w);else{if(Ct(t,e))return;n.uniform4fv(this.addr,e),Pt(t,e)}}function Ev(n,e){let t=this.cache,i=e.elements;if(i===void 0){if(Ct(t,e))return;n.uniformMatrix2fv(this.addr,!1,e),Pt(t,e)}else{if(Ct(t,i))return;Af.set(i),n.uniformMatrix2fv(this.addr,!1,Af),Pt(t,i)}}function Av(n,e){let t=this.cache,i=e.elements;if(i===void 0){if(Ct(t,e))return;n.uniformMatrix3fv(this.addr,!1,e),Pt(t,e)}else{if(Ct(t,i))return;Ef.set(i),n.uniformMatrix3fv(this.addr,!1,Ef),Pt(t,i)}}function Tv(n,e){let t=this.cache,i=e.elements;if(i===void 0){if(Ct(t,e))return;n.uniformMatrix4fv(this.addr,!1,e),Pt(t,e)}else{if(Ct(t,i))return;wf.set(i),n.uniformMatrix4fv(this.addr,!1,wf),Pt(t,i)}}function Rv(n,e){let t=this.cache;t[0]!==e&&(n.uniform1i(this.addr,e),t[0]=e)}function Cv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y)&&(n.uniform2i(this.addr,e.x,e.y),t[0]=e.x,t[1]=e.y);else{if(Ct(t,e))return;n.uniform2iv(this.addr,e),Pt(t,e)}}function Pv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z)&&(n.uniform3i(this.addr,e.x,e.y,e.z),t[0]=e.x,t[1]=e.y,t[2]=e.z);else{if(Ct(t,e))return;n.uniform3iv(this.addr,e),Pt(t,e)}}function Iv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z||t[3]!==e.w)&&(n.uniform4i(this.addr,e.x,e.y,e.z,e.w),t[0]=e.x,t[1]=e.y,t[2]=e.z,t[3]=e.w);else{if(Ct(t,e))return;n.uniform4iv(this.addr,e),Pt(t,e)}}function Lv(n,e){let t=this.cache;t[0]!==e&&(n.uniform1ui(this.addr,e),t[0]=e)}function Dv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y)&&(n.uniform2ui(this.addr,e.x,e.y),t[0]=e.x,t[1]=e.y);else{if(Ct(t,e))return;n.uniform2uiv(this.addr,e),Pt(t,e)}}function Nv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z)&&(n.uniform3ui(this.addr,e.x,e.y,e.z),t[0]=e.x,t[1]=e.y,t[2]=e.z);else{if(Ct(t,e))return;n.uniform3uiv(this.addr,e),Pt(t,e)}}function Uv(n,e){let t=this.cache;if(e.x!==void 0)(t[0]!==e.x||t[1]!==e.y||t[2]!==e.z||t[3]!==e.w)&&(n.uniform4ui(this.addr,e.x,e.y,e.z,e.w),t[0]=e.x,t[1]=e.y,t[2]=e.z,t[3]=e.w);else{if(Ct(t,e))return;n.uniform4uiv(this.addr,e),Pt(t,e)}}function Fv(n,e,t){let i=this.cache,r=t.allocateTextureUnit();i[0]!==r&&(n.uniform1i(this.addr,r),i[0]=r);let s;this.type===n.SAMPLER_2D_SHADOW?(bf.compareFunction=pp,s=bf):s=vp,t.setTexture2D(e||s,r)}function Ov(n,e,t){let i=this.cache,r=t.allocateTextureUnit();i[0]!==r&&(n.uniform1i(this.addr,r),i[0]=r),t.setTexture3D(e||Mp,r)}function kv(n,e,t){let i=this.cache,r=t.allocateTextureUnit();i[0]!==r&&(n.uniform1i(this.addr,r),i[0]=r),t.setTextureCube(e||Sp,r)}function Bv(n,e,t){let i=this.cache,r=t.allocateTextureUnit();i[0]!==r&&(n.uniform1i(this.addr,r),i[0]=r),t.setTexture2DArray(e||bp,r)}function zv(n){switch(n){case 5126:return bv;case 35664:return Mv;case 35665:return Sv;case 35666:return wv;case 35674:return Ev;case 35675:return Av;case 35676:return Tv;case 5124:case 35670:return Rv;case 35667:case 35671:return Cv;case 35668:case 35672:return Pv;case 35669:case 35673:return Iv;case 5125:return Lv;case 36294:return Dv;case 36295:return Nv;case 36296:return Uv;case 35678:case 36198:case 36298:case 36306:case 35682:return Fv;case 35679:case 36299:case 36307:return Ov;case 35680:case 36300:case 36308:case 36293:return kv;case 36289:case 36303:case 36311:case 36292:return Bv}}function Hv(n,e){n.uniform1fv(this.addr,e)}function Vv(n,e){let t=ts(e,this.size,2);n.uniform2fv(this.addr,t)}function Gv(n,e){let t=ts(e,this.size,3);n.uniform3fv(this.addr,t)}function Wv(n,e){let t=ts(e,this.size,4);n.uniform4fv(this.addr,t)}function Xv(n,e){let t=ts(e,this.size,4);n.uniformMatrix2fv(this.addr,!1,t)}function $v(n,e){let t=ts(e,this.size,9);n.uniformMatrix3fv(this.addr,!1,t)}function qv(n,e){let t=ts(e,this.size,16);n.uniformMatrix4fv(this.addr,!1,t)}function Yv(n,e){n.uniform1iv(this.addr,e)}function Zv(n,e){n.uniform2iv(this.addr,e)}function Kv(n,e){n.uniform3iv(this.addr,e)}function Jv(n,e){n.uniform4iv(this.addr,e)}function jv(n,e){n.uniform1uiv(this.addr,e)}function Qv(n,e){n.uniform2uiv(this.addr,e)}function eb(n,e){n.uniform3uiv(this.addr,e)}function tb(n,e){n.uniform4uiv(this.addr,e)}function nb(n,e,t){let i=this.cache,r=e.length,s=Ia(t,r);Ct(i,s)||(n.uniform1iv(this.addr,s),Pt(i,s));for(let o=0;o!==r;++o)t.setTexture2D(e[o]||vp,s[o])}function ib(n,e,t){let i=this.cache,r=e.length,s=Ia(t,r);Ct(i,s)||(n.uniform1iv(this.addr,s),Pt(i,s));for(let o=0;o!==r;++o)t.setTexture3D(e[o]||Mp,s[o])}function rb(n,e,t){let i=this.cache,r=e.length,s=Ia(t,r);Ct(i,s)||(n.uniform1iv(this.addr,s),Pt(i,s));for(let o=0;o!==r;++o)t.setTextureCube(e[o]||Sp,s[o])}function sb(n,e,t){let i=this.cache,r=e.length,s=Ia(t,r);Ct(i,s)||(n.uniform1iv(this.addr,s),Pt(i,s));for(let o=0;o!==r;++o)t.setTexture2DArray(e[o]||bp,s[o])}function ob(n){switch(n){case 5126:return Hv;case 35664:return Vv;case 35665:return Gv;case 35666:return Wv;case 35674:return Xv;case 35675:return $v;case 35676:return qv;case 5124:case 35670:return Yv;case 35667:case 35671:return Zv;case 35668:case 35672:return Kv;case 35669:case 35673:return Jv;case 5125:return jv;case 36294:return Qv;case 36295:return eb;case 36296:return tb;case 35678:case 36198:case 36298:case 36306:case 35682:return nb;case 35679:case 36299:case 36307:return ib;case 35680:case 36300:case 36308:case 36293:return rb;case 36289:case 36303:case 36311:case 36292:return sb}}var bu=class{constructor(e,t,i){this.id=e,this.addr=i,this.cache=[],this.type=t.type,this.setValue=zv(t.type)}},Mu=class{constructor(e,t,i){this.id=e,this.addr=i,this.cache=[],this.type=t.type,this.size=t.size,this.setValue=ob(t.type)}},Su=class{constructor(e){this.id=e,this.seq=[],this.map={}}setValue(e,t,i){let r=this.seq;for(let s=0,o=r.length;s!==o;++s){let a=r[s];a.setValue(e,t[a.id],i)}}},Sc=/(\w+)(\])?(\[|\.)?/g;function Tf(n,e){n.seq.push(e),n.map[e.id]=e}function ab(n,e,t){let i=n.name,r=i.length;for(Sc.lastIndex=0;;){let s=Sc.exec(i),o=Sc.lastIndex,a=s[1],l=s[2]==="]",c=s[3];if(l&&(a=a|0),c===void 0||c==="["&&o+2===r){Tf(t,c===void 0?new bu(a,n,e):new Mu(a,n,e));break}else{let h=t.map[a];h===void 0&&(h=new Su(a),Tf(t,h)),t=h}}}var Xr=class{constructor(e,t){this.seq=[],this.map={};let i=e.getProgramParameter(t,e.ACTIVE_UNIFORMS);for(let r=0;r<i;++r){let s=e.getActiveUniform(t,r),o=e.getUniformLocation(t,s.name);ab(s,o,this)}}setValue(e,t,i,r){let s=this.map[t];s!==void 0&&s.setValue(e,i,r)}setOptional(e,t,i){let r=t[i];r!==void 0&&this.setValue(e,i,r)}static upload(e,t,i,r){for(let s=0,o=t.length;s!==o;++s){let a=t[s],l=i[a.id];l.needsUpdate!==!1&&a.setValue(e,l.value,r)}}static seqWithValue(e,t){let i=[];for(let r=0,s=e.length;r!==s;++r){let o=e[r];o.id in t&&i.push(o)}return i}};function Rf(n,e,t){let i=n.createShader(e);return n.shaderSource(i,t),n.compileShader(i),i}var lb=37297,cb=0;function ub(n,e){let t=n.split(`
`),i=[],r=Math.max(e-6,0),s=Math.min(e+6,t.length);for(let o=r;o<s;o++){let a=o+1;i.push(`${a===e?">":" "} ${a}: ${t[o]}`)}return i.join(`
`)}var Cf=new et;function hb(n){ct._getMatrix(Cf,ct.workingColorSpace,n);let e=`mat3( ${Cf.elements.map(t=>t.toFixed(4))} )`;switch(ct.getTransfer(n)){case Ca:return[e,"LinearTransferOETF"];case xt:return[e,"sRGBTransferOETF"];default:return console.warn("THREE.WebGLProgram: Unsupported color space: ",n),[e,"LinearTransferOETF"]}}function Pf(n,e,t){let i=n.getShaderParameter(e,n.COMPILE_STATUS),r=n.getShaderInfoLog(e).trim();if(i&&r==="")return"";let s=/ERROR: 0:(\d+)/.exec(r);if(s){let o=parseInt(s[1]);return t.toUpperCase()+`

`+r+`

`+ub(n.getShaderSource(e),o)}else return r}function db(n,e){let t=hb(e);return[`vec4 ${n}( vec4 value ) {`,`	return ${t[1]}( vec4( value.rgb * ${t[0]}, value.a ) );`,"}"].join(`
`)}function fb(n,e){let t;switch(e){case wx:t="Linear";break;case Ex:t="Reinhard";break;case Ax:t="Cineon";break;case Tx:t="ACESFilmic";break;case Cx:t="AgX";break;case Px:t="Neutral";break;case Rx:t="Custom";break;default:console.warn("THREE.WebGLProgram: Unsupported toneMapping:",e),t="Linear"}return"vec3 "+n+"( vec3 color ) { return "+t+"ToneMapping( color ); }"}var No=new F;function pb(){ct.getLuminanceCoefficients(No);let n=No.x.toFixed(4),e=No.y.toFixed(4),t=No.z.toFixed(4);return["float luminance( const in vec3 rgb ) {",`	const vec3 weights = vec3( ${n}, ${e}, ${t} );`,"	return dot( weights, rgb );","}"].join(`
`)}function mb(n){return[n.extensionClipCullDistance?"#extension GL_ANGLE_clip_cull_distance : require":"",n.extensionMultiDraw?"#extension GL_ANGLE_multi_draw : require":""].filter(As).join(`
`)}function gb(n){let e=[];for(let t in n){let i=n[t];i!==!1&&e.push("#define "+t+" "+i)}return e.join(`
`)}function xb(n,e){let t={},i=n.getProgramParameter(e,n.ACTIVE_ATTRIBUTES);for(let r=0;r<i;r++){let s=n.getActiveAttrib(e,r),o=s.name,a=1;s.type===n.FLOAT_MAT2&&(a=2),s.type===n.FLOAT_MAT3&&(a=3),s.type===n.FLOAT_MAT4&&(a=4),t[o]={type:s.type,location:n.getAttribLocation(e,o),locationSize:a}}return t}function As(n){return n!==""}function If(n,e){let t=e.numSpotLightShadows+e.numSpotLightMaps-e.numSpotLightShadowsWithMaps;return n.replace(/NUM_DIR_LIGHTS/g,e.numDirLights).replace(/NUM_SPOT_LIGHTS/g,e.numSpotLights).replace(/NUM_SPOT_LIGHT_MAPS/g,e.numSpotLightMaps).replace(/NUM_SPOT_LIGHT_COORDS/g,t).replace(/NUM_RECT_AREA_LIGHTS/g,e.numRectAreaLights).replace(/NUM_POINT_LIGHTS/g,e.numPointLights).replace(/NUM_HEMI_LIGHTS/g,e.numHemiLights).replace(/NUM_DIR_LIGHT_SHADOWS/g,e.numDirLightShadows).replace(/NUM_SPOT_LIGHT_SHADOWS_WITH_MAPS/g,e.numSpotLightShadowsWithMaps).replace(/NUM_SPOT_LIGHT_SHADOWS/g,e.numSpotLightShadows).replace(/NUM_POINT_LIGHT_SHADOWS/g,e.numPointLightShadows)}function Lf(n,e){return n.replace(/NUM_CLIPPING_PLANES/g,e.numClippingPlanes).replace(/UNION_CLIPPING_PLANES/g,e.numClippingPlanes-e.numClipIntersection)}var yb=/^[ \t]*#include +<([\w\d./]+)>/gm;function wu(n){return n.replace(yb,vb)}var _b=new Map;function vb(n,e){let t=tt[e];if(t===void 0){let i=_b.get(e);if(i!==void 0)t=tt[i],console.warn('THREE.WebGLRenderer: Shader chunk "%s" has been deprecated. Use "%s" instead.',e,i);else throw new Error("Can not resolve #include <"+e+">")}return wu(t)}var bb=/#pragma unroll_loop_start\s+for\s*\(\s*int\s+i\s*=\s*(\d+)\s*;\s*i\s*<\s*(\d+)\s*;\s*i\s*\+\+\s*\)\s*{([\s\S]+?)}\s+#pragma unroll_loop_end/g;function Df(n){return n.replace(bb,Mb)}function Mb(n,e,t,i){let r="";for(let s=parseInt(e);s<parseInt(t);s++)r+=i.replace(/\[\s*i\s*\]/g,"[ "+s+" ]").replace(/UNROLLED_LOOP_INDEX/g,s);return r}function Nf(n){let e=`precision ${n.precision} float;
	precision ${n.precision} int;
	precision ${n.precision} sampler2D;
	precision ${n.precision} samplerCube;
	precision ${n.precision} sampler3D;
	precision ${n.precision} sampler2DArray;
	precision ${n.precision} sampler2DShadow;
	precision ${n.precision} samplerCubeShadow;
	precision ${n.precision} sampler2DArrayShadow;
	precision ${n.precision} isampler2D;
	precision ${n.precision} isampler3D;
	precision ${n.precision} isamplerCube;
	precision ${n.precision} isampler2DArray;
	precision ${n.precision} usampler2D;
	precision ${n.precision} usampler3D;
	precision ${n.precision} usamplerCube;
	precision ${n.precision} usampler2DArray;
	`;return n.precision==="highp"?e+=`
#define HIGH_PRECISION`:n.precision==="mediump"?e+=`
#define MEDIUM_PRECISION`:n.precision==="lowp"&&(e+=`
#define LOW_PRECISION`),e}function Sb(n){let e="SHADOWMAP_TYPE_BASIC";return n.shadowMapType===tp?e="SHADOWMAP_TYPE_PCF":n.shadowMapType===ix?e="SHADOWMAP_TYPE_PCF_SOFT":n.shadowMapType===ti&&(e="SHADOWMAP_TYPE_VSM"),e}function wb(n){let e="ENVMAP_TYPE_CUBE";if(n.envMap)switch(n.envMapMode){case qr:case Yr:e="ENVMAP_TYPE_CUBE";break;case Ra:e="ENVMAP_TYPE_CUBE_UV";break}return e}function Eb(n){let e="ENVMAP_MODE_REFLECTION";if(n.envMap)switch(n.envMapMode){case Yr:e="ENVMAP_MODE_REFRACTION";break}return e}function Ab(n){let e="ENVMAP_BLENDING_NONE";if(n.envMap)switch(n.combine){case np:e="ENVMAP_BLENDING_MULTIPLY";break;case Mx:e="ENVMAP_BLENDING_MIX";break;case Sx:e="ENVMAP_BLENDING_ADD";break}return e}function Tb(n){let e=n.envMapCubeUVHeight;if(e===null)return null;let t=Math.log2(e)-2,i=1/e;return{texelWidth:1/(3*Math.max(Math.pow(2,t),7*16)),texelHeight:i,maxMip:t}}function Rb(n,e,t,i){let r=n.getContext(),s=t.defines,o=t.vertexShader,a=t.fragmentShader,l=Sb(t),c=wb(t),u=Eb(t),h=Ab(t),d=Tb(t),f=mb(t),g=gb(s),x=r.createProgram(),m,p,C=t.glslVersion?"#version "+t.glslVersion+`
`:"";t.isRawShaderMaterial?(m=["#define SHADER_TYPE "+t.shaderType,"#define SHADER_NAME "+t.shaderName,g].filter(As).join(`
`),m.length>0&&(m+=`
`),p=["#define SHADER_TYPE "+t.shaderType,"#define SHADER_NAME "+t.shaderName,g].filter(As).join(`
`),p.length>0&&(p+=`
`)):(m=[Nf(t),"#define SHADER_TYPE "+t.shaderType,"#define SHADER_NAME "+t.shaderName,g,t.extensionClipCullDistance?"#define USE_CLIP_DISTANCE":"",t.batching?"#define USE_BATCHING":"",t.batchingColor?"#define USE_BATCHING_COLOR":"",t.instancing?"#define USE_INSTANCING":"",t.instancingColor?"#define USE_INSTANCING_COLOR":"",t.instancingMorph?"#define USE_INSTANCING_MORPH":"",t.useFog&&t.fog?"#define USE_FOG":"",t.useFog&&t.fogExp2?"#define FOG_EXP2":"",t.map?"#define USE_MAP":"",t.envMap?"#define USE_ENVMAP":"",t.envMap?"#define "+u:"",t.lightMap?"#define USE_LIGHTMAP":"",t.aoMap?"#define USE_AOMAP":"",t.bumpMap?"#define USE_BUMPMAP":"",t.normalMap?"#define USE_NORMALMAP":"",t.normalMapObjectSpace?"#define USE_NORMALMAP_OBJECTSPACE":"",t.normalMapTangentSpace?"#define USE_NORMALMAP_TANGENTSPACE":"",t.displacementMap?"#define USE_DISPLACEMENTMAP":"",t.emissiveMap?"#define USE_EMISSIVEMAP":"",t.anisotropy?"#define USE_ANISOTROPY":"",t.anisotropyMap?"#define USE_ANISOTROPYMAP":"",t.clearcoatMap?"#define USE_CLEARCOATMAP":"",t.clearcoatRoughnessMap?"#define USE_CLEARCOAT_ROUGHNESSMAP":"",t.clearcoatNormalMap?"#define USE_CLEARCOAT_NORMALMAP":"",t.iridescenceMap?"#define USE_IRIDESCENCEMAP":"",t.iridescenceThicknessMap?"#define USE_IRIDESCENCE_THICKNESSMAP":"",t.specularMap?"#define USE_SPECULARMAP":"",t.specularColorMap?"#define USE_SPECULAR_COLORMAP":"",t.specularIntensityMap?"#define USE_SPECULAR_INTENSITYMAP":"",t.roughnessMap?"#define USE_ROUGHNESSMAP":"",t.metalnessMap?"#define USE_METALNESSMAP":"",t.alphaMap?"#define USE_ALPHAMAP":"",t.alphaHash?"#define USE_ALPHAHASH":"",t.transmission?"#define USE_TRANSMISSION":"",t.transmissionMap?"#define USE_TRANSMISSIONMAP":"",t.thicknessMap?"#define USE_THICKNESSMAP":"",t.sheenColorMap?"#define USE_SHEEN_COLORMAP":"",t.sheenRoughnessMap?"#define USE_SHEEN_ROUGHNESSMAP":"",t.mapUv?"#define MAP_UV "+t.mapUv:"",t.alphaMapUv?"#define ALPHAMAP_UV "+t.alphaMapUv:"",t.lightMapUv?"#define LIGHTMAP_UV "+t.lightMapUv:"",t.aoMapUv?"#define AOMAP_UV "+t.aoMapUv:"",t.emissiveMapUv?"#define EMISSIVEMAP_UV "+t.emissiveMapUv:"",t.bumpMapUv?"#define BUMPMAP_UV "+t.bumpMapUv:"",t.normalMapUv?"#define NORMALMAP_UV "+t.normalMapUv:"",t.displacementMapUv?"#define DISPLACEMENTMAP_UV "+t.displacementMapUv:"",t.metalnessMapUv?"#define METALNESSMAP_UV "+t.metalnessMapUv:"",t.roughnessMapUv?"#define ROUGHNESSMAP_UV "+t.roughnessMapUv:"",t.anisotropyMapUv?"#define ANISOTROPYMAP_UV "+t.anisotropyMapUv:"",t.clearcoatMapUv?"#define CLEARCOATMAP_UV "+t.clearcoatMapUv:"",t.clearcoatNormalMapUv?"#define CLEARCOAT_NORMALMAP_UV "+t.clearcoatNormalMapUv:"",t.clearcoatRoughnessMapUv?"#define CLEARCOAT_ROUGHNESSMAP_UV "+t.clearcoatRoughnessMapUv:"",t.iridescenceMapUv?"#define IRIDESCENCEMAP_UV "+t.iridescenceMapUv:"",t.iridescenceThicknessMapUv?"#define IRIDESCENCE_THICKNESSMAP_UV "+t.iridescenceThicknessMapUv:"",t.sheenColorMapUv?"#define SHEEN_COLORMAP_UV "+t.sheenColorMapUv:"",t.sheenRoughnessMapUv?"#define SHEEN_ROUGHNESSMAP_UV "+t.sheenRoughnessMapUv:"",t.specularMapUv?"#define SPECULARMAP_UV "+t.specularMapUv:"",t.specularColorMapUv?"#define SPECULAR_COLORMAP_UV "+t.specularColorMapUv:"",t.specularIntensityMapUv?"#define SPECULAR_INTENSITYMAP_UV "+t.specularIntensityMapUv:"",t.transmissionMapUv?"#define TRANSMISSIONMAP_UV "+t.transmissionMapUv:"",t.thicknessMapUv?"#define THICKNESSMAP_UV "+t.thicknessMapUv:"",t.vertexTangents&&t.flatShading===!1?"#define USE_TANGENT":"",t.vertexColors?"#define USE_COLOR":"",t.vertexAlphas?"#define USE_COLOR_ALPHA":"",t.vertexUv1s?"#define USE_UV1":"",t.vertexUv2s?"#define USE_UV2":"",t.vertexUv3s?"#define USE_UV3":"",t.pointsUvs?"#define USE_POINTS_UV":"",t.flatShading?"#define FLAT_SHADED":"",t.skinning?"#define USE_SKINNING":"",t.morphTargets?"#define USE_MORPHTARGETS":"",t.morphNormals&&t.flatShading===!1?"#define USE_MORPHNORMALS":"",t.morphColors?"#define USE_MORPHCOLORS":"",t.morphTargetsCount>0?"#define MORPHTARGETS_TEXTURE_STRIDE "+t.morphTextureStride:"",t.morphTargetsCount>0?"#define MORPHTARGETS_COUNT "+t.morphTargetsCount:"",t.doubleSided?"#define DOUBLE_SIDED":"",t.flipSided?"#define FLIP_SIDED":"",t.shadowMapEnabled?"#define USE_SHADOWMAP":"",t.shadowMapEnabled?"#define "+l:"",t.sizeAttenuation?"#define USE_SIZEATTENUATION":"",t.numLightProbes>0?"#define USE_LIGHT_PROBES":"",t.logarithmicDepthBuffer?"#define USE_LOGDEPTHBUF":"",t.reverseDepthBuffer?"#define USE_REVERSEDEPTHBUF":"","uniform mat4 modelMatrix;","uniform mat4 modelViewMatrix;","uniform mat4 projectionMatrix;","uniform mat4 viewMatrix;","uniform mat3 normalMatrix;","uniform vec3 cameraPosition;","uniform bool isOrthographic;","#ifdef USE_INSTANCING","	attribute mat4 instanceMatrix;","#endif","#ifdef USE_INSTANCING_COLOR","	attribute vec3 instanceColor;","#endif","#ifdef USE_INSTANCING_MORPH","	uniform sampler2D morphTexture;","#endif","attribute vec3 position;","attribute vec3 normal;","attribute vec2 uv;","#ifdef USE_UV1","	attribute vec2 uv1;","#endif","#ifdef USE_UV2","	attribute vec2 uv2;","#endif","#ifdef USE_UV3","	attribute vec2 uv3;","#endif","#ifdef USE_TANGENT","	attribute vec4 tangent;","#endif","#if defined( USE_COLOR_ALPHA )","	attribute vec4 color;","#elif defined( USE_COLOR )","	attribute vec3 color;","#endif","#ifdef USE_SKINNING","	attribute vec4 skinIndex;","	attribute vec4 skinWeight;","#endif",`
`].filter(As).join(`
`),p=[Nf(t),"#define SHADER_TYPE "+t.shaderType,"#define SHADER_NAME "+t.shaderName,g,t.useFog&&t.fog?"#define USE_FOG":"",t.useFog&&t.fogExp2?"#define FOG_EXP2":"",t.alphaToCoverage?"#define ALPHA_TO_COVERAGE":"",t.map?"#define USE_MAP":"",t.matcap?"#define USE_MATCAP":"",t.envMap?"#define USE_ENVMAP":"",t.envMap?"#define "+c:"",t.envMap?"#define "+u:"",t.envMap?"#define "+h:"",d?"#define CUBEUV_TEXEL_WIDTH "+d.texelWidth:"",d?"#define CUBEUV_TEXEL_HEIGHT "+d.texelHeight:"",d?"#define CUBEUV_MAX_MIP "+d.maxMip+".0":"",t.lightMap?"#define USE_LIGHTMAP":"",t.aoMap?"#define USE_AOMAP":"",t.bumpMap?"#define USE_BUMPMAP":"",t.normalMap?"#define USE_NORMALMAP":"",t.normalMapObjectSpace?"#define USE_NORMALMAP_OBJECTSPACE":"",t.normalMapTangentSpace?"#define USE_NORMALMAP_TANGENTSPACE":"",t.emissiveMap?"#define USE_EMISSIVEMAP":"",t.anisotropy?"#define USE_ANISOTROPY":"",t.anisotropyMap?"#define USE_ANISOTROPYMAP":"",t.clearcoat?"#define USE_CLEARCOAT":"",t.clearcoatMap?"#define USE_CLEARCOATMAP":"",t.clearcoatRoughnessMap?"#define USE_CLEARCOAT_ROUGHNESSMAP":"",t.clearcoatNormalMap?"#define USE_CLEARCOAT_NORMALMAP":"",t.dispersion?"#define USE_DISPERSION":"",t.iridescence?"#define USE_IRIDESCENCE":"",t.iridescenceMap?"#define USE_IRIDESCENCEMAP":"",t.iridescenceThicknessMap?"#define USE_IRIDESCENCE_THICKNESSMAP":"",t.specularMap?"#define USE_SPECULARMAP":"",t.specularColorMap?"#define USE_SPECULAR_COLORMAP":"",t.specularIntensityMap?"#define USE_SPECULAR_INTENSITYMAP":"",t.roughnessMap?"#define USE_ROUGHNESSMAP":"",t.metalnessMap?"#define USE_METALNESSMAP":"",t.alphaMap?"#define USE_ALPHAMAP":"",t.alphaTest?"#define USE_ALPHATEST":"",t.alphaHash?"#define USE_ALPHAHASH":"",t.sheen?"#define USE_SHEEN":"",t.sheenColorMap?"#define USE_SHEEN_COLORMAP":"",t.sheenRoughnessMap?"#define USE_SHEEN_ROUGHNESSMAP":"",t.transmission?"#define USE_TRANSMISSION":"",t.transmissionMap?"#define USE_TRANSMISSIONMAP":"",t.thicknessMap?"#define USE_THICKNESSMAP":"",t.vertexTangents&&t.flatShading===!1?"#define USE_TANGENT":"",t.vertexColors||t.instancingColor||t.batchingColor?"#define USE_COLOR":"",t.vertexAlphas?"#define USE_COLOR_ALPHA":"",t.vertexUv1s?"#define USE_UV1":"",t.vertexUv2s?"#define USE_UV2":"",t.vertexUv3s?"#define USE_UV3":"",t.pointsUvs?"#define USE_POINTS_UV":"",t.gradientMap?"#define USE_GRADIENTMAP":"",t.flatShading?"#define FLAT_SHADED":"",t.doubleSided?"#define DOUBLE_SIDED":"",t.flipSided?"#define FLIP_SIDED":"",t.shadowMapEnabled?"#define USE_SHADOWMAP":"",t.shadowMapEnabled?"#define "+l:"",t.premultipliedAlpha?"#define PREMULTIPLIED_ALPHA":"",t.numLightProbes>0?"#define USE_LIGHT_PROBES":"",t.decodeVideoTexture?"#define DECODE_VIDEO_TEXTURE":"",t.decodeVideoTextureEmissive?"#define DECODE_VIDEO_TEXTURE_EMISSIVE":"",t.logarithmicDepthBuffer?"#define USE_LOGDEPTHBUF":"",t.reverseDepthBuffer?"#define USE_REVERSEDEPTHBUF":"","uniform mat4 viewMatrix;","uniform vec3 cameraPosition;","uniform bool isOrthographic;",t.toneMapping!==wi?"#define TONE_MAPPING":"",t.toneMapping!==wi?tt.tonemapping_pars_fragment:"",t.toneMapping!==wi?fb("toneMapping",t.toneMapping):"",t.dithering?"#define DITHERING":"",t.opaque?"#define OPAQUE":"",tt.colorspace_pars_fragment,db("linearToOutputTexel",t.outputColorSpace),pb(),t.useDepthPacking?"#define DEPTH_PACKING "+t.depthPacking:"",`
`].filter(As).join(`
`)),o=wu(o),o=If(o,t),o=Lf(o,t),a=wu(a),a=If(a,t),a=Lf(a,t),o=Df(o),a=Df(a),t.isRawShaderMaterial!==!0&&(C=`#version 300 es
`,m=[f,"#define attribute in","#define varying out","#define texture2D texture"].join(`
`)+`
`+m,p=["#define varying in",t.glslVersion===$d?"":"layout(location = 0) out highp vec4 pc_fragColor;",t.glslVersion===$d?"":"#define gl_FragColor pc_fragColor","#define gl_FragDepthEXT gl_FragDepth","#define texture2D texture","#define textureCube texture","#define texture2DProj textureProj","#define texture2DLodEXT textureLod","#define texture2DProjLodEXT textureProjLod","#define textureCubeLodEXT textureLod","#define texture2DGradEXT textureGrad","#define texture2DProjGradEXT textureProjGrad","#define textureCubeGradEXT textureGrad"].join(`
`)+`
`+p);let S=C+m+o,y=C+p+a,T=Rf(r,r.VERTEX_SHADER,S),A=Rf(r,r.FRAGMENT_SHADER,y);r.attachShader(x,T),r.attachShader(x,A),t.index0AttributeName!==void 0?r.bindAttribLocation(x,0,t.index0AttributeName):t.morphTargets===!0&&r.bindAttribLocation(x,0,"position"),r.linkProgram(x);function E(P){if(n.debug.checkShaderErrors){let B=r.getProgramInfoLog(x).trim(),H=r.getShaderInfoLog(T).trim(),W=r.getShaderInfoLog(A).trim(),J=!0,q=!0;if(r.getProgramParameter(x,r.LINK_STATUS)===!1)if(J=!1,typeof n.debug.onShaderError=="function")n.debug.onShaderError(r,x,T,A);else{let ne=Pf(r,T,"vertex"),$=Pf(r,A,"fragment");console.error("THREE.WebGLProgram: Shader Error "+r.getError()+" - VALIDATE_STATUS "+r.getProgramParameter(x,r.VALIDATE_STATUS)+`

Material Name: `+P.name+`
Material Type: `+P.type+`

Program Info Log: `+B+`
`+ne+`
`+$)}else B!==""?console.warn("THREE.WebGLProgram: Program Info Log:",B):(H===""||W==="")&&(q=!1);q&&(P.diagnostics={runnable:J,programLog:B,vertexShader:{log:H,prefix:m},fragmentShader:{log:W,prefix:p}})}r.deleteShader(T),r.deleteShader(A),I=new Xr(r,x),w=xb(r,x)}let I;this.getUniforms=function(){return I===void 0&&E(this),I};let w;this.getAttributes=function(){return w===void 0&&E(this),w};let _=t.rendererExtensionParallelShaderCompile===!1;return this.isReady=function(){return _===!1&&(_=r.getProgramParameter(x,lb)),_},this.destroy=function(){i.releaseStatesOfProgram(this),r.deleteProgram(x),this.program=void 0},this.type=t.shaderType,this.name=t.shaderName,this.id=cb++,this.cacheKey=e,this.usedTimes=1,this.program=x,this.vertexShader=T,this.fragmentShader=A,this}var Cb=0,Eu=class{constructor(){this.shaderCache=new Map,this.materialCache=new Map}update(e){let t=e.vertexShader,i=e.fragmentShader,r=this._getShaderStage(t),s=this._getShaderStage(i),o=this._getShaderCacheForMaterial(e);return o.has(r)===!1&&(o.add(r),r.usedTimes++),o.has(s)===!1&&(o.add(s),s.usedTimes++),this}remove(e){let t=this.materialCache.get(e);for(let i of t)i.usedTimes--,i.usedTimes===0&&this.shaderCache.delete(i.code);return this.materialCache.delete(e),this}getVertexShaderID(e){return this._getShaderStage(e.vertexShader).id}getFragmentShaderID(e){return this._getShaderStage(e.fragmentShader).id}dispose(){this.shaderCache.clear(),this.materialCache.clear()}_getShaderCacheForMaterial(e){let t=this.materialCache,i=t.get(e);return i===void 0&&(i=new Set,t.set(e,i)),i}_getShaderStage(e){let t=this.shaderCache,i=t.get(e);return i===void 0&&(i=new Au(e),t.set(e,i)),i}},Au=class{constructor(e){this.id=Cb++,this.code=e,this.usedTimes=0}};function Pb(n,e,t,i,r,s,o){let a=new Fs,l=new Eu,c=new Set,u=[],h=r.logarithmicDepthBuffer,d=r.vertexTextures,f=r.precision,g={MeshDepthMaterial:"depth",MeshDistanceMaterial:"distanceRGBA",MeshNormalMaterial:"normal",MeshBasicMaterial:"basic",MeshLambertMaterial:"lambert",MeshPhongMaterial:"phong",MeshToonMaterial:"toon",MeshStandardMaterial:"physical",MeshPhysicalMaterial:"physical",MeshMatcapMaterial:"matcap",LineBasicMaterial:"basic",LineDashedMaterial:"dashed",PointsMaterial:"points",ShadowMaterial:"shadow",SpriteMaterial:"sprite"};function x(w){return c.add(w),w===0?"uv":`uv${w}`}function m(w,_,P,B,H){let W=B.fog,J=H.geometry,q=w.isMeshStandardMaterial?B.environment:null,ne=(w.isMeshStandardMaterial?t:e).get(w.envMap||q),$=ne&&ne.mapping===Ra?ne.image.height:null,fe=g[w.type];w.precision!==null&&(f=r.getMaxPrecision(w.precision),f!==w.precision&&console.warn("THREE.WebGLProgram.getParameters:",w.precision,"not supported, using",f,"instead."));let we=J.morphAttributes.position||J.morphAttributes.normal||J.morphAttributes.color,Ce=we!==void 0?we.length:0,Ue=0;J.morphAttributes.position!==void 0&&(Ue=1),J.morphAttributes.normal!==void 0&&(Ue=2),J.morphAttributes.color!==void 0&&(Ue=3);let ze,j,ie,Me;if(fe){let st=Kt[fe];ze=st.vertexShader,j=st.fragmentShader}else ze=w.vertexShader,j=w.fragmentShader,l.update(w),ie=l.getVertexShaderID(w),Me=l.getFragmentShaderID(w);let se=n.getRenderTarget(),Pe=n.state.buffers.depth.getReversed(),ke=H.isInstancedMesh===!0,He=H.isBatchedMesh===!0,nt=!!w.map,te=!!w.matcap,ce=!!ne,L=!!w.aoMap,Ne=!!w.lightMap,re=!!w.bumpMap,Re=!!w.normalMap,he=!!w.displacementMap,Ve=!!w.emissiveMap,Te=!!w.metalnessMap,R=!!w.roughnessMap,v=w.anisotropy>0,G=w.clearcoat>0,D=w.dispersion>0,V=w.iridescence>0,Z=w.sheen>0,le=w.transmission>0,oe=v&&!!w.anisotropyMap,ge=G&&!!w.clearcoatMap,Be=G&&!!w.clearcoatNormalMap,Q=G&&!!w.clearcoatRoughnessMap,xe=V&&!!w.iridescenceMap,Ie=V&&!!w.iridescenceThicknessMap,ae=Z&&!!w.sheenColorMap,_e=Z&&!!w.sheenRoughnessMap,We=!!w.specularMap,Xe=!!w.specularColorMap,Je=!!w.specularIntensityMap,U=le&&!!w.transmissionMap,ye=le&&!!w.thicknessMap,K=!!w.gradientMap,ee=!!w.alphaMap,pe=w.alphaTest>0,Ae=!!w.alphaHash,je=!!w.extensions,vt=wi;w.toneMapped&&(se===null||se.isXRRenderTarget===!0)&&(vt=n.toneMapping);let wt={shaderID:fe,shaderType:w.type,shaderName:w.name,vertexShader:ze,fragmentShader:j,defines:w.defines,customVertexShaderID:ie,customFragmentShaderID:Me,isRawShaderMaterial:w.isRawShaderMaterial===!0,glslVersion:w.glslVersion,precision:f,batching:He,batchingColor:He&&H._colorsTexture!==null,instancing:ke,instancingColor:ke&&H.instanceColor!==null,instancingMorph:ke&&H.morphTexture!==null,supportsVertexTextures:d,outputColorSpace:se===null?n.outputColorSpace:se.isXRRenderTarget===!0?se.texture.colorSpace:es,alphaToCoverage:!!w.alphaToCoverage,map:nt,matcap:te,envMap:ce,envMapMode:ce&&ne.mapping,envMapCubeUVHeight:$,aoMap:L,lightMap:Ne,bumpMap:re,normalMap:Re,displacementMap:d&&he,emissiveMap:Ve,normalMapObjectSpace:Re&&w.normalMapType===Nx,normalMapTangentSpace:Re&&w.normalMapType===fp,metalnessMap:Te,roughnessMap:R,anisotropy:v,anisotropyMap:oe,clearcoat:G,clearcoatMap:ge,clearcoatNormalMap:Be,clearcoatRoughnessMap:Q,dispersion:D,iridescence:V,iridescenceMap:xe,iridescenceThicknessMap:Ie,sheen:Z,sheenColorMap:ae,sheenRoughnessMap:_e,specularMap:We,specularColorMap:Xe,specularIntensityMap:Je,transmission:le,transmissionMap:U,thicknessMap:ye,gradientMap:K,opaque:w.transparent===!1&&w.blending===Vr&&w.alphaToCoverage===!1,alphaMap:ee,alphaTest:pe,alphaHash:Ae,combine:w.combine,mapUv:nt&&x(w.map.channel),aoMapUv:L&&x(w.aoMap.channel),lightMapUv:Ne&&x(w.lightMap.channel),bumpMapUv:re&&x(w.bumpMap.channel),normalMapUv:Re&&x(w.normalMap.channel),displacementMapUv:he&&x(w.displacementMap.channel),emissiveMapUv:Ve&&x(w.emissiveMap.channel),metalnessMapUv:Te&&x(w.metalnessMap.channel),roughnessMapUv:R&&x(w.roughnessMap.channel),anisotropyMapUv:oe&&x(w.anisotropyMap.channel),clearcoatMapUv:ge&&x(w.clearcoatMap.channel),clearcoatNormalMapUv:Be&&x(w.clearcoatNormalMap.channel),clearcoatRoughnessMapUv:Q&&x(w.clearcoatRoughnessMap.channel),iridescenceMapUv:xe&&x(w.iridescenceMap.channel),iridescenceThicknessMapUv:Ie&&x(w.iridescenceThicknessMap.channel),sheenColorMapUv:ae&&x(w.sheenColorMap.channel),sheenRoughnessMapUv:_e&&x(w.sheenRoughnessMap.channel),specularMapUv:We&&x(w.specularMap.channel),specularColorMapUv:Xe&&x(w.specularColorMap.channel),specularIntensityMapUv:Je&&x(w.specularIntensityMap.channel),transmissionMapUv:U&&x(w.transmissionMap.channel),thicknessMapUv:ye&&x(w.thicknessMap.channel),alphaMapUv:ee&&x(w.alphaMap.channel),vertexTangents:!!J.attributes.tangent&&(Re||v),vertexColors:w.vertexColors,vertexAlphas:w.vertexColors===!0&&!!J.attributes.color&&J.attributes.color.itemSize===4,pointsUvs:H.isPoints===!0&&!!J.attributes.uv&&(nt||ee),fog:!!W,useFog:w.fog===!0,fogExp2:!!W&&W.isFogExp2,flatShading:w.flatShading===!0,sizeAttenuation:w.sizeAttenuation===!0,logarithmicDepthBuffer:h,reverseDepthBuffer:Pe,skinning:H.isSkinnedMesh===!0,morphTargets:J.morphAttributes.position!==void 0,morphNormals:J.morphAttributes.normal!==void 0,morphColors:J.morphAttributes.color!==void 0,morphTargetsCount:Ce,morphTextureStride:Ue,numDirLights:_.directional.length,numPointLights:_.point.length,numSpotLights:_.spot.length,numSpotLightMaps:_.spotLightMap.length,numRectAreaLights:_.rectArea.length,numHemiLights:_.hemi.length,numDirLightShadows:_.directionalShadowMap.length,numPointLightShadows:_.pointShadowMap.length,numSpotLightShadows:_.spotShadowMap.length,numSpotLightShadowsWithMaps:_.numSpotLightShadowsWithMaps,numLightProbes:_.numLightProbes,numClippingPlanes:o.numPlanes,numClipIntersection:o.numIntersection,dithering:w.dithering,shadowMapEnabled:n.shadowMap.enabled&&P.length>0,shadowMapType:n.shadowMap.type,toneMapping:vt,decodeVideoTexture:nt&&w.map.isVideoTexture===!0&&ct.getTransfer(w.map.colorSpace)===xt,decodeVideoTextureEmissive:Ve&&w.emissiveMap.isVideoTexture===!0&&ct.getTransfer(w.emissiveMap.colorSpace)===xt,premultipliedAlpha:w.premultipliedAlpha,doubleSided:w.side===ii,flipSided:w.side===sn,useDepthPacking:w.depthPacking>=0,depthPacking:w.depthPacking||0,index0AttributeName:w.index0AttributeName,extensionClipCullDistance:je&&w.extensions.clipCullDistance===!0&&i.has("WEBGL_clip_cull_distance"),extensionMultiDraw:(je&&w.extensions.multiDraw===!0||He)&&i.has("WEBGL_multi_draw"),rendererExtensionParallelShaderCompile:i.has("KHR_parallel_shader_compile"),customProgramCacheKey:w.customProgramCacheKey()};return wt.vertexUv1s=c.has(1),wt.vertexUv2s=c.has(2),wt.vertexUv3s=c.has(3),c.clear(),wt}function p(w){let _=[];if(w.shaderID?_.push(w.shaderID):(_.push(w.customVertexShaderID),_.push(w.customFragmentShaderID)),w.defines!==void 0)for(let P in w.defines)_.push(P),_.push(w.defines[P]);return w.isRawShaderMaterial===!1&&(C(_,w),S(_,w),_.push(n.outputColorSpace)),_.push(w.customProgramCacheKey),_.join()}function C(w,_){w.push(_.precision),w.push(_.outputColorSpace),w.push(_.envMapMode),w.push(_.envMapCubeUVHeight),w.push(_.mapUv),w.push(_.alphaMapUv),w.push(_.lightMapUv),w.push(_.aoMapUv),w.push(_.bumpMapUv),w.push(_.normalMapUv),w.push(_.displacementMapUv),w.push(_.emissiveMapUv),w.push(_.metalnessMapUv),w.push(_.roughnessMapUv),w.push(_.anisotropyMapUv),w.push(_.clearcoatMapUv),w.push(_.clearcoatNormalMapUv),w.push(_.clearcoatRoughnessMapUv),w.push(_.iridescenceMapUv),w.push(_.iridescenceThicknessMapUv),w.push(_.sheenColorMapUv),w.push(_.sheenRoughnessMapUv),w.push(_.specularMapUv),w.push(_.specularColorMapUv),w.push(_.specularIntensityMapUv),w.push(_.transmissionMapUv),w.push(_.thicknessMapUv),w.push(_.combine),w.push(_.fogExp2),w.push(_.sizeAttenuation),w.push(_.morphTargetsCount),w.push(_.morphAttributeCount),w.push(_.numDirLights),w.push(_.numPointLights),w.push(_.numSpotLights),w.push(_.numSpotLightMaps),w.push(_.numHemiLights),w.push(_.numRectAreaLights),w.push(_.numDirLightShadows),w.push(_.numPointLightShadows),w.push(_.numSpotLightShadows),w.push(_.numSpotLightShadowsWithMaps),w.push(_.numLightProbes),w.push(_.shadowMapType),w.push(_.toneMapping),w.push(_.numClippingPlanes),w.push(_.numClipIntersection),w.push(_.depthPacking)}function S(w,_){a.disableAll(),_.supportsVertexTextures&&a.enable(0),_.instancing&&a.enable(1),_.instancingColor&&a.enable(2),_.instancingMorph&&a.enable(3),_.matcap&&a.enable(4),_.envMap&&a.enable(5),_.normalMapObjectSpace&&a.enable(6),_.normalMapTangentSpace&&a.enable(7),_.clearcoat&&a.enable(8),_.iridescence&&a.enable(9),_.alphaTest&&a.enable(10),_.vertexColors&&a.enable(11),_.vertexAlphas&&a.enable(12),_.vertexUv1s&&a.enable(13),_.vertexUv2s&&a.enable(14),_.vertexUv3s&&a.enable(15),_.vertexTangents&&a.enable(16),_.anisotropy&&a.enable(17),_.alphaHash&&a.enable(18),_.batching&&a.enable(19),_.dispersion&&a.enable(20),_.batchingColor&&a.enable(21),w.push(a.mask),a.disableAll(),_.fog&&a.enable(0),_.useFog&&a.enable(1),_.flatShading&&a.enable(2),_.logarithmicDepthBuffer&&a.enable(3),_.reverseDepthBuffer&&a.enable(4),_.skinning&&a.enable(5),_.morphTargets&&a.enable(6),_.morphNormals&&a.enable(7),_.morphColors&&a.enable(8),_.premultipliedAlpha&&a.enable(9),_.shadowMapEnabled&&a.enable(10),_.doubleSided&&a.enable(11),_.flipSided&&a.enable(12),_.useDepthPacking&&a.enable(13),_.dithering&&a.enable(14),_.transmission&&a.enable(15),_.sheen&&a.enable(16),_.opaque&&a.enable(17),_.pointsUvs&&a.enable(18),_.decodeVideoTexture&&a.enable(19),_.decodeVideoTextureEmissive&&a.enable(20),_.alphaToCoverage&&a.enable(21),w.push(a.mask)}function y(w){let _=g[w.type],P;if(_){let B=Kt[_];P=Pa.clone(B.uniforms)}else P=w.uniforms;return P}function T(w,_){let P;for(let B=0,H=u.length;B<H;B++){let W=u[B];if(W.cacheKey===_){P=W,++P.usedTimes;break}}return P===void 0&&(P=new Rb(n,_,w,s),u.push(P)),P}function A(w){if(--w.usedTimes===0){let _=u.indexOf(w);u[_]=u[u.length-1],u.pop(),w.destroy()}}function E(w){l.remove(w)}function I(){l.dispose()}return{getParameters:m,getProgramCacheKey:p,getUniforms:y,acquireProgram:T,releaseProgram:A,releaseShaderCache:E,programs:u,dispose:I}}function Ib(){let n=new WeakMap;function e(o){return n.has(o)}function t(o){let a=n.get(o);return a===void 0&&(a={},n.set(o,a)),a}function i(o){n.delete(o)}function r(o,a,l){n.get(o)[a]=l}function s(){n=new WeakMap}return{has:e,get:t,remove:i,update:r,dispose:s}}function Lb(n,e){return n.groupOrder!==e.groupOrder?n.groupOrder-e.groupOrder:n.renderOrder!==e.renderOrder?n.renderOrder-e.renderOrder:n.material.id!==e.material.id?n.material.id-e.material.id:n.z!==e.z?n.z-e.z:n.id-e.id}function Uf(n,e){return n.groupOrder!==e.groupOrder?n.groupOrder-e.groupOrder:n.renderOrder!==e.renderOrder?n.renderOrder-e.renderOrder:n.z!==e.z?e.z-n.z:n.id-e.id}function Ff(){let n=[],e=0,t=[],i=[],r=[];function s(){e=0,t.length=0,i.length=0,r.length=0}function o(h,d,f,g,x,m){let p=n[e];return p===void 0?(p={id:h.id,object:h,geometry:d,material:f,groupOrder:g,renderOrder:h.renderOrder,z:x,group:m},n[e]=p):(p.id=h.id,p.object=h,p.geometry=d,p.material=f,p.groupOrder=g,p.renderOrder=h.renderOrder,p.z=x,p.group=m),e++,p}function a(h,d,f,g,x,m){let p=o(h,d,f,g,x,m);f.transmission>0?i.push(p):f.transparent===!0?r.push(p):t.push(p)}function l(h,d,f,g,x,m){let p=o(h,d,f,g,x,m);f.transmission>0?i.unshift(p):f.transparent===!0?r.unshift(p):t.unshift(p)}function c(h,d){t.length>1&&t.sort(h||Lb),i.length>1&&i.sort(d||Uf),r.length>1&&r.sort(d||Uf)}function u(){for(let h=e,d=n.length;h<d;h++){let f=n[h];if(f.id===null)break;f.id=null,f.object=null,f.geometry=null,f.material=null,f.group=null}}return{opaque:t,transmissive:i,transparent:r,init:s,push:a,unshift:l,finish:u,sort:c}}function Db(){let n=new WeakMap;function e(i,r){let s=n.get(i),o;return s===void 0?(o=new Ff,n.set(i,[o])):r>=s.length?(o=new Ff,s.push(o)):o=s[r],o}function t(){n=new WeakMap}return{get:e,dispose:t}}function Nb(){let n={};return{get:function(e){if(n[e.id]!==void 0)return n[e.id];let t;switch(e.type){case"DirectionalLight":t={direction:new F,color:new Qe};break;case"SpotLight":t={position:new F,direction:new F,color:new Qe,distance:0,coneCos:0,penumbraCos:0,decay:0};break;case"PointLight":t={position:new F,color:new Qe,distance:0,decay:0};break;case"HemisphereLight":t={direction:new F,skyColor:new Qe,groundColor:new Qe};break;case"RectAreaLight":t={color:new Qe,position:new F,halfWidth:new F,halfHeight:new F};break}return n[e.id]=t,t}}}function Ub(){let n={};return{get:function(e){if(n[e.id]!==void 0)return n[e.id];let t;switch(e.type){case"DirectionalLight":t={shadowIntensity:1,shadowBias:0,shadowNormalBias:0,shadowRadius:1,shadowMapSize:new Se};break;case"SpotLight":t={shadowIntensity:1,shadowBias:0,shadowNormalBias:0,shadowRadius:1,shadowMapSize:new Se};break;case"PointLight":t={shadowIntensity:1,shadowBias:0,shadowNormalBias:0,shadowRadius:1,shadowMapSize:new Se,shadowCameraNear:1,shadowCameraFar:1e3};break}return n[e.id]=t,t}}}var Fb=0;function Ob(n,e){return(e.castShadow?2:0)-(n.castShadow?2:0)+(e.map?1:0)-(n.map?1:0)}function kb(n){let e=new Nb,t=Ub(),i={version:0,hash:{directionalLength:-1,pointLength:-1,spotLength:-1,rectAreaLength:-1,hemiLength:-1,numDirectionalShadows:-1,numPointShadows:-1,numSpotShadows:-1,numSpotMaps:-1,numLightProbes:-1},ambient:[0,0,0],probe:[],directional:[],directionalShadow:[],directionalShadowMap:[],directionalShadowMatrix:[],spot:[],spotLightMap:[],spotShadow:[],spotShadowMap:[],spotLightMatrix:[],rectArea:[],rectAreaLTC1:null,rectAreaLTC2:null,point:[],pointShadow:[],pointShadowMap:[],pointShadowMatrix:[],hemi:[],numSpotLightShadowsWithMaps:0,numLightProbes:0};for(let c=0;c<9;c++)i.probe.push(new F);let r=new F,s=new at,o=new at;function a(c){let u=0,h=0,d=0;for(let w=0;w<9;w++)i.probe[w].set(0,0,0);let f=0,g=0,x=0,m=0,p=0,C=0,S=0,y=0,T=0,A=0,E=0;c.sort(Ob);for(let w=0,_=c.length;w<_;w++){let P=c[w],B=P.color,H=P.intensity,W=P.distance,J=P.shadow&&P.shadow.map?P.shadow.map.texture:null;if(P.isAmbientLight)u+=B.r*H,h+=B.g*H,d+=B.b*H;else if(P.isLightProbe){for(let q=0;q<9;q++)i.probe[q].addScaledVector(P.sh.coefficients[q],H);E++}else if(P.isDirectionalLight){let q=e.get(P);if(q.color.copy(P.color).multiplyScalar(P.intensity),P.castShadow){let ne=P.shadow,$=t.get(P);$.shadowIntensity=ne.intensity,$.shadowBias=ne.bias,$.shadowNormalBias=ne.normalBias,$.shadowRadius=ne.radius,$.shadowMapSize=ne.mapSize,i.directionalShadow[f]=$,i.directionalShadowMap[f]=J,i.directionalShadowMatrix[f]=P.shadow.matrix,C++}i.directional[f]=q,f++}else if(P.isSpotLight){let q=e.get(P);q.position.setFromMatrixPosition(P.matrixWorld),q.color.copy(B).multiplyScalar(H),q.distance=W,q.coneCos=Math.cos(P.angle),q.penumbraCos=Math.cos(P.angle*(1-P.penumbra)),q.decay=P.decay,i.spot[x]=q;let ne=P.shadow;if(P.map&&(i.spotLightMap[T]=P.map,T++,ne.updateMatrices(P),P.castShadow&&A++),i.spotLightMatrix[x]=ne.matrix,P.castShadow){let $=t.get(P);$.shadowIntensity=ne.intensity,$.shadowBias=ne.bias,$.shadowNormalBias=ne.normalBias,$.shadowRadius=ne.radius,$.shadowMapSize=ne.mapSize,i.spotShadow[x]=$,i.spotShadowMap[x]=J,y++}x++}else if(P.isRectAreaLight){let q=e.get(P);q.color.copy(B).multiplyScalar(H),q.halfWidth.set(P.width*.5,0,0),q.halfHeight.set(0,P.height*.5,0),i.rectArea[m]=q,m++}else if(P.isPointLight){let q=e.get(P);if(q.color.copy(P.color).multiplyScalar(P.intensity),q.distance=P.distance,q.decay=P.decay,P.castShadow){let ne=P.shadow,$=t.get(P);$.shadowIntensity=ne.intensity,$.shadowBias=ne.bias,$.shadowNormalBias=ne.normalBias,$.shadowRadius=ne.radius,$.shadowMapSize=ne.mapSize,$.shadowCameraNear=ne.camera.near,$.shadowCameraFar=ne.camera.far,i.pointShadow[g]=$,i.pointShadowMap[g]=J,i.pointShadowMatrix[g]=P.shadow.matrix,S++}i.point[g]=q,g++}else if(P.isHemisphereLight){let q=e.get(P);q.skyColor.copy(P.color).multiplyScalar(H),q.groundColor.copy(P.groundColor).multiplyScalar(H),i.hemi[p]=q,p++}}m>0&&(n.has("OES_texture_float_linear")===!0?(i.rectAreaLTC1=be.LTC_FLOAT_1,i.rectAreaLTC2=be.LTC_FLOAT_2):(i.rectAreaLTC1=be.LTC_HALF_1,i.rectAreaLTC2=be.LTC_HALF_2)),i.ambient[0]=u,i.ambient[1]=h,i.ambient[2]=d;let I=i.hash;(I.directionalLength!==f||I.pointLength!==g||I.spotLength!==x||I.rectAreaLength!==m||I.hemiLength!==p||I.numDirectionalShadows!==C||I.numPointShadows!==S||I.numSpotShadows!==y||I.numSpotMaps!==T||I.numLightProbes!==E)&&(i.directional.length=f,i.spot.length=x,i.rectArea.length=m,i.point.length=g,i.hemi.length=p,i.directionalShadow.length=C,i.directionalShadowMap.length=C,i.pointShadow.length=S,i.pointShadowMap.length=S,i.spotShadow.length=y,i.spotShadowMap.length=y,i.directionalShadowMatrix.length=C,i.pointShadowMatrix.length=S,i.spotLightMatrix.length=y+T-A,i.spotLightMap.length=T,i.numSpotLightShadowsWithMaps=A,i.numLightProbes=E,I.directionalLength=f,I.pointLength=g,I.spotLength=x,I.rectAreaLength=m,I.hemiLength=p,I.numDirectionalShadows=C,I.numPointShadows=S,I.numSpotShadows=y,I.numSpotMaps=T,I.numLightProbes=E,i.version=Fb++)}function l(c,u){let h=0,d=0,f=0,g=0,x=0,m=u.matrixWorldInverse;for(let p=0,C=c.length;p<C;p++){let S=c[p];if(S.isDirectionalLight){let y=i.directional[h];y.direction.setFromMatrixPosition(S.matrixWorld),r.setFromMatrixPosition(S.target.matrixWorld),y.direction.sub(r),y.direction.transformDirection(m),h++}else if(S.isSpotLight){let y=i.spot[f];y.position.setFromMatrixPosition(S.matrixWorld),y.position.applyMatrix4(m),y.direction.setFromMatrixPosition(S.matrixWorld),r.setFromMatrixPosition(S.target.matrixWorld),y.direction.sub(r),y.direction.transformDirection(m),f++}else if(S.isRectAreaLight){let y=i.rectArea[g];y.position.setFromMatrixPosition(S.matrixWorld),y.position.applyMatrix4(m),o.identity(),s.copy(S.matrixWorld),s.premultiply(m),o.extractRotation(s),y.halfWidth.set(S.width*.5,0,0),y.halfHeight.set(0,S.height*.5,0),y.halfWidth.applyMatrix4(o),y.halfHeight.applyMatrix4(o),g++}else if(S.isPointLight){let y=i.point[d];y.position.setFromMatrixPosition(S.matrixWorld),y.position.applyMatrix4(m),d++}else if(S.isHemisphereLight){let y=i.hemi[x];y.direction.setFromMatrixPosition(S.matrixWorld),y.direction.transformDirection(m),x++}}}return{setup:a,setupView:l,state:i}}function Of(n){let e=new kb(n),t=[],i=[];function r(u){c.camera=u,t.length=0,i.length=0}function s(u){t.push(u)}function o(u){i.push(u)}function a(){e.setup(t)}function l(u){e.setupView(t,u)}let c={lightsArray:t,shadowsArray:i,camera:null,lights:e,transmissionRenderTarget:{}};return{init:r,state:c,setupLights:a,setupLightsView:l,pushLight:s,pushShadow:o}}function Bb(n){let e=new WeakMap;function t(r,s=0){let o=e.get(r),a;return o===void 0?(a=new Of(n),e.set(r,[a])):s>=o.length?(a=new Of(n),o.push(a)):a=o[s],a}function i(){e=new WeakMap}return{get:t,dispose:i}}var Tu=class extends Ti{static get type(){return"MeshDepthMaterial"}constructor(e){super(),this.isMeshDepthMaterial=!0,this.depthPacking=Lx,this.map=null,this.alphaMap=null,this.displacementMap=null,this.displacementScale=1,this.displacementBias=0,this.wireframe=!1,this.wireframeLinewidth=1,this.setValues(e)}copy(e){return super.copy(e),this.depthPacking=e.depthPacking,this.map=e.map,this.alphaMap=e.alphaMap,this.displacementMap=e.displacementMap,this.displacementScale=e.displacementScale,this.displacementBias=e.displacementBias,this.wireframe=e.wireframe,this.wireframeLinewidth=e.wireframeLinewidth,this}},Ru=class extends Ti{static get type(){return"MeshDistanceMaterial"}constructor(e){super(),this.isMeshDistanceMaterial=!0,this.map=null,this.alphaMap=null,this.displacementMap=null,this.displacementScale=1,this.displacementBias=0,this.setValues(e)}copy(e){return super.copy(e),this.map=e.map,this.alphaMap=e.alphaMap,this.displacementMap=e.displacementMap,this.displacementScale=e.displacementScale,this.displacementBias=e.displacementBias,this}},zb=`void main() {
	gl_Position = vec4( position, 1.0 );
}`,Hb=`uniform sampler2D shadow_pass;
uniform vec2 resolution;
uniform float radius;
#include <packing>
void main() {
	const float samples = float( VSM_SAMPLES );
	float mean = 0.0;
	float squared_mean = 0.0;
	float uvStride = samples <= 1.0 ? 0.0 : 2.0 / ( samples - 1.0 );
	float uvStart = samples <= 1.0 ? 0.0 : - 1.0;
	for ( float i = 0.0; i < samples; i ++ ) {
		float uvOffset = uvStart + i * uvStride;
		#ifdef HORIZONTAL_PASS
			vec2 distribution = unpackRGBATo2Half( texture2D( shadow_pass, ( gl_FragCoord.xy + vec2( uvOffset, 0.0 ) * radius ) / resolution ) );
			mean += distribution.x;
			squared_mean += distribution.y * distribution.y + distribution.x * distribution.x;
		#else
			float depth = unpackRGBAToDepth( texture2D( shadow_pass, ( gl_FragCoord.xy + vec2( 0.0, uvOffset ) * radius ) / resolution ) );
			mean += depth;
			squared_mean += depth * depth;
		#endif
	}
	mean = mean / samples;
	squared_mean = squared_mean / samples;
	float std_dev = sqrt( squared_mean - mean * mean );
	gl_FragColor = pack2HalfToRGBA( vec2( mean, std_dev ) );
}`;function Vb(n,e,t){let i=new Os,r=new Se,s=new Se,o=new yt,a=new Tu({depthPacking:Dx}),l=new Ru,c={},u=t.maxTextureSize,h={[Ei]:sn,[sn]:Ei,[ii]:ii},d=new _n({defines:{VSM_SAMPLES:8},uniforms:{shadow_pass:{value:null},resolution:{value:new Se},radius:{value:4}},vertexShader:zb,fragmentShader:Hb}),f=d.clone();f.defines.HORIZONTAL_PASS=1;let g=new Jt;g.setAttribute("position",new on(new Float32Array([-1,-1,.5,3,-1,.5,-1,3,.5]),3));let x=new Ot(g,d),m=this;this.enabled=!1,this.autoUpdate=!0,this.needsUpdate=!1,this.type=tp;let p=this.type;this.render=function(A,E,I){if(m.enabled===!1||m.autoUpdate===!1&&m.needsUpdate===!1||A.length===0)return;let w=n.getRenderTarget(),_=n.getActiveCubeFace(),P=n.getActiveMipmapLevel(),B=n.state;B.setBlending(Si),B.buffers.color.setClear(1,1,1,1),B.buffers.depth.setTest(!0),B.setScissorTest(!1);let H=p!==ti&&this.type===ti,W=p===ti&&this.type!==ti;for(let J=0,q=A.length;J<q;J++){let ne=A[J],$=ne.shadow;if($===void 0){console.warn("THREE.WebGLShadowMap:",ne,"has no shadow.");continue}if($.autoUpdate===!1&&$.needsUpdate===!1)continue;r.copy($.mapSize);let fe=$.getFrameExtents();if(r.multiply(fe),s.copy($.mapSize),(r.x>u||r.y>u)&&(r.x>u&&(s.x=Math.floor(u/fe.x),r.x=s.x*fe.x,$.mapSize.x=s.x),r.y>u&&(s.y=Math.floor(u/fe.y),r.y=s.y*fe.y,$.mapSize.y=s.y)),$.map===null||H===!0||W===!0){let Ce=this.type!==ti?{minFilter:fn,magFilter:fn}:{};$.map!==null&&$.map.dispose(),$.map=new ai(r.x,r.y,Ce),$.map.texture.name=ne.name+".shadowMap",$.camera.updateProjectionMatrix()}n.setRenderTarget($.map),n.clear();let we=$.getViewportCount();for(let Ce=0;Ce<we;Ce++){let Ue=$.getViewport(Ce);o.set(s.x*Ue.x,s.y*Ue.y,s.x*Ue.z,s.y*Ue.w),B.viewport(o),$.updateMatrices(ne,Ce),i=$.getFrustum(),y(E,I,$.camera,ne,this.type)}$.isPointLightShadow!==!0&&this.type===ti&&C($,I),$.needsUpdate=!1}p=this.type,m.needsUpdate=!1,n.setRenderTarget(w,_,P)};function C(A,E){let I=e.update(x);d.defines.VSM_SAMPLES!==A.blurSamples&&(d.defines.VSM_SAMPLES=A.blurSamples,f.defines.VSM_SAMPLES=A.blurSamples,d.needsUpdate=!0,f.needsUpdate=!0),A.mapPass===null&&(A.mapPass=new ai(r.x,r.y)),d.uniforms.shadow_pass.value=A.map.texture,d.uniforms.resolution.value=A.mapSize,d.uniforms.radius.value=A.radius,n.setRenderTarget(A.mapPass),n.clear(),n.renderBufferDirect(E,null,I,d,x,null),f.uniforms.shadow_pass.value=A.mapPass.texture,f.uniforms.resolution.value=A.mapSize,f.uniforms.radius.value=A.radius,n.setRenderTarget(A.map),n.clear(),n.renderBufferDirect(E,null,I,f,x,null)}function S(A,E,I,w){let _=null,P=I.isPointLight===!0?A.customDistanceMaterial:A.customDepthMaterial;if(P!==void 0)_=P;else if(_=I.isPointLight===!0?l:a,n.localClippingEnabled&&E.clipShadows===!0&&Array.isArray(E.clippingPlanes)&&E.clippingPlanes.length!==0||E.displacementMap&&E.displacementScale!==0||E.alphaMap&&E.alphaTest>0||E.map&&E.alphaTest>0){let B=_.uuid,H=E.uuid,W=c[B];W===void 0&&(W={},c[B]=W);let J=W[H];J===void 0&&(J=_.clone(),W[H]=J,E.addEventListener("dispose",T)),_=J}if(_.visible=E.visible,_.wireframe=E.wireframe,w===ti?_.side=E.shadowSide!==null?E.shadowSide:E.side:_.side=E.shadowSide!==null?E.shadowSide:h[E.side],_.alphaMap=E.alphaMap,_.alphaTest=E.alphaTest,_.map=E.map,_.clipShadows=E.clipShadows,_.clippingPlanes=E.clippingPlanes,_.clipIntersection=E.clipIntersection,_.displacementMap=E.displacementMap,_.displacementScale=E.displacementScale,_.displacementBias=E.displacementBias,_.wireframeLinewidth=E.wireframeLinewidth,_.linewidth=E.linewidth,I.isPointLight===!0&&_.isMeshDistanceMaterial===!0){let B=n.properties.get(_);B.light=I}return _}function y(A,E,I,w,_){if(A.visible===!1)return;if(A.layers.test(E.layers)&&(A.isMesh||A.isLine||A.isPoints)&&(A.castShadow||A.receiveShadow&&_===ti)&&(!A.frustumCulled||i.intersectsObject(A))){A.modelViewMatrix.multiplyMatrices(I.matrixWorldInverse,A.matrixWorld);let H=e.update(A),W=A.material;if(Array.isArray(W)){let J=H.groups;for(let q=0,ne=J.length;q<ne;q++){let $=J[q],fe=W[$.materialIndex];if(fe&&fe.visible){let we=S(A,fe,w,_);A.onBeforeShadow(n,A,E,I,H,we,$),n.renderBufferDirect(I,null,H,we,A,$),A.onAfterShadow(n,A,E,I,H,we,$)}}}else if(W.visible){let J=S(A,W,w,_);A.onBeforeShadow(n,A,E,I,H,J,null),n.renderBufferDirect(I,null,H,J,A,null),A.onAfterShadow(n,A,E,I,H,J,null)}}let B=A.children;for(let H=0,W=B.length;H<W;H++)y(B[H],E,I,w,_)}function T(A){A.target.removeEventListener("dispose",T);for(let I in c){let w=c[I],_=A.target.uuid;_ in w&&(w[_].dispose(),delete w[_])}}}var Gb={[Ic]:Lc,[Dc]:Fc,[Nc]:Oc,[$r]:Uc,[Lc]:Ic,[Fc]:Dc,[Oc]:Nc,[Uc]:$r};function Wb(n,e){function t(){let U=!1,ye=new yt,K=null,ee=new yt(0,0,0,0);return{setMask:function(pe){K!==pe&&!U&&(n.colorMask(pe,pe,pe,pe),K=pe)},setLocked:function(pe){U=pe},setClear:function(pe,Ae,je,vt,wt){wt===!0&&(pe*=vt,Ae*=vt,je*=vt),ye.set(pe,Ae,je,vt),ee.equals(ye)===!1&&(n.clearColor(pe,Ae,je,vt),ee.copy(ye))},reset:function(){U=!1,K=null,ee.set(-1,0,0,0)}}}function i(){let U=!1,ye=!1,K=null,ee=null,pe=null;return{setReversed:function(Ae){if(ye!==Ae){let je=e.get("EXT_clip_control");ye?je.clipControlEXT(je.LOWER_LEFT_EXT,je.ZERO_TO_ONE_EXT):je.clipControlEXT(je.LOWER_LEFT_EXT,je.NEGATIVE_ONE_TO_ONE_EXT);let vt=pe;pe=null,this.setClear(vt)}ye=Ae},getReversed:function(){return ye},setTest:function(Ae){Ae?se(n.DEPTH_TEST):Pe(n.DEPTH_TEST)},setMask:function(Ae){K!==Ae&&!U&&(n.depthMask(Ae),K=Ae)},setFunc:function(Ae){if(ye&&(Ae=Gb[Ae]),ee!==Ae){switch(Ae){case Ic:n.depthFunc(n.NEVER);break;case Lc:n.depthFunc(n.ALWAYS);break;case Dc:n.depthFunc(n.LESS);break;case $r:n.depthFunc(n.LEQUAL);break;case Nc:n.depthFunc(n.EQUAL);break;case Uc:n.depthFunc(n.GEQUAL);break;case Fc:n.depthFunc(n.GREATER);break;case Oc:n.depthFunc(n.NOTEQUAL);break;default:n.depthFunc(n.LEQUAL)}ee=Ae}},setLocked:function(Ae){U=Ae},setClear:function(Ae){pe!==Ae&&(ye&&(Ae=1-Ae),n.clearDepth(Ae),pe=Ae)},reset:function(){U=!1,K=null,ee=null,pe=null,ye=!1}}}function r(){let U=!1,ye=null,K=null,ee=null,pe=null,Ae=null,je=null,vt=null,wt=null;return{setTest:function(st){U||(st?se(n.STENCIL_TEST):Pe(n.STENCIL_TEST))},setMask:function(st){ye!==st&&!U&&(n.stencilMask(st),ye=st)},setFunc:function(st,ln,bn){(K!==st||ee!==ln||pe!==bn)&&(n.stencilFunc(st,ln,bn),K=st,ee=ln,pe=bn)},setOp:function(st,ln,bn){(Ae!==st||je!==ln||vt!==bn)&&(n.stencilOp(st,ln,bn),Ae=st,je=ln,vt=bn)},setLocked:function(st){U=st},setClear:function(st){wt!==st&&(n.clearStencil(st),wt=st)},reset:function(){U=!1,ye=null,K=null,ee=null,pe=null,Ae=null,je=null,vt=null,wt=null}}}let s=new t,o=new i,a=new r,l=new WeakMap,c=new WeakMap,u={},h={},d=new WeakMap,f=[],g=null,x=!1,m=null,p=null,C=null,S=null,y=null,T=null,A=null,E=new Qe(0,0,0),I=0,w=!1,_=null,P=null,B=null,H=null,W=null,J=n.getParameter(n.MAX_COMBINED_TEXTURE_IMAGE_UNITS),q=!1,ne=0,$=n.getParameter(n.VERSION);$.indexOf("WebGL")!==-1?(ne=parseFloat(/^WebGL (\d)/.exec($)[1]),q=ne>=1):$.indexOf("OpenGL ES")!==-1&&(ne=parseFloat(/^OpenGL ES (\d)/.exec($)[1]),q=ne>=2);let fe=null,we={},Ce=n.getParameter(n.SCISSOR_BOX),Ue=n.getParameter(n.VIEWPORT),ze=new yt().fromArray(Ce),j=new yt().fromArray(Ue);function ie(U,ye,K,ee){let pe=new Uint8Array(4),Ae=n.createTexture();n.bindTexture(U,Ae),n.texParameteri(U,n.TEXTURE_MIN_FILTER,n.NEAREST),n.texParameteri(U,n.TEXTURE_MAG_FILTER,n.NEAREST);for(let je=0;je<K;je++)U===n.TEXTURE_3D||U===n.TEXTURE_2D_ARRAY?n.texImage3D(ye,0,n.RGBA,1,1,ee,0,n.RGBA,n.UNSIGNED_BYTE,pe):n.texImage2D(ye+je,0,n.RGBA,1,1,0,n.RGBA,n.UNSIGNED_BYTE,pe);return Ae}let Me={};Me[n.TEXTURE_2D]=ie(n.TEXTURE_2D,n.TEXTURE_2D,1),Me[n.TEXTURE_CUBE_MAP]=ie(n.TEXTURE_CUBE_MAP,n.TEXTURE_CUBE_MAP_POSITIVE_X,6),Me[n.TEXTURE_2D_ARRAY]=ie(n.TEXTURE_2D_ARRAY,n.TEXTURE_2D_ARRAY,1,1),Me[n.TEXTURE_3D]=ie(n.TEXTURE_3D,n.TEXTURE_3D,1,1),s.setClear(0,0,0,1),o.setClear(1),a.setClear(0),se(n.DEPTH_TEST),o.setFunc($r),re(!1),Re(kd),se(n.CULL_FACE),L(Si);function se(U){u[U]!==!0&&(n.enable(U),u[U]=!0)}function Pe(U){u[U]!==!1&&(n.disable(U),u[U]=!1)}function ke(U,ye){return h[U]!==ye?(n.bindFramebuffer(U,ye),h[U]=ye,U===n.DRAW_FRAMEBUFFER&&(h[n.FRAMEBUFFER]=ye),U===n.FRAMEBUFFER&&(h[n.DRAW_FRAMEBUFFER]=ye),!0):!1}function He(U,ye){let K=f,ee=!1;if(U){K=d.get(ye),K===void 0&&(K=[],d.set(ye,K));let pe=U.textures;if(K.length!==pe.length||K[0]!==n.COLOR_ATTACHMENT0){for(let Ae=0,je=pe.length;Ae<je;Ae++)K[Ae]=n.COLOR_ATTACHMENT0+Ae;K.length=pe.length,ee=!0}}else K[0]!==n.BACK&&(K[0]=n.BACK,ee=!0);ee&&n.drawBuffers(K)}function nt(U){return g!==U?(n.useProgram(U),g=U,!0):!1}let te={[Ji]:n.FUNC_ADD,[sx]:n.FUNC_SUBTRACT,[ox]:n.FUNC_REVERSE_SUBTRACT};te[ax]=n.MIN,te[lx]=n.MAX;let ce={[cx]:n.ZERO,[ux]:n.ONE,[hx]:n.SRC_COLOR,[Cc]:n.SRC_ALPHA,[xx]:n.SRC_ALPHA_SATURATE,[mx]:n.DST_COLOR,[fx]:n.DST_ALPHA,[dx]:n.ONE_MINUS_SRC_COLOR,[Pc]:n.ONE_MINUS_SRC_ALPHA,[gx]:n.ONE_MINUS_DST_COLOR,[px]:n.ONE_MINUS_DST_ALPHA,[yx]:n.CONSTANT_COLOR,[_x]:n.ONE_MINUS_CONSTANT_COLOR,[vx]:n.CONSTANT_ALPHA,[bx]:n.ONE_MINUS_CONSTANT_ALPHA};function L(U,ye,K,ee,pe,Ae,je,vt,wt,st){if(U===Si){x===!0&&(Pe(n.BLEND),x=!1);return}if(x===!1&&(se(n.BLEND),x=!0),U!==rx){if(U!==m||st!==w){if((p!==Ji||y!==Ji)&&(n.blendEquation(n.FUNC_ADD),p=Ji,y=Ji),st)switch(U){case Vr:n.blendFuncSeparate(n.ONE,n.ONE_MINUS_SRC_ALPHA,n.ONE,n.ONE_MINUS_SRC_ALPHA);break;case Bd:n.blendFunc(n.ONE,n.ONE);break;case zd:n.blendFuncSeparate(n.ZERO,n.ONE_MINUS_SRC_COLOR,n.ZERO,n.ONE);break;case Hd:n.blendFuncSeparate(n.ZERO,n.SRC_COLOR,n.ZERO,n.SRC_ALPHA);break;default:console.error("THREE.WebGLState: Invalid blending: ",U);break}else switch(U){case Vr:n.blendFuncSeparate(n.SRC_ALPHA,n.ONE_MINUS_SRC_ALPHA,n.ONE,n.ONE_MINUS_SRC_ALPHA);break;case Bd:n.blendFunc(n.SRC_ALPHA,n.ONE);break;case zd:n.blendFuncSeparate(n.ZERO,n.ONE_MINUS_SRC_COLOR,n.ZERO,n.ONE);break;case Hd:n.blendFunc(n.ZERO,n.SRC_COLOR);break;default:console.error("THREE.WebGLState: Invalid blending: ",U);break}C=null,S=null,T=null,A=null,E.set(0,0,0),I=0,m=U,w=st}return}pe=pe||ye,Ae=Ae||K,je=je||ee,(ye!==p||pe!==y)&&(n.blendEquationSeparate(te[ye],te[pe]),p=ye,y=pe),(K!==C||ee!==S||Ae!==T||je!==A)&&(n.blendFuncSeparate(ce[K],ce[ee],ce[Ae],ce[je]),C=K,S=ee,T=Ae,A=je),(vt.equals(E)===!1||wt!==I)&&(n.blendColor(vt.r,vt.g,vt.b,wt),E.copy(vt),I=wt),m=U,w=!1}function Ne(U,ye){U.side===ii?Pe(n.CULL_FACE):se(n.CULL_FACE);let K=U.side===sn;ye&&(K=!K),re(K),U.blending===Vr&&U.transparent===!1?L(Si):L(U.blending,U.blendEquation,U.blendSrc,U.blendDst,U.blendEquationAlpha,U.blendSrcAlpha,U.blendDstAlpha,U.blendColor,U.blendAlpha,U.premultipliedAlpha),o.setFunc(U.depthFunc),o.setTest(U.depthTest),o.setMask(U.depthWrite),s.setMask(U.colorWrite);let ee=U.stencilWrite;a.setTest(ee),ee&&(a.setMask(U.stencilWriteMask),a.setFunc(U.stencilFunc,U.stencilRef,U.stencilFuncMask),a.setOp(U.stencilFail,U.stencilZFail,U.stencilZPass)),Ve(U.polygonOffset,U.polygonOffsetFactor,U.polygonOffsetUnits),U.alphaToCoverage===!0?se(n.SAMPLE_ALPHA_TO_COVERAGE):Pe(n.SAMPLE_ALPHA_TO_COVERAGE)}function re(U){_!==U&&(U?n.frontFace(n.CW):n.frontFace(n.CCW),_=U)}function Re(U){U!==tx?(se(n.CULL_FACE),U!==P&&(U===kd?n.cullFace(n.BACK):U===nx?n.cullFace(n.FRONT):n.cullFace(n.FRONT_AND_BACK))):Pe(n.CULL_FACE),P=U}function he(U){U!==B&&(q&&n.lineWidth(U),B=U)}function Ve(U,ye,K){U?(se(n.POLYGON_OFFSET_FILL),(H!==ye||W!==K)&&(n.polygonOffset(ye,K),H=ye,W=K)):Pe(n.POLYGON_OFFSET_FILL)}function Te(U){U?se(n.SCISSOR_TEST):Pe(n.SCISSOR_TEST)}function R(U){U===void 0&&(U=n.TEXTURE0+J-1),fe!==U&&(n.activeTexture(U),fe=U)}function v(U,ye,K){K===void 0&&(fe===null?K=n.TEXTURE0+J-1:K=fe);let ee=we[K];ee===void 0&&(ee={type:void 0,texture:void 0},we[K]=ee),(ee.type!==U||ee.texture!==ye)&&(fe!==K&&(n.activeTexture(K),fe=K),n.bindTexture(U,ye||Me[U]),ee.type=U,ee.texture=ye)}function G(){let U=we[fe];U!==void 0&&U.type!==void 0&&(n.bindTexture(U.type,null),U.type=void 0,U.texture=void 0)}function D(){try{n.compressedTexImage2D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function V(){try{n.compressedTexImage3D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function Z(){try{n.texSubImage2D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function le(){try{n.texSubImage3D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function oe(){try{n.compressedTexSubImage2D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function ge(){try{n.compressedTexSubImage3D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function Be(){try{n.texStorage2D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function Q(){try{n.texStorage3D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function xe(){try{n.texImage2D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function Ie(){try{n.texImage3D.apply(n,arguments)}catch(U){console.error("THREE.WebGLState:",U)}}function ae(U){ze.equals(U)===!1&&(n.scissor(U.x,U.y,U.z,U.w),ze.copy(U))}function _e(U){j.equals(U)===!1&&(n.viewport(U.x,U.y,U.z,U.w),j.copy(U))}function We(U,ye){let K=c.get(ye);K===void 0&&(K=new WeakMap,c.set(ye,K));let ee=K.get(U);ee===void 0&&(ee=n.getUniformBlockIndex(ye,U.name),K.set(U,ee))}function Xe(U,ye){let ee=c.get(ye).get(U);l.get(ye)!==ee&&(n.uniformBlockBinding(ye,ee,U.__bindingPointIndex),l.set(ye,ee))}function Je(){n.disable(n.BLEND),n.disable(n.CULL_FACE),n.disable(n.DEPTH_TEST),n.disable(n.POLYGON_OFFSET_FILL),n.disable(n.SCISSOR_TEST),n.disable(n.STENCIL_TEST),n.disable(n.SAMPLE_ALPHA_TO_COVERAGE),n.blendEquation(n.FUNC_ADD),n.blendFunc(n.ONE,n.ZERO),n.blendFuncSeparate(n.ONE,n.ZERO,n.ONE,n.ZERO),n.blendColor(0,0,0,0),n.colorMask(!0,!0,!0,!0),n.clearColor(0,0,0,0),n.depthMask(!0),n.depthFunc(n.LESS),o.setReversed(!1),n.clearDepth(1),n.stencilMask(4294967295),n.stencilFunc(n.ALWAYS,0,4294967295),n.stencilOp(n.KEEP,n.KEEP,n.KEEP),n.clearStencil(0),n.cullFace(n.BACK),n.frontFace(n.CCW),n.polygonOffset(0,0),n.activeTexture(n.TEXTURE0),n.bindFramebuffer(n.FRAMEBUFFER,null),n.bindFramebuffer(n.DRAW_FRAMEBUFFER,null),n.bindFramebuffer(n.READ_FRAMEBUFFER,null),n.useProgram(null),n.lineWidth(1),n.scissor(0,0,n.canvas.width,n.canvas.height),n.viewport(0,0,n.canvas.width,n.canvas.height),u={},fe=null,we={},h={},d=new WeakMap,f=[],g=null,x=!1,m=null,p=null,C=null,S=null,y=null,T=null,A=null,E=new Qe(0,0,0),I=0,w=!1,_=null,P=null,B=null,H=null,W=null,ze.set(0,0,n.canvas.width,n.canvas.height),j.set(0,0,n.canvas.width,n.canvas.height),s.reset(),o.reset(),a.reset()}return{buffers:{color:s,depth:o,stencil:a},enable:se,disable:Pe,bindFramebuffer:ke,drawBuffers:He,useProgram:nt,setBlending:L,setMaterial:Ne,setFlipSided:re,setCullFace:Re,setLineWidth:he,setPolygonOffset:Ve,setScissorTest:Te,activeTexture:R,bindTexture:v,unbindTexture:G,compressedTexImage2D:D,compressedTexImage3D:V,texImage2D:xe,texImage3D:Ie,updateUBOMapping:We,uniformBlockBinding:Xe,texStorage2D:Be,texStorage3D:Q,texSubImage2D:Z,texSubImage3D:le,compressedTexSubImage2D:oe,compressedTexSubImage3D:ge,scissor:ae,viewport:_e,reset:Je}}function kf(n,e,t,i){let r=Xb(i);switch(t){case ap:return n*e;case cp:return n*e;case up:return n*e*2;case ah:return n*e/r.components*r.byteLength;case lh:return n*e/r.components*r.byteLength;case hp:return n*e*2/r.components*r.byteLength;case ch:return n*e*2/r.components*r.byteLength;case lp:return n*e*3/r.components*r.byteLength;case Ln:return n*e*4/r.components*r.byteLength;case uh:return n*e*4/r.components*r.byteLength;case Go:case Wo:return Math.floor((n+3)/4)*Math.floor((e+3)/4)*8;case Xo:case $o:return Math.floor((n+3)/4)*Math.floor((e+3)/4)*16;case Gc:case Xc:return Math.max(n,16)*Math.max(e,8)/4;case Vc:case Wc:return Math.max(n,8)*Math.max(e,8)/2;case $c:case qc:return Math.floor((n+3)/4)*Math.floor((e+3)/4)*8;case Yc:return Math.floor((n+3)/4)*Math.floor((e+3)/4)*16;case Zc:return Math.floor((n+3)/4)*Math.floor((e+3)/4)*16;case Kc:return Math.floor((n+4)/5)*Math.floor((e+3)/4)*16;case Jc:return Math.floor((n+4)/5)*Math.floor((e+4)/5)*16;case jc:return Math.floor((n+5)/6)*Math.floor((e+4)/5)*16;case Qc:return Math.floor((n+5)/6)*Math.floor((e+5)/6)*16;case eu:return Math.floor((n+7)/8)*Math.floor((e+4)/5)*16;case tu:return Math.floor((n+7)/8)*Math.floor((e+5)/6)*16;case nu:return Math.floor((n+7)/8)*Math.floor((e+7)/8)*16;case iu:return Math.floor((n+9)/10)*Math.floor((e+4)/5)*16;case ru:return Math.floor((n+9)/10)*Math.floor((e+5)/6)*16;case su:return Math.floor((n+9)/10)*Math.floor((e+7)/8)*16;case ou:return Math.floor((n+9)/10)*Math.floor((e+9)/10)*16;case au:return Math.floor((n+11)/12)*Math.floor((e+9)/10)*16;case lu:return Math.floor((n+11)/12)*Math.floor((e+11)/12)*16;case qo:case cu:case uu:return Math.ceil(n/4)*Math.ceil(e/4)*16;case dp:case hu:return Math.ceil(n/4)*Math.ceil(e/4)*8;case du:case fu:return Math.ceil(n/4)*Math.ceil(e/4)*16}throw new Error(`Unable to determine texture byte length for ${t} format.`)}function Xb(n){switch(n){case oi:case rp:return{byteLength:1,components:1};case Ds:case sp:case Xs:return{byteLength:2,components:1};case sh:case oh:return{byteLength:2,components:4};case nr:case rh:case Bn:return{byteLength:4,components:1};case op:return{byteLength:4,components:3}}throw new Error(`Unknown texture type ${n}.`)}function $b(n,e,t,i,r,s,o){let a=e.has("WEBGL_multisampled_render_to_texture")?e.get("WEBGL_multisampled_render_to_texture"):null,l=typeof navigator>"u"?!1:/OculusBrowser/g.test(navigator.userAgent),c=new Se,u=new WeakMap,h,d=new WeakMap,f=!1;try{f=typeof OffscreenCanvas<"u"&&new OffscreenCanvas(1,1).getContext("2d")!==null}catch{}function g(R,v){return f?new OffscreenCanvas(R,v):Ko("canvas")}function x(R,v,G){let D=1,V=Te(R);if((V.width>G||V.height>G)&&(D=G/Math.max(V.width,V.height)),D<1)if(typeof HTMLImageElement<"u"&&R instanceof HTMLImageElement||typeof HTMLCanvasElement<"u"&&R instanceof HTMLCanvasElement||typeof ImageBitmap<"u"&&R instanceof ImageBitmap||typeof VideoFrame<"u"&&R instanceof VideoFrame){let Z=Math.floor(D*V.width),le=Math.floor(D*V.height);h===void 0&&(h=g(Z,le));let oe=v?g(Z,le):h;return oe.width=Z,oe.height=le,oe.getContext("2d").drawImage(R,0,0,Z,le),console.warn("THREE.WebGLRenderer: Texture has been resized from ("+V.width+"x"+V.height+") to ("+Z+"x"+le+")."),oe}else return"data"in R&&console.warn("THREE.WebGLRenderer: Image in DataTexture is too big ("+V.width+"x"+V.height+")."),R;return R}function m(R){return R.generateMipmaps}function p(R){n.generateMipmap(R)}function C(R){return R.isWebGLCubeRenderTarget?n.TEXTURE_CUBE_MAP:R.isWebGL3DRenderTarget?n.TEXTURE_3D:R.isWebGLArrayRenderTarget||R.isCompressedArrayTexture?n.TEXTURE_2D_ARRAY:n.TEXTURE_2D}function S(R,v,G,D,V=!1){if(R!==null){if(n[R]!==void 0)return n[R];console.warn("THREE.WebGLRenderer: Attempt to use non-existing WebGL internal format '"+R+"'")}let Z=v;if(v===n.RED&&(G===n.FLOAT&&(Z=n.R32F),G===n.HALF_FLOAT&&(Z=n.R16F),G===n.UNSIGNED_BYTE&&(Z=n.R8)),v===n.RED_INTEGER&&(G===n.UNSIGNED_BYTE&&(Z=n.R8UI),G===n.UNSIGNED_SHORT&&(Z=n.R16UI),G===n.UNSIGNED_INT&&(Z=n.R32UI),G===n.BYTE&&(Z=n.R8I),G===n.SHORT&&(Z=n.R16I),G===n.INT&&(Z=n.R32I)),v===n.RG&&(G===n.FLOAT&&(Z=n.RG32F),G===n.HALF_FLOAT&&(Z=n.RG16F),G===n.UNSIGNED_BYTE&&(Z=n.RG8)),v===n.RG_INTEGER&&(G===n.UNSIGNED_BYTE&&(Z=n.RG8UI),G===n.UNSIGNED_SHORT&&(Z=n.RG16UI),G===n.UNSIGNED_INT&&(Z=n.RG32UI),G===n.BYTE&&(Z=n.RG8I),G===n.SHORT&&(Z=n.RG16I),G===n.INT&&(Z=n.RG32I)),v===n.RGB_INTEGER&&(G===n.UNSIGNED_BYTE&&(Z=n.RGB8UI),G===n.UNSIGNED_SHORT&&(Z=n.RGB16UI),G===n.UNSIGNED_INT&&(Z=n.RGB32UI),G===n.BYTE&&(Z=n.RGB8I),G===n.SHORT&&(Z=n.RGB16I),G===n.INT&&(Z=n.RGB32I)),v===n.RGBA_INTEGER&&(G===n.UNSIGNED_BYTE&&(Z=n.RGBA8UI),G===n.UNSIGNED_SHORT&&(Z=n.RGBA16UI),G===n.UNSIGNED_INT&&(Z=n.RGBA32UI),G===n.BYTE&&(Z=n.RGBA8I),G===n.SHORT&&(Z=n.RGBA16I),G===n.INT&&(Z=n.RGBA32I)),v===n.RGB&&G===n.UNSIGNED_INT_5_9_9_9_REV&&(Z=n.RGB9_E5),v===n.RGBA){let le=V?Ca:ct.getTransfer(D);G===n.FLOAT&&(Z=n.RGBA32F),G===n.HALF_FLOAT&&(Z=n.RGBA16F),G===n.UNSIGNED_BYTE&&(Z=le===xt?n.SRGB8_ALPHA8:n.RGBA8),G===n.UNSIGNED_SHORT_4_4_4_4&&(Z=n.RGBA4),G===n.UNSIGNED_SHORT_5_5_5_1&&(Z=n.RGB5_A1)}return(Z===n.R16F||Z===n.R32F||Z===n.RG16F||Z===n.RG32F||Z===n.RGBA16F||Z===n.RGBA32F)&&e.get("EXT_color_buffer_float"),Z}function y(R,v){let G;return R?v===null||v===nr||v===Zr?G=n.DEPTH24_STENCIL8:v===Bn?G=n.DEPTH32F_STENCIL8:v===Ds&&(G=n.DEPTH24_STENCIL8,console.warn("DepthTexture: 16 bit depth attachment is not supported with stencil. Using 24-bit attachment.")):v===null||v===nr||v===Zr?G=n.DEPTH_COMPONENT24:v===Bn?G=n.DEPTH_COMPONENT32F:v===Ds&&(G=n.DEPTH_COMPONENT16),G}function T(R,v){return m(R)===!0||R.isFramebufferTexture&&R.minFilter!==fn&&R.minFilter!==kn?Math.log2(Math.max(v.width,v.height))+1:R.mipmaps!==void 0&&R.mipmaps.length>0?R.mipmaps.length:R.isCompressedTexture&&Array.isArray(R.image)?v.mipmaps.length:1}function A(R){let v=R.target;v.removeEventListener("dispose",A),I(v),v.isVideoTexture&&u.delete(v)}function E(R){let v=R.target;v.removeEventListener("dispose",E),_(v)}function I(R){let v=i.get(R);if(v.__webglInit===void 0)return;let G=R.source,D=d.get(G);if(D){let V=D[v.__cacheKey];V.usedTimes--,V.usedTimes===0&&w(R),Object.keys(D).length===0&&d.delete(G)}i.remove(R)}function w(R){let v=i.get(R);n.deleteTexture(v.__webglTexture);let G=R.source,D=d.get(G);delete D[v.__cacheKey],o.memory.textures--}function _(R){let v=i.get(R);if(R.depthTexture&&(R.depthTexture.dispose(),i.remove(R.depthTexture)),R.isWebGLCubeRenderTarget)for(let D=0;D<6;D++){if(Array.isArray(v.__webglFramebuffer[D]))for(let V=0;V<v.__webglFramebuffer[D].length;V++)n.deleteFramebuffer(v.__webglFramebuffer[D][V]);else n.deleteFramebuffer(v.__webglFramebuffer[D]);v.__webglDepthbuffer&&n.deleteRenderbuffer(v.__webglDepthbuffer[D])}else{if(Array.isArray(v.__webglFramebuffer))for(let D=0;D<v.__webglFramebuffer.length;D++)n.deleteFramebuffer(v.__webglFramebuffer[D]);else n.deleteFramebuffer(v.__webglFramebuffer);if(v.__webglDepthbuffer&&n.deleteRenderbuffer(v.__webglDepthbuffer),v.__webglMultisampledFramebuffer&&n.deleteFramebuffer(v.__webglMultisampledFramebuffer),v.__webglColorRenderbuffer)for(let D=0;D<v.__webglColorRenderbuffer.length;D++)v.__webglColorRenderbuffer[D]&&n.deleteRenderbuffer(v.__webglColorRenderbuffer[D]);v.__webglDepthRenderbuffer&&n.deleteRenderbuffer(v.__webglDepthRenderbuffer)}let G=R.textures;for(let D=0,V=G.length;D<V;D++){let Z=i.get(G[D]);Z.__webglTexture&&(n.deleteTexture(Z.__webglTexture),o.memory.textures--),i.remove(G[D])}i.remove(R)}let P=0;function B(){P=0}function H(){let R=P;return R>=r.maxTextures&&console.warn("THREE.WebGLTextures: Trying to use "+R+" texture units while this GPU supports only "+r.maxTextures),P+=1,R}function W(R){let v=[];return v.push(R.wrapS),v.push(R.wrapT),v.push(R.wrapR||0),v.push(R.magFilter),v.push(R.minFilter),v.push(R.anisotropy),v.push(R.internalFormat),v.push(R.format),v.push(R.type),v.push(R.generateMipmaps),v.push(R.premultiplyAlpha),v.push(R.flipY),v.push(R.unpackAlignment),v.push(R.colorSpace),v.join()}function J(R,v){let G=i.get(R);if(R.isVideoTexture&&he(R),R.isRenderTargetTexture===!1&&R.version>0&&G.__version!==R.version){let D=R.image;if(D===null)console.warn("THREE.WebGLRenderer: Texture marked for update but no image data found.");else if(D.complete===!1)console.warn("THREE.WebGLRenderer: Texture marked for update but image is incomplete");else{j(G,R,v);return}}t.bindTexture(n.TEXTURE_2D,G.__webglTexture,n.TEXTURE0+v)}function q(R,v){let G=i.get(R);if(R.version>0&&G.__version!==R.version){j(G,R,v);return}t.bindTexture(n.TEXTURE_2D_ARRAY,G.__webglTexture,n.TEXTURE0+v)}function ne(R,v){let G=i.get(R);if(R.version>0&&G.__version!==R.version){j(G,R,v);return}t.bindTexture(n.TEXTURE_3D,G.__webglTexture,n.TEXTURE0+v)}function $(R,v){let G=i.get(R);if(R.version>0&&G.__version!==R.version){ie(G,R,v);return}t.bindTexture(n.TEXTURE_CUBE_MAP,G.__webglTexture,n.TEXTURE0+v)}let fe={[zc]:n.REPEAT,[er]:n.CLAMP_TO_EDGE,[Hc]:n.MIRRORED_REPEAT},we={[fn]:n.NEAREST,[Ix]:n.NEAREST_MIPMAP_NEAREST,[po]:n.NEAREST_MIPMAP_LINEAR,[kn]:n.LINEAR,[Kl]:n.LINEAR_MIPMAP_NEAREST,[tr]:n.LINEAR_MIPMAP_LINEAR},Ce={[Ux]:n.NEVER,[Hx]:n.ALWAYS,[Fx]:n.LESS,[pp]:n.LEQUAL,[Ox]:n.EQUAL,[zx]:n.GEQUAL,[kx]:n.GREATER,[Bx]:n.NOTEQUAL};function Ue(R,v){if(v.type===Bn&&e.has("OES_texture_float_linear")===!1&&(v.magFilter===kn||v.magFilter===Kl||v.magFilter===po||v.magFilter===tr||v.minFilter===kn||v.minFilter===Kl||v.minFilter===po||v.minFilter===tr)&&console.warn("THREE.WebGLRenderer: Unable to use linear filtering with floating point textures. OES_texture_float_linear not supported on this device."),n.texParameteri(R,n.TEXTURE_WRAP_S,fe[v.wrapS]),n.texParameteri(R,n.TEXTURE_WRAP_T,fe[v.wrapT]),(R===n.TEXTURE_3D||R===n.TEXTURE_2D_ARRAY)&&n.texParameteri(R,n.TEXTURE_WRAP_R,fe[v.wrapR]),n.texParameteri(R,n.TEXTURE_MAG_FILTER,we[v.magFilter]),n.texParameteri(R,n.TEXTURE_MIN_FILTER,we[v.minFilter]),v.compareFunction&&(n.texParameteri(R,n.TEXTURE_COMPARE_MODE,n.COMPARE_REF_TO_TEXTURE),n.texParameteri(R,n.TEXTURE_COMPARE_FUNC,Ce[v.compareFunction])),e.has("EXT_texture_filter_anisotropic")===!0){if(v.magFilter===fn||v.minFilter!==po&&v.minFilter!==tr||v.type===Bn&&e.has("OES_texture_float_linear")===!1)return;if(v.anisotropy>1||i.get(v).__currentAnisotropy){let G=e.get("EXT_texture_filter_anisotropic");n.texParameterf(R,G.TEXTURE_MAX_ANISOTROPY_EXT,Math.min(v.anisotropy,r.getMaxAnisotropy())),i.get(v).__currentAnisotropy=v.anisotropy}}}function ze(R,v){let G=!1;R.__webglInit===void 0&&(R.__webglInit=!0,v.addEventListener("dispose",A));let D=v.source,V=d.get(D);V===void 0&&(V={},d.set(D,V));let Z=W(v);if(Z!==R.__cacheKey){V[Z]===void 0&&(V[Z]={texture:n.createTexture(),usedTimes:0},o.memory.textures++,G=!0),V[Z].usedTimes++;let le=V[R.__cacheKey];le!==void 0&&(V[R.__cacheKey].usedTimes--,le.usedTimes===0&&w(v)),R.__cacheKey=Z,R.__webglTexture=V[Z].texture}return G}function j(R,v,G){let D=n.TEXTURE_2D;(v.isDataArrayTexture||v.isCompressedArrayTexture)&&(D=n.TEXTURE_2D_ARRAY),v.isData3DTexture&&(D=n.TEXTURE_3D);let V=ze(R,v),Z=v.source;t.bindTexture(D,R.__webglTexture,n.TEXTURE0+G);let le=i.get(Z);if(Z.version!==le.__version||V===!0){t.activeTexture(n.TEXTURE0+G);let oe=ct.getPrimaries(ct.workingColorSpace),ge=v.colorSpace===Mi?null:ct.getPrimaries(v.colorSpace),Be=v.colorSpace===Mi||oe===ge?n.NONE:n.BROWSER_DEFAULT_WEBGL;n.pixelStorei(n.UNPACK_FLIP_Y_WEBGL,v.flipY),n.pixelStorei(n.UNPACK_PREMULTIPLY_ALPHA_WEBGL,v.premultiplyAlpha),n.pixelStorei(n.UNPACK_ALIGNMENT,v.unpackAlignment),n.pixelStorei(n.UNPACK_COLORSPACE_CONVERSION_WEBGL,Be);let Q=x(v.image,!1,r.maxTextureSize);Q=Ve(v,Q);let xe=s.convert(v.format,v.colorSpace),Ie=s.convert(v.type),ae=S(v.internalFormat,xe,Ie,v.colorSpace,v.isVideoTexture);Ue(D,v);let _e,We=v.mipmaps,Xe=v.isVideoTexture!==!0,Je=le.__version===void 0||V===!0,U=Z.dataReady,ye=T(v,Q);if(v.isDepthTexture)ae=y(v.format===Kr,v.type),Je&&(Xe?t.texStorage2D(n.TEXTURE_2D,1,ae,Q.width,Q.height):t.texImage2D(n.TEXTURE_2D,0,ae,Q.width,Q.height,0,xe,Ie,null));else if(v.isDataTexture)if(We.length>0){Xe&&Je&&t.texStorage2D(n.TEXTURE_2D,ye,ae,We[0].width,We[0].height);for(let K=0,ee=We.length;K<ee;K++)_e=We[K],Xe?U&&t.texSubImage2D(n.TEXTURE_2D,K,0,0,_e.width,_e.height,xe,Ie,_e.data):t.texImage2D(n.TEXTURE_2D,K,ae,_e.width,_e.height,0,xe,Ie,_e.data);v.generateMipmaps=!1}else Xe?(Je&&t.texStorage2D(n.TEXTURE_2D,ye,ae,Q.width,Q.height),U&&t.texSubImage2D(n.TEXTURE_2D,0,0,0,Q.width,Q.height,xe,Ie,Q.data)):t.texImage2D(n.TEXTURE_2D,0,ae,Q.width,Q.height,0,xe,Ie,Q.data);else if(v.isCompressedTexture)if(v.isCompressedArrayTexture){Xe&&Je&&t.texStorage3D(n.TEXTURE_2D_ARRAY,ye,ae,We[0].width,We[0].height,Q.depth);for(let K=0,ee=We.length;K<ee;K++)if(_e=We[K],v.format!==Ln)if(xe!==null)if(Xe){if(U)if(v.layerUpdates.size>0){let pe=kf(_e.width,_e.height,v.format,v.type);for(let Ae of v.layerUpdates){let je=_e.data.subarray(Ae*pe/_e.data.BYTES_PER_ELEMENT,(Ae+1)*pe/_e.data.BYTES_PER_ELEMENT);t.compressedTexSubImage3D(n.TEXTURE_2D_ARRAY,K,0,0,Ae,_e.width,_e.height,1,xe,je)}v.clearLayerUpdates()}else t.compressedTexSubImage3D(n.TEXTURE_2D_ARRAY,K,0,0,0,_e.width,_e.height,Q.depth,xe,_e.data)}else t.compressedTexImage3D(n.TEXTURE_2D_ARRAY,K,ae,_e.width,_e.height,Q.depth,0,_e.data,0,0);else console.warn("THREE.WebGLRenderer: Attempt to load unsupported compressed texture format in .uploadTexture()");else Xe?U&&t.texSubImage3D(n.TEXTURE_2D_ARRAY,K,0,0,0,_e.width,_e.height,Q.depth,xe,Ie,_e.data):t.texImage3D(n.TEXTURE_2D_ARRAY,K,ae,_e.width,_e.height,Q.depth,0,xe,Ie,_e.data)}else{Xe&&Je&&t.texStorage2D(n.TEXTURE_2D,ye,ae,We[0].width,We[0].height);for(let K=0,ee=We.length;K<ee;K++)_e=We[K],v.format!==Ln?xe!==null?Xe?U&&t.compressedTexSubImage2D(n.TEXTURE_2D,K,0,0,_e.width,_e.height,xe,_e.data):t.compressedTexImage2D(n.TEXTURE_2D,K,ae,_e.width,_e.height,0,_e.data):console.warn("THREE.WebGLRenderer: Attempt to load unsupported compressed texture format in .uploadTexture()"):Xe?U&&t.texSubImage2D(n.TEXTURE_2D,K,0,0,_e.width,_e.height,xe,Ie,_e.data):t.texImage2D(n.TEXTURE_2D,K,ae,_e.width,_e.height,0,xe,Ie,_e.data)}else if(v.isDataArrayTexture)if(Xe){if(Je&&t.texStorage3D(n.TEXTURE_2D_ARRAY,ye,ae,Q.width,Q.height,Q.depth),U)if(v.layerUpdates.size>0){let K=kf(Q.width,Q.height,v.format,v.type);for(let ee of v.layerUpdates){let pe=Q.data.subarray(ee*K/Q.data.BYTES_PER_ELEMENT,(ee+1)*K/Q.data.BYTES_PER_ELEMENT);t.texSubImage3D(n.TEXTURE_2D_ARRAY,0,0,0,ee,Q.width,Q.height,1,xe,Ie,pe)}v.clearLayerUpdates()}else t.texSubImage3D(n.TEXTURE_2D_ARRAY,0,0,0,0,Q.width,Q.height,Q.depth,xe,Ie,Q.data)}else t.texImage3D(n.TEXTURE_2D_ARRAY,0,ae,Q.width,Q.height,Q.depth,0,xe,Ie,Q.data);else if(v.isData3DTexture)Xe?(Je&&t.texStorage3D(n.TEXTURE_3D,ye,ae,Q.width,Q.height,Q.depth),U&&t.texSubImage3D(n.TEXTURE_3D,0,0,0,0,Q.width,Q.height,Q.depth,xe,Ie,Q.data)):t.texImage3D(n.TEXTURE_3D,0,ae,Q.width,Q.height,Q.depth,0,xe,Ie,Q.data);else if(v.isFramebufferTexture){if(Je)if(Xe)t.texStorage2D(n.TEXTURE_2D,ye,ae,Q.width,Q.height);else{let K=Q.width,ee=Q.height;for(let pe=0;pe<ye;pe++)t.texImage2D(n.TEXTURE_2D,pe,ae,K,ee,0,xe,Ie,null),K>>=1,ee>>=1}}else if(We.length>0){if(Xe&&Je){let K=Te(We[0]);t.texStorage2D(n.TEXTURE_2D,ye,ae,K.width,K.height)}for(let K=0,ee=We.length;K<ee;K++)_e=We[K],Xe?U&&t.texSubImage2D(n.TEXTURE_2D,K,0,0,xe,Ie,_e):t.texImage2D(n.TEXTURE_2D,K,ae,xe,Ie,_e);v.generateMipmaps=!1}else if(Xe){if(Je){let K=Te(Q);t.texStorage2D(n.TEXTURE_2D,ye,ae,K.width,K.height)}U&&t.texSubImage2D(n.TEXTURE_2D,0,0,0,xe,Ie,Q)}else t.texImage2D(n.TEXTURE_2D,0,ae,xe,Ie,Q);m(v)&&p(D),le.__version=Z.version,v.onUpdate&&v.onUpdate(v)}R.__version=v.version}function ie(R,v,G){if(v.image.length!==6)return;let D=ze(R,v),V=v.source;t.bindTexture(n.TEXTURE_CUBE_MAP,R.__webglTexture,n.TEXTURE0+G);let Z=i.get(V);if(V.version!==Z.__version||D===!0){t.activeTexture(n.TEXTURE0+G);let le=ct.getPrimaries(ct.workingColorSpace),oe=v.colorSpace===Mi?null:ct.getPrimaries(v.colorSpace),ge=v.colorSpace===Mi||le===oe?n.NONE:n.BROWSER_DEFAULT_WEBGL;n.pixelStorei(n.UNPACK_FLIP_Y_WEBGL,v.flipY),n.pixelStorei(n.UNPACK_PREMULTIPLY_ALPHA_WEBGL,v.premultiplyAlpha),n.pixelStorei(n.UNPACK_ALIGNMENT,v.unpackAlignment),n.pixelStorei(n.UNPACK_COLORSPACE_CONVERSION_WEBGL,ge);let Be=v.isCompressedTexture||v.image[0].isCompressedTexture,Q=v.image[0]&&v.image[0].isDataTexture,xe=[];for(let ee=0;ee<6;ee++)!Be&&!Q?xe[ee]=x(v.image[ee],!0,r.maxCubemapSize):xe[ee]=Q?v.image[ee].image:v.image[ee],xe[ee]=Ve(v,xe[ee]);let Ie=xe[0],ae=s.convert(v.format,v.colorSpace),_e=s.convert(v.type),We=S(v.internalFormat,ae,_e,v.colorSpace),Xe=v.isVideoTexture!==!0,Je=Z.__version===void 0||D===!0,U=V.dataReady,ye=T(v,Ie);Ue(n.TEXTURE_CUBE_MAP,v);let K;if(Be){Xe&&Je&&t.texStorage2D(n.TEXTURE_CUBE_MAP,ye,We,Ie.width,Ie.height);for(let ee=0;ee<6;ee++){K=xe[ee].mipmaps;for(let pe=0;pe<K.length;pe++){let Ae=K[pe];v.format!==Ln?ae!==null?Xe?U&&t.compressedTexSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe,0,0,Ae.width,Ae.height,ae,Ae.data):t.compressedTexImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe,We,Ae.width,Ae.height,0,Ae.data):console.warn("THREE.WebGLRenderer: Attempt to load unsupported compressed texture format in .setTextureCube()"):Xe?U&&t.texSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe,0,0,Ae.width,Ae.height,ae,_e,Ae.data):t.texImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe,We,Ae.width,Ae.height,0,ae,_e,Ae.data)}}}else{if(K=v.mipmaps,Xe&&Je){K.length>0&&ye++;let ee=Te(xe[0]);t.texStorage2D(n.TEXTURE_CUBE_MAP,ye,We,ee.width,ee.height)}for(let ee=0;ee<6;ee++)if(Q){Xe?U&&t.texSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,0,0,0,xe[ee].width,xe[ee].height,ae,_e,xe[ee].data):t.texImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,0,We,xe[ee].width,xe[ee].height,0,ae,_e,xe[ee].data);for(let pe=0;pe<K.length;pe++){let je=K[pe].image[ee].image;Xe?U&&t.texSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe+1,0,0,je.width,je.height,ae,_e,je.data):t.texImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe+1,We,je.width,je.height,0,ae,_e,je.data)}}else{Xe?U&&t.texSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,0,0,0,ae,_e,xe[ee]):t.texImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,0,We,ae,_e,xe[ee]);for(let pe=0;pe<K.length;pe++){let Ae=K[pe];Xe?U&&t.texSubImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe+1,0,0,ae,_e,Ae.image[ee]):t.texImage2D(n.TEXTURE_CUBE_MAP_POSITIVE_X+ee,pe+1,We,ae,_e,Ae.image[ee])}}}m(v)&&p(n.TEXTURE_CUBE_MAP),Z.__version=V.version,v.onUpdate&&v.onUpdate(v)}R.__version=v.version}function Me(R,v,G,D,V,Z){let le=s.convert(G.format,G.colorSpace),oe=s.convert(G.type),ge=S(G.internalFormat,le,oe,G.colorSpace),Be=i.get(v),Q=i.get(G);if(Q.__renderTarget=v,!Be.__hasExternalTextures){let xe=Math.max(1,v.width>>Z),Ie=Math.max(1,v.height>>Z);V===n.TEXTURE_3D||V===n.TEXTURE_2D_ARRAY?t.texImage3D(V,Z,ge,xe,Ie,v.depth,0,le,oe,null):t.texImage2D(V,Z,ge,xe,Ie,0,le,oe,null)}t.bindFramebuffer(n.FRAMEBUFFER,R),Re(v)?a.framebufferTexture2DMultisampleEXT(n.FRAMEBUFFER,D,V,Q.__webglTexture,0,re(v)):(V===n.TEXTURE_2D||V>=n.TEXTURE_CUBE_MAP_POSITIVE_X&&V<=n.TEXTURE_CUBE_MAP_NEGATIVE_Z)&&n.framebufferTexture2D(n.FRAMEBUFFER,D,V,Q.__webglTexture,Z),t.bindFramebuffer(n.FRAMEBUFFER,null)}function se(R,v,G){if(n.bindRenderbuffer(n.RENDERBUFFER,R),v.depthBuffer){let D=v.depthTexture,V=D&&D.isDepthTexture?D.type:null,Z=y(v.stencilBuffer,V),le=v.stencilBuffer?n.DEPTH_STENCIL_ATTACHMENT:n.DEPTH_ATTACHMENT,oe=re(v);Re(v)?a.renderbufferStorageMultisampleEXT(n.RENDERBUFFER,oe,Z,v.width,v.height):G?n.renderbufferStorageMultisample(n.RENDERBUFFER,oe,Z,v.width,v.height):n.renderbufferStorage(n.RENDERBUFFER,Z,v.width,v.height),n.framebufferRenderbuffer(n.FRAMEBUFFER,le,n.RENDERBUFFER,R)}else{let D=v.textures;for(let V=0;V<D.length;V++){let Z=D[V],le=s.convert(Z.format,Z.colorSpace),oe=s.convert(Z.type),ge=S(Z.internalFormat,le,oe,Z.colorSpace),Be=re(v);G&&Re(v)===!1?n.renderbufferStorageMultisample(n.RENDERBUFFER,Be,ge,v.width,v.height):Re(v)?a.renderbufferStorageMultisampleEXT(n.RENDERBUFFER,Be,ge,v.width,v.height):n.renderbufferStorage(n.RENDERBUFFER,ge,v.width,v.height)}}n.bindRenderbuffer(n.RENDERBUFFER,null)}function Pe(R,v){if(v&&v.isWebGLCubeRenderTarget)throw new Error("Depth Texture with cube render targets is not supported");if(t.bindFramebuffer(n.FRAMEBUFFER,R),!(v.depthTexture&&v.depthTexture.isDepthTexture))throw new Error("renderTarget.depthTexture must be an instance of THREE.DepthTexture");let D=i.get(v.depthTexture);D.__renderTarget=v,(!D.__webglTexture||v.depthTexture.image.width!==v.width||v.depthTexture.image.height!==v.height)&&(v.depthTexture.image.width=v.width,v.depthTexture.image.height=v.height,v.depthTexture.needsUpdate=!0),J(v.depthTexture,0);let V=D.__webglTexture,Z=re(v);if(v.depthTexture.format===Gr)Re(v)?a.framebufferTexture2DMultisampleEXT(n.FRAMEBUFFER,n.DEPTH_ATTACHMENT,n.TEXTURE_2D,V,0,Z):n.framebufferTexture2D(n.FRAMEBUFFER,n.DEPTH_ATTACHMENT,n.TEXTURE_2D,V,0);else if(v.depthTexture.format===Kr)Re(v)?a.framebufferTexture2DMultisampleEXT(n.FRAMEBUFFER,n.DEPTH_STENCIL_ATTACHMENT,n.TEXTURE_2D,V,0,Z):n.framebufferTexture2D(n.FRAMEBUFFER,n.DEPTH_STENCIL_ATTACHMENT,n.TEXTURE_2D,V,0);else throw new Error("Unknown depthTexture format")}function ke(R){let v=i.get(R),G=R.isWebGLCubeRenderTarget===!0;if(v.__boundDepthTexture!==R.depthTexture){let D=R.depthTexture;if(v.__depthDisposeCallback&&v.__depthDisposeCallback(),D){let V=()=>{delete v.__boundDepthTexture,delete v.__depthDisposeCallback,D.removeEventListener("dispose",V)};D.addEventListener("dispose",V),v.__depthDisposeCallback=V}v.__boundDepthTexture=D}if(R.depthTexture&&!v.__autoAllocateDepthBuffer){if(G)throw new Error("target.depthTexture not supported in Cube render targets");Pe(v.__webglFramebuffer,R)}else if(G){v.__webglDepthbuffer=[];for(let D=0;D<6;D++)if(t.bindFramebuffer(n.FRAMEBUFFER,v.__webglFramebuffer[D]),v.__webglDepthbuffer[D]===void 0)v.__webglDepthbuffer[D]=n.createRenderbuffer(),se(v.__webglDepthbuffer[D],R,!1);else{let V=R.stencilBuffer?n.DEPTH_STENCIL_ATTACHMENT:n.DEPTH_ATTACHMENT,Z=v.__webglDepthbuffer[D];n.bindRenderbuffer(n.RENDERBUFFER,Z),n.framebufferRenderbuffer(n.FRAMEBUFFER,V,n.RENDERBUFFER,Z)}}else if(t.bindFramebuffer(n.FRAMEBUFFER,v.__webglFramebuffer),v.__webglDepthbuffer===void 0)v.__webglDepthbuffer=n.createRenderbuffer(),se(v.__webglDepthbuffer,R,!1);else{let D=R.stencilBuffer?n.DEPTH_STENCIL_ATTACHMENT:n.DEPTH_ATTACHMENT,V=v.__webglDepthbuffer;n.bindRenderbuffer(n.RENDERBUFFER,V),n.framebufferRenderbuffer(n.FRAMEBUFFER,D,n.RENDERBUFFER,V)}t.bindFramebuffer(n.FRAMEBUFFER,null)}function He(R,v,G){let D=i.get(R);v!==void 0&&Me(D.__webglFramebuffer,R,R.texture,n.COLOR_ATTACHMENT0,n.TEXTURE_2D,0),G!==void 0&&ke(R)}function nt(R){let v=R.texture,G=i.get(R),D=i.get(v);R.addEventListener("dispose",E);let V=R.textures,Z=R.isWebGLCubeRenderTarget===!0,le=V.length>1;if(le||(D.__webglTexture===void 0&&(D.__webglTexture=n.createTexture()),D.__version=v.version,o.memory.textures++),Z){G.__webglFramebuffer=[];for(let oe=0;oe<6;oe++)if(v.mipmaps&&v.mipmaps.length>0){G.__webglFramebuffer[oe]=[];for(let ge=0;ge<v.mipmaps.length;ge++)G.__webglFramebuffer[oe][ge]=n.createFramebuffer()}else G.__webglFramebuffer[oe]=n.createFramebuffer()}else{if(v.mipmaps&&v.mipmaps.length>0){G.__webglFramebuffer=[];for(let oe=0;oe<v.mipmaps.length;oe++)G.__webglFramebuffer[oe]=n.createFramebuffer()}else G.__webglFramebuffer=n.createFramebuffer();if(le)for(let oe=0,ge=V.length;oe<ge;oe++){let Be=i.get(V[oe]);Be.__webglTexture===void 0&&(Be.__webglTexture=n.createTexture(),o.memory.textures++)}if(R.samples>0&&Re(R)===!1){G.__webglMultisampledFramebuffer=n.createFramebuffer(),G.__webglColorRenderbuffer=[],t.bindFramebuffer(n.FRAMEBUFFER,G.__webglMultisampledFramebuffer);for(let oe=0;oe<V.length;oe++){let ge=V[oe];G.__webglColorRenderbuffer[oe]=n.createRenderbuffer(),n.bindRenderbuffer(n.RENDERBUFFER,G.__webglColorRenderbuffer[oe]);let Be=s.convert(ge.format,ge.colorSpace),Q=s.convert(ge.type),xe=S(ge.internalFormat,Be,Q,ge.colorSpace,R.isXRRenderTarget===!0),Ie=re(R);n.renderbufferStorageMultisample(n.RENDERBUFFER,Ie,xe,R.width,R.height),n.framebufferRenderbuffer(n.FRAMEBUFFER,n.COLOR_ATTACHMENT0+oe,n.RENDERBUFFER,G.__webglColorRenderbuffer[oe])}n.bindRenderbuffer(n.RENDERBUFFER,null),R.depthBuffer&&(G.__webglDepthRenderbuffer=n.createRenderbuffer(),se(G.__webglDepthRenderbuffer,R,!0)),t.bindFramebuffer(n.FRAMEBUFFER,null)}}if(Z){t.bindTexture(n.TEXTURE_CUBE_MAP,D.__webglTexture),Ue(n.TEXTURE_CUBE_MAP,v);for(let oe=0;oe<6;oe++)if(v.mipmaps&&v.mipmaps.length>0)for(let ge=0;ge<v.mipmaps.length;ge++)Me(G.__webglFramebuffer[oe][ge],R,v,n.COLOR_ATTACHMENT0,n.TEXTURE_CUBE_MAP_POSITIVE_X+oe,ge);else Me(G.__webglFramebuffer[oe],R,v,n.COLOR_ATTACHMENT0,n.TEXTURE_CUBE_MAP_POSITIVE_X+oe,0);m(v)&&p(n.TEXTURE_CUBE_MAP),t.unbindTexture()}else if(le){for(let oe=0,ge=V.length;oe<ge;oe++){let Be=V[oe],Q=i.get(Be);t.bindTexture(n.TEXTURE_2D,Q.__webglTexture),Ue(n.TEXTURE_2D,Be),Me(G.__webglFramebuffer,R,Be,n.COLOR_ATTACHMENT0+oe,n.TEXTURE_2D,0),m(Be)&&p(n.TEXTURE_2D)}t.unbindTexture()}else{let oe=n.TEXTURE_2D;if((R.isWebGL3DRenderTarget||R.isWebGLArrayRenderTarget)&&(oe=R.isWebGL3DRenderTarget?n.TEXTURE_3D:n.TEXTURE_2D_ARRAY),t.bindTexture(oe,D.__webglTexture),Ue(oe,v),v.mipmaps&&v.mipmaps.length>0)for(let ge=0;ge<v.mipmaps.length;ge++)Me(G.__webglFramebuffer[ge],R,v,n.COLOR_ATTACHMENT0,oe,ge);else Me(G.__webglFramebuffer,R,v,n.COLOR_ATTACHMENT0,oe,0);m(v)&&p(oe),t.unbindTexture()}R.depthBuffer&&ke(R)}function te(R){let v=R.textures;for(let G=0,D=v.length;G<D;G++){let V=v[G];if(m(V)){let Z=C(R),le=i.get(V).__webglTexture;t.bindTexture(Z,le),p(Z),t.unbindTexture()}}}let ce=[],L=[];function Ne(R){if(R.samples>0){if(Re(R)===!1){let v=R.textures,G=R.width,D=R.height,V=n.COLOR_BUFFER_BIT,Z=R.stencilBuffer?n.DEPTH_STENCIL_ATTACHMENT:n.DEPTH_ATTACHMENT,le=i.get(R),oe=v.length>1;if(oe)for(let ge=0;ge<v.length;ge++)t.bindFramebuffer(n.FRAMEBUFFER,le.__webglMultisampledFramebuffer),n.framebufferRenderbuffer(n.FRAMEBUFFER,n.COLOR_ATTACHMENT0+ge,n.RENDERBUFFER,null),t.bindFramebuffer(n.FRAMEBUFFER,le.__webglFramebuffer),n.framebufferTexture2D(n.DRAW_FRAMEBUFFER,n.COLOR_ATTACHMENT0+ge,n.TEXTURE_2D,null,0);t.bindFramebuffer(n.READ_FRAMEBUFFER,le.__webglMultisampledFramebuffer),t.bindFramebuffer(n.DRAW_FRAMEBUFFER,le.__webglFramebuffer);for(let ge=0;ge<v.length;ge++){if(R.resolveDepthBuffer&&(R.depthBuffer&&(V|=n.DEPTH_BUFFER_BIT),R.stencilBuffer&&R.resolveStencilBuffer&&(V|=n.STENCIL_BUFFER_BIT)),oe){n.framebufferRenderbuffer(n.READ_FRAMEBUFFER,n.COLOR_ATTACHMENT0,n.RENDERBUFFER,le.__webglColorRenderbuffer[ge]);let Be=i.get(v[ge]).__webglTexture;n.framebufferTexture2D(n.DRAW_FRAMEBUFFER,n.COLOR_ATTACHMENT0,n.TEXTURE_2D,Be,0)}n.blitFramebuffer(0,0,G,D,0,0,G,D,V,n.NEAREST),l===!0&&(ce.length=0,L.length=0,ce.push(n.COLOR_ATTACHMENT0+ge),R.depthBuffer&&R.resolveDepthBuffer===!1&&(ce.push(Z),L.push(Z),n.invalidateFramebuffer(n.DRAW_FRAMEBUFFER,L)),n.invalidateFramebuffer(n.READ_FRAMEBUFFER,ce))}if(t.bindFramebuffer(n.READ_FRAMEBUFFER,null),t.bindFramebuffer(n.DRAW_FRAMEBUFFER,null),oe)for(let ge=0;ge<v.length;ge++){t.bindFramebuffer(n.FRAMEBUFFER,le.__webglMultisampledFramebuffer),n.framebufferRenderbuffer(n.FRAMEBUFFER,n.COLOR_ATTACHMENT0+ge,n.RENDERBUFFER,le.__webglColorRenderbuffer[ge]);let Be=i.get(v[ge]).__webglTexture;t.bindFramebuffer(n.FRAMEBUFFER,le.__webglFramebuffer),n.framebufferTexture2D(n.DRAW_FRAMEBUFFER,n.COLOR_ATTACHMENT0+ge,n.TEXTURE_2D,Be,0)}t.bindFramebuffer(n.DRAW_FRAMEBUFFER,le.__webglMultisampledFramebuffer)}else if(R.depthBuffer&&R.resolveDepthBuffer===!1&&l){let v=R.stencilBuffer?n.DEPTH_STENCIL_ATTACHMENT:n.DEPTH_ATTACHMENT;n.invalidateFramebuffer(n.DRAW_FRAMEBUFFER,[v])}}}function re(R){return Math.min(r.maxSamples,R.samples)}function Re(R){let v=i.get(R);return R.samples>0&&e.has("WEBGL_multisampled_render_to_texture")===!0&&v.__useRenderToTexture!==!1}function he(R){let v=o.render.frame;u.get(R)!==v&&(u.set(R,v),R.update())}function Ve(R,v){let G=R.colorSpace,D=R.format,V=R.type;return R.isCompressedTexture===!0||R.isVideoTexture===!0||G!==es&&G!==Mi&&(ct.getTransfer(G)===xt?(D!==Ln||V!==oi)&&console.warn("THREE.WebGLTextures: sRGB encoded textures have to use RGBAFormat and UnsignedByteType."):console.error("THREE.WebGLTextures: Unsupported texture color space:",G)),v}function Te(R){return typeof HTMLImageElement<"u"&&R instanceof HTMLImageElement?(c.width=R.naturalWidth||R.width,c.height=R.naturalHeight||R.height):typeof VideoFrame<"u"&&R instanceof VideoFrame?(c.width=R.displayWidth,c.height=R.displayHeight):(c.width=R.width,c.height=R.height),c}this.allocateTextureUnit=H,this.resetTextureUnits=B,this.setTexture2D=J,this.setTexture2DArray=q,this.setTexture3D=ne,this.setTextureCube=$,this.rebindTextures=He,this.setupRenderTarget=nt,this.updateRenderTargetMipmap=te,this.updateMultisampleRenderTarget=Ne,this.setupDepthRenderbuffer=ke,this.setupFrameBufferTexture=Me,this.useMultisampledRTT=Re}function qb(n,e){function t(i,r=Mi){let s,o=ct.getTransfer(r);if(i===oi)return n.UNSIGNED_BYTE;if(i===sh)return n.UNSIGNED_SHORT_4_4_4_4;if(i===oh)return n.UNSIGNED_SHORT_5_5_5_1;if(i===op)return n.UNSIGNED_INT_5_9_9_9_REV;if(i===rp)return n.BYTE;if(i===sp)return n.SHORT;if(i===Ds)return n.UNSIGNED_SHORT;if(i===rh)return n.INT;if(i===nr)return n.UNSIGNED_INT;if(i===Bn)return n.FLOAT;if(i===Xs)return n.HALF_FLOAT;if(i===ap)return n.ALPHA;if(i===lp)return n.RGB;if(i===Ln)return n.RGBA;if(i===cp)return n.LUMINANCE;if(i===up)return n.LUMINANCE_ALPHA;if(i===Gr)return n.DEPTH_COMPONENT;if(i===Kr)return n.DEPTH_STENCIL;if(i===ah)return n.RED;if(i===lh)return n.RED_INTEGER;if(i===hp)return n.RG;if(i===ch)return n.RG_INTEGER;if(i===uh)return n.RGBA_INTEGER;if(i===Go||i===Wo||i===Xo||i===$o)if(o===xt)if(s=e.get("WEBGL_compressed_texture_s3tc_srgb"),s!==null){if(i===Go)return s.COMPRESSED_SRGB_S3TC_DXT1_EXT;if(i===Wo)return s.COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT;if(i===Xo)return s.COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT;if(i===$o)return s.COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT}else return null;else if(s=e.get("WEBGL_compressed_texture_s3tc"),s!==null){if(i===Go)return s.COMPRESSED_RGB_S3TC_DXT1_EXT;if(i===Wo)return s.COMPRESSED_RGBA_S3TC_DXT1_EXT;if(i===Xo)return s.COMPRESSED_RGBA_S3TC_DXT3_EXT;if(i===$o)return s.COMPRESSED_RGBA_S3TC_DXT5_EXT}else return null;if(i===Vc||i===Gc||i===Wc||i===Xc)if(s=e.get("WEBGL_compressed_texture_pvrtc"),s!==null){if(i===Vc)return s.COMPRESSED_RGB_PVRTC_4BPPV1_IMG;if(i===Gc)return s.COMPRESSED_RGB_PVRTC_2BPPV1_IMG;if(i===Wc)return s.COMPRESSED_RGBA_PVRTC_4BPPV1_IMG;if(i===Xc)return s.COMPRESSED_RGBA_PVRTC_2BPPV1_IMG}else return null;if(i===$c||i===qc||i===Yc)if(s=e.get("WEBGL_compressed_texture_etc"),s!==null){if(i===$c||i===qc)return o===xt?s.COMPRESSED_SRGB8_ETC2:s.COMPRESSED_RGB8_ETC2;if(i===Yc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ETC2_EAC:s.COMPRESSED_RGBA8_ETC2_EAC}else return null;if(i===Zc||i===Kc||i===Jc||i===jc||i===Qc||i===eu||i===tu||i===nu||i===iu||i===ru||i===su||i===ou||i===au||i===lu)if(s=e.get("WEBGL_compressed_texture_astc"),s!==null){if(i===Zc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_4x4_KHR:s.COMPRESSED_RGBA_ASTC_4x4_KHR;if(i===Kc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_5x4_KHR:s.COMPRESSED_RGBA_ASTC_5x4_KHR;if(i===Jc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_5x5_KHR:s.COMPRESSED_RGBA_ASTC_5x5_KHR;if(i===jc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_6x5_KHR:s.COMPRESSED_RGBA_ASTC_6x5_KHR;if(i===Qc)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_6x6_KHR:s.COMPRESSED_RGBA_ASTC_6x6_KHR;if(i===eu)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_8x5_KHR:s.COMPRESSED_RGBA_ASTC_8x5_KHR;if(i===tu)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_8x6_KHR:s.COMPRESSED_RGBA_ASTC_8x6_KHR;if(i===nu)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_8x8_KHR:s.COMPRESSED_RGBA_ASTC_8x8_KHR;if(i===iu)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_10x5_KHR:s.COMPRESSED_RGBA_ASTC_10x5_KHR;if(i===ru)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_10x6_KHR:s.COMPRESSED_RGBA_ASTC_10x6_KHR;if(i===su)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_10x8_KHR:s.COMPRESSED_RGBA_ASTC_10x8_KHR;if(i===ou)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_10x10_KHR:s.COMPRESSED_RGBA_ASTC_10x10_KHR;if(i===au)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_12x10_KHR:s.COMPRESSED_RGBA_ASTC_12x10_KHR;if(i===lu)return o===xt?s.COMPRESSED_SRGB8_ALPHA8_ASTC_12x12_KHR:s.COMPRESSED_RGBA_ASTC_12x12_KHR}else return null;if(i===qo||i===cu||i===uu)if(s=e.get("EXT_texture_compression_bptc"),s!==null){if(i===qo)return o===xt?s.COMPRESSED_SRGB_ALPHA_BPTC_UNORM_EXT:s.COMPRESSED_RGBA_BPTC_UNORM_EXT;if(i===cu)return s.COMPRESSED_RGB_BPTC_SIGNED_FLOAT_EXT;if(i===uu)return s.COMPRESSED_RGB_BPTC_UNSIGNED_FLOAT_EXT}else return null;if(i===dp||i===hu||i===du||i===fu)if(s=e.get("EXT_texture_compression_rgtc"),s!==null){if(i===qo)return s.COMPRESSED_RED_RGTC1_EXT;if(i===hu)return s.COMPRESSED_SIGNED_RED_RGTC1_EXT;if(i===du)return s.COMPRESSED_RED_GREEN_RGTC2_EXT;if(i===fu)return s.COMPRESSED_SIGNED_RED_GREEN_RGTC2_EXT}else return null;return i===Zr?n.UNSIGNED_INT_24_8:n[i]!==void 0?n[i]:null}return{convert:t}}var Cu=class extends dn{constructor(e=[]){super(),this.isArrayCamera=!0,this.cameras=e}},zr=class extends Gt{constructor(){super(),this.isGroup=!0,this.type="Group"}},Yb={type:"move"},Cs=class{constructor(){this._targetRay=null,this._grip=null,this._hand=null}getHandSpace(){return this._hand===null&&(this._hand=new zr,this._hand.matrixAutoUpdate=!1,this._hand.visible=!1,this._hand.joints={},this._hand.inputState={pinching:!1}),this._hand}getTargetRaySpace(){return this._targetRay===null&&(this._targetRay=new zr,this._targetRay.matrixAutoUpdate=!1,this._targetRay.visible=!1,this._targetRay.hasLinearVelocity=!1,this._targetRay.linearVelocity=new F,this._targetRay.hasAngularVelocity=!1,this._targetRay.angularVelocity=new F),this._targetRay}getGripSpace(){return this._grip===null&&(this._grip=new zr,this._grip.matrixAutoUpdate=!1,this._grip.visible=!1,this._grip.hasLinearVelocity=!1,this._grip.linearVelocity=new F,this._grip.hasAngularVelocity=!1,this._grip.angularVelocity=new F),this._grip}dispatchEvent(e){return this._targetRay!==null&&this._targetRay.dispatchEvent(e),this._grip!==null&&this._grip.dispatchEvent(e),this._hand!==null&&this._hand.dispatchEvent(e),this}connect(e){if(e&&e.hand){let t=this._hand;if(t)for(let i of e.hand.values())this._getHandJoint(t,i)}return this.dispatchEvent({type:"connected",data:e}),this}disconnect(e){return this.dispatchEvent({type:"disconnected",data:e}),this._targetRay!==null&&(this._targetRay.visible=!1),this._grip!==null&&(this._grip.visible=!1),this._hand!==null&&(this._hand.visible=!1),this}update(e,t,i){let r=null,s=null,o=null,a=this._targetRay,l=this._grip,c=this._hand;if(e&&t.session.visibilityState!=="visible-blurred"){if(c&&e.hand){o=!0;for(let x of e.hand.values()){let m=t.getJointPose(x,i),p=this._getHandJoint(c,x);m!==null&&(p.matrix.fromArray(m.transform.matrix),p.matrix.decompose(p.position,p.rotation,p.scale),p.matrixWorldNeedsUpdate=!0,p.jointRadius=m.radius),p.visible=m!==null}let u=c.joints["index-finger-tip"],h=c.joints["thumb-tip"],d=u.position.distanceTo(h.position),f=.02,g=.005;c.inputState.pinching&&d>f+g?(c.inputState.pinching=!1,this.dispatchEvent({type:"pinchend",handedness:e.handedness,target:this})):!c.inputState.pinching&&d<=f-g&&(c.inputState.pinching=!0,this.dispatchEvent({type:"pinchstart",handedness:e.handedness,target:this}))}else l!==null&&e.gripSpace&&(s=t.getPose(e.gripSpace,i),s!==null&&(l.matrix.fromArray(s.transform.matrix),l.matrix.decompose(l.position,l.rotation,l.scale),l.matrixWorldNeedsUpdate=!0,s.linearVelocity?(l.hasLinearVelocity=!0,l.linearVelocity.copy(s.linearVelocity)):l.hasLinearVelocity=!1,s.angularVelocity?(l.hasAngularVelocity=!0,l.angularVelocity.copy(s.angularVelocity)):l.hasAngularVelocity=!1));a!==null&&(r=t.getPose(e.targetRaySpace,i),r===null&&s!==null&&(r=s),r!==null&&(a.matrix.fromArray(r.transform.matrix),a.matrix.decompose(a.position,a.rotation,a.scale),a.matrixWorldNeedsUpdate=!0,r.linearVelocity?(a.hasLinearVelocity=!0,a.linearVelocity.copy(r.linearVelocity)):a.hasLinearVelocity=!1,r.angularVelocity?(a.hasAngularVelocity=!0,a.angularVelocity.copy(r.angularVelocity)):a.hasAngularVelocity=!1,this.dispatchEvent(Yb)))}return a!==null&&(a.visible=r!==null),l!==null&&(l.visible=s!==null),c!==null&&(c.visible=o!==null),this}_getHandJoint(e,t){if(e.joints[t.jointName]===void 0){let i=new zr;i.matrixAutoUpdate=!1,i.visible=!1,e.joints[t.jointName]=i,e.add(i)}return e.joints[t.jointName]}},Zb=`
void main() {

	gl_Position = vec4( position, 1.0 );

}`,Kb=`
uniform sampler2DArray depthColor;
uniform float depthWidth;
uniform float depthHeight;

void main() {

	vec2 coord = vec2( gl_FragCoord.x / depthWidth, gl_FragCoord.y / depthHeight );

	if ( coord.x >= 1.0 ) {

		gl_FragDepth = texture( depthColor, vec3( coord.x - 1.0, coord.y, 1 ) ).r;

	} else {

		gl_FragDepth = texture( depthColor, vec3( coord.x, coord.y, 0 ) ).r;

	}

}`,Pu=class{constructor(){this.texture=null,this.mesh=null,this.depthNear=0,this.depthFar=0}init(e,t,i){if(this.texture===null){let r=new pn,s=e.properties.get(r);s.__webglTexture=t.texture,(t.depthNear!=i.depthNear||t.depthFar!=i.depthFar)&&(this.depthNear=t.depthNear,this.depthFar=t.depthFar),this.texture=r}}getMesh(e){if(this.texture!==null&&this.mesh===null){let t=e.cameras[0].viewport,i=new _n({vertexShader:Zb,fragmentShader:Kb,uniforms:{depthColor:{value:this.texture},depthWidth:{value:t.z},depthHeight:{value:t.w}}});this.mesh=new Ot(new ia(20,20),i)}return this.mesh}reset(){this.texture=null,this.mesh=null}getDepthTexture(){return this.texture}},Iu=class extends Ai{constructor(e,t){super();let i=this,r=null,s=1,o=null,a="local-floor",l=1,c=null,u=null,h=null,d=null,f=null,g=null,x=new Pu,m=t.getContextAttributes(),p=null,C=null,S=[],y=[],T=new Se,A=null,E=new dn;E.viewport=new yt;let I=new dn;I.viewport=new yt;let w=[E,I],_=new Cu,P=null,B=null;this.cameraAutoUpdate=!0,this.enabled=!1,this.isPresenting=!1,this.getController=function(j){let ie=S[j];return ie===void 0&&(ie=new Cs,S[j]=ie),ie.getTargetRaySpace()},this.getControllerGrip=function(j){let ie=S[j];return ie===void 0&&(ie=new Cs,S[j]=ie),ie.getGripSpace()},this.getHand=function(j){let ie=S[j];return ie===void 0&&(ie=new Cs,S[j]=ie),ie.getHandSpace()};function H(j){let ie=y.indexOf(j.inputSource);if(ie===-1)return;let Me=S[ie];Me!==void 0&&(Me.update(j.inputSource,j.frame,c||o),Me.dispatchEvent({type:j.type,data:j.inputSource}))}function W(){r.removeEventListener("select",H),r.removeEventListener("selectstart",H),r.removeEventListener("selectend",H),r.removeEventListener("squeeze",H),r.removeEventListener("squeezestart",H),r.removeEventListener("squeezeend",H),r.removeEventListener("end",W),r.removeEventListener("inputsourceschange",J);for(let j=0;j<S.length;j++){let ie=y[j];ie!==null&&(y[j]=null,S[j].disconnect(ie))}P=null,B=null,x.reset(),e.setRenderTarget(p),f=null,d=null,h=null,r=null,C=null,ze.stop(),i.isPresenting=!1,e.setPixelRatio(A),e.setSize(T.width,T.height,!1),i.dispatchEvent({type:"sessionend"})}this.setFramebufferScaleFactor=function(j){s=j,i.isPresenting===!0&&console.warn("THREE.WebXRManager: Cannot change framebuffer scale while presenting.")},this.setReferenceSpaceType=function(j){a=j,i.isPresenting===!0&&console.warn("THREE.WebXRManager: Cannot change reference space type while presenting.")},this.getReferenceSpace=function(){return c||o},this.setReferenceSpace=function(j){c=j},this.getBaseLayer=function(){return d!==null?d:f},this.getBinding=function(){return h},this.getFrame=function(){return g},this.getSession=function(){return r},this.setSession=async function(j){if(r=j,r!==null){if(p=e.getRenderTarget(),r.addEventListener("select",H),r.addEventListener("selectstart",H),r.addEventListener("selectend",H),r.addEventListener("squeeze",H),r.addEventListener("squeezestart",H),r.addEventListener("squeezeend",H),r.addEventListener("end",W),r.addEventListener("inputsourceschange",J),m.xrCompatible!==!0&&await t.makeXRCompatible(),A=e.getPixelRatio(),e.getSize(T),r.renderState.layers===void 0){let ie={antialias:m.antialias,alpha:!0,depth:m.depth,stencil:m.stencil,framebufferScaleFactor:s};f=new XRWebGLLayer(r,t,ie),r.updateRenderState({baseLayer:f}),e.setPixelRatio(1),e.setSize(f.framebufferWidth,f.framebufferHeight,!1),C=new ai(f.framebufferWidth,f.framebufferHeight,{format:Ln,type:oi,colorSpace:e.outputColorSpace,stencilBuffer:m.stencil})}else{let ie=null,Me=null,se=null;m.depth&&(se=m.stencil?t.DEPTH24_STENCIL8:t.DEPTH_COMPONENT24,ie=m.stencil?Kr:Gr,Me=m.stencil?Zr:nr);let Pe={colorFormat:t.RGBA8,depthFormat:se,scaleFactor:s};h=new XRWebGLBinding(r,t),d=h.createProjectionLayer(Pe),r.updateRenderState({layers:[d]}),e.setPixelRatio(1),e.setSize(d.textureWidth,d.textureHeight,!1),C=new ai(d.textureWidth,d.textureHeight,{format:Ln,type:oi,depthTexture:new sa(d.textureWidth,d.textureHeight,Me,void 0,void 0,void 0,void 0,void 0,void 0,ie),stencilBuffer:m.stencil,colorSpace:e.outputColorSpace,samples:m.antialias?4:0,resolveDepthBuffer:d.ignoreDepthValues===!1})}C.isXRRenderTarget=!0,this.setFoveation(l),c=null,o=await r.requestReferenceSpace(a),ze.setContext(r),ze.start(),i.isPresenting=!0,i.dispatchEvent({type:"sessionstart"})}},this.getEnvironmentBlendMode=function(){if(r!==null)return r.environmentBlendMode},this.getDepthTexture=function(){return x.getDepthTexture()};function J(j){for(let ie=0;ie<j.removed.length;ie++){let Me=j.removed[ie],se=y.indexOf(Me);se>=0&&(y[se]=null,S[se].disconnect(Me))}for(let ie=0;ie<j.added.length;ie++){let Me=j.added[ie],se=y.indexOf(Me);if(se===-1){for(let ke=0;ke<S.length;ke++)if(ke>=y.length){y.push(Me),se=ke;break}else if(y[ke]===null){y[ke]=Me,se=ke;break}if(se===-1)break}let Pe=S[se];Pe&&Pe.connect(Me)}}let q=new F,ne=new F;function $(j,ie,Me){q.setFromMatrixPosition(ie.matrixWorld),ne.setFromMatrixPosition(Me.matrixWorld);let se=q.distanceTo(ne),Pe=ie.projectionMatrix.elements,ke=Me.projectionMatrix.elements,He=Pe[14]/(Pe[10]-1),nt=Pe[14]/(Pe[10]+1),te=(Pe[9]+1)/Pe[5],ce=(Pe[9]-1)/Pe[5],L=(Pe[8]-1)/Pe[0],Ne=(ke[8]+1)/ke[0],re=He*L,Re=He*Ne,he=se/(-L+Ne),Ve=he*-L;if(ie.matrixWorld.decompose(j.position,j.quaternion,j.scale),j.translateX(Ve),j.translateZ(he),j.matrixWorld.compose(j.position,j.quaternion,j.scale),j.matrixWorldInverse.copy(j.matrixWorld).invert(),Pe[10]===-1)j.projectionMatrix.copy(ie.projectionMatrix),j.projectionMatrixInverse.copy(ie.projectionMatrixInverse);else{let Te=He+he,R=nt+he,v=re-Ve,G=Re+(se-Ve),D=te*nt/R*Te,V=ce*nt/R*Te;j.projectionMatrix.makePerspective(v,G,D,V,Te,R),j.projectionMatrixInverse.copy(j.projectionMatrix).invert()}}function fe(j,ie){ie===null?j.matrixWorld.copy(j.matrix):j.matrixWorld.multiplyMatrices(ie.matrixWorld,j.matrix),j.matrixWorldInverse.copy(j.matrixWorld).invert()}this.updateCamera=function(j){if(r===null)return;let ie=j.near,Me=j.far;x.texture!==null&&(x.depthNear>0&&(ie=x.depthNear),x.depthFar>0&&(Me=x.depthFar)),_.near=I.near=E.near=ie,_.far=I.far=E.far=Me,(P!==_.near||B!==_.far)&&(r.updateRenderState({depthNear:_.near,depthFar:_.far}),P=_.near,B=_.far),E.layers.mask=j.layers.mask|2,I.layers.mask=j.layers.mask|4,_.layers.mask=E.layers.mask|I.layers.mask;let se=j.parent,Pe=_.cameras;fe(_,se);for(let ke=0;ke<Pe.length;ke++)fe(Pe[ke],se);Pe.length===2?$(_,E,I):_.projectionMatrix.copy(E.projectionMatrix),we(j,_,se)};function we(j,ie,Me){Me===null?j.matrix.copy(ie.matrixWorld):(j.matrix.copy(Me.matrixWorld),j.matrix.invert(),j.matrix.multiply(ie.matrixWorld)),j.matrix.decompose(j.position,j.quaternion,j.scale),j.updateMatrixWorld(!0),j.projectionMatrix.copy(ie.projectionMatrix),j.projectionMatrixInverse.copy(ie.projectionMatrixInverse),j.isPerspectiveCamera&&(j.fov=Ns*2*Math.atan(1/j.projectionMatrix.elements[5]),j.zoom=1)}this.getCamera=function(){return _},this.getFoveation=function(){if(!(d===null&&f===null))return l},this.setFoveation=function(j){l=j,d!==null&&(d.fixedFoveation=j),f!==null&&f.fixedFoveation!==void 0&&(f.fixedFoveation=j)},this.hasDepthSensing=function(){return x.texture!==null},this.getDepthSensingMesh=function(){return x.getMesh(_)};let Ce=null;function Ue(j,ie){if(u=ie.getViewerPose(c||o),g=ie,u!==null){let Me=u.views;f!==null&&(e.setRenderTargetFramebuffer(C,f.framebuffer),e.setRenderTarget(C));let se=!1;Me.length!==_.cameras.length&&(_.cameras.length=0,se=!0);for(let ke=0;ke<Me.length;ke++){let He=Me[ke],nt=null;if(f!==null)nt=f.getViewport(He);else{let ce=h.getViewSubImage(d,He);nt=ce.viewport,ke===0&&(e.setRenderTargetTextures(C,ce.colorTexture,d.ignoreDepthValues?void 0:ce.depthStencilTexture),e.setRenderTarget(C))}let te=w[ke];te===void 0&&(te=new dn,te.layers.enable(ke),te.viewport=new yt,w[ke]=te),te.matrix.fromArray(He.transform.matrix),te.matrix.decompose(te.position,te.quaternion,te.scale),te.projectionMatrix.fromArray(He.projectionMatrix),te.projectionMatrixInverse.copy(te.projectionMatrix).invert(),te.viewport.set(nt.x,nt.y,nt.width,nt.height),ke===0&&(_.matrix.copy(te.matrix),_.matrix.decompose(_.position,_.quaternion,_.scale)),se===!0&&_.cameras.push(te)}let Pe=r.enabledFeatures;if(Pe&&Pe.includes("depth-sensing")){let ke=h.getDepthInformation(Me[0]);ke&&ke.isValid&&ke.texture&&x.init(e,ke,r.renderState)}}for(let Me=0;Me<S.length;Me++){let se=y[Me],Pe=S[Me];se!==null&&Pe!==void 0&&Pe.update(se,ie,c||o)}Ce&&Ce(j,ie),ie.detectedPlanes&&i.dispatchEvent({type:"planesdetected",data:ie}),g=null}let ze=new _p;ze.setAnimationLoop(Ue),this.setAnimationLoop=function(j){Ce=j},this.dispose=function(){}}},Zi=new Hn,Jb=new at;function jb(n,e){function t(m,p){m.matrixAutoUpdate===!0&&m.updateMatrix(),p.value.copy(m.matrix)}function i(m,p){p.color.getRGB(m.fogColor.value,yp(n)),p.isFog?(m.fogNear.value=p.near,m.fogFar.value=p.far):p.isFogExp2&&(m.fogDensity.value=p.density)}function r(m,p,C,S,y){p.isMeshBasicMaterial||p.isMeshLambertMaterial?s(m,p):p.isMeshToonMaterial?(s(m,p),h(m,p)):p.isMeshPhongMaterial?(s(m,p),u(m,p)):p.isMeshStandardMaterial?(s(m,p),d(m,p),p.isMeshPhysicalMaterial&&f(m,p,y)):p.isMeshMatcapMaterial?(s(m,p),g(m,p)):p.isMeshDepthMaterial?s(m,p):p.isMeshDistanceMaterial?(s(m,p),x(m,p)):p.isMeshNormalMaterial?s(m,p):p.isLineBasicMaterial?(o(m,p),p.isLineDashedMaterial&&a(m,p)):p.isPointsMaterial?l(m,p,C,S):p.isSpriteMaterial?c(m,p):p.isShadowMaterial?(m.color.value.copy(p.color),m.opacity.value=p.opacity):p.isShaderMaterial&&(p.uniformsNeedUpdate=!1)}function s(m,p){m.opacity.value=p.opacity,p.color&&m.diffuse.value.copy(p.color),p.emissive&&m.emissive.value.copy(p.emissive).multiplyScalar(p.emissiveIntensity),p.map&&(m.map.value=p.map,t(p.map,m.mapTransform)),p.alphaMap&&(m.alphaMap.value=p.alphaMap,t(p.alphaMap,m.alphaMapTransform)),p.bumpMap&&(m.bumpMap.value=p.bumpMap,t(p.bumpMap,m.bumpMapTransform),m.bumpScale.value=p.bumpScale,p.side===sn&&(m.bumpScale.value*=-1)),p.normalMap&&(m.normalMap.value=p.normalMap,t(p.normalMap,m.normalMapTransform),m.normalScale.value.copy(p.normalScale),p.side===sn&&m.normalScale.value.negate()),p.displacementMap&&(m.displacementMap.value=p.displacementMap,t(p.displacementMap,m.displacementMapTransform),m.displacementScale.value=p.displacementScale,m.displacementBias.value=p.displacementBias),p.emissiveMap&&(m.emissiveMap.value=p.emissiveMap,t(p.emissiveMap,m.emissiveMapTransform)),p.specularMap&&(m.specularMap.value=p.specularMap,t(p.specularMap,m.specularMapTransform)),p.alphaTest>0&&(m.alphaTest.value=p.alphaTest);let C=e.get(p),S=C.envMap,y=C.envMapRotation;S&&(m.envMap.value=S,Zi.copy(y),Zi.x*=-1,Zi.y*=-1,Zi.z*=-1,S.isCubeTexture&&S.isRenderTargetTexture===!1&&(Zi.y*=-1,Zi.z*=-1),m.envMapRotation.value.setFromMatrix4(Jb.makeRotationFromEuler(Zi)),m.flipEnvMap.value=S.isCubeTexture&&S.isRenderTargetTexture===!1?-1:1,m.reflectivity.value=p.reflectivity,m.ior.value=p.ior,m.refractionRatio.value=p.refractionRatio),p.lightMap&&(m.lightMap.value=p.lightMap,m.lightMapIntensity.value=p.lightMapIntensity,t(p.lightMap,m.lightMapTransform)),p.aoMap&&(m.aoMap.value=p.aoMap,m.aoMapIntensity.value=p.aoMapIntensity,t(p.aoMap,m.aoMapTransform))}function o(m,p){m.diffuse.value.copy(p.color),m.opacity.value=p.opacity,p.map&&(m.map.value=p.map,t(p.map,m.mapTransform))}function a(m,p){m.dashSize.value=p.dashSize,m.totalSize.value=p.dashSize+p.gapSize,m.scale.value=p.scale}function l(m,p,C,S){m.diffuse.value.copy(p.color),m.opacity.value=p.opacity,m.size.value=p.size*C,m.scale.value=S*.5,p.map&&(m.map.value=p.map,t(p.map,m.uvTransform)),p.alphaMap&&(m.alphaMap.value=p.alphaMap,t(p.alphaMap,m.alphaMapTransform)),p.alphaTest>0&&(m.alphaTest.value=p.alphaTest)}function c(m,p){m.diffuse.value.copy(p.color),m.opacity.value=p.opacity,m.rotation.value=p.rotation,p.map&&(m.map.value=p.map,t(p.map,m.mapTransform)),p.alphaMap&&(m.alphaMap.value=p.alphaMap,t(p.alphaMap,m.alphaMapTransform)),p.alphaTest>0&&(m.alphaTest.value=p.alphaTest)}function u(m,p){m.specular.value.copy(p.specular),m.shininess.value=Math.max(p.shininess,1e-4)}function h(m,p){p.gradientMap&&(m.gradientMap.value=p.gradientMap)}function d(m,p){m.metalness.value=p.metalness,p.metalnessMap&&(m.metalnessMap.value=p.metalnessMap,t(p.metalnessMap,m.metalnessMapTransform)),m.roughness.value=p.roughness,p.roughnessMap&&(m.roughnessMap.value=p.roughnessMap,t(p.roughnessMap,m.roughnessMapTransform)),p.envMap&&(m.envMapIntensity.value=p.envMapIntensity)}function f(m,p,C){m.ior.value=p.ior,p.sheen>0&&(m.sheenColor.value.copy(p.sheenColor).multiplyScalar(p.sheen),m.sheenRoughness.value=p.sheenRoughness,p.sheenColorMap&&(m.sheenColorMap.value=p.sheenColorMap,t(p.sheenColorMap,m.sheenColorMapTransform)),p.sheenRoughnessMap&&(m.sheenRoughnessMap.value=p.sheenRoughnessMap,t(p.sheenRoughnessMap,m.sheenRoughnessMapTransform))),p.clearcoat>0&&(m.clearcoat.value=p.clearcoat,m.clearcoatRoughness.value=p.clearcoatRoughness,p.clearcoatMap&&(m.clearcoatMap.value=p.clearcoatMap,t(p.clearcoatMap,m.clearcoatMapTransform)),p.clearcoatRoughnessMap&&(m.clearcoatRoughnessMap.value=p.clearcoatRoughnessMap,t(p.clearcoatRoughnessMap,m.clearcoatRoughnessMapTransform)),p.clearcoatNormalMap&&(m.clearcoatNormalMap.value=p.clearcoatNormalMap,t(p.clearcoatNormalMap,m.clearcoatNormalMapTransform),m.clearcoatNormalScale.value.copy(p.clearcoatNormalScale),p.side===sn&&m.clearcoatNormalScale.value.negate())),p.dispersion>0&&(m.dispersion.value=p.dispersion),p.iridescence>0&&(m.iridescence.value=p.iridescence,m.iridescenceIOR.value=p.iridescenceIOR,m.iridescenceThicknessMinimum.value=p.iridescenceThicknessRange[0],m.iridescenceThicknessMaximum.value=p.iridescenceThicknessRange[1],p.iridescenceMap&&(m.iridescenceMap.value=p.iridescenceMap,t(p.iridescenceMap,m.iridescenceMapTransform)),p.iridescenceThicknessMap&&(m.iridescenceThicknessMap.value=p.iridescenceThicknessMap,t(p.iridescenceThicknessMap,m.iridescenceThicknessMapTransform))),p.transmission>0&&(m.transmission.value=p.transmission,m.transmissionSamplerMap.value=C.texture,m.transmissionSamplerSize.value.set(C.width,C.height),p.transmissionMap&&(m.transmissionMap.value=p.transmissionMap,t(p.transmissionMap,m.transmissionMapTransform)),m.thickness.value=p.thickness,p.thicknessMap&&(m.thicknessMap.value=p.thicknessMap,t(p.thicknessMap,m.thicknessMapTransform)),m.attenuationDistance.value=p.attenuationDistance,m.attenuationColor.value.copy(p.attenuationColor)),p.anisotropy>0&&(m.anisotropyVector.value.set(p.anisotropy*Math.cos(p.anisotropyRotation),p.anisotropy*Math.sin(p.anisotropyRotation)),p.anisotropyMap&&(m.anisotropyMap.value=p.anisotropyMap,t(p.anisotropyMap,m.anisotropyMapTransform))),m.specularIntensity.value=p.specularIntensity,m.specularColor.value.copy(p.specularColor),p.specularColorMap&&(m.specularColorMap.value=p.specularColorMap,t(p.specularColorMap,m.specularColorMapTransform)),p.specularIntensityMap&&(m.specularIntensityMap.value=p.specularIntensityMap,t(p.specularIntensityMap,m.specularIntensityMapTransform))}function g(m,p){p.matcap&&(m.matcap.value=p.matcap)}function x(m,p){let C=e.get(p).light;m.referencePosition.value.setFromMatrixPosition(C.matrixWorld),m.nearDistance.value=C.shadow.camera.near,m.farDistance.value=C.shadow.camera.far}return{refreshFogUniforms:i,refreshMaterialUniforms:r}}function Qb(n,e,t,i){let r={},s={},o=[],a=n.getParameter(n.MAX_UNIFORM_BUFFER_BINDINGS);function l(C,S){let y=S.program;i.uniformBlockBinding(C,y)}function c(C,S){let y=r[C.id];y===void 0&&(g(C),y=u(C),r[C.id]=y,C.addEventListener("dispose",m));let T=S.program;i.updateUBOMapping(C,T);let A=e.render.frame;s[C.id]!==A&&(d(C),s[C.id]=A)}function u(C){let S=h();C.__bindingPointIndex=S;let y=n.createBuffer(),T=C.__size,A=C.usage;return n.bindBuffer(n.UNIFORM_BUFFER,y),n.bufferData(n.UNIFORM_BUFFER,T,A),n.bindBuffer(n.UNIFORM_BUFFER,null),n.bindBufferBase(n.UNIFORM_BUFFER,S,y),y}function h(){for(let C=0;C<a;C++)if(o.indexOf(C)===-1)return o.push(C),C;return console.error("THREE.WebGLRenderer: Maximum number of simultaneously usable uniforms groups reached."),0}function d(C){let S=r[C.id],y=C.uniforms,T=C.__cache;n.bindBuffer(n.UNIFORM_BUFFER,S);for(let A=0,E=y.length;A<E;A++){let I=Array.isArray(y[A])?y[A]:[y[A]];for(let w=0,_=I.length;w<_;w++){let P=I[w];if(f(P,A,w,T)===!0){let B=P.__offset,H=Array.isArray(P.value)?P.value:[P.value],W=0;for(let J=0;J<H.length;J++){let q=H[J],ne=x(q);typeof q=="number"||typeof q=="boolean"?(P.__data[0]=q,n.bufferSubData(n.UNIFORM_BUFFER,B+W,P.__data)):q.isMatrix3?(P.__data[0]=q.elements[0],P.__data[1]=q.elements[1],P.__data[2]=q.elements[2],P.__data[3]=0,P.__data[4]=q.elements[3],P.__data[5]=q.elements[4],P.__data[6]=q.elements[5],P.__data[7]=0,P.__data[8]=q.elements[6],P.__data[9]=q.elements[7],P.__data[10]=q.elements[8],P.__data[11]=0):(q.toArray(P.__data,W),W+=ne.storage/Float32Array.BYTES_PER_ELEMENT)}n.bufferSubData(n.UNIFORM_BUFFER,B,P.__data)}}}n.bindBuffer(n.UNIFORM_BUFFER,null)}function f(C,S,y,T){let A=C.value,E=S+"_"+y;if(T[E]===void 0)return typeof A=="number"||typeof A=="boolean"?T[E]=A:T[E]=A.clone(),!0;{let I=T[E];if(typeof A=="number"||typeof A=="boolean"){if(I!==A)return T[E]=A,!0}else if(I.equals(A)===!1)return I.copy(A),!0}return!1}function g(C){let S=C.uniforms,y=0,T=16;for(let E=0,I=S.length;E<I;E++){let w=Array.isArray(S[E])?S[E]:[S[E]];for(let _=0,P=w.length;_<P;_++){let B=w[_],H=Array.isArray(B.value)?B.value:[B.value];for(let W=0,J=H.length;W<J;W++){let q=H[W],ne=x(q),$=y%T,fe=$%ne.boundary,we=$+fe;y+=fe,we!==0&&T-we<ne.storage&&(y+=T-we),B.__data=new Float32Array(ne.storage/Float32Array.BYTES_PER_ELEMENT),B.__offset=y,y+=ne.storage}}}let A=y%T;return A>0&&(y+=T-A),C.__size=y,C.__cache={},this}function x(C){let S={boundary:0,storage:0};return typeof C=="number"||typeof C=="boolean"?(S.boundary=4,S.storage=4):C.isVector2?(S.boundary=8,S.storage=8):C.isVector3||C.isColor?(S.boundary=16,S.storage=12):C.isVector4?(S.boundary=16,S.storage=16):C.isMatrix3?(S.boundary=48,S.storage=48):C.isMatrix4?(S.boundary=64,S.storage=64):C.isTexture?console.warn("THREE.WebGLRenderer: Texture samplers can not be part of an uniforms group."):console.warn("THREE.WebGLRenderer: Unsupported uniform value type.",C),S}function m(C){let S=C.target;S.removeEventListener("dispose",m);let y=o.indexOf(S.__bindingPointIndex);o.splice(y,1),n.deleteBuffer(r[S.id]),delete r[S.id],delete s[S.id]}function p(){for(let C in r)n.deleteBuffer(r[C]);o=[],r={},s={}}return{bind:l,update:c,dispose:p}}var oa=class{constructor(e={}){let{canvas:t=ry(),context:i=null,depth:r=!0,stencil:s=!1,alpha:o=!1,antialias:a=!1,premultipliedAlpha:l=!0,preserveDrawingBuffer:c=!1,powerPreference:u="default",failIfMajorPerformanceCaveat:h=!1,reverseDepthBuffer:d=!1}=e;this.isWebGLRenderer=!0;let f;if(i!==null){if(typeof WebGLRenderingContext<"u"&&i instanceof WebGLRenderingContext)throw new Error("THREE.WebGLRenderer: WebGL 1 is not supported since r163.");f=i.getContextAttributes().alpha}else f=o;let g=new Uint32Array(4),x=new Int32Array(4),m=null,p=null,C=[],S=[];this.domElement=t,this.debug={checkShaderErrors:!0,onShaderError:null},this.autoClear=!0,this.autoClearColor=!0,this.autoClearDepth=!0,this.autoClearStencil=!0,this.sortObjects=!0,this.clippingPlanes=[],this.localClippingEnabled=!1,this._outputColorSpace=xn,this.toneMapping=wi,this.toneMappingExposure=1;let y=this,T=!1,A=0,E=0,I=null,w=-1,_=null,P=new yt,B=new yt,H=null,W=new Qe(0),J=0,q=t.width,ne=t.height,$=1,fe=null,we=null,Ce=new yt(0,0,q,ne),Ue=new yt(0,0,q,ne),ze=!1,j=new Os,ie=!1,Me=!1,se=new at,Pe=new at,ke=new F,He=new yt,nt={background:null,fog:null,environment:null,overrideMaterial:null,isScene:!0},te=!1;function ce(){return I===null?$:1}let L=i;function Ne(M,O){return t.getContext(M,O)}try{let M={alpha:!0,depth:r,stencil:s,antialias:a,premultipliedAlpha:l,preserveDrawingBuffer:c,powerPreference:u,failIfMajorPerformanceCaveat:h};if("setAttribute"in t&&t.setAttribute("data-engine",`three.js r${ih}`),t.addEventListener("webglcontextlost",ee,!1),t.addEventListener("webglcontextrestored",pe,!1),t.addEventListener("webglcontextcreationerror",Ae,!1),L===null){let O="webgl2";if(L=Ne(O,M),L===null)throw Ne(O)?new Error("Error creating WebGL context with your selected attributes."):new Error("Error creating WebGL context.")}}catch(M){throw console.error("THREE.WebGLRenderer: "+M.message),M}let re,Re,he,Ve,Te,R,v,G,D,V,Z,le,oe,ge,Be,Q,xe,Ie,ae,_e,We,Xe,Je,U;function ye(){re=new mv(L),re.init(),Xe=new qb(L,re),Re=new cv(L,re,e,Xe),he=new Wb(L,re),Re.reverseDepthBuffer&&d&&he.buffers.depth.setReversed(!0),Ve=new yv(L),Te=new Ib,R=new $b(L,re,he,Te,Re,Xe,Ve),v=new hv(y),G=new pv(y),D=new Ey(L),Je=new av(L,D),V=new gv(L,D,Ve,Je),Z=new vv(L,V,D,Ve),ae=new _v(L,Re,R),Q=new uv(Te),le=new Pb(y,v,G,re,Re,Je,Q),oe=new jb(y,Te),ge=new Db,Be=new Bb(re),Ie=new ov(y,v,G,he,Z,f,l),xe=new Vb(y,Z,Re),U=new Qb(L,Ve,Re,he),_e=new lv(L,re,Ve),We=new xv(L,re,Ve),Ve.programs=le.programs,y.capabilities=Re,y.extensions=re,y.properties=Te,y.renderLists=ge,y.shadowMap=xe,y.state=he,y.info=Ve}ye();let K=new Iu(y,L);this.xr=K,this.getContext=function(){return L},this.getContextAttributes=function(){return L.getContextAttributes()},this.forceContextLoss=function(){let M=re.get("WEBGL_lose_context");M&&M.loseContext()},this.forceContextRestore=function(){let M=re.get("WEBGL_lose_context");M&&M.restoreContext()},this.getPixelRatio=function(){return $},this.setPixelRatio=function(M){M!==void 0&&($=M,this.setSize(q,ne,!1))},this.getSize=function(M){return M.set(q,ne)},this.setSize=function(M,O,X=!0){if(K.isPresenting){console.warn("THREE.WebGLRenderer: Can't change size while VR device is presenting.");return}q=M,ne=O,t.width=Math.floor(M*$),t.height=Math.floor(O*$),X===!0&&(t.style.width=M+"px",t.style.height=O+"px"),this.setViewport(0,0,M,O)},this.getDrawingBufferSize=function(M){return M.set(q*$,ne*$).floor()},this.setDrawingBufferSize=function(M,O,X){q=M,ne=O,$=X,t.width=Math.floor(M*X),t.height=Math.floor(O*X),this.setViewport(0,0,M,O)},this.getCurrentViewport=function(M){return M.copy(P)},this.getViewport=function(M){return M.copy(Ce)},this.setViewport=function(M,O,X,Y){M.isVector4?Ce.set(M.x,M.y,M.z,M.w):Ce.set(M,O,X,Y),he.viewport(P.copy(Ce).multiplyScalar($).round())},this.getScissor=function(M){return M.copy(Ue)},this.setScissor=function(M,O,X,Y){M.isVector4?Ue.set(M.x,M.y,M.z,M.w):Ue.set(M,O,X,Y),he.scissor(B.copy(Ue).multiplyScalar($).round())},this.getScissorTest=function(){return ze},this.setScissorTest=function(M){he.setScissorTest(ze=M)},this.setOpaqueSort=function(M){fe=M},this.setTransparentSort=function(M){we=M},this.getClearColor=function(M){return M.copy(Ie.getClearColor())},this.setClearColor=function(){Ie.setClearColor.apply(Ie,arguments)},this.getClearAlpha=function(){return Ie.getClearAlpha()},this.setClearAlpha=function(){Ie.setClearAlpha.apply(Ie,arguments)},this.clear=function(M=!0,O=!0,X=!0){let Y=0;if(M){let z=!1;if(I!==null){let de=I.texture.format;z=de===uh||de===ch||de===lh}if(z){let de=I.texture.type,Ee=de===oi||de===nr||de===Ds||de===Zr||de===sh||de===oh,De=Ie.getClearColor(),Fe=Ie.getClearAlpha(),qe=De.r,Ye=De.g,Oe=De.b;Ee?(g[0]=qe,g[1]=Ye,g[2]=Oe,g[3]=Fe,L.clearBufferuiv(L.COLOR,0,g)):(x[0]=qe,x[1]=Ye,x[2]=Oe,x[3]=Fe,L.clearBufferiv(L.COLOR,0,x))}else Y|=L.COLOR_BUFFER_BIT}O&&(Y|=L.DEPTH_BUFFER_BIT),X&&(Y|=L.STENCIL_BUFFER_BIT,this.state.buffers.stencil.setMask(4294967295)),L.clear(Y)},this.clearColor=function(){this.clear(!0,!1,!1)},this.clearDepth=function(){this.clear(!1,!0,!1)},this.clearStencil=function(){this.clear(!1,!1,!0)},this.dispose=function(){t.removeEventListener("webglcontextlost",ee,!1),t.removeEventListener("webglcontextrestored",pe,!1),t.removeEventListener("webglcontextcreationerror",Ae,!1),ge.dispose(),Be.dispose(),Te.dispose(),v.dispose(),G.dispose(),Z.dispose(),Je.dispose(),U.dispose(),le.dispose(),K.dispose(),K.removeEventListener("sessionstart",jt),K.removeEventListener("sessionend",pr),Mn.stop()};function ee(M){M.preventDefault(),console.log("THREE.WebGLRenderer: Context Lost."),T=!0}function pe(){console.log("THREE.WebGLRenderer: Context Restored."),T=!1;let M=Ve.autoReset,O=xe.enabled,X=xe.autoUpdate,Y=xe.needsUpdate,z=xe.type;ye(),Ve.autoReset=M,xe.enabled=O,xe.autoUpdate=X,xe.needsUpdate=Y,xe.type=z}function Ae(M){console.error("THREE.WebGLRenderer: A WebGL context could not be created. Reason: ",M.statusMessage)}function je(M){let O=M.target;O.removeEventListener("dispose",je),vt(O)}function vt(M){wt(M),Te.remove(M)}function wt(M){let O=Te.get(M).programs;O!==void 0&&(O.forEach(function(X){le.releaseProgram(X)}),M.isShaderMaterial&&le.releaseShaderCache(M))}this.renderBufferDirect=function(M,O,X,Y,z,de){O===null&&(O=nt);let Ee=z.isMesh&&z.matrixWorld.determinant()<0,De=Xa(M,O,X,Y,z);he.setMaterial(Y,Ee);let Fe=X.index,qe=1;if(Y.wireframe===!0){if(Fe=V.getWireframeAttribute(X),Fe===void 0)return;qe=2}let Ye=X.drawRange,Oe=X.attributes.position,ot=Ye.start*qe,ft=(Ye.start+Ye.count)*qe;de!==null&&(ot=Math.max(ot,de.start*qe),ft=Math.min(ft,(de.start+de.count)*qe)),Fe!==null?(ot=Math.max(ot,0),ft=Math.min(ft,Fe.count)):Oe!=null&&(ot=Math.max(ot,0),ft=Math.min(ft,Oe.count));let Ze=ft-ot;if(Ze<0||Ze===1/0)return;Je.setup(z,Y,De,X,Fe);let b,N=_e;if(Fe!==null&&(b=D.get(Fe),N=We,N.setIndex(b)),z.isMesh)Y.wireframe===!0?(he.setLineWidth(Y.wireframeLinewidth*ce()),N.setMode(L.LINES)):N.setMode(L.TRIANGLES);else if(z.isLine){let k=Y.linewidth;k===void 0&&(k=1),he.setLineWidth(k*ce()),z.isLineSegments?N.setMode(L.LINES):z.isLineLoop?N.setMode(L.LINE_LOOP):N.setMode(L.LINE_STRIP)}else z.isPoints?N.setMode(L.POINTS):z.isSprite&&N.setMode(L.TRIANGLES);if(z.isBatchedMesh)if(z._multiDrawInstances!==null)N.renderMultiDrawInstances(z._multiDrawStarts,z._multiDrawCounts,z._multiDrawCount,z._multiDrawInstances);else if(re.get("WEBGL_multi_draw"))N.renderMultiDraw(z._multiDrawStarts,z._multiDrawCounts,z._multiDrawCount);else{let k=z._multiDrawStarts,ve=z._multiDrawCounts,me=z._multiDrawCount,$e=Fe?D.get(Fe).bytesPerElement:1,ut=Te.get(Y).currentProgram.getUniforms();for(let it=0;it<me;it++)ut.setValue(L,"_gl_DrawID",it),N.render(k[it]/$e,ve[it])}else if(z.isInstancedMesh)N.renderInstances(ot,Ze,z.count);else if(X.isInstancedBufferGeometry){let k=X._maxInstanceCount!==void 0?X._maxInstanceCount:1/0,ve=Math.min(X.instanceCount,k);N.renderInstances(ot,Ze,ve)}else N.render(ot,Ze)};function st(M,O,X){M.transparent===!0&&M.side===ii&&M.forceSinglePass===!1?(M.side=sn,M.needsUpdate=!0,qn(M,O,X),M.side=Ei,M.needsUpdate=!0,qn(M,O,X),M.side=ii):qn(M,O,X)}this.compile=function(M,O,X=null){X===null&&(X=M),p=Be.get(X),p.init(O),S.push(p),X.traverseVisible(function(z){z.isLight&&z.layers.test(O.layers)&&(p.pushLight(z),z.castShadow&&p.pushShadow(z))}),M!==X&&M.traverseVisible(function(z){z.isLight&&z.layers.test(O.layers)&&(p.pushLight(z),z.castShadow&&p.pushShadow(z))}),p.setupLights();let Y=new Set;return M.traverse(function(z){if(!(z.isMesh||z.isPoints||z.isLine||z.isSprite))return;let de=z.material;if(de)if(Array.isArray(de))for(let Ee=0;Ee<de.length;Ee++){let De=de[Ee];st(De,X,z),Y.add(De)}else st(de,X,z),Y.add(de)}),S.pop(),p=null,Y},this.compileAsync=function(M,O,X=null){let Y=this.compile(M,O,X);return new Promise(z=>{function de(){if(Y.forEach(function(Ee){Te.get(Ee).currentProgram.isReady()&&Y.delete(Ee)}),Y.size===0){z(M);return}setTimeout(de,10)}re.get("KHR_parallel_shader_compile")!==null?de():setTimeout(de,10)})};let ln=null;function bn(M){ln&&ln(M)}function jt(){Mn.stop()}function pr(){Mn.start()}let Mn=new _p;Mn.setAnimationLoop(bn),typeof self<"u"&&Mn.setContext(self),this.setAnimationLoop=function(M){ln=M,K.setAnimationLoop(M),M===null?Mn.stop():Mn.start()},K.addEventListener("sessionstart",jt),K.addEventListener("sessionend",pr),this.render=function(M,O){if(O!==void 0&&O.isCamera!==!0){console.error("THREE.WebGLRenderer.render: camera is not an instance of THREE.Camera.");return}if(T===!0)return;if(M.matrixWorldAutoUpdate===!0&&M.updateMatrixWorld(),O.parent===null&&O.matrixWorldAutoUpdate===!0&&O.updateMatrixWorld(),K.enabled===!0&&K.isPresenting===!0&&(K.cameraAutoUpdate===!0&&K.updateCamera(O),O=K.getCamera()),M.isScene===!0&&M.onBeforeRender(y,M,O,I),p=Be.get(M,S.length),p.init(O),S.push(p),Pe.multiplyMatrices(O.projectionMatrix,O.matrixWorldInverse),j.setFromProjectionMatrix(Pe),Me=this.localClippingEnabled,ie=Q.init(this.clippingPlanes,Me),m=ge.get(M,C.length),m.init(),C.push(m),K.enabled===!0&&K.isPresenting===!0){let de=y.xr.getDepthSensingMesh();de!==null&&Un(de,O,-1/0,y.sortObjects)}Un(M,O,0,y.sortObjects),m.finish(),y.sortObjects===!0&&m.sort(fe,we),te=K.enabled===!1||K.isPresenting===!1||K.hasDepthSensing()===!1,te&&Ie.addToRenderList(m,M),this.info.render.frame++,ie===!0&&Q.beginShadows();let X=p.state.shadowsArray;xe.render(X,M,O),ie===!0&&Q.endShadows(),this.info.autoReset===!0&&this.info.reset();let Y=m.opaque,z=m.transmissive;if(p.setupLights(),O.isArrayCamera){let de=O.cameras;if(z.length>0)for(let Ee=0,De=de.length;Ee<De;Ee++){let Fe=de[Ee];hi(Y,z,M,Fe)}te&&Ie.render(M);for(let Ee=0,De=de.length;Ee<De;Ee++){let Fe=de[Ee];Qt(m,M,Fe,Fe.viewport)}}else z.length>0&&hi(Y,z,M,O),te&&Ie.render(M),Qt(m,M,O);I!==null&&(R.updateMultisampleRenderTarget(I),R.updateRenderTargetMipmap(I)),M.isScene===!0&&M.onAfterRender(y,M,O),Je.resetDefaultState(),w=-1,_=null,S.pop(),S.length>0?(p=S[S.length-1],ie===!0&&Q.setGlobalState(y.clippingPlanes,p.state.camera)):p=null,C.pop(),C.length>0?m=C[C.length-1]:m=null};function Un(M,O,X,Y){if(M.visible===!1)return;if(M.layers.test(O.layers)){if(M.isGroup)X=M.renderOrder;else if(M.isLOD)M.autoUpdate===!0&&M.update(O);else if(M.isLight)p.pushLight(M),M.castShadow&&p.pushShadow(M);else if(M.isSprite){if(!M.frustumCulled||j.intersectsSprite(M)){Y&&He.setFromMatrixPosition(M.matrixWorld).applyMatrix4(Pe);let Ee=Z.update(M),De=M.material;De.visible&&m.push(M,Ee,De,X,He.z,null)}}else if((M.isMesh||M.isLine||M.isPoints)&&(!M.frustumCulled||j.intersectsObject(M))){let Ee=Z.update(M),De=M.material;if(Y&&(M.boundingSphere!==void 0?(M.boundingSphere===null&&M.computeBoundingSphere(),He.copy(M.boundingSphere.center)):(Ee.boundingSphere===null&&Ee.computeBoundingSphere(),He.copy(Ee.boundingSphere.center)),He.applyMatrix4(M.matrixWorld).applyMatrix4(Pe)),Array.isArray(De)){let Fe=Ee.groups;for(let qe=0,Ye=Fe.length;qe<Ye;qe++){let Oe=Fe[qe],ot=De[Oe.materialIndex];ot&&ot.visible&&m.push(M,Ee,ot,X,He.z,Oe)}}else De.visible&&m.push(M,Ee,De,X,He.z,null)}}let de=M.children;for(let Ee=0,De=de.length;Ee<De;Ee++)Un(de[Ee],O,X,Y)}function Qt(M,O,X,Y){let z=M.opaque,de=M.transmissive,Ee=M.transparent;p.setupLightsView(X),ie===!0&&Q.setGlobalState(y.clippingPlanes,X),Y&&he.viewport(P.copy(Y)),z.length>0&&Pi(z,O,X),de.length>0&&Pi(de,O,X),Ee.length>0&&Pi(Ee,O,X),he.buffers.depth.setTest(!0),he.buffers.depth.setMask(!0),he.buffers.color.setMask(!0),he.setPolygonOffset(!1)}function hi(M,O,X,Y){if((X.isScene===!0?X.overrideMaterial:null)!==null)return;p.state.transmissionRenderTarget[Y.id]===void 0&&(p.state.transmissionRenderTarget[Y.id]=new ai(1,1,{generateMipmaps:!0,type:re.has("EXT_color_buffer_half_float")||re.has("EXT_color_buffer_float")?Xs:oi,minFilter:tr,samples:4,stencilBuffer:s,resolveDepthBuffer:!1,resolveStencilBuffer:!1,colorSpace:ct.workingColorSpace}));let de=p.state.transmissionRenderTarget[Y.id],Ee=Y.viewport||P;de.setSize(Ee.z,Ee.w);let De=y.getRenderTarget();y.setRenderTarget(de),y.getClearColor(W),J=y.getClearAlpha(),J<1&&y.setClearColor(16777215,.5),y.clear(),te&&Ie.render(X);let Fe=y.toneMapping;y.toneMapping=wi;let qe=Y.viewport;if(Y.viewport!==void 0&&(Y.viewport=void 0),p.setupLightsView(Y),ie===!0&&Q.setGlobalState(y.clippingPlanes,Y),Pi(M,X,Y),R.updateMultisampleRenderTarget(de),R.updateRenderTargetMipmap(de),re.has("WEBGL_multisampled_render_to_texture")===!1){let Ye=!1;for(let Oe=0,ot=O.length;Oe<ot;Oe++){let ft=O[Oe],Ze=ft.object,b=ft.geometry,N=ft.material,k=ft.group;if(N.side===ii&&Ze.layers.test(Y.layers)){let ve=N.side;N.side=sn,N.needsUpdate=!0,qs(Ze,X,Y,b,N,k),N.side=ve,N.needsUpdate=!0,Ye=!0}}Ye===!0&&(R.updateMultisampleRenderTarget(de),R.updateRenderTargetMipmap(de))}y.setRenderTarget(De),y.setClearColor(W,J),qe!==void 0&&(Y.viewport=qe),y.toneMapping=Fe}function Pi(M,O,X){let Y=O.isScene===!0?O.overrideMaterial:null;for(let z=0,de=M.length;z<de;z++){let Ee=M[z],De=Ee.object,Fe=Ee.geometry,qe=Y===null?Ee.material:Y,Ye=Ee.group;De.layers.test(X.layers)&&qs(De,O,X,Fe,qe,Ye)}}function qs(M,O,X,Y,z,de){M.onBeforeRender(y,O,X,Y,z,de),M.modelViewMatrix.multiplyMatrices(X.matrixWorldInverse,M.matrixWorld),M.normalMatrix.getNormalMatrix(M.modelViewMatrix),z.onBeforeRender(y,O,X,Y,M,de),z.transparent===!0&&z.side===ii&&z.forceSinglePass===!1?(z.side=sn,z.needsUpdate=!0,y.renderBufferDirect(X,O,Y,z,M,de),z.side=Ei,z.needsUpdate=!0,y.renderBufferDirect(X,O,Y,z,M,de),z.side=ii):y.renderBufferDirect(X,O,Y,z,M,de),M.onAfterRender(y,O,X,Y,z,de)}function qn(M,O,X){O.isScene!==!0&&(O=nt);let Y=Te.get(M),z=p.state.lights,de=p.state.shadowsArray,Ee=z.state.version,De=le.getParameters(M,z.state,de,O,X),Fe=le.getProgramCacheKey(De),qe=Y.programs;Y.environment=M.isMeshStandardMaterial?O.environment:null,Y.fog=O.fog,Y.envMap=(M.isMeshStandardMaterial?G:v).get(M.envMap||Y.environment),Y.envMapRotation=Y.environment!==null&&M.envMap===null?O.environmentRotation:M.envMapRotation,qe===void 0&&(M.addEventListener("dispose",je),qe=new Map,Y.programs=qe);let Ye=qe.get(Fe);if(Ye!==void 0){if(Y.currentProgram===Ye&&Y.lightsStateVersion===Ee)return ss(M,De),Ye}else De.uniforms=le.getUniforms(M),M.onBeforeCompile(De,y),Ye=le.acquireProgram(De,Fe),qe.set(Fe,Ye),Y.uniforms=De.uniforms;let Oe=Y.uniforms;return(!M.isShaderMaterial&&!M.isRawShaderMaterial||M.clipping===!0)&&(Oe.clippingPlanes=Q.uniform),ss(M,De),Y.needsLights=mr(M),Y.lightsStateVersion=Ee,Y.needsLights&&(Oe.ambientLightColor.value=z.state.ambient,Oe.lightProbe.value=z.state.probe,Oe.directionalLights.value=z.state.directional,Oe.directionalLightShadows.value=z.state.directionalShadow,Oe.spotLights.value=z.state.spot,Oe.spotLightShadows.value=z.state.spotShadow,Oe.rectAreaLights.value=z.state.rectArea,Oe.ltc_1.value=z.state.rectAreaLTC1,Oe.ltc_2.value=z.state.rectAreaLTC2,Oe.pointLights.value=z.state.point,Oe.pointLightShadows.value=z.state.pointShadow,Oe.hemisphereLights.value=z.state.hemi,Oe.directionalShadowMap.value=z.state.directionalShadowMap,Oe.directionalShadowMatrix.value=z.state.directionalShadowMatrix,Oe.spotShadowMap.value=z.state.spotShadowMap,Oe.spotLightMatrix.value=z.state.spotLightMatrix,Oe.spotLightMap.value=z.state.spotLightMap,Oe.pointShadowMap.value=z.state.pointShadowMap,Oe.pointShadowMatrix.value=z.state.pointShadowMatrix),Y.currentProgram=Ye,Y.uniformsList=null,Ye}function Ii(M){if(M.uniformsList===null){let O=M.currentProgram.getUniforms();M.uniformsList=Xr.seqWithValue(O.seq,M.uniforms)}return M.uniformsList}function ss(M,O){let X=Te.get(M);X.outputColorSpace=O.outputColorSpace,X.batching=O.batching,X.batchingColor=O.batchingColor,X.instancing=O.instancing,X.instancingColor=O.instancingColor,X.instancingMorph=O.instancingMorph,X.skinning=O.skinning,X.morphTargets=O.morphTargets,X.morphNormals=O.morphNormals,X.morphColors=O.morphColors,X.morphTargetsCount=O.morphTargetsCount,X.numClippingPlanes=O.numClippingPlanes,X.numIntersection=O.numClipIntersection,X.vertexAlphas=O.vertexAlphas,X.vertexTangents=O.vertexTangents,X.toneMapping=O.toneMapping}function Xa(M,O,X,Y,z){O.isScene!==!0&&(O=nt),R.resetTextureUnits();let de=O.fog,Ee=Y.isMeshStandardMaterial?O.environment:null,De=I===null?y.outputColorSpace:I.isXRRenderTarget===!0?I.texture.colorSpace:es,Fe=(Y.isMeshStandardMaterial?G:v).get(Y.envMap||Ee),qe=Y.vertexColors===!0&&!!X.attributes.color&&X.attributes.color.itemSize===4,Ye=!!X.attributes.tangent&&(!!Y.normalMap||Y.anisotropy>0),Oe=!!X.morphAttributes.position,ot=!!X.morphAttributes.normal,ft=!!X.morphAttributes.color,Ze=wi;Y.toneMapped&&(I===null||I.isXRRenderTarget===!0)&&(Ze=y.toneMapping);let b=X.morphAttributes.position||X.morphAttributes.normal||X.morphAttributes.color,N=b!==void 0?b.length:0,k=Te.get(Y),ve=p.state.lights;if(ie===!0&&(Me===!0||M!==_)){let Wt=M===_&&Y.id===w;Q.setState(Y,M,Wt)}let me=!1;Y.version===k.__version?(k.needsLights&&k.lightsStateVersion!==ve.state.version||k.outputColorSpace!==De||z.isBatchedMesh&&k.batching===!1||!z.isBatchedMesh&&k.batching===!0||z.isBatchedMesh&&k.batchingColor===!0&&z.colorTexture===null||z.isBatchedMesh&&k.batchingColor===!1&&z.colorTexture!==null||z.isInstancedMesh&&k.instancing===!1||!z.isInstancedMesh&&k.instancing===!0||z.isSkinnedMesh&&k.skinning===!1||!z.isSkinnedMesh&&k.skinning===!0||z.isInstancedMesh&&k.instancingColor===!0&&z.instanceColor===null||z.isInstancedMesh&&k.instancingColor===!1&&z.instanceColor!==null||z.isInstancedMesh&&k.instancingMorph===!0&&z.morphTexture===null||z.isInstancedMesh&&k.instancingMorph===!1&&z.morphTexture!==null||k.envMap!==Fe||Y.fog===!0&&k.fog!==de||k.numClippingPlanes!==void 0&&(k.numClippingPlanes!==Q.numPlanes||k.numIntersection!==Q.numIntersection)||k.vertexAlphas!==qe||k.vertexTangents!==Ye||k.morphTargets!==Oe||k.morphNormals!==ot||k.morphColors!==ft||k.toneMapping!==Ze||k.morphTargetsCount!==N)&&(me=!0):(me=!0,k.__version=Y.version);let $e=k.currentProgram;me===!0&&($e=qn(Y,O,z));let ut=!1,it=!1,lt=!1,rt=$e.getUniforms(),Tt=k.uniforms;if(he.useProgram($e.program)&&(ut=!0,it=!0,lt=!0),Y.id!==w&&(w=Y.id,it=!0),ut||_!==M){he.buffers.depth.getReversed()?(se.copy(M.projectionMatrix),oy(se),ay(se),rt.setValue(L,"projectionMatrix",se)):rt.setValue(L,"projectionMatrix",M.projectionMatrix),rt.setValue(L,"viewMatrix",M.matrixWorldInverse);let Sn=rt.map.cameraPosition;Sn!==void 0&&Sn.setValue(L,ke.setFromMatrixPosition(M.matrixWorld)),Re.logarithmicDepthBuffer&&rt.setValue(L,"logDepthBufFC",2/(Math.log(M.far+1)/Math.LN2)),(Y.isMeshPhongMaterial||Y.isMeshToonMaterial||Y.isMeshLambertMaterial||Y.isMeshBasicMaterial||Y.isMeshStandardMaterial||Y.isShaderMaterial)&&rt.setValue(L,"isOrthographic",M.isOrthographicCamera===!0),_!==M&&(_=M,it=!0,lt=!0)}if(z.isSkinnedMesh){rt.setOptional(L,z,"bindMatrix"),rt.setOptional(L,z,"bindMatrixInverse");let Wt=z.skeleton;Wt&&(Wt.boneTexture===null&&Wt.computeBoneTexture(),rt.setValue(L,"boneTexture",Wt.boneTexture,R))}z.isBatchedMesh&&(rt.setOptional(L,z,"batchingTexture"),rt.setValue(L,"batchingTexture",z._matricesTexture,R),rt.setOptional(L,z,"batchingIdTexture"),rt.setValue(L,"batchingIdTexture",z._indirectTexture,R),rt.setOptional(L,z,"batchingColorTexture"),z._colorsTexture!==null&&rt.setValue(L,"batchingColorTexture",z._colorsTexture,R));let Li=X.morphAttributes;if((Li.position!==void 0||Li.normal!==void 0||Li.color!==void 0)&&ae.update(z,X,$e),(it||k.receiveShadow!==z.receiveShadow)&&(k.receiveShadow=z.receiveShadow,rt.setValue(L,"receiveShadow",z.receiveShadow)),Y.isMeshGouraudMaterial&&Y.envMap!==null&&(Tt.envMap.value=Fe,Tt.flipEnvMap.value=Fe.isCubeTexture&&Fe.isRenderTargetTexture===!1?-1:1),Y.isMeshStandardMaterial&&Y.envMap===null&&O.environment!==null&&(Tt.envMapIntensity.value=O.environmentIntensity),it&&(rt.setValue(L,"toneMappingExposure",y.toneMappingExposure),k.needsLights&&$a(Tt,lt),de&&Y.fog===!0&&oe.refreshFogUniforms(Tt,de),oe.refreshMaterialUniforms(Tt,Y,$,ne,p.state.transmissionRenderTarget[M.id]),Xr.upload(L,Ii(k),Tt,R)),Y.isShaderMaterial&&Y.uniformsNeedUpdate===!0&&(Xr.upload(L,Ii(k),Tt,R),Y.uniformsNeedUpdate=!1),Y.isSpriteMaterial&&rt.setValue(L,"center",z.center),rt.setValue(L,"modelViewMatrix",z.modelViewMatrix),rt.setValue(L,"normalMatrix",z.normalMatrix),rt.setValue(L,"modelMatrix",z.matrixWorld),Y.isShaderMaterial||Y.isRawShaderMaterial){let Wt=Y.uniformsGroups;for(let Sn=0,wn=Wt.length;Sn<wn;Sn++){let ue=Wt[Sn];U.update(ue,$e),U.bind(ue,$e)}}return $e}function $a(M,O){M.ambientLightColor.needsUpdate=O,M.lightProbe.needsUpdate=O,M.directionalLights.needsUpdate=O,M.directionalLightShadows.needsUpdate=O,M.pointLights.needsUpdate=O,M.pointLightShadows.needsUpdate=O,M.spotLights.needsUpdate=O,M.spotLightShadows.needsUpdate=O,M.rectAreaLights.needsUpdate=O,M.hemisphereLights.needsUpdate=O}function mr(M){return M.isMeshLambertMaterial||M.isMeshToonMaterial||M.isMeshPhongMaterial||M.isMeshStandardMaterial||M.isShadowMaterial||M.isShaderMaterial&&M.lights===!0}this.getActiveCubeFace=function(){return A},this.getActiveMipmapLevel=function(){return E},this.getRenderTarget=function(){return I},this.setRenderTargetTextures=function(M,O,X){Te.get(M.texture).__webglTexture=O,Te.get(M.depthTexture).__webglTexture=X;let Y=Te.get(M);Y.__hasExternalTextures=!0,Y.__autoAllocateDepthBuffer=X===void 0,Y.__autoAllocateDepthBuffer||re.has("WEBGL_multisampled_render_to_texture")===!0&&(console.warn("THREE.WebGLRenderer: Render-to-texture extension was disabled because an external texture was provided"),Y.__useRenderToTexture=!1)},this.setRenderTargetFramebuffer=function(M,O){let X=Te.get(M);X.__webglFramebuffer=O,X.__useDefaultFramebuffer=O===void 0},this.setRenderTarget=function(M,O=0,X=0){I=M,A=O,E=X;let Y=!0,z=null,de=!1,Ee=!1;if(M){let Fe=Te.get(M);if(Fe.__useDefaultFramebuffer!==void 0)he.bindFramebuffer(L.FRAMEBUFFER,null),Y=!1;else if(Fe.__webglFramebuffer===void 0)R.setupRenderTarget(M);else if(Fe.__hasExternalTextures)R.rebindTextures(M,Te.get(M.texture).__webglTexture,Te.get(M.depthTexture).__webglTexture);else if(M.depthBuffer){let Oe=M.depthTexture;if(Fe.__boundDepthTexture!==Oe){if(Oe!==null&&Te.has(Oe)&&(M.width!==Oe.image.width||M.height!==Oe.image.height))throw new Error("WebGLRenderTarget: Attached DepthTexture is initialized to the incorrect size.");R.setupDepthRenderbuffer(M)}}let qe=M.texture;(qe.isData3DTexture||qe.isDataArrayTexture||qe.isCompressedArrayTexture)&&(Ee=!0);let Ye=Te.get(M).__webglFramebuffer;M.isWebGLCubeRenderTarget?(Array.isArray(Ye[O])?z=Ye[O][X]:z=Ye[O],de=!0):M.samples>0&&R.useMultisampledRTT(M)===!1?z=Te.get(M).__webglMultisampledFramebuffer:Array.isArray(Ye)?z=Ye[X]:z=Ye,P.copy(M.viewport),B.copy(M.scissor),H=M.scissorTest}else P.copy(Ce).multiplyScalar($).floor(),B.copy(Ue).multiplyScalar($).floor(),H=ze;if(he.bindFramebuffer(L.FRAMEBUFFER,z)&&Y&&he.drawBuffers(M,z),he.viewport(P),he.scissor(B),he.setScissorTest(H),de){let Fe=Te.get(M.texture);L.framebufferTexture2D(L.FRAMEBUFFER,L.COLOR_ATTACHMENT0,L.TEXTURE_CUBE_MAP_POSITIVE_X+O,Fe.__webglTexture,X)}else if(Ee){let Fe=Te.get(M.texture),qe=O||0;L.framebufferTextureLayer(L.FRAMEBUFFER,L.COLOR_ATTACHMENT0,Fe.__webglTexture,X||0,qe)}w=-1},this.readRenderTargetPixels=function(M,O,X,Y,z,de,Ee){if(!(M&&M.isWebGLRenderTarget)){console.error("THREE.WebGLRenderer.readRenderTargetPixels: renderTarget is not THREE.WebGLRenderTarget.");return}let De=Te.get(M).__webglFramebuffer;if(M.isWebGLCubeRenderTarget&&Ee!==void 0&&(De=De[Ee]),De){he.bindFramebuffer(L.FRAMEBUFFER,De);try{let Fe=M.texture,qe=Fe.format,Ye=Fe.type;if(!Re.textureFormatReadable(qe)){console.error("THREE.WebGLRenderer.readRenderTargetPixels: renderTarget is not in RGBA or implementation defined format.");return}if(!Re.textureTypeReadable(Ye)){console.error("THREE.WebGLRenderer.readRenderTargetPixels: renderTarget is not in UnsignedByteType or implementation defined type.");return}O>=0&&O<=M.width-Y&&X>=0&&X<=M.height-z&&L.readPixels(O,X,Y,z,Xe.convert(qe),Xe.convert(Ye),de)}finally{let Fe=I!==null?Te.get(I).__webglFramebuffer:null;he.bindFramebuffer(L.FRAMEBUFFER,Fe)}}},this.readRenderTargetPixelsAsync=async function(M,O,X,Y,z,de,Ee){if(!(M&&M.isWebGLRenderTarget))throw new Error("THREE.WebGLRenderer.readRenderTargetPixels: renderTarget is not THREE.WebGLRenderTarget.");let De=Te.get(M).__webglFramebuffer;if(M.isWebGLCubeRenderTarget&&Ee!==void 0&&(De=De[Ee]),De){let Fe=M.texture,qe=Fe.format,Ye=Fe.type;if(!Re.textureFormatReadable(qe))throw new Error("THREE.WebGLRenderer.readRenderTargetPixelsAsync: renderTarget is not in RGBA or implementation defined format.");if(!Re.textureTypeReadable(Ye))throw new Error("THREE.WebGLRenderer.readRenderTargetPixelsAsync: renderTarget is not in UnsignedByteType or implementation defined type.");if(O>=0&&O<=M.width-Y&&X>=0&&X<=M.height-z){he.bindFramebuffer(L.FRAMEBUFFER,De);let Oe=L.createBuffer();L.bindBuffer(L.PIXEL_PACK_BUFFER,Oe),L.bufferData(L.PIXEL_PACK_BUFFER,de.byteLength,L.STREAM_READ),L.readPixels(O,X,Y,z,Xe.convert(qe),Xe.convert(Ye),0);let ot=I!==null?Te.get(I).__webglFramebuffer:null;he.bindFramebuffer(L.FRAMEBUFFER,ot);let ft=L.fenceSync(L.SYNC_GPU_COMMANDS_COMPLETE,0);return L.flush(),await sy(L,ft,4),L.bindBuffer(L.PIXEL_PACK_BUFFER,Oe),L.getBufferSubData(L.PIXEL_PACK_BUFFER,0,de),L.deleteBuffer(Oe),L.deleteSync(ft),de}else throw new Error("THREE.WebGLRenderer.readRenderTargetPixelsAsync: requested read bounds are out of range.")}},this.copyFramebufferToTexture=function(M,O=null,X=0){M.isTexture!==!0&&(Es("WebGLRenderer: copyFramebufferToTexture function signature has changed."),O=arguments[0]||null,M=arguments[1]);let Y=Math.pow(2,-X),z=Math.floor(M.image.width*Y),de=Math.floor(M.image.height*Y),Ee=O!==null?O.x:0,De=O!==null?O.y:0;R.setTexture2D(M,0),L.copyTexSubImage2D(L.TEXTURE_2D,X,0,0,Ee,De,z,de),he.unbindTexture()},this.copyTextureToTexture=function(M,O,X=null,Y=null,z=0){M.isTexture!==!0&&(Es("WebGLRenderer: copyTextureToTexture function signature has changed."),Y=arguments[0]||null,M=arguments[1],O=arguments[2],z=arguments[3]||0,X=null);let de,Ee,De,Fe,qe,Ye,Oe,ot,ft,Ze=M.isCompressedTexture?M.mipmaps[z]:M.image;X!==null?(de=X.max.x-X.min.x,Ee=X.max.y-X.min.y,De=X.isBox3?X.max.z-X.min.z:1,Fe=X.min.x,qe=X.min.y,Ye=X.isBox3?X.min.z:0):(de=Ze.width,Ee=Ze.height,De=Ze.depth||1,Fe=0,qe=0,Ye=0),Y!==null?(Oe=Y.x,ot=Y.y,ft=Y.z):(Oe=0,ot=0,ft=0);let b=Xe.convert(O.format),N=Xe.convert(O.type),k;O.isData3DTexture?(R.setTexture3D(O,0),k=L.TEXTURE_3D):O.isDataArrayTexture||O.isCompressedArrayTexture?(R.setTexture2DArray(O,0),k=L.TEXTURE_2D_ARRAY):(R.setTexture2D(O,0),k=L.TEXTURE_2D),L.pixelStorei(L.UNPACK_FLIP_Y_WEBGL,O.flipY),L.pixelStorei(L.UNPACK_PREMULTIPLY_ALPHA_WEBGL,O.premultiplyAlpha),L.pixelStorei(L.UNPACK_ALIGNMENT,O.unpackAlignment);let ve=L.getParameter(L.UNPACK_ROW_LENGTH),me=L.getParameter(L.UNPACK_IMAGE_HEIGHT),$e=L.getParameter(L.UNPACK_SKIP_PIXELS),ut=L.getParameter(L.UNPACK_SKIP_ROWS),it=L.getParameter(L.UNPACK_SKIP_IMAGES);L.pixelStorei(L.UNPACK_ROW_LENGTH,Ze.width),L.pixelStorei(L.UNPACK_IMAGE_HEIGHT,Ze.height),L.pixelStorei(L.UNPACK_SKIP_PIXELS,Fe),L.pixelStorei(L.UNPACK_SKIP_ROWS,qe),L.pixelStorei(L.UNPACK_SKIP_IMAGES,Ye);let lt=M.isDataArrayTexture||M.isData3DTexture,rt=O.isDataArrayTexture||O.isData3DTexture;if(M.isRenderTargetTexture||M.isDepthTexture){let Tt=Te.get(M),Li=Te.get(O),Wt=Te.get(Tt.__renderTarget),Sn=Te.get(Li.__renderTarget);he.bindFramebuffer(L.READ_FRAMEBUFFER,Wt.__webglFramebuffer),he.bindFramebuffer(L.DRAW_FRAMEBUFFER,Sn.__webglFramebuffer);for(let wn=0;wn<De;wn++)lt&&L.framebufferTextureLayer(L.READ_FRAMEBUFFER,L.COLOR_ATTACHMENT0,Te.get(M).__webglTexture,z,Ye+wn),M.isDepthTexture?(rt&&L.framebufferTextureLayer(L.DRAW_FRAMEBUFFER,L.COLOR_ATTACHMENT0,Te.get(O).__webglTexture,z,ft+wn),L.blitFramebuffer(Fe,qe,de,Ee,Oe,ot,de,Ee,L.DEPTH_BUFFER_BIT,L.NEAREST)):rt?L.copyTexSubImage3D(k,z,Oe,ot,ft+wn,Fe,qe,de,Ee):L.copyTexSubImage2D(k,z,Oe,ot,ft+wn,Fe,qe,de,Ee);he.bindFramebuffer(L.READ_FRAMEBUFFER,null),he.bindFramebuffer(L.DRAW_FRAMEBUFFER,null)}else rt?M.isDataTexture||M.isData3DTexture?L.texSubImage3D(k,z,Oe,ot,ft,de,Ee,De,b,N,Ze.data):O.isCompressedArrayTexture?L.compressedTexSubImage3D(k,z,Oe,ot,ft,de,Ee,De,b,Ze.data):L.texSubImage3D(k,z,Oe,ot,ft,de,Ee,De,b,N,Ze):M.isDataTexture?L.texSubImage2D(L.TEXTURE_2D,z,Oe,ot,de,Ee,b,N,Ze.data):M.isCompressedTexture?L.compressedTexSubImage2D(L.TEXTURE_2D,z,Oe,ot,Ze.width,Ze.height,b,Ze.data):L.texSubImage2D(L.TEXTURE_2D,z,Oe,ot,de,Ee,b,N,Ze);L.pixelStorei(L.UNPACK_ROW_LENGTH,ve),L.pixelStorei(L.UNPACK_IMAGE_HEIGHT,me),L.pixelStorei(L.UNPACK_SKIP_PIXELS,$e),L.pixelStorei(L.UNPACK_SKIP_ROWS,ut),L.pixelStorei(L.UNPACK_SKIP_IMAGES,it),z===0&&O.generateMipmaps&&L.generateMipmap(k),he.unbindTexture()},this.copyTextureToTexture3D=function(M,O,X=null,Y=null,z=0){return M.isTexture!==!0&&(Es("WebGLRenderer: copyTextureToTexture3D function signature has changed."),X=arguments[0]||null,Y=arguments[1]||null,M=arguments[2],O=arguments[3],z=arguments[4]||0),Es('WebGLRenderer: copyTextureToTexture3D function has been deprecated. Use "copyTextureToTexture" instead.'),this.copyTextureToTexture(M,O,X,Y,z)},this.initRenderTarget=function(M){Te.get(M).__webglFramebuffer===void 0&&R.setupRenderTarget(M)},this.initTexture=function(M){M.isCubeTexture?R.setTextureCube(M,0):M.isData3DTexture?R.setTexture3D(M,0):M.isDataArrayTexture||M.isCompressedArrayTexture?R.setTexture2DArray(M,0):R.setTexture2D(M,0),he.unbindTexture()},this.resetState=function(){A=0,E=0,I=null,he.reset(),Je.reset()},typeof __THREE_DEVTOOLS__<"u"&&__THREE_DEVTOOLS__.dispatchEvent(new CustomEvent("observe",{detail:this}))}get coordinateSystem(){return ri}get outputColorSpace(){return this._outputColorSpace}set outputColorSpace(e){this._outputColorSpace=e;let t=this.getContext();t.drawingBufferColorspace=ct._getDrawingBufferColorSpace(e),t.unpackColorSpace=ct._getUnpackColorSpace()}};var aa=class extends Gt{constructor(){super(),this.isScene=!0,this.type="Scene",this.background=null,this.environment=null,this.fog=null,this.backgroundBlurriness=0,this.backgroundIntensity=1,this.backgroundRotation=new Hn,this.environmentIntensity=1,this.environmentRotation=new Hn,this.overrideMaterial=null,typeof __THREE_DEVTOOLS__<"u"&&__THREE_DEVTOOLS__.dispatchEvent(new CustomEvent("observe",{detail:this}))}copy(e,t){return super.copy(e,t),e.background!==null&&(this.background=e.background.clone()),e.environment!==null&&(this.environment=e.environment.clone()),e.fog!==null&&(this.fog=e.fog.clone()),this.backgroundBlurriness=e.backgroundBlurriness,this.backgroundIntensity=e.backgroundIntensity,this.backgroundRotation.copy(e.backgroundRotation),this.environmentIntensity=e.environmentIntensity,this.environmentRotation.copy(e.environmentRotation),e.overrideMaterial!==null&&(this.overrideMaterial=e.overrideMaterial.clone()),this.matrixAutoUpdate=e.matrixAutoUpdate,this}toJSON(e){let t=super.toJSON(e);return this.fog!==null&&(t.object.fog=this.fog.toJSON()),this.backgroundBlurriness>0&&(t.object.backgroundBlurriness=this.backgroundBlurriness),this.backgroundIntensity!==1&&(t.object.backgroundIntensity=this.backgroundIntensity),t.object.backgroundRotation=this.backgroundRotation.toArray(),this.environmentIntensity!==1&&(t.object.environmentIntensity=this.environmentIntensity),t.object.environmentRotation=this.environmentRotation.toArray(),t}},Lu=class{constructor(e,t){this.isInterleavedBuffer=!0,this.array=e,this.stride=t,this.count=e!==void 0?e.length/t:0,this.usage=mu,this.updateRanges=[],this.version=0,this.uuid=zn()}onUploadCallback(){}set needsUpdate(e){e===!0&&this.version++}setUsage(e){return this.usage=e,this}addUpdateRange(e,t){this.updateRanges.push({start:e,count:t})}clearUpdateRanges(){this.updateRanges.length=0}copy(e){return this.array=new e.array.constructor(e.array),this.count=e.count,this.stride=e.stride,this.usage=e.usage,this}copyAt(e,t,i){e*=this.stride,i*=t.stride;for(let r=0,s=this.stride;r<s;r++)this.array[e+r]=t.array[i+r];return this}set(e,t=0){return this.array.set(e,t),this}clone(e){e.arrayBuffers===void 0&&(e.arrayBuffers={}),this.array.buffer._uuid===void 0&&(this.array.buffer._uuid=zn()),e.arrayBuffers[this.array.buffer._uuid]===void 0&&(e.arrayBuffers[this.array.buffer._uuid]=this.array.slice(0).buffer);let t=new this.array.constructor(e.arrayBuffers[this.array.buffer._uuid]),i=new this.constructor(t,this.stride);return i.setUsage(this.usage),i}onUpload(e){return this.onUploadCallback=e,this}toJSON(e){return e.arrayBuffers===void 0&&(e.arrayBuffers={}),this.array.buffer._uuid===void 0&&(this.array.buffer._uuid=zn()),e.arrayBuffers[this.array.buffer._uuid]===void 0&&(e.arrayBuffers[this.array.buffer._uuid]=Array.from(new Uint32Array(this.array.buffer))),{uuid:this.uuid,buffer:this.array.buffer._uuid,type:this.array.constructor.name,stride:this.stride}}},Yt=new F,Vn=class n{constructor(e,t,i,r=!1){this.isInterleavedBufferAttribute=!0,this.name="",this.data=e,this.itemSize=t,this.offset=i,this.normalized=r}get count(){return this.data.count}get array(){return this.data.array}set needsUpdate(e){this.data.needsUpdate=e}applyMatrix4(e){for(let t=0,i=this.data.count;t<i;t++)Yt.fromBufferAttribute(this,t),Yt.applyMatrix4(e),this.setXYZ(t,Yt.x,Yt.y,Yt.z);return this}applyNormalMatrix(e){for(let t=0,i=this.count;t<i;t++)Yt.fromBufferAttribute(this,t),Yt.applyNormalMatrix(e),this.setXYZ(t,Yt.x,Yt.y,Yt.z);return this}transformDirection(e){for(let t=0,i=this.count;t<i;t++)Yt.fromBufferAttribute(this,t),Yt.transformDirection(e),this.setXYZ(t,Yt.x,Yt.y,Yt.z);return this}getComponent(e,t){let i=this.array[e*this.data.stride+this.offset+t];return this.normalized&&(i=In(i,this.array)),i}setComponent(e,t,i){return this.normalized&&(i=mt(i,this.array)),this.data.array[e*this.data.stride+this.offset+t]=i,this}setX(e,t){return this.normalized&&(t=mt(t,this.array)),this.data.array[e*this.data.stride+this.offset]=t,this}setY(e,t){return this.normalized&&(t=mt(t,this.array)),this.data.array[e*this.data.stride+this.offset+1]=t,this}setZ(e,t){return this.normalized&&(t=mt(t,this.array)),this.data.array[e*this.data.stride+this.offset+2]=t,this}setW(e,t){return this.normalized&&(t=mt(t,this.array)),this.data.array[e*this.data.stride+this.offset+3]=t,this}getX(e){let t=this.data.array[e*this.data.stride+this.offset];return this.normalized&&(t=In(t,this.array)),t}getY(e){let t=this.data.array[e*this.data.stride+this.offset+1];return this.normalized&&(t=In(t,this.array)),t}getZ(e){let t=this.data.array[e*this.data.stride+this.offset+2];return this.normalized&&(t=In(t,this.array)),t}getW(e){let t=this.data.array[e*this.data.stride+this.offset+3];return this.normalized&&(t=In(t,this.array)),t}setXY(e,t,i){return e=e*this.data.stride+this.offset,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array)),this.data.array[e+0]=t,this.data.array[e+1]=i,this}setXYZ(e,t,i,r){return e=e*this.data.stride+this.offset,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array),r=mt(r,this.array)),this.data.array[e+0]=t,this.data.array[e+1]=i,this.data.array[e+2]=r,this}setXYZW(e,t,i,r,s){return e=e*this.data.stride+this.offset,this.normalized&&(t=mt(t,this.array),i=mt(i,this.array),r=mt(r,this.array),s=mt(s,this.array)),this.data.array[e+0]=t,this.data.array[e+1]=i,this.data.array[e+2]=r,this.data.array[e+3]=s,this}clone(e){if(e===void 0){console.log("THREE.InterleavedBufferAttribute.clone(): Cloning an interleaved buffer attribute will de-interleave buffer data.");let t=[];for(let i=0;i<this.count;i++){let r=i*this.data.stride+this.offset;for(let s=0;s<this.itemSize;s++)t.push(this.data.array[r+s])}return new on(new this.array.constructor(t),this.itemSize,this.normalized)}else return e.interleavedBuffers===void 0&&(e.interleavedBuffers={}),e.interleavedBuffers[this.data.uuid]===void 0&&(e.interleavedBuffers[this.data.uuid]=this.data.clone(e)),new n(e.interleavedBuffers[this.data.uuid],this.itemSize,this.offset,this.normalized)}toJSON(e){if(e===void 0){console.log("THREE.InterleavedBufferAttribute.toJSON(): Serializing an interleaved buffer attribute will de-interleave buffer data.");let t=[];for(let i=0;i<this.count;i++){let r=i*this.data.stride+this.offset;for(let s=0;s<this.itemSize;s++)t.push(this.data.array[r+s])}return{itemSize:this.itemSize,type:this.array.constructor.name,array:t,normalized:this.normalized}}else return e.interleavedBuffers===void 0&&(e.interleavedBuffers={}),e.interleavedBuffers[this.data.uuid]===void 0&&(e.interleavedBuffers[this.data.uuid]=this.data.toJSON(e)),{isInterleavedBufferAttribute:!0,itemSize:this.itemSize,data:this.data.uuid,offset:this.offset,normalized:this.normalized}}};var Du=class extends pn{constructor(e=null,t=1,i=1,r,s,o,a,l,c=fn,u=fn,h,d){super(null,o,a,l,c,u,r,s,h,d),this.isDataTexture=!0,this.image={data:e,width:t,height:i},this.generateMipmaps=!1,this.flipY=!1,this.unpackAlignment=1}};var la=class extends on{constructor(e,t,i,r=1){super(e,t,i),this.isInstancedBufferAttribute=!0,this.meshPerAttribute=r}copy(e){return super.copy(e),this.meshPerAttribute=e.meshPerAttribute,this}toJSON(){let e=super.toJSON();return e.meshPerAttribute=this.meshPerAttribute,e.isInstancedBufferAttribute=!0,e}},kr=new at,Bf=new at,Uo=[],zf=new an,eM=new at,Ms=new Ot,Ss=new yn,rr=class extends Ot{constructor(e,t,i){super(e,t),this.isInstancedMesh=!0,this.instanceMatrix=new la(new Float32Array(i*16),16),this.instanceColor=null,this.morphTexture=null,this.count=i,this.boundingBox=null,this.boundingSphere=null;for(let r=0;r<i;r++)this.setMatrixAt(r,eM)}computeBoundingBox(){let e=this.geometry,t=this.count;this.boundingBox===null&&(this.boundingBox=new an),e.boundingBox===null&&e.computeBoundingBox(),this.boundingBox.makeEmpty();for(let i=0;i<t;i++)this.getMatrixAt(i,kr),zf.copy(e.boundingBox).applyMatrix4(kr),this.boundingBox.union(zf)}computeBoundingSphere(){let e=this.geometry,t=this.count;this.boundingSphere===null&&(this.boundingSphere=new yn),e.boundingSphere===null&&e.computeBoundingSphere(),this.boundingSphere.makeEmpty();for(let i=0;i<t;i++)this.getMatrixAt(i,kr),Ss.copy(e.boundingSphere).applyMatrix4(kr),this.boundingSphere.union(Ss)}copy(e,t){return super.copy(e,t),this.instanceMatrix.copy(e.instanceMatrix),e.morphTexture!==null&&(this.morphTexture=e.morphTexture.clone()),e.instanceColor!==null&&(this.instanceColor=e.instanceColor.clone()),this.count=e.count,e.boundingBox!==null&&(this.boundingBox=e.boundingBox.clone()),e.boundingSphere!==null&&(this.boundingSphere=e.boundingSphere.clone()),this}getColorAt(e,t){t.fromArray(this.instanceColor.array,e*3)}getMatrixAt(e,t){t.fromArray(this.instanceMatrix.array,e*16)}getMorphAt(e,t){let i=t.morphTargetInfluences,r=this.morphTexture.source.data.data,s=i.length+1,o=e*s+1;for(let a=0;a<i.length;a++)i[a]=r[o+a]}raycast(e,t){let i=this.matrixWorld,r=this.count;if(Ms.geometry=this.geometry,Ms.material=this.material,Ms.material!==void 0&&(this.boundingSphere===null&&this.computeBoundingSphere(),Ss.copy(this.boundingSphere),Ss.applyMatrix4(i),e.ray.intersectsSphere(Ss)!==!1))for(let s=0;s<r;s++){this.getMatrixAt(s,kr),Bf.multiplyMatrices(i,kr),Ms.matrixWorld=Bf,Ms.raycast(e,Uo);for(let o=0,a=Uo.length;o<a;o++){let l=Uo[o];l.instanceId=s,l.object=this,t.push(l)}Uo.length=0}}setColorAt(e,t){this.instanceColor===null&&(this.instanceColor=new la(new Float32Array(this.instanceMatrix.count*3).fill(1),3)),t.toArray(this.instanceColor.array,e*3)}setMatrixAt(e,t){t.toArray(this.instanceMatrix.array,e*16)}setMorphAt(e,t){let i=t.morphTargetInfluences,r=i.length+1;this.morphTexture===null&&(this.morphTexture=new Du(new Float32Array(r*this.count),r,this.count,ah,Bn));let s=this.morphTexture.source.data.data,o=0;for(let c=0;c<i.length;c++)o+=i[c];let a=this.geometry.morphTargetsRelative?1:1-o,l=r*e;s[l]=a,s.set(i,l+1)}updateMorphTargets(){}dispose(){return this.dispatchEvent({type:"dispose"}),this.morphTexture!==null&&(this.morphTexture.dispose(),this.morphTexture=null),this}};var ks=class extends Ti{static get type(){return"LineBasicMaterial"}constructor(e){super(),this.isLineBasicMaterial=!0,this.color=new Qe(16777215),this.map=null,this.linewidth=1,this.linecap="round",this.linejoin="round",this.fog=!0,this.setValues(e)}copy(e){return super.copy(e),this.color.copy(e.color),this.map=e.map,this.linewidth=e.linewidth,this.linecap=e.linecap,this.linejoin=e.linejoin,this.fog=e.fog,this}},ca=new F,ua=new F,Hf=new at,ws=new Us,Fo=new yn,wc=new F,Vf=new F,Nu=class extends Gt{constructor(e=new Jt,t=new ks){super(),this.isLine=!0,this.type="Line",this.geometry=e,this.material=t,this.updateMorphTargets()}copy(e,t){return super.copy(e,t),this.material=Array.isArray(e.material)?e.material.slice():e.material,this.geometry=e.geometry,this}computeLineDistances(){let e=this.geometry;if(e.index===null){let t=e.attributes.position,i=[0];for(let r=1,s=t.count;r<s;r++)ca.fromBufferAttribute(t,r-1),ua.fromBufferAttribute(t,r),i[r]=i[r-1],i[r]+=ca.distanceTo(ua);e.setAttribute("lineDistance",new _t(i,1))}else console.warn("THREE.Line.computeLineDistances(): Computation only possible with non-indexed BufferGeometry.");return this}raycast(e,t){let i=this.geometry,r=this.matrixWorld,s=e.params.Line.threshold,o=i.drawRange;if(i.boundingSphere===null&&i.computeBoundingSphere(),Fo.copy(i.boundingSphere),Fo.applyMatrix4(r),Fo.radius+=s,e.ray.intersectsSphere(Fo)===!1)return;Hf.copy(r).invert(),ws.copy(e.ray).applyMatrix4(Hf);let a=s/((this.scale.x+this.scale.y+this.scale.z)/3),l=a*a,c=this.isLineSegments?2:1,u=i.index,d=i.attributes.position;if(u!==null){let f=Math.max(0,o.start),g=Math.min(u.count,o.start+o.count);for(let x=f,m=g-1;x<m;x+=c){let p=u.getX(x),C=u.getX(x+1),S=Oo(this,e,ws,l,p,C);S&&t.push(S)}if(this.isLineLoop){let x=u.getX(g-1),m=u.getX(f),p=Oo(this,e,ws,l,x,m);p&&t.push(p)}}else{let f=Math.max(0,o.start),g=Math.min(d.count,o.start+o.count);for(let x=f,m=g-1;x<m;x+=c){let p=Oo(this,e,ws,l,x,x+1);p&&t.push(p)}if(this.isLineLoop){let x=Oo(this,e,ws,l,g-1,f);x&&t.push(x)}}}updateMorphTargets(){let t=this.geometry.morphAttributes,i=Object.keys(t);if(i.length>0){let r=t[i[0]];if(r!==void 0){this.morphTargetInfluences=[],this.morphTargetDictionary={};for(let s=0,o=r.length;s<o;s++){let a=r[s].name||String(s);this.morphTargetInfluences.push(0),this.morphTargetDictionary[a]=s}}}}};function Oo(n,e,t,i,r,s){let o=n.geometry.attributes.position;if(ca.fromBufferAttribute(o,r),ua.fromBufferAttribute(o,s),t.distanceSqToSegment(ca,ua,wc,Vf)>i)return;wc.applyMatrix4(n.matrixWorld);let l=e.ray.origin.distanceTo(wc);if(!(l<e.near||l>e.far))return{distance:l,point:Vf.clone().applyMatrix4(n.matrixWorld),index:r,face:null,faceIndex:null,barycoord:null,object:n}}var Gf=new F,Wf=new F,ha=class extends Nu{constructor(e,t){super(e,t),this.isLineSegments=!0,this.type="LineSegments"}computeLineDistances(){let e=this.geometry;if(e.index===null){let t=e.attributes.position,i=[];for(let r=0,s=t.count;r<s;r+=2)Gf.fromBufferAttribute(t,r),Wf.fromBufferAttribute(t,r+1),i[r]=r===0?0:i[r-1],i[r+1]=i[r]+Gf.distanceTo(Wf);e.setAttribute("lineDistance",new _t(i,1))}else console.warn("THREE.LineSegments.computeLineDistances(): Computation only possible with non-indexed BufferGeometry.");return this}};var vn=class{constructor(){this.type="Curve",this.arcLengthDivisions=200}getPoint(){return console.warn("THREE.Curve: .getPoint() not implemented."),null}getPointAt(e,t){let i=this.getUtoTmapping(e);return this.getPoint(i,t)}getPoints(e=5){let t=[];for(let i=0;i<=e;i++)t.push(this.getPoint(i/e));return t}getSpacedPoints(e=5){let t=[];for(let i=0;i<=e;i++)t.push(this.getPointAt(i/e));return t}getLength(){let e=this.getLengths();return e[e.length-1]}getLengths(e=this.arcLengthDivisions){if(this.cacheArcLengths&&this.cacheArcLengths.length===e+1&&!this.needsUpdate)return this.cacheArcLengths;this.needsUpdate=!1;let t=[],i,r=this.getPoint(0),s=0;t.push(0);for(let o=1;o<=e;o++)i=this.getPoint(o/e),s+=i.distanceTo(r),t.push(s),r=i;return this.cacheArcLengths=t,t}updateArcLengths(){this.needsUpdate=!0,this.getLengths()}getUtoTmapping(e,t){let i=this.getLengths(),r=0,s=i.length,o;t?o=t:o=e*i[s-1];let a=0,l=s-1,c;for(;a<=l;)if(r=Math.floor(a+(l-a)/2),c=i[r]-o,c<0)a=r+1;else if(c>0)l=r-1;else{l=r;break}if(r=l,i[r]===o)return r/(s-1);let u=i[r],d=i[r+1]-u,f=(o-u)/d;return(r+f)/(s-1)}getTangent(e,t){let r=e-1e-4,s=e+1e-4;r<0&&(r=0),s>1&&(s=1);let o=this.getPoint(r),a=this.getPoint(s),l=t||(o.isVector2?new Se:new F);return l.copy(a).sub(o).normalize(),l}getTangentAt(e,t){let i=this.getUtoTmapping(e);return this.getTangent(i,t)}computeFrenetFrames(e,t){let i=new F,r=[],s=[],o=[],a=new F,l=new at;for(let f=0;f<=e;f++){let g=f/e;r[f]=this.getTangentAt(g,new F)}s[0]=new F,o[0]=new F;let c=Number.MAX_VALUE,u=Math.abs(r[0].x),h=Math.abs(r[0].y),d=Math.abs(r[0].z);u<=c&&(c=u,i.set(1,0,0)),h<=c&&(c=h,i.set(0,1,0)),d<=c&&i.set(0,0,1),a.crossVectors(r[0],i).normalize(),s[0].crossVectors(r[0],a),o[0].crossVectors(r[0],s[0]);for(let f=1;f<=e;f++){if(s[f]=s[f-1].clone(),o[f]=o[f-1].clone(),a.crossVectors(r[f-1],r[f]),a.length()>Number.EPSILON){a.normalize();let g=Math.acos(Nt(r[f-1].dot(r[f]),-1,1));s[f].applyMatrix4(l.makeRotationAxis(a,g))}o[f].crossVectors(r[f],s[f])}if(t===!0){let f=Math.acos(Nt(s[0].dot(s[e]),-1,1));f/=e,r[0].dot(a.crossVectors(s[0],s[e]))>0&&(f=-f);for(let g=1;g<=e;g++)s[g].applyMatrix4(l.makeRotationAxis(r[g],f*g)),o[g].crossVectors(r[g],s[g])}return{tangents:r,normals:s,binormals:o}}clone(){return new this.constructor().copy(this)}copy(e){return this.arcLengthDivisions=e.arcLengthDivisions,this}toJSON(){let e={metadata:{version:4.6,type:"Curve",generator:"Curve.toJSON"}};return e.arcLengthDivisions=this.arcLengthDivisions,e.type=this.type,e}fromJSON(e){return this.arcLengthDivisions=e.arcLengthDivisions,this}},Bs=class extends vn{constructor(e=0,t=0,i=1,r=1,s=0,o=Math.PI*2,a=!1,l=0){super(),this.isEllipseCurve=!0,this.type="EllipseCurve",this.aX=e,this.aY=t,this.xRadius=i,this.yRadius=r,this.aStartAngle=s,this.aEndAngle=o,this.aClockwise=a,this.aRotation=l}getPoint(e,t=new Se){let i=t,r=Math.PI*2,s=this.aEndAngle-this.aStartAngle,o=Math.abs(s)<Number.EPSILON;for(;s<0;)s+=r;for(;s>r;)s-=r;s<Number.EPSILON&&(o?s=0:s=r),this.aClockwise===!0&&!o&&(s===r?s=-r:s=s-r);let a=this.aStartAngle+e*s,l=this.aX+this.xRadius*Math.cos(a),c=this.aY+this.yRadius*Math.sin(a);if(this.aRotation!==0){let u=Math.cos(this.aRotation),h=Math.sin(this.aRotation),d=l-this.aX,f=c-this.aY;l=d*u-f*h+this.aX,c=d*h+f*u+this.aY}return i.set(l,c)}copy(e){return super.copy(e),this.aX=e.aX,this.aY=e.aY,this.xRadius=e.xRadius,this.yRadius=e.yRadius,this.aStartAngle=e.aStartAngle,this.aEndAngle=e.aEndAngle,this.aClockwise=e.aClockwise,this.aRotation=e.aRotation,this}toJSON(){let e=super.toJSON();return e.aX=this.aX,e.aY=this.aY,e.xRadius=this.xRadius,e.yRadius=this.yRadius,e.aStartAngle=this.aStartAngle,e.aEndAngle=this.aEndAngle,e.aClockwise=this.aClockwise,e.aRotation=this.aRotation,e}fromJSON(e){return super.fromJSON(e),this.aX=e.aX,this.aY=e.aY,this.xRadius=e.xRadius,this.yRadius=e.yRadius,this.aStartAngle=e.aStartAngle,this.aEndAngle=e.aEndAngle,this.aClockwise=e.aClockwise,this.aRotation=e.aRotation,this}},Uu=class extends Bs{constructor(e,t,i,r,s,o){super(e,t,i,i,r,s,o),this.isArcCurve=!0,this.type="ArcCurve"}};function fh(){let n=0,e=0,t=0,i=0;function r(s,o,a,l){n=s,e=a,t=-3*s+3*o-2*a-l,i=2*s-2*o+a+l}return{initCatmullRom:function(s,o,a,l,c){r(o,a,c*(a-s),c*(l-o))},initNonuniformCatmullRom:function(s,o,a,l,c,u,h){let d=(o-s)/c-(a-s)/(c+u)+(a-o)/u,f=(a-o)/u-(l-o)/(u+h)+(l-a)/h;d*=u,f*=u,r(o,a,d,f)},calc:function(s){let o=s*s,a=o*s;return n+e*s+t*o+i*a}}}var ko=new F,Ec=new fh,Ac=new fh,Tc=new fh,Fu=class extends vn{constructor(e=[],t=!1,i="centripetal",r=.5){super(),this.isCatmullRomCurve3=!0,this.type="CatmullRomCurve3",this.points=e,this.closed=t,this.curveType=i,this.tension=r}getPoint(e,t=new F){let i=t,r=this.points,s=r.length,o=(s-(this.closed?0:1))*e,a=Math.floor(o),l=o-a;this.closed?a+=a>0?0:(Math.floor(Math.abs(a)/s)+1)*s:l===0&&a===s-1&&(a=s-2,l=1);let c,u;this.closed||a>0?c=r[(a-1)%s]:(ko.subVectors(r[0],r[1]).add(r[0]),c=ko);let h=r[a%s],d=r[(a+1)%s];if(this.closed||a+2<s?u=r[(a+2)%s]:(ko.subVectors(r[s-1],r[s-2]).add(r[s-1]),u=ko),this.curveType==="centripetal"||this.curveType==="chordal"){let f=this.curveType==="chordal"?.5:.25,g=Math.pow(c.distanceToSquared(h),f),x=Math.pow(h.distanceToSquared(d),f),m=Math.pow(d.distanceToSquared(u),f);x<1e-4&&(x=1),g<1e-4&&(g=x),m<1e-4&&(m=x),Ec.initNonuniformCatmullRom(c.x,h.x,d.x,u.x,g,x,m),Ac.initNonuniformCatmullRom(c.y,h.y,d.y,u.y,g,x,m),Tc.initNonuniformCatmullRom(c.z,h.z,d.z,u.z,g,x,m)}else this.curveType==="catmullrom"&&(Ec.initCatmullRom(c.x,h.x,d.x,u.x,this.tension),Ac.initCatmullRom(c.y,h.y,d.y,u.y,this.tension),Tc.initCatmullRom(c.z,h.z,d.z,u.z,this.tension));return i.set(Ec.calc(l),Ac.calc(l),Tc.calc(l)),i}copy(e){super.copy(e),this.points=[];for(let t=0,i=e.points.length;t<i;t++){let r=e.points[t];this.points.push(r.clone())}return this.closed=e.closed,this.curveType=e.curveType,this.tension=e.tension,this}toJSON(){let e=super.toJSON();e.points=[];for(let t=0,i=this.points.length;t<i;t++){let r=this.points[t];e.points.push(r.toArray())}return e.closed=this.closed,e.curveType=this.curveType,e.tension=this.tension,e}fromJSON(e){super.fromJSON(e),this.points=[];for(let t=0,i=e.points.length;t<i;t++){let r=e.points[t];this.points.push(new F().fromArray(r))}return this.closed=e.closed,this.curveType=e.curveType,this.tension=e.tension,this}};function Xf(n,e,t,i,r){let s=(i-e)*.5,o=(r-t)*.5,a=n*n,l=n*a;return(2*t-2*i+s+o)*l+(-3*t+3*i-2*s-o)*a+s*n+t}function tM(n,e){let t=1-n;return t*t*e}function nM(n,e){return 2*(1-n)*n*e}function iM(n,e){return n*n*e}function Ps(n,e,t,i){return tM(n,e)+nM(n,t)+iM(n,i)}function rM(n,e){let t=1-n;return t*t*t*e}function sM(n,e){let t=1-n;return 3*t*t*n*e}function oM(n,e){return 3*(1-n)*n*n*e}function aM(n,e){return n*n*n*e}function Is(n,e,t,i,r){return rM(n,e)+sM(n,t)+oM(n,i)+aM(n,r)}var da=class extends vn{constructor(e=new Se,t=new Se,i=new Se,r=new Se){super(),this.isCubicBezierCurve=!0,this.type="CubicBezierCurve",this.v0=e,this.v1=t,this.v2=i,this.v3=r}getPoint(e,t=new Se){let i=t,r=this.v0,s=this.v1,o=this.v2,a=this.v3;return i.set(Is(e,r.x,s.x,o.x,a.x),Is(e,r.y,s.y,o.y,a.y)),i}copy(e){return super.copy(e),this.v0.copy(e.v0),this.v1.copy(e.v1),this.v2.copy(e.v2),this.v3.copy(e.v3),this}toJSON(){let e=super.toJSON();return e.v0=this.v0.toArray(),e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e.v3=this.v3.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v0.fromArray(e.v0),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this.v3.fromArray(e.v3),this}},Ou=class extends vn{constructor(e=new F,t=new F,i=new F,r=new F){super(),this.isCubicBezierCurve3=!0,this.type="CubicBezierCurve3",this.v0=e,this.v1=t,this.v2=i,this.v3=r}getPoint(e,t=new F){let i=t,r=this.v0,s=this.v1,o=this.v2,a=this.v3;return i.set(Is(e,r.x,s.x,o.x,a.x),Is(e,r.y,s.y,o.y,a.y),Is(e,r.z,s.z,o.z,a.z)),i}copy(e){return super.copy(e),this.v0.copy(e.v0),this.v1.copy(e.v1),this.v2.copy(e.v2),this.v3.copy(e.v3),this}toJSON(){let e=super.toJSON();return e.v0=this.v0.toArray(),e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e.v3=this.v3.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v0.fromArray(e.v0),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this.v3.fromArray(e.v3),this}},fa=class extends vn{constructor(e=new Se,t=new Se){super(),this.isLineCurve=!0,this.type="LineCurve",this.v1=e,this.v2=t}getPoint(e,t=new Se){let i=t;return e===1?i.copy(this.v2):(i.copy(this.v2).sub(this.v1),i.multiplyScalar(e).add(this.v1)),i}getPointAt(e,t){return this.getPoint(e,t)}getTangent(e,t=new Se){return t.subVectors(this.v2,this.v1).normalize()}getTangentAt(e,t){return this.getTangent(e,t)}copy(e){return super.copy(e),this.v1.copy(e.v1),this.v2.copy(e.v2),this}toJSON(){let e=super.toJSON();return e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this}},ku=class extends vn{constructor(e=new F,t=new F){super(),this.isLineCurve3=!0,this.type="LineCurve3",this.v1=e,this.v2=t}getPoint(e,t=new F){let i=t;return e===1?i.copy(this.v2):(i.copy(this.v2).sub(this.v1),i.multiplyScalar(e).add(this.v1)),i}getPointAt(e,t){return this.getPoint(e,t)}getTangent(e,t=new F){return t.subVectors(this.v2,this.v1).normalize()}getTangentAt(e,t){return this.getTangent(e,t)}copy(e){return super.copy(e),this.v1.copy(e.v1),this.v2.copy(e.v2),this}toJSON(){let e=super.toJSON();return e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this}},pa=class extends vn{constructor(e=new Se,t=new Se,i=new Se){super(),this.isQuadraticBezierCurve=!0,this.type="QuadraticBezierCurve",this.v0=e,this.v1=t,this.v2=i}getPoint(e,t=new Se){let i=t,r=this.v0,s=this.v1,o=this.v2;return i.set(Ps(e,r.x,s.x,o.x),Ps(e,r.y,s.y,o.y)),i}copy(e){return super.copy(e),this.v0.copy(e.v0),this.v1.copy(e.v1),this.v2.copy(e.v2),this}toJSON(){let e=super.toJSON();return e.v0=this.v0.toArray(),e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v0.fromArray(e.v0),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this}},Bu=class extends vn{constructor(e=new F,t=new F,i=new F){super(),this.isQuadraticBezierCurve3=!0,this.type="QuadraticBezierCurve3",this.v0=e,this.v1=t,this.v2=i}getPoint(e,t=new F){let i=t,r=this.v0,s=this.v1,o=this.v2;return i.set(Ps(e,r.x,s.x,o.x),Ps(e,r.y,s.y,o.y),Ps(e,r.z,s.z,o.z)),i}copy(e){return super.copy(e),this.v0.copy(e.v0),this.v1.copy(e.v1),this.v2.copy(e.v2),this}toJSON(){let e=super.toJSON();return e.v0=this.v0.toArray(),e.v1=this.v1.toArray(),e.v2=this.v2.toArray(),e}fromJSON(e){return super.fromJSON(e),this.v0.fromArray(e.v0),this.v1.fromArray(e.v1),this.v2.fromArray(e.v2),this}},ma=class extends vn{constructor(e=[]){super(),this.isSplineCurve=!0,this.type="SplineCurve",this.points=e}getPoint(e,t=new Se){let i=t,r=this.points,s=(r.length-1)*e,o=Math.floor(s),a=s-o,l=r[o===0?o:o-1],c=r[o],u=r[o>r.length-2?r.length-1:o+1],h=r[o>r.length-3?r.length-1:o+2];return i.set(Xf(a,l.x,c.x,u.x,h.x),Xf(a,l.y,c.y,u.y,h.y)),i}copy(e){super.copy(e),this.points=[];for(let t=0,i=e.points.length;t<i;t++){let r=e.points[t];this.points.push(r.clone())}return this}toJSON(){let e=super.toJSON();e.points=[];for(let t=0,i=this.points.length;t<i;t++){let r=this.points[t];e.points.push(r.toArray())}return e}fromJSON(e){super.fromJSON(e),this.points=[];for(let t=0,i=e.points.length;t<i;t++){let r=e.points[t];this.points.push(new Se().fromArray(r))}return this}},zu=Object.freeze({__proto__:null,ArcCurve:Uu,CatmullRomCurve3:Fu,CubicBezierCurve:da,CubicBezierCurve3:Ou,EllipseCurve:Bs,LineCurve:fa,LineCurve3:ku,QuadraticBezierCurve:pa,QuadraticBezierCurve3:Bu,SplineCurve:ma}),Hu=class extends vn{constructor(){super(),this.type="CurvePath",this.curves=[],this.autoClose=!1}add(e){this.curves.push(e)}closePath(){let e=this.curves[0].getPoint(0),t=this.curves[this.curves.length-1].getPoint(1);if(!e.equals(t)){let i=e.isVector2===!0?"LineCurve":"LineCurve3";this.curves.push(new zu[i](t,e))}return this}getPoint(e,t){let i=e*this.getLength(),r=this.getCurveLengths(),s=0;for(;s<r.length;){if(r[s]>=i){let o=r[s]-i,a=this.curves[s],l=a.getLength(),c=l===0?0:1-o/l;return a.getPointAt(c,t)}s++}return null}getLength(){let e=this.getCurveLengths();return e[e.length-1]}updateArcLengths(){this.needsUpdate=!0,this.cacheLengths=null,this.getCurveLengths()}getCurveLengths(){if(this.cacheLengths&&this.cacheLengths.length===this.curves.length)return this.cacheLengths;let e=[],t=0;for(let i=0,r=this.curves.length;i<r;i++)t+=this.curves[i].getLength(),e.push(t);return this.cacheLengths=e,e}getSpacedPoints(e=40){let t=[];for(let i=0;i<=e;i++)t.push(this.getPoint(i/e));return this.autoClose&&t.push(t[0]),t}getPoints(e=12){let t=[],i;for(let r=0,s=this.curves;r<s.length;r++){let o=s[r],a=o.isEllipseCurve?e*2:o.isLineCurve||o.isLineCurve3?1:o.isSplineCurve?e*o.points.length:e,l=o.getPoints(a);for(let c=0;c<l.length;c++){let u=l[c];i&&i.equals(u)||(t.push(u),i=u)}}return this.autoClose&&t.length>1&&!t[t.length-1].equals(t[0])&&t.push(t[0]),t}copy(e){super.copy(e),this.curves=[];for(let t=0,i=e.curves.length;t<i;t++){let r=e.curves[t];this.curves.push(r.clone())}return this.autoClose=e.autoClose,this}toJSON(){let e=super.toJSON();e.autoClose=this.autoClose,e.curves=[];for(let t=0,i=this.curves.length;t<i;t++){let r=this.curves[t];e.curves.push(r.toJSON())}return e}fromJSON(e){super.fromJSON(e),this.autoClose=e.autoClose,this.curves=[];for(let t=0,i=e.curves.length;t<i;t++){let r=e.curves[t];this.curves.push(new zu[r.type]().fromJSON(r))}return this}},ga=class extends Hu{constructor(e){super(),this.type="Path",this.currentPoint=new Se,e&&this.setFromPoints(e)}setFromPoints(e){this.moveTo(e[0].x,e[0].y);for(let t=1,i=e.length;t<i;t++)this.lineTo(e[t].x,e[t].y);return this}moveTo(e,t){return this.currentPoint.set(e,t),this}lineTo(e,t){let i=new fa(this.currentPoint.clone(),new Se(e,t));return this.curves.push(i),this.currentPoint.set(e,t),this}quadraticCurveTo(e,t,i,r){let s=new pa(this.currentPoint.clone(),new Se(e,t),new Se(i,r));return this.curves.push(s),this.currentPoint.set(i,r),this}bezierCurveTo(e,t,i,r,s,o){let a=new da(this.currentPoint.clone(),new Se(e,t),new Se(i,r),new Se(s,o));return this.curves.push(a),this.currentPoint.set(s,o),this}splineThru(e){let t=[this.currentPoint.clone()].concat(e),i=new ma(t);return this.curves.push(i),this.currentPoint.copy(e[e.length-1]),this}arc(e,t,i,r,s,o){let a=this.currentPoint.x,l=this.currentPoint.y;return this.absarc(e+a,t+l,i,r,s,o),this}absarc(e,t,i,r,s,o){return this.absellipse(e,t,i,i,r,s,o),this}ellipse(e,t,i,r,s,o,a,l){let c=this.currentPoint.x,u=this.currentPoint.y;return this.absellipse(e+c,t+u,i,r,s,o,a,l),this}absellipse(e,t,i,r,s,o,a,l){let c=new Bs(e,t,i,r,s,o,a,l);if(this.curves.length>0){let h=c.getPoint(0);h.equals(this.currentPoint)||this.lineTo(h.x,h.y)}this.curves.push(c);let u=c.getPoint(1);return this.currentPoint.copy(u),this}copy(e){return super.copy(e),this.currentPoint.copy(e.currentPoint),this}toJSON(){let e=super.toJSON();return e.currentPoint=this.currentPoint.toArray(),e}fromJSON(e){return super.fromJSON(e),this.currentPoint.fromArray(e.currentPoint),this}};var zs=class n extends Jt{constructor(e=1,t=1,i=1,r=32,s=1,o=!1,a=0,l=Math.PI*2){super(),this.type="CylinderGeometry",this.parameters={radiusTop:e,radiusBottom:t,height:i,radialSegments:r,heightSegments:s,openEnded:o,thetaStart:a,thetaLength:l};let c=this;r=Math.floor(r),s=Math.floor(s);let u=[],h=[],d=[],f=[],g=0,x=[],m=i/2,p=0;C(),o===!1&&(e>0&&S(!0),t>0&&S(!1)),this.setIndex(u),this.setAttribute("position",new _t(h,3)),this.setAttribute("normal",new _t(d,3)),this.setAttribute("uv",new _t(f,2));function C(){let y=new F,T=new F,A=0,E=(t-e)/i;for(let I=0;I<=s;I++){let w=[],_=I/s,P=_*(t-e)+e;for(let B=0;B<=r;B++){let H=B/r,W=H*l+a,J=Math.sin(W),q=Math.cos(W);T.x=P*J,T.y=-_*i+m,T.z=P*q,h.push(T.x,T.y,T.z),y.set(J,E,q).normalize(),d.push(y.x,y.y,y.z),f.push(H,1-_),w.push(g++)}x.push(w)}for(let I=0;I<r;I++)for(let w=0;w<s;w++){let _=x[w][I],P=x[w+1][I],B=x[w+1][I+1],H=x[w][I+1];(e>0||w!==0)&&(u.push(_,P,H),A+=3),(t>0||w!==s-1)&&(u.push(P,B,H),A+=3)}c.addGroup(p,A,0),p+=A}function S(y){let T=g,A=new Se,E=new F,I=0,w=y===!0?e:t,_=y===!0?1:-1;for(let B=1;B<=r;B++)h.push(0,m*_,0),d.push(0,_,0),f.push(.5,.5),g++;let P=g;for(let B=0;B<=r;B++){let W=B/r*l+a,J=Math.cos(W),q=Math.sin(W);E.x=w*q,E.y=m*_,E.z=w*J,h.push(E.x,E.y,E.z),d.push(0,_,0),A.x=J*.5+.5,A.y=q*.5*_+.5,f.push(A.x,A.y),g++}for(let B=0;B<r;B++){let H=T+B,W=P+B;y===!0?u.push(W,W+1,H):u.push(W+1,W,H),I+=3}c.addGroup(p,I,y===!0?1:2),p+=I}}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}static fromJSON(e){return new n(e.radiusTop,e.radiusBottom,e.height,e.radialSegments,e.heightSegments,e.openEnded,e.thetaStart,e.thetaLength)}},xa=class n extends zs{constructor(e=1,t=1,i=32,r=1,s=!1,o=0,a=Math.PI*2){super(0,e,t,i,r,s,o,a),this.type="ConeGeometry",this.parameters={radius:e,height:t,radialSegments:i,heightSegments:r,openEnded:s,thetaStart:o,thetaLength:a}}static fromJSON(e){return new n(e.radius,e.height,e.radialSegments,e.heightSegments,e.openEnded,e.thetaStart,e.thetaLength)}};var Hs=class extends ga{constructor(e){super(e),this.uuid=zn(),this.type="Shape",this.holes=[]}getPointsHoles(e){let t=[];for(let i=0,r=this.holes.length;i<r;i++)t[i]=this.holes[i].getPoints(e);return t}extractPoints(e){return{shape:this.getPoints(e),holes:this.getPointsHoles(e)}}copy(e){super.copy(e),this.holes=[];for(let t=0,i=e.holes.length;t<i;t++){let r=e.holes[t];this.holes.push(r.clone())}return this}toJSON(){let e=super.toJSON();e.uuid=this.uuid,e.holes=[];for(let t=0,i=this.holes.length;t<i;t++){let r=this.holes[t];e.holes.push(r.toJSON())}return e}fromJSON(e){super.fromJSON(e),this.uuid=e.uuid,this.holes=[];for(let t=0,i=e.holes.length;t<i;t++){let r=e.holes[t];this.holes.push(new ga().fromJSON(r))}return this}},lM={triangulate:function(n,e,t=2){let i=e&&e.length,r=i?e[0]*t:n.length,s=wp(n,0,r,t,!0),o=[];if(!s||s.next===s.prev)return o;let a,l,c,u,h,d,f;if(i&&(s=fM(n,e,s,t)),n.length>80*t){a=c=n[0],l=u=n[1];for(let g=t;g<r;g+=t)h=n[g],d=n[g+1],h<a&&(a=h),d<l&&(l=d),h>c&&(c=h),d>u&&(u=d);f=Math.max(c-a,u-l),f=f!==0?32767/f:0}return Vs(s,o,t,a,l,f,0),o}};function wp(n,e,t,i,r){let s,o;if(r===wM(n,e,t,i)>0)for(s=e;s<t;s+=i)o=$f(s,n[s],n[s+1],o);else for(s=t-i;s>=e;s-=i)o=$f(s,n[s],n[s+1],o);return o&&La(o,o.next)&&(Ws(o),o=o.next),o}function sr(n,e){if(!n)return n;e||(e=n);let t=n,i;do if(i=!1,!t.steiner&&(La(t,t.next)||St(t.prev,t,t.next)===0)){if(Ws(t),t=e=t.prev,t===t.next)break;i=!0}else t=t.next;while(i||t!==e);return e}function Vs(n,e,t,i,r,s,o){if(!n)return;!o&&s&&yM(n,i,r,s);let a=n,l,c;for(;n.prev!==n.next;){if(l=n.prev,c=n.next,s?uM(n,i,r,s):cM(n)){e.push(l.i/t|0),e.push(n.i/t|0),e.push(c.i/t|0),Ws(n),n=c.next,a=c.next;continue}if(n=c,n===a){o?o===1?(n=hM(sr(n),e,t),Vs(n,e,t,i,r,s,2)):o===2&&dM(n,e,t,i,r,s):Vs(sr(n),e,t,i,r,s,1);break}}}function cM(n){let e=n.prev,t=n,i=n.next;if(St(e,t,i)>=0)return!1;let r=e.x,s=t.x,o=i.x,a=e.y,l=t.y,c=i.y,u=r<s?r<o?r:o:s<o?s:o,h=a<l?a<c?a:c:l<c?l:c,d=r>s?r>o?r:o:s>o?s:o,f=a>l?a>c?a:c:l>c?l:c,g=i.next;for(;g!==e;){if(g.x>=u&&g.x<=d&&g.y>=h&&g.y<=f&&Hr(r,a,s,l,o,c,g.x,g.y)&&St(g.prev,g,g.next)>=0)return!1;g=g.next}return!0}function uM(n,e,t,i){let r=n.prev,s=n,o=n.next;if(St(r,s,o)>=0)return!1;let a=r.x,l=s.x,c=o.x,u=r.y,h=s.y,d=o.y,f=a<l?a<c?a:c:l<c?l:c,g=u<h?u<d?u:d:h<d?h:d,x=a>l?a>c?a:c:l>c?l:c,m=u>h?u>d?u:d:h>d?h:d,p=Vu(f,g,e,t,i),C=Vu(x,m,e,t,i),S=n.prevZ,y=n.nextZ;for(;S&&S.z>=p&&y&&y.z<=C;){if(S.x>=f&&S.x<=x&&S.y>=g&&S.y<=m&&S!==r&&S!==o&&Hr(a,u,l,h,c,d,S.x,S.y)&&St(S.prev,S,S.next)>=0||(S=S.prevZ,y.x>=f&&y.x<=x&&y.y>=g&&y.y<=m&&y!==r&&y!==o&&Hr(a,u,l,h,c,d,y.x,y.y)&&St(y.prev,y,y.next)>=0))return!1;y=y.nextZ}for(;S&&S.z>=p;){if(S.x>=f&&S.x<=x&&S.y>=g&&S.y<=m&&S!==r&&S!==o&&Hr(a,u,l,h,c,d,S.x,S.y)&&St(S.prev,S,S.next)>=0)return!1;S=S.prevZ}for(;y&&y.z<=C;){if(y.x>=f&&y.x<=x&&y.y>=g&&y.y<=m&&y!==r&&y!==o&&Hr(a,u,l,h,c,d,y.x,y.y)&&St(y.prev,y,y.next)>=0)return!1;y=y.nextZ}return!0}function hM(n,e,t){let i=n;do{let r=i.prev,s=i.next.next;!La(r,s)&&Ep(r,i,i.next,s)&&Gs(r,s)&&Gs(s,r)&&(e.push(r.i/t|0),e.push(i.i/t|0),e.push(s.i/t|0),Ws(i),Ws(i.next),i=n=s),i=i.next}while(i!==n);return sr(i)}function dM(n,e,t,i,r,s){let o=n;do{let a=o.next.next;for(;a!==o.prev;){if(o.i!==a.i&&bM(o,a)){let l=Ap(o,a);o=sr(o,o.next),l=sr(l,l.next),Vs(o,e,t,i,r,s,0),Vs(l,e,t,i,r,s,0);return}a=a.next}o=o.next}while(o!==n)}function fM(n,e,t,i){let r=[],s,o,a,l,c;for(s=0,o=e.length;s<o;s++)a=e[s]*i,l=s<o-1?e[s+1]*i:n.length,c=wp(n,a,l,i,!1),c===c.next&&(c.steiner=!0),r.push(vM(c));for(r.sort(pM),s=0;s<r.length;s++)t=mM(r[s],t);return t}function pM(n,e){return n.x-e.x}function mM(n,e){let t=gM(n,e);if(!t)return e;let i=Ap(t,n);return sr(i,i.next),sr(t,t.next)}function gM(n,e){let t=e,i=-1/0,r,s=n.x,o=n.y;do{if(o<=t.y&&o>=t.next.y&&t.next.y!==t.y){let d=t.x+(o-t.y)*(t.next.x-t.x)/(t.next.y-t.y);if(d<=s&&d>i&&(i=d,r=t.x<t.next.x?t:t.next,d===s))return r}t=t.next}while(t!==e);if(!r)return null;let a=r,l=r.x,c=r.y,u=1/0,h;t=r;do s>=t.x&&t.x>=l&&s!==t.x&&Hr(o<c?s:i,o,l,c,o<c?i:s,o,t.x,t.y)&&(h=Math.abs(o-t.y)/(s-t.x),Gs(t,n)&&(h<u||h===u&&(t.x>r.x||t.x===r.x&&xM(r,t)))&&(r=t,u=h)),t=t.next;while(t!==a);return r}function xM(n,e){return St(n.prev,n,e.prev)<0&&St(e.next,n,n.next)<0}function yM(n,e,t,i){let r=n;do r.z===0&&(r.z=Vu(r.x,r.y,e,t,i)),r.prevZ=r.prev,r.nextZ=r.next,r=r.next;while(r!==n);r.prevZ.nextZ=null,r.prevZ=null,_M(r)}function _M(n){let e,t,i,r,s,o,a,l,c=1;do{for(t=n,n=null,s=null,o=0;t;){for(o++,i=t,a=0,e=0;e<c&&(a++,i=i.nextZ,!!i);e++);for(l=c;a>0||l>0&&i;)a!==0&&(l===0||!i||t.z<=i.z)?(r=t,t=t.nextZ,a--):(r=i,i=i.nextZ,l--),s?s.nextZ=r:n=r,r.prevZ=s,s=r;t=i}s.nextZ=null,c*=2}while(o>1);return n}function Vu(n,e,t,i,r){return n=(n-t)*r|0,e=(e-i)*r|0,n=(n|n<<8)&16711935,n=(n|n<<4)&252645135,n=(n|n<<2)&858993459,n=(n|n<<1)&1431655765,e=(e|e<<8)&16711935,e=(e|e<<4)&252645135,e=(e|e<<2)&858993459,e=(e|e<<1)&1431655765,n|e<<1}function vM(n){let e=n,t=n;do(e.x<t.x||e.x===t.x&&e.y<t.y)&&(t=e),e=e.next;while(e!==n);return t}function Hr(n,e,t,i,r,s,o,a){return(r-o)*(e-a)>=(n-o)*(s-a)&&(n-o)*(i-a)>=(t-o)*(e-a)&&(t-o)*(s-a)>=(r-o)*(i-a)}function bM(n,e){return n.next.i!==e.i&&n.prev.i!==e.i&&!MM(n,e)&&(Gs(n,e)&&Gs(e,n)&&SM(n,e)&&(St(n.prev,n,e.prev)||St(n,e.prev,e))||La(n,e)&&St(n.prev,n,n.next)>0&&St(e.prev,e,e.next)>0)}function St(n,e,t){return(e.y-n.y)*(t.x-e.x)-(e.x-n.x)*(t.y-e.y)}function La(n,e){return n.x===e.x&&n.y===e.y}function Ep(n,e,t,i){let r=zo(St(n,e,t)),s=zo(St(n,e,i)),o=zo(St(t,i,n)),a=zo(St(t,i,e));return!!(r!==s&&o!==a||r===0&&Bo(n,t,e)||s===0&&Bo(n,i,e)||o===0&&Bo(t,n,i)||a===0&&Bo(t,e,i))}function Bo(n,e,t){return e.x<=Math.max(n.x,t.x)&&e.x>=Math.min(n.x,t.x)&&e.y<=Math.max(n.y,t.y)&&e.y>=Math.min(n.y,t.y)}function zo(n){return n>0?1:n<0?-1:0}function MM(n,e){let t=n;do{if(t.i!==n.i&&t.next.i!==n.i&&t.i!==e.i&&t.next.i!==e.i&&Ep(t,t.next,n,e))return!0;t=t.next}while(t!==n);return!1}function Gs(n,e){return St(n.prev,n,n.next)<0?St(n,e,n.next)>=0&&St(n,n.prev,e)>=0:St(n,e,n.prev)<0||St(n,n.next,e)<0}function SM(n,e){let t=n,i=!1,r=(n.x+e.x)/2,s=(n.y+e.y)/2;do t.y>s!=t.next.y>s&&t.next.y!==t.y&&r<(t.next.x-t.x)*(s-t.y)/(t.next.y-t.y)+t.x&&(i=!i),t=t.next;while(t!==n);return i}function Ap(n,e){let t=new Gu(n.i,n.x,n.y),i=new Gu(e.i,e.x,e.y),r=n.next,s=e.prev;return n.next=e,e.prev=n,t.next=r,r.prev=t,i.next=t,t.prev=i,s.next=i,i.prev=s,i}function $f(n,e,t,i){let r=new Gu(n,e,t);return i?(r.next=i.next,r.prev=i,i.next.prev=r,i.next=r):(r.prev=r,r.next=r),r}function Ws(n){n.next.prev=n.prev,n.prev.next=n.next,n.prevZ&&(n.prevZ.nextZ=n.nextZ),n.nextZ&&(n.nextZ.prevZ=n.prevZ)}function Gu(n,e,t){this.i=n,this.x=e,this.y=t,this.prev=null,this.next=null,this.z=0,this.prevZ=null,this.nextZ=null,this.steiner=!1}function wM(n,e,t,i){let r=0;for(let s=e,o=t-i;s<t;s+=i)r+=(n[o]-n[s])*(n[s+1]+n[o+1]),o=s;return r}var Ls=class n{static area(e){let t=e.length,i=0;for(let r=t-1,s=0;s<t;r=s++)i+=e[r].x*e[s].y-e[s].x*e[r].y;return i*.5}static isClockWise(e){return n.area(e)<0}static triangulateShape(e,t){let i=[],r=[],s=[];qf(e),Yf(i,e);let o=e.length;t.forEach(qf);for(let l=0;l<t.length;l++)r.push(o),o+=t[l].length,Yf(i,t[l]);let a=lM.triangulate(i,r);for(let l=0;l<a.length;l+=3)s.push(a.slice(l,l+3));return s}};function qf(n){let e=n.length;e>2&&n[e-1].equals(n[0])&&n.pop()}function Yf(n,e){for(let t=0;t<e.length;t++)n.push(e[t].x),n.push(e[t].y)}var ya=class n extends Jt{constructor(e=new Hs([new Se(.5,.5),new Se(-.5,.5),new Se(-.5,-.5),new Se(.5,-.5)]),t={}){super(),this.type="ExtrudeGeometry",this.parameters={shapes:e,options:t},e=Array.isArray(e)?e:[e];let i=this,r=[],s=[];for(let a=0,l=e.length;a<l;a++){let c=e[a];o(c)}this.setAttribute("position",new _t(r,3)),this.setAttribute("uv",new _t(s,2)),this.computeVertexNormals();function o(a){let l=[],c=t.curveSegments!==void 0?t.curveSegments:12,u=t.steps!==void 0?t.steps:1,h=t.depth!==void 0?t.depth:1,d=t.bevelEnabled!==void 0?t.bevelEnabled:!0,f=t.bevelThickness!==void 0?t.bevelThickness:.2,g=t.bevelSize!==void 0?t.bevelSize:f-.1,x=t.bevelOffset!==void 0?t.bevelOffset:0,m=t.bevelSegments!==void 0?t.bevelSegments:3,p=t.extrudePath,C=t.UVGenerator!==void 0?t.UVGenerator:EM,S,y=!1,T,A,E,I;p&&(S=p.getSpacedPoints(u),y=!0,d=!1,T=p.computeFrenetFrames(u,!1),A=new F,E=new F,I=new F),d||(m=0,f=0,g=0,x=0);let w=a.extractPoints(c),_=w.shape,P=w.holes;if(!Ls.isClockWise(_)){_=_.reverse();for(let te=0,ce=P.length;te<ce;te++){let L=P[te];Ls.isClockWise(L)&&(P[te]=L.reverse())}}let H=Ls.triangulateShape(_,P),W=_;for(let te=0,ce=P.length;te<ce;te++){let L=P[te];_=_.concat(L)}function J(te,ce,L){return ce||console.error("THREE.ExtrudeGeometry: vec does not exist"),te.clone().addScaledVector(ce,L)}let q=_.length,ne=H.length;function $(te,ce,L){let Ne,re,Re,he=te.x-ce.x,Ve=te.y-ce.y,Te=L.x-te.x,R=L.y-te.y,v=he*he+Ve*Ve,G=he*R-Ve*Te;if(Math.abs(G)>Number.EPSILON){let D=Math.sqrt(v),V=Math.sqrt(Te*Te+R*R),Z=ce.x-Ve/D,le=ce.y+he/D,oe=L.x-R/V,ge=L.y+Te/V,Be=((oe-Z)*R-(ge-le)*Te)/(he*R-Ve*Te);Ne=Z+he*Be-te.x,re=le+Ve*Be-te.y;let Q=Ne*Ne+re*re;if(Q<=2)return new Se(Ne,re);Re=Math.sqrt(Q/2)}else{let D=!1;he>Number.EPSILON?Te>Number.EPSILON&&(D=!0):he<-Number.EPSILON?Te<-Number.EPSILON&&(D=!0):Math.sign(Ve)===Math.sign(R)&&(D=!0),D?(Ne=-Ve,re=he,Re=Math.sqrt(v)):(Ne=he,re=Ve,Re=Math.sqrt(v/2))}return new Se(Ne/Re,re/Re)}let fe=[];for(let te=0,ce=W.length,L=ce-1,Ne=te+1;te<ce;te++,L++,Ne++)L===ce&&(L=0),Ne===ce&&(Ne=0),fe[te]=$(W[te],W[L],W[Ne]);let we=[],Ce,Ue=fe.concat();for(let te=0,ce=P.length;te<ce;te++){let L=P[te];Ce=[];for(let Ne=0,re=L.length,Re=re-1,he=Ne+1;Ne<re;Ne++,Re++,he++)Re===re&&(Re=0),he===re&&(he=0),Ce[Ne]=$(L[Ne],L[Re],L[he]);we.push(Ce),Ue=Ue.concat(Ce)}for(let te=0;te<m;te++){let ce=te/m,L=f*Math.cos(ce*Math.PI/2),Ne=g*Math.sin(ce*Math.PI/2)+x;for(let re=0,Re=W.length;re<Re;re++){let he=J(W[re],fe[re],Ne);se(he.x,he.y,-L)}for(let re=0,Re=P.length;re<Re;re++){let he=P[re];Ce=we[re];for(let Ve=0,Te=he.length;Ve<Te;Ve++){let R=J(he[Ve],Ce[Ve],Ne);se(R.x,R.y,-L)}}}let ze=g+x;for(let te=0;te<q;te++){let ce=d?J(_[te],Ue[te],ze):_[te];y?(E.copy(T.normals[0]).multiplyScalar(ce.x),A.copy(T.binormals[0]).multiplyScalar(ce.y),I.copy(S[0]).add(E).add(A),se(I.x,I.y,I.z)):se(ce.x,ce.y,0)}for(let te=1;te<=u;te++)for(let ce=0;ce<q;ce++){let L=d?J(_[ce],Ue[ce],ze):_[ce];y?(E.copy(T.normals[te]).multiplyScalar(L.x),A.copy(T.binormals[te]).multiplyScalar(L.y),I.copy(S[te]).add(E).add(A),se(I.x,I.y,I.z)):se(L.x,L.y,h/u*te)}for(let te=m-1;te>=0;te--){let ce=te/m,L=f*Math.cos(ce*Math.PI/2),Ne=g*Math.sin(ce*Math.PI/2)+x;for(let re=0,Re=W.length;re<Re;re++){let he=J(W[re],fe[re],Ne);se(he.x,he.y,h+L)}for(let re=0,Re=P.length;re<Re;re++){let he=P[re];Ce=we[re];for(let Ve=0,Te=he.length;Ve<Te;Ve++){let R=J(he[Ve],Ce[Ve],Ne);y?se(R.x,R.y+S[u-1].y,S[u-1].x+L):se(R.x,R.y,h+L)}}}j(),ie();function j(){let te=r.length/3;if(d){let ce=0,L=q*ce;for(let Ne=0;Ne<ne;Ne++){let re=H[Ne];Pe(re[2]+L,re[1]+L,re[0]+L)}ce=u+m*2,L=q*ce;for(let Ne=0;Ne<ne;Ne++){let re=H[Ne];Pe(re[0]+L,re[1]+L,re[2]+L)}}else{for(let ce=0;ce<ne;ce++){let L=H[ce];Pe(L[2],L[1],L[0])}for(let ce=0;ce<ne;ce++){let L=H[ce];Pe(L[0]+q*u,L[1]+q*u,L[2]+q*u)}}i.addGroup(te,r.length/3-te,0)}function ie(){let te=r.length/3,ce=0;Me(W,ce),ce+=W.length;for(let L=0,Ne=P.length;L<Ne;L++){let re=P[L];Me(re,ce),ce+=re.length}i.addGroup(te,r.length/3-te,1)}function Me(te,ce){let L=te.length;for(;--L>=0;){let Ne=L,re=L-1;re<0&&(re=te.length-1);for(let Re=0,he=u+m*2;Re<he;Re++){let Ve=q*Re,Te=q*(Re+1),R=ce+Ne+Ve,v=ce+re+Ve,G=ce+re+Te,D=ce+Ne+Te;ke(R,v,G,D)}}}function se(te,ce,L){l.push(te),l.push(ce),l.push(L)}function Pe(te,ce,L){He(te),He(ce),He(L);let Ne=r.length/3,re=C.generateTopUV(i,r,Ne-3,Ne-2,Ne-1);nt(re[0]),nt(re[1]),nt(re[2])}function ke(te,ce,L,Ne){He(te),He(ce),He(Ne),He(ce),He(L),He(Ne);let re=r.length/3,Re=C.generateSideWallUV(i,r,re-6,re-3,re-2,re-1);nt(Re[0]),nt(Re[1]),nt(Re[3]),nt(Re[1]),nt(Re[2]),nt(Re[3])}function He(te){r.push(l[te*3+0]),r.push(l[te*3+1]),r.push(l[te*3+2])}function nt(te){s.push(te.x),s.push(te.y)}}}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}toJSON(){let e=super.toJSON(),t=this.parameters.shapes,i=this.parameters.options;return AM(t,i,e)}static fromJSON(e,t){let i=[];for(let s=0,o=e.shapes.length;s<o;s++){let a=t[e.shapes[s]];i.push(a)}let r=e.options.extrudePath;return r!==void 0&&(e.options.extrudePath=new zu[r.type]().fromJSON(r)),new n(i,e.options)}},EM={generateTopUV:function(n,e,t,i,r){let s=e[t*3],o=e[t*3+1],a=e[i*3],l=e[i*3+1],c=e[r*3],u=e[r*3+1];return[new Se(s,o),new Se(a,l),new Se(c,u)]},generateSideWallUV:function(n,e,t,i,r,s){let o=e[t*3],a=e[t*3+1],l=e[t*3+2],c=e[i*3],u=e[i*3+1],h=e[i*3+2],d=e[r*3],f=e[r*3+1],g=e[r*3+2],x=e[s*3],m=e[s*3+1],p=e[s*3+2];return Math.abs(a-u)<Math.abs(o-c)?[new Se(o,1-l),new Se(c,1-h),new Se(d,1-g),new Se(x,1-p)]:[new Se(a,1-l),new Se(u,1-h),new Se(f,1-g),new Se(m,1-p)]}};function AM(n,e,t){if(t.shapes=[],Array.isArray(n))for(let i=0,r=n.length;i<r;i++){let s=n[i];t.shapes.push(s.uuid)}else t.shapes.push(n.uuid);return t.options=Object.assign({},e),e.extrudePath!==void 0&&(t.options.extrudePath=e.extrudePath.toJSON()),t}var _a=class n extends Jt{constructor(e=1,t=32,i=16,r=0,s=Math.PI*2,o=0,a=Math.PI){super(),this.type="SphereGeometry",this.parameters={radius:e,widthSegments:t,heightSegments:i,phiStart:r,phiLength:s,thetaStart:o,thetaLength:a},t=Math.max(3,Math.floor(t)),i=Math.max(2,Math.floor(i));let l=Math.min(o+a,Math.PI),c=0,u=[],h=new F,d=new F,f=[],g=[],x=[],m=[];for(let p=0;p<=i;p++){let C=[],S=p/i,y=0;p===0&&o===0?y=.5/t:p===i&&l===Math.PI&&(y=-.5/t);for(let T=0;T<=t;T++){let A=T/t;h.x=-e*Math.cos(r+A*s)*Math.sin(o+S*a),h.y=e*Math.cos(o+S*a),h.z=e*Math.sin(r+A*s)*Math.sin(o+S*a),g.push(h.x,h.y,h.z),d.copy(h).normalize(),x.push(d.x,d.y,d.z),m.push(A+y,1-S),C.push(c++)}u.push(C)}for(let p=0;p<i;p++)for(let C=0;C<t;C++){let S=u[p][C+1],y=u[p][C],T=u[p+1][C],A=u[p+1][C+1];(p!==0||o>0)&&f.push(S,y,A),(p!==i-1||l<Math.PI)&&f.push(y,T,A)}this.setIndex(f),this.setAttribute("position",new _t(g,3)),this.setAttribute("normal",new _t(x,3)),this.setAttribute("uv",new _t(m,2))}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}static fromJSON(e){return new n(e.radius,e.widthSegments,e.heightSegments,e.phiStart,e.phiLength,e.thetaStart,e.thetaLength)}};var va=class extends Jt{constructor(e=null){if(super(),this.type="WireframeGeometry",this.parameters={geometry:e},e!==null){let t=[],i=new Set,r=new F,s=new F;if(e.index!==null){let o=e.attributes.position,a=e.index,l=e.groups;l.length===0&&(l=[{start:0,count:a.count,materialIndex:0}]);for(let c=0,u=l.length;c<u;++c){let h=l[c],d=h.start,f=h.count;for(let g=d,x=d+f;g<x;g+=3)for(let m=0;m<3;m++){let p=a.getX(g+m),C=a.getX(g+(m+1)%3);r.fromBufferAttribute(o,p),s.fromBufferAttribute(o,C),Zf(r,s,i)===!0&&(t.push(r.x,r.y,r.z),t.push(s.x,s.y,s.z))}}}else{let o=e.attributes.position;for(let a=0,l=o.count/3;a<l;a++)for(let c=0;c<3;c++){let u=3*a+c,h=3*a+(c+1)%3;r.fromBufferAttribute(o,u),s.fromBufferAttribute(o,h),Zf(r,s,i)===!0&&(t.push(r.x,r.y,r.z),t.push(s.x,s.y,s.z))}}this.setAttribute("position",new _t(t,3))}}copy(e){return super.copy(e),this.parameters=Object.assign({},e.parameters),this}};function Zf(n,e,t){let i=`${n.x},${n.y},${n.z}-${e.x},${e.y},${e.z}`,r=`${e.x},${e.y},${e.z}-${n.x},${n.y},${n.z}`;return t.has(i)===!0||t.has(r)===!0?!1:(t.add(i),t.add(r),!0)}var or=class extends Ti{static get type(){return"MeshStandardMaterial"}constructor(e){super(),this.isMeshStandardMaterial=!0,this.defines={STANDARD:""},this.color=new Qe(16777215),this.roughness=1,this.metalness=0,this.map=null,this.lightMap=null,this.lightMapIntensity=1,this.aoMap=null,this.aoMapIntensity=1,this.emissive=new Qe(0),this.emissiveIntensity=1,this.emissiveMap=null,this.bumpMap=null,this.bumpScale=1,this.normalMap=null,this.normalMapType=fp,this.normalScale=new Se(1,1),this.displacementMap=null,this.displacementScale=1,this.displacementBias=0,this.roughnessMap=null,this.metalnessMap=null,this.alphaMap=null,this.envMap=null,this.envMapRotation=new Hn,this.envMapIntensity=1,this.wireframe=!1,this.wireframeLinewidth=1,this.wireframeLinecap="round",this.wireframeLinejoin="round",this.flatShading=!1,this.fog=!0,this.setValues(e)}copy(e){return super.copy(e),this.defines={STANDARD:""},this.color.copy(e.color),this.roughness=e.roughness,this.metalness=e.metalness,this.map=e.map,this.lightMap=e.lightMap,this.lightMapIntensity=e.lightMapIntensity,this.aoMap=e.aoMap,this.aoMapIntensity=e.aoMapIntensity,this.emissive.copy(e.emissive),this.emissiveMap=e.emissiveMap,this.emissiveIntensity=e.emissiveIntensity,this.bumpMap=e.bumpMap,this.bumpScale=e.bumpScale,this.normalMap=e.normalMap,this.normalMapType=e.normalMapType,this.normalScale.copy(e.normalScale),this.displacementMap=e.displacementMap,this.displacementScale=e.displacementScale,this.displacementBias=e.displacementBias,this.roughnessMap=e.roughnessMap,this.metalnessMap=e.metalnessMap,this.alphaMap=e.alphaMap,this.envMap=e.envMap,this.envMapRotation.copy(e.envMapRotation),this.envMapIntensity=e.envMapIntensity,this.wireframe=e.wireframe,this.wireframeLinewidth=e.wireframeLinewidth,this.wireframeLinecap=e.wireframeLinecap,this.wireframeLinejoin=e.wireframeLinejoin,this.flatShading=e.flatShading,this.fog=e.fog,this}};function Ho(n,e,t){return!n||!t&&n.constructor===e?n:typeof e.BYTES_PER_ELEMENT=="number"?new e(n):Array.prototype.slice.call(n)}function TM(n){return ArrayBuffer.isView(n)&&!(n instanceof DataView)}var Qr=class{constructor(e,t,i,r){this.parameterPositions=e,this._cachedIndex=0,this.resultBuffer=r!==void 0?r:new t.constructor(i),this.sampleValues=t,this.valueSize=i,this.settings=null,this.DefaultSettings_={}}evaluate(e){let t=this.parameterPositions,i=this._cachedIndex,r=t[i],s=t[i-1];n:{e:{let o;t:{i:if(!(e<r)){for(let a=i+2;;){if(r===void 0){if(e<s)break i;return i=t.length,this._cachedIndex=i,this.copySampleValue_(i-1)}if(i===a)break;if(s=r,r=t[++i],e<r)break e}o=t.length;break t}if(!(e>=s)){let a=t[1];e<a&&(i=2,s=a);for(let l=i-2;;){if(s===void 0)return this._cachedIndex=0,this.copySampleValue_(0);if(i===l)break;if(r=s,s=t[--i-1],e>=s)break e}o=i,i=0;break t}break n}for(;i<o;){let a=i+o>>>1;e<t[a]?o=a:i=a+1}if(r=t[i],s=t[i-1],s===void 0)return this._cachedIndex=0,this.copySampleValue_(0);if(r===void 0)return i=t.length,this._cachedIndex=i,this.copySampleValue_(i-1)}this._cachedIndex=i,this.intervalChanged_(i,s,r)}return this.interpolate_(i,s,e,r)}getSettings_(){return this.settings||this.DefaultSettings_}copySampleValue_(e){let t=this.resultBuffer,i=this.sampleValues,r=this.valueSize,s=e*r;for(let o=0;o!==r;++o)t[o]=i[s+o];return t}interpolate_(){throw new Error("call to abstract method")}intervalChanged_(){}},Wu=class extends Qr{constructor(e,t,i,r){super(e,t,i,r),this._weightPrev=-0,this._offsetPrev=-0,this._weightNext=-0,this._offsetNext=-0,this.DefaultSettings_={endingStart:Vd,endingEnd:Vd}}intervalChanged_(e,t,i){let r=this.parameterPositions,s=e-2,o=e+1,a=r[s],l=r[o];if(a===void 0)switch(this.getSettings_().endingStart){case Gd:s=e,a=2*t-i;break;case Wd:s=r.length-2,a=t+r[s]-r[s+1];break;default:s=e,a=i}if(l===void 0)switch(this.getSettings_().endingEnd){case Gd:o=e,l=2*i-t;break;case Wd:o=1,l=i+r[1]-r[0];break;default:o=e-1,l=t}let c=(i-t)*.5,u=this.valueSize;this._weightPrev=c/(t-a),this._weightNext=c/(l-i),this._offsetPrev=s*u,this._offsetNext=o*u}interpolate_(e,t,i,r){let s=this.resultBuffer,o=this.sampleValues,a=this.valueSize,l=e*a,c=l-a,u=this._offsetPrev,h=this._offsetNext,d=this._weightPrev,f=this._weightNext,g=(i-t)/(r-t),x=g*g,m=x*g,p=-d*m+2*d*x-d*g,C=(1+d)*m+(-1.5-2*d)*x+(-.5+d)*g+1,S=(-1-f)*m+(1.5+f)*x+.5*g,y=f*m-f*x;for(let T=0;T!==a;++T)s[T]=p*o[u+T]+C*o[c+T]+S*o[l+T]+y*o[h+T];return s}},Xu=class extends Qr{constructor(e,t,i,r){super(e,t,i,r)}interpolate_(e,t,i,r){let s=this.resultBuffer,o=this.sampleValues,a=this.valueSize,l=e*a,c=l-a,u=(i-t)/(r-t),h=1-u;for(let d=0;d!==a;++d)s[d]=o[c+d]*h+o[l+d]*u;return s}},$u=class extends Qr{constructor(e,t,i,r){super(e,t,i,r)}interpolate_(e){return this.copySampleValue_(e-1)}},Nn=class{constructor(e,t,i,r){if(e===void 0)throw new Error("THREE.KeyframeTrack: track name is undefined");if(t===void 0||t.length===0)throw new Error("THREE.KeyframeTrack: no keyframes in track named "+e);this.name=e,this.times=Ho(t,this.TimeBufferType),this.values=Ho(i,this.ValueBufferType),this.setInterpolation(r||this.DefaultInterpolation)}static toJSON(e){let t=e.constructor,i;if(t.toJSON!==this.toJSON)i=t.toJSON(e);else{i={name:e.name,times:Ho(e.times,Array),values:Ho(e.values,Array)};let r=e.getInterpolation();r!==e.DefaultInterpolation&&(i.interpolation=r)}return i.type=e.ValueTypeName,i}InterpolantFactoryMethodDiscrete(e){return new $u(this.times,this.values,this.getValueSize(),e)}InterpolantFactoryMethodLinear(e){return new Xu(this.times,this.values,this.getValueSize(),e)}InterpolantFactoryMethodSmooth(e){return new Wu(this.times,this.values,this.getValueSize(),e)}setInterpolation(e){let t;switch(e){case Yo:t=this.InterpolantFactoryMethodDiscrete;break;case pu:t=this.InterpolantFactoryMethodLinear;break;case Jl:t=this.InterpolantFactoryMethodSmooth;break}if(t===void 0){let i="unsupported interpolation for "+this.ValueTypeName+" keyframe track named "+this.name;if(this.createInterpolant===void 0)if(e!==this.DefaultInterpolation)this.setInterpolation(this.DefaultInterpolation);else throw new Error(i);return console.warn("THREE.KeyframeTrack:",i),this}return this.createInterpolant=t,this}getInterpolation(){switch(this.createInterpolant){case this.InterpolantFactoryMethodDiscrete:return Yo;case this.InterpolantFactoryMethodLinear:return pu;case this.InterpolantFactoryMethodSmooth:return Jl}}getValueSize(){return this.values.length/this.times.length}shift(e){if(e!==0){let t=this.times;for(let i=0,r=t.length;i!==r;++i)t[i]+=e}return this}scale(e){if(e!==1){let t=this.times;for(let i=0,r=t.length;i!==r;++i)t[i]*=e}return this}trim(e,t){let i=this.times,r=i.length,s=0,o=r-1;for(;s!==r&&i[s]<e;)++s;for(;o!==-1&&i[o]>t;)--o;if(++o,s!==0||o!==r){s>=o&&(o=Math.max(o,1),s=o-1);let a=this.getValueSize();this.times=i.slice(s,o),this.values=this.values.slice(s*a,o*a)}return this}validate(){let e=!0,t=this.getValueSize();t-Math.floor(t)!==0&&(console.error("THREE.KeyframeTrack: Invalid value size in track.",this),e=!1);let i=this.times,r=this.values,s=i.length;s===0&&(console.error("THREE.KeyframeTrack: Track is empty.",this),e=!1);let o=null;for(let a=0;a!==s;a++){let l=i[a];if(typeof l=="number"&&isNaN(l)){console.error("THREE.KeyframeTrack: Time is not a valid number.",this,a,l),e=!1;break}if(o!==null&&o>l){console.error("THREE.KeyframeTrack: Out of order keys.",this,a,l,o),e=!1;break}o=l}if(r!==void 0&&TM(r))for(let a=0,l=r.length;a!==l;++a){let c=r[a];if(isNaN(c)){console.error("THREE.KeyframeTrack: Value is not a valid number.",this,a,c),e=!1;break}}return e}optimize(){let e=this.times.slice(),t=this.values.slice(),i=this.getValueSize(),r=this.getInterpolation()===Jl,s=e.length-1,o=1;for(let a=1;a<s;++a){let l=!1,c=e[a],u=e[a+1];if(c!==u&&(a!==1||c!==e[0]))if(r)l=!0;else{let h=a*i,d=h-i,f=h+i;for(let g=0;g!==i;++g){let x=t[h+g];if(x!==t[d+g]||x!==t[f+g]){l=!0;break}}}if(l){if(a!==o){e[o]=e[a];let h=a*i,d=o*i;for(let f=0;f!==i;++f)t[d+f]=t[h+f]}++o}}if(s>0){e[o]=e[s];for(let a=s*i,l=o*i,c=0;c!==i;++c)t[l+c]=t[a+c];++o}return o!==e.length?(this.times=e.slice(0,o),this.values=t.slice(0,o*i)):(this.times=e,this.values=t),this}clone(){let e=this.times.slice(),t=this.values.slice(),i=this.constructor,r=new i(this.name,e,t);return r.createInterpolant=this.createInterpolant,r}};Nn.prototype.TimeBufferType=Float32Array;Nn.prototype.ValueBufferType=Float32Array;Nn.prototype.DefaultInterpolation=pu;var ar=class extends Nn{constructor(e,t,i){super(e,t,i)}};ar.prototype.ValueTypeName="bool";ar.prototype.ValueBufferType=Array;ar.prototype.DefaultInterpolation=Yo;ar.prototype.InterpolantFactoryMethodLinear=void 0;ar.prototype.InterpolantFactoryMethodSmooth=void 0;var qu=class extends Nn{};qu.prototype.ValueTypeName="color";var Yu=class extends Nn{};Yu.prototype.ValueTypeName="number";var Zu=class extends Qr{constructor(e,t,i,r){super(e,t,i,r)}interpolate_(e,t,i,r){let s=this.resultBuffer,o=this.sampleValues,a=this.valueSize,l=(i-t)/(r-t),c=e*a;for(let u=c+a;c!==u;c+=4)Dn.slerpFlat(s,0,o,c-a,o,c,l);return s}},ba=class extends Nn{InterpolantFactoryMethodLinear(e){return new Zu(this.times,this.values,this.getValueSize(),e)}};ba.prototype.ValueTypeName="quaternion";ba.prototype.InterpolantFactoryMethodSmooth=void 0;var lr=class extends Nn{constructor(e,t,i){super(e,t,i)}};lr.prototype.ValueTypeName="string";lr.prototype.ValueBufferType=Array;lr.prototype.DefaultInterpolation=Yo;lr.prototype.InterpolantFactoryMethodLinear=void 0;lr.prototype.InterpolantFactoryMethodSmooth=void 0;var Ku=class extends Nn{};Ku.prototype.ValueTypeName="vector";var Ju=class{constructor(e,t,i){let r=this,s=!1,o=0,a=0,l,c=[];this.onStart=void 0,this.onLoad=e,this.onProgress=t,this.onError=i,this.itemStart=function(u){a++,s===!1&&r.onStart!==void 0&&r.onStart(u,o,a),s=!0},this.itemEnd=function(u){o++,r.onProgress!==void 0&&r.onProgress(u,o,a),o===a&&(s=!1,r.onLoad!==void 0&&r.onLoad())},this.itemError=function(u){r.onError!==void 0&&r.onError(u)},this.resolveURL=function(u){return l?l(u):u},this.setURLModifier=function(u){return l=u,this},this.addHandler=function(u,h){return c.push(u,h),this},this.removeHandler=function(u){let h=c.indexOf(u);return h!==-1&&c.splice(h,2),this},this.getHandler=function(u){for(let h=0,d=c.length;h<d;h+=2){let f=c[h],g=c[h+1];if(f.global&&(f.lastIndex=0),f.test(u))return g}return null}}},RM=new Ju,ju=class{constructor(e){this.manager=e!==void 0?e:RM,this.crossOrigin="anonymous",this.withCredentials=!1,this.path="",this.resourcePath="",this.requestHeader={}}load(){}loadAsync(e,t){let i=this;return new Promise(function(r,s){i.load(e,r,t,s)})}parse(){}setCrossOrigin(e){return this.crossOrigin=e,this}setWithCredentials(e){return this.withCredentials=e,this}setPath(e){return this.path=e,this}setResourcePath(e){return this.resourcePath=e,this}setRequestHeader(e){return this.requestHeader=e,this}};ju.DEFAULT_MATERIAL_NAME="__DEFAULT";var Ma=class extends Gt{constructor(e,t=1){super(),this.isLight=!0,this.type="Light",this.color=new Qe(e),this.intensity=t}dispose(){}copy(e,t){return super.copy(e,t),this.color.copy(e.color),this.intensity=e.intensity,this}toJSON(e){let t=super.toJSON(e);return t.object.color=this.color.getHex(),t.object.intensity=this.intensity,this.groundColor!==void 0&&(t.object.groundColor=this.groundColor.getHex()),this.distance!==void 0&&(t.object.distance=this.distance),this.angle!==void 0&&(t.object.angle=this.angle),this.decay!==void 0&&(t.object.decay=this.decay),this.penumbra!==void 0&&(t.object.penumbra=this.penumbra),this.shadow!==void 0&&(t.object.shadow=this.shadow.toJSON()),this.target!==void 0&&(t.object.target=this.target.uuid),t}},Sa=class extends Ma{constructor(e,t,i){super(e,i),this.isHemisphereLight=!0,this.type="HemisphereLight",this.position.copy(Gt.DEFAULT_UP),this.updateMatrix(),this.groundColor=new Qe(t)}copy(e,t){return super.copy(e,t),this.groundColor.copy(e.groundColor),this}},Rc=new at,Kf=new F,Jf=new F,Qu=class{constructor(e){this.camera=e,this.intensity=1,this.bias=0,this.normalBias=0,this.radius=1,this.blurSamples=8,this.mapSize=new Se(512,512),this.map=null,this.mapPass=null,this.matrix=new at,this.autoUpdate=!0,this.needsUpdate=!1,this._frustum=new Os,this._frameExtents=new Se(1,1),this._viewportCount=1,this._viewports=[new yt(0,0,1,1)]}getViewportCount(){return this._viewportCount}getFrustum(){return this._frustum}updateMatrices(e){let t=this.camera,i=this.matrix;Kf.setFromMatrixPosition(e.matrixWorld),t.position.copy(Kf),Jf.setFromMatrixPosition(e.target.matrixWorld),t.lookAt(Jf),t.updateMatrixWorld(),Rc.multiplyMatrices(t.projectionMatrix,t.matrixWorldInverse),this._frustum.setFromProjectionMatrix(Rc),i.set(.5,0,0,.5,0,.5,0,.5,0,0,.5,.5,0,0,0,1),i.multiply(Rc)}getViewport(e){return this._viewports[e]}getFrameExtents(){return this._frameExtents}dispose(){this.map&&this.map.dispose(),this.mapPass&&this.mapPass.dispose()}copy(e){return this.camera=e.camera.clone(),this.intensity=e.intensity,this.bias=e.bias,this.radius=e.radius,this.mapSize.copy(e.mapSize),this}clone(){return new this.constructor().copy(this)}toJSON(){let e={};return this.intensity!==1&&(e.intensity=this.intensity),this.bias!==0&&(e.bias=this.bias),this.normalBias!==0&&(e.normalBias=this.normalBias),this.radius!==1&&(e.radius=this.radius),(this.mapSize.x!==512||this.mapSize.y!==512)&&(e.mapSize=this.mapSize.toArray()),e.camera=this.camera.toJSON(!1).object,delete e.camera.matrix,e}};var eh=class extends Qu{constructor(){super(new jr(-5,5,5,-5,.5,500)),this.isDirectionalLightShadow=!0}},wa=class extends Ma{constructor(e,t){super(e,t),this.isDirectionalLight=!0,this.type="DirectionalLight",this.position.copy(Gt.DEFAULT_UP),this.updateMatrix(),this.target=new Gt,this.shadow=new eh}dispose(){this.shadow.dispose()}copy(e){return super.copy(e),this.target=e.target.clone(),this.shadow=e.shadow.clone(),this}};var Ea=class extends Jt{constructor(){super(),this.isInstancedBufferGeometry=!0,this.type="InstancedBufferGeometry",this.instanceCount=1/0}copy(e){return super.copy(e),this.instanceCount=e.instanceCount,this}toJSON(){let e=super.toJSON();return e.instanceCount=this.instanceCount,e.isInstancedBufferGeometry=!0,e}};var ph="\\[\\]\\.:\\/",CM=new RegExp("["+ph+"]","g"),mh="[^"+ph+"]",PM="[^"+ph.replace("\\.","")+"]",IM=/((?:WC+[\/:])*)/.source.replace("WC",mh),LM=/(WCOD+)?/.source.replace("WCOD",PM),DM=/(?:\.(WC+)(?:\[(.+)\])?)?/.source.replace("WC",mh),NM=/\.(WC+)(?:\[(.+)\])?/.source.replace("WC",mh),UM=new RegExp("^"+IM+LM+DM+NM+"$"),FM=["material","materials","bones","map"],th=class{constructor(e,t,i){let r=i||bt.parseTrackName(t);this._targetGroup=e,this._bindings=e.subscribe_(t,r)}getValue(e,t){this.bind();let i=this._targetGroup.nCachedObjects_,r=this._bindings[i];r!==void 0&&r.getValue(e,t)}setValue(e,t){let i=this._bindings;for(let r=this._targetGroup.nCachedObjects_,s=i.length;r!==s;++r)i[r].setValue(e,t)}bind(){let e=this._bindings;for(let t=this._targetGroup.nCachedObjects_,i=e.length;t!==i;++t)e[t].bind()}unbind(){let e=this._bindings;for(let t=this._targetGroup.nCachedObjects_,i=e.length;t!==i;++t)e[t].unbind()}},bt=class n{constructor(e,t,i){this.path=t,this.parsedPath=i||n.parseTrackName(t),this.node=n.findNode(e,this.parsedPath.nodeName),this.rootNode=e,this.getValue=this._getValue_unbound,this.setValue=this._setValue_unbound}static create(e,t,i){return e&&e.isAnimationObjectGroup?new n.Composite(e,t,i):new n(e,t,i)}static sanitizeNodeName(e){return e.replace(/\s/g,"_").replace(CM,"")}static parseTrackName(e){let t=UM.exec(e);if(t===null)throw new Error("PropertyBinding: Cannot parse trackName: "+e);let i={nodeName:t[2],objectName:t[3],objectIndex:t[4],propertyName:t[5],propertyIndex:t[6]},r=i.nodeName&&i.nodeName.lastIndexOf(".");if(r!==void 0&&r!==-1){let s=i.nodeName.substring(r+1);FM.indexOf(s)!==-1&&(i.nodeName=i.nodeName.substring(0,r),i.objectName=s)}if(i.propertyName===null||i.propertyName.length===0)throw new Error("PropertyBinding: can not parse propertyName from trackName: "+e);return i}static findNode(e,t){if(t===void 0||t===""||t==="."||t===-1||t===e.name||t===e.uuid)return e;if(e.skeleton){let i=e.skeleton.getBoneByName(t);if(i!==void 0)return i}if(e.children){let i=function(s){for(let o=0;o<s.length;o++){let a=s[o];if(a.name===t||a.uuid===t)return a;let l=i(a.children);if(l)return l}return null},r=i(e.children);if(r)return r}return null}_getValue_unavailable(){}_setValue_unavailable(){}_getValue_direct(e,t){e[t]=this.targetObject[this.propertyName]}_getValue_array(e,t){let i=this.resolvedProperty;for(let r=0,s=i.length;r!==s;++r)e[t++]=i[r]}_getValue_arrayElement(e,t){e[t]=this.resolvedProperty[this.propertyIndex]}_getValue_toArray(e,t){this.resolvedProperty.toArray(e,t)}_setValue_direct(e,t){this.targetObject[this.propertyName]=e[t]}_setValue_direct_setNeedsUpdate(e,t){this.targetObject[this.propertyName]=e[t],this.targetObject.needsUpdate=!0}_setValue_direct_setMatrixWorldNeedsUpdate(e,t){this.targetObject[this.propertyName]=e[t],this.targetObject.matrixWorldNeedsUpdate=!0}_setValue_array(e,t){let i=this.resolvedProperty;for(let r=0,s=i.length;r!==s;++r)i[r]=e[t++]}_setValue_array_setNeedsUpdate(e,t){let i=this.resolvedProperty;for(let r=0,s=i.length;r!==s;++r)i[r]=e[t++];this.targetObject.needsUpdate=!0}_setValue_array_setMatrixWorldNeedsUpdate(e,t){let i=this.resolvedProperty;for(let r=0,s=i.length;r!==s;++r)i[r]=e[t++];this.targetObject.matrixWorldNeedsUpdate=!0}_setValue_arrayElement(e,t){this.resolvedProperty[this.propertyIndex]=e[t]}_setValue_arrayElement_setNeedsUpdate(e,t){this.resolvedProperty[this.propertyIndex]=e[t],this.targetObject.needsUpdate=!0}_setValue_arrayElement_setMatrixWorldNeedsUpdate(e,t){this.resolvedProperty[this.propertyIndex]=e[t],this.targetObject.matrixWorldNeedsUpdate=!0}_setValue_fromArray(e,t){this.resolvedProperty.fromArray(e,t)}_setValue_fromArray_setNeedsUpdate(e,t){this.resolvedProperty.fromArray(e,t),this.targetObject.needsUpdate=!0}_setValue_fromArray_setMatrixWorldNeedsUpdate(e,t){this.resolvedProperty.fromArray(e,t),this.targetObject.matrixWorldNeedsUpdate=!0}_getValue_unbound(e,t){this.bind(),this.getValue(e,t)}_setValue_unbound(e,t){this.bind(),this.setValue(e,t)}bind(){let e=this.node,t=this.parsedPath,i=t.objectName,r=t.propertyName,s=t.propertyIndex;if(e||(e=n.findNode(this.rootNode,t.nodeName),this.node=e),this.getValue=this._getValue_unavailable,this.setValue=this._setValue_unavailable,!e){console.warn("THREE.PropertyBinding: No target node found for track: "+this.path+".");return}if(i){let c=t.objectIndex;switch(i){case"materials":if(!e.material){console.error("THREE.PropertyBinding: Can not bind to material as node does not have a material.",this);return}if(!e.material.materials){console.error("THREE.PropertyBinding: Can not bind to material.materials as node.material does not have a materials array.",this);return}e=e.material.materials;break;case"bones":if(!e.skeleton){console.error("THREE.PropertyBinding: Can not bind to bones as node does not have a skeleton.",this);return}e=e.skeleton.bones;for(let u=0;u<e.length;u++)if(e[u].name===c){c=u;break}break;case"map":if("map"in e){e=e.map;break}if(!e.material){console.error("THREE.PropertyBinding: Can not bind to material as node does not have a material.",this);return}if(!e.material.map){console.error("THREE.PropertyBinding: Can not bind to material.map as node.material does not have a map.",this);return}e=e.material.map;break;default:if(e[i]===void 0){console.error("THREE.PropertyBinding: Can not bind to objectName of node undefined.",this);return}e=e[i]}if(c!==void 0){if(e[c]===void 0){console.error("THREE.PropertyBinding: Trying to bind to objectIndex of objectName, but is undefined.",this,e);return}e=e[c]}}let o=e[r];if(o===void 0){let c=t.nodeName;console.error("THREE.PropertyBinding: Trying to update property for track: "+c+"."+r+" but it wasn't found.",e);return}let a=this.Versioning.None;this.targetObject=e,e.needsUpdate!==void 0?a=this.Versioning.NeedsUpdate:e.matrixWorldNeedsUpdate!==void 0&&(a=this.Versioning.MatrixWorldNeedsUpdate);let l=this.BindingType.Direct;if(s!==void 0){if(r==="morphTargetInfluences"){if(!e.geometry){console.error("THREE.PropertyBinding: Can not bind to morphTargetInfluences because node does not have a geometry.",this);return}if(!e.geometry.morphAttributes){console.error("THREE.PropertyBinding: Can not bind to morphTargetInfluences because node does not have a geometry.morphAttributes.",this);return}e.morphTargetDictionary[s]!==void 0&&(s=e.morphTargetDictionary[s])}l=this.BindingType.ArrayElement,this.resolvedProperty=o,this.propertyIndex=s}else o.fromArray!==void 0&&o.toArray!==void 0?(l=this.BindingType.HasFromToArray,this.resolvedProperty=o):Array.isArray(o)?(l=this.BindingType.EntireArray,this.resolvedProperty=o):this.propertyName=r;this.getValue=this.GetterByBindingType[l],this.setValue=this.SetterByBindingTypeAndVersioning[l][a]}unbind(){this.node=null,this.getValue=this._getValue_unbound,this.setValue=this._setValue_unbound}};bt.Composite=th;bt.prototype.BindingType={Direct:0,EntireArray:1,ArrayElement:2,HasFromToArray:3};bt.prototype.Versioning={None:0,NeedsUpdate:1,MatrixWorldNeedsUpdate:2};bt.prototype.GetterByBindingType=[bt.prototype._getValue_direct,bt.prototype._getValue_array,bt.prototype._getValue_arrayElement,bt.prototype._getValue_toArray];bt.prototype.SetterByBindingTypeAndVersioning=[[bt.prototype._setValue_direct,bt.prototype._setValue_direct_setNeedsUpdate,bt.prototype._setValue_direct_setMatrixWorldNeedsUpdate],[bt.prototype._setValue_array,bt.prototype._setValue_array_setNeedsUpdate,bt.prototype._setValue_array_setMatrixWorldNeedsUpdate],[bt.prototype._setValue_arrayElement,bt.prototype._setValue_arrayElement_setNeedsUpdate,bt.prototype._setValue_arrayElement_setMatrixWorldNeedsUpdate],[bt.prototype._setValue_fromArray,bt.prototype._setValue_fromArray_setNeedsUpdate,bt.prototype._setValue_fromArray_setMatrixWorldNeedsUpdate]];var gw=new Float32Array(1);var cr=class extends Lu{constructor(e,t,i=1){super(e,t),this.isInstancedInterleavedBuffer=!0,this.meshPerAttribute=i}copy(e){return super.copy(e),this.meshPerAttribute=e.meshPerAttribute,this}clone(e){let t=super.clone(e);return t.meshPerAttribute=this.meshPerAttribute,t}toJSON(e){let t=super.toJSON(e);return t.isInstancedInterleavedBuffer=!0,t.meshPerAttribute=this.meshPerAttribute,t}};var jf=new at,Aa=class{constructor(e,t,i=0,r=1/0){this.ray=new Us(e,t),this.near=i,this.far=r,this.camera=null,this.layers=new Fs,this.params={Mesh:{},Line:{threshold:1},LOD:{},Points:{threshold:1},Sprite:{}}}set(e,t){this.ray.set(e,t)}setFromCamera(e,t){t.isPerspectiveCamera?(this.ray.origin.setFromMatrixPosition(t.matrixWorld),this.ray.direction.set(e.x,e.y,.5).unproject(t).sub(this.ray.origin).normalize(),this.camera=t):t.isOrthographicCamera?(this.ray.origin.set(e.x,e.y,(t.near+t.far)/(t.near-t.far)).unproject(t),this.ray.direction.set(0,0,-1).transformDirection(t.matrixWorld),this.camera=t):console.error("THREE.Raycaster: Unsupported camera type: "+t.type)}setFromXRController(e){return jf.identity().extractRotation(e.matrixWorld),this.ray.origin.setFromMatrixPosition(e.matrixWorld),this.ray.direction.set(0,0,-1).applyMatrix4(jf),this}intersectObject(e,t=!0,i=[]){return nh(e,this,i,t),i.sort(Qf),i}intersectObjects(e,t=!0,i=[]){for(let r=0,s=e.length;r<s;r++)nh(e[r],this,i,t);return i.sort(Qf),i}};function Qf(n,e){return n.distance-e.distance}function nh(n,e,t,i){let r=!0;if(n.layers.test(e.layers)&&n.raycast(e,t)===!1&&(r=!1),r===!0&&i===!0){let s=n.children;for(let o=0,a=s.length;o<a;o++)nh(s[o],e,t,!0)}}var ep=new F,Vo=new F,Ta=class{constructor(e=new F,t=new F){this.start=e,this.end=t}set(e,t){return this.start.copy(e),this.end.copy(t),this}copy(e){return this.start.copy(e.start),this.end.copy(e.end),this}getCenter(e){return e.addVectors(this.start,this.end).multiplyScalar(.5)}delta(e){return e.subVectors(this.end,this.start)}distanceSq(){return this.start.distanceToSquared(this.end)}distance(){return this.start.distanceTo(this.end)}at(e,t){return this.delta(t).multiplyScalar(e).add(this.start)}closestPointToPointParameter(e,t){ep.subVectors(e,this.start),Vo.subVectors(this.end,this.start);let i=Vo.dot(Vo),s=Vo.dot(ep)/i;return t&&(s=Nt(s,0,1)),s}closestPointToPoint(e,t,i){let r=this.closestPointToPointParameter(e,t);return this.delta(i).multiplyScalar(r).add(this.start)}applyMatrix4(e){return this.start.applyMatrix4(e),this.end.applyMatrix4(e),this}equals(e){return e.start.equals(this.start)&&e.end.equals(this.end)}clone(){return new this.constructor().copy(this)}};typeof __THREE_DEVTOOLS__<"u"&&__THREE_DEVTOOLS__.dispatchEvent(new CustomEvent("register",{detail:{revision:ih}}));typeof window<"u"&&(window.__THREE__?console.warn("WARNING: Multiple instances of Three.js being imported."):window.__THREE__=ih);be.line={worldUnits:{value:1},linewidth:{value:1},resolution:{value:new Se(1,1)},dashOffset:{value:0},dashScale:{value:1},dashSize:{value:1},gapSize:{value:1}};Kt.line={uniforms:Pa.merge([be.common,be.fog,be.line]),vertexShader:`
		#include <common>
		#include <color_pars_vertex>
		#include <fog_pars_vertex>
		#include <logdepthbuf_pars_vertex>
		#include <clipping_planes_pars_vertex>

		uniform float linewidth;
		uniform vec2 resolution;

		attribute vec3 instanceStart;
		attribute vec3 instanceEnd;

		attribute vec3 instanceColorStart;
		attribute vec3 instanceColorEnd;

		#ifdef WORLD_UNITS

			varying vec4 worldPos;
			varying vec3 worldStart;
			varying vec3 worldEnd;

			#ifdef USE_DASH

				varying vec2 vUv;

			#endif

		#else

			varying vec2 vUv;

		#endif

		#ifdef USE_DASH

			uniform float dashScale;
			attribute float instanceDistanceStart;
			attribute float instanceDistanceEnd;
			varying float vLineDistance;

		#endif

		void trimSegment( const in vec4 start, inout vec4 end ) {

			// trim end segment so it terminates between the camera plane and the near plane

			// conservative estimate of the near plane
			float a = projectionMatrix[ 2 ][ 2 ]; // 3nd entry in 3th column
			float b = projectionMatrix[ 3 ][ 2 ]; // 3nd entry in 4th column
			float nearEstimate = - 0.5 * b / a;

			float alpha = ( nearEstimate - start.z ) / ( end.z - start.z );

			end.xyz = mix( start.xyz, end.xyz, alpha );

		}

		void main() {

			#ifdef USE_COLOR

				vColor.xyz = ( position.y < 0.5 ) ? instanceColorStart : instanceColorEnd;

			#endif

			#ifdef USE_DASH

				vLineDistance = ( position.y < 0.5 ) ? dashScale * instanceDistanceStart : dashScale * instanceDistanceEnd;
				vUv = uv;

			#endif

			float aspect = resolution.x / resolution.y;

			// camera space
			vec4 start = modelViewMatrix * vec4( instanceStart, 1.0 );
			vec4 end = modelViewMatrix * vec4( instanceEnd, 1.0 );

			#ifdef WORLD_UNITS

				worldStart = start.xyz;
				worldEnd = end.xyz;

			#else

				vUv = uv;

			#endif

			// special case for perspective projection, and segments that terminate either in, or behind, the camera plane
			// clearly the gpu firmware has a way of addressing this issue when projecting into ndc space
			// but we need to perform ndc-space calculations in the shader, so we must address this issue directly
			// perhaps there is a more elegant solution -- WestLangley

			bool perspective = ( projectionMatrix[ 2 ][ 3 ] == - 1.0 ); // 4th entry in the 3rd column

			if ( perspective ) {

				if ( start.z < 0.0 && end.z >= 0.0 ) {

					trimSegment( start, end );

				} else if ( end.z < 0.0 && start.z >= 0.0 ) {

					trimSegment( end, start );

				}

			}

			// clip space
			vec4 clipStart = projectionMatrix * start;
			vec4 clipEnd = projectionMatrix * end;

			// ndc space
			vec3 ndcStart = clipStart.xyz / clipStart.w;
			vec3 ndcEnd = clipEnd.xyz / clipEnd.w;

			// direction
			vec2 dir = ndcEnd.xy - ndcStart.xy;

			// account for clip-space aspect ratio
			dir.x *= aspect;
			dir = normalize( dir );

			#ifdef WORLD_UNITS

				vec3 worldDir = normalize( end.xyz - start.xyz );
				vec3 tmpFwd = normalize( mix( start.xyz, end.xyz, 0.5 ) );
				vec3 worldUp = normalize( cross( worldDir, tmpFwd ) );
				vec3 worldFwd = cross( worldDir, worldUp );
				worldPos = position.y < 0.5 ? start: end;

				// height offset
				float hw = linewidth * 0.5;
				worldPos.xyz += position.x < 0.0 ? hw * worldUp : - hw * worldUp;

				// don't extend the line if we're rendering dashes because we
				// won't be rendering the endcaps
				#ifndef USE_DASH

					// cap extension
					worldPos.xyz += position.y < 0.5 ? - hw * worldDir : hw * worldDir;

					// add width to the box
					worldPos.xyz += worldFwd * hw;

					// endcaps
					if ( position.y > 1.0 || position.y < 0.0 ) {

						worldPos.xyz -= worldFwd * 2.0 * hw;

					}

				#endif

				// project the worldpos
				vec4 clip = projectionMatrix * worldPos;

				// shift the depth of the projected points so the line
				// segments overlap neatly
				vec3 clipPose = ( position.y < 0.5 ) ? ndcStart : ndcEnd;
				clip.z = clipPose.z * clip.w;

			#else

				vec2 offset = vec2( dir.y, - dir.x );
				// undo aspect ratio adjustment
				dir.x /= aspect;
				offset.x /= aspect;

				// sign flip
				if ( position.x < 0.0 ) offset *= - 1.0;

				// endcaps
				if ( position.y < 0.0 ) {

					offset += - dir;

				} else if ( position.y > 1.0 ) {

					offset += dir;

				}

				// adjust for linewidth
				offset *= linewidth;

				// adjust for clip-space to screen-space conversion // maybe resolution should be based on viewport ...
				offset /= resolution.y;

				// select end
				vec4 clip = ( position.y < 0.5 ) ? clipStart : clipEnd;

				// back to clip space
				offset *= clip.w;

				clip.xy += offset;

			#endif

			gl_Position = clip;

			vec4 mvPosition = ( position.y < 0.5 ) ? start : end; // this is an approximation

			#include <logdepthbuf_vertex>
			#include <clipping_planes_vertex>
			#include <fog_vertex>

		}
		`,fragmentShader:`
		uniform vec3 diffuse;
		uniform float opacity;
		uniform float linewidth;

		#ifdef USE_DASH

			uniform float dashOffset;
			uniform float dashSize;
			uniform float gapSize;

		#endif

		varying float vLineDistance;

		#ifdef WORLD_UNITS

			varying vec4 worldPos;
			varying vec3 worldStart;
			varying vec3 worldEnd;

			#ifdef USE_DASH

				varying vec2 vUv;

			#endif

		#else

			varying vec2 vUv;

		#endif

		#include <common>
		#include <color_pars_fragment>
		#include <fog_pars_fragment>
		#include <logdepthbuf_pars_fragment>
		#include <clipping_planes_pars_fragment>

		vec2 closestLineToLine(vec3 p1, vec3 p2, vec3 p3, vec3 p4) {

			float mua;
			float mub;

			vec3 p13 = p1 - p3;
			vec3 p43 = p4 - p3;

			vec3 p21 = p2 - p1;

			float d1343 = dot( p13, p43 );
			float d4321 = dot( p43, p21 );
			float d1321 = dot( p13, p21 );
			float d4343 = dot( p43, p43 );
			float d2121 = dot( p21, p21 );

			float denom = d2121 * d4343 - d4321 * d4321;

			float numer = d1343 * d4321 - d1321 * d4343;

			mua = numer / denom;
			mua = clamp( mua, 0.0, 1.0 );
			mub = ( d1343 + d4321 * ( mua ) ) / d4343;
			mub = clamp( mub, 0.0, 1.0 );

			return vec2( mua, mub );

		}

		void main() {

			#include <clipping_planes_fragment>

			#ifdef USE_DASH

				if ( vUv.y < - 1.0 || vUv.y > 1.0 ) discard; // discard endcaps

				if ( mod( vLineDistance + dashOffset, dashSize + gapSize ) > dashSize ) discard; // todo - FIX

			#endif

			float alpha = opacity;

			#ifdef WORLD_UNITS

				// Find the closest points on the view ray and the line segment
				vec3 rayEnd = normalize( worldPos.xyz ) * 1e5;
				vec3 lineDir = worldEnd - worldStart;
				vec2 params = closestLineToLine( worldStart, worldEnd, vec3( 0.0, 0.0, 0.0 ), rayEnd );

				vec3 p1 = worldStart + lineDir * params.x;
				vec3 p2 = rayEnd * params.y;
				vec3 delta = p1 - p2;
				float len = length( delta );
				float norm = len / linewidth;

				#ifndef USE_DASH

					#ifdef USE_ALPHA_TO_COVERAGE

						float dnorm = fwidth( norm );
						alpha = 1.0 - smoothstep( 0.5 - dnorm, 0.5 + dnorm, norm );

					#else

						if ( norm > 0.5 ) {

							discard;

						}

					#endif

				#endif

			#else

				#ifdef USE_ALPHA_TO_COVERAGE

					// artifacts appear on some hardware if a derivative is taken within a conditional
					float a = vUv.x;
					float b = ( vUv.y > 0.0 ) ? vUv.y - 1.0 : vUv.y + 1.0;
					float len2 = a * a + b * b;
					float dlen = fwidth( len2 );

					if ( abs( vUv.y ) > 1.0 ) {

						alpha = 1.0 - smoothstep( 1.0 - dlen, 1.0 + dlen, len2 );

					}

				#else

					if ( abs( vUv.y ) > 1.0 ) {

						float a = vUv.x;
						float b = ( vUv.y > 0.0 ) ? vUv.y - 1.0 : vUv.y + 1.0;
						float len2 = a * a + b * b;

						if ( len2 > 1.0 ) discard;

					}

				#endif

			#endif

			vec4 diffuseColor = vec4( diffuse, alpha );

			#include <logdepthbuf_fragment>
			#include <color_fragment>

			gl_FragColor = vec4( diffuseColor.rgb, alpha );

			#include <tonemapping_fragment>
			#include <colorspace_fragment>
			#include <fog_fragment>
			#include <premultiplied_alpha_fragment>

		}
		`};var Ci=class extends _n{static get type(){return"LineMaterial"}constructor(e){super({uniforms:Pa.clone(Kt.line.uniforms),vertexShader:Kt.line.vertexShader,fragmentShader:Kt.line.fragmentShader,clipping:!0}),this.isLineMaterial=!0,this.setValues(e)}get color(){return this.uniforms.diffuse.value}set color(e){this.uniforms.diffuse.value=e}get worldUnits(){return"WORLD_UNITS"in this.defines}set worldUnits(e){e===!0?this.defines.WORLD_UNITS="":delete this.defines.WORLD_UNITS}get linewidth(){return this.uniforms.linewidth.value}set linewidth(e){this.uniforms.linewidth&&(this.uniforms.linewidth.value=e)}get dashed(){return"USE_DASH"in this.defines}set dashed(e){e===!0!==this.dashed&&(this.needsUpdate=!0),e===!0?this.defines.USE_DASH="":delete this.defines.USE_DASH}get dashScale(){return this.uniforms.dashScale.value}set dashScale(e){this.uniforms.dashScale.value=e}get dashSize(){return this.uniforms.dashSize.value}set dashSize(e){this.uniforms.dashSize.value=e}get dashOffset(){return this.uniforms.dashOffset.value}set dashOffset(e){this.uniforms.dashOffset.value=e}get gapSize(){return this.uniforms.gapSize.value}set gapSize(e){this.uniforms.gapSize.value=e}get opacity(){return this.uniforms.opacity.value}set opacity(e){this.uniforms&&(this.uniforms.opacity.value=e)}get resolution(){return this.uniforms.resolution.value}set resolution(e){this.uniforms.resolution.value.copy(e)}get alphaToCoverage(){return"USE_ALPHA_TO_COVERAGE"in this.defines}set alphaToCoverage(e){this.defines&&(e===!0!==this.alphaToCoverage&&(this.needsUpdate=!0),e===!0?this.defines.USE_ALPHA_TO_COVERAGE="":delete this.defines.USE_ALPHA_TO_COVERAGE)}};var Tp=new an,Da=new F,li=class extends Ea{constructor(){super(),this.isLineSegmentsGeometry=!0,this.type="LineSegmentsGeometry";let e=[-1,2,0,1,2,0,-1,1,0,1,1,0,-1,0,0,1,0,0,-1,-1,0,1,-1,0],t=[-1,2,1,2,-1,1,1,1,-1,-1,1,-1,-1,-2,1,-2],i=[0,2,1,2,3,1,2,4,3,4,5,3,4,6,5,6,7,5];this.setIndex(i),this.setAttribute("position",new _t(e,3)),this.setAttribute("uv",new _t(t,2))}applyMatrix4(e){let t=this.attributes.instanceStart,i=this.attributes.instanceEnd;return t!==void 0&&(t.applyMatrix4(e),i.applyMatrix4(e),t.needsUpdate=!0),this.boundingBox!==null&&this.computeBoundingBox(),this.boundingSphere!==null&&this.computeBoundingSphere(),this}setPositions(e){let t;e instanceof Float32Array?t=e:Array.isArray(e)&&(t=new Float32Array(e));let i=new cr(t,6,1);return this.setAttribute("instanceStart",new Vn(i,3,0)),this.setAttribute("instanceEnd",new Vn(i,3,3)),this.instanceCount=this.attributes.instanceStart.count,this.computeBoundingBox(),this.computeBoundingSphere(),this}setColors(e){let t;e instanceof Float32Array?t=e:Array.isArray(e)&&(t=new Float32Array(e));let i=new cr(t,6,1);return this.setAttribute("instanceColorStart",new Vn(i,3,0)),this.setAttribute("instanceColorEnd",new Vn(i,3,3)),this}fromWireframeGeometry(e){return this.setPositions(e.attributes.position.array),this}fromEdgesGeometry(e){return this.setPositions(e.attributes.position.array),this}fromMesh(e){return this.fromWireframeGeometry(new va(e.geometry)),this}fromLineSegments(e){let t=e.geometry;return this.setPositions(t.attributes.position.array),this}computeBoundingBox(){this.boundingBox===null&&(this.boundingBox=new an);let e=this.attributes.instanceStart,t=this.attributes.instanceEnd;e!==void 0&&t!==void 0&&(this.boundingBox.setFromBufferAttribute(e),Tp.setFromBufferAttribute(t),this.boundingBox.union(Tp))}computeBoundingSphere(){this.boundingSphere===null&&(this.boundingSphere=new yn),this.boundingBox===null&&this.computeBoundingBox();let e=this.attributes.instanceStart,t=this.attributes.instanceEnd;if(e!==void 0&&t!==void 0){let i=this.boundingSphere.center;this.boundingBox.getCenter(i);let r=0;for(let s=0,o=e.count;s<o;s++)Da.fromBufferAttribute(e,s),r=Math.max(r,i.distanceToSquared(Da)),Da.fromBufferAttribute(t,s),r=Math.max(r,i.distanceToSquared(Da));this.boundingSphere.radius=Math.sqrt(r),isNaN(this.boundingSphere.radius)&&console.error("THREE.LineSegmentsGeometry.computeBoundingSphere(): Computed radius is NaN. The instanced position data is likely to have NaN values.",this)}}toJSON(){}applyMatrix(e){return console.warn("THREE.LineSegmentsGeometry: applyMatrix() has been renamed to applyMatrix4()."),this.applyMatrix4(e)}};var gh=new yt,Rp=new F,Cp=new F,kt=new yt,Bt=new yt,Gn=new yt,xh=new F,yh=new at,zt=new Ta,Pp=new F,Na=new an,Ua=new yn,Wn=new yt,Xn,ur;function Ip(n,e,t){return Wn.set(0,0,-e,1).applyMatrix4(n.projectionMatrix),Wn.multiplyScalar(1/Wn.w),Wn.x=ur/t.width,Wn.y=ur/t.height,Wn.applyMatrix4(n.projectionMatrixInverse),Wn.multiplyScalar(1/Wn.w),Math.abs(Math.max(Wn.x,Wn.y))}function OM(n,e){let t=n.matrixWorld,i=n.geometry,r=i.attributes.instanceStart,s=i.attributes.instanceEnd,o=Math.min(i.instanceCount,r.count);for(let a=0,l=o;a<l;a++){zt.start.fromBufferAttribute(r,a),zt.end.fromBufferAttribute(s,a),zt.applyMatrix4(t);let c=new F,u=new F;Xn.distanceSqToSegment(zt.start,zt.end,u,c),u.distanceTo(c)<ur*.5&&e.push({point:u,pointOnLine:c,distance:Xn.origin.distanceTo(u),object:n,face:null,faceIndex:a,uv:null,uv1:null})}}function kM(n,e,t){let i=e.projectionMatrix,s=n.material.resolution,o=n.matrixWorld,a=n.geometry,l=a.attributes.instanceStart,c=a.attributes.instanceEnd,u=Math.min(a.instanceCount,l.count),h=-e.near;Xn.at(1,Gn),Gn.w=1,Gn.applyMatrix4(e.matrixWorldInverse),Gn.applyMatrix4(i),Gn.multiplyScalar(1/Gn.w),Gn.x*=s.x/2,Gn.y*=s.y/2,Gn.z=0,xh.copy(Gn),yh.multiplyMatrices(e.matrixWorldInverse,o);for(let d=0,f=u;d<f;d++){if(kt.fromBufferAttribute(l,d),Bt.fromBufferAttribute(c,d),kt.w=1,Bt.w=1,kt.applyMatrix4(yh),Bt.applyMatrix4(yh),kt.z>h&&Bt.z>h)continue;if(kt.z>h){let S=kt.z-Bt.z,y=(kt.z-h)/S;kt.lerp(Bt,y)}else if(Bt.z>h){let S=Bt.z-kt.z,y=(Bt.z-h)/S;Bt.lerp(kt,y)}kt.applyMatrix4(i),Bt.applyMatrix4(i),kt.multiplyScalar(1/kt.w),Bt.multiplyScalar(1/Bt.w),kt.x*=s.x/2,kt.y*=s.y/2,Bt.x*=s.x/2,Bt.y*=s.y/2,zt.start.copy(kt),zt.start.z=0,zt.end.copy(Bt),zt.end.z=0;let x=zt.closestPointToPointParameter(xh,!0);zt.at(x,Pp);let m=mp.lerp(kt.z,Bt.z,x),p=m>=-1&&m<=1,C=xh.distanceTo(Pp)<ur*.5;if(p&&C){zt.start.fromBufferAttribute(l,d),zt.end.fromBufferAttribute(c,d),zt.start.applyMatrix4(o),zt.end.applyMatrix4(o);let S=new F,y=new F;Xn.distanceSqToSegment(zt.start,zt.end,y,S),t.push({point:y,pointOnLine:S,distance:Xn.origin.distanceTo(y),object:n,face:null,faceIndex:d,uv:null,uv1:null})}}}var ns=class extends Ot{constructor(e=new li,t=new Ci({color:Math.random()*16777215})){super(e,t),this.isLineSegments2=!0,this.type="LineSegments2"}computeLineDistances(){let e=this.geometry,t=e.attributes.instanceStart,i=e.attributes.instanceEnd,r=new Float32Array(2*t.count);for(let o=0,a=0,l=t.count;o<l;o++,a+=2)Rp.fromBufferAttribute(t,o),Cp.fromBufferAttribute(i,o),r[a]=a===0?0:r[a-1],r[a+1]=r[a]+Rp.distanceTo(Cp);let s=new cr(r,2,1);return e.setAttribute("instanceDistanceStart",new Vn(s,1,0)),e.setAttribute("instanceDistanceEnd",new Vn(s,1,1)),this}raycast(e,t){let i=this.material.worldUnits,r=e.camera;r===null&&!i&&console.error('LineSegments2: "Raycaster.camera" needs to be set in order to raycast against LineSegments2 while worldUnits is set to false.');let s=e.params.Line2!==void 0&&e.params.Line2.threshold||0;Xn=e.ray;let o=this.matrixWorld,a=this.geometry,l=this.material;ur=l.linewidth+s,a.boundingSphere===null&&a.computeBoundingSphere(),Ua.copy(a.boundingSphere).applyMatrix4(o);let c;if(i)c=ur*.5;else{let h=Math.max(r.near,Ua.distanceToPoint(Xn.origin));c=Ip(r,h,l.resolution)}if(Ua.radius+=c,Xn.intersectsSphere(Ua)===!1)return;a.boundingBox===null&&a.computeBoundingBox(),Na.copy(a.boundingBox).applyMatrix4(o);let u;if(i)u=ur*.5;else{let h=Math.max(r.near,Na.distanceToPoint(Xn.origin));u=Ip(r,h,l.resolution)}Na.expandByScalar(u),Xn.intersectsBox(Na)!==!1&&(i?OM(this,t):kM(this,r,t))}onBeforeRender(e){let t=this.material.uniforms;t&&t.resolution&&(e.getViewport(gh),this.material.uniforms.resolution.value.set(gh.z,gh.w))}};var BM={background:"#f7f7f5",ink:"#56606e",accent:"#d9480f",neighbour:"#1c7ed6",slab:"#e9ebef",rim:"#9aa3b0",linkRest:"#56606e",linkRestOpacity:"0.1",linkSelected:"#d9480f",conflict:"#c2255c",regionOpacity:"0.8",regionPlace:"#7f93a8",regionRoom:"#2f9e94",regionRack:"#a88c5c",regionGroup:"#8467c4"},Fp={focused:.72,context:.06},Op={focused:.92,context:.08},Lp=.2,Dp=.8,kp={focused:.9,context:.12},zM=240;function HM(n,e){let t=Math.min(1,Math.max(0,n)),i=r=>r.context+(r.focused-r.context)*t;return{slab:i(Fp),side:i(Op),lines:i(kp),blocks:e*(Lp+(1-Lp)*t)}}var VM={slab:1,blocks:2,lines:3},Fa=1e5,GM=Fa+1;function WM(n,e){return 10*(n+1)+VM[e]}function XM(n,e,t){return(t===null||e===t)&&n!=="faded"&&n!=="filtered"}function $M(n,e,t){let i=Math.max(0,t)/zM;return n<e?Math.min(e,n+i):Math.max(e,n-i)}var qM=.1,Np=.3,YM=3,Up=1.3;function ZM(n,e){let t=pl(n,e),i=new Hs;t.forEach(([s,o],a)=>a===0?i.moveTo(s,o):i.lineTo(s,o));let r=new ya(i,{depth:.7,bevelEnabled:!1});return r.rotateX(Math.PI/2),r.translate(0,.7/2,0),r}var KM=["selected","tied","rest","faded","filtered"];function JM(n){let e=_r[n];switch(e.solid){case"cylinder":return new zs(e.radius,e.radius,e.height,e.sides);case"box":return new Ri(e.width,e.height,e.depth);case"sphere":return new _a(e.radius,24,16);case"cone":return new xa(e.radius,e.height,e.sides)}}function Bp(n){let e;try{e=new oa({canvas:n,antialias:!0,powerPreference:"low-power"})}catch{throw new hs}e.setPixelRatio(globalThis.devicePixelRatio??1);let t=new aa,i=new jr(-1,1,1,-1,.1,100),r=new Sa(16777215,12172999,1.6),s=new wa(16777215,1.9);s.position.set(.4,1,.6),t.add(r,s);let o=new Map(di.map(D=>[D,JM(D)])),a=new Map(di.map(D=>[D,new or({roughness:.55,metalness:.05,flatShading:_r[D].solid!=="sphere"&&D!=="service"})])),l=new or({roughness:.55,metalness:.05,transparent:!0,opacity:qM,depthWrite:!1}),c=new Ri(1,1,1),u=new or({roughness:.55,metalness:.05,flatShading:!0}),h={ghost:new ir({transparent:!0,opacity:.35,depthWrite:!1}),conflict:new ir({transparent:!0,opacity:.85,depthWrite:!1})},d=D=>new or({transparent:!0,opacity:D,roughness:.9,depthWrite:!1}),f=()=>{let D=Ut(ze.rim),V={slab:d(Fp.focused),side:d(Op.focused),lines:new ks({transparent:!0,opacity:kp.focused}),blocks:d(g)};return V.slab.color.set(Ut(ze.slab)),V.side.color.set(D),V.lines.color.set(D),V.blocks.color.set(16777215),V},g=Dp,x=null,m=new Map,p=new Ci({linewidth:YM,worldUnits:!1,transparent:!0,opacity:1,depthTest:!1,depthWrite:!1}),C=new Ci({linewidth:Up,worldUnits:!1,transparent:!0,opacity:xs("")}),S=new Ci({linewidth:Up,worldUnits:!1,transparent:!0,opacity:xs("")*Np}),y=new ns(new li,p),T=new ns(new li,C),A=new ns(new li,S);for(let D of[y,T,A])D.renderOrder=GM,D.visible=!1,D.frustumCulled=!1,t.add(D);let E=null,I=null,w={centre:[0,0,0],radius:6},_=[],P=new Map,B=new Map,H=null,W=null,J=new Map,q=[],ne=new Map,$=new Map,fe=new Aa,we=new Se,Ce=[],Ue=null,ze=BM,j=new Map,ie={yaw:32,tilt:66,zoom:1,target:[0,0,0]},Me=1,se=1,Pe=ki(ie,w),ke=xl(w.radius,ie.zoom,Me,se),He=NaN,nt=()=>dl(w.radius,2**(Math.round(2*Math.log2(ie.zoom>0?ie.zoom:1))/2),Math.min(Me,se));function te(){Ue?.links.some(D=>D.logical===!0)&&nt()!==He&&G(),Pe=ki(ie,w),ke=xl(w.radius,ie.zoom,Me,se),i.position.set(...Pe.position),i.up.set(...Pe.up),i.lookAt(new F(...Pe.target)),i.left=ke.left,i.right=ke.right,i.top=ke.top,i.bottom=ke.bottom,i.near=ke.near,i.far=ke.far,i.updateProjectionMatrix()}function ce(){j=new Map(KM.map(V=>[V,new Qe(Qh(V,ze))])),e.setClearColor(new Qe(Ut(ze.background)),1);let D=Ut(ze.rim);g=Jh(ze.regionOpacity,Dp);for(let V of _)V.mats.slab.color.set(Ut(ze.slab)),V.mats.side.color.set(D),V.mats.lines.color.set(D);L(),re(),r.groundColor.set(D),h.ghost.color.set(D),h.conflict.color.set(Ut(ze.conflict)),p.color.set(Ut(ze.linkSelected)),C.color.set(Ut(ze.linkRest)),C.opacity=xs(ze.linkRestOpacity),S.color.set(Ut(ze.linkRest)),S.opacity=C.opacity*Np}function L(){for(let D of _){let V=HM(Number.isNaN(D.level)?D.target:D.level,g);D.mats.slab.opacity=V.slab,D.mats.side.opacity=V.side,D.mats.lines.opacity=V.lines,D.mats.blocks.opacity=V.blocks}}function Ne(D){if(!_.some(le=>le.level!==le.target))return x=null,!1;let Z=x===null?1e3/60:D-x;x=D;for(let le of _)le.level=$M(le.level,le.target,Z);return L(),_.some(le=>le.level!==le.target)}function re(){let D={place:new Qe(Ut(ze.regionPlace)),room:new Qe(Ut(ze.regionRoom)),rack:new Qe(Ut(ze.regionRack)),group:new Qe(Ut(ze.regionGroup))};for(let V of _){if(!V.blocks)continue;(m.get(V.id)??[]).forEach((le,oe)=>V.blocks.setColorAt(oe,D[le])),V.blocks.instanceColor&&(V.blocks.instanceColor.needsUpdate=!0)}}function Re(){for(let D of _){t.remove(D.slab,D.lines),D.slab.geometry.dispose(),D.lines.geometry.dispose(),D.blocks&&(t.remove(D.blocks),D.blocks.dispose());for(let V of Object.values(D.mats))V.dispose()}_=[];for(let D of[...P.values(),...B.values()])t.remove(D),D.dispose();P=new Map,B=new Map,J=new Map;for(let D of[H,W,...Ce])D!==null&&(t.remove(D),D.dispose());H=null,W=null,q=[],Ce=[]}function he(){if(I===null)return;let D=(V,Z)=>{for(let le of Z)le&&(V.forEach((oe,ge)=>{let Be=Ue===null?"rest":fl(Ue,oe.id);le.setColorAt(ge,j.get(Be))}),le.instanceColor&&(le.instanceColor.needsUpdate=!0))};for(let[V,Z]of I.shapes)D(Z,[P.get(V),B.get(V)]);D(I.blocks,[H,W])}function Ve(){if(I===null)return;let D=Ue?.focus??null,V=new at().makeScale(0,0,0),Z=(le,oe,ge,Be)=>{!ge||!Be||(le.forEach((Q,xe)=>{let Ie=Ue===null?"rest":fl(Ue,Q.id),ae=XM(Ie,ne.get(Q.id),D);ge.setMatrixAt(xe,ae?oe[xe]:V),Be.setMatrixAt(xe,ae?V:oe[xe])}),ge.instanceMatrix.needsUpdate=!0,Be.instanceMatrix.needsUpdate=!0,ge.boundingSphere=null,Be.boundingSphere=null)};for(let[le,oe]of I.shapes)Z(oe,J.get(le)??[],P.get(le),B.get(le));Z(I.blocks,q,H,W)}function Te(D,V){let Z=new rr(c,V,D.length),le=new at,oe=new Dn,ge=new F,Be=new F;return D.forEach((Q,xe)=>{le.compose(ge.set(...Q.position),oe,Be.set(...Q.size)),Z.setMatrixAt(xe,le)}),Z.instanceMatrix.needsUpdate=!0,Z.computeBoundingSphere(),t.add(Z),Z}function R(D,V){D.geometry.dispose(),D.geometry=new li,D.visible=V.length>0,D.visible&&D.geometry.setPositions(V)}function v(){he(),Ve();let D=Ue?.focus??null;for(let V of _)V.target=D===null||V.id===D?1:0,Number.isNaN(V.level)&&(V.level=V.target);if(L(),E===null||I===null||Ue===null){for(let V of[y,T,A])R(V,new Float32Array(0));return}G()}function G(){if(E===null||I===null||Ue===null)return;He=nt();let D=Zh(E,Ue,I,He);R(y,D.selected),R(T,D.rest),R(A,D.away)}return ce(),te(),{setScene(D){Re(),E=D,I=ro(D),ne=new Map(D.nodes.map(ae=>[ae.id,ae.floor]));let V=so(D.regions);m=new Map,$=new Map;let Z=new Map(D.regions.map(ae=>[`${ae.floor}\0${ae.key}`,ae.id])),le=[...D.regions.filter(ae=>ae.role==="unplaced"),...D.rackColumns],oe=new at,ge=new Map([...D.floors].sort((ae,_e)=>ae.y-_e.y).map((ae,_e)=>[ae.id,_e]));for(let ae of D.floors){let _e=ee=>WM(ge.get(ae.id),ee),We=f(),Xe=new Ot(ZM(ae.width,ae.depth),[We.slab,We.side]);Xe.position.y=ae.y,Xe.renderOrder=_e("slab");let Je=V.filter(ee=>ee.floor===ae.id),U=new Jt;U.setAttribute("position",new _t(Kh(ae,le,Je),3));let ye=new ha(U,We.lines);ye.renderOrder=_e("lines"),t.add(Xe,ye);let K=null;if(Je.length>0){K=new rr(c,We.blocks,Je.length);let ee=rn(ae.y);Je.forEach((pe,Ae)=>{oe.makeScale(pe.w,pe.h,pe.d),oe.setPosition(pe.x+pe.w/2,ee+pe.h/2,pe.z+pe.d/2),K.setMatrixAt(Ae,oe)}),K.instanceMatrix.needsUpdate=!0,m.set(ae.id,Je.map(pe=>pe.tint)),$.set(ae.id,Je.map(pe=>Z.get(`${ae.id}\0${pe.key}`)??"")),K.renderOrder=_e("blocks"),t.add(K)}_.push({id:ae.id,slab:Xe,lines:ye,blocks:K,mats:We,level:NaN,target:1})}re();let Be=new at,Q=new Dn,xe=new F,Ie=new F;for(let[ae,_e]of I.shapes){if(_e.length===0)continue;let We=new rr(o.get(ae),a.get(ae),_e.length),Xe=_e.map(U=>Be.compose(xe.set(...U.position),Q,Ie.set(U.scale,U.scale,U.scale)).clone());Xe.forEach((U,ye)=>We.setMatrixAt(ye,U)),We.instanceMatrix.needsUpdate=!0,We.computeBoundingSphere();let Je=new rr(o.get(ae),l,_e.length);Xe.forEach((U,ye)=>Je.setMatrixAt(ye,U)),Je.computeBoundingSphere(),Je.renderOrder=Fa,J.set(ae,Xe),P.set(ae,We),B.set(ae,Je),t.add(We,Je)}I.blocks.length>0&&(H=Te(I.blocks,u),W=Te(I.blocks,l),W.renderOrder=Fa,q=I.blocks.map(ae=>Be.compose(xe.set(...ae.position),Q,Ie.set(...ae.size)).clone()));for(let ae of["ghost","conflict"]){let _e=I.marks[ae];if(_e.length===0)continue;let We=Te(_e,h[ae]);We.renderOrder=Fa,Ce.push(We)}w=fs(D),te(),v()},paint(D){Ue=D,v()},setCamera(D){ie={...D},te()},setTheme(D){ze={...D},ce(),he()},resize(D,V){Me=Math.max(1,Math.round(D)),se=Math.max(1,Math.round(V)),e.setSize(Me,se,!1),p.resolution.set(Me,se),C.resolution.set(Me,se),S.resolution.set(Me,se),te()},project(D){return td(D,Pe,ke,Me,se)},solidHeight(D,V){return ul(D,V)},pick(D,V){if(I===null||Me<=0||se<=0)return null;let Z=Ue?.focus??null,le=Q=>Z===null||Q===Z;i.updateMatrixWorld(),fe.setFromCamera(we.set(D/Me*2-1,1-V/se*2),i);let oe=null,ge=(Q,xe)=>{if(Q)for(let Ie of fe.intersectObject(Q,!1)){let ae=Ie.instanceId===void 0?void 0:xe[Ie.instanceId]?.id;if(!(ae===void 0||!le(ne.get(ae)))){(!oe||Ie.distance<oe.d)&&(oe={id:ae,d:Ie.distance});break}}};for(let[Q,xe]of I.shapes)ge(P.get(Q),xe),ge(B.get(Q),xe);if(ge(H,I.blocks),ge(W,I.blocks),oe)return{id:oe.id,on:"node"};let Be=null;for(let Q of _){if(!Q.blocks||!le(Q.id))continue;let xe=$.get(Q.id)??[],Ie=fe.intersectObject(Q.blocks,!1)[0],ae=Ie?.instanceId===void 0?void 0:xe[Ie.instanceId];Ie&&ae&&(!Be||Ie.distance<Be.d)&&(Be={id:ae,d:Ie.distance})}return Be?{id:Be.id,on:"region"}:null},render(){let D=Ne(performance.now());return e.render(t,i),D},destroy(){Re();for(let D of[y,T,A])t.remove(D),D.geometry.dispose();for(let D of o.values())D.dispose();c.dispose(),u.dispose(),l.dispose();for(let D of Object.values(h))D.dispose();for(let D of a.values())D.dispose();p.dispose(),C.dispose(),S.dispose(),e.dispose();try{e.forceContextLoss()}catch{}E=null,I=null,Ue=null}}}function ka(n){return n.trim().toLowerCase().startsWith("es")?"Est\xE1s aqu\xED":"You are here"}var ci=1e-6,$s=(n,e=0)=>Number.isFinite(n)?n:e,hr=n=>Math.max(0,$s(n));function zp(n,e,t){let i=Math.max(n.x-e,0,e-(n.x+n.w)),r=Math.max(n.y-t,0,t-(n.y+n.h));return Math.hypot(i,r)}function jM(n,e,t){return[Math.min(n.x+n.w,Math.max(n.x,e)),Math.min(n.y+n.h,Math.max(n.y,t))]}function Oa(n,e,t,i){let r=Math.min(i,Math.max(0,Math.floor(n/t))),s=Math.min(i,Math.max(0,Math.ceil((n+e)/t)));return[r,s]}function QM(n,e,t,i){let r=Math.max(1,Math.ceil(e/i)),s=Math.max(1,Math.ceil(t/i)),o=new Uint8Array(r*s);for(let c of n){let[u,h,d,f]=[$s(c.x,NaN),$s(c.y,NaN),hr(c.w),hr(c.h)];if(!Number.isFinite(u)||!Number.isFinite(h)||d<=0||f<=0)continue;let[g,x]=Oa(u,d,i,r),[m,p]=Oa(h,f,i,s);for(let C=m;C<p;C++)o.fill(1,C*r+g,C*r+x)}let a=r+1,l=new Int32Array(a*(s+1));for(let c=0;c<s;c++){let u=0;for(let h=0;h<r;h++)u+=o[c*r+h],l[(c+1)*a+h+1]=l[c*a+h+1]+u}return{cell:i,cols:r,rows:s,sat:l}}function eS(n,e){let[t,i]=Oa(e.x,e.w,n.cell,n.cols),[r,s]=Oa(e.y,e.h,n.cell,n.rows);if(i<=t||s<=r)return 0;let o=n.cols+1;return n.sat[s*o+i]-n.sat[r*o+i]-n.sat[s*o+t]+n.sat[r*o+t]}function Hp(n,e,t,i,r=6){let s=hr(i.w),o=hr(i.h),a=hr(e.w),l=hr(e.h),c=$s(n.x),u=$s(n.y),h=hr(n.r),d=Number.isFinite(r)?Math.max(0,r):6,f=Math.max(4,Math.ceil(Math.max(s,o)/512)),g=QM(t,s,o,f),x=E=>E.x>=4-ci&&E.y>=4-ci&&E.x+E.w<=s-4+ci&&E.y+E.h<=o-4+ci,m=E=>eS(g,{x:E.x-2,y:E.y-2,w:E.w+2*2,h:E.h+2*2}),p=h+d,C=E=>E>=p-ci,S=(E,I)=>{let w=zp(E,c,u);if(w<=h+2*d+ci||w<=ci)return{box:E,leader:null,where:I};let[_,P]=jM(E,c,u),B=(_-c)/w,H=(P-u)/w;return{box:E,leader:[c+B*h,u+H*h,_,P],where:I}},y=[["right",{x:c+p,y:u-l/2,w:a,h:l}],["left",{x:c-p-a,y:u-l/2,w:a,h:l}],["above",{x:c-a/2,y:u-p-l,w:a,h:l}],["below",{x:c-a/2,y:u+p,w:a,h:l}]];for(let[E,I]of y)if(x(I)&&m(I)===0)return S(I,E);let T={free:null,freeD:1/0,least:null,key:[1/0,1/0,1/0]},A=E=>{let I=zp(E,c,u),w=C(I),_=m(E);if(_===0&&w){I<T.freeD&&([T.free,T.freeD]=[E,I]);return}let P=[w?0:1,_,I],B=P.findIndex((H,W)=>H!==T.key[W]);B>=0&&P[B]<T.key[B]&&([T.least,T.key]=[E,P])};for(let[,E]of y)x(E)&&A(E);for(let E=4;E+l<=o-4+ci;E+=f)for(let I=4;I+a<=s-4+ci;I+=f)A({x:I,y:E,w:a,h:l});return T.free?S(T.free,"nearest"):S(T.least??{x:4,y:4,w:a,h:l},"least")}var Vp="http://www.w3.org/2000/svg",Gp=40,nS=7.5,iS=16,Wp=6;function rS(n){let e=[...n.trim()];return e.length>Gp?`${e.slice(0,Gp-1).join("")}\u2026`:e.join("")}var Ba=n=>`${Math.round(n*10)/10}px`;function dr(n,e){n.setAttribute("class",e),n.setAttribute("data-floors-here",""),n.setAttribute("aria-hidden","true")}function Xp(n,e){n.style.setProperty("position","absolute"),n.style.setProperty("left",Ba(e.x)),n.style.setProperty("top",Ba(e.y)),n.style.setProperty("width",Ba(e.w)),n.style.setProperty("height",Ba(e.h))}function $p(n,e){let t=n.ownerDocument,i=ka(e),r=t.createElement("div");dr(r,"mae-floors-here"),r.style.setProperty("position","absolute"),r.style.setProperty("inset","0"),r.style.setProperty("pointer-events","none"),r.hidden=!0;let s=t.createElementNS(Vp,"svg");dr(s,"mae-floors-here-leaders"),s.style.setProperty("position","absolute"),s.style.setProperty("left","0"),s.style.setProperty("top","0"),s.style.setProperty("overflow","visible"),r.append(s),n.append(r);let o=[],a=!1,l=()=>{let u=t.createElement("div");dr(u,"mae-floors-here-ring"),u.style.setProperty("border-radius","50%"),u.style.setProperty("box-sizing","border-box");let h=t.createElement("div");dr(h,"mae-floors-here-label"),h.style.setProperty("box-sizing","border-box"),h.style.setProperty("white-space","nowrap");let d=t.createElement("span");dr(d,"mae-floors-here-text"),d.textContent=i;let f=t.createElement("span");dr(f,"mae-floors-here-title"),f.style.setProperty("display","block"),h.append(d,f);let g=t.createElementNS(Vp,"line");dr(g,"mae-floors-here-leader"),r.append(u,h),s.append(g);let x={ring:u,label:h,title:f,leader:g};return o.push(x),x},c=(u,h)=>{let d=u.label.getBoundingClientRect();if(d.width>0&&d.height>0)return{w:Math.ceil(d.width),h:Math.ceil(d.height)};let f=Math.max([...i].length,[...h].length);return{w:Math.ceil(f*nS+2*Wp),h:Math.ceil(2*iS+2*Wp)}};return{update(u,h,d){if(a)return;for(;o.length>u.length;){let g=o.pop();g.ring.remove(),g.label.remove(),g.leader.remove()}for(;o.length<u.length;)l();s.setAttribute("width",String(Math.max(0,d.w))),s.setAttribute("height",String(Math.max(0,d.h)));let f=[...h];for(let g of u)f.push({x:g.x-g.r,y:g.y-g.r,w:2*g.r,h:2*g.r});u.forEach((g,x)=>{let m=o[x],p=rS(g.title);m.title.textContent=p;let C={x:g.x-g.r,y:g.y-g.r,w:2*g.r,h:2*g.r};Xp(m.ring,C),m.label.style.removeProperty("width"),m.label.style.removeProperty("height");let S=f.filter((T,A)=>A!==h.length+x),y=Hp(g,c(m,p),S,d,6);if(Xp(m.label,y.box),m.label.setAttribute("data-where",y.where),f.push(y.box),y.leader){let[T,A,E,I]=y.leader;m.leader.setAttribute("x1",String(T)),m.leader.setAttribute("y1",String(A)),m.leader.setAttribute("x2",String(E)),m.leader.setAttribute("y2",String(I)),m.leader.removeAttribute("visibility")}else m.leader.setAttribute("visibility","hidden")}),r.hidden=u.length===0},hide(){a||(r.hidden=!0)},destroy(){a=!0,o.length=0,r.remove()}}}var qp="mae-floors-here";function Yp(){try{return globalThis.localStorage??null}catch{return null}}function Zp(n,e=Yp()){let t=null;try{t=e?e.getItem(qp):null}catch{return n}return t==="1"?!0:t==="0"?!1:n}function Kp(n,e=Yp()){if(typeof n!="boolean")return!1;try{return e?(e.setItem(qp,n?"1":"0"),!0):!1}catch{return!1}}function Jp(n,e,t,i){let r=n.ownerDocument,s=new AbortController,o=r.createElement("button");o.type="button",o.className="mae-floors-here-toggle",o.setAttribute("role","switch"),o.setAttribute("data-floors-here-toggle",""),o.textContent=ka(e);let a=t===!0,l=c=>{a=c,o.setAttribute("aria-checked",String(c))};return l(a),o.addEventListener("click",()=>{l(!a),i(a)},{signal:s.signal}),n.append(o),{set(c){l(c===!0)},destroy(){s.abort(),o.remove()}}}var sS="balloon";var jp=["index"];function oS(n){return n.toLowerCase().normalize("NFKD").replace(/[̀-ͯ]/g,"").replace(/[^a-z0-9]+/g,"-").replace(/^-+|-+$/g,"").slice(0,48).replace(/-+$/,"")}function Qp(n,e,t){let i=oS(n)||e,r=i;for(let s=2;t.has(r);s++)r=`${i}-${s}`;return t.add(r),r}function aS(n){let e=new Map;for(let t of n.floors)e.set(t.id,t.label);for(let t of n.regions)e.set(t.id,t.label);for(let t of n.tied)for(let i of t.nodes)e.set(i.id,i.label);for(let t of n.aspects)e.set(t.id,t.label);for(let t of n.nodes)e.set(t.id,t.label);return e}var _h=(n,e)=>n<e?-1:n>e?1:0;function lS(n,e){let t=aS(n),i=n.nodes.filter(u=>u.floor===e),r=new Map;for(let u of i){let h=n.anchors[u.id]?.[0],d=h!==void 0?`a:${h}`:`k:${u.kind}`,f=h!==void 0?t.get(h)??h:u.kind,g=r.get(d);g||r.set(d,g={label:f,fallback:h!==void 0?"g":"k",members:[]}),g.members.push(u.id)}let s=new Map,o=new Map,a=new Set(jp);for(let u of[...r.keys()].sort(_h)){let h=r.get(u),d=Qp(h.label,h.fallback,a),f=new Set(jp);for(let g of h.members.sort(_h)){let x=`${d}/${Qp(t.get(g)??g,"n",f)}`;s.set(g,x),o.set(x,g)}}let l=new Map;for(let u of n.links){let h=s.get(u.from),d=s.get(u.to);if(h===void 0||d===void 0||h===d)continue;let f=l.get(h);f||l.set(h,f=new Set),f.add(d)}let c={};for(let u of i){let h=s.get(u.id);c[h]={slug:h,title:u.label,links:[...l.get(h)??[]].sort(_h)}}return{data:c,slugOf:s,idOf:o}}function vh(n){let e=o=>{let a=n[o]?.trim();return a||void 0},t=e("--floors-background"),i=e("--floors-ink"),r=e("--floors-accent"),s={"--bodyFont":e("--floors-font")??"inherit"};return t&&(s["--light"]=t),i&&(s["--darkgray"]=i,s["--dark"]=i,s["--lightgray"]=t?`color-mix(in srgb, ${i} 15%, ${t})`:i,s["--gray"]=t?`color-mix(in srgb, ${i} 55%, ${t})`:i),r&&(s["--highlight"]=t?`color-mix(in srgb, ${r} 18%, ${t})`:r),s}function em(n,e,t,i){let r=lS(e,t),s=i.theme?vh(i.theme):{};for(let[d,f]of Object.entries(s))n.style.setProperty(d,f);let o=!1,a="",l=null,c=d=>{let f=d===null?void 0:r.slugOf.get(d);return f===void 0?{slug:"",pin:!1}:{slug:f,pin:!0}},u=()=>{l=i.graph(n,{data:r.data,current:a,navigate:d=>{let f=r.idOf.get(d);f!==void 0&&i.onSelect(f)},options:{layout:sS,hereMarker:o?"pin":"none",markVisited:!1},...i.locale===void 0?{}:{locale:i.locale}})},h=()=>{l?.destroy(),l=null};return{slug:a,pin:o}=c(i.selected),u(),{select(d){if(!l)return;let f=c(d);f.pin!==o?(h(),a=f.slug,o=f.pin,u()):f.slug!==a&&(a=f.slug,l.update(a))},destroy(){h();for(let d of Object.keys(s))n.style.removeProperty(d)}}}var tm={en:{canvas:"Floors, in 3D",hint:"Drag to orbit, right-drag or Shift-drag to pan, wheel to zoom. With focus here: arrows orbit, Shift+arrows pan, + and \u2212 zoom, Home resets, Page Up and Page Down change floor. On an element, Shift+Enter does what double-click does.",reset:"Reset view",elements:"Map elements",conflict:"position conflict",showDevices:"double-click or Shift+Enter to show its devices",showMembers:"double-click or Shift+Enter to show what it holds",showFaceplate:"double-click or Shift+Enter to open its faceplate",closeFaceplate:"Close the faceplate"},es:{canvas:"Plantas, en 3D",hint:"Arrastra para girar, bot\xF3n derecho o May\xFAs+arrastrar para desplazar, rueda para acercar. Con el foco aqu\xED: las flechas giran, May\xFAs+flechas desplazan, + y \u2212 acercan, Inicio restablece, Re P\xE1g y Av P\xE1g cambian de planta. Sobre un elemento, May\xFAs+Intro hace lo que el doble clic.",reset:"Restablecer vista",elements:"Elementos del mapa",conflict:"conflicto de posici\xF3n",showDevices:"doble clic o May\xFAs+Intro para ver sus equipos",showMembers:"doble clic o May\xFAs+Intro para ver lo que contiene",showFaceplate:"doble clic o May\xFAs+Intro para abrir su panel frontal",closeFaceplate:"Cerrar el panel frontal"}};function rm([n,e]){return n===e?`U${n}`:`U${e}\u2013${n}`}function sm(n,e={}){let t=n.trim().toLowerCase().startsWith("es")?tm.es:tm.en,i={...t};for(let r of Object.keys(t)){let s=e[r];typeof s=="string"&&s.trim()!==""&&(i[r]=s)}return i}var om={background:["--floors-background","#f7f7f5"],ink:["--floors-ink","#56606e"],accent:["--floors-accent","#d9480f"],neighbour:["--floors-neighbour","#1c7ed6"],slab:["--floors-slab","#e9ebef"],rim:["--floors-rim","#9aa3b0"],linkRest:["--floors-link-rest","#56606e"],linkRestOpacity:["--floors-link-rest-opacity","0.1"],linkSelected:["--floors-link-selected","#d9480f"],conflict:["--floors-conflict","#c2255c"],regionOpacity:["--floors-region-opacity","0.8"],regionPlace:["--floors-region-place","#7f93a8"],regionRoom:["--floors-region-room","#2f9e94"],regionRack:["--floors-region-rack","#a88c5c"],regionGroup:["--floors-region-group","#8467c4"]},uS=Vi,$n=16,za={node:"400 12px system-ui, sans-serif",region:"600 12px system-ui, sans-serif",kind:"italic 400 12px system-ui, sans-serif",layer:"600 12px system-ui, sans-serif"},rs=8,hS=1,nm={region:n=>n+2*rs,layer:n=>n+2*(rs+hS)};var bh=96,fr=22,dS=1.25,Ha=4,Mh=10,fS=4,ui={layer:7,selected:6,tiedChip:5,collapsed:4,region:3,tied:2,rest:1,count:0},pS=16;function Et(n,e,t){let i=document.createElement(n);return i.className=e,t!==void 0&&(i.textContent=t),i}var is=n=>n.quantity?`${n.label} \xD7${n.quantity}`:n.label;function mS(n){let e=[],t=i=>{e.push(i),i.children.forEach(t)};return[...n.regions,...n.unplaced].forEach(t),e}function am(n,e=ho(n)){let t=new Set(n.nodes.filter(u=>u.external===!0).map(u=>u.id)),i=new Map(e.map(u=>[u.floor,Fd(u,h=>t.has(h))])),r=Ml([...i.values()].map(u=>u.estate)),s=new Map([...i.values()].flatMap(u=>u.away?[[u.away.floor,ao(u.away)]]:[])),o=[...n.floors].sort((u,h)=>u.order-h.order),a=new Map(o.map((u,h)=>[u.id,(h-(o.length-1)/2)*5.6])),l=new Map(n.nodes.map(u=>[u.id,u])),c={floors:[],nodes:[],regions:[],regionEnds:new Map,rackColumns:[],rackRows:[]};for(let u of o){let h=a.get(u.id),d=r.get(u.id),f=d?.width??2*Yn,g=d?.depth??2*Yn,x=s.get(u.id),m=x&&{x:f/2+gS,z:-x.depth/2,w:x.width,d:x.depth};c.floors.push({id:u.id,label:u.label,y:h,width:f,depth:g,...m?{away:m}:{}});let p=i.get(u.id);d&&p&&im(c,u.id,h,d,p.estate,-f/2,-g/2,l,!1),x&&m&&p?.away&&im(c,u.id,h,x,p.away,m.x,m.z,l,!0)}return c}var gS=3*Yn;function im(n,e,t,i,r,s,o,a,l){let c={id:e};{let u=rn(t);for(let d of mS(r)){let f=i.regions.get(d.key);if(!f)continue;let g={key:d.key,floor:c.id,role:d.role,id:d.id,label:d.label,...a.get(d.id)?.kind!==void 0?{kind:a.get(d.id).kind}:{},x:f.x+s,z:f.z+o,w:f.w,d:f.d,...l?{external:!0}:{}};n.regions.push(g),d.role==="region"&&!n.regionEnds.has(d.id)&&n.regionEnds.set(d.id,{floor:c.id,base:[g.x+g.w/2,u,g.z+g.d/2]})}let h=d=>({floor:c.id,x:d.x+s,z:d.z+o,w:d.w,d:d.d});for(let[d,f]of i.leaves){let g=a.get(d);if(!g)continue;let x=i.blocks.get(d);n.nodes.push({id:d,floor:c.id,shape:xr(g.kind),base:[f.x+s,u,f.z+o],scale:g.kind==="team"?1.3:g.quantity?1.15:1,...x?{blocks:x.map(h)}:{}})}for(let d of i.columns.values())n.rackColumns.push(h(d));for(let d of i.rackRows)n.rackRows.push({...h(d.rect),kind:d.kind,u:d.u,ids:d.ids})}}function xS(n,e,t){return n||e==="selected"?{priority:ui.selected,force:!0}:t&&e==="tied"?{priority:ui.tiedChip,force:!1}:{priority:t?ui.collapsed:ui.region,force:!1}}var yS={rack:5/6,machine:4/6,service:3/6,site:2/6,component:1/6,person:0};function _S(n,e){return n==="selected"?{priority:ui.selected,force:!0}:{priority:(n==="tied"?ui.tied:ui.rest)+yS[e],force:!1}}function Ga(n,e,t){if(!(t>1))return n===e?null:n}function Va(n){let e=n.startsWith("600")?7.4:6.8,t=null;try{t=document.createElement("canvas").getContext("2d")}catch{t=null}t&&(t.font=n);let i=new Map;return r=>{let s=i.get(r);if(s===void 0){let o=t?.measureText(r).width;s=typeof o=="number"&&Number.isFinite(o)&&o>0?o:r.length*e,i.set(r,s)}return s}}var vS=0;function bS(n,e,t={}){let i=Zl(el(e),t.merge===void 0?Yl:t.merge),r=t.controls!=="host",s=t.locale??document.documentElement.lang??"en",o=sm(s,t.strings),a=`mae-floors3d-${++vS}`,l=Et("div","mae-floors3d"),c=Et("div","mae-floors3d-stage"),u=Et("canvas","mae-floors3d-canvas");u.tabIndex=0,u.setAttribute("role","application"),u.setAttribute("aria-label",o.canvas);let h=Et("span","mae-floors3d-hint",o.hint);h.id=`${a}-hint`,h.hidden=!0,u.setAttribute("aria-describedby",h.id);let d=(t.renderer??Bp)(u),f=Et("div","mae-floors3d-overlay");f.setAttribute("role","group"),f.setAttribute("aria-label",o.elements),f.addEventListener("keydown",b=>{if(b.key!=="Enter"||!b.shiftKey||b.altKey||b.ctrlKey||b.metaKey)return;let N=b.target;!(N instanceof HTMLButtonElement)||!f.contains(N)||(b.preventDefault(),b.stopPropagation(),N.dataset.role==="unplaced"?N.click():N.dispatchEvent(new MouseEvent("dblclick",{bubbles:!0})))});let g=document.createElementNS("http://www.w3.org/2000/svg","svg");g.setAttribute("class","mae-floors3d-ties"),g.setAttribute("aria-hidden","true"),c.append(u,h,g,f);let x=Et("div","mae-floors3d-controls"),m=Et("div","mae-floors3d-focus");m.hidden=!0;let p=Et("div","mae-floors3d-faceplate");p.hidden=!0,p.setAttribute("role","region");let C=Et("div","mae-floors3d-faceplate-head"),S=Et("h2","mae-floors3d-faceplate-title");S.id=`${a}-faceplate`,p.setAttribute("aria-labelledby",S.id);let y=Et("button","mae-floors3d-faceplate-close","\xD7");y.type="button",y.setAttribute("aria-label",o.closeFaceplate),y.title=o.closeFaceplate,C.append(S,y);let T=Et("div","mae-floors3d-faceplate-body");p.append(C,T),l.append(c,p,m),r&&l.append(x),n.append(l);let A=ho(i),E=am(i,A),I=new Map(so(E.regions).map(b=>[`${b.floor}\0${b.key}`,b.h])),w=fs(E),_=null,P=t.focus!==void 0&&i.floors.some(b=>b.id===t.focus)?t.focus:null,B=Mr(t.camera,w),H=new Set,W=new Set,J=t.here??[],q=t.showHere??(r?Zp(!0):!0),ne=ql(i,A,null,P,t.filters),$=new Map(i.nodes.map(b=>[b.id,b])),fe=new Map(E.nodes.map(b=>[b.id,b])),we=new Set(i.nodes.filter(b=>{let N=us(i,b.id);return N.grids.length>0||N.logical.length>0}).map(b=>b.id)),Ce=new Map;for(let b of E.nodes)Ce.set(b.id,[{floor:b.floor}]);for(let b of E.regions)Ce.set(b.id,[...Ce.get(b.id)??[],{floor:b.floor,key:b.key,role:b.role}]);let Ue=new Map(E.floors.map(b=>[b.id,b])),ze={node:Va(za.node),region:Va(za.region),kind:Va(za.kind),layer:Va(za.layer)},j=()=>{let b=P===null?void 0:Ue.get(P);return b?{...w,hull:gl(b)}:w},ie=()=>({width:c.clientWidth,height:c.clientHeight,bounds:j(),inset:{left:0,right:0,top:0,bottom:0}}),Me=t.camera===void 0;c.clientWidth>0&&c.clientHeight>0&&(B=Mr(t.camera,j(),ie()));let se=b=>fe.get(b)?.base??E.regionEnds.get(b)?.base,Pe=Al,ke=E,He=new Map(E.regions.map(b=>[`${b.floor}\0${b.key}`,b])),nt=(b,N)=>b[0]*N[0]+b[1]*N[1]+b[2]*N[2],te=b=>{let N=fe.get(b);if(!N)return;let k=N.blocks?.3:d.solidHeight(N.shape,N.scale);return[N.base[0],N.base[1]+k/2,N.base[2]]},ce=.5,L=b=>(typeof b=="number"&&Number.isFinite(b)&&b>0?b:ce)*fr+Sl,Ne=L(t.collapseClearance),re=t.foldAlike,Re=typeof re=="number"&&Number.isInteger(re)&&re>0?hd(A,b=>$.get(b)?.kind,re):new Set,he=b=>{let N=ie(),k=t.collapseSmall===!0;if(!k&&Re.size===0||N.width<=0||N.height<=0)return Al;let ve=mi(w,N).zoom,me=Zn(b,N),$e={...B,tilt:Math.min(B.tilt,Vi.tilt)},{right:ut,up:it}=ki($e,w);return dd(A,(lt,rt)=>He.get(`${lt}\0${rt}`),lt=>({x:me*nt(lt,ut),y:-me*nt(lt,it)}),k?fr:0,te,k?Ne:0,Re.size>0&&b<=ve*(1+1e-9)?Re:void 0)},Ve=(b,N)=>{if(!b(he(N)))return;let k=N;for(;k<Gi(w)&&b(he(k));)k=Math.min(Gi(w),k*dS);return k},Te=b=>fe.get(b)?.floor??E.regionEnds.get(b)?.floor,R=()=>Pe.regions.size===0?ne:{...ne,links:gd(ne.links,Pe,Te)},v=b=>{let N=Pe.hidden.get(b);return N!==void 0?ke.regionEnds.get(N)?.base:se(b)},G=()=>{let b=getComputedStyle(l),N={};for(let[k,[ve,me]]of Object.entries(om))N[k]=b.getPropertyValue(ve).trim()||me;return N},D=b=>{for(let[k,ve]of Object.entries(b??{}))l.style.setProperty(k,ve);let N=G();d.setTheme(N);for(let[k,ve]of Object.entries(vh({"--floors-background":N.background,"--floors-ink":N.ink,"--floors-accent":N.accent,"--floors-neighbour":N.neighbour})))m.style.setProperty(k,ve)},V=new Map,Z=new Map,le=new Map;for(let b of i.position_conflicts)for(let N of b.claims)le.set(N,[...le.get(N)??[],rm(b.u)]);for(let b of E.nodes){let N=$.get(b.id),k=Et("button","mae-floors3d-node");k.type="button",k.dataset.id=N.id,k.dataset.floor=b.floor;let ve=le.get(N.id),me=ve?`${is(N)} (${o.conflict}: ${ve.join(", ")})`:is(N);ve&&(k.dataset.conflict="true"),b.blocks&&(k.dataset.block="true"),k.setAttribute("aria-label",me),k.title=we.has(N.id)?`${me} (${o.showFaceplate})`:me,we.has(N.id)&&k.setAttribute("aria-description",o.showFaceplate),k.addEventListener("click",ut=>{ut.stopPropagation();let it=Ga(N.id,_,ut.detail);it!==void 0&&Ze.select(it)}),k.addEventListener("dblclick",ut=>{ut.stopPropagation(),Ze.centreOn(N.id)}),V.set(N.id,k);let $e=Et("span","mae-floors3d-label",is(N));$e.setAttribute("aria-hidden","true"),Z.set(N.id,$e),f.append(k,$e)}let oe=new Map,ge=new Map;for(let b of E.regions){let N=b.role!=="unplaced",k=Et(N?"button":"span","mae-floors3d-region",b.label);if(k.dataset.region=b.key,k.dataset.id=b.id,k.dataset.role=b.role,k.dataset.floor=b.floor,k.title=b.label,k instanceof HTMLButtonElement){k.type="button",k.setAttribute("aria-label",b.label);let ve=me=>{if(me.detail===0)return b.id;let $e=Ee(me);return $e?.on==="node"?$e.id:b.id};k.addEventListener("click",me=>{me.stopPropagation();let $e=Ga(ve(me),_,me.detail);$e!==void 0&&Ze.select($e)}),k.addEventListener("dblclick",me=>{me.stopPropagation(),Pe.regions.has(On(b.floor,b.key))?Be(b):Ze.centreOn(ve(me))})}else{k.setAttribute("aria-hidden","true");let ve=Et("button","mae-floors3d-region");ve.type="button",ve.dataset.region=b.key,ve.dataset.id=b.id,ve.dataset.role=b.role,ve.dataset.floor=b.floor,ve.hidden=!0,ve.addEventListener("click",me=>{me.stopPropagation(),me.detail!==1&&Be(b)}),ge.set(`${b.floor}\0${b.key}`,ve)}oe.set(`${b.floor}\0${b.key}`,k),f.append(k)}function Be(b){let N=Ue.get(b.floor);if(!N)return;let k=On(b.floor,b.key),ve=`${b.floor}\0${b.key}`,me=Ve(lt=>lt.regions.has(k)||lt.hidden.has(ve),B.zoom),[$e,ut]=vr(b),it=[$e,rn(N.y),ut];Qt({kind:"centre",point:it,...me!==void 0?{zoom:me}:{}},!0)}let Q=[],xe=new Map,Ie=document.createComment("counts");f.append(Ie);let ae=()=>{for(let b of xe.values())b.remove();xe.clear(),Q=id(R().links,ro(ke).ends);for(let b of Q){let N=Et("span","mae-floors3d-count",b.text);N.setAttribute("aria-hidden","true"),xe.set(b.key,N),f.insertBefore(N,Ie)}};ae();let _e=new Map;for(let b of E.floors){let N=Et("button","mae-floors3d-layer",b.label);N.type="button",N.dataset.floor=b.id,N.addEventListener("click",k=>{k.stopPropagation(),Ze.focus(P===b.id?null:b.id)}),_e.set(b.id,N),f.append(N)}let We=$p(f,s),Xe=(b,N)=>{let k=ne.roles.get(b);return k==="filtered"?!1:k==="selected"||k==="tied"?!0:P===null||N===P},Je=(b,N,k)=>{b.style.setProperty("left",`${N}px`),b.style.setProperty("top",`${k}px`)},U=new Map,ye=b=>{if(b.elevation){let N=U.get(b.id)??[];for(let k of b.elevation.rows)k.kind==="item"?N.push(k.id):k.kind==="shelf"&&N.push(...k.ids);U.set(b.id,N)}b.children.forEach(ye)};for(let b of A)b.regions.forEach(ye);function K(b){let N=Number.POSITIVE_INFINITY;for(let k of U.get(b)??[]){let ve=fe.get(k);ve?.blocks&&(N=Math.min(N,pe(ve)?.thickness??0))}return N}function ee(b){let N=(U.get(b)??[]).map(lt=>fe.get(lt)).filter(lt=>lt?.blocks!==void 0),k,ve=Number.POSITIVE_INFINITY;for(let lt of N){let rt=pe(lt)?.thickness??0;(k===void 0||rt<ve)&&([k,ve]=[lt,rt])}if(k===void 0)return;let me=N.filter(lt=>lt.floor===k.floor),$e=me.map(lt=>lt.base[0]),ut=me.map(lt=>lt.base[2]),it=lt=>(Math.min(...lt)+Math.max(...lt))/2;return[it($e),k.base[1],it(ut)]}function pe(b){let[N,,k]=b.base,ve=b.base[1]+.3,me=b.blocks[0],$e=d.project([N,ve,k]),ut=d.project([N,ve,k+me.d/2]),it=d.project([N+me.w/2,ve,k]);return!$e||!ut||!it?null:Dd({x:ut.x-$e.x,y:ut.y-$e.y},{x:it.x-$e.x,y:it.y-$e.y})}function Ae(b,N,k){let ve=K(N)<4;b.dataset.thin=String(ve),b.title=ve?`${k} (${o.showDevices})`:k,ve?b.setAttribute("aria-description",o.showDevices):we.has(N)&&b.classList.contains("mae-floors3d-node")?(b.title=`${k} (${o.showFaceplate})`,b.setAttribute("aria-description",o.showFaceplate)):b.removeAttribute("aria-description")}function je(){let b=c.clientWidth,N=c.clientHeight,k=Zn(B.zoom,ie()),ve=[],me=new Map,$e=new Map,[ut,it,lt]=w.centre,rt=_d([[0,0],[1,0],[1,1],[0,1]].map(([ue,Ke])=>d.project([ut+ue,it,lt+Ke])));for(let ue of E.floors){let Ke=_e.get(ue.id);Ke.dataset.focused=String(P===ue.id);let pt=rn(ue.y),dt=rt===void 0?void 0:Tl([[-ue.width/2,-ue.depth/2],[ue.width/2,-ue.depth/2],[ue.width/2,ue.depth/2],[-ue.width/2,ue.depth/2]].map(([en,An])=>d.project([en,pt,An])),rt);if(!dt){Ke.hidden=!0;continue}let Mt=nm.layer(ze.layer(ue.label)),[ht,It]=[Math.cos(dt.angle),Math.sin(dt.angle)],mn=(en,An)=>{let Fn=en?$n+fS:0,tn=An?Math.max(Mh,dt.length-Mh-Mt):Mh,nn=dt.x+tn*ht+Fn*It,Ys=dt.y+tn*It-Fn*ht;return{x:nn,y:Ys,angle:dt.angle,box:Rl(nn,Ys,Mt,$n,dt.angle)}},[Xt,...En]=[mn(!0,!1),mn(!0,!0),mn(!1,!1),mn(!1,!0)];Ke.dataset.side="edge";let Di=`layer\0${ue.id}`;ve.push({id:Di,...Xt.box,priority:ui.layer,clickable:!0,keep:!0,alts:En.map(en=>en.box)}),me.set(Di,{e:Ke,x:Xt.x,y:Xt.y,angle:dt.angle,alts:En.map(({x:en,y:An,angle:Fn})=>({x:en,y:An,angle:Fn}))})}let Tt=xd(Pe,ne.roles);for(let ue of E.regions){let Ke=`${ue.floor}\0${ue.key}`,pt=oe.get(Ke),dt=ge.get(Ke),Mt=Pe.regions.get(On(ue.floor,ue.key)),ht=Mt&&dt?dt:pt,It=ht===pt?dt:pt;It?.isConnected&&It.replaceWith(ht);let mn=Pe.hidden.has(Ke),Xt=Mt&&Tt.get(Mt.end),En=ne.roles.get(ue.id);if(ht.dataset.selected=String(En==="selected"),ht.dataset.collapsed=String(Mt!==void 0),Xt?ht.dataset.lit=Xt:delete ht.dataset.lit,mn){ht.hidden=!0;continue}let Di=xS(En==="selected",Xt||void 0,Mt!==void 0);if(Mt){let cn=`${ue.label} \xB7 ${Mt.count}`;ht.title=`${cn} (${o.showMembers})`,ht.setAttribute("aria-label",cn),ht.setAttribute("aria-description",o.showMembers)}else ht instanceof HTMLButtonElement&&(ht.title=ue.label,ht.setAttribute("aria-label",ue.label),ht.removeAttribute("aria-description"),U.has(ue.id)&&Ae(ht,ue.id,ue.label));let en=Ue.get(ue.floor),An=en&&rn(en.y)+(I.get(Ke)??0),Fn=en&&(P===null||ue.floor===P||En==="selected"||Xt),tn=Fn&&Mt?d.project([vr(ue)[0],An,vr(ue)[1]]):null,nn=Fn&&!Mt&&rt!==void 0?Tl([[ue.x,ue.z],[ue.x+ue.w,ue.z],[ue.x+ue.w,ue.z+ue.d],[ue.x,ue.z+ue.d]].map(([cn,gr])=>d.project([cn,An,gr])),rt):void 0;if(!tn&&!nn){ht.hidden=!0;continue}let Ys=nn?Math.max(bh,nn.length-2*Ha):Math.max(bh,(ue.w-2*zi)*k),qa=ht===pt&&ue.role==="unplaced"?ze.kind:ze.region,Ya=Mt?` \xB7 ${Mt.count}`:"",Sh=fo(ue.label,Ys-2*rs-qa(Ya),qa);ht.textContent=Sh.shown+Ya;let Zs=nm.region(qa(Sh.shown+Ya)),wh=`region\0${Ke}`,os,as,Za,Ka,Ks=[];if(nn){let cn=(Ni,lm,cm)=>{let[Eh,Ah]=[Math.cos(Ni.angle),Math.sin(Ni.angle)],Th=lm?$n:0,Rh=cm?Math.max(Ha,Ni.length-Ha-Zs):Ha,Ja={x:Ni.x+Rh*Eh+Th*Ah,y:Ni.y+Rh*Ah-Th*Eh,angle:Ni.angle};return{...Ja,box:Rl(Ja.x,Ja.y,Zs,$n,Ni.angle)}},gr=[cn(nn,!0,!1),cn(nn,!0,!0),cn(nn,!1,!1),cn(nn,!1,!0)],Js=gr[0];({x:os,y:as,angle:Za}=Js),Ka=Js.box,Ks.push(...gr.slice(1))}else os=tn.x-Zs/2,as=tn.y-$n/2,Ka={x:os,y:as,w:Zs,h:$n};ve.push({id:wh,...Ka,...Ks.length>0?{alts:Ks.map(cn=>cn.box)}:{},...Di,clickable:ht instanceof HTMLButtonElement?"centre":!1}),me.set(wh,Za===void 0?{e:ht,x:os,y:as}:{e:ht,x:os,y:as,angle:Za,alts:Ks.map(({x:cn,y:gr,angle:Js})=>({x:cn,y:gr,angle:Js}))})}let Li=Math.max(bh,Ft*k);for(let ue of E.nodes){let Ke=V.get(ue.id),pt=Z.get(ue.id),dt=ne.roles.get(ue.id)??"rest";if(Ke.dataset.selected=String(dt==="selected"),Ke.dataset.tied=String(dt==="tied"),pt.dataset.faded=String(dt==="faded"),Ke.dataset.highlighted=String(H.has(ue.id)||W.has(ue.id)),Pe.hidden.has(ue.id)){Ke.hidden=!0,pt.hidden=!0;continue}let Mt=ue.blocks?.3:d.solidHeight(ue.shape,ue.scale),ht=Xe(ue.id,ue.floor)?d.project(ue.base):null,It=ht&&d.project([ue.base[0],ue.base[1]+Mt,ue.base[2]]);if(!ht||!It){Ke.hidden=!0,pt.hidden=!0;continue}Ke.hidden=!1;let mn=(ht.x+It.x)/2,Xt=(ht.y+It.y)/2;if(ue.blocks){let tn=pe(ue),nn=!tn||tn.thickness<4;Ke.dataset.thin=String(nn),tn&&Ke.style.setProperty("transform",tn.transform),Je(Ke,It.x,It.y),tn&&!nn&&$e.set(ue.id,{x:It.x,y:It.y,hx:tn.hx,hy:tn.hy})}else Je(Ke,mn-fr/2,Xt-fr/2),$e.set(ue.id,{x:mn,y:Xt,hx:fr/2,hy:fr/2});let En=is($.get(ue.id)),Di=fo(En,Li-2*rs,ze.node);pt.textContent=Di.shown;let en=ze.node(Di.shown)+2*rs,An=It.x-en/2,Fn=It.y-$n-4;ve.push({id:ue.id,x:An,y:Fn,w:en,h:$n,..._S(dt,ue.shape)}),me.set(ue.id,{e:pt,x:An,y:Fn})}for(let ue of Q){let Ke=xe.get(ue.key),dt=[ue.from,ue.to].every(Xt=>{let En=fe.get(Xt)?.floor??ke.regionEnds.get(Xt)?.floor;return En!==void 0&&Xe(Xt,En)})?d.project(ue.at):null;if(!dt){Ke.hidden=!0;continue}let Mt=ze.node(ue.text)+2*rs,ht=`count\0${ue.key}`,[It,mn]=[dt.x-Mt/2,dt.y-$n/2];ve.push({id:ht,x:It,y:mn,w:Mt,h:$n,priority:ui.count}),me.set(ht,{e:Ke,x:It,y:mn})}let Wt=[...$e].map(([ue,Ke])=>({id:ue,x:Ke.x-Ke.hx,y:Ke.y-Ke.hy,w:2*Ke.hx,h:2*Ke.hy})),Sn=Id(ve,b,N,Wt),wn=new Map(Sn.map(ue=>[ue.id,ue.at]));for(let ue of ve){let Ke=me.get(ue.id);if(Ke.e.hidden=!wn.has(ue.id),Ke.e.hidden)continue;let pt=wn.get(ue.id),dt=pt===void 0?Ke:Ke.alts?.[pt-1]??Ke;Je(Ke.e,dt.x,dt.y),dt.angle?Ke.e.style.setProperty("transform",`rotate(${dt.angle}rad)`):Ke.e.style.removeProperty("transform")}if(q&&J.length){let ue=J.map(pt=>{let dt=v(pt),Mt=dt&&d.project(dt);return Mt?{x:Mt.x,y:Mt.y,r:fr/2+4,title:$.get(pt)?.label??pt}:null}).filter(pt=>pt!==null),Ke=[...Sn.map(pt=>({x:pt.x,y:pt.y,w:pt.w,h:pt.h})),...Wt.filter(pt=>!J.includes(pt.id))];We.update(ue,Ke,{w:b,h:N})}else We.hide();vt(b,N)}function vt(b,N){for(;g.firstChild;)g.firstChild.remove();if(g.setAttribute("viewBox",`0 0 ${b} ${N}`),_===null||$.has(_)||!t.anchorFor)return;let k=t.anchorFor(_);if(!k)return;let ve=c.getBoundingClientRect();for(let[me,$e]of ne.roles){if($e!=="tied")continue;let ut=v(me),it=ut&&d.project(ut);if(!it)continue;let lt=Math.min(Math.max(it.x,k.left-ve.left),k.right-ve.left),rt=Math.min(Math.max(it.y,k.top-ve.top),k.bottom-ve.top),Tt=document.createElementNS("http://www.w3.org/2000/svg","line");Tt.setAttribute("class","mae-floors3d-tie"),Tt.setAttribute("x1",String(lt)),Tt.setAttribute("y1",String(rt)),Tt.setAttribute("x2",String(it.x)),Tt.setAttribute("y2",String(it.y)),g.append(Tt)}}let wt=0,st=!1,ln=()=>{let b=he(B.zoom);pd(b,Pe)||(Pe=b,ke=md(E,Pe),d.setScene(ke),d.paint(R()),ae())},bn=()=>{if(wt=0,st)return;ln();let b=d.render()===!0;je(),b&&jt()},jt=()=>{!st&&wt===0&&(wt=requestAnimationFrame(bn))},pr=()=>{ne=ql(i,A,_,P,t.filters),d.paint(R()),l.dataset.selected=_??"",jt()},Mn=()=>{d.resize(c.clientWidth,c.clientHeight),Me&&c.clientWidth>0&&c.clientHeight>0&&(B=mi(j(),ie()),d.setCamera(B)),jt()},Un=(b,N)=>{st||(Me=!1,B=b,d.setCamera(B),N&&t.onCamera?.({...B,target:[...B.target]}),jt())},Qt=(b,N)=>{let k=Nl(B,b,ie());return k===B?!1:(Un(k,N),Me=b.kind==="reset"||b.kind==="key"&&b.key==="Home",!0)},hi=null,Pi=()=>{hi?.destroy(),hi=null,m.querySelector(".mae-floors3d-graph")?.remove();let N=P!==null&&t.focusGraph!==void 0;if(m.hidden=!N,l.classList.toggle("is-focusing",N),!N||P===null||!t.focusGraph)return;let k=m.querySelector(".mae-floors3d-focus-title")??m.appendChild(Et("h2","mae-floors3d-focus-title"));k.textContent=i.floors.find(me=>me.id===P)?.label??P;let ve=Et("div","mae-floors3d-graph");m.append(ve),hi=em(ve,i,P,{graph:t.focusGraph,selected:_,locale:s,onSelect:me=>Ze.select(me)})},qs=t.faceplate==="host"?"host":"own",qn=null,Ii=null,ss=b=>we.has(b),Xa=b=>{W=new Set((b?.path??[]).map(N=>"node"in N?N.node:N.panel).filter(N=>$.has(N))),jt()},$a=()=>{let b=p.contains(document.activeElement);Ii?.destroy(),Ii=null,p.hidden=!0,l.classList.remove("is-faceplate"),b&&u.focus()},mr=b=>{let N=b!==null&&$.has(b)&&ss(b)?b:null;N!==qn&&(qn=N,W=new Set,qs==="own"&&($a(),N!==null&&(S.textContent=is($.get(N)),Ii=al(T,i,N,{locale:s,...t.faceplateStrings?{strings:t.faceplateStrings}:{},onPick:Xa}),p.hidden=!1,l.classList.add("is-faceplate")),Mn()),jt(),t.onFaceplate?.(qn))};y.addEventListener("click",()=>mr(null));let M=new Map,O=null,X=!1,Y=(b,N)=>{let k=u.getBoundingClientRect();return{x:b-k.left,y:N-k.top}},z=()=>{let[b,N]=[...M.values()];return{d:Math.hypot(b.x-N.x,b.y-N.y),x:(b.x+N.x)/2,y:(b.y+N.y)/2}};u.addEventListener("pointerdown",b=>{if(M.set(b.pointerId,{x:b.clientX,y:b.clientY}),X=!1,u.setPointerCapture?.(b.pointerId),M.size===1){let N=b.pointerType==="touch"?"orbit":Ul(b.button,{shift:b.shiftKey,ctrl:b.ctrlKey});O=N?{mode:N,x0:b.clientX,y0:b.clientY,x:b.clientX,y:b.clientY,moved:!1}:null}else O=null,X=!0}),u.addEventListener("pointermove",b=>{if(!M.get(b.pointerId))return;if(M.size===2){let me=z();M.set(b.pointerId,{x:b.clientX,y:b.clientY});let $e=z(),ut=Y($e.x,$e.y);Qt({kind:"pinch",scale:me.d>0?$e.d/me.d:1,x:ut.x,y:ut.y,dx:$e.x-me.x,dy:$e.y-me.y},!1);return}if(M.set(b.pointerId,{x:b.clientX,y:b.clientY}),!O||(!O.moved&&Fl(b.clientX-O.x0,b.clientY-O.y0)&&(O.moved=!0),!O.moved))return;X=!0;let k=b.clientX-O.x,ve=b.clientY-O.y;O.x=b.clientX,O.y=b.clientY,O.mode==="orbit"?Qt({kind:"orbit",dx:k,dy:ve},!1):O.mode==="pan"?Qt({kind:"pan",dx:k,dy:ve},!1):Qt({kind:"drag-zoom",dy:ve},!1)});let de=b=>{M.delete(b.pointerId)&&M.size===0&&(X&&Un(B,!0),O=null)};u.addEventListener("pointerup",de),u.addEventListener("pointercancel",de),u.addEventListener("contextmenu",b=>b.preventDefault());let Ee=b=>{let N=Y(b.clientX,b.clientY);return d.pick(N.x,N.y)};u.addEventListener("click",b=>{if(X){X=!1;return}let N=Ee(b)?.id??null;if(N===null)return Ze.select(null);let k=Ga(N,_,b.detail);k!==void 0&&Ze.select(k)}),u.addEventListener("dblclick",b=>{let N=Ee(b)?.id;N!==void 0&&Ze.centreOn(N)});let De=null;u.addEventListener("pointermove",b=>{if(M.size>0||De!==null){De=M.size>0?null:b;return}De=b,requestAnimationFrame(()=>{let N=De;if(De=null,N===null)return;let k=Ee(N)?.id??null;u.style.cursor=k===null?"":"pointer",u.title=k===null?"":$.get(k)?is($.get(k)):""})}),c.addEventListener("wheel",b=>{b.preventDefault();let N=b.deltaMode===1?b.deltaY*pS:b.deltaMode===2?b.deltaY*c.clientHeight:b.deltaY,k=Number.isFinite(b.clientX)&&Number.isFinite(b.clientY)?Y(b.clientX,b.clientY):{x:c.clientWidth/2,y:c.clientHeight/2};Qt({kind:"wheel",deltaY:N,x:k.x,y:k.y},!0)},{passive:!1}),u.addEventListener("keydown",b=>{b.altKey||b.ctrlKey||b.metaKey||Qt({kind:"key",key:b.key,shift:b.shiftKey},!0)&&b.preventDefault()});let Fe=()=>E.floors.map(b=>b.id);l.addEventListener("keydown",b=>{if(b.defaultPrevented)return;let N=b.target;if(N&&(N.isContentEditable||/^(INPUT|TEXTAREA|SELECT)$/.test(N.tagName)))return;let k=Fe();switch(b.key){case"Escape":if(qn!==null)mr(null);else if(_!==null)Ze.select(null);else if(P!==null)Ze.focus(null);else return;break;case"0":Ze.resetView();break;case"PageUp":case"PageDown":{let ve=P===null?-1:k.indexOf(P),me=b.key==="PageUp"?Math.min(k.length-1,ve+1):ve<=0?-1:ve-1;Ze.focus(me<0?null:k[me]);break}default:return}b.preventDefault()});let qe=null;r&&(qe=Et("button","mae-floors3d-reset",o.reset),qe.type="button",qe.addEventListener("click",()=>Ze.resetView()),x.append(qe));let Ye=r?Jp(x,s,q,b=>Ze.showHere(b)):null,Oe=()=>x.querySelector("[data-floors-here-toggle]")??void 0,ot=()=>{let b=Oe();b&&(b.hidden=J.length===0)};ot();let ft=typeof ResizeObserver=="function"?new ResizeObserver(Mn):null;ft?.observe(c);let Ze={select(b){let N=b!==null&&($.has(b)||i.aspects.some(k=>k.id===b)||i.tied.some(k=>k.nodes.some(ve=>ve.id===b)))?b:null;N!==_&&(_=N,pr(),hi?.select(_),t.onSelect?.(_))},focus(b){let N=b!==null&&i.floors.some(k=>k.id===b)?b:null;N!==P&&(P=N,Pi(),pr(),Mn(),Qt({kind:"reset"},!0),t.onFocus?.(P))},setTheme(b){D(b),jt()},highlight(b){H=new Set(b??[]),jt()},setHere(b){J=b??[],ot(),jt()},showHere(b){q=b,Ye?.set(b),r&&Kp(b),jt()},zoomBy(b){!(b>0)||!Number.isFinite(b)||Un(Mr({...B,zoom:B.zoom*b},w),!0)},resetView(){Qt({kind:"reset"},!0)},setCamera(b){Un(Mr({...B,...b},w),!0)},centreOn(b){let N=ee(b)??se(b);if(!N)return;let k=K(b),ve=k<4?Math.min(Gi(w),Ld(k,B.zoom)):void 0,$e=Ve(ut=>El(ut,b),ve??B.zoom)??ve;Qt({kind:"centre",point:N,...$e!==void 0?{zoom:$e}:{}},!0),$.has(b)&&ss(b)&&mr(b)},reveal(b){let N=Te(b),k=se(b),ve=N===void 0?void 0:Ue.get(N);if(N===void 0||k===void 0||ve===void 0)return;Ze.focus(N),Ze.select(b);let me=Od(E.regions,N,b,k);me&&Un(mi({...w,hull:ed(ve.y,me)},ie()),!1);let $e=Ve(it=>El(it,b),B.zoom);(!($e!==void 0||me?.id!==b)||!Qt({kind:"centre",point:k,...$e!==void 0?{zoom:$e}:{}},!0))&&Un(B,!0)},faceplate(b){mr(b)},thinIn(b){return K(b)<4},collapsed(b,N){let k=(Ce.get(b)??[]).filter(ve=>N===void 0||ve.floor===N);return fd(he(B.zoom),b,k)},regionFolded(b,N){let k=he(B.zoom);return k.hidden.has(Hi(b,N))?"inside":k.regions.has(On(b,N))?"self":!1},setCollapseClearance(b){b!==null&&!(typeof b=="number"&&Number.isFinite(b)&&b>0)||(Ne=L(b),jt())},openRegion(b,N){let k=He.get(`${b}\0${N}`);return k?(Be(k),!0):!1},destroy(){st||(st=!0,wt&&cancelAnimationFrame(wt),ft?.disconnect(),hi?.destroy(),Ii?.destroy(),We.destroy(),Ye?.destroy(),d.destroy(),l.remove())}};return d.setScene(E),D(t.theme),d.setCamera(B),d.resize(c.clientWidth,c.clientHeight),P!==null&&Pi(),pr(),Ze}var MS=n=>n===void 0?[]:Array.isArray(n)?n:[n];function Wa(n){let e=new Map;for(let i of n)e.has(i.kind)||e.set(i.kind,[]),e.get(i.kind).push(i);let t=(i,r)=>i.localeCompare(r);return[...e].map(([i,r])=>({kind:i,items:r.sort((s,o)=>t(s.label,o.label)||t(s.id,o.id))})).sort((i,r)=>r.items.length-i.items.length||t(i.kind,r.kind))}function SS(n,e){let t=new Map(n.nodes.map(T=>[T.id,T])),i=t.get(e);if(!i)return null;let r=(T,A={})=>{let E=t.get(T);return{id:T,label:E?.label??T,kind:E?.kind??"",...A}},s=T=>n.members[T]??[],o=T=>{let A=(n.anchors[T]??[]).filter(I=>!s(T).includes(I)),E=s(T)[0];return A.length>0||E===void 0?A:(n.anchors[E]??[]).filter(I=>I!==T)},a=Hl(n,e),l=zl(a)||a===void 0?[]:a.path.map(T=>r(T.id)).reverse(),c=new Map;for(let T of Object.keys(n.anchors))for(let A of o(T))c.has(A)||c.set(A,[]),c.get(A).push(T);for(let T of s(e))c.has(e)||c.set(e,[]),c.get(e).push(T);let u=new Map([[e,0]]),h=[e];for(let T=1;h.length>0;T++){let A=[];for(let E of h)for(let I of c.get(E)??[])u.has(I)||(u.set(I,T),A.push(I));h=A}u.delete(e);let d=Wa([...u].map(([T,A])=>r(T,{depth:A}))),f=new Map;for(let[T,A]of Object.entries(n.ports))for(let E of A){let I=E.attrs??{};[I.subnet,I.vlan,I.vlans].some(w=>MS(w).includes(e))&&(f.has(T)||f.set(T,new Set),f.get(T).add(E.port))}let g=Wa([...f].map(([T,A])=>r(T,{via:[...A].sort()}))),x=(T,A)=>(n.anchors[T]??[]).includes(A),m=new Map;for(let T of n.links){if(x(T.from,T.to))continue;let A=T.from===e?"out":T.to===e?"in":null;if(A===null)continue;let E=`${A}\0${T.rel}`;m.has(E)||m.set(E,{rel:T.rel,dir:A,far:new Set}),m.get(E).far.add(A==="out"?T.to:T.from)}let p=[...m.values()].map(({rel:T,dir:A,far:E})=>({rel:T,dir:A,groups:Wa([...E].map(I=>r(I)))})).sort((T,A)=>T.rel.localeCompare(A.rel)||(T.dir===A.dir?0:T.dir==="out"?-1:1)),C=new Map,S=to(n.port_links,n.ports);n.port_links.forEach((T,A)=>{let[E,I]=S[A],w=(W,J)=>W.node===e||J===e,_=w(T.a,E)?[T.a,T.b,I]:w(T.b,I)?[T.b,T.a,E]:null;if(!_)return;let[P,B,H]=_;C.has(H)||C.set(H,[]),C.get(H).push(`${P.port??"?"} \u2194 ${B.port??"?"}`)});let y=Wa([...C].map(([T,A])=>r(T,{via:A.sort()})));return{id:e,label:i.label,kind:i.kind,where:l,contains:d,attached:g,links:p,cables:y}}function wS(n){let e=new Map;for(let s of n.nodes)s.elevation&&e.set(s.floor,(e.get(s.floor)??0)+1);let t,i=0,r=!1;for(let[s,o]of e)o>i?[t,i,r]=[s,o,!1]:o===i&&(r=!0);return r?void 0:t}export{Bl as AMBIGUOUS,rl as CELL_STATES,Yl as DEFAULT_MERGE,Ad as DRAG_SLOP,Wl as ELLIPSIS,cs as FACEPLATE_COLUMNS,hs as FloorsWebGLUnavailable,Vi as HOME_ANGLES,uS as ISO,Bi as LEAF_COLUMNS,Ft as LEAF_PITCH,Zg as LINK_PAINT_VARS,Kg as LINK_REST_OPACITY_VAR,Sr as MIN_BLOCK_HIT,Le as ModelError,sd as REGIONS_PER_SHELF,fi as REGION_GAP,bl as REGION_HEADER,zi as REGION_PADDING,Ud as REST_OPACITY_FALLBACK,Qs as SCHEMA,di as SHAPES,Yn as SLAB_MARGIN,ol as STATE_MARKS,om as THEME_VARS,wd as TILT_MAX,Sd as TILT_MIN,Ed as ZOOM_MAX,co as ZOOM_MIN,gs as ZOOM_STEP,_l as belowColumn,Ol as byLabel,Hh as cellState,Mr as clampCamera,Ga as clickSelects,fo as cutLabel,Ul as dragMode,Gl as drawnLinks,yl as elevationOf,us as faceplate,Gh as faceplateStrings,rm as formatU,ho as groupTree,mi as homeCamera,wS as homeFloor,SS as inspectNode,nl as inspectPorts,zl as isAmbiguous,Fl as isDrag,$l as linkPaint,Fm as linksBetween,Zl as mergeLayers,bS as mount,il as onFaceplate,ao as packFloor,Ml as packFloors,el as parseModel,Zn as pixelsPerUnit,no as portNumber,sl as portPath,al as renderFaceplate,xs as restOpacity,am as sceneFor,xr as shapeOf,Nl as step,sm as stringsFor,Xl as ties,Hl as whereIs};
/*! Bundled license information:

three/build/three.module.js:
  (**
   * @license
   * Copyright 2010-2024 Three.js Authors
   * SPDX-License-Identifier: MIT
   *)
*/
