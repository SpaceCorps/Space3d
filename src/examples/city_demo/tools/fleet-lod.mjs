// Run from the repository root with Node, FFmpeg and meshoptimizer 1.3.0 installed
// in a scratch directory passed as argv[2] (no game/runtime dependency).
import {readFileSync, writeFileSync} from "node:fs"
import {execFileSync} from "node:child_process"
import {join,resolve} from "node:path"
import {pathToFileURL} from "node:url"
const {MeshoptSimplifier: opt} = await import(pathToFileURL(
  resolve(process.argv[2],"node_modules/meshoptimizer/meshopt_simplifier.js")))
await opt.ready
for (const name of ["saloon","compact","utility","coupe"]) {
  const file=join("src/examples/city_demo/assets/models",name+".glb")
  const src=readFileSync(file), end=20+src.readUInt32LE(12)
  const doc=JSON.parse(src.subarray(20,end)), views=doc.bufferViews
  const floats=i=>new Float32Array(src.buffer,src.byteOffset+end+8+views[i].byteOffset,views[i].byteLength/4)
  const pos=floats(0).slice(), normal=floats(1), uv=floats(2)
  const indices=Uint32Array.from(new Uint16Array(src.buffer,src.byteOffset+end+8+views[3].byteOffset,views[3].byteLength/2))
  // The paint mask is interpolated per vertex. Penalise collapses across
  // its boundary so unpainted trim cannot bleed onto the hood or roof.
  const image=views[doc.images[0].bufferView]
  const offset=end+8+image.byteOffset
  const pixels=execFileSync('ffmpeg',['-v','error','-i','pipe:0','-vf','scale=1024:1024',
    '-f','rawvideo','-pix_fmt','rgb24','pipe:1'],{
    input:src.subarray(offset,offset+image.byteLength),maxBuffer:4<<20})
  const pixel=t=>Math.max(0,Math.min(1023,Math.floor(t*1024)))
  const attr=new Float32Array(6*pos.length/3)
  for(let i=0;i<pos.length/3;i++){
    pos[3*i+1]*=1.5;pos[3*i+2]*=2.3
    attr.set(normal.subarray(i*3,i*3+3),i*6)
    attr.set(uv.subarray(i*2,i*2+2),i*6+3)
    const p=(pixel(uv[2*i+1])*1024+pixel(uv[2*i]))*3
    const light=Math.min(pixels[p],pixels[p+1],pixels[p+2])
    attr[i*6+5]=Math.max(0,Math.min(1,(light-87)/82))
  }
  // Add only index streams. Keep the four images and the original
  // position, UV and normal buffers verbatim, even when re-running.
  if(doc.accessors[3].componentType!==5123 || doc.images[3].bufferView!==7) throw Error(file)
  const primitives=doc.meshes[0].primitives
  views.length=8;doc.accessors.length=4;primitives.length=1
  const pad=b=>Buffer.concat([b,Buffer.alloc((4-b.length%4)%4)])
  let bin=pad(src.subarray(end+8,end+8+views[7].byteOffset+views[7].byteLength))
  // Keep the highest point (including the utility roof rails) at its
  // original height even when the small far mesh loses fine trim.
  const locks=new Uint8Array(pos.length/3)
  let top=0
  for (const i of indices) if(pos[3*i+1]>pos[3*top+1]) top=i
  locks[top]=1
  for (const budget of [5200,1500]){
    const [lod,error]=opt.simplifyWithAttributes(indices,pos,3,attr,6,[.08,.08,.08,1.5,1.5,.3],locks,budget*3,.05,['Permissive'])
    if(lod.length>budget*3) throw Error('LOD exceeds budget: '+name)
    if(!lod.includes(top)) throw Error('Roof anchor lost: '+name)
    doc.accessors.push({bufferView:views.length,componentType:5123,count:lod.length,type:'SCALAR'})
    views.push({buffer:0,byteOffset:bin.length,byteLength:lod.length*2,target:34963})
    primitives.push({...primitives[0],indices:doc.accessors.length-1})
    bin=Buffer.concat([bin,pad(Buffer.from(Uint16Array.from(lod).buffer))])
    console.log(name,lod.length/3,error)
  }
  doc.buffers[0].byteLength=bin.length
  const json=Buffer.from(JSON.stringify(doc))
  const header=Buffer.concat([json,Buffer.alloc((4-json.length%4)%4,32)])
  const words=(...v)=>Buffer.from(Uint32Array.from(v).buffer)
  writeFileSync(file,Buffer.concat([words(0x46546c67,2,28+header.length+bin.length,header.length,0x4e4f534a),
    header,words(bin.length,0x004e4942),bin]))
}
