import test from "node:test";
import assert from "node:assert/strict";
import { encodeCanvas, indexFolder, FrameRenderer } from "../dist/dicom.js";

const file = (bytes = "DICM") => new File([new Uint8Array(128), bytes], "scan");
const info = {key:"one", modality:"CT", dims:[512,512,1]};
test("folder groups extensionless files, ignores non-DICOM and splits at voxel budget", async () => {
  const input = [file("text"), new File(["PK\x03\x04"], "other.zip"), ...Array.from({length:513},()=>file())];
  let reads=0;
  const result=await indexFolder(input,async () => {reads++;return info},()=>{},new AbortController().signal);
  assert.equal(reads,513);
  assert.equal(result.skipped,2);
  assert.deepEqual(result.groups.map(g=>g.files.length),[512,1]);
});
test("folder abort and worker errors propagate",async()=>{
  const ac=new AbortController();
  await assert.rejects(indexFolder([file()],async()=>{throw Error("worker")},()=>{},ac.signal),/worker/);
  ac.abort();
  await assert.rejects(indexFolder([file()],async()=>info,()=>{},ac.signal),{name:"AbortError"});
});
test("canvas exports only completed matching frames and correct MIME",async()=>{
  const canvas={width:2,height:2,dataset:{rendered:"a"},toBlob(cb){cb(new Blob(["png"],{type:"image/png"}))}};
  assert.equal((await encodeCanvas(canvas,"a","png")).type,"image/png");
  await assert.rejects(encodeCanvas(canvas,"a","webp"),/encode/);
  await assert.rejects(encodeCanvas(canvas,"b","png"),/rendering/);
});
test("folder retries incomplete headers and distinguishes read errors",async()=>{
  const signal=new AbortController().signal;
  const big=file("DICM"+" ".repeat(66000));
  const inspect=async bytes=>{if(bytes.length===65536) throw Error("not_image");return info;};
  assert.equal((await indexFolder([big],inspect,()=>{},signal)).groups.length,1);
  const bad=async()=>{throw new DOMException("missing","NotFoundError")};
  assert.equal((await indexFolder([file()],bad,()=>{},signal)).skipped,1);
  assert.equal((await indexFolder([file()],async()=>({...info,dims:[NaN,1,1]}),()=>{},signal)).skipped,1);
  await assert.rejects(indexFolder([file()],async()=>{throw new DOMException("failure","InvalidStateError")},()=>{},signal),/failure/);
});
test("bad render key invalidates the last exportable canvas",()=>{
  const canvas={width:2,height:2,dataset:{rendered:"old"}};
  const errors=[];
  const painter=new FrameRenderer(canvas,msg=>errors.push(msg));
  for(const key of ["{","null","42"]) painter.render({request:assert.fail},key,2,2)();
  assert.equal(canvas.dataset.rendered,undefined);
  assert.equal(canvas.width,0);
  assert.equal(errors.length,3);
});

import {cachedSlices,setVoxelAxis,stepSlice,renderCommand} from "../dist/dicom.js";
test("slice LRU supports back/forward and bypasses edited or projection frames",async()=>{
 let requests=0;
 const source=cachedSlices({async request(){requests++;return new Uint8Array(4)}},8);
 const read=(index,extra={})=>source.request({op:"render",plane:"axial",index,...extra});
 for(const i of [0,1,0,2,0,1]) await read(i);
 assert.equal(requests,4);
 for(const extra of [{segmented:true},{plane:"mip"}]){await read(0,extra);await read(0,extra)}
 assert.equal(requests,8);
});
test("XYZ, stepping and range projection commands",()=>{
 const dims=[3,5,7], focus=[1,2,3];
 for(const [i,plane] of ["sagittal","coronal","axial"].entries()){
  assert.deepEqual(setVoxelAxis(dims,focus,i,999),stepSlice(dims,focus,plane,999));
  assert.equal(stepSlice(dims,focus,plane,-999)[i],0);
 }
 const key=renderCommand("mip",{series:1,threshold:120,upper:550,mipRange:true},1,256,[0,90]);
 assert.equal(JSON.parse(key).upper,550);
 assert.equal(JSON.parse(key).mip_range,true);
});
