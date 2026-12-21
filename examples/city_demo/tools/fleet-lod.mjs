// Run from the repository root with Node and meshoptimizer 1.3.0 installed
// in a scratch directory passed as argv[2] (no game/runtime dependency).
import {readFileSync, writeFileSync} from "node:fs"
import {join,resolve} from "node:path"
import {pathToFileURL} from "node:url"
const {MeshoptSimplifier: opt} = await import(pathToFileURL(
  resolve(process.argv[2],"node_modules/meshoptimizer/meshopt_simplifier.js")))
await opt.ready
for (const name of ["saloon","compact","utility","coupe"]) {
  const file=join("examples/city_demo/assets/models",name+".glb")
  const src=readFileSync(file), end=20+src.readUInt32LE(12)
  const doc=JSON.parse(src.subarray(20,end)), views=doc.bufferViews
  const floats=i=>new Float32Array(src.buffer,src.byteOffset+end+8+views[i].byteOffset,views[i].byteLength/4)
  const pos=floats(0).slice(), normal=floats(1), uv=floats(2)
  const indices=Uint32Array.from(new Uint16Array(src.buffer,src.byteOffset+end+8+views[3].byteOffset,views[3].byteLength/2))
  const attr=new Float32Array(5*pos.length/3)
  for(let i=0;i<pos.length/3;i++){
    pos[3*i+1]*=1.5;pos[3*i+2]*=2.3
    attr.set(normal.subarray(i*3,i*3+3),i*5)
    attr.set(uv.subarray(i*2,i*2+2),i*5+3)
  }
  // Add only index streams. Keep the four images and the original
  // position, UV and normal buffers verbatim, even when re-running.
  if(doc.accessors[3].componentType!==5123 || doc.images[3].bufferView!==7) throw Error(file)
  const primitives=doc.meshes[0].primitives
  views.length=8;doc.accessors.length=4;primitives.length=1
  const pad=b=>Buffer.concat([b,Buffer.alloc((4-b.length%4)%4)])
  let bin=pad(src.subarray(end+8,end+8+views[7].byteOffset+views[7].byteLength))
  for (const budget of [5200,1500]){
    const [lod,error]=opt.simplifyWithAttributes(indices,pos,3,attr,5,[.08,.08,.08,.25,.25],null,budget*3,.015,['Permissive'])
    if(lod.length>budget*3) throw Error('LOD exceeds budget: '+name)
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
