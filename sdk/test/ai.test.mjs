import {test} from "node:test";
import assert from "node:assert/strict";
import {visionAdapter,segmentationAdapter,imageType} from "../dist/ai.js";
import {writeRequest,writeResult} from "../dist/analysis.js";
const png=Uint8Array.of(137,80,78,71,13,10,26,10);
const local={scope:"local",endpoint:"http://127.0.0.1:8000/v1/chat/completions",model:"test"};
const remote={...local,scope:"external",endpoint:"https://provider.invalid/v1/chat/completions"};
const plan={reference:"a".repeat(64),dims:[2,2,2],spacing:[1,1,1],start:0,end:1,position:[0,0,0],kind:"lung"};
test("external inference requires host policy and per-call consent",async()=>{
  let calls=0;
  const mock=async(url,opts)=>{
    calls++;
    assert.equal(url,remote.endpoint);
    assert.equal(opts.redirect,"error");
    assert.equal(opts.credentials,"omit");
    assert.equal(opts.headers.Authorization,"Bearer test-only");
    assert.equal(JSON.parse(opts.body).messages[0].content[1].image_url.url,"data:image/png;base64,iVBORw0KGgo=");
    return Response.json({choices:[{message:{content:"synthetic"}}]});
  };
  for (const config of [remote,{...remote,allowExternal:true,endpoint:"http://provider.invalid"},
    {...local,endpoint:remote.endpoint},{...local,endpoint:"http://127.0.0.1:88/?s=x"}])
    assert.throws(()=>visionAdapter(config,mock),/provider_policy/);
  const infer=visionAdapter({...remote,allowExternal:true,apiKey:"test-only"},mock);
  await assert.rejects(infer(png,"quality"),/external_consent/);
  assert.equal(calls,0);
  assert.equal((await infer(png,"quality",{confirmExternal:true})).text,"synthetic");
  assert.equal(calls,1);
});
test("unsupported image, provider error and cancellation fail closed",async()=>{
  assert.throws(()=>imageType(new Uint8Array(512)),/image_format/);
  for(const [response,error] of [[new Response("sensitive",{status:500}),/provider_error/],
    [new Response("bad json"),/provider_response/],
    [new Response(new Uint8Array(1024*1024+1)),/response_size/]]) {
    await assert.rejects(visionAdapter(local,async()=>response)(png,"test"),error);
  }
  await assert.rejects(visionAdapter(local,assert.fail)(png,"test",{signal:AbortSignal.abort()}),/cancelled/);
});
test("OHAI rejects mismatched plans, altered packets and wrong grids",async()=>{
  const input=await writeRequest(plan,()=>new Uint8Array(16));
  for (const change of [{kind:"liver"},{position:[1,0,0]},{end:0},{reference:"b".repeat(64)}]){
    const wrong=await writeResult({...plan,...change},new Uint8Array(8));
    await assert.rejects(segmentationAdapter(local,async()=>new Response(wrong))(input),/plan_mismatch|identity/);
  }
  input[input.length-1]^=1;
  await assert.rejects(segmentationAdapter(local,assert.fail)(input));
});
test("interrupted response is a transport error", async()=>{
  const stream=new ReadableStream({start(controller){controller.error(Error("interrupted"))}});
  await assert.rejects(visionAdapter(local,async()=>new Response(stream))(png,"test"),/provider_error/);
});
