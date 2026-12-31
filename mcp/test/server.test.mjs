import {test} from "node:test";
import assert from "node:assert/strict";
import {createServer} from "node:http";
import {mkdtemp,readFile,writeFile,rm,stat} from "node:fs/promises";
import {tmpdir} from "node:os";
import {fileURLToPath} from "node:url";
import {join} from "node:path";
import {Client} from "@modelcontextprotocol/sdk/client/index.js";
import {StdioClientTransport} from "@modelcontextprotocol/sdk/client/stdio.js";
import {writeRequest,writeResult} from "../../sdk/dist/analysis.js";
const entry=fileURLToPath(new URL("../server.mjs",import.meta.url));
async function run(env,fn) {
  const client=new Client({name:"imaging-test",version:"1.0.0"});
  try {
    await client.connect(new StdioClientTransport({command:process.execPath,args:[entry],env}));
    await fn(client);
  } finally { await client.close(); }
}
test("stdio only offers status when unconfigured",async()=>{
  await run({},async c=>{
    assert.deepEqual((await c.listTools()).tools.map(t=>t.name),["imaging_status"]);
    const r=await c.callTool({name:"imaging_status",arguments:{}});
    assert.equal(JSON.parse(r.content[0].text).ready,false);
  });
});
test("loopback vision and mask tools only use the selected snapshot and destination",async t=>{
  const root=await mkdtemp(join(tmpdir(),"oh-imaging-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const image=join(root,"image.png"),input=join(root,"scan.ohai"),out=join(root,"out.ohai");
  const png=Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aSk8AAAAASUVORK5CYII=","base64");
  await writeFile(image,png);
  const plan={reference:"a".repeat(64),dims:[2,2,2],spacing:[1,1,1],start:0,end:1,position:[0,0,0],kind:"lung"};
  const req=await writeRequest(plan,()=>new Uint8Array(16));
  await writeFile(input,req);
  const result=await writeResult(plan,Uint8Array.of(1,0,0,0,0,0,0,0));
  let calls=0;
  const server=createServer(async(r,s)=>{
    calls++;
    const chunks=[];
    for await(const b of r) chunks.push(b);
    const data=Buffer.concat(chunks);
    if (r.url==="/vision") {
      const payload=JSON.parse(data);
      assert.equal(payload.messages[0].content[1].image_url.url,"data:image/png;base64,"+png.toString("base64"));
      s.end(JSON.stringify({choices:[{message:{content:"review"}}]}));
    } else {
      assert.deepEqual(data,Buffer.from(req));
      s.end(result);
    }
  });
  await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
  t.after(()=>server.close());
  const base="http://127.0.0.1:"+server.address().port;
  await run({OH_AI_ENDPOINT:base+"/vision",OH_AI_MODEL:"test",OH_AI_INPUT:image},async c=>{
    await writeFile(image,"replaced");
    const invalid=await c.callTool({name:"imaging_describe",arguments:{prompt:"test",path:"ignored"}});
    assert.equal(invalid.isError,true);
    assert.equal(calls,0);
    const value=await c.callTool({name:"imaging_describe",arguments:{prompt:"test"}});
    assert.equal(JSON.parse(value.content[0].text).untrustedModelText,"review");
  });
  const env={OH_AI_MODE:"ohai",OH_AI_INPUT:input,OH_AI_OUTPUT:out,OH_AI_ENDPOINT:base+"/segment"};
  await run(env,async c=>{
    const value=await c.callTool({name:"imaging_segment",arguments:{}});
    assert.equal(JSON.parse(value.content[0].text).foregroundVoxels,1);
    assert.deepEqual(await readFile(out),Buffer.from(result));
    assert.equal((await stat(out)).mode&0o777,0o600);
    assert.equal((await c.callTool({name:"imaging_segment",arguments:{}})).isError,true);
  });
  await writeFile(out,"existing");
  await run(env,async c=>{
    assert.equal((await c.callTool({name:"imaging_segment",arguments:{}})).isError,true);
    assert.equal(await readFile(out,"utf8"),"existing");
    assert.equal(calls,2);
  });
});
test("external stdio tool requires explicit confirmation before any transfer",async t=>{
  const root=await mkdtemp(join(tmpdir(),"oh-imaging-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const image=join(root,"sample.png");
  await writeFile(image,Uint8Array.of(137,80,78,71,13,10,26,10));
  await run({
    OH_AI_INPUT:image, OH_AI_SCOPE:"external", OH_AI_ALLOW_EXTERNAL:"yes",
    OH_AI_MODEL:"test", OH_AI_ENDPOINT:"https://example.invalid/v1/chat/completions",
  },async c=>{
    const tool=(await c.listTools()).tools.find(x=>x.name==="imaging_describe");
    assert.ok(tool.inputSchema.required.includes("confirmExternal"));
    const response=await c.callTool({name:tool.name,arguments:{prompt:"test"}});
    assert.equal(response.isError,true);
    assert.match(response.content[0].text,/confirmExternal/);
  });
});

test("cleanup failure preserves the original publish outcome",async t=>{
  const {publish}=await import("../publish.mjs");
  const root=await mkdtemp(join(tmpdir(),"imaging-publish-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const path=join(root,"mask.ohai");
  const signal=new AbortController().signal;
  const failCleanup=async()=>{throw Error("injected cleanup failure")};
  await publish(path,Buffer.from("first"),signal,failCleanup);
  await assert.rejects(publish(path,Buffer.from("second"),signal,failCleanup),{code:"EEXIST"});
  assert.equal(await readFile(path,"utf8"),"first");
});
