// Repack CC0 inputs for the city. Run from the repository root with Node and FFmpeg.
// node src/examples/city_demo/tools/fleet.mjs <directory containing the four original GLBs>
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { execFileSync } from 'node:child_process'

const input = process.argv[2]
const out = 'src/examples/city_demo/assets/models'
const size = 1024
function convert(input, ...args) {
  return execFileSync('ffmpeg', ['-loglevel','error','-i','pipe:0',...args,'pipe:1'],
    { input, maxBuffer: 8 << 20 })
}
const jpeg = (b, side, q) => convert(b, '-vf', 'scale='+side+':'+side+':flags=lanczos',
  '-q:v', String(q), '-c:v', 'mjpeg', '-f', 'image2pipe')
const clamp = t => Math.max(0, Math.min(1,t))

// Project the running lights onto the UV islands from car space. Local y starts
// at the road and z runs from -1 (tail) to 1 (nose). These measurements differ
// between bodies. Keep the red lenses and light guides separate from the paint.
function lights(pos, uv, indices, color, [xmin,xmax,y0,slope,rear]) {
  const dst = Buffer.alloc(size*size*3)
  for (let t=0;t<indices.length;t+=3) {
    const [a,b,c] = indices.subarray(t,t+3)
    if (Math.max(...[a,b,c].map(i=>Math.abs(pos[i*3+2]))) < .74) continue
    const [x0,x1,x2] = [a,b,c].map(i=>uv[i*2]*size-.5)
    const [yA,yB,yC] = [a,b,c].map(i=>uv[i*2+1]*size-.5)
    const det = (x1-x0)*(yC-yA)-(x2-x0)*(yB-yA)
    if (Math.abs(det)<.001) continue
    for (let v=Math.ceil(Math.min(yA,yB,yC));v<=Math.max(yA,yB,yC);v++)
    for (let u=Math.ceil(Math.min(x0,x1,x2));u<=Math.max(x0,x1,x2);u++) {
      const w1 = ((u-x0)*(yC-yA)-(v-yA)*(x2-x0))/det
      const w2 = ((v-yA)*(x1-x0)-(u-x0)*(yB-yA))/det
      const w0 = 1-w1-w2
      if (Math.min(w0,w1,w2)<-.015) continue
      const get = k=>pos[a*3+k]*w0+pos[b*3+k]*w1+pos[c*3+k]*w2
      const x=Math.abs(get(0)),y=get(1),z=get(2)
      const i=3*(v*size+u)
      const r=color[i],g=color[i+1],blue=color[i+2]
      if (z<-.78 && x>.38 && y>.31 && y<.76 && ((rear===.61 && y>.563 && y<.66 && x<.74 && r>g+4) || (r>g*1.35 && r>blue*1.18))) {
        const d=Math.abs(y-rear)
        dst[i]=Math.round(135+120*clamp(1-d*23))
        dst[i+1]=Math.round(14+29*clamp(1-d*23))
        dst[i+2]=15
      }
      if (z>.78 && x>xmin && x<xmax) {
        const k=(x-xmin)/(xmax-xmin)
        const d=Math.abs(y-y0-slope*k)
        const bulb=Math.hypot((k-.47)*.33,d)
        if (d<.011 || bulb<.025 || (d<.034 && blue>r+16)) {
          const gain = Math.max(clamp((.015-d)*125),clamp((.029-bulb)*90),.42)
          dst[i]=Math.round(225*gain)
          dst[i+1]=Math.round(243*gain)
          dst[i+2]=Math.round(255*gain)
        }
      }
    }
  }
  return execFileSync('ffmpeg',['-loglevel','error','-f','rawvideo','-pix_fmt','rgb24',
    '-s',size+'x'+size,'-i','pipe:0','-c:v','png','-f','image2pipe','pipe:1'],{input:dst})
}

for (const [file, name, aspect, lamps] of [
  ['realistic-modern-car','saloon',1.50,[.43,.76,.467,.038,.61]],
  ['white-crossover-suv','compact',1.59,[.47,.73,.488,.018,.59]],
  ['white-sports-car','coupe',1.32,[.53,.739,.449,.083,.50]],
  ['white-suv','utility',1.79,[.487,.75,.555,.008,.58]]
]) {
  const src=readFileSync(join(input,file+'.glb'))
  const end=20+src.readUInt32LE(12)
  const gltf=JSON.parse(src.subarray(20,end))
  const views=gltf.bufferViews
  const data=views.map(v=>src.subarray(end+8+(v.byteOffset||0),end+8+(v.byteOffset||0)+v.byteLength))
  const floats=i=>new Float32Array(data[i].buffer,data[i].byteOffset,data[i].length/4)
  const pos=floats(0), normal=floats(1), uv=floats(2)
  const idx=new Uint32Array(data[3].buffer,data[3].byteOffset,data[3].length/4)
  const attr=gltf.accessors[0]
  if(attr.count>65535 || gltf.images.map(i=>i.name).join()!=='diffuse,orm,normal' ||
     gltf.accessors[3].componentType!==5125) throw Error('Unexpected mesh layout')
  const scale=[2,1,2].map((n,k)=>n/(attr.max[k]-attr.min[k]))
  for(let i=0;i<pos.length;i+=3) {
    for(let k=0;k<3;k++){
      pos[i+k]=(pos[i+k]-attr.min[k])*scale[k]-(k===1?0:1)
      normal[i+k]/=scale[k]*(k===1?aspect:k===0?1.86/2:4.65/2)
    }
    const length=Math.hypot(...normal.subarray(i,i+3))
    for(let k=0;k<3;k++) normal[i+k]/=length
  }
  attr.min=[-1,0,-1];attr.max=[1,1,1]
  data[3]=Buffer.from(Uint16Array.from(idx).buffer)
  gltf.accessors[3].componentType=5123
  data[4]=jpeg(data[4],size,2)
  data[5]=jpeg(data[5],512,5)
  data[6]=jpeg(data[6],512,4)
  const rgb=convert(data[4],'-pix_fmt','rgb24','-f','rawvideo')
  data.push(lights(pos,uv,idx,rgb,lamps))
  views.push({buffer:0})
  gltf.images.push({mimeType:'image/png',bufferView:7,name:'lamps'})
  gltf.textures.push({source:3})
  gltf.materials[0].emissiveTexture={index:3}
  gltf.materials[0].emissiveFactor=[1,1,1]
  const padded=(b,fill=0)=>Buffer.concat([b,Buffer.alloc((4-b.length%4)%4,fill)])
  let offset=0
  const bin=Buffer.concat(data.map((buf,i)=>{
    views[i].byteOffset=offset;views[i].byteLength=buf.length
    const chunk=padded(buf);offset+=chunk.length
    return chunk
  }))
  gltf.buffers[0].byteLength=bin.length
  const json=padded(Buffer.from(JSON.stringify(gltf)),32)
  const words=(...v)=>Buffer.from(Uint32Array.from(v).buffer)
  const result=Buffer.concat([words(0x46546c67,2,28+json.length+bin.length,json.length,0x4e4f534a),
    json,words(bin.length,0x004e4942),bin])
  writeFileSync(join(out,name+'.glb'),result)
  console.log(name,idx.length/3,result.length,data[7].length)
}